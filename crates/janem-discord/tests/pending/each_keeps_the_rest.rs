//! `model::each` promises that one thing janem cannot read costs that one thing and not the
//! list it was in (model.rs:18-19, the filter in `one` at model.rs:39-45). nothing asserts it.
//!
//! this file does not compile yet, on purpose. `each` is `pub(crate)` (model.rs:20), so an
//! integration test cannot name it. it moves up to `tests/each_keeps_the_rest.rs` the day
//! `each` is exported, or it becomes a unit test inside model.rs, which is the cheaper route
//! and needs no change to the crate at all.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct List {
    #[serde(default, deserialize_with = "janem_discord::model::each")]
    items: Vec<u64>,
}

#[test]
fn one_thing_in_a_list_that_cannot_be_read_costs_only_that_thing() {
    // the middle one is a string where a number belongs, so it is dropped and the rest stay
    let list: List = serde_json::from_str(r#"{"items":[1,"two",3]}"#).expect("the list itself reads");
    assert_eq!(list.items, vec![1, 3], "the two that could be read are kept, in order");
}

#[test]
fn a_list_that_is_not_there_is_empty_and_not_an_error() {
    let list: List = serde_json::from_str(r#"{}"#).expect("a missing list is not a failure");
    assert!(list.items.is_empty());
    let null: List = serde_json::from_str(r#"{"items":null}"#).expect("a null list is not a failure");
    assert!(null.items.is_empty());
}

#[test]
fn a_list_that_is_not_a_list_is_an_error_and_not_a_panic() {
    let wrong = serde_json::from_str::<List>(r#"{"items":7}"#);
    assert!(wrong.is_err(), "a number where a list belongs is a protocol error");
}
