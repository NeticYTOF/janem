//! a voice server for the tests: it says what discord's says, in the same order and the same
//! bytes, so that a call is gone through from the first hello to somebody being heard.

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::*;

/// one client's end of the server
struct Seat {
    ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    #[cfg(feature = "dave")]
    udp: tokio::net::UdpSocket,
}

impl Seat {
    async fn say(&mut self, body: Value) {
        self.ws.send(Message::Text(body.to_string().into())).await.unwrap();
    }

    /// the next thing the client says that is not a heartbeat, or what a share says about
    /// itself once it is up
    async fn hear(&mut self) -> Message {
        loop {
            let wait = std::time::Duration::from_secs(5);
            let said = tokio::time::timeout(wait, self.ws.next()).await.expect("nothing was said").unwrap().unwrap();
            if !matches!(&said, Message::Text(text) if ["\"op\":12", "\"op\":15", "\"op\":5", "\"seq_ack\""].iter().any(|beside| text.contains(beside))) {
                return said;
            }
        }
    }

    async fn hear_json(&mut self) -> Value {
        match self.hear().await {
            Message::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
            other => panic!("not json: {other:?}"),
        }
    }
}

fn ticket() -> VoiceTicket {
    VoiceTicket {
        endpoint: "voice.example".into(),
        token: "tok".into(),
        session_id: "sess".into(),
        guild_id: "10".into(),
        channel_id: "11".into(),
    }
}

/// start a client, and give back its call when it is up and the server's end of it
async fn come(user: u64) -> (tokio::task::JoinHandle<Result<VoiceConnection, crate::error::Error>>, Seat, Value) {
    let (door, url) = door().await;
    let call = tokio::spawn(async move {
        let (signals, _said) = tokio::sync::mpsc::channel(8);
        let callers: CallersHandle = Default::default();
        handshake(url, &ticket(), &user.to_string(), signals, callers).await
    });
    let (seat, hello) = greet(door).await;
    assert_eq!(hello["d"]["server_id"], "10");
    (call, seat, hello)
}

async fn door() -> (tokio::net::TcpListener, String) {
    let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", door.local_addr().unwrap());
    (door, url)
}

/// say hello to whoever comes in, and hear who they are
async fn greet(door: tokio::net::TcpListener) -> (Seat, Value) {
    let ws = tokio_tungstenite::accept_async(door.accept().await.unwrap().0).await.unwrap();
    #[cfg(feature = "dave")]
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut seat = Seat {
        ws,
        #[cfg(feature = "dave")]
        udp,
    };
    seat.say(json!({ "op": 8, "d": { "v": 8, "heartbeat_interval": 60 } })).await;
    let hello = seat.hear_json().await;
    assert_eq!(hello["op"], 0);
    (seat, hello)
}

#[cfg(not(feature = "dave"))]
#[tokio::test]
async fn a_build_that_cannot_encrypt_says_what_to_do_about_it() {
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    let (call, mut seat, hello) = come(1).await;
    assert_eq!(hello["d"]["max_dave_protocol_version"], 0, "it does not promise what it cannot do");
    let why = CloseFrame { code: 4017.into(), reason: "E2EE/DAVE protocol required".into() };
    seat.ws.send(Message::Close(Some(why))).await.unwrap();
    let error = call.await.unwrap().err().expect("turned away").to_string();
    assert!(error.contains("audio feature"), "{error}");
}

#[cfg(feature = "dave")]
mod encrypted {
    use super::*;
    use openmls::prelude::{tls_codec::Serialize as _, *};
    use openmls_basic_credential::SignatureKeyPair;
    use openmls_rust_crypto::OpenMlsRustCrypto;

    impl Seat {
        async fn send(&mut self, number: u16, step: u8, rest: &[u8]) {
            let frame = [&number.to_be_bytes()[..], &[step], rest].concat();
            self.ws.send(Message::Binary(frame.into())).await.unwrap();
        }

        async fn hear_bytes(&mut self, step: u8) -> Vec<u8> {
            match self.hear().await {
                Message::Binary(bytes) if bytes[0] == step => bytes[1..].to_vec(),
                other => panic!("expected step {step}: {other:?}"),
            }
        }

