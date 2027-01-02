//! The Discord shapes janem passes around.
//!
//! Every struct is a strict reading of what discord sends. All of them deserialize
//! leniently: unknown fields are ignored, missing optional fields are `None`, and a
//! malformed required field is a protocol error, not a panic. A field discord adds
//! tomorrow is kept only by naming it here; there is no general escape hatch, because
//! one that nothing fills and nothing reads is a promise the crate does not hold.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::ids::{AttachmentId, ChannelId, EmojiId, GuildId, MessageId, RoleId, UserId};

/// a list where one thing janem cannot read costs that one thing and not the rest, because
/// discord adds shapes to everything and a server is worth more than one odd emoji in it
pub(crate) fn each<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    each_of_some(d).map(Option::unwrap_or_default)
}

/// the same, for a list that may not be there
fn each_of_some<'de, D, T>(d: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let list = Option::<Vec<Value>>::deserialize(d)?;
    Ok(list.map(|list| list.into_iter().filter_map(one).collect()))
}

/// one thing out of a list, or nothing and a line in the diary
fn one<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|err| {
            crate::diary::note(|| format!("left out one {}: {err}", std::any::type_name::<T>()))
        })
        .ok()
}

/// a list on its own, as a page of messages is
#[derive(Debug, Deserialize)]
#[serde(transparent, bound = "T: DeserializeOwned")]
pub(crate) struct Each<T>(#[serde(deserialize_with = "each")] pub Vec<T>);

/// discord writes null where it means nothing, and that is not a reason to drop the rest
fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

/// a time as discord writes it, in milliseconds. what is not one is no time at all
fn moment<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(moment_in(&Value::deserialize(d)?))
}

pub(crate) fn moment_in(value: &Value) -> Option<i64> {
    let written = || chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok();
    value.as_i64().or_else(|| Some(written()?.timestamp_millis()))
}

/// a set of permissions, which discord's older versions write as a number and this one as its digits
fn bits<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(text) => text,
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    })
}

/// a person, or only their id
fn whose<'de, D: Deserializer<'de>>(d: D) -> Result<UserId, D::Error> {
    let value = Value::deserialize(d)?;
    user_in(&value).ok_or_else(|| serde::de::Error::custom("nobody"))
}

/// the id in a person, or in what is only their id
pub(crate) fn user_in(value: &Value) -> Option<UserId> {
    value.get("id").unwrap_or(value).as_str().and_then(|id| UserId::parse(id).ok())
}

/// a user, as it appears on a message author or a member
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub username: String,
    #[serde(default)]
    pub discriminator: Option<String>,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bot: Option<bool>,
    #[serde(default)]
    pub system: Option<bool>,
}

/// somebody who is not allowed back into a server, and why
///
/// this is discord's ban object as the bans list returns it: the user, and the reason the
/// person who banned them gave, which is null when they gave none
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Ban {
    pub user: User,
    #[serde(default)]
    pub reason: Option<String>,
}

/// what discord answers a search with: the hits, grouped by the conversation they
/// came from, and how many there are altogether
#[derive(Debug, Clone, serde::Deserialize)]
pub struct SearchResults {
    #[serde(default, deserialize_with = "or_default")]
    pub total_results: u64,
    #[serde(default, deserialize_with = "each")]
    pub messages: Vec<Vec<Message>>,
}

impl SearchResults {
    /// the hits as one list, with discord's grouping flattened away: a hit is a hit
    /// whatever conversation it came from
    pub fn hits(&self) -> Vec<Message> {
        self.messages.iter().flatten().cloned().collect()
    }
}

/// one person's profile: what the member card shows beyond their name
///
/// the same call answers for a friend and for a stranger in a server, so the fields
/// are all optional: a bot has no bio, an account with no banner has no colour
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Profile {
    pub user: User,
    #[serde(default)]
    pub bio: Option<String>,
    /// what the account says about itself, up to forty characters. a profile with none
    /// set sends none, and a private profile sends none whatever is set
    #[serde(default)]
    pub pronouns: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub accent_color: Option<i64>,
    #[serde(default, deserialize_with = "each")]
    pub mutual_guilds: Vec<MutualGuild>,
}

/// a server the two of you are both in, which is the honest way to say why someone
/// you do not know is on your screen
#[derive(Debug, Clone, serde::Deserialize)]
pub struct MutualGuild {
    pub id: GuildId,
    #[serde(default)]
    pub nick: Option<String>,
}

impl Profile {
    /// the servers you share with this person, by the name janem knows them by
    pub fn shared_server_count(&self) -> usize {
        self.mutual_guilds.len()
    }
}

/// someone on your friends list, or a request to be on it
///
/// discord calls the state a relationship and numbers it: 1 friend, 2 blocked,
/// 3 a request that came from them, 4 a request you sent. the number is kept as it
/// arrives rather than mapped to a smaller set, because a value discord adds later
/// should still read as itself
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Relationship {
    pub id: UserId,
    #[serde(rename = "type")]
    pub kind: i64,
    /// who it is. an update names them by id alone
    #[serde(default)]
    pub user: Option<User>,
    /// what they say is folded away and tells nobody, and they are not told
    #[serde(default)]
    pub user_ignored: bool,
}

impl Relationship {
    /// the numbers discord uses
    pub const FRIEND: i64 = 1;
    pub const BLOCKED: i64 = 2;
    pub const INCOMING: i64 = 3;
    pub const OUTGOING: i64 = 4;

    /// a friend, so someone you can dm without asking
    pub fn is_friend(&self) -> bool {
        self.kind == Self::FRIEND
    }

    /// a request in either direction, which is what the list has to show as waiting
    pub fn is_request(&self) -> bool {
        self.kind == Self::INCOMING || self.kind == Self::OUTGOING
    }

    /// blocked, so their messages can be left out rather than shown and then hidden
    pub fn is_blocked(&self) -> bool {
        self.kind == Self::BLOCKED
    }

    /// somebody whose words are not wanted, whichever of the two ways that was said
    pub fn is_unheard(&self) -> bool {
        self.is_blocked() || self.user_ignored
    }
}

impl User {
    /// the name to draw: the display name when there is one, the username otherwise
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }

    /// the two characters shown when there is no avatar image
    pub fn initials(&self) -> String {
        let name = self.display_name();
        let mut chars = name.chars().filter(|c| c.is_alphanumeric());
        match (chars.next(), chars.next()) {
            (Some(a), Some(b)) => format!("{a}{b}").to_uppercase(),
            (Some(a), None) => a.to_uppercase().to_string(),
            _ => "?".to_owned(),
        }
    }
}

/// a guild member: the user plus the guild-specific bits
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default, deserialize_with = "each")]
    pub roles: Vec<RoleId>,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub premium_since: Option<String>,
    #[serde(default)]
    pub deaf: Option<bool>,
    #[serde(default)]
    pub mute: Option<bool>,
    /// when a timeout on this person ends, if they are in one
    #[serde(default)]
    pub communication_disabled_until: Option<String>,
    /// they have not accepted the rules of the server yet
    #[serde(default, deserialize_with = "or_default")]
    pub pending: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub flags: u64,
}

/// a role
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Role {
    pub id: RoleId,
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub color: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub hoist: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub position: i32,
    #[serde(default, deserialize_with = "bits")]
    pub permissions: String,
    #[serde(default, deserialize_with = "or_default")]
    pub managed: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub mentionable: bool,
}

impl Role {
    /// rgb for the role colour, when it has one
    pub fn rgb(&self) -> Option<(u8, u8, u8)> {
        if self.color == 0 {
            return None;
        }
        let c = self.color;
        Some(((c >> 16) as u8, ((c >> 8) & 0xff) as u8, (c & 0xff) as u8))
    }
}

/// an emoji, custom or unicode
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Emoji {
    #[serde(default)]
    pub id: Option<EmojiId>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub animated: Option<bool>,
    /// it cannot be used at the moment, because the server lost the boosts it needs
    #[serde(default)]
    pub available: Option<bool>,
    /// the only roles that can use it, when there are any
    #[serde(default, deserialize_with = "each")]
    pub roles: Vec<RoleId>,
}

