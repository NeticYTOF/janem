//! What runs a sign-in attempt while the screen goes on being drawn.
//!
//! One attempt at a time. Starting another, or stopping, drops the one that was running and
//! the line it was talking on, so an answer that comes late has nobody to come to.

use std::future::Future;

use tokio::sync::mpsc::{Receiver, Sender, channel, error::TryRecvError};
use tokio::task::JoinHandle;

use crate::error::ErrorClass;
use crate::rest::Rest;
use crate::sign_in::{LoginEvent, LoginRequest, Secret};
use crate::{password_login, qr_login};

/// the attempt that is running, if one is
#[derive(Default)]
pub struct LoginDriver {
    runtime: Option<tokio::runtime::Runtime>,
    attempt: Option<(Receiver<LoginEvent>, JoinHandle<()>)>,
    /// why the last attempt could not even start
    stuck: Option<String>,
}

impl LoginDriver {
    /// do what the machine asked for. opening the window and keeping a session are for
    /// whoever owns the terminal, so they only stop what was running
    pub fn start(&mut self, request: LoginRequest) {
        match request {
            LoginRequest::CheckToken(token) => self.run(|_| check_token(token)),
            LoginRequest::CheckPassword { login, password } => {
                self.run(|_| password_login::check_password(login, password));
            }
            LoginRequest::SendSms { ticket } => self.run(|_| password_login::send_sms(ticket)),
            LoginRequest::CheckCode { method, code, ticket, instance } => {
                self.run(|_| password_login::check_code(method, code, ticket, instance));
            }
            LoginRequest::FetchQr => self.run(qr_login::run),
            LoginRequest::Stop | LoginRequest::OpenWindow | LoginRequest::Keep(_) | LoginRequest::Leave => {
                self.stop();
            }
        }
    }

    /// what has happened since it was last asked, one thing at a time
    pub fn next(&mut self) -> Option<LoginEvent> {
        if let Some(why) = self.stuck.take() {
            return Some(LoginEvent::Refused(why));
        }
        let (events, _) = self.attempt.as_mut()?;
        match events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            // every attempt ends in an answer, and this is the end of one
            Err(TryRecvError::Disconnected) => {
                let (_, task) = self.attempt.take()?;
                let runtime = self.runtime.as_ref()?;
                // unless it broke on the way there, and then somebody has to say so
                runtime.block_on(task).err().map(|_| {
                    LoginEvent::Refused("signing in stopped half way through, try again".to_owned())
                })
            }
        }
    }

    fn stop(&mut self) {
        if let Some((_, task)) = self.attempt.take() {
            task.abort();
        }
        self.stuck = None;
    }

    /// run something that reports as it goes and ends in an event
    fn run<F>(&mut self, attempt: impl FnOnce(Sender<LoginEvent>) -> F)
    where
        F: Future<Output = LoginEvent> + Send + 'static,
    {
        self.stop();
        let (events, received) = channel(16);
        if self.runtime.is_none() {
            self.runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .ok();
        }
        let Some(runtime) = &self.runtime else {
            self.stuck = Some("this machine has no room to start signing in, close something".to_owned());
            return;
        };
        let attempt = attempt(events.clone());
        let task = runtime.spawn(async move {
            let last = attempt.await;
            let _ = events.send(last).await;
        });
        self.attempt = Some((received, task));
    }
}

impl Drop for LoginDriver {
    fn drop(&mut self) {
        self.stop();
        // a key being made cannot be interrupted, and nobody should wait for one to quit
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// ask discord whose token this is, which is the only way to know it is anybody's
async fn check_token(token: Secret) -> LoginEvent {
    let asked = async { Rest::new(token.show().to_owned())?.current_user().await };
    match asked.await {
        Ok(_) => LoginEvent::SignedIn(token),
        Err(err) => LoginEvent::Refused(match err.class() {
            ErrorClass::Auth => "discord does not know that token. it may have been signed out since".to_owned(),
            ErrorClass::Network => {
                "discord could not be reached, check the connection and try again".to_owned()
            }
            _ => err.message(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// everything an attempt says until it is over
    fn all(driver: &mut LoginDriver) -> Vec<LoginEvent> {
        let mut out = Vec::new();
        let started = Instant::now();
        while driver.attempt.is_some() {
            out.extend(driver.next());
            assert!(started.elapsed() < Duration::from_secs(10), "it never ended: {out:?}");
            std::thread::yield_now();
        }
        out
    }

    #[test]
    fn an_attempt_reports_as_it_goes_and_then_ends() {
        let mut driver = LoginDriver::default();
        driver.run(|events| async move {
            let _ = events.send(LoginEvent::QrConfirmed).await;
            LoginEvent::SignedIn("made up".into())
        });
        assert_eq!(all(&mut driver), [LoginEvent::QrConfirmed, LoginEvent::SignedIn("made up".into())]);
        assert_eq!(driver.next(), None);
    }

    #[test]
    fn an_attempt_that_breaks_says_so() {
        let mut driver = LoginDriver::default();
        driver.run(|_| async { panic!("on purpose, to see what the screen is told") });
        let said = all(&mut driver);
        assert!(matches!(&said[..], [LoginEvent::Refused(why)] if why.contains("half way")), "{said:?}");
    }

    #[test]
    fn a_stopped_attempt_is_never_heard_from_again() {
        let mut driver = LoginDriver::default();
        driver.run(|_| async { LoginEvent::Refused("too late".into()) });
        driver.start(LoginRequest::Stop);
        assert_eq!(driver.next(), None);
        // and neither is one that another took the place of
        driver.run(|_| async { LoginEvent::Refused("too late".into()) });
        driver.run(|_| async { LoginEvent::QrCancelled });
        assert_eq!(all(&mut driver), [LoginEvent::QrCancelled]);
    }
}