        /// the rest of the handshake, with everybody in the call named before the key is given
        async fn seat(&mut self, ssrc: u32) {
            self.say(json!({ "op": 11, "seq": 1, "d": { "user_ids": ["1", "2"] } })).await;
            let port = self.udp.local_addr().unwrap().port();
            let modes = ["aead_aes256_gcm_rtpsize", "aead_xchacha20_poly1305_rtpsize"];
            self.say(json!({ "op": 2, "d": { "ssrc": ssrc, "ip": "127.0.0.1", "port": port, "modes": modes } })).await;
            let mut asked = [0u8; 74];
            let (_, from) = self.udp.recv_from(&mut asked).await.unwrap();
            asked[1] = 2;
            asked[8..17].copy_from_slice(b"127.0.0.1");
            asked[72..].copy_from_slice(&from.port().to_be_bytes());
            self.udp.send_to(&asked, from).await.unwrap();
            let chosen = self.hear_json().await;
            assert_eq!(chosen["d"]["data"]["mode"], modes[1]);
            let key: Vec<u8> = (0..32).collect();
            self.say(json!({ "op": 4, "d": { "mode": modes[1], "secret_key": key, "dave_protocol_version": 1 } })).await;
        }
    }

    /// the server lets the second into a group with the first, and both have keys they do not
    /// use yet
    async fn exchange(a: &mut Seat, b: &mut Seat, group: u64) {
        // each says who they are as soon as the call is encrypted, without being asked
        let _ = a.hear_bytes(26).await;
        let package = b.hear_bytes(26).await;

        // the server is the one who may let people in, and says so with its own key
        let suite = Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256;
        let signer = SignatureKeyPair::new(suite.signature_algorithm()).unwrap();
        let sender = ExternalSender::new(signer.public().into(), BasicCredential::new(b"server".to_vec()).into());
        let sender = sender.tls_serialize_detached().unwrap();
        a.send(2, 25, &sender).await;
        b.send(2, 25, &sender).await;

        // it asks the first to let the second in. the group goes by its own number
        let crypto = OpenMlsRustCrypto::default();
        let package = KeyPackageIn::tls_deserialize_exact_bytes(&package).unwrap();
        let package = package.validate(crypto.crypto(), ProtocolVersion::Mls10).unwrap();
        let group = GroupId::from_slice(&group.to_be_bytes());
        let add = ExternalProposal::new_add::<OpenMlsRustCrypto>(
            package, group, GroupEpoch::from(0), &signer, SenderExtensionIndex::new(0),
        );
        let add = VLBytes::new(add.unwrap().tls_serialize_detached().unwrap()).tls_serialize_detached().unwrap();
        a.send(3, 27, &[&[0], &add[..]].concat()).await;

        // what comes back is the change and behind it the way in, and each goes to its own
        let both = a.hear_bytes(28).await;
        let (_, welcome) = MlsMessageIn::tls_deserialize_bytes(&both).unwrap();
        let commit = &both[..both.len() - welcome.len()];
        a.send(4, 29, &[&[0, 7], commit].concat()).await;
        b.send(3, 30, &[&[0, 7], welcome].concat()).await;
        for seat in [&mut *a, &mut *b] {
            let ready = seat.hear_json().await;
            assert_eq!(ready, json!({ "op": 23, "d": { "transition_id": 7 } }));
        }
    }

    /// it says that everybody is ready, and waits until both have heard
    async fn begin(a: &mut Seat, b: &mut Seat) {
        for seat in [&mut *a, &mut *b] {
            seat.say(json!({ "op": 22, "seq": 9, "d": { "transition_id": 7 } })).await;
        }
        // the heartbeat says how far the client has heard, which is when it has the keys
        for seat in [a, b] {
            let caught_up = async {
                loop {
                    if let Some(Ok(Message::Text(text))) = seat.ws.next().await
                        && let beat = serde_json::from_str::<Value>(text.as_str()).unwrap()
                        && beat["op"] == 3
                        && beat["d"]["seq_ack"] == 9
                    {
                        break;
                    }
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), caught_up).await.expect("a heartbeat");
        }
    }

