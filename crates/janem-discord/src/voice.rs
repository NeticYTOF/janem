//! the voice socket: joining a channel, and the handshake that gets you a session.
//!
//! voice is a second connection. the main gateway only says which server and which
//! token to use, in two dispatches, and everything after that happens on its own
//! websocket with its own heartbeat and its own UDP port.
//!
//! what is here is the control plane: the payloads, the handshake, and the session
//! description that comes back with the encryption key. audio is the next layer and
//! is deliberately not in this file yet, because sending sound needs an opus codec
//! and a device, and a half wired audio path is worse than an honest silent join.

use serde_json::{json, Value};

pub mod noise;
pub mod packet;
#[cfg(feature = "camera")]
pub mod camera;
pub mod video;
#[cfg(feature = "audio")]
pub mod audio;
#[cfg(feature = "video")]
pub mod capture;
#[cfg(feature = "video")]
pub mod share;
/// the other direction of a share: datagrams back into pictures
pub mod watch;
/// the second connection a screen share runs on. the message shapes and the handshake
/// need nothing native, so they build everywhere; sending a picture is what needs the
/// video feature.
pub mod stream;
/// the shared encryption group of a call, or nothing in a build without dave
#[cfg(feature = "dave")]
pub type DaveSlot = std::sync::Arc<tokio::sync::Mutex<dave::Dave>>;
#[cfg(not(feature = "dave"))]
pub type DaveSlot = ();
#[cfg(feature = "dave")]
pub mod dave;
#[cfg(test)]
mod pretend;
#[cfg(feature = "audio")]
pub mod receive;
#[cfg(feature = "audio")]
pub mod sender;

/// where a voice connection is
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceState {
    /// not in a voice channel
    Idle,
    /// asked the gateway to put us in a channel
    Requesting,
    /// the gateway answered, and the voice socket is being opened
    Connecting,
    /// the socket is open and the handshake is going
    Handshaking,
    /// a session exists: the key is known and sound could flow
    Ready {
        /// the ssrc this connection speaks as
        ssrc: u32,
        /// the encryption mode discord picked
        mode: String,
        /// whether this build can actually carry sound. a build without the audio
        /// feature keeps the call up and sends nothing, and a screen that says
        /// "mic open" over that is the worst kind of wrong
        sound: bool,
    },
    /// it ended, in words
    Closed(String),
    /// the connection went and the call did not, so it is worth coming back to
    Lost(String),
}

/// the two dispatches that carry a voice server, as they arrive on the main gateway
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceTicket {
    /// the voice server host, without a scheme
    pub endpoint: String,
    /// the token for the voice socket
    pub token: String,
    /// the voice session id from the state update
    pub session_id: String,
    /// which guild this belongs to
    pub guild_id: String,
    /// which channel
    pub channel_id: String,
}

impl VoiceTicket {
    /// is there enough here to open the socket
    pub fn complete(&self) -> bool {
        !self.endpoint.is_empty() && !self.token.is_empty() && !self.session_id.is_empty()
    }

    /// what the voice server knows the call by: the server it is in, or the conversation
    /// when it is in none
    pub fn server(&self) -> &str {
        if self.guild_id.is_empty() { &self.channel_id } else { &self.guild_id }
    }

    /// what the people in the call share their keys under, which is the channel wherever it
    /// is. under any other number the keys that are sent here are refused
    pub fn key_group(&self) -> u64 {
        self.channel_id.parse().unwrap_or(0)
    }

    /// the url to open, with the version discord wants
    pub fn url(&self) -> String {
        let endpoint = self.endpoint.trim_end_matches('/');
        // a pretend server on this machine has no certificate
        #[cfg(test)]
        if endpoint.starts_with("127.0.0.1:") {
            return format!("ws://{endpoint}/?v=8");
        }
        format!("wss://{endpoint}/?v=8")
    }
}

/// ask the gateway to put us in a voice channel, or take us out with `channel: None`
///
/// this is opcode 4 on the main socket. discord answers with a state update for us
/// and a server update carrying the token, which is why joining is two messages and
/// not one call.
pub fn join(
    guild_id: Option<&str>,
    channel_id: Option<&str>,
    self_mute: bool,
    self_deaf: bool,
) -> Value {
    json!({
        "op": 4,
        "d": {
            "guild_id": guild_id,
            "channel_id": channel_id,
            "self_mute": self_mute,
            "self_deaf": self_deaf,
        }
    })
}

/// opcodes on the voice socket
pub mod op {
    /// identify, the first thing sent
    pub const IDENTIFY: u8 = 0;
    /// choose a protocol and a mode
    pub const SELECT_PROTOCOL: u8 = 1;
    /// the server's first frame
    pub const READY: u8 = 2;
    /// heartbeat
    pub const HEARTBEAT: u8 = 3;
    /// the key, and the mode that was chosen
    pub const SESSION_DESCRIPTION: u8 = 4;
    /// someone started or stopped talking
    pub const SPEAKING: u8 = 5;
    /// heartbeat acknowledged
    pub const HEARTBEAT_ACK: u8 = 6;
    /// resume a dropped voice session
    pub const RESUME: u8 = 7;
    /// the server's hello, with the heartbeat interval
    pub const HELLO: u8 = 8;
    /// a client joined or left, which is how end to end encryption is set up
    pub const CLIENTS_CONNECT: u8 = 11;
    /// a client left
    pub const CLIENTS_DISCONNECT: u8 = 13;
    /// which ssrc carries video, and what the picture is worth sending
    pub const VIDEO: u8 = 12;
    /// how good the pictures should be that this client is sent
    pub const SINK_WANTS: u8 = 15;
}

/// the newest call encryption this build speaks, and none in a build without it
#[cfg(feature = "dave")]
pub const DAVE_VERSION: u16 = dave::VERSION;
#[cfg(not(feature = "dave"))]
pub const DAVE_VERSION: u16 = 0;

/// the identify payload for the voice socket
pub fn identify(server_id: &str, user_id: &str, session_id: &str, token: &str) -> Value {
    json!({
        "op": op::IDENTIFY,
        "d": {
            "server_id": server_id,
            "user_id": user_id,
            "session_id": session_id,
            "token": token,
            "video": false,
            // the highest dave version this client speaks, so the server knows what it
            // can be handed in a call
            "max_dave_protocol_version": DAVE_VERSION,
        }
    })
}

/// the protocol selection, once ip discovery has told us where we are
///
/// the mode is the one discord says every client has to support
pub fn select_protocol(address: &str, port: u16) -> Value {
    json!({
        "op": op::SELECT_PROTOCOL,
        "d": {
            "protocol": "udp",
            "data": { "address": address, "port": port, "mode": packet::MODE },
        }
    })
}

/// one heartbeat on a call's socket, with the last numbered frame that was heard. nothing
/// was heard yet when that is below zero
pub fn heartbeat_heard(nonce: u64, heard: i64) -> Value {
    json!({ "op": op::HEARTBEAT, "d": { "t": nonce, "seq_ack": heard } })
}

/// why the voice server closed a call, in words where there are any
pub fn why_closed(code: u16) -> String {
    match code {
        4006 | 4009 => "the voice session is over, join again".to_owned(),
        4014 => "you were taken out of the call".to_owned(),
        4017 if DAVE_VERSION == 0 => {
            "calls are encrypted and this build cannot be in one, build it with the audio feature".to_owned()
        }
        4017 => "the voice server wants an encryption this version does not have".to_owned(),
        4022 => "the call is over".to_owned(),
        code => format!("the voice server closed the call ({code})"),
    }
}

