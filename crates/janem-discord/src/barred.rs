//! What keeps an account from writing in a server, over and above its roles.
//!
//! Discord answers all of these with the same refusal, so the reason is worked out here, where
//! it can be said before anything is typed away.

use crate::model::{Guild, Member};

/// a member the server has let past all of this by hand
const LET_PAST: u64 = 1 << 2;
/// how old an account has to be, and how long it has to have been in the server
const ACCOUNT: i64 = 5 * 60;
const MEMBER: i64 = 10 * 60;

/// why nothing can be written in a server. a time is when it is over, in seconds since 1970
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Barred {
    /// the rules of the server are not accepted yet
    Rules,
    /// the questions the server asks when somebody joins are not answered yet
    Onboarding,
    Timeout(i64),
    Email,
    Phone,
    NewAccount(i64),
    NewMember(i64),
}

impl Barred {
    /// when this is over by itself
    #[must_use]
    pub fn until(self) -> Option<i64> {
        match self {
            Self::Timeout(at) | Self::NewAccount(at) | Self::NewMember(at) => Some(at),
            Self::Rules | Self::Onboarding | Self::Email | Self::Phone => None,
        }
    }

    /// the same thing to a person
    #[must_use]
    pub fn said(self, now: i64) -> String {
        let left = self.until().map(|at| left(at - now)).unwrap_or_default();
        match self {
            Self::Rules => "accept this server's rules in discord to write here".to_owned(),
            Self::Onboarding => "answer this server's questions in discord to write here".to_owned(),
            Self::Timeout(_) => format!("you are in a timeout here, {left} left"),
            Self::Email => "this server wants a verified email to write here".to_owned(),
            Self::Phone => "this server wants a verified phone to write here".to_owned(),
            Self::NewAccount(_) => format!("your account is too new to write here, {left} left"),
            Self::NewMember(_) => format!("you just joined, and can write here in {left}"),
        }
    }
}

/// how long is left, in the biggest unit that says it. it is never less than what is left
fn left(seconds: i64) -> String {
    match seconds.max(1) {
        s @ ..60 => format!("{s}s"),
        s @ ..3_600 => format!("{}m", (s + 59) / 60),
        s @ ..86_400 => format!("{}h", (s + 3_599) / 3_600),
        s => format!("{}d", (s + 86_399) / 86_400),
    }
}

pub(crate) fn seconds(at: Option<&str>) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(at?).ok().map(|at| at.timestamp())
}

/// the other direction: a moment in the form discord reads, for a request that sets one
///
/// a timeout is an instant in the answer and an instant in the request, and the client is what
/// knows what time it is, so whoever sets one works out when it ends and this says it the way
/// discord wants to be told. rfc3339 with milliseconds, in utc, which is what discord writes
pub(crate) fn instant(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// what is known of the account itself. what discord did not say is not held against it
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Account {
    pub made: i64,
    pub email: Option<bool>,
    pub phone: Option<bool>,
}

/// what holds a member who is neither the owner nor an administrator
pub(crate) fn barred(server: &Guild, own: &Member, account: Account, now: i64) -> Option<Barred> {
    if let Some(at) = seconds(own.communication_disabled_until.as_deref()).filter(|at| *at > now) {
        return Some(Barred::Timeout(at));
    }
    // a server that stopped asking leaves the mark on whoever never answered
    if own.pending && server.features.iter().any(|has| has == "MEMBER_VERIFICATION_GATE_ENABLED") {
        return Some(Barred::Rules);
    }
    let level = server.verification_level;
    // somebody who was given a role was vouched for
    if own.flags & LET_PAST != 0 || !own.roles.is_empty() || account.phone == Some(true) {
        return None;
    }
    if level >= 4 && account.phone == Some(false) {
        return Some(Barred::Phone);
    }
    if level >= 1 && account.email == Some(false) {
        return Some(Barred::Email);
    }
    let old = account.made + ACCOUNT;
    if level >= 2 && old > now {
        return Some(Barred::NewAccount(old));
    }
    let known = seconds(own.joined_at.as_deref()).map(|at| at + MEMBER);
    known.filter(|at| level >= 3 && *at > now).map(Barred::NewMember)
}