impl Emoji {
    /// the text to send in a reaction: `name:id` for custom, the glyph for unicode
    pub fn reaction_text(&self) -> String {
        match (self.name.as_deref(), self.id) {
            (Some(name), Some(id)) => format!("{name}:{id}"),
            (Some(name), None) => name.to_owned(),
            _ => String::new(),
        }
    }

    /// how it is written inside a message body
    pub fn mention(&self) -> String {
        match (self.name.as_deref(), self.id) {
            (Some(name), Some(id)) => format!("<:{}:{}>", name, id),
            (Some(name), None) => name.to_owned(),
            _ => String::new(),
        }
    }
}

/// one reaction summary on a message
///
/// a reaction can be ordinary, or a burst - discord's word for a super reaction - or both at
/// once, which is why the count splits: `count` is the whole number and `count_details` says
/// how much of it is bursts. a screen that draws them the same way is drawing two different
/// things as one
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reaction {
    pub count: u32,
    pub me: bool,
    pub emoji: Emoji,
    /// how the count splits between ordinary reactions and bursts
    #[serde(default)]
    pub count_details: Option<ReactionCounts>,
    /// the colours a burst draws in, as discord sends them
    #[serde(default)]
    pub burst_colors: Vec<String>,
    /// whether one of the bursts on it is mine
    #[serde(default)]
    pub me_burst: bool,
    /// whether this reaction is a burst at all
    #[serde(default)]
    pub burst: bool,
}

impl Reaction {
    /// how many of the count are bursts, which is zero when discord did not say
    pub fn burst_count(&self) -> u32 {
        self.count_details.as_ref().map_or(0, |counts| counts.burst)
    }

    /// whether every one of them is a burst, which is when it is drawn as one
    pub fn only_bursts(&self) -> bool {
        self.burst || (self.count > 0 && self.burst_count() == self.count)
    }
}

/// how a reaction's count splits
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReactionCounts {
    /// how many are bursts
    #[serde(default)]
    pub burst: u32,
    /// how many are ordinary
    #[serde(default)]
    pub normal: u32,
}

/// an uploaded file on a message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub id: AttachmentId,
    pub filename: String,
    #[serde(default, deserialize_with = "or_default")]
    pub size: u64,
    #[serde(default, deserialize_with = "or_default")]
    pub url: String,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

/// a slash command a channel offers
///
/// the client sees the commands it is allowed to run, with their options, so the
/// composer can suggest them and the backend can turn typed words into the payload
/// discord expects
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppCommand {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub description: String,
    #[serde(default, deserialize_with = "or_default")]
    pub application_id: String,
    /// what the app it belongs to is called, which is listed beside the commands
    #[serde(default, deserialize_with = "or_default")]
    pub app: String,
    /// which writing of the command this is. discord takes no command without it
    #[serde(default, deserialize_with = "or_default")]
    pub version: String,
    /// the server it was made for, when it is not everywhere the app is
    #[serde(default, deserialize_with = "or_default")]
    pub guild_id: Option<String>,
    #[serde(rename = "type", default, deserialize_with = "or_default")]
    pub kind: u8,
    #[serde(default, deserialize_with = "each")]
    pub options: Vec<CommandOption>,
}

/// one entry in the account's `guild_folders` setting
///
/// discord stores the rail's order here too, not only its grouping: a folder with no
/// id and a single server in it is a server that is not in a folder, sitting where it
/// sits in the list
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GuildFolder {
    /// the folder's own number, or nothing for a server standing on its own
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// what the folder is called, when it is called anything
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// the colour it is drawn in, as 0xRRGGBB
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    /// the servers in it, in the order they are drawn
    #[serde(default, deserialize_with = "each")]
    pub guild_ids: Vec<String>,
}

impl GuildFolder {
    /// a server on its own, which is what discord calls an unnamed folder of one
    pub fn single(guild_id: &str) -> Self {
        Self {
            guild_ids: vec![guild_id.to_owned()],
            ..Self::default()
        }
    }

    /// what a rail row says: the folder's name, or the one server in it
    pub fn label(&self, name_of: impl Fn(&str) -> String) -> String {
        match self.name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => self
                .guild_ids
                .first()
                .map(|id| name_of(id))
                .unwrap_or_default(),
        }
    }
}

/// the account settings janem reads: the folders today, more if it needs them
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct UserSettings {
    /// the rail's folders, in order, when the account has any
    #[serde(default, deserialize_with = "each_of_some")]
    pub guild_folders: Option<Vec<GuildFolder>>,
}

impl AppCommand {
    /// the options a person has to give, in the order they are asked for
    pub fn wanted(&self) -> Vec<&CommandOption> {
        self.options.iter().filter(|option| option.required).collect()
    }

    /// how it is shown in a list
    pub fn label(&self) -> String {
        match self.description.trim() {
            "" => format!("/{}", self.name),
            description => format!("/{}  {}", self.name, description),
        }
    }
}

/// one of the values an option will take
///
/// the name is for people and the value is for the command, and they are not always
/// the same word: a colour offered as "blue" can be the number 3 underneath
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommandChoice {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    /// what the command wants back, which may be a string, a number or a yes or no
    #[serde(default)]
    pub value: serde_json::Value,
}

/// one option of a slash command
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommandOption {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub description: String,
    #[serde(rename = "type", default, deserialize_with = "or_default")]
    pub kind: u8,
    #[serde(default, deserialize_with = "or_default")]
    pub required: bool,
    /// the app has words to offer for it, which depend on what is typed
    #[serde(default, deserialize_with = "or_default")]
    pub autocomplete: bool,
    /// the values it will take, when it only takes some
    #[serde(default, deserialize_with = "each")]
    pub choices: Vec<CommandChoice>,
    #[serde(default, deserialize_with = "each")]
    pub options: Vec<CommandOption>,
}

/// a sticker on a message
///
/// the picture itself is a cdn url built from the id; what a terminal can show
/// without another fetch is the name
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StickerItem {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(rename = "format_type", default, deserialize_with = "or_default")]
    pub format_type: u8,
}

/// one sticker a person can send
///
/// the cdn url is built from the id and the format, so the picker has a name, a pack
/// and a picture without another fetch
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sticker {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "format_type", default, deserialize_with = "or_default")]
    pub format_type: u8,
    /// the pack it belongs to, filled in when the list is flattened
    #[serde(skip)]
    pub pack: Option<String>,
}

impl Sticker {
    /// what a picker shows: the name, and the pack it came from
    pub fn line(&self) -> String {
        match &self.pack {
            Some(pack) => format!("{} ({pack})", self.name),
            None => self.name.clone(),
        }
    }

    /// the picture, from the cdn, in the format discord keeps it in
    pub fn url(&self) -> String {
        let format = match self.format_type {
            2 => "apng",
            3 => "gif",
            4 => "webp",
            _ => "png",
        };
        format!("https://media.discordapp.net/stickers/{}.{format}", self.id)
    }
}

/// one of the boosts this account pays for, and whether it is being used
///
/// a person buys boosts in a bundle and spends them one at a time, so the question before
/// boosting is which of these are already spent. discord answers with the server a spent one
/// is boosting and with nothing for a free one, and only which it is matters here: which
/// server is a question for the guild's own list
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoostSlot {
    /// the slot's id, which is what spending it names
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    /// the boost that was placed with it, when one was
    #[serde(default)]
    pub premium_guild_subscription: Option<serde_json::Value>,
}

impl BoostSlot {
    /// whether this slot is already boosting a server
    pub fn in_use(&self) -> bool {
        self.premium_guild_subscription.is_some()
    }
}

