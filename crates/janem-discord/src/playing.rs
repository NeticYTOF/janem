//! "Playing ...": other programs on this machine say what they are doing over a local pipe, the
//! one they would use to tell Discord's own client, and janem passes it on. Off unless
//! `rich_presence = true` is in the config, and it stays out of the way when Discord has the pipe.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use crate::client::Command;
use crate::rest::Rest;

/// a frame longer than this is not an activity
const MOST: u32 = 64 * 1024;
/// apps say something on every keystroke, and discord wants to hear it far less often
const APART: Duration = Duration::from_secs(4);

pub(crate) fn start(rest: Arc<Rest>, commands: mpsc::Sender<Command>) {
    let (said, mut heard) = watch::channel(None::<Value>);
    tokio::spawn(async move {
        while heard.changed().await.is_ok() {
            let activity = heard.borrow_and_update().clone();
            if commands.send(Command::Playing(activity)).await.is_err() {
                return;
            }
            tokio::time::sleep(APART).await;
        }
    });
    tokio::spawn(async move {
        if let Err(err) = listen(rest, said).await {
            tracing::warn!(%err, "rich presence is off: the pipe is taken or cannot be made");
        }
    });
}

#[cfg(windows)]
async fn listen(rest: Arc<Rest>, said: watch::Sender<Option<Value>>) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let path = r"\\.\pipe\discord-ipc-0";
    let mut next = ServerOptions::new().first_pipe_instance(true).create(path)?;
    let owner = Arc::new(AtomicU64::new(0));
    let mut me = 0u64;
    loop {
        next.connect().await?;
        let pipe = std::mem::replace(&mut next, ServerOptions::new().create(path)?);
        me += 1;
        tokio::spawn(talk(pipe, Arc::clone(&rest), said.clone(), Arc::clone(&owner), me));
    }
}

#[cfg(unix)]
async fn listen(rest: Arc<Rest>, said: watch::Sender<Option<Value>>) -> std::io::Result<()> {
    // only the runtime folder: it is this user's alone
    let folder = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| std::io::Error::other("no runtime folder"))?;
    let path = std::path::Path::new(&folder).join("discord-ipc-0");
    if tokio::net::UnixStream::connect(&path).await.is_ok() {
        return Err(std::io::Error::other("discord is listening there"));
    }
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    let owner = Arc::new(AtomicU64::new(0));
    let mut me = 0u64;
    loop {
        let (pipe, _) = listener.accept().await?;
        me += 1;
        tokio::spawn(talk(pipe, Arc::clone(&rest), said.clone(), Arc::clone(&owner), me));
    }
}

/// one program, until it goes. what it said it was doing goes with it
async fn talk(
    mut pipe: impl AsyncRead + AsyncWrite + Unpin,
    rest: Arc<Rest>,
    said: watch::Sender<Option<Value>>,
    owner: Arc<AtomicU64>,
    me: u64,
) {
    let mut app = String::new();
    let mut name = String::new();
    while let Ok((kind, body)) = read(&mut pipe).await {
        let reply = match kind {
            // hello
            0 => {
                app = body.get("client_id").and_then(Value::as_str).unwrap_or_default().to_owned();
                if app.is_empty() || !app.bytes().all(|byte| byte.is_ascii_digit()) {
                    return;
                }
                let found = rest.read(&format!("/oauth2/applications/{app}/rpc")).await;
                name = found.ok().and_then(|found| Some(found.get("name")?.as_str()?.to_owned())).unwrap_or_default();
                (1, json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1, "config": {},
                    "user": { "id": "0", "username": "janem", "discriminator": "0" } } }))
            }
            1 if body.get("cmd").and_then(Value::as_str) == Some("SET_ACTIVITY") => {
                let asked = body.pointer("/args/activity").filter(|asked| asked.is_object());
                // what is showing belongs to the app that put it there: another app going away,
                // or clearing its own, must not take this one's down
                if asked.is_some() || owner.load(Ordering::Relaxed) == me {
                    let _ = said.send(asked.map(|asked| activity(asked, &app, &name)));
                }
                owner.store(if asked.is_some() { me } else { 0 }, Ordering::Relaxed);
                (1, json!({ "cmd": "SET_ACTIVITY", "data": asked, "evt": null, "nonce": body.get("nonce") }))
            }
            // a ping
            3 => (4, body),
            1 => (1, json!({ "cmd": body.get("cmd"), "data": null, "evt": null, "nonce": body.get("nonce") })),
            _ => break,
        };
        if write(&mut pipe, reply.0, &reply.1).await.is_err() {
            break;
        }
    }
    if owner.load(Ordering::Relaxed) == me {
        let _ = said.send(None);
        owner.store(0, Ordering::Relaxed);
    }
}

