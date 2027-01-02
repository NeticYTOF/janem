//! Signing in with an email or a phone number and a password, and the code after it.
//!
//! Three requests, each a function that makes one and a function that reads the answer. The
//! reading is apart from the asking so that every answer discord gives can be tried without
//! a network. What a request is refused with is said in words made here or in discord's own
//! short message, never in the body it came in: that can have a ticket in it.

use serde_json::{Value, json};

use crate::rest::USER_AGENT;
use crate::sign_in::{Challenge, LoginEvent, MfaMethod, Secret};

const LOGIN: &str = "https://discord.com/api/v9/auth/login";
const CODE: &str = "https://discord.com/api/v9/auth/mfa";
const TEXT: &str = "https://discord.com/api/v9/auth/mfa/sms/send";

const SUSPENDED: &str = "discord has suspended this account. its own app says why and how to appeal";

/// what discord asks for when it is not sure a person is there, and there is no way to show one here
pub(crate) const CAPTCHA: &str =
    "discord wants a captcha, which a terminal cannot show. scan a code instead";

const EXPERIMENTS: &str = "https://discord.com/api/v9/experiments";

/// the fingerprint discord handed out this run, asked for once
static FINGERPRINT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// a client for the requests somebody makes before they have a session
pub(crate) async fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(headers(fingerprint().await.as_deref()))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|_| "this machine would not make a secure connection".to_owned())
}

/// what every request before a session carries
///
/// discord reads two headers on a login: what the client is, and the fingerprint it gave
/// out to a client that asked for one. concord sends both, and a request carrying neither
/// is one more thing discord's risk check has to guess about
fn headers(fingerprint: Option<&str>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Ok(value) = reqwest::header::HeaderValue::from_str(&super_properties()) {
        headers.insert("X-Super-Properties", value);
    }
    if let Some(one) = fingerprint
        && let Ok(value) = reqwest::header::HeaderValue::from_str(one)
    {
        headers.insert("X-Fingerprint", value);
    }
    headers
}

/// ask discord for a fingerprint, which is what its risk check reads on a login
///
/// nothing is asked twice: the first answer, even the first refusal, is the one this run
/// keeps. a login is not held up by this - one that cannot be fetched is sent without it
async fn fingerprint() -> Option<String> {
    if let Some(known) = FINGERPRINT.get() {
        return known.clone();
    }
    let found = async {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .ok()?;
        let said: serde_json::Value = client.post(EXPERIMENTS).send().await.ok()?.json().await.ok()?;
        said.get("fingerprint")
            .and_then(|one| one.as_str())
            .map(str::to_owned)
    }
    .await;
    let _ = FINGERPRINT.set(found.clone());
    found
}

/// the blob discord reads about this client, base64 of a small json object
fn super_properties() -> String {
    use base64::Engine;
    let said = serde_json::json!({
        "os": "Windows",
        "browser": "Discord Client",
        "device": "",
        "system_locale": "en-US",
        "client_version": env!("CARGO_PKG_VERSION"),
        "os_version": "",
        "release_channel": "stable",
        "client_build_number": 0,
        "browser_user_agent": USER_AGENT,
        "browser_version": "",
        "referrer": "",
        "referring_domain": "",
    });
    base64::engine::general_purpose::STANDARD.encode(said.to_string())
}

/// a request that never got an answer, without the address it was for
pub(crate) fn unreachable(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "discord did not answer in time, try again".to_owned()
    } else if err.is_connect() {
        "discord could not be reached, check the connection and try again".to_owned()
    } else {
        "the connection to discord dropped, try again".to_owned()
    }
}

/// send something and hand back what came: the status, and the words
pub(crate) async fn post(
    request: reqwest::RequestBuilder,
) -> Result<(u16, zeroize::Zeroizing<String>), String> {
    let response = request.send().await.map_err(|err| unreachable(&err))?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(|err| unreachable(&err))?;
    Ok((status, zeroize::Zeroizing::new(text)))
}