/// an invite, seen before it is accepted: enough to say what it leads to
///
/// this is the preview rather than the thing made by `create_invite`: what a person needs
/// before joining is the server's name, what it is for, and how many people are in it. the
/// inviter is left out on purpose, because discord sends a whole user object there and a
/// partial one would make the whole preview fail to parse
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Invite {
    /// the code, which is the only part accepting it needs
    #[serde(default, deserialize_with = "or_default")]
    pub code: String,
    /// the server it leads to, when it leads to one
    #[serde(default)]
    pub guild: Option<InviteGuild>,
    /// the channel it opens
    #[serde(default)]
    pub channel: Option<InviteChannel>,
    /// how many people are in that server
    #[serde(default)]
    pub member_count: Option<u32>,
    /// how many people are in it right now
    #[serde(default)]
    pub presence_count: Option<u32>,
    /// how many people have come in by it. this is what a channel's own list is looked at
    /// for, and a preview leaves it empty
    #[serde(default)]
    pub uses: Option<u32>,
    /// how many may come in by it, or zero for no limit
    #[serde(default)]
    pub max_uses: Option<u32>,
    /// how long it lasts, in seconds, or zero for ever
    #[serde(default)]
    pub max_age: Option<u32>,
    /// whether the people who come in by it are only in for the session
    #[serde(default)]
    pub temporary: Option<bool>,
}

impl Invite {
    /// what a preview says: the server, and how big it is
    pub fn line(&self) -> String {
        let name = self.guild.as_ref().map(|guild| guild.name.clone()).unwrap_or_else(|| "a server".to_owned());
        match self.member_count {
            Some(count) => format!("{name}, {count} members"),
            None => name,
        }
    }
}

/// the server an invite leads to, as much of it as the invite carries
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InviteGuild {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    /// what the server is for, which public ones fill in
    #[serde(default)]
    pub description: Option<String>,
}

/// the channel an invite opens
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InviteChannel {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    /// discord's channel type, as a number
    #[serde(rename = "type", default, deserialize_with = "or_default")]
    pub kind: u8,
}

/// what a server shows somebody who has just joined: a line about the place, and a few
/// channels to start in
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WelcomeScreen {
    /// the line at the top
    #[serde(default)]
    pub description: Option<String>,
    /// the channels it offers, in the order it offers them
    #[serde(default)]
    pub welcome_channels: Vec<WelcomeChannel>,
}

/// one of the channels a welcome screen offers
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WelcomeChannel {
    /// which channel
    #[serde(default, deserialize_with = "or_default")]
    pub channel_id: String,
    /// what it says beside the channel
    #[serde(default, deserialize_with = "or_default")]
    pub description: String,
    /// a custom emoji, by id, when one is used
    #[serde(default)]
    pub emoji_id: Option<String>,
    /// a unicode emoji, when one is used
    #[serde(default)]
    pub emoji_name: Option<String>,
}

/// something a server has said is going to happen, and when
///
/// a scheduled event is either external - a place named in words, which is what this crate
/// makes - or in a voice or stage channel, which is what `channel_id` carries. the times are
/// the iso strings discord sends rather than parsed instants: what a screen shows is the
/// string discord wrote, and turning it into a local time is the screen's business
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScheduledEvent {
    #[serde(default, deserialize_with = "or_default")]
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// when it starts, as discord writes it
    #[serde(default)]
    pub scheduled_start_time: Option<String>,
    /// when it ends, when it was given an end
    #[serde(default)]
    pub scheduled_end_time: Option<String>,
    /// 1 for a stage, 2 for voice, 3 for somewhere else
    #[serde(rename = "entity_type", default, deserialize_with = "or_default")]
    pub entity_type: u8,
    /// 1 scheduled, 2 active, 3 finished, 4 cancelled
    #[serde(default, deserialize_with = "or_default")]
    pub status: u8,
    /// where it is, in words, for one that is not in a channel
    #[serde(default)]
    pub entity_metadata: Option<ScheduledEventPlace>,
    /// the channel it is in, for one that is
    #[serde(default)]
    pub channel_id: Option<String>,
    /// how many said they are coming
    #[serde(default)]
    pub user_count: Option<u32>,
}

impl ScheduledEvent {
    /// where it is, whichever kind it is
    pub fn where_it_is(&self) -> String {
        if let Some(place) = self.entity_metadata.as_ref().and_then(|meta| meta.location.as_deref()) {
            return place.to_owned();
        }
        self.channel_id.clone().unwrap_or_default()
    }
}

/// where a scheduled event that is not in a channel happens
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScheduledEventPlace {
    #[serde(default)]
    pub location: Option<String>,
}

/// a poll on a message
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Poll {
    #[serde(default, deserialize_with = "or_default")]
    pub question: PollQuestion,
    #[serde(default, deserialize_with = "each")]
    pub answers: Vec<PollAnswer>,
    /// whether somebody can pick more than one
    #[serde(default, deserialize_with = "or_default")]
    pub allow_multiselect: bool,
    #[serde(default)]
    pub results: Option<PollResults>,
    /// when it ends, for one that does
    #[serde(default)]
    pub expiry: Option<String>,
}

/// what a poll asks
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PollQuestion {
    #[serde(default, deserialize_with = "or_default")]
    pub text: String,
}

/// one answer someone can pick
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PollAnswer {
    #[serde(default, deserialize_with = "or_default")]
    pub answer_id: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub poll_media: PollMedia,
}

/// the text an answer shows
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PollMedia {
    #[serde(default, deserialize_with = "or_default")]
    pub text: String,
    #[serde(default, deserialize_with = "or_default")]
    pub emoji: Option<Emoji>,
}

/// what the votes add up to
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PollResults {
    #[serde(default, deserialize_with = "each")]
    pub answer_counts: Vec<PollCount>,
    #[serde(default, deserialize_with = "or_default")]
    pub is_finalized: bool,
}

/// how many votes one answer has
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PollCount {
    #[serde(default, deserialize_with = "or_default")]
    pub id: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub count: u64,
    #[serde(default, deserialize_with = "or_default")]
    pub me_voted: bool,
}

/// one field of an embed
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default, deserialize_with = "or_default")]
    pub inline: bool,
}

/// an embed, all of it optional because discord sends all shapes
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Embed {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default, deserialize_with = "each")]
    pub fields: Vec<EmbedField>,
    #[serde(default)]
    pub author: Option<Value>,
    #[serde(default)]
    pub footer: Option<Value>,
    #[serde(default)]
    pub image: Option<Value>,
    #[serde(default)]
    pub thumbnail: Option<Value>,
}

/// a webhook: something that posts into a channel under a name of its own
///
/// there is no token field, and that is deliberate rather than unfinished. a webhook's token
/// lets anybody post as it, so it is a credential: it is read at the moment a link is asked for
/// and dropped straight after, and a type that cannot hold one cannot leak one through an
/// event, a store file or a log line
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Webhook {
    #[serde(deserialize_with = "crate::ids::number")]
    pub id: u64,
    pub name: String,
    /// the channel it posts into
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// the server it belongs to, which discord leaves out of a channel's own list
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    /// the hash of its picture, if it has one
    #[serde(default)]
    pub avatar: Option<String>,
}

/// what an auto-moderation rule does when it fires
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoModAction {
    /// 1 blocks the message, 2 sends an alert, 3 times the person out
    #[serde(rename = "type")]
    pub kind: u8,
    /// the timeout's length, on a timeout, and nothing on the other two
    #[serde(default)]
    pub metadata: Value,
}

/// one auto-moderation rule
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoModRule {
    #[serde(deserialize_with = "crate::ids::number")]
    pub id: u64,
    pub name: String,
    /// 1 when a message is sent, 2 when somebody joins
    #[serde(default)]
    pub event_type: u8,
    /// 1 keyword, 3 spam, 4 a keyword preset, 5 mention spam, 6 a member's profile. discord will
    /// not change this after a rule exists, which is why it is not part of the edit
    #[serde(default)]
    pub trigger_type: u8,
    /// what the trigger looks for: the keywords, the presets, the mention limit. the shape
    /// depends on the trigger type, so this stays as it came
    #[serde(default)]
    pub trigger_metadata: Value,
    #[serde(default, deserialize_with = "each")]
    pub actions: Vec<AutoModAction>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, deserialize_with = "each")]
    pub exempt_roles: Vec<RoleId>,
    #[serde(default, deserialize_with = "each")]
    pub exempt_channels: Vec<ChannelId>,
}