async fn read(pipe: &mut (impl AsyncRead + Unpin)) -> std::io::Result<(u32, Value)> {
    let kind = pipe.read_u32_le().await?;
    let long = pipe.read_u32_le().await?;
    if long > MOST {
        return Err(std::io::Error::other("too long"));
    }
    let mut bytes = vec![0; long as usize];
    pipe.read_exact(&mut bytes).await?;
    Ok((kind, serde_json::from_slice(&bytes)?))
}

async fn write(pipe: &mut (impl AsyncWrite + Unpin), kind: u32, body: &Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(body)?;
    pipe.write_u32_le(kind).await?;
    pipe.write_u32_le(bytes.len() as u32).await?;
    pipe.write_all(&bytes).await?;
    pipe.flush().await
}

/// what an app asked to show, as the gateway takes it: only the parts meant to be seen
fn activity(asked: &Value, app: &str, name: &str) -> Value {
    let mut out = json!({ "application_id": app, "name": if name.is_empty() { "a game" } else { name }, "type": 0 });
    for part in ["details", "state", "timestamps", "assets", "party"] {
        if let Some(value) = asked.get(part) {
            out[part] = value.clone();
        }
    }
    out
}

/// the presence with what is being played put after the custom status
pub(crate) fn with(mut presence: Value, playing: Option<&Value>) -> Value {
    if let (Some(playing), Some(list)) =
        (playing, presence.pointer_mut("/d/activities").and_then(Value::as_array_mut))
    {
        list.push(playing.clone());
    }
    presence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_app_says_what_it_is_doing_and_it_goes_when_the_app_does() {
        let (mut app, ours) = tokio::io::duplex(4096);
        let (said, heard) = watch::channel(None);
        let rest = Arc::new(Rest::with_base("t".to_owned(), "http://127.0.0.1:1").expect("a client"));
        let served = tokio::spawn(talk(ours, rest, said, Arc::new(AtomicU64::new(1)), 1));
        write(&mut app, 0, &json!({ "v": 1, "client_id": "55" })).await.expect("hello");
        assert_eq!(read(&mut app).await.expect("ready").1["evt"], "READY");
        let doing = json!({ "cmd": "SET_ACTIVITY", "nonce": "1", "args": { "activity": { "details": "editing", "secrets": {} } } });
        write(&mut app, 1, &doing).await.expect("set");
        assert_eq!(read(&mut app).await.expect("answered").1["nonce"], "1");
        let now = heard.borrow().clone().expect("an activity");
        assert_eq!((now["details"].as_str(), now["name"].as_str(), now.get("secrets")), (Some("editing"), Some("a game"), None));
        drop(app);
        served.await.expect("served");
        assert!(heard.borrow().is_none());
    }

    #[tokio::test]
    async fn one_app_going_away_does_not_clear_what_another_app_is_playing() {
        let (said, heard) = watch::channel(None);
        let rest = Arc::new(Rest::with_base("t".to_owned(), "http://127.0.0.1:1").expect("a client"));
        let owner = Arc::new(AtomicU64::new(0));
        let hello = json!({ "v": 1, "client_id": "55" });
        // the app that says what it is doing
        let (mut first, ours) = tokio::io::duplex(4096);
        let one = tokio::spawn(talk(ours, Arc::clone(&rest), said.clone(), Arc::clone(&owner), 1));
        write(&mut first, 0, &hello).await.expect("hello");
        assert_eq!(read(&mut first).await.expect("ready").1["evt"], "READY");
        let doing = json!({ "cmd": "SET_ACTIVITY", "nonce": "1", "args": { "activity": { "details": "editing" } } });
        write(&mut first, 1, &doing).await.expect("set");
        assert_eq!(read(&mut first).await.expect("answered").1["nonce"], "1");
        // a second app that never sets anything, and goes away
        let (mut second, theirs) = tokio::io::duplex(4096);
        let two = tokio::spawn(talk(theirs, Arc::clone(&rest), said.clone(), Arc::clone(&owner), 2));
        write(&mut second, 0, &hello).await.expect("hello");
        assert_eq!(read(&mut second).await.expect("ready").1["evt"], "READY");
        drop(second);
        two.await.expect("served");
        assert_eq!(
            heard.borrow().as_ref().and_then(|now| now["details"].as_str()),
            Some("editing"),
            "the first app is still running, so what it is playing stays"
        );
        // and when the app that put it there goes, it goes
        drop(first);
        one.await.expect("served");
        assert!(heard.borrow().is_none());
    }
}
