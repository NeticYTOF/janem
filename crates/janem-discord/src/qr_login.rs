//! Signing in with a code scanned by the discord app on a phone.
//!
//! janem makes a key pair and tells discord the public half. discord proves it is talking to
//! the holder of the other half, then gives a name for the handshake, and that name in an
//! address is the code. The phone scans it, says who it is and asks its owner, and what
//! comes back is a ticket that one request turns into a session. Everything about the person
//! arrives encrypted to the key made here, which never leaves this process and is dropped
//! with the connection.
//!
//! [`Handshake`] is all of that as messages in and answers out. The socket is [`run`].

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use rsa::pkcs8::EncodePublicKey;
use rsa::{Oaep, PrivateKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc::Sender;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use zeroize::Zeroizing;

use crate::password_login::{http, post, refusal};
use crate::rest::{API_BASE, USER_AGENT};
use crate::sign_in::{LoginEvent, QrCode};

const GATEWAY: &str = "wss://remote-auth-gateway.discord.gg/?v=2";
/// the gateway only talks to the page this belongs to
const ORIGIN: &str = "https://discord.com";
/// how many more codes are fetched after the first runs out, before it is taken that nobody
/// is there
const AGAIN: u8 = 3;
/// how the gateway closes a handshake nobody finished in time
const RAN_OUT: u16 = 4003;
/// how long the gateway has to open the door and say hello
const PATIENCE: Duration = Duration::from_secs(20);

/// what to do about a message
#[derive(Debug, PartialEq)]
enum Answer {
    Nothing,
    /// say this back
    Send(Value),
    /// say this back, and keep saying hello this often
    Hello(Value, Duration),
    Show(QrCode),
    Scanned(String),
    /// the phone said yes, and this is what proves it
    Ticket(Zeroizing<String>),
    Cancelled,
    /// the last hello was heard
    Heard,
}

/// one handshake: a key pair, and what each message means to whoever holds it
struct Handshake {
    key: PrivateKey,
    /// the public half, as the gateway wants it
    public: Vec<u8>,
}

impl Handshake {
    fn new(bits: usize) -> Result<Self, String> {
        let broken = "this machine could not make a key for the handshake";
        let key = PrivateKey::new(&mut getrandom::SysRng, bits)
            .map_err(|_| broken.to_owned())?;
        let public = key.to_public_key().to_public_key_der().map_err(|_| broken.to_owned())?;
        Ok(Self { public: public.as_bytes().to_vec(), key })
    }

    /// what discord has to call this handshake, if it was given this key and no other
    fn name(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(&self.public))
    }

    fn open(&self, sealed: &Value) -> Result<Zeroizing<Vec<u8>>, String> {
        sealed
            .as_str()
            .and_then(|sealed| STANDARD.decode(sealed).ok())
            .and_then(|sealed| self.key.decrypt(Oaep::<Sha256>::new(), &sealed).ok())
            .map(Zeroizing::new)
            .ok_or_else(|| "discord sent something this handshake cannot open, try again".to_owned())
    }

    fn open_text(&self, sealed: &Value) -> Result<Zeroizing<String>, String> {
        let bytes = self.open(sealed)?;
        std::str::from_utf8(&bytes)
            .map(|text| Zeroizing::new(text.to_owned()))
            .map_err(|_| "discord sent something janem could not read, try again".to_owned())
    }

    /// a message came in
    fn heard(&self, text: &str) -> Result<Answer, String> {
        let message: Value = serde_json::from_str(text)
            .map_err(|_| "discord sent something janem could not read, try again".to_owned())?;
        Ok(match message["op"].as_str().unwrap_or_default() {
            "hello" => {
                let every = message["heartbeat_interval"].as_u64().unwrap_or(40_000).max(1_000);
                let init = json!({ "op": "init", "encoded_public_key": STANDARD.encode(&self.public) });
                Answer::Hello(init, Duration::from_millis(every))
            }
            "nonce_proof" => {
                let nonce = self.open(&message["encrypted_nonce"])?;
                let proof = URL_SAFE_NO_PAD.encode(&*nonce);
                Answer::Send(json!({ "op": "nonce_proof", "nonce": proof }))
            }
            "pending_remote_init" => {
                // a name that is not the name of this key is somebody else's handshake, and
                // a phone that scanned it would sign them in
                let name = message["fingerprint"].as_str().unwrap_or_default();
                if name != self.name() {
                    return Err("the code did not match this handshake, so it was not shown. try again".into());
                }
                Answer::Show(QrCode::of(&format!("{ORIGIN}/ra/{name}"))?)
            }
            "pending_ticket" => {
                // the id, the number after the name, the picture, and the name
                let who = self.open_text(&message["encrypted_user_payload"])?;
                let parts: Vec<&str> = who.splitn(4, ':').collect();
                match parts[..] {
                    [_, "0" | "", _, name] => Answer::Scanned(name.to_owned()),
                    [_, number, _, name] => Answer::Scanned(format!("{name}#{number}")),
                    _ => Answer::Nothing,
                }
            }
            "pending_login" => match message["ticket"].as_str() {
                Some(ticket) => Answer::Ticket(Zeroizing::new(ticket.to_owned())),
                None => return Err("the phone said yes but discord sent no ticket, try again".into()),
            },
            "cancel" => Answer::Cancelled,
            "heartbeat_ack" => Answer::Heard,
            _ => Answer::Nothing,
        })
    }

    /// what came of handing the ticket in
    fn exchanged(&self, status: u16, body: &str) -> LoginEvent {
        if !(200..300).contains(&status) {
            return LoginEvent::Refused(refusal(status, body));
        }
        let answer: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        match self.open_text(&answer["encrypted_token"]) {
            Ok(token) => LoginEvent::SignedIn(token.as_str().into()),
            Err(why) => LoginEvent::Refused(why),
        }
    }
}