/// one line of a server's audit log
///
/// discord sends the person who did it as an id, and the person themselves in the page's
/// `users`, so an entry on its own cannot say a name - which is why a page carries both
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuditEntry {
    #[serde(deserialize_with = "crate::ids::number")]
    pub id: u64,
    /// what was done, as discord numbers it. `audit_action` says what a number means
    #[serde(default)]
    pub action_type: u16,
    /// who did it, if discord said
    #[serde(default)]
    pub user_id: Option<UserId>,
    /// what it was done to: a channel, a person, a role, or a message, by id
    #[serde(default)]
    pub target_id: Option<String>,
    /// why, when the person who did it gave a reason
    #[serde(default)]
    pub reason: Option<String>,
    /// what changed, in discord's own shape. the sets differ by action and typing all of them
    /// is a project of its own, so this stays as it came
    #[serde(default)]
    pub changes: Value,
}

/// a page of the audit log: what happened, and who the people in it are
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuditPage {
    #[serde(default, rename = "audit_log_entries", deserialize_with = "each")]
    pub entries: Vec<AuditEntry>,
    #[serde(default, deserialize_with = "each")]
    pub users: Vec<User>,
}

/// what an audit action number means, in the words an admin screen can put on a row
///
/// the numbers are discord's and they only ever grow, so this is a match that answers `None`
/// for one it does not know: a screen can then say the number rather than nothing at all. it
/// lives here because it is discord's numbering, not the interface's
#[must_use]
pub fn audit_action(action: u16) -> Option<&'static str> {
    Some(match action {
        1 => "changed the server",
        10 => "made a channel",
        11 => "changed a channel",
        12 => "deleted a channel",
        13 => "added a permission overwrite",
        14 => "changed a permission overwrite",
        15 => "deleted a permission overwrite",
        16 => "reordered channels",
        20 => "kicked somebody",
        21 => "pruned inactive members",
        22 => "banned somebody",
        23 => "lifted a ban",
        24 => "changed a member",
        25 => "changed a member's roles",
        26 => "moved a member between channels",
        27 => "disconnected a member from a call",
        28 => "added a bot",
        30 => "made a role",
        31 => "changed a role",
        32 => "deleted a role",
        33 => "reordered roles",
        40 => "made an invite",
        41 => "changed an invite",
        42 => "deleted an invite",
        50 => "made a webhook",
        51 => "changed a webhook",
        52 => "deleted a webhook",
        60 => "added an emoji",
        61 => "changed an emoji",
        62 => "deleted an emoji",
        72 => "deleted a message",
        73 => "deleted messages",
        74 => "pinned a message",
        75 => "unpinned a message",
        80 => "added an integration",
        81 => "changed an integration",
        82 => "removed an integration",
        83 => "started a stage",
        84 => "changed a stage",
        85 => "ended a stage",
        90 => "made a sticker",
        91 => "changed a sticker",
        92 => "deleted a sticker",
        100 => "made an event",
        101 => "changed an event",
        102 => "cancelled an event",
        110 => "made a thread",
        111 => "changed a thread",
        112 => "deleted a thread",
        140 => "made an auto-mod rule",
        141 => "changed an auto-mod rule",
        142 => "deleted an auto-mod rule",
        143 => "blocked a message with auto-mod",
        144 => "flagged a message with auto-mod",
        145 => "timed somebody out with auto-mod",
        146 => "quarantined somebody with auto-mod",
        _ => return None,
    })
}

/// a permission overwrite on a channel
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionOverwrite {
    #[serde(deserialize_with = "crate::ids::number")]
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default, deserialize_with = "bits")]
    pub allow: String,
    #[serde(default, deserialize_with = "bits")]
    pub deny: String,
}

/// a channel of any type; the type decides which optional fields are present
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    /// for a post in a forum, whether it is pinned there. for the forum, whether a post
    /// needs a tag
    #[serde(default, deserialize_with = "or_default")]
    pub flags: u64,
    #[serde(default)]
    pub position: Option<i32>,
    #[serde(default)]
    pub parent_id: Option<ChannelId>,
    /// how many messages a thread holds, as the server counts them
    #[serde(default)]
    pub message_count: Option<u32>,
    /// how many people are in a thread
    #[serde(default)]
    pub member_count: Option<u32>,
    #[serde(default, deserialize_with = "each")]
    pub permission_overwrites: Vec<PermissionOverwrite>,
    #[serde(default)]
    pub nsfw: Option<bool>,
    #[serde(default)]
    pub last_message_id: Option<MessageId>,
    /// when something was last pinned here
    #[serde(default, deserialize_with = "moment")]
    pub last_pin_timestamp: Option<i64>,
    #[serde(default)]
    pub rate_limit_per_user: Option<u32>,
    /// who started it, for a thread
    #[serde(default)]
    pub owner_id: Option<UserId>,
    /// how many people a voice channel holds, or 0 for as many as come
    #[serde(default, deserialize_with = "or_default")]
    pub user_limit: u32,
    #[serde(default, deserialize_with = "each_of_some")]
    pub recipients: Option<Vec<User>>,
    #[serde(default)]
    pub thread_metadata: Option<Value>,
    /// the tags this forum offers, empty on anything that is not a forum
    #[serde(default, deserialize_with = "each")]
    pub available_tags: Vec<ForumTag>,
    /// the tags a post carries, as ids into its forum's list
    #[serde(default, deserialize_with = "each")]
    pub applied_tags: Vec<String>,
    /// zero for newest activity first, one for creation order
    #[serde(default)]
    pub default_sort_order: Option<u8>,
}


/// a tag a forum offers, so a post can be filtered by it
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct ForumTag {
    /// the id a post carries when it uses this tag
    pub id: String,
    /// what the tag is called
    pub name: String,
    /// only the people who look after threads put it on or take it off
    pub moderated: bool,
    /// the emoji that goes with it, when there is one
    #[serde(rename = "emoji_name")]
    pub emoji: Option<String>,
}

impl Channel {
    /// a thread only the people who look after threads can write in
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.thread_metadata.as_ref().and_then(|about| about.get("locked")).and_then(Value::as_bool) == Some(true)
    }

    /// a forum that takes no post without a tag
    #[must_use]
    pub fn needs_tag(&self) -> bool {
        self.flags & (1 << 4) != 0
    }

    /// does this forum read newest activity first. discord's default is activity, and a
    /// forum set to creation order is the exception worth naming
    pub fn sorts_by_activity(&self) -> bool {
        self.default_sort_order.unwrap_or(0) == 0
    }

    /// the names of the tags a post carries, skipping ids this forum does not offer
    pub fn tag_names(&self, tags: &[String]) -> Vec<String> {
        let offered = &self.available_tags;
        tags.iter()
            .filter_map(|id| {
                offered
                    .iter()
                    .find(|tag| &tag.id == id)
                    .map(|tag| tag.name.clone())
            })
            .collect()
    }
}

/// channel types janem draws differently
pub const CHANNEL_TEXT: u8 = 0;
pub const CHANNEL_DM: u8 = 1;
pub const CHANNEL_VOICE: u8 = 2;
pub const CHANNEL_GROUP_DM: u8 = 3;
pub const CHANNEL_CATEGORY: u8 = 4;
pub const CHANNEL_ANNOUNCEMENT: u8 = 5;
pub const CHANNEL_FORUM: u8 = 15;
pub const CHANNEL_MEDIA: u8 = 16;

impl Channel {
    /// can messages be sent here
    pub const fn is_textual(&self) -> bool {
        matches!(
            self.kind,
            CHANNEL_TEXT | CHANNEL_DM | CHANNEL_GROUP_DM | CHANNEL_ANNOUNCEMENT
        )
    }

    /// a channel to talk in rather than read: voice, or a stage
    pub const fn is_spoken(&self) -> bool {
        matches!(self.kind, CHANNEL_VOICE | 13)
    }

    /// is this a category header row
    pub const fn is_category(&self) -> bool {
        self.kind == CHANNEL_CATEGORY
    }

    /// the name to draw, with a fallback for dms that have no name
    /// a forum, where the conversation is a list of posts rather than a stream
    ///
    /// a forum channel and a media channel are the same thing to a client: the
    /// messages live in threads hung off it, one per post
    pub fn is_forum(&self) -> bool {
        matches!(self.kind, 15 | 16)
    }

    pub fn display_name(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        match &self.recipients {
            Some(users) if !users.is_empty() => users
                .iter()
                .map(|u| u.display_name().to_owned())
                .collect::<Vec<_>>()
                .join(", "),
            _ => "unnamed".to_owned(),
        }
    }
}

