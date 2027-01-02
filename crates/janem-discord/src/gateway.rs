//! The discord gateway: one websocket, identified, heartbeating, resumable.
//!
//! The socket loop lives in [`run`]. It owns the connection and never returns until
//! shutdown: connect, identify or resume, read frames, answer heartbeats, dispatch
//! events, and on any close decide between resuming and identifying fresh.
//! Everything it decides is reported as a [`GatewaySignal`], so the client turns
//! that into a connection state without knowing the protocol.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::error::Error;

/// gateway opcodes janem acts on
pub mod op {
    /// an event was dispatched
    pub const DISPATCH: u8 = 0;
    /// server asks for a heartbeat
    pub const HEARTBEAT: u8 = 1;
    /// client identifies
    pub const IDENTIFY: u8 = 2;
    /// client sets what it appears as
    pub const PRESENCE_UPDATE: u8 = 3;
    /// client resumes a session
    pub const RESUME: u8 = 6;
    /// server asks the client to reconnect, resumable
    pub const RECONNECT: u8 = 7;
    /// the session is invalid, identify again
    pub const INVALID_SESSION: u8 = 9;
    /// the people whose names start with something
    pub const FIND_PEOPLE: u8 = 8;
    /// what a channel being looked at shows beside it
    pub const LOOK_AT: u8 = 14;
    /// the first frame, carries heartbeat_interval
    pub const HELLO: u8 = 10;
    /// our heartbeat was acknowledged
    pub const HEARTBEAT_ACK: u8 = 11;
}

/// intents janem asks for: guilds, members, emoji and stickers, who is in voice, presences,
/// messages and content, reactions, typing, and the votes on a poll. what is not asked for never
/// arrives, so everything that is handled has to be here.
///
/// the other direction is not checked by anything: this list and the match in
/// `client::apply_dispatch` are kept apart by hand, so a bit for something nothing routes is a
/// subscription with no reader, and it costs a dispatch for every one of them. two have been
/// found. scheduled events were the first: `1 << 16` was asked for and `GUILD_SCHEDULED_EVENT_*`
/// was routed nowhere and kept in no cache field, so it is gone. putting it back means three arms
/// in `apply_dispatch`, a cache field for the events in `state.rs`, and whichever screen draws
/// them. stickers are the second and are still open: `GUILD_STICKERS_UPDATE` comes under the
/// emoji and sticker bit and is not routed, which is why `StickerChanged` carries the answer
/// instead (see `client.rs`'s note on it).
pub const INTENTS: u64 = (1 << 0)
    | (1 << 1)
    | (1 << 3)
    | (1 << 7)
    | (1 << 8)
    | (1 << 9)
    | (1 << 10)
    | (1 << 11)
    | (1 << 12)
    | (1 << 13)
    | (1 << 14)
    | (1 << 15)
    | (1 << 24)
    | (1 << 25);

/// a frame from the gateway, before it is interpreted
#[derive(Debug, Clone, Deserialize)]
pub struct Frame {
    /// opcode
    pub op: u8,
    /// event name, dispatch only
    #[serde(default)]
    pub t: Option<String>,
    /// sequence number, dispatch only
    #[serde(default)]
    pub s: Option<u64>,
    /// payload
    #[serde(default)]
    pub d: Value,
}

/// the hello payload
#[derive(Debug, Clone, Deserialize)]
pub struct Hello {
    /// milliseconds between heartbeats
    pub heartbeat_interval: u64,
}

/// what the socket loop tells the client about
#[derive(Debug)]
pub enum GatewaySignal {
    /// the socket is up and hello arrived
    Connected {
        /// heartbeat interval from hello
        heartbeat_interval: Duration,
    },
    /// identify was accepted
    Identified {
        /// session id for a future resume
        session_id: String,
    },
    /// a resume was accepted and the replay is coming
    Resumed {
        /// session id, unchanged
        session_id: String,
    },
    /// a dispatch event, already named, body still json
    Dispatch {
        /// event name, like MESSAGE_CREATE
        name: String,
        /// event body
        body: Value,
        /// sequence number to resume from
        sequence: u64,
    },
    /// a heartbeat round trip took this long
    Latency(Duration),
    /// the server closed and the session may be resumable
    Disconnected {
        /// why, for the log
        reason: String,
        /// whether a resume will work
        resumable: bool,
        /// how long it has been failing to reach a welcome, zero when this ended a session that
        /// had been working
        failing_for: Duration,
    },
    /// the token is dead; nothing will work until it changes
    AuthFailed {
        /// why, for the log
        reason: String,
    },
}