/// try a name and a password
pub(crate) async fn check_password(login: Secret, password: Secret) -> LoginEvent {
    let asked = async {
        let body = json!({ "login": plain_login(login.show()), "password": password.show() });
        // it is in the request now, and this copy has nothing left to do
        drop(password);
        post(http().await?.post(LOGIN).json(&body)).await
    };
    asked.await.map_or_else(LoginEvent::Refused, |(status, body)| read_login(status, &body))
}

/// have discord text a code
pub(crate) async fn send_sms(ticket: Secret) -> LoginEvent {
    let asked = async { post(http().await?.post(TEXT).json(&json!({ "ticket": ticket.show() }))).await };
    asked.await.map_or_else(LoginEvent::Refused, |(status, body)| read_text_sent(status, &body))
}

/// try a code from either place
pub(crate) async fn check_code(
    method: MfaMethod,
    code: Secret,
    ticket: Secret,
    instance: Secret,
) -> LoginEvent {
    let asked = async {
        let kind = match method {
            MfaMethod::Totp => "totp",
            MfaMethod::Sms => "sms",
        };
        let body = json!({
            "code": code.show(),
            "ticket": ticket.show(),
            "login_instance_id": instance.show(),
        });
        post(http().await?.post(format!("{CODE}/{kind}")).json(&body)).await
    };
    asked.await.map_or_else(LoginEvent::Refused, |(status, body)| read_code(status, &body))
}

/// a phone number is written with gaps and dashes and sent without them
fn plain_login(login: &str) -> String {
    let login = login.trim();
    if login.starts_with('+') {
        login.chars().filter(|ch| !matches!(ch, ' ' | '-' | '(' | ')')).collect()
    } else {
        login.to_owned()
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
}

fn parse(body: &str) -> Option<Value> {
    serde_json::from_str(body).ok().filter(Value::is_object)
}

fn garbled() -> LoginEvent {
    LoginEvent::Refused("discord answered with something janem could not read, try again".to_owned())
}

/// what discord made of a name and a password
fn read_login(status: u16, body: &str) -> LoginEvent {
    if !(200..300).contains(&status) {
        return LoginEvent::Refused(refusal(status, body));
    }
    let Some(answer) = parse(body) else { return garbled() };
    if answer.get("suspended_user_token").is_some_and(|token| !token.is_null()) {
        return LoginEvent::Refused(SUSPENDED.to_owned());
    }
    // this comes before the token: one that arrives with something still to do is only good
    // for doing it
    let wanted: Vec<String> = answer
        .get("required_actions")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|one| Some(one.as_str()?.to_owned())).collect())
        .unwrap_or_default();
    if !wanted.is_empty() {
        return LoginEvent::NeedsAction(wanted);
    }
    if let Some(token) = text(&answer, "token") {
        return LoginEvent::SignedIn(token.into());
    }
    let has = |key: &str| answer.get(key).and_then(Value::as_bool) == Some(true);
    if !has("mfa") {
        return garbled();
    }
    let methods: Vec<MfaMethod> = [("totp", MfaMethod::Totp), ("sms", MfaMethod::Sms)]
        .into_iter()
        .filter_map(|(key, method)| has(key).then_some(method))
        .collect();
    if methods.is_empty() {
        return LoginEvent::Refused(
            "this account is backed up with a security key, which a terminal cannot read. scan a code instead"
                .to_owned(),
        );
    }
    match (text(&answer, "ticket"), text(&answer, "login_instance_id")) {
        (Some(ticket), Some(instance)) => LoginEvent::NeedsCode(Challenge {
            ticket: ticket.into(),
            instance: instance.into(),
            methods,
        }),
        _ => garbled(),
    }
}

/// whether the text went out, and to where
fn read_text_sent(status: u16, body: &str) -> LoginEvent {
    if !(200..300).contains(&status) {
        return LoginEvent::Refused(refusal(status, body));
    }
    LoginEvent::CodeSent(parse(body).and_then(|answer| text(&answer, "phone")))
}