    #[tokio::test]
    async fn two_people_are_let_into_a_call_and_one_hears_the_other() {
        let (one, mut a, hello) = come(1).await;
        assert_eq!(hello["d"]["max_dave_protocol_version"], 1);
        let (two, mut b, _) = come(2).await;
        a.seat(100).await;
        b.seat(200).await;
        let (mut one, two) = (one.await.unwrap().unwrap(), two.await.unwrap().unwrap());
        // the group goes by the channel, not the server
        exchange(&mut a, &mut b, 11).await;

        // nothing is said until everybody is ready, and it is never said in the clear
        let mut packet = [0u8; 512];
        one.send_frame(b"too early").await.unwrap();
        assert!(a.udp.try_recv_from(&mut packet).is_err(), "sound went out without a key");
        b.say(json!({ "op": 5, "d": { "speaking": 1, "ssrc": 100, "user_id": "1" } })).await;

        begin(&mut a, &mut b).await;

        one.send_frame(b"an opus frame").await.unwrap();
        let (length, _) = a.udp.recv_from(&mut packet).await.unwrap();
        let (_, _, sealed) = packet::open(&two.key, &packet[..length]).unwrap();
        assert_ne!(sealed, b"an opus frame", "the server can hear it");
        let keys = two.dave.as_ref().expect("a group");
        let mut keys = keys.lock().await;
        assert_eq!(keys.user_for(100), Some(1));
        assert_eq!(keys.decrypt_opus(1, &sealed).unwrap(), b"an opus frame");
    }

    #[cfg(feature = "audio")]
    #[tokio::test]
    async fn somebody_without_a_microphone_stays_in_the_call() {
        let (one, mut a, _) = come(1).await;
        let (two, mut b, _) = come(2).await;
        a.seat(100).await;
        b.seat(200).await;
        let (one, two) = (one.await.unwrap().unwrap(), two.await.unwrap().unwrap());
        exchange(&mut a, &mut b, 11).await;
        begin(&mut a, &mut b).await;
        let on = || std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let sending = tokio::spawn(crate::voice::sender::run(one, None, on(), on()));
        // what goes out is silence
        for _ in 0..3 {
            let mut packet = [0u8; 512];
            let wait = std::time::Duration::from_secs(2);
            let heard = tokio::time::timeout(wait, a.udp.recv_from(&mut packet)).await.expect("nothing was sent");
            assert!(packet::open(&two.key, &packet[..heard.unwrap().0]).is_ok());
        }
        // and it was told whose sound this is first, or it ends the call
        let told = async {
            loop {
                if let Some(Ok(Message::Text(said))) = a.ws.next().await
                    && let said = serde_json::from_str::<Value>(said.as_str()).unwrap()
                    && said["op"] == 5
                {
                    break said;
                }
            }
        };
        let told = tokio::time::timeout(std::time::Duration::from_secs(2), told).await.expect("it was never told");
        assert_eq!((&told["d"]["ssrc"], &told["d"]["speaking"]), (&json!(100), &json!(0)));
        assert!(!sending.is_finished());
        sending.abort();
    }

