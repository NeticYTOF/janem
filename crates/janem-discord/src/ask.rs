//! Things asked of discord whose answer is a list to read: who reacted, who somebody is, what
//! mentioned you, a forum's old threads, and what a search finds.

use serde_json::Value;

use crate::ids::{ChannelId, GuildId, MessageId, UserId};

/// one question
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// a message in your own language
    Translate(ChannelId, MessageId),
    /// who put each reaction on a message
    Reactors(ChannelId, MessageId),
    /// those who put one of them there, from after somebody, where one page was not all
    MoreReactors(ChannelId, MessageId, String, UserId),
    /// somebody's profile, and the note you keep on them
    Person(UserId, Option<GuildId>),
    /// the messages that mentioned you lately, or those from before one of them
    Mentions(Option<MessageId>),
    /// everybody you are friends with, have blocked, or have a request open with
    Friends,
    /// the closed threads of a channel, from the newest or from where a page of them ended
    Archived(ChannelId, Option<String>),
    /// more of the private ones, from where a page of them ended
    ArchivedPrivate(ChannelId, String),
    /// discord's own search of a server, or of one dm
    Search { guild: Option<GuildId>, channel: ChannelId, words: String, page: u32 },
}

/// one line of an answer, and where enter on it goes
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub guild: Option<GuildId>,
    pub channel: Option<ChannelId>,
    pub message: Option<MessageId>,
    /// the channel is a thread, which is opened rather than looked up in the list
    pub thread: bool,
    /// who the line is about, for what can be done about them
    pub person: Option<(UserId, String)>,
    /// it is one of the recent mentions, which can be taken off that list
    pub mention: bool,
    /// enter asks this instead of going anywhere, for the rest of a long answer
    pub more: Option<Ask>,
}

impl Row {
    pub(crate) fn said(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_str()?.parse().ok()
}

fn words<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer)?.as_str().filter(|said| !said.trim().is_empty())
}

fn name(user: &Value) -> &str {
    words(user, "/global_name").or_else(|| words(user, "/username")).unwrap_or("someone")
}

/// the people an account has something with: whoever is waiting for an answer first, then
/// friends by name, then those it is waiting for, then those not listened to
pub(crate) fn friend_rows(known: &[crate::model::Relationship]) -> Vec<Row> {
    use crate::model::Relationship as Kind;
    let mut rows: Vec<(u8, String, UserId, &str)> = known
        .iter()
        .filter_map(|row| {
            let (place, what) = match row.kind {
                Kind::INCOMING => (0, "wants to be friends"),
                Kind::BLOCKED => (3, "blocked"),
                Kind::OUTGOING => (2, "has not answered yet"),
                _ if row.user_ignored => (3, "ignored"),
                Kind::FRIEND => (1, ""),
                _ => return None,
            };
            let name = row.user.as_ref().map_or("someone", |user| user.display_name());
            Some((place, name.to_owned(), row.id, what))
        })
        .collect();
    rows.sort_by_key(|(place, name, ..)| (*place, name.to_lowercase()));
    let line = |name: &str, what: &str| if what.is_empty() { name.to_owned() } else { format!("{name}, {what}") };
    rows.into_iter().map(|(_, name, id, what)| Row { person: Some((id, name.clone())), ..Row::said(line(&name, what)) }).collect()
}

/// a message as one line that goes to it
pub(crate) fn message_row(message: &Value) -> Row {
    let mut text = words(message, "/content").unwrap_or("(a picture, a file or a card)").to_owned();
    for user in message.get("mentions").and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = number(user, "id") {
            let called = format!("@{}", name(user));
            text = text.replace(&format!("<@{id}>"), &called).replace(&format!("<@!{id}>"), &called);
        }
    }
    let said: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(90)
        .collect();
    Row {
        text: format!("{}: {said}", message.get("author").map_or("someone", name)),
        guild: number(message, "guild_id").map(GuildId),
        channel: number(message, "channel_id").map(ChannelId),
        message: number(message, "id").map(MessageId),
        ..Row::default()
    }
}

/// the people who put one emoji on a message
pub(crate) fn reactor_rows(emoji: &str, users: &Value) -> Vec<Row> {
    let shown = emoji.split(':').next().unwrap_or(emoji);
    users.as_array().into_iter().flatten().map(|user| Row::said(format!("{shown}  {}", name(user)))).collect()
}