/// a message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub channel_id: ChannelId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    pub author: User,
    #[serde(default)]
    pub member: Option<Member>,
    #[serde(default, deserialize_with = "or_default")]
    pub content: String,
    #[serde(default, deserialize_with = "or_default")]
    pub timestamp: String,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub tts: Option<bool>,
    #[serde(default)]
    pub mention_everyone: Option<bool>,
    #[serde(default, deserialize_with = "each")]
    pub mentions: Vec<User>,
    #[serde(default, deserialize_with = "each")]
    pub mention_roles: Vec<RoleId>,
    #[serde(default, deserialize_with = "each")]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "each")]
    pub embeds: Vec<Embed>,
    #[serde(default, deserialize_with = "each")]
    pub sticker_items: Vec<StickerItem>,
    #[serde(default)]
    pub poll: Option<Poll>,
    #[serde(default, deserialize_with = "each_of_some")]
    pub reactions: Option<Vec<Reaction>>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(rename = "type", default, deserialize_with = "or_default")]
    pub kind: u8,
    #[serde(default)]
    pub referenced_message: Option<Box<Message>>,
    /// the thread that was started from this message
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<Value>,
    /// what was forwarded, when this is a forward: it has no words of its own
    #[serde(default, deserialize_with = "each", skip_serializing_if = "Vec::is_empty")]
    pub message_snapshots: Vec<Value>,
    /// what sent it, when that was a webhook or an answer to a command and not somebody
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_id: Option<String>,
    /// a card a bot built out of parts, with its words inside them
    #[serde(default, deserialize_with = "each", skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Value>,
    /// among others, whether it was sent without telling anybody
    #[serde(default, deserialize_with = "or_default")]
    pub flags: u64,
    /// what happened has been put in words, so a copy kept on disk is not put in them twice
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) told: bool,
}

/// the mark discord puts on a message that is somebody else's, passed on
const FORWARD: u64 = 1 << 14;

impl Message {
    /// whether these are words somebody wrote here, which are the only ones that can be changed
    #[must_use]
    pub fn is_written(&self) -> bool {
        matches!(self.kind, 0 | 19) && self.flags & FORWARD == 0
    }

    /// whether nobody sent it: there is no account behind a webhook. what answers a command
    /// comes the same way, and has one
    #[must_use]
    pub fn is_from_nobody(&self) -> bool {
        self.webhook_id.is_some() && !matches!(self.kind, 20 | 23)
    }

    /// what discord says about something that happened, in words, when that is what this is and
    /// more is known than that it happened. the content is then what it was about, and drawn as
    /// it is it reads as something somebody said
    fn happened(&self) -> Option<String> {
        let about = safe(self.content.trim());
        let whom = self.mentions.first().map(|user| (user.id, safe(user.display_name())));
        let field = |name: &str| {
            let mut fields = self.embeds.iter().flat_map(|embed| &embed.fields);
            fields.find(|field| field.name == name).map(|field| safe(&field.value))
        };
        Some(match self.kind {
            1 => format!("*added {}*", whom?.1),
            2 if whom.as_ref()?.0 == self.author.id => "*left*".to_owned(),
            2 => format!("*took {} out*", whom?.1),
            4 if !about.is_empty() => format!("*changed the name to {about}*"),
            8 if about.parse::<u32>().is_ok_and(|times| times > 1) => format!("*boosted the server {about} times*"),
            8..=11 => "*boosted the server*".to_owned(),
            12 if !about.is_empty() => format!("*followed {about} here*"),
            18 if !about.is_empty() => format!("*started a thread: {about}*"),
            24 => {
                let rule = field("rule_name").map(|rule| format!(": {rule}")).unwrap_or_default();
                let said = self.embeds.iter().find_map(|embed| embed.description.as_deref()).unwrap_or_default();
                let said: String = said.lines().map(|line| format!("\n> {line}")).collect();
                format!("*automod stopped a message{rule}*{said}")
            }
            27 if !about.is_empty() => format!("*started a stage: {about}*"),
            28 => "*ended the stage*".to_owned(),
            31 if !about.is_empty() => format!("*the stage is about {about} now*"),
            46 => {
                let question = field("poll_question_text").map(|asked| format!(": {asked}")).unwrap_or_default();
                let all: u64 = field("total_votes")?.parse().ok()?;
                let votes = if all == 1 { "1 vote".to_owned() } else { format!("{all} votes") };
                let words = [field("victor_answer_emoji_name"), field("victor_answer_text")];
                let words: Vec<String> = words.into_iter().flatten().filter(|part| !part.is_empty()).collect();
                let end = match field("victor_answer_votes") {
                    _ if all == 0 => "nobody voted".to_owned(),
                    Some(won) if !words.is_empty() => format!("**{}** won with {won} of {votes}", words.join(" ")),
                    _ => format!("it was a tie, with {votes}"),
                };
                format!("*the poll has ended{question}*\n{end}")
            }
            _ => return None,
        })
    }

    /// the parts of a card, from the top down: their words, what can be pressed in them, and the
    /// pictures and files they hold
    fn open_parts(&mut self, parts: &[Value], out: &mut Vec<String>) {
        for part in parts {
            let list = |key: &str| part.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            match part.get("type").and_then(Value::as_u64) {
                Some(1) => {
                    let row: Vec<String> = list("components").iter().filter_map(control).collect();
                    if !row.is_empty() {
                        out.push(format!("-# {}", row.join("  ")));
                    }
                    continue;
                }
                Some(10) => out.extend(part.get("content").and_then(Value::as_str).map(str::to_owned)),
                Some(11) => self.hold(part.get("media"), None),
                Some(12) => list("items").iter().for_each(|item| self.hold(item.get("media"), None)),
                Some(13) => self.hold(part.get("file"), Some(part)),
                _ => {}
            }
            self.open_parts(list("components"), out);
            if let Some(beside) = part.get("accessory") {
                match control(beside) {
                    Some(button) => out.push(format!("-# {button}")),
                    None => self.open_parts(std::slice::from_ref(beside), out),
                }
            }
        }
    }

    /// a picture or a file out of a card, put where those of any other message are. one that
    /// came with the message as well is there already
    fn hold(&mut self, media: Option<&Value>, file: Option<&Value>) {
        let Some(media) = media else { return };
        let Some(url) = media.get("url").and_then(Value::as_str) else { return };
        let place = |url: &str| url.split('?').next().unwrap_or_default().to_owned();
        if self.attachments.iter().any(|known| place(&known.url) == place(url)) {
            return;
        }
        let name = place(url).rsplit('/').next().unwrap_or("file").to_owned();
        let moves = media.get("content_type").and_then(Value::as_str).is_some_and(|kind| !kind.starts_with("image/"))
            || [".mp4", ".webm", ".mov"].iter().any(|end| name.to_lowercase().ends_with(end));
        if file.is_none() && !moves {
            self.embeds.push(Embed { kind: Some("image".to_owned()), image: Some(media.clone()), ..Embed::default() });
            return;
        }
        let about = |key: &str| file.and_then(|file| file.get(key));
        let name = about("name").and_then(Value::as_str).unwrap_or(&name);
        let size = about("size").and_then(Value::as_u64).unwrap_or(0);
        self.attachments.extend(one::<Attachment>(serde_json::json!({ "id": "0", "filename": name, "size": size, "url": url })));
    }