    #[cfg(feature = "audio")]
    #[tokio::test]
    async fn somebody_without_a_speaker_still_sees_who_is_talking() {
        let (one, mut a, _) = come(1).await;
        let (two, mut b, _) = come(2).await;
        a.seat(100).await;
        b.seat(200).await;
        let (mut one, two) = (one.await.unwrap().unwrap(), two.await.unwrap().unwrap());
        exchange(&mut a, &mut b, 11).await;
        b.say(json!({ "op": 5, "d": { "speaking": 1, "ssrc": 100, "user_id": "1" } })).await;
        begin(&mut a, &mut b).await;
        let (events, mut told) = tokio::sync::mpsc::channel(8);
        let port = two.socket_handle().local_addr().unwrap().port();
        let listening = tokio::spawn(crate::voice::receive::run(
            two.socket_handle(), two.key_bytes(), None, two.dave.clone(), two.callers.clone(), events,
        ));
        let mut encoder = crate::voice::audio::Encoder::new().unwrap();
        let mut tone = [0i16; crate::voice::audio::FRAME_VALUES];
        for (at, value) in tone.iter_mut().enumerate() {
            *value = (((at / 2) as f32 * 0.05).sin() * 8000.0) as i16;
        }
        let talk = async {
            loop {
                one.send_frame(&encoder.encode(&tone).unwrap()).await.unwrap();
                let mut packet = [0u8; 2048];
                let (length, _) = a.udp.recv_from(&mut packet).await.unwrap();
                b.udp.send_to(&packet[..length], ("127.0.0.1", port)).await.unwrap();
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let seen = tokio::select! {
            () = talk => unreachable!(),
            seen = tokio::time::timeout(std::time::Duration::from_secs(5), told.recv()) => seen,
        };
        assert!(matches!(seen.expect("nobody was talking"),
            Some(crate::client::ClientEvent::VoiceSpeaking { user_ids }) if user_ids == ["1"]));
        // nothing more arrives, and they are seen to have stopped
        let over = tokio::time::timeout(std::time::Duration::from_secs(5), told.recv()).await;
        assert!(matches!(over.expect("they are talking forever"),
            Some(crate::client::ClientEvent::VoiceSpeaking { user_ids }) if user_ids.is_empty()));
        assert!(!listening.is_finished());
        listening.abort();
    }

    #[cfg(feature = "video")]
    #[tokio::test]
    async fn a_screen_that_is_shared_is_seen_by_who_is_let_in() {
        use crate::voice::{capture, stream, watch};
        let mut shares = Vec::new();
        let mut seats = Vec::new();
        for (user, ssrc) in [("1", 100), ("2", 200)] {
            let (door, url) = door().await;
            shares.push(tokio::spawn(async move {
                let ticket = stream::StreamTicket {
                    server_id: "1201".into(),
                    channel_id: "1200".into(),
                    ..Default::default()
                };
                // the second only watches
                match user {
                    "1" => stream::connect_at(url, &ticket, user, 64, 48, 12, 1000).await,
                    _ => stream::watch_at(url, &ticket, user).await,
                }
            }));
            let (mut seat, hello) = greet(door).await;
            assert_eq!(hello["d"]["max_dave_protocol_version"], 1);
            assert_eq!(hello["d"]["channel_id"], "1200");
            seat.seat(ssrc).await;
            seats.push(seat);
        }
        let mut up = Vec::new();
        for share in shares {
            up.push(share.await.unwrap().unwrap());
        }
        let [a, b] = &mut seats[..] else { panic!("two of them") };
        // the group is one below the server
        exchange(a, b, 1200).await;

        // light on the right and dark on the left, so that it can be told from any other
        let pixels: Vec<u8> = (0..64 * 48u32).flat_map(|at| [[(at % 64 * 4) as u8; 3].as_slice(), &[255]].concat()).collect();
        let frame = capture::frame_from_rgba(&pixels, 64, 48, 64).unwrap();
        let picture = capture::Encoder::new().unwrap().encode(&frame).unwrap();
        let mut share = up[0].share(12);
        assert_eq!(share.send_frame(&picture).await.unwrap(), 0, "it went out without a key");
        begin(a, b).await;
        let sent = share.send_frame(&picture).await.unwrap();
        assert!(sent >= 3, "what the decoder needs, and the picture: {sent}");

        let mut whole = None;
        let mut assembler = watch::Assembler::new();
        for at in 1..=sent {
            let mut packet = [0u8; 2048];
            let (length, _) = a.udp.recv_from(&mut packet).await.unwrap();
            let incoming = watch::parse(&packet[..length]).unwrap();
            assert_eq!((incoming.ssrc, incoming.last), (101, at == sent));
            let payload = watch::open(&up[1].key_bytes(), &packet[..length]).unwrap();
            whole = assembler.push(&payload, incoming.timestamp, incoming.last);
        }
        let whole = whole.expect("the picture is whole");
        assert_ne!(whole, picture, "the server can see it");
        let keys = up[1].dave.clone().expect("a group");
        let opened = keys.lock().await.decrypt_picture(1, &whole).unwrap();
        let seen = watch::Player::new().unwrap().picture(&opened).unwrap().expect("a picture");
        assert_eq!((seen.width, seen.height), (64, 48));
        assert!(seen.pixel(60, 24).0 > seen.pixel(3, 24).0 + 100);

        // the server ending it is heard, rather than filming on for nobody
        a.ws.close(None).await.unwrap();
        let over = tokio::time::timeout(std::time::Duration::from_secs(2), up[0].ended()).await;
        assert!(over.expect("it ended").to_string().contains("share"));
    }
}
