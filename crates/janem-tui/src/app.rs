//! View state: everything the interface owns, and nothing the backend owns.
//!
//! The interface never reads a socket and never holds a second copy of discord
//! state. It draws from a [`Snapshot`], which the backend adapter fills from the
//! cache and from events, and it keeps only what is genuinely its own: which pane
//! has focus, which row is selected, what is in the composer, and what is on
//! screen right now.

use crate::plain::plain;
use crate::theme::Theme;

/// which pane has the keyboard
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// the server rail
    Guilds,
    /// the channel list
    Channels,
    /// the message list
    Messages,
    /// the member list
    Members,
}

/// the connection state the status line draws
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Connection {
    /// opening the first socket
    #[default]
    Connecting,
    /// identified
    Ready,
    /// dropped and retrying; `resumable` says whether discord will replay what was
    /// missed, which is the difference between a blip and a gap
    Reconnecting {
        /// will the next attempt pick the session back up
        resumable: bool,
    },
    /// stopped, with the backend's reason when it has one
    Offline {
        /// why it stopped, in the backend's words
        reason: String,
    },
    /// the token is dead, and this is what the backend said when it found out
    AuthFailed {
        /// why, in the backend's words
        reason: String,
    },
}

impl Connection {
    /// the short label for the status line
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Ready => "ready",
            Self::Reconnecting { .. } => "reconnecting",
            Self::Offline { .. } => "offline",
            Self::AuthFailed { .. } => "auth failed",
        }
    }
}

/// how a notice reads
///
/// a card that says a message was sent and a card that says it was not are not the same
/// news, and the colour of the card is the fastest way to say which is which
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notice {
    /// just news
    #[default]
    Said,
    /// something worked
    Done,
    /// something did not
    Wrong,
}

/// one row in the server rail
#[derive(Debug, Clone)]
pub struct GuildRow {
    /// guild id as a string, for the adapter
    pub id: String,
    /// what to draw
    pub name: String,
    /// unread channels inside
    pub unread: u32,
    /// mentions inside
    pub mentions: u32,
}

/// one row of the server rail: a folder, or a server standing on its own
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderRow {
    /// the folder's own number, or nothing for a server on its own
    pub id: Option<String>,
    /// what it is called, when it is called anything
    pub name: Option<String>,
    /// the colour it is drawn in, as 0xRRGGBB
    pub color: Option<u32>,
    /// the servers in it, in the order they are drawn
    pub guilds: Vec<String>,
}

/// one person sitting in a voice channel: who they are, and whether they are muted or
/// deafened on their own end, which is what the row has to show
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceRow {
    pub user_id: String,
    pub name: String,
    /// muted on their end, which the server said
    pub muted: bool,
    /// deafened on their end, which the server said
    pub deaf: bool,
    /// what a moderator did to them, or the channel does
    pub hush: janem_discord::model::Hush,
    /// silenced on this machine, which is ours to say
    pub local_muted: bool,
    /// how loud they are here, in percent
    pub gain: u8,
    /// talking right now, from the sound that is arriving
    pub speaking: bool,
    /// sharing their screen
    pub stream: bool,
    /// with their camera on
    pub video: bool,
}

impl VoiceRow {
    /// a row from the server's word, with nothing changed locally yet
    pub fn new(user_id: String, name: String, muted: bool, deaf: bool) -> Self {
        Self {
            user_id,
            name,
            muted,
            deaf,
            hush: Default::default(),
            local_muted: false,
            gain: 100,
            speaking: false,
            stream: false,
            video: false,
        }
    }
}

/// one row in the channel list
#[derive(Debug, Clone)]
pub struct ChannelRow {
    /// channel id as a string
    pub id: String,
    /// what to draw
    pub name: String,
    /// a category header rather than a channel
    pub is_category: bool,
    /// a voice channel
    pub is_voice: bool,
    /// a forum, where the posts are threads rather than messages
    pub is_forum: bool,
    /// an announcement channel, which the server posts in and people read
    pub is_news: bool,
    /// a stage channel, where a few speak and everybody else listens
    pub is_stage: bool,
    /// a dm with more than one person in it, so its name is a list of names rather than one
    pub is_group: bool,
    /// unread
    pub unread: bool,
    /// mentions
    pub mentions: u32,
    /// seconds between messages, when the channel has a slow mode
    pub slow_mode: u64,
    /// whether the person this is a conversation with is around, when it is one with a person
    /// and discord has said
    pub around: Option<&'static str>,
    /// a channel this account may not view. it is listed, because a room that is there and
    /// shut is a different thing from one that is not there, and it cannot be read
    pub closed: bool,
}

/// a thread the server says is active, as the switcher lists it
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadRow {
    /// the thread's own channel id
    pub id: String,
    /// what it is called
    pub name: String,
    /// the channel it hangs off, so a row can say where it lives
    pub parent: String,
    /// that channel's id, so the channel's own row can count the threads under it
    pub parent_id: String,
    /// unread
    pub unread: bool,
    /// the newest message's id, which is what the server sorts an active thread by: the
    /// ids are snowflakes, so a list can put the thread that moved last at the top
    /// without asking any clock what time it is
    pub last: String,
    /// what that message said, so the list reads as conversations rather than names. the id
    /// above is for sorting; this is for reading
    pub last_words: String,
    /// how many messages it holds, when the server has said. a thread nobody has written in
    /// says nothing rather than saying zero
    pub messages: Option<u32>,
    /// how many people are in it, when the server has said
    pub people: Option<u32>,
    /// the tags the forum it was posted in puts on it, by name
    pub tags: Vec<String>,
    /// how many reactions the newest message has, across every emoji
    pub reactions: u32,
}

/// one file janem went and fetched, and where it stands
#[derive(Debug, Clone, Default)]
pub struct DownloadRow {
    /// the file's name
    pub name: String,
    /// what became of it
    pub state: DownloadState,
}

/// how a fetch ended
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadState {
    /// asked for, and this much of it has come; the whole file too, when the server said how
    /// big it is
    Fetching {
        /// the bytes here now
        got: u64,
        /// the bytes there will be, when the server said
        total: Option<u64>,
    },
    /// on disk, at this path
    Saved(String),
    /// it did not land, and this is why
    Failed(String),
}

impl Default for DownloadState {
    /// a row is fetching from the moment it is made, with nothing come yet
    fn default() -> Self {
        DownloadState::Fetching { got: 0, total: None }
    }
}

/// one post in a forum, as the channel list draws it
#[derive(Debug, Clone, Default)]
pub struct PostRow {
    /// the post's thread id
    pub id: String,
    /// its title
    pub title: String,
    /// the tags it carries, by name
    pub tags: Vec<String>,
}

/// order the member list the way discord shows it: everyone who is around first, then
/// the people who are not, keeping the server's own order inside each group
///
/// idle and do not disturb are in the first group, because both still mean the person is
/// there. the sort is stable, so nothing shuffles when a dot changes
pub fn group_members(members: &mut [MemberRow]) {
    members.sort_by_key(|member| {
        let offline = u8::from(member.status == "offline");
        // offline people are one group at the end whatever their roles are, which is what
        // discord does: a role says what somebody is, not whether they are here
        let role = if offline == 1 {
            0
        } else {
            -i64::from(member.role_position)
        };
        (offline, role)
    });
}

/// somebody sitting in a voice channel that is not the one being listened to
///
/// the call you are in has a richer row of its own, with speaking and a volume; this is
/// what the channel list can say about everybody else
#[derive(Debug, Clone, Default)]
pub struct VoiceElsewhere {
    /// what to call them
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

/// one message row, already formatted for the width it will be drawn at
#[derive(Debug, Clone, Hash)]
pub struct MessageRow {
    /// message id as a string
    pub id: String,
    /// who wrote it
    pub author: String,
    /// and which account that is, or nothing for what no account wrote
    pub author_id: String,
    /// was that the signed-in account
    pub mine: bool,
    /// the two characters drawn in the avatar block
    pub initials: String,
    /// a colour index 0..8 picked from the author id, so it is stable per user
    pub author_hue: u8,
    /// the time, already formatted
    pub time: String,
    /// when it was sent, in whole seconds since the epoch, so two messages can be
    /// compared rather than only shown
    pub at: Option<i64>,
    /// the body
    pub body: String,
    /// the body as it was written, when that is not how it reads: a time is a code in it
    pub written: Option<String>,
    /// is it words somebody wrote here: what discord says itself, and what was passed on, cannot
    /// be changed even by whoever it is put down to
    pub can_edit: bool,
    /// was it edited
    pub edited: bool,
    /// is it pinned in its channel
    pub pinned: bool,
    /// does it mention you
    pub mentions_me: bool,
    /// a send that has not been confirmed yet
    pub pending: bool,
    /// a send that failed
    pub failed: bool,
    /// reaction summary, like `catjam 3`
    pub reactions: Vec<String>,
    /// the same ones as they are shown in a list and as they are sent
    pub reacted: Vec<(String, String)>,
    /// every file the message carries, each as a name and a size, in the order they
    /// were sent
    pub attachments: Vec<String>,
    /// a poll's answers, by id, so a number key can vote for one
    pub poll_answers: Vec<(u32, String)>,
    /// lines an embed, a sticker or a poll adds under the body
    pub extras: Vec<String>,
    /// the local image files to draw under the message, in the order they were sent
    ///
    /// a list rather than one, because a post with four screenshots is four pictures
    /// and drawing only the first one is a quiet lie about what was posted
    pub medias: Vec<String>,
    /// where the cdn has the pictures, in the same order, for fetching them
    pub attachment_urls: Vec<String>,
    /// is the attachment a picture, so it is worth fetching to draw
    pub attachment_is_image: bool,
    /// the thread hung off this message, when it has one
    pub thread_id: Option<String>,
    /// the message this one answers, as (its id, who wrote it), when it is a reply
    pub reply_to: Option<(String, String)>,
    /// whose picture is beside it, as discord files it: the account, a slash, the picture
    pub face: Option<String>,
    /// what the codes in the body stand for: `<@12>` and the name of whoever that is
    pub names: Vec<(String, String)>,
    /// the emoji of each reaction, when somebody made it: its id
    pub reaction_ids: Vec<Option<String>>,
    /// which of them the signed-in account made, in the same order as `reacted`, so picking
    /// one you already made takes it off instead of putting it on a second time
    pub reactions_mine: Vec<bool>,
}

impl MessageRow {
    /// did the account already react with this one, given as it is sent: `name:id` for a
    /// custom emoji and the glyph for a unicode one
    pub fn reacted_with(&self, emoji: &str) -> bool {
        self.reacted
            .iter()
            .enumerate()
            .any(|(at, (_, sent))| sent == emoji && self.reactions_mine.get(at).copied().unwrap_or(false))
    }

    /// is there a spoiler in it: words, a card, or a picture
    pub fn hides(&self) -> bool {
        crate::markdown::hides(&self.body)
            || self.extras.iter().any(|line| crate::markdown::card_hides(line))
            || self.medias.iter().any(|path| hidden_file(path))
    }
}

/// is a file one that somebody hid, which discord says by how its name begins. the copy of it
/// here has the id of its message before that
pub fn hidden_file(path: &str) -> bool {
    name_of(path).contains("SPOILER_")
}

/// what the composer is suggesting as you type
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Autocomplete {
    /// the character the token starts with: `@`, `#` or `:`
    pub trigger: char,
    /// what has been typed after it
    pub query: String,
    /// what the box is asking for, when that is more than the token it is replacing:
    /// the name of the command option whose values are being offered
    pub title: Option<String>,
    /// the byte the token starts at, so accepting replaces exactly the token
    pub start: usize,
    /// what can be inserted, as (what is shown, what goes in the message)
    pub items: Vec<(String, String)>,
    /// what discord calls each of them, for the ones that stand for somebody or somewhere.
    /// two people can have the same name, and the one that was picked is the one meant
    pub codes: Vec<String>,
    /// the highlighted row
    pub selected: usize,
}

impl Autocomplete {
    /// the row that would be inserted if enter were pressed
    pub fn picked(&self) -> Option<&(String, String)> {
        self.items.get(self.selected)
    }

    /// move the highlight, clamped
    pub fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
    }
}

/// the questions a server asks when somebody joins: one row for each, with the answers it
/// offers under it. a question the server insists on says so, because that is the one holding
/// the box shut
fn onboarding_items(app: &App) -> Vec<OverlayItem> {
    let mut rows = Vec::new();
    for prompt in &app.snapshot.onboarding {
        rows.push(OverlayItem {
            label: format!(
                "{}{}",
                prompt.title,
                if prompt.required { " (must answer)" } else { "" }
            ),
            key: None,
            description: Some(if prompt.dropdown { "one of these".to_owned() } else { "any of these".to_owned() }),
        });
        for option in &prompt.options {
            let ticked = app
                .onboarding_picks
                .get(&prompt.id)
                .is_some_and(|picked| picked.iter().any(|id| *id == option.id));
            rows.push(OverlayItem {
                label: format!("{}{}", if ticked { "\u{2713} " } else { "  " }, option.title),
                key: None,
                description: Some(gives(option)),
            });
        }
    }
    // the answers are ticked here and cannot be sent: the last row says so rather than a key
    // that looks like it sends and does nothing
    rows.push(OverlayItem {
        label: "send these answers".to_owned(),
        key: None,
        description: Some("discord publishes no way to record them".to_owned()),
    });
    rows
}

/// what taking an answer gives, in the words a person reads
fn gives(option: &janem_discord::PromptOption) -> String {
    let mut parts = Vec::new();
    for (count, one, many) in [
        (option.roles.len(), "role", "roles"),
        (option.channels.len(), "channel", "channels"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {}", if count == 1 { one } else { many }));
        }
    }
    if parts.is_empty() {
        "gives nothing extra".to_owned()
    } else {
        format!("gives {}", parts.join(", "))
    }
}

/// the day a message belongs to, in the words a person thinks in
///
/// today and yesterday are said as words, because that is how someone reading a
/// conversation they are part of thinks about it, and anything older gets its date so
/// there is nothing to work out. an empty string is a message with no time at all,
/// which is a message that came from somewhere that does not say
pub fn day_label(at: i64, now: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    // the hour the clocks go back has two of every minute, and `single` gives up on both of
    // them: a message from that hour would have no day over it at all
    let Some(when) = Local.timestamp_opt(at, 0).earliest() else {
        return String::new();
    };
    let day = when.date_naive();
    if let Some(today) = Local
        .timestamp_opt(now, 0)
        .single()
        .map(|now| now.date_naive())
    {
        if day == today {
            return "today".to_owned();
        }
        if Some(day) == today.pred_opt() {
            return "yesterday".to_owned();
        }
    }
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let month = MONTHS[(day.month0() as usize).min(11)];
    format!("{} {month} {}", day.day(), day.year())
}

/// one thing worth telling someone about: a mention, or a dm
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow {
    /// the server it happened in, or `dm` for a direct message, so the list can be
    /// asked about one server
    pub guild: String,
    /// what that server is called, empty for a direct message, so a row can say where
    /// it happened when the list is showing every server
    pub guild_name: String,
    /// the channel it happened in
    pub channel: String,
    /// what that channel is called
    pub channel_name: String,
    /// who said it
    pub author: String,
    /// the first line of it
    pub preview: String,
    /// the message itself, so a pick can jump to it
    pub message_id: String,
    /// it waits to be read and is not brought up, because that was asked for or it was sent so
    pub quiet: bool,
}

/// one row in the member list
#[derive(Debug, Clone)]
pub struct MemberRow {
    /// the member's id, so a card can act on the right person
    pub id: String,
    /// their role names, highest first
    pub roles: Vec<String>,
    /// when they joined, as a date
    pub joined: Option<String>,
    /// display name
    pub name: String,
    /// the name of the account, which somebody may know them by instead
    pub username: String,
    /// what this server calls them, when it calls them something else
    pub nick: Option<String>,
    /// the hash of the picture on the account, when there is one
    pub avatar: Option<String>,
    /// online, idle, dnd or offline
    pub status: String,
    /// role colour, when the member has one
    pub role_color: Option<(u8, u8, u8)>,
    /// where their highest role sits in the server's own order, and 0 when they have
    /// none. the member list groups people by it, so the order is the server's rather
    /// than the alphabet's
    pub role_position: i32,
    /// a bot
    pub bot: bool,
    /// what they are doing, a line for each thing
    pub doing: String,
}

/// a name being typed after an @, and how far looking for it on discord has got
#[derive(Debug, Clone)]
pub struct NameSearch {
    /// the server it is typed in
    pub guild: String,
    /// what of it is there, in small letters
    pub needle: String,
    /// when it came to be that
    pub since: std::time::Instant,
    /// it was settled whether to ask discord
    pub done: bool,
    /// the suggestions were closed, and stay closed
    pub shut: bool,
}

/// a word being typed that the app behind a command has choices for
#[derive(Debug, Clone)]
pub struct ChoiceSearch {
    /// the line up to the cursor
    pub line: String,
    /// when it came to be that
    pub since: std::time::Instant,
    pub asked: bool,
    /// the suggestions were closed, and stay closed
    pub shut: bool,
}

/// where the search box looks: the channel being read, the whole server, or the people in it
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchScope {
    #[default]
    Channel,
    Server,
    People,
}

/// everything the interface draws, in one plain struct
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// the connection state
    pub connection: Connection,
    /// the signed-in account's name
    pub me: String,
    /// and its id, because a name is not only one person's
    pub me_id: String,
    /// the server rail
    pub guilds: Vec<GuildRow>,
    /// the channel list for the selected guild
    pub channels: Vec<ChannelRow>,
    /// the messages for the selected channel, oldest first
    pub messages: Vec<MessageRow>,
    /// the messages something is missing right after, which is asked for on the way across
    pub gaps: Vec<String>,
    /// the questions the server under the cursor asks when somebody joins
    pub onboarding: Vec<janem_discord::Prompt>,
    /// and whether one of them is still owed, which is what holds the box shut
    pub onboarding_owed: bool,
    /// how much discord takes in one message here. it refuses more, so the box counts towards
    /// it and the send stops short of the refusal rather than finding out after
    pub limits: janem_discord::Limits,
    /// the member list
    pub members: Vec<MemberRow>,
    /// who the conversation being read is with, when it is not in a server
    pub party: Vec<MemberRow>,
    /// how many people the server has altogether, which is more than the list until
    /// every page of them has been asked for
    pub member_count: u32,
    /// who is sitting in voice, by channel id, for every channel but the one in the call
    pub voice_rooms: Vec<(String, Vec<VoiceElsewhere>)>,
    /// the conversations with a call going on in them, by id
    pub calls: Vec<String>,
    /// what this account has with somebody, as discord numbers it, and whether it ignores them
    pub relations: std::collections::BTreeMap<u64, (i64, bool)>,
    /// the channel's pins, as (message id, one line about it)
    pub pins: Vec<(String, String)>,
    /// gifs for the picker, as (title, the url to send, how big it is)
    pub gifs: Vec<(String, String, String)>,
    /// the categories the picker's strip offers, by name, in the order the server put them
    pub gif_categories: Vec<String>,
    /// stickers for the picker, as (the line to show, the id to send)
    pub stickers: Vec<(String, String)>,
    /// the slash commands this channel offers, in the order discord lists them
    pub commands: Vec<CommandRow>,
    /// the posts of the forum being read
    pub posts: Vec<PostRow>,
    /// the active threads of the server being read
    pub threads: Vec<ThreadRow>,
    /// the direct messages, whatever the rail is showing, so a list can offer them
    /// beside the channels of a server
    pub dms: Vec<ChannelRow>,
    /// when a thread is being read, the channel it hangs off as (id, name), so the
    /// header can say where the reader is and esc can take them there
    pub thread_parent: Option<(String, String)>,
    /// mentions and dms that want attention, newest first
    pub inbox: Vec<InboxRow>,
    /// what the last search found, as (message id, one line about it)
    pub search_results: Vec<(String, String)>,
    /// who is typing, by name
    pub typing: Vec<String>,
    /// the channel's name for the header
    pub channel_name: String,
    /// the channel's topic, when it has one
    pub channel_topic: Option<String>,
    /// something was pinned here since the pins were last looked at
    pub new_pins: bool,
    /// heartbeat round trip, when we have one
    pub latency_ms: Option<u128>,
    /// this server's own emoji, the ones people actually use
    pub emojis: Vec<EmojiRow>,
    /// the roles of the server being read, for calling one by its name
    pub roles: Vec<RoleRow>,
}

/// a slash command the composer can suggest
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandRow {
    pub id: String,
    /// the app it belongs to
    pub app: String,
    /// what it is called, without the slash
    pub name: String,
    /// the one line that says what it does
    pub description: String,
    /// what it asks for, in the order it asks
    pub options: Vec<CommandOptionRow>,
}

/// what janem does itself with a slash: the name, what it is for, and what it takes
pub const OWN_COMMANDS: &[(&str, &str, &str)] = &[
    ("find", "look for messages everywhere in here", "words, and from: in: has: mentions: before: after:"),
    ("attach", "send a file, or pick one from a list", "a path, and what to say with it"),
    ("nick", "change what you are called in this server", "a name"),
    ("pronouns", "change the pronouns on your profile", "your pronouns"),
    ("note", "keep a note on whoever is picked in the people list", "the note, that only you see"),
    ("me", "say what you are doing", "what you are doing"),
    ("spoiler", "hide the words until somebody wants to see them", "the words to hide"),
    ("tts", "have the words read aloud", "the words"),
    ("shrug", "put a shrug after the words", ""),
    ("tableflip", "throw a table after the words", ""),
    ("unflip", "put the table back after the words", ""),
];

/// what the words after a command name still want
#[derive(Debug, Clone, Copy)]
pub enum Wanted<'a> {
    /// one option, which may name the values it takes
    One(&'a CommandOptionRow),
    /// a pick between subcommands, which is a menu rather than an option
    Menu(&'a [CommandOptionRow]),
}

/// the words after a command's name, each with where it starts and whether it is done. words
/// between quotes are one word, and a quote that is still open holds everything after it
fn command_words(args: &str) -> Vec<(usize, &str, bool)> {
    let mut words = Vec::new();
    let mut at = 0;
    loop {
        at += args[at..].len() - args[at..].trim_start().len();
        let rest = &args[at..];
        if rest.is_empty() {
            return words;
        }
        let spaced = |after: &str| after.starts_with(char::is_whitespace);
        let (word, long) = match rest.strip_prefix('"').map(|inside| (inside, inside.split_once('"'))) {
            Some((inside, None)) => (inside, rest.len()),
            Some((_, Some((word, after)))) if after.is_empty() || spaced(after) => (word, rest.len() - after.len()),
            _ => {
                let word = rest.split(char::is_whitespace).next().unwrap_or(rest);
                (word, word.len())
            }
        };
        words.push((at, word, spaced(&rest[long..])));
        at += long;
    }
}

impl CommandRow {
    /// the option at the end of the line that the app behind the command has words for: where in
    /// the line its value starts, and what of it is there
    pub fn completing<'a>(&self, args: &'a str) -> Option<(&CommandOptionRow, usize, &'a str)> {
        let words = command_words(args);
        let mut level: &[CommandOptionRow] = &self.options;
        let mut at = 0;
        while level.iter().any(CommandOptionRow::is_subcommand) {
            let (_, word, _) = words.get(at).filter(|(.., done)| *done)?;
            level = &level.iter().find(|option| option.name.eq_ignore_ascii_case(word))?.options;
            at += 1;
        }
        let done = words.iter().filter(|(.., done)| *done).count();
        let last = level.len().checked_sub(1)?;
        let (option, start) = if done - at <= last {
            (&level[done - at], words.get(done).map_or(args.len(), |(start, ..)| *start))
        } else {
            // the last thing a command asks for is the rest of the line, unless that was quoted
            let (start, ..) = *words.get(at + last)?;
            let whole = level[last].kind == 3 && !args[start..].starts_with('"');
            (level.get(last).filter(|_| whole)?, start)
        };
        let typed = &args[start..];
        Some((option, start, typed.strip_prefix('"').unwrap_or(typed))).filter(|(option, ..)| option.autocomplete)
    }

    /// what the words after the name still want
    ///
    /// a word with no space after it is the one being typed, and a word followed by a
    /// space is done. a level made of subcommands is a menu: its word picks one, and what
    /// that one holds is asked for in the words after it, so a command that is really a
    /// menu is answered a level at a time instead of all at once
    pub fn wanted(&self, args: &str) -> Option<Wanted<'_>> {
        let words = command_words(args);
        let done = words.iter().filter(|(.., done)| *done).count();
        let words: Vec<&str> = words.iter().map(|(_, word, _)| *word).collect();
        let mut level: &[CommandOptionRow] = &self.options;
        let mut at = 0;
        loop {
            if level.iter().any(CommandOptionRow::is_subcommand) {
                let picked = words.get(at).and_then(|word| {
                    level
                        .iter()
                        .find(|option| option.name.eq_ignore_ascii_case(word))
                });
                // a subcommand counts only once its name is a whole word: until then that
                // word is still being typed, and the menu is what is being asked for
                match picked {
                    Some(sub) if done > at => {
                        if sub.options.is_empty() {
                            return None;
                        }
                        level = &sub.options;
                        at += 1;
                        continue;
                    }
                    _ => return Some(Wanted::Menu(level)),
                }
            }
            return level.get(done.saturating_sub(at)).map(Wanted::One);
        }
    }

    /// what that is, in the words a person types
    ///
    /// a choice names its values, because they are the only words the command will take
    /// there, and an option that takes anything says only what it wants
    pub fn wanted_next(&self, args: &str) -> Option<String> {
        Some(match self.wanted(args)? {
            Wanted::Menu(level) => {
                let names: Vec<&str> = level.iter().map(|option| option.name.as_str()).collect();
                format!("one of {}", names.join(", "))
            }
            Wanted::One(option) if option.choices.is_empty() => option.name.clone(),
            Wanted::One(option) => format!("{}: {}", option.name, option.choices.join(", ")),
        })
    }

    /// the values the word being typed can be, and what the box offering them is about
    ///
    /// a menu offers its subcommands the same way a choice offers its values, so a
    /// command with a menu in it needs nothing memorised either. none when the word is
    /// one the command takes freely, or when it has nothing left to ask for
    pub fn values_for(&self, args: &str) -> Option<(String, Vec<String>)> {
        match self.wanted(args)? {
            Wanted::Menu(level) => Some((
                self.name.clone(),
                level.iter().map(|option| option.name.clone()).collect(),
            )),
            Wanted::One(option) if !option.choices.is_empty() => {
                Some((option.name.clone(), option.choices.clone()))
            }
            Wanted::One(_) => None,
        }
    }
}

/// one thing a slash command asks for
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOptionRow {
    /// what the command calls it
    pub name: String,
    /// discord's number for the kind: 1 is a subcommand, 2 a group of them, and the rest
    /// are values of one sort or another
    pub kind: u8,
    /// whether the command will run without it
    pub required: bool,
    /// the app behind it has words to offer, which depend on what is typed
    pub autocomplete: bool,
    /// the values it will take, when it only takes some
    pub choices: Vec<String>,
    /// what a subcommand asks for, once it is picked
    pub options: Vec<CommandOptionRow>,
}

impl CommandOptionRow {
    /// whether this is a subcommand rather than a value, which makes the level it sits in
    /// a menu to pick from
    pub fn is_subcommand(&self) -> bool {
        self.kind == 1 || self.kind == 2
    }
}

/// one of a server's roles
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleRow {
    pub id: String,
    pub name: String,
    /// whether anybody may call it
    pub mentionable: bool,
}

/// one of a server's custom emoji
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmojiRow {
    /// the snowflake, which is what makes it this emoji and not another with the
    /// same name on another server
    pub id: String,
    /// what it is called
    pub name: String,
    /// whether it moves, which changes how it is written in a message
    pub animated: bool,
}

impl EmojiRow {
    /// the text a reaction sends: `name:id`, which is how discord names a custom emoji
    pub fn reaction(&self) -> String {
        format!("{}:{}", self.name, self.id)
    }

    /// the text that draws it inside a message
    pub fn mention(&self) -> String {
        if self.animated {
            format!("<a:{}:{}>", self.name, self.id)
        } else {
            format!("<:{}:{}>", self.name, self.id)
        }
    }
}

/// which screen is up
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// signing in
    Login(janem_discord::SignIn),
    /// the client itself
    Main,
}

impl Default for Screen {
    fn default() -> Self {
        Self::Login(janem_discord::SignIn::default())
    }
}

/// what the settings screen says: the things that are true right now
///
/// a settings screen full of static text is a lie waiting to happen, so every line
/// here comes from the running client or from the file it would be read from
fn settings_items(app: &App) -> Vec<OverlayItem> {
    let line = |label: &str, value: String| OverlayItem {
        label: label.to_owned(),
        key: None,
        description: Some(value),
    };
    let mut items = vec![
        line("version", env!("CARGO_PKG_VERSION").to_owned()),
        OverlayItem {
            label: "account".to_owned(),
            key: Some("enter".to_owned()),
            description: Some(account_line(app)),
        },
        line("connection", format!("{:?}", app.snapshot.connection).to_lowercase()),
        line(
            "latency",
            app.snapshot
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "no heartbeat yet".to_owned()),
        ),
        line("servers", app.snapshot.guilds.len().to_string()),
        line("channels here", app.snapshot.channels.iter().filter(|row| !row.is_category).count().to_string()),
        OverlayItem {
            label: "images".to_owned(),
            key: Some("enter".to_owned()),
            // what is asked for, rather than what was resolved when the terminal was last
            // asked: the row is the setting, and it has to say what the arrows just did. the
            // key column is narrow, so the arrows are said here rather than cut to a letter
            description: Some(format!(
                "{} - left and right move it",
                crate::media::pictures_line(crate::media::terminal(&app.images).0)
            )),
        },
        OverlayItem {
            label: "playing".to_owned(),
            key: Some("enter".to_owned()),
            // what discord shows under the account's name, and nothing when it has said nothing
            description: Some(
                app.playing_now
                    .clone()
                    .unwrap_or_else(|| "nothing - enter says what you are playing".to_owned()),
            ),
        },
    ];
    // the two that can be changed right here, with the value they have now
    items.push(OverlayItem {
        label: "status".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(match app.settings.activity.as_deref() {
            Some(activity) => format!("{} - {activity}", app.settings.status),
            None => app.settings.status.clone(),
        }),
    });
    items.push(OverlayItem {
        label: "custom status".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(
            app.settings
                .activity
                .clone()
                .unwrap_or_else(|| "none, enter to set one".to_owned()),
        ),
    });
    items.push(OverlayItem {
        label: "theme".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(format!("{} - {}", app.theme.look().name(), app.theme.look().recipe().about)),
    });
    items.push(OverlayItem {
        label: "scenery".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(if app.scenery {
            "on - the theme's scene moves in the empty places".to_owned()
        } else {
            "off - empty places stay empty".to_owned()
        }),
    });
    items.push(OverlayItem {
        label: "single colours".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(match &app.theme_path {
            Some(path) => format!(
                "{} colours, saved to {}",
                crate::theme::Token::ALL.len(),
                path.display()
            ),
            None => format!(
                "{} colours, no file to save them in",
                crate::theme::Token::ALL.len()
            ),
        }),
    });
    items.push(OverlayItem {
        label: "notifications".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(if app.settings.notifications {
            "on - a mention or a dm pops up on the desktop".to_owned()
        } else {
            "off - nothing pops up, the inbox still counts them".to_owned()
        }),
    });
    // a filter you cannot hear is worth a line that says it is on, because the
    // alternative is wondering whether the microphone is the reason a call sounds bad
    items.push(OverlayItem {
        label: "noise filter".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(if app.settings.noise_suppression {
            "on - the room is taken out of the microphone".to_owned()
        } else {
            "off - the microphone sends what it hears".to_owned()
        }),
    });
    // the servers have a width the keys can change; this is the row that says so and
    // cycles it, so the key and the file are not the only ways
    items.push(OverlayItem {
        label: "servers wide".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(format!(
            "{} columns now, enter cycles them",
            crate::ui::grid::rail_cells(app.rail_width.get(), app.regions.get().window)
        )),
    });
    items.push(OverlayItem {
        label: "motion".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(if app.settings.motion {
            "on - lists glide and popups open".to_owned()
        } else {
            "off - everything is simply there".to_owned()
        }),
    });
    // the key that talks in a call, taken here rather than only by editing the file
    items.push(OverlayItem {
        label: "talk key".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(format!(
            "{}, enter to press another",
            app.keymap.keys_label(crate::keymap::Binding::PushToTalk)
        )),
    });
    for (label, on, when_on, when_off) in [
        ("24 hour time", app.settings.clock24, "on - 17:05", "off - 5:05 pm"),
        (
            "one click opens",
            app.settings.one_click,
            "on - a click goes in",
            "off - a click only picks it",
        ),
        ("pictures", app.settings.pictures, "on - drawn under the message", "off - named, and o opens them"),
        ("send typing", app.settings.typing, "on - others see the dots", "off - nobody is told"),
    ] {
        items.push(OverlayItem {
            label: label.to_owned(),
            key: Some("enter".to_owned()),
            description: Some(if on { when_on } else { when_off }.to_owned()),
        });
    }
    items.push(OverlayItem {
        label: "messages kept".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(app.settings.messages_per_channel.to_string()),
    });
    // signing out is one press to ask and a second to do it, so a stray enter in this
    // list cannot throw the session away
    items.push(OverlayItem {
        label: "sign out".to_owned(),
        key: Some("enter".to_owned()),
        description: Some(if app.confirm_signout {
            "press enter again and the session is forgotten".to_owned()
        } else {
            "forget the session and go back to signing in".to_owned()
        }),
    });
    items.push(line(
        "config",
        app.paths
            .0
            .clone()
            .unwrap_or_else(|| "the default location".to_owned()),
    ));
    items.push(line(
        "cache",
        app.paths
            .1
            .clone()
            .unwrap_or_else(|| "the default location".to_owned()),
    ));
    items.push(line(
        "keys",
        app.keymap_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "the built in defaults".to_owned()),
    ));
    if app.keymap_warnings.is_empty() {
        items.push(line("keymap problems", "none".to_owned()));
    } else {
        for warning in &app.keymap_warnings {
            items.push(line("keymap problem", warning.clone()));
        }
    }
    items.push(OverlayItem {
        label: "reload keys".to_owned(),
        key: Some("enter".to_owned()),
        description: Some("after editing the file".to_owned()),
    });
    items.sort_by_key(|item| settings_group(&item.label).0);
    items
}

/// which part of the settings a line is in: where that comes, and what it is called. what can
/// be changed comes first and what is only true comes last
pub(crate) fn settings_group(label: &str) -> (u8, &'static str) {
    match label {
        "account" | "status" | "custom status" | "sign out" => (0, "you"),
        "theme" | "scenery" | "motion" | "single colours" | "servers wide" => (1, "look"),
        "one click opens" => (2, "messages"),
        "pictures" | "24 hour time" | "send typing" | "messages kept" => (2, "messages"),
        "notifications" | "noise filter" => (3, "sound and alerts"),
        "keys" | "keymap problems" | "keymap problem" | "reload keys" | "talk key" => (4, "keys"),
        _ => (5, "about"),
    }
}

/// which heading a command goes under, and where that heading comes
fn command_group(group: &str) -> (u8, &'static str) {
    match group {
        "switch" | "search" | "inbox" => (0, "go"),
        "compose" | "any" => (1, "write"),
        "message" | "picture" => (2, "message"),
        "channel" => (3, "channel"),
        "thread" | "forum" => (4, "threads"),
        "servers" => (5, "servers"),
        "voice" => (6, "call"),
        _ => (7, "janem"),
    }
}

