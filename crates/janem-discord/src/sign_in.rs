//! Signing in, as one state machine with four ways through it.
//!
//! [`SignIn`] is what the login screen draws and [`SignIn::on`] is the only thing that
//! changes it. Everything that can happen is a [`LoginEvent`], whether a person pressed a
//! key or discord answered, and everything it wants done comes back as a [`LoginRequest`].
//! Nothing here opens a connection, so every path and every failure is a list of events.
//!
//! What is typed is a [`Secret`]: wiped when it is let go of and never part of a debug
//! line. A password leaves the machine with the attempt that uses it, so once an attempt
//! has started there is nothing here to keep.

use zeroize::Zeroizing;

use crate::auth::{LoginStep, parse_captured};

/// words nobody but the person typing them should see
///
/// the debug form says how many there are and never which, because events and requests are
/// things that end up in a log line
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// the words themselves, for the one request that needs them
    pub fn show(&self) -> &str {
        &self.0
    }

    /// how many characters there are, which is all the screen says
    pub fn count(&self) -> usize {
        self.0.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn push(&mut self, text: &str) {
        // a string that grows leaves its old self behind in memory. this one moves house by
        // hand so the old one is wiped
        if self.0.len() + text.len() > self.0.capacity() {
            let mut roomy = String::with_capacity((self.0.len() + text.len()).max(128) * 2);
            roomy.push_str(&self.0);
            self.0 = Zeroizing::new(roomy);
        }
        self.0.push_str(text);
    }

    fn pop(&mut self) {
        self.0.pop();
    }

    fn take(&mut self) -> Self {
        std::mem::take(self)
    }

    fn wipe(&mut self) {
        drop(self.take());
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(Zeroizing::new(text.to_owned()))
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} characters>", self.count())
    }
}

/// the ways in, in the order the screen lists them
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    /// discord's own page, in a window janem opens
    #[default]
    Window,
    /// a code scanned with the discord app on a phone
    Qr,
    /// an email or a phone number, and a password
    Password,
    /// a session token somebody already has
    Token,
}

impl Way {
    pub const ALL: [Self; 4] = [Self::Window, Self::Qr, Self::Password, Self::Token];
}

/// where a second factor comes from
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MfaMethod {
    /// the six digits an authenticator app shows
    Totp,
    /// a code discord texts
    Sms,
}

/// what discord hands back when a password was right and is not enough
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub ticket: Secret,
    pub instance: Secret,
    /// what this account can answer with, never empty
    pub methods: Vec<MfaMethod>,
}

/// a QR code as squares, without the margin round it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCode {
    /// how many squares there are along one side
    pub size: usize,
    dark: Vec<bool>,
}

impl QrCode {
    /// the code that says `text`
    pub fn of(text: &str) -> Result<Self, String> {
        // the least error correction there is: a screen has no smudges on it, and a smaller
        // code is one that fits a smaller terminal
        let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L)
            .map_err(|_| "the code discord gave does not fit a QR code".to_owned())?;
        let dark = code.to_colors().into_iter().map(|color| color == qrcode::Color::Dark).collect();
        Ok(Self { size: code.width(), dark })
    }

    /// whether a square is dark. everything outside the code is its light margin
    pub fn dark(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.dark[y * self.size + x]
    }
}

/// what an attempt is in the middle of
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// asking discord whose token it is
    CheckingToken,
    /// the password is on its way
    CheckingPassword,
    /// asking for a text message
    Texting,
    /// the second factor is on its way
    CheckingCode,
    /// asking for a code to draw
    FetchingQr,
    /// the phone said yes and discord is making a session
    Finishing,
}

/// the screen a person is on
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// the four ways in
    Choose,
    /// discord's window, and how far it has got
    Window(LoginStep),
    Token,
    Password,
    /// the password was right, and discord wants to know how it should be backed up
    MfaMethod,
    /// the code from the app or the phone
    MfaCode(MfaMethod),
    Qr,
    /// there is a session, and it is being filed
    Saving,
}