/// the same, and whether the call is still there to come back to
fn closed(code: u16) -> VoiceState {
    let why = why_closed(code);
    // under four thousand is the connection's own trouble. after that they are discord's: a
    // session that ran out, and a server that fell over. the rest are meant
    if code < 4000 || matches!(code, 4006 | 4009 | 4015) { VoiceState::Lost(why) } else { VoiceState::Closed(why) }
}

/// say whether we are talking, for the ring around the avatar
pub fn speaking(ssrc: u32, talking: bool) -> Value {
    json!({ "op": op::SPEAKING, "d": { "speaking": if talking { 1 } else { 0 }, "delay": 0, "ssrc": ssrc } })
}

/// read the voice state update: our own session id, which the voice socket needs
pub fn session_from_state(body: &Value) -> Option<String> {
    // a state update without a user is not one, and without a session there is
    // nothing the voice socket can identify with
    body.get("user_id").and_then(Value::as_str)?;
    body.get("session_id").and_then(Value::as_str).map(str::to_owned)
}

/// read the voice server update: where to connect, and with what token
pub fn server_from_update(body: &Value) -> Option<(String, String)> {
    let endpoint = body.get("endpoint").and_then(Value::as_str)?.to_owned();
    let token = body.get("token").and_then(Value::as_str)?.to_owned();
    Some((endpoint, token))
}

/// what the server's ready frame says
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ready {
    /// the ssrc we speak as
    pub ssrc: u32,
    /// the udp port to punch through
    pub port: u16,
    /// the address to punch through
    pub address: String,
    /// the modes the server will take
    pub modes: Vec<String>,
}

/// read the ready frame
pub fn ready_from(body: &Value) -> Option<Ready> {
    let data = body.get("d")?;
    Some(Ready {
        ssrc: data.get("ssrc").and_then(Value::as_u64).unwrap_or(0) as u32,
        port: data.get("port").and_then(Value::as_u64).unwrap_or(0) as u16,
        address: data.get("ip").and_then(Value::as_str).unwrap_or_default().to_owned(),
        modes: data
            .get("modes")
            .and_then(Value::as_array)
            .map(|modes| {
                modes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// what the session description says
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// the mode that was chosen
    pub mode: String,
    /// the key, as bytes
    pub key: Vec<u8>,
    /// the end to end encryption protocol version, when there is one
    pub dave_version: u16,
}

/// read the session description, which carries the key sound is encrypted with
pub fn session_from(body: &Value) -> Option<Session> {
    let data = body.get("d")?;
    let mode = data.get("mode").and_then(Value::as_str).unwrap_or_default().to_owned();
    let key = data
        .get("secret_key")
        .and_then(Value::as_array)
        .map(|key| {
            key.iter()
                .filter_map(Value::as_u64)
                .map(|byte| byte as u8)
                .collect()
        })
        .unwrap_or_default();
    Some(Session {
        mode,
        key,
        dave_version: data
            .get("dave_protocol_version")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u16,
    })
}

/// the heartbeat interval from the voice hello
pub fn hello_interval(body: &Value) -> Option<u64> {
    body.get("d")?.get("heartbeat_interval")?.as_u64()
}


/// the packet that asks the voice server what address it sees us coming from
///
/// voice is udp, and the server will not accept sound until it knows which address
/// and port to send to. this is the question: a fixed header, our ssrc, and a blank
/// space the answer fills in. 74 bytes, exactly.
pub fn ip_discovery_packet(ssrc: u32) -> [u8; 74] {
    let mut packet = [0u8; 74];
    packet[0..2].copy_from_slice(&0x0001u16.to_be_bytes());
    packet[2..4].copy_from_slice(&70u16.to_be_bytes());
    packet[4..8].copy_from_slice(&ssrc.to_be_bytes());
    packet
}

/// read the answer: the address the server sees, and the port it will send to
pub fn parse_ip_discovery(response: &[u8]) -> Option<(String, u16)> {
    if response.len() < 74 {
        return None;
    }
    let address = &response[8..72];
    let end = address.iter().position(|byte| *byte == 0).unwrap_or(address.len());
    let address = std::str::from_utf8(&address[..end]).ok()?.to_owned();
    let port = u16::from_be_bytes([response[72], response[73]]);
    if address.is_empty() || port == 0 {
        return None;
    }
    Some((address, port))
}

/// how long the control plane gets before a join is called a failure
///
/// a voice socket that goes quiet mid-handshake leaves the status line saying
/// "handshaking" for the rest of the session, which is worse than saying the join
/// failed and letting the person try again
pub const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// how long the gateway gets to answer a join with a session and a server
///
/// the handshake cannot start until discord says where the voice server is, so a join
/// that is never answered sits at "asking to join" with nothing to time out on
pub const JOIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// open the voice socket, handshake, and come back with a session
///
/// everything the handshake does happens inside one deadline: the tcp connect, the
/// hello, the identify, the udp question and the key. the udp step keeps its own
/// shorter deadline inside this one, because a datagram that never comes back is a
/// different silence than a socket that never answered at all
pub async fn connect(
    ticket: &VoiceTicket,
    user_id: &str,
    signals: tokio::sync::mpsc::Sender<VoiceState>,
    callers: CallersHandle,
) -> Result<VoiceConnection, crate::error::Error> {
    match tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        handshake(ticket.url(), ticket, user_id, signals, callers),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(crate::error::Error::Network(format!(
            "the voice server did not answer in {}s",
            HANDSHAKE_TIMEOUT.as_secs()
        ))),
    }
}

/// the handshake itself: hello, identify, the udp question, the protocol selection, and
/// the description that carries the key
///
/// what comes back is everything audio would need, and nothing here plays or captures
/// sound
async fn handshake(
    url: String,
    ticket: &VoiceTicket,
    user_id: &str,
    signals: tokio::sync::mpsc::Sender<VoiceState>,
    callers: CallersHandle,
) -> Result<VoiceConnection, crate::error::Error> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let _ = signals.send(VoiceState::Connecting).await;
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| crate::error::Error::Network(format!("voice connect: {e}")))?;
    let (mut write, mut read) = ws.split();

    // what comes in between is about who is in the call and how it is encrypted, and is
    // looked at once there is something to look at it with
    let mut early = Vec::new();

    // hello first, so the interval is known before anything else is sent
    let interval = wait_for(&mut read, &mut early, "hello", hello_interval).await?;

    let _ = signals.send(VoiceState::Handshaking).await;
    write
        .send(Message::Text(
            identify(
                ticket.server(),
                user_id,
                ticket.session_id.as_str(),
                ticket.token.as_str(),
            )
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| crate::error::Error::Network(e.to_string()))?;

    // ready carries the ssrc and the udp port to ask
    let is = |body: &Value, step: u8| body.get("op").and_then(Value::as_u64) == Some(step as u64);
    let ready = |body: &Value| ready_from(body).filter(|_| is(body, op::READY));
    let ready = wait_for(&mut read, &mut early, "ready", ready).await?;

    // the udp question: what address does the server see us on
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| crate::error::Error::Network(format!("voice udp: {e}")))?;
    let target = format!("{}:{}", ready.address, ready.port);
    socket
        .send_to(&ip_discovery_packet(ready.ssrc), &target)
        .await
        .map_err(|e| crate::error::Error::Network(format!("voice udp send: {e}")))?;
    let mut buffer = [0u8; 74];
    let (length, _) =
        tokio::time::timeout(std::time::Duration::from_secs(5), socket.recv_from(&mut buffer))
            .await
            .map_err(|_| crate::error::Error::Network("voice udp: no answer from the server".into()))?
            .map_err(|e| crate::error::Error::Network(format!("voice udp recv: {e}")))?;
    let (address, port) = parse_ip_discovery(&buffer[..length]).ok_or_else(|| {
        crate::error::Error::Protocol("voice udp: the answer was not an address".into())
    })?;

    write
        .send(Message::Text(select_protocol(&address, port).to_string().into()))
        .await
        .map_err(|e| crate::error::Error::Network(e.to_string()))?;

    // and the key
    let session = |body: &Value| session_from(body).filter(|_| is(body, op::SESSION_DESCRIPTION));
    let session = wait_for(&mut read, &mut early, "the key", session).await?;

    // refuse a mode we cannot seal here, before the call looks connected and then
    // turns out to be silent
    packet::check_mode(&session.mode)?;

    let _ = signals
        .send(VoiceState::Ready {
            ssrc: ready.ssrc,
            mode: session.mode.clone(),
            sound: cfg!(feature = "audio"),
        })
        .await;
    // the socket keeps a task of its own from here. heartbeats go out on the
    // interval the hello gave, and anything the call wants to say, the speaking flag
    // above all, goes through this channel instead of a second connection
    // encryption, when the server asked for it. a build without the dave feature keeps
    // the call and says it cannot carry encrypted sound instead of pretending.
    let dave = keys_for(&session, user_id, Some(ticket.key_group()))?;

    // who is who is kept for every call, encrypted or not. the handle comes from the
    // caller so the interface can reach the same map while the call is up.

    let (control, control_rx) = tokio::sync::mpsc::unbounded_channel();
    // the task that owns the socket from here reports back when the socket ends by
    // itself: a call whose socket closed still saying "connected" on screen is the
    // worst kind of quiet, and it is what a gateway reconnect under a live call leaves
    // behind
    let closing = signals.clone();
    let who_is_here = callers.clone();
    let keys = dave.clone();
    tokio::spawn(async move {
        if let Some(over) =
            control_loop(write, read, early, interval, control_rx, keys, who_is_here).await
        {
            let _ = closing.send(over).await;
        }
    });

    // the socket, the address and the key stay with the caller now. this is the
    // handle a sender needs, and dropping it would mean opening the whole handshake
    // again just to send a frame.
    Ok(VoiceConnection {
        key: session.key.clone(),
        session,
        socket: std::sync::Arc::new(socket),
        target,
        ssrc: ready.ssrc,
        sequencer: packet::Sequencer::new(),
        heartbeat: std::time::Duration::from_millis(interval),
        control,
        dave,
        callers,
    })
}

/// the group a call or a share is encrypted with, when the server wanted one
#[cfg(feature = "dave")]
fn keys_for(session: &Session, user_id: &str, group: Option<u64>) -> Result<Option<DaveSlot>, crate::error::Error> {
    if session.dave_version == 0 {
        return Ok(None);
    }
    let (Ok(user), Some(group)) = (user_id.parse(), group) else {
        return Err(crate::error::Error::Protocol("voice: there is nothing to name the keys after".into()));
    };
    let dave = dave::Dave::new(session.dave_version, user, group)?;
    Ok(Some(std::sync::Arc::new(tokio::sync::Mutex::new(dave))))
}

#[cfg(not(feature = "dave"))]
fn keys_for(_: &Session, _: &str, _: Option<u64>) -> Result<Option<DaveSlot>, crate::error::Error> {
    Ok(None)
}

/// read until the frame that is waited for, and keep the ones that come before it
async fn wait_for<R, T>(
    read: &mut R,
    early: &mut Vec<tokio_tungstenite::tungstenite::Message>,
    what: &str,
    wanted: impl Fn(&Value) -> Option<T>,
) -> Result<T, crate::error::Error>
where
    R: futures_util::Stream<
            Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;

    loop {
        let frame = read
            .next()
            .await
            .ok_or_else(|| crate::error::Error::Protocol(format!("voice closed before {what}")))?
            .map_err(|e| crate::error::Error::Network(e.to_string()))?;
        if let Message::Close(Some(why)) = &frame {
            return Err(crate::error::Error::Protocol(why_closed(why.code.into())));
        }
        if let Message::Text(text) = &frame {
            let body: Value = serde_json::from_str(text.as_str())
                .map_err(|e| crate::error::Error::Protocol(format!("voice frame: {e}")))?;
            if let Some(found) = wanted(&body) {
                return Ok(found);
            }
        }
        early.push(frame);
    }
}