/// the card for whoever is selected in the member list
fn profile_items(app: &App) -> Vec<OverlayItem> {
    let Some(member) = app.snapshot.members.get(app.member_index) else {
        return vec![OverlayItem {
            label: "nobody selected".to_owned(),
            key: None,
            description: None,
        }];
    };
    let mut items = vec![
        OverlayItem {
            label: member.name.clone(),
            key: Some(member.status.clone()),
            // every role the member has, in one place, rather than the first one here
            // and the rest in a row of their own
            description: (!member.roles.is_empty()).then(|| member.roles.join(", ")),
        },
    ];
    // the handle is how somebody finds the account, and it is not the name: a card that only
    // says "aarav" leaves nothing to type into a search
    if !member.username.is_empty() && member.username != member.name {
        items.push(OverlayItem {
            label: format!("@{}", member.username),
            key: None,
            description: None,
        });
    }
    let doing = member.doing.lines().map(|line| OverlayItem {
        // never the row's own words, because what a row does goes by those
        label: "now".to_owned(),
        key: None,
        description: Some(line.to_owned()),
    });
    items.extend(doing);
    items.extend([
        OverlayItem {
            label: "dm".to_owned(),
            key: Some("enter".to_owned()),
            description: None,
        },
        OverlayItem {
            label: "start a group dm".to_owned(),
            key: Some("enter".to_owned()),
            description: Some("pick people".to_owned()),
        },
        OverlayItem {
            label: "mention".to_owned(),
            key: Some("enter".to_owned()),
            // this is the text that goes in the box, so it is shown as it will appear
            description: Some(member.name.clone()),
        },
        OverlayItem {
            label: "full profile".to_owned(),
            key: Some("enter".to_owned()),
            description: Some("bio and servers".to_owned()),
        },
        OverlayItem {
            label: "copy user id".to_owned(),
            key: Some("enter".to_owned()),
            // the id itself is not shown: it is long, and it is going to the clipboard
            description: Some("to report or link".to_owned()),
        },
    ]);

    if member.id != app.snapshot.me_id {
        items.push(OverlayItem {
            label: "friend, ignore or block".to_owned(),
            key: Some("enter".to_owned()),
            description: None,
        });
    }
    if let Some(joined) = &member.joined {
        items.push(OverlayItem {
            label: format!("joined {joined}"),
            key: None,
            description: None,
        });
    }
    if member.id == app.snapshot.me_id {
        items.push(OverlayItem {
            label: "change your bio".to_owned(),
            key: Some("enter".to_owned()),
            // the whole of it on one line, its own lines kept apart by a mark rather than
            // dropped: a bio with two lines used to show only the first, and the second was
            // on nobody's screen. the prompt's line says an empty answer clears it
            description: Some(match app.me_bio.as_deref() {
                Some(bio) if !bio.trim().is_empty() => bio
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join(" \u{00b7} "),
                _ => "no bio".to_owned(),
            }),
        });
        items.push(OverlayItem {
            label: "change your name".to_owned(),
            key: Some("enter".to_owned()),
            // what it is now; the prompt's title says the change goes across discord
            description: Some(member.name.clone()),
        });
        items.push(OverlayItem {
            label: "change your picture".to_owned(),
            key: Some("enter".to_owned()),
            // the row says whether there is one, and the prompt says what to type
            description: Some(if member.avatar.is_some() {
                "a picture is set".to_owned()
            } else {
                "no picture".to_owned()
            }),
        });
        items.push(OverlayItem {
            label: "change your pronouns".to_owned(),
            key: Some("enter".to_owned()),
            // what they are, and an empty answer clears them, which the prompt's own line
            // says; the row that changes this server's own is not this one
            description: Some(match app.me_pronouns.as_deref() {
                Some(pronouns) if !pronouns.trim().is_empty() => pronouns.to_owned(),
                _ => "none set".to_owned(),
            }),
        });
        if let Some(guild) = app.selected_guild().map(|guild| guild.id.clone()) {
            items.push(OverlayItem {
                label: "nickname".to_owned(),
                key: Some("enter".to_owned()),
                // the row changes this server's nickname, so it says what that is now rather
                // than only what an empty answer does; the prompt's own line carries that
                description: Some(member.nick.clone().unwrap_or_else(|| "the name on your account".to_owned())),
            });
            items.push(OverlayItem {
                label: "pronouns".to_owned(),
                key: Some("enter".to_owned()),
                // what this server shows, once it has answered for this server; until then
                // the row says what an empty answer does, as it did before the fetch existed
                description: Some(match app.me_guild_pronouns.as_ref() {
                    Some((answered, pronouns)) if *answered == guild => match pronouns {
                        Some(pronouns) if !pronouns.trim().is_empty() => pronouns.clone(),
                        _ => "none set".to_owned(),
                    },
                    _ => "empty clears them".to_owned(),
                }),
            });
        }
        // the card of the account the client is running is where a person looks for
        // the way out of it, so the row belongs here and not only in the settings
        items.push(OverlayItem {
            label: "sign out".to_owned(),
            key: Some("enter".to_owned()),
            description: Some(if app.confirm_signout {
                "press it again and the session goes".to_owned()
            } else {
                "asks first".to_owned()
            }),
        });
    }
    if member.bot {
        items.push(OverlayItem {
            label: "a bot".to_owned(),
            key: None,
            description: None,
        });
    }
    // your own card is a form with two halves: the account's own fields, which are true
    // everywhere, and the ones this server keeps for you. tab asks the other half, and
    // the halves are never on the screen together because one is not the other
    if member.id == app.snapshot.me_id {
        items.retain(|item| {
            let this_server =
                item.label == "nickname" || item.label == "pronouns";
            // the way out is not a field of either half, so it is on both
            item.label == "sign out" || this_server == app.card_here
        });
        if app.card_here && app.selected_guild().is_none() {
            items.insert(
                0,
                OverlayItem {
                    label: "no server open".to_owned(),
                    key: None,
                    description: Some("the account's own fields are on the other half".to_owned()),
                },
            );
        }
    }
    items
}

/// how long a notice stays: long enough to read twice, short enough not to be furniture
pub const NOTICE_LIFE: std::time::Duration = std::time::Duration::from_secs(9);

/// what a forum post's first message carries
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostPreview {
    /// the starter message's id, which is what fetches its picture
    pub message: String,
    /// where the cdn has the picture
    pub url: Option<String>,
    /// the picture once it is on this machine
    pub path: Option<String>,
    /// the name to save it under
    pub filename: Option<String>,
    /// what the post's first message said, for a post with no picture in it
    pub text: String,
}

/// how many seconds a slow mode still has to run in a channel, if any
///
/// discord counts slow mode from the last message anyone sent, which this client
/// cannot see, so the count is from the last one it sent itself: that is the one it
/// knows about and the one that gets refused first
pub fn slow_mode_wait(app: &App, channel: &str) -> Option<u64> {
    // discord's own number wins, because it is the one that will be enforced
    if let Some(until) = app.retry_at.get(channel) {
        let now = std::time::Instant::now();
        if *until > now {
            return Some((*until - now).as_secs().max(1));
        }
    }
    let row = app.snapshot.channels.iter().find(|row| row.id == channel)?;
    if row.slow_mode == 0 || app.holds(janem_discord::permission::BYPASS_SLOW_MODE) {
        return None;
    }
    let last = app.last_sent.get(channel)?;
    let spent = last.elapsed().as_secs();
    (spent < row.slow_mode).then(|| row.slow_mode - spent)
}

/// whether the wait on a channel came from discord's own rate limit rather than from
/// the channel's slow mode, so the sentence about it can name the right cause
///
/// the two are counted the same way and refused the same way, but a channel with no
/// slow mode of its own that says "slow mode" is a sentence about the wrong thing
pub fn rate_limited(app: &App, channel: &str) -> bool {
    app.retry_at
        .get(channel)
        .map(|until| *until > std::time::Instant::now())
        .unwrap_or(false)
}

pub use janem_discord::MESSAGE_LIMIT;

/// how many files one message carries. discord refuses the eleventh, so the picker
/// stops at ten and says why rather than letting an upload find out
pub const MAX_ATTACHMENTS: usize = 10;

/// the last part of a path, for naming a file without the folder it sits in
pub fn name_of(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_owned())
}

/// the name of the file a link points at, safe to save under
///
/// discord signs its links, so the name is followed by a question mark and a signature
/// that no file system wants, and the name itself was chosen by a stranger
pub fn name_in_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name: String = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|ch| if ch.is_control() || "\\:*\"<>|".contains(ch) { '_' } else { ch })
        .collect();
    if name.trim_matches(['.', ' ']).is_empty() { "attachment".to_owned() } else { name }
}

/// what the file at an address is called where janem keeps it, for a message with a real id
pub fn kept_name(message: &str, url: &str) -> Option<String> {
    let id = janem_discord::MessageId(message.parse().ok()?);
    Some(janem_discord::kept_name(id, url, &name_in_url(url)))
}

/// the files on a message, each with the copy of it that is here, if there is one
///
/// only pictures are fetched to be shown, so which copy is whose is told by its name and not
/// by where it is in the list: a zip posted ahead of a picture has no copy
pub fn files_on(row: &MessageRow) -> Vec<ViewFile> {
    let mut here: Vec<(String, &String)> = row.medias.iter().map(|path| (name_of(path), path)).collect();
    let mut files: Vec<ViewFile> = row
        .attachment_urls
        .iter()
        .map(|url| {
            let name = name_in_url(url);
            let kept = kept_name(&row.id, url);
            let at = here.iter().position(|(called, _)| *called == name || Some(called) == kept.as_ref());
            ViewFile { name, path: at.map(|at| here.remove(at).1.clone()), url: Some(url.clone()) }
        })
        .collect();
    files.extend(here.into_iter().map(|(name, path)| ViewFile { name, path: Some(path.clone()), url: None }));
    files
}

/// one file the viewer can show
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFile {
    /// what it is called
    pub name: String,
    /// where it is on this machine, once it is
    pub path: Option<String>,
    /// where discord has it, for a file that came with a message
    pub url: Option<String>,
}

/// what became of a send that came back refused
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// the refusal was for some other command, so nothing here changed
    NotMine,
    /// it is back where it was sent from, waiting for the next enter
    Back,
    /// it could not go back into this box, because the channel changed or the box has
    /// something else in it now: the words are kept as a draft there, and files are
    /// dropped rather than put under a box they were never sent from
    Gone,
}

/// one row inside an overlay
#[derive(Debug, Clone)]
pub struct OverlayItem {
    /// what the row says
    pub label: String,
    /// the key that does it, when there is one
    pub key: Option<String>,
    /// a short description on the right
    pub description: Option<String>,
}

/// the last few lines of a log file, oldest first
///
/// a file that is not there, or that cannot be read, is no lines at all: the box says so
/// rather than the interface failing to open
fn log_lines(path: &std::path::Path, most: usize) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let lines: Vec<String> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect();
    lines[lines.len().saturating_sub(most)..].to_vec()
}

#[cfg(test)]
mod log_tests {
    use super::log_lines;

    #[test]
    fn the_log_is_read_from_the_end_and_a_missing_one_is_no_lines() {
        let path = std::env::temp_dir().join(format!("janem-log-{}.txt", std::process::id()));
        let body: String = (0..12).map(|at| format!("line {at}\n")).collect();
        std::fs::write(&path, body).expect("a log to read");
        let lines = log_lines(&path, 8);
        let _ = std::fs::remove_file(&path);
        assert_eq!(lines.len(), 8, "{lines:?}");
        assert_eq!(lines.first().map(String::as_str), Some("line 4"));
        assert_eq!(lines.last().map(String::as_str), Some("line 11"));
        // a file that is not there is no lines rather than a failure
        assert!(log_lines(std::path::Path::new("no such file"), 8).is_empty());
    }
}

/// which overlay is up
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    /// every action with its key
    Palette,
    /// channels, threads and dms
    Switcher,
    /// every active thread in the server, unread first
    Threads,
    /// the links on one message, to pick one to open
    Links,
    /// what you can do to one message
    Actions,
    /// what you can do to a server, a channel or a thread
    RowActions,
    /// what discord answered
    Answers,
    /// emoji to react with
    Reactions,
    /// the questions a server asks when somebody joins
    Onboarding,
    /// a poll's answers, to tick several and send them together
    Poll,
    /// one member's card
    Profile,
    /// theme, keys, notifications, cache
    Settings,
    /// the channel's pinned messages
    Pins,
    /// mentions and dms
    Inbox,
    /// results for what has been typed
    Search,
    /// every binding, grouped
    Keymap,
    /// gifs to send
    Gifs,
    /// stickers to send
    Stickers,
    /// the leader window: one key, then one letter
    Leader,
    /// the looks, tried on as the cursor walks them
    Looks,
    /// every colour the interface uses, to change one
    Theme,
    /// the colours one token can be set to
    Colours,
    /// the accounts janem holds a session for, to switch between
    Accounts,
    /// one setting's values, to pick from
    Choice,
    /// one setting's value, typed
    Prompt,
    /// yes or no, for anything destructive
    Confirm,
    /// who goes in a group dm being started
    People,
    /// the files in a folder, for picking one to send
    Files,
    /// what can be done to the thread that is open
    ThreadEdit,
    /// the files janem has fetched, and where each one got to
    Downloads,
    /// what the client thinks it is doing, for when something looks wrong
    Debug,
    /// one picture, drawn across the pane
    Viewer,
    /// the rail's folders, to name them
    Folders,
    /// where to put the server under the cursor
    MoveToFolder,
    /// who in this server is sharing a screen or showing a camera
    Streams,
    /// everyone in the call, and how loud each one is here
    CallAudio,
}

impl OverlayKind {
    /// whether the popup always has a line to type in. on that line every letter is a
    /// letter, and the arrows walk the list over it
    pub const fn typed(self) -> bool {
        matches!(
            self,
            Self::Palette
                | Self::Switcher
                | Self::Keymap
                | Self::Prompt
                | Self::Search
                | Self::Files
                | Self::Threads
                | Self::Gifs
                | Self::Reactions
        )
    }

    /// whether typing narrows the list. a short menu is picked from rather than searched,
    /// so a letter there is one of its keys or nothing
    pub const fn filters(self) -> bool {
        self.typed()
            || matches!(
                self,
                Self::Pins
                    | Self::Inbox
                    | Self::Settings
                    | Self::Looks
                    | Self::Theme
                    | Self::Colours
                    | Self::Accounts
                    | Self::People
                    | Self::Stickers
                    | Self::Downloads
                    | Self::Folders
                    | Self::Links
            )
    }

    /// the name this overlay's own keys are filed under, when it has any. an overlay with no
    /// scope of its own reads no scoped keys
    pub const fn scope(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Poll => "poll",
            Self::Profile => "profile",
            Self::Downloads => "downloads",
            Self::Threads => "threads",
            Self::Search => "search",
            Self::Answers => "answers",
            Self::RowActions => "rowactions",
            _ => "",
        }
    }

    /// the title drawn on the frame
    pub const fn title(self) -> &'static str {
        match self {
            Self::Palette => "commands",
            Self::Switcher => "go anywhere",
            Self::Threads => "threads",
            Self::Links => "links",
            Self::Actions => "message",
            Self::RowActions => "do what",
            Self::Onboarding => "questions",
            Self::Answers => "found",
            Self::Reactions => "react",
            Self::Profile => "member",
            Self::Settings => "settings",
            Self::Pins => "pinned",
            Self::Inbox => "inbox",
            Self::Search => "search",
            Self::Keymap => "keys",
            Self::Gifs => "gifs",
            Self::Stickers => "stickers",
            Self::Leader => "leader",
            Self::Looks => "themes",
            Self::Theme => "single colours",
            Self::Colours => "pick a colour",
            Self::Accounts => "accounts",
            Self::Choice => "pick one",
            Self::Prompt => "your custom status",
            Self::Confirm => "delete this message?",
            Self::People => "who is in it",
            Self::Files => "send a file",
            Self::ThreadEdit => "thread",
            Self::Downloads => "downloads",
            Self::Debug => "what janem thinks",
            Self::Viewer => "picture",
            Self::Folders => "folders",
            Self::MoveToFolder => "put this server in",
            Self::Streams => "sharing here",
            Self::CallAudio => "the call",
            Self::Poll => "the poll",
        }
    }

    /// the hint drawn on the right of the title
    ///
    /// the two keys it names come from the keymap, so a file that moved picking or
    /// closing does not leave a hint about keys that no longer do anything
    pub fn hint(self, keymap: &crate::keymap::Keymap) -> String {
        use crate::keymap::Binding;
        let pick = keymap.keys_label(Binding::Open);
        let close = keymap.keys_label(Binding::Dismiss);
        match self {
            Self::Confirm => format!("y deletes it   {close} keeps it"),
            Self::Looks => format!("{pick} keep it   {close} put it back"),
            Self::Reactions => format!(
                "{pick} pick   1-9 pick a row   {} pin   {close} close",
                keymap.first_label(Binding::PinEmoji)
            ),
            Self::Prompt => format!("{pick} saves   {close} cancels   empty clears it"),
            // the settings rows that are levels move with the arrows, and the list says so
            // once rather than on every row of it
            Self::Settings => format!("{pick} pick   left and right step a level   {close} close"),
            Self::Inbox => format!("{pick} go   delete marks it read   {close} close"),
            // a card that only reads has nothing to pick, so it does not offer a key
            // that would do nothing
            Self::Streams | Self::Debug | Self::Keymap => format!("{close} close"),
            // the card is the one read-only popup with keys of its own, so it says them
            Self::CallAudio => format!(
                "{} louder   {} quieter   {close} close",
                keymap.keys_label(Binding::VoiceLouder),
                keymap.keys_label(Binding::VoiceQuieter)
            ),
            _ => format!("{pick} pick   {close} close"),
        }
    }
}

/// where each pane was drawn last frame
///
/// a click arrives as a column and a row and nothing else, so the interface has to
/// remember where it put things. this is written by the draw pass and read by the
/// mouse, which is why it is a cell: drawing borrows the app, and a click needs the
/// same numbers back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Regions {
    /// how wide the window was, which is what the lists take their shares of
    pub window: u16,
    /// the server rail
    pub rail: ratatui::layout::Rect,
    /// the channel list
    pub channels: ratatui::layout::Rect,
    /// the conversation
    pub messages: ratatui::layout::Rect,
    /// the member list
    pub members: ratatui::layout::Rect,
    /// the channel header's thread count, when one was drawn: the row, and the columns
    /// it runs from and to. a number that raises a question is worth being able to press
    pub header_threads: Option<(u16, u16, u16)>,
    /// the box that is written in
    pub composer: ratatui::layout::Rect,
    /// the theme's name on the bottom line, the same way: pressing it opens the list
    pub look_button: Option<(u16, u16, u16)>,
    /// the notice card, when one was drawn: it sits over the conversation, and a click on
    /// it is not a click on what is under it
    pub notice_card: Option<ratatui::layout::Rect>,
}

/// somewhere to go: one channel, in whichever server
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    /// the server, or `dm`
    pub guild: String,
    /// what the server is called
    pub guild_name: String,
    /// the channel
    pub channel: String,
    /// what it is called
    pub name: String,
    /// it is spoken in rather than read
    pub voice: bool,
    /// something new is in it
    pub unread: bool,
    /// how many times it names you
    pub mentions: u32,
}

/// one setting whose values are a list to pick from
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// what janem appears as
    Status,
    /// how many messages a channel keeps
    Cache,
    /// whether a mention or a dm pops up on the desktop
    Notifications,
}

/// the settings a person can change without opening a file
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// what janem appears as: online, idle, dnd or invisible
    pub status: String,
    /// the line under the name, when there is one
    pub activity: Option<String>,
    /// how many messages a channel keeps
    pub messages_per_channel: usize,
    /// the channel last read in each server, so opening a server goes back to it
    pub last_channels: std::collections::BTreeMap<String, String>,
    /// the server that was open when janem was last used, so it opens on it again
    pub last_guild: Option<String>,
    /// whether a mention or a dm pops up on the desktop
    pub notifications: bool,
    /// whether the room is taken out of the microphone before it is sent
    pub noise_suppression: bool,
    /// whether things move from one place to another or are simply there
    pub motion: bool,
    /// whether times are written out of twenty four
    pub clock24: bool,
    /// whether one click opens a server or a channel, or only puts the cursor on it
    pub one_click: bool,
    /// whether pictures are fetched and drawn in the conversation
    pub pictures: bool,
    /// whether others are told when something is being typed
    pub typing: bool,
    /// the accounts janem holds a session for, as (id, name), for the switch list
    pub accounts: Vec<(String, String)>,
    /// the id of the account in use, when it is one of them
    pub account: Option<String>,
    /// the categories of the channel list that are folded shut, by id
    pub folded: Vec<String>,
    /// the rail's folders somebody left open, by id: every other one starts shut, the way a
    /// drawer does, and this is what keeps the rail how it was left
    pub open_folders: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            status: "online".to_owned(),
            activity: None,
            messages_per_channel: janem_discord::Config::default().messages_per_channel,
            last_channels: std::collections::BTreeMap::new(),
        last_guild: None,
            notifications: true,
            noise_suppression: true,
            motion: true,
            clock24: false,
        one_click: true,
            pictures: true,
            typing: true,
            accounts: Vec::new(),
            account: None,
            folded: Vec::new(),
            open_folders: Vec::new(),
        }
    }
}

/// the values one setting can take, and what each one means
fn choice_items(choice: Choice) -> Vec<OverlayItem> {
    let row = |value: &str, what: &str| OverlayItem {
        label: value.to_owned(),
        key: None,
        description: Some(what.to_owned()),
    };
    match choice {
        Choice::Status => vec![
            row("online", "shown as available to everyone"),
            row("idle", "away from the keyboard"),
            row("dnd", "do not disturb, shown as busy"),
            row("invisible", "appear offline to everyone else"),
        ],
        Choice::Notifications => vec![
            row("on", "a mention or a dm pops up on the desktop"),
            row("off", "nothing pops up, the inbox still counts them"),
        ],
        Choice::Cache => vec![
            row("100", "a short history per channel"),
            row("250", "a few days of a busy channel"),
            row("500", "the default"),
            row("1000", "a long history, more memory"),
        ],
    }
}

/// the account row: who is signed in, and what pressing enter there does
fn account_line(app: &App) -> String {
    let signed_in = if app.snapshot.me.is_empty() {
        "not signed in".to_owned()
    } else {
        app.snapshot.me.clone()
    };
    match app.settings.accounts.len() {
        0 => format!("{signed_in} - enter to add an account"),
        1 => format!("{signed_in} - 1 account, enter to add one"),
        count => format!("{signed_in} - {count} accounts, enter to switch"),
    }
}

/// the looks, each under its own name with a line about it
fn look_items(on: crate::looks::Look) -> Vec<OverlayItem> {
    crate::looks::Look::ALL
        .into_iter()
        .map(|look| OverlayItem {
            label: look.name().to_owned(),
            // the two worth trying first say so
            key: match look {
                _ if look == on => Some("now".to_owned()),
                crate::looks::Look::LIGHT => Some("best light".to_owned()),
                crate::looks::Look::DARK => Some("best dark".to_owned()),
                _ => None,
            },
            description: Some(look.recipe().about.to_owned()),
        })
        .collect()
}

/// every colour the interface uses, with what it is set to now
fn theme_items(app: &App) -> Vec<OverlayItem> {
    crate::theme::Token::ALL
        .iter()
        .map(|token| OverlayItem {
            label: token.name().to_owned(),
            key: Some("enter".to_owned()),
            // the key column already says enter, so the value is just the colour
            description: Some(crate::theme::colour_text(app.theme.color(*token))),
        })
        .collect()
}

/// the colours one token can be set to, with the one it has now marked
fn colour_items(app: &App) -> Vec<OverlayItem> {
    let Some(token) = app.choosing_token else {
        return Vec::new();
    };
    let now = crate::theme::colour_text(app.theme.color(token));
    let default = crate::theme::colour_text(app.theme.look().color(token));
    crate::theme::palette(app.theme.look())
        .into_iter()
        .map(|value| OverlayItem {
            label: value.clone(),
            key: None,
            description: Some(if value == now {
                "the colour it has now".to_owned()
            } else if value == default {
                "the colour it ships with".to_owned()
            } else {
                format!("set {} to {value}", token.name())
            }),
        })
        .collect()
}

/// the people to put in a group dm, with the ones already picked marked, and a last
/// row that starts it
///
/// the rows are the member list in order, so the person a row means is the member at
/// that index: nothing raw is drawn, and two people with the same name are still two
/// different rows
fn people_items(app: &App) -> Vec<OverlayItem> {
    // who is talking is drawn here the way the sidebar draws it, because the list is
    // about people and a person mid sentence is the one thing worth seeing first
    let talking: Vec<&str> = app
        .voice_members
        .iter()
        .filter(|row| row.speaking)
        .map(|row| row.user_id.as_str())
        .collect();
    let mut items: Vec<OverlayItem> = app
        .snapshot
        .members
        .iter()
        .map(|member| OverlayItem {
            label: if talking.contains(&member.id.as_str()) {
                format!("\u{25cf} {}", member.name)
            } else {
                member.name.clone()
            },
            key: None,
            description: if app.group_picks.contains(&member.id) {
                Some("added".to_owned())
            } else {
                None
            },
        })
        .collect();
    items.push(OverlayItem {
        label: "start the group dm".to_owned(),
        key: None,
        description: Some(match app.group_picks.len() {
            0 => "nobody picked yet".to_owned(),
            1 => "with 1 person".to_owned(),
            count => format!("with {count} people"),
        }),
    });
    items
}

/// the rows of the file picker: the folder above, then this folder's own folders, then
/// its files
///
/// folders come first because that is how a person looks for something: they walk to
/// where it is before they look at what is there. a name that cannot be read is left out
/// rather than shown as a question mark, because a row that cannot be picked is a row
/// that wastes a press
fn files_items(app: &App) -> Vec<OverlayItem> {
    let row = |label: String, description: String| OverlayItem {
        label,
        key: None,
        description: Some(description),
    };
    let mut items = Vec::new();
    if let Some(up) = app.files_at.parent() {
        items.push(row("..".to_owned(), up.display().to_string()));
    }
    let mut folders: Vec<(String, String)> = Vec::new();
    let mut files: Vec<(String, String, Option<String>)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&app.files_at) {
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = entry.path().display().to_string();
            let is_folder = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            if is_folder {
                folders.push((name, path));
            } else {
                // the size goes beside the name, because two files with the same name
                // in one folder is rare and two with the same size is rarer, and a size
                // is the fastest way to tell a screenshot from a log
                let size = entry.metadata().ok().map(|meta| meta.len());
                files.push((name, path, size.and_then(crate::adapter::human_size)));
            }
        }
    }
    folders.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    for (name, path) in folders {
        items.push(row(format!("{name}/"), path));
    }
    for (name, path, size) in files {
        let label = match size {
            Some(size) => format!("{name}  {size}"),
            None => name,
        };
        // a file already on the message is marked, so taking it off again is a thing
        // that can be seen before it is pressed
        let label = if app.pending_files.iter().any(|held| held == &path) {
            format!("\u{2713} {label}")
        } else {
            label
        };
        items.push(row(label, path));
    }
    items
}

/// the call as json, for an overlay to read: who is here, who is talking, and whether
/// the microphone and the share are on
fn voice_state_json(app: &App, channel: &str) -> String {
    let name = app
        .snapshot
        .channels
        .iter()
        .find(|row| row.id == channel)
        .map(|row| row.name.clone())
        .unwrap_or_default();
    let members: Vec<String> = app
        .voice_members
        .iter()
        .map(|row| {
            format!(
                "{{\"name\":{},\"speaking\":{},\"muted\":{},\"deaf\":{},\"gain\":{}}}",
                json_string(&row.name),
                row.speaking,
                row.muted || row.local_muted,
                row.deaf,
                row.gain
            )
        })
        .collect();
    format!(
        "{{\"channel\":{},\"channel_id\":{},\"in_call\":true,\"mic_open\":{},\"sharing\":{},\"camera\":{},\"members\":[{}]}}",
        json_string(&name),
        json_string(channel),
        app.mic_open,
        app.sharing,
        app.camera,
        members.join(",")
    )
}

/// a string as json, with the characters that would break it taken out
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ch if (ch as u32) < 0x20 => out.push(' '),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// the first video or sound on a message
#[must_use]
pub fn playable(row: &MessageRow) -> Option<String> {
    let plays = |url: &&String| {
        let path = url.split(['?', '#']).next().unwrap_or_default();
        let kind = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        ["mp4", "webm", "mov", "mkv", "mp3", "ogg", "wav", "flac", "m4a", "opus"].contains(&kind.as_str())
    };
    row.attachment_urls.iter().find(plays).cloned()
}

/// what can be done to the message under the cursor
///
/// built here rather than in the table so it can offer to go to the message this one
/// answers, which only exists when it is a reply
/// a poll's answers as rows that can be ticked, and a last row that sends the ticks
fn poll_items(app: &App) -> Vec<OverlayItem> {
    let Some(row) = app.selected_message() else {
        return Vec::new();
    };
    let mut items: Vec<OverlayItem> = row
        .poll_answers
        .iter()
        .map(|(id, text)| OverlayItem {
            // the tick is the whole of the state, so it is drawn rather than described
            label: format!(
                "{} {text}",
                if app.poll_ticks.contains(id) { "[x]" } else { "[ ]" }
            ),
            key: Some("space".to_owned()),
            description: None,
        })
        .collect();
    if items.is_empty() {
        return vec![OverlayItem {
            label: "this message has no poll".to_owned(),
            key: None,
            description: None,
        }];
    }
    let count = app.poll_ticks.len();
    items.push(OverlayItem {
        // nothing ticked says so, rather than offering to send nothing
        label: match count {
            0 => "nothing ticked".to_owned(),
            1 => "send 1 vote".to_owned(),
            other => format!("send {other} votes"),
        },
        key: Some("enter".to_owned()),
        description: None,
    });
    items
}

fn action_items(app: &App) -> Vec<OverlayItem> {
    use crate::keymap::Binding;
    use janem_discord::permission;
    let item = |label: String, key: Option<&str>, description: Option<&str>| OverlayItem {
        label,
        key: key.map(str::to_owned),
        description: description.map(str::to_owned),
    };
    // the letters are the ones that do the same thing with no menu up, and every letter
    // shown here runs its row
    let key = |binding| app.keymap.first_label(binding);
    // what is not offered is what discord would refuse
    let moderates = app.holds(permission::MANAGE_MESSAGES);
    let whose = (!moderates).then_some("yours only");
    let pinned = app.selected_message().is_some_and(|row| row.pinned);
    let mut items = vec![
        item("reply".to_owned(), Some(&key(Binding::MessageReply)), None),
        item("react".to_owned(), Some(&key(Binding::React)), None),
        item("open thread".to_owned(), Some(&key(Binding::ThreadOpen)), None),
        item("copy text".to_owned(), Some("y"), None),
        item("copy link".to_owned(), Some("L"), None),
        item("edit".to_owned(), Some(&key(Binding::MessageEdit)), Some("yours only")),
        item("delete".to_owned(), Some(&key(Binding::MessageDelete)), whose),
        item(if pinned { "unpin" } else { "pin" }.to_owned(), Some(&key(Binding::Pins)), None),
        item("copy message id".to_owned(), Some("I"), None),
        item("translate".to_owned(), Some("T"), None),
    ];
    // a poll is answered by ticking answers in a list, which is where a poll with more
    // than one answer to give needs somewhere to be ticked
    if app.selected_message().is_some_and(|row| !row.poll_answers.is_empty()) {
        items.push(item("vote on the poll".to_owned(), None, Some("tick one or several")));
    }
    if let Some(row) = app.selected_message().filter(|row| row.hides()) {
        let (label, at) = if app.covers(row) { ("show what is hidden", 0) } else { ("hide it again", items.len()) };
        items.insert(at, item(label.to_owned(), None, None));
    }
    if !app.may(permission::PIN | permission::MANAGE_MESSAGES) {
        items.retain(|item| item.label != "pin" && item.label != "unpin");
    }
    if app.selected_message().and_then(playable).is_some() {
        items.push(item("play it".to_owned(), Some("m"), Some("in a player")));
    }
    if app.selected_message().is_some_and(|message| !message.reactions.is_empty()) {
        items.push(item("who reacted".to_owned(), Some("w"), None));
    }
    // a picture that is not on screen can be tried again from here, which is where a
    // person looks when a message is not what they expected
    if app.selected_message().is_some_and(|row| !row.medias.is_empty()) {
        items.push(item(
            "try the picture again".to_owned(),
            None,
            Some("when it did not draw"),
        ));
        items.push(item("save the picture".to_owned(), None, Some("to your downloads")));
    }
    // a file that is not a picture is fetched first, then copied where a person looks
    if app
        .selected_message()
        .is_some_and(|row| !row.attachment_urls.is_empty())
    {
        items.push(item("save the file".to_owned(), None, Some("to your downloads")));
    }
    if let Some(row) = app.selected_message().filter(|row| !row.mine && !row.author_id.is_empty()) {
        items.push(item(format!("about {}", row.author), None, Some("message, ignore or block")));
    }
    if let Some((_, author)) = app.selected_message().and_then(|row| row.reply_to.clone()) {
        items.insert(0, item(format!("go to {author}'s message"), Some("enter"), Some("message")));
    }
    items
}

/// the leader window: every letter it answers to, and what that letter runs
///
/// the letters come from the keymap file, so the window cannot offer a key that does
/// nothing, and it shows the action's own key beside it for anyone who would rather
/// press that
fn leader_items(app: &App) -> Vec<OverlayItem> {
    leader_rows(app)
        .into_iter()
        .map(|(chord, binding)| OverlayItem {
            label: chord.clone(),
            // the chord is the label, so it is not repeated in the key column
            key: None,
            description: Some(match app.keymap.keys(binding).first() {
                // the action's own key, when it is not the chord that just ran it
                Some(key) if key.label() != chord => {
                    format!("{} ({})", binding.label(), key.label())
                }
                Some(_) => binding.label().to_owned(),
                None => binding.label().to_owned(),
            }),
        })
        .collect()
}

/// the leader's chords in the order the window shows them: by where they work, then by chord,
/// so the window is a few named runs of rows rather than one long alphabet
fn leader_rows(app: &App) -> Vec<(String, crate::keymap::Binding)> {
    let typed = app.leader_typed.trim();
    let mut rows: Vec<(String, crate::keymap::Binding)> = app
        .keymap
        .leader()
        .iter()
        // while a chord is being typed the window narrows to the ones it could become
        .filter(|(chord, _)| chord.starts_with(typed))
        .map(|(chord, binding)| (chord.clone(), *binding))
        .collect();
    rows.sort_by(|a, b| a.1.group().cmp(b.1.group()).then(a.0.cmp(&b.0)));
    rows
}