/// everything that can happen while somebody signs in
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginEvent {
    // what the person does
    Up,
    Down,
    /// a row of a list by its number, from nought
    Pick(usize),
    Type(char),
    Paste(Secret),
    Erase,
    NextField,
    Enter,
    Back,
    // what comes back
    /// the window moved on
    Window(LoginStep),
    /// the password was right and there is another step
    NeedsCode(Challenge),
    /// the text message went out, to this much of a number
    CodeSent(Option<String>),
    /// discord wants the account seen to before it will let anybody in
    NeedsAction(Vec<String>),
    /// a code to draw
    Qr(QrCode),
    /// the last code ran out, and this is which of so many more is on its way
    QrExpired { again: u8, of: u8 },
    /// somebody scanned it, and this is who the phone is signed in as
    QrScanned(String),
    /// the phone said yes
    QrConfirmed,
    /// the phone said no
    QrCancelled,
    /// a session discord stands behind
    SignedIn(Secret),
    /// it did not work, in words a person can read
    Refused(String),
}

/// what the machine wants done
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginRequest {
    OpenWindow,
    CheckToken(Secret),
    CheckPassword { login: Secret, password: Secret },
    SendSms { ticket: Secret },
    CheckCode { method: MfaMethod, code: Secret, ticket: Secret, instance: Secret },
    FetchQr,
    /// drop whatever attempt is running
    Stop,
    /// file this session and open the client with it
    Keep(Secret),
    /// nobody is signing in after all
    Leave,
}

/// the sign-in screen
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    pub step: Step,
    /// the row of the list the keys are on: a way in, or a way to back a password up
    pub picked: usize,
    /// what went wrong last, until something else is tried
    pub error: Option<String>,
    /// what is being waited for. nothing can be typed while there is something
    pub doing: Option<Doing>,
    pub token: Secret,
    pub login: Secret,
    pub password: Secret,
    /// whether the keys are in the password rather than the name over it
    pub on_password: bool,
    pub code: Secret,
    /// the number a code was texted to, as much of it as discord gives away
    pub sent_to: Option<String>,
    pub qr: Option<QrCode>,
    /// which code is on its way in place of one that ran out
    pub again: Option<(u8, u8)>,
    /// who the phone that scanned the code is signed in as
    pub scanned: Option<String>,
    /// whether there is a client behind this to go back to, because somebody who is signed in
    /// is adding another account
    pub adding: bool,
    challenge: Option<Challenge>,
}

impl Default for SignIn {
    fn default() -> Self {
        Self {
            step: Step::Choose,
            picked: 0,
            error: None,
            doing: None,
            token: Secret::default(),
            login: Secret::default(),
            password: Secret::default(),
            on_password: false,
            code: Secret::default(),
            sent_to: None,
            qr: None,
            again: None,
            scanned: None,
            adding: false,
            challenge: None,
        }
    }
}

impl SignIn {
    /// the four ways, over a client that is still running when there is one
    pub fn over(running: bool) -> Self {
        Self { adding: running, ..Self::default() }
    }

    /// the four ways, with what went wrong over them
    pub fn failed(why: impl Into<String>) -> Self {
        Self { error: Some(why.into()), ..Self::default() }
    }

    /// discord's window, this far along
    pub fn window(step: LoginStep) -> Self {
        let mut out = Self::default();
        out.on(LoginEvent::Window(step));
        out
    }

    /// what the account can back its password up with
    pub fn methods(&self) -> &[MfaMethod] {
        self.challenge.as_ref().map(|challenge| challenge.methods.as_slice()).unwrap_or_default()
    }

    /// whether letters are letters here rather than keys
    pub fn typing(&self) -> bool {
        self.doing.is_none() && matches!(self.step, Step::Token | Step::Password | Step::MfaCode(_))
    }

    /// something happened
    pub fn on(&mut self, event: LoginEvent) -> Option<LoginRequest> {
        match event {
            LoginEvent::Up | LoginEvent::Down | LoginEvent::Pick(_) => self.walk(&event),
            LoginEvent::Type(ch) => self.write(ch.encode_utf8(&mut [0; 4])),
            LoginEvent::Paste(text) => self.write(text.show()),
            LoginEvent::Erase => {
                if let Some(field) = self.field() {
                    field.pop();
                    self.error = None;
                }
                None
            }
            LoginEvent::NextField => {
                if self.step == Step::Password && self.doing.is_none() {
                    self.on_password = !self.on_password;
                }
                None
            }
            LoginEvent::Enter if self.doing.is_none() => self.enter(),
            LoginEvent::Enter => None,
            LoginEvent::Back => self.back(),
            answer => self.answered(answer),
        }
    }

