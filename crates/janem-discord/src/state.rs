//! The cache: every piece of discord state janem keeps, folded from gateway events.
//!
//! There is one writer (the client task) and many readers (the interface, through
//! [`CacheView`]). Writes take the write lock for the duration of one event and
//! never hold it across an await, so a slow draw can never stall the socket.
//!
//! Everything here is a cache, not a source of truth: a missing field means no
//! event has brought it yet, and the interface draws a loading state instead of
//! inventing a value.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, RwLock};

use serde::Deserialize;
use serde_json::Value;

use crate::error::Error;
use crate::ids::{ChannelId, GuildId, MessageId, UserId};
use crate::model::{PermissionOverwrite, Channel, Guild, Member, Message, ReadState, Relationship, User};

/// one answer a server's onboarding offers: what it says, and what taking it gives
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptOption {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    /// the emoji it is drawn with, when it has one
    pub emoji: Option<String>,
    /// the roles it hands out, as ids
    pub roles: Vec<u64>,
    pub channels: Vec<ChannelId>,
}

impl PromptOption {
    fn from_json(raw: &Value) -> Option<Self> {
        let id = raw.get("id")?.as_str()?.to_owned();
        Some(Self {
            id,
            title: raw.get("title").and_then(Value::as_str).unwrap_or_default().to_owned(),
            description: raw.get("description").and_then(Value::as_str).map(str::to_owned),
            emoji: raw.get("emoji").and_then(|emoji| emoji.get("name")).and_then(Value::as_str).map(str::to_owned),
            roles: ids(raw.get("role_ids")),
            channels: ids(raw.get("channel_ids")).into_iter().map(ChannelId).collect(),
        })
    }
}

/// one question a server asks when somebody joins
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    pub id: String,
    pub title: String,
    /// a dropdown rather than a set of buttons
    pub dropdown: bool,
    pub required: bool,
    pub options: Vec<PromptOption>,
}

impl Prompt {
    /// one question, as `GET /guilds/{id}/onboarding` writes it. a question with nothing to pick
    /// is nothing to answer, so it is dropped rather than drawn empty
    fn from_json(raw: &Value) -> Option<Self> {
        let id = raw.get("id")?.as_str()?.to_owned();
        let options: Vec<PromptOption> = raw
            .get("options")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(PromptOption::from_json).collect())
            .unwrap_or_default();
        if options.is_empty() {
            return None;
        }
        Some(Self {
            id,
            title: raw.get("title").and_then(Value::as_str).unwrap_or_default().to_owned(),
            dropdown: raw.get("type").and_then(Value::as_u64) == Some(1),
            required: raw.get("required").and_then(Value::as_bool).unwrap_or(false),
            options,
        })
    }
}

/// the ids in a list. discord writes a snowflake as a string in the places this reads and as a
/// number in others, and an id that is neither is not an id
fn ids(raw: Option<&Value>) -> Vec<u64> {
    raw.and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|id| id.as_u64().or_else(|| id.as_str().and_then(|text| text.parse().ok())))
                .collect()
        })
        .unwrap_or_default()
}

/// how many messages one channel keeps in memory before the oldest are dropped
pub const MESSAGES_PER_CHANNEL: usize = 200;

/// the member flag discord sets once somebody has answered a server's questions. it is `1 << 1`
/// in the guild resource's member flags table (read 2026-12-28), and it sat at `1 << 14` here for a
/// day, which is a flag about something else entirely
const COMPLETED_ONBOARDING: u64 = 1 << 1;

/// how many are kept of a channel nobody has opened lately: a couple of screens to show at
/// once while discord is asked for its page again, and plenty for the inbox to look through
const QUIET: usize = 100;
/// how many channels count as opened lately
const LATELY: usize = 40;
/// the channel being read may hold this many times the cap, which is what reading back
/// through its history or jumping to an old message needs
const READING: usize = 5;

/// the bits of discord's permissions that janem asks about
pub mod permission {
    /// everything
    pub const ADMINISTRATOR: u64 = 1 << 3;
    /// see a channel
    pub const VIEW: u64 = 1 << 10;
    /// put a reaction on a message that does not have it yet
    pub const REACT: u64 = 1 << 6;
    /// write in a channel
    pub const SEND: u64 = 1 << 11;
    /// have a message read aloud
    pub const SEND_ALOUD: u64 = 1 << 12;
    /// delete what others wrote
    pub const MANAGE_MESSAGES: u64 = 1 << 13;
    /// put a file on a message
    pub const ATTACH: u64 = 1 << 15;
    /// read what was said before
    pub const HISTORY: u64 = 1 << 16;
    /// call everyone, and any role at all
    pub const MENTION_EVERYONE: u64 = 1 << 17;
    /// use the emoji of another server
    pub const FAR_EMOJI: u64 = 1 << 18;
    /// go into a voice channel
    pub const CONNECT: u64 = 1 << 20;
    /// be heard in one
    pub const SPEAK: u64 = 1 << 21;
    /// server mute in a call
    pub const MUTE: u64 = 1 << 22;
    /// server deafen in a call
    pub const DEAFEN: u64 = 1 << 23;
    /// move or disconnect somebody in a call
    pub const MOVE: u64 = 1 << 24;
    /// run the commands of an app
    pub const USE_COMMANDS: u64 = 1 << 31;
    /// start a thread
    pub const START_THREADS: u64 = 1 << 35;
    /// lock, delete and pin threads
    pub const MANAGE_THREADS: u64 = 1 << 34;
    /// write in a thread
    pub const SEND_IN_THREADS: u64 = 1 << 38;
    /// pin a message
    pub const PIN: u64 = 1 << 51;
    /// not be held by a slow mode
    pub const BYPASS_SLOW_MODE: u64 = 1 << 52;
}

/// a guild as the interface needs it: a rail entry with its counts
#[derive(Debug, Clone)]
pub struct GuildSummary {
    /// guild id
    pub id: GuildId,
    /// name
    pub name: String,
    /// icon hash, when it has one
    pub icon: Option<String>,
    /// channels with something unread
    pub unread_channels: u32,
    /// mentions across the guild
    pub mentions: u32,
}

/// how a server, a channel or a thread stands for this account
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    pub muted: bool,
    /// when the quiet ends, in milliseconds since the epoch, when it is on and of a set length.
    /// none while it is on for good, and none when it is off
    pub muted_until: Option<i64>,
    /// how much it asked to be told of there: 0 everything, 1 only mentions, 2 nothing
    pub level: Option<u8>,
    /// what follows is about a thread
    pub followed: bool,
    pub locked: bool,
    pub closed: bool,
    pub pinned: bool,
    /// this account started it
    pub mine: bool,
    /// how many minutes of quiet it closes by itself after
    pub quiet: Option<u64>,
    /// how many seconds there have to be between two messages of one person
    pub pace: u32,
}

/// how long a typing line is worth showing
///
/// discord sends one event when somebody starts typing and nothing at all when they
/// stop or send, so the clock is the only honest way to know the line is over. ten
/// seconds is the window every client settled on
pub const TYPING_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

/// one member currently typing
#[derive(Debug, Clone)]
pub struct TypingEntry {
    /// who
    pub user: UserId,
    /// their name at the time, so the interface does not have to look it up
    pub name: String,
    /// when they were last seen typing, so the line can go when they stop
    pub since: std::time::Instant,
}

/// where somebody is sitting in voice
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceWhere {
    /// the channel they are in
    pub channel: ChannelId,
    /// muted on their end
    pub self_mute: bool,
    /// deafened on their end
    pub self_deaf: bool,
    /// sharing their screen
    pub self_stream: bool,
    /// with their camera on
    pub self_video: bool,
    /// and what the server does to them
    pub hush: crate::model::Hush,
    /// what they were called when they came in, which is all there is for somebody who is
    /// not in the list of people. empty when it was not said
    pub name: String,
}

/// one person sitting in a voice channel, as the server last said
///
/// a stream or a camera is only known from here: discord says so on the voice state, so
/// a card about who is sharing what has nowhere else to read it from
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInRoom {
    /// who it is
    pub user: UserId,
    /// what to call them, empty when nobody said
    pub name: String,
    /// muted on their end
    pub muted: bool,
    /// deafened on their end
    pub deaf: bool,
    /// sharing their screen
    pub stream: bool,
    /// with their camera on
    pub video: bool,
}

/// everything the backend remembers about discord
#[derive(Debug, Default)]
pub struct Cache {
    me: Option<User>,
    /// the gateway's name for this connection, which running a command has to quote
    session: String,
    guilds: Vec<Guild>,
    channels: HashMap<ChannelId, Channel>,
    /// the channels this account may not look into, which discord names all the same
    hidden: HashSet<ChannelId>,
    /// the servers, categories and channels this account does not want to hear from, by id,
    /// each with when that ends, or nothing for until it is undone
    muted: HashMap<u64, Option<chrono::DateTime<chrono::Utc>>>,
    /// when this account joined each server, as the first id there could be from then
    joined: HashMap<GuildId, u64>,
    /// the questions a server asks when somebody joins, once it has been asked what they are
    onboarding: HashMap<GuildId, Vec<Prompt>>,
    messages: HashMap<ChannelId, VecDeque<Message>>,
    users: HashMap<UserId, User>,
    members: HashMap<GuildId, HashMap<UserId, Member>>,
    /// how far down the list beside a server's channels discord has been asked and answered
    listed: HashMap<GuildId, usize>,
    /// who was asked about by id already, so that somebody who left is not asked about for ever
    wondered: HashSet<(GuildId, UserId)>,
    presences: HashMap<(GuildId, UserId), &'static str>,
    /// the last thing said about whether somebody is around, wherever it was said
    around: HashMap<UserId, &'static str>,
    /// what somebody says they are doing, and what they are seen doing, a line for each
    doing: HashMap<UserId, Box<str>>,
    voice: HashMap<(GuildId, UserId), VoiceWhere>,
    /// the calls going on between people, and whether each is ringing this account
    calls: HashMap<ChannelId, bool>,
    relationships: Vec<Relationship>,
    read_state: HashMap<ChannelId, ReadState>,
    typing: HashMap<ChannelId, Vec<TypingEntry>>,
    /// where the messages held of a channel stop being one conversation: something was said
    /// right after each of these that has not been read from discord
    gaps: HashMap<ChannelId, HashSet<MessageId>>,
    /// the channels whose end was asked for since the session began, so that what is held at
    /// the end of one is the end of it
    ended: HashSet<ChannelId>,
    /// how much this account wants to be told of in a server, a category, a channel or a thread:
    /// 0 is everything, 1 only mentions and 2 nothing. what is not here goes by what it is in
    levels: HashMap<u64, u8>,
    /// the servers where @everyone is asked not to count, and where a role is not
    hushed_everyone: HashSet<GuildId>,
    hushed_roles: HashSet<GuildId>,
    /// the threads this account is in, which are the only ones that count as unread
    followed: HashSet<ChannelId>,
    /// what kind of nitro this account has, as discord numbers them
    premium: u64,
    /// goes up whenever the emoji of some server may have changed
    emoji_turn: u64,
    /// whether its email and its phone are verified, when discord said
    verified: (Option<bool>, Option<bool>),
    /// how big a file each server takes from anybody
    takes: HashMap<GuildId, u64>,
    max_messages: usize,
    /// the channels whose oldest held message is not the first in the channel: something went
    /// off the front to make room, so there is more above what is held
    above: HashSet<ChannelId>,
    /// the channels that were opened last, the one being read at the end
    opened: VecDeque<ChannelId>,
    /// goes up for a server whenever its people, their roles or their statuses change
    crowds: HashMap<GuildId, u64>,
}

/// the statuses there are, so that a big server's are not a string each
fn status_word(status: &str) -> &'static str {
    match status {
        "online" => "online",
        "idle" => "idle",
        "dnd" => "dnd",
        _ => "offline",
    }
}

/// which page of a channel's history it is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    /// the end of it, and the last message that was held when it was asked for
    Newest(Option<MessageId>),
    /// what comes right before a message
    Before(MessageId),
    /// what comes right after one
    After(MessageId),
    /// what is on both sides of one
    Around,
}

impl Cache {
    /// an empty cache with the default message cap
    pub fn new() -> Self {
        Self { max_messages: MESSAGES_PER_CHANNEL, ..Self::default() }
    }

    /// an empty cache that keeps this many messages of a channel
    pub fn keeping(messages: usize) -> Self {
        Self { max_messages: messages.max(1), ..Self::default() }
    }

    /// a number that is another one once anything about a server's people has changed, so a
    /// list of thousands of them is only made again when there is a reason to
    pub fn crowd(&self, guild: GuildId) -> u64 {
        self.crowds.get(&guild).copied().unwrap_or(0)
    }

    fn stir(&mut self, guild: GuildId) {
        *self.crowds.entry(guild).or_default() += 1;
    }

    /// how many messages a channel may hold right now
    fn room(&self, channel: ChannelId) -> usize {
        if self.opened.back() == Some(&channel) {
            self.max_messages * READING
        } else if self.opened.contains(&channel) {
            self.max_messages
        } else {
            QUIET.min(self.max_messages)
        }
    }

    /// a channel is being read from now on: it gets the most room, and the ones that were
    /// read before it give theirs back
    pub fn open(&mut self, channel: ChannelId) {
        self.opened.retain(|known| *known != channel);
        self.opened.push_back(channel);
        while self.opened.len() > LATELY {
            if let Some(gone) = self.opened.pop_front() {
                self.trim(gone);
            }
        }
        if let Some(before) = self.opened.iter().rev().nth(1).copied() {
            self.trim(before);
        }
    }

    fn trim(&mut self, channel: ChannelId) {
        let room = self.room(channel);
        let mut cut = false;
        if let Some(list) = self.messages.get_mut(&channel)
            && list.len() > room
        {
            list.drain(..list.len() - room);
            list.shrink_to_fit();
            cut = true;
        }
        if cut {
            // what is left is not the first of the channel, and nothing else would say so
            self.above.insert(channel);
        }
    }

    /// how much discord takes in one message there
    pub fn limits(&self, channel: ChannelId) -> crate::Limits {
        let mine = crate::Limits::of_account(self.premium);
        let guild = self.channel(channel).and_then(|channel| channel.guild_id);
        let theirs = guild.and_then(|guild| self.takes.get(&guild)).copied().unwrap_or(0);
        crate::Limits { file: mine.file.max(theirs), ..mine }
    }

    /// the account we are signed in as
    pub fn me(&self) -> Option<&User> {
        self.me.as_ref()
    }

    /// guilds in the order discord sent them
    pub fn guilds(&self) -> &[Guild] {
        &self.guilds
    }

    /// one guild
    pub fn guild(&self, id: GuildId) -> Option<&Guild> {
        self.guilds.iter().find(|g| g.id == id)
    }


    /// the questions a server asks when somebody joins, once it has been asked what they are
    pub fn onboarding(&self, guild: GuildId) -> Option<&[Prompt]> {
        self.onboarding.get(&guild).map(Vec::as_slice).filter(|prompts| !prompts.is_empty())
    }

    /// whether this account still owes a server its answers. it is only owed once the questions
    /// are known: a server nobody has asked about looks finished, rather than holding somebody at
    /// a screen with nothing on it
    pub fn owes_onboarding(&self, guild: GuildId) -> bool {
        // only a question the server insists on holds anybody: a server whose questions are all
        // ones you may skip lets you write, and discord's own client does the same
        self.onboarding(guild).is_some_and(|prompts| prompts.iter().any(|prompt| prompt.required))
            && self.own(guild).is_some_and(|own| own.flags & COMPLETED_ONBOARDING == 0)
    }

    /// keep the questions a server asks, from what `GET /guilds/{id}/onboarding` answered
    pub fn keep_onboarding(&mut self, guild: GuildId, payload: &Value) {
        let Some(prompts) = payload.get("prompts").and_then(Value::as_array) else { return };
        let read: Vec<Prompt> = prompts.iter().filter_map(Prompt::from_json).collect();
        self.onboarding.insert(guild, read);
    }

    /// whether this channel is one the account may not view
    ///
    /// `channels` leaves these out, because a list of places to read is not the place to name
    /// the ones that cannot be read. this is how the ones that were left out can be said to be
    /// there and shut, which is a different thing from not being there
    pub fn closed(&self, id: ChannelId) -> bool {
        self.hidden.contains(&id)
    }

    /// the channels of a guild this account may not view, by position: exactly the ones
    /// `channels` leaves out
    pub fn closed_channels(&self, guild: GuildId) -> Vec<&Channel> {
        let mut list: Vec<&Channel> = self
            .channels
            .values()
            .filter(|c| c.guild_id == Some(guild) && !c.is_category() && self.hidden.contains(&c.id))
            .collect();
        list.sort_by_key(|c| (c.position.unwrap_or(0), c.id.0));
        list
    }

    /// a guild's channels, by position
    pub fn channels(&self, guild: GuildId) -> Vec<&Channel> {
        let mut list: Vec<&Channel> = self
            .channels
            .values()
            .filter(|c| c.guild_id == Some(guild) && !c.is_category() && !self.hidden.contains(&c.id))
            .collect();
        // the order discord draws: what is in no category first, then each category with the
        // channels to read above the ones to talk in. a position only counts among its own
        let heading = |c: &Channel| {
            c.parent_id.and_then(|id| self.channels.get(&id)).filter(|parent| parent.is_category())
        };
        let place = |c: &Channel| (c.position.unwrap_or(0), c.id.0);
        // a heading with nothing under it that can be seen says nothing
        let headings: HashSet<ChannelId> = list.iter().filter_map(|c| heading(c)).map(|c| c.id).collect();
        list.extend(headings.iter().filter_map(|id| self.channels.get(id)));
        list.sort_by_key(|c| {
            let over = if c.is_category() { Some(*c) } else { heading(c) };
            (over.map(place), !c.is_category(), c.is_spoken(), place(c))
        });
        list
    }

    /// one channel
    pub fn channel(&self, id: ChannelId) -> Option<&Channel> {
        self.channels.get(&id)
    }

    /// the newest messages in a channel, oldest first
    pub fn messages(&self, channel: ChannelId, limit: usize) -> Vec<Message> {
        match self.messages.get(&channel) {
            Some(list) => list.iter().rev().take(limit).rev().cloned().collect(),
            None => Vec::new(),
        }
    }

    /// the newest messages in a channel, newest first, to look through without copying
    pub fn newest(&self, channel: ChannelId) -> impl Iterator<Item = &Message> {
        self.messages.get(&channel).into_iter().flat_map(|list| list.iter().rev())
    }

    /// every message held of a channel, oldest first
    pub fn conversation(&self, channel: ChannelId) -> impl Iterator<Item = &Message> {
        self.messages.get(&channel).into_iter().flatten()
    }

    /// every channel that belongs to a server
    pub fn all_channels(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values().filter(|channel| channel.guild_id.is_some())
    }

    /// every conversation that is not in a server: with one person, or with a few
    pub fn conversations(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values().filter(|channel| channel.guild_id.is_none() && matches!(channel.kind, 1 | 3))
    }

    /// one message, if it is cached
    pub fn message(&self, channel: ChannelId, id: MessageId) -> Option<&Message> {
        self.messages.get(&channel)?.iter().rev().find(|m| m.id == id)
    }

    /// somebody by what they sign in with, what they are called in a server, or the name they
    /// go by everywhere, and this account by `me`
    pub fn person_called(&self, guild: Option<GuildId>, name: &str) -> Option<UserId> {
        let name = name.trim_start_matches('@').to_lowercase();
        let same = |other: Option<&str>| other.is_some_and(|other| other.to_lowercase() == name);
        let here = || {
            let members = self.members.get(&guild?)?.iter();
            let called = |id: &UserId, member: &Member| same(member.nick.as_deref()) || self.users.get(id).is_some_and(|user| same(Some(user.display_name())));
            members.filter(|(id, member)| called(id, member)).map(|(id, _)| *id).min()
        };
        let anywhere = || self.users.values().filter(|user| same(Some(user.display_name()))).map(|user| user.id).min();
        let me = || self.me.as_ref().map(|me| me.id).filter(|_| name == "me");
        self.user_named(&name).or_else(me).or_else(here).or_else(anywhere)
    }

    /// a channel of a server by its name. a text channel comes before a voice one called the same
    pub fn channel_called(&self, guild: GuildId, name: &str) -> Option<ChannelId> {
        let name = name.trim_start_matches('#').to_lowercase();
        let same = |place: &&Channel| place.kind != 4 && place.name.as_deref().is_some_and(|other| other.to_lowercase() == name);
        let found = self.all_channels().filter(|place| place.guild_id == Some(guild)).filter(same);
        found.min_by_key(|place| (place.kind != 0, place.id)).map(|place| place.id)
    }

    /// somebody by the name they sign in with
    pub fn user_named(&self, name: &str) -> Option<UserId> {
        self.users.values().find(|user| user.username.eq_ignore_ascii_case(name)).map(|user| user.id)
    }

    /// the gateway session, empty before it is up
    pub fn session(&self) -> &str {
        &self.session
    }

    /// a user
    pub fn user(&self, id: UserId) -> Option<&User> {
        self.users.get(&id)
    }

    /// a guild member
    pub fn member(&self, guild: GuildId, user: UserId) -> Option<&Member> {
        self.members.get(&guild)?.get(&user)
    }

    /// a guild's members, sorted by display name
    pub fn members(&self, guild: GuildId) -> Vec<&Member> {
        let mut list: Vec<&Member> = self
            .members
            .get(&guild)
            .map(|m| m.values().collect())
            .unwrap_or_default();
        // the name is worked out once for each, not once for each comparison
        list.sort_by_cached_key(|member| {
            let name = member.nick.as_deref().or(member.user.as_ref().map(User::display_name));
            name.unwrap_or_default().to_lowercase()
        });
        list
    }

    /// whether a voice channel has as many people in it as it holds, this account aside
    pub fn is_full(&self, channel: ChannelId) -> bool {
        let limit = self.channels.get(&channel).map_or(0, |known| known.user_limit as usize);
        let there = || self.voice.iter().filter(|((_, user), at)| at.channel == channel && !self.is_me(Some(user.0)));
        limit > 0 && there().count() >= limit
    }

    /// who is sitting in voice in one guild, channel by channel, in channel order
    ///
    /// the interface draws these under every voice channel, not only the one it is in,
    /// because a server of four voice channels otherwise says nothing about three of them
    pub fn voice_rooms(&self, guild: GuildId) -> Vec<(ChannelId, Vec<VoiceInRoom>)> {
        let mut rooms: std::collections::BTreeMap<ChannelId, Vec<VoiceInRoom>> =
            std::collections::BTreeMap::new();
        for ((at, user), where_) in &self.voice {
            if *at != guild {
                continue;
            }
            rooms.entry(where_.channel).or_default().push(VoiceInRoom {
                user: *user,
                name: self.voice_name(guild, *user, where_),
                muted: where_.self_mute || where_.hush.silent(),
                deaf: where_.self_deaf || where_.hush.deaf,
                stream: where_.self_stream,
                video: where_.self_video,
            });
        }
        rooms.into_iter().collect()
    }

    /// what somebody in voice is called there
    fn voice_name(&self, guild: GuildId, user: UserId, at: &VoiceWhere) -> String {
        let told = || Some(at.name.clone()).filter(|name| !name.is_empty());
        let known = || self.users.get(&user).map(|user| user.display_name().to_owned());
        self.member_name(guild, user).or_else(told).or_else(known).unwrap_or_default()
    }

    /// everybody in one call, by name, so that nobody moves when somebody else mutes
    pub fn in_call(&self, channel: ChannelId) -> Vec<crate::voice::VoiceMember> {
        let there = self.voice.iter().filter(|(_, at)| at.channel == channel);
        let mut there: Vec<_> = there
            .map(|((guild, user), at)| crate::voice::VoiceMember {
                user_id: user.to_string(),
                name: self.voice_name(*guild, *user, at),
                channel_id: channel.to_string(),
                self_mute: at.self_mute,
                self_deaf: at.self_deaf,
                self_stream: at.self_stream,
                self_video: at.self_video,
                hush: at.hush,
            })
            .collect();
        there.sort_by_cached_key(|member| (member.name.to_lowercase(), member.user_id.clone()));
        there
    }

    /// what to call somebody in a guild: their nickname, their display name, or nothing
    pub fn member_name(&self, guild: GuildId, user: UserId) -> Option<String> {
        let member = self.members.get(&guild)?.get(&user)?;
        member
            .nick
            .clone()
            .or_else(|| member.user.as_ref().map(|user| user.display_name().to_owned()))
    }