/// a profile as lines
pub(crate) fn person_rows(profile: &Value, note: Option<&str>) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(user) = profile.get("user") {
        rows.push(Row::said(format!("{} (@{})", name(user), words(user, "/username").unwrap_or("?"))));
    }
    for (label, pointer) in [
        ("nickname here", "/guild_member/nick"),
        ("pronouns", "/user_profile/pronouns"),
    ] {
        if let Some(said) = words(profile, pointer) {
            rows.push(Row::said(format!("{label}: {said}")));
        }
    }
    if let Some(bio) = words(profile, "/user_profile/bio").or_else(|| words(profile, "/user/bio")) {
        rows.extend(bio.lines().filter(|line| !line.trim().is_empty()).map(Row::said));
    }
    let count = |key: &str| profile.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    rows.push(Row::said(format!("{} servers you share", count("mutual_guilds"))));
    rows.push(Row::said(match note.filter(|note| !note.is_empty()) {
        Some(note) => format!("your note: {note}"),
        None => "no note. /note writes one while they are picked in the people list".to_owned(),
    }));
    rows
}

/// one closed thread, which enter opens
pub(crate) fn thread_row(thread: &crate::model::Channel) -> Row {
    Row {
        guild: thread.guild_id,
        channel: Some(thread.id),
        thread: true,
        ..Row::said(thread.name.as_deref().unwrap_or("a thread"))
    }
}

/// what a search found. each hit comes wrapped in a list of its own
pub(crate) fn search_rows(body: &Value) -> Vec<Row> {
    let Some(found) = body.get("messages").and_then(Value::as_array) else {
        return vec![Row::said("discord is still reading this server, ask again in a moment")];
    };
    found.iter().filter_map(|around| around.get(0)).map(message_row).collect()
}

/// how many hits discord puts on a page, and the furthest in it will go
const PAGE: u64 = 25;
const FURTHEST: u64 = 9975;

/// where a page starts
pub(crate) fn search_offset(page: u32) -> u64 {
    (u64::from(page) * PAGE).min(FURTHEST)
}

/// whether there is another page after this one, and how many hits there are in all
pub(crate) fn search_more(body: &Value, page: u32) -> Option<u64> {
    let total = body.get("total_results")?.as_u64()?;
    let next = (u64::from(page) + 1) * PAGE;
    (next < total && next <= FURTHEST).then_some(total)
}

/// the id of the first message of a day, so a search can be narrowed to what came
/// before it or after it. a discord id carries its timestamp in the top bits,
/// counted in milliseconds from discord's own epoch
fn id_from_day(day: &str) -> Option<u64> {
    const DISCORD_EPOCH: i64 = 1_420_070_400_000;
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    // the day is the one on the clock here
    let midnight = date.and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).earliest()?;
    let since = midnight.timestamp_millis() - DISCORD_EPOCH;
    (since >= 0).then(|| (since as u64) << 22)
}