    fn walk(&mut self, event: &LoginEvent) -> Option<LoginRequest> {
        let rows = match self.step {
            Step::Choose => Way::ALL.len(),
            Step::MfaMethod => self.methods().len(),
            Step::Password => return self.on(LoginEvent::NextField),
            _ => return None,
        };
        if self.doing.is_some() {
            return None;
        }
        match event {
            LoginEvent::Up => self.picked = self.picked.saturating_sub(1),
            LoginEvent::Down => self.picked = (self.picked + 1).min(rows - 1),
            LoginEvent::Pick(row) if *row < rows => {
                self.picked = *row;
                return self.enter();
            }
            _ => {}
        }
        None
    }

    /// where letters go, when there is anywhere for them to
    fn field(&mut self) -> Option<&mut Secret> {
        if self.doing.is_some() {
            return None;
        }
        match self.step {
            Step::Token => Some(&mut self.token),
            Step::Password if self.on_password => Some(&mut self.password),
            Step::Password => Some(&mut self.login),
            Step::MfaCode(_) => Some(&mut self.code),
            _ => None,
        }
    }

    fn write(&mut self, text: &str) -> Option<LoginRequest> {
        // a paste ends in a line break more often than not, and a field is one line
        let text: Zeroizing<String> =
            Zeroizing::new(text.chars().filter(|ch| !ch.is_control()).collect());
        let field = self.field()?;
        field.push(&text);
        self.error = None;
        None
    }

    fn enter(&mut self) -> Option<LoginRequest> {
        match self.step {
            Step::Choose => {
                self.error = None;
                match Way::ALL[self.picked] {
                    Way::Window => return Some(LoginRequest::OpenWindow),
                    Way::Qr => {
                        self.step = Step::Qr;
                        self.doing = Some(Doing::FetchingQr);
                        return Some(LoginRequest::FetchQr);
                    }
                    Way::Password => self.step = Step::Password,
                    Way::Token => self.step = Step::Token,
                }
                self.on_password = false;
                None
            }
            Step::Token => {
                if self.token.show().trim().is_empty() {
                    return self.complain("there is no token there yet, paste one first");
                }
                // copied out of a browser it comes in quotes
                let token = parse_captured(self.token.show())
                    .filter(|token| token.chars().all(|ch| ch.is_ascii_graphic()))
                    .map(Secret::from);
                let Some(token) = token else {
                    self.token.wipe();
                    return self.complain("that is not a whole token, copy it again and paste it here");
                };
                self.start(Doing::CheckingToken, LoginRequest::CheckToken(token))
            }
            Step::Password => {
                // enter on the name goes on to the password rather than off without one
                if !self.on_password && !self.login.show().trim().is_empty() && self.password.is_empty() {
                    self.on_password = true;
                    return None;
                }
                if self.login.show().trim().is_empty() || self.password.is_empty() {
                    self.on_password = !self.login.show().trim().is_empty();
                    return self.complain("discord needs both, an email or phone number and the password");
                }
                let login = Secret::from(self.login.show().trim());
                // it goes with the attempt, so there is none here while discord is asked
                // and none here after
                let password = self.password.take();
                self.start(
                    Doing::CheckingPassword,
                    LoginRequest::CheckPassword { login, password },
                )
            }
            Step::MfaMethod => {
                let method = *self.methods().get(self.picked)?;
                let ticket = self.challenge.as_ref()?.ticket.clone();
                self.code.wipe();
                match method {
                    MfaMethod::Totp => {
                        self.error = None;
                        self.step = Step::MfaCode(method);
                        None
                    }
                    MfaMethod::Sms => self.start(Doing::Texting, LoginRequest::SendSms { ticket }),
                }
            }
            Step::MfaCode(method) => {
                // apps show the six digits with a gap in the middle
                let code: String = self.code.show().split_whitespace().collect();
                if code.is_empty() {
                    return self.complain("there is no code there yet");
                }
                let Challenge { ticket, instance, .. } = self.challenge.clone()?;
                self.code.wipe();
                let code = Secret::from(code);
                self.start(
                    Doing::CheckingCode,
                    LoginRequest::CheckCode { method, code, ticket, instance },
                )
            }
            Step::Qr | Step::Window(_) | Step::Saving => None,
        }
    }

    fn start(&mut self, doing: Doing, request: LoginRequest) -> Option<LoginRequest> {
        self.error = None;
        self.doing = Some(doing);
        Some(request)
    }

    fn complain(&mut self, why: &str) -> Option<LoginRequest> {
        self.error = Some(why.to_owned());
        None
    }