/// a call that is ready to carry sound: the socket the server answered on, the
/// address to send to, the key the session description carried, the ssrc we speak
/// as, and the counter that numbers the frames.
pub struct VoiceConnection {
    /// what the session description said, kept so the caller can see the mode and
    /// whether discord wants end to end encryption
    pub session: Session,
    /// shared with the receiving side: the same socket carries sound both ways
    socket: std::sync::Arc<tokio::net::UdpSocket>,
    target: String,
    key: Vec<u8>,
    pub ssrc: u32,
    sequencer: packet::Sequencer,
    /// how often the voice socket wants a heartbeat, from the hello
    pub heartbeat: std::time::Duration,
    /// everything else the socket has to be told, sent to the task that owns it
    control: tokio::sync::mpsc::UnboundedSender<Value>,
    /// the group the call is encrypted with, when the server wanted one
    pub dave: Option<DaveSlot>,
    /// who is who in the call, and how loud each of them is
    pub callers: CallersHandle,
}

impl VoiceConnection {
    /// the socket, for a receiving side that has to read from it too
    pub fn socket_handle(&self) -> std::sync::Arc<tokio::net::UdpSocket> {
        self.socket.clone()
    }

    /// the key sound is sealed with, for the receiving side
    pub fn key_bytes(&self) -> Vec<u8> {
        self.key.clone()
    }

    /// the address sound goes to, for a status line that can be believed
    pub fn target(&self) -> &str {
        &self.target
    }

    /// tell the server whether he is talking, so the ring around his name is honest
    /// in everyone else's client
    pub fn speaking(&self, talking: bool) -> Result<(), crate::error::Error> {
        self.control.send(speaking(self.ssrc, talking)).map_err(|_| {
            crate::error::Error::Network("voice: the call has already ended".into())
        })
    }

    /// hold the call open without sending anything. a build without the audio
    /// feature does this: the socket stays up, the call stays joined, and the
    /// interface says voice has no sound yet instead of pretending
    pub async fn idle(self) {
        let _kept = self;
        std::future::pending::<()>().await;
    }

    /// seal one opus frame and put it on the wire. the numbers are returned because
    /// the speaking flag and any later retransmit work both need them.
    pub async fn send_frame(&mut self, frame: &[u8]) -> Result<(u16, u32), crate::error::Error> {
        let (sequence, timestamp) = self.sequencer.next(packet::FRAME_SAMPLES);

        // in an encrypted call the frame is sealed with the group key first, and the
        // packet around it is sealed again as it always was. until the exchange has
        // finished there is no group key, and plain sound in an encrypted call is the
        // one thing this must never send, so the frame waits.
        #[cfg(feature = "dave")]
        let frame = match &self.dave {
            Some(group) => {
                let mut group = group.lock().await;
                if !group.ready() {
                    return Ok((sequence, timestamp));
                }
                group.encrypt_opus(frame)?
            }
            None => frame.to_vec(),
        };
        #[cfg(not(feature = "dave"))]
        let frame = frame.to_vec();

        let count = self.sequencer.count();
        let bytes = packet::seal(&self.key, count, sequence, timestamp, self.ssrc, &frame)?;
        self.socket
            .send_to(&bytes, &self.target)
            .await
            .map_err(|e| crate::error::Error::Network(format!("voice udp send: {e}")))?;
        Ok((sequence, timestamp))
    }
}