/// close codes that mean the session is gone for good
pub fn close_code_is_fatal(code: u16) -> bool {
    matches!(code, 4004 | 4010 | 4011 | 4012 | 4013 | 4014)
}

/// close codes that are worth a fresh identify rather than a resume
pub fn close_code_needs_fresh_identify(code: u16) -> bool {
    matches!(code, 4007 | 4009)
}

/// the identify payload. what janem appears as goes with it, or somebody who is invisible is
/// online to everybody until the status is sent after it
pub fn identify(token: &str, presence: &Value) -> Value {
    json!({
        "op": op::IDENTIFY,
        "d": {
            "token": token,
            "intents": INTENTS,
            "properties": {
                "os": std::env::consts::OS,
                "browser": "janem",
                "device": "janem"
            },
            "compress": false,
            "presence": presence["d"],
        }
    })
}

/// the statuses discord accepts, in the order janem offers them
pub const STATUSES: [&str; 4] = ["online", "idle", "dnd", "invisible"];

/// a status name discord will take, or `online`
///
/// the config file can say anything at all, so anything that is not one of the
/// four becomes online rather than a payload discord refuses
pub fn clean_status(status: &str) -> &'static str {
    let wanted = status.trim().to_ascii_lowercase();
    match wanted.as_str() {
        "idle" => "idle",
        "dnd" | "do not disturb" | "busy" => "dnd",
        "invisible" | "offline" | "appear offline" => "invisible",
        _ => "online",
    }
}

/// what janem appears as, sent on op 3
///
/// `since` is null and `afk` is false because a status here is chosen on purpose,
/// not because the keyboard went quiet. what somebody writes beside it is an activity of its
/// own kind, with the words in its state: as a game it would say that they are playing it
pub fn presence_update(status: &str, activity: Option<&str>) -> Value {
    let status = clean_status(status);
    let activities = match activity {
        Some(text) if !text.trim().is_empty() => json!([{ "name": "Custom Status", "type": 4, "state": text.trim() }]),
        _ => json!([]),
    };
    json!({
        "op": op::PRESENCE_UPDATE,
        "d": { "since": null, "activities": activities, "status": status, "afk": false }
    })
}

/// the resume payload
pub fn resume(token: &str, session_id: &str, sequence: u64) -> Value {
    json!({
        "op": op::RESUME,
        "d": { "token": token, "session_id": session_id, "seq": sequence }
    })
}

/// ask for what a person looking at a channel sees: who is in the list beside it, a hundred
/// at a time, and the threads and the typing in it
///
/// a big server says nothing about its people until it is asked this way, and the request that
/// lists them all is only for bots
pub fn look_at(guild: &str, channel: &str, known: usize) -> Value {
    let from = known / 100 * 100;
    let mut ranges = vec![json!([0, 99])];
    if from > 0 {
        ranges.push(json!([from, from + 99]));
    }
    json!({
        "op": op::LOOK_AT,
        "d": {
            "guild_id": guild,
            "typing": true,
            "activities": true,
            "threads": true,
            "channels": { channel: ranges }
        }
    })
}

/// ask for the people of a server whose names start with something
pub fn find_people(guild: &str, query: &str, limit: u16) -> Value {
    json!({
        "op": op::FIND_PEOPLE,
        "d": { "guild_id": guild, "query": query, "limit": limit.clamp(1, 100), "presences": true }
    })
}

/// ask who some people are in a server, a hundred of them at the most
pub fn who_are(guild: &str, people: &[crate::UserId]) -> Value {
    let people: Vec<String> = people.iter().map(ToString::to_string).collect();
    json!({
        "op": op::FIND_PEOPLE,
        "d": { "guild_id": guild, "user_ids": people, "presences": true }
    })
}

/// the address to come back to, asked for in the same words as the first one
///
/// discord gives only the host. without the version it answers in the oldest one it has, where
/// half of what is in a server has another shape
fn way_back(back: &str, first: &str) -> String {
    let asked = first.split_once('?').map_or("", |(_, asked)| asked);
    if back.contains('?') || asked.is_empty() {
        return back.to_owned();
    }
    format!("{}/?{asked}", back.trim_end_matches('/'))
}