    /// one step back, dropping what was typed on the way and any attempt still running
    fn back(&mut self) -> Option<LoginRequest> {
        let running = self.doing.is_some() || self.step == Step::Qr;
        match self.step {
            Step::Choose => return Some(LoginRequest::Leave),
            // the window is closed with its own x, and a session is not left half filed
            Step::Window(_) | Step::Saving => return None,
            Step::Token | Step::Password | Step::Qr => self.choose(None),
            // a cancelled code cannot be tried twice on one ticket with any certainty, so
            // that goes back to the password as well
            Step::MfaMethod => self.password_again(None),
            Step::MfaCode(_) if running => self.password_again(None),
            Step::MfaCode(method) => {
                self.code.wipe();
                self.error = None;
                self.sent_to = None;
                self.picked = self.methods().iter().position(|one| *one == method).unwrap_or(0);
                self.step = Step::MfaMethod;
            }
        }
        running.then_some(LoginRequest::Stop)
    }

    /// drop everything an attempt left behind but the name it was for
    fn wipe(&mut self) {
        self.token.wipe();
        self.password.wipe();
        self.code.wipe();
        self.challenge = None;
        self.sent_to = None;
        self.qr = None;
        self.again = None;
        self.scanned = None;
        self.doing = None;
    }

    /// back to the four ways, on the one that was being tried
    fn choose(&mut self, error: Option<String>) {
        let way = match self.step {
            Step::Token => Way::Token,
            Step::Password | Step::MfaMethod | Step::MfaCode(_) => Way::Password,
            Step::Qr => Way::Qr,
            Step::Window(_) => Way::Window,
            Step::Choose | Step::Saving => Way::ALL[self.picked.min(Way::ALL.len() - 1)],
        };
        self.wipe();
        self.picked = Way::ALL.iter().position(|one| *one == way).unwrap_or(0);
        self.step = Step::Choose;
        self.error = error;
    }

    fn password_again(&mut self, error: Option<String>) {
        self.wipe();
        self.step = Step::Password;
        self.on_password = true;
        self.error = error;
    }