#[cfg(test)]
mod socket_tests {
    use super::*;

    #[test]
    fn the_ip_question_is_seventy_four_bytes_with_our_ssrc_in_it() {
        let packet = ip_discovery_packet(1234);
        assert_eq!(packet.len(), 74);
        assert_eq!(&packet[0..2], &[0, 1]);
        assert_eq!(&packet[2..4], &[0, 70]);
        assert_eq!(&packet[4..8], &1234u32.to_be_bytes());
        assert!(packet[8..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn the_answer_is_read_back_as_an_address_and_a_port() {
        let mut response = [0u8; 74];
        response[0..2].copy_from_slice(&[0, 2]);
        let address = b"203.0.113.5";
        response[8..8 + address.len()].copy_from_slice(address);
        response[72..74].copy_from_slice(&50000u16.to_be_bytes());
        assert_eq!(parse_ip_discovery(&response), Some(("203.0.113.5".to_owned(), 50000)));
    }

    #[test]
    fn a_short_or_empty_answer_is_not_an_address() {
        assert!(parse_ip_discovery(&[0u8; 10]).is_none());
        assert!(parse_ip_discovery(&[0u8; 74]).is_none());
    }

    #[cfg(feature = "dave")]
    #[tokio::test]
    async fn a_package_that_could_not_be_made_says_what_it_costs() {
        use futures_util::sink::drain;
        use tokio_tungstenite::tungstenite::Message;

        // the error is not fatal: the call stays up and the status line goes on saying it is
        // waiting, so this sentence is the only thing that would say why
        let mut write = drain::<Message>();
        let said = publish_key_package(&mut write, Err(crate::error::Error::Protocol("no key".into())))
            .await
            .expect("a package that cannot be made is not the end of the call");
        let said = said.expect("there is something to say");
        assert!(said.contains("no key"), "{said}");
        assert!(said.contains("will not carry sound"), "the line names the consequence: {said}");

        // and a package that could be made goes out rather than being talked about
        let mut write = drain::<Message>();
        assert_eq!(publish_key_package(&mut write, Ok(vec![1, 2, 3])).await, Ok(None));
    }

    #[cfg(feature = "dave")]
    #[tokio::test]
    async fn the_frames_that_came_with_the_handshake_are_handled_before_the_package_is_made() {
        use futures_util::stream;
        use tokio_tungstenite::tungstenite::Message;
        type Said = Result<Message, tokio_tungstenite::tungstenite::Error>;

        // the server's external sender package arrives with the handshake, so it is in the
        // buffer the control loop starts with. a transition stands in for it here, because the
        // loop answers every one of those whatever the group makes of the bytes
        let early = vec![Message::Text(
            serde_json::json!({ "op": 21, "d": { "transition_id": 7, "protocol_version": 1 } })
                .to_string()
                .into(),
        )];
        let written: std::sync::Arc<std::sync::Mutex<Vec<Message>>> = Default::default();
        let seen = written.clone();
        let write = futures_util::sink::unfold((), move |(), message: Message| {
            let seen = seen.clone();
            async move {
                seen.lock().expect("the frames that were written").push(message);
                Ok::<(), tokio_tungstenite::tungstenite::Error>(())
            }
        });
        let (_keep, control) = tokio::sync::mpsc::unbounded_channel();
        let dave = Some(std::sync::Arc::new(tokio::sync::Mutex::new(
            dave::Dave::new(1, 42, 99).expect("a session starts"),
        )));
        // the loop holds the call up, so it is given a deadline rather than an end
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            control_loop(write, stream::pending::<Said>(), early, 1000, control, dave, Default::default()),
        )
        .await;

        let written = written.lock().expect("the frames that were written");
        let first = written.first().expect("something was written");
        assert!(
            matches!(first, Message::Text(_)),
            "the answer to a frame that came with the handshake goes out before the key package"
        );
        assert!(
            written
                .iter()
                .any(|frame| matches!(frame, Message::Binary(bytes) if bytes.first() == Some(&(dave::op::KEY_PACKAGE as u8)))),
            "and the key package still goes out"
        );
    }
}

/// the task that owns the voice socket once the handshake is done: it beats on the
/// interval the hello gave, sends whatever the call asks it to send, and ends when
/// the socket closes or the call drops its handle. keeping it here means the socket
/// type never has to appear in a public struct.
async fn control_loop<W, R>(
    mut write: W,
    mut read: R,
    early: Vec<tokio_tungstenite::tungstenite::Message>,
    interval_ms: u64,
    mut control: tokio::sync::mpsc::UnboundedReceiver<Value>,
    dave: Option<DaveSlot>,
    callers: CallersHandle,
) -> Option<VoiceState>
where
    W: futures_util::Sink<tokio_tungstenite::tungstenite::Message> + Unpin,
    R: futures_util::Stream<
            Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let mut beat = tokio::time::interval(std::time::Duration::from_millis(interval_ms.max(1)));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // the first tick of a fresh interval is immediate, and the hello has already
    // arrived, so the first real beat waits its turn
    beat.tick().await;
    let mut nonce = 0u64;
    let mut heard = -1i64;
    // the last beat that was answered. a network that was changed for another does not close
    // anything, and the answers staying away is all there is to tell by
    let mut answered = None;
    let lost = |why: &str| Some(VoiceState::Lost(why.to_owned()));
    let quiet = || lost("the voice socket went quiet");

    // the frames that came in before the key was handed over are handled first. the server's
    // external sender package arrives on this socket and a key package is signed against it
    // (see dave.rs), so a package made before it would be made against nothing
    for frame in early {
        for reply in handle_frame(&frame, &mut heard, &dave, &callers).await {
            if write.send(reply).await.is_err() {
                return quiet();
            }
        }
    }
    // nobody can be let into the group before they have said who they are
    #[cfg(feature = "dave")]
    if let Some(group) = &dave {
        let package = group.lock().await.key_package();
        match publish_key_package(&mut write, package).await {
            Ok(Some(said)) => tracing::warn!("{said}"),
            Ok(None) => {}
            Err(()) => return quiet(),
        }
    }
    loop {
        tokio::select! {
            wanted = control.recv() => {
                // the handle going away is the call being left on purpose, which is not
                // something to report as a failure
                let Some(message) = wanted else { return None };
                if write.send(Message::Text(message.to_string().into())).await.is_err() {
                    return quiet();
                }
            }
            _ = beat.tick() => {
                if answered.is_some_and(|last| nonce >= last + 2) {
                    return lost("the voice server stopped answering");
                }
                nonce += 1;
                if write.send(Message::Text(heartbeat_heard(nonce, heard).to_string().into())).await.is_err() {
                    return quiet();
                }
            }
            frame = read.next() => {
                match frame {
                    Some(Ok(Message::Close(Some(why)))) => return Some(closed(why.code.into())),
                    Some(Ok(Message::Close(None))) | None => {
                        return lost("the voice socket closed");
                    }
                    Some(Err(_)) => return lost("the voice socket failed"),
                    // every frame that matters is answered in one place: who is in the
                    // call, and every encryption step the server asks for
                    Some(Ok(frame)) => {
                        if is_answer(&frame) {
                            answered = Some(nonce);
                        }
                        for reply in handle_frame(&frame, &mut heard, &dave, &callers).await {
                            if write.send(reply).await.is_err() {
                                return quiet();
                            }
                        }
                    }
                }
            }
        }
    }
}

/// publish the key package the group needs before it can let this client in
///
/// a package that cannot be made is not the end of the call: the call stays up and the status
/// line goes on saying it is waiting for the key exchange. what it must not be is silent,
/// because a call that never publishes a package never joins the group and never carries
/// sound, and then that status line is the only thing anybody would have to go on. so an
/// error comes back as the sentence to log, and a package that went out comes back as nothing
/// to say. `Err` is the socket being gone, which is the call ending.
#[cfg(feature = "dave")]
async fn publish_key_package<W>(
    write: &mut W,
    package: Result<Vec<u8>, crate::error::Error>,
) -> Result<Option<String>, ()>
where
    W: futures_util::Sink<tokio_tungstenite::tungstenite::Message> + Unpin,
{
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let package = match package {
        Ok(package) => package,
        Err(error) => {
            return Ok(Some(format!(
                "voice: no key package could be made, so this call cannot join the group and will not carry sound: {error}"
            )))
        }
    };
    write
        .send(Message::Binary(dave::key_package_message(&package).into()))
        .await
        .map_err(|_| ())?;
    Ok(None)
}

/// whether this is the server saying that it heard a heartbeat
fn is_answer(frame: &tokio_tungstenite::tungstenite::Message) -> bool {
    let tokio_tungstenite::tungstenite::Message::Text(text) = frame else { return false };
    let body = serde_json::from_str::<Value>(text.as_str()).unwrap_or_default();
    body["op"].as_u64() == Some(op::HEARTBEAT_ACK.into())
}

/// everything a voice frame can mean to this client: who is in the call, and the
/// encryption steps. gives back what the server expects in return, and keeps count of the
/// last numbered frame, which the heartbeat tells the server
async fn handle_frame(
    frame: &tokio_tungstenite::tungstenite::Message,
    heard: &mut i64,
    dave: &Option<DaveSlot>,
    callers: &CallersHandle,
) -> Vec<tokio_tungstenite::tungstenite::Message> {
    use tokio_tungstenite::tungstenite::Message;

    let body: Value = match frame {
        Message::Text(text) => match serde_json::from_str(text.as_str()) {
            Ok(body) => body,
            Err(_) => return Vec::new(),
        },
        Message::Binary(bytes) => {
            if let Some(number) = bytes.first_chunk::<2>() {
                *heard = i64::from(u16::from_be_bytes(*number));
            }
            #[cfg(feature = "dave")]
            if let Some(group) = dave
                && let Some((_, Some(step))) = dave::parse_binary(bytes)
            {
                return dave_step(group, step).await;
            }
            return Vec::new();
        }
        _ => return Vec::new(),
    };
    if let Some(number) = body.get("seq").and_then(Value::as_i64) {
        *heard = number;
    }

    // who is who, which every call needs whether or not it is encrypted
    if let Some(who) = who_is_who(&body)
        && let Ok(mut callers) = callers.lock()
    {
        match who {
            Who::Heard { ssrc, user_id } => callers.heard(ssrc, user_id),
            Who::Left { user_id } => callers.left(user_id),
        }
    }

    #[cfg(feature = "dave")]
    if let Some(group) = dave
        && let Some(step) = dave::parse_op(&body)
    {
        return dave_step(group, step).await;
    }
    #[cfg(not(feature = "dave"))]
    let _ = dave;

    Vec::new()
}

/// one encryption step, answered with what the server expects back
#[cfg(feature = "dave")]
async fn dave_step(
    group: &DaveSlot,
    step: dave::Op,
) -> Vec<tokio_tungstenite::tungstenite::Message> {
    use crate::voice::dave::{self, Dave, Op};
    use tokio_tungstenite::tungstenite::Message;

    fn package(dave: &mut Dave) -> Vec<Message> {
        let package = dave.key_package().map(|package| Message::Binary(dave::key_package_message(&package).into()));
        package.into_iter().collect()
    }
    // the group moved on, and the new keys are used when everybody says they are ready. a
    // transition without a number is the first one, which nobody waits for
    fn moved(dave: &mut Dave, transition_id: u16, version: u16) -> Vec<Message> {
        if let Err(error) = dave.prepare_transition(transition_id, version) {
            tracing::warn!("{error}");
        }
        let ready = Message::Text(dave::ready_message(transition_id).to_string().into());
        if transition_id == 0 { Vec::new() } else { vec![ready] }
    }
    // what cannot be read is said so, and this side begins again and is let in again
    fn lost(dave: &mut Dave, transition_id: u16, error: crate::error::Error) -> Vec<Message> {
        tracing::warn!("{error}");
        let mut out = vec![Message::Text(dave::invalid_message(transition_id).to_string().into())];
        if dave.reinit(dave.version()).is_ok() {
            out.extend(package(dave));
        }
        out
    }

    let mut dave = group.lock().await;
    let dave = &mut *dave;
    match step {
        // who may put people in the group and take them out, which is the server
        Op::ExternalSender(sender) => {
            if let Err(error) = dave.external_sender(&sender) {
                tracing::warn!("{error}");
            }
            Vec::new()
        }
        Op::Proposals { operation, proposals } => match dave.proposals(operation, &proposals) {
            Ok(Some((commit, welcome))) => {
                vec![Message::Binary(dave::commit_welcome_message(&commit, welcome.as_deref()).into())]
            }
            Ok(None) => Vec::new(),
            Err(error) => {
                tracing::warn!("{error}");
                Vec::new()
            }
        },
        Op::Commit { transition_id, commit } => match dave.commit(&commit) {
            Ok(true) => moved(dave, transition_id, dave.version()),
            // about a group this side is not in yet
            Ok(false) => Vec::new(),
            Err(error) => lost(dave, transition_id, error),
        },
        Op::Welcome { transition_id, welcome } => match dave.welcome(&welcome) {
            Ok(()) => moved(dave, transition_id, dave.version()),
            Err(error) => lost(dave, transition_id, error),
        },
        // the first epoch is a group that is made anew, and everybody has to be let in again
        Op::PrepareEpoch { epoch, protocol_version } => {
            if epoch == 1 && dave.reinit(protocol_version).is_ok() { package(dave) } else { Vec::new() }
        }
        Op::PrepareTransition { transition_id, protocol_version } => {
            moved(dave, transition_id, protocol_version)
        }
        Op::ExecuteTransition { transition_id } => {
            if let Err(error) = dave.execute_transition(transition_id) {
                tracing::warn!("{error}");
            }
            Vec::new()
        }
        // who is who: the server names the person and the stream they speak on, which is
        // what the receiving side needs before it can open a frame
        Op::Speaking { ssrc, user_id } => {
            dave.add_clients(&[crate::voice::dave::Client { user_id, ssrc }]);
            Vec::new()
        }
        Op::Clients { user_ids } => {
            dave.expect_users(&user_ids);
            Vec::new()
        }
        Op::ClientLeft { user_id } => {
            dave.remove_client(user_id);
            Vec::new()
        }
    }
}


/// who is who in a call, and what the person watching wants done with them.
///
/// the streams come from the server's speaking message, which names the person and
/// the stream in one frame. the settings are local: a mute and a gain per person,
/// which is the thing a call without them cannot do, because one loud person makes
/// everyone else inaudible.
#[derive(Debug, Default)]
pub struct Callers {
    streams: std::collections::HashMap<u32, u64>,
    settings: std::collections::HashMap<u64, Person>,
}

/// what one person in the call sounds like to us
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person {
    pub muted: bool,
    /// volume in percent, so 100 is as sent and 0 is silence
    pub gain: u8,
}

impl Default for Person {
    fn default() -> Self {
        Self { muted: false, gain: 100 }
    }
}

impl Callers {
    pub fn new() -> Self {
        Self::default()
    }