/// one heartbeat
pub fn heartbeat(sequence: Option<u64>) -> Value {
    json!({ "op": op::HEARTBEAT, "d": sequence })
}

/// where the session stands, so a reconnect knows what to send
#[derive(Debug, Default, Clone)]
pub struct Session {
    /// session id from ready or resumed
    pub id: Option<String>,
    /// last sequence number seen
    pub sequence: Option<u64>,
    /// resume url, when discord gave us a dedicated one
    pub resume_url: Option<String>,
}

impl Session {
    /// can this session be resumed
    pub fn resumable(&self) -> bool {
        self.id.is_some() && self.sequence.is_some()
    }

    /// forget everything, for a fresh identify
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// how long to wait before the nth reconnect: 1s, 2s, 4s, capped at 30s
pub fn backoff(attempt: u32) -> Duration {
    let seconds = 1u64 << attempt.min(5);
    Duration::from_secs(seconds.min(30))
}

/// how many times in a row it has not worked, after a connection that lasted this long. one
/// that held for a while did work: discord ends every connection now and then, and the wait
/// after that is not to grow with each of them for as long as janem is open
fn tries(before: u32, lasted: Duration) -> u32 {
    if lasted >= Duration::from_secs(60) { 1 } else { before.saturating_add(1) }
}

/// send one message, or say the socket has stopped taking them
async fn say<W>(write: &mut W, message: WsMessage) -> Result<(), Error>
where
    W: futures_util::Sink<WsMessage> + Unpin,
    <W as futures_util::Sink<WsMessage>>::Error: std::fmt::Debug,
{
    say_for(write, message, SEND_PATIENCE).await
}

/// the same with the deadline handed in, so a test does not sit through ten seconds
///
/// the sink's error type is asked for its debug form and nothing else: it is generic, it has
/// neither Display nor Debug by default, and a debug string on a network failure says more than
/// carrying a Display bound through every caller would. every sink this is used with is
/// tungstenite's, whose error has both
async fn say_for<W>(write: &mut W, message: WsMessage, patience: Duration) -> Result<(), Error>
where
    W: futures_util::Sink<WsMessage> + Unpin,
    <W as futures_util::Sink<WsMessage>>::Error: std::fmt::Debug,
{
    match tokio::time::timeout(patience, write.send(message)).await {
        Ok(Ok(())) => Ok(()),
        // the debug form on purpose: the sink's error type is generic and has no Display bound,
        // and a debug string on a network failure says more than a bound carried through every
        // caller of this function would
        Ok(Err(err)) => Err(Error::Network(format!("{err:?}"))),
        Err(_) => Err(Error::Network("the socket stopped taking writes".into())),
    }
}

/// how long a connection may take to come up. one that is neither made nor refused, as after
/// a laptop was asleep, would otherwise be waited for until janem is closed
const PATIENCE: Duration = Duration::from_secs(20);

/// how long the socket gets to take one message. a write on a half-open connection does not
/// fail, it waits: the kernel holds the bytes until its send buffer fills and then the write
/// parks, with no tick and no ack check behind it, so the loop sits there while the status line
/// still says connected. discord's heartbeat is about 41 s and an unanswered beat already costs a
/// reconnect, so this only has to be short enough to name the real cause first and long enough
/// never to fire on a healthy socket, where a message of a few hundred bytes goes out in
/// milliseconds
const SEND_PATIENCE: Duration = Duration::from_secs(10);

/// run the socket loop until the shutdown token fires. `presence` is what to appear as from
/// the start, and any that is sent later takes its place
pub async fn run(
    token: String,
    url: String,
    mut presence: Value,
    signals: mpsc::Sender<GatewaySignal>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    mut outbound: mpsc::UnboundedReceiver<Value>,
) {
    let mut session = Session::default();
    let mut attempt: u32 = 0;
    // when this run started failing to get a connection up. a connection that reaches the
    // welcome clears it, because then the network is not what is wrong
    let mut failing_since: Option<tokio::time::Instant> = None;
    // whoever reads these can be away for a while, as when a draft is open in an editor. the
    // socket is not to wait for them: discord hangs up on a connection that goes quiet
    let (mut waiting, mut line) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(signal) = line.recv().await {
            if signals.send(signal).await.is_err() {
                return;
            }
        }
    });

    loop {
        if *shutdown.borrow() {
            return;
        }
        let target = match &session.resume_url {
            Some(back) => way_back(back, &url),
            None => url.clone(),
        };
        let began = tokio::time::Instant::now();
        failing_since.get_or_insert(began);

        match connect_once(
            &token,
            &target,
            &mut presence,
            &mut session,
            &mut waiting,
            &mut shutdown,
            &mut outbound,
            &mut failing_since,
        )
        .await
        {
            Ok(Outcome::Shutdown) => return,
            Ok(Outcome::Fatal(reason)) => {
                let _ = waiting.send(GatewaySignal::AuthFailed { reason });
                return;
            }
            Ok(Outcome::Reconnect { reason, resumable }) => {
                let failing_for = failing_since.map(|at| at.elapsed()).unwrap_or_default();
                let _ = waiting.send(GatewaySignal::Disconnected { reason, resumable, failing_for });
                if !resumable {
                    session.clear();
                }
                attempt = tries(attempt, began.elapsed());
            }
            Err(err) => {
                let _ = waiting.send(GatewaySignal::Disconnected {
                    reason: err.to_string(),
                    resumable: session.resumable(),
                    failing_for: failing_since.map(|at| at.elapsed()).unwrap_or_default(),
                });
                // the address to come back to may be what is wrong, and the first one takes a
                // session back as well
                session.resume_url = None;
                attempt = tries(attempt, began.elapsed());
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(backoff(attempt)) => {}
            _ = shutdown.changed() => return,
        }
    }
}

