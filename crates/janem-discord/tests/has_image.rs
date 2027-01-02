//! the `has:` filters in `search.rs` (parsed at search.rs:48-51, applied at search.rs:94-116).
//! each one has a test of its own; what nothing asserts is that two of them together have to
//! both hold, and that a word and a filter together have to both hold, which is what a person
//! typing `has:image cat` means.
//!
//! the fixtures are built as json because that is how discord says a message, and the field
//! names are the ones `model::Message` reads: attachments, content, timestamp and author, with
//! `Query` and `search` exported from lib.rs.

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

fn with_plain_file() -> Message {
    message(serde_json::json!({
        "id": "6", "channel_id": "2", "content": "",
        "timestamp": "2026-02-02T10:00:00+00:00",
        "author": { "id": "3", "username": "someone", "discriminator": "0", "global_name": null },
        "attachments": [{ "id": "7", "filename": "notes.txt", "content_type": "text/plain", "size": 3, "url": "https://cdn/notes.txt" }],
    }))
}

#[test]
fn two_filters_both_have_to_hold() {
    let query = Query::parse("has:image has:file");
    // a picture is a file as well, so it answers for both. what answers for only one of them is a
    // file that is not a picture, which is the pair `has_image_wants_a_picture_and_not_only_a_file`
    // keeps apart one filter at a time
    assert!(query.matches(&with_picture()), "a picture is a file as well");
    assert!(!query.matches(&with_plain_file()), "a file that is not a picture is only one of the two");
}