    /// the server said who is speaking on which stream
    pub fn heard(&mut self, ssrc: u32, user_id: u64) {
        self.streams.insert(ssrc, user_id);
    }

    pub fn left(&mut self, user_id: u64) {
        // the stream goes with them and what this account set for them does not: a blip is not
        // somebody new, and coming back at a hundred percent, unmuted, in the middle of a call
        // they had been turned down in reads as the app being wrong. the whole of this is let go
        // when the call ends, which is when the handle is dropped
        self.streams.retain(|_, known| *known != user_id);
    }

    pub fn user_for(&self, ssrc: u32) -> Option<u64> {
        self.streams.get(&ssrc).copied()
    }

    pub fn known(&self) -> usize {
        self.streams.len()
    }

    pub fn mute(&mut self, user_id: u64, muted: bool) {
        self.settings.entry(user_id).or_default().muted = muted;
    }

    pub fn set_gain(&mut self, user_id: u64, gain: u8) {
        self.settings.entry(user_id).or_default().gain = gain.min(200);
    }

    /// nudge the volume up or down by ten, which is what a key press does
    pub fn louder(&mut self, user_id: u64, up: bool) {
        let current = self.settings.entry(user_id).or_default().gain;
        let next = if up { current.saturating_add(10) } else { current.saturating_sub(10) };
        self.settings.entry(user_id).or_default().gain = next.min(200);
    }