/// how one connection ended
#[derive(Debug, PartialEq)]
enum Ending {
    /// with an answer, one way or the other
    Said(LoginEvent),
    /// with nobody having scanned it, or the line gone quiet. there is another code to be had
    RanOut,
}

/// how a connection the gateway closed ended
fn closed(code: Option<u16>) -> Result<Ending, String> {
    match code {
        Some(RAN_OUT) => Ok(Ending::RanOut),
        Some(code) => Err(format!("discord closed the handshake ({code}), try again")),
        None => Err("the connection to discord dropped, try again".to_owned()),
    }
}

/// which code comes after one that ran out, if there is one
fn after(again: u8) -> LoginEvent {
    if again < AGAIN {
        LoginEvent::QrExpired { again: again + 1, of: AGAIN }
    } else {
        LoginEvent::Refused(format!("nobody scanned any of {} codes, so janem stopped asking for more", AGAIN + 1))
    }
}

/// draw codes until somebody scans one
pub(crate) async fn run(events: Sender<LoginEvent>) -> LoginEvent {
    let mut again = 0;
    loop {
        match connection(&events).await {
            Ok(Ending::Said(event)) => return event,
            Ok(Ending::RanOut) => match after(again) {
                next @ LoginEvent::QrExpired { .. } => {
                    again += 1;
                    let _ = events.send(next).await;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                last => return last,
            },
            Err(why) => return LoginEvent::Refused(why),
        }
    }
}

async fn connection(events: &Sender<LoginEvent>) -> Result<Ending, String> {
    let dropped = || "the connection to discord dropped, try again".to_owned();
    let unreached = || "discord could not be reached, check the connection and try again".to_owned();
    // a key takes a moment of real work, so it is made off to the side while the door opens
    let handshake = tokio::task::spawn_blocking(|| Handshake::new(2048));
    let mut request = GATEWAY.into_client_request().map_err(|_| unreached())?;
    request.headers_mut().insert("Origin", HeaderValue::from_static(ORIGIN));
    request.headers_mut().insert("User-Agent", HeaderValue::from_static(USER_AGENT));
    let (mut socket, _) = tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| "discord did not answer in time, try again".to_owned())?
        .map_err(|_| unreached())?;
    let handshake = handshake.await.map_err(|_| dropped())??;

    // until discord says how often it wants to hear from us, this is how long it has to
    let every = |wait| tokio::time::interval_at(tokio::time::Instant::now() + wait, wait);
    let mut beat = every(PATIENCE);
    let (mut greeted, mut unheard) = (false, false);
    loop {
        let message = tokio::select! {
            _ = beat.tick() => {
                if !greeted {
                    return Err("discord did not answer in time, try again".to_owned());
                }
                if unheard {
                    return Ok(Ending::RanOut);
                }
                unheard = true;
                let hello = json!({ "op": "heartbeat" }).to_string();
                socket.send(Message::text(hello)).await.map_err(|_| dropped())?;
                continue;
            }
            message = socket.next() => message,
        };
        let text = match message {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(frame))) => return closed(frame.map(|frame| frame.code.into())),
            Some(Ok(_)) => continue,
            Some(Err(_)) | None => return closed(None),
        };
        match handshake.heard(&text)? {
            Answer::Nothing => {}
            Answer::Heard => unheard = false,
            Answer::Send(reply) => {
                socket.send(Message::text(reply.to_string())).await.map_err(|_| dropped())?;
            }
            Answer::Hello(reply, interval) => {
                greeted = true;
                beat = every(interval);
                socket.send(Message::text(reply.to_string())).await.map_err(|_| dropped())?;
            }
            Answer::Show(code) => {
                let _ = events.send(LoginEvent::Qr(code)).await;
            }
            Answer::Scanned(name) => {
                let _ = events.send(LoginEvent::QrScanned(name)).await;
            }
            Answer::Cancelled => return Ok(Ending::Said(LoginEvent::QrCancelled)),
            Answer::Ticket(ticket) => {
                let _ = events.send(LoginEvent::QrConfirmed).await;
                let _ = socket.close(None).await;
                // this one carries the handshake's own fingerprint, so the default on
                // the client is only what every request before a session carries
                let request = http()
                    .await?
                    .post(format!("{API_BASE}/users/@me/remote-auth/login"))
                    .header("X-Fingerprint", handshake.name())
                    .json(&json!({ "ticket": ticket.as_str() }));
                let (status, body) = post(request).await?;
                return Ok(Ending::Said(handshake.exchanged(status, &body)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    /// one key for all of these, made on the spot. it is half the size a real one is, which
    /// is quicker to make and does everything the same
    fn handshake() -> &'static Handshake {
        static ONE: OnceLock<Handshake> = OnceLock::new();
        ONE.get_or_init(|| Handshake::new(1024).unwrap())
    }

    /// what discord would do with the public half
    fn sealed(words: &str) -> String {
        let public = handshake().key.to_public_key();
        STANDARD.encode(public.encrypt(&mut getrandom::SysRng, Oaep::<Sha256>::new(), words.as_bytes()).unwrap())
    }

    fn heard(message: Value) -> Result<Answer, String> {
        handshake().heard(&message.to_string())
    }

    #[test]
    fn a_handshake_goes_from_hello_to_a_code() {
        let Ok(Answer::Hello(init, every)) = heard(json!({"op": "hello", "heartbeat_interval": 41250}))
        else {
            panic!("a hello was not answered")
        };
        assert_eq!((init["op"].as_str(), every), (Some("init"), Duration::from_millis(41_250)));
        // the key it is sent is the one the handshake is named after
        let public = STANDARD.decode(init["encoded_public_key"].as_str().unwrap()).unwrap();
        assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(&public)), handshake().name());

        let proof = heard(json!({"op": "nonce_proof", "encrypted_nonce": sealed("a nonce")}));
        let nonce = URL_SAFE_NO_PAD.encode("a nonce");
        assert_eq!(proof, Ok(Answer::Send(json!({"op": "nonce_proof", "nonce": nonce}))));

        let name = handshake().name();
        let shown = heard(json!({"op": "pending_remote_init", "fingerprint": name}));
        assert_eq!(shown, Ok(Answer::Show(QrCode::of(&format!("https://discord.com/ra/{name}")).unwrap())));
    }

    #[test]
    fn a_code_for_somebody_elses_handshake_is_never_shown() {
        for name in ["", "somebody-else"] {
            assert!(heard(json!({"op": "pending_remote_init", "fingerprint": name})).is_err());
        }
    }

    #[test]
    fn a_scan_says_who_and_a_yes_brings_a_ticket() {
        let scan = |who: &str| heard(json!({"op": "pending_ticket", "encrypted_user_payload": sealed(who)}));
        assert_eq!(scan("1:0:0:someone"), Ok(Answer::Scanned("someone".into())));
        assert_eq!(scan("1:0042:0:some:one"), Ok(Answer::Scanned("some:one#0042".into())));
        assert_eq!(scan("nobody"), Ok(Answer::Nothing));
        let yes = heard(json!({"op": "pending_login", "ticket": "a ticket"}));
        assert_eq!(yes, Ok(Answer::Ticket(Zeroizing::new("a ticket".into()))));
        assert!(heard(json!({"op": "pending_login"})).is_err());
        assert_eq!(heard(json!({"op": "cancel"})), Ok(Answer::Cancelled));
        assert_eq!(heard(json!({"op": "heartbeat_ack"})), Ok(Answer::Heard));
        assert_eq!(heard(json!({"op": "something new"})), Ok(Answer::Nothing));
    }

    #[test]
    fn a_ticket_becomes_a_session_or_a_reason() {
        let body = json!({"encrypted_token": sealed("made up")}).to_string();
        assert_eq!(handshake().exchanged(200, &body), LoginEvent::SignedIn("made up".into()));
        let why = |status, body: &str| match handshake().exchanged(status, body) {
            LoginEvent::Refused(why) => why,
            other => panic!("not a refusal: {other:?}"),
        };
        assert!(why(400, r#"{"captcha_key":["x"],"captcha_rqtoken":"hidden"}"#).contains("captcha"));
        for (status, body) in [(200, "{}"), (200, "hidden"), (200, r#"{"encrypted_token":"aGlkZGVu"}"#), (500, "hidden")] {
            assert!(!why(status, body).contains("hidden"));
        }
    }

    #[test]
    fn a_message_that_makes_no_sense_is_a_reason_and_not_a_panic() {
        assert!(handshake().heard("not json").is_err());
        assert_eq!(handshake().heard("[]"), Ok(Answer::Nothing));
        assert!(heard(json!({"op": "nonce_proof"})).is_err());
        assert!(heard(json!({"op": "nonce_proof", "encrypted_nonce": "!!"})).is_err());
        assert!(heard(json!({"op": "pending_ticket", "encrypted_user_payload": "AAAA"})).is_err());
    }

    #[test]
    fn a_code_that_runs_out_is_replaced_three_times_and_then_it_stops() {
        assert_eq!(closed(Some(4003)), Ok(Ending::RanOut));
        for code in [None, Some(4001), Some(1006)] {
            assert!(closed(code).is_err());
        }
        for again in 0..3 {
            assert_eq!(after(again), LoginEvent::QrExpired { again: again + 1, of: 3 });
        }
        assert!(matches!(after(3), LoginEvent::Refused(why) if why.contains("nobody scanned")));
    }

    /// the one part of this that can be tried against discord without an account: getting a
    /// code. run it by hand with `cargo test -p janem-discord -- --ignored the_real_gateway`
    #[tokio::test]
    #[ignore = "talks to discord"]
    async fn the_real_gateway_gives_a_code() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let task = tokio::spawn(run(tx));
        let first = tokio::time::timeout(Duration::from_secs(40), rx.recv()).await.expect("an answer");
        if first.is_none() {
            panic!("no code: {:?}", task.await);
        }
        task.abort();
        assert!(matches!(first, Some(LoginEvent::Qr(code)) if code.size == 33));
    }
}