/// where each run of the leader window's rows works, for the headings over them
fn leader_groups(app: &App) -> Vec<(usize, &'static str)> {
    let mut groups: Vec<(usize, &'static str)> = Vec::new();
    for (at, (_, binding)) in leader_rows(app).iter().enumerate() {
        if groups.last().is_none_or(|(_, name)| *name != binding.group()) {
            groups.push((at, binding.group()));
        }
    }
    groups
}

/// the accounts janem holds a session for, the one in use marked, and a way to add one
///
/// the id travels in the row's key rather than its label, so two accounts with the same
/// name still switch to the right one
fn account_items(app: &App) -> Vec<OverlayItem> {
    let mut items: Vec<OverlayItem> = app
        .settings
        .accounts
        .iter()
        .map(|(id, name)| OverlayItem {
            label: name.clone(),
            key: Some(id.clone()),
            description: Some(if app.settings.account.as_deref() == Some(id.as_str()) {
                "in use".to_owned()
            } else {
                "enter to switch to it".to_owned()
            }),
        })
        .collect();
    items.push(OverlayItem {
        label: "add an account".to_owned(),
        key: None,
        description: Some("sign in to another account".to_owned()),
    });
    items
}

/// an overlay: a title, a filter and a list
#[derive(Debug, Clone)]
pub struct Overlay {
    /// what kind it is, which decides its size and its content
    pub kind: OverlayKind,
    /// what the box calls itself, when the kind's own name is not enough: the file
    /// picker names the folder it is showing here
    pub title: Option<String>,
    /// the rows
    pub items: Vec<OverlayItem>,
    /// what has been typed into the filter
    pub query: String,
    /// where the caret sits in the filter, counted in characters from the start. the end
    /// is stored as no caret at all, the way the box keeps its own
    pub at: Option<usize>,
    /// the selected row
    pub selected: usize,
    /// what the box says about its keys, when the kind's own wording is wrong for it: a
    /// rename prompt keeps the name on an empty answer rather than clearing anything
    pub hint: Option<String>,
    /// the row each part of the list starts at, and what that part is called
    pub groups: Vec<(usize, &'static str)>,
    /// how many of the rows are there before anything is typed. the rest are for a search
    pub shown: usize,
}

impl Overlay {
    /// build an overlay of a kind with its rows already filled
    pub fn of(kind: OverlayKind, items: Vec<OverlayItem>) -> Self {
        Self { kind, items, query: String::new(), at: None, selected: 0, title: None, hint: None, groups: Vec::new(), shown: usize::MAX }
    }

    /// where the caret sits in what is typed, counted in characters from the start
    pub fn cursor(&self) -> usize {
        let end = self.query.chars().count();
        self.at.map(|at| at.min(end)).unwrap_or(end)
    }

    /// put the caret somewhere; the end is stored as no caret at all
    pub fn set_cursor(&mut self, at: usize) {
        let end = self.query.chars().count();
        self.at = if at >= end { None } else { Some(at) };
    }

    /// type where the caret is rather than always at the end
    pub fn type_at_cursor(&mut self, text: &str) {
        let at = self.cursor();
        let byte = self.query.char_indices().nth(at).map_or(self.query.len(), |(byte, _)| byte);
        self.query.insert_str(byte, text);
        self.set_cursor(at + text.chars().count());
    }

    /// the whole thing at this index, as (where it starts, how many characters it takes): an
    /// emoji and the marks on a letter are one thing to walk over and to take out, the way the
    /// composer's own cursor walks them
    fn whole_at(&self, at: usize) -> (usize, usize) {
        use unicode_segmentation::UnicodeSegmentation;
        let mut seen = 0;
        for one in self.query.graphemes(true) {
            let width = one.chars().count();
            if seen + width > at {
                return (seen, width);
            }
            seen += width;
        }
        (seen, 0)
    }

    /// take out the whole thing before the caret, and say whether there was one
    pub fn erase_before(&mut self) -> bool {
        let at = self.cursor();
        if at == 0 {
            return false;
        }
        let (start, width) = self.whole_at(at);
        // inside a thing: take out the part of it before the caret. on a boundary: take out the
        // whole thing that ends there, which is the thing before the caret
        let (start, end) = if width > 0 && start < at {
            (start, at)
        } else {
            let (before, width) = self.whole_at(at - 1);
            (before, before + width.max(1))
        };
        let byte = |at: usize| self.query.char_indices().nth(at).map_or(self.query.len(), |(byte, _)| byte);
        self.query.replace_range(byte(start)..byte(end), "");
        self.set_cursor(start);
        true
    }

    /// take out the whole thing under the caret, which is what delete means
    pub fn erase_at(&mut self) -> bool {
        let at = self.cursor();
        if at >= self.query.chars().count() {
            return false;
        }
        let (start, width) = self.whole_at(at);
        let (start, end) = if width > 0 { (start, start + width) } else { (at, at + 1) };
        let byte = |at: usize| self.query.char_indices().nth(at).map_or(self.query.len(), |(byte, _)| byte);
        self.query.replace_range(byte(start)..byte(end), "");
        self.set_cursor(start);
        true
    }

    /// move the caret by whole things, stopping at both ends
    pub fn move_cursor(&mut self, delta: isize) {
        let end = self.query.chars().count();
        let now = self.cursor();
        // a move of more than one thing is made one thing at a time, so a key that means the
        // end of the line walks there whole by whole rather than stopping at the next thing
        let mut to = now;
        for _ in 0..delta.unsigned_abs() {
            let step = if delta < 0 {
                let (start, width) = self.whole_at(to);
                if width > 0 && start < to {
                    // the caret is inside a thing, so it goes to where that thing starts
                    start
                } else {
                    // the caret is on a boundary, so it goes to the start of the thing before
                    self.whole_at(to.saturating_sub(1)).0
                }
            } else {
                let (_, width) = self.whole_at(to);
                (to + width.max(1)).min(end)
            };
            if step == to {
                break;
            }
            to = step;
        }
        self.set_cursor(to);
    }

    /// the rows that match the filter, in order
    ///
    /// a prompt and the gif picker are not filtering anything: what is typed there
    /// is the thing being made, not a needle for the list
    pub fn filtered(&self) -> Vec<&OverlayItem> {
        if self.query.is_empty()
            || matches!(
                self.kind,
                OverlayKind::Prompt | OverlayKind::Gifs | OverlayKind::Search
            )
        {
            return self.items.iter().take(self.shown).collect();
        }
        if self.kind == OverlayKind::Switcher {
            return self.found();
        }
        let needle = plain(&self.query);
        // the keys list keeps what each key does in the words beside it, not in the
        // key itself, so looking only at the key would say a person's own help list
        // does not know the name they just typed. the heading in front of the words is
        // dropped, or every row would answer to the name of the group it sits under
        let keys = self.kind == OverlayKind::Keymap;
        self.items
            .iter()
            .filter(|item| {
                if plain(&item.label).contains(&needle) {
                    return true;
                }
                if !keys {
                    return false;
                }
                let words = item.description.as_deref().unwrap_or_default();
                let words = words.split_once(": ").map_or(words, |(_, rest)| rest);
                plain(words).contains(&needle)
            })
            .collect()
    }

    /// what was typed, looked for in the names of places and the servers they are in. a name
    /// that starts with it comes first, then a word that does, then anywhere
    fn found(&self) -> Vec<&OverlayItem> {
        let typed = plain(&self.query);
        let words: Vec<&str> = typed.split_whitespace().collect();
        let mut hits: Vec<(u8, &OverlayItem)> = Vec::new();
        for item in &self.items {
            let label = plain(&item.label);
            // the glyph in front of a name is not part of it
            let name = label.trim_start_matches(|ch: char| !ch.is_alphanumeric());
            let place = plain(item.description.as_deref().unwrap_or_default());
            // a word that is not in the name in one piece can still be in it in letters:
            // "gnrl" finds "general", which is how a name is typed when it is not being read
            let apart = |word: &str| {
                let mut letters = name.chars();
                word.chars().all(|wanted| letters.any(|ch| ch == wanted))
            };
            let whole = words.iter().all(|word| label.contains(word) || place.contains(word));
            if !whole && !words.iter().all(|word| apart(word)) {
                continue;
            }
            let first = words.first().copied().unwrap_or_default();
            let begins = |text: &str| text.split(|ch: char| !ch.is_alphanumeric()).any(|word| word.starts_with(first));
            let rank = if !whole {
                // letters that are apart are the last resort, after every name that holds
                // the word in one piece
                5
            } else if name == typed.trim() {
                0
            } else if name.starts_with(first) {
                1
            } else if begins(name) {
                2
            } else if name.contains(first) {
                3
            } else {
                4
            };
            hits.push((rank, item));
        }
        hits.sort_by_key(|(rank, _)| *rank);
        hits.truncate(100);
        hits.into_iter().map(|(_, item)| item).collect()
    }

    /// whether letters are letters here: there is a line to type in, or one opened when
    /// somebody started typing over a list
    pub fn typing(&self) -> bool {
        self.kind.typed() || !self.query.is_empty()
    }

    /// the first row, which is where the list starts however it was filtered
    pub fn select_first(&mut self) {
        self.selected = 0;
    }

    /// the last row of the list as it is filtered now
    pub fn select_last(&mut self) {
        self.selected = self.filtered().len().saturating_sub(1);
    }

    /// move the selection, clamped
    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered().len();
        if len == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    /// put the highlight back on a row that is there. the rows are read through the filter, and
    /// only the first `shown` of them are drawn, so it is that list and not `items` that says how
    /// many there are: a list rebuilt under a typed filter used to leave the cursor past the end,
    /// with nothing highlighted and the press doing nothing at all
    pub fn clamp_selection(&mut self) {
        let last = self.filtered().len().saturating_sub(1);
        self.selected = self.selected.min(last);
    }
}

/// a share being watched, already reduced to brightness blocks, so the interface can
/// draw it without knowing anything about codecs
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    /// who is sharing
    pub name: String,
    /// how many blocks across
    pub columns: usize,
    /// how many blocks down
    pub rows: usize,
    /// brightness per block, zero to a hundred
    pub blocks: Vec<Vec<u8>>,
}

/// the drafts of an account by channel, and its half written posts by forum
pub type SetAside = (std::collections::HashMap<String, String>, std::collections::HashMap<String, (String, Vec<String>)>);

/// the interface's own state
#[derive(Debug)]
pub struct App {
    /// what to draw
    pub snapshot: Snapshot,
    /// the resolved theme
    pub theme: Theme,
    /// which pane has focus
    pub focus: Pane,
    /// selected guild
    pub guild_index: usize,
    /// selected channel
    pub channel_index: usize,
    /// the answers ticked on a server's questions, by question: what would be sent if discord
    /// published a way to send it
    pub onboarding_picks: std::collections::HashMap<String, Vec<String>>,
    /// selected message
    pub message_index: usize,
    /// selected member
    pub member_index: usize,
    /// the composer's contents
    pub composer: String,
    /// where the cursor sits in the composer, counted in characters from the start
    ///
    /// none means the end, which is where it is after typing, so a screen that sets
    /// the box's text without saying anything about a cursor is still right
    pub composer_at: Option<usize>,
    /// a one line message for the status bar, like a failed send
    pub notice: Option<String>,
    /// how that notice reads: news, something that worked, or something that did not
    pub notice_kind: Notice,
    /// true while the composer has the keyboard
    pub editing: bool,
    /// the message being replied to, as (id, author), shown above the composer
    pub reply_to: Option<(String, String)>,
    /// the message being edited, when the composer is changing one instead of sending
    pub edit_target: Option<String>,
    /// which screen is up
    pub screen: Screen,
    /// the overlay above it, when one is open
    pub overlay: Option<Overlay>,
    /// the list somebody was picked out of, put back when what was opened about them is put
    /// away: a name read out of "who reacted" should not lose the rest of them
    pub back_to: Option<Overlay>,
    /// the rows that list held, because the rows of the one opened from it took their place:
    /// a list put back with another list's rows in it picks the wrong thing
    pub back_chores: Vec<(String, crate::run::Action)>,
    /// the rows of the list that are open that would change nothing right now, by the words
    /// they say: they are drawn faint and cannot be picked, because a row that quietly
    /// disappears is a list shorter than the thing it describes
    pub dim_chores: Vec<(String, String)>,
    /// where the search box looks: the channel being read, the whole server, or the people in
    /// it. the channel is asked as the words are typed, the server on enter, and the people are
    /// narrowed out of the member list with no ask at all
    pub search_scope: SearchScope,
    /// the channel the search box was opened on, so a search sent to the whole server still
    /// knows where it was asked from after the box has closed
    pub search_channel: Option<String>,
    /// where the search that filled the found list looked, when it was the whole server rather
    /// than the channel: a list of hits with no place attached reads as the channel it is over
    pub answers_scope: Option<String>,
    /// the scope the next answer will have looked in, taken when the ask goes out and spent
    /// when the answer arrives, so another question's rows do not inherit it
    pub answers_wanted: Option<String>,
    /// decoded images, kept between frames
    pub media: std::cell::RefCell<crate::media::ImageCache>,
    /// and the same as real pictures, where the terminal takes them
    pub sharp: std::cell::RefCell<crate::sharp::Sharp>,
    /// how far a popup has dimmed what is behind it, this frame
    pub(crate) hush: std::cell::Cell<f32>,
    /// the popup that was on the last frame, for drawing it on its way out
    pub(crate) leaving: std::cell::RefCell<Option<crate::ui::Leaving>>,
    /// how the config says to draw pictures: auto, sixel, kitty, iterm2 or blocks
    pub images: String,
    /// messages whose picture has already been asked for, so it is asked once
    pub requested_media: std::collections::HashSet<String>,
    /// a thread being read inside the channel, as (id, name)
    pub thread_open: Option<(String, String)>,
    /// the thread whose name is being typed, when the prompt is a rename: a prompt that
    /// forgot why it was opened would rename the wrong thing
    pub renaming_thread: Option<String>,
    /// a prompt is open to change the name discord shows for this account
    pub renaming_self: bool,
    /// a prompt is open to change the bio on this account's profile
    pub editing_bio: bool,
    /// the prompt that sets the picture on this account's profile is open
    pub editing_avatar: bool,
    /// the prompt that changes the pronouns on this account's profile is open
    pub editing_pronouns: bool,
    /// the prompt that changes your nickname in the open server is open
    pub editing_nickname: bool,
    /// the prompt that changes the pronouns this server shows for you is open
    pub editing_guild_pronouns: bool,
    /// the server a prompt about a server was opened in, so the answer goes there even if the
    /// rail has moved since
    pub prompt_guild: Option<String>,
    /// has the direct message list been asked for yet
    pub dm_requested: bool,
    /// the servers whose threads have been asked for, so a channel row can say when a
    /// thread under it is unread without asking again every frame
    pub threads_asked: std::collections::HashSet<String>,
    /// the server and the names discord was already asked for in it
    pub names_asked: std::collections::HashSet<(String, String)>,
    /// the name being typed after an @, when it is one
    pub name_search: Option<NameSearch>,
    pub choice_search: Option<ChoiceSearch>,
    /// what was offered last for a word in a command: where in the line it starts, the line up
    /// to there, and the names
    pub offered: Option<(usize, String, Vec<String>)>,
    /// what the composer is suggesting, when it is suggesting anything
    pub autocomplete: Option<Autocomplete>,
    /// who and where was picked by name, as the words in the box and what discord calls it
    pub named: Vec<(String, String)>,
    /// "channel:message" pairs already marked read, so an ack is sent once
    pub acked: std::collections::HashSet<String>,
    /// where the config and the cache are, as (config, cache)
    pub paths: (Option<String>, Option<String>),
    /// the channel whose history has been asked for, so it is asked once
    pub loaded_channel: Option<String>,
    /// text that was being written for a channel, kept until it is sent, so moving
    /// to another channel and back does not throw away half a sentence
    pub drafts: std::collections::HashMap<String, String>,
    /// the drafts and the half written posts of the accounts that are not in use
    pub set_aside: std::collections::HashMap<String, SetAside>,
    /// what each forum post's first message carries, by post id, so a tile can
    /// show the picture that was posted rather than only the title
    pub post_previews: std::collections::HashMap<String, PostPreview>,
    /// the posts whose first message has already been asked for, so one is
    /// asked for once however often the cursor moves over it
    pub post_asked: std::collections::HashSet<String>,
    /// the people picked for the group dm being started, by user id
    pub group_picks: Vec<String>,
    /// the keys that fire the shared bindings
    pub keymap: crate::keymap::Keymap,
    /// where the keymap file is, when there is one
    pub keymap_path: Option<std::path::PathBuf>,
    /// whether the next key pressed is being taken as the one that talks in a call
    pub capturing_key: bool,
    /// what was wrong with the keymap file, in words, for the settings screen
    pub keymap_warnings: Vec<String>,
    /// the settings that can be changed from the settings screen
    pub settings: Settings,
    /// messages already told to the desktop, so one message pops up once
    pub told: std::collections::HashSet<String>,
    /// the calls ringing now, so that each is said once
    pub rung: std::collections::HashSet<String>,
    /// who is calling and was not told to the desktop yet
    pub callers: Vec<(String, &'static str)>,
    /// what was just said where everything is told, by the channel it was said in
    pub heard: Vec<(String, crate::notify::Note)>,
    /// whether the terminal has focus, which decides whether a mention is news
    pub focused: bool,
    /// the time now, in whole seconds since the epoch, so the interface can say "today"
    /// without asking the clock on every frame and a test can say what now is
    pub now: i64,
    /// whether the next key belongs to the leader window rather than the screen
    pub leader: bool,
    /// the letters typed after the leader so far, which are the start of a longer chord
    pub leader_typed: String,
    /// whether the microphone is open, which push to talk and a mute key both change
    pub mic_open: bool,
    /// whether this terminal reports key releases, which is what holding to talk needs
    pub hold_to_talk: bool,
    /// whether the inbox that was already there when janem started has been taken as
    /// history rather than news
    pub notes_started: bool,
    /// where the config file is, so a change can be written down
    pub config_path: Option<std::path::PathBuf>,
    /// where the theme file is, so a colour picked in settings has somewhere to go
    pub theme_path: Option<std::path::PathBuf>,
    /// the token a colour is being picked for
    pub choosing_token: Option<crate::theme::Token>,
    /// the message a delete is waiting to be sure about, as (channel, message)
    pub confirming: Option<(String, String)>,
    /// the server a leave is waiting to be sure about, as the server's id. not `leaving`,
    /// which is already the call this account is on its way out of
    pub leaving_server: Option<String>,
    /// the thread a delete is waiting to be sure about, as the thread's id
    pub deleting_thread: Option<String>,
    /// which setting a list of values is choosing for
    pub choosing: Option<Choice>,
    /// the gif search the picker is showing, so typing a new one searches again
    pub gif_searched: Option<String>,
    /// the pins were asked for by hand, so the answer opens the list of them
    pub pins_wanted: bool,
    /// where the panes were drawn last frame, for the mouse
    pub regions: std::cell::Cell<Regions>,
    /// the channel whose slash commands have been asked for
    pub commands_for: Option<String>,
    /// a message an inbox row pointed at, kept until the channel's page arrives, as
    /// (channel id, message id)
    pub jump_to: Option<(String, String)>,
    /// the message whose page a jump is waiting for
    pub jump_asked: Option<String>,
    /// the message the gap being filled is next to, and since when
    pub bridging: Option<(String, std::time::Instant)>,
    /// the channel a jump across servers is heading for, by id: it is not in the
    /// snapshot until its own server's channels arrive, so it is picked up then
    pub pending_channel: Option<String>,
    /// what the channel list is narrowed to, when it is narrowed at all
    pub channel_filter: Option<String>,
    /// whether the box on screen is the channel list's filter rather than anything else
    pub filtering_channels: bool,
    /// the forum whose posts the channel list is showing, as (id, name)
    pub forum: Option<(String, String)>,
    /// the post under the cursor inside that forum
    pub post_index: usize,
    /// where its posts go on past the ones that are here, when there are more
    pub older_posts: Option<String>,
    /// where the cursor was when they were last asked for, and how many pages in a row had
    /// nothing in them that is shown
    pub older_dry: (usize, u8),
    /// the tags that forum offers, as (id, name)
    pub forum_tag_list: Vec<(String, String)>,
    /// the ones among them that only somebody who looks after threads may use
    pub forum_tags_kept: Vec<String>,
    /// the tags the next post carries, by id
    pub post_tags: Vec<String>,
    /// every post in the forum, before a tag filter narrows the list
    pub all_posts: Vec<PostRow>,
    /// the tag the post list is narrowed to, by id
    pub post_filter: Option<String>,
    /// the forum a new post is being written into, when the composer is making one
    pub posting: Option<String>,
    /// the voice channel joined, when there is one
    pub voice: Option<String>,
    /// where the voice connection is, in words, for the status line
    pub voice_state: String,
    /// the files that saves asked for and are on their way, by address and file name, so the
    /// download that answers one is copied where a person looks instead of drawn as a picture
    pub saving: Vec<(String, String)>,
    /// why a file did not come, by its address
    pub failed_media: std::collections::HashMap<String, String>,
    /// the files still to be asked for after the first, when several are saved at once: the
    /// message, the address and the name
    pub more_files: Vec<(String, String, String)>,
    /// every file fetched this session, newest last, so a save can be followed to its end
    pub downloads: Vec<DownloadRow>,
    /// the picture the viewer is drawing, by the path it is cached at
    pub viewing: Option<String>,
    /// the picture the picture row was given, while it is being looked at before it is sent
    pub pending_avatar: Option<String>,
    /// the message whose files the viewer is walking, when they are a message's rather than
    /// the ones held under the box
    pub viewer_message: Option<String>,
    /// which of those files is up
    pub viewer_at: usize,
    /// how much closer the viewer is looking: 0 fits the pane, and each step doubles the
    /// cells the picture is drawn in and shows the middle of them
    pub viewer_zoom: u8,
    /// the rail's folders, in order, when the account has any: this is the rail's order
    /// as well as its grouping, and it is kept here rather than on the snapshot because
    /// the snapshot is rebuilt from the cache every frame and the cache has no folders
    pub folders: Vec<FolderRow>,
    /// the folder whose name is being typed, by its place in the list
    pub naming_folder: Option<usize>,
    /// the folders somebody closed, by folder id: any other shows the servers inside it
    /// under its own row. kept here rather than on the snapshot for the same
    /// reason the folders are
    pub closed_folders: Vec<String>,
    /// the rows of the list of what can be done to a server, channel or thread
    pub chores: Vec<(String, crate::run::Action)>,
    /// the lines of the last answer discord gave to a question
    pub answers: Vec<janem_discord::Row>,
    /// the one that is waiting to be said yes to
    pub chore_asked: Option<crate::run::Action>,
    /// every channel of every server and every dm, as of the last time somebody asked to go
    /// somewhere
    pub places: Vec<Place>,
    /// the list of places is wanted afresh, which only the loop can do
    pub places_wanted: bool,
    /// the channels read lately, as server and channel, the newest last
    pub trail: Vec<(String, String)>,
    /// stepping from channel to channel, where only the one stopped at is opened
    pub stepping: bool,
    /// the channel the words in the box are for, while it is still being opened
    pub box_for: Option<String>,
    /// a call that was pressed once, and is joined if it is pressed again
    pub ringing: Option<String>,
    /// a list the wheel has scrolled away from its cursor: which, how far down, and the row the
    /// cursor was on. the list is back with its cursor as soon as that moves
    pub wheel: std::cell::RefCell<Option<(&'static str, usize, Option<Option<usize>>)>>,
    /// what this account may do in the channel being read. nothing in a dm, or when the
    /// server has not said enough to know
    pub granted: Option<u64>,
    /// what keeps this account from writing in the server being read, whatever its roles say
    pub barred: Option<janem_discord::Barred>,
    /// how the server, its channels and the thread being read stand, by their ids
    pub standings: std::collections::HashMap<u64, janem_discord::Standing>,
    /// the emoji of every server, for an account that can use them anywhere: the id and the name
    /// of the server, and the emoji
    pub far_emojis: Vec<(String, String, EmojiRow)>,
    /// the voice channel under the cursor holds nobody else
    pub full: bool,
    /// the thread being read is locked
    pub locked: bool,
    /// the forum being read takes no post without a tag
    pub needs_tag: bool,
    /// the program that plays videos and sounds, with any arguments it wants
    pub player: String,
    /// when a message last went out of each channel, so a slow mode can be respected
    /// here rather than learned from a refusal
    pub last_sent: std::collections::HashMap<String, std::time::Instant>,
    /// the moment discord itself said a channel can be spoken in again, when it has
    /// said so: this beats any count made here, because it is the one enforced
    pub retry_at: std::collections::HashMap<String, std::time::Instant>,
    /// where the call is written down for a stream overlay to read
    pub voice_overlay_path: Option<std::path::PathBuf>,
    /// the json last written there, so a frame that changed nothing writes nothing
    pub voice_exported: Option<String>,
    /// when the notice on screen was first said, so it can go after a few seconds
    pub notice_since: std::time::Instant,
    /// the notice that clock belongs to
    pub notice_last: Option<String>,
    /// whether something was said since the last frame looked at the notice. the same words
    /// said again are a new sentence, and a key pressed twice must not leave a card that
    /// was on its way out
    pub notice_fresh: std::cell::Cell<bool>,
    /// everyone sitting in the voice channel joined, in the order the server said
    pub voice_members: Vec<VoiceRow>,
    /// which of them the keys act on
    pub voice_index: usize,
    /// true while the screen is being shared into the call
    pub sharing: bool,
    /// true while the camera is being sent into the call
    pub camera: bool,
    /// the share being watched, as brightness blocks
    pub preview: Option<Preview>,
    /// the messages whose hidden words and pictures were asked for
    pub uncovered: std::collections::HashSet<String>,
    /// whose share is being watched, by id and name, from when it is asked for
    pub watching: Option<(String, String)>,
    /// whoever shows that share has stopped for a moment
    pub watch_paused: bool,
    /// the newest message each channel had when it was last left, so coming back shows
    /// where the new ones start
    pub read_marks: std::collections::HashMap<String, String>,
    /// where those marks are kept between runs, when there is somewhere to keep them
    pub read_marks_path: Option<std::path::PathBuf>,
    /// the words left in each channel's box, kept between runs: a half written message is
    /// work somebody did, and losing it to a quit is not something a client gets to do
    pub drafts_path: Option<std::path::PathBuf>,
    /// the folder the file picker is showing
    pub files_at: std::path::PathBuf,
    /// when the connection started reconnecting, so the status line can say how long
    /// it has been going: a blip and an outage look the same without it
    pub reconnecting_since: Option<std::time::Instant>,
    /// whether the build in the call can carry sound at all. a call that is up and
    /// silent looks exactly like a call that works, so the screen has to say which
    pub voice_sound: bool,
    /// the server the inbox is narrowed to, when it is narrowed: the question you have
    /// while looking at one server is about that server
    pub inbox_server: Option<String>,
    /// the channel the thread browser is narrowed to, when it is narrowed to one
    pub threads_channel: Option<String>,
    /// the files picked and not yet sent: they wait here so the sentence that goes
    /// with them can be typed first, and they are dropped when the channel changes,
    /// because a file sent to the wrong channel is worse than picking it again
    pub pending_files: Vec<String>,
    /// the key that opened a chord and is waiting for its letter, so the next press is
    /// read as the chord's second half rather than as text
    pub chord: Option<String>,
    /// the files a send is carrying, with the nonce it went out under and the channel
    /// it was sent to, so a refusal puts them back under the box instead of making them
    /// be picked again, and never into a different channel's box
    pub sending_files: Vec<(String, String, Vec<String>, String)>,
    /// the words a send is carrying, with its nonce and channel, for the same reason:
    /// a refusal that eats what was typed is worse than the refusal
    pub sending_text: Vec<(String, String, String)>,
    /// what the messages on their way answer, by the number of the send
    pub sending_replies: std::collections::HashMap<String, (String, String)>,
    /// an edit a send is carrying: its nonce, the channel, the message it changes and
    /// the words, so a refusal puts the words and the message back in the box
    pub sending_edit: Vec<(String, String, String, String)>,
    /// a post on its way: its nonce, its forum, everything that was in the box, and its tags
    pub sending_post: Vec<(String, String, String, Vec<String>)>,
    /// a post that was refused while something else was on screen, by its forum
    pub kept_posts: std::collections::HashMap<String, (String, Vec<String>)>,
    /// the command that was just sent, as it was typed
    pub command_line: String,
    /// which messages were on screen in the last frame, in reading order, so their
    /// pictures can be asked for without waiting for the cursor to reach them
    pub visible_messages: std::cell::RefCell<Vec<usize>>,
    /// the screen rows each message took in the last frame, so a click can land on the
    /// message under the pointer rather than on whatever row it happened to be
    pub message_rows: std::cell::RefCell<Vec<(u16, u16)>>,
    /// the screen row each channel was drawn on in the last frame, by channel index
    ///
    /// the channel list draws rows that are not channels - a category heading, the
    /// people sitting in a voice channel - and hides the rows a fold has shut, so the row
    /// a click lands on is not the channel's own index
    pub channel_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    /// the same for the member list, which draws an ONLINE and an OFFLINE heading
    /// whether the server that was open last time has been asked for yet
    pub guild_restored: bool,
    pub member_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    /// where and when the last left click landed, so a second one close in time and
    /// place counts as a double click
    pub last_click: std::cell::RefCell<Option<(std::time::Instant, u16, u16)>>,
    /// how wide the channel list is, which a drag on its edge can change. it is a share
    /// of the window rather than a count of cells: `ui::grid` turns one into the other
    pub channel_width: std::cell::Cell<u16>,
    /// how wide the servers are, which the keyboard can change the way the channel list's
    /// own width is changed
    pub rail_width: std::cell::Cell<u16>,
    /// which panes are hidden by hand, one bit each: the servers, the channels and the
    /// people. the conversation is never one of them
    pub hidden: std::cell::Cell<u8>,
    /// whether this account is deafened: the call hears nothing from here, and the line
    /// over the panes says so
    pub self_deaf: std::cell::Cell<bool>,
    /// how wide the member list is, which the keyboard can change the way a drag
    /// changes the channel list
    pub member_width: std::cell::Cell<u16>,
    /// the newest version of janem there is, once the check for one has come back. empty
    /// until then, and empty for good when there is no network to ask over
    pub latest: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// true while that edge is being dragged
    pub dragging: std::cell::Cell<bool>,
    /// true while the member list's own edge is being dragged
    pub dragging_members: std::cell::Cell<bool>,
    /// true while the servers' own edge is being dragged
    pub dragging_rail: std::cell::Cell<bool>,
    /// true when signing out has been asked for once and wants a second press
    /// the answers ticked in a poll's list, by id, before they are sent
    pub poll_ticks: Vec<u32>,
    /// where each thread branch was drawn, by its thread's index, so a click on a branch can
    /// open the thread it is. the rows are not the channels', so they have a table of their own
    pub thread_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    /// where each channel's "and N more" row was drawn, by the channel's index, so a click on
    /// it opens that channel's threads
    pub more_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    pub confirm_signout: bool,
    /// the bio on this account's own profile, once the profile has been asked for: it is the
    /// only place the bio comes from, and the card says what it is
    pub me_bio: Option<String>,
    /// the pronouns on this account's own profile, from the same answer: the card says what
    /// they are rather than only what an empty answer does
    pub me_pronouns: Option<String>,
    /// what the server being read shows for you, and which server answered: an answer for
    /// another server is not this one's
    pub me_guild_pronouns: Option<(String, Option<String>)>,
    /// the row of your own card a prompt was opened from, so the card comes back with the
    /// cursor on it once the prompt is answered or left
    pub card_return: Option<String>,
    /// which half of your own card is open: what is true everywhere, or what is true in
    /// this server. the server's half is not the account's, so they are not on the screen
    /// at the same time
    pub card_here: bool,
    /// the field of your own card being typed into where it sits, and the words so far: the
    /// inventory's form edits a field in place rather than in a box of its own
    pub card_edit: Option<String>,
    /// which row of the card that is: the label the field is drawn on
    pub card_field: Option<String>,
    /// whether the settings name their parts down one side whatever the card's width
    pub settings_parts: bool,
    /// what the account says it is playing, if it has said
    pub playing_now: Option<String>,
    /// whether the playing prompt is the one waiting for an answer
    pub editing_playing: bool,
    /// the person signed out, and this run ends so the sign-in screen can come up
    pub sign_out_now: bool,
    /// discord refused the session, and this run ends so the sign-in screen can come up
    pub refused: Option<String>,
    /// true while a watched share is drawn big
    pub preview_big: bool,
    /// the clock everything that moves is asked by, still until the loop starts it
    pub motion: crate::motion::Motion,
    /// how far into a message taller than the window it is being read, as (message id,
    /// lines): the cursor moves by messages, so this is what reaches the end of a long one
    pub reading_into: Option<(String, usize)>,
    /// set when the draft should be opened in an editor, which only the loop can do because
    /// the editor needs the terminal
    pub editor_wanted: bool,
    /// the emoji kept at the top of the picker, by what is sent for each
    pub pinned_emoji: Vec<String>,
    /// how far each list was scrolled last frame, so a list stays still while the cursor
    /// walks about inside it
    pub list_offsets: std::cell::RefCell<std::collections::HashMap<String, usize>>,
    /// the rows each list drew last frame, so a row that has gone can be drawn for the moment it
    /// takes to leave
    pub list_rows: std::cell::RefCell<std::collections::HashMap<String, Vec<crate::paint::Drawn>>>,
    /// where the popup is, and the row each of its entries was drawn on, for the mouse
    pub popup_area: std::cell::Cell<ratatui::layout::Rect>,
    /// the screen row and the entry on it
    pub popup_rows: std::cell::RefCell<Vec<(u16, usize)>>,
    /// what the conversation looked like last frame, so the next one can move from it
    pub talk: std::cell::RefCell<crate::ui::Memory>,
    /// the row each server was drawn on, for the mouse
    pub guild_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    /// the row each forum post was drawn on, for the mouse
    pub post_rows: std::cell::RefCell<Vec<Option<(u16, u16)>>>,
    /// whether the look's scene is drawn in the empty places. off until the client turns
    /// it on, so a test reads a screen with nothing on it but what it says
    pub scenery: bool,
    /// the moment the scene is at, which holds still while the window is not looked at
    pub scene_at: std::cell::Cell<f32>,
    /// what the clock said when the scene was last drawn, and nothing before it has been
    pub scene_clock: std::cell::Cell<f32>,
    /// where in its hour the scene starts, so that it is not the same one at every start
    pub scene_from: f32,
    /// what lives in the scene, and where
    pub(crate) world: std::cell::RefCell<crate::scenery::World>,
    /// the look to go back to while another is being tried on in the list
    pub look_before: Option<crate::looks::Look>,
}

impl App {
    /// a fresh interface with a theme and an empty snapshot
    pub fn new(theme: Theme) -> Self {
        Self {
            snapshot: Snapshot::default(),
            theme,
            focus: Pane::Channels,
            guild_index: 0,
            channel_index: 0,
            message_index: 0,
            member_index: 0,
            composer: String::new(),
            onboarding_picks: std::collections::HashMap::new(),
            composer_at: None,
            notice: None,
        notice_kind: Notice::Said,
            editing: false,
            reply_to: None,
            edit_target: None,
            screen: Screen::default(),
            overlay: None,
            back_to: None,
            back_chores: Vec::new(),
        dim_chores: Vec::new(),
            search_scope: SearchScope::default(),
            search_channel: None,
            answers_scope: None,
            answers_wanted: None,
            card_here: false,
        card_edit: None,
        card_field: None,
        settings_parts: false,
        playing_now: None,
        editing_playing: false,
            card_return: None,
            media: std::cell::RefCell::new(crate::media::ImageCache::new()),
            sharp: Default::default(),
            hush: Default::default(),
            images: "auto".to_owned(),
            requested_media: std::collections::HashSet::new(),
            thread_open: None,
            renaming_thread: None,
    renaming_self: false,
    editing_bio: false,
    editing_avatar: false,
    editing_pronouns: false,
    editing_nickname: false,
    editing_guild_pronouns: false,
    prompt_guild: None,
            dm_requested: false,
        threads_asked: std::collections::HashSet::new(),
        names_asked: std::collections::HashSet::new(),
        name_search: None,
        choice_search: None,
        offered: None,
            autocomplete: None,
            named: Vec::new(),
            acked: std::collections::HashSet::new(),
            paths: (None, None),
            loaded_channel: None,
            drafts: std::collections::HashMap::new(),
            set_aside: std::collections::HashMap::new(),
            post_previews: std::collections::HashMap::new(),
            post_asked: std::collections::HashSet::new(),
            group_picks: Vec::new(),
            keymap: crate::keymap::Keymap::defaults(),
            keymap_path: None,
            capturing_key: false,
            keymap_warnings: Vec::new(),
            settings: Settings::default(),
            config_path: None,
            theme_path: None,
            choosing_token: None,
            confirming: None,
        leaving_server: None,
        deleting_thread: None,
            told: std::collections::HashSet::new(),
            rung: std::collections::HashSet::new(),
            callers: Vec::new(),
            heard: Vec::new(),
            focused: true,
            now: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_secs() as i64)
                .unwrap_or(0),
            leader: false,
            leader_typed: String::new(),
            mic_open: true,
            hold_to_talk: false,
            notes_started: false,
            choosing: None,
            gif_searched: None,
            pins_wanted: false,
            regions: std::cell::Cell::new(Regions::default()),
            commands_for: None,
            jump_to: None,
            jump_asked: None,
            bridging: None,
            pending_channel: None,
            channel_filter: None,
            filtering_channels: false,
            forum: None,
            post_index: 0,
    older_posts: None,
    older_dry: (0, 0),
    forum_tag_list: Vec::new(),
    forum_tags_kept: Vec::new(),
    post_tags: Vec::new(),
    all_posts: Vec::new(),
    post_filter: None,
            posting: None,
            voice: None,
            voice_state: String::new(),
            notice_since: std::time::Instant::now(),
            notice_last: None,
        notice_fresh: std::cell::Cell::new(false),
            saving: Vec::new(),
            more_files: Vec::new(),
            failed_media: std::collections::HashMap::new(),
            downloads: Vec::new(),
            viewing: None,
            pending_avatar: None,
            viewer_zoom: 0,
            viewer_message: None,
            viewer_at: 0,
            reading_into: None,
            editor_wanted: false,
            pinned_emoji: Vec::new(),
            list_offsets: Default::default(),
            list_rows: Default::default(),
            popup_area: Default::default(),
            popup_rows: Default::default(),
            folders: Vec::new(),
            naming_folder: None,
            closed_folders: Vec::new(),
            chores: Vec::new(),
            answers: Vec::new(),
            chore_asked: None,
            places: Vec::new(),
            places_wanted: false,
            trail: Vec::new(),
            stepping: false,
            ringing: None,
            box_for: None,
            wheel: std::cell::RefCell::new(None),
            granted: None,
            barred: None,
            standings: std::collections::HashMap::new(),
            far_emojis: Vec::new(),
            full: false,
            locked: false,
            needs_tag: false,
            player: "mpv".to_owned(),
            last_sent: std::collections::HashMap::new(),
            retry_at: std::collections::HashMap::new(),
            voice_overlay_path: None,
            voice_exported: None,
    voice_members: Vec::new(),
    voice_index: 0,
    sharing: false,
    camera: false,
    preview: None,
    uncovered: Default::default(),
    watching: None,
    watch_paused: false,
    read_marks: std::collections::HashMap::new(),
    read_marks_path: None,
    drafts_path: None,
    reconnecting_since: None,
    voice_sound: true,
    inbox_server: None,
    threads_channel: None,
    pending_files: Vec::new(),
    chord: None,
    sending_files: Vec::new(),
    sending_text: Vec::new(),
    sending_replies: std::collections::HashMap::new(),
    sending_edit: Vec::new(),
    sending_post: Vec::new(),
    kept_posts: std::collections::HashMap::new(),
    command_line: String::new(),
    files_at: std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
    visible_messages: std::cell::RefCell::new(Vec::new()),
    message_rows: std::cell::RefCell::new(Vec::new()),
    channel_rows: std::cell::RefCell::new(Vec::new()),
    guild_restored: false,
    member_rows: std::cell::RefCell::new(Vec::new()),
    last_click: std::cell::RefCell::new(None),
    channel_width: std::cell::Cell::new(23),
    member_width: std::cell::Cell::new(24),
    rail_width: std::cell::Cell::new(18),
    hidden: std::cell::Cell::new(0),
    self_deaf: std::cell::Cell::new(false),
    latest: std::sync::Arc::new(std::sync::Mutex::new(None)),
    dragging: std::cell::Cell::new(false),
    dragging_members: std::cell::Cell::new(false),
    dragging_rail: std::cell::Cell::new(false),
    poll_ticks: Vec::new(),
    thread_rows: std::cell::RefCell::new(Vec::new()),
    more_rows: std::cell::RefCell::new(Vec::new()),
    confirm_signout: false,
    me_bio: None,
    me_pronouns: None,
    me_guild_pronouns: None,
    sign_out_now: false,
    refused: None,
    preview_big: false,
            motion: crate::motion::Motion::default(),
            leaving: Default::default(),
            talk: std::cell::RefCell::default(),
            guild_rows: std::cell::RefCell::default(),
            post_rows: std::cell::RefCell::default(),
            scenery: false,
            scene_at: std::cell::Cell::new(4.0),
            scene_clock: std::cell::Cell::new(f32::NAN),
            scene_from: 0.0,
            world: std::cell::RefCell::default(),
            look_before: None,
        }
    }

    /// open the list of values for one setting
    pub fn choose(&mut self, choice: Choice) {
        self.choosing = Some(choice);
        self.open_overlay(OverlayKind::Choice);
    }

    /// open the custom status for typing, with what is there now already in it
    ///
    /// the text starts in the box rather than empty, so changing one word does not
    /// mean typing the whole line again
    pub fn edit_activity(&mut self) {
        let current = self.settings.activity.clone().unwrap_or_default();
        self.overlay = Some(Overlay {
            kind: OverlayKind::Prompt,
            title: None,
            // the line itself is the only thing to see, so there are no rows
            items: Vec::new(),
            query: current,
            at: None,
            selected: 0,
            hint: None,
            groups: Vec::new(),
            shown: usize::MAX,
        });
    }

    /// open the prompt that renames the thread that is open, on the name it already has
    ///
    /// the hint is the box's own, because an empty answer here keeps the name rather
    /// than clearing anything, and one place builds this prompt so the menu and the
    /// frame a render draws cannot say different things
    /// the prompt that changes the bio on this account's profile
    pub fn bio_prompt(&mut self) {
        self.editing_bio = true;
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("your bio".to_owned());
            overlay.hint = Some("190 characters   empty clears it".to_owned());
            // empty, and an empty answer clears it: discord takes a blank bio
            overlay.query = String::new();
        }
    }

    /// the picture a profile can carry, as the data uri discord takes
    ///
    /// the shape comes from the file's own name, because discord reads the header of
    /// the uri rather than the bytes; a name it does not know is refused here instead
    /// of being sent to be refused there
    pub fn avatar_data_uri(path: &str) -> Result<String, String> {
        const TYPES: [(&str, &str); 5] = [
            ("png", "image/png"),
            ("jpg", "image/jpeg"),
            ("jpeg", "image/jpeg"),
            ("gif", "image/gif"),
            ("webp", "image/webp"),
        ];
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Err("a picture needs a path".to_owned());
        }
        let lower = trimmed.to_ascii_lowercase();
        let Some((_, kind)) = TYPES.iter().find(|(ext, _)| lower.ends_with(&format!(".{ext}"))) else {
            return Err("that is not a png, a jpeg, a gif or a webp".to_owned());
        };
        let bytes = std::fs::read(trimmed).map_err(|error| format!("could not read that picture: {error}"))?;
        if bytes.is_empty() {
            return Err("that picture is empty".to_owned());
        }
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{kind};base64,{encoded}"))
    }

    /// the prompt that changes the pronouns this server shows on your profile
    pub fn guild_pronouns_prompt(&mut self) {
        self.editing_guild_pronouns = true;
        self.prompt_guild = self.selected_guild().map(|row| row.id.clone());
        // what this server shows, once it has answered for this server: the box starts on it
        // so an answer is an edit, and an empty answer still clears it. a server that has not
        // answered, or answered for another one, starts the box empty
        let now = match (self.prompt_guild.as_deref(), self.me_guild_pronouns.as_ref()) {
            (Some(guild), Some((answered, pronouns))) if guild == answered => {
                pronouns.clone().unwrap_or_default()
            }
            _ => String::new(),
        };
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("your pronouns here".to_owned());
            overlay.hint = Some("40 characters   empty clears them".to_owned());
            overlay.query = now;
        }
    }

    /// the prompt that changes your nickname in the server being read
    ///
    /// a nickname belongs to one server, so this prompt only exists while one is open;
    /// an empty answer clears it back to the name on the account
    /// start typing the nickname where it sits on the card rather than in a box of its own
    ///
    /// the flags the prompt would set are set, so the answer goes out through the same
    /// `answer_prompt` and the same checks; what is different is that no prompt is opened,
    /// so the card stays where it is and the field is edited in the row it is drawn on
    pub fn nickname_in_place(&mut self) {
        self.editing_nickname = true;
        self.prompt_guild = self.selected_guild().map(|row| row.id.clone());
        self.card_field = Some("nickname".to_owned());
        self.card_edit = Some(
            self.snapshot
                .members
                .get(self.member_index)
                .and_then(|member| member.nick.clone())
                .unwrap_or_default(),
        );
    }

    pub fn nickname_prompt(&mut self) {
        self.editing_nickname = true;
        self.prompt_guild = self.selected_guild().map(|row| row.id.clone());
        // the box starts on the nickname this server has, so changing one letter does not
        // mean typing the whole name again; an empty answer still puts the name back
        let current = self
            .snapshot
            .members
            .get(self.member_index)
            .and_then(|member| member.nick.clone())
            .unwrap_or_default();
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("your nickname here".to_owned());
            overlay.hint = Some("32 characters   empty puts your name back".to_owned());
            overlay.query = current;
        }
    }

    /// the picture the picture row was given, shown before it is sent
    ///
    /// the picture is looked at in the viewer, with the line that says what the keys do, so a
    /// path that reads is never sent sight unseen
    pub fn preview_avatar(&mut self, path: &str) {
        self.pending_avatar = Some(path.to_owned());
        self.viewing = Some(path.to_owned());
        self.viewer_zoom = 0;
        let mut overlay = Overlay::of(OverlayKind::Viewer, Vec::new());
        overlay.title = Some("your new picture".to_owned());
        overlay.hint = Some("enter sends it   esc keeps the one that is there".to_owned());
        self.overlay = Some(overlay);
    }

    /// the prompt that says what the account is playing, which is the line under its name
    /// everywhere discord shows it
    pub fn playing_prompt(&mut self) {
        self.editing_playing = true;
        // the box starts on what it says now, so a name can be changed without typing it again
        let now = self.playing_now.clone().unwrap_or_default();
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("what you are playing".to_owned());
            overlay.hint = Some("64 characters   empty clears it".to_owned());
            overlay.query = now;
        }
    }

    /// the prompt that changes the pronouns on this account's profile
    pub fn pronouns_prompt(&mut self) {
        self.editing_pronouns = true;
        // the box starts on what they are, so an answer is an edit; an empty answer still
        // clears them, and discord takes a blank one
        let now = self.me_pronouns.clone().unwrap_or_default();
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("your pronouns".to_owned());
            overlay.hint = Some("40 characters   empty clears them".to_owned());
            overlay.query = now;
        }
    }

    /// the prompt that sets the picture on this account's profile
    pub fn avatar_prompt(&mut self) {
        self.editing_avatar = true;
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("the path to your picture".to_owned());
            overlay.hint = Some("a path to a png, jpeg, gif or webp".to_owned());
            // empty: the card behind it already draws the picture that is there
            overlay.query = String::new();
        }
    }

    /// the prompt that changes the name discord shows for this account
    /// start typing the name across discord where it sits on the card, the way the nickname
    /// is typed into its row: the flag the prompt sets is set, so the answer goes out through
    /// the same `answer_prompt`, and no prompt is opened
    pub fn name_in_place(&mut self, current: &str) {
        self.renaming_self = true;
        self.card_field = Some("change your name".to_owned());
        self.card_edit = Some(current.to_owned());
    }

    /// start typing the bio across discord where it sits on the card, the way the name is
    /// typed into its row: the flag the prompt sets is set, so the answer goes out through the
    /// same `answer_prompt`, and no prompt is opened
    pub fn bio_in_place(&mut self, current: &str) {
        self.editing_bio = true;
        self.card_field = Some("change your bio".to_owned());
        self.card_edit = Some(current.to_owned());
    }

    /// start typing the pronouns across discord where it sits on the card, the way the name is
    /// typed into its row: the flag the prompt sets is set, so the answer goes out through the
    /// same `answer_prompt`, and no prompt is opened
    pub fn pronouns_in_place(&mut self, current: &str) {
        self.editing_pronouns = true;
        self.card_field = Some("change your pronouns".to_owned());
        self.card_edit = Some(current.to_owned());
    }

    /// start typing the path to a new picture where it sits on the card, the way the name is
    /// typed into its row: the flag the prompt sets is set, so the answer goes out through the
    /// same `answer_prompt`, which reads the file and puts the picture up to be looked at
    /// before it is sent
    pub fn picture_in_place(&mut self) {
        self.editing_avatar = true;
        self.card_field = Some("change your picture".to_owned());
        // empty: the card already draws the picture that is there
        self.card_edit = Some(String::new());
    }

    pub fn rename_self_prompt(&mut self, current: &str) {
        self.renaming_self = true;
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("your name across discord".to_owned());
            overlay.hint = Some("32 characters   a name cannot be empty".to_owned());
            // the box starts on the name the account has, so one letter can be changed
            // without typing the whole name again
            overlay.query = current.to_owned();
        }
    }

    pub fn rename_thread_prompt(&mut self, thread: &str, name: &str) {
        let mut overlay = Overlay::of(OverlayKind::Prompt, Vec::new());
        overlay.title = Some("the thread's name".to_owned());
        overlay.query = name.to_owned();
        overlay.hint = Some(format!(
            "{} saves   {} keeps the name",
            self.keymap.keys_label(crate::keymap::Binding::Open),
            self.keymap.keys_label(crate::keymap::Binding::Dismiss),
        ));
        self.renaming_thread = Some(thread.to_owned());
        self.overlay = Some(overlay);
    }

    /// take the typed custom status, save it, and hand back the status to send
    pub fn apply_activity(&mut self, text: &str) -> Option<String> {
        let trimmed = text.trim();
        self.settings.activity =
            if trimmed.is_empty() { None } else { Some(trimmed.to_owned()) };
        let value = match &self.settings.activity {
            Some(activity) => janem_discord::config::toml_string(activity),
            None => "\"\"".to_owned(),
        };
        let saved = self.save_setting("presence", "activity", &value);
        let base = match &self.settings.activity {
            Some(activity) => format!("custom status: {activity}"),
            None => "custom status cleared".to_owned(),
        };
        self.notice = Some(self.presence_note(base, saved));
        Some(self.settings.status.clone())
    }

    /// take the picked value, write it into the config file, and say what happened
    ///
    /// returns the new status when the change is one only the gateway can carry,
    /// so the caller can send it
    /// write the member list's current width down, for a drag that just ended
    /// the version that is out, when it is newer than the one running
    /// whether the account is deafened
    pub fn deafened(&self) -> bool {
        self.self_deaf.get()
    }

    /// the call the account is in, in one phrase for the header: the room it is in, and
    /// whether the screen is going out with it. the strip over the conversation says the same
    /// thing at length and says how to leave; this is the one mark that says a call is on at
    /// all, above everything else
    pub fn call_label(&self) -> Option<String> {
        let channel = self.voice.as_deref()?;
        let room = self
            .snapshot
            .channels
            .iter()
            .find(|row| row.id == channel)
            .map(|row| row.name.clone())
            .unwrap_or_default();
        Some(match (room.trim().is_empty(), self.sharing) {
            (true, true) => "in a call, sharing".to_owned(),
            (true, false) => "in a call".to_owned(),
            (false, true) => format!("in {room}, sharing"),
            (false, false) => format!("in {room}"),
        })
    }

    /// remember being deafened in the file, so the next start comes up the same way
    pub fn deafened_set(&mut self, on: bool) {
        self.self_deaf.set(on);
        self.save_setting("ui", "self_deaf", if on { "on" } else { "off" });
    }

    /// whether a point is on the notice card that was drawn last frame
    pub fn on_notice(&self, x: u16, y: u16) -> bool {
        self.regions.get().notice_card.is_some_and(|card| {
            x >= card.x && x < card.right() && y >= card.y && y < card.bottom()
        })
    }

    /// whether a pane is hidden by hand
    pub fn hides(&self, pane: Pane) -> bool {
        let bit = match pane {
            Pane::Guilds => 1,
            Pane::Channels => 2,
            Pane::Members => 4,
            Pane::Messages => 0,
        };
        self.hidden.get() & bit != 0
    }

    /// bring a pane back, which a jump into it does: keys in a pane nobody can see are keys
    /// in the dark
    pub fn show(&mut self, pane: Pane) {
        let bit = match pane {
            Pane::Guilds => 1,
            Pane::Channels => 2,
            Pane::Members => 4,
            Pane::Messages => 0,
        };
        self.hidden.set(self.hidden.get() & !bit);
    }

    /// hide the pane the keys are in, or bring it back. the conversation stays whatever is
    /// asked: a client with nothing to read is not a client
    pub fn toggle_pane(&mut self) -> String {
        // the digit is the way back: once the list has gone the keys fall to the
        // conversation, and there the hide key answers for the conversation instead
        let (bit, name, digit) = match self.focus {
            Pane::Guilds => (1u8, "the servers", "1"),
            Pane::Channels => (2, "the channels", "2"),
            Pane::Members => (4, "the people", "4"),
            Pane::Messages => {
                return "the conversation stays, there would be nothing to read".to_owned();
            }
        };
        self.hidden.set(self.hidden.get() ^ bit);
        let hidden = self.hidden.get() & bit != 0;
        if hidden {
            // the keys fall to the conversation: they were in the list that just went
            self.focus = Pane::Messages;
        }
        // remembered in the file, so the lists that were put away stay away
        if !self.save_setting("ui", "hidden", &self.hidden.get().to_string()) {
            self.notice = Some("this list is hidden for this run only".to_owned());
        }
        if hidden {
            format!("{name} hidden, {digit} brings them back")
        } else {
            format!("{name} back")
        }
    }

    pub fn newer_version(&self) -> Option<String> {
        let latest = self.latest.lock().ok()?.clone()?;
        janem_discord::update::newer(env!("CARGO_PKG_VERSION"), &latest).then_some(latest)
    }

    pub fn remember_member_width(&mut self) -> bool {
        let width = self.member_width.get();
        self.save_setting("ui", "member_width", &width.to_string())
    }

    /// write the channel list's current width down, for a drag that just ended
    ///
    /// a drag sets the width on every event it fires, so the file is written once, when
    /// the hand lets go, rather than a hundred times on the way across the screen
    /// write the servers' current width down, for a drag that just ended
    pub fn remember_rail_width(&mut self) -> bool {
        let width = self.rail_width.get();
        self.save_setting("ui", "rail_width", &width.to_string())
    }

    pub fn remember_channel_width(&mut self) -> bool {
        let width = self.channel_width.get();
        self.save_setting("ui", "channel_width", &width.to_string())
    }

    /// write the folder the file picker was in, so it opens there next time
    ///
    /// a person who sends files from one folder sends them from that folder every time,
    /// and walking back to it every session is exactly the friction this list exists to
    /// remove
    pub fn remember_folder(&mut self) {
        let path = self.files_at.display().to_string();
        let quoted = janem_discord::config::toml_string(&path);
        self.save_setting("ui", "last_folder", &quoted);
    }

    /// remember where reading got to in a channel, and write it down
    ///
    /// the file is small and written once per channel left, so it is written whole
    /// rather than appended to: a half written line here would lose every mark
    pub fn remember_read_mark(&mut self, channel: &str, message: &str) {
        self.read_marks.insert(channel.to_owned(), message.to_owned());
        let Some(path) = self.read_marks_path.clone() else {
            return;
        };
        let Ok(text) = serde_json::to_string(&self.read_marks) else {
            return;
        };
        if let Err(err) = std::fs::write(&path, text) {
            self.wrong(format!("could not keep where you were reading: {err}"));
        }
    }

    /// bring a mark up to the newest message when the server says the channel is read
    ///
    /// the mark is kept here and the dot comes from discord, so the two can disagree
    /// after the same channel is read somewhere else. when they do, the server wins: a
    /// "3 new" line above messages that were already read is worse than no line
    pub fn sync_read_mark(&mut self) {
        let Some(channel) = self.reading_channel() else {
            return;
        };
        let unread = self
            .snapshot
            .channels
            .iter()
            .find(|row| row.id == channel)
            .map(|row| row.unread)
            .unwrap_or(false);
        if unread {
            return;
        }
        let Some(newest) = self.snapshot.messages.last().map(|row| row.id.clone()) else {
            return;
        };
        // only a mark that exists is moved: a channel with no mark has no line to fix
        let behind = self
            .read_marks
            .get(&channel)
            .is_some_and(|mark| mark != &newest);
        if behind {
            self.remember_read_mark(&channel, &newest);
        }
    }

    /// keep every draft where it will be found again, whole: a half written file would lose
    /// all of them at once
    ///
    /// this writes what is put away, not what is in the box: the box belongs to the channel
    /// being read, and `keep_the_box` puts it here first
    pub fn keep_drafts(&mut self) {
        let Some(path) = self.drafts_path.clone() else {
            return;
        };
        let Ok(text) = serde_json::to_string(&self.drafts) else {
            return;
        };
        if let Err(err) = std::fs::write(&path, text) {
            self.wrong(format!("could not keep your drafts: {err}"));
        }
    }

    /// put the words in the box away as this channel's draft, or take the draft away when the
    /// box is empty: a channel left blank has nothing to bring back
    pub fn keep_the_box(&mut self) {
        let Some(channel) = self.composer_channel() else {
            return;
        };
        let said = self.composer.clone();
        if said.trim().is_empty() {
            self.drafts.remove(&channel);
        } else {
            self.drafts.insert(channel, said);
        }
    }

    /// read the drafts back, quietly: no file yet is the first run, not a problem
    pub fn load_drafts(&mut self) {
        let Some(path) = self.drafts_path.clone() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if let Ok(drafts) = serde_json::from_str(&text) {
            self.drafts = drafts;
        }
    }

    /// read the marks back, quietly: no file yet is the first run, not a problem
    pub fn load_read_marks(&mut self) {
        let Some(path) = self.read_marks_path.clone() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if let Ok(marks) = serde_json::from_str(&text) {
            self.read_marks = marks;
        }
    }

    /// put the cursor on the message the selected one answers
    ///
    /// a reply says who it answers and which message; this is how a person gets from one
    /// to the other without scrolling by hand. it answers with a sentence either way,
    /// because a message older than the loaded history cannot be jumped to and saying so
    /// is better than a key that seems to do nothing
    pub fn jump_to_reply(&mut self) -> Option<String> {
        let Some((id, author)) = self.selected_message().and_then(|row| row.reply_to.clone())
        else {
            return Some("this message is not a reply to anything".to_owned());
        };
        match self.snapshot.messages.iter().position(|row| row.id == id) {
            Some(index) => {
                self.message_index = index;
                self.focus = Pane::Messages;
                Some(format!("jumped to {author}'s message"))
            }
            None => Some(format!("{author}'s message is older than what is loaded here")),
        }
    }

    /// widen or narrow the list the cursor is in by a couple of columns
    ///
    /// the same bounds a drag on the channel list's edge has, so the two ways of doing
    /// this cannot leave a list in a width the other one would refuse, and the notice
    /// says which list and where it landed, because a width is a number nobody can
    /// check by eye
    pub fn resize_pane(&mut self, wider: bool) {
        let (which, width, low, high) = match self.focus {
            Pane::Members => ("the member list", &self.member_width, 14, 40),
            Pane::Guilds => ("the servers", &self.rail_width, 8, 40),
            // the message list takes what is left, so its key acts on the list beside
            // it rather than pretending to resize something that has no width of its own
            _ => ("the channel list", &self.channel_width, 12, 40),
        };
        let now = width.get();
        let next = if wider { now.saturating_add(2) } else { now.saturating_sub(2) };
        let next = next.clamp(low, high);
        width.set(next);
        // remembered in the file, so a width is set once rather than every start
        let key = match which {
            "the member list" => "member_width",
            "the servers" => "rail_width",
            _ => "channel_width",
        };
        let saved = self.save_setting("ui", key, &next.to_string());
        // the setting is a share of the window, so what is said is what it came to here
        let window = self.regions.get().window;
        let wide = match which {
            "the member list" => crate::ui::grid::people_cells(next, window),
            "the servers" => crate::ui::grid::rail_cells(next, window),
            _ => crate::ui::grid::channel_cells(next, window),
        };
        self.notice = Some(match (next == now, saved) {
            (true, _) => format!("{which} stays at {wide} columns"),
            (false, true) => format!("{which}: {wide} columns"),
            (false, false) => format!("{which}: {wide} columns, for this run only"),
        });
    }

    /// where a saved picture goes: the folder a person looks in for the things they
    /// saved, and their home folder when there is no such folder
    pub fn save_folder() -> std::path::PathBuf {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            downloads
        } else {
            home
        }
    }

    /// write what the call looks like, for a stream overlay to read
    ///
    /// an overlay is a second window that wants to say who is talking without being
    /// janem, so the call goes into a file beside the cache and goes away when the call
    /// does. it is janem's one output meant for another program to read
    pub fn export_voice_state(&mut self) {
        let Some(path) = self.voice_overlay_path.clone() else {
            return;
        };
        let Some(channel) = self.voice.clone() else {
            // out of the call, the file is a lie, so it goes
            if self.voice_exported.take().is_some() {
                let _ = std::fs::remove_file(&path);
            }
            return;
        };
        let json = voice_state_json(self, &channel);
        if self.voice_exported.as_deref() == Some(json.as_str()) {
            return;
        }
        if std::fs::write(&path, &json).is_ok() {
            self.voice_exported = Some(json);
        }
    }

    /// hold a channel for the seconds discord asked for, from a rate limit
    pub fn hold_channel(&mut self, channel: &str, seconds: u64) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        self.retry_at.insert(channel.to_owned(), until);
    }

    /// the dot on the server's rail row is the sum of its channels, so reading the
    /// last unread one takes the dot with it instead of leaving the server looking
    /// busy with nothing inside
    pub fn refresh_guild_badges(&mut self) {
        let unread = self.snapshot.channels.iter().filter(|channel| channel.unread).count() as u32;
        let mentions: u32 = self.snapshot.channels.iter().map(|channel| channel.mentions).sum();
        let Some(row) = self.snapshot.guilds.get_mut(self.guild_index) else {
            return;
        };
        // the dm rail has no server row of its own, so its count is the unread dms, and
        // it follows the same local clear as the dots rather than waiting for the next
        // rebuild from the cache
        row.unread = unread;
        if row.id == "dm" {
            return;
        }
        row.mentions = mentions;
    }

    /// a notice is a sentence about something that just happened, so it gets a few
    /// seconds and then goes. a sentence that stays forever stops being read, and the
    /// status line is where the things that matter are supposed to be
    /// say something that worked
    pub fn done(&mut self, said: impl Into<String>) {
        self.say(said);
        self.notice_kind = Notice::Done;
    }

    /// say something, which is news either way, and start its clock whatever the last one
    /// said: the same words said again are a new sentence
    pub fn say(&mut self, said: impl Into<String>) {
        self.notice = Some(said.into());
        self.notice_kind = Notice::Said;
        self.notice_fresh.set(true);
    }

    /// say something that did not work, which reads differently from news
    pub fn wrong(&mut self, said: impl Into<String>) {
        self.say(said);
        self.notice_kind = Notice::Wrong;
    }

    pub fn age_notices(&mut self) {
        match self.notice.clone() {
            None => self.notice_last = None,
            Some(text) => {
                let again = self.notice_fresh.replace(false);
                if again || self.notice_last.as_deref() != Some(text.as_str()) {
                    // a new sentence starts its own clock, so a quick second notice is
                    // not cut short by the one before it
                    self.notice_last = Some(text);
                    self.notice_since = std::time::Instant::now();
                } else if self.notice_since.elapsed() >= NOTICE_LIFE {
                    self.notice = None;
                    self.notice_last = None;
                }
            }
        }
    }

    /// a call that ended, whether it never started or it dropped, with the reason on
    /// the notice line where it survives the call it was about
    pub fn voice_closed(&mut self, reason: &str) {
        self.out_of_call();
        self.voice_state = format!("voice: {reason}");
        self.wrong(format!("voice: {reason}"));
    }

    /// why nobody hears this account in the call it is in, or why it hears nobody, when that
    /// is not its own doing
    #[must_use]
    pub fn hushed(&self) -> Option<&'static str> {
        let own = self.voice_members.iter().find(|row| row.user_id == self.snapshot.me_id)?.hush;
        if own.mute {
            Some("muted by a moderator")
        } else if own.suppress {
            Some("you cannot speak here")
        } else {
            own.deaf.then_some("deafened by a moderator")
        }
    }

    /// a call that is over, and everything that was only there with it
    pub fn out_of_call(&mut self) {
        self.voice = None;
        (self.sharing, self.camera) = (false, false);
        self.voice_members.clear();
        self.voice_index = 0;
        (self.preview, self.preview_big, self.watching) = (None, false, None);
    }

    /// let things move, or have them simply be where they are, and remember which
    pub fn toggle_motion(&mut self) {
        let on = !self.settings.motion;
        self.settings.motion = on;
        self.motion.set(on);
        let kept = self.save_setting("ui", "motion", if on { "on" } else { "off" });
        self.notice = Some(match (on, kept) {
            (true, true) => "motion is on".to_owned(),
            (false, true) => "motion is off".to_owned(),
            (true, false) => "motion is on, for this run only".to_owned(),
            (false, false) => "motion is off, for this run only".to_owned(),
        });
    }

    /// everywhere there is to go: where you were lately, what is waiting elsewhere, this
    /// server, people, the servers, and, once something is typed, every channel there is
    fn switcher(&self) -> Overlay {
        use crate::ui::side::plain;
        let here = self.selected_guild().map(|row| row.id.clone()).unwrap_or_default();
        let reading = self.reading_channel().unwrap_or_default();
        let news = |unread: bool, mentions: u32| match mentions {
            0 if unread => "unread".to_owned(),
            0 => String::new(),
            1 => "1 mention".to_owned(),
            n => format!("{n} mentions"),
        };
        let glyph = |voice: bool| if voice { self.theme.icons.voice_channel } else { self.theme.icons.text_channel };
        let far = |place: &Place| {
            let label = if place.guild == "dm" {
                place.name.clone()
            } else {
                format!("{} {}", glyph(place.voice), plain(&place.name))
            };
            let said = news(place.unread, place.mentions);
            let server = if place.guild == "dm" { "dm" } else { plain(&place.guild_name) };
            OverlayItem {
                label,
                key: Some(format!("{}:{}", place.guild, place.channel)),
                description: Some(if said.is_empty() { server.to_owned() } else { format!("{said}, {server}") }),
            }
        };
        let thread_row = |thread: &ThreadRow| {
            let mut said = match (thread.unread, thread.parent.is_empty()) {
                (true, false) => format!("unread in #{}", thread.parent),
                (false, false) => format!("in #{}", thread.parent),
                (true, true) => "unread".to_owned(),
                (false, true) => "thread".to_owned(),
            };
            // how much is in it and how many are in it, when the server has said: a row that
            // says nothing about them is a row the server told nothing about
            if let Some(many) = thread.messages {
                said.push_str(&format!(", {many} message{}", if many == 1 { "" } else { "s" }));
            }
            if let Some(many) = thread.people {
                said.push_str(&format!(", {many} {}", if many == 1 { "person" } else { "people" }));
            }
            if !thread.tags.is_empty() {
                said.push_str(&format!(", tagged [{}]", thread.tags.join(", ")));
            }
            if thread.reactions > 0 {
                said.push_str(&format!(", {} reaction{}", thread.reactions, if thread.reactions == 1 { "" } else { "s" }));
            }
            if !thread.last_words.is_empty() {
                said.push_str(&format!(". {}", thread.last_words));
            }
            OverlayItem {
                label: format!("{} {}", self.theme.icons.thread, thread.name),
                key: Some(format!("thread:{}", thread.id)),
                description: Some(said),
            }
        };
        let mut items: Vec<OverlayItem> = Vec::new();
        let mut groups = Vec::new();
        let mut taken: std::collections::HashSet<&str> = std::collections::HashSet::new();

        // the one before this is on top, so the key and enter go back and forth
        let known: std::collections::HashMap<&str, &Place> =
            self.places.iter().map(|place| (place.channel.as_str(), place)).collect();
        groups.push((items.len(), "lately"));
        for (_, channel) in self.trail.iter().rev().filter(|(_, channel)| *channel != reading) {
            if let Some(place) = known.get(channel.as_str())
                && taken.len() < 5
                && taken.insert(place.channel.as_str())
            {
                items.push(far(place));
            }
        }
        groups.push((items.len(), "waiting elsewhere"));
        let mut waiting: Vec<&Place> = self
            .places
            .iter()
            .filter(|place| place.guild != here && (place.unread || place.mentions > 0))
            .filter(|place| !taken.contains(place.channel.as_str()))
            .collect();
        waiting.sort_by_key(|place| (place.mentions == 0, place.guild != "dm"));
        for place in waiting.into_iter().take(8) {
            taken.insert(place.channel.as_str());
            items.push(far(place));
        }

        // a thread sits under the channel it hangs off
        groups.push((items.len(), if here == "dm" { "people" } else { "here" }));
        for channel in self.snapshot.channels.iter().filter(|channel| !channel.is_category) {
            if !taken.contains(channel.id.as_str()) {
                items.push(OverlayItem {
                    label: format!("{} {}", glyph(channel.is_voice), if here == "dm" { &channel.name } else { plain(&channel.name) }),
                    key: Some(format!("{here}:{}", channel.id)),
                    description: Some(news(channel.unread, channel.mentions)),
                });
            }
            items.extend(self.snapshot.threads.iter().filter(|thread| thread.parent_id == channel.id).map(thread_row));
        }
        // one whose channel is not in the list, a forum post say, still belongs somewhere
        let listed = |thread: &&ThreadRow| !self.snapshot.channels.iter().any(|row| row.id == thread.parent_id);
        items.extend(self.snapshot.threads.iter().filter(listed).map(thread_row));

        if here != "dm" {
            groups.push((items.len(), "people"));
            for dm in self.snapshot.dms.iter().filter(|dm| !taken.contains(dm.id.as_str())) {
                items.push(OverlayItem {
                    label: dm.name.clone(),
                    key: Some(format!("dm:{}", dm.id)),
                    description: Some(if dm.unread { "dm, unread".to_owned() } else { "dm".to_owned() }),
                });
            }
        }
        groups.push((items.len(), "servers"));
        for guild in self.snapshot.guilds.iter().filter(|guild| guild.id != here) {
            let said = news(guild.unread > 0, guild.mentions);
            items.push(OverlayItem {
                label: plain(&guild.name).to_owned(),
                key: Some(format!("{}:", guild.id)),
                description: Some(if said.is_empty() { "server".to_owned() } else { format!("{said}, server") }),
            });
        }
        let shown = items.len();
        for place in self.places.iter().filter(|place| place.guild != here && place.guild != "dm") {
            if !taken.contains(place.channel.as_str()) {
                items.push(far(place));
            }
        }
        let mut overlay = Overlay::of(OverlayKind::Switcher, items);
        (overlay.groups, overlay.shown) = (groups, shown);
        overlay
    }

    /// a channel was opened: it is the newest place on the trail
    pub fn walked(&mut self, channel: &str) {
        let Some(guild) = self.selected_guild().map(|row| row.id.clone()) else { return };
        if self.thread_open.is_some() || self.forum.is_some() {
            return;
        }
        self.trail.retain(|(_, known)| known != channel);
        self.trail.push((guild, channel.to_owned()));
        if self.trail.len() > 20 {
            self.trail.remove(0);
        }
    }

    /// whether any of these may be done here, taken as yes when it is not known
    #[must_use]
    pub fn may(&self, any: u64) -> bool {
        self.granted.is_none_or(|can| can & any != 0)
    }

    /// whether it is known that one of these may be done here
    #[must_use]
    pub fn holds(&self, any: u64) -> bool {
        self.granted.is_some_and(|can| can & any != 0)
    }

    /// why nothing can be written where the box is, when it is known that nothing can
    #[must_use]
    pub fn read_only(&self) -> Option<String> {
        use janem_discord::permission;
        if let Some(barred) = self.barred {
            return Some(barred.said(self.clock()));
        }
        // a new post is a message in the forum, and an answer is one in a thread
        let answering = self.thread_open.is_some() || self.forum.is_some();
        if self.posting.is_some() {
            return (!self.may(permission::SEND)).then(|| "you can answer posts here but not make one".to_owned());
        }
        // whoever looks after the threads can still write in a locked one
        if self.locked && self.granted.is_some() && !self.holds(permission::MANAGE_THREADS) {
            return Some("this thread is locked".to_owned());
        }
        let write = if answering { permission::SEND_IN_THREADS } else { permission::SEND };
        (!self.may(write)).then(|| "you can read here but not write".to_owned())
    }

    /// the emoji of the other servers that can be used where the box is, each with its server
    pub fn emojis_elsewhere(&self) -> impl Iterator<Item = (&str, &EmojiRow)> {
        let here = self.selected_guild().map(|row| row.id.as_str());
        let any = self.may(janem_discord::permission::FAR_EMOJI);
        let far = self.far_emojis.iter().filter(move |(id, ..)| any && Some(id.as_str()) != here);
        far.map(|(_, server, emoji)| (server.as_str(), emoji))
    }

    /// why the voice channel under the cursor cannot be joined, when that is known. discord
    /// does not answer somebody it does not let in
    #[must_use]
    pub fn shut_out(&self) -> Option<String> {
        use janem_discord::permission;
        if let Some(barred) = self.barred {
            return Some(barred.said(self.clock()));
        }
        if !self.may(permission::CONNECT) {
            return Some("you cannot join that voice channel".to_owned());
        }
        // whoever can move people can come in anyway
        (self.full && !self.holds(permission::MOVE)).then(|| "that voice channel is full".to_owned())
    }

    /// what the time is, which moves on while nothing else does
    pub(crate) fn clock(&self) -> i64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.map_or(self.now, |since| since.as_secs() as i64)
    }

    /// flip one of the plain yes or no settings, by the name its row has
    pub fn toggle_setting(&mut self, row: &str) {
        let (name, value) = match row {
            "24 hour time" => ("clock24", &mut self.settings.clock24),
            "one click opens" => ("one_click", &mut self.settings.one_click),
            "pictures" => ("pictures", &mut self.settings.pictures),
            "send typing" => ("typing", &mut self.settings.typing),
            "servers wide" => {
                self.notice = Some(self.cycle_rail_width());
                return;
            }
            _ => return,
        };
        *value = !*value;
        let on = *value;
        crate::adapter::use_24_hours(self.settings.clock24);
        if !self.save_setting("ui", name, if on { "on" } else { "off" }) {
            self.notice = Some(format!("{row} is changed for this run only"));
        }
    }

    /// the inbox row under the cursor is marked read: it comes off the list here and the
    /// backend is told, so it does not come back with the next fetch
    pub fn forget_inbox_row(&mut self) -> Option<janem_discord::MessageId> {
        let (on, place) = {
            let overlay = self
                .overlay
                .as_ref()
                .filter(|overlay| overlay.kind == OverlayKind::Inbox)?;
            let rows = overlay.filtered();
            let item = rows.get(overlay.selected)?;
            (overlay.selected, item.description.clone()?)
        };
        // the row keeps where it happened in its description, channel and message apart
        let (channel, message) = place.split_once(':')?;
        let id = message.parse::<u64>().ok()?;
        let gone = self
            .snapshot
            .inbox
            .iter()
            .position(|row| row.channel == channel && row.message_id == message)?;
        self.snapshot.inbox.remove(gone);
        self.open_overlay(OverlayKind::Inbox);
        if let Some(overlay) = &mut self.overlay {
            overlay.selected = on.min(overlay.items.len().saturating_sub(1));
        }
        Some(janem_discord::MessageId(id))
    }

    /// the card a prompt was opened from comes back, with the cursor on the row that was
    /// being changed: changing one field should not leave the card to be found again
    pub fn return_to_card(&mut self) {
        let Some(label) = self.card_return.take() else {
            return;
        };
        self.open_overlay(OverlayKind::Profile);
        if let Some(overlay) = &mut self.overlay {
            overlay.selected = overlay
                .items
                .iter()
                .position(|item| item.label == label)
                .unwrap_or(0);
        }
    }

    /// a row that is a level rather than an on and off, stepped where it sits
    ///
    /// the same rows the list of its own shows, one at a time, so changing one thing does not
    /// mean opening a list and coming back to the row it was on
    pub fn step_choice(&mut self, choice: Choice, step: isize) -> Option<String> {
        let rows: Vec<String> = choice_items(choice).into_iter().map(|item| item.label).collect();
        if rows.is_empty() {
            return None;
        }
        let now = match choice {
            Choice::Status => self.settings.status.clone(),
            Choice::Notifications => if self.settings.notifications { "on" } else { "off" }.to_owned(),
            Choice::Cache => self.settings.messages_per_channel.to_string(),
        };
        let at = rows.iter().position(|row| *row == now).unwrap_or(0) as isize;
        let count = rows.len() as isize;
        let next = rows[(((at + step) % count + count) % count) as usize].clone();
        // the row is changed here, where the list would have been: the same value the list
        // would have set, so the two ways of changing it cannot disagree
        self.apply_choice(&next);
        match choice {
            Choice::Status => self.settings.status = next.clone(),
            Choice::Notifications => self.settings.notifications = next == "on",
            Choice::Cache => {
                if let Ok(kept) = next.parse::<usize>() {
                    self.settings.messages_per_channel = kept;
                }
            }
        }
        Some(next)
    }

    /// how a picture is drawn is a row with levels rather than an on and off, so it moves a
    /// step at a time and each step is written down: auto asks the terminal, and the rest say
    /// what to draw with
    pub fn cycle_pictures(&mut self, step: isize) -> String {
        const MODES: [&str; 5] = ["auto", "blocks", "sixel", "kitty", "iterm2"];
        let at = MODES.iter().position(|mode| *mode == self.images).unwrap_or(0) as isize;
        let count = MODES.len() as isize;
        let next = MODES[((at + step) % count + count) as usize % MODES.len()];
        self.images = next.to_owned();
        let (how, _) = crate::media::terminal(&self.images);
        let said = crate::media::pictures_line(how);
        if !self.save_setting("ui", "images", next) {
            return format!("{said}, for this run only");
        }
        said
    }

    /// the servers' width is a row as well as a key: it cycles, and it is written down
    pub fn cycle_rail_width(&mut self) -> String {
        let next = match self.rail_width.get() {
            ..=20 => 24,
            21..=27 => 30,
            28..=34 => 36,
            _ => 18,
        };
        self.rail_width.set(next);
        let window = self.regions.get().window;
        let wide = crate::ui::grid::rail_cells(next, window);
        if !self.save_setting("ui", "rail_width", &next.to_string()) {
            return format!("the servers: {wide} columns, for this run only");
        }
        format!("the servers: {wide} columns")
    }

    /// turn the room filter on or off, remember it, and say what it is now
    ///
    /// the microphone is where it happens, so the caller sends this to the backend as
    /// well: a setting that only changed a line on screen would be a lie
    pub fn toggle_noise(&mut self) -> bool {
        let on = !self.settings.noise_suppression;
        self.settings.noise_suppression = on;
        let saved = self.save_setting("ui", "noise_suppression", if on { "on" } else { "off" });
        self.notice = Some(format!(
            "noise filter: {}{}",
            if on { "on, the room comes out of the microphone" } else { "off, it sends what it hears" },
            if saved { "" } else { ", for this run only" }
        ));
        on
    }

    pub fn apply_choice(&mut self, value: &str) -> Option<String> {
        let choice = self.choosing.take();
        match choice {
            Some(Choice::Status) => {
                let status = janem_discord::gateway::clean_status(value).to_owned();
                self.settings.status = status.clone();
                let saved = self.save_setting(
                    "presence",
                    "status",
                    &janem_discord::config::toml_string(&status),
                );
                self.notice = Some(self.presence_note(format!("status: {status}"), saved));
                Some(status)
            }
            Some(Choice::Notifications) => {
                self.settings.notifications = value == "on";
                // quoted, because `notifications = on` is not a toml value and a file
                // that will not load loses every setting in it, not just this one
                let quoted = janem_discord::config::toml_string(value);
                let saved = self.save_setting("ui", "notifications", &quoted);
                self.notice = Some(if self.settings.notifications {
                    format!("notifications: on{}", if saved { "" } else { ", for this run only" })
                } else {
                    format!("notifications: off{}", if saved { "" } else { ", for this run only" })
                });
                None
            }
            Some(Choice::Cache) => {
                match value.parse::<usize>() {
                    Ok(count) if count > 0 => {
                        self.settings.messages_per_channel = count;
                        let saved = self.save_setting("", "messages_per_channel", &count.to_string());
                        if saved {
                            self.done(format!("messages kept: {count}, from the next start"));
                        } else {
                            self.wrong(format!("messages kept: {count}, for this run only"));
                        }
                    }
                    _ => self.wrong(format!("{value} is not a number of messages")),
                }
                None
            }
            None => None,
        }
    }

    /// finish a presence change's notice, saying whether it is on the wire yet
    ///
    /// a status set while the socket is down is saved and sent later, and saying
    /// "saved" alone would leave someone wondering why discord still shows the old
    /// one
    fn presence_note(&self, base: String, saved: bool) -> String {
        let connected = matches!(self.snapshot.connection, Connection::Ready);
        match (saved, connected) {
            (true, true) => format!("{base}, saved and sent"),
            (true, false) => format!("{base}, saved, and sent when janem reconnects"),
            (false, true) => format!("{base}, sent, but not saved"),
            (false, false) => format!("{base}, for this run only"),
        }
    }

    /// write one key into the config file, and say whether it landed
    /// wear the look under the cursor of the list, to see it before choosing it
    pub fn preview_look(&mut self) {
        let Some(overlay) = self.overlay.as_ref().filter(|open| open.kind == OverlayKind::Looks) else {
            return;
        };
        let under = overlay
            .filtered()
            .get(overlay.selected)
            .and_then(|item| crate::looks::Look::named(&item.label));
        let wanted = under.or(self.look_before);
        if let Some(look) = wanted.filter(|look| *look != self.theme.look()) {
            self.theme.wear(look);
        }
    }

    /// choose a look for good, and write it down
    pub fn keep_look(&mut self, look: crate::looks::Look) {
        self.look_before = None;
        self.theme.wear(look);
        let name = look.name();
        let kept = self.theme_path.clone().is_some_and(|path| {
            let entry = ("look".to_owned(), format!("\"{name}\""));
            janem_discord::config::patch(&path, "", &[entry]).is_ok()
        });
        if kept {
            self.done(format!("theme: {name}"));
        } else {
            self.wrong(format!("theme: {name}, for this run only"));
        }
    }

    /// put on the look after this one and keep it, for flipping through them in place
    pub fn next_look(&mut self) {
        let all = crate::looks::Look::ALL;
        let at = all.iter().position(|look| *look == self.theme.look()).unwrap_or(0);
        self.keep_look(all[(at + 1) % all.len()]);
    }

    /// show or clear the scenery, and remember which
    pub fn toggle_scenery(&mut self) {
        let on = !self.scenery;
        self.scenery = on;
        let kept = self.save_setting("ui", "scenery", if on { "true" } else { "false" });
        self.notice = Some(match (on, kept) {
            (true, true) => "scenery is on".to_owned(),
            (false, true) => "scenery is off".to_owned(),
            (true, false) => "scenery is on, for this run only".to_owned(),
            (false, false) => "scenery is off, for this run only".to_owned(),
        });
    }

    /// write one colour into the theme file, keeping everything else in it
    pub fn save_theme(&mut self, token: crate::theme::Token, value: &str) -> bool {
        let Some(path) = self.theme_path.clone() else {
            self.notice =
                Some("there is no theme file on this system, so nothing was saved".to_owned());
            return false;
        };
        let entry = (token.name().to_owned(), format!("\"{value}\""));
        match janem_discord::config::patch(&path, "color", &[entry]) {
            Ok(()) => true,
            Err(err) => {
                self.wrong(format!("could not write {}: {err}", path.display()));
                false
            }
        }
    }

    fn save_setting(&mut self, section: &str, key: &str, value: &str) -> bool {
        let Some(path) = self.config_path.clone() else {
            self.wrong("there is no config file on this system, so nothing was saved");
            return false;
        };
        match janem_discord::config::patch(&path, section, &[(key.to_owned(), value.to_owned())]) {
            Ok(()) => true,
            Err(err) => {
                self.wrong(format!("could not write {}: {err}", path.display()));
                false
            }
        }
    }

    /// read the keymap file, writing every default into it the first time
    ///
    /// this cannot fail the way a config can: whatever is wrong with the file is a
    /// line in settings, and the keys stay usable either way
    pub fn load_keymap(&mut self) {
        match crate::keymap::default_path() {
            Some(path) => {
                let loaded = crate::keymap::Keymap::load(&path);
                self.keymap = loaded.keymap;
                self.keymap_warnings = loaded.warnings;
                self.keymap_path = Some(loaded.path);
            }
            None => self.keymap_warnings.push(
                "there is no config folder on this system, so the keys are the defaults and cannot be edited"
                    .to_owned(),
            ),
        }
    }

    /// the prompt that takes the next key pressed as the one that talks in a call
    ///
    /// the file is where the keys live, and it is the only place they were changed from
    /// before this: asking for the key here writes it back there rather than keeping a
    /// second answer for the length of one session
    pub fn capture_talk_key(&mut self) {
        self.capturing_key = true;
        self.open_overlay(OverlayKind::Prompt);
        if let Some(overlay) = &mut self.overlay {
            overlay.title = Some("the talk key".to_owned());
            // short enough to keep the instruction on a narrow terminal: the hint is cut
            // from the front, and "press a key" is the half that has to survive
            overlay.hint = Some(format!(
                "press a key   {} keeps it",
                self.keymap.keys_label(crate::keymap::Binding::Dismiss)
            ));
            overlay.query = self.keymap.keys_label(crate::keymap::Binding::PushToTalk);
        }
    }

    /// keep the key that was pressed for talking, in the file the keys are read from
    pub fn set_talk_key(&mut self, key: crate::keymap::Key) {
        self.capturing_key = false;
        let label = key.label();
        // a key that already does something would do both, and the second of them without
        // saying so: a talk key that quietly moves the list as well costs a conversation
        if let Some(already) = self
            .keymap
            .lookup(&key.pressed())
            .filter(|binding| *binding != crate::keymap::Binding::PushToTalk)
        {
            self.close_overlay();
            self.wrong(format!("{label} already does something else ({already:?}), so talk is unchanged"));
            return;
        }
        self.keymap.set(crate::keymap::Binding::PushToTalk, vec![key]);
        match self.keymap_path.clone() {
            Some(path) => match self.keymap.save(&path) {
                Ok(()) => self.done(format!("talk is {label}")),
                Err(error) => self.wrong(format!(
                    "talk is {label} for now: could not write {}: {error}",
                    path.display()
                )),
            },
            None => self.wrong(format!("talk is {label} for now: there is no keymap file to keep it in")),
        }
        self.close_overlay();
    }

    /// read the keymap file again, after it has been edited
    pub fn reload_keymap(&mut self) {
        self.load_keymap();
        match self.keymap_warnings.len() {
            0 => self.done("keys reloaded"),
            1 => self.wrong("keys reloaded, with one problem: settings says which"),
            count => self.wrong(format!("keys reloaded, with {count} problems: settings says which")),
        }
    }

    /// which pane is under a point, if any
    pub fn pane_at(&self, column: u16, row: u16) -> Option<Pane> {
        let regions = self.regions.get();
        let inside = |rect: ratatui::layout::Rect| {
            rect.width > 0
                && rect.height > 0
                && column >= rect.x
                && column < rect.x + rect.width
                && row >= rect.y
                && row < rect.y + rect.height
        };
        if inside(regions.rail) {
            Some(Pane::Guilds)
        } else if inside(regions.channels) {
            Some(Pane::Channels)
        } else if inside(regions.messages) {
            Some(Pane::Messages)
        } else if inside(regions.members) {
            Some(Pane::Members)
        } else {
            None
        }
    }

    /// the mentions and dms that deserve a popup right now
    ///
    /// one popup per message, never for the channel being read while the terminal has
    /// focus, and never for the inbox that was already there when janem started: a
    /// backlog is not news
    pub fn take_notes(&mut self) -> Vec<crate::notify::Note> {
        let callers = std::mem::take(&mut self.callers);
        let heard = std::mem::take(&mut self.heard);
        if !self.settings.notifications {
            return Vec::new();
        }
        let reading = self.reading_channel();
        let mut notes = Vec::new();
        let mut fresh = Vec::new();
        for row in &self.snapshot.inbox {
            if self.told.contains(&row.message_id) {
                continue;
            }
            fresh.push(row.message_id.clone());
            if row.quiet || self.focused && reading.as_deref() == Some(row.channel.as_str()) {
                continue;
            }
            let title = match row.guild.as_str() {
                // a conversation with one person is called what they are
                "dm" if row.channel_name == row.author => row.author.clone(),
                "dm" => format!("{} in {}", row.author, row.channel_name),
                _ => format!("{} in #{}", row.author, row.channel_name),
            };
            notes.push(crate::notify::Note {
                title,
                body: row.preview.clone(),
            });
        }
        for id in fresh {
            self.told.insert(id);
        }
        if !self.notes_started {
            self.notes_started = true;
            return Vec::new();
        }
        // what came while somebody was not to be disturbed waits in the inbox, and is not
        // brought up all at once when they are back
        if self.settings.status == "dnd" {
            return Vec::new();
        }
        // who was called by name comes before what was only said
        let seen = |channel: &str| self.focused && reading.as_deref() == Some(channel);
        notes.extend(heard.into_iter().filter(|(channel, _)| !seen(channel)).map(|(_, note)| note));
        // a burst is a reconnect replaying, not four people talking at once
        notes.truncate(3);
        // a call is only news while it rings
        notes.extend(callers.into_iter().map(|(title, does)| crate::notify::Note { title, body: does.to_owned() }));
        notes
    }

    /// start over for another account. what is on screen, what was being written and the call are
    /// the last one's, and only what belongs to the machine and whoever sits at it is kept
    pub fn change_account(&mut self) {
        self.stash_draft();
        let fresh = App::new(self.theme.clone());
        let was = std::mem::replace(self, fresh);
        self.keymap = was.keymap;
        self.keymap_path = was.keymap_path;
        self.keymap_warnings = was.keymap_warnings;
        self.settings = was.settings;
        self.paths = was.paths;
        self.images = was.images;
        self.player = was.player;
        self.config_path = was.config_path;
        self.theme_path = was.theme_path;
        self.channel_width = was.channel_width;
        self.member_width = was.member_width;
        self.rail_width = was.rail_width;
        self.hidden = was.hidden;
        self.self_deaf = was.self_deaf;
        self.scenery = was.scenery;
        self.files_at = was.files_at;
        self.read_marks = was.read_marks;
        self.read_marks_path = was.read_marks_path;
        self.voice_overlay_path = was.voice_overlay_path;
        self.voice_exported = was.voice_exported;
        self.focused = was.focused;
        (self.mic_open, self.hold_to_talk) = (was.mic_open, was.hold_to_talk);
        // what was half written waits for the account it was written with
        self.set_aside = was.set_aside;
        if let Some(account) = &self.settings.account {
            self.set_aside.insert(account.clone(), (was.drafts, was.kept_posts));
        }
    }

    /// the accounts janem holds a session for, and which one is in use
    pub fn set_accounts(&mut self, accounts: Vec<(String, String)>, account: Option<String>) {
        self.settings.accounts = accounts;
        self.settings.account = account;
        if let Some((drafts, posts)) = self.settings.account.as_ref().and_then(|account| self.set_aside.remove(account)) {
            (self.drafts, self.kept_posts) = (drafts, posts);
        }
    }

    /// where the cursor sits in the composer, counted in characters from the start
    pub fn composer_cursor(&self) -> usize {
        let end = self.composer.chars().count();
        self.composer_at.map(|at| at.min(end)).unwrap_or(end)
    }

    /// the same place as a byte offset, for slicing the text
    pub fn composer_cursor_byte(&self) -> usize {
        let at = self.composer_cursor();
        self.composer
            .char_indices()
            .nth(at)
            .map(|(byte, _)| byte)
            .unwrap_or(self.composer.len())
    }

    /// put the cursor somewhere; the end is stored as no cursor at all
    pub fn set_composer_cursor(&mut self, at: usize) {
        let end = self.composer.chars().count();
        self.composer_at = if at >= end { None } else { Some(at) };
    }

    /// type at the cursor rather than always at the end
    pub fn composer_insert(&mut self, text: &str) {
        let at = self.composer_cursor();
        let byte = self.composer_cursor_byte();
        self.composer.insert_str(byte, text);
        self.set_composer_cursor(at + text.chars().count());
    }

    /// where the cursor can be, counted in characters. what is drawn as one is often several: a
    /// flag is two, and a family is five
    fn composer_stops(&self) -> Vec<usize> {
        let mut at = 0;
        let mut stops = vec![0];
        stops.extend(unicode_segmentation::UnicodeSegmentation::graphemes(self.composer.as_str(), true).map(|one| {
            at += one.chars().count();
            at
        }));
        stops
    }

    /// take out what is between two places, and leave the cursor where it was cut
    fn composer_cut(&mut self, from: usize, to: usize) {
        let byte = |at: usize| self.composer.char_indices().nth(at).map_or(self.composer.len(), |(byte, _)| byte);
        let range = byte(from)..byte(to);
        self.composer.replace_range(range, "");
        self.set_composer_cursor(from);
    }

    /// delete the character before the cursor, and say whether there was one
    ///
    /// an emoji goes whole. a syllable goes sign by sign, the way it was typed
    pub fn composer_backspace(&mut self) -> bool {
        let at = self.composer_cursor();
        if at == 0 {
            return false;
        }
        let from = self.composer_stops().into_iter().rev().find(|stop| *stop < at).unwrap_or(0);
        let emoji = |ch: char| matches!(ch, '\u{200d}' | '\u{fe0f}' | '\u{20e3}' | '\u{1f1e6}'..='\u{1f1ff}' | '\u{1f3fb}'..='\u{1f3ff}');
        let whole = self.composer.chars().skip(from).take(at - from).any(emoji);
        self.composer_cut(if whole { from } else { at - 1 }, at);
        true
    }

    /// delete the character under the cursor, which is what delete means
    pub fn composer_delete(&mut self) -> bool {
        let at = self.composer_cursor();
        let Some(to) = self.composer_stops().into_iter().find(|stop| *stop > at) else {
            return false;
        };
        self.composer_cut(at, to);
        true
    }

    /// move the cursor by characters, stopping at both ends
    pub fn composer_move(&mut self, delta: isize) {
        let stops = self.composer_stops();
        let at = self.composer_cursor();
        // one that is inside a character goes to the near end of it first
        let on = match stops.binary_search(&at) {
            Ok(on) => on,
            Err(next) if delta < 0 => next,
            Err(next) => next - 1,
        };
        let to = (on as isize + delta).clamp(0, stops.len() as isize - 1) as usize;
        self.set_composer_cursor(stops[to]);
    }

    /// move the cursor a line up or down, keeping the column where that line is long
    /// enough to hold it
    ///
    /// a draft with a code block or a list in it is the case this exists for: without
    /// it the only way to reach a line above is to hold a movement key down and count
    pub fn composer_move_line(&mut self, delta: isize) {
        let chars: Vec<char> = self.composer.chars().collect();
        // each line as the character it starts at and how long it is, so the cursor can
        // be put back at the same column on another one
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        for (index, ch) in chars.iter().enumerate() {
            if *ch == '\n' {
                lines.push((start, index - start));
                start = index + 1;
            }
        }
        lines.push((start, chars.len() - start));
        let at = self.composer_cursor();
        let on = lines.iter().rposition(|(from, _)| *from <= at).unwrap_or(0);
        let column = at - lines[on].0;
        let to = (on as isize + delta).clamp(0, lines.len() as isize - 1) as usize;
        if to == on {
            return;
        }
        let (from, len) = lines[to];
        self.set_composer_cursor(from + column.min(len));
    }

    /// the newest message in this channel that this account wrote
    ///
    /// it is what up in an empty box puts back in the box, which is how a message gets
    /// fixed or said again without finding it in the history first
    pub fn last_mine(&self) -> Option<(String, String)> {
        self.snapshot
            .messages
            .iter()
            .rev()
            .find(|row| row.mine && row.can_edit)
            .map(|row| (row.id.clone(), row.written.clone().unwrap_or_else(|| row.body.clone())))
    }

    /// the channel a message on its way was sent to, when that is what a number stands for
    pub fn sending_to(&self, nonce: &str) -> Option<String> {
        let text = self.sending_text.iter().map(|(sent, channel, _)| (sent, channel));
        let files = self.sending_files.iter().map(|(sent, channel, ..)| (sent, channel));
        text.chain(files).find(|(sent, _)| *sent == nonce).map(|(_, channel)| channel.clone())
    }

    /// put a refused send's files back under the box, and say what became of them
    ///
    /// the nonce is checked, so a refusal for some other command does not bring back a
    /// set of files that are already gone. the channel is checked too: a refusal that
    /// arrives after the cursor has moved on drops the files rather than putting them
    /// under a box they were never sent from
    pub fn files_refused(&mut self, nonce: &str) -> Refusal {
        let Some(at) = self.sending_files.iter().position(|(sent, ..)| sent == nonce) else {
            return Refusal::NotMine;
        };
        let (_, channel, files, said) = self.sending_files.remove(at);
        // nothing was said there after all, so there is nothing for a slow mode to count from
        self.last_sent.remove(&channel);
        let here = self.composer_channel().as_ref() == Some(&channel);
        let answers = self.sending_replies.remove(nonce);
        if here && self.reply_to.is_none() {
            self.reply_to = answers;
        }
        // what was written with them comes back the same way as words sent on their own
        if here && self.composer.trim().is_empty() {
            self.composer = said;
            self.composer_at = None;
        } else {
            self.keep_words(channel, said);
        }
        if !here {
            return Refusal::Gone;
        }
        // more may have been picked since
        let picked = std::mem::replace(&mut self.pending_files, files);
        self.pending_files.extend(picked);
        // the box takes the cursor as well, so the next key can be the enter that the
        // sentence promises
        self.focus = Pane::Messages;
        self.editing = true;
        Refusal::Back
    }

    /// put a refused message's words back in the box, and say what became of them
    ///
    /// the words go back only into the channel they were written for and only into an
    /// empty box. otherwise they are kept as that channel's draft, because pushing them
    /// in front of what is being typed now would lose the newer words instead
    pub fn text_refused(&mut self, nonce: &str) -> Refusal {
        let Some(at) = self.sending_text.iter().position(|(sent, ..)| sent == nonce) else {
            return Refusal::NotMine;
        };
        let (_, channel, text) = self.sending_text.remove(at);
        self.last_sent.remove(&channel);
        let here = self.composer_channel().as_ref() == Some(&channel);
        let answers = self.sending_replies.remove(nonce);
        if here && self.composer.trim().is_empty() {
            self.reply_to = answers.or(self.reply_to.take());
            self.composer = text;
            self.composer_at = None;
            self.focus = Pane::Messages;
            self.editing = true;
            return Refusal::Back;
        }
        self.keep_words(channel, text);
        Refusal::Gone
    }

    /// put a refused edit back in the box, with the message it was changing
    ///
    /// the words go back with their message only while the same channel is open and the
    /// box is free, the rule a refused message follows: anything else keeps the words as
    /// a draft rather than pushing them in front of something newer
    pub fn edit_refused(&mut self, nonce: &str) -> Refusal {
        let Some(at) = self.sending_edit.iter().position(|(sent, ..)| sent == nonce) else {
            return Refusal::NotMine;
        };
        let (_, channel, message, body) = self.sending_edit.remove(at);
        let here = self.composer_channel().as_ref() == Some(&channel);
        if here && self.composer.trim().is_empty() && self.edit_target.is_none() {
            self.composer = body;
            self.composer_at = None;
            self.edit_target = Some(message);
            self.focus = Pane::Messages;
            self.editing = true;
            return Refusal::Back;
        }
        self.keep_words(channel, body);
        Refusal::Gone
    }

    /// put a refused post back in the box, or keep it for the next one started in that forum
    pub fn post_refused(&mut self, nonce: &str) -> Refusal {
        let Some(at) = self.sending_post.iter().position(|(sent, ..)| sent == nonce) else {
            return Refusal::NotMine;
        };
        let (_, forum, text, tags) = self.sending_post.remove(at);
        self.kept_posts.insert(forum.clone(), (text, tags));
        let here = self.forum.as_ref().is_some_and(|(id, _)| *id == forum) && self.thread_open.is_none();
        if here && self.composer.trim().is_empty() && self.edit_target.is_none() && self.posting.is_none() {
            self.start_post(forum);
            return Refusal::Back;
        }
        Refusal::Gone
    }

    /// the box is for a new post in a forum, with the one that did not go out still in it
    pub fn start_post(&mut self, forum: String) {
        (self.composer, self.post_tags) = self.kept_posts.remove(&forum).unwrap_or_default();
        self.composer_at = None;
        self.posting = Some(forum);
        self.editing = true;
    }

    pub fn post_accepted(&mut self, nonce: &str) {
        self.sending_post.retain(|(sent, ..)| sent != nonce);
    }

    /// the edit landed, so it is not waiting to be tried again
    pub fn edit_accepted(&mut self, nonce: &str) {
        self.sending_edit.retain(|(sent, ..)| sent != nonce);
    }

    /// the send landed, so its words are not waiting to be tried again
    pub fn text_accepted(&mut self, nonce: &str) {
        self.sending_text.retain(|(sent, ..)| sent != nonce);
        self.sending_replies.remove(nonce);
    }

    /// remember who a name that was put in the box stands for
    pub fn name_means(&mut self, said: &str, code: String) {
        self.named.retain(|(known, _)| known != said);
        self.named.push((said.to_owned(), code));
    }

    /// the command by a name. two apps can have one each, and then it is the one that was picked
    #[must_use]
    pub fn command(&self, name: &str) -> Option<&CommandRow> {
        let same = || self.snapshot.commands.iter().filter(|command| command.name.eq_ignore_ascii_case(name));
        let picked = |command: &&CommandRow| {
            self.named.iter().any(|(said, id)| said.strip_prefix('/') == Some(&command.name) && *id == command.id)
        };
        same().find(picked).or_else(|| same().next())
    }

    /// how long what is in the box is when it goes out, which is what discord counts
    ///
    /// going through every name there is takes a while in a big server, so it is only done
    /// when the names could make a difference
    pub fn sent_length(&self) -> usize {
        // the longest a name can turn into: `<@&`, twenty digits and `>`
        const CODE: usize = 24;
        let plain = self.composer.chars().count();
        let names = self.composer.matches(['@', '#', ':']).count();
        if names == 0 || plain + names * CODE <= self.snapshot.limits.message.saturating_sub(200) {
            return plain;
        }
        self.as_sent(&self.composer).chars().count()
    }

    /// words the way discord wants them: a name in the box is only a name, and nobody is told
    /// about it unless it goes out as who it is
    pub fn as_sent(&self, text: &str) -> String {
        if !text.contains(['@', '#', ':']) {
            return text.to_owned();
        }
        let here = &self.snapshot;
        let any_role = self.holds(janem_discord::permission::MENTION_EVERYONE);
        let people = here.members.iter().chain(&here.party).flat_map(|row| {
            // somebody can be called by the name they sign in with as well
            let own = (!row.username.is_empty() && row.username != row.name).then_some(&row.username);
            std::iter::once(&row.name).chain(own).map(|name| (format!("@{name}"), format!("<@{}>", row.id)))
        });
        let roles = here.roles.iter().filter(|row| row.mentionable || any_role);
        let roles = roles.map(|row| (format!("@{}", row.name), format!("<@&{}>", row.id)));
        let places = here.channels.iter().filter(|row| !row.is_category);
        let places = places.map(|row| (format!("#{}", row.name), format!("<#{}>", row.id)));
        // a thread can be called anything at all, so it is only meant when it was picked
        let threads = here.threads.iter().map(|row| (format!("#{}", row.name), format!("<#{}>", row.id)));
        let threads = threads.filter(|(said, code)| self.named.iter().any(|(name, picked)| name == said && picked == code));
        // these two are words discord knows as they are
        let known = people.chain(roles).chain(places).chain(threads).filter(|(said, _)| said != "@everyone" && said != "@here");
        // a name that more than one has is nobody, unless one of them was picked
        let mut codes: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        for (said, code) in known {
            let codes = codes.entry(said).or_default();
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        let mut names: Vec<(&str, &str)> = Vec::new();
        for (said, codes) in &codes {
            let picked = self.named.iter().find(|(name, code)| name == said && codes.contains(code));
            match (picked, codes.as_slice()) {
                (Some((_, code)), _) => names.push((said, code)),
                (None, [code]) => names.push((said, code)),
                _ => {}
            }
        }
        // the longest first, or somebody called "sam smith" is told as "sam"
        names.sort_by_key(|(said, _)| std::cmp::Reverse(said.len()));

        let mut out = String::with_capacity(text.len() + 32);
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            if first == '`' {
                // what is quoted as code is said letter for letter
                let ticks = rest.len() - rest.trim_start_matches('`').len();
                let end = rest[ticks..].find(&rest[..ticks]).map_or(ticks, |at| ticks + at + ticks);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            let before = out.chars().next_back();
            if first == ':'
                && before.is_none_or(|ch| !ch.is_alphanumeric() && !"<:\\/_=".contains(ch))
                && let Some((name, after)) = rest[1..].split_once(':')
                && let Some(emoji) = self.emoji_called(name)
            {
                out.push_str(&emoji);
                rest = after;
                continue;
            }
            let opens = before.is_none_or(|ch| !ch.is_alphanumeric() && !"</@#&=_".contains(ch));
            let found = names.iter().filter(|_| opens && matches!(first, '@' | '#')).find(|(said, _)| {
                let ends = |ch: char| !ch.is_alphanumeric() && ch != '_' && !(first == '#' && ch == '-');
                rest.strip_prefix(said).is_some_and(|after| after.chars().next().is_none_or(ends))
            });
            match found {
                Some((said, code)) => {
                    out.push_str(code);
                    rest = &rest[said.len()..];
                }
                None => {
                    out.push(first);
                    rest = &rest[first.len_utf8()..];
                }
            }
        }
        out
    }

    /// an emoji by the name somebody typed out, the way it goes in a message
    fn emoji_called(&self, name: &str) -> Option<String> {
        if name.is_empty() || !name.chars().all(|ch| ch.is_alphanumeric() || "_+-".contains(ch)) {
            return None;
        }
        let far = self.emojis_elsewhere().map(|(_, emoji)| emoji);
        let own = self.snapshot.emojis.iter().chain(far).find(|emoji| emoji.name == name);
        own.map(EmojiRow::mention).or_else(|| crate::emoji::glyph(name).map(str::to_owned))
    }

    /// what the message going out now answers, remembered in case it is refused
    pub fn answering(&mut self, nonce: &str) -> Option<janem_discord::MessageId> {
        let reply = self.reply_to.take()?;
        let id = reply.0.parse().ok().map(janem_discord::MessageId);
        self.sending_replies.insert(nonce.to_owned(), reply);
        id
    }

    /// the send landed, so its files are no longer waiting to be tried again
    pub fn files_accepted(&mut self, nonce: &str) {
        if let Some(at) = self.sending_files.iter().position(|(sent, ..)| sent == nonce) {
            for path in self.sending_files.remove(at).2 {
                crate::outside::drop_pasted(&path);
            }
        }
    }

    /// hold a file for the next message, or take it back off when it is already held
    ///
    /// picking is a toggle, because a list of files that only grows has to be emptied
    /// by sending something. discord takes ten on one message, so the eleventh is
    /// refused here, where it can be said, rather than after an upload
    pub fn hold_file(&mut self, path: String) -> bool {
        if let Some(at) = self.pending_files.iter().position(|held| held == &path) {
            self.pending_files.remove(at);
            self.notice = Some(format!("{} is off the message", name_of(&path)));
            return false;
        }
        // a file too heavy to send is refused where it is picked, because the other
        // end of this is a wait and then a refusal, and the file's own size answers
        // that question before either
        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        let most = self.snapshot.limits.file;
        if size > most {
            self.wrong(format!(
                "{} is {} and discord takes at most {}: it is not picked",
                name_of(&path),
                janem_discord::size_words(size),
                janem_discord::size_words(most)
            ));
            return false;
        }
        if self.pending_files.len() >= MAX_ATTACHMENTS {
            self.wrong(format!(
                "a message carries {MAX_ATTACHMENTS} files: send these before picking another"
            ));
            return false;
        }
        self.pending_files.push(path);
        true
    }

    /// take the text out of the composer, cursor and all
    pub fn take_composer(&mut self) -> String {
        self.composer_at = None;
        std::mem::take(&mut self.composer)
    }

    /// keep words that could not be sent and have nowhere to go yet, after any that are kept
    /// for the same channel already
    fn keep_words(&mut self, channel: String, words: String) {
        if words.trim().is_empty() {
            return;
        }
        let kept = self.drafts.entry(channel).or_default();
        if !kept.trim().is_empty() {
            kept.push('\n');
        }
        kept.push_str(&words);
        // written as it is kept, so a draft survives more than a clean quit
        self.keep_drafts();
    }

    /// put the box's text away under the channel it was being written for
    ///
    /// an edit or a forum post is not a draft: those belong to the message or the
    /// post they are about, and are dropped when the channel changes, as they were
    /// before this
    pub fn stash_draft(&mut self) {
        // what was being answered is in the channel that is left, and only there
        self.reply_to = None;
        // files picked for one channel do not follow the cursor to the next one: the
        // notice says they were dropped rather than letting them go somewhere they
        // were never meant for
        if !self.pending_files.is_empty() {
            let many = self.pending_files.len() > 1;
            self.pending_files.clear();
            self.wrong(
                if many {
                    "the files picked for that channel were dropped"
                } else {
                    "the file picked for that channel was dropped"
                }
                .to_owned(),
            );
        }
        let Some(channel) = self.box_for.take().or_else(|| self.loaded_channel.clone()) else {
            return;
        };
        let editing = self.edit_target.take().is_some();
        let posting = self.posting.take().is_some();
        if editing | posting {
            // words typed into an edit or a post go with the thing they were about rather than
            // following the cursor, and they are not kept as a draft - but they do not go
            // quietly either: the files picked for the channel being left are said to be
            // dropped, and a half written correction is worth at least as much
            if !self.composer.trim().is_empty() {
                self.wrong(if editing {
                    "the edit you were writing was dropped: it belonged to that message"
                } else {
                    "the post you were writing was dropped: it belonged to that forum"
                });
            }
            self.composer.clear();
            self.composer_at = None;
            return;
        }
        // opening a channel takes its draft out, so one that is there by now is words that
        // came back while something else was being written, and they stay
        self.keep_words(channel, self.composer.clone());
        self.composer.clear();
        self.composer_at = None;
        self.keep_drafts();
    }

    /// bring back what was being written for the channel being opened
    pub fn restore_draft(&mut self) {
        let Some(channel) = self.loaded_channel.clone() else {
            return;
        };
        self.composer = self.drafts.remove(&channel).unwrap_or_default();
        self.composer_at = None;
    }

    /// the box belongs to the channel somebody is on the way to the moment they set off, not
    /// when its page comes: what is typed next is for there, and what was half written stays
    /// behind. a post being written holds the box where it is
    pub fn box_follows(&mut self) {
        let to = self.pending_channel.clone().or_else(|| self.reading_channel());
        let of = self.box_for.as_ref().or(self.loaded_channel.as_ref());
        if !self.editing || self.posting.is_some() || to.is_none() || of.is_none() || to.as_ref() == of {
            return;
        }
        self.stash_draft();
        self.composer = to.as_ref().and_then(|id| self.drafts.remove(id)).unwrap_or_default();
        self.box_for = to;
    }

    /// switch to the client itself
    pub fn enter_main(&mut self) {
        self.screen = Screen::Main;
        // a channel opens on the newest message, the way every chat client does, and
        // walking up from there is what moves the window
        self.message_index = self.snapshot.messages.len().saturating_sub(1);
        // and the cursor starts on a channel rather than on the heading over it
        self.skip_hidden(1);
    }

    /// the files the viewer walks: what is held under the box, or what came with a message
    pub fn viewer_files(&self) -> Vec<ViewFile> {
        let Some(id) = &self.viewer_message else {
            return self
                .pending_files
                .iter()
                .map(|path| ViewFile { name: name_of(path), path: Some(path.clone()), url: None })
                .collect();
        };
        self.snapshot.messages.iter().find(|row| &row.id == id).map(files_on).unwrap_or_default()
    }

    /// take a message off the list of recent mentions, if that is what is on screen. the cursor
    /// stays on the row it was on, or goes to the next one when that is the row that went
    pub fn forget_mention(&mut self, id: janem_discord::MessageId) {
        let Some(on) = self.overlay.as_ref().filter(|overlay| overlay.kind == OverlayKind::Answers).map(|overlay| overlay.selected) else {
            return;
        };
        let Some(at) = self.answers.iter().position(|row| row.mention && row.message == Some(id)) else {
            return;
        };
        self.answers.remove(at);
        self.open_overlay(OverlayKind::Answers);
        if let Some(overlay) = &mut self.overlay {
            overlay.selected = (on - usize::from(on > at)).min(self.answers.len().saturating_sub(1));
        }
    }

    /// put an emoji at the top of the picker, or take it off again, and write it down
    pub fn toggle_pinned_emoji(&mut self, emoji: &str) -> bool {
        let pinned = match self.pinned_emoji.iter().position(|known| known == emoji) {
            Some(at) => {
                self.pinned_emoji.remove(at);
                false
            }
            None => {
                self.pinned_emoji.push(emoji.to_owned());
                true
            }
        };
        let list: Vec<String> =
            self.pinned_emoji.iter().map(|emoji| toml::Value::from(emoji.as_str()).to_string()).collect();
        // with no config file it still holds for this session
        if self.config_path.is_some() {
            self.save_setting("ui", "pinned_emoji", &format!("[{}]", list.join(", ")));
        }
        pinned
    }

    /// read back the emoji that were pinned, from the config the settings are written to
    pub fn load_pinned_emoji(&mut self) {
        let read = self
            .config_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok());
        let Some(list) = read
            .as_ref()
            .and_then(|table| table.get("ui")?.get("pinned_emoji")?.as_array())
        else {
            return;
        };
        self.pinned_emoji =
            list.iter().filter_map(|emoji| emoji.as_str().map(str::to_owned)).collect();
    }

    /// open one of the overlays with the rows that fit the current state
    pub fn open_overlay(&mut self, kind: OverlayKind) {
        // the search box remembers the channel it was opened on, so a search sent to the whole
        // server knows where it was asked from after the box has closed
        if kind == OverlayKind::Search {
            self.search_channel = self.reading_channel();
            // a search that has not been asked yet has not looked anywhere
            self.answers_scope = None;
        }
        // whatever a box was opened for, it was not a rename: the thread menu sets that
        // again after it builds its prompt, and a prompt closed without an answer leaves
        // nothing behind for the next one to act on
        self.renaming_thread = None;
        // and it was not a prompt from the card either: the card sets that again after it
        // opens one, so a prompt opened from anywhere else gives nothing back to the card
        self.card_return = None;
        self.back_to = None;
        // a list opened from a form leaves the form under it, and escape comes back to the
        // form rather than to nothing: a card or the settings are a place somebody was in,
        // not something to lose because they opened a list from it
        if self.overlay.as_ref().is_some_and(|open| {
            matches!(open.kind, OverlayKind::Settings | OverlayKind::Profile)
                && matches!(
                    kind,
                    OverlayKind::Colours
                        | OverlayKind::Theme
                        | OverlayKind::Choice
                        | OverlayKind::Looks
                )
        }) {
            self.back_to = self.overlay.take();
        }
        self.overlay = Some(match kind {
            OverlayKind::Links => {
                // the rows are the links on the message under the cursor, in the order
                // they appear, because the order is the only clue to which is which
                let items = self
                    .selected_message()
                    .map(|message| {
                        crate::markdown::links(&message.body)
                            .into_iter()
                            .map(|url| OverlayItem { label: url, key: None, description: None })
                            .collect()
                    })
                    .unwrap_or_default();
                Overlay::of(kind, items)
            }
            OverlayKind::Profile => {
                let mut overlay = Overlay::of(kind, profile_items(self));
                // your own card says which half of it is open and that there is another,
                // because a form that quietly hides half its fields reads as missing them
                let mine = self
                    .snapshot
                    .members
                    .get(self.member_index)
                    .is_some_and(|member| member.id == self.snapshot.me_id);
                if mine {
                    overlay.title = Some(if self.card_here {
                        "you, in this server".to_owned()
                    } else {
                        "you, everywhere".to_owned()
                    });
                    overlay.hint = Some(format!(
                        "{}   {} the other half",
                        kind.hint(&self.keymap),
                        self.keymap.first_label(crate::keymap::Binding::OtherHalf)
                    ));
                }
                // the first row is who it is, and the cursor starts on the first thing that
                // can be done
                overlay.selected = usize::from(overlay.items.len() > 1);
                overlay
            }
            OverlayKind::Onboarding => Overlay::of(kind, onboarding_items(self)),
            OverlayKind::Poll => Overlay::of(kind, poll_items(self)),
            OverlayKind::People => Overlay::of(kind, people_items(self)),
            OverlayKind::Actions => Overlay::of(kind, action_items(self)),
            OverlayKind::Answers => {
                // the number is which row this is, and is not drawn
                let item = |(at, row): (usize, &janem_discord::Row)| OverlayItem {
                    label: row.text.clone(),
                    key: None,
                    description: Some(at.to_string()),
                };
                let mut overlay = Overlay::of(kind, self.answers.iter().enumerate().map(item).collect());
                // where it looked, when that was not the channel under the list
                if let Some(scope) = &self.answers_scope {
                    overlay.title = Some(format!("found in {scope}"));
                }
                if self.answers.iter().any(|row| row.mention) {
                    overlay.hint = Some(format!("delete takes one off   {}", kind.hint(&self.keymap)));
                }
                overlay
            }
            OverlayKind::RowActions => {
                // the key that opens this menu fills the list before it opens it, and so does
                // every menu that sets its rows itself (the confirm, the mute lengths, the news
                // levels). a list that is empty is one nobody filled: a dump, which has no key
                // to press, so it is filled here for whatever pane is focused
                if self.chores.is_empty() {
                    let rows = crate::run::menu_rows(self);
                    self.dim_chores = rows
                        .iter()
                        .filter_map(|(words, _, why)| why.clone().map(|why| (words.clone(), why)))
                        .collect();
                    self.chores = rows.into_iter().map(|(words, action, _)| (words, action)).collect();
                }
                let items: Vec<OverlayItem> = self
                    .chores
                    .iter()
                    .enumerate()
                    .map(|(at, (words, action))| OverlayItem {
                        label: words.clone(),
                        // a yes or a no keeps its own letter, and every other row is numbered,
                        // so the row wanted is one key away instead of a walk down the list
                        key: (words == "no")
                            .then(|| "n".to_owned())
                            .or_else(|| words.starts_with("yes").then(|| "y".to_owned()))
                            // 0 is the tenth, the key a poll's last answer already takes, so
                            // the row after the ninth is one key away rather than a walk
                            .or_else(|| (at < 9).then(|| (at + 1).to_string()))
                            .or_else(|| (at == 9).then(|| "0".to_owned())),
                        // and the chord that does the same thing sits in the column beside it,
                        // so the list teaches the key to somebody who opened the list
                        description: crate::run::key_beside(self, action, words),
                    })
                    .collect();
                let mut overlay = Overlay::of(kind, items);
                // the numbers run one to nine and then nought for the tenth, so a longer list
                // says what they are for rather than leaving its last row looking unpickable
                if overlay.items.len() > 9 {
                    overlay.hint = Some(format!("1 to 9 pick, 0 the tenth   {}", kind.hint(&self.keymap)));
                }
                overlay
            }
            OverlayKind::Files => {
                // the box names the folder it is showing, because a list of names with no
                // place attached to it is a list of names
                let mut overlay = Overlay::of(kind, files_items(self));
                // the box says how many files are already on the message, so a list
                // being filled can be seen filling. the count goes first, because the
                // folder path is long and a title is cut off at its end
                overlay.title = Some(match self.pending_files.len() {
                    0 => self.files_at.display().to_string(),
                    1 => format!("1 picked  {}", self.files_at.display()),
                    n => format!("{n} picked  {}", self.files_at.display()),
                });
                overlay
            }
            OverlayKind::MoveToFolder => {
                let mut items = vec![OverlayItem {
                    label: "no folder".to_owned(),
                    key: Some("out".to_owned()),
                    description: Some("take it out of whatever folder holds it".to_owned()),
                }];
                // only a folder somebody made is a place to put a server: a server on its
                // own is not a folder until it is named
                for folder in self.folders.iter().filter(|folder| folder.id.is_some()) {
                    items.push(OverlayItem {
                        label: folder
                            .name
                            .clone()
                            .filter(|name| !name.trim().is_empty())
                            .unwrap_or_else(|| "folder".to_owned()),
                        key: folder.id.clone(),
                        description: Some(match folder.guilds.len() {
                            1 => "1 server".to_owned(),
                            n => format!("{n} servers"),
                        }),
                    });
                }
                Overlay::of(kind, items)
            }
            OverlayKind::Folders => Overlay::of(
                kind,
                self.folders
                    .iter()
                    .enumerate()
                    .map(|(at, folder)| OverlayItem {
                        label: folder
                            .name
                            .clone()
                            .filter(|name| !name.trim().is_empty())
                            .unwrap_or_else(|| {
                                // a server on its own has no name of its own here, so it
                                // is named by the server inside it
                                folder
                                    .guilds
                                    .first()
                                    .and_then(|id| {
                                        self.snapshot
                                            .guilds
                                            .iter()
                                            .find(|guild| &guild.id == id)
                                    })
                                    .map(|guild| guild.name.clone())
                                    .unwrap_or_else(|| "server".to_owned())
                            }),
                        key: Some(at.to_string()),
                        description: Some(match folder.guilds.len() {
                            1 => "1 server".to_owned(),
                            n => format!("{n} servers"),
                        }),
                    })
                    .collect(),
            ),
            OverlayKind::Debug => {
                let mut rows: Vec<OverlayItem> = Vec::new();
                let mut fact = |what: &str, said: String| {
                    rows.push(OverlayItem {
                        label: what.to_owned(),
                        key: None,
                        description: Some(said),
                    });
                };
                fact(
                    "connection",
                    match &self.snapshot.connection {
                        Connection::Connecting => "opening the socket".to_owned(),
                        Connection::Ready => "connected".to_owned(),
                        Connection::Reconnecting { resumable: true } => {
                            "reconnecting, the session resumes".to_owned()
                        }
                        Connection::Reconnecting { resumable: false } => {
                            "reconnecting, the gap is lost".to_owned()
                        }
                        Connection::Offline { reason } => format!("offline: {reason}"),
                        Connection::AuthFailed { reason } => {
                            format!("signed out: discord refused the session ({reason})")
                        }
                    },
                );
                fact("signed in as", self.snapshot.me.clone());
                fact(
                    "latency",
                    match self.snapshot.latency_ms {
                        Some(ms) => format!("{ms} ms"),
                        None => "no answer yet".to_owned(),
                    },
                );
                fact("servers", self.snapshot.guilds.len().to_string());
                fact("channels here", self.snapshot.channels.len().to_string());
                fact("messages here", self.snapshot.messages.len().to_string());
                fact(
                    "members",
                    format!(
                        "{} of {}",
                        self.snapshot.members.len(),
                        self.snapshot.member_count
                    ),
                );
                fact("threads here", self.snapshot.threads.len().to_string());
                fact("direct messages", self.snapshot.dms.len().to_string());
                fact("typing", self.snapshot.typing.len().to_string());
                fact(
                    "voice",
                    self.voice.clone().unwrap_or_else(|| "not in a call".to_owned()),
                );
                fact("downloads this session", self.downloads.len().to_string());
                fact("save folder", Self::save_folder().display().to_string());
                fact(
                    "theme",
                    self.theme_path
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "built in".to_owned()),
                );
                fact("version", env!("CARGO_PKG_VERSION").to_owned());
                drop(fact);
                // the log is a file, and this box is where somebody looks when something went
                // wrong: its last few lines, read once as the box opens rather than per frame
                match std::env::var_os("JANEM_LOG") {
                    Some(path) => {
                        let path = std::path::PathBuf::from(path);
                        let lines = log_lines(&path, 8);
                        if lines.is_empty() {
                            let said = format!("{} is empty or could not be read", path.display());
                            rows.push(OverlayItem { label: "log".to_owned(), key: None, description: Some(said) });
                        } else {
                            for line in lines {
                                rows.push(OverlayItem { label: "log".to_owned(), key: None, description: Some(line) });
                            }
                        }
                    }
                    None => rows.push(OverlayItem {
                        label: "log".to_owned(),
                        key: None,
                        description: Some("nothing is being written: JANEM_LOG names the file".to_owned()),
                    }),
                }
                let mut overlay = Overlay::of(kind, rows);
                // nothing here is picked, so the hint names the one key that does anything
                overlay.hint = Some(format!(
                    "{} closes",
                    self.keymap.keys_label(crate::keymap::Binding::Dismiss)
                ));
                overlay
            }
            OverlayKind::Downloads => {
                let mut overlay = Overlay::of(
                kind,
                self.downloads
                    .iter()
                    .rev()
                    .map(|row| OverlayItem {
                        label: row.name.clone(),
                        key: None,
                        description: Some(match &row.state {
                            DownloadState::Fetching { got, total } => {
                // a count is only worth reading with a size on it, so it is said in the same
                // words a file is said in elsewhere
                let got = crate::adapter::human_size(*got).unwrap_or_else(|| format!("{got} bytes"));
                match total.and_then(|total| crate::adapter::human_size(total)) {
                    Some(total) => format!("fetching  {got} of {total}"),
                    None => format!("fetching  {got}"),
                }
            }
                            DownloadState::Saved(path) => format!("saved  {path}"),
                            DownloadState::Failed(why) => format!("failed  {why}"),
                        }),
                    })
                    .collect(),
                );
                // the list only grows while janem is open, so the key that empties it says so
                overlay.hint = Some("delete clears the ones that are done".to_owned());
                overlay
            }
            OverlayKind::ThreadEdit => Overlay::of(
                kind,
                vec![
                    OverlayItem {
                        label: "rename".to_owned(),
                        key: None,
                        description: Some("give the thread a different name".to_owned()),
                    },
                    OverlayItem {
                        label: "archive".to_owned(),
                        key: None,
                        description: Some("it leaves the active list, nothing is deleted".to_owned()),
                    },
                ],
            ),
            OverlayKind::Inbox => {
                let mut overlay = overlay_for(kind, &self.snapshot, &self.keymap);
                // a narrowed inbox says so in its title, because a list that is missing
                // things without saying why is the worst kind of list
                let name = self
                    .inbox_server
                    .as_ref()
                    .and_then(|id| self.snapshot.guilds.iter().find(|row| &row.id == id))
                    .map(|row| row.name.clone());
                if let Some(id) = self.inbox_server.clone() {
                    // one server means the title says it, so the rows stop repeating it
                    let mut narrowed = Overlay::of(kind, inbox_items(&self.snapshot, false));
                    narrowed
                        .items
                        .retain(|item| item.key.as_deref() == Some(id.as_str()));
                    overlay.items = narrowed.items;
                }
                let narrow = self.keymap.first_label(crate::keymap::Binding::Narrow);
                overlay.title = Some(match name {
                    Some(name) => format!("inbox in {name}, {narrow} for everywhere"),
                    None => format!("inbox everywhere, {narrow} for one server"),
                });
                overlay
            }
            OverlayKind::Threads => {
                // every thread the server calls active, in one list: a thread is worth
                // reaching without first finding the channel it hangs off
                let within = |thread: &&ThreadRow| {
                    self.threads_channel.as_ref().is_none_or(|parent| *parent == thread.parent_id)
                };
                let mut rows: Vec<&ThreadRow> = self.snapshot.threads.iter().filter(within).collect();
                // unread first, then the one that moved last. those are the two reasons
                // to open this list - something is waiting, or something is alive - and
                // the order says which question it is answering
                rows.sort_by(|a, b| {
                    b.unread
                        .cmp(&a.unread)
                        .then_with(|| Self::newest_first(&a.last, &b.last))
                });
                let items = rows
                    .into_iter()
                    .map(|thread| OverlayItem {
                        label: format!("{} {}", self.theme.icons.thread, thread.name),
                        // two threads can have the same name, so the row knows which it is
                        key: Some(format!("thread:{}", thread.id)),
                        description: Some({
                            let mut place = match (thread.unread, thread.parent.is_empty()) {
                                (true, false) => format!("unread in #{}", thread.parent),
                                (false, false) => format!("in #{}", thread.parent),
                                (true, true) => "unread".to_owned(),
                                (false, true) => "thread".to_owned(),
                            };
                            // how much is in it and how many are in it, when the server has
                            // said: a row that says nothing about them was told nothing
                            if let Some(many) = thread.messages {
                                place.push_str(&format!(", {many} message{}", if many == 1 { "" } else { "s" }));
                            }
                            if let Some(many) = thread.people {
                                place.push_str(&format!(", {many} {}", if many == 1 { "person" } else { "people" }));
                            }
                            // the tags the forum put on it, by the names the forum gives them
                            if !thread.tags.is_empty() {
                                place.push_str(&format!(", tagged [{}]", thread.tags.join(", ")));
                            }
                            // what people made of the newest message, when they made anything
                            if thread.reactions > 0 {
                                place.push_str(&format!(
                                    ", {} reaction{}",
                                    thread.reactions,
                                    if thread.reactions == 1 { "" } else { "s" }
                                ));
                            }
                            // what was last said in it: a thread list is read to find the
                            // conversation that moved, and a name is not a conversation
                            // a full stop between the facts and what was said, because two
                            // spaces disappear when the row wraps and "1 reaction a card from a
                            // bot" then reads as one sentence
                            if thread.last_words.is_empty() {
                                place
                            } else {
                                format!("{place}. {}", thread.last_words)
                            }
                        }),
                    })
                    .collect();
                let mut overlay = Overlay::of(kind, items);
                // a narrowed list asks the channel's question rather than the server's:
                // a channel's threads are a thing to want to see on their own, and the
                // server list is one key away again
                let narrowed = self.threads_channel.clone().and_then(|id| {
                    self.snapshot
                        .channels
                        .iter()
                        .find(|channel| channel.id == id)
                        .map(|channel| channel.name.clone())
                });
                let narrow = self.keymap.first_label(crate::keymap::Binding::Narrow);
                overlay.title = Some(match (narrowed, self.snapshot.guilds.get(self.guild_index)) {
                    (Some(name), _) => format!("threads in #{name}, {narrow} for the server"),
                    (None, Some(guild)) if guild.id != "dm" => {
                        format!("threads in {}, unread first", guild.name)
                    }
                    _ => "threads, unread first".to_owned(),
                });
                overlay
            }
            OverlayKind::Switcher => self.switcher(),
            OverlayKind::Search => {
                let mut overlay = overlay_for(kind, &self.snapshot, &self.keymap);
                // search runs over one channel's messages, so the box says which one: a
                // list of hits with no channel attached reads as the whole server. once the
                // box has been turned to the whole server it says that, because a box opened
                // again still asks the server and must not read as the channel
                overlay.title = Some(match self.search_scope {
                    SearchScope::Server => "search everywhere".to_owned(),
                    SearchScope::People => "search the people".to_owned(),
                    SearchScope::Channel if self.snapshot.channel_name.is_empty() => "search".to_owned(),
                    SearchScope::Channel => format!("search in #{}", self.snapshot.channel_name),
                });
                if self.search_scope != SearchScope::Channel {
                    let narrow = self.keymap.first_label(crate::keymap::Binding::Narrow);
                    overlay.hint = Some(match self.search_scope {
                        SearchScope::Server => {
                            format!("enter asks the whole server   {narrow} the people")
                        }
                        _ => format!("the list narrows to the people here   {narrow} this channel"),
                    });
                }
                // the people are already here, so the list is them and discord is not asked
                if self.search_scope == SearchScope::People {
                    overlay.items = self
                        .snapshot
                        .members
                        .iter()
                        .map(|member| OverlayItem {
                            label: member.name.clone(),
                            key: None,
                            description: Some(member.id.clone()),
                        })
                        .collect();
                }
                overlay
            }
            OverlayKind::Pins => {
                let mut overlay = overlay_for(kind, &self.snapshot, &self.keymap);
                // pins belong to one channel, and the list can still be open after the
                // cursor has moved, so the title says which channel it is about
                overlay.title = Some(if self.snapshot.channel_name.is_empty() {
                    "pinned".to_owned()
                } else {
                    format!("pinned in #{}", self.snapshot.channel_name)
                });
                overlay
            }
            OverlayKind::Reactions => {
                let mut overlay = overlay_for(kind, &self.snapshot, &self.keymap);
                let row = |label: String, sent: String| OverlayItem { label, key: None, description: Some(sent) };
                overlay.items.extend(self.emojis_elsewhere().map(|(server, emoji)| row(format!(":{}:  {server}", emoji.name), emoji.reaction())));
                // one that is on the message already can be joined by anybody, wherever it is from
                let there = self.selected_message().map(|message| message.reacted.as_slice()).unwrap_or_default();
                overlay.items.retain(|item| {
                    let sent = item.description.as_deref();
                    self.may(janem_discord::permission::REACT) && !there.iter().any(|(_, code)| Some(code.as_str()) == sent)
                });
                overlay.items.splice(
                    0..0,
                    there.iter().enumerate().map(|(at, (shown, code))| {
                        // one you made says so, because picking it takes it off rather than
                        // putting it on a second time
                        let mine = self.selected_message().is_some_and(|message| {
                            message.reactions_mine.get(at).copied().unwrap_or(false)
                        });
                        let said = if mine {
                            format!("{shown}  yours, on this message")
                        } else {
                            format!("{shown}  on this message")
                        };
                        row(said, code.clone())
                    }),
                );
                // the pinned ones come first, in the order they were pinned
                let place = |item: &OverlayItem| {
                    let sent = item.description.as_deref();
                    self.pinned_emoji
                        .iter()
                        .position(|emoji| Some(emoji.as_str()) == sent)
                        .unwrap_or(usize::MAX)
                };
                overlay.items.sort_by_key(place);
                for item in &mut overlay.items {
                    if place(item) != usize::MAX {
                        item.key = Some("pinned".to_owned());
                    }
                }
                overlay
            }
            OverlayKind::Settings => {
                // the rows are already sorted into groups; this says where each group starts
                // so the box can put its name over it. nothing is added to the list itself, so
                // the keys never land on a heading
                let items = settings_items(self);
                let mut groups: Vec<(usize, &'static str)> = Vec::new();
                for (at, item) in items.iter().enumerate() {
                    let (_, name) = settings_group(&item.label);
                    if groups.last().map(|(_, last)| *last) != Some(name) {
                        groups.push((at, name));
                    }
                }
                let mut overlay = Overlay::of(kind, items);
                overlay.groups = groups;
                overlay
            }
            OverlayKind::Accounts => Overlay::of(kind, account_items(self)),
            OverlayKind::Leader => {
                let mut overlay = Overlay::of(kind, leader_items(self));
                overlay.groups = leader_groups(self);
                overlay
            }
            OverlayKind::Streams => Overlay::of(kind, stream_items(self)),
            OverlayKind::CallAudio => Overlay::of(kind, call_items(self)),
            OverlayKind::Looks => {
                // what was on is remembered once, so leaving puts exactly that back
                let on = *self.look_before.get_or_insert(self.theme.look());
                let mut overlay = Overlay::of(kind, look_items(on));
                overlay.selected =
                    crate::looks::Look::ALL.iter().position(|look| *look == on).unwrap_or(0);
                overlay
            }
            OverlayKind::Theme => Overlay::of(kind, theme_items(self)),
            OverlayKind::Colours => Overlay::of(kind, colour_items(self)),
            OverlayKind::Choice => {
                Overlay::of(kind, choice_items(self.choosing.unwrap_or(Choice::Status)))
            }
            _ => overlay_for(kind, &self.snapshot, &self.keymap),
        });
    }

    /// ask the inbox about everywhere, or about the server the rail is on
    ///
    /// the typed filter is kept, since narrowing the list is not a reason to lose what
    /// was being looked for in it
    pub fn toggle_inbox_scope(&mut self) {
        let here = self
            .selected_guild()
            .filter(|row| row.id != "dm")
            .map(|row| row.id.clone());
        match (&self.inbox_server, here) {
            (None, Some(id)) => self.inbox_server = Some(id),
            (Some(_), _) => self.inbox_server = None,
            (None, None) => {
                self.wrong("the inbox has no server to narrow to: pick one on the rail");
                return;
            }
        }
        let query = self
            .overlay
            .as_ref()
            .map(|overlay| overlay.query.clone())
            .unwrap_or_default();
        self.open_overlay(OverlayKind::Inbox);
        if let Some(overlay) = &mut self.overlay {
            overlay.query = query;
        }
    }

    /// ask the thread browser about the server, or about the channel the rail is on
    ///
    /// the typed filter is kept, since narrowing the list is not a reason to lose what
    /// was being looked for in it
    pub fn toggle_threads_scope(&mut self) {
        let here = self.selected_channel().map(|row| row.id.clone());
        match (&self.threads_channel, here) {
            (None, Some(id)) => self.threads_channel = Some(id),
            (Some(_), _) => self.threads_channel = None,
            (None, None) => {
                self.notice =
                    Some("there is no channel to narrow to: pick one on the rail".to_owned());
                return;
            }
        }
        let query = self
            .overlay
            .as_ref()
            .map(|overlay| overlay.query.clone())
            .unwrap_or_default();
        self.open_overlay(OverlayKind::Threads);
        if let Some(overlay) = &mut self.overlay {
            overlay.query = query;
        }
    }

    /// the posts of the open forum that carry the tag it is narrowed to, or all of them
    pub fn sift_posts(&mut self) {
        let wanted = self.post_filter.as_ref();
        let name = wanted.and_then(|id| self.forum_tag_list.iter().find(|(tag, _)| tag == id)).map(|(_, name)| name);
        let fits = |post: &&PostRow| name.is_none_or(|name| post.tags.contains(name));
        self.snapshot.posts = self.all_posts.iter().filter(fits).cloned().collect();
    }

    /// back from a forum's posts to the channels
    pub fn leave_forum(&mut self) {
        if self.forum.take().is_some() {
            self.snapshot.posts.clear();
            self.all_posts.clear();
            self.older_posts = None;
            self.post_index = 0;
        }
    }

    /// the channel the composer is talking to
    ///
    /// a thread is what is on screen when one is open, so a message typed there answers
    /// in the thread rather than in the channel underneath it, and the same goes for a
    /// file, a poll vote and a slash command. everything else goes to the channel the
    /// cursor is on
    pub fn composer_channel(&self) -> Option<String> {
        if let Some((id, _)) = &self.thread_open {
            return Some(id.clone());
        }
        // what is said in a forum is said in the post that is open
        if self.forum.is_some() {
            return self.reading_channel();
        }
        match self.selected_channel() {
            // nothing can be said to a category
            Some(row) if row.is_category => self.reading_channel(),
            row => row.map(|row| row.id.clone()),
        }
    }

    /// open a thread that only its id is known of, with the cursor on the channel it is in
    pub fn open_thread_by_id(&mut self, id: &str) {
        let known = self.snapshot.threads.iter().find(|row| row.id == id);
        let name = known.map_or_else(|| "a thread".to_owned(), |row| row.name.clone());
        let parent = known.map(|row| row.parent_id.clone());
        if let Some(at) = self.snapshot.channels.iter().position(|row| Some(&row.id) == parent.as_ref()) {
            self.channel_index = at;
        }
        self.thread_open = Some((id.to_owned(), name));
    }

    /// land on the message an inbox row pointed at, once the channel it is in is open
    ///
    /// the page for a channel arrives after the switch, so a jump is kept until then
    /// instead of being dropped because the message was not on screen yet. an empty list
    /// is a page still on its way; a list with messages in it that does not hold this one
    /// means it is older than what was loaded, and saying so is better than landing at
    /// the bottom with no explanation
    pub fn settle_jump(&mut self) {
        // a jump from another server names a channel the snapshot does not hold yet, so
        // the channel is taken up here, once its server's list has arrived
        if let Some(channel) = self.pending_channel.clone()
            && let Some(at) = self.snapshot.channels.iter().position(|row| row.id == channel)
        {
            self.channel_index = at;
            self.pending_channel = None;
        } else if let Some((channel, _)) = self.jump_to.clone()
            && self.pending_channel.as_ref() == Some(&channel)
            && !self.snapshot.channels.is_empty()
        {
            // the server is here and has no such channel in its list, so it is a thread
            self.pending_channel = None;
            self.open_thread_by_id(&channel);
        }
        let Some((channel, message)) = self.jump_to.clone() else {
            return;
        };
        if self.reading_channel().as_deref() != Some(channel.as_str()) {
            return;
        }
        if let Some(position) = self
            .snapshot
            .messages
            .iter()
            .position(|row| row.id == message)
        {
            // the cursor goes to the conversation as well as to the message: a jump
            // that moves a cursor in a pane nobody is looking at is a jump nobody sees
            self.focus = Pane::Messages;
            self.message_index = position;
            self.jump_to = None;
        }
    }

    /// the page a jump was waiting for has been read, or could not be
    pub fn jumped(&mut self, message: &str, read: bool) {
        self.settle_jump();
        self.jump_asked.take_if(|asked| asked == message);
        if self.jump_to.take_if(|(_, wanted)| wanted == message).is_some() && read {
            self.wrong("that message is not there any more");
        }
    }

    /// take the fetches that are done off the list, and say how many went
    ///
    /// the list only grows while janem is open, and a row that is finished has said all it
    /// is going to say. one still being fetched stays, because it is still news
    pub fn forget_finished_downloads(&mut self) -> usize {
        let before = self.downloads.len();
        self.downloads.retain(|row| matches!(row.state, DownloadState::Fetching { .. }));
        before - self.downloads.len()
    }

    /// close whatever is on top
    pub fn close_overlay(&mut self) {
        // a list that somebody was picked out of comes back when what was opened about them is
        // put away, and it comes back where it was: the row the keys were on is still the row
        // they are on
        let back = self.back_to.take().filter(|_| {
            self.overlay.as_ref().is_some_and(|overlay| {
                matches!(
                    overlay.kind,
                    OverlayKind::RowActions
                        | OverlayKind::Colours
                        | OverlayKind::Theme
                        | OverlayKind::Choice
                        | OverlayKind::Looks
                )
            })
        });
        // a list of rows that was put back needs its own rows back, or picking from it looks
        // them up in the list that was opened from it
        if back.as_ref().is_some_and(|overlay| overlay.kind == OverlayKind::RowActions) {
            self.chores = std::mem::take(&mut self.back_chores);
        }
        self.overlay = back;
        // a look that was only being tried on comes off with the list
        if let Some(look) = self.look_before.take() {
            self.theme.wear(look);
        }
    }

    /// forget the box that was open, so one put away without an answer leaves nothing behind
    /// for the next one to act on
    ///
    /// this is not in `close_overlay` because `pick_overlay` closes the overlay before it calls
    /// `pick_prompt`: a box that was answered still has to know what it was for
    pub fn forget_pending(&mut self) {
        self.filtering_channels = false;
        self.naming_folder = None;
        self.editing_bio = false;
        self.editing_avatar = false;
        self.editing_guild_pronouns = false;
        self.editing_nickname = false;
        self.editing_pronouns = false;
        self.renaming_self = false;
        self.renaming_thread = None;
        self.prompt_guild = None;
        // the sign-out row is armed by its first press, and a list that goes away puts its
        // question away with it
        self.confirm_signout = false;
    }

    /// the selected guild row
    pub fn selected_guild(&self) -> Option<&GuildRow> {
        self.snapshot.guilds.get(self.guild_index)
    }

    /// the selected channel row
    pub fn selected_channel(&self) -> Option<&ChannelRow> {
        self.snapshot.channels.get(self.channel_index)
    }

    /// the channel whose messages should be on screen
    ///
    /// a thread comes first because it is what is open, then a post inside a forum,
    /// then the channel the cursor is on. one answer, so the history fetch, the ack
    /// and the composer never disagree about where a message would go.
    pub fn reading_channel(&self) -> Option<String> {
        if let Some((id, _)) = &self.thread_open {
            return Some(id.clone());
        }
        if self.forum.is_some() {
            return self.snapshot.posts.get(self.post_index).map(|post| post.id.clone());
        }
        match self.selected_channel() {
            Some(row) if !row.is_category => Some(row.id.clone()),
            // the cursor on a folded category is about the list. the channel that was
            // open under it is still the one being read
            _ => self.loaded_channel.clone().filter(|id| {
                self.snapshot.channels.iter().any(|row| &row.id == id && !row.is_category)
            }),
        }
    }

    /// show what the message under the cursor hides, when it still hides something
    pub fn uncover(&mut self) -> bool {
        let Some(id) = self.selected_message().filter(|row| self.covers(row)).map(|row| row.id.clone()) else { return false };
        self.uncovered.insert(id)
    }

    /// does a message hide something that nobody asked for yet
    pub fn covers(&self, row: &MessageRow) -> bool {
        row.hides() && !self.uncovered.contains(&row.id)
    }

    /// the message under the cursor, if the channel has any
    pub fn selected_message(&self) -> Option<&MessageRow> {
        self.snapshot.messages.get(self.message_index)
    }

    /// start changing a message: its body goes in the composer, and enter saves it
    /// instead of sending a new one
    pub fn start_edit(&mut self, message_id: String, body: String) {
        // what was half written waits until the edit is over
        if self.edit_target.is_none()
            && let Some(channel) = self.composer_channel()
        {
            let words = std::mem::take(&mut self.composer);
            self.keep_words(channel, words);
        }
        self.edit_target = Some(message_id);
        self.composer = body;
        self.composer_at = None;
        self.editing = true;
        self.overlay = None;
    }

    /// the box is for an answer to a message, given as its id and whose it is. a message that
    /// was being changed is let go of, since enter does one thing or the other
    pub fn start_reply(&mut self, to: (String, String)) {
        self.cancel_edit();
        self.reply_to = Some(to);
        self.editing = true;
    }

    /// stop changing a message and put the composer back to empty
    pub fn cancel_edit(&mut self) {
        if self.edit_target.take().is_some() {
            self.composer.clear();
            self.editing = false;
            self.after_edit();
        }
    }

    /// put what was being written before an edit back in the box
    pub fn after_edit(&mut self) {
        let draft = self.composer_channel().and_then(|channel| self.drafts.remove(&channel));
        self.composer = draft.unwrap_or_default();
        self.composer_at = None;
    }

    /// whether one discord id is newer than another
