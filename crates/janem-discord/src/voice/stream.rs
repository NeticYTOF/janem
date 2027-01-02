//! the second voice connection a screen share runs on.
//!
//! discord documents none of this. every shape below comes from reading a client that
//! shares screens successfully, and the parts that differ from the audio connection are
//! small: identify names a stream server and asks for video, the protocol selection
//! advertises h264 next to opus, and a video status message says which ssrc carries the
//! picture. the rest of the handshake is the one the audio side already speaks.

use serde_json::{json, Value};

/// the picture travels on the ssrc one above the audio one the server hands out, and
/// the retransmit stream one above that
pub const VIDEO_OFFSET: u32 = 1;
/// where the retransmit ssrc sits relative to the audio ssrc
pub const RTX_OFFSET: u32 = 2;

/// what a share needs from the main gateway before it can open its socket. the two
/// answers arrive as separate dispatches, which is why this is a half filled struct and
/// not a pair of arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamTicket {
    /// `guild:<guild>:<channel>:<user>`, the name discord gives this share
    pub key: String,
    /// the media server the share belongs to, from the create answer
    pub server_id: String,
    /// the channel the media server calls it, when it says one
    pub channel_id: String,
    /// the host the share socket opens against
    pub endpoint: String,
    /// the token for the share socket
    pub token: String,
    /// the voice session id. the share identifies with the same session as the call.
    pub session_id: String,
}

impl StreamTicket {
    /// is there enough here to open the share socket
    pub fn complete(&self) -> bool {
        !self.endpoint.is_empty()
            && !self.token.is_empty()
            && !self.session_id.is_empty()
            && !self.server_id.is_empty()
    }

    /// the share socket speaks the same version as the call's
    pub fn url(&self) -> String {
        format!("wss://{}/?v=8", self.endpoint.trim_end_matches('/'))
    }

    /// what the people watching share their keys under, which is the number before the media
    /// server's own
    pub fn key_group(&self) -> Option<u64> {
        self.server_id.parse::<u64>().ok()?.checked_sub(1)
    }
}

/// the create answer: the stream key, the media server to identify to, and its channel
pub fn from_create(body: &Value) -> Option<(String, String, String)> {
    let key = body.get("stream_key")?.as_str()?.to_owned();
    let server = body.get("rtc_server_id")?.as_str()?.to_owned();
    let channel = body.get("rtc_channel_id").and_then(Value::as_str).unwrap_or_default().to_owned();
    Some((key, server, channel))
}

/// the server answer: where to connect and with what token
pub fn from_server_update(body: &Value) -> Option<(String, String, String)> {
    let key = body.get("stream_key")?.as_str()?.to_owned();
    let endpoint = body.get("endpoint")?.as_str()?.to_owned();
    let token = body.get("token")?.as_str()?.to_owned();
    Some((key, endpoint, token))
}

/// why discord ended a share, or would not start one
pub fn why_over(body: &Value) -> &'static str {
    match body.get("reason").and_then(Value::as_str) {
        _ if body.get("unavailable").and_then(Value::as_bool) == Some(true) => "share: discord lost the server it was on",
        Some("stream_full") => "share: it has all the people watching that it can have",
        Some("unauthorized") => "share: discord does not allow it in this channel",
        Some("safety_guild_rate_limited") => "share: discord has stopped shares in this server for now",
        _ => "share: it was ended",
    }
}

/// identify on the share socket. `server_id` is the media server from the create
/// answer, not the guild, and the stream list is what makes the server expect a picture.
pub fn identify(ticket: &StreamTicket, user_id: &str) -> Value {
    let mut said = json!({
        "op": super::op::IDENTIFY,
        "d": {
            "server_id": ticket.server_id,
            "user_id": user_id,
            "session_id": ticket.session_id,
            "token": ticket.token,
            "video": true,
            "streams": [ { "type": "screen", "rid": "100", "quality": 100 } ],
            "max_dave_protocol_version": super::DAVE_VERSION,
        }
    });
    if !ticket.channel_id.is_empty() {
        said["d"]["channel_id"] = ticket.channel_id.clone().into();
    }
    said
}

