//! A url with a credential in it, so that the one copy that has to exist cannot be printed by
//! accident.
//!
//! A webhook's url is the credential: anybody holding it can post as that webhook, and there is
//! no way to make one that works without handing the url over. So the type is built to be hard
//! to leak rather than to be convenient. `Debug`, `Display` and `Serialize` all print
//! `<redacted>`, which means a log line, a panic message, a `dbg!`, an event printed by a test
//! or a store file can carry the event that holds it and still not carry the secret. The only
//! way to reach the string is `expose`, whose name says at every call site that something is
//! about to see it.

/// a url that is itself a secret.
///
/// the field is private on purpose: a public `String` would let any caller write `url.0` into a
/// `format!` and undo the whole point, and the redaction has to hold for code that has not been
/// written yet.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretUrl(String);

impl SecretUrl {
    /// wrap one. the caller has already built it from the credential
    pub fn new(url: String) -> Self {
        Self(url)
    }

    /// the url itself, for the one caller that has to give it to something outside the process,
    /// which today is the clipboard
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl std::fmt::Display for SecretUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl serde::Serialize for SecretUrl {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // a store file or a config written from this holds the word, not the url
        serializer.serialize_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::SecretUrl;

    #[test]
    fn a_secret_url_prints_the_word_and_never_the_url() {
        let secret = SecretUrl::new("https://discord.com/api/webhooks/4/a-token".to_owned());
        assert_eq!(format!("{secret}"), "<redacted>");
        assert_eq!(format!("{secret:?}"), "<redacted>");
        assert_eq!(serde_json::to_string(&secret).unwrap(), "\"<redacted>\"");
        // and the string is still there for the one caller that needs it
        assert_eq!(secret.expose(), "https://discord.com/api/webhooks/4/a-token");
    }

    #[test]
    fn a_holder_prints_the_word_too() {
        // an event, a struct, a vec: whatever holds one is safe to print, because the redaction
        // is on the type rather than on each of its uses
        #[derive(Debug)]
        struct Holder {
            #[allow(dead_code)]
            url: SecretUrl,
        }
        let held = Holder { url: SecretUrl::new("a-token".to_owned()) };
        assert_eq!(format!("{held:?}"), "Holder { url: <redacted> }");
    }
}