    pub fn person(&self, user_id: u64) -> Person {
        self.settings.get(&user_id).copied().unwrap_or_default()
    }

    /// the sound as this person should be heard: muted is silence, and the gain is
    /// applied with saturation so a loud voice cannot wrap around into a crackle
    pub fn shape(&self, user_id: u64, samples: &mut [i16]) {
        let person = self.person(user_id);
        if person.muted {
            samples.fill(0);
            return;
        }
        if person.gain == 100 {
            return;
        }
        for sample in samples.iter_mut() {
            let scaled = (*sample as i32) * (person.gain as i32) / 100;
            *sample = scaled.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
    }
}

/// the shared handle a call uses for who is who
pub type CallersHandle = std::sync::Arc<std::sync::Mutex<Callers>>;

/// one frame from the voice socket that says something about who is in the call
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Heard { ssrc: u32, user_id: u64 },
    Left { user_id: u64 },
}

fn snowflake(data: &Value, field: &str) -> Option<u64> {
    match data.get(field)? {
        Value::String(text) => text.parse().ok(),
        other => other.as_u64(),
    }
}

/// read the frames that say who is in the call. this runs in every call, encrypted or
/// not, because a mute per person is useful in a call that has no encryption at all.
pub fn who_is_who(body: &Value) -> Option<Who> {
    let opcode = body.get("op").and_then(Value::as_u64)?;
    let data = body.get("d")?;
    match opcode {
        // the server's version of speaking carries a user; the client's version about
        // itself carries none, and must not be read as somebody else
        5 => Some(Who::Heard {
            ssrc: data.get("ssrc")?.as_u64()? as u32,
            user_id: snowflake(data, "user_id")?,
        }),
        // somebody's picture, which is on a stream of its own. none is one that was put away
        12 => Some(Who::Heard {
            ssrc: data.get("video_ssrc")?.as_u64().filter(|ssrc| *ssrc != 0)? as u32,
            user_id: snowflake(data, "user_id")?,
        }),
        13 => Some(Who::Left { user_id: snowflake(data, "user_id")? }),
        _ => None,
    }
}


/// one person sitting in a voice channel, as the gateway announces them
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceMember {
    /// who
    pub user_id: String,
    /// what to call them, from the member the state carries when it has one
    pub name: String,
    /// which channel, empty when they left voice altogether
    pub channel_id: String,
    /// muted on their end
    pub self_mute: bool,
    /// deafened on their end
    pub self_deaf: bool,
    /// sharing their screen
    pub self_stream: bool,
    /// with their camera on
    pub self_video: bool,
    /// and what the server does to them
    pub hush: crate::model::Hush,
}

/// read a voice state dispatch. a state with no channel is somebody leaving voice, and
/// that is how the list is kept honest rather than growing forever.
pub fn member_from_state(body: &Value) -> Option<VoiceMember> {
    // a guild voice state carries the member, so the name comes with it rather than
    // needing a second lookup
    let member = body.get("member");
    let user = member.and_then(|member| member.get("user"));
    let name = member
        .and_then(|member| member.get("nick").and_then(Value::as_str))
        .or_else(|| user.and_then(|user| user.get("global_name").and_then(Value::as_str)))
        .or_else(|| user.and_then(|user| user.get("username").and_then(Value::as_str)))
        .unwrap_or_default()
        .to_owned();

    Some(VoiceMember {
        user_id: body.get("user_id")?.as_str()?.to_owned(),
        name,
        channel_id: body
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        self_mute: body.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
        self_deaf: body.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
        self_stream: body.get("self_stream").and_then(Value::as_bool).unwrap_or(false),
        self_video: body.get("self_video").and_then(Value::as_bool).unwrap_or(false),
        hush: serde::Deserialize::deserialize(body).unwrap_or_default(),
    })
}


/// the stream key discord uses to name a share: server, channel and the person sharing. a
/// call between people is in no server, which is an empty one here
pub fn stream_key(guild_id: &str, channel_id: &str, user_id: &str) -> String {
    if guild_id.is_empty() {
        return format!("call:{channel_id}:{user_id}");
    }
    format!("guild:{guild_id}:{channel_id}:{user_id}")
}

/// ask to start sharing. the gateway answers with a server and a token, and the share
/// runs on a second voice connection of its own.
pub fn stream_create(guild_id: &str, channel_id: &str) -> Value {
    if guild_id.is_empty() {
        return json!({
            "op": 18,
            "d": { "type": "call", "channel_id": channel_id, "preferred_region": null }
        });
    }
    json!({
        "op": 18,
        "d": {
            "type": "guild",
            "guild_id": guild_id,
            "channel_id": channel_id,
            "preferred_region": null,
        }
    })
}

/// stop sharing
pub fn stream_delete(guild_id: &str, channel_id: &str, user_id: &str) -> Value {
    stream_leave(&stream_key(guild_id, channel_id, user_id))
}

/// be done with a share by its key: one's own is over then, and somebody else's is only left
pub fn stream_leave(key: &str) -> Value {
    json!({ "op": 19, "d": { "stream_key": key } })
}

/// ask to watch somebody's share. what comes back is what starting one brings
pub fn stream_watch(key: &str) -> Value {
    json!({ "op": 20, "d": { "stream_key": key } })
}

/// how this client is in the call it is in: whether its microphone is shut, and whether it is
/// sending video
pub fn voice_state(guild_id: &str, channel_id: &str, muted: bool, video: bool) -> Value {
    json!({
        "op": 4,
        "d": {
            "guild_id": Some(guild_id).filter(|guild| !guild.is_empty()),
            "channel_id": channel_id,
            "self_mute": muted,
            "self_deaf": false,
            "self_video": video,
        }
    })
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn a_voice_socket_that_closes_says_so() {
        use futures_util::stream;
        let callers: CallersHandle = std::sync::Arc::new(std::sync::Mutex::new(Callers::new()));
        let (_keep, control) = tokio::sync::mpsc::unbounded_channel();
        let read = stream::iter(vec![Ok::<_, tokio_tungstenite::tungstenite::Error>(
            tokio_tungstenite::tungstenite::Message::Close(None),
        )]);
        let write = futures_util::sink::drain::<tokio_tungstenite::tungstenite::Message>();
        let reason = control_loop(write, read, Vec::new(), 1000, control, None, callers).await;
        assert_eq!(reason, Some(VoiceState::Lost("the voice socket closed".to_owned())));
    }

    #[tokio::test]
    async fn a_voice_server_that_stopped_answering_is_a_call_that_was_lost() {
        use futures_util::{StreamExt, stream};
        type Said = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>;
        let (_keep, control) = tokio::sync::mpsc::unbounded_channel();
        // it answers for a while, and then the network is another one and nobody says so
        let answers = stream::iter(1..4).then(|nonce| async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Said::Ok(json!({ "op": 6, "d": { "t": nonce } }).to_string().into())
        });
        let read = Box::pin(answers.chain(stream::pending::<Said>()));
        let write = futures_util::sink::drain::<tokio_tungstenite::tungstenite::Message>();
        let looking = control_loop(write, read, Vec::new(), 50, control, None, Default::default());
        let over = tokio::time::timeout(std::time::Duration::from_secs(3), looking).await;
        let over = over.expect("it is still waiting");
        assert_eq!(over, Some(VoiceState::Lost("the voice server stopped answering".to_owned())));
    }