/// choose the wire format: opus for sound and h264 for the picture
pub fn select_protocol(address: &str, port: u16) -> Value {
    json!({
        "op": super::op::SELECT_PROTOCOL,
        "d": {
            "protocol": "udp",
            "codecs": [
                { "name": "opus", "type": "audio", "priority": 1000, "payload_type": 120 },
                {
                    "name": "H264", "type": "video", "priority": 1000,
                    "payload_type": 101, "rtx_payload_type": 102,
                    "encode": true, "decode": true
                }
            ],
            "data": { "address": address, "port": port, "mode": super::packet::MODE }
        }
    })
}

/// the ssrcs of the picture and of what is sent again of it, which ready names, or else
/// they are the ones above the sound
fn picture_from(body: &Value, ssrc: u32) -> (u32, u32) {
    let stream = body.pointer("/d/streams/0");
    let named = |field: &str| stream.and_then(|stream| stream.get(field)).and_then(Value::as_u64);
    let video = named("ssrc").map_or(ssrc + VIDEO_OFFSET, |ssrc| ssrc as u32);
    (video, named("rtx_ssrc").map_or(video + RTX_OFFSET - VIDEO_OFFSET, |ssrc| ssrc as u32))
}

/// tell the server which ssrc is the picture, and what the picture is worth sending.
/// turning the share off is the same message with zeroed ssrcs, which is how a client
/// stops without dropping the socket.
pub fn video_status(ssrc: u32, picture: Option<(u32, u32)>, width: u32, height: u32, fps: u32, kbps: u32) -> Value {
    let (video, rtx) = picture.unwrap_or_default();
    json!({
        "op": super::op::VIDEO,
        "d": {
            "audio_ssrc": ssrc,
            "video_ssrc": video,
            "rtx_ssrc": rtx,
            "streams": [ {
                "type": "video",
                "rid": "100",
                "ssrc": video,
                "active": picture.is_some(),
                "quality": 100,
                "rtx_ssrc": rtx,
                "max_bitrate": kbps * 1000,
                "max_framerate": fps,
                "max_resolution": { "type": "fixed", "width": width, "height": height },
            } ]
        }
    })
}

/// a share that is ready to carry a picture: the socket the server answered on, the
/// address to send to, the key the session description carried, and both ssrcs.
pub struct StreamConnection {
    /// what the session description said
    pub session: super::Session,
    socket: std::sync::Arc<tokio::net::UdpSocket>,
    target: String,
    key: Vec<u8>,
    /// the audio ssrc the server handed out, which the picture sits above
    pub ssrc: u32,
    /// the ssrc the picture actually travels on
    pub video_ssrc: u32,
    /// how often the share socket wants a heartbeat, from the hello
    pub heartbeat: std::time::Duration,
    /// everything else the socket has to be told, sent to the task that owns it
    control: tokio::sync::mpsc::UnboundedSender<Value>,
    /// the group the picture is encrypted with, when the server wanted one
    pub dave: Option<super::DaveSlot>,
    /// who is behind each stream on it
    pub callers: super::CallersHandle,
    /// why the socket ended, once it has
    ended: tokio::sync::oneshot::Receiver<String>,
}

impl StreamConnection {
    /// the socket, shared with the sender
    pub fn socket_handle(&self) -> std::sync::Arc<tokio::net::UdpSocket> {
        self.socket.clone()
    }

    /// the key the picture is sealed with
    pub fn key_bytes(&self) -> Vec<u8> {
        self.key.clone()
    }

    /// the address the picture goes to
    pub fn target(&self) -> &str {
        &self.target
    }

    /// a sender for this share, on a frame clock of its own
    #[cfg(feature = "video")]
    pub fn share(&self, fps: u32) -> super::share::Share {
        super::share::Share::new(self.socket.clone(), self.target.clone(), self.key.clone(), self.video_ssrc, fps, self.dave.clone())
    }

    /// wait until the share ends by itself, and say why. the picture goes nowhere after that
    pub async fn ended(&mut self) -> crate::error::Error {
        let why = (&mut self.ended).await.unwrap_or_else(|_| "the socket closed".to_owned());
        crate::error::Error::Protocol(format!("share: {why}"))
    }

