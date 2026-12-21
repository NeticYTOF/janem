//! The sign-in window: a webview janem owns, on discord's own login page.
//!
//! Two pieces:
//!
//! - [`run_window`] is the window process. It opens the page, injects a small
//!   poller that hands the page's own session to the host as soon as the page is
//!   signed in, prints the session to stdout and exits. Exiting is the point: the
//!   webview's memory goes with the process.
//! - [`capture`] is what the client calls. It spawns that window process, waits for
//!   it, and turns its exit into a [`LoginEnding`].
//!
//! The window is ours, the page is discord's, and nothing reads another program's
//! cookie store.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

use crate::auth::{LOGIN_URL, parse_captured};
use crate::error::Error;
use crate::login_flow::LoginEnding;

/// the window's title, so it is obvious which window is the login
pub const WINDOW_TITLE: &str = "janem - sign in to discord";

pub use crate::login_flow::WINDOW_FLAG;

/// how often the page's session is read while the window is open
const POLL: Duration = Duration::from_millis(700);

/// injected into every page: read the session discord's own client keeps, and hand
/// it over the moment it exists. discord stores it as a json string, so the host
/// gets the quoted form and [`parse_captured`] unquotes it.
pub const POLL_JS: &str = r#"
(function () {
  if (window.__janemPolling) { return; }
  window.__janemPolling = true;
  // a one line report of what actually loaded, so a failed page is visible in the
  // log instead of silently showing a blank window
  setTimeout(function () {
    try { window.ipc.postMessage('__page__' + document.title + ' | ' + location.host); } catch (e) {}
  }, 1800);
  setInterval(function () {
    try {
      var raw = window.localStorage.getItem('token');
      if (raw && raw !== 'null' && raw.length > 20) {
        window.ipc.postMessage(raw);
      }
    } catch (e) {}
  }, 700);
})();
"#;

/// exit code the window process uses when it captured a session
pub const EXIT_CAPTURED: i32 = 0;
/// exit code when the person closed the window first
pub const EXIT_CLOSED: i32 = 2;
/// exit code when the window sat unsigned long enough
pub const EXIT_TIMEOUT: i32 = 3;

/// run the window process. returns only if the window could not open; a real run
/// ends by exiting the process, which is what frees the webview.
pub fn run_window(timeout: Duration) -> Result<(), Error> {
    let captured: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let closed = Arc::new(AtomicBool::new(false));

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(540.0, 760.0))
        .build(&event_loop)
        .map_err(|e| Error::Internal(format!("sign-in window: {e}")))?;

    let sink = Arc::clone(&captured);
    // kept alive for the life of the window, which is why it is bound and not dropped
    let _webview = WebViewBuilder::new()
        .with_url(LOGIN_URL)
        .with_initialization_script(POLL_JS)
        .with_ipc_handler(move |request| {
            let body = request.body().to_string();
            if let Some(page) = body.strip_prefix("__page__") {
                eprintln!("sign-in page: {page}");
                return;
            }
            if parse_captured(&body).is_some() {
                *sink.lock().expect("capture lock") = Some(body);
            }
        })
        .build(&window)
        .map_err(|e| Error::Internal(format!("sign-in webview: {e}")))?;

    let deadline = Instant::now() + timeout;
    let captured_for_loop = Arc::clone(&captured);
    let closed_for_loop = Arc::clone(&closed);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + POLL);
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                closed_for_loop.store(true, Ordering::Relaxed);
                finish(None, EXIT_CLOSED);
            }
            Event::MainEventsCleared => {
                if let Some(raw) = captured_for_loop.lock().expect("capture lock").take() {
                    finish(Some(raw), EXIT_CAPTURED);
                }
                if Instant::now() > deadline {
                    finish(None, EXIT_TIMEOUT);
                }
            }
            _ => {}
        }
    });
}

/// print the session and leave, so the webview's memory is released with the process
fn finish(raw: Option<String>, code: i32) -> ! {
    use std::io::Write;
    if let Some(raw) = raw {
        let mut out = std::io::stdout();
        let _ = out.write_all(raw.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
    std::process::exit(code)
}

/// open the sign-in window in its own process and wait for it
pub fn capture(_timeout: Duration) -> Result<LoginEnding, Error> {
    let exe = std::env::current_exe()
        .map_err(|e| Error::Internal(format!("cannot find this program: {e}")))?;
    let child = Command::new(exe)
        .arg(WINDOW_FLAG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| Error::Internal(format!("cannot open the sign-in window: {e}")))?;

    let output = child
        .wait_with_output()
        .map_err(|e| Error::Internal(format!("sign-in window: {e}")))?;

    let text = String::from_utf8_lossy(&output.stdout);
    match output.status.code() {
        Some(EXIT_CAPTURED) => match parse_captured(text.trim()) {
            Some(token) => Ok(LoginEnding::SignedIn(token)),
            None => Ok(LoginEnding::ClosedEarly),
        },
        Some(EXIT_CLOSED) => Ok(LoginEnding::ClosedEarly),
        Some(EXIT_TIMEOUT) => Ok(LoginEnding::TimedOut),
        _ => Err(Error::Internal(
            "the sign-in window closed without a session".to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_says_which_window_it_is() {
        assert!(WINDOW_TITLE.contains("sign in"));
        assert!(LOGIN_URL.starts_with("https://discord.com"));
    }

    #[test]
    fn the_poller_hands_over_the_pages_own_session() {
        assert!(POLL_JS.contains("localStorage.getItem('token')"));
        assert!(POLL_JS.contains("window.ipc.postMessage"));
    }
}