    #[tokio::test]
    async fn leaving_on_purpose_is_not_a_failure() {
        use futures_util::stream;
        let callers: CallersHandle = std::sync::Arc::new(std::sync::Mutex::new(Callers::new()));
        // the handle is dropped, which is what leaving does, and the socket is still
        // open: nothing should be reported as a failure
        let (gone, control) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
        drop(gone);
        let read = stream::pending::<Result<
            tokio_tungstenite::tungstenite::Message,
            tokio_tungstenite::tungstenite::Error,
        >>();
        let write = futures_util::sink::drain::<tokio_tungstenite::tungstenite::Message>();
        assert_eq!(control_loop(write, read, Vec::new(), 1000, control, None, callers).await, None);
    }

    #[test]
    fn a_join_the_gateway_never_answers_is_given_up_on() {
        assert_eq!(super::JOIN_TIMEOUT.as_secs(), 15);
    }

    #[test]
    fn a_join_that_hangs_gives_up_instead_of_handshaking_for_ever() {
        // the number is in the sentence a person reads, so it is worth pinning: a
        // longer deadline would leave the status line saying "handshaking" long after
        // anyone would still believe it
        assert_eq!(super::HANDSHAKE_TIMEOUT.as_secs(), 15);
        assert!(super::HANDSHAKE_TIMEOUT.as_secs() <= 30, "a wait nobody would sit through");
    }


    #[test]
    fn starting_a_stream_names_the_server_and_the_channel() {
        let message = stream_create("11", "22");
        assert_eq!(message["op"], 18);
        assert_eq!(message["d"]["type"], "guild");
        assert_eq!(message["d"]["guild_id"], "11");
        assert_eq!(message["d"]["channel_id"], "22");
    }

    #[test]
    fn a_stream_is_named_by_server_channel_and_person() {
        assert_eq!(stream_key("11", "22", "33"), "guild:11:22:33");
        // and between people
        assert_eq!(stream_key("", "22", "33"), "call:22:33");
        assert_eq!(stream_create("", "22")["d"]["type"], "call");
        assert!(voice_state("", "22", false, true)["d"]["guild_id"].is_null());
        let stopped = stream_delete("11", "22", "33");
        assert_eq!(stopped["op"], 19);
        assert_eq!(stopped["d"]["stream_key"], "guild:11:22:33");
    }

    #[test]
    fn the_voice_state_that_starts_video_says_so() {
        let message = voice_state("11", "22", false, true);
        assert_eq!(message["d"]["self_deaf"], false, "showing a screen is not stopping listening");
        assert_eq!(message["op"], 4);
        assert_eq!(message["d"]["self_video"], true);
        assert_eq!(message["d"]["channel_id"], "22");
    }


    #[test]
    fn a_voice_state_names_the_person_and_the_channel() {
        let body = serde_json::json!({
            "user_id": "42", "channel_id": "99", "self_mute": true, "self_deaf": false
        });
        let member = member_from_state(&body).expect("a member");
        assert_eq!(member.user_id, "42");
        assert_eq!(member.channel_id, "99");
        assert_eq!(member.name, "");
        assert!(member.self_mute);
        assert!(!member.self_deaf);
    }

    #[test]
    fn a_voice_state_carries_the_name_to_show_for_the_person() {
        let body = serde_json::json!({
            "user_id": "42",
            "channel_id": "99",
            "member": { "user": { "username": "aarav", "global_name": "aarav singh" } }
        });
        let member = member_from_state(&body).expect("a member");
        assert_eq!(member.name, "aarav singh");
    }

    #[test]
    fn a_voice_state_with_no_channel_is_somebody_leaving() {
        let body = serde_json::json!({ "user_id": "42", "channel_id": null });
        let member = member_from_state(&body).expect("a member");
        assert_eq!(member.channel_id, "");
    }


    #[test]
    fn the_server_speaking_frame_names_who_is_on_a_stream() {
        let body = serde_json::json!({ "op": 5, "d": { "speaking": 1, "ssrc": 77, "user_id": "1234" } });
        assert_eq!(who_is_who(&body), Some(Who::Heard { ssrc: 77, user_id: 1234 }));
    }

    #[test]
    fn our_own_speaking_frame_is_not_someone_else() {
        let body = serde_json::json!({ "op": 5, "d": { "speaking": 1, "delay": 0, "ssrc": 77 } });
        assert_eq!(who_is_who(&body), None);
    }

    #[test]
    fn a_muted_person_is_silence() {
        let mut callers = Callers::new();
        callers.heard(5, 9);
        callers.mute(9, true);
        let mut sound = vec![1000i16, -2000, 3000];
        callers.shape(9, &mut sound);
        assert_eq!(sound, vec![0, 0, 0]);
    }

    #[test]
    fn the_gain_scales_and_never_wraps_around() {
        let mut callers = Callers::new();
        callers.set_gain(9, 50);
        let mut sound = vec![1000i16, -2000];
        callers.shape(9, &mut sound);
        assert_eq!(sound, vec![500, -1000]);

        callers.set_gain(9, 200);
        let mut loud = vec![20_000i16, -20_000];
        callers.shape(9, &mut loud);
        assert_eq!(loud, vec![i16::MAX, i16::MIN]);
    }

    #[test]
    fn the_volume_keys_stop_at_the_ends() {
        let mut callers = Callers::new();
        for _ in 0..40 {
            callers.louder(9, true);
        }
        assert_eq!(callers.person(9).gain, 200);
        for _ in 0..40 {
            callers.louder(9, false);
        }
        assert_eq!(callers.person(9).gain, 0);
    }