    /// a member's presence string: online, idle, dnd, offline
    pub fn presence(&self, guild: GuildId, user: UserId) -> &'static str {
        self.presences.get(&(guild, user)).copied().unwrap_or("offline")
    }

    /// whether somebody is around, server or no server. nothing when discord never said
    pub fn around(&self, user: UserId) -> Option<&'static str> {
        self.around.get(&user).copied()
    }

    /// what somebody is doing, a line for each thing, the one in their own words first
    pub fn doing(&self, user: UserId) -> Option<&str> {
        self.doing.get(&user).map(AsRef::as_ref)
    }

    /// take what a presence says somebody is doing, and say whether that is news
    fn does(&mut self, user: UserId, status: &str, activities: Option<&[Value]>) -> bool {
        // somebody who is out is doing nothing, and one that says nothing about it changes nothing
        let Some(activities) = (if status == "offline" { Some(&[][..]) } else { activities }) else { return false };
        let mut lines: Vec<(bool, String)> = activities.iter().filter_map(activity_line).collect();
        lines.sort_by_key(|(own, _)| !own);
        if lines.is_empty() {
            return self.doing.remove(&user).is_some();
        }
        let lines: Vec<String> = lines.into_iter().map(|(_, line)| line).collect();
        let now = lines.join("\n").into_boxed_str();
        let news = self.doing.get(&user) != Some(&now);
        self.doing.insert(user, now);
        news
    }

    /// how far a channel has been read
    pub fn read_state(&self, channel: ChannelId) -> Option<&ReadState> {
        self.read_state.get(&channel)
    }

    /// who is typing in a channel right now
    ///
    /// a typing event is a moment rather than a state: nothing arrives when the person
    /// stops, so anything older than the window is left out instead of leaving the line
    /// on screen until the next event, which may never come
    pub fn typing(&self, channel: ChannelId) -> Vec<TypingEntry> {
        self.typing
            .get(&channel)
            .map(|list| {
                list.iter()
                    .filter(|entry| entry.since.elapsed() < TYPING_WINDOW && !self.is_unheard(entry.user))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// whether a server, a category or a channel is muted at this moment. discord does not
    /// say when a mute of a set length runs out, so the end it was given is looked at here
    pub fn is_muted(&self, id: u64) -> bool {
        self.muted.get(&id).is_some_and(|until| until.is_none_or(|until| until > chrono::Utc::now()))
    }

    /// the emoji of a server that this account can use. one that moves is for nitro, and so is
    /// every one of them anywhere else
    pub fn usable_emojis(&self, guild: GuildId) -> impl Iterator<Item = &crate::model::Emoji> {
        let nitro = self.has_nitro();
        let own = self.own(guild).map(|own| own.roles.as_slice()).unwrap_or_default();
        let list = self.guild(guild).map(|guild| guild.emojis.as_slice()).unwrap_or_default();
        list.iter().filter(move |emoji| {
            let open = emoji.roles.is_empty() || emoji.roles.iter().any(|role| own.contains(role));
            open && emoji.available != Some(false) && (nitro || emoji.animated != Some(true))
        })
    }

    pub fn has_nitro(&self) -> bool {
        self.premium > 0
    }

    /// a number that is another one whenever the emoji of some server may have changed
    pub fn emoji_turn(&self) -> u64 {
        self.emoji_turn
    }

    /// how one of the servers, channels or threads held here stands
    pub fn standing(&self, id: u64) -> Option<Standing> {
        let row = self.channels.get(&ChannelId(id));
        if row.is_none() && !self.guilds.iter().any(|guild| guild.id.0 == id) {
            return None;
        }
        // a mute with no end time lasts until it is undone, so the inner None means quiet
        // rather than the absence of it: flattening the two together made every mute made
        // without an end look like no mute at all
        let quiet = self.muted.get(&id).copied().and_then(|until| match until {
            None => Some(None),
            Some(at) if at > chrono::Utc::now() => Some(Some(at)),
            Some(_) => None,
        });
        Some(Standing {
            muted: quiet.is_some(),
            muted_until: quiet.flatten().map(|until| until.timestamp_millis()),
            level: self.levels.get(&id).copied(),
            followed: self.followed.contains(&ChannelId(id)),
            locked: row.is_some_and(Channel::is_locked),
            closed: row.is_some_and(is_over),
            pinned: row.is_some_and(|row| row.flags & (1 << 1) != 0),
            mine: row.is_some_and(|row| self.is_me(row.owner_id.map(|id| id.0))),
            quiet: row
                .and_then(|row| row.thread_metadata.as_ref()?.get("auto_archive_duration"))
                .and_then(Value::as_u64),
            pace: row.and_then(|row| row.rate_limit_per_user).unwrap_or(0),
        })
    }

    /// does this channel have anything newer than its read marker
    pub fn is_unread(&self, channel: ChannelId) -> bool {
        self.counts(channel) && self.is_behind(channel)
    }

    /// whether what is said in a channel is this account's business. every thread anybody
    /// starts is heard of, and only the ones it is in are something it has to read
    fn counts(&self, channel: ChannelId) -> bool {
        let thread = self.channels.get(&channel).filter(|row| matches!(row.kind, 10..=12));
        // one that ended is in no list, and nobody could find what it was that is unread
        thread.is_none_or(|thread| self.followed.contains(&channel) && !is_over(thread))
    }

    /// something newer than the read marker, somewhere that is not muted
    fn is_behind(&self, channel: ChannelId) -> bool {
        let Some(row) = self.channels.get(&channel) else { return false };
        if self.covering(row).any(|id| self.is_muted(id)) {
            return false;
        }
        row.last_message_id.is_some_and(|last| last.0 > self.read_to(row))
    }

    /// a channel and what it is in, from the inside out: a thread is in a channel that is in a
    /// category, and a setting on any of them covers it
    fn covering(&self, row: &Channel) -> impl Iterator<Item = u64> + use<> {
        let above = row.parent_id.and_then(|id| self.channels.get(&id));
        [
            Some(row.id.0),
            row.parent_id.map(|id| id.0),
            above.and_then(|above| above.parent_id).map(|id| id.0),
            row.guild_id.map(|id| id.0),
        ]
        .into_iter()
        .flatten()
    }

    /// whether this account asked to be told of a message as it is said. one that calls it by
    /// name waits in the inbox either way
    pub fn tells(&self, message: &Message) -> bool {
        const SILENT: u64 = 1 << 12;
        let Some(row) = self.channels.get(&message.channel_id) else { return false };
        let theirs = !self.is_me(Some(message.author.id.0)) && !self.is_unheard(message.author.id);
        if !theirs || message.flags & SILENT != 0 || self.hidden.contains(&row.id) || !self.is_unread(row.id) {
            return false;
        }
        match self.covering(row).find_map(|id| self.levels.get(&id).copied()).unwrap_or_else(|| self.usual_level(row)) {
            0 => true,
            1 => self.calls_me(message),
            _ => false,
        }
    }

    /// what is told where nothing was chosen. in a big server that is never everything
    fn usual_level(&self, row: &Channel) -> u8 {
        const BIG: u32 = 2_500;
        let Some(guild) = row.guild_id else { return 0 };
        let guild = self.guilds.iter().find(|known| known.id == guild);
        let small = guild.filter(|guild| guild.member_count.is_some_and(|many| many <= BIG));
        small.and_then(|guild| guild.default_message_notifications).unwrap_or(1)
    }

    /// everything in a server that marking it read has to say: each channel this account can
    /// see with something new or a mention in it, and its newest message
    pub fn to_read(&self, guild: GuildId) -> Vec<(ChannelId, MessageId)> {
        let mut out: Vec<(ChannelId, MessageId)> = self
            .channels
            .values()
            .filter(|channel| channel.guild_id == Some(guild) && !self.hidden.contains(&channel.id))
            .filter_map(|channel| {
                let newest = channel.last_message_id?;
                let named = self.read_state.get(&channel.id).is_some_and(|state| state.mention_count > 0);
                // a muted one is marked as well: it is behind even if it does not say so
                let behind = self.counts(channel.id) && newest.0 > self.read_to(channel);
                (named || behind).then_some((channel.id, newest))
            })
            .collect();
        out.sort_by_key(|(channel, _)| channel.0);
        out
    }

    /// the last message this account has read in a channel, as an id
    fn read_to(&self, channel: &Channel) -> u64 {
        let read = self.read_state.get(&channel.id).and_then(|r| r.last_message_id).map(|id| id.0);
        // a channel that was never opened is new from when the account joined, not from the
        // beginning of the server
        read.or_else(|| self.joined.get(&channel.guild_id?).copied()).unwrap_or(0)
    }

    /// how far a channel is to be marked read when everything still in it has been read. discord
    /// goes on naming the newest message after it was deleted, and nobody can read as far as that
    pub(crate) fn overtaken(&self, channel: ChannelId) -> Option<MessageId> {
        let row = self.channels.get(&channel).filter(|_| self.ended.contains(&channel))?;
        let read = self.read_to(row);
        let end = self.messages.get(&channel).and_then(|list| list.back()).map_or(0, |message| message.id.0);
        row.last_message_id.filter(|last| end <= read && last.0 > read)
    }

    /// what was said to this account in a channel and has not been read yet, newest first, out
    /// of the messages held
    pub fn waiting_for_me(&self, channel: ChannelId) -> impl Iterator<Item = &Message> {
        let read = self.channels.get(&channel).filter(|_| self.is_behind(channel)).map(|row| self.read_to(row));
        self.newest(channel)
            .take_while(move |message| read.is_some_and(|read| message.id.0 > read))
            .filter(|message| self.calls_me(message))
    }

    /// unread and mention counts for one guild
    pub fn guild_summary(&self, guild: GuildId) -> GuildSummary {
        let waiting = self.waiting(|id| id == guild);
        self.summary_of(guild, self.guild(guild), &waiting)
    }

    /// the same for every guild, in the order discord sent them, in one walk over the
    /// channels rather than one for each guild
    pub fn guild_summaries(&self) -> Vec<GuildSummary> {
        let waiting = self.waiting(|_| true);
        self.guilds.iter().map(|guild| self.summary_of(guild.id, Some(guild), &waiting)).collect()
    }

    fn waiting(&self, wanted: impl Fn(GuildId) -> bool) -> HashMap<GuildId, (u32, u32)> {
        let mut out: HashMap<GuildId, (u32, u32)> = HashMap::new();
        for channel in self.channels.values() {
            let Some(guild) = channel.guild_id.filter(|id| wanted(*id)) else { continue };
            if self.hidden.contains(&channel.id) {
                continue;
            }
            let count = out.entry(guild).or_default();
            count.0 += u32::from(self.is_unread(channel.id));
            count.1 += self.read_state.get(&channel.id).map_or(0, |state| state.mention_count);
        }
        out
    }

    fn summary_of(
        &self,
        id: GuildId,
        guild: Option<&Guild>,
        waiting: &HashMap<GuildId, (u32, u32)>,
    ) -> GuildSummary {
        let (unread_channels, mentions) = waiting.get(&id).copied().unwrap_or_default();
        GuildSummary {
            id,
            name: guild.map(|g| g.name.clone()).unwrap_or_default(),
            icon: guild.and_then(|g| g.icon.clone()),
            unread_channels,
            mentions,
        }
    }

    /// fold one dispatch event into the cache. unknown events are ignored on
    /// purpose: a new discord event must never break the client.
    /// the people who are actually friends, in the order discord listed them
    pub fn friends(&self) -> Vec<Relationship> {
        self.relationships.iter().filter(|row| row.is_friend()).cloned().collect()
    }

    /// requests waiting on you, which is what a badge counts: an outgoing request is
    /// waiting on somebody else and is not something to answer
    pub fn pending_requests(&self) -> Vec<Relationship> {
        self.relationships
            .iter()
            .filter(|row| row.kind == Relationship::INCOMING)
            .cloned()
            .collect()
    }

    /// whether you have blocked someone
    pub fn is_blocked(&self, id: UserId) -> bool {
        self.relationships.iter().any(|row| row.id == id && row.is_blocked())
    }

    /// whether what somebody says is folded away: they are blocked, or ignored
    pub fn is_unheard(&self, id: UserId) -> bool {
        self.relationships.iter().any(|row| row.id == id && row.is_unheard())
    }

    /// everyone on the friends list, blocked or waiting on a request
    pub fn relationships(&self) -> Vec<Relationship> {
        self.relationships.clone()
    }

    pub fn apply(&mut self, name: &str, body: &Value) -> Result<(), Error> {
        match name {
            "READY" => self.apply_ready(body)?,
            // the rest of what ready could not fit, sent as a second frame
            "READY_SUPPLEMENTAL" => self.apply_supplemental(body)?,
            // discord starting a new session for this account: what a command is run under
            "SESSIONS_REPLACE" => self.take_session(body),
            "GUILD_CREATE" => {
                self.drop_gone(body);
                self.take_followed(body);
                if let Some(id) = id_in(body, "id").map(GuildId) {
                    self.voice.retain(|(guild, _), _| *guild != id);
                }
                self.apply_guild(body)?
            }
            "GUILD_UPDATE" => self.apply_guild(body)?,
            "GUILD_DELETE" => {
                if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
                    let id = GuildId::parse(id)?;
                    // discord having trouble with a server is not the same as leaving it
                    if body.get("unavailable").and_then(Value::as_bool) == Some(true) {
                        return Ok(());
                    }
                    self.leave(id);
                }
            }
            // a thread is a channel with a parent, so the same body lands the same way
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
                self.apply_channel(body)?;
                let id = id_in(body, "id").map(ChannelId);
                // it comes with this account's place in it when there is one, and whoever
                // starts a thread is in it
                if let (Some(id), Some(member)) = (id, body.get("member").filter(|member| member.is_object())) {
                    self.follow(id, member);
                } else if let Some(id) = id
                    && name == "THREAD_CREATE"
                    && self.is_me(id_in(body, "owner_id"))
                {
                    self.followed.insert(id);
                }
            }
            // this account's own place in a thread, which is about nobody else
            "THREAD_MEMBER_UPDATE" => {
                if let Some(id) = id_in(body, "id").map(ChannelId) {
                    self.follow(id, body);
                }
            }
            "THREAD_MEMBERS_UPDATE" => self.apply_thread_members(body),
            "CHANNEL_DELETE" | "THREAD_DELETE" => {
                if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
                    let id = ChannelId::parse(id)?;
                    // its threads go with it, and nothing is said about them
                    let under = |row: &&Channel| row.parent_id == Some(id) && matches!(row.kind, 10..=12);
                    let threads: Vec<ChannelId> = self.channels.values().filter(under).map(|row| row.id).collect();
                    for id in threads.into_iter().chain([id]) {
                        self.lose(id);
                    }
                }
            }
            // somebody added to a group dm, or taken out of one. a group is named
            // after the people in it, so its own list is kept current instead of
            // waiting for the whole list to be asked for again
            "CHANNEL_RECIPIENT_ADD" | "CHANNEL_RECIPIENT_REMOVE" => {
                self.apply_recipient(body, name == "CHANNEL_RECIPIENT_ADD")
            }
            "MESSAGE_CREATE" => {
                self.count_arrival(body);
                self.done_typing(body);
                self.meet(body);
                self.keep_message(body)?
            }
            // too many were asked about at once, and nobody was told who they are
            "RATE_LIMITED" => {
                if let Some(guild) = body.get("meta").and_then(|meta| id_in(meta, "guild_id")) {
                    self.wondered.retain(|(at, _)| at.0 != guild);
                }
            }
            "MESSAGE_UPDATE" => self.apply_message_update(body)?,
            "MESSAGE_DELETE" => self.apply_message_delete(body)?,
            "MESSAGE_DELETE_BULK" => self.apply_delete_bulk(body),
            "MESSAGE_REACTION_ADD" => self.apply_reaction(body, Some(true)),
            "MESSAGE_REACTION_REMOVE" => self.apply_reaction(body, Some(false)),
            "MESSAGE_REACTION_REMOVE_ALL" | "MESSAGE_REACTION_REMOVE_EMOJI" => self.apply_reaction(body, None),
            "MESSAGE_POLL_VOTE_ADD" | "MESSAGE_POLL_VOTE_REMOVE" => {
                self.apply_vote(body, name == "MESSAGE_POLL_VOTE_ADD")
            }
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" | "GUILD_ROLE_DELETE" => {
                if name == "GUILD_ROLE_DELETE" { self.apply_role_delete(body) } else { self.apply_role(body) }
                // what a role may do decides which channels there are to look into, and its name
                // and colour are on everybody who has it
                if let Some(guild) = id_in(body, "guild_id").map(GuildId) {
                    self.look(guild, None);
                    self.stir(guild);
                }
            }
            "GUILD_EMOJIS_UPDATE" => self.apply_emojis(body),
            "CHANNEL_UNREAD_UPDATE" => self.apply_unreads(body),
            "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" => self.apply_relationship(body)?,
            "RELATIONSHIP_REMOVE" => self.apply_relationship_remove(body)?,
            // your own account changed somewhere else: a new name, a new picture. the
            // row the interface draws as you is the same row everybody else's name sits
            // in, so it is replaced in both places rather than only in one
            "USER_UPDATE" => self.apply_user_update(body)?,
            "TYPING_START" => self.apply_typing(body)?,
            "PRESENCE_UPDATE" => self.apply_presence(body)?,
            "VOICE_STATE_UPDATE" => self.apply_voice_state(body)?,
            "CALL_CREATE" | "CALL_UPDATE" => self.apply_call(body)?,
            // one whose machine went away is not over
            "CALL_DELETE" if body.get("unavailable").and_then(Value::as_bool) == Some(true) => {}
            "CALL_DELETE" => {
                if let Some(channel) = id_in(body, "channel_id").map(ChannelId) {
                    self.calls.remove(&channel);
                    self.voice.retain(|(guild, _), at| guild.0 != 0 || at.channel != channel);
                }
            }
            "GUILD_MEMBER_ADD" | "GUILD_MEMBER_UPDATE" => self.apply_member(body)?,
            "GUILD_MEMBER_REMOVE" => self.apply_member_remove(body)?,
            // the same members arrive this way whether the gateway chunked them or
            // the rest api paged them, so both go through one door
            "GUILD_MEMBERS_CHUNK" => self.apply_members(body)?,
            // what a server too big to send its list sends instead, in the same ops
            "GUILD_MEMBER_LIST_UPDATE" | "PASSIVE_UPDATE_V1" | "PASSIVE_UPDATE_V2" => {
                self.apply_member_list(body)?
            }
            "USER_GUILD_SETTINGS_UPDATE" => {
                self.forget_quiet(body);
                self.apply_quiet(body)
            }
            // the same settings under the name discord uses when it sends only the
            // notification half of them, so a mute made on a phone still lands here
            "NOTIFICATION_SETTINGS_UPDATE" => self.apply_quiet(body),
            "THREAD_LIST_SYNC" => self.apply_thread_list(body)?,
            "MESSAGE_ACK" => self.apply_ack(body)?,
            "CHANNEL_PINS_UPDATE" | "CHANNEL_PINS_ACK" => self.apply_pins(name, body),
            _ => {}
        }
        Ok(())
    }

    /// a channel that is not there any more, and what was held about it
    fn lose(&mut self, id: ChannelId) {
        self.channels.remove(&id);
        self.messages.remove(&id);
        self.gaps.remove(&id);
        self.above.remove(&id);
        self.ended.remove(&id);
        self.typing.remove(&id);
        self.read_state.remove(&id);
        self.followed.remove(&id);
        self.hidden.remove(&id);
        self.calls.remove(&id);
    }

    fn remember_user(&mut self, user: &User) {
        // the same person says a hundred things in a row, and is not copied for each
        match self.users.get_mut(&user.id) {
            Some(known)
                if known.username == user.username
                    && known.global_name == user.global_name
                    && known.avatar == user.avatar => {}
            Some(known) => *known = user.clone(),
            None => {
                self.users.insert(user.id, user.clone());
            }
        }
    }

    fn apply_ready(&mut self, body: &Value) -> Result<(), Error> {
        let user: User = User::deserialize(body.get("user").unwrap_or(&Value::Null))
            .map_err(|e| Error::Protocol(format!("ready.user: {e}")))?;
        self.remember_user(&user);
        self.me = Some(user);
        self.premium = body.pointer("/user/premium_type").and_then(Value::as_u64).unwrap_or(0);
        self.verified = (None, None);
        self.take_verified(body.get("user").unwrap_or(&Value::Null));
        self.session = body.get("session_id").and_then(Value::as_str).unwrap_or_default().to_owned();

        self.doing.clear();
        // what was asked of the session before may never have been answered
        self.wondered.clear();
        self.listed.clear();
        // this can be the second time: a session that could not be picked up where it was. what
        // happened in between was sent to nobody, so what is held may be out of date
        self.muted.clear();
        self.levels.clear();
        self.hushed_everyone.clear();
        self.hushed_roles.clear();
        self.relationships.clear();
        for raw in body.get("relationships").and_then(Value::as_array).into_iter().flatten() {
            if let Ok(known) = Relationship::deserialize(raw) {
                self.relationships.push(known);
            }
        }
        // a page that was read before has a hole after it now. the one on screen is asked for
        // again at once, and is joined up when it comes
        let reading = self.opened.back().copied();
        self.messages.retain(|channel, _| Some(*channel) == reading);
        self.gaps.retain(|channel, _| Some(*channel) == reading);
        self.above.retain(|channel| Some(*channel) == reading);
        self.ended.clear();
        if let Some(guilds) = body.get("guilds").and_then(|v| v.as_array()) {
            // a server that was left in the meantime is not in the list
            let still: HashSet<u64> = guilds.iter().filter_map(|raw| id_in(raw, "id")).collect();
            let left = self.guilds.iter().map(|guild| guild.id).filter(|id| !still.contains(&id.0));
            for guild in left.collect::<Vec<_>>() {
                self.leave(guild);
            }
            self.voice.clear();
            self.calls.clear();
            for raw in guilds {
                self.drop_gone(raw);
                self.take_followed(raw);
                // one that is down has only its id, and is sent again when it is back
                if raw.get("unavailable").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                // one server that cannot be read is not a reason to lose the others
                if let Err(err) = self.apply_guild(raw) {
                    crate::diary::note(|| format!("left out a server: {err}"));
                }
            }
        }
        crate::diary::note(|| {
            let me = self.me.as_ref().map(|me| me.id);
            let own = |g: &&Guild| me.is_some_and(|me| self.members.get(&g.id).is_some_and(|m| m.contains_key(&me)));
            let keys: Vec<&str> = body.as_object().into_iter().flatten().map(|(key, _)| key.as_str()).collect();
            format!(
                "signed in: {} servers, own roles known in {}, {} closed channels, sent {}",
                self.guilds.len(),
                self.guilds.iter().filter(own).count(),
                self.hidden.len(),
                keys.join(" ")
            )
        });
        // a conversation that was closed in the meantime, or a group that was left, is not listed
        if let Some(open) = body.get("private_channels").and_then(Value::as_array) {
            let open: HashSet<u64> = open.iter().filter_map(|raw| id_in(raw, "id")).collect();
            let gone = |row: &&Channel| row.guild_id.is_none() && matches!(row.kind, 1 | 3) && !open.contains(&row.id.0);
            for id in self.channels.values().filter(gone).map(|row| row.id).collect::<Vec<_>>() {
                self.lose(id);
            }
        }
        for raw in body.get("private_channels").and_then(Value::as_array).into_iter().flatten() {
            if let Ok(channel) = Channel::deserialize(raw) {
                self.channels.insert(channel.id, channel);
            }
        }
        self.take_merged(body);
        self.take_settings(body);
        self.take_read_state(body);
        Ok(())
    }

    /// what this account has muted, as ready sends it and as a change to it arrives
    fn take_settings(&mut self, body: &Value) {
        let quiet = body.get("user_guild_settings").map(|all| all.get("entries").unwrap_or(all));
        for raw in quiet.and_then(Value::as_array).into_iter().flatten() {
            self.apply_quiet(raw);
        }
    }

    /// how far this account has read in each channel
    fn take_read_state(&mut self, body: &Value) {
        let states = body.get("read_state").map(|states| states.get("entries").unwrap_or(states));
        if let Some(states) = states.and_then(|v| v.as_array()) {
            for raw in states {
                if !about_a_channel(raw, "read_state_type") {
                    continue;
                }
                if let Ok(state) = ReadState::deserialize(raw) {
                    self.read_state.insert(state.id, state);
                }
            }
        }
    }

    /// the snapshot discord sends after ready on an account with more than fits in one
    /// frame: the servers, the settings and the read state, each landing where ready
    /// would have put it. without it a big account opens with nothing marked unread
    /// the session discord names when it starts one for this account. running a command
    /// quotes it, so the one from sign-in is not good enough once it has been replaced
    fn take_session(&mut self, body: &Value) {
        let named = body
            .as_array()
            .and_then(|sessions| sessions.iter().find_map(|session| session.get("session_id")))
            .or_else(|| body.get("session_id"))
            .and_then(Value::as_str);
        if let Some(named) = named {
            self.session = named.to_owned();
        }
    }

    fn apply_supplemental(&mut self, body: &Value) -> Result<(), Error> {
        self.take_settings(body);
        self.take_read_state(body);
        for raw in body.get("guilds").and_then(Value::as_array).into_iter().flatten() {
            if raw.get("name").is_some() || raw.get("properties").is_some() {
                // one server that will not read is left out rather than failing the whole
                // frame, but the reason is written down: a server missing from the rail with
                // nothing said anywhere is the fault this cache exists to avoid
                if let Err(error) = self.apply_guild(raw) {
                    crate::diary::note(|| format!("a server could not be read: {}", error.message()));
                }
            } else if let Some(guild) = id_in(raw, "id").map(GuildId) {
                // most of the time all there is to say about a server is who is in voice
                let states = raw.get("voice_states").and_then(|all| crate::model::each(all).ok());
                self.sit(guild, &states.unwrap_or_default());
            }
        }
        self.take_merged(body);
        Ok(())
    }

    fn ingest_guild(&mut self, guild: Guild) {
        let id = guild.id;
        self.stir(guild.id);
        for channel in guild.channels.iter().chain(&guild.threads) {
            // inside its server a channel does not say which server that is
            self.channels.insert(channel.id, Channel { guild_id: Some(guild.id), ..channel.clone() });
        }
        if let Some(members) = &guild.members {
            let entry = self.members.entry(guild.id).or_default();
            for member in members {
                if let Some(user) = &member.user {
                    self.users.insert(user.id, user.clone());
                }
                if let Some(id) = member.user.as_ref().map(|u| u.id) {
                    entry.insert(id, member.clone());
                }
            }
        }
        if let Some(presences) = &guild.presences {
            for presence in presences {
                let status = status_word(&presence.status);
                self.presences.insert((guild.id, presence.user_id), status);
                self.around.insert(presence.user_id, status);
                self.does(presence.user_id, status, Some(&presence.activities));
            }
        }
        // a guild create carries who is already sitting in voice, so a client that
        // joins a busy server knows before anybody moves
        self.sit(guild.id, &guild.voice_states);
        match self.guilds.iter_mut().find(|g| g.id == guild.id) {
            Some(existing) => {
                existing.name = guild.name;
                existing.icon = guild.icon;
                // everybody has a role, so without one this was not all there is to say
                if !guild.roles.is_empty() {
                    existing.roles = guild.roles;
                    existing.emojis = guild.emojis;
                    self.emoji_turn += 1;
                    existing.features = guild.features;
                    existing.default_message_notifications = guild.default_message_notifications;
                    existing.verification_level = guild.verification_level;
                }
                // a server that is renamed does not say how many are in it
                existing.member_count = guild.member_count.or(existing.member_count);
                existing.owner_id = guild.owner_id;
            }
            None => {
                self.emoji_turn += 1;
                self.guilds.push(Guild {
                channels: Vec::new(),
                threads: Vec::new(),
                members: None,
                presences: None,
                ..guild
                });
            }
        }
        self.look(id, None);
    }

    /// who is in voice in a server
    fn sit(&mut self, guild: GuildId, states: &[crate::model::GuildVoiceState]) {
        for state in states {
            let Some(channel) = state.channel_id else {
                self.voice.remove(&(guild, state.user_id));
                continue;
            };
            let at = VoiceWhere {
                channel,
                self_mute: state.self_mute,
                self_deaf: state.self_deaf,
                self_stream: state.self_stream,
                self_video: state.self_video,
                hush: state.hush,
                name: String::new(),
            };
            self.voice.insert((guild, state.user_id), at);
        }
    }

    /// a server is sent whole when it is first heard of, and again when a session starts over.
    /// a channel that is not in it any more was deleted in between
    fn drop_gone(&mut self, body: &Value) {
        let Some(guild) = id_in(body, "id").map(GuildId) else { return };
        let Some(sent) = body.get("channels").and_then(Value::as_array).filter(|sent| !sent.is_empty()) else {
            return;
        };
        let still: HashSet<u64> = sent.iter().filter_map(|raw| id_in(raw, "id")).collect();
        let gone: Vec<ChannelId> = self
            .channels
            .values()
            .filter(|known| known.guild_id == Some(guild))
            .filter(|known| {
                // a thread is not sent with the channels, and goes with the one it is in
                let of = if matches!(known.kind, 10..=12) { known.parent_id } else { Some(known.id) };
                of.is_none_or(|id| !still.contains(&id.0))
            })
            .map(|known| known.id)
            .collect();
        // a channel deleted while nobody was listening leaves nothing behind under its id
        for channel in gone {
            self.lose(channel);
        }
    }

    /// which threads of a server sent whole this account is in
    fn take_followed(&mut self, body: &Value) {
        let Some(guild) = id_in(body, "id").map(GuildId) else { return };
        let Some(threads) = body.get("threads").and_then(Value::as_array) else { return };
        let channels = &self.channels;
        self.followed.retain(|id| channels.get(id).is_some_and(|thread| thread.guild_id != Some(guild)));
        // the ones it is in are the ones that are sent, unless they say which those are
        let said = threads.iter().any(|raw| raw.get("member").is_some_and(Value::is_object));
        for raw in threads {
            let Some(id) = id_in(raw, "id").map(ChannelId) else { continue };
            match raw.get("member").filter(|member| member.is_object()) {
                Some(member) => self.follow(id, member),
                None if !said => drop(self.followed.insert(id)),
                None => {}
            }
        }
    }

    /// this account is in a thread, and may have muted it
    fn follow(&mut self, thread: ChannelId, member: &Value) {
        self.followed.insert(thread);
        if member.get("muted").is_some() {
            self.take_mute(thread.0, member);
        }
        // a thread has its own way of saying it
        if let Some(flags) = member.get("flags").and_then(Value::as_u64) {
            let level = [(8, 2), (4, 1), (2, 0)].into_iter().find(|(flag, _)| flags & flag != 0);
            self.take_level(thread.0, level.map(|(_, level)| level));
        }
    }

    fn take_level(&mut self, id: u64, level: Option<u8>) {
        match level.filter(|level| *level < 3) {
            Some(level) => drop(self.levels.insert(id, level)),
            None => drop(self.levels.remove(&id)),
        }
    }

    /// people went into a thread or out of it, and this account may be one of them
    fn apply_thread_members(&mut self, body: &Value) {
        let Some(thread) = id_in(body, "id").map(ChannelId) else { return };
        let list = |key: &str| body.get(key).and_then(Value::as_array).into_iter().flatten();
        if let Some(own) = list("added_members").find(|raw| self.is_me(id_in(raw, "user_id"))) {
            self.follow(thread, own);
        }
        if list("removed_member_ids").any(|id| self.is_me(id.as_str().and_then(|id| id.parse().ok()))) {
            self.followed.remove(&thread);
        }
    }

    pub(crate) fn is_me(&self, id: Option<u64>) -> bool {
        id.is_some() && self.me.as_ref().map(|me| me.id.0) == id
    }

    /// people and whether they are around, listed beside the servers rather than inside them:
    /// the first list is about the first server, and so on
    fn take_merged(&mut self, body: &Value) {
        let list = |value: Option<&Value>| value.and_then(Value::as_array).cloned().unwrap_or_default();
        let guilds: Vec<Option<u64>> = list(body.get("guilds")).iter().map(|raw| id_in(raw, "id")).collect();
        for (guild, people) in guilds.iter().zip(list(body.get("merged_members"))) {
            let Some(guild) = guild.map(GuildId) else { continue };
            for raw in list(Some(&people)) {
                let Ok(mut member) = Member::deserialize(&raw) else { continue };
                if let Some(user) = &member.user {
                    self.remember_user(user);
                } else {
                    // only their id is here, because the person was sent already
                    let id = id_in(&raw, "user_id").map(UserId);
                    let me = self.me.as_ref().filter(|me| Some(me.id) == id);
                    member.user = me.or_else(|| self.users.get(&id?)).cloned();
                }
                if let Some(id) = member.user.as_ref().map(|user| user.id) {
                    self.members.entry(guild).or_default().insert(id, member);
                }
            }
            self.stir(guild);
            self.look(guild, None);
        }
        let merged = body.get("merged_presences");
        fn of(raw: &Value) -> Option<(UserId, &'static str, Option<&[Value]>)> {
            let id = id_in(raw, "user_id").or_else(|| id_in(raw.get("user")?, "id"))?;
            Some((UserId(id), status_word(raw.get("status")?.as_str()?), activities_in(raw)))
        }
        for (guild, people) in guilds.iter().zip(list(merged.and_then(|all| all.get("guilds")))) {
            let Some(guild) = guild.map(GuildId) else { continue };
            for (user, status, activities) in list(Some(&people)).iter().filter_map(of) {
                self.presences.insert((guild, user), status);
                self.around.insert(user, status);
                self.does(user, status, activities);
            }
        }
        let friends = list(merged.and_then(|all| all.get("friends")));
        // without the lists put together, friends come on their own
        for (user, status, activities) in friends.iter().chain(&list(body.get("presences"))).filter_map(of) {
            self.around.insert(user, status);
            self.does(user, status, activities);
        }
    }

    /// this account in a server
    fn own(&self, guild: GuildId) -> Option<&Member> {
        self.members.get(&guild)?.get(&self.me.as_ref()?.id)
    }

    /// what this account may do in a server, or in one channel of it, as bits of
    /// [`permission`]. nothing is said when the account's roles are not known
    pub fn granted(&self, guild: GuildId, channel: Option<&Channel>) -> Option<u64> {
        let server = self.guilds.iter().find(|g| g.id == guild)?;
        let me = self.me.as_ref().map(|me| me.id);
        if server.owner_id.is_some() && server.owner_id == me {
            return Some(u64::MAX);
        }
        let own = self.own(guild)?;
        if server.roles.is_empty() {
            return None;
        }
        let bits = |text: &str| text.parse::<u64>().unwrap_or(0);
        // the role everybody has carries the server's own id
        let has = |role: u64| role == guild.0 || own.roles.iter().any(|id| id.0 == role);
        let mut can = server
            .roles
            .iter()
            .filter(|role| has(role.id.0))
            .fold(0, |all, role| all | bits(&role.permissions));
        if can & permission::ADMINISTRATOR != 0 {
            return Some(u64::MAX);
        }
        if let Some(channel) = channel {
            // a thread is ruled by the channel it is in
            let thread = matches!(channel.kind, 10..=12);
            let place = channel.parent_id.filter(|_| thread).and_then(|id| self.channels.get(&id));
            let rules = &place.unwrap_or(channel).permission_overwrites;
            let mut lay = |wanted: &dyn Fn(&PermissionOverwrite) -> bool| {
                let (mut deny, mut allow) = (0, 0);
                for rule in rules.iter().filter(|rule| wanted(rule)) {
                    deny |= bits(&rule.deny);
                    allow |= bits(&rule.allow);
                }
                can = can & !deny | allow;
            };
            lay(&|rule| rule.id == guild.0);
            lay(&|rule| rule.kind == 0 && rule.id != guild.0 && has(rule.id));
            lay(&|rule| rule.kind == 1 && me.is_some_and(|me| me.0 == rule.id));
        }
        // somebody in a timeout may look and nothing else
        let held = crate::barred::seconds(own.communication_disabled_until.as_deref());
        if held.is_some_and(|until| until > chrono::Utc::now().timestamp()) {
            can &= permission::VIEW | permission::HISTORY;
        }
        Some(can)
    }

    /// what keeps this account from writing in a server whatever its roles say. nothing is held
    /// against it that discord has not said
    #[must_use]
    pub fn barred(&self, guild: GuildId, now: i64) -> Option<crate::Barred> {
        let server = self.guilds.iter().find(|g| g.id == guild)?;
        // the owner and the administrators are held by none of it
        if self.granted(guild, None) == Some(u64::MAX) {
            return None;
        }
        // the questions a server asks come before anything else it holds: discord refuses the
        // write with the same answer, and this says which of the two it is
        if self.owes_onboarding(guild) {
            return Some(crate::Barred::Onboarding);
        }
        let made = ((self.me.as_ref()?.id.0 >> 22) + 1_420_070_400_000) / 1000;
        let (email, phone) = self.verified;
        let account = crate::barred::Account { made: made as i64, email, phone };
        crate::barred::barred(server, self.own(guild)?, account, now)
    }

    /// work out again which channels of a server this account may look into: all of them, or one
    fn look(&mut self, guild: GuildId, only: Option<ChannelId>) {
        let since = self.own(guild).and_then(|own| own.joined_at.as_deref());
        if let Some(at) = since.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()) {
            let ms = (at.timestamp_millis() - 1_420_070_400_000).max(0) as u64;
            self.joined.insert(guild, ms << 22);
        }
        // without knowing the account's roles there is nothing to go by, and a channel that
        // turns out to be closed is better than one that is missing
        let sees = |channel: &Channel| {
            self.granted(guild, Some(channel)).is_none_or(|can| can & permission::VIEW != 0)
        };
        let looked: Vec<(ChannelId, bool)> = match only {
            Some(id) => self.channels.get(&id).map(|channel| (id, sees(channel))).into_iter().collect(),
            None => self
                .channels
                .values()
                .filter(|channel| channel.guild_id == Some(guild))
                .map(|channel| (channel.id, sees(channel)))
                .collect(),
        };
        for (id, sees) in looked {
            if sees {
                self.hidden.remove(&id);
            } else {
                self.hidden.insert(id);
            }
        }
    }

    /// the posts of a forum in the order they are read in: the pinned ones, the ones going on,
    /// and then the ones that are over. discord only lists the last kind when it is asked, and
    /// says which are going on over the gateway
    pub(crate) fn posts(&self, forum: ChannelId, over: Vec<Channel>, by_activity: bool) -> Vec<Channel> {
        let guild = self.channel(forum).and_then(|forum| forum.guild_id);
        let mut posts = guild.map(|guild| self.threads(guild)).unwrap_or_default();
        posts.retain(|post| post.parent_id == Some(forum));
        if !by_activity {
            posts.sort_by_key(|post| std::cmp::Reverse(post.id));
        }
        for post in over {
            if posts.iter().all(|known| known.id != post.id) {
                posts.push(post);
            }
        }
        posts.sort_by_key(|post| post.flags & 2 == 0);
        posts
    }

    /// the threads of a server that are going on, the newest first
    pub fn threads(&self, guild: GuildId) -> Vec<Channel> {
        let mut list: Vec<Channel> = self
            .channels(guild)
            .into_iter()
            .filter(|channel| matches!(channel.kind, 10..=12) && !is_over(channel))
            .cloned()
            .collect();
        list.sort_by_key(|thread| std::cmp::Reverse(thread.last_message_id.map_or(thread.id.0, |id| id.0)));
        list
    }

    /// where to ask for a server's people from: the channel of it that was read last, or the
    /// first one there is to read
    pub fn seat(&self, guild: GuildId) -> Option<ChannelId> {
        let here = |id: &&ChannelId| self.channels.get(id).is_some_and(|c| c.guild_id == Some(guild) && c.is_textual());
        self.opened.iter().rev().find(here).copied().or_else(|| {
            self.channels(guild).into_iter().find(|channel| channel.is_textual()).map(|channel| channel.id)
        })
    }

    /// whoever a message says something about: it comes with what its author and the people it
    /// names are called in the server and the roles they have there
    fn meet(&mut self, body: &Value) {
        let Some(guild) = id_in(body, "guild_id").map(GuildId) else { return };
        let author = body.get("author").zip(body.get("member"));
        let named = body.get("mentions").and_then(Value::as_array).into_iter().flatten();
        let named = named.filter_map(|user| Some((user, user.get("member")?)));
        let mut news = false;
        for (user, member) in author.into_iter().chain(named) {
            let (Ok(user), Ok(member)) = (User::deserialize(user), Member::deserialize(member)) else { continue };
            let here = self.members.entry(guild).or_default();
            if here.get(&user.id).is_some_and(|was| was.nick == member.nick && was.roles == member.roles) {
                continue;
            }
            here.insert(user.id, Member { user: Some(user), ..member });
            news = true;
        }
        if news {
            self.stir(guild);
        }
    }

    /// the people in some messages who nothing is known of in their server, each only once.
    /// history does not say what anybody is called there, and a big server's list never ends
    pub(crate) fn strangers(&mut self, channel: ChannelId, messages: &[Message]) -> Option<(GuildId, Vec<UserId>)> {
        let guild = self.channels.get(&channel)?.guild_id?;
        let known = self.members.get(&guild);
        let mut found = Vec::new();
        for message in messages {
            let answered = message.referenced_message.as_ref().map(|answered| &answered.author);
            for user in [&message.author].into_iter().chain(answered).chain(&message.mentions) {
                // what posts through a webhook is nobody
                let nobody = user.bot == Some(true) && user.discriminator.as_deref() == Some("0000");
                let met = known.is_some_and(|known| known.contains_key(&user.id));
                if !nobody && !met && self.wondered.insert((guild, user.id)) {
                    found.push(user.id);
                }
            }
        }
        (!found.is_empty()).then_some((guild, found))
    }

    /// how far down the list beside a server's channels has been read
    pub fn listed(&self, guild: GuildId) -> usize {
        self.listed.get(&guild).copied().unwrap_or(0)
    }

    /// how many of a server's people are known
    pub fn known_people(&self, guild: GuildId) -> usize {
        self.members.get(&guild).map_or(0, HashMap::len)
    }

    /// the settings of a server come whole, so a channel they do not name has none of its own any
    /// more. a thread says its own somewhere else
    fn forget_quiet(&mut self, body: &Value) {
        let Some(own) = body.get("channel_overrides").and_then(Value::as_array) else { return };
        let named: HashSet<u64> = own.iter().filter_map(|raw| id_in(raw, "channel_id")).collect();
        let guild = id_in(body, "guild_id").map(GuildId);
        let channels = self.channels.values().filter(|row| row.guild_id == guild && !matches!(row.kind, 10..=12));
        for id in channels.map(|row| row.id.0).filter(|id| !named.contains(id)) {
            self.muted.remove(&id);
            self.levels.remove(&id);
        }
    }

    /// what of one server this account has muted
    fn apply_quiet(&mut self, body: &Value) {
        let id = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).and_then(|id| id.parse::<u64>().ok());
        if let Some(guild) = id(body, "guild_id").map(GuildId) {
            let settings =
                [("suppress_everyone", &mut self.hushed_everyone), ("suppress_roles", &mut self.hushed_roles)];
            for (key, hushed) in settings {
                match body.get(key).and_then(Value::as_bool) {
                    Some(true) => drop(hushed.insert(guild)),
                    Some(false) => drop(hushed.remove(&guild)),
                    None => {}
                }
            }
        }
        let one = std::iter::once((id(body, "guild_id"), body));
        let rest = body.get("channel_overrides").and_then(Value::as_array).into_iter().flatten();
        for (id, raw) in one.chain(rest.map(|raw| (id(raw, "channel_id"), raw))) {
            if let Some(id) = id {
                self.take_mute(id, raw);
                if let Some(level) = raw.get("message_notifications") {
                    self.take_level(id, level.as_u64().and_then(|level| u8::try_from(level).ok()));
                }
            }
        }
    }

    /// whether a place is muted, and until when
    fn take_mute(&mut self, id: u64, raw: &Value) {
        if raw.get("muted").and_then(Value::as_bool) == Some(true) {
            let until = raw.pointer("/mute_config/end_time").and_then(Value::as_str);
            let until = until.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok());
            self.muted.insert(id, until.map(|at| at.to_utc()));
        } else {
            self.muted.remove(&id);
        }
    }

    /// the list beside a conversation, as discord sends it: people and headings by position
    fn apply_member_list(&mut self, body: &Value) -> Result<(), Error> {
        let guild = GuildId::parse(body.get("guild_id").and_then(Value::as_str).unwrap_or_default())?;
        let ops = body.get("ops").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for op in ops {
            let many = op.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            if let Some(from) = op.pointer("/range/0").and_then(Value::as_u64) {
                let listed = self.listed.entry(guild).or_default();
                *listed = (*listed).max(from as usize + many.len());
            }
            for item in many.iter().chain(op.get("item")) {
                let Some(raw) = item.get("member") else { continue };
                let Ok(member) = Member::deserialize(raw) else { continue };
                let Some(user) = &member.user else { continue };
                let id = user.id;
                self.remember_user(user);
                // a list sent by a server too big to send its members any other way carries the
                // presence beside the member, and one sent for a list being read carries it
                // inside. a presence read from the wrong one of those is an account shown offline
                let presence = item.get("presence").or_else(|| raw.get("presence"));
                if let Some(status) = presence.and_then(|at| at.get("status")).and_then(Value::as_str) {
                    self.presences.insert((guild, id), status_word(status));
                    self.does(id, status_word(status), presence.and_then(activities_in));
                }
                self.members.entry(guild).or_default().insert(id, member);
            }
        }
        self.stir(guild);
        Ok(())
    }

    /// the threads of the channels being looked at
    fn apply_thread_list(&mut self, body: &Value) -> Result<(), Error> {
        let guild = GuildId::parse(body.get("guild_id").and_then(Value::as_str).unwrap_or_default())?;
        for raw in body.get("threads").and_then(Value::as_array).into_iter().flatten() {
            if let Ok(thread) = Channel::deserialize(raw) {
                let id = thread.id;
                self.channels.insert(id, Channel { guild_id: Some(guild), ..thread });
                self.look(guild, Some(id));
            }
        }
        // it names the channels it is about, and a thread in one of those that is not listed
        // ended while nobody was told. it is kept as an old one, because it may be open
        let list = |key: &str| body.get(key).and_then(Value::as_array).into_iter().flatten();
        let about: HashSet<u64> = list("channel_ids").filter_map(|id| id.as_str()?.parse().ok()).collect();
        let going: HashSet<u64> = list("threads").filter_map(|raw| id_in(raw, "id")).collect();
        for thread in self.channels.values_mut().filter(|known| matches!(known.kind, 10..=12)) {
            let listed = !thread.parent_id.is_some_and(|id| about.contains(&id.0)) || going.contains(&thread.id.0);
            if listed {
                continue;
            }
            match thread.thread_metadata.as_mut().and_then(Value::as_object_mut) {
                Some(known) => drop(known.insert("archived".to_owned(), Value::Bool(true))),
                None => thread.thread_metadata = Some(serde_json::json!({ "archived": true })),
            }
        }
        // these are this account's own places in them, each under the thread's id
        for own in body.get("members").and_then(Value::as_array).into_iter().flatten() {
            if let Some(id) = id_in(own, "id").map(ChannelId) {
                self.follow(id, own);
            }
        }
        Ok(())
    }

    fn apply_guild(&mut self, body: &Value) -> Result<(), Error> {
        // some accounts are sent a server with what it is called kept in a box of its own
        let boxed = body.get("properties").and_then(Value::as_object).map(|inside| {
            let mut flat = body.clone();
            if let Some(flat) = flat.as_object_mut() {
                flat.extend(inside.clone());
            }
            flat
        });
        let guild = Guild::deserialize(boxed.as_ref().unwrap_or(body))
            .map_err(|e| Error::Protocol(format!("guild: {e}")))?;
        if let Some(tier) = boxed.as_ref().unwrap_or(body).get("premium_tier").and_then(Value::as_u64) {
            self.takes.insert(guild.id, crate::Limits::of_server(tier, &guild.features));
        }
        self.ingest_guild(guild);
        Ok(())
    }

    fn apply_channel(&mut self, body: &Value) -> Result<(), Error> {
        let mut channel = Channel::deserialize(body)
            .map_err(|e| Error::Protocol(format!("channel: {e}")))?;
        // one that changed does not always say this again
        if let Some(known) = self.channels.get(&channel.id) {
            channel.last_pin_timestamp = channel.last_pin_timestamp.or(known.last_pin_timestamp);
            channel.last_message_id = channel.last_message_id.max(known.last_message_id);
        }
        let (id, guild) = (channel.id, channel.guild_id);
        self.channels.insert(id, channel);
        if let Some(guild) = guild {
            self.look(guild, Some(id));
        }
        Ok(())
    }

    /// one person joins or leaves a group dm. the dispatch names the channel and
    /// the person, and nothing else about the channel changes
    fn apply_recipient(&mut self, body: &Value, added: bool) {
        let Some(id) = body.get("channel_id").and_then(|v| v.as_str()) else {
            return;
        };
        let Ok(id) = ChannelId::parse(id) else {
            return;
        };
        let Some(user) = body.get("user") else {
            return;
        };
        let Ok(user) = User::deserialize(user) else {
            return;
        };
        let who = user.id;
        self.remember_user(&user);
        let Some(channel) = self.channels.get_mut(&id) else {
            return;
        };
        let people = channel.recipients.get_or_insert_with(Vec::new);
        if added {
            if !people.iter().any(|person| person.id == who) {
                people.push(user);
            }
        } else {
            people.retain(|person| person.id != who);
        }
    }

    /// whether a message is one this account is told about by name: a dm, a mention of it,
    /// of everyone or of a role it has. its own words and a blocked person's never are
    pub fn calls_me(&self, message: &Message) -> bool {
        let Some(me) = self.me.as_ref().map(|me| me.id) else { return false };
        if message.author.id == me || self.is_unheard(message.author.id) {
            return false;
        }
        if message.mentions_user(me) {
            return true;
        }
        let place = self.channels.get(&message.channel_id).map(|channel| channel.guild_id);
        let hushed = |set: &HashSet<GuildId>| place.flatten().is_some_and(|guild| set.contains(&guild));
        if message.mention_everyone == Some(true) && !hushed(&self.hushed_everyone) {
            return true;
        }
        match place {
            Some(Some(_)) if hushed(&self.hushed_roles) => false,
            Some(Some(guild)) => self
                .own(guild)
                .is_some_and(|own| own.roles.iter().any(|role| message.mention_roles.contains(role))),
            // a conversation outside a server is always about whoever is in it
            Some(None) => true,
            None => false,
        }
    }

    /// what somebody just said does to how far a channel has been read. discord sends the
    /// count of mentions once, at the start, and leaves keeping it up to the client. only a
    /// message that is new moves it: a page of history goes through `keep_message` alone
    fn count_arrival(&mut self, body: &Value) {
        let Ok(message) = Message::deserialize(body) else { return };
        let newest = self.channels.get(&message.channel_id).and_then(|channel| channel.last_message_id);
        let read = self.read_state.get(&message.channel_id).and_then(|state| state.last_message_id);
        if newest.max(read).is_some_and(|known| message.id <= known) {
            return;
        }
        let mine = self.me.as_ref().is_some_and(|me| me.id == message.author.id);
        if !mine && !self.calls_me(&message) {
            return;
        }
        let state = self.read_state.entry(message.channel_id).or_insert(ReadState {
            id: message.channel_id,
            last_message_id: None,
            mention_count: 0,
            last_pin_timestamp: None,
        });
        if mine {
            // answering somewhere, here or on a phone, is having read what is above it
            state.last_message_id = Some(message.id);
            state.mention_count = 0;
        } else {
            state.mention_count = state.mention_count.saturating_add(1);
        }
    }

    /// put a message where it belongs among the ones held, new or out of the history
    pub(crate) fn keep_message(&mut self, body: &Value) -> Result<(), Error> {
        let message = Message::deserialize(body)
            .map_err(|e| Error::Protocol(format!("message: {e}")))?;
        let channel = message.channel_id;
        self.put(message);
        let room = self.room(channel);
        let mut cut = false;
        if let Some(list) = self.messages.get_mut(&channel) {
            while list.len() > room {
                list.pop_front();
                cut = true;
            }
        }
        if cut {
            // the oldest held is not the first of the channel any more, and a reader has to be
            // able to ask for what went off the front rather than be shown this as the start
            self.above.insert(channel);
        }
        Ok(())
    }

    fn put(&mut self, message: Message) {
        self.remember_user(&message.author);
        if let Some(channel) = self.channels.get_mut(&message.channel_id) {
            channel.last_message_id = channel.last_message_id.max(Some(message.id));
        }
        let mut message = message;
        slim(&mut message);
        let list = self.messages.entry(message.channel_id).or_default();
        // a page of history can arrive after what was said since, so a message goes where
        // its id says it belongs. it is nearly always the end
        match list.iter().rposition(|known| known.id <= message.id) {
            Some(at) if list[at].id == message.id => list[at] = message,
            Some(at) => list.insert(at + 1, message),
            None => list.push_front(message),
        }
    }

    fn apply_message_update(&mut self, body: &Value) -> Result<(), Error> {
        let channel_id = ChannelId::parse(
            body.get("channel_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let id = MessageId::parse(body.get("id").and_then(|v| v.as_str()).unwrap_or_default())?;
        let list = self.messages.entry(channel_id).or_default();
        if let Some(slot) = list.iter_mut().find(|m| m.id == id) {
            // an edit is the whole message as it is now, so all of it is taken: a bot that
            // said it was thinking comes back with files, a card or other people in it. what
            // discord leaves out of an edit is kept from before
            let whole = body.get("author").is_some() && body.get("timestamp").is_some();
            if whole && let Ok(mut now) = Message::deserialize(body) {
                slim(&mut now);
                let was = std::mem::replace(slot, now);
                if slot.content.is_empty() && slot.edited_timestamp.is_none() {
                    slot.content = was.content;
                }
                slot.reactions = slot.reactions.take().or(was.reactions);
                slot.referenced_message = slot.referenced_message.take().or(was.referenced_message);
                slot.thread = slot.thread.take().or(was.thread);
                slot.poll = slot.poll.take().or(was.poll);
                slot.pinned = slot.pinned.or(was.pinned);
                return Ok(());
            }
            // the words of a forward or a card are not in its content, so an empty one there
            // is only news when somebody edited it
            let edited = body.get("edited_timestamp").is_some_and(|at| !at.is_null());
            if let Some(content) = body.get("content").and_then(|v| v.as_str())
                && (edited || !content.is_empty())
            {
                slot.content = content.to_owned();
            }
            if let Some(edited) = body.get("edited_timestamp").and_then(|v| v.as_str()) {
                slot.edited_timestamp = Some(edited.to_owned());
            }
            if let Some(embeds) = body.get("embeds")
                && let Ok(parsed) = crate::model::each(embeds)
            {
                slot.embeds = parsed;
            }
            // a pin and an unpin both arrive as an update to the message, and the flag is
            // how a client hears about one it did not make itself
            if let Some(pinned) = body.get("pinned").and_then(|v| v.as_bool()) {
                slot.pinned = Some(pinned);
            }
        }
        Ok(())
    }

    fn apply_message_delete(&mut self, body: &Value) -> Result<(), Error> {
        let channel_id = ChannelId::parse(
            body.get("channel_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let id = MessageId::parse(body.get("id").and_then(|v| v.as_str()).unwrap_or_default())?;
        if let Some(list) = self.messages.get_mut(&channel_id) {
            list.retain(|m| m.id != id);
        }
        Ok(())
    }

    fn apply_delete_bulk(&mut self, body: &Value) {
        let Some(channel) = id_in(body, "channel_id").map(ChannelId) else { return };
        let gone: HashSet<u64> = body
            .get("ids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str()?.parse().ok())
            .collect();
        if let Some(list) = self.messages.get_mut(&channel) {
            list.retain(|message| !gone.contains(&message.id.0));
        }
    }

    /// one person's reaction coming or going. with neither, a moderator clearing one emoji off a
    /// message, or all of them when none is named
    fn apply_reaction(&mut self, body: &Value, added: Option<bool>) {
        let (Some(channel), Some(id)) = (id_in(body, "channel_id"), id_in(body, "message_id")) else {
            return;
        };
        let mine = id_in(body, "user_id").is_some_and(|user| self.me.as_ref().map(|me| me.id.0) == Some(user));
        let emoji = body.get("emoji").and_then(|raw| crate::model::Emoji::deserialize(raw).ok());
        let Some(message) = self
            .messages
            .get_mut(&ChannelId(channel))
            .and_then(|list| list.iter_mut().rev().find(|message| message.id.0 == id))
        else {
            return;
        };
        let reactions = message.reactions.get_or_insert_default();
        let Some(emoji) = emoji else {
            if added.is_none() {
                reactions.clear();
            }
            return;
        };
        // a custom emoji is the one with its id, whatever it has been renamed to
        let same = |other: &crate::model::Emoji| match emoji.id {
            Some(id) => other.id == Some(id),
            None => other.id.is_none() && other.name == emoji.name,
        };
        let at = reactions.iter().position(|reaction| same(&reaction.emoji));
        match (added, at) {
            (Some(true), Some(at)) => {
                // a reconnect can say the same thing twice, and yours can only be counted once
                if !(mine && reactions[at].me) {
                    reactions[at].count += 1;
                    reactions[at].me |= mine;
                }
            }
            (Some(true), None) => reactions.push(crate::model::Reaction {
                count: 1,
                me: mine,
                emoji,
                // a reaction this client put on is an ordinary one: a burst is sent by a
                // command of its own, and the gateway's own frame replaces this row anyway
                count_details: None,
                burst_colors: Vec::new(),
                me_burst: false,
                burst: false,
            }),
            (Some(false), Some(at)) => {
                if !mine || reactions[at].me {
                    reactions[at].count = reactions[at].count.saturating_sub(1);
                    reactions[at].me &= !mine;
                }
                if reactions[at].count == 0 {
                    reactions.remove(at);
                }
            }
            (None, Some(at)) => {
                reactions.remove(at);
            }
            _ => {}
        }
    }

    fn server_mut(&mut self, body: &Value) -> Option<&mut Guild> {
        let id = id_in(body, "guild_id")?;
        self.guilds.iter_mut().find(|guild| guild.id.0 == id)
    }

    fn apply_role(&mut self, body: &Value) {
        let Some(role) = body.get("role").and_then(|raw| crate::model::Role::deserialize(raw).ok()) else {
            return;
        };
        if let Some(guild) = self.server_mut(body) {
            match guild.roles.iter_mut().find(|known| known.id == role.id) {
                Some(known) => *known = role,
                None => guild.roles.push(role),
            }
        }
    }

    fn apply_role_delete(&mut self, body: &Value) {
        let Some(role) = id_in(body, "role_id") else { return };
        if let Some(guild) = self.server_mut(body) {
            guild.roles.retain(|known| known.id.0 != role);
        }
    }

    /// somebody picked an answer of a poll, or took that back
    fn apply_vote(&mut self, body: &Value, added: bool) {
        let answer = body.get("answer_id").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
        let (Some(channel), Some(id), Some(answer)) =
            (id_in(body, "channel_id"), id_in(body, "message_id"), answer)
        else {
            return;
        };
        let mine = id_in(body, "user_id").is_some_and(|user| self.me.as_ref().is_some_and(|me| me.id.0 == user));
        let list = self.messages.get_mut(&ChannelId(channel));
        let message = list.and_then(|list| list.iter_mut().rev().find(|message| message.id.0 == id));
        let Some(poll) = message.and_then(|message| message.poll.as_mut()) else { return };
        let counts = &mut poll.results.get_or_insert_default().answer_counts;
        let at = counts.iter().position(|count| count.id == answer).unwrap_or_else(|| {
            counts.push(crate::model::PollCount { id: answer, ..Default::default() });
            counts.len() - 1
        });
        let count = &mut counts[at];
        // your own is counted as it is sent, and then discord says it as well
        if mine && count.me_voted == added {
            return;
        }
        if mine {
            count.me_voted = added;
        }
        count.count = if added { count.count + 1 } else { count.count.saturating_sub(1) };
    }

    /// what this account has picked in a poll, before and after picking one more answer. the
    /// one that was picked already is taken back
    pub(crate) fn votes(&self, channel: ChannelId, message: MessageId, answer: u32) -> (Vec<u32>, Vec<u32>) {
        let poll = self.message(channel, message).and_then(|message| message.poll.as_ref());
        let counts = poll.and_then(|poll| poll.results.as_ref()).map(|results| &results.answer_counts);
        let was: Vec<u32> =
            counts.into_iter().flatten().filter(|count| count.me_voted).map(|count| count.id).collect();
        let several = poll.is_some_and(|poll| poll.allow_multiselect);
        let mut now = was.clone();
        now.retain(|id| *id != answer && several);
        if !was.contains(&answer) {
            now.push(answer);
        }
        (was, now)
    }

    fn apply_emojis(&mut self, body: &Value) {
        let Some(emojis) = body.get("emojis").and_then(|raw| crate::model::each(raw).ok()) else {
            return;
        };
        if let Some(guild) = self.server_mut(body) {
            guild.emojis = emojis;
            self.emoji_turn += 1;
        }
    }

    /// the newest message of many channels at once. in a server nobody is looking at this comes
    /// now and then in place of the messages, and is the only word that anything was said there.
    /// how far they were read is not in it
    fn apply_unreads(&mut self, body: &Value) {
        let rows = body.get("channel_unread_updates").and_then(Value::as_array);
        for row in rows.into_iter().flatten() {
            let known = id_in(row, "id").and_then(|id| self.channels.get_mut(&ChannelId(id)));
            if let (Some(channel), Some(newest)) = (known, id_in(row, "last_message_id")) {
                channel.last_message_id = channel.last_message_id.max(Some(MessageId(newest)));
            }
        }
    }

    /// a friend, a block or a request, arriving as its own event
    ///
    /// discord sends the whole relationship, so the row is replaced rather than
    /// merged: a request that is accepted comes back as the same id with a new kind
    fn apply_relationship(&mut self, body: &Value) -> Result<(), Error> {
        let relationship = Relationship::deserialize(body).map_err(|err| {
            Error::Protocol(format!("a relationship that could not be read: {err}"))
        })?;
        if let Some(user) = &relationship.user {
            self.users.insert(user.id, user.clone());
        }
        match self.relationships.iter_mut().find(|row| row.id == relationship.id) {
            // an update says who only by id, and they are who they were
            Some(slot) => *slot = Relationship { user: relationship.user.or(slot.user.take()), ..relationship },
            None => self.relationships.push(relationship),
        }
        Ok(())
    }

    /// a friend removed, a request cancelled or a block lifted
    /// your own account, as discord now says it is
    fn apply_user_update(&mut self, body: &Value) -> Result<(), Error> {
        let user = User::deserialize(body)
            .map_err(|err| Error::Protocol(format!("USER_UPDATE that could not be read: {err}")))?;
        let mine = self.me.as_ref().is_some_and(|me| me.id == user.id);
        self.remember_user(&user);
        if mine {
            self.me = Some(user);
            self.take_verified(body);
            if let Some(premium) = body.get("premium_type").and_then(Value::as_u64) {
                self.premium = premium;
            }
        }
        Ok(())
    }

    fn take_verified(&mut self, user: &Value) {
        if let Some(email) = user.get("verified").and_then(Value::as_bool) {
            self.verified.0 = Some(email);
        }
        // no number is said as null, which is not the same as nothing being said
        if let Some(phone) = user.get("phone") {
            self.verified.1 = Some(phone.as_str().is_some_and(|number| !number.is_empty()));
        }
    }

    fn apply_relationship_remove(&mut self, body: &Value) -> Result<(), Error> {
        if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
            let id = UserId::parse(id)?;
            self.relationships.retain(|row| row.id != id);
        }
        Ok(())
    }

    /// a server this account is not in any more, and everything that was only about it
    fn leave(&mut self, id: GuildId) {
        self.guilds.retain(|g| g.id != id);
        self.emoji_turn += 1;
        let gone: Vec<ChannelId> = self
            .channels
            .values()
            .filter(|channel| channel.guild_id == Some(id))
            .map(|channel| channel.id)
            .collect();
        // a channel goes the same way whether its server was left or the channel was deleted:
        // everything held under it goes with it, a call in it included
        let mut by_id: HashSet<u64> = gone.iter().map(|channel| channel.0).collect();
        by_id.insert(id.0);
        for channel in gone {
            self.lose(channel);
        }
        self.members.remove(&id);
        self.joined.remove(&id);
        self.crowds.remove(&id);
        self.takes.remove(&id);
        self.onboarding.remove(&id);
        self.listed.remove(&id);
        self.wondered.retain(|(guild, _)| *guild != id);
        self.hushed_everyone.remove(&id);
        self.hushed_roles.remove(&id);
        // what this account wanted told of there is kept under the server, a category or a
        // channel, and joining again should not bring any of it back
        self.muted.retain(|at, _| !by_id.contains(at));
        self.levels.retain(|at, _| !by_id.contains(at));
        self.presences.retain(|(guild, _), _| *guild != id);
        self.voice.retain(|(guild, _), _| *guild != id);
    }

    /// the channel being read
    pub(crate) fn reading(&self) -> Option<ChannelId> {
        self.opened.back().copied()
    }

    /// put a page of history, oldest first, with what is held of the channel.
    ///
    /// a page has everything in it that was said between its two ends, so what is held from
    /// there and is not in it has been deleted. where it does not reach what is held on either
    /// side, there is a gap, and that is written down: nobody would see it otherwise, and
    /// nothing would ever fill it. when there turns out to be nothing in it, asking says so. a
    /// short page does not: one message that could not be read makes it short as well
    pub(crate) fn keep_page(&mut self, channel: ChannelId, page: &[Message], at: Page) {
        if matches!(at, Page::Newest(_)) {
            self.ended.insert(channel);
        }
        // a page asked for before the oldest that comes back with nothing in it is the beginning
        // of the channel: there is nothing above what is held, whatever was dropped before
        if page.is_empty() && matches!(at, Page::Before(_)) {
            self.above.remove(&channel);
        }
        let ids: HashSet<MessageId> = page.iter().map(|message| message.id).collect();
        let latest = self.channels.get(&channel).and_then(|known| known.last_message_id);
        let list = self.messages.entry(channel).or_default();
        let gaps = self.gaps.entry(channel).or_default();
        let (Some(oldest), Some(newest)) = (ids.iter().min().copied(), ids.iter().max().copied()) else {
            match at {
                // nothing comes after it, or nothing that is still there
                Page::After(id) => {
                    let next = list.iter().map(|message| message.id).find(|known| *known > id);
                    gaps.retain(|gap| *gap < id || next.is_some_and(|next| *gap >= next));
                }
                Page::Before(id) => {
                    list.retain(|message| message.id >= id);
                    gaps.retain(|gap| *gap >= id);
                }
                Page::Newest(_) | Page::Around => {}
            }
            return;
        };
        let held = |id: MessageId| list.iter().any(|message| message.id == id);
        let (low, high) = (held(oldest), held(newest));
        // what was held already and is newer than the end of it is gone as well. what is newer
        // than that came in while the page was on its way
        let known = if let Page::Newest(Some(known)) = at { known.max(newest) } else { newest };
        list.retain(|message| ids.contains(&message.id) || message.id > known || message.id < oldest);
        let (from, to) = match at {
            Page::Before(id) => (oldest, id),
            Page::After(id) => (id, newest),
            Page::Newest(_) | Page::Around => (oldest, newest),
        };
        gaps.retain(|gap| *gap < from || *gap >= to);
        let under = list.iter().rev().map(|message| message.id).find(|known| *known < oldest);
        if let Some(under) = under
            && !low
            && !matches!(at, Page::After(_))
        {
            gaps.insert(under);
        }
        let past = latest > Some(newest) || list.back().is_some_and(|message| message.id > newest);
        if matches!(at, Page::Around | Page::After(_)) && past && !high {
            gaps.insert(newest);
        }
        for message in page {
            self.put(message.clone());
        }
        self.make_room(channel, newest);
    }

    /// let go of what there is no room for, now that a page ending at `newest` has come. it is
    /// what somebody is reading, so when it is an old one it is not the oldest that goes: that
    /// would be the page itself, every time, and there would be no reading any further back
    fn make_room(&mut self, channel: ChannelId, newest: MessageId) {
        let room = self.room(channel);
        let Some(list) = self.messages.get_mut(&channel) else { return };
        let over = list.len().saturating_sub(room);
        if over == 0 {
            return;
        }
        let end = list.len().saturating_sub(QUIET);
        let start = end.saturating_sub(over);
        // the very newest stay either way, for whoever goes back down to them
        if start > 0 && list[start - 1].id >= newest {
            let edge = list[start - 1].id;
            list.drain(start..end);
            let next = list[start].id;
            let gaps = self.gaps.entry(channel).or_default();
            gaps.retain(|gap| *gap < edge || *gap >= next);
            gaps.insert(edge);
        } else {
            list.drain(..over);
            // the oldest that is left is not the first of the channel any more
            self.above.insert(channel);
        }
    }

    /// whether the oldest message held of a channel is the first in it. when it is not, something
    /// went off the front to make room, and a reader must not present the oldest it has as the
    /// start of the conversation: there is more above it to fetch
    pub fn more_above(&self, channel: ChannelId) -> bool {
        self.above.contains(&channel)
    }

    /// the messages held of a channel that something is missing after
    pub fn gaps(&self, channel: ChannelId) -> Vec<MessageId> {
        let (Some(gaps), Some(list)) = (self.gaps.get(&channel), self.messages.get(&channel)) else {
            return Vec::new();
        };
        // the message itself may have been deleted since, and then it is the one before it
        let over = |gap: &MessageId| list.iter().rev().map(|message| message.id).find(|id| id <= gap);
        gaps.iter().filter_map(over).collect()
    }

    /// somebody who has just said something is not still typing it
    fn done_typing(&mut self, body: &Value) {
        let who = body.get("author").and_then(|author| id_in(author, "id"));
        let list = id_in(body, "channel_id").and_then(|id| self.typing.get_mut(&ChannelId(id)));
        if let (Some(who), Some(list)) = (who, list) {
            list.retain(|entry| entry.user.0 != who);
        }
    }

    fn apply_typing(&mut self, body: &Value) -> Result<(), Error> {
        let channel_id = ChannelId::parse(
            body.get("channel_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let user_id =
            UserId::parse(body.get("user_id").and_then(|v| v.as_str()).unwrap_or_default())?;
        if self.me.as_ref().map(|u| u.id) == Some(user_id) {
            return Ok(());
        }
        // in a server it comes with who they are there, and in a big one nobody else has said
        if let Some(member) = body.get("member").and_then(|raw| Member::deserialize(raw).ok())
            && let Some(user) = &member.user
        {
            self.remember_user(user);
        }
        let name = self
            .users
            .get(&user_id)
            .map(|u| u.display_name().to_owned())
            .unwrap_or_else(|| "someone".to_owned());
        let entry = self.typing.entry(channel_id).or_default();
        entry.retain(|t| t.user != user_id && t.since.elapsed() < TYPING_WINDOW);
        entry.push(TypingEntry {
            user: user_id,
            name,
            since: std::time::Instant::now(),
        });
        Ok(())
    }

    /// a call between people: who is in it when it is first heard of, and who it rings
    fn apply_call(&mut self, body: &Value) -> Result<(), Error> {
        let channel = id_in(body, "channel_id")
            .map(ChannelId)
            .ok_or_else(|| Error::Protocol("a call in no conversation".to_owned()))?;
        if let Some(ringing) = body.get("ringing").and_then(Value::as_array) {
            let me = self.me.as_ref().map(|me| me.id.to_string());
            let mine = ringing.iter().any(|id| id.as_str().is_some() && id.as_str() == me.as_deref());
            self.calls.insert(channel, mine);
        } else {
            self.calls.entry(channel).or_insert(false);
        }
        for state in body.get("voice_states").and_then(Value::as_array).into_iter().flatten() {
            let mut state = state.clone();
            // being listed under the call is what says where they are
            if state.get("channel_id").is_none_or(Value::is_null) {
                state["channel_id"] = channel.to_string().into();
            }
            self.apply_voice_state(&state)?;
        }
        Ok(())
    }

    /// the conversations with a call going on in them
    pub fn calls(&self) -> impl Iterator<Item = ChannelId> {
        self.calls.keys().copied()
    }

    /// whether a call is ringing this account
    pub fn rings(&self, channel: ChannelId) -> bool {
        self.calls.get(&channel) == Some(&true)
    }

    fn apply_voice_state(&mut self, body: &Value) -> Result<(), Error> {
        // a call between people is in no server, and is kept under none
        let guild = match body.get("guild_id").and_then(Value::as_str) {
            Some(guild) => GuildId::parse(guild)?,
            None => GuildId(0),
        };
        let said = crate::voice::member_from_state(body)
            .ok_or_else(|| Error::Protocol("voice state with no user".to_owned()))?;
        let user = UserId::parse(&said.user_id)?;
        match body.get("channel_id").and_then(Value::as_str) {
            Some(channel) => {
                self.voice.insert(
                    (guild, user),
                    VoiceWhere {
                        channel: ChannelId::parse(channel)?,
                        self_mute: body.get("self_mute").and_then(Value::as_bool).unwrap_or(false),
                        self_deaf: body.get("self_deaf").and_then(Value::as_bool).unwrap_or(false),
                        self_stream: body
                            .get("self_stream")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        self_video: body.get("self_video").and_then(Value::as_bool).unwrap_or(false),
                        hush: said.hush,
                        name: said.name,
                    },
                );
            }
            // no channel is somebody leaving voice, and their place goes with them
            None => {
                self.voice.remove(&(guild, user));
            }
        }
        Ok(())
    }

    fn apply_presence(&mut self, body: &Value) -> Result<(), Error> {
        let user_id = body
            .get("user")
            .and_then(crate::model::user_in)
            .ok_or_else(|| Error::Protocol("a status with nobody in it".into()))?;
        let guild_id = body
            .get("guild_id")
            .and_then(|v| v.as_str())
            .map(GuildId::parse)
            .transpose()?;
        let status = body
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("offline");
        let status = status_word(status);
        self.around.insert(user_id, status);
        let news = self.does(user_id, status, activities_in(body));
        if let Some(guild_id) = guild_id {
            if self.presences.insert((guild_id, user_id), status) != Some(status) || news {
                self.stir(guild_id);
            }
        }
        Ok(())
    }

    fn apply_member(&mut self, body: &Value) -> Result<(), Error> {
        let guild_id = GuildId::parse(
            body.get("guild_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let member = Member::deserialize(body)
            .map_err(|e| Error::Protocol(format!("member: {e}")))?;
        let user_id = member
            .user
            .as_ref()
            .map(|u| u.id)
            .ok_or_else(|| Error::Protocol("member without user".into()))?;
        if let Some(user) = &member.user {
            self.remember_user(user);
        }
        self.members.entry(guild_id).or_default().insert(user_id, member);
        self.stir(guild_id);
        if self.me.as_ref().is_some_and(|me| me.id == user_id) {
            self.look(guild_id, None);
        }
        Ok(())
    }

    fn apply_member_remove(&mut self, body: &Value) -> Result<(), Error> {
        let guild_id = GuildId::parse(
            body.get("guild_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let user_id = UserId::parse(
            body.get("user")
                .and_then(|u| u.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or_default(),
        )?;
        self.stir(guild_id);
        if let Some(members) = self.members.get_mut(&guild_id) {
            members.remove(&user_id);
        }
        Ok(())
    }

    /// fold a page of guild members into the cache
    fn apply_members(&mut self, body: &Value) -> Result<(), Error> {
        let guild = body
            .get("guild_id")
            .and_then(|value| value.as_str())
            .ok_or_else(|| Error::Protocol("member chunk without a guild".into()))?;
        let guild = GuildId::parse(guild)?;
        let members = body
            .get("members")
            .and_then(|value| value.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.stir(guild);
        let entry = self.members.entry(guild).or_default();
        for value in members {
            if let Ok(member) = Member::deserialize(value) {
                if let Some(user) = &member.user {
                    entry.insert(user.id, member.clone());
                    self.users.insert(user.id, user.clone());
                }
            }
        }
        // who of them is around comes beside them
        for value in body.get("presences").and_then(Value::as_array).into_iter().flatten() {
            if let Some(user) = value.get("user").and_then(crate::model::user_in) {
                let status = status_word(value.get("status").and_then(Value::as_str).unwrap_or("offline"));
                self.presences.insert((guild, user), status);
                self.around.insert(user, status);
                self.does(user, status, activities_in(value));
            }
        }
        Ok(())
    }

    /// something was pinned or let go, or this account looked at the pins somewhere
    fn apply_pins(&mut self, name: &str, body: &Value) {
        let Some(id) = id_in(body, "channel_id").map(ChannelId) else { return };
        let at = |key: &str| body.get(key).and_then(crate::model::moment_in);
        let nothing = ReadState { id, last_message_id: None, mention_count: 0, last_pin_timestamp: None };
        if name == "CHANNEL_PINS_ACK" {
            self.read_state.entry(id).or_insert(nothing).last_pin_timestamp = at("timestamp");
            return;
        }
        let Some(channel) = self.channels.get_mut(&id) else { return };
        let before = std::mem::replace(&mut channel.last_pin_timestamp, at("last_pin_timestamp"));
        // where the pins were never looked at, this is the first there is to say something about
        if channel.last_pin_timestamp > before {
            self.read_state.entry(id).or_insert(nothing).last_pin_timestamp.get_or_insert(before.unwrap_or(0));
        }
    }

    /// whether something was pinned since this account last looked at the pins there
    pub fn has_new_pins(&self, id: ChannelId) -> bool {
        let Some(channel) = self.channels.get(&id) else { return false };
        let seen = self.read_state.get(&id).and_then(|state| state.last_pin_timestamp);
        // what was pinned before the account came is not new to it
        let came = || channel.guild_id.and_then(|guild| self.joined.get(&guild)).map(|id| (id >> 22) as i64 + 1_420_070_400_000);
        channel.last_pin_timestamp.zip(seen.or_else(came)).is_some_and(|(newest, seen)| newest > seen)
    }

    fn apply_ack(&mut self, body: &Value) -> Result<(), Error> {
        if !about_a_channel(body, "ack_type") {
            return Ok(());
        }
        let channel_id = ChannelId::parse(
            body.get("channel_id").and_then(|v| v.as_str()).unwrap_or_default(),
        )?;
        let message_id = body
            .get("message_id")
            .and_then(|v| v.as_str())
            .map(MessageId::parse)
            .transpose()?;
        let entry = self.read_state.entry(channel_id).or_insert(ReadState {
            id: channel_id,
            last_message_id: None,
            mention_count: 0,
            last_pin_timestamp: None,
        });
        // marking a channel unread from another client goes back on purpose and says so. any
        // other marker behind this one is an old answer that took its time
        let back = body.get("manual").and_then(Value::as_bool) == Some(true);
        if !back && message_id.is_some() && message_id < entry.last_message_id {
            return Ok(());
        }
        if message_id.is_some() {
            entry.last_message_id = message_id;
        }
        // what was said while the answer was on its way has not been read by it
        let since = message_id.map_or(0, |read| {
            let held = self.messages.get(&channel_id).into_iter().flatten();
            held.filter(|message| message.id > read && self.calls_me(message)).count() as u32
        });
        let said = body.get("mention_count").and_then(Value::as_u64).map(|count| count as u32);
        if let Some(state) = self.read_state.get_mut(&channel_id) {
            state.mention_count = said.unwrap_or(since);
        }
        Ok(())
    }

}

/// whether a thread has ended
fn is_over(thread: &Channel) -> bool {
    let about = thread.thread_metadata.as_ref();
    about.and_then(|about| about.get("archived")).and_then(Value::as_bool) == Some(true)
}

/// the activities a presence comes with
fn activities_in(presence: &Value) -> Option<&[Value]> {
    presence.get("activities")?.as_array().map(Vec::as_slice)
}

/// one activity as a line to read, and whether it is in the person's own words
fn activity_line(raw: &Value) -> Option<(bool, String)> {
    let said = |key: &str| {
        let text: String = raw.get(key).and_then(Value::as_str).unwrap_or_default().replace(char::is_control, " ");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (name, details, state) = (said("name"), said("details"), said("state"));
    let kind = raw.get("type").and_then(Value::as_u64).unwrap_or(0);
    let with = |verb: &str, what: &str| (!what.is_empty()).then(|| format!("{verb} {what}"));
    let line = match kind {
        1 => with("streaming", if details.is_empty() { &name } else { &details }),
        // a song is what is listened to, and the program is only where
        2 if !details.is_empty() && !state.is_empty() => Some(format!("listening to {details} by {state}")),
        2 => with("listening to", if details.is_empty() { &name } else { &details }),
        3 => with("watching", &name),
        4 => {
            let emoji = raw.pointer("/emoji/name").and_then(Value::as_str).unwrap_or_default();
            // a server's own emoji is a picture, and only its name can be written
            let own = raw.pointer("/emoji/id").is_some_and(|id| !id.is_null());
            let emoji = match (own, state.is_empty()) {
                (true, false) => String::new(),
                (true, true) => format!(":{emoji}:"),
                _ => emoji.replace(char::is_control, ""),
            };
            Some(format!("{emoji} {state}").trim().to_owned()).filter(|line| !line.is_empty())
        }
        5 => with("competing in", &name),
        // where somebody hangs out in a call is said by the call
        6 => None,
        _ => with("playing", &name),
    };
    line.map(|line| (kind == 4, line))
}

/// a number discord wrote as a string
fn id_in(body: &Value, key: &str) -> Option<u64> {
    body.get(key)?.as_str()?.parse().ok()
}

/// leave out of a message what nothing reads once it is in the cache: who the sender is in
/// this server is asked of the members, and of what a reply answers only who and what is
fn slim(message: &mut Message) {
    message.open_up();
    message.member = None;
    if let Some(answered) = &mut message.referenced_message {
        answered.open_up();
        answered.member = None;
        answered.referenced_message = None;
        answered.embeds = Vec::new();
        answered.attachments = Vec::new();
        answered.mentions = Vec::new();
        answered.reactions = None;
    }
}

/// a cheap, read-only handle the interface holds
#[derive(Debug, Clone)]
pub struct CacheView {
    inner: Arc<RwLock<Cache>>,
}

impl CacheView {
    /// wrap a cache
    pub fn new(cache: Cache) -> Self {
        Self { inner: Arc::new(RwLock::new(cache)) }
    }

    /// run a closure against the cache under a read lock
    pub fn read<T>(&self, f: impl FnOnce(&Cache) -> T) -> T {
        let guard = self.inner.read().expect("cache lock poisoned");
        f(&guard)
    }

    /// the same cache, for the one writer
    pub fn writer(&self) -> Arc<RwLock<Cache>> {
        Arc::clone(&self.inner)
    }
}

/// whether a read marker is a channel's. the events of a server and its welcome have markers
/// too, under the number of the server, which its first channel can have as well
fn about_a_channel(marker: &Value, kind: &str) -> bool {
    marker.get(kind).and_then(Value::as_u64).unwrap_or(0) == 0
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_server_that_asks_questions_is_owed_until_they_are_answered() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let guild = GuildId(10);
        // nothing is owed until the questions have been asked for: a server nobody has asked
        // about must not hold anybody at a screen with nothing on it
        assert!(!cache.owes_onboarding(guild));
        cache.keep_onboarding(guild, &json!({ "prompts": [
            { "id": "1", "title": "what do you do", "type": 0, "required": true, "options": [
                { "id": "10", "title": "make things", "role_ids": ["31"], "channel_ids": ["11"] },
                { "id": "11", "title": "break things" } ] },
            { "id": "2", "title": "nothing to pick", "options": [] } ] }));
        let prompts = cache.onboarding(guild).expect("the questions");
        assert_eq!(prompts.len(), 1, "a question with nothing to pick is not a question");
        assert!(prompts[0].required && !prompts[0].dropdown);
        assert_eq!(prompts[0].options[0].roles, [31]);
        assert_eq!(prompts[0].options[0].channels, [ChannelId(11)]);
        assert!(cache.owes_onboarding(guild), "the member has not answered");
        assert_eq!(cache.barred(guild, 1_000_000), Some(crate::Barred::Onboarding));
        // and the flag discord sets when they have is the one that lifts it
        cache
            .apply("GUILD_MEMBER_UPDATE", &json!({ "guild_id": "10", "user": { "id": "1", "username": "aarav" }, "flags": 2 }))
            .unwrap();
        assert!(!cache.owes_onboarding(guild), "answered, so nothing is owed");
    }

    use super::*;
    use serde_json::json;

    fn message_json(id: u64, channel: u64, content: &str) -> Value {
        json!({
            "id": id.to_string(),
            "channel_id": channel.to_string(),
            "author": { "id": "9", "username": "aarav" },
            "content": content,
            "timestamp": "2026-12-20T17:00:00+00:00"
        })
    }

    #[test]
    fn a_reaction_comes_and_goes_and_yours_is_counted_once() {
        let mut cache = Cache::new();
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })).expect("ready");
        cache.apply("MESSAGE_CREATE", &message_json(700, 200, "hello")).expect("a message");
        let by = |user: u64, emoji: Value| {
            json!({ "channel_id": "200", "message_id": "700", "user_id": user.to_string(), "emoji": emoji })
        };
        let cat = json!({ "id": "5", "name": "cat" });
        let up = json!({ "id": null, "name": "\u{1f44d}" });
        let said = |cache: &Cache| {
            let list = cache.messages(ChannelId(200), 10);
            let reactions = list[0].reactions.clone().unwrap_or_default();
            reactions.iter().map(|r| (r.emoji.reaction_text(), r.count, r.me)).collect::<Vec<_>>()
        };
        for body in [by(2, cat.clone()), by(1, cat.clone()), by(1, cat.clone()), by(2, up.clone())] {
            cache.apply("MESSAGE_REACTION_ADD", &body).expect("added");
        }
        assert_eq!(said(&cache), [("cat:5".to_owned(), 2, true), ("\u{1f44d}".to_owned(), 1, false)]);
        cache.apply("MESSAGE_REACTION_REMOVE", &by(1, cat.clone())).expect("removed");
        cache.apply("MESSAGE_REACTION_REMOVE", &by(2, up)).expect("removed");
        assert_eq!(said(&cache), [("cat:5".to_owned(), 1, false)]);
        cache.apply("MESSAGE_REACTION_REMOVE_ALL", &json!({ "channel_id": "200", "message_id": "700" })).expect("cleared");
        assert!(said(&cache).is_empty());
        cache.apply("MESSAGE_DELETE_BULK", &json!({ "channel_id": "200", "ids": ["700"] })).expect("gone");
        assert!(cache.messages(ChannelId(200), 10).is_empty());
    }

    #[test]
    fn a_pin_arrives_as_an_update_to_the_message() {
        let mut cache = Cache::new();
        cache
            .apply(
                "MESSAGE_CREATE",
                &json!({
                    "id": "700",
                    "channel_id": "200",
                    "author": { "id": "9", "username": "agneya" },
                    "content": "keep this one",
                    "timestamp": "2026-12-22T17:00:00+00:00",
                    "pinned": false
                }),
            )
            .expect("a message");
        let before = cache.messages(ChannelId(200), 10);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].pinned, Some(false));

        // somebody pins it: discord says so with an update, not a new message
        cache
            .apply(
                "MESSAGE_UPDATE",
                &json!({ "id": "700", "channel_id": "200", "pinned": true }),
            )
            .expect("a pin");
        let after = cache.messages(ChannelId(200), 10);
        assert_eq!(after.len(), 1, "the update does not make a second message");
        assert_eq!(after[0].pinned, Some(true));
    }

    #[test]
    fn the_cache_separates_friends_from_requests_and_blocks() {
        let mut cache = Cache::new();
        for (id, kind) in [("1", 1), ("2", 3), ("3", 2)] {
            cache
                .apply(
                    "RELATIONSHIP_ADD",
                    &json!({ "id": id, "type": kind, "user": { "id": id, "username": "someone" } }),
                )
                .expect("a relationship");
        }
        assert_eq!(cache.friends().len(), 1, "one friend");
        assert_eq!(cache.pending_requests().len(), 1, "one request waiting on you");
        assert!(cache.is_blocked(UserId(3)), "the blocked one is blocked");
        assert!(!cache.is_blocked(UserId(1)), "a friend is not blocked");
    }

    #[test]
    fn a_friend_request_arrives_and_is_kept_until_it_is_removed() {
        let mut cache = Cache::new();
        cache
            .apply(
                "RELATIONSHIP_ADD",
                &json!({
                    "id": "9",
                    "type": 3,
                    "user": { "id": "9", "username": "agneya" }
                }),
            )
            .expect("a request");
        let rows = cache.relationships();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_request(), "type 3 is a request from them");
        assert!(!rows[0].is_friend());
        assert_eq!(cache.user(UserId(9)).expect("the person").username, "agneya");

        // accepting it comes back as the same row with the friend number, not a second row
        cache
            .apply(
                "RELATIONSHIP_UPDATE",
                &json!({ "id": "9", "type": 1, "nickname": null, "user_ignored": false }),
            )
            .expect("an accept");
        let rows = cache.relationships();
        assert_eq!(rows.len(), 1, "the update replaces the request");
        assert!(rows[0].is_friend());
        assert_eq!(rows[0].user.as_ref().map(|user| user.username.as_str()), Some("agneya"), "an update has no name in it");

        // ignored is still a friend, and is not heard
        cache.apply("RELATIONSHIP_UPDATE", &json!({ "id": "9", "type": 1, "user_ignored": true })).expect("ignored");
        assert!(cache.is_unheard(UserId(9)) && !cache.is_blocked(UserId(9)));

        // removing it takes the row away
        cache
            .apply("RELATIONSHIP_REMOVE", &json!({ "id": "9" }))
            .expect("a removal");
        assert!(cache.relationships().is_empty());
    }

    #[test]
    fn your_own_name_changing_elsewhere_reaches_the_cache() {
        let mut cache = Cache::new();
        cache
            .apply(
                "READY",
                &json!({
                    "user": { "id": "7", "username": "aarav", "global_name": "aarav" },
                    "guilds": [],
                    "relationships": [],
                }),
            )
            .expect("ready");
        assert_eq!(
            cache.me().map(|me| me.display_name().to_owned()),
            Some("aarav".to_owned())
        );

        // the same account, renamed somewhere that is not here
        cache
            .apply(
                "USER_UPDATE",
                &json!({ "id": "7", "username": "aarav", "global_name": "not aarav" }),
            )
            .expect("an update");
        assert_eq!(
            cache.me().map(|me| me.display_name().to_owned()),
            Some("not aarav".to_owned()),
            "the account the interface draws as you follows the change"
        );

        // somebody else changing is not you
        cache
            .apply(
                "USER_UPDATE",
                &json!({ "id": "8", "username": "agneya", "global_name": "agneya" }),
            )
            .expect("an update");
        assert_eq!(
            cache.me().map(|me| me.display_name().to_owned()),
            Some("not aarav".to_owned())
        );
    }

    #[test]
    fn a_group_dm_gains_and_loses_the_people_it_is_told_about() {
        let mut cache = Cache::new();
        cache
            .apply(
                "CHANNEL_CREATE",
                &json!({
                    "id": "300",
                    "type": 3,
                    "recipients": [
                        { "id": "1", "username": "aarav" },
                        { "id": "2", "username": "agneya" },
                    ],
                }),
            )
            .expect("a group");

        let names = |cache: &Cache| -> Vec<String> {
            cache
                .channel(ChannelId(300))
                .and_then(|channel| channel.recipients.as_ref())
                .map(|people| people.iter().map(|person| person.username.clone()).collect())
                .unwrap_or_default()
        };
        assert_eq!(names(&cache), ["aarav", "agneya"]);

        // somebody joins
        cache
            .apply(
                "CHANNEL_RECIPIENT_ADD",
                &json!({ "channel_id": "300", "user": { "id": "3", "username": "jo" } }),
            )
            .expect("a join");
        assert_eq!(names(&cache), ["aarav", "agneya", "jo"]);
        assert!(
            cache.user(UserId(3)).is_some(),
            "the person who joined is known by name afterwards"
        );

        // the same join said twice is still one person
        cache
            .apply(
                "CHANNEL_RECIPIENT_ADD",
                &json!({ "channel_id": "300", "user": { "id": "3", "username": "jo" } }),
            )
            .expect("a join");
        assert_eq!(names(&cache), ["aarav", "agneya", "jo"]);

        // and somebody leaves
        cache
            .apply(
                "CHANNEL_RECIPIENT_REMOVE",
                &json!({ "channel_id": "300", "user": { "id": "2", "username": "agneya" } }),
            )
            .expect("a leave");
        assert_eq!(names(&cache), ["aarav", "jo"]);

        // a channel that is not cached is not invented by a join
        cache
            .apply(
                "CHANNEL_RECIPIENT_ADD",
                &json!({ "channel_id": "999", "user": { "id": "4", "username": "sam" } }),
            )
            .expect("a join");
        assert!(cache.channel(ChannelId(999)).is_none());
    }

    #[test]
    fn a_thread_that_arrives_is_a_channel_with_a_parent() {
        let mut cache = Cache::new();
        // a thread arrives as its own channel body, with the channel it hangs off named
        cache
            .apply(
                "THREAD_CREATE",
                &json!({
                    "id": "900000000000000021",
                    "guild_id": "100",
                    "parent_id": "200",
                    "name": "the switch again",
                    "type": 11
                }),
            )
            .expect("a thread event");
        let thread = cache
            .channel(ChannelId(900000000000000021))
            .expect("the thread is in the cache");
        assert_eq!(thread.parent_id, Some(ChannelId(200)));
        assert_eq!(thread.display_name(), "the switch again");

        // and one that is archived leaves rather than staying as a channel nobody can
        // read any more
        cache
            .apply(
                "THREAD_DELETE",
                &json!({ "id": "900000000000000021", "guild_id": "100" }),
            )
            .expect("an archived thread");
        assert!(cache.channel(ChannelId(900000000000000021)).is_none());
    }

    #[test]
    fn a_typing_line_goes_when_the_clock_runs_out() {
        let mut cache = Cache::new();
        let channel = ChannelId(200);
        // a typing event is a moment, and nothing arrives when the person stops, so an
        // entry older than the window is not somebody typing
        cache.typing.entry(channel).or_default().push(TypingEntry {
            user: UserId(1),
            name: "agneya".to_owned(),
            since: std::time::Instant::now() - TYPING_WINDOW - std::time::Duration::from_secs(1),
        });
        assert!(cache.typing(channel).is_empty(), "an old line is left out");

        // a fresh one is shown
        cache.typing.entry(channel).or_default().push(TypingEntry {
            user: UserId(2),
            name: "aarav".to_owned(),
            since: std::time::Instant::now(),
        });
        let shown = cache.typing(channel);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(shown[0].name, "aarav");

        // and a start event stamps the moment it arrived, which is what the window is
        // measured from
        let mut cache = Cache::new();
        cache
            .apply("TYPING_START", &json!({ "channel_id": "200", "user_id": "3" }))
            .expect("a typing event");
        let shown = cache.typing(channel);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].since.elapsed() < TYPING_WINDOW, "stamped now");
    }

    #[test]
    fn a_conversation_that_was_closed_while_nobody_listened_is_gone_after_the_next_ready() {
        let mut cache = Cache::new();
        let dm = |id: &str| json!({ "id": id, "type": 1, "recipients": [{ "id": "9", "username": "wren" }] });
        let home = json!({ "id": "10", "name": "home", "channels": [{ "id": "11", "type": 0 }] });
        let ready = |open: Value| json!({ "user": { "id": "1", "username": "me" }, "guilds": [home], "private_channels": open });
        cache.apply("READY", &ready(json!([dm("70"), dm("71")]))).unwrap();
        cache.apply("READY", &ready(json!([dm("71")]))).unwrap();
        assert!(cache.channel(ChannelId(70)).is_none(), "it was closed on the phone");
        assert!(cache.channel(ChannelId(71)).is_some() && cache.channel(ChannelId(11)).is_some());
        // one that says nothing about them is not one that says there are none
        let quiet = json!({ "user": { "id": "1", "username": "me" }, "guilds": [] });
        cache.apply("READY", &quiet).unwrap();
        assert!(cache.channel(ChannelId(71)).is_some());
    }

    #[test]
    fn a_stream_or_a_camera_is_kept_with_the_person_sharing_it() {
        let mut cache = Cache::default();
        cache
            .apply(
                "VOICE_STATE_UPDATE",
                &json!({
                    "guild_id": "1", "user_id": "2", "channel_id": "500",
                    "self_mute": false, "self_deaf": false,
                    "self_stream": true, "self_video": false
                }),
            )
            .expect("the voice state is kept");
        let rooms = cache.voice_rooms(GuildId(1));
        let person = &rooms[0].1[0];
        assert!(person.stream, "the stream is kept with the person sharing it");
        assert!(!person.video);
        assert!(!person.muted);
    }

    #[test]
    fn voice_states_are_kept_channel_by_channel_and_let_go_when_people_leave() {
        let mut cache = Cache::new();
        cache
            .apply(
                "GUILD_CREATE",
                &json!({
                    "id": "100",
                    "name": "hack club",
                    "voice_states": [
                        { "user_id": "1", "channel_id": "500", "self_mute": true },
                        { "user_id": "2", "channel_id": "500", "mute": true, "deaf": null },
                        { "user_id": "3", "channel_id": "501" },
                        // a state with no channel is somebody not in voice, and the guild
                        // create sends those too
                        { "user_id": "4", "channel_id": null }
                    ]
                }),
            )
            .expect("a guild");

        let rooms = cache.voice_rooms(GuildId(100));
        assert_eq!(rooms.len(), 2, "{rooms:?}");
        assert_eq!(rooms[0].0, ChannelId(500));
        assert_eq!(rooms[0].1.len(), 2, "{:?}", rooms[0].1);
        assert!(rooms[0].1.iter().any(|person| person.user == UserId(1) && person.muted));
        assert_eq!(rooms[1].0, ChannelId(501));
        // a moderator's mute is one as well, and is not theirs to lift
        assert!(rooms[0].1.iter().any(|person| person.user == UserId(2) && person.muted && !person.deaf));
        let there = cache.in_call(ChannelId(500));
        let hushed = there.iter().find(|member| member.user_id == "2").unwrap();
        assert!(hushed.hush.mute && !hushed.self_mute);
        let stage = json!({ "guild_id": "100", "user_id": "3", "channel_id": "501", "suppress": true });
        cache.apply("VOICE_STATE_UPDATE", &stage).expect("the audience of a stage");
        assert!(cache.in_call(ChannelId(501))[0].hush.silent());

        // somebody moves from one channel to the other
        cache
            .apply(
                "VOICE_STATE_UPDATE",
                &json!({ "guild_id": "100", "user_id": "1", "channel_id": "501" }),
            )
            .expect("a move");
        let rooms = cache.voice_rooms(GuildId(100));
        assert_eq!(rooms[0].0, ChannelId(500));
        assert_eq!(rooms[0].1.len(), 1, "the person who moved is not in two rooms");
        assert_eq!(rooms[1].0, ChannelId(501));
        assert_eq!(rooms[1].1.len(), 2);

        // and somebody leaving voice is gone from both
        cache
            .apply(
                "VOICE_STATE_UPDATE",
                &json!({ "guild_id": "100", "user_id": "2", "channel_id": null }),
            )
            .expect("a leave");
        // an empty room is not in the list at all: the list carries rooms with people
        let rooms = cache.voice_rooms(GuildId(100));
        assert_eq!(rooms.len(), 1, "{rooms:?}");
        // a call between people is not in a server, and is not an error either
        let call = json!({ "guild_id": null, "user_id": "2", "channel_id": "700" });
        cache.apply("VOICE_STATE_UPDATE", &call).expect("a call");
        assert_eq!(cache.in_call(ChannelId(700)).len(), 1);

        // it rings until it is answered here or anywhere else, and is over when nobody is left
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "100" }] })).unwrap();
        let call = json!({ "channel_id": "700", "ringing": ["1"], "voice_states": [{ "user_id": "2", "session_id": "s" }] });
        cache.apply("CALL_CREATE", &call).unwrap();
        assert!(cache.rings(ChannelId(700)));
        assert_eq!(cache.in_call(ChannelId(700)).len(), 1);
        cache.apply("CALL_UPDATE", &json!({ "channel_id": "700", "ringing": [] })).unwrap();
        assert!(!cache.rings(ChannelId(700)));
        assert_eq!(cache.calls().collect::<Vec<_>>(), [ChannelId(700)]);
        // the machine it is on went away, and the call comes back on another
        cache.apply("CALL_DELETE", &json!({ "channel_id": "700", "unavailable": true })).unwrap();
        assert!(cache.calls().next().is_some());
        cache.apply("CALL_DELETE", &json!({ "channel_id": "700" })).unwrap();
        assert!(cache.calls().next().is_none() && cache.in_call(ChannelId(700)).is_empty());
        let _ = cache.voice_rooms(GuildId(100));
        assert_eq!(rooms[0].0, ChannelId(501));
        assert_eq!(rooms[0].1.len(), 2);
        // another guild's states are not in this guild's rooms
        assert!(cache.voice_rooms(GuildId(999)).is_empty());
    }

    #[test]
    fn ready_fills_the_account_and_the_guilds() {
        let mut cache = Cache::new();
        let ready = json!({
            "user": { "id": "1", "username": "aarav" },
            "guilds": [{
                "id": "100",
                "name": "hack club",
                "channels": [
                    { "id": "200", "type": 0, "guild_id": "100", "name": "general", "position": 1 }
                ]
            }],
            "read_state": []
        });
        cache.apply("READY", &ready).unwrap();
        assert_eq!(cache.me().unwrap().username, "aarav");
        assert_eq!(cache.guilds().len(), 1);
        assert_eq!(cache.channels(GuildId(100)).len(), 1);
    }

    /// a server the way discord sends one: ids as strings, and channels that do not say where
    fn server(id: &str, channels: Value, roles: Value) -> Value {
        json!({
            "id": id, "name": "somewhere", "owner_id": "77", "channels": channels, "roles": roles,
            "members": [{ "user": { "id": "1", "username": "me" }, "roles": ["31"] }],
            "presences": [{ "user": { "id": "9" }, "status": "idle", "activities": [] }],
            "emojis": [{ "id": 5.5 }], "threads": [], "member_count": null
        })
    }

    fn ready(guilds: Value) -> Cache {
        let mut cache = Cache::new();
        cache
            .apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": guilds,
                "read_state": { "entries": [{ "id": "11", "last_message_id": 0, "mention_count": 2 }] } }))
            .unwrap();
        cache
    }

    #[test]
    fn every_server_loads_the_way_discord_really_sends_them() {
        let rules = json!([{ "id": "31", "type": 0, "allow": "1024", "deny": "0" }]);
        let cache = ready(json!([
            { "id": "5", "unavailable": true },
            { "id": "6", "name": null, "channels": "nonsense" },
            server("10", json!([{ "id": "11", "type": 0, "name": "general", "permission_overwrites": rules }]), json!([])),
            { "id": "20", "properties": { "name": "boxed" }, "channels": [{ "id": "21", "type": 0 }] },
        ]));
        let names: Vec<&str> = cache.guilds().iter().map(|guild| guild.name.as_str()).collect();
        assert_eq!(names, ["somewhere", "boxed"]);
        assert_eq!((cache.channels(GuildId(10)).len(), cache.channels(GuildId(20)).len()), (1, 1));
        assert_eq!(cache.presences.get(&(GuildId(10), UserId(9))), Some(&"idle"));
        assert_eq!(cache.guild_summary(GuildId(10)).mentions, 2);
    }

    #[test]
    fn a_channel_this_account_may_not_look_into_is_not_listed() {
        let roles = |everyone: &str, mine: &str| {
            json!([{ "id": "10", "name": "@everyone", "permissions": everyone },
                   { "id": "31", "name": "mine", "permissions": mine.parse::<u64>().unwrap() }])
        };
        let shut = |more: Value| {
            let mut rules = vec![json!({ "id": "10", "type": 0, "allow": "0", "deny": "1024" })];
            rules.extend(more.as_array().unwrap().iter().cloned());
            rules
        };
        let channels = json!([
            { "id": "11", "type": 0, "position": 1 },
            // as numbers, which is how discord's older versions write them
            { "id": "12", "type": 0, "position": 2, "permission_overwrites": [{ "id": "10", "type": 0, "allow": 0, "deny": 1024 }] },
            { "id": "13", "type": 0, "position": 3, "permission_overwrites": shut(json!([{ "id": "31", "type": 0, "allow": "1024", "deny": "0" }])) },
            { "id": "14", "type": 0, "position": 4, "permission_overwrites": shut(json!([{ "id": "1", "type": 1, "allow": "1024", "deny": "0" }])) },
            { "id": "15", "type": 11, "position": 5, "parent_id": "12" },
        ]);
        let seen = |cache: &Cache| cache.channels(GuildId(10)).iter().map(|c| c.id.0).collect::<Vec<_>>();
        let mut cache = ready(json!([server("10", channels.clone(), roles("1024", "0"))]));
        assert_eq!(seen(&cache), [11, 13, 14]);
        // losing the role closes what it opened, and an administrator sees everything
        cache.apply("GUILD_MEMBER_UPDATE", &json!({ "guild_id": "10", "user": { "id": "1", "username": "me" }, "roles": [] })).unwrap();
        assert_eq!(seen(&cache), [11, 14]);
        assert_eq!(seen(&ready(json!([server("10", channels, roles("1024", "8"))]))), [11, 12, 13, 14, 15]);
    }

    #[test]
    fn channels_come_in_the_order_discord_draws_them() {
        let cache = ready(json!([server("10", json!([
            { "id": "20", "type": 4, "name": "talk", "position": 1 },
            { "id": "30", "type": 4, "name": "words", "position": 0 },
            { "id": "40", "type": 4, "name": "nothing in it", "position": 2 },
            // voice counts its positions apart from text, so both have a 0
            { "id": "21", "type": 2, "parent_id": "20", "position": 0 },
            { "id": "22", "type": 0, "parent_id": "20", "position": 5 },
            { "id": "31", "type": 2, "parent_id": "30", "position": 0 },
            { "id": "32", "type": 0, "parent_id": "30", "position": 1 },
            { "id": "33", "type": 5, "parent_id": "30", "position": 0 },
            { "id": "11", "type": 2, "position": 0 },
            { "id": "12", "type": 0, "position": 9 },
        ]), json!([]))]));
        let ids: Vec<u64> = cache.channels(GuildId(10)).iter().map(|c| c.id.0).collect();
        assert_eq!(ids, [12, 11, 30, 33, 32, 31, 20, 22, 21]);
    }

    #[test]
    fn a_thread_that_ended_while_nobody_was_told_is_not_going_on_any_more() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }, { "id": "12", "type": 0 }]), json!([]))]));
        let thread = |id: &str, parent: &str| json!({ "id": id, "guild_id": "10", "parent_id": parent,
            "type": 11, "name": "t", "thread_metadata": { "archived": false, "locked": true } });
        for (id, parent) in [("30", "11"), ("31", "11"), ("32", "12")] {
            cache.apply("THREAD_CREATE", &thread(id, parent)).unwrap();
        }
        let going = |cache: &Cache| cache.threads(GuildId(10)).iter().map(|thread| thread.id.0).collect::<Vec<_>>();
        // a list that does not say what it is about takes nothing away
        let mut list = json!({ "guild_id": "10", "threads": [thread("30", "11")] });
        cache.apply("THREAD_LIST_SYNC", &list).unwrap();
        assert_eq!(going(&cache), [32, 31, 30]);
        // one about a channel is all there is in that channel, and says nothing of the others
        list["channel_ids"] = json!(["11"]);
        cache.apply("THREAD_LIST_SYNC", &list).unwrap();
        assert_eq!(going(&cache), [32, 30]);
        let old = cache.channel(ChannelId(31)).unwrap().thread_metadata.clone().unwrap();
        assert_eq!(old, json!({ "archived": true, "locked": true }), "it can still be read");
    }

    #[test]
    fn only_a_thread_this_account_is_in_makes_a_server_unread() {
        let mut home = server("10", json!([
            { "id": "20", "type": 4 },
            { "id": "11", "type": 0, "parent_id": "20" },
        ]), json!([]));
        let thread = |id: &str| json!({ "id": id, "guild_id": "10", "parent_id": "11", "type": 11,
            "name": "t", "last_message_id": "500", "owner_id": "9" });
        home["threads"] = json!([thread("30")]);
        let mut cache = ready(json!([home]));
        let unread = |cache: &Cache| [30, 31, 32].map(|id| cache.is_unread(ChannelId(id)));
        let mut tell = |name: &str, body: Value| {
            cache.apply(name, &body).unwrap();
            (unread(&cache), cache.guild_summary(GuildId(10)).unread_channels, cache.to_read(GuildId(10)).len())
        };
        // somebody else's thread is heard of and is nothing to read
        assert_eq!(tell("THREAD_CREATE", thread("31")), ([true, false, false], 1, 1));
        // its own is
        let mut own = thread("32");
        own["owner_id"] = json!("1");
        assert_eq!(tell("THREAD_CREATE", own), ([true, false, true], 2, 2));
        // others going in change nothing, and going in does
        let into = |who: &str| json!({ "id": "31", "guild_id": "10", "added_members": [{ "id": "31", "user_id": who }] });
        assert_eq!(tell("THREAD_MEMBERS_UPDATE", into("9")).0, [true, false, true]);
        assert_eq!(tell("THREAD_MEMBERS_UPDATE", into("1")).0, [true, true, true]);
        // a change to the thread does not say who is in it, and nobody leaves by it
        assert_eq!(tell("THREAD_UPDATE", thread("31")).0, [true, true, true]);
        let out = json!({ "id": "30", "guild_id": "10", "removed_member_ids": ["1"] });
        assert_eq!(tell("THREAD_MEMBERS_UPDATE", out).0, [false, true, true]);
        // a thread can be muted by itself
        let hush = json!({ "id": "31", "guild_id": "10", "user_id": "1", "muted": true });
        assert_eq!(tell("THREAD_MEMBER_UPDATE", hush).0, [false, false, true]);
        // and the list of a channel's threads says which of them it is in
        let list = json!({ "guild_id": "10", "threads": [thread("30")], "members": [{ "id": "30", "user_id": "1" }] });
        assert_eq!(tell("THREAD_LIST_SYNC", list).0, [true, false, true]);
        // one that ended is not
        let mut over = thread("30");
        over["thread_metadata"] = json!({ "archived": true });
        assert_eq!(tell("THREAD_UPDATE", over).0, [false, false, true]);
        assert_eq!(tell("THREAD_UPDATE", thread("30")).0, [true, false, true]);
        // a category that is muted covers the threads of the channels in it
        let quiet = json!({ "guild_id": "10", "channel_overrides": [{ "channel_id": "20", "muted": true }] });
        assert_eq!(tell("USER_GUILD_SETTINGS_UPDATE", quiet).0, [false, false, false]);
    }

    #[test]
    fn what_is_muted_or_older_than_joining_is_not_unread() {
        let mut home = server("10", json!([
            { "id": "11", "type": 0, "last_message_id": "1300000000000000000" },
            { "id": "12", "type": 0, "last_message_id": "1300000000000000000" },
            { "id": "13", "type": 0, "last_message_id": "900000000000000000" },
        ]), json!([]));
        home["members"][0]["joined_at"] = json!("2023-01-01T00:00:00+00:00");
        let mut cache = ready(json!([home]));
        let unread = |cache: &Cache| [11, 12, 13].map(|id| cache.is_unread(ChannelId(id)));
        assert_eq!(unread(&cache), [true, true, false]);
        let quiet = |all: bool, one: bool| json!({ "guild_id": "10", "muted": all,
            "channel_overrides": [{ "channel_id": "12", "muted": one }] });
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &quiet(false, true)).unwrap();
        assert_eq!(unread(&cache), [true, false, false]);
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &quiet(true, false)).unwrap();
        assert_eq!(unread(&cache), [false, false, false]);
    }

    #[test]
    fn a_mute_for_an_hour_ends_after_the_hour() {
        let mut home = server("10", json!([
            { "id": "11", "type": 0, "last_message_id": "1300000000000000000" },
        ]), json!([]));
        home["members"][0]["joined_at"] = json!("2023-01-01T00:00:00+00:00");
        let mut cache = ready(json!([home]));
        let mut muted_until = |end: Value| {
            let body = json!({ "guild_id": "10", "muted": true,
                "mute_config": { "selected_time_window": 3600, "end_time": end } });
            cache.apply("USER_GUILD_SETTINGS_UPDATE", &body).unwrap();
            !cache.is_unread(ChannelId(11))
        };
        // discord never says a mute has run out: it leaves the flag on and the end in the past
        assert!(!muted_until(json!("2024-01-01T00:00:00+00:00")), "that hour was over long ago");
        assert!(muted_until(json!("2124-01-01T00:00:00+00:00")), "this one has not ended");
        assert!(muted_until(Value::Null), "and this one lasts until it is undone");
    }

    #[test]
    fn what_is_read_of_a_server_is_not_what_is_read_of_its_first_channel() {
        // the first channel of an old server has the number the server has
        let mut cache = Cache::new();
        let general = json!({ "id": "100", "type": 0, "guild_id": "100", "last_message_id": "900" });
        let ready = json!({ "user": { "id": "1", "username": "me" },
            "guilds": [{ "id": "100", "name": "old", "channels": [general] }],
            "read_state": { "entries": [
                { "id": "100", "last_message_id": "900", "mention_count": 3 },
                { "id": "100", "read_state_type": 1, "last_acked_id": "5", "badge_count": 0 },
                { "id": "100", "read_state_type": 4, "last_acked_id": "0", "badge_count": 0 },
            ] } });
        cache.apply("READY", &ready).unwrap();
        let held = |cache: &Cache| cache.read_state(ChannelId(100)).map(|state| (state.last_message_id, state.mention_count));
        let read = Some((Some(MessageId(900)), 3));
        assert_eq!(held(&cache), read);
        assert!(!cache.is_unread(ChannelId(100)));
        // and looking at the events of the server does not read the channel either
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "100", "message_id": "950", "ack_type": 1 })).unwrap();
        assert_eq!(held(&cache), read);
    }

    #[test]
    fn a_channel_that_is_deleted_takes_its_threads_with_it() {
        let mut cache = Cache::new();
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })).unwrap();
        let home = json!({ "id": "10", "name": "home", "channels": [{ "id": "12", "type": 0 }, { "id": "13", "type": 0 }],
            "members": [{ "user": { "id": "1", "username": "me" }, "joined_at": "2020-01-01T00:00:00+00:00", "roles": [] }] });
        cache.apply("GUILD_CREATE", &home).unwrap();
        for (thread, parent) in [("50", "12"), ("51", "13")] {
            let made = json!({ "id": thread, "type": 11, "guild_id": "10", "parent_id": parent, "name": "plans",
                "last_message_id": "900000000000000000", "member": { "id": thread, "user_id": "1", "flags": 0 } });
            cache.apply("THREAD_CREATE", &made).unwrap();
        }
        let waiting = |cache: &Cache| cache.guild_summary(GuildId(10)).unread_channels;
        assert_eq!(waiting(&cache), 2);
        // discord says it of the channel and of nothing under it
        cache.apply("CHANNEL_DELETE", &json!({ "id": "12", "type": 0, "guild_id": "10" })).unwrap();
        assert_eq!(waiting(&cache), 1, "a thread nobody can open keeps the server unread for good");
        assert!(cache.channel(ChannelId(50)).is_none() && cache.channel(ChannelId(51)).is_some());
        // a category that goes leaves its channels where they are
        cache.apply("CHANNEL_DELETE", &json!({ "id": "9", "type": 4, "guild_id": "10" })).unwrap();
        assert!(cache.channel(ChannelId(13)).is_some());
    }

    #[test]
    fn a_pin_is_new_until_the_pins_are_looked_at() {
        let mut cache = Cache::new();
        let here = ChannelId(12);
        let day = |day: u32| format!("2026-03-{day:02}T00:00:00+00:00");
        let mut home = json!({ "id": "10", "name": "home", "channels": [{ "id": "12", "type": 0, "last_pin_timestamp": day(2) }],
            "members": [{ "user": { "id": "1", "username": "me" }, "joined_at": day(5), "roles": [] }] });
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })).unwrap();
        cache.apply("GUILD_CREATE", &home).unwrap();
        assert!(!cache.has_new_pins(here), "it was there before the account was");
        home["channels"][0]["last_pin_timestamp"] = json!(day(6));
        cache.apply("GUILD_CREATE", &home).unwrap();
        assert!(cache.has_new_pins(here));
        cache.apply("CHANNEL_PINS_ACK", &json!({ "channel_id": "12", "timestamp": day(6) })).unwrap();
        assert!(!cache.has_new_pins(here));
        cache.apply("CHANNEL_PINS_UPDATE", &json!({ "channel_id": "12", "last_pin_timestamp": day(7) })).unwrap();
        // a channel that is renamed has the same pins
        cache.apply("CHANNEL_UPDATE", &json!({ "id": "12", "type": 0, "guild_id": "10", "name": "new" })).unwrap();
        assert!(cache.has_new_pins(here));

        // a conversation has no day this account came to it
        cache.apply("CHANNEL_CREATE", &json!({ "id": "70", "type": 1, "last_pin_timestamp": day(1) })).unwrap();
        assert!(!cache.has_new_pins(ChannelId(70)));
        cache.apply("CHANNEL_PINS_UPDATE", &json!({ "channel_id": "70", "last_pin_timestamp": day(8) })).unwrap();
        assert!(cache.has_new_pins(ChannelId(70)));
        // the last of them let go leaves nothing to look at
        cache.apply("CHANNEL_PINS_UPDATE", &json!({ "channel_id": "70", "last_pin_timestamp": null })).unwrap();
        assert!(!cache.has_new_pins(ChannelId(70)));
    }

    #[test]
    fn the_snapshot_that_follows_ready_reaches_the_read_state() {
        let mut home = server("10", json!([
            { "id": "11", "type": 0, "last_message_id": "1300000000000000000" },
            { "id": "12", "type": 0, "last_message_id": "1300000000000000000" },
        ]), json!([]));
        home["members"][0]["joined_at"] = json!("2023-01-01T00:00:00+00:00");
        let mut cache = ready(json!([home]));
        let unread = |cache: &Cache| [11, 12].map(|id| cache.is_unread(ChannelId(id)));
        assert_eq!(unread(&cache), [true, true], "nothing has been read yet");

        // the second frame carries what the first was too big to hold: how far this
        // account has read in 11, and that it has muted the server
        cache
            .apply(
                "READY_SUPPLEMENTAL",
                &json!({
                    "read_state": { "entries": [
                        { "id": "11", "last_message_id": "1300000000000000000", "mention_count": 0 }
                    ] },
                    "user_guild_settings": { "entries": [ { "guild_id": "10", "muted": true } ] },
                }),
            )
            .expect("the snapshot");
        assert_eq!(
            cache.read_state(ChannelId(11)).map(|state| state.last_message_id),
            Some(Some(MessageId(1300000000000000000)))
        );
        assert_eq!(unread(&cache), [false, false], "the read state and the mute landed");
    }

    #[test]
    fn a_server_muted_from_another_client_goes_quiet_here() {
        let mut home = server("10", json!([
            { "id": "11", "type": 0, "last_message_id": "1300000000000000000" },
        ]), json!([]));
        home["members"][0]["joined_at"] = json!("2023-01-01T00:00:00+00:00");
        let mut cache = ready(json!([home]));
        assert!(cache.is_unread(ChannelId(11)));

        // the phone mutes the server, and this is the dispatch that says so
        cache
            .apply(
                "NOTIFICATION_SETTINGS_UPDATE",
                &json!({ "guild_id": "10", "muted": true, "message_notifications": 2 }),
            )
            .expect("the settings");
        assert!(!cache.is_unread(ChannelId(11)), "the mute landed");

        // and unmuting is the same dispatch with the flag the other way
        cache
            .apply(
                "NOTIFICATION_SETTINGS_UPDATE",
                &json!({ "guild_id": "10", "muted": false, "message_notifications": 0 }),
            )
            .expect("the settings");
        assert!(cache.is_unread(ChannelId(11)), "the unmute landed too");
    }

    #[test]
    fn no_message_that_says_something_is_blank() {
        let mut cache = Cache::new();
        let mut tell = |id: u64, more: Value| {
            let mut body = message_json(id, 7, "");
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
            cache.message(ChannelId(7), MessageId(id)).unwrap().clone()
        };
        let forward = tell(1, json!({ "message_snapshots": [{ "message": { "content": "one\ntwo",
            "attachments": [{ "id": "5", "filename": "a.png" }] } }] }));
        assert_eq!(forward.content, "*forwarded*\n> one\n> two");
        assert_eq!(forward.attachments.len(), 1);
        assert!(!forward.is_written(), "nobody can change what somebody else said");
        let card = tell(2, json!({ "components": [{ "type": 17, "components": [
            { "type": 10, "content": "a title" }, { "type": 9, "components": [{ "type": 10, "content": "and more" }] }] }] }));
        assert_eq!(card.content, "a title\nand more");
        assert_eq!(tell(3, json!({ "type": 7 })).content, "*joined the server*");
    }

    #[test]
    fn a_card_says_what_can_be_pressed_and_shows_what_is_in_it() {
        let mut cache = Cache::new();
        let mut at = 0;
        let mut tell = |more: Value| {
            at += 1;
            let mut body = message_json(at, 7, "");
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
            let mut message = cache.message(ChannelId(7), MessageId(at)).unwrap().clone();
            let once = message.clone();
            message.open_up();
            assert_eq!((&message.content, message.embeds.len()), (&once.content, once.embeds.len()), "read twice it is not what it was");
            once
        };
        let said = tell(json!({ "content": "now playing", "components": [
            { "type": 1, "components": [
                { "type": 2, "style": 1, "label": "pause", "custom_id": "a" },
                { "type": 2, "style": 2, "emoji": { "name": "\u{23ed}" }, "custom_id": "b" },
                { "type": 2, "style": 5, "label": "the *song*", "url": "https://example.com/a" }] },
            { "type": 1, "components": [{ "type": 3, "custom_id": "c", "placeholder": "pick one" }] },
            { "type": 1, "components": [{ "type": 5, "custom_id": "d" }] }] }));
        let lines = ["now playing", "-# [pause]  [\u{23ed}]  [the \\*song\\*](https://example.com/a)", "-# [pick one \u{25be}]", "-# [pick somebody \u{25be}]"];
        assert_eq!(said.content.lines().collect::<Vec<_>>(), lines);

        let picture = |name: &str| json!({ "url": format!("https://cdn/{name}"), "proxy_url": format!("https://media/{name}"), "width": 800 });
        let card = tell(json!({ "components": [{ "type": 17, "components": [
            { "type": 9, "components": [{ "type": 10, "content": "a title" }], "accessory": { "type": 2, "style": 1, "label": "more" } },
            { "type": 12, "items": [{ "media": picture("a.png"), "description": "a cat" }, { "media": picture("b.mp4") }] },
            { "type": 13, "file": { "url": "https://cdn/notes.txt?ex=1" }, "name": "notes.txt", "size": 9 }] }] }));
        assert_eq!(card.content, "a title\n-# [more]");
        assert_eq!(card.embeds.len(), 1);
        assert_eq!(card.embeds[0].image.as_ref().unwrap()["proxy_url"], "https://media/a.png");
        let files: Vec<_> = card.attachments.iter().map(|file| (file.filename.as_str(), file.size)).collect();
        assert_eq!(files, [("b.mp4", 0), ("notes.txt", 9)]);
    }

    #[test]
    fn a_channel_that_is_changed_is_as_unread_as_it_was() {
        let mut cache = Cache::new();
        let channel = json!({ "id": "11", "type": 0, "name": "general", "guild_id": "10", "last_message_id": "5" });
        let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home", "channels": [channel] }],
            "read_state": { "entries": [{ "id": "11", "last_message_id": "5", "mention_count": 0 }] } });
        cache.apply("READY", &ready).unwrap();
        let mut said = message_json(9, 11, "hey");
        said["guild_id"] = json!("10");
        cache.apply("MESSAGE_CREATE", &said).unwrap();
        assert!(cache.is_unread(ChannelId(11)));
        for last in [Value::Null, json!("5")] {
            let mut now = channel.clone();
            (now["name"], now["last_message_id"]) = (json!("chat"), last);
            cache.apply("CHANNEL_UPDATE", &now).unwrap();
            assert!(cache.is_unread(ChannelId(11)), "a new name is not reading it: {now}");
        }
    }

    #[test]
    fn a_channel_with_no_settings_of_its_own_any_more_is_heard_again() {
        let mut cache = Cache::new();
        let channel = |id: &str| json!({ "id": id, "type": 0, "name": id, "last_message_id": "5" });
        let guild = |id: &str, channels: Value| json!({ "id": id, "name": "home", "channels": channels });
        let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [
            guild("10", json!([channel("11"), channel("12")])), guild("20", json!([channel("21")]))] });
        cache.apply("READY", &ready).unwrap();
        let quiet = |id: &str| json!({ "channel_id": id, "muted": true, "message_notifications": 2 });
        let settings = |guild: &str, own: Value| json!({ "guild_id": guild, "muted": false, "message_notifications": 0, "channel_overrides": own });
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &settings("20", json!([quiet("21")]))).unwrap();
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &settings("10", json!([quiet("11"), quiet("12")]))).unwrap();
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &settings("10", json!([quiet("12")]))).unwrap();
        let muted = |id: u64| cache.standing(id).unwrap().muted;
        assert!(!muted(11), "it has nothing of its own any more");
        assert!(muted(12) && muted(21), "and the others are as they were");
    }

    #[test]
    fn what_discord_says_itself_is_not_put_in_somebodys_mouth() {
        let mut cache = Cache::new();
        let mut at = 0;
        let mut tell = |more: Value| {
            at += 1;
            let mut body = message_json(at, 7, "");
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
            let mut message = cache.message(ChannelId(7), MessageId(at)).unwrap().clone();
            let once = message.content.clone();
            // what is kept on disk is read again
            message.open_up();
            assert_eq!(message.content, once, "read twice it is not what it was");
            (once, message.embeds.len())
        };
        let wren = json!([{ "id": "41", "username": "wren_s" }]);
        let own = json!([message_json(1, 7, "")["author"]]);
        for (body, said) in [
            (json!({ "type": 4, "content": "film *night*" }), r"*changed the name to film \*night\**"),
            (json!({ "type": 18, "content": "lunch" }), "*started a thread: lunch*"),
            (json!({ "type": 8, "content": "3" }), "*boosted the server 3 times*"),
            (json!({ "type": 8, "content": "" }), "*boosted the server*"),
            (json!({ "type": 12, "content": "news" }), "*followed news here*"),
            (json!({ "type": 27, "content": "q and a" }), "*started a stage: q and a*"),
            (json!({ "type": 1, "mentions": wren }), r"*added wren\_s*"),
            (json!({ "type": 2, "mentions": wren }), r"*took wren\_s out*"),
            (json!({ "type": 2, "mentions": own }), "*left*"),
            (json!({ "type": 0, "content": "lunch" }), "lunch"),
        ] {
            assert_eq!(tell(body).0, said);
        }
        let poll = |fields: Value| {
            let fields: Vec<Value> = fields.as_object().unwrap().iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
            json!({ "type": 46, "embeds": [{ "type": "poll_result", "fields": fields }] })
        };
        let won = poll(json!({ "poll_question_text": "lunch?", "victor_answer_id": "1", "victor_answer_text": "soup", "victor_answer_votes": "5", "total_votes": "7" }));
        assert_eq!(tell(won), ("*the poll has ended: lunch?*\n**soup** won with 5 of 7 votes".to_owned(), 0));
        let tied = poll(json!({ "poll_question_text": "lunch?", "total_votes": "4" }));
        assert_eq!(tell(tied), ("*the poll has ended: lunch?*\nit was a tie, with 4 votes".to_owned(), 0));
        let none = poll(json!({ "poll_question_text": "lunch?", "total_votes": "0" }));
        assert_eq!(tell(none), ("*the poll has ended: lunch?*\nnobody voted".to_owned(), 0));
        let stopped = json!({ "type": 24, "embeds": [{ "type": "auto_moderation_message", "description": "bad words",
            "fields": [{ "name": "rule_name", "value": "no swearing" }, { "name": "decision_id", "value": "1f" }] }] });
        assert_eq!(tell(stopped), ("*automod stopped a message: no swearing*\n> bad words".to_owned(), 0));
    }

    #[test]
    fn what_somebody_is_doing_is_said_in_words() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let mut tell = |status: &str, activities: Value| {
            let mut body = json!({ "guild_id": "10", "user": { "id": "40" }, "status": status });
            if !activities.is_null() {
                body["activities"] = activities;
            }
            let was = cache.crowd(GuildId(10));
            cache.apply("PRESENCE_UPDATE", &body).unwrap();
            (cache.doing(UserId(40)).map(str::to_owned), cache.crowd(GuildId(10)) != was)
        };
        let game = json!({ "type": 0, "name": "Rocket League", "details": "in a match" });
        let custom = json!({ "type": 4, "name": "Custom Status", "state": "back\nsoon \u{1b}[31m", "emoji": { "name": "🌙", "id": null } });
        // their own words come first, on one line, with nothing in them a terminal would act on
        let both = "🌙 back soon [31m\nplaying Rocket League".to_owned();
        assert_eq!(tell("online", json!([game, custom])), (Some(both.clone()), true));
        assert_eq!(tell("online", json!([game, custom])), (Some(both.clone()), false));
        assert_eq!(tell("idle", Value::Null), (Some(both), true));
        for (activity, words) in [
            (json!({ "type": 2, "name": "Spotify", "details": "Red Fan", "state": "The Tunes" }), Some("listening to Red Fan by The Tunes")),
            (json!({ "type": 2, "name": "Spotify" }), Some("listening to Spotify")),
            (json!({ "type": 1, "name": "Twitch", "details": "a run" }), Some("streaming a run")),
            (json!({ "type": 3, "name": "a film" }), Some("watching a film")),
            (json!({ "type": 5, "name": "a cup" }), Some("competing in a cup")),
            (json!({ "type": 4, "emoji": { "name": "blob", "id": "5" } }), Some(":blob:")),
            (json!({ "type": 4, "state": "hey", "emoji": { "name": "blob", "id": "5" } }), Some("hey")),
            (json!({ "type": 4, "state": null }), None),
            (json!({ "type": 6, "state": "chilling" }), None),
        ] {
            assert_eq!(tell("online", json!([activity])).0.as_deref(), words);
        }
        tell("online", json!([game]));
        assert_eq!(tell("offline", Value::Null), (None, true));
    }

    #[test]
    fn a_thread_says_whose_it_is_and_when_it_closes() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let me = cache.me.as_ref().unwrap().id.to_string();
        let mut thread = json!({ "id": "22", "guild_id": "10", "type": 11, "name": "t", "parent_id": "11", "owner_id": me,
            "rate_limit_per_user": 60, "thread_metadata": { "archived": false, "locked": false, "auto_archive_duration": 4320 } });
        cache.apply("THREAD_CREATE", &thread).unwrap();
        let stands = |cache: &Cache| cache.standing(22).map(|now| (now.mine, now.quiet, now.pace)).unwrap();
        assert_eq!(stands(&cache), (true, Some(4320), 60));
        thread["owner_id"] = json!("404");
        thread["thread_metadata"]["auto_archive_duration"] = json!(60);
        thread["rate_limit_per_user"] = json!(0);
        cache.apply("THREAD_UPDATE", &thread).unwrap();
        assert_eq!(stands(&cache), (false, Some(60), 0));
    }

    #[test]
    fn a_message_says_what_its_people_are_called_in_the_server() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let said = |id: &str, nick: &str| json!({ "id": id, "channel_id": "11", "guild_id": "10", "content": "hey",
            "author": { "id": "40", "username": "zoe_1" }, "member": { "nick": nick, "roles": ["7"] },
            "mentions": [{ "id": "41", "username": "kim", "member": { "nick": "Kimmy", "roles": [] } }] });
        cache.apply("MESSAGE_CREATE", &said("1", "Captain")).unwrap();
        let name = |cache: &Cache, id| cache.member_name(GuildId(10), UserId(id));
        assert_eq!((name(&cache, 40).as_deref(), name(&cache, 41).as_deref()), (Some("Captain"), Some("Kimmy")));
        assert_eq!(cache.member(GuildId(10), UserId(40)).unwrap().roles, [crate::RoleId(7)]);
        // the list of people is not made again for somebody who is as they were
        let crowd = cache.crowd(GuildId(10));
        cache.apply("MESSAGE_CREATE", &said("2", "Captain")).unwrap();
        assert_eq!(cache.crowd(GuildId(10)), crowd);
        cache.apply("MESSAGE_CREATE", &said("3", "Admiral")).unwrap();
        assert_eq!(name(&cache, 40).as_deref(), Some("Admiral"));
        // and none of them is a row of the list beside the channel that was read
        assert_eq!(cache.listed(GuildId(10)), 0);
    }

    #[test]
    fn the_list_beside_a_conversation_fills_in_the_people() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let person = |id: &str| json!({ "member": { "user": { "id": id, "username": id }, "roles": [],
            "presence": { "status": "dnd", "user": { "id": id } } } });
        cache
            .apply("GUILD_MEMBER_LIST_UPDATE", &json!({ "guild_id": "10", "ops": [
                { "op": "SYNC", "range": [0, 99], "items": [{ "group": { "id": "online", "count": 2 } }, person("40"), person("41")] },
                { "op": "INSERT", "index": 3, "item": person("42") },
                { "op": "DELETE", "index": 1 } ] }))
            .unwrap();
        assert_eq!(cache.known_people(GuildId(10)), 4);
        assert_eq!(cache.listed(GuildId(10)), 3);
        assert_eq!(cache.presences.get(&(GuildId(10), UserId(42))), Some(&"dnd"));
        assert_eq!(cache.seat(GuildId(10)), Some(ChannelId(11)));
    }

    #[test]
    fn history_goes_above_what_was_said_since() {
        let mut cache = Cache::new();
        for id in [50, 51, 30, 31, 50, 40] {
            cache.apply("MESSAGE_CREATE", &message_json(id, 7, "hey")).unwrap();
        }
        let ids: Vec<u64> = cache.conversation(ChannelId(7)).map(|m| m.id.0).collect();
        assert_eq!(ids, [30, 31, 40, 50, 51]);
    }

    #[test]
    fn a_channel_nobody_reads_is_kept_short_and_one_being_read_is_not() {
        let mut cache = Cache::new();
        cache.open(ChannelId(7));
        for id in 1..=1500 {
            cache.apply("MESSAGE_CREATE", &message_json(id, 7, "read")).unwrap();
            cache.apply("MESSAGE_CREATE", &message_json(id, 8, "not read")).unwrap();
        }
        let held = |cache: &Cache, id| cache.conversation(ChannelId(id)).count();
        assert_eq!((held(&cache, 7), held(&cache, 8)), (MESSAGES_PER_CHANNEL * READING, QUIET));
        // leaving it gives most of that back, and enough other channels the rest
        cache.open(ChannelId(8));
        assert_eq!(held(&cache, 7), MESSAGES_PER_CHANNEL);
        for id in 100..100 + LATELY as u64 {
            cache.open(ChannelId(id));
        }
        assert_eq!(held(&cache, 7), QUIET);
        assert_eq!(cache.newest(ChannelId(7)).next().unwrap().id.0, 1500);
    }

    #[test]
    fn a_server_that_is_left_takes_everything_about_it() {
        // who this account is matters here: a call says who it is ringing, and an account that
        // does not know its own id cannot tell that the list it was sent is about it
        let mut cache = ready(json!([]));
        cache
            .apply(
                "GUILD_CREATE",
                &json!({ "id": "5", "name": "gone", "channels": [{ "id": "7", "guild_id": "5", "type": 0 }] }),
            )
            .unwrap();
        cache.apply("MESSAGE_CREATE", &message_json(1, 7, "hey")).unwrap();
        cache.apply("PRESENCE_UPDATE", &json!({ "user": "9", "guild_id": "5", "status": "online" })).unwrap();
        // a call going on in one of its channels, and somebody typing in it
        cache.apply("CALL_CREATE", &json!({ "channel_id": "7", "ringing": ["1"] })).unwrap();
        cache.apply("TYPING_START", &json!({ "channel_id": "7", "user_id": "9" })).unwrap();
        assert!(cache.rings(ChannelId(7)), "it is ringing while the server is there");
        cache.apply("GUILD_DELETE", &json!({ "id": "5" })).unwrap();
        assert!(cache.messages.is_empty() && cache.presences.is_empty() && cache.channels.is_empty());
        assert!(!cache.rings(ChannelId(7)), "a call in a channel that is gone is not ringing");
        assert!(cache.calls().next().is_none() && cache.typing(ChannelId(7)).is_empty());
    }

    #[test]
    fn a_channel_that_went_while_nobody_was_listening_takes_everything_with_it() {
        let mut cache = Cache::new();
        cache
            .apply(
                "GUILD_CREATE",
                &json!({ "id": "5", "name": "here", "channels": [
                    { "id": "7", "guild_id": "5", "type": 0 },
                    { "id": "8", "guild_id": "5", "type": 0 } ] }),
            )
            .unwrap();
        for channel in [7, 8] {
            cache.apply("MESSAGE_CREATE", &message_json(channel, channel, "hey")).unwrap();
        }
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "7", "message_id": "7" })).unwrap();
        cache.apply("TYPING_START", &json!({ "channel_id": "7", "user_id": "9" })).unwrap();
        // the next whole server does not have 7 in it, which is what a channel deleted while
        // janem was shut looks like
        cache
            .apply(
                "GUILD_CREATE",
                &json!({ "id": "5", "name": "here", "channels": [{ "id": "8", "guild_id": "5", "type": 0 }] }),
            )
            .unwrap();
        assert!(cache.conversation(ChannelId(7)).next().is_none(), "nothing is held of it");
        assert!(cache.read_state(ChannelId(7)).is_none(), "and nothing was read of it");
        assert!(cache.typing(ChannelId(7)).is_empty() && cache.gaps(ChannelId(7)).is_empty());
        assert_eq!(cache.conversation(ChannelId(8)).count(), 1, "the one still there is untouched");
    }

    #[test]
    fn a_session_discord_starts_over_is_the_one_a_command_quotes() {
        let mut cache = ready(json!([]));
        cache
            .apply("SESSIONS_REPLACE", &json!([{ "status": "online", "session_id": "the-new-one" }]))
            .unwrap();
        assert_eq!(cache.session(), "the-new-one");
        // one that does not say which is no reason to forget the one that was named
        cache.apply("SESSIONS_REPLACE", &json!([{ "status": "online" }])).unwrap();
        assert_eq!(cache.session(), "the-new-one");
    }

    #[test]
    fn a_server_too_big_to_send_its_list_in_full_is_still_believed() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([]))]));
        let guild = GuildId(10);
        // the way a big server sends the list without being asked for it
        cache
            .apply(
                "PASSIVE_UPDATE_V2",
                &json!({ "guild_id": "10", "ops": [{ "op": "SYNC", "range": [0, 99], "items": [
                    { "member": { "user": { "id": "42", "username": "sam" }, "roles": [] },
                      "presence": { "status": "online", "activities": [] } } ] }] }),
            )
            .unwrap();
        let named = cache.member(guild, UserId(42)).and_then(|member| member.user.as_ref());
        assert_eq!(named.map(|user| user.username.as_str()), Some("sam"));
        assert_eq!(cache.presence(guild, UserId(42)), "online");
    }

    #[test]
    fn a_new_message_lands_in_the_channel() {
        let mut cache = Cache::new();
        cache.apply("MESSAGE_CREATE", &message_json(11, 200, "hello")).unwrap();
        cache.apply("MESSAGE_CREATE", &message_json(12, 200, "again")).unwrap();
        let list = cache.messages(ChannelId(200), 10);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].content, "again");
        assert_eq!(cache.user(UserId(9)).unwrap().username, "aarav");
    }

    #[test]
    fn the_ring_buffer_drops_the_oldest() {
        let mut cache = Cache { max_messages: 2, ..Cache::new() };
        for id in 1..=4 {
            cache.apply("MESSAGE_CREATE", &message_json(id, 200, "x")).unwrap();
        }
        let list = cache.messages(ChannelId(200), 10);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, MessageId(3));
    }

    #[test]
    fn a_channel_that_lost_its_top_says_there_is_more_above() {
        let mut cache = Cache { max_messages: 2, ..Cache::new() };
        cache.apply("MESSAGE_CREATE", &message_json(1, 200, "x")).unwrap();
        assert!(!cache.more_above(ChannelId(200)), "nothing has gone off the front yet");
        cache.apply("MESSAGE_CREATE", &message_json(2, 200, "x")).unwrap();
        cache.apply("MESSAGE_CREATE", &message_json(3, 200, "x")).unwrap();
        assert_eq!(cache.conversation(ChannelId(200)).next().map(|m| m.id), Some(MessageId(2)));
        assert!(cache.more_above(ChannelId(200)), "the first of them went to make room");
    }

    #[test]
    fn asking_above_the_oldest_and_finding_nothing_is_the_beginning() {
        let mut cache = Cache { max_messages: 2, ..Cache::new() };
        for id in 1..=3 {
            cache.apply("MESSAGE_CREATE", &message_json(id, 200, "x")).unwrap();
        }
        assert!(cache.more_above(ChannelId(200)));
        cache.keep_page(ChannelId(200), &[], Page::Before(MessageId(2)));
        assert!(!cache.more_above(ChannelId(200)), "there is nothing above the oldest after all");
    }

    #[test]
    fn deleting_a_message_removes_it() {
        let mut cache = Cache::new();
        cache.apply("MESSAGE_CREATE", &message_json(11, 200, "hello")).unwrap();
        // the setup says so out loud: with an empty cache the assertion below would pass
        // without the delete having done anything at all
        assert_eq!(
            cache.messages(ChannelId(200), 10).len(),
            1,
            "the message was not kept to begin with"
        );
        cache
            .apply("MESSAGE_DELETE", &json!({ "id": "11", "channel_id": "200" }))
            .unwrap();
        assert!(cache.messages(ChannelId(200), 10).is_empty());
    }

    #[test]
    fn typing_stops_with_the_message_and_names_a_stranger() {
        let mut cache = Cache::new();
        let start = |who: u64, more: Value| {
            let mut body = json!({ "channel_id": "7", "guild_id": "10", "user_id": who.to_string() });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            body
        };
        let member = json!({ "member": { "user": { "id": "9", "username": "aarav" }, "roles": [] } });
        cache.apply("TYPING_START", &start(9, member)).unwrap();
        cache.apply("TYPING_START", &start(8, json!({}))).unwrap();
        let names = |cache: &Cache| cache.typing(ChannelId(7)).into_iter().map(|entry| entry.name).collect::<Vec<_>>();
        assert_eq!(names(&cache), ["aarav", "someone"]);
        cache.apply("RELATIONSHIP_ADD", &json!({ "id": "9", "type": 2 })).unwrap();
        assert_eq!(names(&cache), ["someone"], "nobody waits for what a blocked one has to say");
        cache.apply("RELATIONSHIP_REMOVE", &json!({ "id": "9", "type": 2 })).unwrap();
        cache.apply("MESSAGE_CREATE", &message_json(1, 7, "here")).unwrap();
        assert_eq!(names(&cache), ["someone"], "what they were typing is here");
    }

    fn page(ids: impl IntoIterator<Item = u64>) -> Vec<Message> {
        ids.into_iter().map(|id| Message::deserialize(message_json(id, 7, "hey")).unwrap()).collect()
    }

    fn holds(cache: &Cache) -> (Vec<u64>, Vec<u64>) {
        let mut gaps: Vec<u64> = cache.gaps(ChannelId(7)).iter().map(|id| id.0).collect();
        gaps.sort_unstable();
        (cache.conversation(ChannelId(7)).map(|message| message.id.0).collect(), gaps)
    }

    #[test]
    fn a_page_that_does_not_reach_what_is_held_says_where_the_gap_is() {
        let (mut cache, here) = (Cache::new(), ChannelId(7));
        cache.keep_page(here, &page([1, 2, 3, 4]), Page::Newest(None));
        assert_eq!(holds(&cache), (vec![1, 2, 3, 4], vec![]));
        cache.keep_page(here, &page([3, 5, 6]), Page::Newest(None));
        assert_eq!(holds(&cache), (vec![1, 2, 3, 5, 6], vec![]), "it reaches back to 3, and 4 has been deleted");
        cache.keep_page(here, &page([50, 51]), Page::Newest(None));
        assert_eq!(holds(&cache), (vec![1, 2, 3, 5, 6, 50, 51], vec![6]));
        // a jump into the middle of it has something missing on both sides
        cache.keep_page(here, &page([20, 21]), Page::Around);
        assert_eq!(holds(&cache).1, [6, 21]);
        // filled from below, and it takes two goes
        cache.keep_page(here, &page([22, 23]), Page::After(MessageId(21)));
        assert_eq!(holds(&cache).1, [6, 23]);
        cache.keep_page(here, &page([49, 50]), Page::After(MessageId(23)));
        assert_eq!(holds(&cache).1, [6], "50 was there already, so that is joined up");
        // and from above
        cache.keep_page(here, &page([18, 19]), Page::Before(MessageId(20)));
        assert_eq!(holds(&cache).1, [6], "that is still not all of it");
        cache.apply("MESSAGE_DELETE", &json!({ "id": "6", "channel_id": "7" })).unwrap();
        assert_eq!(holds(&cache).1, [5], "the gap is after whatever is there now");
        cache.keep_page(here, &page([5, 17]), Page::Before(MessageId(18)));
        assert_eq!(holds(&cache), (vec![1, 2, 3, 5, 17, 18, 19, 20, 21, 22, 23, 49, 50, 51], vec![]));
        cache.keep_page(here, &[], Page::Before(MessageId(17)));
        assert_eq!(holds(&cache).0[0], 17, "and before that there is nothing any more");
    }

    #[test]
    fn how_much_a_message_takes_is_up_to_the_account_and_the_server() {
        let mib = |many: u64| many * 1024 * 1024;
        let mut cache = Cache::new();
        let mut start = |premium: Value| {
            let user = json!({ "id": "1", "username": "me", "premium_type": premium });
            let of = |id: &str, channel: &str, tier: u64, features: Value| json!({ "id": id,
                "properties": { "name": "x", "premium_tier": tier, "features": features },
                "channels": [{ "id": channel, "type": 0 }] });
            cache.apply("READY", &json!({ "user": user, "guilds": [of("10", "11", 1, json!([])),
                of("20", "21", 2, json!([])), of("30", "31", 0, json!(["MAX_FILE_SIZE_250_MB", "NEWS"]))] })).unwrap();
            [11, 21, 31, 99].map(|id| cache.limits(ChannelId(id))).map(|known| (known.message, known.file))
        };
        let most = |message: usize, files: [u64; 4]| files.map(|many| (message, mib(many)));
        assert_eq!(start(Value::Null), most(2000, [10, 50, 250, 10]));
        assert_eq!(start(json!(3)), most(2000, [50, 50, 250, 50]));
        assert_eq!(start(json!(2)), most(4000, [500; 4]));
        cache.apply("USER_UPDATE", &json!({ "id": "1", "username": "me", "premium_type": 0 })).unwrap();
        assert_eq!(cache.limits(ChannelId(99)), crate::Limits::default());
    }

    #[test]
    fn a_server_told_not_to_count_everyone_or_roles_does_not() {
        let member = json!([{ "user": { "id": "1", "username": "me" }, "roles": ["77"] }]);
        let mut place = server("10", json!([{ "id": "11", "type": 0 }]), json!([]));
        place["members"] = member;
        let mut cache = ready(json!([place]));
        let mut id = 100;
        let mut counts = |cache: &mut Cache, more: Value| {
            id += 1;
            let many = |cache: &Cache| cache.read_state(ChannelId(11)).map_or(0, |state| state.mention_count);
            let was = many(cache);
            let mut body = message_json(id, 11, "hey");
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
            many(cache) > was
        };
        let (all, role) = (json!({ "mention_everyone": true }), json!({ "mention_roles": ["77"] }));
        let me = json!({ "mention_everyone": true, "mentions": [{ "id": "1", "username": "me" }] });
        assert!(counts(&mut cache, all.clone()) && counts(&mut cache, role.clone()));
        let hush = |on: bool| json!({ "guild_id": "10", "suppress_everyone": on, "suppress_roles": on });
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &hush(true)).unwrap();
        assert!(!counts(&mut cache, all.clone()) && !counts(&mut cache, role.clone()));
        assert!(counts(&mut cache, me), "a name is still a name");
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &hush(false)).unwrap();
        assert!(counts(&mut cache, all) && counts(&mut cache, role));
    }

    #[test]
    fn what_comes_right_after_signing_in_says_who_is_in_voice_and_who_is_around() {
        let mut cache = ready(json!([
            server("10", json!([{ "id": "11", "type": 0 }]), json!([])),
            server("20", json!([{ "id": "21", "type": 2 }]), json!([])),
        ]));
        cache.apply("READY_SUPPLEMENTAL", &json!({
            "guilds": [{ "id": "10", "voice_states": [] },
                { "id": "20", "voice_states": [{ "user_id": "9", "channel_id": "21", "self_mute": true }] }],
            "merged_members": [[], [{ "user_id": "1", "roles": ["55"], "nick": "boss" }]],
            "merged_presences": { "guilds": [[], [{ "user_id": "9", "status": "dnd" }]],
                "friends": [{ "user_id": "8", "status": "idle" }] },
        })).unwrap();
        let rooms = cache.voice_rooms(GuildId(20));
        assert_eq!((rooms.len(), rooms[0].0, rooms[0].1[0].user), (1, ChannelId(21), UserId(9)));
        assert_eq!(cache.guild(GuildId(20)).unwrap().name, "somewhere", "and the server is as it was");
        assert_eq!(cache.own(GuildId(20)).unwrap().roles, [crate::ids::RoleId(55)]);
        assert_eq!(cache.presence(GuildId(20), UserId(9)), "dnd");
        assert_eq!((cache.around(UserId(9)), cache.around(UserId(8))), (Some("dnd"), Some("idle")));
        assert_eq!(cache.around(UserId(7)), None);
        cache.apply("PRESENCE_UPDATE", &json!({ "user": { "id": "8" }, "status": "online" })).unwrap();
        assert_eq!(cache.around(UserId(8)), Some("online"), "a friend is not in any server here");
    }

    #[test]
    fn a_server_that_is_renamed_keeps_what_was_not_said_again() {
        let mut home = server("10", json!([{ "id": "11", "type": 0 }]), json!([]));
        home["roles"] = json!([{ "id": "10", "name": "@everyone", "permissions": "1024" }]);
        home["member_count"] = json!(240);
        let mut cache = ready(json!([home]));
        assert_eq!(cache.channels(GuildId(10)).len(), 1);
        cache.apply("GUILD_UPDATE", &json!({ "id": "10", "name": "elsewhere" })).unwrap();
        let guild = cache.guild(GuildId(10)).unwrap();
        assert_eq!((guild.name.as_str(), guild.member_count, guild.roles.len()), ("elsewhere", Some(240), 1));
        assert_eq!(cache.channels(GuildId(10)).len(), 1);
    }

    #[test]
    fn a_session_that_starts_over_lets_go_of_what_went_away_meanwhile() {
        let sat = |users: &[&str]| -> Vec<Value> {
            users.iter().map(|id| json!({ "user_id": id, "channel_id": "12" })).collect()
        };
        let place = |channels: Value, users: &[&str]| {
            let mut place = server("10", channels, json!([]));
            place["voice_states"] = json!(sat(users));
            place
        };
        let all = json!([{ "id": "11", "type": 0 }, { "id": "12", "type": 2 }, { "id": "13", "type": 0 }]);
        let mut cache = ready(json!([place(all, &["8", "9"])]));
        for (thread, parent) in [("14", "11"), ("15", "13")] {
            let thread = json!({ "id": thread, "guild_id": "10", "parent_id": parent, "type": 11, "name": "t" });
            cache.apply("THREAD_CREATE", &thread).unwrap();
        }
        let left = json!([{ "id": "11", "type": 0 }, { "id": "12", "type": 2 }]);
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" },
            "guilds": [place(left, &["9"])] })).unwrap();
        let known = [11, 12, 13, 14, 15].map(|id| cache.channel(ChannelId(id)).is_some());
        assert_eq!(known, [true, true, false, true, false], "13 went, and the thread in it");
        assert_eq!(cache.voice_rooms(GuildId(10))[0].1.len(), 1, "and one of them hung up");
    }

    #[test]
    fn a_gap_with_nothing_left_in_it_closes() {
        let (mut cache, here) = (Cache::new(), ChannelId(7));
        cache.keep_page(here, &page([9]), Page::Newest(None));
        cache.keep_page(here, &page([2, 3]), Page::Around);
        assert_eq!(holds(&cache), (vec![2, 3, 9], vec![3]));
        cache.keep_page(here, &[], Page::After(MessageId(3)));
        assert_eq!(holds(&cache), (vec![2, 3, 9], vec![]));
    }

    #[test]
    fn reading_back_further_than_there_is_room_for_still_gets_somewhere() {
        let (mut cache, here) = (Cache::new(), ChannelId(7));
        cache.open(here);
        let room = (MESSAGES_PER_CHANNEL * READING) as u64;
        cache.keep_page(here, &page(1000..1000 + room), Page::Newest(None));
        cache.keep_page(here, &page(950..1000), Page::Before(MessageId(1000)));
        let (held, gaps) = holds(&cache);
        assert_eq!((held.len() as u64, held[0], held[held.len() - 1]), (room, 950, 999 + room));
        // what went was in between, and can be read again on the way down
        let newest = 1000 + room - QUIET as u64;
        assert_eq!(gaps, [newest - 51]);
        assert!(held.contains(&(newest - 51)) && !held.contains(&(newest - 50)) && held.contains(&newest));
        cache.keep_page(here, &page(newest - 50..newest), Page::After(MessageId(newest - 51)));
        let (held, gaps) = holds(&cache);
        assert_eq!((held.len() as u64, held[0]), (room, 1000), "and then it is the oldest that goes");
        assert_eq!(gaps, [newest - 1], "a full page may have more after it, and the next one says");
    }

    #[test]
    fn a_second_ready_forgets_what_it_missed() {
        let mut cache = ready(json!([server("10", json!([{ "id": "11", "type": 0 }]), json!([])),
            server("20", json!([{ "id": "21", "type": 0 }]), json!([]))]));
        cache.open(ChannelId(11));
        for channel in [11, 21] {
            cache.keep_message(&message_json(1, channel, "hey")).unwrap();
        }
        let enemy = json!([{ "id": "9", "type": 2, "user": { "id": "9", "username": "x" } }]);
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "relationships": enemy,
            "guilds": [server("10", json!([{ "id": "11", "type": 0 }]), json!([]))] })).unwrap();
        assert_eq!(cache.guilds().len(), 1, "one was left while nobody was listening");
        assert!(cache.channel(ChannelId(21)).is_none());
        assert_eq!(cache.messages(ChannelId(11), 9).len(), 1, "what is on screen stays there");
        assert!(cache.is_blocked(UserId(9)), "who is blocked comes with it");
    }

    #[test]
    fn a_role_that_changes_opens_and_closes_channels() {
        let role = |can: &str| json!({ "id": "31", "name": "in", "permissions": can, "color": 0, "position": 1 });
        let rooms = json!([{ "id": "11", "type": 0, "name": "general" }]);
        let mut cache = ready(json!([server("10", rooms, json!([role("0")]))]));
        assert!(cache.channels(GuildId(10)).is_empty(), "the role sees nothing");
        cache.apply("GUILD_ROLE_UPDATE", &json!({ "guild_id": "10", "role": role("1024") })).unwrap();
        assert_eq!(cache.channels(GuildId(10)).len(), 1, "and now it does");
        cache.apply("GUILD_ROLE_UPDATE", &json!({ "guild_id": "10", "role": role("0") })).unwrap();
        assert!(cache.channels(GuildId(10)).is_empty());
    }

    #[test]
    fn the_channels_a_role_closes_are_the_ones_listed_as_closed() {
        let role = |can: &str| json!({ "id": "31", "name": "in", "permissions": can, "color": 0, "position": 1 });
        let rooms = json!([{ "id": "11", "type": 0, "name": "general", "position": 2 },
            { "id": "12", "type": 0, "name": "rules", "position": 1 }]);
        let mut cache = ready(json!([server("10", rooms, json!([role("0")]))]));
        // a channel that cannot be looked into is still known to be there, and is listed in the
        // order it sits in, which is how the ones that can be read are listed
        let closed: Vec<u64> = cache.closed_channels(GuildId(10)).iter().map(|c| c.id.0).collect();
        assert_eq!(closed, [12, 11]);
        assert!(cache.closed(ChannelId(11)) && !cache.closed(ChannelId(21)));
        cache.apply("GUILD_ROLE_UPDATE", &json!({ "guild_id": "10", "role": role("1024") })).unwrap();
        assert!(cache.closed_channels(GuildId(10)).is_empty(), "and nothing is shut now");
        assert!(!cache.closed(ChannelId(11)));
    }

    #[test]
    fn an_edit_brings_everything_that_changed_and_blanks_nothing() {
        let mut cache = Cache::new();
        let say = |cache: &mut Cache, name: &str, id: u64, content: &str, more: Value| {
            let mut body = message_json(id, 7, content);
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply(name, &body).unwrap();
            cache.message(ChannelId(7), MessageId(id)).unwrap().clone()
        };
        // a bot thinks first, and what it was asked for comes as an edit
        say(&mut cache, "MESSAGE_CREATE", 1, "", json!({ "reactions": [{ "count": 1, "me": true, "emoji": { "name": "x" } }] }));
        let file = json!([{ "id": "3", "filename": "chart.png", "size": 9, "url": "https://example.com/chart.png", "proxy_url": "" }]);
        let now = say(&mut cache, "MESSAGE_UPDATE", 1, "here it is", json!({ "attachments": file }));
        assert_eq!(now.content, "here it is");
        assert_eq!(now.attachments.len(), 1, "the file came with the edit");
        assert_eq!(now.reactions.map(|all| all.len()), Some(1), "and what the edit does not say is kept");
        // a card made of parts says its new words
        let card = |said: &str| json!({ "components": [{ "type": 10, "content": said }] });
        assert_eq!(say(&mut cache, "MESSAGE_CREATE", 2, "", card("loading")).content, "loading");
        assert_eq!(say(&mut cache, "MESSAGE_UPDATE", 2, "", card("done")).content, "done");
        // a forward has no words of its own, and a link in it unfolding does not take them away
        let snap = json!({ "message_snapshots": [{ "message": { "content": "passed on" } }] });
        let first = say(&mut cache, "MESSAGE_CREATE", 3, "", snap).content;
        assert!(first.contains("passed on"));
        assert_eq!(say(&mut cache, "MESSAGE_UPDATE", 3, "", json!({})).content, first);
        cache.apply("MESSAGE_UPDATE", &json!({ "id": "3", "channel_id": "7", "content": "", "embeds": [] })).unwrap();
        assert_eq!(cache.message(ChannelId(7), MessageId(3)).unwrap().content, first);
    }

    #[test]
    fn a_mention_is_counted_as_it_arrives_and_once() {
        let mut cache = ready(json!([server("10", json!([{ "id": "12", "type": 0 }]), json!([]))]));
        let count = |cache: &Cache| cache.read_state(ChannelId(12)).map_or(0, |state| state.mention_count);
        let say = |cache: &mut Cache, id: u64, more: Value| {
            let mut body = message_json(id, 12, "hey");
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
        };
        say(&mut cache, 100, json!({}));
        assert_eq!(count(&cache), 0, "nobody was named");
        let named = json!({ "mentions": [{ "id": "1", "username": "me" }] });
        say(&mut cache, 101, named.clone());
        say(&mut cache, 101, named.clone());
        assert_eq!(count(&cache), 1, "the same message twice is one mention");
        say(&mut cache, 102, json!({ "mention_roles": ["31"] }));
        say(&mut cache, 103, json!({ "mention_roles": ["32"] }));
        say(&mut cache, 104, json!({ "mention_everyone": true }));
        assert_eq!(count(&cache), 3, "a role this account has, not one it lacks, and everyone");
        assert_eq!(cache.guild_summary(GuildId(10)).mentions, 3, "and the server's row says so");
        let waiting: Vec<u64> = cache.waiting_for_me(ChannelId(12)).map(|message| message.id.0).collect();
        assert_eq!(waiting, [104, 102, 101]);

        // the history has these in it as well, and reading it is not being told again
        let mut old = message_json(90, 12, "before");
        old.as_object_mut().unwrap().extend(named.as_object().unwrap().clone());
        cache.keep_message(&old).unwrap();
        assert_eq!(count(&cache), 3);

        // an answer to an older ack leaves what was said after it
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "12", "message_id": "103" })).unwrap();
        assert_eq!(count(&cache), 1);
        assert_eq!(cache.waiting_for_me(ChannelId(12)).count(), 1, "what was read is not waiting");
        // and one that is behind that changes nothing, unless it was asked for
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "12", "message_id": "100" })).unwrap();
        assert_eq!(cache.read_state(ChannelId(12)).unwrap().last_message_id, Some(MessageId(103)));
        let back = json!({ "channel_id": "12", "message_id": "100", "manual": true, "mention_count": 3 });
        cache.apply("MESSAGE_ACK", &back).unwrap();
        assert_eq!(count(&cache), 3);

        // saying something is having read the rest
        say(&mut cache, 105, json!({ "author": { "id": "1", "username": "me" } }));
        assert_eq!(count(&cache), 0);
        assert!(!cache.is_unread(ChannelId(12)));
    }

    #[test]
    fn an_ack_clears_the_mention_count() {
        let mut cache = Cache::new();
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "200", "message_id": "11" })).unwrap();
        let state = cache.read_state(ChannelId(200)).unwrap();
        assert_eq!(state.mention_count, 0);
        assert_eq!(state.last_message_id, Some(MessageId(11)));
    }

    #[test]
    fn an_unknown_event_is_ignored_not_an_error() {
        let mut cache = Cache::new();
        cache.apply("SOMETHING_NEW", &json!({ "whatever": true })).unwrap();
    }

    #[test]
    fn what_a_server_wants_first_is_known_before_it_refuses() {
        use crate::Barred;
        let now = 1_800_000_000;
        let everyone = json!([{ "id": "10", "name": "@everyone", "permissions": "3072" }]);
        let mut cache = ready(json!([server("10", json!([]), everyone.clone())]));
        let own = |more: Value| {
            let mut own = json!({ "guild_id": "10", "user": { "id": "1", "username": "me" }, "roles": [] });
            own.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            own
        };
        let level = |cache: &mut Cache, level: u8, features: Value| {
            let body = json!({ "id": "10", "name": "somewhere", "owner_id": "77", "roles": everyone, "verification_level": level, "features": features });
            cache.apply("GUILD_UPDATE", &body).unwrap();
        };
        let me = |cache: &mut Cache, verified: bool, phone: Value| {
            let body = json!({ "id": "1", "username": "me", "verified": verified, "phone": phone });
            cache.apply("USER_UPDATE", &body).unwrap();
        };
        let why = |cache: &Cache| cache.barred(GuildId(10), now);

        // the rules hold only while the server still asks for them
        cache.apply("GUILD_MEMBER_UPDATE", &own(json!({ "pending": true }))).unwrap();
        assert_eq!(why(&cache), None);
        level(&mut cache, 0, json!(["MEMBER_VERIFICATION_GATE_ENABLED"]));
        assert_eq!(why(&cache), Some(Barred::Rules));
        cache.apply("GUILD_MEMBER_UPDATE", &own(json!({ "pending": false }))).unwrap();
        assert_eq!(why(&cache), None);

        // what discord did not say about the account is not held against it
        level(&mut cache, 4, json!([]));
        assert_eq!(why(&cache), None);
        me(&mut cache, false, Value::Null);
        assert_eq!(why(&cache), Some(Barred::Phone));
        level(&mut cache, 1, json!([]));
        assert_eq!(why(&cache), Some(Barred::Email));
        me(&mut cache, true, Value::Null);
        assert_eq!(why(&cache), None);

        // somebody new waits ten minutes, unless they have a role
        level(&mut cache, 3, json!([]));
        let joined = chrono::DateTime::from_timestamp(now - 60, 0).unwrap().to_rfc3339();
        cache.apply("GUILD_MEMBER_UPDATE", &own(json!({ "joined_at": joined }))).unwrap();
        let held = why(&cache).expect("held");
        assert_eq!(held, Barred::NewMember(now + 540));
        assert_eq!(held.said(now), "you just joined, and can write here in 9m");
        cache.apply("GUILD_MEMBER_UPDATE", &own(json!({ "joined_at": joined, "roles": ["31"] }))).unwrap();
        assert_eq!(why(&cache), None);

        // a timeout holds whoever has a role too, until it is over
        let until = chrono::DateTime::from_timestamp(now + 90, 0).unwrap().to_rfc3339();
        cache.apply("GUILD_MEMBER_UPDATE", &own(json!({ "roles": ["31"], "communication_disabled_until": until }))).unwrap();
        assert_eq!(why(&cache), Some(Barred::Timeout(now + 90)));
        assert_eq!(cache.barred(GuildId(10), now + 90), None);
    }

    #[test]
    fn a_locked_thread_and_a_forum_that_wants_a_tag_are_known_as_such() {
        let mut cache = Cache::new();
        let thread = json!({ "id": "21", "guild_id": "10", "parent_id": "20", "type": 11, "name": "t", "thread_metadata": { "archived": false, "locked": true } });
        cache.apply("THREAD_CREATE", &thread).unwrap();
        cache.apply("CHANNEL_CREATE", &json!({ "id": "20", "guild_id": "10", "type": 15, "name": "help", "flags": 16 })).unwrap();
        let of = |id| cache.channel(ChannelId(id)).map(|known| (known.is_locked(), known.needs_tag()));
        assert_eq!((of(21), of(20)), (Some((true, false)), Some((false, true))));
    }

    #[test]
    fn a_message_is_told_as_the_server_the_channel_or_the_thread_was_set() {
        let mut cache = Cache::new();
        let guild = |usual: u8, many: u32| json!({ "id": "10", "name": "home", "roles": [{ "id": "10", "name": "@everyone", "permissions": "1024" }],
            "default_message_notifications": usual, "member_count": many,
            "channels": [{ "id": "20", "type": 4, "name": "talk" }, { "id": "21", "type": 0, "name": "general", "parent_id": "20" }] });
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [guild(0, 9)] })).unwrap();
        let thread = json!({ "id": "22", "guild_id": "10", "type": 11, "name": "t", "parent_id": "21", "owner_id": "1" });
        cache.apply("THREAD_CREATE", &thread).unwrap();
        let mut at = 100;
        let mut told = |cache: &mut Cache, channel: &str, more: Value| {
            at += 1;
            let mut body = json!({ "id": at.to_string(), "channel_id": channel, "content": "hi", "timestamp": "2024-01-01T00:00:00+00:00",
                "author": { "id": "9", "username": "sam" } });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            cache.apply("MESSAGE_CREATE", &body).unwrap();
            cache.tells(&serde_json::from_value(body).unwrap())
        };
        let plain = || json!({});
        let named = || json!({ "mentions": [{ "id": "1", "username": "me" }] });
        // nothing chosen goes by the server, unless that is a big one
        assert!(told(&mut cache, "21", plain()));
        assert!(!told(&mut cache, "21", json!({ "flags": 4096 })), "sent without telling anybody");
        assert!(!told(&mut cache, "21", json!({ "author": { "id": "1", "username": "me" } })));
        cache.apply("GUILD_UPDATE", &guild(0, 9_000)).unwrap();
        assert!(!told(&mut cache, "21", plain()) && told(&mut cache, "21", named()));

        let choose = |cache: &mut Cache, server: u8, category: u8| {
            let body = json!({ "guild_id": "10", "message_notifications": server,
                "channel_overrides": [{ "channel_id": "20", "message_notifications": category }] });
            cache.apply("USER_GUILD_SETTINGS_UPDATE", &body).unwrap();
        };
        choose(&mut cache, 0, 3);
        assert!(told(&mut cache, "21", plain()));
        choose(&mut cache, 2, 3);
        assert!(!told(&mut cache, "21", named()));
        // the nearest one that says something is the one that counts
        choose(&mut cache, 2, 1);
        assert!(told(&mut cache, "21", named()) && !told(&mut cache, "22", plain()));
        cache.apply("THREAD_MEMBER_UPDATE", &json!({ "id": "22", "guild_id": "10", "user_id": "1", "flags": 3 })).unwrap();
        assert!(told(&mut cache, "22", plain()));
        // and a mute is more than any of them
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &json!({ "guild_id": "10", "muted": true, "message_notifications": 0 })).unwrap();
        assert!(!told(&mut cache, "22", named()));
    }

    #[test]
    fn what_was_said_in_a_server_nobody_looks_at_is_new_and_not_read() {
        let channels = json!([{ "id": "11", "type": 0, "name": "general", "last_message_id": "50" }]);
        let roles = json!([{ "id": "10", "name": "@everyone", "permissions": "1024" }]);
        let mut cache = ready(json!([server("10", channels, roles)]));
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "11", "message_id": "50" })).unwrap();
        assert!(!cache.is_unread(ChannelId(11)));
        let body = json!({ "guild_id": "10", "channel_unread_updates": [{ "id": "11", "last_message_id": "60" }, { "id": "404", "last_message_id": "9" }] });
        cache.apply("CHANNEL_UNREAD_UPDATE", &body).unwrap();
        assert!(cache.is_unread(ChannelId(11)));
        assert_eq!(cache.read_state(ChannelId(11)).unwrap().last_message_id, Some(MessageId(50)));
        // and it is read by reading it
        cache.apply("MESSAGE_ACK", &json!({ "channel_id": "11", "message_id": "60" })).unwrap();
        assert!(!cache.is_unread(ChannelId(11)));
    }

    #[test]
    fn a_voice_channel_is_full_when_it_holds_no_more() {
        let mut cache = Cache::new();
        cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })).unwrap();
        cache.apply("CHANNEL_CREATE", &json!({ "id": "30", "guild_id": "10", "type": 2, "name": "lounge", "user_limit": 2 })).unwrap();
        for user in ["1", "2"] {
            cache.apply("VOICE_STATE_UPDATE", &json!({ "guild_id": "10", "user_id": user, "channel_id": "30" })).unwrap();
        }
        assert!(!cache.is_full(ChannelId(30)), "whoever is in it already has a place");
        cache.apply("VOICE_STATE_UPDATE", &json!({ "guild_id": "10", "user_id": "3", "channel_id": "30" })).unwrap();
        assert!(cache.is_full(ChannelId(30)));
        cache.apply("CHANNEL_UPDATE", &json!({ "id": "30", "guild_id": "10", "type": 2, "name": "lounge", "user_limit": 0 })).unwrap();
        assert!(!cache.is_full(ChannelId(30)));
    }

    #[test]
    fn only_the_emoji_an_account_can_use_are_offered() {
        let emoji = |id: u64, more: Value| {
            let mut one = json!({ "id": id.to_string(), "name": format!("e{id}") });
            one.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            one
        };
        let mut guild = server("10", json!([]), json!([{ "id": "10", "name": "@everyone", "permissions": "1024" }]));
        guild["emojis"] = json!([emoji(1, json!({})), emoji(2, json!({ "animated": true })), emoji(3, json!({ "available": false })),
            emoji(4, json!({ "roles": ["99"] })), emoji(5, json!({ "roles": ["31"] }))]);
        let mut cache = ready(json!([guild]));
        let names = |cache: &Cache| cache.usable_emojis(GuildId(10)).filter_map(|emoji| emoji.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&cache), ["e1", "e5"]);
        cache.apply("USER_UPDATE", &json!({ "id": "1", "username": "me", "premium_type": 2 })).unwrap();
        assert_eq!(names(&cache), ["e1", "e2", "e5"]);
        let turn = cache.emoji_turn();
        cache.apply("GUILD_EMOJIS_UPDATE", &json!({ "guild_id": "10", "emojis": [emoji(6, json!({}))] })).unwrap();
        assert_eq!(names(&cache), ["e6"]);
        assert_ne!(cache.emoji_turn(), turn);
    }

    #[test]
    fn a_timeout_leaves_looking_and_nothing_else() {
        let everyone = json!([{ "id": "10", "name": "@everyone", "permissions": "3072" }, { "id": "31", "name": "mine", "permissions": "0" }]);
        let channels = json!([{ "id": "11", "type": 0, "name": "general" }]);
        let mut cache = ready(json!([server("10", channels, everyone)]));
        let can = |cache: &Cache| cache.granted(GuildId(10), cache.channel(ChannelId(11))).expect("known");
        assert_ne!(can(&cache) & permission::SEND, 0);
        let held = json!({ "guild_id": "10", "user": { "id": "1", "username": "me" }, "roles": ["31"], "communication_disabled_until": "2999-01-01T00:00:00+00:00" });
        cache.apply("GUILD_MEMBER_UPDATE", &held).unwrap();
        assert_eq!(can(&cache), permission::VIEW);
    }
}