///
/// the ids are snowflakes, so they sort by value; a pair that does not parse as numbers
/// is compared as the strings it is, longer first, which is what a snowflake of the same
/// age looks like
fn id_after(a: &str, b: &str) -> bool {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a > b,
        _ => a.len().cmp(&b.len()).then_with(|| a.cmp(b)).is_gt(),
    }
}

/// the same comparison as an order a list can be sorted by: the newer id first
fn newest_first(a: &str, b: &str) -> std::cmp::Ordering {
    match (Self::id_after(a, b), Self::id_after(b, a)) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    }
}

/// where the messages that arrived since the last visit start
    ///
    /// the line above the first of them is drawn from this, and the key that goes there
    /// reads the same answer, so the line and the jump can never disagree
    pub fn first_unread(&self) -> Option<usize> {
        let channel = self.reading_channel()?;
        let mark = self.read_marks.get(&channel)?;
        match self.snapshot.messages.iter().position(|row| &row.id == mark) {
            // the mark is on the page: the line goes above the message after it
            Some(at) => (at + 1 < self.snapshot.messages.len()).then_some(at + 1),
            // the mark is not on the page. a page that jumped back past it is all read,
            // and a page that jumped forward past it is all new: the line belongs at the
            // top of that one rather than nowhere, so the count agrees with the dot on
            // the channel row instead of quietly disappearing
            None => {
                let first = self.snapshot.messages.first()?;
                Self::id_after(&first.id, mark).then_some(0)
            }
        }
    }

    /// hold the dot off a channel whose newest loaded message has already been acked
    ///
    /// the badge is drawn from what the server last said, and an ack takes a round trip,
    /// so between the two the row puts the dot back and the ack is never sent again,
    /// because it is only sent once per message. a channel acked at this message is read
    /// until something newer arrives
    pub fn keep_acked(&mut self) {
        let Some(channel) = self.reading_channel() else {
            return;
        };
        let Some(newest) = self.snapshot.messages.last().map(|row| row.id.clone()) else {
            return;
        };
        if !self.acked.contains(&format!("{channel}:{newest}")) {
            return;
        }
        if let Some(index) = self
            .snapshot
            .channels
            .iter()
            .position(|row| row.id == channel)
        {
            self.snapshot.channels[index].unread = false;
            self.snapshot.channels[index].mentions = 0;
        }
        // a thread read here stops marking the channel it hangs off, for the same reason
        // and by the same local rule as the dots
        if let Some(thread) = self
            .snapshot
            .threads
            .iter_mut()
            .find(|row| row.id == channel)
        {
            thread.unread = false;
        }
        // a dm is also in the list the switcher offers, and one read here should not
        // still say unread there until the server gets round to agreeing
        if let Some(dm) = self.snapshot.dms.iter_mut().find(|row| row.id == channel) {
            dm.unread = false;
            dm.mentions = 0;
        }
        self.refresh_guild_badges();
    }

    /// whether the mark is older than everything loaded, so what is new is more than
    /// this page holds and any number the line said would be a guess
    pub fn unread_beyond_page(&self) -> bool {
        self.first_unread() == Some(0)
    }

    /// how many messages of this channel sit below the cursor
    ///
    /// the window follows the cursor, so these are the ones off the bottom of the list,
    /// and the line under the list counts them rather than leaving a grown channel
    /// looking like a quiet one
    pub fn below(&self) -> usize {
        self.snapshot
            .messages
            .len()
            .saturating_sub(self.message_index.saturating_add(1))
    }

    /// the category a channel row belongs to: the nearest one above it, or the row
    /// itself when it is a category
    pub fn section_of(&self, index: usize) -> Option<&ChannelRow> {
        let rows = &self.snapshot.channels;
        let mut at = index.min(rows.len().checked_sub(1)?);
        loop {
            if rows[at].is_category {
                return Some(&rows[at]);
            }
            if at == 0 {
                return None;
            }
            at -= 1;
        }
    }

    /// is this category folded shut
    pub fn folded(&self, category: &str) -> bool {
        self.settings.folded.iter().any(|known| known == category)
    }

    /// is this row hidden because the category over it is folded
    pub fn hidden_by_fold(&self, index: usize) -> bool {
        let Some(row) = self.snapshot.channels.get(index) else {
            return false;
        };
        if row.is_category {
            return false;
        }
        match self.section_of(index) {
            Some(section) => self.folded(&section.id),
            None => false,
        }
    }

    /// how much is waiting inside a category: the mentions and the unreads of the rows
    /// under it, so a folded category carries them on the one line it has left
    pub fn section_counts(&self, index: usize) -> (u32, bool) {
        let mut mentions = 0;
        let mut unread = false;
        for row in self.snapshot.channels.iter().skip(index + 1) {
            if row.is_category {
                break;
            }
            mentions += row.mentions;
            unread = unread || row.unread;
        }
        (mentions, unread)
    }

    /// how many threads under this channel are unread
    ///
    /// the row says the number rather than only that something is waiting: one thread and
    /// four threads are different reasons to open a channel
    pub fn channel_unread_threads(&self, channel: &str) -> u32 {
        self.snapshot
            .threads
            .iter()
            .filter(|thread| thread.unread && thread.parent_id == channel)
            .count() as u32
    }

    /// how many threads under any channel in this category are unread
    ///
    /// a folded category stands in for the rows under it, so the thread marker has to
    /// ride on the category too: a fold must never hide a thread that has gone on
    /// without you, the same way it must not hide a mention
    pub fn section_unread_threads(&self, index: usize) -> u32 {
        let under: Vec<&str> = self
            .snapshot
            .channels
            .iter()
            .skip(index + 1)
            .take_while(|row| !row.is_category)
            .map(|row| row.id.as_str())
            .collect();
        self.snapshot
            .threads
            .iter()
            .filter(|thread| thread.unread && under.contains(&thread.parent_id.as_str()))
            .count() as u32
    }

    /// fold or unfold the category the cursor is in, and write the answer down
    ///
    /// folding puts the cursor on the category, because the row it was on is no longer
    /// drawn. the list of folds is written to the config, so the channel list comes back
    /// the way it was left
    pub fn toggle_fold(&mut self) -> Option<String> {
        self.toggle_fold_at(self.channel_index)
    }

    /// the same for the category over any row, which is what a click on one is
    pub fn toggle_fold_at(&mut self, index: usize) -> Option<String> {
        let (id, name) = {
            let section = self.section_of(index)?;
            (section.id.clone(), section.name.clone())
        };
        let closed = match self.settings.folded.iter().position(|known| known == &id) {
            Some(at) => {
                self.settings.folded.remove(at);
                false
            }
            None => {
                self.settings.folded.push(id.clone());
                self.settings.folded.sort();
                true
            }
        };
        if closed && self.hidden_by_fold(self.channel_index) {
            if let Some(at) = self.snapshot.channels.iter().position(|row| row.id == id) {
                self.channel_index = at;
            }
        } else if !closed && self.selected_channel().is_some_and(|row| row.id == id) {
            // an open category is a heading, so the cursor goes back to the channel that
            // was being read, or to the first one under it
            let reading = self.reading_channel();
            let back = self
                .snapshot
                .channels
                .iter()
                .position(|row| Some(&row.id) == reading.as_ref())
                .filter(|at| !self.hidden_by_fold(*at));
            match back {
                Some(at) => self.channel_index = at,
                None => self.skip_hidden(1),
            }
        }
        self.save_folds();
        // a category is stored in capitals because the list draws it as a label, and a card
        // is a sentence: a name in one case comes down whole, and a name with capitals of
        // its own only loses its first letter
        let said = if name.chars().any(char::is_lowercase) {
            match name.chars().next() {
                Some(first) => first.to_lowercase().collect::<String>() + &name[first.len_utf8()..],
                None => name,
            }
        } else {
            name.to_lowercase()
        };
        self.say(if closed {
            format!("{said} is folded")
        } else {
            format!("{said} is open")
        });
        Some(id)
    }

    /// open the category a row is in, when a fold is hiding it
    pub fn unfold_row(&mut self, index: usize) {
        let Some(section) = self.section_of(index).map(|row| row.id.clone()) else {
            return;
        };
        if let Some(at) = self.settings.folded.iter().position(|known| known == &section) {
            self.settings.folded.remove(at);
            self.save_folds();
        }
    }

    /// write which categories are folded into the config
    fn save_folds(&mut self) {
        let list: Vec<String> = self
            .settings
            .folded
            .iter()
            .map(|id| format!("\"{id}\""))
            .collect();
        let value = format!("[{}]", list.join(", "));
        self.save_setting("ui", "folded", &value);
    }

    /// write which of the rail's folders are open into the config, so the rail is how it was
    /// left rather than every folder shut again
    pub fn save_open_folders(&mut self) {
        let list: Vec<String> = self
            .folders
            .iter()
            .filter_map(|folder| folder.id.clone())
            .filter(|id| !self.closed_folders.contains(id))
            .map(|id| format!("\"{id}\""))
            .collect();
        let value = format!("[{}]", list.join(", "));
        self.save_setting("ui", "open-folders", &value);
    }

    /// whether the cursor has no business on a row: a fold hides it, or it is the heading
    /// of an open category. a folded category is the one heading the cursor lands on,
    /// because it stands in for the channels inside it and is how they are got back
    fn passed_over(&self, index: usize) -> bool {
        self.hidden_by_fold(index)
            || self
                .snapshot
                .channels
                .get(index)
                .is_some_and(|row| row.closed || (row.is_category && !self.folded(&row.id)))
    }

    /// step over the rows that are hidden and the ones that are headings, so a key press
    /// lands on something that can be opened
    pub fn skip_hidden(&mut self, delta: isize) {
        let len = self.snapshot.channels.len();
        if len == 0 {
            return;
        }
        let step = if delta >= 0 { 1 } else { -1 };
        let mut at = self.channel_index as isize;
        while at >= 0 && (at as usize) < len && self.passed_over(at as usize) {
            at += step;
        }
        if at < 0 || at as usize >= len {
            // nothing shown that way, so the cursor stays on the last row that is
            at = self.channel_index as isize - step;
            while at >= 0 && (at as usize) < len && self.passed_over(at as usize) {
                at -= step;
            }
        }
        if at >= 0 && (at as usize) < len {
            self.channel_index = at as usize;
        }
    }

    /// whether the cursor is on the newest message of the channel being read
    pub fn at_bottom(&self) -> bool {
        !self.snapshot.messages.is_empty()
            && self.message_index + 1 >= self.snapshot.messages.len()
    }

    /// keep the cursor on the newest message while it was already there
    ///
    /// a conversation that arrives while it is being read should not slide out from
    /// under the cursor: when the message under it before the snapshot was rebuilt is
    /// still in the list, the cursor moves to the new last one. anyone who had scrolled
    /// up keeps their place, which is the whole reason this is conditional on
    /// [`at_bottom`](Self::at_bottom) being true before the rebuild
    pub fn follow_newest(&mut self, was_last: Option<&str>) {
        let Some(was_last) = was_last else {
            return;
        };
        if !self.snapshot.messages.iter().any(|row| row.id == was_last) {
            return;
        }
        if let Some(last) = self.snapshot.messages.len().checked_sub(1) {
            self.message_index = last;
        }
    }

    /// move the selection in the focused pane, clamped to the list
    pub fn move_selection(&mut self, delta: isize) {
        // a forum's channel list is its posts, so the cursor walks those
        if self.focus == Pane::Channels && self.forum.is_some() {
            let len = self.snapshot.posts.len();
            if len > 0 {
                self.post_index =
                    (self.post_index as isize + delta).clamp(0, len as isize - 1) as usize;
            }
            return;
        }
        // moving onto another server puts the cursor back where it was left there
        if self.focus == Pane::Guilds {
            if let Some(next) = crate::ui::side::walk(self, delta) {
                self.guild_index = next;
                self.restore_remembered_channel();
            }
            return;
        }
        let (index, len) = match self.focus {
            Pane::Guilds => return,
            Pane::Channels => (&mut self.channel_index, self.snapshot.channels.len()),
            Pane::Messages => {
                self.reading_into = None;
                (&mut self.message_index, self.snapshot.messages.len())
            }
            Pane::Members => (&mut self.member_index, self.snapshot.members.len()),
        };
        if len == 0 {
            return;
        }
        let next = (*index as isize + delta).clamp(0, len as isize - 1);
        *index = next as usize;
        // a folded category hides the rows inside it, so the keys step over them rather
        // than landing on a row that is not drawn
        if self.focus == Pane::Channels {
            self.skip_hidden(delta);
        }
    }

    /// open on the server that was open last time, once the list of them has arrived
    ///
    /// asked once and only once: a server that is not in the list any more leaves the cursor
    /// where it was rather than keeping the question open for the rest of the run
    pub fn restore_remembered_guild(&mut self) {
        if self.guild_restored || self.snapshot.guilds.is_empty() {
            return;
        }
        self.guild_restored = true;
        let Some(wanted) = self.settings.last_guild.as_deref() else {
            return;
        };
        if let Some(at) = self.snapshot.guilds.iter().position(|row| row.id == wanted) {
            self.guild_index = at;
        }
    }

    /// keep which server is open, so the next run opens on it
    pub fn remember_guild(&mut self) {
        let Some(guild) = self.selected_guild().map(|row| row.id.clone()) else {
            return;
        };
        if self.settings.last_guild.as_deref() == Some(guild.as_str()) {
            return;
        }
        self.settings.last_guild = Some(guild.clone());
        self.save_setting("ui", "last_guild", &format!("\"{guild}\""));
    }

    /// remember the channel being read in this server, and write it to the config
    pub fn remember_channel(&mut self, channel: &str) {
        let Some(guild) = self.selected_guild().map(|row| row.id.clone()) else {
            return;
        };
        if guild == "dm" || channel.is_empty() {
            return;
        }
        if self.settings.last_channels.get(&guild).map(String::as_str) == Some(channel) {
            return;
        }
        self.settings
            .last_channels
            .insert(guild, channel.to_owned());
        // one line in the ui table, an inline table of guild to channel
        let pairs: Vec<String> = self
            .settings
            .last_channels
            .iter()
            .map(|(guild, channel)| format!("\"{guild}\" = \"{channel}\""))
            .collect();
        let value = format!("{{ {} }}", pairs.join(", "));
        self.save_setting("ui", "last_channels", &value);
    }

    /// put the cursor where somebody arriving in this server wants it: the channel they are on
    /// their way to, the one they read last, or the first one there is to read
    pub fn land(&mut self) {
        // a server whose channels are not here yet has no row to be on, so the cursor is left
        // where it is rather than set to nought. unfold_row would return early anyway, and
        // safety that depends on a distant early return is safety a refactor removes silently
        if self.snapshot.channels.is_empty() {
            return;
        }
        let rows = &self.snapshot.channels;
        let at = |id: &String| rows.iter().position(|row| row.id == *id && !row.is_category);
        let last = self.selected_guild().and_then(|guild| self.settings.last_channels.get(&guild.id));
        let index = (self.pending_channel.as_ref().and_then(at))
            .or_else(|| last.and_then(at))
            .or_else(|| rows.iter().position(|row| !row.is_category && !row.is_voice && !row.is_forum))
            .or_else(|| rows.iter().position(|row| !row.is_category))
            .unwrap_or(0);
        self.channel_index = index;
        self.unfold_row(index);
    }

    /// put the cursor on the channel last read in this server, when there is one
    pub fn restore_remembered_channel(&mut self) {
        let Some(guild) = self.selected_guild().map(|row| row.id.clone()) else {
            return;
        };
        let Some(channel) = self.settings.last_channels.get(&guild).cloned() else {
            return;
        };
        if let Some(index) = self
            .snapshot
            .channels
            .iter()
            .position(|row| row.id == channel && !row.is_category)
        {
            self.channel_index = index;
            // the channel read last is the one to see, so a fold over it opens rather
            // than hiding the channel the cursor is being put on
            self.unfold_row(index);
        }
    }

    /// move focus one pane left or right
    pub fn focus_next(&mut self, forward: bool) {
        let order = [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members];
        let current = order.iter().position(|p| *p == self.focus).unwrap_or(0);
        let next = if forward {
            (current + 1) % order.len()
        } else {
            (current + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }
}

/// a mock snapshot with enough shape to draw every region, so the interface can be
/// built and checked without a token and without touching an account.
pub fn mock_snapshot() -> Snapshot {
    // the sample conversation is read across midnight, so the harness draws the day
    // divider the way a real conversation would
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    let guilds = vec![
        GuildRow { id: "dm".into(), name: "dms".into(), unread: 2, mentions: 0 },
        GuildRow { id: "1".into(), name: "hack club".into(), unread: 3, mentions: 2 },
        GuildRow { id: "2".into(), name: "loadout".into(), unread: 0, mentions: 0 },
        GuildRow { id: "3".into(), name: "idk".into(), unread: 1, mentions: 0 },
        GuildRow { id: "4".into(), name: "shipyard".into(), unread: 0, mentions: 0 },
    ];

    let channels = vec![
        ChannelRow { closed: false, id: "c0".into(), name: "TEXT CHANNELS".into(), is_category: true, is_voice: false, is_forum: false, is_news: false, is_stage: false, is_group: false, unread: false, mentions: 0, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "900000000000000001".into(), name: "general".into(), is_category: false, is_voice: false, is_forum: false, is_news: false, is_stage: false, is_group: false, unread: true, mentions: 0, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "c2".into(), name: "help".into(), is_category: false, is_voice: false, is_forum: false, is_news: false, is_stage: false, is_group: false, unread: true, mentions: 2, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "c3".into(), name: "showcase".into(), is_category: false, is_voice: false, is_forum: true, is_news: false, is_stage: false, is_group: false, unread: false, mentions: 0, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "c4".into(), name: "off-topic".into(), is_category: false, is_voice: false, is_forum: false, is_news: true, is_stage: false, is_group: false, unread: false, mentions: 0, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "c5".into(), name: "VOICE".into(), is_category: true, is_voice: false, is_forum: false, is_news: false, is_stage: false, is_group: false, unread: false, mentions: 0, slow_mode: 0, around: None },
        ChannelRow { closed: false, id: "c6".into(), name: "lounge".into(), is_category: false, is_voice: true, is_forum: false, is_news: false, is_stage: true, is_group: false, unread: false, mentions: 0, slow_mode: 0, around: None },
    ];

    let messages = vec![
        MessageRow {
            author_id: String::new(),
            can_edit: true,
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            reactions_mine: Vec::new(),
            id: "m1".into(),
            author: "agneya".into(),
            mine: false,
            initials: "AG".into(),
            author_hue: 3,
                time: "9:41 pm".into(),
            at: Some(now - 86_400 + 120),
            reply_to: None,
            body: "the homelab box is back up, **finally**, moved to the other switch. `uptime` agrees, see https://example.com/uptime".into(),
            edited: false,
            pinned: false,
            written: None,
            mentions_me: false,
            pending: false,
            failed: false,
            reactions: vec!["ok 2".into()],
            reacted: Vec::new(),
            extras: Vec::new(),
            attachments: Vec::new(),
            medias: Vec::new(),
            attachment_urls: Vec::new(),
            attachment_is_image: false,
            thread_id: None,
            poll_answers: Vec::new(),
        },
        MessageRow {
            author_id: String::new(),
            can_edit: true,
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            reactions_mine: Vec::new(),
            id: "m2".into(),
            author: "aarav".into(),
            mine: true,
            initials: "AA".into(),
            author_hue: 5,
                time: "9:42 pm".into(),
            at: Some(now - 86_400 + 180),
            reply_to: None,
            body: "nice. two things:\n- is orry alive\n- does the backup run again".into(),
            edited: false,
            pinned: false,
            written: None,
            mentions_me: false,
            pending: false,
            failed: false,
            reactions: vec![],
            reacted: Vec::new(),
            extras: Vec::new(),
            attachments: Vec::new(),
            medias: Vec::new(),
            attachment_urls: Vec::new(),
            attachment_is_image: false,
            thread_id: None,
            poll_answers: Vec::new(),
        },
        MessageRow {
            author_id: String::new(),
            can_edit: true,
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            reactions_mine: Vec::new(),
            id: "m3".into(),
            author: "agneya".into(),
            mine: false,
            initials: "AG".into(),
            author_hue: 3,
                time: "9:44 pm".into(),
            at: Some(now - 86_400 + 300),
            reply_to: None,
            body: "yeah it is, uptime 14 days. ~~the backup job was failing~~ i fixed it:\n```sh\n0 4 * * * /opt/backup.sh  # nightly\n```".into(),
            edited: true,
            pinned: false,
            written: None,
            mentions_me: true,
            pending: false,
            failed: false,
            reactions: vec!["catjam 1".into(), "prayge 4".into()],
            reacted: Vec::new(),
            // an embed and a poll, so the frame shows what they look like
            extras: vec![
                "▎ a card from a bot".into(),
                "▎ the line under it".into(),
                "poll: ship it or ship it later".into(),
                "  1. ship it  4  \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2591}\u{2591}  80%".into(),
                "  2. later  1  \u{2588}\u{2588}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}  20%".into(),
            ],
            attachments: vec!["cron.log (1.2 KB)".into()],
            medias: vec!["mock/sample.png".into()],
            attachment_urls: vec!["https://cdn.discordapp.com/mock/sample.png".into()],
            attachment_is_image: true,
            thread_id: Some("900000000000000001".into()),
            poll_answers: Vec::new(),
        },
        MessageRow {
            author_id: String::new(),
            can_edit: true,
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            reactions_mine: Vec::new(),
            id: "m4".into(),
            author: "aarav".into(),
            mine: true,
            initials: "AA".into(),
            author_hue: 5,
                time: "9:45 pm".into(),
            at: Some(now - 3_600),
            reply_to: None,
            body: "sending the new build in a sec".into(),
            edited: false,
            pinned: false,
            written: None,
            mentions_me: false,
            pending: true,
            failed: false,
            reactions: vec![],
            reacted: Vec::new(),
            extras: Vec::new(),
            attachments: Vec::new(),
            medias: Vec::new(),
            attachment_urls: Vec::new(),
            attachment_is_image: false,
            thread_id: None,
            poll_answers: Vec::new(),
        },
    ];

    let mut members = vec![
        MemberRow { id: "1".into(), roles: vec!["maintainer".into()], joined: Some("2025-11-03".into()), name: "agneya".into(), username: "agneya".into(), nick: None, avatar: None, status: "online".into(), role_color: Some((0x6f, 0xa8, 0xd9)), role_position: 2, bot: false, doing: String::new() },
        MemberRow { id: "2".into(), roles: vec!["owner".into()], joined: Some("2024-02-11".into()), name: "aarav".into(), username: "aarav".into(), nick: Some("captain".into()), avatar: None, status: "online".into(), role_color: Some((0xe3, 0xa4, 0x4b)), role_position: 5, bot: false, doing: String::new() },
        MemberRow { id: "3".into(), roles: vec!["bot".into()], joined: None, name: "orry".into(), username: "orry".into(), nick: None, avatar: None, status: "online".into(), role_color: None, role_position: 1, bot: true, doing: String::new() },
        MemberRow { id: "4".into(), roles: vec![], joined: None, name: "someone".into(), username: "someone".into(), nick: None, avatar: None, status: "idle".into(), role_color: None, role_position: 0, bot: false, doing: String::new() },
        MemberRow { id: "5".into(), roles: vec![], joined: None, name: "sleepy".into(), username: "sleepy".into(), nick: None, avatar: None, status: "dnd".into(), role_color: None, role_position: 0, bot: false, doing: String::new() },
        MemberRow { id: "6".into(), roles: vec![], joined: None, name: "gone".into(), username: "gone".into(), nick: None, avatar: None, status: "offline".into(), role_color: None, role_position: 0, bot: false, doing: String::new() },
    ];
    // the mock is ordered the way the adapter orders a real server, so the frame shows
    // the headings in the order a person would see them
    group_members(&mut members);

    Snapshot {
        relations: Default::default(),
        onboarding: Vec::new(),
        onboarding_owed: false,
        connection: Connection::Ready,
        me: "aarav".into(),
        me_id: String::new(),
        // a server bigger than the page of people the mock carries, so the list has to
        // say that there are more
        member_count: 24,
        party: Vec::new(),
        guilds,
        // two of the server's own emoji, so the pickers show the custom path
        roles: Vec::new(),
        emojis: vec![
            EmojiRow { id: "1180000000000000009".into(), name: "catjam".into(), animated: false },
            EmojiRow { id: "1180000000000000010".into(), name: "shipit".into(), animated: true },
        ],
        channels,
        messages,
        gaps: Vec::new(),
        limits: Default::default(),
        search_results: vec![("m1".into(), "agneya: the homelab box is back up".into())],
        thread_parent: None,
        dms: vec![ChannelRow { closed: false,
            id: "300".into(),
            name: "sleepy".into(),
            is_category: false,
            is_voice: false,
            is_forum: false, is_news: false, is_stage: false, is_group: false,
            unread: true,
            mentions: 0,
            slow_mode: 0,
            around: Some("idle"),
        }],
        threads: vec![
            ThreadRow {
                id: "900000000000000001".into(),
                name: "the homelab box".into(),
                parent: "general".into(),
                parent_id: "900000000000000001".into(),
                unread: true,
                last: "900000000000000009".into(),
                last_words: "the homelab box is back up, finally, moved to the other switch, and the fan is quieter than it was".into(),
                messages: Some(14),
                people: Some(3),
                tags: Vec::new(),
                reactions: 4,
            },
            ThreadRow {
                id: "900000000000000002".into(),
                name: "fan noise".into(),
                parent: "off-topic".into(),
                parent_id: "c4".into(),
                unread: false,
                last: "900000000000000008".into(),
                last_words: "the fan is quieter now".into(),
                // one message from one person: the row says so in the singular
                messages: Some(1),
                people: Some(1),
                tags: Vec::new(),
                reactions: 0,
            },
            // a post in a forum is a thread underneath, and it carries the forum's tags
            ThreadRow {
                id: "900000000000000003".into(),
                name: "how do i ship a card".into(),
                parent: "showcase".into(),
                parent_id: "c3".into(),
                unread: false,
                last: "900000000000000007".into(),
                last_words: "a card from a bot".into(),
                messages: Some(3),
                people: Some(2),
                tags: vec!["ship it".to_owned()],
                reactions: 1,
            },
        ],
        inbox: vec![
            InboxRow {
                guild: "1".into(),
                guild_name: "hack club".into(),
                channel: "100".into(),
                channel_name: "general".into(),
                author: "agneya".into(),
                preview: "yeah it is, uptime 14 days".into(),
                message_id: "m3".into(),
                quiet: false,
            },
            InboxRow {
                guild: "2".into(),
                guild_name: "loadout".into(),
                channel: "200".into(),
                channel_name: "loadout".into(),
                author: "orry".into(),
                preview: "the new keyboard arrived".into(),
                message_id: "m9".into(),
                quiet: false,
            },
            InboxRow {
                guild: "dm".into(),
                guild_name: String::new(),
                channel: "300".into(),
                channel_name: "sleepy".into(),
                author: "sleepy".into(),
                preview: "did you see the build".into(),
                message_id: "m10".into(),
                quiet: false,
            },
        ],
        pins: vec![
            ("m1".into(), "agneya: the homelab box is back up".into()),
            ("m3".into(), "agneya: yeah it is, uptime 14 days".into()),
        ],
        commands: vec![
            CommandRow {
                id: String::new(),
                app: String::new(),
                name: "ping".into(),
                description: "check the bot is alive".into(),
                options: Vec::new(),
            },
            CommandRow {
                id: String::new(),
                app: String::new(),
                name: "remind".into(),
                description: "set a reminder".into(),
                options: vec![
                    CommandOptionRow {
                        name: "what".into(),
                        kind: 3,
                        required: true,
                        autocomplete: false,
                        choices: Vec::new(),
                        options: Vec::new(),
                    },
                    CommandOptionRow {
                        name: "when".into(),
                        kind: 3,
                        required: true,
                        autocomplete: false,
                        choices: vec!["now".into(), "later".into()],
                        options: Vec::new(),
                    },
                ],
            },
            // a command that is really a menu, so the sample data covers asking one
            // level at a time
            CommandRow {
                id: String::new(),
                app: String::new(),
                name: "thread".into(),
                description: "start a thread here".into(),
                options: vec![
                    CommandOptionRow {
                        name: "add".into(),
                        kind: 1,
                        required: true,
                        autocomplete: false,
                        choices: Vec::new(),
                        options: vec![
                            CommandOptionRow {
                                name: "title".into(),
                                kind: 3,
                                required: true,
                                autocomplete: false,
                                choices: Vec::new(),
                                options: Vec::new(),
                            },
                            CommandOptionRow {
                                name: "private".into(),
                                kind: 5,
                                required: false,
                                autocomplete: false,
                                choices: Vec::new(),
                                options: Vec::new(),
                            },
                        ],
                    },
                    CommandOptionRow {
                        name: "list".into(),
                        kind: 1,
                        required: false,
                        autocomplete: false,
                        choices: Vec::new(),
                        options: Vec::new(),
                    },
                ],
            },
        ],
        // somebody sitting in the voice channel the mock is not in, so the list has a
        // room to draw that is not the call
        calls: Vec::new(),
        voice_rooms: vec![(
            "c6".into(),
            vec![
                VoiceElsewhere { name: "orry".into(), muted: false, deaf: false, stream: true, video: false },
                VoiceElsewhere { name: "someone".into(), muted: true, deaf: false, stream: false, video: false },
            ],
        )],
        posts: vec![
            PostRow {
                id: "700000000000000001".into(),
                title: "my fan is making a noise".into(),
                tags: vec!["help".into()],
            },
            PostRow {
                id: "700000000000000002".into(),
                title: "which keyboard should i buy".into(),
                tags: Vec::new(),
            },
        ],
        stickers: vec![
            ("wave (discord)".to_owned(), "1".to_owned()),
            ("catjam (hack club)".to_owned(), "2".to_owned()),
        ],
        gifs: vec![
            (
                "a cat typing very fast".into(),
                "https://media.tenor.com/abc/cat.gif".into(),
                "498x280".into(),
            ),
            (
                "ship it".into(),
                "https://media.tenor.com/def/ship.gif".into(),
                "300x300".into(),
            ),
        ],
        // the strip a person picks a kind of gif from, in the order the server put them
        gif_categories: vec![
            "reactions".into(),
            "good morning".into(),
            "shipping it".into(),
            "celebration".into(),
        ],
        members,
        typing: vec!["agneya is typing".into()],
        channel_name: "general".into(),
        new_pins: false,
        channel_topic: Some("ship things, talk about shipping them".into()),
        latency_ms: Some(38),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_that_cannot_be_written_says_so_as_a_failure() {
        let mut app = App::new(Theme::default());
        app.config_path = None;
        assert!(!app.save_setting("look", "name", "dusk"), "it said it was saved");
        assert_eq!(app.notice_kind, Notice::Wrong);
    }

    #[test]
    fn a_reaction_is_yours_only_when_the_row_says_so() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        let at = app.message_index;
        app.snapshot.messages[at].reacted = vec![
            (":cat:".to_owned(), "cat:5".to_owned()),
            (":zebra:".to_owned(), "zebra:9".to_owned()),
        ];
        app.snapshot.messages[at].reactions_mine = vec![true, false];
        let row = app.snapshot.messages[at].clone();
        assert!(row.reacted_with("cat:5"), "the one the account made");
        assert!(!row.reacted_with("zebra:9"), "and not the one somebody else made");
        assert!(!row.reacted_with("cat"), "the label is not what is sent");
        // a row with fewer flags than reactions is nobody's rather than everybody's
        let mut short = row.clone();
        short.reactions_mine = vec![true];
        assert!(short.reacted_with("cat:5"));
        assert!(!short.reacted_with("zebra:9"), "a missing flag is not a yes");
    }

    #[test]
    fn the_leader_window_is_runs_of_rows_under_their_own_names() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.leader = true;
        app.open_overlay(OverlayKind::Leader);
        let overlay = app.overlay.as_ref().expect("the leader window");
        let rows = leader_rows(&app);
        assert_eq!(overlay.items.len(), rows.len(), "every chord has a row");
        assert!(overlay.groups.len() > 1, "one long list is what this is not: {:?}", overlay.groups);
        for (at, name) in &overlay.groups {
            assert_eq!(rows[*at].1.group(), *name, "the heading at {at} names the run it starts");
        }
        // the rows run group by group, so no heading is said twice
        let names: Vec<&str> = rows.iter().map(|(_, binding)| binding.group()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted, "the rows run group by group");
        assert_eq!(overlay.items[0].label, rows[0].0, "the rows are the chords in that order");
    }

    #[test]
    fn hiding_a_list_says_the_digit_that_brings_it_back() {
        // after the list goes the keys fall to the conversation, where the hide key answers
        // for the conversation, so the way back is the digit that jumps into the list
        let mut app = App::new(Theme::default());
        app.focus = Pane::Members;
        let mut regions = app.regions.get();
        regions.members.width = 20;
        app.regions.set(regions);
        let said = app.toggle_pane();
        assert!(app.hides(Pane::Members));
        assert!(said.contains('4'), "{said}");
        assert!(!said.contains("hide"), "{said}");
    }

    #[test]
    fn the_same_words_said_again_start_their_own_clock() {
        // a key pressed twice says the same thing twice, and the second saying must not be
        // cut short by the first one's clock
        let mut app = App::new(Theme::default());
        app.say("that is the bottom of the list");
        app.age_notices();
        app.notice_since = std::time::Instant::now() - std::time::Duration::from_secs(8);
        app.age_notices();
        assert!(app.notice.is_some(), "it went before its nine seconds");
        app.say("that is the bottom of the list");
        app.age_notices();
        assert!(app.notice.is_some(), "the second saying was cut short by the first");
        assert!(app.notice_since.elapsed().as_secs() < 2, "the clock did not start again");
    }

    #[test]
    fn a_click_on_the_notice_card_is_not_a_click_on_what_is_under_it() {
        let mut app = App::new(Theme::default());
        let mut regions = app.regions.get();
        regions.notice_card = Some(ratatui::layout::Rect::new(10, 2, 20, 4));
        app.regions.set(regions);
        assert!(app.on_notice(10, 2), "the near corner of the card is on it");
        assert!(app.on_notice(29, 5), "the far corner of the card is on it");
        assert!(!app.on_notice(9, 2), "a column before the card is not on it");
        assert!(!app.on_notice(30, 5), "a column after the card is not on it");
        assert!(!app.on_notice(10, 6), "a row below the card is not on it");
        // and with no card drawn, nothing is on it
        app.regions.set(crate::app::Regions::default());
        assert!(!app.on_notice(10, 2), "a click landed on a card that is not there");
    }

    #[test]
    fn a_notice_goes_after_a_few_seconds_and_a_new_one_starts_its_own_clock() {
        let mut app = App::new(Theme::default());
        app.notice = Some("copied the text".to_owned());
        app.age_notices();
        assert_eq!(app.notice.as_deref(), Some("copied the text"), "it went at once");

        // nine seconds later it is gone
        app.notice_since = std::time::Instant::now() - std::time::Duration::from_secs(10);
        app.age_notices();
        assert!(app.notice.is_none(), "a notice outlived its nine seconds");

        // and a second notice does not inherit the first one's age
        app.notice = Some("copied the message id".to_owned());
        app.age_notices();
        app.notice_since = std::time::Instant::now() - std::time::Duration::from_secs(5);
        app.notice = Some("pinned".to_owned());
        app.age_notices();
        assert_eq!(app.notice.as_deref(), Some("pinned"), "the new notice was cut short");
    }

    #[test]
    fn a_rate_limit_holds_the_channel_for_discords_own_seconds() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        let channel = app.snapshot.channels[1].id.clone();

        app.hold_channel(&channel, 7);
        let wait = slow_mode_wait(&app, &channel).expect("a wait");
        // the suite runs its tests at once, so a second or two can pass between the
        // hold and this read: the point is that the wait is discord's own seconds and
        // not the channel's slow mode, not that the clock stood still
        assert!(wait >= 4 && wait <= 7, "the wait was {wait}");

        // and it holds even in a channel with no slow mode of its own, because discord
        // is the one that said to wait
        assert_eq!(app.snapshot.channels[1].slow_mode, 0);
    }

    #[test]
    fn a_slow_mode_holds_the_box_for_its_seconds() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        let channel = app.snapshot.channels[1].id.clone();
        app.snapshot.channels[1].slow_mode = 30;

        // nothing sent yet, so nothing to wait for
        assert_eq!(slow_mode_wait(&app, &channel), None);

        // a message just went out, so thirty seconds are on the clock
        app.last_sent.insert(channel.clone(), std::time::Instant::now());
        let wait = slow_mode_wait(&app, &channel).expect("a wait");
        assert!(wait > 25 && wait <= 30, "the wait was {wait}");

        // and a channel with no slow mode never holds anything
        app.snapshot.channels[1].slow_mode = 0;
        assert_eq!(slow_mode_wait(&app, &channel), None);
    }

    #[test]
    fn the_dm_rail_counts_the_dms_that_are_waiting() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        // the first row of the rail is the dm list, and its channels are the dms
        app.guild_index = 0;
        assert_eq!(app.snapshot.guilds[0].id, "dm");
        for (at, row) in app.snapshot.channels.iter_mut().enumerate() {
            row.unread = at < 2;
        }
        app.refresh_guild_badges();
        assert_eq!(app.snapshot.guilds[0].unread, 2);

        // reading one of them takes it off the rail without waiting for a rebuild
        app.snapshot.channels[0].unread = false;
        app.refresh_guild_badges();
        assert_eq!(app.snapshot.guilds[0].unread, 1);
    }

    #[test]
    fn a_mark_catches_up_when_the_server_says_the_channel_is_read() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        let channel = app.reading_channel().expect("a channel");
        let first = app.snapshot.messages[0].id.clone();
        let newest = app.snapshot.messages.last().unwrap().id.clone();
        app.read_marks.insert(channel.clone(), first.clone());

        // the server says this channel is read, so the mark catches up and the line
        // above the new messages goes
        for row in &mut app.snapshot.channels {
            if row.id == channel {
                row.unread = false;
            }
        }
        app.sync_read_mark();
        assert_eq!(app.read_marks.get(&channel), Some(&newest));

        // but while something is unread the mark is left where it was, because the
        // line above those messages is the point
        app.read_marks.insert(channel.clone(), first.clone());
        for row in &mut app.snapshot.channels {
            if row.id == channel {
                row.unread = true;
            }
        }
        app.sync_read_mark();
        assert_eq!(app.read_marks.get(&channel), Some(&first));
    }

    #[test]
    fn the_call_is_written_down_for_an_overlay_and_taken_away_after_it() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        let path = std::env::temp_dir().join(format!("janem-voice-state-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.voice_overlay_path = Some(path.clone());

        // no call, no file: an overlay reading a call that is not happening is worse
        // than an overlay reading nothing
        app.export_voice_state();
        assert!(!path.exists(), "a file was written with no call");

        app.voice = Some("c6".to_owned());
        app.voice_members = vec![
            VoiceRow {
                speaking: true,
                ..VoiceRow::new("1".into(), "aarav".into(), false, false)
            },
            VoiceRow::new("2".into(), "sam".into(), true, false),
        ];
        app.export_voice_state();
        let written = std::fs::read_to_string(&path).expect("the file");
        assert!(written.contains("\"channel\":\"lounge\""), "{written}");
        assert!(written.contains("\"name\":\"aarav\""), "{written}");
        assert!(written.contains("\"speaking\":true"), "{written}");
        assert!(written.contains("\"muted\":true"), "{written}");

        // and it goes when the call does
        app.voice = None;
        app.export_voice_state();
        assert!(!path.exists(), "the file outlived the call");
    }

    #[test]
    fn a_call_that_ends_says_why_on_the_notice_line() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.voice = Some("c6".to_owned());
        app.sharing = true;
        app.camera = true;
        app.voice_members =
            vec![VoiceRow::new("1".into(), "aarav".into(), false, false)];
        app.voice_closed("the voice socket closed: 4006 session no longer valid");

        // nothing is left pretending the call is still up
        assert!(app.voice.is_none());
        assert!(!app.sharing);
        assert!(!app.camera);
        assert!(app.voice_members.is_empty());
        // and the reason is on the line that stays on screen after the call is gone
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.contains("session no longer valid"), "the notice was {notice:?}");
    }

    #[test]
    fn a_message_with_a_picture_offers_to_try_it_again() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        let with = app
            .snapshot
            .messages
            .iter()
            .position(|row| !row.medias.is_empty())
            .expect("the mock has a message with a picture");
        app.message_index = with;
        let items = action_items(&app);
        assert!(
            items.iter().any(|item| item.label == "try the picture again"),
            "no retry row on a message with a picture"
        );
        // and the picture can leave the client, which is the whole point of having it
        assert!(
            items.iter().any(|item| item.label == "save the picture"),
            "no save row on a message with a picture"
        );

        // and a message with nothing to draw does not offer to draw it again
        let without = app
            .snapshot
            .messages
            .iter()
            .position(|row| row.medias.is_empty())
            .expect("the mock has a message without one");
        app.message_index = without;
        assert!(!action_items(&app)
            .iter()
            .any(|item| item.label == "try the picture again"));
    }

    #[test]
    fn the_people_who_are_here_come_before_the_people_who_are_not() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.enter_main();
        // a mixed list, because the mock arrives in order already
        let mut members = app.snapshot.members.clone();
        members.reverse();
        group_members(&mut members);
        let away = members
            .iter()
            .position(|member| member.status == "offline")
            .expect("the mock has somebody offline");
        assert!(
            members[..away].iter().all(|member| member.status != "offline"),
            "somebody who is out is above the people who are here"
        );
        assert!(
            members[away..].iter().all(|member| member.status == "offline"),
            "somebody who is here is under the people who are out"
        );
        // and the order inside a group is the server's own, so nothing shuffles when a
        // dot changes
        let ids: Vec<String> = members.iter().map(|member| member.id.clone()).collect();
        let mut again = members.clone();
        group_members(&mut again);
        assert_eq!(again.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn below_counts_the_messages_after_the_cursor() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.enter_main();
        let count = app.snapshot.messages.len();
        assert!(count > 1, "the mock has a conversation to count");
        app.message_index = 0;
        assert_eq!(app.below(), count - 1);
        app.message_index = count - 1;
        assert_eq!(app.below(), 0);
        app.snapshot.messages.clear();
        assert_eq!(app.below(), 0, "an empty channel has nothing below anything");
    }

    #[test]
    fn the_servers_width_is_a_row_that_cycles_and_comes_back_round() {
        let mut app = App::new(crate::Theme::default());
        let first = app.rail_width.get();
        let said = app.cycle_rail_width();
        assert_ne!(app.rail_width.get(), first, "the row widens them");
        assert!(said.contains("columns"), "{said}");
        for _ in 0..3 {
            app.cycle_rail_width();
        }
        assert_eq!(app.rail_width.get(), first, "four steps come back round");
    }

    #[test]
    fn the_defaults_are_what_the_help_says() {
        use crate::keymap::Binding;
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.enter_main();
        app.open_overlay(OverlayKind::Keymap);
        let rows = &app.overlay.as_ref().unwrap().items;
        // every binding the file gives a key has a line in the key help, and the line names
        // that key: a binding with a default that the help leaves out is a key nobody can
        // find, and one the help names with another key is a line that lies
        let missing: Vec<&str> = Binding::ALL
            .iter()
            .filter(|binding| !app.keymap.keys_label(**binding).is_empty())
            .filter(|binding| {
                // the keys list puts the keys in the row's label and what they do in its
                // description (app.rs:8038), so the row is found by its label. this compared
                // the key column, which that list does not use, so every binding looked missing
                let label = app.keymap.keys_label(**binding);
                !rows.iter().any(|row| row.label == label)
            })
            .map(|binding| binding.label())
            .collect();
        assert!(missing.is_empty(), "not in the key help: {missing:?}");
    }

    #[test]
    fn the_palette_lists_every_action_the_keymap_offers() {
        use crate::keymap::Binding;
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.enter_main();
        app.open_overlay(OverlayKind::Palette);
        let rows = &app.overlay.as_ref().unwrap().items;
        // the movement keys are not actions to look up, they are how the list is
        // walked, and the composer's own keys only work while typing, which a palette
        // cannot do for you, so those are the ones allowed to be missing
        let navigation = [
            Binding::MoveUp,
            Binding::MoveDown,
            Binding::PaneNext,
            Binding::PanePrev,
            Binding::Dismiss,
            Binding::Open,
            Binding::OpenSelected,
            Binding::Palette,
            Binding::Compose,
            Binding::Send,
            Binding::Newline,
            Binding::Complete,
            Binding::SuggestNext,
            Binding::SuggestPrev,
            // these only mean something over a file or an emoji, and the popups they belong
            // to name them
            Binding::PinEmoji,
            Binding::ViewerCopyUrl,
            Binding::ViewerSave,
            Binding::ViewerPlay,
            Binding::ZoomIn,
            Binding::ZoomOut,
            Binding::ZoomToggle,
        ];
        let missing: Vec<&str> = Binding::ALL
            .iter()
            .filter(|binding| !navigation.contains(binding))
            .filter(|binding| {
                let label = app.keymap.keys_label(**binding);
                !rows.iter().any(|row| row.key.as_deref() == Some(label.as_str()))
            })
            .map(|binding| binding.label())
            .collect();
        assert!(missing.is_empty(), "not in the palette: {missing:?}");
    }

    #[test]
    fn a_file_too_heavy_to_send_is_refused_when_it_is_picked() {
        let mut app = App::new(Theme::default());
        let path = std::env::temp_dir().join(format!("janem-too-heavy-{}.bin", std::process::id()));
        let file = std::fs::File::create(&path).expect("a file");
        // a sparse file: the size is real without writing any of it
        file.set_len(janem_discord::MAX_UPLOAD_BYTES + 1).expect("a size");
        drop(file);

        assert!(!app.hold_file(path.to_string_lossy().to_string()));
        assert!(app.pending_files.is_empty(), "it was held anyway");
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.contains("discord takes at most"), "{notice}");
        assert!(notice.contains("it is not picked"), "{notice}");
        // a server that has been boosted takes it
        app.snapshot.limits.file *= 5;
        assert!(app.hold_file(path.to_string_lossy().to_string()));
        let _ = std::fs::remove_file(&path);
    }

    /// a server whose channels have not arrived has no row to be on, so the cursor stays where
    /// it is rather than being put on the first row of an empty list
    #[test]
    fn landing_in_a_server_with_no_channels_leaves_the_cursor_alone() {
        let mut app = App::new(Theme::default());
        // nothing has been heard from discord yet, which is the state a slow connection leaves
        // the app in and the state a server with every channel hidden leaves it in too
        app.snapshot.channels.clear();
        app.channel_index = 5;
        app.land();
        assert_eq!(
            app.channel_index, 5,
            "the cursor is left where it was rather than set to nought for a list with no rows"
        );
    }

    #[test]
    fn selection_is_clamped_to_the_list() {
        let mut app = App::new(Theme::default());
        app.snapshot = mock_snapshot();
        app.focus = Pane::Messages;
        app.message_index = 0;
        app.move_selection(-5);
        assert_eq!(app.message_index, 0);
        app.move_selection(999);
        assert_eq!(app.message_index, app.snapshot.messages.len() - 1);
    }

    #[test]
    fn a_day_is_said_the_way_a_person_says_it() {
        let now = 1_800_000_000;
        assert_eq!(day_label(now, now), "today");
        assert_eq!(day_label(now - 86_400, now), "yesterday");
        // anything older gets its date, and a message with no time gets nothing
        let older = day_label(now - 10 * 86_400, now);
        assert!(older.contains(' '), "{older}");
        assert!(!older.contains("day"), "{older}");
        assert_eq!(day_label(0, now).is_empty(), false);
    }

    #[test]
    fn focus_wraps_between_panes() {
        let mut app = App::new(Theme::default());
        app.focus = Pane::Members;
        app.focus_next(true);
        assert_eq!(app.focus, Pane::Guilds);
        app.focus_next(false);
        assert_eq!(app.focus, Pane::Members);
    }
}