    #[test]
    fn someone_leaving_takes_their_stream_and_keeps_their_volume() {
        let mut callers = Callers::new();
        callers.heard(5, 9);
        callers.set_gain(9, 40);
        callers.mute(9, true);
        callers.left(9);
        assert_eq!(callers.user_for(5), None, "the stream goes with them");
        // what was set for them does not: somebody who drops for a second and comes back is the
        // same person, and being turned down is about them rather than about their stream
        let back = callers.person(9);
        assert_eq!((back.gain, back.muted), (40, true));
        // and a call that ends is a handle that is dropped, which is where it is forgotten
        let fresh = Callers::new();
        assert_eq!((fresh.person(9).gain, fresh.person(9).muted), (100, false));
    }

    use super::*;

    #[test]
    fn joining_is_one_frame_with_the_channel_in_it() {
        let payload = join(Some("1"), Some("2"), true, false);
        assert_eq!(payload["op"], 4);
        assert_eq!(payload["d"]["guild_id"], "1");
        assert_eq!(payload["d"]["channel_id"], "2");
        assert_eq!(payload["d"]["self_mute"], true);
        assert_eq!(payload["d"]["self_deaf"], false);
    }

    #[test]
    fn leaving_is_the_same_frame_with_no_channel() {
        let payload = join(Some("1"), None, false, false);
        assert_eq!(payload["d"]["channel_id"], Value::Null);
    }

    #[test]
    fn identify_carries_the_three_things_the_voice_server_wants() {
        let payload = identify("10", "20", "abc", "tok");
        assert_eq!(payload["op"], 0);
        assert_eq!(payload["d"]["server_id"], "10");
        assert_eq!(payload["d"]["user_id"], "20");
        assert_eq!(payload["d"]["session_id"], "abc");
        assert_eq!(payload["d"]["token"], "tok");
        assert_eq!(payload["d"]["video"], false);
    }

    #[cfg(feature = "dave")]
    #[tokio::test]
    async fn a_frame_sent_over_the_socket_opens_back_to_the_same_sound() {
        // a stand in for the voice server: a socket that only listens
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string();
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();

        let key: Vec<u8> = (0..32u8).collect();
        let (control, _control_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut call = VoiceConnection {
            session: Session { mode: packet::MODE.to_owned(), key: key.clone(), dave_version: 0 },
            socket: std::sync::Arc::new(client),
            target,
            key,
            ssrc: 4242,
            sequencer: packet::Sequencer::new(),
            heartbeat: std::time::Duration::from_secs(30),
            control,
            dave: None,
            callers: std::sync::Arc::new(std::sync::Mutex::new(Callers::new())),
        };

        let frame = b"an opus frame would be here".to_vec();
        let (sequence, timestamp) = call.send_frame(&frame).await.unwrap();
        assert_eq!((sequence, timestamp), (0, 0));

        let mut buffer = [0u8; 512];
        let (length, _) = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            server.recv_from(&mut buffer),
        )
        .await
        .unwrap()
        .unwrap();
        let (got_sequence, got_timestamp, opened) =
            packet::open(&call.key, &buffer[..length]).unwrap();
        assert_eq!(got_sequence, 0);
        assert_eq!(got_timestamp, 0);
        assert_eq!(opened, frame);

        // the second frame moves both numbers on by one frame's worth
        let (sequence, timestamp) = call.send_frame(&frame).await.unwrap();
        assert_eq!((sequence, timestamp), (1, packet::FRAME_SAMPLES));
    }

    #[test]
    fn the_protocol_selection_names_the_address_and_the_mode() {
        let payload = select_protocol("203.0.113.5", 50000);
        assert_eq!(payload["op"], 1);
        assert_eq!(payload["d"]["protocol"], "udp");
        assert_eq!(payload["d"]["data"]["address"], "203.0.113.5");
        assert_eq!(payload["d"]["data"]["port"], 50000);
        assert_eq!(payload["d"]["data"]["mode"], "aead_xchacha20_poly1305_rtpsize");
    }

    #[test]
    fn a_ready_frame_gives_the_ssrc_the_port_and_the_modes() {
        let ready = ready_from(&json!({
            "op": 2,
            "d": { "ssrc": 1234, "ip": "203.0.113.5", "port": 50000, "modes": ["xsalsa20_poly1305", "aead_xchacha20_poly1305"] }
        }))
        .expect("a ready frame");
        assert_eq!(ready.ssrc, 1234);
        assert_eq!(ready.port, 50000);
        assert_eq!(ready.address, "203.0.113.5");
        assert_eq!(ready.modes.len(), 2);
    }

    #[test]
    fn a_session_description_gives_the_key_as_bytes() {
        let session = session_from(&json!({
            "op": 4,
            "d": { "mode": "xsalsa20_poly1305", "secret_key": [1, 2, 255], "dave_protocol_version": 1 }
        }))
        .expect("a session");
        assert_eq!(session.mode, "xsalsa20_poly1305");
        assert_eq!(session.key, vec![1, 2, 255]);
        assert_eq!(session.dave_version, 1);
    }

    #[test]
    fn the_ticket_needs_all_three_parts_before_the_socket_opens() {
        let mut ticket = VoiceTicket {
            endpoint: "voice.example".into(),
            token: "tok".into(),
            session_id: "abc".into(),
            guild_id: "1".into(),
            channel_id: "2".into(),
        };
        assert!(ticket.complete());
        assert_eq!(ticket.url(), "wss://voice.example/?v=8");

        // an endpoint that came with a scheme or a slash is cleaned, not trusted
        ticket.endpoint = "voice.example/".into();
        assert_eq!(ticket.url(), "wss://voice.example/?v=8");

        ticket.session_id.clear();
        assert!(!ticket.complete());

        // the call is found by its server, and its keys by its channel. between people both
        // are the conversation
        assert_eq!((ticket.server(), ticket.key_group()), ("1", 2));
        ticket.guild_id.clear();
        assert_eq!((ticket.server(), ticket.key_group()), ("2", 2));
    }

    #[test]
    fn the_server_update_is_read_for_its_endpoint_and_token() {
        let (endpoint, token) = server_from_update(&json!({
            "endpoint": "voice.example",
            "token": "tok",
            "guild_id": "1"
        }))
        .expect("a server update");
        assert_eq!(endpoint, "voice.example");
        assert_eq!(token, "tok");
        assert!(server_from_update(&json!({ "endpoint": "voice.example" })).is_none());
    }

    #[test]
    fn the_state_update_is_read_for_its_session() {
        let session = session_from_state(&json!({ "user_id": "9", "session_id": "abc" }));
        assert_eq!(session.as_deref(), Some("abc"));
        assert!(session_from_state(&json!({ "session_id": "abc" })).is_none());
    }

    #[test]
    fn a_hello_gives_the_heartbeat_interval() {
        let interval = hello_interval(&json!({ "op": 8, "d": { "heartbeat_interval": 13750 } }));
        assert_eq!(interval, Some(13750));
        assert!(hello_interval(&json!({ "op": 8 })).is_none());
    }

    #[test]
    fn speaking_says_whether_the_microphone_is_open() {
        assert_eq!(speaking(7, true)["d"]["speaking"], 1);
        assert_eq!(speaking(7, false)["d"]["speaking"], 0);
        assert_eq!(speaking(7, true)["d"]["ssrc"], 7);
    }
}
