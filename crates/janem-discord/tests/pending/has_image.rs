//! the `has:` filters in `search.rs` (parsed at search.rs:48-51, applied at search.rs:94-116).
//! each one has a test of its own; what nothing asserts is that two of them together have to
//! both hold, and that a word and a filter together have to both hold, which is what a person
//! typing `has:image cat` means.
//!
//! this file is a draft: it builds its messages as json, and the field names it uses are the
//! ones `model::Message` reads. check them against that deserializer before moving this up to
//! `tests/has_image.rs`; the day it moves, `Query` and `search` are already exported (lib.rs).

use janem_discord::Query;
use janem_discord::model::Message;

fn message(json: serde_json::Value) -> Message {
    serde_json::from_value(json).expect("a message")
}

fn with_picture() -> Message {
    message(serde_json::json!({
        "id": "1", "channel_id": "2", "content": "look",
        "timestamp": "2026-02-02T10:00:00+00:00",
        "author": { "id": "3", "username": "someone", "discriminator": "0", "global_name": null },
        "attachments": [{ "id": "4", "filename": "a.png", "content_type": "image/png", "size": 1, "url": "https://cdn/a.png" }],
    }))
}

fn plain() -> Message {
    message(serde_json::json!({
        "id": "5", "channel_id": "2", "content": "cat",
        "timestamp": "2026-02-02T10:00:00+00:00",
        "author": { "id": "3", "username": "someone", "discriminator": "0", "global_name": null },
        "attachments": [],
    }))
}

#[test]
fn a_filter_and_a_word_both_have_to_hold() {
    let query = Query::parse("has:image cat");
    assert!(query.matches(&plain()) == false, "a word alone is not a picture");
    assert!(query.matches(&with_picture()) == false, "a picture alone is not the word");
}

#[test]
fn two_filters_both_have_to_hold() {
    let query = Query::parse("has:image has:file");
    // the picture has no link in it, so a picture with no link does not answer for both
    assert!(!query.matches(&with_picture()), "one of the two is missing, so the message is out");
}
