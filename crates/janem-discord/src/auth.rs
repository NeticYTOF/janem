
//! Login and the token store.
//!
//! The session comes from one of the ways in that [`crate::sign_in`] knows, and is handed
//! to the platform's secure storage. Nothing here reads another program's cookie store.

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// the service name the token is filed under in the platform's secure storage
pub const SERVICE: &str = "janem";
/// the account name the token is filed under
pub const ACCOUNT: &str = "discord-session";

/// where the session token lives between runs
#[derive(Debug, Clone, Copy)]
pub enum TokenStore {
    /// the platform's own secure storage: credential manager on windows, keychain
    /// on macos, secret service on linux.
    ///
    /// there is deliberately no second option. a session written to a file, a log,
    /// a terminal or a command's output is a session that has escaped, so the only
    /// place it is allowed to live is the platform's own store.
    Secure,
}

impl Default for TokenStore {
    fn default() -> Self {
        Self::Secure
    }
}

impl TokenStore {
    /// read the stored token, if there is one
    ///
    /// a session is filed under its account, so with nothing under the plain name the one
    /// account there is gets asked for. with several nobody has said which, and it is none
    pub fn load(self) -> Result<Option<String>, Error> {
        match self {
            Self::Secure => load_only(secure_load),
        }
    }

    /// store a token
    pub fn save(self, token: &str) -> Result<(), Error> {
        self.save_for(None, token)
    }

    /// forget the token, for signing out
    pub fn clear(self) -> Result<(), Error> {
        self.clear_for(None)
    }

    /// read the session of one account. `None` is the account janem was first signed
    /// into, which keeps working for anyone who has only ever had one.
    pub fn load_for(self, account: Option<&str>) -> Result<Option<String>, Error> {
        match self {
            Self::Secure => secure_load(&entry_for(account)),
        }
    }

    /// store one account's session
    pub fn save_for(self, account: Option<&str>, token: &str) -> Result<(), Error> {
        match self {
            Self::Secure => secure_save(&entry_for(account), token),
        }
    }

    /// forget one account's session
    pub fn clear_for(self, account: Option<&str>) -> Result<(), Error> {
        match self {
            Self::Secure => secure_clear(&entry_for(account)),
        }
    }

    /// every account janem holds a session for, in the order they were added
    pub fn accounts(self) -> Result<Vec<Account>, Error> {
        match self {
            Self::Secure => Ok(parse_accounts(secure_load(ACCOUNTS)?)),
        }
    }

    /// add an account to the list, or bring the name of one already there up to date
    pub fn remember(self, account: &Account) -> Result<(), Error> {
        match self {
            Self::Secure => {
                let list = merge_account(parse_accounts(secure_load(ACCOUNTS)?), account);
                secure_save(ACCOUNTS, &write_accounts(&list))
            }
        }
    }

    /// drop an account from the list
    ///
    /// the session is cleared separately, so a clear that fails never leaves a session
    /// behind that nothing points at any more
    pub fn forget_account(self, id: &str) -> Result<(), Error> {
        match self {
            Self::Secure => {
                let list: Vec<Account> = parse_accounts(secure_load(ACCOUNTS)?)
                    .into_iter()
                    .filter(|account| account.id != id)
                    .collect();
                secure_save(ACCOUNTS, &write_accounts(&list))
            }
        }
    }
}

/// one account janem holds a session for
///
/// only the id and the name: the session itself is never part of this, so the list can
/// be shown on screen, written down or handed around without carrying anything secret
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// the user id, which names the entry and never changes
    pub id: String,
    /// what to call the account on screen
    pub name: String,
}

/// the entry the list of accounts lives under
const ACCOUNTS: &str = "discord-accounts";

/// the session to open when nobody has said whose
fn load_only(
    read: impl Fn(&str) -> Result<Option<String>, Error>,
) -> Result<Option<String>, Error> {
    if let Some(token) = read(&entry_for(None))? {
        return Ok(Some(token));
    }
    match parse_accounts(read(ACCOUNTS)?).as_slice() {
        [only] => read(&entry_for(Some(&only.id))),
        _ => Ok(None),
    }
}

/// the stored list, or nothing when there is none yet
///
/// a list that will not parse counts as empty: a broken list must never stop janem from
/// starting, and the sessions it described are still where the store keeps them
fn parse_accounts(text: Option<String>) -> Vec<Account> {
    text.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// the list with one account added, or its name brought up to date
fn merge_account(mut list: Vec<Account>, account: &Account) -> Vec<Account> {
    match list.iter_mut().find(|known| known.id == account.id) {
        Some(known) => known.name = account.name.clone(),
        None => list.push(account.clone()),
    }
    list
}

/// the list as it is stored
fn write_accounts(list: &[Account]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".to_owned())
}

/// the entry name one account's session lives under
///
/// the first account keeps the plain name so a session stored before janem knew about
/// accounts is still found. every other account is named after its user id, which is
/// the only thing about an account that never changes.
pub fn entry_for(account: Option<&str>) -> String {
    match account {
        Some(id) if !id.is_empty() => format!("{ACCOUNT}:{id}"),
        _ => ACCOUNT.to_owned(),
    }
}

#[cfg(feature = "keychain")]
fn secure_load(name: &str) -> Result<Option<String>, Error> {
    let entry = keyring::Entry::new(SERVICE, name)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    match entry.get_password() {
        Ok(token) => Ok(Some(token)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(Error::Internal(format!("keychain: {err}"))),
    }
}

#[cfg(not(feature = "keychain"))]
fn secure_load(_name: &str) -> Result<Option<String>, Error> {
    Err(Error::Internal(
        "this build has no secure storage, rebuild with the keychain feature".into(),
    ))
}

#[cfg(feature = "keychain")]
fn secure_save(name: &str, token: &str) -> Result<(), Error> {
    let entry = keyring::Entry::new(SERVICE, name)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    entry
        .set_password(token)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))
}

