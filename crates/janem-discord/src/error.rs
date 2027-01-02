//! One error type for the whole backend, classified so the interface can switch on
//! the class instead of matching strings.

use std::fmt;

/// What kind of failure this is. The interface maps these to states, never text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorClass {
    /// the token is dead or was never valid
    Auth,
    /// the account is not allowed to do this
    Permission,
    /// a bucket is empty, or discord said slow down
    RateLimit,
    /// dns, tls, timeout, connection reset
    Network,
    /// the payload was not what the schema says
    Protocol,
    /// janem's own bug, or a local io failure
    Internal,
}

impl ErrorClass {
    /// short label used in logs and in the status line
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Permission => "permission",
            Self::RateLimit => "rate limit",
            Self::Network => "network",
            Self::Protocol => "protocol",
            Self::Internal => "internal",
        }
    }
}

/// Every failure the backend can produce.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("authentication failed: {0}")]
    Auth(String),

    #[error("missing permission: {0}")]
    Permission(String),

    #[error("rate limited, retry in {retry_after_ms} ms")]
    RateLimit {
        /// how long discord asked us to wait
        retry_after_ms: u64,
        /// true when it was the global limit rather than one bucket
        global: bool,
    },

    #[error("network error: {0}")]
    Network(String),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("internal error: {0}")]
    Internal(String),

    #[error("discord returned {status}: {message}")]
    Http {
        /// http status code
        status: u16,
        /// discord's own error message when it sent one
        message: String,
        /// discord's error code when it sent one
        code: Option<u64>,
    },

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// the class the interface switches on
    pub const fn class(&self) -> ErrorClass {
        match self {
            Self::Auth(_) => ErrorClass::Auth,
            Self::Permission(_) => ErrorClass::Permission,
            Self::RateLimit { .. } => ErrorClass::RateLimit,
            Self::Network(_) => ErrorClass::Network,
            Self::Protocol(_) => ErrorClass::Protocol,
            Self::Internal(_) | Self::Io(_) => ErrorClass::Internal,
            Self::Http { status, .. } => match status {
                401 => ErrorClass::Auth,
                403 => ErrorClass::Permission,
                429 => ErrorClass::RateLimit,
                _ => ErrorClass::Protocol,
            },
        }
    }

    /// a message that is safe to put on screen: no token, no request headers
    pub fn message(&self) -> String {
        match self {
            Self::RateLimit { retry_after_ms, .. } => {
                format!("discord wants no more of that for {}s", retry_after_ms.div_ceil(1000))
            }
            // these are written here, for whoever is reading: a command that wants another
            // word is not a fault of the program, and does not need calling one
            Self::Internal(said) => said.clone(),
            other => other.to_string(),
        }
    }

    /// map an http status and discord's json body onto a class
    pub fn from_http(status: u16, body: &str) -> Self {
        let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let message = parsed
            .as_ref()
            .and_then(|v| v.get("message"))
            .and_then(|v| v.as_str())
            .unwrap_or("no message")
            .to_owned();
        let code = parsed
            .as_ref()
            .and_then(|v| v.get("code"))
            .and_then(|v| v.as_u64());
        match status {
            401 => Self::Auth(message),
            403 => Self::Permission(message),
            429 => {
                let retry_after_ms = parsed
                    .as_ref()
                    .and_then(|v| v.get("retry_after"))
                    .and_then(|v| v.as_f64())
                    .map(|s| (s * 1000.0).round() as u64)
                    .unwrap_or(1000);
                let global = parsed
                    .as_ref()
                    .and_then(|v| v.get("global"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                Self::RateLimit { retry_after_ms, global }
            }
            _ => Self::Http { status, message, code },
        }
    }
}

impl fmt::Display for ErrorClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_map_from_status() {
        assert_eq!(Error::from_http(401, "{}").class(), ErrorClass::Auth);
        assert_eq!(Error::from_http(403, "{}").class(), ErrorClass::Permission);
        assert_eq!(
            Error::from_http(429, r#"{"retry_after":1.5,"global":true}"#).class(),
            ErrorClass::RateLimit
        );
    }

    #[test]
    fn retry_after_is_read_from_the_body() {
        let err = Error::from_http(429, r#"{"retry_after":2.25,"global":false}"#);
        match err {
            Error::RateLimit { retry_after_ms, global } => {
                assert_eq!(retry_after_ms, 2250);
                assert!(!global);
            }
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[test]
    fn a_refused_body_keeps_discords_message_and_code() {
        // discord's own code is the thing a person quotes when they report this, so it is
        // kept beside the sentence rather than folded into it
        let err = Error::from_http(400, r#"{"code":50035,"message":"Invalid Form Body"}"#);
        match err {
            Error::Http { status, message, code } => {
                assert_eq!(status, 400);
                assert_eq!(message, "Invalid Form Body");
                assert_eq!(code, Some(50035));
            }
            other => panic!("wrong variant: {other:?}"),
        }
    }

    #[test]
    fn a_body_that_is_not_json_is_still_an_error_with_a_sentence() {
        // a proxy or a captive portal answers with html, and that must not turn into an empty
        // sentence on the status line. a 5xx reads as protocol here because there is no class
        // for discord's own failure, which is written down rather than changed: the classes are
        // what the interface switches on, and that is not this crate's to move
        let err = Error::from_http(502, "<html>bad gateway</html>");
        assert_eq!(err.class(), ErrorClass::Protocol);
        assert!(
            err.message().contains("no message"),
            "the sentence says there was none: {}",
            err.message()
        );
    }
}