    /// put what is said somewhere other than the content where it is looked for, so that no
    /// message that says something is ever drawn as nothing
    pub(crate) fn open_up(&mut self) {
        if !self.told
            && let Some(said) = self.happened()
        {
            self.content = said;
            self.told = true;
            if matches!(self.kind, 24 | 46) {
                self.embeds.clear();
            }
        }
        for forwarded in std::mem::take(&mut self.message_snapshots) {
            self.flags |= FORWARD;
            let Some(inside) = forwarded.get("message") else { continue };
            let said = inside.get("content").and_then(Value::as_str).unwrap_or_default();
            let quoted: Vec<String> = said.lines().map(|line| format!("> {line}")).collect();
            let lead = if self.content.is_empty() { "" } else { "\n" };
            self.content.push_str(&format!("{lead}*forwarded*"));
            if !quoted.is_empty() {
                self.content.push_str(&format!("\n{}", quoted.join("\n")));
            }
            let list = |key: &str| inside.get(key).cloned().unwrap_or_default();
            self.attachments.extend(each(list("attachments")).unwrap_or_default());
            self.embeds.extend(each(list("embeds")).unwrap_or_default());
        }
        let parts = std::mem::take(&mut self.components);
        let mut said: Vec<String> = Some(std::mem::take(&mut self.content)).filter(|text| !text.is_empty()).into_iter().collect();
        self.open_parts(&parts, &mut said);
        self.content = said.join("\n");
        if self.content.is_empty() {
            self.content = match self.kind {
                1 => "*added somebody*",
                2 => "*took somebody out, or left*",
                3 => "*started a call*",
                5 => "*changed the picture*",
                6 => "*pinned a message*",
                7 => "*joined the server*",
                8..=11 => "*boosted the server*",
                12 => "*followed a channel here*",
                18 => "*started a thread*",
                21 => "*the message this thread is about*",
                24 => "*a message was stopped by automod*",
                46 => "*a poll has ended*",
                _ => "",
            }
            .to_owned();
        }
    }

    /// when it was sent, in whole seconds since the epoch
    ///
    /// the timestamp discord sends is the only thing that can be compared between two
    /// messages; the formatted clock is for reading, not for deciding whether two
    /// messages came one after the other
    pub fn at(&self) -> Option<i64> {
        chrono::DateTime::parse_from_rfc3339(&self.timestamp)
            .ok()
            .map(|at| at.timestamp())
    }

    /// was this edited after it was sent
    pub fn is_edited(&self) -> bool {
        self.edited_timestamp.is_some()
    }

    /// does this message mention the given user
    pub fn mentions_user(&self, user: UserId) -> bool {
        self.mentions.iter().any(|u| u.id == user)
    }
}

/// a name or a title with nothing in it that would be read as a mark
fn safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '*' | '_' | '~' | '`' | '|' | '\\' => out.extend(['\\', ch]),
            _ if ch.is_control() => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// a button or a menu of a bot's. only discord can press one, and one that is a link goes
/// where it says
fn control(part: &Value) -> Option<String> {
    let text = |key: &str| part.get(key).and_then(Value::as_str).filter(|said| !said.is_empty()).map(safe);
    let menu = match part.get("type").and_then(Value::as_u64)? {
        2 => {
            let emoji = part.pointer("/emoji/name").and_then(Value::as_str).map(|name| {
                // a server's own is a picture, and only its name can be written
                if part.pointer("/emoji/id").is_some_and(|id| !id.is_null()) { format!(":{name}:") } else { name.to_owned() }
            });
            let words: Vec<String> = emoji.into_iter().chain(text("label")).collect();
            let words = if words.is_empty() { "button".to_owned() } else { words.join(" ") };
            return Some(match part.get("url").and_then(Value::as_str) {
                Some(url) => format!("[{}]({url})", words.replace('[', "(").replace(']', ")")),
                None => format!("[{words}]"),
            });
        }
        3 => "pick",
        5 => "pick somebody",
        6 => "pick a role",
        7 => "pick somebody or a role",
        8 => "pick a channel",
        _ => return None,
    };
    Some(format!("[{} \u{25be}]", text("placeholder").unwrap_or_else(|| menu.to_owned())))
}

/// a presence update for one member
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Presence {
    /// discord sends a whole person here, or only their id, depending on where it came from
    #[serde(alias = "user", deserialize_with = "whose")]
    pub user_id: UserId,
    #[serde(default, deserialize_with = "or_default")]
    pub status: String,
    #[serde(default, deserialize_with = "each")]
    pub activities: Vec<Value>,
    #[serde(default)]
    pub client_status: Option<Value>,
}

/// how far a channel has been read
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadState {
    pub id: ChannelId,
    #[serde(default)]
    pub last_message_id: Option<MessageId>,
    #[serde(default, deserialize_with = "or_default")]
    pub mention_count: u32,
    /// the newest pin that was looked at
    #[serde(default, deserialize_with = "moment")]
    pub last_pin_timestamp: Option<i64>,
}

/// a guild, as ready and guild create send it
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guild {
    pub id: GuildId,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub owner_id: Option<UserId>,
    #[serde(default, deserialize_with = "each")]
    pub channels: Vec<Channel>,
    #[serde(default, deserialize_with = "each")]
    pub roles: Vec<Role>,
    #[serde(default, deserialize_with = "each")]
    pub emojis: Vec<Emoji>,
    /// the threads going on that this account is in
    #[serde(default, deserialize_with = "each")]
    pub threads: Vec<Channel>,
    #[serde(default)]
    pub member_count: Option<u32>,
    #[serde(default, deserialize_with = "each_of_some")]
    pub members: Option<Vec<Member>>,
    #[serde(default, deserialize_with = "each_of_some")]
    pub presences: Option<Vec<Presence>>,
    /// who is sitting in voice, as a guild create sends it
    #[serde(default, deserialize_with = "each")]
    pub voice_states: Vec<GuildVoiceState>,
    #[serde(default, deserialize_with = "each")]
    pub features: Vec<String>,
    /// how much discord wants to know of somebody before they can write, from 0 to 4
    #[serde(default, deserialize_with = "or_default")]
    pub verification_level: u8,
    /// what is told to somebody who has not chosen: 0 everything, 1 only mentions
    #[serde(default)]
    pub default_message_notifications: Option<u8>,
}

/// one person's place in voice, as a guild create sends it
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildVoiceState {
    pub user_id: UserId,
    /// the channel they are in, absent when they are not in voice
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// muted on their end
    #[serde(default, deserialize_with = "or_default")]
    pub self_mute: bool,
    /// deafened on their end
    #[serde(default, deserialize_with = "or_default")]
    pub self_deaf: bool,
    /// sharing their screen
    #[serde(default, deserialize_with = "or_default")]
    pub self_stream: bool,
    /// with their camera on
    #[serde(default, deserialize_with = "or_default")]
    pub self_video: bool,
    #[serde(flatten)]
    pub hush: Hush,
}

/// what the server does to somebody in a call, whatever they do on their end
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hush {
    /// a moderator muted them for everybody
    #[serde(default, deserialize_with = "or_default")]
    pub mute: bool,
    /// a moderator keeps them from hearing anybody
    #[serde(default, deserialize_with = "or_default")]
    pub deaf: bool,
    /// they may not speak in this channel, or are in the audience of a stage
    #[serde(default, deserialize_with = "or_default")]
    pub suppress: bool,
}

impl Hush {
    /// whether nobody hears them, however open their microphone is
    #[must_use]
    pub fn silent(self) -> bool {
        self.mute || self.suppress
    }
}