/// the inbox list, one row per mention
///
/// a row says the server it happened in when the list is showing every server, because
/// two servers can hold a channel of the same name and "in #general" is then a guess;
/// when the list is narrowed to one server the title already names it, so the row does
/// not say it twice
/// who in this server is sharing a screen or showing their camera
///
/// discord says so on the voice state, so the card reads it off the call janem is in and
/// off the rooms the channel list already knows about
fn stream_items(app: &App) -> Vec<OverlayItem> {
    streams(app).into_iter().map(|(_, item)| item).collect()
}

/// the same rows, each with who it is when their share can be watched from here
pub(crate) fn streams(app: &App) -> Vec<(Option<String>, OverlayItem)> {
    let channel_name = |id: &str| {
        app.snapshot
            .channels
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_owned())
    };
    let mut out = Vec::new();
    let mut add = |id: Option<&str>, name: &str, stream: bool, video: bool, room: &str| {
        let id = id.filter(|id| stream && *id != app.snapshot.me_id);
        let watching = id.is_some() && id == app.watching.as_ref().map(|(id, _)| id.as_str());
        let what = match (stream, video) {
            _ if watching => "being watched, enter stops",
            (true, true) => "sharing a screen, camera on",
            (true, false) => "sharing a screen",
            (false, true) => "camera on",
            (false, false) => return,
        };
        let item = OverlayItem {
            label: name.to_owned(),
            key: id.map(|_| "enter".to_owned()),
            description: Some(format!("{what}  #{room}")),
        };
        out.push((id.map(str::to_owned), item));
    };
    if let Some(channel) = app.voice.clone() {
        let room = channel_name(&channel);
        for member in &app.voice_members {
            add(Some(&member.user_id), &member.name, member.stream, member.video, &room);
        }
    }
    for (channel, people) in &app.snapshot.voice_rooms {
        let room = channel_name(channel);
        for person in people {
            add(None, &person.name, person.stream, person.video, &room);
        }
    }
    out
}