    /// take the picture off the server without dropping the socket, so a share can be
    /// paused and started again without a new handshake
    pub fn picture_off(&self) -> Result<(), crate::error::Error> {
        self.control.send(video_status(self.ssrc, None, 0, 0, 0, 0)).map_err(|_| {
            crate::error::Error::Protocol("share: the stream has already ended".into())
        })
    }
}

/// the handshake with a deadline around it, so a server that accepts and then says nothing is
/// given up on rather than waited for. the voice side wraps its own handshake for the same reason
/// (`voice::connect`), and the deadline is handed in so a test does not sit through fifteen
/// seconds
async fn within<F, T>(
    patience: std::time::Duration,
    what: &str,
    work: F,
) -> Result<T, crate::error::Error>
where
    F: std::future::Future<Output = Result<T, crate::error::Error>>,
{
    match tokio::time::timeout(patience, work).await {
        Ok(result) => result,
        Err(_) => Err(crate::error::Error::Network(format!(
            "the {what} did not answer in {}s",
            patience.as_secs()
        ))),
    }
}

/// open the share socket and do the whole handshake: hello, identify, the udp question,
/// the protocol selection, the key, and the video status that makes the server expect a
/// picture. what comes back is everything a sender needs.
pub async fn connect(
    ticket: &StreamTicket,
    user_id: &str,
    width: u32,
    height: u32,
    fps: u32,
    kbps: u32,
) -> Result<StreamConnection, crate::error::Error> {
    within(
        super::HANDSHAKE_TIMEOUT,
        "share server",
        connect_at(ticket.url(), ticket, user_id, width, height, fps, kbps),
    )
    .await
}

/// the handshake against a url of the caller's choosing, which is how a test can talk to
/// a plain socket instead of a tls one. `connect` is this with the url the ticket names.
pub async fn connect_at(
    url: String,
    ticket: &StreamTicket,
    user_id: &str,
    width: u32,
    height: u32,
    fps: u32,
    kbps: u32,
) -> Result<StreamConnection, crate::error::Error> {
    // the status has to reach the server before the first packet does
    let first = |ssrc, picture| {
        vec![
            video_status(ssrc, Some(picture), width, height, fps, kbps),
            json!({ "op": super::op::SPEAKING, "d": { "speaking": 2, "delay": 0, "ssrc": ssrc } }),
        ]
    };
    open(url, ticket, user_id, first).await
}

/// open the share of somebody else, to be sent the picture and the sound of it
pub async fn watch(ticket: &StreamTicket, user_id: &str) -> Result<StreamConnection, crate::error::Error> {
    within(super::HANDSHAKE_TIMEOUT, "share server", watch_at(ticket.url(), ticket, user_id))
        .await
}

/// the same against a url of the caller's choosing. nothing is announced, because whoever
/// watches sends nothing
pub async fn watch_at(
    url: String,
    ticket: &StreamTicket,
    user_id: &str,
) -> Result<StreamConnection, crate::error::Error> {
    open(url, ticket, user_id, |_, _| vec![json!({ "op": super::op::SINK_WANTS, "d": { "any": 100 } })]).await
}

