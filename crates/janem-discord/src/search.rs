//! Searching the messages janem already has.
//!
//! Two sources: the cache, which is what the gateway has sent since the client
//! started, and the store, which is everything it has ever seen. Results are merged
//! by id, newest first, and the query matches message bodies and author names
//! case-insensitively. Discord's own search endpoint exists and can come later; this
//! one works with no network at all, which is the point of having a store.

use std::collections::HashMap;

use crate::ids::MessageId;
use crate::model::Message;

/// how a query is matched
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// the words to look for, lowercased: every one of them has to be somewhere in the body,
    /// in any order
    words: Vec<String>,
    /// only this author, when set
    from: Option<String>,
    /// only messages with these things: image, file, link
    has: Vec<String>,
    /// only messages on or after this date, as yyyy-mm-dd
    after: Option<String>,
    /// only messages on or before this date, as yyyy-mm-dd
    before: Option<String>,
}

impl Query {
    /// parse a query: plain words match anywhere, and the `name:value` filters narrow
    /// it - `from:name`, `has:image`, `has:file`, `has:link`, `after:2026-01-31`,
    /// `before:2026-02-01`. anything unrecognised is searched for as words, so a
    /// half-typed filter never throws the query away
    pub fn parse(input: &str) -> Self {
        let mut words: Vec<String> = Vec::new();
        let mut from = None;
        let mut has = Vec::new();
        let mut after = None;
        let mut before = None;
        for word in input.split_whitespace() {
            let lower = word.to_lowercase();
            if let Some(name) = lower.strip_prefix("from:") {
                if !name.is_empty() {
                    from = Some(name.to_owned());
                    continue;
                }
            }
            if let Some(what) = lower.strip_prefix("has:") {
                if matches!(what, "image" | "file" | "link") {
                    has.push(what.to_owned());
                    continue;
                }
            }
            if let Some(date) = lower.strip_prefix("after:") {
                if looks_like_a_date(date) {
                    after = Some(date.to_owned());
                    continue;
                }
            }
            if let Some(date) = lower.strip_prefix("before:") {
                if looks_like_a_date(date) {
                    before = Some(date.to_owned());
                    continue;
                }
            }
            words.push(lower);
        }
        Self { words, from, has, after, before }
    }

    /// does this message match
    pub fn matches(&self, message: &Message) -> bool {
        if let Some(from) = &self.from {
            let author = message.author.display_name().to_lowercase();
            let username = message.author.username.to_lowercase();
            if !author.contains(from) && !username.contains(from) {
                return false;
            }
        }
        // the timestamp is an iso string, so a date prefix compares correctly
        if let Some(after) = &self.after {
            if message.timestamp.get(..10).unwrap_or_default() < after.as_str() {
                return false;
            }
        }
        if let Some(before) = &self.before {
            if message.timestamp.get(..10).unwrap_or_default() > before.as_str() {
                return false;
            }
        }
        for what in &self.has {
            let matched = match what.as_str() {
                "image" => message.attachments.iter().any(|attachment| {
                    attachment
                        .content_type
                        .as_deref()
                        .is_some_and(|kind| kind.starts_with("image/"))
                }),
                "file" => !message.attachments.is_empty(),
                // a link is a link whether it was typed into the body or came as a card: a
                // link discord unfurled is on the message, and a person can see it
                "link" => {
                    message.content.contains("http://")
                        || message.content.contains("https://")
                        || message
                            .embeds
                            .iter()
                            .any(|embed| embed.url.as_deref().is_some_and(|url| url.starts_with("http")))
                }
                _ => true,
            };
            if !matched {
                return false;
            }
        }
        if self.words.is_empty() {
            return true;
        }
        // every word has to be there, in any order. discord's own search reads a query this way,
        // and a phrase search hides a message that says the same things in another order
        let body = message.content.to_lowercase();
        self.words.iter().all(|word| body.contains(word))
    }
}

/// a date filter only counts when it looks like one, so `before:tomorrow` is words
fn looks_like_a_date(value: &str) -> bool {
    value.len() == 10
        && value.chars().enumerate().all(|(index, ch)| match index {
            4 | 7 => ch == '-',
            _ => ch.is_ascii_digit(),
        })
}