/// everyone in the call, and how loud each one is here
///
/// the volume is janem's own setting rather than the server's, so it is the only place
/// that can say what a person is set to without leaving the conversation
pub(crate) fn call_items(app: &App) -> Vec<OverlayItem> {
    app.voice_members
        .iter()
        .map(|member| {
            let mut what = format!("{}%", member.gain);
            if member.local_muted {
                what.push_str(", silenced here");
            }
            if member.muted {
                what.push_str(", muted on their end");
            }
            OverlayItem { label: member.name.clone(), key: None, description: Some(what) }
        })
        .collect()
}

fn inbox_items(snapshot: &Snapshot, show_server: bool) -> Vec<OverlayItem> {
    snapshot
        .inbox
        .iter()
        .map(|row| {
            // a channel is written the way the header writes it, and a dm is a person's
            // name rather than a place
            let channel = if row.guild == "dm" {
                row.channel_name.clone()
            } else {
                format!("#{}", row.channel_name)
            };
            let prefix = if show_server && !row.guild_name.is_empty() {
                format!("{} in {} on {}: ", row.author, channel, row.guild_name)
            } else {
                format!("{} in {}: ", row.author, channel)
            };
            OverlayItem {
                label: fit_words(&prefix, &row.preview, ROW_ROOM),
                // the key is the server, which is what the scope narrows on and where a pick
                // goes. the box does not draw it
                key: Some(row.guild.clone()),
                description: Some(format!("{}:{}", row.channel, row.message_id)),
            }
        })
        .collect()
}