/// the account janem is signed in as
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurrentUser {
    pub user: User,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sticker_knows_its_line_and_its_picture() {
        let sticker: Sticker = serde_json::from_value(serde_json::json!({
            "id": "749054660769218631",
            "name": "Wave",
            "description": "hello",
            "format_type": 1
        }))
        .expect("a sticker reads");
        assert_eq!(sticker.line(), "Wave", "no pack means just the name");
        assert_eq!(
            sticker.url(),
            "https://media.discordapp.net/stickers/749054660769218631.png"
        );
        let mut packed = sticker.clone();
        packed.pack = Some("discord".to_owned());
        packed.format_type = 3;
        assert_eq!(packed.line(), "Wave (discord)");
        assert!(packed.url().ends_with(".gif"), "the format decides the file");
    }

    /// every field of a poll, read from the shape discord sends it in. this is the test that
    /// fails when one of them is renamed: the parse still succeeds, the field sits at its
    /// default, and the assertion that reads it is the only thing that would notice
    #[test]
    fn a_poll_is_read_field_by_field() {
        let raw = serde_json::json!({
            "question": { "text": "tea?" },
            "answers": [
                { "answer_id": 1, "poll_media": { "text": "yes" } },
                { "answer_id": 2, "poll_media": { "emoji": { "name": "coffee" } } }
            ],
            "allow_multiselect": true,
            "expiry": "2027-01-02T00:00:00+00:00",
            "results": {
                "is_finalized": true,
                "answer_counts": [{ "id": 1, "count": 3, "me_voted": true }]
            }
        });
        let poll: Poll = serde_json::from_value(raw).expect("a poll reads");
        assert_eq!(poll.question.text, "tea?");
        assert_eq!(poll.answers.len(), 2);
        assert_eq!(poll.answers[0].answer_id, 1);
        assert_eq!(poll.answers[0].poll_media.text, "yes");
        assert_eq!(poll.answers[1].poll_media.text, "", "an answer can be an emoji alone");
        assert!(poll.answers[1].poll_media.emoji.is_some(), "the emoji is read");
        assert!(poll.allow_multiselect, "the flag is read");
        assert_eq!(poll.expiry.as_deref(), Some("2027-01-02T00:00:00+00:00"));
        let results = poll.results.expect("the results are read");
        assert!(results.is_finalized);
        assert_eq!(results.answer_counts.len(), 1);
        assert_eq!(results.answer_counts[0].id, 1);
        assert_eq!(results.answer_counts[0].count, 3);
        assert!(results.answer_counts[0].me_voted);
    }

    /// the same poll with one field spelled another way parses anyway, because every field of a
    /// poll has a default: nothing fails, nothing is logged, and the poll is quietly wrong. this
    /// is the hole the test above is shaped to catch, written down so nobody mistakes a lenient
    /// parse for a correct one
    #[test]
    fn a_poll_field_spelled_another_way_is_a_default_and_not_an_error() {
        let renamed = serde_json::json!({
            "question": { "text": "tea?" },
            "answers": [{ "answerId": 1, "poll_media": { "text": "yes" } }]
        });
        let poll: Poll = serde_json::from_value(renamed).expect("a lenient parse");
        assert_eq!(poll.answers[0].answer_id, 0, "`answerId` is not `answer_id`");
        assert!(poll.results.is_none());
        assert!(!poll.allow_multiselect);
    }

    /// a member as discord sends one, every field read. all ten are defaulted, so a fixture
    /// that spells one wrongly parses into a member that says nothing about it
    #[test]
    fn a_member_is_read_field_by_field() {
        let raw = serde_json::json!({
            "user": { "id": "9", "username": "aarav" },
            "nick": "a",
            "roles": ["10", "11"],
            "joined_at": "2026-01-01T00:00:00+00:00",
            "premium_since": "2026-02-01T00:00:00+00:00",
            "deaf": false,
            "mute": true,
            "communication_disabled_until": "2026-03-01T00:00:00+00:00",
            "pending": true,
            "flags": 2
        });
        let member: Member = serde_json::from_value(raw).expect("a member reads");
        assert_eq!(member.user.expect("the user").id, UserId(9));
        assert_eq!(member.nick.as_deref(), Some("a"));
        assert_eq!(member.roles, vec![RoleId(10), RoleId(11)], "the roles are read as ids");
        assert_eq!(member.joined_at.as_deref(), Some("2026-01-01T00:00:00+00:00"));
        assert_eq!(member.premium_since.as_deref(), Some("2026-02-01T00:00:00+00:00"));
        assert_eq!(member.deaf, Some(false), "a deaf member is not a member with no answer");
        assert_eq!(member.mute, Some(true));
        assert_eq!(
            member.communication_disabled_until.as_deref(),
            Some("2026-03-01T00:00:00+00:00")
        );
        assert!(member.pending);
        assert_eq!(member.flags, 2);
    }

    /// the hole, for a member: a renamed `user` leaves a row with nobody in it, and the parse
    /// succeeds. every place that reads a member has to answer for that, not the parser
    #[test]
    fn a_member_field_spelled_another_way_is_a_default_and_not_an_error() {
        let renamed = serde_json::json!({ "person": { "id": "9", "username": "aarav" } });
        let member: Member = serde_json::from_value(renamed).expect("a lenient parse");
        assert!(member.user.is_none(), "`person` is not `user`");
        assert!(member.roles.is_empty());
        assert_eq!(member.flags, 0);
    }

    /// an invite preview, every field read
    #[test]
    fn an_invite_is_read_field_by_field() {
        let raw = serde_json::json!({
            "code": "abc123",
            "guild": { "id": "10", "name": "the place", "description": "what it is for" },
            "channel": { "id": "11", "name": "general", "type": 0 },
            "member_count": 42,
            "presence_count": 7,
            "uses": 3,
            "max_uses": 0,
            "max_age": 86400,
            "temporary": false
        });
        let invite: Invite = serde_json::from_value(raw).expect("an invite reads");
        assert_eq!(invite.code, "abc123");
        let guild = invite.guild.expect("the server");
        assert_eq!(guild.id, "10");
        assert_eq!(guild.name, "the place");
        assert_eq!(guild.description.as_deref(), Some("what it is for"));
        let channel = invite.channel.expect("the channel");
        assert_eq!(channel.id, "11");
        assert_eq!(channel.name, "general");
        assert_eq!(channel.kind, 0);
        assert_eq!(invite.member_count, Some(42));
        assert_eq!(invite.presence_count, Some(7));
        assert_eq!(invite.uses, Some(3));
        assert_eq!(invite.max_uses, Some(0), "zero is no limit, which is a value");
        assert_eq!(invite.max_age, Some(86400));
        assert_eq!(invite.temporary, Some(false));
        assert_eq!(invite.line(), "the place, 42 members");
    }

    /// and the hole for an invite: a code spelled another way is no code at all, and nothing
    /// says so. accepting an invite needs the code, so this is the field that matters most
    #[test]
    fn an_invite_field_spelled_another_way_is_a_default_and_not_an_error() {
        let renamed = serde_json::json!({
            "invite_code": "abc123",
            "guild": { "id": "10", "name": "the place" }
        });
        let invite: Invite = serde_json::from_value(renamed).expect("a lenient parse");
        assert_eq!(invite.code, "", "`invite_code` is not `code`");
        assert!(invite.uses.is_none());
        assert_eq!(invite.line(), "the place", "no count is a line without one");
    }

    /// the rest of the fully-defaulted types, every field read from a full fixture. each of
    /// them also parses from `{}`, so these assertions are the only thing between a renamed
    /// field and a quiet zero
    #[test]
    fn the_small_types_are_read_field_by_field() {
        let counts: ReactionCounts =
            serde_json::from_value(serde_json::json!({ "burst": 3, "normal": 4 })).expect("counts");
        assert_eq!((counts.burst, counts.normal), (3, 4));

        let choice: CommandChoice =
            serde_json::from_value(serde_json::json!({ "name": "blue", "value": 3 }))
                .expect("a choice");
        assert_eq!(choice.name, "blue");
        assert_eq!(
            choice.value,
            serde_json::json!(3),
            "a colour offered as a word is a number underneath"
        );

        let slot: BoostSlot = serde_json::from_value(serde_json::json!({
            "id": "5",
            "premium_guild_subscription": { "id": "6", "guild_id": "10" }
        }))
        .expect("a slot");
        assert_eq!(slot.id, "5");
        assert!(slot.in_use());
        let free: BoostSlot =
            serde_json::from_value(serde_json::json!({ "id": "7" })).expect("a free slot");
        assert!(!free.in_use());

        let screen: WelcomeScreen = serde_json::from_value(serde_json::json!({
            "description": "come in",
            "welcome_channels": [{
                "channel_id": "11",
                "description": "say hello",
                "emoji_id": "12",
                "emoji_name": null
            }]
        }))
        .expect("a welcome screen");
        assert_eq!(screen.description.as_deref(), Some("come in"));
        let offered = &screen.welcome_channels[0];
        assert_eq!(offered.channel_id, "11");
        assert_eq!(offered.description, "say hello");
        assert_eq!(offered.emoji_id.as_deref(), Some("12"));
        assert!(offered.emoji_name.is_none());

        let page: AuditPage = serde_json::from_value(serde_json::json!({
            "audit_log_entries": [{
                "id": "1",
                "action_type": 20,
                "user_id": "9",
                "target_id": "11",
                "reason": "why",
                "changes": []
            }],
            "users": [{ "id": "9", "username": "aarav" }]
        }))
        .expect("an audit page");
        assert_eq!(page.entries.len(), 1);
        let entry = &page.entries[0];
        assert_eq!(entry.id, 1);
        assert_eq!(entry.action_type, 20);
        assert_eq!(entry.user_id, Some(UserId(9)));
        assert_eq!(entry.target_id.as_deref(), Some("11"));
        assert_eq!(entry.reason.as_deref(), Some("why"));
        assert_eq!(entry.changes, serde_json::json!([]));
        assert_eq!(page.users.len(), 1, "the people are read beside the entries");
        assert_eq!(page.users[0].id, UserId(9));

        let hush: Hush =
            serde_json::from_value(serde_json::json!({ "mute": true, "deaf": false, "suppress": true }))
                .expect("a hush");
        assert!(hush.mute);
        assert!(!hush.deaf);
        assert!(hush.suppress);

        let folder: GuildFolder = serde_json::from_value(serde_json::json!({
            "id": 5, "name": "work", "color": 16711680, "guild_ids": ["10", "11"]
        }))
        .expect("a folder");
        assert_eq!(folder.id, Some(5));
        assert_eq!(folder.name.as_deref(), Some("work"));
        assert_eq!(folder.color, Some(16711680));
        assert_eq!(folder.guild_ids, vec!["10".to_owned(), "11".to_owned()]);
    }

    /// the two of these a row is looked up by: a welcome channel's id and a boost slot's id
    #[test]
    fn a_key_spelled_another_way_is_a_default_and_not_an_error() {
        let offered: WelcomeChannel = serde_json::from_value(serde_json::json!({ "channelId": "11" }))
            .expect("a lenient parse");
        assert_eq!(offered.channel_id, "", "`channelId` is not `channel_id`");
        let slot: BoostSlot =
            serde_json::from_value(serde_json::json!({ "slot": "5" })).expect("a lenient parse");
        assert_eq!(slot.id, "", "`slot` is not `id`");
        assert!(!slot.in_use());
    }

    #[test]
    fn a_forum_offers_its_tags_and_a_post_carries_theirs() {
        let forum: Channel = serde_json::from_value(serde_json::json!({
            "id": "11",
            "type": 15,
            "name": "showcase",
            "available_tags": [
                { "id": "1", "name": "art", "emoji_name": "A" },
                { "id": "2", "name": "music" }
            ],
            "default_sort_order": 1
        }))
        .expect("a forum");

        let tags = forum.available_tags.clone();
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].name, "art");
        assert_eq!(tags[0].emoji.as_deref(), Some("A"));
        assert_eq!(tags[1].emoji, None);
        assert!(!forum.sorts_by_activity(), "this one is set to creation order");

        let post: Channel = serde_json::from_value(serde_json::json!({
            "id": "12",
            "type": 11,
            "parent_id": "11",
            "name": "a sketch",
            "applied_tags": ["2", "9"]
        }))
        .expect("a post");
        assert_eq!(post.applied_tags, vec!["2".to_owned(), "9".to_owned()]);
        assert_eq!(
            forum.tag_names(&post.applied_tags),
            vec!["music".to_owned()],
            "an id the forum does not offer is dropped rather than shown as a number"
        );
    }

    #[test]
    fn a_channel_with_no_tags_reads_as_activity_order() {
        let plain: Channel =
            serde_json::from_value(serde_json::json!({ "id": "1", "type": 0 })).expect("a channel");
        assert!(plain.available_tags.is_empty());
        assert!(plain.applied_tags.is_empty());
        assert!(plain.sorts_by_activity());
    }

    #[test]
    fn a_message_parses_with_unknown_fields_kept_in_raw() {
        let json = r#"{
            "id": "1180000000000000001",
            "channel_id": "1180000000000000002",
            "author": {"id": "1180000000000000003", "username": "aarav", "global_name": "aarav"},
            "content": "hello",
            "timestamp": "2026-12-20T17:00:00.000000+00:00",
            "brand_new_field": {"nested": true}
        }"#;
        let msg: Message = serde_json::from_str(json).expect("parses");
        assert_eq!(msg.content, "hello");
        assert_eq!(msg.author.display_name(), "aarav");
        assert_eq!(msg.author.initials(), "AA");
        assert!(msg.attachments.is_empty());
        assert!(!msg.is_edited());
    }

    #[test]
    fn a_custom_emoji_builds_reaction_text() {
        let json = r#"{"id":"1180000000000000009","name":"catjam","animated":true}"#;
        let emoji: Emoji = serde_json::from_str(json).unwrap();
        assert_eq!(emoji.reaction_text(), "catjam:1180000000000000009");
        assert_eq!(emoji.mention(), "<:catjam:1180000000000000009>");
    }

    #[test]
    fn role_colour_converts_or_is_absent() {
        let role = Role {
            id: RoleId(1),
            name: "mod".into(),
            color: 0xE3A44B,
            hoist: true,
            position: 1,
            permissions: "0".into(),
            managed: false,
            mentionable: false,
        };
        assert_eq!(role.rgb(), Some((0xE3, 0xA4, 0x4B)));
        let plain = Role { color: 0, ..role };
        assert_eq!(plain.rgb(), None);
    }

    #[test]
    fn one_thing_in_a_list_that_cannot_be_read_costs_only_that_thing() {
        // a server is worth more than one odd entry in it, which is the whole reason every
        // list goes through `each` rather than failing the parse
        let list: Each<Role> = serde_json::from_value(serde_json::json!([
            { "id": "1", "name": "mod" },
            { "id": "not an id", "name": "broken" },
            { "id": "3", "name": "helper" }
        ]))
        .expect("the list reads");
        assert_eq!(list.0.len(), 2, "the one that could not be read is the one that goes");
        assert_eq!(list.0[0].name, "mod");
        assert_eq!(list.0[1].name, "helper");
    }
}
#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn a_search_answer_flattens_into_hits() {
        let raw = serde_json::json!({
            "total_results": 2,
            "messages": [
                [{ "id": "1", "channel_id": "2", "author": { "id": "3", "username": "a" },
                   "content": "x", "timestamp": "2026-12-22T17:00:00+00:00" }],
                [{ "id": "4", "channel_id": "2", "author": { "id": "3", "username": "a" },
                   "content": "y", "timestamp": "2026-12-22T17:01:00+00:00" }]
            ]
        });
        let results: SearchResults = serde_json::from_value(raw).expect("a search answer");
        assert_eq!(results.total_results, 2);
        assert_eq!(results.hits().len(), 2, "grouping is flattened, not lost");
    }

    #[test]
    fn a_profile_carries_the_bio_the_colour_and_the_servers_you_share() {
        let raw = serde_json::json!({
            "user": { "id": "9", "username": "agneya" },
            "bio": "the homelab one",
            "accent_color": 16711680,
            "banner": "abc",
            "mutual_guilds": [ { "id": "1", "nick": "ag" }, { "id": "2" } ]
        });
        let profile: Profile = serde_json::from_value(raw).expect("a profile");
        assert_eq!(profile.user.username, "agneya");
        assert_eq!(profile.bio.as_deref(), Some("the homelab one"));
        assert_eq!(profile.accent_color, Some(16711680));
        assert_eq!(profile.shared_server_count(), 2);
        assert_eq!(profile.mutual_guilds[0].nick.as_deref(), Some("ag"));
    }

    #[test]
    fn a_profile_with_nothing_but_a_user_still_reads() {
        let raw = serde_json::json!({ "user": { "id": "9", "username": "agneya" } });
        let profile: Profile = serde_json::from_value(raw).expect("a bare profile");
        assert!(profile.bio.is_none());
        assert_eq!(profile.shared_server_count(), 0);
    }

    /// what a list reads through, for the tests below
    #[derive(Debug, Deserialize)]
    struct List {
        #[serde(default, deserialize_with = "each")]
        items: Vec<u64>,
    }

    // what `each` does with one unreadable thing is already held down in the module above, with a
    // list of roles. what nothing held down is the two ways a list can be absent or wrong, which
    // `each` promises as well: nothing there is an empty list, and something that is not a list is
    // an error rather than a panic. it is `pub(crate)`, so this module is the only place either
    // can be asserted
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
}
