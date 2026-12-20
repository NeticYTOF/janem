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
    /// the text to look for, lowercased
    needle: String,
    /// only this author, when set
    from: Option<String>,
}

impl Query {
    /// parse a query: plain words match anywhere, `from:name` narrows to an author
    pub fn parse(input: &str) -> Self {
        let mut needle = String::new();
        let mut from = None;
        for word in input.split_whitespace() {
            if let Some(name) = word.strip_prefix("from:") {
                if !name.is_empty() {
                    from = Some(name.to_lowercase());
                }
            } else {
                if !needle.is_empty() {
                    needle.push(' ');
                }
                needle.push_str(&word.to_lowercase());
            }
        }
        Self { needle, from }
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
        if self.needle.is_empty() {
            return true;
        }
        message.content.to_lowercase().contains(&self.needle)
    }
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
