//! Login and the token store.
//!
//! The session comes from a window janem owns: a small webview on discord's own
//! login page. The person signs in there exactly as they would in a browser, and
//! when that page is signed in the window's own session is read, handed to the
//! platform's secure storage, and the window is closed so the memory goes with it.
//!
//! Nothing here reads another program's cookie store and nothing asks for a token
//! to be typed into a terminal.
//!
//! The webview itself is behind the `login` feature so the rest of the backend
//! builds and tests without a browser engine. [`store`] is always available: it is
//! just the platform keychain.

use crate::error::Error;

/// the service name the token is filed under in the platform's secure storage
pub const SERVICE: &str = "janem";
/// the account name the token is filed under
pub const ACCOUNT: &str = "discord-session";

/// where the session token lives between runs
#[derive(Debug, Clone, Copy)]
pub enum TokenStore {
    /// the platform's own secure storage: credential manager on windows, keychain
    /// on macos, secret service on linux
    Secure,
    /// a file with the user's permissions only, for machines with no keychain
    File,
}

impl Default for TokenStore {
    fn default() -> Self {
        Self::Secure
    }
}

impl TokenStore {
    /// read the stored token, if there is one
    pub fn load(self) -> Result<Option<String>, Error> {
        match self {
            Self::Secure => secure_load(),
            Self::File => file_load(),
        }
    }

    /// store a token
    pub fn save(self, token: &str) -> Result<(), Error> {
        match self {
            Self::Secure => secure_save(token),
            Self::File => file_save(token),
        }
    }

    /// forget the token, for signing out
    pub fn clear(self) -> Result<(), Error> {
        match self {
            Self::Secure => secure_clear(),
            Self::File => file_clear(),
        }
    }
}

#[cfg(feature = "keychain")]
fn secure_load() -> Result<Option<String>, Error> {
    let entry = keyring::Entry::new(SERVICE, ACCOUNT)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    match entry.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(Error::Internal(format!("keychain: {err}"))),
    }
}

#[cfg(not(feature = "keychain"))]
fn secure_load() -> Result<Option<String>, Error> {
    Err(Error::Internal(
        "this build has no keychain support, use the file store".into(),
    ))
}

#[cfg(feature = "keychain")]
fn secure_save(token: &str) -> Result<(), Error> {
    let entry = keyring::Entry::new(SERVICE, ACCOUNT)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    entry
        .set_password(token)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))
}

#[cfg(not(feature = "keychain"))]
fn secure_save(_token: &str) -> Result<(), Error> {
    Err(Error::Internal(
        "this build has no keychain support, use the file store".into(),
    ))
}

#[cfg(feature = "keychain")]
fn secure_clear() -> Result<(), Error> {
    let entry = keyring::Entry::new(SERVICE, ACCOUNT)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(Error::Internal(format!("keychain: {err}"))),
    }
}

#[cfg(not(feature = "keychain"))]
fn secure_clear() -> Result<(), Error> {
    Ok(())
}

fn token_path() -> Result<std::path::PathBuf, Error> {
    let dir = dirs::config_dir()
        .ok_or_else(|| Error::Internal("no config directory on this system".into()))?
        .join("janem");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("session"))
}

fn file_load() -> Result<Option<String>, Error> {
    let path = token_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text.trim().to_owned()).filter(|t| !t.is_empty())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(Error::Io(err)),
    }
}

fn file_save(token: &str) -> Result<(), Error> {
    let path = token_path()?;
    std::fs::write(&path, token)?;
    restrict_permissions(&path)?;
    Ok(())
}

fn file_clear() -> Result<(), Error> {
    let path = token_path()?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Error::Io(err)),
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &std::path::Path) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &std::path::Path) -> Result<(), Error> {
    // on windows the file inherits the user's profile acl, which is already
    // per-user; the secure store is the default path anyway
    Ok(())
}

/// where the sign-in flow is, as the interface draws it
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginStep {
    /// nothing has happened yet
    Idle,
    /// the window is being created
    Opening,
    /// the window is open on discord's login page
    Waiting,
    /// the page is signed in and the session is being read
    Capturing,
    /// done, with the token
    Done(String),
    /// failed, in words a person can read
    Failed(String),
    /// discord wants something janem cannot do for them
    Blocked(String),
}

/// the url the login window opens on
pub const LOGIN_URL: &str = "https://discord.com/login";

/// the script that reads the session the page itself holds.
///
/// discord's own client keeps it in local storage under `token`, as a json string,
/// so the value comes back quoted.
pub const CAPTURE_SCRIPT: &str = "localStorage.getItem('token')";

/// turn what [`CAPTURE_SCRIPT`] returns into a token, or nothing when the page is
/// not signed in yet
pub fn parse_captured(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(trimmed);
    if unquoted.is_empty() || unquoted.len() < 20 {
        return None;
    }
    Some(unquoted.to_owned())
}

/// the session looked wrong when discord answered with it
pub fn invalid_session() -> Error {
    Error::Auth("discord did not accept the saved session, sign in again".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_in_page_returns_a_token() {
        let raw = r#""mfa.abc123def456ghi789jkl012mno345pqr678stu901vwx""#;
        assert_eq!(
            parse_captured(raw),
            Some("mfa.abc123def456ghi789jkl012mno345pqr678stu901vwx".to_owned())
        );
    }

    #[test]
    fn a_signed_out_page_returns_nothing() {
        assert_eq!(parse_captured("null"), None);
        assert_eq!(parse_captured(""), None);
        assert_eq!(parse_captured("\"\""), None);
    }

    #[test]
    fn a_short_or_partial_value_is_not_a_session() {
        assert_eq!(parse_captured("\"abc\""), None);
    }

    #[test]
    fn the_file_store_round_trips_and_clears() {
        let store = TokenStore::File;
        let token = "mfa.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        store.save(token).unwrap();
        assert_eq!(store.load().unwrap().as_deref(), Some(token));
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }
}
