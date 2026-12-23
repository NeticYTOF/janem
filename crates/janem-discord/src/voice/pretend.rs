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

    /// the next thing the client says that is not a heartbeat
    async fn hear(&mut self) -> Message {
        loop {
            let wait = std::time::Duration::from_secs(5);
            let said = tokio::time::timeout(wait, self.ws.next()).await.expect("nothing was said").unwrap().unwrap();
            if !matches!(&said, Message::Text(text) if text.contains("\"op\":3,") || text.contains("\"seq_ack\"")) {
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
    let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", door.local_addr().unwrap());
    let call = tokio::spawn(async move {
        let (signals, _said) = tokio::sync::mpsc::channel(8);
        let callers: CallersHandle = Default::default();
        handshake(url, &ticket(), &user.to_string(), signals, callers).await
    });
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
    assert_eq!((hello["op"].clone(), hello["d"]["server_id"].clone()), (json!(0), json!("10")));
    (call, seat, hello)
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

    #[tokio::test]
    async fn two_people_are_let_into_a_call_and_one_hears_the_other() {
        let (one, mut a, hello) = come(1).await;
        assert_eq!(hello["d"]["max_dave_protocol_version"], 1);
        let (two, mut b, _) = come(2).await;
        a.seat(100).await;
        b.seat(200).await;
        let (mut one, two) = (one.await.unwrap().unwrap(), two.await.unwrap().unwrap());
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

        // it asks the first to let the second in. the group goes by the channel, not the server
        let crypto = OpenMlsRustCrypto::default();
        let package = KeyPackageIn::tls_deserialize_exact_bytes(&package).unwrap();
        let package = package.validate(crypto.crypto(), ProtocolVersion::Mls10).unwrap();
        let group = GroupId::from_slice(&11u64.to_be_bytes());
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
        for seat in [&mut a, &mut b] {
            let ready = seat.hear_json().await;
            assert_eq!(ready, json!({ "op": 23, "d": { "transition_id": 7 } }));
        }

        // nothing is said until everybody is ready, and it is never said in the clear
        let mut packet = [0u8; 512];
        one.send_frame(b"too early").await.unwrap();
        assert!(a.udp.try_recv_from(&mut packet).is_err(), "sound went out without a key");
        for seat in [&mut a, &mut b] {
            seat.say(json!({ "op": 22, "seq": 9, "d": { "transition_id": 7 } })).await;
        }
        b.say(json!({ "op": 5, "d": { "speaking": 1, "ssrc": 100, "user_id": "1" } })).await;

        // the heartbeat says how far the client has heard, which is when it has the keys
        for seat in [&mut a, &mut b] {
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

        one.send_frame(b"an opus frame").await.unwrap();
        let (length, _) = a.udp.recv_from(&mut packet).await.unwrap();
        let (_, _, sealed) = packet::open(&two.key, &packet[..length]).unwrap();
        assert_ne!(sealed, b"an opus frame", "the server can hear it");
        let keys = two.dave.as_ref().expect("a group");
        let mut keys = keys.lock().await;
        assert_eq!(keys.user_for(100), Some(1));
        assert_eq!(keys.decrypt_opus(1, &sealed).unwrap(), b"an opus frame");
    }
}
