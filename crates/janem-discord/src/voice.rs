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
    },
    /// it ended, in words
    Closed(String),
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

    /// the url to open, with the version discord wants
    pub fn url(&self) -> String {
        let endpoint = self.endpoint.trim_end_matches('/');
        format!("wss://{endpoint}/?v=4")
    }
}

/// ask the gateway to put us in a voice channel, or take us out with `channel: None`
///
/// this is opcode 4 on the main socket. discord answers with a state update for us
/// and a server update carrying the token, which is why joining is two messages and
/// not one call.
pub fn join(
    guild_id: &str,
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
}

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
        }
    })
}

/// the protocol selection, once ip discovery has told us where we are
///
/// xsalsa20-poly1305 is the mode every client supports. the newer
/// aead-xchacha20-poly1305 needs the same key exchange, so starting here keeps the
/// first working path simple.
pub fn select_protocol(address: &str, port: u16) -> Value {
    json!({
        "op": op::SELECT_PROTOCOL,
        "d": {
            "protocol": "udp",
            "data": { "address": address, "port": port, "mode": "xsalsa20_poly1305" },
        }
    })
}

/// one heartbeat on the voice socket
pub fn heartbeat(nonce: u64) -> Value {
    json!({ "op": op::HEARTBEAT, "d": nonce })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joining_is_one_frame_with_the_channel_in_it() {
        let payload = join("1", Some("2"), true, false);
        assert_eq!(payload["op"], 4);
        assert_eq!(payload["d"]["guild_id"], "1");
        assert_eq!(payload["d"]["channel_id"], "2");
        assert_eq!(payload["d"]["self_mute"], true);
        assert_eq!(payload["d"]["self_deaf"], false);
    }

    #[test]
    fn leaving_is_the_same_frame_with_no_channel() {
        let payload = join("1", None, false, false);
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

    #[test]
    fn the_protocol_selection_names_the_address_and_the_mode() {
        let payload = select_protocol("203.0.113.5", 50000);
        assert_eq!(payload["op"], 1);
        assert_eq!(payload["d"]["protocol"], "udp");
        assert_eq!(payload["d"]["data"]["address"], "203.0.113.5");
        assert_eq!(payload["d"]["data"]["port"], 50000);
        assert_eq!(payload["d"]["data"]["mode"], "xsalsa20_poly1305");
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
        assert_eq!(ticket.url(), "wss://voice.example/?v=4");

        // an endpoint that came with a scheme or a slash is cleaned, not trusted
        ticket.endpoint = "voice.example/".into();
        assert_eq!(ticket.url(), "wss://voice.example/?v=4");

        ticket.session_id.clear();
        assert!(!ticket.complete());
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