    /// what came back, from discord or from the window
    fn answered(&mut self, event: LoginEvent) -> Option<LoginRequest> {
        match event {
            LoginEvent::Window(LoginStep::Failed(why)) => {
                self.step = Step::Window(LoginStep::Idle);
                self.choose(Some(why));
            }
            LoginEvent::Window(LoginStep::Idle) => self.choose(None),
            LoginEvent::Window(LoginStep::Done) => self.step = Step::Saving,
            LoginEvent::Window(step) => {
                self.error = None;
                self.step = Step::Window(step);
            }
            LoginEvent::NeedsCode(challenge) => {
                self.wipe();
                self.picked = 0;
                self.challenge = Some(challenge);
                self.step = Step::MfaMethod;
            }
            LoginEvent::CodeSent(to) => {
                self.doing = None;
                self.sent_to = to;
                self.step = Step::MfaCode(MfaMethod::Sms);
            }
            LoginEvent::NeedsAction(actions) => {
                let wanted: Vec<String> = actions
                    .iter()
                    .map(|action| match action.as_str() {
                        "update_password" => "change the password".to_owned(),
                        other => other.replace('_', " "),
                    })
                    .collect();
                self.password_again(Some(format!(
                    "discord wants you to {} first. do that in discord's own app, then come back",
                    wanted.join(" and ")
                )));
            }
            LoginEvent::Qr(code) => {
                self.doing = None;
                self.again = None;
                self.scanned = None;
                self.qr = Some(code);
            }
            LoginEvent::QrExpired { again, of } => {
                // a code that ran out is taken off the screen, so nobody scans a dead one
                self.qr = None;
                self.scanned = None;
                self.doing = Some(Doing::FetchingQr);
                self.again = Some((again, of));
            }
            LoginEvent::QrScanned(name) => self.scanned = Some(name),
            LoginEvent::QrConfirmed => self.doing = Some(Doing::Finishing),
            LoginEvent::QrCancelled => {
                self.choose(Some("that was turned down on the phone, so nobody was signed in".into()));
            }
            LoginEvent::SignedIn(token) => {
                self.wipe();
                self.login.wipe();
                self.error = None;
                self.step = Step::Saving;
                return Some(LoginRequest::Keep(token));
            }
            LoginEvent::Refused(why) => match self.step {
                // these have something to put right on the screen they are on
                Step::Password => self.password_again(Some(why)),
                Step::Token | Step::MfaMethod | Step::MfaCode(_) => {
                    self.token.wipe();
                    self.code.wipe();
                    self.doing = None;
                    self.error = Some(why);
                }
                // and a code that failed has not, so it goes back to the ways in
                _ => self.choose(Some(why)),
            },
            // the person's own events never get here
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// long enough to be taken for one and nothing like one
    const MADE_UP: &str = "made-up-for-a-test-and-never-real";

    fn feed(sign_in: &mut SignIn, events: impl IntoIterator<Item = LoginEvent>) -> Vec<LoginRequest> {
        events.into_iter().filter_map(|event| sign_in.on(event)).collect()
    }

    fn typed(text: &str) -> Vec<LoginEvent> {
        text.chars().map(LoginEvent::Type).collect()
    }

    fn at(way: Way) -> SignIn {
        let mut sign_in = SignIn::default();
        let row = Way::ALL.iter().position(|one| *one == way).unwrap();
        sign_in.on(LoginEvent::Pick(row));
        sign_in
    }

    fn challenge(methods: &[MfaMethod]) -> Challenge {
        Challenge { ticket: "a ticket".into(), instance: "an instance".into(), methods: methods.to_vec() }
    }

    /// a password sent off, with discord still to answer
    fn sent() -> SignIn {
        let mut sign_in = at(Way::Password);
        feed(&mut sign_in, typed("someone@example.com"));
        sign_in.on(LoginEvent::NextField);
        feed(&mut sign_in, typed("made up"));
        let asked = sign_in.on(LoginEvent::Enter);
        assert_eq!(
            asked,
            Some(LoginRequest::CheckPassword {
                login: "someone@example.com".into(),
                password: "made up".into()
            })
        );
        sign_in
    }

    /// nothing somebody typed is left, whatever else the screen says
    fn clean(sign_in: &SignIn) {
        assert!(sign_in.password.is_empty() && sign_in.code.is_empty() && sign_in.token.is_empty());
    }

    #[test]
    fn the_list_walks_and_the_first_row_is_the_window() {
        let mut sign_in = SignIn::default();
        assert_eq!(sign_in.clone().on(LoginEvent::Enter), Some(LoginRequest::OpenWindow));
        feed(&mut sign_in, [LoginEvent::Up, LoginEvent::Down]);
        assert_eq!(sign_in.picked, 1);
        for _ in 0..9 {
            sign_in.on(LoginEvent::Down);
        }
        assert_eq!(sign_in.picked, Way::ALL.len() - 1);
        assert_eq!(sign_in.on(LoginEvent::Pick(9)), None);
        assert_eq!(sign_in.on(LoginEvent::Back), Some(LoginRequest::Leave));
    }

    #[test]
    fn the_window_goes_through_its_steps_and_ends_in_a_session() {
        let mut sign_in = SignIn::default();
        for step in [LoginStep::Opening, LoginStep::Waiting, LoginStep::Capturing] {
            sign_in.on(LoginEvent::Window(step.clone()));
            assert_eq!(sign_in.step, Step::Window(step));
            // there is nothing to press while the window has the floor
            assert_eq!(feed(&mut sign_in, [LoginEvent::Enter, LoginEvent::Back]), []);
        }
        let kept = sign_in.on(LoginEvent::SignedIn(MADE_UP.into()));
        assert_eq!(kept, Some(LoginRequest::Keep(MADE_UP.into())));
        assert_eq!(sign_in.step, Step::Saving);
    }

    #[test]
    fn a_window_that_failed_says_why_over_the_ways_in() {
        let sign_in = SignIn::window(LoginStep::Failed("the window was closed".into()));
        assert_eq!((&sign_in.step, sign_in.picked), (&Step::Choose, 0));
        assert_eq!(sign_in.error.as_deref(), Some("the window was closed"));
    }

    #[test]
    fn a_pasted_token_is_checked_and_then_kept() {
        let mut sign_in = at(Way::Token);
        // out of a browser it has quotes round it and a line break after it
        sign_in.on(LoginEvent::Paste(format!("\"{MADE_UP}\"\r\n").into()));
        let asked = sign_in.on(LoginEvent::Enter);
        assert_eq!(asked, Some(LoginRequest::CheckToken(MADE_UP.into())));
        assert_eq!(sign_in.doing, Some(Doing::CheckingToken));
        // and nothing typed while discord is asked goes anywhere
        let before = sign_in.token.clone();
        assert_eq!(feed(&mut sign_in, [LoginEvent::Type('x'), LoginEvent::Erase, LoginEvent::Enter]), []);
        assert_eq!(sign_in.token, before);

        let kept = sign_in.on(LoginEvent::SignedIn(MADE_UP.into()));
        assert_eq!(kept, Some(LoginRequest::Keep(MADE_UP.into())));
        clean(&sign_in);
    }

    #[test]
    fn a_token_that_is_not_one_is_never_sent() {
        for (typed, said) in [("", "no token"), ("   ", "no token"), ("short", "whole token"),
            ("words with gaps in them, a lot of them", "whole token")]
        {
            let mut sign_in = at(Way::Token);
            sign_in.on(LoginEvent::Paste(typed.into()));
            assert_eq!(sign_in.on(LoginEvent::Enter), None, "{typed:?}");
            assert_eq!(sign_in.step, Step::Token);
            assert!(sign_in.error.as_deref().unwrap().contains(said), "{:?}", sign_in.error);
            // typing again takes the complaint away
            sign_in.on(LoginEvent::Type('a'));
            assert_eq!(sign_in.error, None);
        }
    }

    #[test]
    fn a_token_discord_turned_down_stays_on_its_screen_with_the_reason() {
        let mut sign_in = at(Way::Token);
        feed(&mut sign_in, [LoginEvent::Paste(MADE_UP.into()), LoginEvent::Enter]);
        sign_in.on(LoginEvent::Refused("not accepted".into()));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::Token, None));
        assert_eq!(sign_in.error.as_deref(), Some("not accepted"));
        clean(&sign_in);
    }

