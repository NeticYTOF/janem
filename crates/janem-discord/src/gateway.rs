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
    /// client resumes a session
    pub const RESUME: u8 = 6;
    /// server asks the client to reconnect, resumable
    pub const RECONNECT: u8 = 7;
    /// the session is invalid, identify again
    pub const INVALID_SESSION: u8 = 9;
    /// the first frame, carries heartbeat_interval
    pub const HELLO: u8 = 10;
    /// our heartbeat was acknowledged
    pub const HEARTBEAT_ACK: u8 = 11;
}

/// intents janem asks for: guilds, members, presences, messages and content,
/// reactions, typing, read state and scheduled events. voice is out.
pub const INTENTS: u64 = (1 << 0)
    | (1 << 1)
    | (1 << 8)
    | (1 << 9)
    | (1 << 10)
    | (1 << 11)
    | (1 << 12)
    | (1 << 13)
    | (1 << 14)
    | (1 << 15)
    | (1 << 16);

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

/// the identify payload
pub fn identify(token: &str) -> Value {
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
        }
    })
}

/// the resume payload
pub fn resume(token: &str, session_id: &str, sequence: u64) -> Value {
    json!({
        "op": op::RESUME,
        "d": { "token": token, "session_id": session_id, "seq": sequence }
    })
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
        self.id = None;
        self.sequence = None;
    }
}

/// how long to wait before the nth reconnect: 1s, 2s, 4s, capped at 30s
pub fn backoff(attempt: u32) -> Duration {
    let seconds = 1u64 << attempt.min(5);
    Duration::from_secs(seconds.min(30))
}

/// run the socket loop until the shutdown token fires.
pub async fn run(
    token: String,
    url: String,
    signals: mpsc::Sender<GatewaySignal>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let mut session = Session::default();
    let mut attempt: u32 = 0;
    let mut signals = signals;

    loop {
        if *shutdown.borrow() {
            return;
        }
        let target = session.resume_url.clone().unwrap_or_else(|| url.clone());

        match connect_once(&token, &target, &mut session, &mut signals, &mut shutdown).await {
            Ok(Outcome::Shutdown) => return,
            Ok(Outcome::Fatal(reason)) => {
                let _ = signals.send(GatewaySignal::AuthFailed { reason }).await;
                return;
            }
            Ok(Outcome::Reconnect { reason, resumable }) => {
                let _ = signals
                    .send(GatewaySignal::Disconnected { reason, resumable })
                    .await;
                if !resumable {
                    session.clear();
                }
                attempt = attempt.saturating_add(1);
                tokio::time::sleep(backoff(attempt)).await;
            }
            Err(err) => {
                let _ = signals
                    .send(GatewaySignal::Disconnected {
                        reason: err.to_string(),
                        resumable: session.resumable(),
                    })
                    .await;
                attempt = attempt.saturating_add(1);
                tokio::time::sleep(backoff(attempt)).await;
            }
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
    session: &mut Session,
    signals: &mut mpsc::Sender<GatewaySignal>,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<Outcome, Error> {
    let (ws, _response) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| Error::Network(format!("gateway connect: {e}")))?;
    let (mut write, mut read) = ws.split();

    let hello_frame = tokio::select! {
        frame = read.next() => frame,
        _ = shutdown.changed() => return Ok(Outcome::Shutdown),
    };
    let hello = match hello_frame {
        Some(Ok(WsMessage::Text(text))) => parse_hello(text.as_str())?,
        Some(Ok(other)) => return Err(Error::Protocol(format!("expected hello, got {other:?}"))),
        Some(Err(e)) => return Err(Error::Network(e.to_string())),
        None => return Err(Error::Network("socket closed before hello".into())),
    };

    let interval = Duration::from_millis(hello.heartbeat_interval);
    let _ = signals
        .send(GatewaySignal::Connected { heartbeat_interval: interval })
        .await;

    let first = if session.resumable() {
        resume(
            token,
            session.id.as_deref().unwrap_or_default(),
            session.sequence.unwrap_or(0),
        )
    } else {
        identify(token)
    };
    write
        .send(WsMessage::Text(first.to_string().into()))
        .await
        .map_err(|e| Error::Network(e.to_string()))?;

    let mut heartbeat_timer = tokio::time::interval(interval);
    heartbeat_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut awaiting_ack = false;
    let mut last_heartbeat = std::time::Instant::now();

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
                write
                    .send(WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?;
                awaiting_ack = true;
                last_heartbeat = std::time::Instant::now();
            }

            frame = read.next() => {
                let frame = match frame {
                    Some(Ok(WsMessage::Text(text))) => text,
                    Some(Ok(WsMessage::Ping(payload))) => {
                        write.send(WsMessage::Pong(payload)).await
                            .map_err(|e| Error::Network(e.to_string()))?;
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
                        let _ = signals
                            .send(GatewaySignal::Latency(last_heartbeat.elapsed()))
                            .await;
                    }
                    op::HEARTBEAT => {
                        write
                            .send(WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                            .await
                            .map_err(|e| Error::Network(e.to_string()))?;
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
                                let _ = signals
                                    .send(GatewaySignal::Identified { session_id: id })
                                    .await;
                            }
                        } else if name == "RESUMED" {
                            if let Some(id) = session.id.clone() {
                                let _ = signals
                                    .send(GatewaySignal::Resumed { session_id: id })
                                    .await;
                            }
                        }
                        let _ = signals
                            .send(GatewaySignal::Dispatch {
                                name,
                                body: frame.d,
                                sequence: session.sequence.unwrap_or(0),
                            })
                            .await;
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
        let payload = identify("token-here");
        assert_eq!(payload["d"]["intents"].as_u64().unwrap(), INTENTS);
        assert_eq!(payload["op"].as_u64(), Some(2));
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
    fn backoff_grows_then_caps() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(2), Duration::from_secs(4));
        assert_eq!(backoff(9), Duration::from_secs(30));
    }
}
