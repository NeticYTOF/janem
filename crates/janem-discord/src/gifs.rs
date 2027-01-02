//! the gif picker's data: what tenor hands back through discord.
//!
//! discord's own clients search tenor through the api rather than a public key, so
//! janem asks the same endpoint with the account's session. the shape below is what
//! comes back: a `results` list, each with `media_formats` carrying a `tinygif` for
//! a preview and a `gif` to send.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// one gif, as much of it as a terminal picker needs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gif {
    /// tenor's id for it
    pub id: String,
    /// the line that goes under it
    pub title: String,
    /// the gif itself, which is what gets sent
    pub url: String,
    /// the small version, for a preview
    pub preview: String,
    /// how wide the gif is
    pub width: u32,
    /// how tall the gif is
    pub height: u32,
}

impl Gif {
    /// how big it is, the way a picker shows it
    pub fn dims(&self) -> String {
        if self.width == 0 || self.height == 0 {
            "gif".to_owned()
        } else {
            format!("{}x{}", self.width, self.height)
        }
    }
}

/// read the results out of what the endpoint returns
///
/// anything missing is skipped rather than failing the whole search, because one
/// broken gif should not cost someone the picker. an item with no usable url is not
/// a gif, so it is dropped.
pub fn parse_results(body: &Value) -> Vec<Gif> {
    // discord's own answer is the list itself
    let Some(results) = body.get("results").unwrap_or(body).as_array() else {
        return Vec::new();
    };
    results.iter().filter_map(parse_one).collect()
}

/// one item from the results list
fn parse_one(item: &Value) -> Option<Gif> {
    let id = item.get("id").and_then(Value::as_str)?.to_owned();
    let formats = item.get("media_formats");

    let url = formats
        .and_then(|formats| formats.get("gif"))
        .and_then(|gif| gif.get("url"))
        .and_then(Value::as_str)
        .or_else(|| {
            formats
                .and_then(|formats| formats.get("mediumgif"))
                .and_then(|gif| gif.get("url"))
                .and_then(Value::as_str)
        })
        // `url` is a page about the gif there, and `src` is the gif
        .or_else(|| item.get("src").and_then(Value::as_str))
        .or_else(|| item.get("url").and_then(Value::as_str))?
        .to_owned();

    let preview = formats
        .and_then(|formats| formats.get("tinygif"))
        .and_then(|gif| gif.get("url"))
        .and_then(Value::as_str)
        .or_else(|| item.get("preview").and_then(Value::as_str))
        .unwrap_or(&url)
        .to_owned();

    let title = item
        .get("content_description")
        .and_then(Value::as_str)
        .or_else(|| item.get("title").and_then(Value::as_str))
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(&id)
        .to_owned();

    let dims = formats
        .and_then(|formats| formats.get("gif"))
        .and_then(|gif| gif.get("dims"))
        .and_then(Value::as_array);
    let side = |index: usize| {
        dims.and_then(|dims| dims.get(index))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32
    };

    let size = |key: &str, index: usize| match item.get(key).and_then(Value::as_u64) {
        Some(size) => size as u32,
        None => side(index),
    };
    Some(Gif { id, title, url, preview, width: size("width", 0), height: size("height", 1) })
}

/// a category the picker's strip offers, with the gif that stands for it
///
/// discord's `/gifs/trending` answer carries both: the names to put in the strip and one gif
/// per category to draw beside it
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifCategory {
    /// what it is called, which is also the word a search for it uses
    pub name: String,
    /// the small gif that stands for it, empty when the answer carried none
    pub preview: String,
}