/// what discord made of a code
fn read_code(status: u16, body: &str) -> LoginEvent {
    if !(200..300).contains(&status) {
        return LoginEvent::Refused(refusal(status, body));
    }
    match parse(body).and_then(|answer| text(&answer, "token")) {
        Some(token) => LoginEvent::SignedIn(token.into()),
        None => garbled(),
    }
}

/// why discord said no, in words
pub(crate) fn refusal(status: u16, body: &str) -> String {
    let answer = parse(body).unwrap_or(Value::Null);
    if answer.get("captcha_key").is_some_and(|key| !key.is_null()) {
        return CAPTCHA.to_owned();
    }
    if answer.get("suspended_user_token").is_some_and(|token| !token.is_null()) {
        return SUSPENDED.to_owned();
    }
    if status == 429 {
        let wait = answer.get("retry_after").and_then(Value::as_f64).unwrap_or(0.0).ceil() as u64;
        return match wait {
            0 => "discord says that was too many tries, wait a while".to_owned(),
            1..=90 => format!("discord says that was too many tries, wait {wait}s"),
            _ => format!("discord says that was too many tries, wait {} minutes", wait.div_ceil(60)),
        };
    }
    // a form that was wrong says which part of it was, under the part's own name
    let new_place = ["login", "password"].iter().any(|field| {
        answer["errors"][field]["_errors"].as_array().is_some_and(|list| {
            list.iter().any(|one| one["code"] == "ACCOUNT_LOGIN_VERIFICATION_EMAIL")
        })
    });
    if new_place {
        return "discord has not seen you sign in from here before and sent you an email. follow the link in it, then try again".to_owned();
    }
    match answer.get("code").and_then(Value::as_u64) {
        Some(50035) => "discord says the email, the phone number or the password is wrong".to_owned(),
        Some(60008) => "discord says that code is not right, or has run out".to_owned(),
        Some(20011 | 20013) => "this account is switched off or waiting to be deleted".to_owned(),
        Some(70007) => "discord wants a phone number confirmed first, in its own app".to_owned(),
        Some(70009) => "discord wants an email confirmed first, in its own app".to_owned(),
        _ => match text(&answer, "message") {
            Some(message) => format!("discord said no: {message}"),
            None if status >= 500 => format!("discord is having trouble ({status}), try again in a bit"),
            None => format!("discord said no and not why ({status})"),
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_request_carries_the_fingerprint_when_there_is_one() {
        let with = super::headers(Some("abc123"));
        assert_eq!(with.get("X-Fingerprint").map(|one| one.to_str().unwrap_or("")), Some("abc123"));
        assert!(with.get("X-Super-Properties").is_some(), "both headers, always");
        let without = super::headers(None);
        assert!(without.get("X-Fingerprint").is_none(), "and none when there is none");
        assert!(without.get("X-Super-Properties").is_some());
    }

    #[test]
    fn a_login_says_what_the_client_is() {
        use base64::Engine;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(super_properties())
            .expect("the blob is base64");
        let said: serde_json::Value = serde_json::from_slice(&raw).expect("and it is json");
        assert_eq!(said["os"], "Windows");
        assert_eq!(said["browser"], "Discord Client");
        assert_eq!(said["release_channel"], "stable");
        // the user agent is the one every other request carries, so the two cannot drift
        assert_eq!(said["browser_user_agent"], USER_AGENT);
        assert!(said["client_version"].as_str().is_some_and(|one| !one.is_empty()));
    }

    use super::*;

    fn said(event: LoginEvent) -> String {
        match event {
            LoginEvent::Refused(why) => why,
            other => panic!("not a refusal: {other:?}"),
        }
    }

    #[test]
    fn a_right_password_is_a_session() {
        assert_eq!(read_login(200, r#"{"token":"made up"}"#), LoginEvent::SignedIn("made up".into()));
        assert_eq!(read_code(200, r#"{"token":"made up"}"#), LoginEvent::SignedIn("made up".into()));
    }

    #[test]
    fn a_challenge_says_which_methods_the_account_has() {
        for (totp, sms, methods) in [
            (true, true, vec![MfaMethod::Totp, MfaMethod::Sms]),
            (true, false, vec![MfaMethod::Totp]),
            (false, true, vec![MfaMethod::Sms]),
        ] {
            let body = json!({"token": null, "mfa": true, "totp": totp, "sms": sms,
                "ticket": "one", "login_instance_id": "two"});
            assert_eq!(
                read_login(200, &body.to_string()),
                LoginEvent::NeedsCode(Challenge { ticket: "one".into(), instance: "two".into(), methods })
            );
        }
        // a key you plug in is neither of them, and the screen says what can read one
        let body = r#"{"mfa":true,"webauthn":"{}","ticket":"one","login_instance_id":"two"}"#;
        assert!(said(read_login(200, body)).contains("security key"));
        // and a challenge with no ticket cannot be answered
        said(read_login(200, r#"{"mfa":true,"totp":true}"#));
    }

    #[test]
    fn a_token_with_something_still_to_do_is_not_a_session() {
        let body = r#"{"token":"made up","required_actions":["update_password"]}"#;
        assert_eq!(read_login(200, body), LoginEvent::NeedsAction(vec!["update_password".into()]));
    }

    #[test]
    fn a_text_says_as_much_of_the_number_as_discord_does() {
        assert_eq!(read_text_sent(200, r#"{"phone":"+*******00"}"#), LoginEvent::CodeSent(Some("+*******00".into())));
        assert_eq!(read_text_sent(204, ""), LoginEvent::CodeSent(None));
        said(read_text_sent(400, r#"{"message":"no","code":1}"#));
    }

    #[test]
    fn every_refusal_is_in_words_and_carries_nothing_out_of_the_body() {
        let cases = [
            (400, r#"{"captcha_key":["captcha-required"],"captcha_rqtoken":"hidden"}"#, "captcha"),
            (400, r#"{"code":50035,"errors":{"login":{"_errors":[{"code":"INVALID_LOGIN"}]}},"ticket":"hidden"}"#, "wrong"),
            (400, r#"{"code":50035,"errors":{"login":{"_errors":[{"code":"ACCOUNT_LOGIN_VERIFICATION_EMAIL"}]}}}"#, "email"),
            (400, r#"{"code":60008,"message":"x","ticket":"hidden"}"#, "code is not right"),
            (403, r#"{"message":"x","suspended_user_token":"hidden"}"#, "suspended"),
            (403, r#"{"code":70007}"#, "phone number confirmed"),
            (403, r#"{"code":70009}"#, "email confirmed"),
            (403, r#"{"code":20013}"#, "switched off"),
            (429, r#"{"retry_after":4.2,"message":"hidden"}"#, "wait 5s"),
            (429, r#"{"retry_after":600.0}"#, "wait 10 minutes"),
            (429, "hidden", "too many tries"),
            (400, r#"{"message":"Something Else"}"#, "Something Else"),
            (502, "<html>hidden</html>", "502"),
            (418, "hidden", "418"),
        ];
        for (status, body, expected) in cases {
            for read in [read_login, read_code, read_text_sent] {
                let why = said(read(status, body));
                assert!(why.contains(expected), "{status} {body}: {why}");
                assert!(!why.contains("hidden"), "{why}");
            }
        }
        // suspended can also come with a yes
        assert!(said(read_login(200, r#"{"suspended_user_token":"hidden"}"#)).contains("suspended"));
    }

    #[test]
    fn an_answer_that_makes_no_sense_is_a_refusal_and_not_a_panic() {
        for body in ["", "null", "[]", "7", "{}", "hidden", r#"{"token":""}"#, r#"{"token":7,"mfa":"x"}"#] {
            assert!(!said(read_login(200, body)).contains("hidden"));
            assert!(!said(read_code(200, body)).contains("hidden"));
        }
    }

    #[test]
    fn a_phone_number_is_sent_without_its_gaps() {
        assert_eq!(plain_login(" +1 (555) 010-0000 "), "+15550100000");
        assert_eq!(plain_login(" some-one@example.com "), "some-one@example.com");
    }
}