/// search two sources of messages and merge them, newest first
pub fn search<'a>(
    query: &Query,
    sources: impl IntoIterator<Item = &'a Message>,
    limit: usize,
) -> Vec<Message> {
    let mut seen: HashMap<MessageId, Message> = HashMap::new();
    for message in sources {
        if query.matches(message) {
            seen.entry(message.id).or_insert_with(|| message.clone());
        }
    }
    let mut results: Vec<Message> = seen.into_values().collect();
    results.sort_by(|a, b| b.id.cmp(&a.id));
    results.truncate(limit);
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg_at(content: &str, timestamp: &str) -> Message {
        let json = serde_json::json!({
            "id": "1",
            "channel_id": "2",
            "author": { "id": "3", "username": "agneya", "global_name": "agneya" },
            "content": content,
            "timestamp": timestamp,
        });
        serde_json::from_value(json).expect("a message")
    }

    #[test]
    fn a_date_filter_only_counts_when_it_is_a_date() {
        assert!(looks_like_a_date("2026-01-31"));
        assert!(!looks_like_a_date("tomorrow"));
        assert!(!looks_like_a_date("2026-1-31"));
        let query = Query::parse("before:tomorrow");
        assert!(query.before.is_none(), "a word became a date");
    }

    #[test]
    fn after_and_before_narrow_by_day() {
        let query = Query::parse("after:2026-02-01 before:2026-02-03");
        assert!(query.matches(&msg_at("x", "2026-02-02T10:00:00+00:00")));
        assert!(!query.matches(&msg_at("x", "2026-01-31T23:00:00+00:00")));
        assert!(!query.matches(&msg_at("x", "2026-02-04T00:00:00+00:00")));
    }

    #[test]
    fn has_link_looks_for_a_url() {
        let query = Query::parse("has:link");
        assert!(query.matches(&msg_at("see https://example.com", "2026-02-02T10:00:00+00:00")));
        assert!(!query.matches(&msg_at("no links here", "2026-02-02T10:00:00+00:00")));
    }

    #[test]
    fn every_word_has_to_be_there_and_the_order_does_not_matter() {
        let query = Query::parse("hello world");
        assert!(query.matches(&msg_at("hello there world", "2026-02-02T10:00:00+00:00")));
        assert!(query.matches(&msg_at("world, hello", "2026-02-02T10:00:00+00:00")));
        assert!(
            !query.matches(&msg_at("hello", "2026-02-02T10:00:00+00:00")),
            "one of the words is not both of them"
        );
    }

    #[test]
    fn a_link_that_came_as_a_card_is_still_a_link() {
        let query = Query::parse("has:link");
        let card: Message = serde_json::from_value(serde_json::json!({
            "id": "7",
            "channel_id": "2",
            "author": { "id": "3", "username": "agneya" },
            "content": "look at this",
            "timestamp": "2026-02-02T10:00:00+00:00",
            "embeds": [{ "url": "https://example.com/story" }]
        }))
        .expect("a message with a card");
        assert!(query.matches(&card), "the link is on the message, in its card");
    }

    #[test]
    fn has_file_needs_an_attachment() {
        let query = Query::parse("has:file");
        assert!(!query.matches(&msg_at("just words", "2026-02-02T10:00:00+00:00")));
    }

    #[test]
    fn has_image_wants_a_picture_and_not_only_a_file() {
        let query = Query::parse("has:image");
        assert!(!query.matches(&msg_at("look", "2026-02-02T10:00:00+00:00")), "no file at all");
        let with = |id: &str, name: &str, kind: &str| -> Message {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "channel_id": "2",
                "author": { "id": "3", "username": "agneya" },
                "content": "look",
                "timestamp": "2026-02-02T10:00:00+00:00",
                "attachments": [{ "id": "9", "filename": name, "content_type": kind }]
            }))
            .expect("a message with a file")
        };
        assert!(query.matches(&with("5", "a.png", "image/png")));
        assert!(!query.matches(&with("6", "a.pdf", "application/pdf")), "a document is not a picture");
    }

    #[test]
    fn an_unknown_filter_is_searched_as_words() {
        let query = Query::parse("has:unicorn");
        assert!(query.has.is_empty());
        assert!(query.matches(&msg_at("a has:unicorn moment", "2026-02-02T10:00:00+00:00")));
    }

    use serde_json::json;

    fn message(id: u64, author: &str, content: &str) -> Message {
        serde_json::from_value(json!({
            "id": id.to_string(),
            "channel_id": "200",
            "author": { "id": "9", "username": author },
            "content": content,
            "timestamp": "2026-12-20T17:00:00+00:00"
        }))
        .unwrap()
    }

    #[test]
    fn a_plain_query_matches_the_body_case_insensitively() {
        let messages = vec![
            message(1, "aarav", "the build is Green"),
            message(2, "agneya", "the build is red"),
        ];
        let results = search(&Query::parse("green"), &messages, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, MessageId(1));
    }

    #[test]
    fn from_narrows_to_one_author() {
        let messages = vec![
            message(1, "aarav", "same words"),
            message(2, "agneya", "same words"),
        ];
        let results = search(&Query::parse("from:agneya same"), &messages, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].author.username, "agneya");
    }

    #[test]
    fn duplicates_from_cache_and_store_collapse() {
        let messages = vec![message(1, "aarav", "twice"), message(1, "aarav", "twice")];
        assert_eq!(search(&Query::parse("twice"), &messages, 10).len(), 1);
    }

    #[test]
    fn results_are_newest_first_and_limited() {
        let messages = vec![
            message(1, "aarav", "x"),
            message(3, "aarav", "x"),
            message(2, "aarav", "x"),
        ];
        let results = search(&Query::parse("x"), &messages, 2);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].id, MessageId(3));
        assert_eq!(results[1].id, MessageId(2));
    }
}