/// why one connection ended
enum Outcome {
    /// shutdown was requested
    Shutdown,
    /// the token is dead
    Fatal(String),
    /// try again, maybe resuming
    Reconnect { reason: String, resumable: bool },
}

async fn connect_once(
    token: &str,
    url: &str,
    presence: &mut Value,
    session: &mut Session,
    signals: &mut mpsc::UnboundedSender<GatewaySignal>,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
    outbound: &mut mpsc::UnboundedReceiver<Value>,
    failing_since: &mut Option<tokio::time::Instant>,
) -> Result<Outcome, Error> {
    let greeted = async {
        let (ws, _response) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| Error::Network(format!("gateway connect: {e}")))?;
        let (write, mut read) = ws.split();
        let hello = read.next().await;
        Ok::<_, Error>((write, read, hello))
    };
    let (mut write, mut read, hello_frame) = tokio::select! {
        greeted = tokio::time::timeout(PATIENCE, greeted) => {
            greeted.map_err(|_| Error::Network("discord did not answer".into()))??
        }
        _ = shutdown.changed() => return Ok(Outcome::Shutdown),
    };
    let hello = match hello_frame {
        Some(Ok(WsMessage::Text(text))) => parse_hello(text.as_str())?,
        Some(Ok(other)) => return Err(Error::Protocol(format!("expected hello, got {other:?}"))),
        Some(Err(e)) => return Err(Error::Network(e.to_string())),
        None => return Err(Error::Network("socket closed before hello".into())),
    };

    let interval = Duration::from_millis(hello.heartbeat_interval);
    let _ = signals.send(GatewaySignal::Connected { heartbeat_interval: interval });

    let first = if session.resumable() {
        resume(
            token,
            session.id.as_deref().unwrap_or_default(),
            session.sequence.unwrap_or(0),
        )
    } else {
        identify(token, presence)
    };
    say(&mut write, WsMessage::Text(first.to_string().into())).await?;

    let mut heartbeat_timer = tokio::time::interval(interval);
    heartbeat_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // the first tick of a fresh interval is immediate, and the welcome has not arrived yet, so
    // the first real beat waits its turn
    heartbeat_timer.tick().await;
    let mut awaiting_ack = false;
    let mut last_heartbeat = std::time::Instant::now();
    // discord hangs up on whoever says anything before it has said who it is talking to, so
    // what was asked for while there was no connection waits for that
    let mut welcome = false;

    loop {
        tokio::select! {
            _ = shutdown.changed() => return Ok(Outcome::Shutdown),

            _ = heartbeat_timer.tick() => {
                if awaiting_ack {
                    return Ok(Outcome::Reconnect {
                        reason: "heartbeat not acknowledged".into(),
                        resumable: session.resumable(),
                    });
                }
                let beat = WsMessage::Text(heartbeat(session.sequence).to_string().into());
                say(&mut write, beat).await?;
                awaiting_ack = true;
                last_heartbeat = std::time::Instant::now();
            }

            // anything the interface asked the socket to say: a status, and later
            // whatever else only the gateway can carry
            payload = outbound.recv(), if welcome => {
                match payload {
                    Some(payload) => {
                        if payload["op"] == op::PRESENCE_UPDATE {
                            *presence = payload.clone();
                        }
                        say(&mut write, WsMessage::Text(payload.to_string().into())).await?;
                    }
                    // every sender is gone, so nothing is left to say and the
                    // client is on its way out
                    None => return Ok(Outcome::Shutdown),
                }
            }

            frame = read.next() => {
                let frame = match frame {
                    Some(Ok(WsMessage::Text(text))) => text,
                    Some(Ok(WsMessage::Ping(payload))) => {
                        say(&mut write, WsMessage::Pong(payload)).await?;
                        continue;
                    }
                    Some(Ok(WsMessage::Close(frame))) => {
                        let code = frame.map(|f| u16::from(f.code)).unwrap_or(1006);
                        let reason = format!("closed {code}");
                        if close_code_is_fatal(code) {
                            return Ok(Outcome::Fatal(reason));
                        }
                        return Ok(Outcome::Reconnect {
                            reason,
                            resumable: session.resumable() && !close_code_needs_fresh_identify(code),
                        });
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => {
                        return Ok(Outcome::Reconnect {
                            reason: e.to_string(),
                            resumable: session.resumable(),
                        })
                    }
                    None => {
                        return Ok(Outcome::Reconnect {
                            reason: "socket closed".into(),
                            resumable: session.resumable(),
                        })
                    }
                };

                let frame = match parse_frame(frame.as_str()) {
                    Ok(frame) => frame,
                    Err(err) => {
                        tracing::warn!(%err, "skipping unparseable gateway frame");
                        continue;
                    }
                };

                if let Some(seq) = frame.s {
                    session.sequence = Some(seq);
                }

                match frame.op {
                    op::HEARTBEAT_ACK => {
                        awaiting_ack = false;
                        let _ = signals.send(GatewaySignal::Latency(last_heartbeat.elapsed()));
                    }
                    op::HEARTBEAT => {
                        let beat = WsMessage::Text(heartbeat(session.sequence).to_string().into());
                        say(&mut write, beat).await?;
                    }
                    op::RECONNECT => {
                        return Ok(Outcome::Reconnect {
                            reason: "server asked to reconnect".into(),
                            resumable: session.resumable(),
                        });
                    }
                    op::INVALID_SESSION => {
                        let resumable = frame.d.as_bool().unwrap_or(false);
                        if !resumable {
                            session.clear();
                        }
                        return Ok(Outcome::Reconnect {
                            reason: "session invalid".into(),
                            resumable: resumable && session.resumable(),
                        });
                    }
                    op::DISPATCH => {
                        let name = frame.t.clone().unwrap_or_default();
                        welcome |= matches!(name.as_str(), "READY" | "RESUMED");
                        if welcome {
                            *failing_since = None;
                        }
                        if name == "READY" {
                            session.id = frame
                                .d
                                .get("session_id")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned);
                            session.resume_url = frame
                                .d
                                .get("resume_gateway_url")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned);
                            if let Some(id) = session.id.clone() {
                                let _ = signals.send(GatewaySignal::Identified { session_id: id });
                            }
                        } else if name == "RESUMED"
                            && let Some(id) = session.id.clone()
                        {
                            let _ = signals.send(GatewaySignal::Resumed { session_id: id });
                        }
                        let _ = signals.send(GatewaySignal::Dispatch {
                            name,
                            body: frame.d,
                            sequence: session.sequence.unwrap_or(0),
                        });
                    }
                    other => {
                        tracing::debug!(op = other, "ignoring gateway opcode");
                    }
                }
            }
        }
    }
}