#[cfg(not(feature = "keychain"))]
fn secure_save(_name: &str, _token: &str) -> Result<(), Error> {
    Err(Error::Internal(
        "this build has no secure storage, rebuild with the keychain feature".into(),
    ))
}

#[cfg(feature = "keychain")]
fn secure_clear(name: &str) -> Result<(), Error> {
    let entry = keyring::Entry::new(SERVICE, name)
        .map_err(|e| Error::Internal(format!("keychain: {e}")))?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(Error::Internal(format!("keychain: {err}"))),
    }
}

#[cfg(not(feature = "keychain"))]
fn secure_clear(_name: &str) -> Result<(), Error> {
    Ok(())
}

/// what somebody pasted as a token: without the quotes it has when it was copied with
/// them, or nothing when it cannot be one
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
    fn the_account_list_keeps_one_row_per_account() {
        let one = Account { id: "1".to_owned(), name: "aarav".to_owned() };
        let two = Account { id: "2".to_owned(), name: "work".to_owned() };
        let list = merge_account(merge_account(Vec::new(), &one), &two);
        assert_eq!(list, vec![one.clone(), two.clone()]);
        // signing in again under the same id updates the name instead of adding a row
        let renamed = Account { id: "1".to_owned(), name: "aarav singh".to_owned() };
        let list = merge_account(list, &renamed);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "aarav singh");
    }

    #[test]
    fn a_broken_account_list_reads_as_empty() {
        assert!(parse_accounts(None).is_empty());
        assert!(parse_accounts(Some("not json".to_owned())).is_empty());
        let written = write_accounts(&[Account { id: "1".to_owned(), name: "a".to_owned() }]);
        assert_eq!(parse_accounts(Some(written)).len(), 1);
    }

    #[test]
    fn an_account_gets_its_own_entry_and_the_first_keeps_the_plain_one() {
        assert_eq!(entry_for(None), ACCOUNT);
        assert_eq!(entry_for(Some("")), ACCOUNT);
        assert_eq!(entry_for(Some("123")), "discord-session:123");
        assert_ne!(entry_for(Some("123")), entry_for(Some("456")));
    }

    fn store_of(ids: &[&str], plain: Option<&str>) -> std::collections::HashMap<String, String> {
        let list: Vec<Account> =
            ids.iter().map(|id| Account { id: (*id).to_owned(), name: String::new() }).collect();
        let mut store: std::collections::HashMap<_, _> =
            ids.iter().map(|id| (entry_for(Some(id)), format!("dummy {id}"))).collect();
        store.insert(ACCOUNTS.to_owned(), write_accounts(&list));
        store.extend(plain.map(|token| (ACCOUNT.to_owned(), token.to_owned())));
        store
    }

    #[test]
    fn the_only_account_is_the_one_that_is_loaded() {
        let store = store_of(&["1"], None);
        assert_eq!(load_only(|name| Ok(store.get(name).cloned())).unwrap().as_deref(), Some("dummy 1"));
        // a session under the plain name still comes first
        let store = store_of(&["1"], Some("dummy plain"));
        assert_eq!(load_only(|name| Ok(store.get(name).cloned())).unwrap().as_deref(), Some("dummy plain"));
    }

    #[test]
    fn with_two_accounts_or_none_nothing_is_guessed() {
        for ids in [&["1", "2"][..], &[]] {
            let store = store_of(ids, None);
            assert_eq!(load_only(|name| Ok(store.get(name).cloned())).unwrap(), None);
        }
    }

    /// a dummy, not a session: this proves the store is the platform's own by writing
    /// something and reading it back. it has an entry nobody's account can have, so it never
    /// touches a real session, and what it reads is compared and never printed
    #[cfg(feature = "keychain")]
    #[test]
    fn the_secure_store_round_trips_a_dummy_value() {
        let store = TokenStore::Secure;
        let nobody = Some("janem-test-nobody");
        let dummy = "janem-test-value-not-a-session";
        store.save_for(nobody, dummy).expect("the platform store refused a write");
        let loaded = store.load_for(nobody).expect("the platform store refused a read");
        assert!(loaded.as_deref() == Some(dummy), "the store gave back something else");
        store.clear_for(nobody).expect("the platform store refused a delete");
        assert!(store.load_for(nobody).unwrap().is_none(), "the store kept it after a clear");
    }
}