/// the words of a search. a name between quotes after a colon can have spaces in it
fn search_words(typed: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut open = false;
    for ch in typed.chars() {
        let word = words.last_mut().expect("there is always one");
        if ch == '"' && (open || word.ends_with(':')) {
            open = !open;
        } else if ch.is_whitespace() && !open {
            words.push(String::new());
        } else {
            word.push(ch);
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// `from:name`, `in:channel` and `has:image` narrow a search, and everything else is looked
/// for. a name that is nobody's comes back as words that say so
pub(crate) fn search_query(
    typed: &str,
    person: impl Fn(&str) -> Option<UserId>,
    place: impl Fn(&str) -> Option<ChannelId>,
) -> Result<String, String> {
    let mut content = Vec::new();
    let mut narrow = String::new();
    for word in search_words(typed) {
        let (by, value) = word.split_once(':').unwrap_or(("", &word));
        match by {
            "from" | "mentions" | "in" if value.is_empty() => return Err(format!("{by}: wants a name right after it")),
            "from" | "mentions" => {
                let who = person(value).ok_or_else(|| format!("nobody called {value} is known here"))?;
                let what = if by == "from" { "author_id" } else { "mentions" };
                narrow.push_str(&format!("&{what}={who}"));
            }
            "in" => {
                let at = place(value).ok_or_else(|| format!("there is no channel called {value} here"))?;
                narrow.push_str(&format!("&channel_id={at}"));
            }
            "has" if SEARCH_HAS.contains(&value) => narrow.push_str(&format!("&has={value}")),
            "pinned" if ["true", "false"].contains(&value) => narrow.push_str(&format!("&pinned={value}")),
            "before" | "after" if id_from_day(value).is_some() => {
                let what = if by == "before" { "max_id" } else { "min_id" };
                narrow.push_str(&format!("&{what}={}", id_from_day(value).unwrap_or_default()));
            }
            _ => content.push(word),
        }
    }
    let content = crate::rest::encode_query(&content.join(" "));
    Ok(if content.is_empty() { narrow.trim_start_matches('&').to_owned() } else { format!("content={content}{narrow}") })
}

/// what a message can be looked for by having
pub const SEARCH_HAS: [&str; 8] = ["link", "embed", "file", "video", "image", "sound", "sticker", "poll"];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_line_that_goes_to_a_message_names_who_it_names() {
        let row = message_row(&json!({ "id": "1", "content": "<@43> and <@!44>", "author": { "username": "kim" },
            "mentions": [{ "id": "43", "username": "lee" }, { "id": "44", "username": "ann", "global_name": "Ann" }] }));
        assert_eq!(row.text, "kim: @lee and @Ann");
    }

    #[test]
    fn whoever_waits_for_an_answer_is_first_among_the_friends() {
        let known: Vec<crate::model::Relationship> = serde_json::from_value(json!([
            { "id": "1", "type": 1, "user": { "id": "1", "username": "zora" } },
            { "id": "2", "type": 2, "user": { "id": "2", "username": "rude" } },
            { "id": "3", "type": 1, "user": { "id": "3", "username": "Abe" } },
            { "id": "4", "type": 3, "user": { "id": "4", "username": "wren" } },
            { "id": "5", "type": 0, "user_ignored": true, "user": { "id": "5", "username": "loud" } },
            { "id": "6", "type": 5, "user": { "id": "6", "username": "played with once" } },
        ]))
        .expect("relationships");
        let rows = friend_rows(&known);
        let said: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(said, ["wren, wants to be friends", "Abe", "zora", "loud, ignored", "rude, blocked"]);
        assert_eq!(rows[0].person, Some((UserId(4), "wren".to_owned())));
    }

    #[test]
    fn a_search_narrows_by_who_and_what_and_looks_for_the_rest() {
        let person = |name: &str| (name == "wren").then_some(UserId(7));
        let place = |_: &str| None::<ChannelId>;
        let query = |typed: &str| search_query(typed, person, place);
        assert_eq!(query("from:wren has:image the backup").unwrap(), "content=the+backup&author_id=7&has=image");
        assert_eq!(query("has:link").unwrap(), "has=link");
        // somebody unknown is not a word to look for, and an address is
        assert!(query("from:nobody").is_err());
        assert_eq!(query("https://a.b").unwrap(), "content=https%3A%2F%2Fa.b");
    }

    #[test]
    fn a_search_can_be_narrowed_to_a_day() {
        let search_query = |typed: &str| search_query(typed, |_| None, |_| None).unwrap();
        let day = super::id_from_day("2026-01-01").expect("a real day");
        // before: keeps what came before that day began, after: what came since
        assert_eq!(
            search_query("before:2026-01-01 the backup"),
            format!("content=the+backup&max_id={day}")
        );
        assert_eq!(
            search_query("after:2026-01-01 the backup"),
            format!("content=the+backup&min_id={day}")
        );
        // later days are larger ids, which is what makes the window work
        assert!(super::id_from_day("2026-06-01").unwrap() > day);
        // a date that is not a date stays a word
        assert_eq!(search_query("before:soon"), "content=before%3Asoon");
    }

    #[test]
    fn a_hit_is_a_line_that_knows_where_it_was_said() {
        let body = json!({ "messages": [[{ "id": "3", "channel_id": "2", "content": "a\nb", "author": { "username": "wren" } }]] });
        let rows = search_rows(&body);
        assert_eq!((rows[0].text.as_str(), rows[0].channel, rows[0].message), ("wren: a b", Some(ChannelId(2)), Some(MessageId(3))));
        assert_eq!(search_more(&json!({ "total_results": 60 }), 1), Some(60));
        assert_eq!(search_more(&json!({ "total_results": 50 }), 1), None);
        assert_eq!(search_more(&json!({ "total_results": 90_000 }), 399), None);
        assert!(search_rows(&json!({ "code": 110000 }))[0].text.contains("still reading"));
        assert_eq!(reactor_rows("cat:5", &json!([{ "username": "wren" }]))[0].text, "cat  wren");
    }
}