/// parse one frame from the socket
pub fn parse_frame(text: &str) -> Result<Frame, Error> {
    serde_json::from_str(text).map_err(|e| Error::Protocol(format!("gateway frame: {e}")))
}

/// parse the hello frame
pub fn parse_hello(text: &str) -> Result<Hello, Error> {
    let frame = parse_frame(text)?;
    if frame.op != op::HELLO {
        return Err(Error::Protocol(format!("expected hello, got op {}", frame.op)));
    }
    serde_json::from_value(frame.d).map_err(|e| Error::Protocol(format!("hello: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_parses_its_interval() {
        let hello = parse_hello(r#"{"op":10,"d":{"heartbeat_interval":41250}}"#).unwrap();
        assert_eq!(hello.heartbeat_interval, 41_250);
    }

    #[test]
    fn a_dispatch_frame_keeps_name_sequence_and_body() {
        let frame = parse_frame(
            r#"{"op":0,"t":"MESSAGE_CREATE","s":42,"d":{"id":"1","channel_id":"2"}}"#,
        )
        .unwrap();
        assert_eq!(frame.op, op::DISPATCH);
        assert_eq!(frame.t.as_deref(), Some("MESSAGE_CREATE"));
        assert_eq!(frame.s, Some(42));
        assert_eq!(frame.d.get("id").and_then(|v| v.as_str()), Some("1"));
    }

    #[test]
    fn identify_asks_for_the_intents_we_need() {
        let payload = identify("token-here", &Value::Null);
        assert_eq!(payload["d"]["intents"].as_u64().unwrap(), INTENTS);
        assert_eq!(payload["op"].as_u64(), Some(2));
        // without these two nobody is seen coming into a call or going, and a new emoji is not
        // there until the next start
        for (bit, what) in [(3, "GUILD_EMOJIS_UPDATE"), (7, "VOICE_STATE_UPDATE")] {
            assert_ne!(INTENTS & 1 << bit, 0, "{what} is handled and would not come");
        }
    }

    #[test]
    fn a_status_goes_out_as_a_presence_frame() {
        let payload = presence_update("idle", Some("shipping janem"));
        assert_eq!(payload["op"], 3);
        assert_eq!(payload["d"]["status"], "idle");
        // the kind that is somebody's own words, and not a game they are playing
        let words = json!({ "name": "Custom Status", "type": 4, "state": "shipping janem" });
        assert_eq!(payload["d"]["activities"], json!([words]));
        assert_eq!(payload["d"]["afk"], false);
        assert!(payload["d"]["since"].is_null());
    }

    #[test]
    fn a_status_with_no_activity_sends_no_activities() {
        let payload = presence_update("online", None);
        assert_eq!(payload["d"]["activities"].as_array().map(Vec::len), Some(0));
        let blank = presence_update("online", Some("   "));
        assert_eq!(blank["d"]["activities"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn a_status_the_file_made_up_becomes_online() {
        assert_eq!(clean_status("busy"), "dnd");
        assert_eq!(clean_status("  Idle "), "idle");
        assert_eq!(clean_status("appear offline"), "invisible");
        assert_eq!(clean_status("sleepy"), "online");
        for status in STATUSES {
            assert_eq!(clean_status(status), status);
        }
    }

    #[test]
    fn coming_back_asks_for_the_same_version() {
        let first = crate::config::DEFAULT_GATEWAY;
        let wanted = "wss://gateway-us-east1-b.discord.gg/?v=10&encoding=json";
        assert_eq!(way_back("wss://gateway-us-east1-b.discord.gg", first), wanted);
        assert_eq!(way_back("wss://gateway-us-east1-b.discord.gg/", first), wanted);
        assert_eq!(way_back(wanted, first), wanted);
        assert_eq!(way_back("ws://127.0.0.1:1", "ws://127.0.0.1:1"), "ws://127.0.0.1:1");
    }

    /// the first frames of a connection, answered as far as the hello
    async fn greeted(
        listener: &tokio::net::TcpListener,
        interval: u64,
    ) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        let hello = json!({ "op": 10, "d": { "heartbeat_interval": interval } });
        ws.send(WsMessage::Text(hello.to_string().into())).await.unwrap();
        ws
    }

    #[tokio::test]
    async fn a_session_that_is_over_is_not_begun_again_where_it_was_to_be_picked_up() {
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let back = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", first.local_addr().unwrap());
        let (signals, mut heard) = mpsc::channel(64);
        let (_stop, stopped) = tokio::sync::watch::channel(false);
        let (_say, said) = mpsc::unbounded_channel();
        tokio::spawn(async move { while heard.recv().await.is_some() {} });
        tokio::spawn(run("t".to_owned(), url, presence_update("online", None), signals, stopped, said));
        let mut ws = greeted(&first, 60000).await;
        let back_at = format!("ws://{}", back.local_addr().unwrap());
        for frame in [
            json!({ "op": 0, "t": "READY", "s": 1, "d": { "session_id": "s", "resume_gateway_url": back_at } }),
            json!({ "op": 9, "d": false }),
        ] {
            ws.send(WsMessage::Text(frame.to_string().into())).await.unwrap();
        }
        tokio::select! {
            _ = greeted(&first, 60000) => {}
            _ = greeted(&back, 60000) => panic!("a new session was asked of the address for old ones"),
        }
    }

    #[tokio::test]
    async fn the_connection_is_kept_alive_while_nobody_is_reading_what_comes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        // the interface is behind an editor, and takes nothing until that is closed
        let (signals, mut heard) = mpsc::channel(2);
        let (_stop, stopped) = tokio::sync::watch::channel(false);
        let (_say, said) = mpsc::unbounded_channel();
        tokio::spawn(run("t".to_owned(), url, presence_update("online", None), signals, stopped, said));
        let mut ws = greeted(&listener, 50).await;
        for at in 1..20 {
            let frame = json!({ "op": 0, "t": "TYPING_START", "s": at, "d": {} });
            ws.send(WsMessage::Text(frame.to_string().into())).await.unwrap();
        }
        let mut beats = 0;
        while beats < 5 {
            let frame = tokio::time::timeout(Duration::from_secs(2), ws.next()).await;
            let Ok(Some(Ok(WsMessage::Text(text)))) = frame else { panic!("silent after {beats}: {frame:?}") };
            if serde_json::from_str::<Value>(text.as_str()).unwrap()["op"] == 1 {
                beats += 1;
                ws.send(WsMessage::Text(json!({ "op": 11 }).to_string().into())).await.unwrap();
            }
        }
        // and all of it is there once somebody reads again, in the order it came
        let mut next = 1;
        while next < 20 {
            if let Some(GatewaySignal::Dispatch { sequence, .. }) = heard.recv().await {
                assert_eq!(sequence, next);
                next += 1;
            }
        }
    }

    #[tokio::test]
    async fn a_socket_that_will_not_take_a_write_ends_the_connection_instead_of_hanging() {
        /// a sink that is never ready: what a half-open connection's send buffer looks like
        struct Stuck;
        impl futures_util::Sink<WsMessage> for Stuck {
            type Error = tokio_tungstenite::tungstenite::Error;
            fn poll_ready(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn start_send(self: std::pin::Pin<&mut Self>, _: WsMessage) -> Result<(), Self::Error> {
                unreachable!("nothing is ever ready to take one")
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn poll_close(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
        }
        let mut stuck = Stuck;
        let said = say_for(&mut stuck, WsMessage::Text("{}".into()), Duration::from_millis(20)).await;
        match said {
            Err(Error::Network(why)) => assert!(why.contains("stopped taking writes"), "{why}"),
            other => panic!("a stuck socket has to end the wait, and it gave {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_run_that_never_reaches_a_welcome_says_how_long_it_has_been_failing() {
        // a listener that takes the connection and drops it before a hello, so nothing is ever
        // identified and the failure clock never stops
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (signals, mut heard) = mpsc::channel(64);
        let (_stop, stopped) = tokio::sync::watch::channel(false);
        let (_say, said) = mpsc::unbounded_channel();
        tokio::spawn(run("t".to_owned(), url, presence_update("online", None), signals, stopped, said));
        let closing = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                drop(stream);
            }
        });
        let mut first = None;
        let mut later = None;
        while later.is_none() {
            match heard.recv().await {
                Some(GatewaySignal::Disconnected { failing_for, .. }) => {
                    if first.is_none() {
                        first = Some(failing_for);
                    } else {
                        later = Some(failing_for);
                    }
                }
                Some(_) => {}
                None => panic!("the loop ended instead of trying again"),
            }
        }
        closing.abort();
        assert!(
            first.unwrap() < Duration::from_millis(500),
            "the first one has only just started: {:?}",
            first
        );
        assert!(
            later.unwrap() > Duration::ZERO,
            "the second has been failing for the wait between them: {:?}",
            later
        );
    }

    #[tokio::test]
    async fn a_session_that_reached_a_welcome_starts_the_failure_clock_again() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (signals, mut heard) = mpsc::channel(64);
        let (_stop, stopped) = tokio::sync::watch::channel(false);
        let (_say, said) = mpsc::unbounded_channel();
        tokio::spawn(run("t".to_owned(), url, presence_update("online", None), signals, stopped, said));
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let hello = json!({ "op": 10, "d": { "heartbeat_interval": 60000 } });
            ws.send(WsMessage::Text(hello.to_string().into())).await.unwrap();
            // wait for the identify, say who is being talked to, and hang up at once
            let _ = ws.next().await;
            let ready = json!({ "op": 0, "t": "READY", "s": 1, "d": { "session_id": "s" } });
            ws.send(WsMessage::Text(ready.to_string().into())).await.unwrap();
            let _ = ws.close(None).await;
        });
        let mut welcomed = false;
        loop {
            match heard.recv().await {
                Some(GatewaySignal::Dispatch { name, .. }) if name == "READY" => welcomed = true,
                Some(GatewaySignal::Disconnected { failing_for, .. }) => {
                    assert!(welcomed, "the close came before the welcome, so this is the other test");
                    assert_eq!(
                        failing_for,
                        Duration::ZERO,
                        "a session that was up is not a connection that has been failing"
                    );
                    break;
                }
                Some(_) => {}
                None => panic!("the loop ended without saying anything"),
            }
        }
        server.abort();
    }

    #[test]
    fn resume_carries_the_sequence() {
        let payload = resume("t", "sess", 7);
        assert_eq!(payload["d"]["seq"].as_u64(), Some(7));
        assert_eq!(payload["d"]["session_id"].as_str(), Some("sess"));
    }

    #[test]
    fn fatal_and_resumable_close_codes_are_separated() {
        assert!(close_code_is_fatal(4004));
        assert!(close_code_is_fatal(4014));
        assert!(!close_code_is_fatal(4000));
        assert!(close_code_needs_fresh_identify(4007));
    }

    #[test]
    fn a_connection_that_held_starts_the_waiting_over() {
        let (short, long) = (Duration::from_secs(3), Duration::from_secs(3600));
        assert_eq!((tries(0, short), tries(4, short)), (1, 5));
        assert_eq!(tries(40, long), 1, "it has been up for an hour, so this is the first time");
    }

    #[tokio::test]
    async fn nothing_is_said_before_the_welcome_and_the_status_is_right_from_the_start() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (signals, mut heard) = mpsc::channel(64);
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let (say, said) = mpsc::unbounded_channel();
        tokio::spawn(async move { while heard.recv().await.is_some() {} });
        let hidden = presence_update("invisible", None);
        let running = tokio::spawn(run("t".to_owned(), url, hidden, signals, stopped, said));
        say.send(presence_update("dnd", None)).unwrap();
        // the first time round, and again after a session that cannot be picked up
        for status in ["invisible", "dnd"] {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let tell = async |ws: &mut tokio_tungstenite::WebSocketStream<_>, frame: Value| {
                ws.send(WsMessage::Text(frame.to_string().into())).await.unwrap();
            };
            tell(&mut ws, json!({ "op": 10, "d": { "heartbeat_interval": 60000 } })).await;
            let mut early = Vec::new();
            while let Ok(Some(Ok(WsMessage::Text(text)))) =
                tokio::time::timeout(Duration::from_millis(200), ws.next()).await
            {
                early.push(serde_json::from_str::<Value>(text.as_str()).unwrap());
            }
            assert_eq!(early[0]["d"]["presence"]["status"], status);
            assert!(early.iter().all(|frame| frame["op"] == 2 || frame["op"] == 1), "{early:?}");
            if status == "invisible" {
                tell(&mut ws, json!({ "op": 0, "t": "READY", "s": 1, "d": { "session_id": "s" } })).await;
                let Some(Ok(WsMessage::Text(text))) = ws.next().await else { panic!("it was never sent") };
                assert_eq!(serde_json::from_str::<Value>(text.as_str()).unwrap()["d"]["status"], "dnd");
                tell(&mut ws, json!({ "op": 9, "d": false })).await;
            }
        }
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(1), running).await.expect("it stops when told to").unwrap();
    }

    #[test]
    fn backoff_grows_then_caps() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(2), Duration::from_secs(4));
        assert_eq!(backoff(9), Duration::from_secs(30));
    }
}