/// the handshake, which is the same for whoever shows and whoever watches, up to what is said
/// `first` once there is a key: it is given the ssrc of the sound, and those of the picture
async fn open(
    url: String,
    ticket: &StreamTicket,
    user_id: &str,
    first: impl FnOnce(u32, (u32, u32)) -> Vec<Value>,
) -> Result<StreamConnection, crate::error::Error> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|e| crate::error::Error::Network(format!("share connect: {e}")))?;
    let (mut write, mut read) = ws.split();

    let mut early = Vec::new();
    let interval = super::wait_for(&mut read, &mut early, "hello", super::hello_interval).await?;

    write
        .send(Message::Text(identify(ticket, user_id).to_string().into()))
        .await
        .map_err(|e| crate::error::Error::Network(e.to_string()))?;

    // ready carries the ssrc and the udp port to ask
    let is = |body: &Value, step: u8| body.get("op").and_then(Value::as_u64) == Some(step as u64);
    let ready = |body: &Value| {
        let ready = super::ready_from(body).filter(|_| is(body, super::op::READY))?;
        let picture = picture_from(body, ready.ssrc);
        Some((ready, picture))
    };
    let (ready, picture) = super::wait_for(&mut read, &mut early, "ready", ready).await?;

    // the udp question, exactly as the audio side asks it
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| crate::error::Error::Network(format!("share udp: {e}")))?;
    let target = format!("{}:{}", ready.address, ready.port);
    socket
        .send_to(&super::ip_discovery_packet(ready.ssrc), &target)
        .await
        .map_err(|e| crate::error::Error::Network(format!("share udp send: {e}")))?;
    let mut buffer = [0u8; 74];
    let (length, _) =
        tokio::time::timeout(std::time::Duration::from_secs(5), socket.recv_from(&mut buffer))
            .await
            .map_err(|_| crate::error::Error::Network("share udp: no answer from the server".into()))?
            .map_err(|e| crate::error::Error::Network(format!("share udp recv: {e}")))?;
    let (address, port) = super::parse_ip_discovery(&buffer[..length]).ok_or_else(|| {
        crate::error::Error::Protocol("share udp: the answer was not an address".into())
    })?;

    write
        .send(Message::Text(select_protocol(&address, port).to_string().into()))
        .await
        .map_err(|e| crate::error::Error::Network(e.to_string()))?;

    // and the key
    let session = |body: &Value| super::session_from(body).filter(|_| is(body, super::op::SESSION_DESCRIPTION));
    let session = super::wait_for(&mut read, &mut early, "the key", session).await?;

    // a mode this build cannot seal is refused here, before the share looks live
    super::packet::check_mode(&session.mode)?;
    let dave = super::keys_for(&session, user_id, ticket.key_group())?;

    let (control, control_rx) = tokio::sync::mpsc::unbounded_channel();
    for said in first(ready.ssrc, picture) {
        control
            .send(said)
            .map_err(|_| crate::error::Error::Protocol("share: the socket task did not start".into()))?;
    }
    let (over, ended) = tokio::sync::oneshot::channel();
    let keys = dave.clone();
    let callers = super::CallersHandle::default();
    let who = callers.clone();
    tokio::spawn(async move {
        if let Some(super::VoiceState::Closed(why) | super::VoiceState::Lost(why)) =
            super::control_loop(write, read, early, interval, control_rx, keys, who).await {
            let _ = over.send(why);
        }
    });

    Ok(StreamConnection {
        key: session.key.clone(),
        session,
        socket: std::sync::Arc::new(socket),
        target,
        ssrc: ready.ssrc,
        video_ssrc: picture.0,
        heartbeat: std::time::Duration::from_millis(interval),
        control,
        dave,
        callers,
        ended,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket() -> StreamTicket {
        StreamTicket {
            key: "guild:11:22:33".into(),
            server_id: "srv".into(),
            channel_id: String::new(),
            endpoint: "turn.example.net:443".into(),
            token: "tok".into(),
            session_id: "sess".into(),
        }
    }

    #[tokio::test]
    async fn a_share_the_server_never_answers_is_given_up_on() {
        // a listener that takes the connection and then says nothing at all
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let at = format!("ws://{}", listener.local_addr().expect("an address"));
        let held = tokio::spawn(async move {
            // it takes the connection and holds it open without a word. dropping it here would
            // be hanging up instead, and what comes back from that is the other end going away
            // rather than the silence this is about
            let (socket, _) = listener.accept().await.expect("a connection");
            let _held = socket;
            std::future::pending::<()>().await;
        });
        let said = within(
            std::time::Duration::from_millis(50),
            "share server",
            watch_at(at, &ticket(), "1"),
        )
        .await;
        held.abort();
        match said {
            Err(crate::error::Error::Network(why)) => assert!(why.contains("did not answer"), "{why}"),
            Err(other) => panic!("the wrong kind of failure: {other}"),
            Ok(_) => panic!("a server that says nothing has to be given up on"),
        }
    }

    #[test]
    fn a_share_is_not_ready_until_both_answers_are_in() {
        let mut t = StreamTicket::default();
        assert!(!t.complete());
        t.key = "guild:11:22:33".into();
        t.server_id = "srv".into();
        assert!(!t.complete(), "no socket without an endpoint");
        t.endpoint = "turn.example.net:443".into();
        assert!(!t.complete(), "no socket without a token");
        t.token = "tok".into();
        assert!(!t.complete(), "the share identifies with the call session");
        t.session_id = "sess".into();
        assert!(t.complete());
    }

    #[test]
    fn the_share_socket_speaks_the_newest_version_and_has_keys_of_its_own() {
        let mut ticket = ticket();
        assert_eq!(ticket.url(), "wss://turn.example.net:443/?v=8");
        assert_eq!(ticket.key_group(), None);
        ticket.server_id = "1201".into();
        assert_eq!(ticket.key_group(), Some(1200));
    }

    #[test]
    fn the_two_answers_fill_the_ticket() {
        let create = json!({
            "stream_key": "guild:11:22:33",
            "rtc_server_id": "srv",
            "rtc_connection_id": "conn",
            "rtc_channel_id": "chan",
            "viewer_ids": [],
            "paused": false,
            "region": "us-west",
        });
        let (key, server, channel) = from_create(&create).expect("a create answer");
        assert_eq!(channel, "chan");
        assert_eq!(key, "guild:11:22:33");
        assert_eq!(server, "srv");

        let update = json!({ "stream_key": "guild:11:22:33", "endpoint": "turn.example.net:443", "token": "tok" });
        let (key, endpoint, token) = from_server_update(&update).expect("a server answer");
        assert_eq!(key, "guild:11:22:33");
        assert_eq!(endpoint, "turn.example.net:443");
        assert_eq!(token, "tok");
    }

    #[test]
    fn a_gateway_answer_without_its_parts_is_refused() {
        assert!(from_create(&json!({ "stream_key": "guild:11:22:33" })).is_none());
        assert!(from_server_update(&json!({ "endpoint": "x", "token": "y" })).is_none());
    }

    #[test]
    fn identify_names_the_stream_server_and_asks_for_a_screen() {
        let body = identify(&ticket(), "33");
        assert_eq!(body["op"], 0);
        assert_eq!(body["d"]["server_id"], "srv");
        assert_eq!(body["d"]["user_id"], "33");
        assert_eq!(body["d"]["session_id"], "sess");
        assert_eq!(body["d"]["video"], true);
        assert_eq!(body["d"]["streams"][0]["type"], "screen");
        assert_eq!(body["d"]["streams"][0]["rid"], "100");
    }

    #[test]
    fn the_protocol_selection_offers_opus_and_h264() {
        let body = select_protocol("1.2.3.4", 50000);
        assert_eq!(body["op"], 1);
        let codecs = body["d"]["codecs"].as_array().expect("codecs");
        assert_eq!(codecs.len(), 2);
        assert_eq!(codecs[0]["name"], "opus");
        assert_eq!(codecs[0]["payload_type"], 120);
        assert_eq!(codecs[1]["name"], "H264");
        assert_eq!(codecs[1]["payload_type"], 101);
        assert_eq!(codecs[1]["rtx_payload_type"], 102);
        assert_eq!(codecs[1]["encode"], true);
        assert_eq!(body["d"]["data"]["mode"], "aead_xchacha20_poly1305_rtpsize");
        assert_eq!(body["d"]["data"]["address"], "1.2.3.4");
        assert_eq!(body["d"]["data"]["port"], 50000);
    }

    #[test]
    fn the_picture_gets_the_ssrc_above_the_audio_one() {
        let picture = picture_from(&json!({ "op": 2, "d": { "ssrc": 100 } }), 100);
        let named = json!({ "d": { "streams": [{ "ssrc": 7, "rtx_ssrc": 9 }] } });
        assert_eq!(picture_from(&named, 100), (7, 9), "the server knows better");
        let body = video_status(100, Some(picture), 640, 360, 30, 1000);
        assert_eq!(body["op"], 12);
        assert_eq!(body["d"]["audio_ssrc"], 100);
        assert_eq!(body["d"]["video_ssrc"], 101);
        assert_eq!(body["d"]["rtx_ssrc"], 102);
        let stream = &body["d"]["streams"][0];
        assert_eq!(stream["ssrc"], 101);
        assert_eq!(stream["active"], true);
        assert_eq!(stream["max_bitrate"], 1_000_000);
        assert_eq!(stream["max_framerate"], 30);
        assert_eq!(stream["max_resolution"]["width"], 640);
        assert_eq!(stream["max_resolution"]["height"], 360);
    }

    #[test]
    fn turning_the_picture_off_zeroes_both_ssrcs() {
        let body = video_status(100, None, 640, 360, 30, 1000);
        assert_eq!(body["d"]["video_ssrc"], 0);
        assert_eq!(body["d"]["rtx_ssrc"], 0);
        assert_eq!(body["d"]["streams"][0]["ssrc"], 0);
    }

    /// read the next text frame as json, skipping anything else the server sent
    async fn next_json<R>(read: &mut R) -> Value
    where
        R: futures_util::Stream<
                Item = Result<
                    tokio_tungstenite::tungstenite::Message,
                    tokio_tungstenite::tungstenite::Error,
                >,
            > + Unpin,
    {
        use futures_util::StreamExt;
        loop {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), read.next())
                .await
                .expect("a frame arrives")
                .expect("the socket is open")
                .expect("no error");
            if let tokio_tungstenite::tungstenite::Message::Text(text) = frame {
                return serde_json::from_str(text.as_str()).expect("json");
            }
        }
    }

    #[tokio::test]
    async fn the_share_socket_handshakes_and_announces_the_picture() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_port = udp.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let (mut write, mut read) = ws.split();
            write
                .send(Message::Text(
                    json!({ "op": 8, "d": { "heartbeat_interval": 30000 } }).to_string().into(),
                ))
                .await
                .unwrap();

            let hello = next_json(&mut read).await;
            assert_eq!(hello["op"], 0);
            assert_eq!(hello["d"]["video"], true);
            assert_eq!(hello["d"]["server_id"], "srv");
            assert_eq!(hello["d"]["session_id"], "sess");

            write
                .send(Message::Text(
                    json!({ "op": 2, "d": {
                        "ssrc": 100, "ip": "127.0.0.1", "port": udp_port,
                        "modes": ["aead_xchacha20_poly1305_rtpsize"]
                    } })
                    .to_string()
                    .into(),
                ))
                .await
                .unwrap();

            let mut buffer = [0u8; 74];
            let (length, from) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                udp.recv_from(&mut buffer),
            )
            .await
            .expect("the udp question arrives")
            .expect("udp");
            assert_eq!(length, 74);
            buffer[8..17].copy_from_slice(b"127.0.0.1");
            buffer[72..74].copy_from_slice(&udp_port.to_be_bytes());
            udp.send_to(&buffer[..length], from).await.unwrap();

            let select = next_json(&mut read).await;
            assert_eq!(select["op"], 1);
            assert_eq!(select["d"]["codecs"][1]["name"], "H264");
            assert_eq!(select["d"]["data"]["mode"], "aead_xchacha20_poly1305_rtpsize");

            write
                .send(Message::Text(
                    json!({ "op": 4, "d": {
                        "mode": "aead_xchacha20_poly1305_rtpsize",
                        "secret_key": vec![7u8; 32],
                        "dave_protocol_version": 0
                    } })
                    .to_string()
                    .into(),
                ))
                .await
                .unwrap();

            next_json(&mut read).await
        });

        let ticket = StreamTicket {
            key: "guild:11:22:33".into(),
            server_id: "srv".into(),
            channel_id: String::new(),
            endpoint: format!("127.0.0.1:{port}"),
            token: "tok".into(),
            session_id: "sess".into(),
        };
        let url = format!("ws://127.0.0.1:{port}/?v=8");
        let share = connect_at(url, &ticket, "33", 640, 360, 30, 1000)
            .await
            .expect("the handshake completes");

        assert_eq!(share.ssrc, 100);
        assert_eq!(share.video_ssrc, 101);
        assert_eq!(share.key_bytes(), vec![7u8; 32]);
        assert_eq!(share.target(), "127.0.0.1:".to_owned() + &udp_port.to_string());

        let status = server.await.expect("the server finishes");
        assert_eq!(status["op"], 12);
        assert_eq!(status["d"]["video_ssrc"], 101);
        assert_eq!(status["d"]["streams"][0]["max_framerate"], 30);
        assert_eq!(status["d"]["streams"][0]["max_resolution"]["height"], 360);
    }
}
