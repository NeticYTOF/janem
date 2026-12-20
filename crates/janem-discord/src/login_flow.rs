
//! The sign-in flow as a state machine, with the window behind a trait.
//!
//! The logic is testable without a browser: [`capture_session`] polls a
//! [`LoginWindow`] until the page is signed in, the person closes it, or it takes
//! too long, and every one of those endings is a [`LoginEnding`] the interface
//! knows how to draw.

use std::time::{Duration, Instant};

use crate::auth::{LoginStep, parse_captured};
use crate::error::Error;

/// the command line flag that turns the binary into the sign-in window process
pub const WINDOW_FLAG: &str = "--login-window";

/// the window janem opens for sign-in
pub trait LoginWindow {
    /// open the page
    fn open(&mut self) -> Result<(), Error>;
    /// read what the page's own session holds, or `None` when it is not signed in
    fn capture(&mut self) -> Result<Option<String>, Error>;
    /// is the window still open
    fn is_open(&self) -> bool;
    /// close it and free what it holds
    fn close(&mut self);
}

/// how a sign-in attempt ended
///
/// the debug form never shows the session: this value travels through the
/// interface and can end up in a log line, and a token in a log is a token loose
#[derive(Clone, PartialEq, Eq)]
pub enum LoginEnding {
    /// a session was captured and stored
    SignedIn(String),
    /// the window was closed before the page was signed in
    ClosedEarly,
    /// nothing happened for long enough that janem stopped waiting
    TimedOut,
}

impl std::fmt::Debug for LoginEnding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedIn(_) => formatter.write_str("SignedIn(<session redacted>)"),
            Self::ClosedEarly => formatter.write_str("ClosedEarly"),
            Self::TimedOut => formatter.write_str("TimedOut"),
        }
    }
}

/// poll the window until it has a session, is closed, or times out.
///
/// `report` is called with each state change so the interface can show it.
pub fn capture_session<W: LoginWindow>(
    window: &mut W,
    poll: Duration,
    timeout: Duration,
    mut report: impl FnMut(LoginStep),
) -> Result<LoginEnding, Error> {
    report(LoginStep::Opening);
    window.open()?;
    report(LoginStep::Waiting);

    let started = Instant::now();
    let mut capturing = false;
    loop {
        if !window.is_open() {
            return Ok(LoginEnding::ClosedEarly);
        }
        match window.capture()? {
            Some(raw) => match parse_captured(&raw) {
                Some(token) => {
                    if !capturing {
                        capturing = true;
                        report(LoginStep::Capturing);
                    }
                    window.close();
                    return Ok(LoginEnding::SignedIn(token));
                }
                None => {}
            },
            None => {}
        }
        if started.elapsed() > timeout {
            window.close();
            return Ok(LoginEnding::TimedOut);
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a window that answers from a script, so the flow can be tested with no
    /// browser at all
    struct FakeWindow {
        answers: Vec<Option<String>>,
        index: usize,
        open: bool,
        opened: bool,
        closed: bool,
        /// close the window after this many captures, like a person clicking the x
        closes_after: Option<usize>,
    }

    impl FakeWindow {
        fn with(answers: Vec<Option<String>>) -> Self {
            Self { answers, index: 0, open: false, opened: false, closed: false, closes_after: None }
        }
    }

    impl LoginWindow for FakeWindow {
        fn open(&mut self) -> Result<(), Error> {
            self.opened = true;
            self.open = true;
            Ok(())
        }
        fn capture(&mut self) -> Result<Option<String>, Error> {
            let answer = self.answers.get(self.index).cloned().unwrap_or(None);
            self.index += 1;
            if self.closes_after == Some(self.index) {
                self.open = false;
            }
            Ok(answer)
        }
        fn is_open(&self) -> bool {
            self.open
        }
        fn close(&mut self) {
            self.closed = true;
            self.open = false;
        }
    }

    #[test]
    fn a_signed_in_page_ends_with_a_token_and_a_closed_window() {
        let mut window = FakeWindow::with(vec![
            None,
            Some(r#""mfa.abcdefghijklmnopqrstuvwxyz0123456789""#.to_owned()),
        ]);
        let mut steps = Vec::new();
        let ending = capture_session(
            &mut window,
            Duration::from_millis(1),
            Duration::from_secs(5),
            |step| steps.push(step),
        )
        .unwrap();
        assert_eq!(
            ending,
            LoginEnding::SignedIn("mfa.abcdefghijklmnopqrstuvwxyz0123456789".to_owned())
        );
        assert!(window.opened && window.closed);
        assert!(steps.contains(&LoginStep::Waiting));
        assert!(steps.contains(&LoginStep::Capturing));
    }

    #[test]
    fn closing_the_window_early_is_not_an_error() {
        let mut window = FakeWindow::with(vec![None, None, None]);
        window.closes_after = Some(1);
        let ending = capture_session(
            &mut window,
            Duration::from_millis(1),
            Duration::from_secs(5),
            |_| {},
        )
        .unwrap();
        assert_eq!(ending, LoginEnding::ClosedEarly);
    }

    #[test]
    fn waiting_forever_ends_in_a_timeout_and_a_closed_window() {
        let mut window = FakeWindow::with(vec![None; 1000]);
        let ending = capture_session(
            &mut window,
            Duration::from_millis(1),
            Duration::from_millis(5),
            |_| {},
        )
        .unwrap();
        assert_eq!(ending, LoginEnding::TimedOut);
        assert!(window.closed);
    }
}