/// how wide a row of a message list has to fit: the narrowest box those lists open in,
/// less its two borders
pub(crate) const ROW_ROOM: usize = 58;

/// a prefix and as much of the words as fits a row `room` cells wide
///
/// who and where comes first, so the words are what is cut with three dots. the words
/// keep a dozen cells whatever the prefix is, so a server with a very long name is cut
/// as well rather than leaving a row that is all name and no message
pub(crate) fn fit_words(prefix: &str, words: &str, room: usize) -> String {
    const LEAST: usize = 12;
    let mut prefix = prefix.to_owned();
    if prefix.chars().count() + LEAST > room {
        let keep = room.saturating_sub(LEAST + 3);
        prefix = prefix.chars().take(keep).collect::<String>() + "...";
    }
    let left = room.saturating_sub(prefix.chars().count()).max(LEAST);
    if words.chars().count() > left {
        // a cut that lands on a space would leave it in front of the dots
        let kept: String = words.chars().take(left.saturating_sub(3)).collect();
        format!("{prefix}{}...", kept.trim_end())
    } else {
        format!("{prefix}{words}")
    }
}

/// every action the command list offers: what it says, what it runs, and what it is about.
/// the row and the action are one line here, so a row that does nothing cannot be written
pub(crate) const PALETTE: &[(&str, crate::keymap::Binding, &str)] = {
    use crate::keymap::Binding;
    &[
        ("mark, mute or leave this", Binding::RowActions, "switch"),
        ("go anywhere", Binding::Switcher, "switch"),
        ("next channel with something new", Binding::NextUnread, "switch"),
        ("back to the last channel", Binding::Back, "switch"),
        ("the channel above", Binding::ChannelPrev, "switch"),
        ("the channel below", Binding::ChannelNext, "switch"),
        ("widen the list you are in", Binding::PaneWider, "pane"),
        ("narrow the list you are in", Binding::PaneNarrower, "pane"),
        ("hide the list you are in, or bring it back", Binding::PaneHide, "pane"),
        ("search this channel", Binding::Search, "search"),
        ("send a message", Binding::Compose, "compose"),
        ("write it in your editor", Binding::OpenInEditor, "compose"),
        ("paste what you copied", Binding::PasteClipboard, "compose"),
        (
            "the settings parts down one side, or the headings over the rows",
            Binding::SettingsParts,
            "settings",
        ),
        ("empty the box without sending it", Binding::ClearInput, "compose"),
        (
            "take the last file off the message",
            Binding::RemoveLastAttachment,
            "compose",
        ),
        ("copy this channel's id", Binding::CopyChannelId, "channel"),
        ("reply to a message", Binding::MessageReply, "message"),
        ("edit your message", Binding::MessageEdit, "message"),
        ("delete your message", Binding::MessageDelete, "message"),
        ("react", Binding::React, "message"),
        ("open the thread", Binding::ThreadOpen, "message"),
        ("start a thread", Binding::ThreadNew, "message"),
        ("rename or archive the thread", Binding::ThreadEdit, "thread"),
        ("downloads", Binding::Downloads, "files"),
        ("what janem thinks", Binding::Debug, "client"),
        ("view the picture", Binding::ViewAttachment, "picture"),
        ("folders", Binding::Folders, "servers"),
        ("put this server in a folder", Binding::MoveToFolder, "servers"),
        ("open the folder this server is in", Binding::FoldFolder, "servers"),
        ("who is sharing a screen", Binding::Streams, "voice"),
        ("how loud each person in the call is", Binding::CallAudio, "voice"),
        ("every thread in this server", Binding::Threads, "thread"),
        ("mark channel read", Binding::Acknowledge, "channel"),
        ("follow the thread under the keys", Binding::FollowThread, "thread"),
        ("hush this for a while", Binding::MuteChannel, "channel"),
        ("close the thread under the keys", Binding::CloseThread, "thread"),
        ("the closed threads in this channel", Binding::ArchivedThreads, "channel"),
        ("mark this channel read", Binding::ReadChannel, "channel"),
        ("leave the server under the keys", Binding::LeaveServer, "channel"),
        ("turn the server's news off, or back on", Binding::ServerNews, "channel"),
        ("lock the thread under the keys, or open it again", Binding::LockThread, "thread"),
        ("pin the post under the keys in its forum, or take the pin off", Binding::PinPost, "thread"),
        ("move the person under the keys in a call to another room", Binding::MoveToRoom, "channel"),
        ("the news levels for the thread under the keys", Binding::ThreadNews, "thread"),
        ("the mentions that came in while you were away", Binding::MentionsInbox, "channel"),
        ("delete the thread under the keys, after asking", Binding::DeleteThread, "thread"),
        ("close the thread after a quiet spell", Binding::QuietThread, "thread"),
        ("say how much of the server's news to get", Binding::ServerLevels, "channel"),
        ("server mute the person under the keys in a call", Binding::ServerMute, "channel"),
        ("server deafen the person under the keys", Binding::ServerDeafen, "channel"),
        ("disconnect the person under the keys from the call", Binding::Disconnect, "channel"),
        ("ring the call being read again", Binding::RingAgain, "channel"),
        ("set how slowly the thread takes messages", Binding::ThreadPace, "thread"),
        ("take this row off the list", Binding::ForgetRow, "inbox"),
        ("ask the other half of your card", Binding::OtherHalf, "you"),
        (
            "your own card, and what it lets you change",
            Binding::OwnProfile,
            "you",
        ),
        ("jump to the first message you have not read", Binding::JumpUnread, "channel"),
        ("jump to the newest message", Binding::Newest, "channel"),
        ("half a page up", Binding::HalfPageUp, "channel"),
        ("half a page down", Binding::HalfPageDown, "channel"),
        ("fold the category you are in", Binding::Fold, "channel"),
        ("narrow the channel list to what matches", Binding::PaneFilter, "channel"),
        ("load more members", Binding::MembersMore, "channel"),
        ("pins in this channel", Binding::Pins, "message"),
        ("find a gif", Binding::Gifs, "any"),
        ("send a sticker", Binding::Stickers, "any"),
        ("join or leave voice", Binding::Voice, "voice"),
        ("hold to talk", Binding::PushToTalk, "voice"),
        ("share your screen", Binding::ShareScreen, "voice"),
        ("send your camera", Binding::Camera, "voice"),
        ("turn the noise filter on or off", Binding::NoiseFilter, "voice"),
        ("attach a file", Binding::AttachFile, "message"),
        ("pick the next person in the call", Binding::VoiceNext, "voice"),
        ("pick the previous person", Binding::VoicePrev, "voice"),
        ("mute or unmute that person", Binding::VoiceMute, "voice"),
        ("deafen yourself", Binding::VoiceDeafen, "voice"),
        ("turn that person up", Binding::VoiceLouder, "voice"),
        ("turn that person down", Binding::VoiceQuieter, "voice"),
        ("make a share big", Binding::PreviewBig, "voice"),
        ("filter a forum by a tag", Binding::ForumFilter, "forum"),
        ("notifications", Binding::Inbox, "inbox"),
        ("the leader window", Binding::Leader, "app"),
        ("settings", Binding::Settings, "app"),
        ("change the theme", Binding::Looks, "app"),
        ("next theme", Binding::NextLook, "app"),
        ("show keys", Binding::Help, "help"),
        ("draw the screen again", Binding::Redraw, "app"),
        ("quit", Binding::Quit, "app"),
    ]
};