    #[test]
    fn a_password_leaves_with_the_attempt_and_is_not_kept() {
        let mut sign_in = sent();
        clean(&sign_in);
        assert_eq!(sign_in.doing, Some(Doing::CheckingPassword));
        let kept = sign_in.on(LoginEvent::SignedIn(MADE_UP.into()));
        assert_eq!(kept, Some(LoginRequest::Keep(MADE_UP.into())));
        assert!(sign_in.login.is_empty());
    }

    #[test]
    fn a_wrong_password_asks_for_the_password_again_and_keeps_the_name() {
        let mut sign_in = sent();
        sign_in.on(LoginEvent::Refused("wrong".into()));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::Password, None));
        assert_eq!(sign_in.error.as_deref(), Some("wrong"));
        assert_eq!(sign_in.login.show(), "someone@example.com");
        assert!(sign_in.on_password);
        clean(&sign_in);
    }

    #[test]
    fn half_a_password_form_is_never_sent() {
        let mut sign_in = at(Way::Password);
        assert_eq!(sign_in.on(LoginEvent::Enter), None);
        assert!(sign_in.error.is_some() && !sign_in.on_password);
        feed(&mut sign_in, typed("+1 555 0100"));
        // enter on the name goes to the password, and enter on nothing there says so
        assert_eq!(sign_in.on(LoginEvent::Enter), None);
        assert!(sign_in.on_password && sign_in.error.is_none());
        assert_eq!(sign_in.on(LoginEvent::Enter), None);
        assert!(sign_in.error.is_some() && sign_in.on_password);
    }

    #[test]
    fn a_code_from_the_app_ends_in_a_session() {
        let mut sign_in = sent();
        sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Totp, MfaMethod::Sms])));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::MfaMethod, None));
        assert_eq!(sign_in.methods(), [MfaMethod::Totp, MfaMethod::Sms]);
        // the app has its code already, so there is nothing to ask discord for
        assert_eq!(sign_in.on(LoginEvent::Enter), None);
        assert_eq!(sign_in.step, Step::MfaCode(MfaMethod::Totp));
        feed(&mut sign_in, typed("000 000"));
        assert_eq!(
            sign_in.on(LoginEvent::Enter),
            Some(LoginRequest::CheckCode {
                method: MfaMethod::Totp,
                code: "000000".into(),
                ticket: "a ticket".into(),
                instance: "an instance".into(),
            })
        );
        clean(&sign_in);
        let kept = sign_in.on(LoginEvent::SignedIn(MADE_UP.into()));
        assert_eq!(kept, Some(LoginRequest::Keep(MADE_UP.into())));
    }

    #[test]
    fn a_texted_code_is_asked_for_before_it_is_typed() {
        let mut sign_in = sent();
        // an account with only a phone has only a phone to pick
        sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Sms])));
        let asked = sign_in.on(LoginEvent::Pick(0));
        assert_eq!(asked, Some(LoginRequest::SendSms { ticket: "a ticket".into() }));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::MfaMethod, Some(Doing::Texting)));
        sign_in.on(LoginEvent::CodeSent(Some("+*******00".into())));
        assert_eq!(sign_in.step, Step::MfaCode(MfaMethod::Sms));
        assert_eq!(sign_in.sent_to.as_deref(), Some("+*******00"));
        feed(&mut sign_in, typed("000000"));
        assert!(matches!(
            sign_in.on(LoginEvent::Enter),
            Some(LoginRequest::CheckCode { method: MfaMethod::Sms, .. })
        ));
    }

    #[test]
    fn a_text_that_would_not_send_leaves_the_choice_open() {
        let mut sign_in = sent();
        sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Totp, MfaMethod::Sms])));
        sign_in.on(LoginEvent::Pick(1));
        sign_in.on(LoginEvent::Refused("too many texts".into()));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::MfaMethod, None));
        assert_eq!(sign_in.error.as_deref(), Some("too many texts"));
        // and the other way still works
        sign_in.on(LoginEvent::Pick(0));
        assert_eq!((&sign_in.step, &sign_in.error), (&Step::MfaCode(MfaMethod::Totp), &None));
    }

    #[test]
    fn a_wrong_code_comes_back_to_the_same_step_for_both_methods() {
        for (row, method) in [MfaMethod::Totp, MfaMethod::Sms].into_iter().enumerate() {
            let mut sign_in = sent();
            sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Totp, MfaMethod::Sms])));
            sign_in.on(LoginEvent::Pick(row));
            if method == MfaMethod::Sms {
                sign_in.on(LoginEvent::CodeSent(None));
            }
            assert_eq!(sign_in.on(LoginEvent::Enter), None, "an empty code was sent");
            assert!(sign_in.error.is_some());
            for _ in 0..2 {
                feed(&mut sign_in, typed("111111"));
                let asked = sign_in.on(LoginEvent::Enter);
                assert!(matches!(asked, Some(LoginRequest::CheckCode { method: sent, .. }) if sent == method));
                sign_in.on(LoginEvent::Refused("that code was not right".into()));
                assert_eq!((&sign_in.step, sign_in.doing), (&Step::MfaCode(method), None));
                assert_eq!(sign_in.error.as_deref(), Some("that code was not right"));
                clean(&sign_in);
            }
        }
    }

    #[test]
    fn an_account_that_needs_seeing_to_says_what_and_where() {
        let mut sign_in = sent();
        sign_in.on(LoginEvent::NeedsAction(vec!["update_password".into()]));
        assert_eq!(sign_in.step, Step::Password);
        assert!(sign_in.error.as_deref().unwrap().contains("change the password"));
        clean(&sign_in);
    }

    #[test]
    fn a_scanned_code_ends_in_a_session() {
        let mut sign_in = SignIn::default();
        assert_eq!(sign_in.on(LoginEvent::Pick(1)), Some(LoginRequest::FetchQr));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::Qr, Some(Doing::FetchingQr)));
        let code = QrCode::of("https://example.com/").unwrap();
        sign_in.on(LoginEvent::Qr(code.clone()));
        assert_eq!((sign_in.qr.as_ref(), sign_in.doing), (Some(&code), None));
        sign_in.on(LoginEvent::QrScanned("someone".into()));
        assert_eq!(sign_in.scanned.as_deref(), Some("someone"));
        sign_in.on(LoginEvent::QrConfirmed);
        assert_eq!(sign_in.doing, Some(Doing::Finishing));
        let kept = sign_in.on(LoginEvent::SignedIn(MADE_UP.into()));
        assert_eq!(kept, Some(LoginRequest::Keep(MADE_UP.into())));
        assert_eq!(sign_in.qr, None);
    }

    #[test]
    fn a_code_that_ran_out_is_taken_down_until_the_next_one_comes() {
        let mut sign_in = at(Way::Qr);
        let code = QrCode::of("https://example.com/").unwrap();
        for again in 1..=3 {
            sign_in.on(LoginEvent::Qr(code.clone()));
            assert_eq!(sign_in.again, None);
            sign_in.on(LoginEvent::QrExpired { again, of: 3 });
            assert_eq!((&sign_in.step, &sign_in.qr), (&Step::Qr, &None));
            assert_eq!(sign_in.again, Some((again, 3)));
        }
        // when there are no more to come it goes back to the ways in and says so
        sign_in.on(LoginEvent::Refused("the codes ran out".into()));
        assert_eq!((&sign_in.step, sign_in.picked), (&Step::Choose, 1));
        assert_eq!(sign_in.error.as_deref(), Some("the codes ran out"));
    }

    #[test]
    fn a_phone_that_says_no_is_said_over_the_ways_in() {
        let mut sign_in = at(Way::Qr);
        sign_in.on(LoginEvent::Qr(QrCode::of("https://example.com/").unwrap()));
        sign_in.on(LoginEvent::QrScanned("someone".into()));
        sign_in.on(LoginEvent::QrCancelled);
        assert_eq!((&sign_in.step, &sign_in.qr, &sign_in.scanned), (&Step::Choose, &None, &None));
        assert!(sign_in.error.as_deref().unwrap().contains("phone"));
    }

    #[test]
    fn going_back_stops_what_is_running_and_wipes_what_was_typed() {
        // from a form, there is nothing running to stop
        let mut sign_in = at(Way::Token);
        sign_in.on(LoginEvent::Paste(MADE_UP.into()));
        assert_eq!(sign_in.on(LoginEvent::Back), None);
        assert_eq!((&sign_in.step, sign_in.picked), (&Step::Choose, 3));
        clean(&sign_in);
        // from an attempt, there is
        let mut sign_in = sent();
        assert_eq!(sign_in.on(LoginEvent::Back), Some(LoginRequest::Stop));
        assert_eq!((&sign_in.step, sign_in.doing), (&Step::Choose, None));
        // a code on the screen has a connection behind it
        let mut sign_in = at(Way::Qr);
        sign_in.on(LoginEvent::Qr(QrCode::of("https://example.com/").unwrap()));
        assert_eq!(sign_in.on(LoginEvent::Back), Some(LoginRequest::Stop));
        assert_eq!((&sign_in.step, &sign_in.qr), (&Step::Choose, &None));

        // a code goes back to the methods, and the methods to the password
        let mut sign_in = sent();
        sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Totp])));
        sign_in.on(LoginEvent::Enter);
        feed(&mut sign_in, typed("12"));
        assert_eq!(sign_in.on(LoginEvent::Back), None);
        assert_eq!(sign_in.step, Step::MfaMethod);
        clean(&sign_in);
        assert_eq!(sign_in.on(LoginEvent::Back), None);
        assert_eq!((&sign_in.step, sign_in.methods().len()), (&Step::Password, 0));
        // and one being checked goes all the way back to the password
        let mut sign_in = sent();
        sign_in.on(LoginEvent::NeedsCode(challenge(&[MfaMethod::Totp])));
        sign_in.on(LoginEvent::Enter);
        feed(&mut sign_in, typed("123456"));
        sign_in.on(LoginEvent::Enter);
        assert_eq!(sign_in.on(LoginEvent::Back), Some(LoginRequest::Stop));
        assert_eq!(sign_in.step, Step::Password);
    }

    #[test]
    fn nothing_typed_is_in_a_debug_line() {
        let mut sign_in = at(Way::Password);
        feed(&mut sign_in, typed("someone@example.com"));
        sign_in.on(LoginEvent::NextField);
        feed(&mut sign_in, typed("hunting"));
        let paste = LoginEvent::Paste("hunting".into());
        assert!(!format!("{sign_in:?} {paste:?}").contains("hunting"));
        assert!(!format!("{sign_in:?}").contains("someone"));
        let asked = format!("{:?}", sign_in.on(LoginEvent::Enter));
        assert!(asked.contains("CheckPassword") && !asked.contains("hunting"), "{asked}");
        let kept = format!("{:?}", LoginEvent::SignedIn(MADE_UP.into()));
        assert!(!kept.contains(MADE_UP), "{kept}");
    }

    #[test]
    fn a_secret_grows_without_losing_a_letter() {
        let mut secret = Secret::default();
        let long: String = ('a'..='z').cycle().take(2_000).collect();
        long.chars().for_each(|ch| secret.push(ch.encode_utf8(&mut [0; 4])));
        assert_eq!(secret.show(), long);
        secret.pop();
        assert_eq!(secret.count(), 1_999);
    }

    #[test]
    fn the_code_discord_asks_for_is_small_enough_to_draw() {
        // the address and the 43 letters that name one handshake. digits alone would pack
        // tighter than a real name does
        let code = QrCode::of(&format!("https://discord.com/ra/{}", "x".repeat(43))).unwrap();
        assert_eq!(code.size, 33);
        // three corners have the square a scanner looks for, and outside it is all margin
        for (x, y) in [(0, 0), (26, 0), (0, 26)] {
            assert!((0..7).all(|at| code.dark(x + at, y) && code.dark(x, y + at)));
        }
        assert!(!code.dark(33, 0) && !code.dark(0, 33));
    }
}