/// read the categories out of what `/gifs/trending` returns
///
/// a category with no name is nothing anybody can pick, so it is dropped rather than shown
/// as a blank in the strip
pub fn parse_categories(body: &Value) -> Vec<GifCategory> {
    let Some(categories) = body.get("categories").and_then(Value::as_array) else {
        return Vec::new();
    };
    categories
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?.trim().to_owned();
            (!name.is_empty()).then(|| GifCategory {
                name,
                preview: item
                    .get("src")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body() -> Value {
        json!({
            "results": [
                {
                    "id": "123",
                    "content_description": "a cat typing",
                    "media_formats": {
                        "gif": { "url": "https://media.tenor.com/abc/cat.gif", "dims": [498, 280] },
                        "tinygif": { "url": "https://media.tenor.com/abc/cat-tiny.gif" }
                    }
                },
                {
                    "id": "456",
                    "media_formats": {
                        "mediumgif": { "url": "https://media.tenor.com/def/other.gif" }
                    }
                },
                { "id": "789", "content_description": "no url at all" }
            ]
        })
    }

    #[test]
    fn the_good_ones_come_through_in_order() {
        let gifs = parse_results(&body());
        assert_eq!(gifs.len(), 2);
        assert_eq!(gifs[0].title, "a cat typing");
        assert_eq!(gifs[0].url, "https://media.tenor.com/abc/cat.gif");
        assert_eq!(gifs[0].preview, "https://media.tenor.com/abc/cat-tiny.gif");
        assert_eq!(gifs[0].dims(), "498x280");
    }

    #[test]
    fn a_gif_with_no_title_is_named_by_its_id_and_has_no_preview() {
        let gifs = parse_results(&body());
        assert_eq!(gifs[1].title, "456");
        assert_eq!(gifs[1].url, "https://media.tenor.com/def/other.gif");
        assert_eq!(gifs[1].preview, gifs[1].url);
        assert_eq!(gifs[1].dims(), "gif");
    }

    #[test]
    fn an_item_with_no_url_is_dropped_rather_than_breaking_the_search() {
        let gifs = parse_results(&body());
        assert!(gifs.iter().all(|gif| !gif.title.contains("no url")), "{gifs:?}");
    }

    #[test]
    fn a_list_the_way_discord_answers_reads_too() {
        let gifs = parse_results(&json!([{
            "id": "a-cat", "title": "a cat", "url": "https://klipy.com/gifs/a-cat",
            "src": "https://static.klipy.com/a.gif", "gif_src": "https://static.klipy.com/a.webp",
            "width": 220, "height": 229, "preview": "https://static.klipy.com/a-small.gif"
        }]));
        assert_eq!(gifs[0].url, "https://static.klipy.com/a.gif");
        assert_eq!(gifs[0].preview, "https://static.klipy.com/a-small.gif");
        assert_eq!(gifs[0].dims(), "220x229");
    }

    #[test]
    fn the_strip_reads_the_categories_out_of_trending() {
        let categories = parse_categories(&json!({
            "categories": [
                { "name": "reactions", "src": "https://media.tenor.com/one.gif" },
                { "name": "   ", "src": "https://media.tenor.com/blank.gif" },
                { "name": " good morning " },
                { "src": "https://media.tenor.com/no-name.gif" }
            ],
            "gifs": []
        }));
        assert_eq!(categories.len(), 2, "{categories:?}");
        assert_eq!(categories[0].name, "reactions");
        assert_eq!(categories[0].preview, "https://media.tenor.com/one.gif");
        // a category the answer gave no picture for still names something to search for
        assert_eq!(categories[1].name, "good morning");
        assert_eq!(categories[1].preview, "");
    }

    #[test]
    fn a_body_with_no_categories_is_an_empty_strip_not_a_crash() {
        assert!(parse_categories(&json!({})).is_empty());
        assert!(parse_categories(&json!({ "categories": "nope" })).is_empty());
        assert!(parse_categories(&json!({ "categories": [] })).is_empty());
    }

    #[test]
    fn a_body_with_no_results_is_an_empty_search_not_a_crash() {
        assert!(parse_results(&json!({})).is_empty());
        assert!(parse_results(&json!({ "results": [] })).is_empty());
        assert!(parse_results(&json!({ "results": "nope" })).is_empty());
    }
}