/// the rows an overlay shows, built from what is on screen
pub(crate) fn overlay_for(
    kind: OverlayKind,
    snapshot: &Snapshot,
    keymap: &crate::keymap::Keymap,
) -> Overlay {
    let item = |label: &str, key: Option<&str>, description: Option<&str>| OverlayItem {
        label: label.to_owned(),
        key: key.map(str::to_owned),
        description: description.map(str::to_owned),
    };

    let items = match kind {
        // the thread list is built where it is opened, because every row carries the
        // thread glyph from the theme and the title names the server being read
        OverlayKind::Threads => Vec::new(),
        // the link list is built where it is opened, from the message under the cursor
        OverlayKind::Links => Vec::new(),
        // every key here comes from the keymap, so a remapped key shows the key
        // that actually fires it instead of the one it shipped with
        OverlayKind::Palette => {
            let mut rows: Vec<_> = PALETTE.iter().collect();
            rows.sort_by_key(|(_, _, group)| command_group(group).0);
            rows.into_iter()
                .map(|(label, binding, group)| {
                    item(label, Some(&keymap.keys_label(*binding)), Some(command_group(group).1))
                })
                .collect()
        }
        OverlayKind::Switcher => snapshot
            .channels
            .iter()
            .filter(|channel| !channel.is_category)
            .map(|channel| {
                item(
                    &channel.name,
                    None,
                    Some(if channel.unread { "unread" } else { "" }),
                )
            })
            .collect(),
        OverlayKind::Search => snapshot
            .search_results
            .iter()
            .map(|(id, label)| OverlayItem {
                label: label.clone(),
                key: None,
                description: Some(id.clone()),
            })
            .collect(),
        OverlayKind::Inbox => inbox_items(snapshot, true),
        OverlayKind::Pins => snapshot
            .pins
            .iter()
            .map(|(id, label)| OverlayItem {
                label: label.clone(),
                key: None,
                description: Some(id.clone()),
            })
            .collect(),
        // the message actions are built in open_overlay, because they depend on the
        // message under the cursor
        OverlayKind::Actions => Vec::new(),
        // and a poll's answers, because the ticks are the app's own record of them
        OverlayKind::Onboarding => Vec::new(),
        OverlayKind::Poll => Vec::new(),
        // built in open_overlay, from what the keys are on
        OverlayKind::RowActions | OverlayKind::Answers => Vec::new(),
        // and who is sharing, because it reads the app's own call as well as the snapshot
        OverlayKind::Streams => Vec::new(),
        // and the call's own levels, for the same reason
        OverlayKind::CallAudio => Vec::new(),
        // so is the file list, because it depends on the folder being looked at
        OverlayKind::Files => Vec::new(),
        // and the thread menu, because it is about the thread that is open
        OverlayKind::ThreadEdit => Vec::new(),
        // and the download list, which is the app's own record of what it fetched
        OverlayKind::Downloads => Vec::new(),
        // and the debug panel, which reads the whole app
        OverlayKind::Debug => Vec::new(),
        // the viewer has no rows at all: it draws a picture where a list would go
        OverlayKind::Viewer => Vec::new(),
        // and the folder list is built in open_overlay, because it is about the account
        OverlayKind::Folders => Vec::new(),
        // so is where a server can go, because it is about the folders there are
        OverlayKind::MoveToFolder => Vec::new(),
        // the same table the composer completes from, so a glyph you can type is a
        // glyph you can react with
        OverlayKind::Reactions => {
            let mut items: Vec<OverlayItem> = crate::emoji::ALL
                .iter()
                // the glyph and its name, once each: the description carries the glyph to
                // send and is not drawn, so the row does not say it twice
                .map(|emoji| item(&format!("{} {}", emoji.glyph, emoji.name), None, Some(emoji.glyph)))
                .collect();
            // this server's own emoji come after the unicode ones, and send as name:id
            for emoji in &snapshot.emojis {
                items.push(item(
                    &format!(":{}:  this server", emoji.name),
                    None,
                    Some(&emoji.reaction()),
                ));
            }
            items
        }
        // the profile card needs the selected member, so it is built in open_overlay
        OverlayKind::Profile => Vec::new(),
        // so does the people list, because it shows who is already added
        OverlayKind::People => Vec::new(),
        // a gif row says what it is and how big it is: the url it came from is what
        // the row sends, so it rides along unseen
        OverlayKind::Gifs => snapshot
            .gifs
            .iter()
            .map(|(title, url, dims)| item(title, Some(dims), Some(url)))
            .collect(),
        // the line is all a row needs: the id is looked up by it when one is picked,
        // because a column of numbers is noise on a screen
        OverlayKind::Stickers => snapshot
            .stickers
            .iter()
            .map(|(line, _)| item(line, None, None))
            .collect(),
        // settings and the choice lists read the app, so they are built in
        // open_overlay
        OverlayKind::Settings
        | OverlayKind::Leader
        | OverlayKind::Looks
        | OverlayKind::Theme
        | OverlayKind::Colours
        | OverlayKind::Accounts
        | OverlayKind::Choice
        | OverlayKind::Prompt => Vec::new(),
        // the list is the keymap itself, grouped the way the file is, so it cannot
        // tell someone to press a key that no longer does anything
        OverlayKind::Keymap => {
            let mut rows = Vec::new();
            let mut group = "";
            for binding in crate::keymap::Binding::ALL {
                let keys = keymap.keys_label(binding);
                if keys.is_empty() {
                    continue;
                }
                if binding.group() != group {
                    group = binding.group();
                }
                rows.push(item(
                    &keys,
                    None,
                    Some(&format!("{group}: {}", binding.label())),
                ));
            }
            rows.push(item("ctrl+c", None, Some("quit, always")));
            rows.push(item("/attach", None, Some("send a file, or pick one from a list")));
            rows.push(item(
                "keymap.toml",
                None,
                Some("every key above can be changed there"),
            ));
            rows
        }
        OverlayKind::Confirm => vec![
            item("no, keep it", Some("n"), Some("nothing happens")),
            item("yes, delete", Some("y"), Some("it goes for everyone")),
        ],
    };

    Overlay::of(kind, items)
}

#[cfg(test)]
mod keymap_filter_tests {
    use super::*;

    #[test]
    fn typing_in_the_keys_list_finds_a_key_by_what_it_does() {
        let mut app = App::new(Theme::default());
        app.open_overlay(OverlayKind::Keymap);
        let overlay = app.overlay.as_mut().expect("the keys list is open");
        overlay.query = "deafen".to_owned();
        let words: Vec<String> = overlay
            .filtered()
            .iter()
            .filter_map(|item| item.description.clone())
            .collect();
        assert!(
            words.iter().any(|said| said.contains("deafen")),
            "typing in the keys list found nothing: {words:?}"
        );
        // the heading a row sits under is not part of the match, or the group's name
        // would bring back every row in it
        overlay.query = "any: ".to_owned();
        assert!(
            overlay.filtered().is_empty(),
            "a heading matched as if it were words"
        );
    }

    #[test]
    fn a_list_that_shrinks_under_a_typed_filter_keeps_the_cursor_on_a_row() {
        let mut app = App::new(Theme::default());
        app.open_overlay(OverlayKind::Keymap);
        let overlay = app.overlay.as_mut().expect("the keys list is open");
        overlay.query = "deafen".to_owned();
        let rows = overlay.filtered().len();
        assert!(rows > 0, "the filter found nothing to be on");
        // the cursor was on a row the filter has just taken away
        overlay.selected = rows + 5;
        overlay.clamp_selection();
        assert!(overlay.selected < rows, "the cursor is past the end of what is drawn");
    }
}

#[cfg(test)]
mod highlight_tests {
    use super::{App, Overlay, OverlayItem, OverlayKind, Pane};

    fn items(labels: &[&str]) -> Vec<OverlayItem> {
        labels
            .iter()
            .map(|label| OverlayItem { label: (*label).to_owned(), key: None, description: None })
            .collect()
    }

    /// every list is read through its filter, so it is the filtered length that bounds the
    /// highlight rather than the number of rows the popup was built from
    #[test]
    fn the_highlight_is_inside_the_list_after_every_move_and_every_filter() {
        // the invariant a shrunk list broke: the cursor stayed past the end, nothing was lit,
        // and the key that would have used the row did nothing at all
        let long = ["reply", "react", "copy the id", "edit", "delete", "pin", "a message"];
        for labels in [&long[..], &long[..1], &[]] {
            let mut overlay = Overlay::of(OverlayKind::Actions, items(labels));
            for query in ["", "r", "re", "reply", "zzzz", "  "] {
                overlay.query = query.to_owned();
                overlay.clamp_selection();
                let drawn = overlay.filtered().len();
                assert!(drawn == 0 || overlay.selected < drawn, "{labels:?} {query:?}: after a clamp");
                for delta in [-9isize, -1, 0, 1, 9] {
                    overlay.move_selection(delta);
                    let drawn = overlay.filtered().len();
                    assert!(
                        drawn == 0 || overlay.selected < drawn,
                        "{labels:?} {query:?} {delta}: after a move"
                    );
                }
                overlay.select_first();
                let drawn = overlay.filtered().len();
                assert!(drawn == 0 || overlay.selected < drawn, "{labels:?} {query:?}: after first");
                overlay.select_last();
                let drawn = overlay.filtered().len();
                assert!(drawn == 0 || overlay.selected < drawn, "{labels:?} {query:?}: after last");
            }
        }
    }

    /// a filter that matches nothing is a list of no rows, and a cursor on a row that is not
    /// there is the state the old clamp left behind
    #[test]
    fn a_filter_that_takes_every_row_away_leaves_the_highlight_on_nothing() {
        let mut overlay = Overlay::of(OverlayKind::Actions, items(&["reply", "react"]));
        overlay.select_last();
        overlay.query = "nothing here matches this".to_owned();
        overlay.clamp_selection();
        assert_eq!(overlay.filtered().len(), 0, "the filter was meant to find nothing");
        assert_eq!(overlay.selected, 0, "with nothing to be on, the highlight is the first row");
        // and it stays there rather than walking off a list that has no rows
        overlay.move_selection(1);
        overlay.move_selection(-1);
        overlay.select_last();
        assert_eq!(overlay.selected, 0);
    }

    /// the same invariant one level up, where the panes read from: a cursor in a pane has to be
    /// on a row that is drawn, in every pane, after any move
    #[test]
    fn the_cursor_in_every_pane_stays_inside_its_list() {
        for pane in [Pane::Guilds, Pane::Channels, Pane::Messages, Pane::Members] {
            let mut app = App::new(crate::Theme::default());
            app.snapshot = crate::app::mock_snapshot();
            app.enter_main();
            app.focus = pane;
            let index = |app: &App| match pane {
                Pane::Guilds => app.guild_index,
                Pane::Channels => app.channel_index,
                Pane::Messages => app.message_index,
                Pane::Members => app.member_index,
            };
            let len = |app: &App| match pane {
                Pane::Guilds => app.snapshot.guilds.len(),
                Pane::Channels => app.snapshot.channels.len(),
                Pane::Messages => app.snapshot.messages.len(),
                Pane::Members => app.snapshot.members.len(),
            };
            // a folded category hides the rows inside it and the keys step over them after the
            // clamp, so what is checked is where the cursor ended up rather than the clamp. that
            // is the whole point of this test: "the clamp ran" is what a reader will assume it
            // asserts, and it is not what it asserts
            for delta in [1isize, 1, 1, 1, 1, -1, -1, -7, 7, 0, 40, -40] {
                app.move_selection(delta);
                assert!(
                    len(&app) == 0 || index(&app) < len(&app),
                    "{pane:?} after {delta}: {} of {}",
                    index(&app),
                    len(&app)
                );
            }
            // and the same walk with nothing in the list at all
            match pane {
                Pane::Guilds => app.snapshot.guilds.clear(),
                Pane::Channels => app.snapshot.channels.clear(),
                Pane::Messages => app.snapshot.messages.clear(),
                Pane::Members => app.snapshot.members.clear(),
            }
            for delta in [1isize, -1, 5] {
                app.move_selection(delta);
                assert!(len(&app) == 0 || index(&app) < len(&app), "{pane:?} on an empty list");
            }
        }
    }
}
