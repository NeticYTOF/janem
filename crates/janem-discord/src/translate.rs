//! Putting a message into your language, by a service you name in the config: LibreTranslate,
//! or DeepL. Nothing is sent anywhere unless `[translate]` has a `url` and you ask.

use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::config::TranslateConfig;
use crate::error::Error;

static SERVICE: OnceLock<TranslateConfig> = OnceLock::new();

pub(crate) fn use_service(config: &TranslateConfig) {
    let _ = SERVICE.set(config.clone());
}

/// the words in your language. this goes to the service with its own key and nothing of discord's
pub(crate) async fn translate(text: &str) -> Result<String, Error> {
    let Some(service) = SERVICE.get().filter(|service| !service.url.is_empty()) else {
        // a failure, not a translation: a caller that cannot tell the two apart would one day
        // show the advice as if it were the words in their language
        return Err(Error::Internal(
            "to translate, put a [translate] url (and key) in config.toml".to_owned(),
        ));
    };
    let to = if service.to.is_empty() { "en" } else { &service.to };
    let client = reqwest::Client::new();
    let deepl = service.url.contains("deepl.com");
    let asked = if deepl {
        client
            .post(&service.url)
            .header("Authorization", format!("DeepL-Auth-Key {}", service.key))
            .json(&json!({ "text": [text], "target_lang": to.to_uppercase() }))
    } else {
        client
            .post(&service.url)
            .json(&json!({ "q": text, "source": "auto", "target": to, "format": "text", "api_key": service.key }))
    };
    let failed = |why: String| Error::Network(format!("the translator: {why}"));
    let answer = asked.send().await.map_err(|err| failed(err.to_string()))?;
    if !answer.status().is_success() {
        return Err(failed(format!("said {}", answer.status())));
    }
    let body: Value = answer.json().await.map_err(|err| failed(err.to_string()))?;
    said(&body).ok_or_else(|| failed("gave no words back".to_owned()))
}

fn said(body: &Value) -> Option<String> {
    let words = body.get("translatedText").or_else(|| body.pointer("/translations/0/text"))?;
    Some(words.as_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_translator_that_is_not_configured_is_a_failure_and_not_a_translation() {
        // nothing in a test calls `use_service`, so there is no url to send anything to
        let Err(why) = translate("bonjour").await else {
            panic!("an unconfigured translator answered as though it had translated");
        };
        assert!(why.message().contains("config.toml"), "{}", why.message());
    }

    #[test]
    fn either_service_is_understood() {
        assert_eq!(said(&json!({ "translatedText": "hi" })).as_deref(), Some("hi"));
        assert_eq!(said(&json!({ "translations": [{ "text": "hi" }] })).as_deref(), Some("hi"));
        assert_eq!(said(&json!({ "error": "no" })), None);
    }
}
