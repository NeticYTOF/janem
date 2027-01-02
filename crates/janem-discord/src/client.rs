//! The client: one place that ties the gateway, the rest client and the cache
//! together, and the only thing the interface is allowed to hold.
//!
//! [`Client::spawn`] returns a [`Handle`] and an event receiver immediately.
//! Commands go in through the handle, every state change comes back as a
//! [`ClientEvent`], and the cache is readable through [`CacheView`] for anything
//! that is not a change.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, watch};

use crate::config::Config;
use crate::error::Error;
use crate::gateway::{self, GatewaySignal};
use crate::ids::{ChannelId, GuildId, MessageId, UserId};
use crate::model::{Channel, Guild, Message, User};
use crate::rest::Rest;
use crate::state::{Cache, CacheView, GuildSummary, Page};
use crate::store::Store;

/// what time it is, in seconds since 1970
///
/// a timeout is chosen as a duration and sent as an instant, and this is the only place in the
/// client that has to know the difference. the rest client is given the instant and does not
/// read a clock of its own, so the moment a request carries is the moment the command was taken
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// how long a connection has to be failing before it is offline rather than reconnecting. under
/// this a lid or a tunnel is still "reconnecting" and the words would be wrong; over it a person
/// has already started wondering, and the sentence they need is a different one
const OFFLINE_AFTER: Duration = Duration::from_secs(300);

/// where the connection stands. the interface draws this and never decides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    /// the first socket is being opened
    Connecting,
    /// identified and receiving events
    Ready,
    /// the socket dropped and we are retrying; `resumable` says whether the
    /// session will be picked back up or a fresh identify is coming
    Reconnecting {
        /// will the next attempt resume the same session
        resumable: bool,
    },
    /// stopped, and why
    Offline {
        /// reason for the status line
        reason: String,
    },
    /// the token is dead
    AuthFailed {
        /// reason for the login screen
        reason: String,
    },
}

/// everything the interface can ask the backend to do
#[derive(Debug)]
pub enum Command {
    /// what another program says it is doing, or that it stopped
    Playing(Option<Value>),
    /// a question whose answer is a list
    Ask { nonce: String, ask: crate::Ask },
    /// what this account is called in one server
    Nickname { nonce: String, guild_id: GuildId, nick: String },
    /// change the pronouns this server shows on your profile in it
    GuildPronouns { nonce: String, guild_id: GuildId, pronouns: String },
    /// the private note on somebody
    Note { nonce: String, user_id: crate::ids::UserId, note: String },
    /// a message read aloud
    Aloud { nonce: String, channel_id: ChannelId, content: String },
    /// something done to a server, a channel or a thread
    Chore { nonce: String, chore: crate::Chore },
    /// post a message
    SendMessage {
        /// correlation id, echoed back on the result
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// what
        content: String,
        /// reply to this message, when set
        reply_to: Option<MessageId>,
    },
    /// edit one of your own messages
    EditMessage {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
        /// new body
        content: String,
    },
    /// delete one of your own messages
    DeleteMessage {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
    },
    /// take somebody out of a guild
    KickMember {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// who
        user_id: UserId,
    },
    /// ban somebody from a guild
    BanMember {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// who
        user_id: UserId,
        /// why, for the audit log
        reason: Option<String>,
    },
    /// lift a ban
    UnbanMember {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// who
        user_id: UserId,
    },
    /// ask who is banned from a guild
    ListBans {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
    },
    /// ask what webhooks a channel or a guild has
    Webhooks {
        /// correlation id
        nonce: String,
        /// the channel whose webhooks are wanted, or none for the whole guild
        channel_id: Option<ChannelId>,
        /// the guild, when the whole server's are wanted
        guild_id: Option<GuildId>,
    },
    /// ask what a server shows somebody who has just joined
    WelcomeScreen {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
    },
    /// change what a server shows somebody who has just joined
    EditWelcomeScreen {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::WelcomeScreenEdit,
    },
    /// ask what invites a channel has made
    Invites {
        /// correlation id
        nonce: String,
        /// which channel
        channel_id: ChannelId,
    },
    /// take an invite back
    RevokeInvite {
        /// correlation id
        nonce: String,
        /// the code, or a link to it, as it was pasted
        code: String,
    },
    /// ask what a server has scheduled
    ScheduledEvents {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
    },
    /// schedule an event somewhere named in words
    ScheduledEventCreate {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// what it is called
        name: String,
        /// what it is for
        description: Option<String>,
        /// when it starts, as an iso timestamp
        start: String,
        /// when it ends, when it has an end
        end: Option<String>,
        /// where it is
        location: String,
    },
    /// change a scheduled event
    ScheduledEventEdit {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// which event
        event: String,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::ScheduledEventEdit,
    },
    /// remove a scheduled event
    ScheduledEventDelete {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// which event
        event: String,
    },
    /// set or clear this account's custom status
    CustomStatus {
        /// correlation id
        nonce: String,
        /// what it says, when it says anything
        text: Option<String>,
        /// an emoji to put beside it
        emoji: Option<String>,
        /// when it goes away by itself, as an iso timestamp
        expires_at: Option<String>,
    },
    /// forward a message into another channel
    ForwardMessage {
        /// correlation id
        nonce: String,
        /// where it goes
        channel_id: ChannelId,
        /// which message
        message_id: MessageId,
        /// the channel it is in now, which a forward may differ from
        from: ChannelId,
    },
    /// send a poll into a channel
    SendPoll {
        /// correlation id
        nonce: String,
        /// where it goes
        channel_id: ChannelId,
        /// what is being asked
        question: String,
        /// the choices, two to ten of them
        answers: Vec<String>,
        /// how long it stays open, in hours
        hours: u32,
        /// whether a person may pick more than one
        multiselect: bool,
    },
    /// ask which boosts this account has, and which are spent
    BoostSlots {
        /// correlation id
        nonce: String,
    },
    /// spend one boost on a server
    Boost {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// which of the account's slots
        slot: String,
    },
    /// ask what an invite leads to, before joining it
    InvitePreview {
        /// correlation id
        nonce: String,
        /// a link or a bare code, as it was pasted
        code: String,
    },
    /// join the server an invite leads to
    AcceptInvite {
        /// correlation id
        nonce: String,
        /// a link or a bare code, as it was pasted
        code: String,
    },
    /// make a sticker in a guild
    StickerCreate {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// what it is called
        name: String,
        /// what it is for
        description: String,
        /// the words it is found by, comma separated
        tags: String,
        /// the picture, which has to be on disk because it goes up as a file
        picture: std::path::PathBuf,
    },
    /// change a sticker
    StickerEdit {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which sticker
        sticker: String,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::StickerEdit,
    },
    /// remove a sticker
    StickerDelete {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which sticker
        sticker: String,
    },
    /// make an emoji in a guild
    EmojiCreate {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// what it is called
        name: String,
        /// the picture, as a data uri
        image: String,
        /// the only roles that may use it, or none for everybody
        roles: Option<Vec<crate::ids::RoleId>>,
    },
    /// change an emoji
    EmojiEdit {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which emoji
        emoji: crate::ids::EmojiId,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::EmojiEdit,
    },
    /// remove an emoji
    EmojiDelete {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which emoji
        emoji: crate::ids::EmojiId,
    },
    /// make a webhook in a channel, and hand back the url that carries its token
    WebhookCreate {
        /// correlation id
        nonce: String,
        /// the channel it posts into
        channel_id: ChannelId,
        /// what it posts as
        name: String,
        /// its picture, as a data uri, when it has one
        avatar: Option<String>,
    },
    /// change a webhook
    EditWebhook {
        /// correlation id
        nonce: String,
        /// which webhook
        webhook: u64,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::WebhookEdit,
    },
    /// remove a webhook
    DeleteWebhook {
        /// correlation id
        nonce: String,
        /// which webhook
        webhook: u64,
    },
    /// ask what auto-moderation rules a guild has
    AutoModRules {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
    },
    /// make an auto-moderation rule, or change one
    AutoModRule {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which rule, or none to make a new one
        rule: Option<u64>,
        /// the trigger type, which only a new rule has
        trigger_type: Option<u8>,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::AutoModRuleEdit,
    },
    /// remove an auto-moderation rule
    DeleteAutoModRule {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which rule
        rule: u64,
    },
    /// ask what has been done in a guild
    AuditLog {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// the entry to read back from, or none for the newest page
        before: Option<u64>,
    },
    /// change the server itself
    EditGuild {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::GuildEdit,
    },
    /// make a channel, or change one
    ChannelEdit {
        /// correlation id
        nonce: String,
        /// which guild, when making one
        guild_id: Option<GuildId>,
        /// which channel, when changing one
        channel_id: Option<ChannelId>,
        /// the type, which only a new channel has
        kind: Option<u8>,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::ChannelEdit,
    },
    /// set what a role or a person may do in one channel
    SetPermission {
        /// correlation id
        nonce: String,
        /// which channel
        channel_id: ChannelId,
        /// the role or the person the overwrite is for
        overwrite: u64,
        /// 0 for a role, 1 for a person
        kind: u8,
        /// what it allows, whole
        allow: String,
        /// what it denies, whole
        deny: String,
    },
    /// take an overwrite off a channel
    ClearPermission {
        /// correlation id
        nonce: String,
        /// which channel
        channel_id: ChannelId,
        /// the role or the person
        overwrite: u64,
    },
    /// move channels about in their categories
    ReorderChannels {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// each channel's id and where it goes. the ids are numbers because a command is
        /// printed when it goes wrong and the id newtypes are not
        positions: Vec<(u64, i32)>,
    },
    /// remove a channel
    DeleteChannel {
        /// correlation id
        nonce: String,
        /// which
        channel_id: ChannelId,
    },
    /// make a role, or change one
    RoleEdit {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which role, or none to make a new one
        role_id: Option<crate::ids::RoleId>,
        /// what to set. a field left out is a field left alone
        edit: crate::rest::RoleEdit,
    },
    /// remove a role
    DeleteRole {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// which role
        role_id: crate::ids::RoleId,
    },
    /// put a role on somebody, or take it off
    MemberRole {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// who
        user_id: UserId,
        /// which role
        role_id: crate::ids::RoleId,
        /// on, or off
        on: bool,
    },
    /// ask what roles a guild has
    ListRoles {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
    },
    /// time somebody out for a while, or lift it
    TimeOutMember {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// who
        user_id: UserId,
        /// how long from now, in seconds. none lifts the timeout
        seconds: Option<u64>,
        /// why, for the audit log
        reason: Option<String>,
    },
    /// react with a unicode glyph or a `name:id` custom emoji
    AddReaction {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
        /// the emoji
        emoji: String,
    },
    /// react with a super reaction, which discord calls a burst. unlike an ordinary reaction
    /// this never takes one back: it is asked for on purpose
    BurstReaction {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
        /// the emoji
        emoji: String,
    },
    /// take your reaction back
    RemoveReaction {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
        /// the emoji
        emoji: String,
    },
    /// mark a whole guild read
    AckGuild {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
    },
    /// start a thread on a message
    CreateThread {
        /// correlation id
        nonce: String,
        /// where the message is
        channel_id: ChannelId,
        /// which message
        message_id: MessageId,
        /// what to call it
        name: String,
    },
    /// save the rail's folders, in the order they should appear
    SetGuildFolders {
        /// correlation id
        nonce: String,
        /// the whole list, because discord replaces it rather than patching one folder
        folders: Vec<crate::model::GuildFolder>,
    },
    /// change the pronouns on this account's profile, empty to clear them
    EditPronouns { nonce: String, pronouns: String },
    /// ask for this account's own profile, which is the only place the bio comes from,
    /// and for the profile the server being read shows, when there is one
    OwnProfile {
        /// correlation id
        nonce: String,
        /// the server whose own pronouns to ask for as well
        guild: Option<String>,
    },
    /// change the bio on this account's profile
    EditBio {
        /// correlation id
        nonce: String,
        /// what the profile should say, empty to clear it
        bio: String,
    },
    /// change the picture on this account's profile
    EditAvatar {
        /// correlation id
        nonce: String,
        /// the picture as a data uri, the shape discord takes
        data_uri: String,
    },
    /// change the name discord shows for this account
    EditDisplayName {
        /// correlation id
        nonce: String,
        /// the name to carry from now on
        name: String,
    },
    /// rename a thread, or archive it so it leaves the active list
    EditThread {
        /// correlation id
        nonce: String,
        /// which thread
        channel_id: ChannelId,
        /// the name it should carry, when it is being renamed
        name: Option<String>,
        /// whether it should be archived, when that is what is being changed
        archived: Option<bool>,
    },
    /// open the dm with someone and hand back the refreshed dm list
    OpenDirectMessage {
        /// correlation id
        nonce: String,
        /// who to talk to
        user_id: crate::ids::UserId,
    },
    /// send files, with the message text that goes with them
    SendAttachment {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// the files on this machine, in the order they were picked
        paths: Vec<String>,
        /// the text to send with them
        content: String,
        /// the message this answers, when it is a reply
        reply_to: Option<MessageId>,
    },
    /// open a group dm with a set of people
    CreateGroupDm {
        /// correlation id
        nonce: String,
        /// who is in it, as their user ids
        users: Vec<crate::ids::UserId>,
    },
    /// ask for the direct message list
    FetchDirectMessages {
        /// correlation id
        nonce: String,
    },
    /// ask for the channel's pinned messages
    FetchPins {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
    },
    /// ask what a forum post's first message carries, so a tile can show its picture
    ///
    /// a thread's starter message is not in the cache: it is the one message a forum
    /// tile needs and the only way to ask for it is from the beginning of the thread
    FetchPostPreview {
        /// correlation id
        nonce: String,
        /// the post's thread, which is a channel
        channel_id: ChannelId,
    },
    /// pull a face or an emoji down to the local cache, by where discord keeps it
    FetchSmall {
        /// the address
        url: String,
    },
    /// pull one attachment down to the local cache
    FetchAttachment {
        /// correlation id
        nonce: String,
        /// the message it belongs to, so the interface can put it in the right row
        message_id: MessageId,
        /// where the cdn has it
        url: String,
        /// the name to save it under
        filename: String,
        /// somebody asked to have it, and it is not only there to be drawn
        keep: bool,
    },
    /// page through a channel, backwards or forwards
    FetchHistory {
        /// where
        channel_id: ChannelId,
        /// page before this message, or from the newest when empty
        before: Option<MessageId>,
        /// page after this message instead, which is how a thread's first message is
        /// asked for: zero means from the beginning
        after: Option<MessageId>,
        /// how many, 1 to 100
        limit: u8,
    },
    /// fetch the page around one message, so a jump to an old one has company
    JumpToMessage {
        /// where
        channel_id: ChannelId,
        /// the message to put in the middle of the page
        message_id: MessageId,
        /// how many either side, 1 to 100
        limit: u8,
    },
    /// the threads of a guild that are still active
    FetchThreads {
        /// the command's correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
    },
    /// load a guild's members
    FetchMembers {
        /// which guild
        guild_id: GuildId,
        /// search string, when searching rather than listing
        query: Option<String>,
        /// the last member of the page before this one
        after: Option<crate::ids::UserId>,
        /// how many to ask for, 1 to 1000
        limit: u16,
    },
    /// mark a channel read up to a message
    AckMessage {
        /// where
        channel_id: ChannelId,
        /// up to here
        message_id: MessageId,
    },
    /// show a typing indicator
    Typing {
        /// where
        channel_id: ChannelId,
    },
    /// pin a message in a channel, or unpin it
    PinMessage {
        /// correlation id
        nonce: String,
        /// where the message is
        channel_id: ChannelId,
        /// which message
        message_id: MessageId,
        /// true to pin, false to unpin
        pinned: bool,
    },
    /// the stickers this guild and discord's own packs offer
    FetchStickers {
        /// which guild, or none when no server is open
        guild_id: Option<GuildId>,
    },
    /// send one sticker into a channel
    SendSticker {
        /// correlation id
        nonce: String,
        /// where it goes
        channel_id: ChannelId,
        /// which sticker
        sticker_id: String,
    },
    /// search the messages janem already has in a channel
    Search {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// what to look for, with an optional `from:` filter
        query: String,
        /// how many results at most
        limit: u8,
    },
    /// mute or unmute one person in the call, on this machine only
    MutePerson {
        /// who
        user_id: String,
        /// silence them or let them back
        muted: bool,
    },
    /// turn one person up or down by ten percent, on this machine only
    PersonVolume {
        /// who
        user_id: String,
        /// up when true
        louder: bool,
    },
    /// open or shut the microphone without leaving the call, which is what push to
    /// talk and a mute key both need
    Talking {
        /// true to send sound, false to send silence
        on: bool,
        /// whether it is open only for as long as a key is held
        held: bool,
    },
    /// take the room out of the microphone before it is encoded, or stop
    NoiseSuppression {
        /// true to filter
        on: bool,
    },
    /// deafen or undeafen yourself in the call that is going on
    SetDeaf {
        /// correlation id
        nonce: String,
        /// true to be deafened
        on: bool,
    },
    /// join a voice channel, or leave with no channel
    JoinVoice {
        /// which server
        guild_id: Option<GuildId>,
        /// which channel, or none to leave
        channel_id: Option<ChannelId>,
        /// keep the microphone shut
        self_mute: bool,
        /// keep the speakers shut
        self_deaf: bool,
        /// ring the others once the call is there, which is what calling somebody is
        ring: bool,
    },
    /// share the screen in the voice channel we are already in, or stop sharing
    ShareScreen {
        /// true to start, false to stop
        on: bool,
    },
    /// watch what somebody in the same call is sharing, or stop watching
    WatchShare {
        /// whose, or none to stop
        user: Option<UserId>,
    },
    /// send the camera into the voice channel we are already in, or stop
    Camera {
        /// true to start, false to stop
        on: bool,
    },
    /// ask for a forum's posts
    FetchForumPosts {
        /// correlation id
        nonce: String,
        /// which forum
        channel_id: ChannelId,
        /// where the ones that are there end, for the ones after them
        before: Option<String>,
    },
    /// ask a server what it asks people when they join
    FetchOnboarding {
        /// correlation id
        nonce: String,
        /// which server
        guild: GuildId,
    },
    /// start a post in a forum
    CreateForumPost {
        /// correlation id
        nonce: String,
        /// which forum
        channel_id: ChannelId,
        /// the title, which is also the post's name in the list
        title: String,
        /// the first message
        body: String,
        /// the forum's tags the post carries, by id
        tags: Vec<String>,
    },
    /// vote for one answer of a poll
    VotePoll {
        /// correlation id
        nonce: String,
        /// where the poll is
        channel_id: ChannelId,
        /// which message carries it
        message_id: MessageId,
        /// which answer, by the id the message gave
        answer: u32,
    },
    /// ask which slash commands a channel offers
    FetchCommands {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
    },
    /// ask the app behind a command what the word being typed could be
    CompleteCommand {
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
        /// the command's name, without the slash
        name: String,
        /// and its id, because two apps can have one by the same name. empty when it is not known
        id: String,
        /// what was typed after it, the word being typed last
        args: Vec<String>,
        /// the line it is about, which comes back with the answer
        line: String,
    },
    /// run a slash command, with the words that were typed after its name
    RunCommand {
        /// correlation id
        nonce: String,
        /// where
        channel_id: ChannelId,
        /// which server, when the channel is in one
        guild_id: Option<GuildId>,
        /// the command's name, without the slash
        name: String,
        /// and its id, because two apps can have one by the same name. empty when it is not known
        id: String,
        /// what was typed after it
        args: Vec<String>,
    },
    /// ask for the categories the gif picker's strip offers
    FetchGifCategories,
    /// ask for gifs for what was typed, or what is trending when it is empty
    SearchGifs {
        /// correlation id
        nonce: String,
        /// what to look for
        query: String,
    },
    /// set what janem appears as. this goes over the gateway socket, not the rest
    /// api, so it is carried rather than requested
    SetPresence {
        /// online, idle, dnd or invisible
        status: String,
        /// the line under the name, when there is one
        activity: Option<String>,
    },
    /// make an invite to a channel, and hand back its code
    CreateInvite {
        /// correlation id
        nonce: String,
        /// which channel
        channel_id: ChannelId,
    },
    /// stop everything
    Shutdown,
}

/// everything the backend tells the interface
#[derive(Debug)]
pub enum ClientEvent {
    /// the answer to a question, ready to be listed
    Answer { rows: Vec<crate::Row> },
    /// a code that lets somebody into a channel, made just now
    Invite {
        /// correlation id
        nonce: String,
        /// the code, which is what goes after `discord.gg/`
        code: String,
    },
    /// the webhooks a channel or a guild has
    Webhooks {
        /// correlation id
        nonce: String,
        /// as discord keeps them
        webhooks: Vec<crate::model::Webhook>,
    },
    /// what a server shows somebody who has just joined, as it now is
    WelcomeScreen {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// as discord answered
        screen: crate::model::WelcomeScreen,
    },
    /// the invites a channel has made
    Invites {
        /// correlation id
        nonce: String,
        /// which channel
        channel_id: ChannelId,
        /// as discord keeps them
        invites: Vec<crate::model::Invite>,
    },
    /// what a server has scheduled
    ScheduledEvents {
        /// correlation id
        nonce: String,
        /// which server
        guild_id: GuildId,
        /// as discord keeps them
        events: Vec<crate::model::ScheduledEvent>,
    },
    /// a scheduled event was made or changed, and this is what it is now
    ScheduledEventChanged {
        /// correlation id
        nonce: String,
        /// as discord answered
        event: crate::model::ScheduledEvent,
    },
    /// the boosts this account has
    BoostSlots {
        /// correlation id
        nonce: String,
        /// as discord keeps them, spent and free
        slots: Vec<crate::model::BoostSlot>,
    },
    /// what an invite leads to
    InvitePreview {
        /// correlation id
        nonce: String,
        /// as discord answered
        invite: crate::model::Invite,
    },
    /// a sticker was made or changed, and this is what it is now. the gateway does not tell
    /// this crate about sticker changes - GUILD_STICKERS_UPDATE is not handled - so the answer
    /// is where the screen learns. when that event is handled this can shrink to CommandOk
    StickerChanged {
        /// correlation id
        nonce: String,
        /// as discord answered
        sticker: crate::model::Sticker,
    },
    /// a webhook was made, and this is the url that makes it work. the url is the credential:
    /// it prints as a word, it is not written down, and it is dropped once it is on the
    /// clipboard
    WebhookUrl {
        /// correlation id
        nonce: String,
        /// the webhook itself, without its token
        webhook: crate::model::Webhook,
        /// the url that posts as it, and the only copy of the token there is
        url: crate::secret::SecretUrl,
    },
    /// a webhook was changed, and this is what it is now
    WebhookChanged {
        /// correlation id
        nonce: String,
        /// as discord answered
        webhook: crate::model::Webhook,
    },
    /// the auto-moderation rules a guild has
    AutoModRules {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// as discord keeps them
        rules: Vec<crate::model::AutoModRule>,
    },
    /// an auto-moderation rule was made or changed, and this is what it is now
    AutoModRuleChanged {
        /// correlation id
        nonce: String,
        /// as discord answered
        rule: crate::model::AutoModRule,
    },
    /// a page of a guild's audit log
    AuditLog {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// what happened, and who the people in it are
        page: crate::model::AuditPage,
    },
    /// a channel was made or changed, and this is what it is now
    ChannelChanged {
        /// correlation id
        nonce: String,
        /// as discord answered, which is what the channel is now
        channel: crate::model::Channel,
    },
    /// a role was made or changed, and this is what it is now
    RoleChanged {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// as discord answered, which is what the role is now
        role: crate::model::Role,
    },
    /// the roles a guild has, highest first
    Roles {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// highest first, as discord keeps them
        roles: Vec<crate::model::Role>,
    },
    /// who is banned from a guild, and why
    Bans {
        /// correlation id
        nonce: String,
        /// which guild
        guild_id: GuildId,
        /// everybody on the list
        bans: Vec<crate::model::Ban>,
    },
    /// the connection state changed
    Connection(ConnectionState),
    /// the account's own profile arrived: the bio is only there, so it is asked for once the
    /// connection is up and the card can say what it is
    OwnProfile {
        /// what the profile says, when it says anything
        bio: Option<String>,
        /// and what it says about the person, which is a field of its own
        pronouns: Option<String>,
    },
    /// what one server shows for you, which is the only place its own pronouns come from
    OwnGuildProfile {
        /// which server answered
        guild: String,
        /// what it shows, when it shows anything
        pronouns: Option<String>,
    },
    /// who is talking right now, from the sound that is actually arriving rather than
    /// from the flag anyone sends about themselves
    VoiceSpeaking {
        /// who
        user_ids: Vec<String>,
    },
    /// a share or a camera ended by itself or could not begin. the call goes on
    ShareEnded {
        /// why, in words
        reason: String,
    },
    /// a call between people began, changed or ended
    Call {
        /// the conversation it is in
        channel_id: ChannelId,
        /// whether it is ringing this account
        ringing: bool,
    },
    /// a thread was made, changed or archived, so the server's list of active threads is
    /// out of date. the thread itself is already in the cache, which is why the marker on
    /// a channel can move without waiting for that list
    ThreadsChanged(crate::GuildId),
    /// a pin or an unpin in one channel. discord sends this and nothing else for it, so
    /// it is the only honest signal that a pin list on screen has gone stale
    PinsChanged(ChannelId),
    /// a picture from a share being watched, already reduced to brightness blocks
    Share {
        /// who is sharing, when the call knows which person that ssrc belongs to
        user_id: Option<String>,
        /// blocks across
        columns: usize,
        /// blocks down
        rows: usize,
        /// brightness per block, zero to a hundred
        blocks: Vec<Vec<u8>>,
        /// it is the share that was asked for, and not a camera in the call
        watched: bool,
    },
    /// a share being watched stands still for now, or goes on again
    WatchPaused {
        /// true while it stands still
        paused: bool,
    },
    /// a share being watched is over, or could not be watched. the call goes on
    WatchEnded {
        /// why, in words, when there is something to say
        reason: Option<String>,
    },
    /// who is sitting in a voice channel, so the interface can show them and offer to
    /// turn each of them down
    VoiceMembers {
        /// the channel
        channel_id: String,
        /// everyone in it
        members: Vec<crate::voice::VoiceMember>,
    },
    /// the first ready: who we are and which guilds exist
    Ready {
        /// the signed-in account
        user: User,
        /// one entry per guild
        guilds: Vec<GuildSummary>,
    },
    /// a guild appeared
    GuildAdded(Box<Guild>),
    /// a guild changed
    GuildUpdated(GuildId),
    /// a guild disappeared
    GuildRemoved(GuildId),
    /// a guild's channels changed
    ChannelsUpdated(GuildId),
    /// a message was taken off the list of recent mentions, here or on another client
    MentionForgotten(MessageId),
    /// somebody asked to be friends
    FriendRequest {
        /// what they are called
        name: String,
    },
    /// something small in the cache moved: somebody joined a call or a server, or a mute or a
    /// friend changed. it is worth drawing, and not worth hurrying for
    Moved,
    /// a message arrived
    MessageCreated {
        /// where
        channel_id: ChannelId,
        /// the message
        message: Box<Message>,
    },
    /// a message changed
    MessageUpdated {
        /// where
        channel_id: ChannelId,
        /// the message
        message: Box<Message>,
    },
    /// a message was deleted
    MessageDeleted {
        /// where
        channel_id: ChannelId,
        /// which
        message_id: MessageId,
    },
    /// messages were deleted at once, which is what a purge does
    MessagesDeleted {
        /// where
        channel_id: ChannelId,
        /// which ones, in the order discord named them
        message_ids: Vec<MessageId>,
    },
    /// a whole guild was marked read
    GuildAcked {
        /// which one
        guild_id: GuildId,
    },
    /// the account's rail folders, read once the socket is up
    UserSettings {
        /// the folders in the order the rail draws them
        folders: Vec<crate::model::GuildFolder>,
    },
    /// a thread was created, and here it is
    Threads {
        /// the command's correlation id
        nonce: String,
        /// which guild they belong to
        guild_id: GuildId,
        /// the threads themselves, which are channels with a parent
        threads: Vec<Channel>,
    },
    ThreadCreated {
        /// the thread's own channel id
        thread_id: ChannelId,
        /// what it is called
        name: String,
        /// the channel it hangs off
        parent_id: ChannelId,
    },
    /// a page of members arrived and is in the cache
    MembersFetched {
        /// which guild
        guild_id: GuildId,
        /// how many came back, so the interface can tell whether there are more
        count: usize,
    },
    /// the direct message list arrived
    DirectMessages {
        /// one entry per open dm or group
        channels: Vec<Box<crate::model::Channel>>,
    },
    /// the channel's pins
    Pins {
        /// where
        channel_id: ChannelId,
        /// the pinned messages, newest first
        messages: Vec<Box<crate::model::Message>>,
    },
    /// an attachment arrived and is on disk
    AttachmentReady {
        /// which message it belongs to
        message_id: MessageId,
        /// where it was fetched from, because a message can have more than one
        url: String,
        /// the local path, ready to draw
        path: String,
    },
    /// a file that is being kept has come a little further
    AttachmentProgress {
        /// the name the file is known by, which is the row that shows it
        filename: String,
        /// how many bytes are here now
        got: u64,
        /// how many there will be, when the server said
        total: Option<u64>,
    },
    /// a face or an emoji is on disk, or is not to be had
    SmallReady {
        /// the address it was asked for by
        url: String,
        /// the local path, or nothing
        path: Option<String>,
    },
    /// an attachment could not be fetched
    AttachmentFailed {
        /// which message it belongs to
        message_id: MessageId,
        /// where it was to come from
        url: String,
        /// why, in words a person can read
        reason: String,
    },
    /// someone is typing
    TypingStarted {
        /// where
        channel_id: ChannelId,
        /// who
        user_id: UserId,
        /// their name
        name: String,
    },
    /// a presence changed
    PresenceUpdated {
        /// guild, when it was a guild presence
        guild_id: Option<GuildId>,
        /// who
        user_id: UserId,
        /// online, idle, dnd or offline
        status: String,
    },
    /// a forum post's first message, reduced to what a tile needs
    PostPreview {
        /// the post it belongs to
        channel_id: ChannelId,
        /// the starter message
        message_id: MessageId,
        /// its first attachment, when it has one
        url: Option<String>,
        /// the name to save that attachment under
        filename: Option<String>,
        /// what the starter message said, so a post without a picture still reads as
        /// a post rather than an empty frame
        text: String,
    },
    /// a page of history arrived
    HistoryPage {
        /// where
        channel_id: ChannelId,
        /// oldest first
        messages: Vec<Message>,
        /// is there more before these
        more: bool,
        /// whether what this page holds starts at the beginning of the channel, when the page
        /// can say. `Some(false)` is a page read from a file that was cut back to its newest end,
        /// so the oldest message in it is not the first thing said there; `None` is a page that
        /// came from the network, which knows nothing about the top
        begins_here: Option<bool>,
    },
    /// the page around a message was asked for, and this is over
    Jumped {
        /// where
        channel_id: ChannelId,
        /// the message
        message_id: MessageId,
        /// whether the page came
        read: bool,
    },
    /// a channel was marked read
    ReadStateUpdated {
        /// where
        channel_id: ChannelId,
        /// up to here
        last_message_id: Option<MessageId>,
        /// mentions left, usually zero
        mention_count: u32,
    },
    /// a command finished
    CommandOk {
        /// the command's correlation id
        nonce: String,
        /// the message it produced, when it made one
        message: Option<Box<Message>>,
    },
    /// a command failed
    CommandFailed {
        /// the command's correlation id, empty for commands that had none
        nonce: String,
        /// what went wrong
        error: Error,
    },
    /// a bucket is empty; the interface may show a warn marker
    RateLimited {
        /// how long
        retry_after: Duration,
    },
    /// heartbeat round trip
    Latency(Duration),
    /// where the voice connection is, and the words for it
    Voice {
        /// what it is doing
        state: crate::voice::VoiceState,
    },
    /// this account's status was changed in another client
    OwnStatus(String),
    /// a forum's posts, newest first
    ForumPosts {
        /// which forum
        channel_id: ChannelId,
        /// the posts
        posts: Vec<Box<crate::model::Channel>>,
        /// the tags the forum offers, so a post can say which of them it carries
        tags: Vec<crate::model::ForumTag>,
        /// true when the forum reads newest activity first
        by_activity: bool,
        /// where the ones that are over go on, when there are more of them
        older: Option<String>,
    },
    /// more of a forum's posts, which go under the ones that are there
    OlderPosts {
        /// which forum
        channel_id: ChannelId,
        /// the posts
        posts: Vec<Box<crate::model::Channel>>,
        /// where they go on, when there are more still
        older: Option<String>,
    },
    /// the slash commands a channel offers
    Commands {
        /// the channel they were asked for
        channel_id: ChannelId,
        /// what came back
        commands: Vec<crate::model::AppCommand>,
    },
    /// what an app offers for the word being typed in one of its commands
    Choices {
        /// the line that was asked about
        line: String,
        /// what can be put there, by name
        names: Vec<String>,
    },
    /// stickers for the picker
    Stickers {
        /// what came back, the guild's own first
        stickers: Vec<crate::model::Sticker>,
    },
    /// the gif picker's strip, with the gif that stands for each one
    GifCategories {
        /// what came back
        categories: Vec<crate::gifs::GifCategory>,
    },
    /// gifs for the picker
    Gifs {
        /// the search these answer
        nonce: String,
        /// what was asked for, empty for trending
        query: String,
        /// what came back
        gifs: Vec<crate::Gif>,
    },
    /// search results, newest first
    SearchResults {
        /// the command's correlation id
        nonce: String,
        /// where the search ran
        channel_id: ChannelId,
        /// what was searched for
        query: String,
        /// the messages that matched
        messages: Vec<Message>,
    },
    /// something went wrong that is not a connection change
    Error(Error),
}

/// what the interface holds. cheap to clone, safe to keep in a struct.
#[derive(Debug, Clone)]
pub struct Handle {
    commands: mpsc::Sender<Command>,
    cache: CacheView,
    shutdown: watch::Sender<bool>,
}

impl Handle {
    /// send a command. a closed channel means the backend has stopped.
    pub async fn send(&self, command: Command) -> Result<(), Error> {
        self.commands
            .send(command)
            .await
            .map_err(|_| Error::Internal("backend is not running".into()))
    }

    /// the cache, for reads
    pub fn cache(&self) -> &CacheView {
        &self.cache
    }

    /// stop the backend
    pub fn shutdown(&self) {
        let _ = self.shutdown.send(true);
    }
}

/// run a screen share until it is stopped: open the share socket, take one encoder and
/// one screen for the life of the share, and let the frame clock call them.
///
/// the clock waits for a frame rather than dropping one, so a slow encode makes the share
/// run at whatever this machine can manage instead of at the rate it asked for.
#[cfg(feature = "video")]
async fn share_screen(
    ticket: crate::voice::stream::StreamTicket,
    user_id: String,
    // the camera goes out the same way the screen does, on the same stream, so the
    // only thing that differs is where the picture comes from
    #[allow(unused_variables)] camera: bool,
) -> Result<(), crate::error::Error> {
    /// the size a share is sent at. a laptop screen scaled to this is readable at the
    /// other end and cheap enough to encode on a cpu.
    const WIDTH: u32 = 640;
    /// the height that goes with the width
    const HEIGHT: u32 = 360;
    /// how many frames a second the share asks for. a frame costs about a tenth of a
    /// second on this machine with the fast preset, so twelve is what it can hold
    const FPS: u32 = 12;
    /// the bitrate ceiling told to the server, in kbps
    const KBPS: u32 = 1000;

    let mut share =
        crate::voice::stream::connect(&ticket, &user_id, WIDTH, HEIGHT, FPS, KBPS).await?;
    let sender = share.share(FPS);
    let mut encoder = crate::voice::capture::Encoder::new()?;
    // held for the life of the share: dropping it would tell the clock to stop
    let (_stop, stop_rx) = tokio::sync::watch::channel(false);
    // the camera is opened once, for the life of the stream, and a machine with no
    // camera says so in words rather than sharing a black picture
    #[cfg(feature = "camera")]
    let mut device = if camera {
        Some(crate::voice::camera::Frames::open(0)?)
    } else {
        None
    };
    let source = move || {
        #[cfg(feature = "camera")]
        if let Some(device) = device.as_mut() {
            let frame = device.latest().ok_or_else(|| {
                crate::error::Error::Protocol("camera: it stopped sending pictures".into())
            })?;
            return encoder.encode(&frame);
        }
        let frame = crate::voice::capture::grab(0, WIDTH)?;
        encoder.encode(&frame)
    };
    tokio::select! {
        over = crate::voice::share::run(sender, source, FPS, stop_rx) => over,
        why = share.ended() => Err(why),
    }
}

/// the backend, before it is split into a handle and an event stream
/// what a joined call does with itself. with the audio feature it opens the
/// microphone and sends sound; without it the call simply stays up, which keeps the
/// state honest and the socket alive without pretending there is audio.
async fn join_call(
    call: crate::voice::VoiceConnection,
    // a build without the audio feature keeps the call open and uses none of these,
    // which is the honest state for a build that cannot carry sound
    #[allow(unused_variables)] microphone: Option<String>,
    #[allow(unused_variables)] speaker: Option<String>,
    #[allow(unused_variables)] events: mpsc::Sender<ClientEvent>,
    #[allow(unused_variables)] gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[allow(unused_variables)] noise: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), crate::error::Error> {
    #[cfg(feature = "audio")]
    {
        let output = crate::voice::audio::open_output(speaker.as_deref());
        let input = crate::voice::audio::open(microphone.as_deref());
        // one that is missing takes its own half of the call and not the other
        let (output, input, missing) = halves(output, input)?;
        if let Some(output) = &output {
            tracing::info!("voice: playing to {}", output.device_line());
        }
        if let Some(missing) = missing {
            let _ = events.send(ClientEvent::Error(missing)).await;
        }
        // the same socket carries sound both ways, so the listener gets a handle to
        // it rather than a second socket the server does not know about
        // leaving drops this where it stands, and the listener has to go with it, or the
        // call that was left is still playing under the next one
        let _listener = Ends(tokio::spawn(crate::voice::receive::run(
            call.socket_handle(),
            call.key_bytes(),
            output,
            call.dave.clone(),
            call.callers.clone(),
            events.clone(),
        )));
        crate::voice::sender::run(call, input, gate, noise).await
    }
    #[cfg(not(feature = "audio"))]
    {
        call.idle().await;
        Ok(())
    }
}

pub struct Client {
    /// the handle the interface keeps
    pub handle: Handle,
    /// the events the interface drains
    pub events: mpsc::Receiver<ClientEvent>,
}

impl Client {
    /// start the backend. nothing has connected when this returns.
    pub fn spawn(config: Config, token: String) -> Result<Self, Error> {
        let rest = Arc::new(Rest::with_base(token.clone(), &config.api_base)?);
        let cache = CacheView::new(Cache::keeping(config.messages_per_channel));
        let (command_tx, command_rx) = mpsc::channel(256);
        let (event_tx, event_rx) = mpsc::channel(2048);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (signal_tx, signal_rx) = mpsc::channel(4096);
        // what only the gateway socket can say. the status starts as whatever the
        // config asked for, so the first connection already shows the right thing
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let presence =
            gateway::presence_update(&config.presence.status, config.presence.activity.as_deref());
        // a client without a store still works: it keeps nothing and searches nothing. what it
        // must not do is work while saying nothing, because the person then finds out days later
        // that their history was never written. so the reason is said out loud here, once, and
        // the client carries on
        let store = match config.cache_path() {
            Ok(path) => match Store::open(path) {
                Ok(store) => Some(store),
                Err(error) => {
                    tracing::warn!(%error, "the store on disk would not open, so nothing will be kept or searched");
                    None
                }
            },
            Err(error) => {
                tracing::warn!(%error, "there is no path for the store on disk, so nothing will be kept or searched");
                None
            }
        };
        if let Some(store) = store.clone() {
            std::thread::spawn(move || store.trim_media(crate::store::MEDIA));
        }

        tokio::spawn(gateway::run(
            token,
            config.gateway_url.clone(),
            presence.clone(),
            signal_tx,
            shutdown_rx.clone(),
            outbound_rx,
        ));

        crate::translate::use_service(&config.translate);
        if config.rich_presence {
            crate::playing::start(Arc::clone(&rest), command_tx.clone());
        }

        tokio::spawn(run_loop(
            rest,
            cache.clone(),
            store,
            command_rx,
            signal_rx,
            event_tx,
            shutdown_rx,
            outbound_tx,
            presence,
            config.voice.clone(),
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        ));

        Ok(Self {
            handle: Handle { commands: command_tx, cache, shutdown: shutdown_tx },
            events: event_rx,
        })
    }
}

/// the commands of the place being read
#[derive(Default)]
struct OfferedHere {
    /// the server, or the conversation outside one
    place: u64,
    /// the channel the list was last wanted for
    channel: ChannelId,
    /// nothing until the list has come
    list: Option<Arc<Vec<crate::model::AppCommand>>>,
}

type Offered = Arc<std::sync::Mutex<OfferedHere>>;

/// keep a list that came, unless another place has been gone to since it was asked for
fn keep_offered(offered: &Offered, place: u64, list: Arc<Vec<crate::model::AppCommand>>) {
    let mut held = offered.lock().expect("commands lock poisoned");
    if held.place == place {
        held.list = Some(list);
    }
}

/// discord saying that a place has no commands for this account, rather than the question
/// or its answer being lost on the way
fn has_no_commands(error: &Error) -> bool {
    matches!(error, Error::Permission(_) | Error::Http { status: 400 | 403 | 404, .. })
}

/// the mute and deafen flags a deafen key press puts on the gateway
///
/// discord refuses a self-deafened state that is not self-muted as well, so deafening mutes
/// too. undeafening is not a mute though: it puts the microphone back to whatever it was,
/// which is why this is not simply `on` for both
fn deaf_flags(on: bool, muted: bool) -> (bool, bool) {
    (on || muted, on)
}

/// what a voice state update about this account means to the call that is on
///
/// the channel is asked about first, because that is what makes the two answers different: a
/// channel that changed is a move whatever the session did, and only a channel that stayed put
/// leaves the session to say whether the call went on somewhere else. discord's note that "you
/// cannot re-use the previous session during a channel change, even if the endpoint remains the
/// same" is what found this, but the order does not rest on what a move does to the session id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seat {
    /// the channel changed: a move, and the call follows
    Moved,
    /// the same channel with another session: the call went on somewhere else
    Taken,
    /// the same channel and the same session: nothing to do
    Same,
}

fn seat_change(open: bool, was_channel: &str, was_session: &str, channel: &str, session: &str) -> Seat {
    if !open {
        return Seat::Same;
    }
    if channel != was_channel {
        return Seat::Moved;
    }
    if session != was_session {
        return Seat::Taken;
    }
    Seat::Same
}

async fn run_loop(
    rest: Arc<Rest>,
    cache: CacheView,
    store: Option<Store>,
    mut commands: mpsc::Receiver<Command>,
    mut signals: mpsc::Receiver<GatewaySignal>,
    events: mpsc::Sender<ClientEvent>,
    mut shutdown: watch::Receiver<bool>,
    outbound: mpsc::UnboundedSender<Value>,
    mut presence: Value,
    voice_devices: crate::config::VoiceConfig,
    mic_open: Arc<std::sync::atomic::AtomicBool>,
) {
    let mut connected_once = false;
    // a second READY is a session that could not be picked up where it was left
    let mut begun = false;
    let mut playing: Option<Value> = None;
    // the slash commands of the server being read, or of the conversation outside one, so a
    // typed /name can be turned into the interaction discord wants without asking again
    let offered: Offered = Arc::default();
    let reading: Reading = Arc::default();
    // the last thing on its way to each place, for the next one there to wait for
    let mut saying: std::collections::HashMap<(ChannelId, &str), tokio::task::JoinHandle<()>> = Default::default();
    // the commands that were run and not heard of again, by the number each was sent with, so
    // that one that fails can be named
    let mut ran: Vec<(String, String)> = Vec::new();
    // the line an app was asked about last: what it was sent with, the command, and the line. and
    // what the apps offered, because a choice is shown by its name and sent as its value
    let mut asked: Option<(String, String, String)> = None;
    let mut heard: Vec<(String, crate::model::CommandChoice)> = Vec::new();
    // the two halves of a voice ticket arrive as separate dispatches, and the socket
    // opens once both are here
    let mut ticket = crate::voice::VoiceTicket::default();
    let mut voice_open = false;
    // the call that is on, and who was last said to be in it
    let mut in_call: (String, Vec<crate::voice::VoiceMember>) = Default::default();
    // the task that owns a joined call, so leaving can stop it instead of leaving a
    // socket and a microphone running behind an idle screen
    let mut voice_task: Option<tokio::task::JoinHandle<()>> = None;
    // which call that is, when it was begun, and how it tells that it is over: in words, and
    // whether the connection is all that went
    let mut call_number = 0u64;
    let mut call_begun = tokio::time::Instant::now();
    let (call_over, mut over) = mpsc::channel::<(u64, String, bool)>(4);
    // where it was joined and how, to come back the same way, and how often that was tried
    let mut seat: (Option<String>, bool, bool) = (None, false, false);
    let mut came_back = 0u8;
    // when a join that has not been answered yet should be given up on, so "asking to
    // join" cannot last for the rest of the session
    let mut join_deadline: Option<tokio::time::Instant> = None;
    // the conversation whose people are to be rung as soon as discord says its call is there
    let mut to_ring: Option<ChannelId> = None;
    // a screen share is its own connection, its own ticket and its own task
    let mut share_ticket = crate::voice::stream::StreamTicket::default();
    // and so is one being watched, by the key it goes under
    let mut watched = Watched::default();
    // a build without the video feature has nothing to put in these, so they are
    // allowed to sit unused rather than being hidden behind a cfg
    #[allow(unused_mut, unused_variables)]
    let mut share_task: Option<tokio::task::JoinHandle<()>> = None;
    #[allow(unused_mut, unused_variables)]
    let mut share_wanted = false;
    // whether the stream being started is the camera rather than the screen
    #[allow(unused_mut, unused_variables)]
    let mut camera_wanted = false;
    // the map of who is in the call, kept here too so a key press can reach it while
    // the call is up
    let mut callers_now: Option<crate::voice::CallersHandle> = None;
    // the microphone's gate, shared with the sender: shut means silence goes out
    // from outside, and it stays as it was put from one call to the next, as the screen says it does
    // shut with a key that is not held, which the others in the call are told
    let mut muted = false;
    // the room filter, shared with the sender the same way: a setting changed mid call
    // takes effect on the next block
    let noise_on = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    loop {
        // copied out before the select so the arm below can write to the deadline
        // itself without holding a borrow of it
        let join_due = join_deadline.unwrap_or_else(tokio::time::Instant::now);
        tokio::select! {
            // a join the gateway never answered is given up on rather than left saying
            // "asking to join" for ever
            _ = tokio::time::sleep_until(join_due), if join_deadline.is_some() => {
                join_deadline = None;
                // an answer that is late would put this account in a call nobody is in
                let _ = outbound.send(crate::voice::join(seat.0.as_deref(), None, false, false));
                ticket = crate::voice::VoiceTicket::default();
                hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                watched = Watched::default();
                let _ = events
                    .send(ClientEvent::Voice {
                        state: crate::voice::VoiceState::Closed(
                            "discord did not answer the join in 15s".to_owned(),
                        ),
                    })
                    .await;
            }
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    return;
                }
            }
            Some((number, why, lost)) = over.recv() => {
                // one that was left or moved since is not the call that is on
                if !voice_open || number != call_number {
                    continue;
                }
                let channel = std::mem::take(&mut ticket).channel_id;
                hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                if share_wanted {
                    stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                    let _ = events.send(ClientEvent::ShareEnded { reason: why.clone() }).await;
                }
                if !std::mem::take(&mut watched).key.is_empty() {
                    let _ = events.send(ClientEvent::WatchEnded { reason: None }).await;
                }
                // discord has this account sitting there still, and a join to where it sits is
                // not answered. one that was taken out may be on its way to another channel
                if why != crate::voice::why_closed(4014) {
                    let _ = outbound.send(crate::voice::join(seat.0.as_deref(), None, false, false));
                }
                if call_begun.elapsed() > std::time::Duration::from_secs(60) {
                    came_back = 0;
                }
                let state = if lost && came_back < 3 {
                    came_back += 1;
                    let (guild, mute, deaf) = &seat;
                    let _ = outbound.send(crate::voice::join(guild.as_deref(), Some(&channel), *mute || muted, *deaf));
                    join_deadline = Some(tokio::time::Instant::now() + crate::voice::JOIN_TIMEOUT);
                    crate::voice::VoiceState::Requesting
                } else {
                    crate::voice::VoiceState::Closed(why)
                };
                let _ = events.send(ClientEvent::Voice { state }).await;
            }

            Some(signal) = signals.recv() => {
                match signal {
                    GatewaySignal::Connected { .. } => {
                        let state = if connected_once {
                            ConnectionState::Reconnecting { resumable: true }
                        } else {
                            ConnectionState::Connecting
                        };
                        let _ = events.send(ClientEvent::Connection(state)).await;
                    }
                    GatewaySignal::Identified { .. } | GatewaySignal::Resumed { .. } => {
                        connected_once = true;
                        // the status goes with the connection, so a reconnect puts
                        // janem back to whatever it was set to
                        let _ = outbound.send(crate::playing::with(presence.clone(), playing.as_ref()));
                        let _ = events.send(ClientEvent::Connection(ConnectionState::Ready)).await;
                    }
                    GatewaySignal::Latency(duration) => {
                        let _ = events.send(ClientEvent::Latency(duration)).await;
                    }
                    GatewaySignal::Disconnected { reason, resumable, failing_for } => {
                        // a network that has been gone for a while is offline, not reconnecting:
                        // the words are different because what a person can do is different
                        let state = if failing_for >= OFFLINE_AFTER {
                            ConnectionState::Offline {
                                reason: format!("no answer from discord for {}s", failing_for.as_secs()),
                            }
                        } else {
                            ConnectionState::Reconnecting { resumable }
                        };
                        let _ = events.send(ClientEvent::Connection(state)).await;
                        tracing::info!(%reason, resumable, failing_for = ?failing_for, "gateway disconnected");
                    }
                    GatewaySignal::AuthFailed { reason } => {
                        let _ = events
                            .send(ClientEvent::Connection(ConnectionState::AuthFailed { reason }))
                            .await;
                        return;
                    }
                    GatewaySignal::Dispatch { name, body, .. } => {
                        // the two voice dispatches are the join's answer: a session
                        // id and then a server with a token. both are kept, and the
                        // socket opens once there is enough to open it with.
                        let me = cache.read(|cache| cache.me().map(|user| user.id.to_string()));
                        // a session that was begun again is in no call, and the old one took
                        // this account out of the one it was in
                        if name == "READY" && voice_open {
                            // the notice is how the call learns the gateway began again. it is not
                            // waited on, because the pump must not stall behind a call, but a drop
                            // is said out loud: a call that was not told looks connected with
                            // nothing behind it, which is the quiet this whole path is written to
                            // avoid
                            if call_over.try_send((call_number, "discord started over".to_owned(), true)).is_err() {
                                tracing::warn!("voice: the call was not told the gateway began again, its queue is full");
                            }
                        }
                        if name == "VOICE_STATE_UPDATE" {
                            let mine = body.get("user_id").and_then(|id| id.as_str()).map(str::to_owned);
                            if mine == me {
                                let said = |key: &str| {
                                    body.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
                                };
                                let channel = said("channel_id");
                                // leaving comes with a session like everything else, and with no
                                // channel. one that comes while a join is waited for is about the
                                // call before it
                                let session = crate::voice::session_from_state(&body).filter(|_| !channel.is_empty());
                                match session {
                                    // a channel that changed is a move, whatever the session did;
                                    // a channel that stayed put leaves the session to tell a call
                                    // taken up elsewhere from nothing happening at all
                                    Some(session) => match seat_change(
                                        voice_open,
                                        &ticket.channel_id,
                                        &ticket.session_id,
                                        &channel,
                                        &session,
                                    ) {
                                        Seat::Moved => {
                                            stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                                            hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                                            watched = Watched::default();
                                            ticket.session_id = session;
                                            ticket.guild_id = said("guild_id");
                                            ticket.channel_id = channel;
                                        }
                                        // the channel is where it was and the session is not: the
                                        // call went on somewhere else, which is where it is now
                                        Seat::Taken => {
                                            stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                                            ticket = crate::voice::VoiceTicket::default();
                                            hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                                            watched = Watched::default();
                                            let why = "the call was taken up somewhere else".to_owned();
                                            let state = crate::voice::VoiceState::Closed(why);
                                            let _ = events.send(ClientEvent::Voice { state }).await;
                                        }
                                        Seat::Same => {
                                            ticket.session_id = session;
                                            ticket.guild_id = said("guild_id");
                                            ticket.channel_id = channel;
                                        }
                                    },
                                    None if join_deadline.is_some() => {}
                                    None => {
                                        stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                                        ticket = crate::voice::VoiceTicket::default();
                                        hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                                        watched = Watched::default();
                                        let state = crate::voice::VoiceState::Idle;
                                        let _ = events.send(ClientEvent::Voice { state }).await;
                                    }
                                }
                            }
                        }
                        if name == "VOICE_SERVER_UPDATE"
                            && let Some((endpoint, token)) = crate::voice::server_from_update(&body)
                        {
                            // the call was moved to another machine, and goes on there
                            if voice_open && (&endpoint, &token) != (&ticket.endpoint, &ticket.token) {
                                hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                            }
                            ticket.endpoint = endpoint;
                            ticket.token = token;
                            if ticket.guild_id.is_empty() {
                                ticket.guild_id = body
                                    .get("guild_id")
                                    .and_then(|id| id.as_str())
                                    .unwrap_or_default()
                                    .to_owned();
                            }
                        }
                        // a share names itself with the stream key, so both answers are
                        // taken only when the key ends with our own id
                        if name == "STREAM_CREATE"
                            && let Some((key, server, channel)) = crate::voice::stream::from_create(&body)
                            && me.as_deref().map(|me| key.ends_with(&format!(":{me}"))).unwrap_or(false)
                        {
                            share_ticket.key = key;
                            share_ticket.server_id = server;
                            share_ticket.channel_id = channel;
                            share_ticket.session_id = ticket.session_id.clone();
                        }
                        if name == "STREAM_SERVER_UPDATE"
                            && let Some((key, endpoint, token)) =
                                crate::voice::stream::from_server_update(&body)
                            && me.as_deref().is_some_and(|me| key.ends_with(&format!(":{me}")))
                        {
                            share_ticket.key = key;
                            share_ticket.endpoint = endpoint;
                            share_ticket.token = token;
                            if share_ticket.session_id.is_empty() {
                                share_ticket.session_id = ticket.session_id.clone();
                            }
                        }
                        let stood = watched.paused;
                        let ended = watched.hears(&name, &body, &ticket.session_id);
                        if watched.paused != stood {
                            let _ = events.send(ClientEvent::WatchPaused { paused: watched.paused }).await;
                        }
                        if ended {
                            watched = Watched::default();
                            let reason = Some(crate::voice::stream::why_over(&body).to_owned());
                            let _ = events.send(ClientEvent::WatchEnded { reason }).await;
                        }
                        #[cfg(all(feature = "audio", feature = "video"))]
                        if watched.task.is_none() && watched.ticket.complete() {
                            let work = watch_share(
                                watched.ticket.clone(),
                                me.clone().unwrap_or_default(),
                                voice_devices.output.clone(),
                                events.clone(),
                            );
                            let report = events.clone();
                            watched.task = Some(Ends(tokio::spawn(async move {
                                let reason = work.await.err().map(|error| error.message().to_owned());
                                let _ = report.send(ClientEvent::WatchEnded { reason }).await;
                            })));
                        }
                        // discord is done with a share that nobody here stopped
                        if name == "STREAM_DELETE"
                            && share_wanted
                            && let Some(me) = &me
                            && body["stream_key"].as_str().is_some_and(|key| key.ends_with(&format!(":{me}")))
                        {
                            stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                            let _ = outbound.send(crate::voice::voice_state(&ticket.guild_id, &ticket.channel_id, muted, false));
                            let reason = crate::voice::stream::why_over(&body).to_owned();
                            let _ = events.send(ClientEvent::ShareEnded { reason }).await;
                        }
                        #[cfg(feature = "video")]
                        if share_wanted && share_task.is_none() && share_ticket.complete() {
                            let share = share_ticket.clone();
                            let user_id = me.clone().unwrap_or_default();
                            let report = events.clone();
                            let camera = camera_wanted;
                            share_task = Some(tokio::spawn(async move {
                                if let Err(error) = share_screen(share, user_id, camera).await {
                                    let reason = error.message().to_owned();
                                    let _ = report.send(ClientEvent::ShareEnded { reason }).await;
                                }
                            }));
                        }
                        if ticket.complete() && !voice_open {
                            voice_open = true;
                            // the answer arrived, so the join is no longer waiting on the
                            // gateway: the handshake has its own deadline from here
                            join_deadline = None;
                            let ticket = ticket.clone();
                            let user_id = me.clone().unwrap_or_default();
                            let speaking = events.clone();
                            call_number += 1;
                            call_begun = tokio::time::Instant::now();
                            let (report, number) = (call_over.clone(), call_number);
                            // the devices are cloned here because the task below owns
                            // everything it touches
                            let microphone = voice_devices.input.clone();
                            let speaker = voice_devices.output.clone();
                            let gate = mic_open.clone();
                            let noise = noise_on.clone();
                            // the sound side needs the same event channel, because who is
                            // talking is learned from the sound and not from a flag
                            let voice_events = speaking.clone();
                            let callers: crate::voice::CallersHandle = std::sync::Arc::new(
                                std::sync::Mutex::new(crate::voice::Callers::new()),
                            );
                            callers_now = Some(callers.clone());
                            voice_task = Some(tokio::spawn(async move {
                                let (tx, mut rx) = mpsc::channel(8);
                                let ended = async move {
                                    use crate::voice::VoiceState;
                                    while let Some(state) = rx.recv().await {
                                        match state {
                                            VoiceState::Closed(why) => return (why, false),
                                            VoiceState::Lost(why) => return (why, true),
                                            state => {
                                                let _ = speaking.send(ClientEvent::Voice { state }).await;
                                            }
                                        }
                                    }
                                    std::future::pending().await
                                };
                                tokio::pin!(ended);
                                let work = async move {
                                    let call = crate::voice::connect(&ticket, &user_id, tx, callers).await;
                                    let call = call.map_err(|error| (error.message(), false))?;
                                    let done = join_call(call, microphone, speaker, voice_events, gate, noise).await;
                                    done.map_err(|error| (error.message(), matches!(error, Error::Network(_))))
                                };
                                // a call whose socket has gone takes its microphone with it
                                let (why, lost) = tokio::select! {
                                    biased;
                                    over = &mut ended => over,
                                    done = work => {
                                        let own = done.err().unwrap_or(("the call is over".to_owned(), false));
                                        // the server's own word for it is the better one
                                        let wait = std::time::Duration::from_millis(200);
                                        tokio::time::timeout(wait, ended).await.unwrap_or(own)
                                    }
                                };
                                let _ = report.send((number, why, lost)).await;
                            }));
                        }
                        if name == "MESSAGE_CREATE"
                            && let Some(store) = &store
                            && let Ok(message) = serde_json::from_value::<Message>(body.clone())
                        {
                            kept(store.append(&message));
                        }
                        // what was said since the old session ended was sent to nobody, so the
                        // conversation on screen is read again
                        if name == "READY" && std::mem::replace(&mut begun, true)
                            && let Some(channel_id) = cache.read(Cache::reading)
                        {
                            // a new session has not been told what is being looked at, and says little
                            // about a big server until it is
                            if let Some(guild) = cache.read(|cache| cache.channel(channel_id).and_then(|c| c.guild_id)) {
                                let _ = outbound.send(gateway::look_at(&guild.to_string(), &channel_id.to_string(), 0));
                            }
                            let again = Command::FetchHistory { channel_id, before: None, after: None, limit: 50 };
                            tokio::spawn(handle_command(
                                Arc::clone(&rest), cache.clone(), store.clone(), again, events.clone(), outbound.clone(),
                            ));
                        }
                        if let Some(command) = answered(&name, &body, &mut ran)
                            && name == "INTERACTION_FAILURE"
                        {
                            let error = Error::Internal(why_it_failed(&command, &body));
                            let _ = events.send(ClientEvent::CommandFailed { nonce: String::new(), error }).await;
                        }
                        if name == "APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE"
                            && let Some((_, command, line)) = asked.take_if(|(sent, ..)| nonce_of(&body).as_ref() == Some(sent))
                        {
                            let choices = body.get("choices").and_then(Value::as_array).into_iter().flatten();
                            let choices: Vec<crate::model::CommandChoice> =
                                choices.filter_map(|raw| serde::Deserialize::deserialize(raw).ok()).collect();
                            let names = choices.iter().map(|choice| choice.name.clone()).collect();
                            // the newest are looked at first, and the oldest are let go of
                            heard.splice(0..0, choices.into_iter().map(|choice| (command.clone(), choice)));
                            heard.truncate(200);
                            let _ = events.send(ClientEvent::Choices { line, names }).await;
                        }
                        if name == "CALL_CREATE"
                            && let Some(channel) = to_ring.take_if(|id| body["channel_id"].as_str() == Some(&id.to_string()))
                        {
                            let ring = Command::Chore { nonce: String::new(), chore: crate::Chore::Ring(channel) };
                            tokio::spawn(handle_command(
                                Arc::clone(&rest), cache.clone(), store.clone(), ring, events.clone(), outbound.clone(),
                            ));
                        }
                        let ready = starts_the_session(&name);
                        if let Some(event) = apply_dispatch(&cache, &name, &body)
                            && events.send(event).await.is_err()
                        {
                            return;
                        }
                        if let Some(store) = &store {
                            write_down(store, &cache, &name, &body);
                        }
                        // everybody in the call is listed, whoever was there first, and again
                        // when one of them comes, goes, mutes or is called something else
                        if matches!(
                            name.as_str(),
                            "VOICE_STATE_UPDATE" | "READY" | "READY_SUPPLEMENTAL" | "GUILD_CREATE"
                                | "GUILD_MEMBER_UPDATE" | "GUILD_MEMBERS_CHUNK" | "CALL_CREATE" | "CALL_UPDATE"
                        ) {
                            let there = match ChannelId::parse(&ticket.channel_id) {
                                Ok(channel) => cache.read(|cache| cache.in_call(channel)),
                                Err(_) => Vec::new(),
                            };
                            let now = (ticket.channel_id.clone(), there);
                            if now != in_call {
                                // a call that was left is said to be empty
                                let left = now.0.is_empty();
                                let channel_id = if left { in_call.0.clone() } else { now.0.clone() };
                                in_call = now;
                                let members = in_call.1.clone();
                                let _ = events.send(ClientEvent::VoiceMembers { channel_id, members }).await;
                            }
                        }
                        // a dm was made, renamed, closed or had somebody put in it
                        // or taken out. the rail is built from the list the server
                        // sends rather than from what is cached, so it is asked for
                        // again instead of being guessed at
                        if dm_list_changed(&name, &body) {
                            refresh_direct_messages(Arc::clone(&rest), events.clone());
                        }
                        // the account's own status was changed somewhere else. the
                        // socket keeps announcing what it was last told, so the new
                        // one goes out from here, with whatever is being played kept
                        if let Some(status) = own_status_changed(&name, &body) {
                            let status = gateway::clean_status(status);
                            presence["d"]["status"] = status.into();
                            let _ = outbound
                                .send(crate::playing::with(presence.clone(), playing.as_ref()));
                            let _ = events.send(ClientEvent::OwnStatus(status.to_owned())).await;
                        }
                        // servers were put in other folders, or in another order
                        if name == "USER_SETTINGS_UPDATE"
                            && let Some(folders) = body.get("guild_folders")
                            && let Ok(folders) = serde_json::from_value(folders.clone())
                        {
                            let _ = events.send(ClientEvent::UserSettings { folders }).await;
                        }
                        // a server's slash commands changed. what is held here is
                        // what a typed /name is turned into, so it is asked for again
                        // rather than left saying what was true before the change. another
                        // server's are asked for when it is next read
                        let reading = {
                            let held = offered.lock().expect("commands lock poisoned");
                            (held.place, held.channel)
                        };
                        if let Some(guild) = command_index_guild(&name, &body)
                            && let (place, channel) = reading
                            && place == guild.0
                        {
                            let rest = Arc::clone(&rest);
                            let events = events.clone();
                            let offered = Arc::clone(&offered);
                            tokio::spawn(async move {
                                if let Ok(list) = rest.commands(Some(guild), channel).await {
                                    keep_offered(&offered, guild.0, Arc::new(list.clone()));
                                    let _ = events
                                        .send(ClientEvent::Commands {
                                            channel_id: channel,
                                            commands: list,
                                        })
                                        .await;
                                }
                            });
                        }
                        // the rail's folders live in the account's settings, not in the
                        // ready payload, so they are asked for once the socket is up and
                        // a failure here is logged rather than killing the session
                        if ready {
                            let (rest, events) = (Arc::clone(&rest), events.clone());
                            tokio::spawn(async move {
                                match rest.user_settings().await {
                                    Ok(settings) => {
                                        if let Some(folders) = settings.guild_folders {
                                            let _ = events
                                                .send(ClientEvent::UserSettings { folders })
                                                .await;
                                        }
                                    }
                                    Err(error) => {
                                        tracing::warn!(%error, "could not read the rail folders");
                                    }
                                }
                            });
                        }
                    }
                }
            }

            Some(command) = commands.recv() => {
                if matches!(command, Command::Shutdown) {
                    return;
                }
                // the command list and the commands themselves are answered here,
                // because this loop is what remembers which channel has which
                if let Command::FetchCommands { nonce, channel_id } = &command {
                    let _ = nonce;
                    let channel_id = *channel_id;
                    let guild = cache.read(|cache| cache.channel(channel_id).and_then(|c| c.guild_id));
                    let place = guild.map_or(channel_id.0, |guild| guild.0);
                    let (rest, events) = (Arc::clone(&rest), events.clone());
                    let offered = Arc::clone(&offered);
                    let known = {
                        let mut held = offered.lock().expect("commands lock poisoned");
                        if held.place != place {
                            *held = OfferedHere { place, ..Default::default() };
                        }
                        held.channel = channel_id;
                        held.list.clone()
                    };
                    // a big server's list is slow to come, and nothing waits for it
                    tokio::spawn(async move {
                        let list = match known {
                            Some(list) => list,
                            // nobody asked for this, so nobody is told that it did not come
                            None => match rest.commands(guild, channel_id).await {
                                Ok(list) => {
                                    let list = Arc::new(list);
                                    keep_offered(&offered, place, Arc::clone(&list));
                                    list
                                }
                                // a conversation without any is not asked about again, and one
                                // whose list was lost on the way is, from the next channel on
                                Err(err) => {
                                    if has_no_commands(&err) {
                                        keep_offered(&offered, place, Arc::default());
                                    }
                                    return;
                                }
                            },
                        };
                        let commands = list.as_ref().clone();
                        let _ = events.send(ClientEvent::Commands { channel_id, commands }).await;
                    });
                    continue;
                }
                // the two that only change what he hears, never what anyone else hears
                if let Command::MutePerson { user_id, muted } = &command {
                    // a lock that is poisoned means a voice thread panicked: the call is in
                    // trouble already, and a mute that does not land is not worth taking this
                    // loop down for
                    if let Some(callers) = &callers_now
                        && let Ok(mut callers) = callers.lock()
                        && let Ok(id) = user_id.parse::<u64>()
                    {
                        callers.mute(id, *muted);
                    }
                    continue;
                }
                if let Command::PersonVolume { user_id, louder } = &command {
                    // the same: a poisoned lock costs a volume, not the session
                    if let Some(callers) = &callers_now
                        && let Ok(mut callers) = callers.lock()
                        && let Ok(id) = user_id.parse::<u64>()
                    {
                        callers.louder(id, *louder);
                    }
                    continue;
                }
                if let Command::Talking { on, held } = &command {
                    mic_open.store(*on, std::sync::atomic::Ordering::Relaxed);
                    // letting go of a key between two sentences is not being muted
                    let now = !*on && !*held;
                    if std::mem::replace(&mut muted, now) != now && !ticket.channel_id.is_empty() {
                        let said = crate::voice::voice_state(&ticket.guild_id, &ticket.channel_id, muted, share_wanted);
                        let _ = outbound.send(said);
                    }
                    continue;
                }
                if let Command::NoiseSuppression { on } = &command {
                    noise_on.store(*on, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                if let Command::SetDeaf { on, .. } = &command {
                    // the frame that joins sets the voice state, so the same frame sets it
                    // again with the speakers shut. outside a call there is nothing to send:
                    // the interface keeps the flag and the next join takes it along
                    let (guild, channel) = (ticket.guild_id.clone(), ticket.channel_id.clone());
                    if !guild.is_empty() && !channel.is_empty() {
                        // deafened is muted as well, and undeafened is only as muted as the
                        // microphone already was: sending a mute on the way out of deafen would
                        // leave the account silent while the screen said it was not
                        let (self_mute, self_deaf) = deaf_flags(*on, muted);
                        let payload =
                            crate::voice::join(Some(guild.as_str()), Some(channel.as_str()), self_mute, self_deaf);
                        let _ = outbound.send(payload);
                        seat.1 = self_mute;
                        seat.2 = self_deaf;
                    }
                    continue;
                }
                if let Command::JoinVoice { guild_id, channel_id, self_mute, self_deaf, ring } = &command {
                    // a call somebody else got going first is only joined
                    to_ring = channel_id.filter(|id| *ring && !cache.read(|cache| cache.calls().any(|call| call == *id)));
                    // joining is one frame on the gateway; the answer arrives as two
                    // dispatches, which the state machine below picks up
                    // leaving is about the call that is going on, whatever is on screen by now
                    let going = Some(ticket.guild_id.clone()).filter(|guild| !guild.is_empty());
                    let guild = if channel_id.is_some() { guild_id.map(|guild| guild.to_string()) } else { going };
                    let payload = crate::voice::join(
                        guild.as_deref(),
                        channel_id.map(|channel| channel.to_string()).as_deref(),
                        *self_mute || muted,
                        *self_deaf,
                    );
                    let _ = outbound.send(payload);
                    (seat, came_back) = ((guild, *self_mute, *self_deaf), 0);
                    join_deadline = if channel_id.is_some() {
                        Some(tokio::time::Instant::now() + crate::voice::JOIN_TIMEOUT)
                    } else {
                        None
                    };
                    // the ticket is thrown away either way, so the next call starts from nothing
                    // instead of an old server and an old token
                    if !channel_id.is_some_and(|channel| channel.to_string() == ticket.channel_id && voice_open) {
                        ticket = crate::voice::VoiceTicket::default();
                        hang_up(&mut voice_open, &mut voice_task, &mut callers_now);
                        watched = Watched::default();
                    }
                    let state = if channel_id.is_some() {
                        crate::voice::VoiceState::Requesting
                    } else {
                        // and a share goes with the call, rather than on filming the screen
                        stop_share(&mut share_wanted, &mut share_ticket, &mut share_task);
                        crate::voice::VoiceState::Idle
                    };
                    let _ = events.send(ClientEvent::Voice { state }).await;
                    continue;
                }
                if let Command::WatchShare { user } = &command {
                    if !watched.key.is_empty() {
                        let _ = outbound.send(crate::voice::stream_leave(&watched.key));
                    }
                    watched = Watched::default();
                    let Some(user) = user else { continue };
                    let reason = if !cfg!(all(feature = "audio", feature = "video")) {
                        "this build cannot watch a share: it was built without the video feature"
                    } else if ticket.channel_id.is_empty() {
                        "watching needs the call it is in: join that first"
                    } else {
                        watched.key = crate::voice::stream_key(&ticket.guild_id, &ticket.channel_id, &user.to_string());
                        let _ = outbound.send(crate::voice::stream_watch(&watched.key));
                        continue;
                    };
                    let _ = events.send(ClientEvent::WatchEnded { reason: Some(reason.to_owned()) }).await;
                    continue;
                }
                if let Command::ShareScreen { on } | Command::Camera { on } = &command {
                    // sharing is three gateway frames: the state that says this client
                    // sends video, the create that asks for a stream server, and the
                    // delete that stops it. the answers come back as dispatches below.
                    let me_now = cache.read(|cache| cache.me().map(|user| user.id.to_string()));
                    #[cfg(feature = "video")]
                    {
                        let guild = ticket.guild_id.clone();
                        let channel = ticket.channel_id.clone();
                        if channel.is_empty() {
                            let reason = "sharing needs a call: join a voice channel first".to_owned();
                            let _ = events.send(ClientEvent::ShareEnded { reason }).await;
                            continue;
                        }
                        if *on {
                            // one that ended by itself is not in the way of the next
                            share_task.take_if(|task| task.is_finished());
                            if share_task.is_some() {
                                continue;
                            }
                            // a new share starts from nothing, so an old server and an
                            // old token can never be used for a new stream
                            share_ticket = crate::voice::stream::StreamTicket::default();
                            share_wanted = true;
                            camera_wanted = matches!(&command, Command::Camera { .. });
                            let _ = outbound.send(crate::voice::voice_state(&guild, &channel, muted, true));
                            let _ = outbound.send(crate::voice::stream_create(&guild, &channel));
                        } else {
                            share_wanted = false;
                            if let Some(task) = share_task.take() {
                                task.abort();
                            }
                            let user_id = me_now.clone().unwrap_or_default();
                            let _ = outbound.send(crate::voice::stream_delete(
                                &guild, &channel, &user_id,
                            ));
                            let _ = outbound.send(crate::voice::voice_state(&guild, &channel, muted, false));
                            share_ticket = crate::voice::stream::StreamTicket::default();
                        }
                    }
                    #[cfg(not(feature = "video"))]
                    {
                        let _ = (on, &me_now);
                        let reason = "this build cannot share a screen: it was built without the video feature".to_owned();
                        let _ = events.send(ClientEvent::ShareEnded { reason }).await;
                    }
                    continue;
                }
                if let Command::CompleteCommand { channel_id, guild_id, name, id, args, line } = &command {
                    let place = guild_id.map_or(channel_id.0, |guild| guild.0);
                    if let Some(found) = offered_here(&offered, place, name, id) {
                        let session = cache.read(|cache| cache.session().to_owned());
                        let sent = crate::rest::nonce();
                        asked = Some((sent.clone(), found.id.clone(), line.clone()));
                        let (rest, args, place) = (Arc::clone(&rest), args.clone(), (*channel_id, *guild_id));
                        tokio::spawn(async move {
                            // the command can be sent without it, so nobody is told
                            if let Err(err) = rest.complete_command(place, &found, &args, &session, &sent).await {
                                crate::diary::note(|| format!("no choices for a command: {err}"));
                            }
                        });
                    } else if offered_is_here(&offered, place) {
                        // the list is this channel's and the command is not in it: no
                        // completions is the true answer, and what an empty list does to the
                        // popup is the screen's rule rather than this one's
                        let _ = events
                            .send(ClientEvent::Choices { line: line.clone(), names: Vec::new() })
                            .await;
                    } else {
                        // nothing true can be said about a list that is not here yet, so the
                        // screen is told nothing and the reason is written down
                        crate::diary::note(|| {
                            format!("no completions for /{name}: its list is not here yet")
                        });
                    }
                    continue;
                }
                if let Command::RunCommand { nonce, channel_id, guild_id, name, id, args } = &command {
                    let nonce = nonce.clone();
                    let channel_id = *channel_id;
                    let guild_id = *guild_id;
                    let place = guild_id.map_or(channel_id.0, |guild| guild.0);
                    match offered_here(&offered, place, name, id) {
                        // nothing discord says is heard while this loop waits, so it does not
                        Some(mut found) => {
                            let of = heard.iter().filter(|(command, _)| *command == found.id);
                            let choices: Vec<_> = of.map(|(_, choice)| choice.clone()).collect();
                            take_choices(&mut found.options, &choices);
                            let session = cache.read(|cache| cache.session().to_owned());
                            let (rest, events, args) = (Arc::clone(&rest), events.clone(), args.clone());
                            let sent = crate::rest::nonce();
                            // one that is never answered at all is not remembered for ever
                            if ran.len() >= 16 {
                                ran.remove(0);
                            }
                            ran.push((sent.clone(), found.name.clone()));
                            tokio::spawn(async move {
                                let said = match rest.run_command(channel_id, guild_id, &found, &args, &session, &sent).await {
                                    Ok(()) => ClientEvent::CommandOk { nonce, message: None },
                                    Err(error) => ClientEvent::CommandFailed { nonce, error },
                                };
                                let _ = events.send(said).await;
                            });
                        }
                        None => {
                            let error = Error::Internal(format!(
                                "no command called /{name} in this channel. type / in the composer to see the ones it has"
                            ));
                            let _ = events.send(ClientEvent::CommandFailed { nonce, error }).await;
                        }
                    }
                    continue;
                }
                // a server's people come over the gateway too, a hundred at a time
                if let Command::FetchMembers { guild_id, query, limit, .. } = &command {
                    let guild = guild_id.to_string();
                    let ask = match query {
                        Some(query) => Some(gateway::find_people(&guild, query, *limit)),
                        None => cache.read(|cache| {
                            let seat = cache.seat(*guild_id)?.to_string();
                            Some(gateway::look_at(&guild, &seat, cache.listed(*guild_id)))
                        }),
                    };
                    if let Some(ask) = ask {
                        let _ = outbound.send(ask);
                    }
                    continue;
                }
                // and so is opening a forum, which is how discord comes to say what goes on in it
                if let Command::FetchForumPosts { channel_id, before: None, .. } = &command
                    && let Some(guild) = cache.read(|cache| cache.channel(*channel_id).and_then(|c| c.guild_id))
                {
                    let _ = outbound.send(gateway::look_at(&guild.to_string(), &channel_id.to_string(), 0));
                }
                // opening a channel is looking at it
                if let Command::FetchHistory { channel_id, before: None, after: None, .. } = &command
                    && let Some(guild) =
                        cache.read(|cache| cache.channel(*channel_id).and_then(|c| c.guild_id))
                {
                    let _ = outbound.send(gateway::look_at(&guild.to_string(), &channel_id.to_string(), 0));
                }
                // a status is a gateway frame, not a rest call, so it never reaches
                // the command handler
                if let Command::SetPresence { status, activity } = &command {
                    presence = gateway::presence_update(status, activity.as_deref());
                    let _ = outbound.send(crate::playing::with(presence.clone(), playing.as_ref()));
                    continue;
                }
                if let Command::Playing(now) = &command {
                    playing = now.clone();
                    let _ = outbound.send(crate::playing::with(presence.clone(), playing.as_ref()));
                    continue;
                }
                // a busy channel that is being read has a new end many times a second. one request
                // is on its way for it at a time, and the next is for wherever the end is by then
                if let Command::AckMessage { channel_id, message_id } = command {
                    let mut ends = reading.lock().expect("marks lock poisoned");
                    if let Some(end) = ends.get_mut(&channel_id) {
                        *end = message_id;
                        continue;
                    }
                    ends.insert(channel_id, message_id);
                    let (rest, cache, events) = (Arc::clone(&rest), cache.clone(), events.clone());
                    tokio::spawn(mark_read(rest, cache, events, Arc::clone(&reading), channel_id));
                    continue;
                }
                // what is said in one place goes one after the other, or two quick lines would be
                // a race that the second can win. so does what is done to the messages there: a
                // reaction put on and taken off again is to end up off
                let place = match &command {
                    Command::SendMessage { channel_id, .. }
                    | Command::SendSticker { channel_id, .. }
                    | Command::SendPoll { channel_id, .. }
                    | Command::ForwardMessage { channel_id, .. }
                    | Command::Aloud { channel_id, .. } => Some((*channel_id, "said")),
                    Command::EditMessage { channel_id, .. }
                    | Command::DeleteMessage { channel_id, .. }
                    | Command::AddReaction { channel_id, .. }
                    | Command::BurstReaction { channel_id, .. }
                    | Command::RemoveReaction { channel_id, .. }
                    | Command::VotePoll { channel_id, .. }
                    | Command::PinMessage { channel_id, .. } => Some((*channel_id, "changed")),
                    // a call does not ring on because something else is being done
                    Command::Chore { chore: crate::Chore::Ring(_) | crate::Chore::Decline(_), .. } => None,
                    // the last word on a mute, a name or a folder is the one that counts, and no
                    // channel has this number
                    Command::Chore { .. }
                    | Command::Nickname { .. }
                    | Command::GuildPronouns { .. }
                    | Command::EditPronouns { .. }
                    | Command::EditBio { .. }
                    | Command::EditDisplayName { .. }
                    | Command::Note { .. }
                    | Command::EditThread { .. }
                    | Command::SetGuildFolders { .. } => Some((ChannelId(0), "settled")),
                    _ => None,
                };
                let before = place.and_then(|place| saying.remove(&place));
                let rest = Arc::clone(&rest);
                let cache = cache.clone();
                let events = events.clone();
                let store = store.clone();
                let outbound = outbound.clone();
                let task = tokio::spawn(async move {
                    if let Some(before) = before {
                        let _ = before.await;
                    }
                    handle_command(rest, cache, store, command, events, outbound).await;
                });
                if let Some(place) = place {
                    saying.retain(|_, task| !task.is_finished());
                    saying.insert(place, task);
                }
            }

            else => return,
        }
    }
}

/// how far each channel is read that discord is being told about
type Reading = Arc<std::sync::Mutex<std::collections::HashMap<ChannelId, MessageId>>>;

/// tell discord how far a channel is read, and again a little later for as long as it was read
/// further in the meantime
async fn mark_read(
    rest: Arc<Rest>,
    cache: CacheView,
    events: mpsc::Sender<ClientEvent>,
    reading: Reading,
    channel_id: ChannelId,
) {
    let end = || reading.lock().expect("marks lock poisoned").get(&channel_id).copied();
    while let Some(message_id) = end() {
        match rest.ack(channel_id, message_id).await {
            Ok(()) => {
                let body = serde_json::json!({ "channel_id": channel_id.to_string(), "message_id": message_id.to_string() });
                let _ = cache.writer().write().expect("cache lock poisoned").apply("MESSAGE_ACK", &body);
                let read = ClientEvent::ReadStateUpdated { channel_id, last_message_id: Some(message_id), mention_count: 0 };
                let _ = events.send(read).await;
                if let Some(last) = cache.read(|cache| cache.overtaken(channel_id)) {
                    reading.lock().expect("marks lock poisoned").insert(channel_id, last);
                    continue;
                }
            }
            // nobody asked for this by hand, and the next message is another try
            Err(error) => crate::diary::note(|| format!("a channel was not marked read: {}", error.message())),
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let mut ends = reading.lock().expect("marks lock poisoned");
        if ends.get(&channel_id) == Some(&message_id) {
            ends.remove(&channel_id);
        }
    }
}

/// keep what the store said about a write, and say it when the write failed
///
/// a store that stops writing is the fault a person finds days later - the history is there
/// until it is not - so a failure is written down rather than dropped, for the same reason the
/// store's opening is logged in `Client::spawn`
fn kept(written: Result<(), Error>) {
    if let Err(error) = written {
        crate::diary::note(|| format!("the history was not written: {}", error.message()));
    }
}

/// keep the history on disk saying what the one on screen does about an edit or a deletion
fn write_down(store: &Store, cache: &CacheView, name: &str, body: &Value) {
    let id = |value: &Value| value.as_str().and_then(|id| id.parse().ok()).map(MessageId);
    let Some(channel) = body.get("channel_id").and_then(Value::as_str).and_then(|id| ChannelId::parse(id).ok()) else {
        return;
    };
    let kept = match name {
        "MESSAGE_UPDATE" => {
            let Some(message) = body.get("id").and_then(id) else { return };
            // the one held has what an update leaves out
            let held = cache.read(|cache| cache.message(channel, message).cloned());
            let Some(message) = held.or_else(|| serde_json::from_value(body.clone()).ok()) else { return };
            store.change(&message)
        }
        "MESSAGE_DELETE" => store.forget(channel, &body.get("id").and_then(id).into_iter().collect::<Vec<_>>()),
        "MESSAGE_DELETE_BULK" => {
            let gone = body.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(id);
            store.forget(channel, &gone.collect::<Vec<_>>())
        }
        _ => return,
    };
    if let Err(err) = kept {
        crate::diary::note(|| format!("a change to a message was not kept: {err}"));
    }
}

/// a command of the place being read, by its id or else by its name
fn offered_here(offered: &Offered, place: u64, name: &str, id: &str) -> Option<crate::model::AppCommand> {
    let known = offered.lock().expect("commands lock poisoned");
    let list = known.list.as_ref().filter(|_| known.place == place)?;
    let same = |command: &&crate::model::AppCommand| if id.is_empty() { command.name == name } else { command.id == id };
    list.iter().find(same).cloned()
}

/// whether the offered list held is the one for this place, and was read at all. a list that is
/// not here yet says nothing about what a command offers, which is not the same as a list that
/// is here and has no such command in it
fn offered_is_here(offered: &Offered, place: u64) -> bool {
    let known = offered.lock().expect("commands lock poisoned");
    known.list.is_some() && known.place == place
}

/// what an app offered for its command is what the command takes there by those names
fn take_choices(options: &mut [crate::model::CommandOption], choices: &[crate::model::CommandChoice]) {
    for option in options {
        if option.autocomplete {
            option.choices = choices.to_vec();
        }
        take_choices(&mut option.options, choices);
    }
}

/// what something was sent with, as it comes back. it is sent as words and can be a number then
fn nonce_of(body: &Value) -> Option<String> {
    Some(match body.get("nonce")? {
        Value::String(nonce) => nonce.clone(),
        other => other.to_string(),
    })
}

/// the command an answer from the gateway is about, which is then done with. a failure for one
/// that was not run here is somebody else's, and is given no name
fn answered(name: &str, body: &Value, ran: &mut Vec<(String, String)>) -> Option<String> {
    if !matches!(name, "INTERACTION_SUCCESS" | "INTERACTION_FAILURE") {
        return None;
    }
    let sent = nonce_of(body)?;
    let at = ran.iter().position(|(nonce, _)| *nonce == sent)?;
    Some(ran.remove(at).1)
}

/// what to say about a command that discord took and that then came to nothing
fn why_it_failed(command: &str, body: &Value) -> String {
    let why = match body.get("reason_code").and_then(Value::as_u64) {
        Some(2) => "the app behind it did not answer in time",
        Some(3) => "the app behind it is not there any more",
        Some(16..=20) => "it opens an activity, which needs discord itself",
        _ => "the app behind it could not do that",
    };
    format!("/{command} did not work: {why}")
}

/// whether a dispatch changes the list of direct messages the rail is built from.
/// a channel with no server on it is a dm or a group of them, and anything that
/// makes, renames or closes one of those, or moves a person in or out of it,
/// changes that list
fn dm_list_changed(name: &str, body: &Value) -> bool {
    match name {
        "CHANNEL_RECIPIENT_ADD" | "CHANNEL_RECIPIENT_REMOVE" => true,
        // a server's own channel is drawn from the cache, so it asks for nothing
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "CHANNEL_DELETE" => {
            body.get("guild_id").map(Value::is_null).unwrap_or(true)
        }
        _ => false,
    }
}

/// whether this is the frame the session starts on. ready comes first and, on an
/// account too big for one frame, the snapshot that carries the rest comes straight
/// after it. both mean the screen can be drawn with what is known now
fn starts_the_session(name: &str) -> bool {
    matches!(name, "READY" | "READY_SUPPLEMENTAL")
}

/// the status the account says it now has, when a settings change names one. a
/// status picked on another client is a settings change here, and the socket has to
/// be told again or it keeps announcing the old one
fn own_status_changed<'a>(name: &str, body: &'a Value) -> Option<&'a str> {
    if name != "USER_SETTINGS_UPDATE" {
        return None;
    }
    body.get("status").and_then(Value::as_str)
}

/// the server whose slash commands changed, when a dispatch says one did. the list
/// held here is what a typed /name is turned into, so a change means asking again
fn command_index_guild(name: &str, body: &Value) -> Option<GuildId> {
    if name != "GUILD_APPLICATION_COMMAND_INDEX_UPDATE" {
        return None;
    }
    GuildId::parse(body.get("guild_id")?.as_str()?).ok()
}

/// ask the server for the direct message list again, since the rail is built from
/// that list rather than from what happens to be cached
fn refresh_direct_messages(rest: Arc<Rest>, events: mpsc::Sender<ClientEvent>) {
    tokio::spawn(async move {
        match rest.direct_messages().await {
            Ok(channels) => {
                let _ = events
                    .send(ClientEvent::DirectMessages {
                        channels: channels.into_iter().map(Box::new).collect(),
                    })
                    .await;
            }
            // the rail keeps what it has, and the reason it did not change is written down
            Err(error) => {
                crate::diary::note(|| format!("the direct messages were not read: {}", error.message()))
            }
        }
    });
}

/// stop filming. whoever is not in the call any more is not showing it anything either
fn stop_share(
    wanted: &mut bool,
    ticket: &mut crate::voice::stream::StreamTicket,
    task: &mut Option<tokio::task::JoinHandle<()>>,
) {
    *wanted = false;
    *ticket = Default::default();
    if let Some(task) = task.take() {
        task.abort();
    }
}

/// a share of somebody else's, from being asked for until it is let go of
#[derive(Default)]
struct Watched {
    /// what discord calls it, and nothing when none is wanted
    key: String,
    ticket: crate::voice::stream::StreamTicket,
    /// whoever shows it has stopped for a moment, and no pictures come
    paused: bool,
    #[cfg(all(feature = "audio", feature = "video"))]
    task: Option<Ends<()>>,
}

impl Watched {
    /// take what the gateway says about it, and say whether that was that it is over
    fn hears(&mut self, name: &str, body: &Value, session: &str) -> bool {
        use crate::voice::stream;
        if self.key.is_empty() || body["stream_key"].as_str() != Some(&self.key) {
            return false;
        }
        if let ("STREAM_CREATE" | "STREAM_UPDATE", Some(paused)) = (name, body["paused"].as_bool()) {
            self.paused = paused;
        }
        match name {
            "STREAM_CREATE" => {
                if let Some((key, server_id, channel_id)) = stream::from_create(body) {
                    let session_id = session.to_owned();
                    self.ticket = stream::StreamTicket { key, server_id, channel_id, session_id, ..self.ticket.clone() };
                }
            }
            "STREAM_SERVER_UPDATE" => {
                if let Some((_, endpoint, token)) = stream::from_server_update(body) {
                    // on another machine now, which is another connection
                    #[cfg(all(feature = "audio", feature = "video"))]
                    if (&endpoint, &token) != (&self.ticket.endpoint, &self.ticket.token) {
                        self.task = None;
                    }
                    (self.ticket.endpoint, self.ticket.token) = (endpoint, token);
                }
            }
            "STREAM_DELETE" => return true,
            _ => {}
        }
        false
    }
}

/// be sent somebody's share until it ends: the sound goes to the speaker, and the picture to
/// the interface
#[cfg(all(feature = "audio", feature = "video"))]
async fn watch_share(
    ticket: crate::voice::stream::StreamTicket,
    user_id: String,
    speaker: Option<String>,
    events: mpsc::Sender<ClientEvent>,
) -> Result<(), Error> {
    let mut share = crate::voice::stream::watch(&ticket, &user_id).await?;
    // a share is there to be seen, with or without its sound
    let output = crate::voice::audio::open_output(speaker.as_deref())
        .inspect_err(|error| tracing::warn!("share: no sound: {}", error.message()))
        .ok();
    let (pictures, mut seen) = mpsc::channel(8);
    let listen = crate::voice::receive::run(
        share.socket_handle(), share.key_bytes(), output, share.dave.clone(), share.callers.clone(), pictures,
    );
    // who is talking is about the call, and the sound of a film is nobody talking
    let show = async {
        while let Some(event) = seen.recv().await {
            if let ClientEvent::Share { user_id, columns, rows, blocks, .. } = event {
                let _ = events.send(ClientEvent::Share { user_id, columns, rows, blocks, watched: true }).await;
            }
        }
    };
    tokio::select! {
        done = listen => done,
        why = share.ended() => Err(why),
        () = show => Ok(()),
    }
}

/// the speaker and the microphone, and what to say when one of them is not there. without
/// either there is no call to be had
#[cfg(any(feature = "audio", test))]
fn halves<O, I>(output: Result<O, Error>, input: Result<I, Error>) -> Result<(Option<O>, Option<I>, Option<Error>), Error> {
    let why = |half: &str, error: Error| Some(Error::Internal(format!("{half}: {}", error.message())));
    Ok(match (output, input) {
        (Ok(output), Ok(input)) => (Some(output), Some(input), None),
        (Ok(output), Err(error)) => (Some(output), None, why("you can listen but not speak", error)),
        (Err(error), Ok(input)) => (None, Some(input), why("you can speak but not hear", error)),
        (Err(_), Err(error)) => return Err(error),
    })
}

/// a task that is over when whoever started it is
#[cfg(any(feature = "audio", test))]
struct Ends<T>(tokio::task::JoinHandle<T>);

#[cfg(any(feature = "audio", test))]
impl<T> Drop for Ends<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// let go of the connection a call was on, so that the next one can be opened
fn hang_up(
    open: &mut bool,
    task: &mut Option<tokio::task::JoinHandle<()>>,
    callers: &mut Option<crate::voice::CallersHandle>,
) {
    *open = false;
    if let Some(task) = task.take() {
        task.abort();
    }
    *callers = None;
}

/// fold one dispatch into the cache and turn it into the event the interface sees
fn apply_dispatch(cache: &CacheView, name: &str, body: &Value) -> Option<ClientEvent> {
    {
        let writer = cache.writer();
        let mut guard = writer.write().expect("cache lock poisoned");
        if let Err(err) = guard.apply(name, body) {
            crate::diary::note(|| format!("{name} could not be read: {err}"));
            tracing::warn!(%err, event = name, "could not apply dispatch");
        }
    }

    cache.read(|cache| match name {
        "READY" => {
            let user = cache.me().cloned()?;
            let guilds = cache
                .guilds()
                .iter()
                .map(|g| cache.guild_summary(g.id))
                .collect();
            Some(ClientEvent::Ready { user, guilds })
        }
        "GUILD_CREATE" => {
            let id = GuildId::parse(body.get("id")?.as_str()?).ok()?;
            let guild = cache.guild(id)?.clone();
            Some(ClientEvent::GuildAdded(Box::new(guild)))
        }
        "GUILD_UPDATE" => {
            let id = GuildId::parse(body.get("id")?.as_str()?).ok()?;
            Some(ClientEvent::GuildUpdated(id))
        }
        "GUILD_DELETE" => {
            let id = GuildId::parse(body.get("id")?.as_str()?).ok()?;
            Some(ClientEvent::GuildRemoved(id))
        }
        "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "CHANNEL_DELETE" => {
            // one that is in no server is a conversation with somebody
            let Some(guild) = body.get("guild_id").and_then(Value::as_str) else {
                return Some(ClientEvent::Moved);
            };
            Some(ClientEvent::ChannelsUpdated(GuildId::parse(guild).ok()?))
        }
        // the people somebody asked for. one of them moving is not news on its own
        "GUILD_MEMBERS_CHUNK" | "GUILD_MEMBER_LIST_UPDATE" => {
            let guild_id = GuildId::parse(body.get("guild_id")?.as_str()?).ok()?;
            let ops = body.get("ops").and_then(Value::as_array);
            if ops.is_some_and(|ops| ops.iter().all(|op| op.get("op").and_then(Value::as_str) != Some("SYNC"))) {
                return None;
            }
            Some(ClientEvent::MembersFetched { guild_id, count: cache.known_people(guild_id) })
        }
        "THREAD_LIST_SYNC" => {
            Some(ClientEvent::ThreadsChanged(GuildId::parse(body.get("guild_id")?.as_str()?).ok()?))
        }
        // people come and go in the threads of a busy server all day, and only this account
        // doing it changes what there is to read
        "THREAD_MEMBER_UPDATE" | "CHANNEL_PINS_ACK" => Some(ClientEvent::Moved),
        "THREAD_MEMBERS_UPDATE" => {
            let came = body.get("added_members").and_then(Value::as_array).into_iter().flatten();
            let went = body.get("removed_member_ids").and_then(Value::as_array).into_iter().flatten();
            let ids = came.filter_map(|raw| raw.get("user_id")).chain(went);
            let mut ids = ids.filter_map(|id| id.as_str()?.parse().ok());
            ids.any(|id| cache.is_me(Some(id))).then_some(ClientEvent::Moved)
        }
        // a pin or an unpin: it names the channel it happened in, so only the list that
        // could be on screen is asked for again
        "CHANNEL_PINS_UPDATE" => {
            let channel = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            Some(ClientEvent::PinsChanged(channel))
        }
        // a thread made or archived: the cache has it either way, and the list of active
        // threads is asked for again by whoever is reading the server
        "THREAD_CREATE" | "THREAD_UPDATE" | "THREAD_DELETE" => {
            let guild = body.get("guild_id")?.as_str()?;
            Some(ClientEvent::ThreadsChanged(GuildId::parse(guild).ok()?))
        }
        "MESSAGE_CREATE" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let id = MessageId::parse(body.get("id")?.as_str()?).ok()?;
            let message = Box::new(cache.message(channel_id, id)?.clone());
            Some(ClientEvent::MessageCreated { channel_id, message })
        }
        "MESSAGE_UPDATE" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let id = MessageId::parse(body.get("id")?.as_str()?).ok()?;
            let message = cache.message(channel_id, id)?.clone();
            Some(ClientEvent::MessageUpdated { channel_id, message: Box::new(message) })
        }
        // the message is what changed, so it goes out the way an edit does
        "MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_REMOVE" | "MESSAGE_REACTION_REMOVE_ALL"
        | "MESSAGE_REACTION_REMOVE_EMOJI" | "MESSAGE_POLL_VOTE_ADD" | "MESSAGE_POLL_VOTE_REMOVE" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let id = MessageId::parse(body.get("message_id")?.as_str()?).ok()?;
            let message = Box::new(cache.message(channel_id, id)?.clone());
            Some(ClientEvent::MessageUpdated { channel_id, message })
        }
        "MESSAGE_DELETE_BULK" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            // every id, not the first of them: a purge takes a hundred messages, and saying one
            // leaves ninety-nine rows on screen until the channel is asked for again
            let message_ids: Vec<MessageId> = body
                .get("ids")?
                .as_array()?
                .iter()
                .filter_map(|id| MessageId::parse(id.as_str()?).ok())
                .collect();
            if message_ids.is_empty() {
                return None;
            }
            Some(ClientEvent::MessagesDeleted { channel_id, message_ids })
        }
        "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" | "GUILD_ROLE_DELETE" | "GUILD_EMOJIS_UPDATE" => {
            Some(ClientEvent::GuildUpdated(GuildId::parse(body.get("guild_id")?.as_str()?).ok()?))
        }
        "CHANNEL_UNREAD_UPDATE" => {
            Some(ClientEvent::ChannelsUpdated(GuildId::parse(body.get("guild_id")?.as_str()?).ok()?))
        }
        "MESSAGE_DELETE" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let message_id = MessageId::parse(body.get("id")?.as_str()?).ok()?;
            Some(ClientEvent::MessageDeleted { channel_id, message_id })
        }
        "TYPING_START" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let user_id = UserId::parse(body.get("user_id")?.as_str()?).ok()?;
            let name = cache
                .user(user_id)
                .map(|u| u.display_name().to_owned())
                .unwrap_or_else(|| "someone".to_owned());
            Some(ClientEvent::TypingStarted { channel_id, user_id, name })
        }
        "PRESENCE_UPDATE" => {
            let user_id = crate::model::user_in(body.get("user")?)?;
            let guild_id = body
                .get("guild_id")
                .and_then(|v| v.as_str())
                .and_then(|v| GuildId::parse(v).ok());
            let status = body.get("status")?.as_str()?.to_owned();
            Some(ClientEvent::PresenceUpdated { guild_id, user_id, status })
        }
        "MESSAGE_ACK" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            let state = cache.read_state(channel_id);
            Some(ClientEvent::ReadStateUpdated {
                channel_id,
                last_message_id: state.and_then(|s| s.last_message_id),
                mention_count: state.map(|s| s.mention_count).unwrap_or(0),
            })
        }
        "CALL_CREATE" | "CALL_UPDATE" | "CALL_DELETE" => {
            let channel_id = ChannelId::parse(body.get("channel_id")?.as_str()?).ok()?;
            Some(ClientEvent::Call { channel_id, ringing: cache.rings(channel_id) })
        }
        // discord says of some of them that they are not worth saying
        "RELATIONSHIP_ADD"
            if body["type"].as_i64() == Some(crate::model::Relationship::INCOMING)
                && body["should_notify"].as_bool() != Some(false)
                && body["user_ignored"].as_bool() != Some(true) =>
        {
            let id = crate::ids::UserId::parse(body["id"].as_str()?).ok()?;
            Some(ClientEvent::FriendRequest { name: cache.user(id)?.display_name().to_owned() })
        }
        "RECENT_MENTION_DELETE" => {
            Some(ClientEvent::MentionForgotten(MessageId::parse(body.get("message_id")?.as_str()?).ok()?))
        }
        // these are only in the cache, and nothing else says that the screen is behind it
        "VOICE_STATE_UPDATE" | "GUILD_MEMBER_ADD" | "GUILD_MEMBER_UPDATE" | "GUILD_MEMBER_REMOVE"
        | "USER_UPDATE" | "USER_GUILD_SETTINGS_UPDATE" | "NOTIFICATION_SETTINGS_UPDATE"
        | "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" | "RELATIONSHIP_REMOVE"
        | "CHANNEL_RECIPIENT_ADD" | "CHANNEL_RECIPIENT_REMOVE" => Some(ClientEvent::Moved),
        // what a big server sends instead of its member list: who is around in it has changed,
        // and that is only in the cache as well
        "PASSIVE_UPDATE_V1" | "PASSIVE_UPDATE_V2" => Some(ClientEvent::Moved),
        // bit 16 in `gateway::INTENTS` asks discord for the scheduled-event dispatches, and
        // nothing routes them. `state.rs` has no notion of a scheduled event, so the cache does
        // not keep one either: an event somebody else makes, changes or cancels reaches this
        // match, changes nothing, and no screen hears about it. it shows up when something asks
        // for the list again and not before. either that bit goes, or the three events get an
        // arm here and a cache field to land in
        _ => None,
    })
}

/// a page of those who put one emoji on a message, and a last line that asks for the next one
async fn reacted(
    rest: &Rest,
    channel: ChannelId,
    message: MessageId,
    emoji: String,
    after: Option<UserId>,
) -> Result<Vec<crate::Row>, Error> {
    let wire = crate::rest::encode_query(&emoji);
    let from = after.map(|id| format!("&after={id}")).unwrap_or_default();
    let path = format!("/channels/{channel}/messages/{message}/reactions/{wire}?limit=100{from}");
    let people: Value = rest.read(&path).await?;
    let mut rows = crate::ask::reactor_rows(&emoji, &people);
    let last = people.as_array().filter(|people| people.len() >= 100).and_then(|people| crate::model::user_in(people.last()?));
    if let Some(last) = last {
        let said = format!("{}  more of them", emoji.split(':').next().unwrap_or(&emoji));
        rows.push(crate::Row { more: Some(crate::Ask::MoreReactors(channel, message, emoji, last)), ..crate::Row::said(said) });
    }
    Ok(rows)
}

/// ask one question and lay the answer out as rows
async fn answer(rest: &Rest, cache: &CacheView, ask: crate::Ask) -> Result<Vec<crate::Row>, Error> {
    use crate::ask::{message_row, person_rows, search_query, search_rows, thread_row};
    use crate::{Ask, Row};
    let mut rows = match ask {
        Ask::Translate(channel, message) => {
            let text = cache.read(|cache| cache.message(channel, message).map(|found| found.content.clone()));
            let text = text.filter(|text| !text.trim().is_empty());
            match text {
                Some(text) => crate::translate::translate(&text).await?.lines().map(Row::said).collect(),
                None => vec![Row::said("that message has no words")],
            }
        }
        Ask::Reactors(channel, message) => {
            let emoji: Vec<String> = cache.read(|cache| {
                let reactions = cache.message(channel, message).and_then(|found| found.reactions.as_ref());
                reactions.into_iter().flatten().map(|reaction| reaction.emoji.reaction_text()).collect()
            });
            let mut rows = Vec::new();
            for emoji in emoji {
                rows.extend(reacted(rest, channel, message, emoji, None).await?);
            }
            rows
        }
        Ask::MoreReactors(channel, message, emoji, after) => reacted(rest, channel, message, emoji, Some(after)).await?,
        Ask::Person(user, guild) => {
            let server = guild.map_or_else(String::new, |guild| format!("&guild_id={guild}"));
            let profile = rest.read(&format!("/users/{user}/profile?with_mutual_guilds=true{server}")).await?;
            // nobody has a note on most people, and discord says that as not found
            let note = rest.read(&format!("/users/@me/notes/{user}")).await.ok();
            person_rows(&profile, note.as_ref().and_then(|body| body.get("note")?.as_str()))
        }
        Ask::Mentions(before) => {
            let from = before.map(|id| format!("&before={id}")).unwrap_or_default();
            let body = rest.read(&format!("/users/@me/mentions?limit=25&roles=true&everyone=true{from}")).await?;
            let mut rows: Vec<Row> = body.as_array().into_iter().flatten().map(message_row).collect();
            // a mention does not say which server it was in, and the cache does
            cache.read(|cache| {
                for row in &mut rows {
                    row.mention = true;
                    row.guild = row.channel.and_then(|id| cache.channel(id)?.guild_id);
                }
            });
            // discord does not say whether there are more, and a page that is not full is the last
            if let Some(last) = rows.last().and_then(|row| row.message).filter(|_| rows.len() >= 25) {
                rows.push(Row { more: Some(Ask::Mentions(Some(last))), ..Row::said("older mentions") });
            }
            rows
        }
        Ask::Friends => cache.read(|cache| crate::ask::friend_rows(&cache.relationships())),
        Ask::Archived(channel, before) => {
            // only a text channel has private ones, and they are a list of their own
            let private = before.is_none() && cache.read(|cache| cache.channel(channel).is_some_and(|place| place.kind == 0));
            let all = rest.forum_posts(channel, before.as_deref());
            let ((threads, older), hidden) = if private {
                let (all, hidden) = tokio::join!(all, private_threads(rest, cache, channel, None));
                (all?, hidden.unwrap_or_else(|error| vec![Row::said(format!("the private ones did not load: {}", error.message()))]))
            } else {
                (all.await?, Vec::new())
            };
            let mut rows: Vec<Row> = threads.iter().map(thread_row).collect();
            if older.is_some() {
                rows.push(Row { more: Some(Ask::Archived(channel, older)), ..Row::said("older threads") });
            }
            rows.extend(hidden);
            rows
        }
        Ask::ArchivedPrivate(channel, before) => private_threads(rest, cache, channel, Some(before)).await?,
        Ask::Search { guild, channel, words, page } => {
            let person = |name: &str| cache.read(|cache| cache.person_called(guild, name));
            let place = |name: &str| cache.read(|cache| cache.channel_called(guild?, name));
            let query = match search_query(&words, person, place) {
                Ok(query) => query,
                Err(why) => return Ok(vec![Row::said(why)]),
            };
            let offset = crate::ask::search_offset(page);
            let path = match guild {
                Some(guild) => format!("/guilds/{guild}/messages/search?{query}&offset={offset}"),
                None => format!("/channels/{channel}/messages/search?{query}&offset={offset}"),
            };
            let body: Value = rest.read(&path).await?;
            let mut rows = search_rows(&body);
            for row in &mut rows {
                row.guild = row.guild.or(guild);
            }
            if let Some(total) = crate::ask::search_more(&body, page) {
                let seen = offset + 25;
                let more = Some(Ask::Search { guild, channel, words, page: page + 1 });
                rows.push(Row { more, ..Row::said(format!("more, {seen} of {total} so far")) });
            }
            rows
        }
    };
    if rows.is_empty() {
        rows.push(Row::said("nothing"));
    }
    Ok(rows)
}

/// the closed private threads of a channel: all of them for whoever looks after the threads in
/// it, and the ones this account was in for everybody else
async fn private_threads(
    rest: &Rest,
    cache: &CacheView,
    channel: ChannelId,
    before: Option<String>,
) -> Result<Vec<crate::ask::Row>, Error> {
    use crate::ask::{Row, thread_row};
    let can = cache.read(|cache| cache.channel(channel).and_then(|place| cache.granted(place.guild_id?, Some(place))));
    let all = can.is_some_and(|can| can & crate::permission::MANAGE_THREADS != 0);
    let (threads, older) = rest.private_threads(channel, all, before.as_deref()).await?;
    let named = |thread| {
        let row = thread_row(thread);
        Row { text: format!("{}  private", row.text), ..row }
    };
    let mut rows: Vec<Row> = threads.iter().map(named).collect();
    if let Some(older) = older {
        rows.push(Row { more: Some(crate::Ask::ArchivedPrivate(channel, older)), ..Row::said("older private threads") });
    }
    Ok(rows)
}

async fn handle_command(
    rest: Arc<Rest>,
    cache: CacheView,
    store: Option<Store>,
    command: Command,
    events: mpsc::Sender<ClientEvent>,
    outbound: mpsc::UnboundedSender<Value>,
) {
    // history says who wrote it, and not what they are called in the server or their roles there
    let ask_about = |found: Option<(GuildId, Vec<crate::UserId>)>| {
        for (guild, some) in found.iter().flat_map(|(guild, all)| all.chunks(100).map(move |some| (guild, some))) {
            let _ = outbound.send(gateway::who_are(&guild.to_string(), some));
        }
    };
    let fail = |nonce: String, error: Error| async {
        let _ = events.send(ClientEvent::CommandFailed { nonce, error }).await;
    };

    match command {
        Command::SendMessage { nonce, channel_id, content, reply_to } => {
            match rest.send_message(channel_id, &content, reply_to, &nonce).await {
                Ok(message) => {
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: Some(Box::new(message)) })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditMessage { nonce, channel_id, message_id, content } => {
            match rest.edit_message(channel_id, message_id, &content).await {
                Ok(message) => {
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: Some(Box::new(message)) })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::DeleteMessage { nonce, channel_id, message_id } => {
            match rest.delete_message(channel_id, message_id).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // a kick is a request discord answers with nothing at all. the guild member remove it
        // sends over the gateway is what tells everybody, including this client, that it
        // happened, so the answer here is the one every command with nothing to show gives,
        // and no event is invented to carry a confirmation the server never sent
        Command::KickMember { nonce, guild_id, user_id } => {
            match rest.kick_member(guild_id, user_id).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // a ban and a lift are the same shape as a kick: discord answers with no body, and the
        // gateway's ban add and ban remove are what say it happened
        Command::BanMember { nonce, guild_id, user_id, reason } => {
            match rest.ban_member(guild_id, user_id, reason.as_deref()).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::UnbanMember { nonce, guild_id, user_id } => {
            match rest.unban_member(guild_id, user_id).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // the list is the first of these that has something to say back, so it answers with an
        // event carrying what discord sent rather than with CommandOk, which says nothing
        Command::ListBans { nonce, guild_id } => match rest.bans(guild_id).await {
            Ok(bans) => {
                let _ = events.send(ClientEvent::Bans { nonce, guild_id, bans }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Webhooks { nonce, channel_id, guild_id } => {
            let done = match (channel_id, guild_id) {
                (Some(channel_id), _) => rest.webhooks(channel_id).await,
                (None, Some(guild_id)) => rest.guild_webhooks(guild_id).await,
                _ => Err(Error::Internal("a webhook list with no channel and no guild".to_owned())),
            };
            match done {
                Ok(webhooks) => {
                    let _ = events.send(ClientEvent::Webhooks { nonce, webhooks }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::WelcomeScreen { nonce, guild_id } => match rest.welcome_screen(guild_id).await {
            Ok(screen) => {
                let _ = events.send(ClientEvent::WelcomeScreen { nonce, guild_id, screen }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // the answer is the whole screen, so it is handed back rather than dropped: the list
        // discord kept is the one that was asked for, and a caller that guessed would guess
        Command::EditWelcomeScreen { nonce, guild_id, edit } => {
            match rest.edit_welcome_screen(guild_id, &edit).await {
                Ok(screen) => {
                    let _ = events.send(ClientEvent::WelcomeScreen { nonce, guild_id, screen }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::Invites { nonce, channel_id } => match rest.invites(channel_id).await {
            Ok(invites) => {
                let _ = events.send(ClientEvent::Invites { nonce, channel_id, invites }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // discord answers a revoked invite with no body
        Command::RevokeInvite { nonce, code } => match rest.revoke_invite(&code).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::ScheduledEvents { nonce, guild_id } => match rest.scheduled_events(guild_id).await {
            Ok(events) => {
                let _ = events.send(ClientEvent::ScheduledEvents { nonce, guild_id, events }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::ScheduledEventCreate { nonce, guild_id, name, description, start, end, location } => {
            match rest
                .create_scheduled_event(
                    guild_id,
                    &name,
                    description.as_deref(),
                    &start,
                    end.as_deref(),
                    &location,
                )
                .await
            {
                Ok(event) => {
                    let _ = events.send(ClientEvent::ScheduledEventChanged { nonce, event }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ScheduledEventEdit { nonce, guild_id, event, edit } => {
            match rest.edit_scheduled_event(guild_id, &event, &edit).await {
                Ok(changed) => {
                    let _ = events.send(ClientEvent::ScheduledEventChanged { nonce, event: changed }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ScheduledEventDelete { nonce, guild_id, event } => {
            match rest.delete_scheduled_event(guild_id, &event).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // discord answers this one with no body at all, so there is nothing to carry back
        Command::CustomStatus { nonce, text, emoji, expires_at } => {
            match rest
                .set_custom_status(text.as_deref(), emoji.as_deref(), expires_at.as_deref())
                .await
            {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ForwardMessage { nonce, channel_id, message_id, from } => {
            match rest.forward_message(channel_id, message_id, from, &nonce).await {
                Ok(message) => {
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: Some(Box::new(message)) })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::SendPoll { nonce, channel_id, question, answers, hours, multiselect } => {
            match rest
                .send_poll(channel_id, &question, &answers, hours, multiselect, &nonce)
                .await
            {
                Ok(message) => {
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: Some(Box::new(message)) })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::BoostSlots { nonce } => match rest.boost_slots().await {
            Ok(slots) => {
                let _ = events.send(ClientEvent::BoostSlots { nonce, slots }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // a boost answers with nothing: the gateway sends GUILD_UPDATE with the new count
        Command::Boost { nonce, guild_id, slot } => match rest.boost(guild_id, &slot).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::InvitePreview { nonce, code } => match rest.invite(&code).await {
            Ok(invite) => {
                let _ = events.send(ClientEvent::InvitePreview { nonce, invite }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // joining answers with nothing: the gateway sends GUILD_CREATE for the new server,
        // which is how every other server in the list arrived
        Command::AcceptInvite { nonce, code } => match rest.accept_invite(&code).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::StickerCreate { nonce, guild_id, name, description, tags, picture } => {
            match rest.create_sticker(guild_id, &name, &description, &tags, &picture).await {
                Ok(sticker) => {
                    let _ = events.send(ClientEvent::StickerChanged { nonce, sticker }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::StickerEdit { nonce, guild_id, sticker, edit } => {
            match rest.edit_sticker(guild_id, &sticker, &edit).await {
                Ok(changed) => {
                    let _ = events.send(ClientEvent::StickerChanged { nonce, sticker: changed }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::StickerDelete { nonce, guild_id, sticker } => {
            match rest.delete_sticker(guild_id, &sticker).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // the three emoji commands answer with nothing rather than with the emoji: the gateway
        // announces GUILD_EMOJIS_UPDATE to every client, this one included, and a second copy of
        // the same change travelling by a different road is how the two get out of step
        Command::EmojiCreate { nonce, guild_id, name, image, roles } => {
            match rest.create_emoji(guild_id, &name, &image, roles.as_deref()).await {
                Ok(_) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EmojiEdit { nonce, guild_id, emoji, edit } => {
            match rest.edit_emoji(guild_id, emoji, &edit).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EmojiDelete { nonce, guild_id, emoji } => {
            match rest.delete_emoji(guild_id, emoji).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::WebhookCreate { nonce, channel_id, name, avatar } => {
            match rest.create_webhook(channel_id, &name, avatar.as_deref()).await {
                Ok((webhook, url)) => {
                    let _ = events.send(ClientEvent::WebhookUrl { nonce, webhook, url }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditWebhook { nonce, webhook, edit } => {
            match rest.edit_webhook(webhook, &edit).await {
                Ok(webhook) => {
                    let _ = events.send(ClientEvent::WebhookChanged { nonce, webhook }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::DeleteWebhook { nonce, webhook } => match rest.delete_webhook(webhook).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::AutoModRules { nonce, guild_id } => match rest.auto_mod_rules(guild_id).await {
            Ok(rules) => {
                let _ = events.send(ClientEvent::AutoModRules { nonce, guild_id, rules }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // the same split as a channel and a role: making one needs the trigger type, changing
        // one needs the rule, and both answer with the rule as it now is
        Command::AutoModRule { nonce, guild_id, rule, trigger_type, edit } => {
            let done = match (rule, trigger_type) {
                (None, Some(trigger_type)) => rest.create_auto_mod_rule(guild_id, trigger_type, &edit).await,
                (Some(rule), _) => rest.edit_auto_mod_rule(guild_id, rule, &edit).await,
                _ => Err(Error::Internal("an auto-mod rule with no rule and no trigger type".to_owned())),
            };
            match done {
                Ok(rule) => {
                    let _ = events.send(ClientEvent::AutoModRuleChanged { nonce, rule }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::DeleteAutoModRule { nonce, guild_id, rule } => {
            match rest.delete_auto_mod_rule(guild_id, rule).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::AuditLog { nonce, guild_id, before } => {
            match rest.audit_log(guild_id, before, None).await {
                Ok(page) => {
                    let _ = events.send(ClientEvent::AuditLog { nonce, guild_id, page }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // the answer is the guild and it is not carried anywhere: the gateway's GUILD_UPDATE is
        // what tells the interface, and a second copy through an event would be two answers to
        // one question. the same shape as a nickname
        Command::EditGuild { nonce, guild_id, edit } => match rest.edit_guild(guild_id, &edit).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // the same split as a role: making one needs the guild and the type, changing one needs
        // the channel, and both answer with the channel as it now is
        Command::ChannelEdit { nonce, guild_id, channel_id, kind, edit } => {
            let done = match (guild_id, channel_id, kind) {
                (Some(guild_id), None, Some(kind)) => rest.create_channel(guild_id, kind, &edit).await,
                (None, Some(channel_id), _) => rest.edit_channel(channel_id, &edit).await,
                // a command that says neither which channel nor which guild and type is a
                // mistake in the caller rather than something discord can be asked
                _ => Err(Error::Internal("a channel edit with no channel and no guild".to_owned())),
            };
            match done {
                Ok(channel) => {
                    let _ = events.send(ClientEvent::ChannelChanged { nonce, channel }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::SetPermission { nonce, channel_id, overwrite, kind, allow, deny } => {
            match rest.set_permission(channel_id, overwrite, kind, &allow, &deny).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ClearPermission { nonce, channel_id, overwrite } => {
            match rest.clear_permission(channel_id, overwrite).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ReorderChannels { nonce, guild_id, positions } => {
            match rest.reorder_channels(guild_id, &positions).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::DeleteChannel { nonce, channel_id } => {
            match rest.delete_channel(channel_id).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // making a role and changing one are the same request with one field different, and
        // both answer with the role as it now is, so both answer with the same event
        Command::RoleEdit { nonce, guild_id, role_id, edit } => {
            let done = match role_id {
                Some(role_id) => rest.edit_role(guild_id, role_id, &edit).await,
                None => rest.create_role(guild_id, &edit).await,
            };
            match done {
                Ok(role) => {
                    let _ = events.send(ClientEvent::RoleChanged { nonce, guild_id, role }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::DeleteRole { nonce, guild_id, role_id } => {
            match rest.delete_role(guild_id, role_id).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::MemberRole { nonce, guild_id, user_id, role_id, on } => {
            match rest.member_role(guild_id, user_id, role_id, on).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::ListRoles { nonce, guild_id } => match rest.roles(guild_id).await {
            Ok(roles) => {
                let _ = events.send(ClientEvent::Roles { nonce, guild_id, roles }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        // a person chooses how long ("ten minutes"), and this is what knows what time it is, so
        // the duration becomes an instant here rather than in the interface or in the request
        Command::TimeOutMember { nonce, guild_id, user_id, seconds, reason } => {
            let until = seconds.map(|left| now_seconds() + i64::try_from(left).unwrap_or(i64::MAX));
            match rest.time_out_member(guild_id, user_id, until, reason.as_deref()).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        // no toggle here: an ordinary reaction is put on and taken off by the same key, and a
        // burst is a different thing to ask for, so it is always put on
        Command::BurstReaction { nonce, channel_id, message_id, emoji } => {
            match rest.add_burst_reaction(channel_id, message_id, &emoji).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::AddReaction { nonce, channel_id, message_id, emoji } => {
            // picking one you already put there takes it back
            let mine = cache.read(|cache| {
                let reactions = cache.message(channel_id, message_id).and_then(|message| message.reactions.as_ref());
                reactions.is_some_and(|list| list.iter().any(|r| r.me && r.emoji.reaction_text() == emoji))
            });
            let done = if mine {
                rest.remove_reaction(channel_id, message_id, &emoji).await
            } else {
                rest.add_reaction(channel_id, message_id, &emoji).await
            };
            match done {
                Ok(()) => {
                    // known at once, or the same one picked again before discord has said so
                    // would be put on twice and never taken off
                    let (name, id) = match emoji.rsplit_once(':') {
                        Some((name, id)) if id.parse::<u64>().is_ok() => (name, Some(id)),
                        _ => (emoji.as_str(), None),
                    };
                    let body = serde_json::json!({ "channel_id": channel_id.to_string(), "message_id": message_id.to_string(),
                        "user_id": cache.read(|cache| cache.me().map(|me| me.id.to_string())), "emoji": { "id": id, "name": name } });
                    let what = if mine { "MESSAGE_REACTION_REMOVE" } else { "MESSAGE_REACTION_ADD" };
                    if let Some(event) = apply_dispatch(&cache, what, &body) {
                        let _ = events.send(event).await;
                    }
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::RemoveReaction { nonce, channel_id, message_id, emoji } => {
            match rest.remove_reaction(channel_id, message_id, &emoji).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::AckGuild { nonce, guild_id } => {
            let read = cache.read(|cache| cache.to_read(guild_id));
            match rest.ack_many(&read).await {
                Ok(()) => {
                    for (channel, message) in &read {
                        let body = serde_json::json!({ "channel_id": channel.to_string(), "message_id": message.to_string() });
                        let _ = cache.writer().write().expect("cache lock poisoned").apply("MESSAGE_ACK", &body);
                    }
                    let _ = events.send(ClientEvent::GuildAcked { guild_id }).await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::CreateThread { nonce, channel_id, message_id, name } => {
            match rest.create_thread(channel_id, message_id, &name).await {
                Ok(thread) => {
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        // a Channel always serialises: the fallback is unreachable, and a
                        // null frame would be the loudest way to fail if it ever were not
                        let _ = guard.apply(
                            "CHANNEL_CREATE",
                            &serde_json::to_value(&thread).unwrap_or(Value::Null),
                        );
                    }
                    let _ = events
                        .send(ClientEvent::ThreadCreated {
                            thread_id: thread.id,
                            name: thread.display_name(),
                            parent_id: channel_id,
                        })
                        .await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::SetGuildFolders { nonce, folders } => {
            match rest.update_guild_folders(&folders).await {
                Ok(()) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditPronouns { nonce, pronouns } => match rest.edit_pronouns(&pronouns).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::OwnProfile { nonce, guild } => {
            let me = cache.read(|cache| cache.me().cloned());
            let Some(me) = me else {
                let _ = events
                    .send(ClientEvent::CommandFailed {
                        nonce,
                        error: crate::Error::Internal("no account is signed in yet".to_owned()),
                    })
                    .await;
                return;
            };
            match rest.user_profile(me.id).await {
                Ok(profile) => {
                    let _ = events
                        .send(ClientEvent::OwnProfile {
                            bio: profile.bio.clone(),
                            pronouns: profile.pronouns.clone(),
                        })
                        .await;
                    // a server keeps its own pronouns, so the server being read is asked
                    // as well; a server that will not answer leaves the card saying what an
                    // empty answer does, which is what it said before
                    if let Some(guild) = guild
                        && let Ok(shown) = rest.guild_profile(me.id, &guild).await
                    {
                        let _ = events
                            .send(ClientEvent::OwnGuildProfile { guild, pronouns: shown.pronouns })
                            .await;
                    }
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditBio { nonce, bio } => {
            match rest.edit_bio(&bio).await {
                Ok(_) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditAvatar { nonce, data_uri } => match rest.edit_avatar(&data_uri).await {
            Ok(_) => {
                // the gateway sends the change back as well, so nothing is patched
                // into the cache here: one answer, from one place
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::EditDisplayName { nonce, name } => {
            match rest.edit_display_name(&name).await {
                Ok(_) => {
                    // the gateway sends the change back as well, so nothing is patched
                    // into the cache here: one answer, from one place
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::EditThread { nonce, channel_id, name, archived } => {
            match rest.modify_thread(channel_id, name.as_deref(), archived).await {
                Ok(channel) => {
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        // the gateway sends the same change, but the answer to this call is
                        // the thread as it now is, so the list is right before the event lands
                        let _ = guard.apply(
                            "CHANNEL_UPDATE",
                            &serde_json::to_value(&channel).unwrap_or(Value::Null),
                        );
                    }
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::CreateGroupDm { nonce, users } => {
            match rest.create_group_dm(&users).await {
                Ok(channel) => {
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        let _ = guard.apply(
                            "CHANNEL_CREATE",
                            &serde_json::to_value(&channel).unwrap_or(Value::Null),
                        );
                    }
                    // the dm list is what the rail shows, so it is refreshed rather
                    // than guessed at
                    match rest.direct_messages().await {
                        Ok(channels) => {
                            let _ = events
                                .send(ClientEvent::DirectMessages {
                                    channels: channels.into_iter().map(Box::new).collect(),
                                })
                                .await;
                        }
                        // the group is made and the rail keeps what it has, with the reason kept
                        Err(error) => {
                            crate::diary::note(|| format!("the direct messages were not read: {}", error.message()))
                        }
                    }
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::OpenDirectMessage { nonce, user_id } => {
            match rest.create_dm(user_id).await {
                Ok(channel) => {
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        // a Channel always serialises: the fallback is unreachable, and a null
                        // frame would be the loudest way to fail if it ever were not
                        let _ = guard.apply(
                            "CHANNEL_CREATE",
                            &serde_json::to_value(&channel).unwrap_or(Value::Null),
                        );
                    }
                    match rest.direct_messages().await {
                        Ok(channels) => {
                            let _ = events
                                .send(ClientEvent::DirectMessages {
                                    channels: channels.into_iter().map(Box::new).collect(),
                                })
                                .await;
                        }
                        // the conversation is made and the rail keeps what it has, with the
                        // reason kept: the same failure gets the same line as it does above
                        Err(error) => {
                            crate::diary::note(|| format!("the direct messages were not read: {}", error.message()))
                        }
                    }
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: None })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::SendAttachment { nonce, channel_id, paths, content, reply_to } => {
            let paths: Vec<std::path::PathBuf> =
                paths.into_iter().map(std::path::PathBuf::from).collect();
            let most = cache.read(|cache| cache.limits(channel_id)).file;
            match rest.upload_message(channel_id, &paths, &content, reply_to, &nonce, most).await {
                Ok(message) => {
                    let _ = events
                        .send(ClientEvent::CommandOk { nonce, message: Some(Box::new(message)) })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchDirectMessages { nonce } => {
            match rest.direct_messages().await {
                Ok(channels) => {
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        for channel in &channels {
                            let _ = guard.apply("CHANNEL_CREATE", &serde_json::to_value(channel).unwrap_or(Value::Null));
                        }
                    }
                    let _ = events
                        .send(ClientEvent::DirectMessages {
                            channels: channels.into_iter().map(Box::new).collect(),
                        })
                        .await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchPins { nonce, channel_id } => {
            match rest.pins(channel_id).await {
                Ok(messages) => {
                    let _ = events
                        .send(ClientEvent::Pins {
                            channel_id,
                            messages: messages.into_iter().map(Box::new).collect(),
                        })
                        .await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                    // they are on screen now. discord says so to this session as well, which is
                    // what takes the mark away
                    if cache.read(|cache| cache.has_new_pins(channel_id))
                        && let Err(err) = rest.ack_pins(channel_id).await
                    {
                        crate::diary::note(|| format!("the pins could not be marked seen: {err}"));
                    }
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchPostPreview { nonce, channel_id } => {
            // from the beginning of the thread: the starter message is the one with
            // the picture, and it is the oldest message the thread has
            match rest
                .channel_messages(channel_id, None, Some(crate::ids::MessageId(0)), 1)
                .await
            {
                Ok(messages) => {
                    let starter = messages.first();
                    let _ = events
                        .send(ClientEvent::PostPreview {
                            channel_id,
                            message_id: starter.map(|message| message.id).unwrap_or_default(),
                            url: starter
                                .and_then(|message| message.attachments.first())
                                .map(|attachment| attachment.url.clone())
                                .filter(|url| !url.is_empty()),
                            filename: starter
                                .and_then(|message| message.attachments.first())
                                .map(|attachment| attachment.filename.clone()),
                            text: starter
                                .map(|message| message.content.clone())
                                .unwrap_or_default(),
                        })
                        .await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchOnboarding { nonce, guild } => {
            match rest.onboarding(guild).await {
                Ok(answer) => {
                    cache
                        .writer()
                        .write()
                        .expect("cache lock poisoned")
                        .keep_onboarding(guild, &answer);
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchSmall { url } => {
            let path = small(store.as_ref(), &rest, &url).await;
            let _ = events.send(ClientEvent::SmallReady { url, path }).await;
        }
        Command::FetchAttachment { nonce, message_id, url, filename, keep } => {
            let Some(store) = store.as_ref() else {
                let reason = "there is no cache directory to keep files in".to_owned();
                let _ = events.send(ClientEvent::AttachmentFailed { message_id, url, reason }).await;
                return;
            };
            let directory = match store.media_dir() {
                Ok(directory) => directory,
                Err(error) => {
                    let reason = error.message();
                    let _ = events.send(ClientEvent::AttachmentFailed { message_id, url, reason }).await;
                    return;
                }
            };
            let path = directory.join(kept_name(message_id, &url, &filename));
            // the name is only there once the whole file has come, because it is written beside
            // it and moved into place - so finding it is finding all of it, an empty file
            // included. asking for a size above nought fetched every genuinely empty attachment
            // again each time it was asked for
            if path.metadata().is_ok_and(|file| file.is_file()) {
                let path = path.to_string_lossy().into_owned();
                let _ = events.send(ClientEvent::AttachmentReady { message_id, url, path }).await;
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                return;
            }
            // a picture that is only drawn is not worth any amount of memory, and a file somebody
            // asked to keep is wanted whatever it weighs
            // half a file is not a file. what comes is written beside it and put in its place
            // only once all of it has come, so the check above can trust a file it finds: a
            // connection that went in the middle leaves nothing that looks finished
            let part = path.with_extension("part");
            let came = if keep {
                // each piece as it lands, so the row can say how far it has got. a progress
                // note that cannot be sent is dropped rather than waited on: the next one is
                // a moment away and the file is the thing worth keeping
                let progress = events.clone();
                let said = filename.clone();
                rest.download_to_with(&url, &part, move |got, total| {
                    let _ = progress.try_send(ClientEvent::AttachmentProgress {
                        filename: said.clone(),
                        got,
                        total,
                    });
                })
                .await
            } else {
                rest.download(&url).await.and_then(|bytes| Ok(std::fs::write(&part, &bytes)?))
            };
            match came.map_err(crate::Error::from).and_then(|()| {
                std::fs::rename(&part, &path).map_err(crate::Error::from)
            }) {
                Ok(()) => {
                    let path = path.to_string_lossy().into_owned();
                    let _ = events.send(ClientEvent::AttachmentReady { message_id, url, path }).await;
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => {
                    let _ = std::fs::remove_file(&part);
                    let reason = error.message();
                    crate::diary::note(|| {
                        let host = url.split('/').nth(2).unwrap_or_default();
                        format!("a file from {host} did not come: {reason}")
                    });
                    let _ = events
                        .send(ClientEvent::AttachmentFailed { message_id, url, reason })
                        .await;
                }
            }
        }
        Command::FetchHistory { channel_id, before, after, limit } => {
            cache.writer().write().expect("cache lock poisoned").open(channel_id);
            // what the store already has goes on screen first: a restart, or a slow
            // network, should not mean an empty channel for a second
            if before.is_none() && after.is_none() {
                if let Some(store) = &store {
                    // a cache that cannot be read costs the first frame, not the channel: the
                    // page from the network is on its way either way, so this is silence that
                    // is right
                    if let Ok(known) = store.recent(channel_id, limit as usize) {
                        if !known.is_empty() {
                            {
                                let writer = cache.writer();
                                let mut guard = writer.write().expect("cache lock poisoned");
                                for message in &known {
                                    // what is held already is at least as new as the file
                                    if guard.message(channel_id, message.id).is_some() {
                                        continue;
                                    }
                                    let body =
                                        serde_json::to_value(message).unwrap_or(Value::Null);
                                    let _ = guard.keep_message(&body);
                                }
                            }
                            // the file this page came out of knows whether its top was cut off
                            let begins_here = store.begins_here(channel_id).ok();
                            let _ = events
                                .send(ClientEvent::HistoryPage {
                                    channel_id,
                                    messages: known,
                                    more: true,
                                    begins_here,
                                })
                                .await;
                        }
                    }
                }
            }

            let held = |cache: &Cache| cache.messages(channel_id, 1).last().map(|message| message.id);
            let known = cache.read(held);
            match rest.channel_messages(channel_id, before, after, limit).await {
                Ok(mut messages) => {
                    let more = messages.len() as u8 >= limit;
                    messages.reverse();
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        let at = match (before, after) {
                            (Some(id), _) => Page::Before(id),
                            (None, Some(id)) => Page::After(id),
                            (None, None) => Page::Newest(known),
                        };
                        guard.keep_page(channel_id, &messages, at);
                        ask_about(guard.strangers(channel_id, &messages));
                    }
                    if let Some(store) = &store {
                        kept(store.append_page(&messages));
                        if before.is_none() && after.is_none() {
                            kept(store.forget_after(&messages, known));
                        }
                    }
                    let _ = events
                        .send(ClientEvent::HistoryPage { channel_id, messages, more, begins_here: None })
                        .await;
                    if let Some(last) = cache.read(|cache| cache.overtaken(channel_id)) {
                        let reading = Reading::default();
                        reading.lock().expect("marks lock poisoned").insert(channel_id, last);
                        mark_read(rest, cache, events, reading, channel_id).await;
                    }
                }
                Err(error) => fail(String::new(), error).await,
            }
        }
        Command::FetchThreads { nonce, guild_id } => {
            // discord only lists a server's threads for bots. the ones this account is in come
            // with the server, and the rest as their channels are looked at
            // opening a server is when its questions matter, so that is when it is asked what
            // they are. a server nobody has asked about is owed nothing, which is why the ask
            // has to come from somewhere. it goes before the threads answer, so whoever asked
            // for the server gets both in the one hand
            // a server that will not answer about its questions costs the questions, not the
            // threads: those are in the cache and go to the screen either way
            if cache.read(|cache| cache.onboarding(guild_id).is_none())
                && let Ok(answer) = rest.onboarding(guild_id).await
            {
                cache
                    .writer()
                    .write()
                    .expect("cache lock poisoned")
                    .keep_onboarding(guild_id, &answer);
            }
            let threads = cache.read(|cache| cache.threads(guild_id));
            let _ = events.send(ClientEvent::Threads { nonce, guild_id, threads }).await;
        }
        Command::JumpToMessage { channel_id, message_id, limit } => {
            cache.writer().write().expect("cache lock poisoned").open(channel_id);
            match rest.channel_messages_around(channel_id, message_id, limit).await {
                Ok(mut messages) => {
                    messages.reverse();
                    // the cache is what the interface draws from, so the page goes in
                    // there rather than down the event stream: the next frame has it,
                    // and the jump that asked for it lands on it
                    {
                        let writer = cache.writer();
                        let mut guard = writer.write().expect("cache lock poisoned");
                        guard.keep_page(channel_id, &messages, Page::Around);
                        ask_about(guard.strangers(channel_id, &messages));
                    }
                    if let Some(store) = &store {
                        kept(store.append_page(&messages));
                    }
                    let _ = events.send(ClientEvent::Jumped { channel_id, message_id, read: true }).await;
                }
                Err(error) => {
                    fail(String::new(), error).await;
                    let _ = events.send(ClientEvent::Jumped { channel_id, message_id, read: false }).await;
                }
            }
        }
        // asked for over the gateway, before it gets here
        Command::FetchMembers { .. } => {}
        Command::Chore { nonce, chore: crate::Chore::Read(channel) } => {
            let newest = cache.read(|cache| cache.channel(channel).and_then(|c| c.last_message_id));
            // a channel the cache has nothing for has nothing to mark, and that is still an
            // answer: every other command here tells whoever asked, and a caller waiting on a
            // number that never comes back is the quiet this file is written to avoid
            let Some(newest) = newest else {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                return;
            };
            match rest.ack(channel, newest).await {
                Ok(()) => {
                    let body = serde_json::json!({ "channel_id": channel.to_string(), "message_id": newest.to_string() });
                    let _ = cache.writer().write().expect("cache lock poisoned").apply("MESSAGE_ACK", &body);
                    let _ = events
                        .send(ClientEvent::ReadStateUpdated { channel_id: channel, last_message_id: Some(newest), mention_count: 0 })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::Chore { nonce, chore } => match rest.chore(chore).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Ask { nonce, ask } => match answer(&rest, &cache, ask).await {
            Ok(rows) => {
                let _ = events.send(ClientEvent::Answer { rows }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Nickname { nonce, guild_id, nick } => match rest.nickname(guild_id, &nick).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::GuildPronouns { nonce, guild_id, pronouns } => match rest.guild_pronouns(guild_id, &pronouns).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Note { nonce, user_id, note } => match rest.set_note(user_id, &note).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Aloud { nonce, channel_id, content } => match rest.send_aloud(channel_id, &content).await {
            Ok(()) => {
                let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::Typing { channel_id } => {
            // it is gone in ten seconds either way, and nobody asked for it by hand
            let _ = rest.typing(channel_id).await;
        }
        Command::Search { nonce, channel_id, query, limit } => {
            let parsed = crate::search::Query::parse(&query);
            let mut pool: Vec<Message> = cache.read(|cache| cache.messages(channel_id, 500));
            if let Some(store) = &store {
                match store.recent(channel_id, 500) {
                    Ok(history) => {
                        let held: std::collections::HashSet<MessageId> = pool.iter().map(|message| message.id).collect();
                        pool.extend(history.into_iter().filter(|message| !held.contains(&message.id)));
                    }
                    Err(err) => tracing::warn!(%err, "store search failed"),
                }
            }
            let messages = crate::search::search(&parsed, &pool, limit.max(1) as usize);
            let _ = events
                .send(ClientEvent::SearchResults { nonce, channel_id, query, messages })
                .await;
        }
        Command::VotePoll { nonce, channel_id, message_id, answer } => {
            let (was, now) = cache.read(|cache| cache.votes(channel_id, message_id, answer));
            match rest.vote_poll(channel_id, message_id, &now).await {
                Ok(()) => {
                    let me = cache.read(|cache| cache.me().map(|me| me.id.to_string()));
                    let taken = was.iter().filter(|id| !now.contains(id)).map(|id| ("MESSAGE_POLL_VOTE_REMOVE", id));
                    let given = now.iter().filter(|id| !was.contains(id)).map(|id| ("MESSAGE_POLL_VOTE_ADD", id));
                    for (name, answer) in taken.chain(given) {
                        let body = serde_json::json!({ "channel_id": channel_id.to_string(),
                            "message_id": message_id.to_string(), "user_id": me, "answer_id": answer });
                        if let Some(event) = apply_dispatch(&cache, name, &body) {
                            let _ = events.send(event).await;
                        }
                    }
                    // the vote went through, and whatever asked for it is told so
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchForumPosts { nonce, channel_id, before: Some(before) } => {
            let (posts, older) = match rest.forum_posts(channel_id, Some(&before)).await {
                Ok(page) => page,
                // it is said, and can be asked for again
                Err(error) => {
                    fail(nonce, error).await;
                    (Vec::new(), Some(before))
                }
            };
            let posts = posts.into_iter().map(Box::new).collect();
            let _ = events.send(ClientEvent::OlderPosts { channel_id, posts, older }).await;
        }
        Command::FetchForumPosts { nonce, channel_id, before: None } => {
            match rest.forum_posts(channel_id, None).await {
                Ok((posts, older)) => {
                    // the forum itself carries the tags and the sort order. a forum
                    // whose channel will not load still lists its posts, just without
                    // tag names to show
                    let (tags, by_activity) = match rest.channel(channel_id).await {
                        Ok(channel) => (channel.available_tags.clone(), channel.sorts_by_activity()),
                        Err(_) => (Vec::new(), true),
                    };
                    let posts = cache.read(|cache| cache.posts(channel_id, posts, by_activity));
                    let posts = posts.into_iter().map(Box::new).collect();
                    let _ = events
                        .send(ClientEvent::ForumPosts { channel_id, posts, tags, by_activity, older })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::CreateForumPost { nonce, channel_id, title, body, tags } => {
            match rest.create_forum_post(channel_id, &title, &body, &tags).await {
                Ok(post) => {
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                    let _ = events
                        .send(ClientEvent::ThreadCreated {
                            thread_id: post.id,
                            name: post.display_name(),
                            parent_id: channel_id,
                        })
                        .await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::JoinVoice { .. } => {}
        Command::SetDeaf { .. } => {}
        Command::ShareScreen { .. } => {}
        Command::Camera { .. } | Command::WatchShare { .. } => {}
        // both are handled above, because they touch the call's map rather than the rest
        Command::MutePerson { .. } | Command::PersonVolume { .. } => {}
        Command::Talking { .. } => {}
        Command::NoiseSuppression { .. } => {}
        Command::FetchCommands { .. } | Command::RunCommand { .. } | Command::CompleteCommand { .. } => {}
        Command::FetchStickers { guild_id } => {
            // the guild's own stickers first, then the packs discord ships. a
            // pack list that fails still leaves the guild's own on offer
            let mut stickers = Vec::new();
            if let Some(guild) = guild_id
                && let Ok(mut own) = rest.guild_stickers(guild).await
            {
                stickers.append(&mut own);
            }
            if let Ok(mut packs) = rest.sticker_packs().await {
                stickers.append(&mut packs);
            }
            let _ = events.send(ClientEvent::Stickers { stickers }).await;
        }
        Command::CreateInvite { nonce, channel_id } => match rest.create_invite(channel_id).await {
            Ok(code) => {
                let _ = events.send(ClientEvent::Invite { nonce, code }).await;
            }
            Err(error) => fail(nonce, error).await,
        },
        Command::SendSticker { nonce, channel_id, sticker_id } => {
            match rest.send_sticker(channel_id, &sticker_id, &nonce).await {
                // the sticker call answers with the message it made, and nothing here wants
                // it: the conversation is told by the gateway's own MESSAGE_CREATE, so this is
                // fire and forget and the arm says so rather than binding what it drops
                Ok(_) => {
                    // it went through, and whatever asked for it is told so
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::PinMessage { nonce, channel_id, message_id, pinned } => {
            match rest.pin_message(channel_id, message_id, pinned).await {
                Ok(()) => {
                    // the pin list is what changed, so it is asked for again and the picker is
                    // right the next time it opens. a read that fails leaves the list it already
                    // had, and the reason is kept rather than dropped
                    match rest.pins(channel_id).await {
                        Ok(messages) => {
                            let messages = messages.into_iter().map(Box::new).collect();
                            let _ = events.send(ClientEvent::Pins { channel_id, messages }).await;
                        }
                        Err(error) => {
                            crate::diary::note(|| format!("the pin list was not read: {}", error.message()))
                        }
                    }
                    let _ = events.send(ClientEvent::CommandOk { nonce, message: None }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::FetchGifCategories => {
            // a picker that asked and heard nothing stays empty with nothing said about why,
            // so a failure is answered with no categories rather than with silence
            let categories = match rest.gif_categories().await {
                Ok(categories) => categories,
                Err(error) => {
                    crate::diary::note(|| format!("the gif categories were not read: {}", error.message()));
                    Vec::new()
                }
            };
            let _ = events.send(ClientEvent::GifCategories { categories }).await;
        }
        Command::SearchGifs { nonce, query } => {
            let wanted = query.trim();
            let result = if wanted.is_empty() {
                // the picker opens on what is trending, and the answer that carries the
                // categories its strip offers is a different one, so both are asked for
                if let Ok(categories) = rest.gif_categories().await {
                    let _ = events.send(ClientEvent::GifCategories { categories }).await;
                }
                rest.gif_trending(48).await
            } else {
                rest.gif_search(wanted, 48).await
            };
            match result {
                Ok(gifs) => {
                    let _ = events.send(ClientEvent::Gifs { nonce, query, gifs }).await;
                }
                Err(error) => fail(nonce, error).await,
            }
        }
        Command::SetPresence { .. } | Command::Playing(_) | Command::AckMessage { .. } => {}
        Command::Shutdown => {}
    }
}

/// a channel's name, without touching the cache
pub fn channel_title(channel: &Channel) -> String {
    channel.display_name()
}

#[cfg(test)]
mod tests {

    #[tokio::test]
    async fn opening_a_server_asks_what_it_asks_people_when_they_join() {
        let prompts = json!({ "prompts": [{ "id": "1", "title": "what do you do", "type": 0,
            "required": true, "options": [{ "id": "10", "title": "make things" }] }] })
            .to_string()
            .leak();
        let (base, _asked) = answering(Box::leak(Box::new([("GET /guilds/10/onboarding", &*prompts)]))).await;
        let mut bench = bench_with(&base, None);
        bench
            .commands
            .send(Command::FetchThreads { nonce: "t".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(came, ClientEvent::Threads { .. }));
        // the ask is made before the threads answer is sent, so by the time that is in hand the
        // questions are in the cache
        let kept = bench.cache.read(|cache| cache.onboarding(GuildId(10)).map(<[_]>::len));
        assert_eq!(kept, Some(1), "the questions the server asks");
    }

    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_vote_and_a_sticker_answer_the_nonce_they_were_sent_with() {
        // a sticker send is answered with the message it made, and this is that answer: the arm
        // this test is about is the one that runs when the call works. a mock that refused it
        // only ever reached the error arm, which answered the nonce even before the fix
        let (base, _asked) = answering(&[(
            "POST /channels/7/messages",
            r#"{ "id": "5", "channel_id": "7", "author": { "id": "1", "username": "me" } }"#,
        )])
        .await;
        let mut bench = bench(&base);
        let asked = [
            Command::VotePoll { nonce: "v".into(), channel_id: ChannelId(7), message_id: MessageId(5), answer: 1 },
            Command::SendSticker { nonce: "s".into(), channel_id: ChannelId(7), sticker_id: "5".into() },
        ];
        for command in asked {
            let nonce = match &command {
                Command::VotePoll { nonce, .. } | Command::SendSticker { nonce, .. } => nonce.clone(),
                _ => unreachable!("only the two that used to answer on failure alone"),
            };
            bench.commands.send(command).await.unwrap();
            let mut answered = false;
            for _ in 0..8 {
                let came = tokio::time::timeout(std::time::Duration::from_secs(2), bench.events.recv())
                    .await
                    .expect("nothing came of it")
                    .unwrap();
                if matches!(&came, ClientEvent::CommandOk { nonce: sent, .. } if *sent == nonce) {
                    answered = true;
                    break;
                }
            }
            assert!(answered, "the {nonce} was never answered");
        }
    }

    #[tokio::test]
    async fn an_invite_comes_back_with_the_code_that_was_made() {
        let (base, _asked) = answering(&[(
            "POST /channels/7/invites",
            r#"{ "code": "abc123", "channel": { "id": "7" } }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::CreateInvite { nonce: "i".into(), channel_id: ChannelId(7) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match came {
            ClientEvent::Invite { nonce, code } => assert_eq!((nonce.as_str(), code.as_str()), ("i", "abc123")),
            other => panic!("an invite was asked for: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_kick_asks_discord_and_answers_with_nothing_to_show() {
        let (base, mut asked) = answering(&[("DELETE /guilds/10/members/7", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::KickMember {
                nonce: "k".into(),
                guild_id: GuildId(10),
                user_id: UserId(7),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        // nothing is invented to carry a confirmation: discord sends none, and the gateway's
        // member remove is what will say the kick happened
        match came {
            ClientEvent::CommandOk { nonce, message } => {
                assert_eq!(nonce, "k");
                assert!(message.is_none(), "a kick has nothing to show");
            }
            other => panic!("a kick was asked for: {other:?}"),
        }
        // and it went where discord documents it, with the method it documents
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /guilds/10/members/7"), "{heard}");
    }

    #[tokio::test]
    async fn a_ban_asks_discord_and_carries_the_reason_it_was_given() {
        let (base, mut asked) = answering(&[("PUT /guilds/10/bans/7", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::BanMember {
                nonce: "b".into(),
                guild_id: GuildId(10),
                user_id: UserId(7),
                reason: Some("spamming the help channel".to_owned()),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PUT /guilds/10/bans/7"), "{heard}");
        // the reason is a header and not a body: discord reads it from there, and a reason sent
        // in the body is ignored, which would leave the audit log saying a ban with no reason
        let lower = heard.to_lowercase();
        assert!(lower.contains("x-audit-log-reason:"), "{heard}");
        assert!(lower.contains("spamming the help channel"), "{heard}");
    }

    #[tokio::test]
    async fn lifting_a_ban_is_a_delete_on_the_same_path() {
        let (base, mut asked) = answering(&[("DELETE /guilds/10/bans/7", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::UnbanMember {
                nonce: "u".into(),
                guild_id: GuildId(10),
                user_id: UserId(7),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /guilds/10/bans/7"), "{heard}");
    }

    #[tokio::test]
    async fn the_ban_list_comes_back_as_bans_rather_than_as_json() {
        let (base, mut asked) = answering(&[(
            "GET /guilds/10/bans",
            r#"[{ "user": { "id": "7", "username": "agn", "discriminator": "0" }, "reason": "spam" },
                { "user": { "id": "8", "username": "bex", "discriminator": "0" }, "reason": null }]"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::ListBans { nonce: "l".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match came {
            ClientEvent::Bans { nonce, guild_id, bans } => {
                // the ids are not Debug, so the number is compared rather than the newtype
                assert_eq!((nonce.as_str(), guild_id.0), ("l", 10));
                assert_eq!(bans.len(), 2);
                assert_eq!(bans[0].user.username, "agn");
                assert_eq!(bans[0].reason.as_deref(), Some("spam"));
                // a ban with no reason is null in the answer, and that is a ban with no reason
                // rather than a ban that failed to read
                assert!(bans[1].reason.is_none(), "{:?}", bans[1].reason);
            }
            other => panic!("a ban list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/bans"), "{heard}");
    }

    #[tokio::test]
    async fn a_timeout_is_chosen_in_minutes_and_sent_as_an_instant() {
        let (base, mut asked) = answering(&[("PATCH /guilds/10/members/7", "null")]).await;
        let mut bench = bench(&base);
        let before = now_seconds();
        bench
            .commands
            .send(Command::TimeOutMember {
                nonce: "t".into(),
                guild_id: GuildId(10),
                user_id: UserId(7),
                seconds: Some(600),
                reason: Some("cooling off".to_owned()),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/members/7"), "{heard}");
        assert!(heard.to_lowercase().contains("cooling off"), "{heard}");
        // the body carries an instant, and it is the one ten minutes from when it was asked:
        // the duration is what a person chose, the instant is what discord is told
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        let until = said
            .get("communication_disabled_until")
            .and_then(serde_json::Value::as_str)
            .expect("an instant rather than a number of seconds");
        let at = crate::barred::seconds(Some(until)).expect("an instant discord would read back");
        assert!(
            at >= before + 600 && at <= now_seconds() + 601,
            "{until} is not ten minutes after {before}"
        );
    }

    #[tokio::test]
    async fn lifting_a_timeout_sends_a_null_rather_than_a_time() {
        let (base, mut asked) = answering(&[("PATCH /guilds/10/members/7", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::TimeOutMember {
                nonce: "t".into(),
                guild_id: GuildId(10),
                user_id: UserId(7),
                seconds: None,
                reason: None,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // null is how discord is told to lift one, and a missing field would leave the timeout
        // where it was rather than taking it off
        assert!(
            said.get("communication_disabled_until").is_some_and(serde_json::Value::is_null),
            "{said}"
        );
    }

    #[tokio::test]
    async fn the_roles_come_back_highest_first_with_their_permissions_intact() {
        let (base, mut asked) = answering(&[(
            "GET /guilds/10/roles",
            r#"[{ "id": "31", "name": "moderator", "color": 14207353, "hoist": true, "position": 3,
                  "permissions": "1099511627775", "managed": false, "mentionable": true },
                { "id": "30", "name": "member", "color": 0, "position": 1, "permissions": "1024" }]"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::ListRoles { nonce: "r".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match came {
            ClientEvent::Roles { nonce, guild_id, roles } => {
                assert_eq!((nonce.as_str(), guild_id.0), ("r", 10));
                assert_eq!(roles.len(), 2);
                // the order discord sent is the order a role list is read in, so it is kept
                assert_eq!(roles[0].name, "moderator");
                assert_eq!(roles[0].position, 3);
                assert!(roles[0].hoist && roles[0].mentionable);
                // 14207353 is d8c979, which is what the colour field is for
                assert_eq!(roles[0].rgb(), Some((0xd8, 0xc9, 0x79)));
                // the permissions are a bitfield written as a decimal string: a number that
                // large does not survive a json number, so it is read as the string it is
                assert_eq!(roles[0].permissions, "1099511627775");
                // a field discord left out of the second role is not a role that failed
                assert_eq!(roles[1].permissions, "1024");
                assert!(roles[1].rgb().is_none(), "no colour is no colour");
            }
            other => panic!("a role list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/roles"), "{heard}");
    }

    #[tokio::test]
    async fn a_role_goes_on_and_comes_off_through_the_same_path() {
        let (base, mut asked) = answering(&[
            ("PUT /guilds/10/members/7/roles/31", "null"),
            ("DELETE /guilds/10/members/7/roles/31", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        for on in [true, false] {
            bench
                .commands
                .send(Command::MemberRole {
                    nonce: "m".into(),
                    guild_id: GuildId(10),
                    user_id: UserId(7),
                    role_id: crate::ids::RoleId(31),
                    on,
                })
                .await
                .unwrap();
            let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
                .await
                .expect("nothing came of it")
                .unwrap();
            assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
            let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
                .await
                .expect("nothing was sent")
                .unwrap();
            // one path, two methods: putting a role on and taking it off differ in nothing else
            let wanted = if on { "PUT" } else { "DELETE" };
            assert!(
                heard.starts_with(&format!("{wanted} /guilds/10/members/7/roles/31")),
                "{heard}"
            );
        }
    }

    #[tokio::test]
    async fn changing_one_field_of_a_role_sends_only_that_field() {
        let role = r#"{ "id": "31", "name": "moderator", "color": 255, "position": 3, "permissions": "1024" }"#;
        let (base, mut asked) = answering(&[
            ("POST /guilds/10/roles", role),
            ("PATCH /guilds/10/roles/31", role),
        ])
        .await;
        let mut bench = bench(&base);
        // a new role with nothing but a name: everything else is discord's default
        bench
            .commands
            .send(Command::RoleEdit {
                nonce: "c".into(),
                guild_id: GuildId(10),
                role_id: None,
                edit: crate::rest::RoleEdit { name: Some("moderator".to_owned()), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::RoleChanged { nonce, role, .. } => {
                assert_eq!(nonce, "c");
                assert_eq!(role.id.0, 31);
            }
            other => panic!("a role was made: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /guilds/10/roles"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "name": "moderator" }), "only the field that was named");

        // and an edit that names only the colour sends only the colour: an absent field is a
        // field discord leaves alone, so it must not be in the body at all
        bench
            .commands
            .send(Command::RoleEdit {
                nonce: "e".into(),
                guild_id: GuildId(10),
                role_id: Some(crate::ids::RoleId(31)),
                edit: crate::rest::RoleEdit { color: Some(255), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::RoleChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/roles/31"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "color": 255 }), "only the field that was named");
    }

    #[tokio::test]
    async fn removing_a_role_is_a_delete_that_answers_with_nothing() {
        let (base, mut asked) = answering(&[("DELETE /guilds/10/roles/31", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::DeleteRole {
                nonce: "d".into(),
                guild_id: GuildId(10),
                role_id: crate::ids::RoleId(31),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /guilds/10/roles/31"), "{heard}");
    }

    #[tokio::test]
    async fn a_channel_is_made_with_its_type_and_changed_with_only_what_was_named() {
        let channel = r#"{ "id": "7", "type": 0, "guild_id": "10", "name": "help" }"#;
        let (base, mut asked) = answering(&[
            ("POST /guilds/10/channels", channel),
            ("PATCH /channels/7", channel),
            ("DELETE /channels/7", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::ChannelEdit {
                nonce: "n".into(),
                guild_id: Some(GuildId(10)),
                channel_id: None,
                kind: Some(0),
                edit: crate::rest::ChannelEdit { name: Some("help".to_owned()), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::ChannelChanged { nonce, channel } => {
                assert_eq!(nonce, "n");
                assert_eq!(channel.id.0, 7);
                assert_eq!(channel.name.as_deref(), Some("help"));
            }
            other => panic!("a channel was made: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /guilds/10/channels"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // the type goes with the creation and nowhere else, and only the name was named
        assert_eq!(said, serde_json::json!({ "type": 0, "name": "help" }), "{said}");

        // an edit names the topic and nothing else, and the type is not something an edit can
        // carry: it is not in the struct, so it cannot be sent by accident
        bench
            .commands
            .send(Command::ChannelEdit {
                nonce: "e".into(),
                guild_id: None,
                channel_id: Some(ChannelId(7)),
                kind: None,
                edit: crate::rest::ChannelEdit {
                    topic: Some("ask here".to_owned()),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::ChannelChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /channels/7"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "topic": "ask here" }), "{said}");

        // and removing one answers with nothing
        bench
            .commands
            .send(Command::DeleteChannel { nonce: "d".into(), channel_id: ChannelId(7) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /channels/7"), "{heard}");
    }

    #[tokio::test]
    async fn reordering_sends_every_channel_in_one_request() {
        let (base, mut asked) = answering(&[("PATCH /guilds/10/channels", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::ReorderChannels {
                nonce: "p".into(),
                guild_id: GuildId(10),
                positions: vec![(7, 0), (8, 1)],
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/channels"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // one request with the whole set, ids as strings because that is how discord writes them
        assert_eq!(
            said,
            serde_json::json!([{ "id": "7", "position": 0 }, { "id": "8", "position": 1 }]),
            "{said}"
        );
    }

    #[tokio::test]
    async fn an_overwrite_is_sent_whole_and_taken_off_whole() {
        let (base, mut asked) = answering(&[
            ("PUT /channels/7/permissions/31", "null"),
            ("DELETE /channels/7/permissions/31", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::SetPermission {
                nonce: "s".into(),
                channel_id: ChannelId(7),
                overwrite: 31,
                kind: 0,
                allow: "1024".to_owned(),
                deny: "2048".to_owned(),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PUT /channels/7/permissions/31"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // both halves are there because discord replaces the overwrite rather than merging it:
        // a request that sent only the half being changed would clear the other half
        assert_eq!(
            said,
            serde_json::json!({ "type": 0, "allow": "1024", "deny": "2048" }),
            "{said}"
        );

        bench
            .commands
            .send(Command::ClearPermission { nonce: "c".into(), channel_id: ChannelId(7), overwrite: 31 })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /channels/7/permissions/31"), "{heard}");
    }

    #[tokio::test]
    async fn a_server_setting_left_out_is_left_alone_and_a_cleared_one_is_null() {
        let (base, mut asked) = answering(&[("PATCH /guilds/10", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::EditGuild {
                nonce: "g".into(),
                guild_id: GuildId(10),
                edit: crate::rest::GuildEdit {
                    name: Some("the shed".to_owned()),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "name": "the shed" }), "{said}");

        // clearing the system channel is a null and not a missing field: one says there is no
        // system channel, the other says nothing about it at all
        bench
            .commands
            .send(Command::EditGuild {
                nonce: "g2".into(),
                guild_id: GuildId(10),
                edit: crate::rest::GuildEdit {
                    system_channel_id: Some(None),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "system_channel_id": null }), "{said}");
    }

    #[tokio::test]
    async fn a_page_of_the_audit_log_carries_its_people_and_the_way_back() {
        let (base, mut asked) = answering(&[(
            "GET /guilds/10/audit-logs?before=99",
            r#"{ "audit_log_entries": [
                    { "id": "98", "action_type": 22, "user_id": "5", "target_id": "7", "reason": "spam" },
                    { "id": "97", "action_type": 10, "user_id": "5", "target_id": "9" } ],
                 "users": [ { "id": "5", "username": "agn" } ] }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::AuditLog { nonce: "a".into(), guild_id: GuildId(10), before: Some(99) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match came {
            ClientEvent::AuditLog { nonce, guild_id, page } => {
                assert_eq!((nonce.as_str(), guild_id.0), ("a", 10));
                assert_eq!(page.entries.len(), 2);
                assert_eq!(page.entries[0].id, 98);
                // the actor is an id on the entry and a person on the page, which is why the
                // page carries both
                assert_eq!(page.entries[0].user_id.map(|id| id.0), Some(5));
                assert_eq!(page.users.len(), 1);
                assert_eq!(page.users[0].username, "agn");
                assert_eq!(page.entries[0].reason.as_deref(), Some("spam"));
                // and the number is turned into words by the crate that knows discord's numbers
                assert_eq!(crate::model::audit_action(22), Some("banned somebody"));
                assert_eq!(crate::model::audit_action(10), Some("made a channel"));
                // an action this build does not know says so rather than saying nothing
                assert_eq!(crate::model::audit_action(9_999), None);
            }
            other => panic!("an audit log was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        // the page is asked for by the entry before it, not by an offset
        assert!(heard.starts_with("GET /guilds/10/audit-logs?before=99"), "{heard}");
    }

    #[tokio::test]
    async fn an_auto_mod_rule_is_made_with_its_trigger_type_and_changed_without_it() {
        let rule = r#"{ "id": "4", "name": "no slurs", "event_type": 1, "trigger_type": 1,
                        "trigger_metadata": { "keywords": ["badword"] },
                        "actions": [{ "type": 1 }], "enabled": true,
                        "exempt_roles": ["31"], "exempt_channels": ["7"] }"#;
        let (base, mut asked) = answering(&[
            (
                "GET /guilds/10/auto-moderation/rules",
                r#"[{ "id": "4", "name": "no slurs", "event_type": 1, "trigger_type": 1, "trigger_metadata": { "keywords": ["badword"] }, "actions": [{ "type": 1 }], "enabled": true, "exempt_roles": ["31"], "exempt_channels": ["7"] }]"#,
            ),
            ("POST /guilds/10/auto-moderation/rules", rule),
            ("PATCH /guilds/10/auto-moderation/rules/4", rule),
            ("DELETE /guilds/10/auto-moderation/rules/4", "null"),
        ])
        .await;
        let mut bench = bench(&base);

        // the list
        bench
            .commands
            .send(Command::AutoModRules { nonce: "l".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::AutoModRules { rules, .. } => {
                assert_eq!(rules.len(), 1);
                assert_eq!(rules[0].name, "no slurs");
                assert_eq!(rules[0].trigger_type, 1);
                assert!(rules[0].enabled);
                // the exemptions come back as ids the type knows how to read
                assert_eq!(rules[0].exempt_roles[0].0, 31);
                assert_eq!(rules[0].exempt_channels[0].0, 7);
                // and the keywords are there, in the shape the trigger type gives them
                assert_eq!(rules[0].trigger_metadata["keywords"][0], "badword");
            }
            other => panic!("an auto-mod list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/auto-moderation/rules"), "{heard}");

        // making one: the trigger type goes with the creation and the metadata with it
        bench
            .commands
            .send(Command::AutoModRule {
                nonce: "c".into(),
                guild_id: GuildId(10),
                rule: None,
                trigger_type: Some(1),
                edit: crate::rest::AutoModRuleEdit {
                    name: Some("no slurs".to_owned()),
                    event_type: Some(1),
                    trigger_metadata: Some(serde_json::json!({ "keywords": ["badword"] })),
                    actions: Some(vec![crate::model::AutoModAction {
                        kind: 1,
                        metadata: serde_json::json!({}),
                    }]),
                    enabled: Some(true),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::AutoModRuleChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /guilds/10/auto-moderation/rules"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(
            said,
            serde_json::json!({
                "trigger_type": 1,
                "name": "no slurs",
                "event_type": 1,
                "trigger_metadata": { "keywords": ["badword"] },
                "actions": [{ "type": 1, "metadata": {} }],
                "enabled": true
            }),
            "{said}"
        );

        // changing one names the switch and nothing else, and the trigger type is not in the
        // struct so an edit cannot send it
        bench
            .commands
            .send(Command::AutoModRule {
                nonce: "e".into(),
                guild_id: GuildId(10),
                rule: Some(4),
                trigger_type: None,
                edit: crate::rest::AutoModRuleEdit { enabled: Some(false), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::AutoModRuleChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/auto-moderation/rules/4"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "enabled": false }), "{said}");

        // and removing one answers with nothing
        bench
            .commands
            .send(Command::DeleteAutoModRule { nonce: "d".into(), guild_id: GuildId(10), rule: 4 })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
    }

    #[tokio::test]
    async fn a_welcome_screen_is_read_and_written_as_the_whole_list() {
        let (base, mut asked) = answering(&[
            ("GET /guilds/10/welcome-screen", r#"{ "description": "come in", "welcome_channels": [{ "channel_id": "11", "description": "say hello", "emoji_name": "👋" }] }"#),
            ("PATCH /guilds/10/welcome-screen", r#"{ "description": "come in", "welcome_channels": [{ "channel_id": "11", "description": "say hello" }] }"#),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::WelcomeScreen { nonce: "r".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::WelcomeScreen { screen, .. } => {
                assert_eq!(screen.description.as_deref(), Some("come in"));
                assert_eq!(screen.welcome_channels.len(), 1);
                assert_eq!(screen.welcome_channels[0].channel_id, "11");
            }
            other => panic!("a welcome screen was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/welcome-screen"), "{heard}");

        // writing it names the whole list, because discord keeps the order it is given and a
        // channel left out is a channel taken off the screen
        bench
            .commands
            .send(Command::EditWelcomeScreen {
                nonce: "w".into(),
                guild_id: GuildId(10),
                edit: crate::rest::WelcomeScreenEdit {
                    channels: Some(vec![crate::model::WelcomeChannel {
                        channel_id: "11".into(),
                        description: "say hello".into(),
                        ..Default::default()
                    }]),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::WelcomeScreen { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said["welcome_channels"][0]["channel_id"], "11", "{said}");
        assert_eq!(said["welcome_channels"][0]["description"], "say hello", "{said}");
        // the description was not named, so it is not in the body at all
        assert!(said.get("description").is_none(), "{said}");
    }

    #[tokio::test]
    async fn an_invite_can_be_listed_with_its_uses_and_revoked_by_a_link() {
        let (base, mut asked) = answering(&[
            ("GET /channels/7/invites", r#"[{ "code": "abc123", "uses": 3, "max_uses": 0, "max_age": 86400, "temporary": false }]"#),
            ("DELETE /invites/abc123", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::Invites { nonce: "l".into(), channel_id: ChannelId(7) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::Invites { invites, .. } => {
                assert_eq!(invites.len(), 1);
                assert_eq!(invites[0].code, "abc123");
                // how many people have come in by it, which is the reason to look at the list
                assert_eq!(invites[0].uses, Some(3));
            }
            other => panic!("an invite list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /channels/7/invites"), "{heard}");

        // a revoked invite is named by its code, and a pasted link is the same code
        bench
            .commands
            .send(Command::RevokeInvite { nonce: "r".into(), code: "https://discord.gg/abc123".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /invites/abc123"), "{heard}");
    }

    #[tokio::test]
    async fn a_scheduled_event_is_made_with_a_place_and_called_off_by_a_status() {
        let (base, mut asked) = answering(&[
            ("GET /guilds/10/scheduled-events", r#"[{ "id": "3", "name": "film night", "entity_type": 3, "entity_metadata": { "location": "the flat" }, "status": 1, "user_count": 4 }]"#),
            ("POST /guilds/10/scheduled-events", r#"{ "id": "3", "name": "film night", "entity_type": 3, "entity_metadata": { "location": "the flat" }, "status": 1 }"#),
            ("PATCH /guilds/10/scheduled-events/3", r#"{ "id": "3", "name": "film night", "status": 4 }"#),
            ("DELETE /guilds/10/scheduled-events/3", "null"),
        ])
        .await;
        let mut bench = bench(&base);

        bench
            .commands
            .send(Command::ScheduledEvents { nonce: "l".into(), guild_id: GuildId(10) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::ScheduledEvents { events, .. } => {
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].name, "film night");
                assert_eq!(events[0].user_count, Some(4));
                // an external event says where it is in words rather than by a channel
                assert_eq!(events[0].where_it_is(), "the flat");
            }
            other => panic!("a list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/scheduled-events"), "{heard}");
        // the count is asked for, or every event arrives saying nobody is coming
        assert!(heard.contains("with_user_count=true"), "{heard}");

        bench
            .commands
            .send(Command::ScheduledEventCreate {
                nonce: "c".into(),
                guild_id: GuildId(10),
                name: "film night".into(),
                description: None,
                start: "2027-01-09T20:00:00+05:30".into(),
                end: None,
                location: "the flat".into(),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::ScheduledEventChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // type 3 with a place, and no channel id: an event in a channel is a different shape
        assert_eq!(said["entity_type"], serde_json::json!(3), "{said}");
        assert_eq!(said["entity_metadata"]["location"], "the flat", "{said}");
        assert!(said.get("channel_id").is_none(), "{said}");
        assert_eq!(said["scheduled_start_time"], "2027-01-09T20:00:00+05:30", "{said}");

        // calling one off is a status, because discord keeps it in the list afterwards
        bench
            .commands
            .send(Command::ScheduledEventEdit {
                nonce: "e".into(),
                guild_id: GuildId(10),
                event: "3".into(),
                edit: crate::rest::ScheduledEventEdit { status: Some(4), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::ScheduledEventChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "status": 4 }), "{said}");

        bench
            .commands
            .send(Command::ScheduledEventDelete { nonce: "d".into(), guild_id: GuildId(10), event: "3".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");

        // a bare date is not a start, and it is refused before it becomes a request
        bench
            .commands
            .send(Command::ScheduledEventCreate {
                nonce: "x".into(),
                guild_id: GuildId(10),
                name: "film night".into(),
                description: None,
                start: "2027-01-09".into(),
                end: None,
                location: "the flat".into(),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandFailed { .. }), "{came:?}");
    }

    #[test]
    fn the_audit_numbers_name_what_discord_says_they_name() {
        // these were checked against discord's own table rather than remembered, because the
        // remembered version had stickers and events the wrong way round and had a nickname
        // change where a stage instance goes. an audit row with the wrong words on it is worse
        // than a row with a number on it
        for (number, wanted) in [
            (13, "added a permission overwrite"),
            (14, "changed a permission overwrite"),
            (15, "deleted a permission overwrite"),
            (16, "reordered channels"),
            (28, "added a bot"),
            (33, "reordered roles"),
            (81, "changed an integration"),
            (82, "removed an integration"),
            (83, "started a stage"),
            (85, "ended a stage"),
            (90, "made a sticker"),
            (92, "deleted a sticker"),
            (100, "made an event"),
            (102, "cancelled an event"),
            (110, "made a thread"),
            (140, "made an auto-mod rule"),
            (142, "deleted an auto-mod rule"),
            (145, "timed somebody out with auto-mod"),
        ] {
            assert_eq!(crate::model::audit_action(number), Some(wanted), "{number}");
        }
        // and one discord has not used is not guessed at
        assert_eq!(crate::model::audit_action(999), None);
    }

    #[test]
    fn a_burst_reaction_says_so_and_an_ordinary_one_does_not() {
        // the same emoji can be on a message both ways at once, and the count is the whole
        // number: what says which is which is the split
        let both: crate::model::Reaction = serde_json::from_value(serde_json::json!({
            "count": 5,
            "me": false,
            "emoji": { "id": null, "name": "🎉" },
            "count_details": { "burst": 2, "normal": 3 },
            "burst_colors": ["#ff0000", "#00ff00"],
            "me_burst": true,
            "burst": false
        }))
        .expect("a reaction discord would send");
        assert_eq!(both.count, 5);
        assert_eq!(both.burst_count(), 2);
        assert!(!both.only_bursts());
        assert!(both.me_burst);
        assert_eq!(both.burst_colors.len(), 2);

        // one that is only bursts is drawn as a burst
        let only: crate::model::Reaction = serde_json::from_value(serde_json::json!({
            "count": 2,
            "me": false,
            "emoji": { "id": null, "name": "🎉" },
            "count_details": { "burst": 2, "normal": 0 },
            "burst": true
        }))
        .expect("a burst reaction");
        assert!(only.only_bursts());
        assert_eq!(only.burst_count(), 2);

        // and an ordinary one from an older frame, with no split at all, is ordinary
        let plain: crate::model::Reaction = serde_json::from_value(serde_json::json!({
            "count": 1,
            "me": true,
            "emoji": { "id": null, "name": "🎉" }
        }))
        .expect("a plain reaction");
        assert_eq!(plain.burst_count(), 0);
        assert!(!plain.only_bursts());
        assert!(plain.burst_colors.is_empty());
    }

    #[tokio::test]
    async fn a_burst_is_put_on_and_never_taken_off() {
        let (base, mut asked) = answering(&[(
            "PUT /channels/7/messages/9/reactions/",
            "null",
        )])
        .await;
        let mut bench = bench(&base);
        for nonce in ["b1", "b2"] {
            bench
                .commands
                .send(Command::BurstReaction {
                    nonce: nonce.into(),
                    channel_id: ChannelId(7),
                    message_id: MessageId(9),
                    emoji: "🎉".into(),
                })
                .await
                .unwrap();
            let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
                .await
                .expect("nothing came of it")
                .unwrap();
            assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        }
        // the same command twice is two puts on, not a put and a take back: a burst is asked
        // for deliberately, so it does not behave like a reaction key
        for _ in 0..2 {
            let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
                .await
                .expect("nothing was sent")
                .unwrap();
            assert!(heard.starts_with("PUT /channels/7/messages/9/reactions/"), "{heard}");
            // the glyph is percent-encoded in the path, because an emoji is bytes and a path
            // segment cannot hold them
            assert!(heard.contains("/@me"), "{heard}");
            let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
            let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
            assert_eq!(said, serde_json::json!({ "burst": true }), "{said}");
        }
        // and nothing else was sent
        assert!(asked.try_recv().is_err(), "a third request went out");
    }

    #[tokio::test]
    async fn a_custom_status_is_set_as_an_object_and_cleared_as_a_null() {
        let (base, mut asked) = answering(&[("PATCH /users/@me/settings", "null")]).await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::CustomStatus {
                nonce: "s".into(),
                text: Some("in a call".into()),
                emoji: Some("📞".into()),
                expires_at: None,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /users/@me/settings"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(
            said,
            serde_json::json!({ "custom_status": { "text": "in a call", "emoji_name": "📞" } }),
            "{said}"
        );

        // clearing it is a null, which is not the same as an empty object: an empty object
        // leaves the status where it was, and that is the fault this shape rules out
        bench
            .commands
            .send(Command::CustomStatus { nonce: "c".into(), text: None, emoji: None, expires_at: None })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "custom_status": null }), "{said}");
    }

    #[tokio::test]
    async fn a_forward_names_the_channel_the_original_is_in_and_carries_no_words_of_its_own() {
        let (base, mut asked) = answering(&[(
            "POST /channels/8/messages",
            r#"{ "id": "9", "channel_id": "8", "content": "" }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::ForwardMessage {
                nonce: "f".into(),
                channel_id: ChannelId(8),
                message_id: MessageId(9),
                from: ChannelId(7),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /channels/8/messages"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // type 1 is a forward. type 0 would be a reply, which is a different thing: it quotes
        // the original and carries words of the person's own
        assert_eq!(said["message_reference"]["type"], serde_json::json!(1), "{said}");
        assert_eq!(said["message_reference"]["message_id"], "9", "{said}");
        // the original's own channel, which is not where the forward goes
        assert_eq!(said["message_reference"]["channel_id"], "7", "{said}");
        assert_eq!(said["content"], serde_json::json!(""), "{said}");
    }

    #[tokio::test]
    async fn a_poll_goes_out_as_a_message_and_its_bounds_are_checked_here() {
        let (base, mut asked) = answering(&[(
            "POST /channels/7/messages",
            r#"{ "id": "9", "channel_id": "7", "content": "", "poll": { "question": { "text": "tea or coffee" } } }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::SendPoll {
                nonce: "p".into(),
                channel_id: ChannelId(7),
                question: "tea or coffee".into(),
                answers: vec!["tea".into(), "coffee".into()],
                hours: 24,
                multiselect: false,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        // a poll is a message, so the answer is the message that was made
        match &came {
            ClientEvent::CommandOk { message, .. } => {
                assert!(message.is_some(), "a poll that was sent has a message");
            }
            other => panic!("a poll was sent: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said["poll"]["question"]["text"], "tea or coffee", "{said}");
        assert_eq!(said["poll"]["answers"][0]["poll_media"]["text"], "tea", "{said}");
        assert_eq!(said["poll"]["answers"][1]["poll_media"]["text"], "coffee", "{said}");
        assert_eq!(said["poll"]["duration"], serde_json::json!(24), "{said}");
        assert_eq!(said["poll"]["allow_multiselect"], serde_json::json!(false), "{said}");
        // and no text beside the poll, which would be a message with a poll stuck on it
        assert_eq!(said["content"], serde_json::json!(""), "{said}");

        // one answer is not a poll, and it is refused before it becomes a request
        bench
            .commands
            .send(Command::SendPoll {
                nonce: "q".into(),
                channel_id: ChannelId(7),
                question: "tea".into(),
                answers: vec!["tea".into()],
                hours: 24,
                multiselect: false,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandFailed { .. }), "{came:?}");
        // nothing was sent for it
        assert!(asked.try_recv().is_err(), "a refused poll sent something");
    }

    #[tokio::test]
    async fn a_boost_is_spent_from_a_free_slot_and_a_spent_one_is_not_offered() {
        let (base, mut asked) = answering(&[
            ("GET /users/@me/guilds/premium/subscription-slots", r#"[{ "id": "1", "premium_guild_subscription": { "id": "9", "guild_id": "10" } }, { "id": "2", "premium_guild_subscription": null }]"#),
            ("PUT /guilds/10/premium/subscriptions", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench.commands.send(Command::BoostSlots { nonce: "s".into() }).await.unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::BoostSlots { slots, .. } => {
                assert_eq!(slots.len(), 2);
                // the one already boosting a server says so, and the free one does not
                assert!(slots[0].in_use());
                assert!(!slots[1].in_use());
            }
            other => panic!("a boost list was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /users/@me/guilds/premium/subscription-slots"), "{heard}");

        bench
            .commands
            .send(Command::Boost { nonce: "b".into(), guild_id: GuildId(10), slot: "2".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PUT /guilds/10/premium/subscriptions"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // one slot, named as the string discord reads ids in
        assert_eq!(
            said,
            serde_json::json!({ "user_premium_guild_subscription_slot_ids": ["2"] }),
            "{said}"
        );
    }

    #[tokio::test]
    async fn an_invite_is_previewed_from_a_pasted_link_and_joined_by_its_code() {
        // what a person pastes is a link, and what the request needs is the code at the end
        let (base, mut asked) = answering(&[
            ("GET /invites/abc123", r#"{ "code": "abc123", "guild": { "id": "10", "name": "the server" }, "channel": { "id": "11", "name": "general", "type": 0 }, "member_count": 412 }"#),
            ("POST /invites/abc123", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::InvitePreview { nonce: "p".into(), code: "https://discord.gg/abc123".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::InvitePreview { invite, .. } => {
                assert_eq!(invite.guild.as_ref().map(|guild| guild.name.as_str()), Some("the server"));
                assert_eq!(invite.member_count, Some(412));
                assert_eq!(invite.line(), "the server, 412 members");
            }
            other => panic!("a preview was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /invites/abc123"), "{heard}");

        bench
            .commands
            .send(Command::AcceptInvite { nonce: "a".into(), code: "discord.gg/abc123".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /invites/abc123"), "{heard}");

        // something that is not a code is refused before it becomes a request
        bench
            .commands
            .send(Command::AcceptInvite { nonce: "b".into(), code: "not a code".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandFailed { .. }), "{came:?}");
    }

    #[tokio::test]
    async fn a_sticker_goes_up_as_a_file_and_is_changed_as_json() {
        // a sticker is too big for the data uri an emoji travels in, so this is the one
        // administrative write that is multipart
        let picture = std::env::temp_dir().join("janem-sticker-test.png");
        std::fs::write(&picture, b"not really a png").unwrap();
        let (base, mut asked) = answering(&[
            ("POST /guilds/10/stickers", r#"{ "id": "5", "name": "party", "format_type": 1 }"#),
            ("PATCH /guilds/10/stickers/5", r#"{ "id": "5", "name": "party time" }"#),
            ("DELETE /guilds/10/stickers/5", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::StickerCreate {
                nonce: "c".into(),
                guild_id: GuildId(10),
                name: "party".into(),
                description: "a party".into(),
                tags: "party,fun".into(),
                picture: picture.clone(),
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::StickerChanged { sticker, .. } => assert_eq!(sticker.name, "party"),
            other => panic!("a sticker was asked for: {other:?}"),
        }
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /guilds/10/stickers"), "{heard}");
        // the words go up as form fields and the picture as a file, in one request
        for wanted in ["name=\"name\"", "party,fun", "filename=\"janem-sticker-test.png\""] {
            assert!(heard.contains(wanted), "{wanted} is not in {heard}");
        }

        // changing it is a json patch, and only the field that was named
        bench
            .commands
            .send(Command::StickerEdit {
                nonce: "e".into(),
                guild_id: GuildId(10),
                sticker: "5".into(),
                edit: crate::rest::StickerEdit { name: Some("party time".into()), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::StickerChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/stickers/5"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "name": "party time" }), "{said}");

        bench
            .commands
            .send(Command::StickerDelete { nonce: "d".into(), guild_id: GuildId(10), sticker: "5".into() })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let _ = std::fs::remove_file(&picture);
    }

    #[tokio::test]
    async fn an_emoji_is_made_changed_and_removed_and_the_screen_hears_it_from_the_gateway() {
        let (base, mut asked) = answering(&[
            ("POST /guilds/10/emojis", r#"{ "id": "5", "name": "party" }"#),
            ("PATCH /guilds/10/emojis/5", r#"{ "id": "5", "name": "party" }"#),
            ("DELETE /guilds/10/emojis/5", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::EmojiCreate {
                nonce: "c".into(),
                guild_id: GuildId(10),
                name: "party".into(),
                image: "data:image/png;base64,AAA".into(),
                roles: None,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        // no emoji in the event: the gateway announces it, and this says the call worked
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /guilds/10/emojis"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // the picture goes in the body as a data uri, and no roles means no restriction
        assert_eq!(
            said,
            serde_json::json!({ "name": "party", "image": "data:image/png;base64,AAA" }),
            "{said}"
        );

        // changing it to everybody is an empty list, which is not the same as saying nothing
        bench
            .commands
            .send(Command::EmojiEdit {
                nonce: "e".into(),
                guild_id: GuildId(10),
                emoji: crate::ids::EmojiId(5),
                edit: crate::rest::EmojiEdit { roles: Some(Vec::new()), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /guilds/10/emojis/5"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "roles": [] }), "{said}");

        bench
            .commands
            .send(Command::EmojiDelete { nonce: "d".into(), guild_id: GuildId(10), emoji: crate::ids::EmojiId(5) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("DELETE /guilds/10/emojis/5"), "{heard}");
    }

    #[tokio::test]
    async fn a_new_webhook_hands_over_a_url_and_the_event_never_prints_it() {
        // the token is in the answer and nowhere else: it goes straight into the url, which is
        // the only thing that leaves this call, and the url prints as a word
        let (base, mut asked) = answering(&[(
            "POST /channels/7/webhooks",
            r#"{ "id": "4", "name": "the bot", "channel_id": "7", "guild_id": "10", "token": "a-token-nobody-should-see" }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::WebhookCreate {
                nonce: "c".into(),
                channel_id: ChannelId(7),
                name: "the bot".into(),
                avatar: None,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        let url = match &came {
            ClientEvent::WebhookUrl { webhook, url, .. } => {
                assert_eq!(webhook.id, 4);
                assert_eq!(webhook.name, "the bot");
                url.clone()
            }
            other => panic!("a webhook url was asked for: {other:?}"),
        };
        // the url is the credential, and it is whole
        assert_eq!(
            url.expose(),
            "https://discord.com/api/webhooks/4/a-token-nobody-should-see"
        );
        // but nothing that prints the event, or writes it down, carries the token
        let printed = format!("{came:?}");
        assert!(!printed.contains("a-token-nobody-should-see"), "{printed}");
        assert!(printed.contains("<redacted>"), "{printed}");
        assert_eq!(serde_json::to_string(&url).unwrap(), "\"<redacted>\"");
        // and the body names the webhook and nothing else
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("POST /channels/7/webhooks"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        assert_eq!(said, serde_json::json!({ "name": "the bot" }), "{said}");
    }

    #[tokio::test]
    async fn a_webhook_list_has_no_token_in_it_and_a_change_names_one_field() {
        // the answer discord gives carries a token. it is read past rather than into the type:
        // model::Webhook has no field for it, so it cannot reach an event or a store file
        let hook = r#"{ "id": "4", "name": "the bot", "channel_id": "7", "guild_id": "10",
                        "avatar": null, "token": "a-token-nobody-should-see" }"#;
        let (base, mut asked) = answering(&[
            ("GET /guilds/10/webhooks", r#"[{ "id": "4", "name": "the bot", "channel_id": "7", "guild_id": "10", "token": "a-token-nobody-should-see" }]"#),
            ("PATCH /webhooks/4", hook),
            ("DELETE /webhooks/4", "null"),
        ])
        .await;
        let mut bench = bench(&base);
        bench
            .commands
            .send(Command::Webhooks { nonce: "w".into(), channel_id: None, guild_id: Some(GuildId(10)) })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        match &came {
            ClientEvent::Webhooks { webhooks, .. } => {
                assert_eq!(webhooks.len(), 1);
                assert_eq!(webhooks[0].name, "the bot");
                assert_eq!(webhooks[0].channel_id.map(|id| id.0), Some(7));
            }
            other => panic!("a webhook list was asked for: {other:?}"),
        }
        // and nothing about the token is in the event, however it is printed
        assert!(!format!("{came:?}").contains("a-token-nobody-should-see"), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("GET /guilds/10/webhooks"), "{heard}");

        // a change names the picture and nothing else
        bench
            .commands
            .send(Command::EditWebhook {
                nonce: "e".into(),
                webhook: 4,
                edit: crate::rest::WebhookEdit { avatar: Some(None), ..Default::default() },
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::WebhookChanged { .. }), "{came:?}");
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
            .await
            .expect("nothing was sent")
            .unwrap();
        assert!(heard.starts_with("PATCH /webhooks/4"), "{heard}");
        let body = heard.split("\r\n\r\n").nth(1).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(body).expect("a json body");
        // taking the picture away is a null, which is not the same as leaving it alone
        assert_eq!(said, serde_json::json!({ "avatar": null }), "{said}");

        bench
            .commands
            .send(Command::DeleteWebhook { nonce: "d".into(), webhook: 4 })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        assert!(matches!(&came, ClientEvent::CommandOk { .. }), "{came:?}");
    }

    #[test]
    fn a_passive_update_says_the_screen_is_behind() {
        let cache = CacheView::new(Cache::new());
        let body = json!({ "guild_id": "10", "ops": [{ "op": "SYNC", "range": [0, 99], "items": [] }] });
        assert!(
            matches!(apply_dispatch(&cache, "PASSIVE_UPDATE_V2", &body), Some(ClientEvent::Moved)),
            "who is around in a big server changed, and only the cache knows"
        );
    }

    #[test]
    fn a_ready_dispatch_becomes_a_ready_event() {
        let cache = CacheView::new(Cache::new());
        let body = json!({
            "user": { "id": "1", "username": "aarav" },
            "guilds": [{ "id": "100", "name": "hack club", "channels": [] }],
            "read_state": []
        });
        let event = apply_dispatch(&cache, "READY", &body).expect("ready event");
        match event {
            ClientEvent::Ready { user, guilds } => {
                assert_eq!(user.username, "aarav");
                assert_eq!(guilds.len(), 1);
                assert_eq!(guilds[0].name, "hack club");
            }
            other => panic!("wrong event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_connection_that_has_been_failing_for_five_minutes_is_offline() {
        let mut bench = bench("http://127.0.0.1:1");
        for (failing_for, wanted) in [
            (Duration::from_secs(299), "reconnecting"),
            (Duration::from_secs(301), "offline"),
        ] {
            bench
                .signals
                .send(GatewaySignal::Disconnected {
                    reason: "gone".to_owned(),
                    resumable: true,
                    failing_for,
                })
                .await
                .unwrap();
            loop {
                match bench.events.recv().await {
                    Some(ClientEvent::Connection(state)) => {
                        let said = match state {
                            ConnectionState::Reconnecting { .. } => "reconnecting",
                            ConnectionState::Offline { .. } => "offline",
                            other => panic!("the wrong state for {failing_for:?}: {other:?}"),
                        };
                        assert_eq!(said, wanted, "{failing_for:?}");
                        break;
                    }
                    Some(_) => continue,
                    None => panic!("the client ended instead of saying where it stands"),
                }
            }
        }
    }

    /// the client's loop with nothing behind it but what a test puts there
    struct Bench {
        commands: mpsc::Sender<Command>,
        signals: mpsc::Sender<GatewaySignal>,
        events: mpsc::Receiver<ClientEvent>,
        cache: CacheView,
        outbound: mpsc::UnboundedReceiver<Value>,
        mic_open: Arc<std::sync::atomic::AtomicBool>,
        _shutdown: watch::Sender<bool>,
    }

    fn bench(base: &str) -> Bench {
        bench_with(base, None)
    }

    fn bench_with(base: &str, store: Option<Store>) -> Bench {
        let (commands, command_rx) = mpsc::channel(16);
        let (signals, signal_rx) = mpsc::channel(16);
        let (event_tx, events) = mpsc::channel(64);
        let (shutdown, shutdown_rx) = watch::channel(false);
        let (outbound, out_rx) = mpsc::unbounded_channel();
        let rest = Arc::new(Rest::with_base("not a token".to_owned(), base).expect("a client"));
        let cache = CacheView::new(Cache::new());
        let mic_open = Arc::new(std::sync::atomic::AtomicBool::new(true));
        tokio::spawn(run_loop(
            rest,
            cache.clone(),
            store,
            command_rx,
            signal_rx,
            event_tx,
            shutdown_rx,
            outbound,
            Value::Null,
            crate::config::VoiceConfig::default(),
            Arc::clone(&mic_open),
        ));
        Bench { mic_open, commands, signals, events, cache, outbound: out_rx, _shutdown: shutdown }
    }

    /// answer every request with what is under its first line, and give back what was sent
    async fn answering(answers: &'static [(&'static str, &'static str)]) -> (String, mpsc::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (heard, asked) = mpsc::channel(16);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut said = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let Ok(size @ 1..) = socket.read(&mut chunk).await else { break };
                    said.extend_from_slice(&chunk[..size]);
                    let text = String::from_utf8_lossy(&said).to_lowercase();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let wants = head.lines().find_map(|line| line.strip_prefix("content-length: "));
                    if body.len() >= wants.and_then(|size| size.parse().ok()).unwrap_or(0) {
                        break;
                    }
                }
                let said = String::from_utf8_lossy(&said).into_owned();
                let answer = answers.iter().find(|(path, _)| said.starts_with(path)).map_or("null", |(_, answer)| *answer);
                let reply = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = heard.send(said).await;
            }
        });
        (base, asked)
    }

    #[tokio::test]
    async fn a_command_that_comes_to_nothing_says_which_and_why() {
        let (base, mut asked) = answering(&[(
            "GET /channels/7/application-command-index",
            r#"{ "application_commands": [{ "id": "1", "name": "ping", "application_id": "2", "type": 1 }] }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench.commands.send(Command::FetchCommands { nonce: "a".into(), channel_id: ChannelId(7) }).await.unwrap();
        assert!(matches!(bench.events.recv().await, Some(ClientEvent::Commands { .. })));
        let run = Command::RunCommand {
            nonce: "b".into(), channel_id: ChannelId(7), guild_id: None, name: "ping".into(), id: String::new(), args: Vec::new(),
        };
        bench.commands.send(run).await.unwrap();
        assert!(matches!(bench.events.recv().await, Some(ClientEvent::CommandOk { .. })));
        asked.recv().await.unwrap();
        let sent = asked.recv().await.unwrap();
        let sent: Value = serde_json::from_str(sent.split_once("\r\n\r\n").unwrap().1).unwrap();
        let nonce = sent["nonce"].as_str().expect("a number for the answer to come back with").to_owned();

        let fail = |nonce: Value| GatewaySignal::Dispatch {
            name: "INTERACTION_FAILURE".to_owned(),
            body: json!({ "id": "9", "nonce": nonce, "reason_code": 2 }),
            sequence: 1,
        };
        // one from somewhere else is not about anything here
        bench.signals.send(fail(json!("12"))).await.unwrap();
        bench.signals.send(fail(json!(nonce.parse::<u64>().unwrap()))).await.unwrap();
        match bench.events.recv().await {
            Some(ClientEvent::CommandFailed { error, .. }) => {
                assert_eq!(error.message(), "/ping did not work: the app behind it did not answer in time");
            }
            other => panic!("nothing was said about it: {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_commands_of_the_place_being_read_are_not_lost_to_another_server() {
        let (base, mut asked) = answering(&[
            ("GET /channels/7/application-command-index", r#"{ "application_commands": [
                { "id": "1", "name": "play", "application_id": "2", "type": 1, "version": "3" }] }"#),
            ("GET /guilds/10/application-command-index", r#"{ "application_commands": [] }"#),
        ])
        .await;
        let mut bench = bench(&base);
        let elsewhere = json!({ "id": "10", "name": "elsewhere", "channels": [{ "id": "11", "type": 0, "name": "general" }] });
        bench.cache.writer().write().unwrap().apply("GUILD_CREATE", &elsewhere).unwrap();
        bench.commands.send(Command::FetchCommands { nonce: "a".into(), channel_id: ChannelId(7) }).await.unwrap();
        assert!(matches!(bench.events.recv().await, Some(ClientEvent::Commands { .. })));
        asked.recv().await.unwrap();

        let changed = json!({ "guild_id": "10" });
        let name = "GUILD_APPLICATION_COMMAND_INDEX_UPDATE".to_owned();
        bench.signals.send(GatewaySignal::Dispatch { name, body: changed, sequence: 1 }).await.unwrap();
        // long enough for the other server's to have been asked for and kept
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(asked.try_recv().is_err(), "a server nobody is reading was asked for its commands");

        let run = Command::RunCommand {
            nonce: "b".into(), channel_id: ChannelId(7), guild_id: None, name: "play".into(), id: "1".into(), args: vec![],
        };
        bench.commands.send(run).await.unwrap();
        let sent = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv()).await.expect("the command was not sent");
        assert!(sent.unwrap().starts_with("POST /interactions"));
    }

    #[tokio::test]
    async fn a_purge_says_every_message_it_took() {
        let mut bench = bench_with("http://127.0.0.1:9", None);
        bench
            .signals
            .send(GatewaySignal::Dispatch {
                name: "MESSAGE_DELETE_BULK".to_owned(),
                body: json!({ "ids": ["3", "4", "5"], "channel_id": "7" }),
                sequence: 1,
            })
            .await
            .unwrap();
        let mut taken = Vec::new();
        while let Some(event) = bench.events.recv().await {
            if let ClientEvent::MessagesDeleted { message_ids, .. } = event {
                taken = message_ids;
                break;
            }
        }
        assert_eq!(taken, [MessageId(3), MessageId(4), MessageId(5)], "one event, every id");
    }

    #[tokio::test]
    async fn the_history_on_disk_hears_of_edits_and_deletions() {
        let folder = std::env::temp_dir().join(format!("janem-changes-{}", std::process::id()));
        let store = Store::open(&folder).unwrap();
        // nothing listens here, so the file is all there is to show
        let mut bench = bench_with("http://127.0.0.1:9", Some(store.clone()));
        let said = |id: &str, content: &str, edited: Value| json!({ "id": id, "channel_id": "7", "content": content,
            "author": { "id": "9", "username": "zoe" }, "timestamp": "2026-12-20T17:00:00+00:00", "edited_timestamp": edited });
        for (sequence, (name, body)) in [
            ("MESSAGE_CREATE", said("1", "one", Value::Null)),
            ("MESSAGE_CREATE", said("2", "two", Value::Null)),
            ("MESSAGE_CREATE", said("3", "three", Value::Null)),
            ("MESSAGE_CREATE", said("4", "four", Value::Null)),
            ("MESSAGE_CREATE", said("5", "five", Value::Null)),
            ("MESSAGE_UPDATE", said("1", "one, better", json!("2026-12-20T18:00:00+00:00"))),
            ("MESSAGE_DELETE", json!({ "id": "2", "channel_id": "7" })),
            ("MESSAGE_DELETE_BULK", json!({ "ids": ["3", "4"], "channel_id": "7" })),
        ]
        .into_iter()
        .enumerate()
        {
            let signal = GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: sequence as u64 + 1 };
            bench.signals.send(signal).await.unwrap();
        }
        while !matches!(
            bench.events.recv().await,
            Some(ClientEvent::MessagesDeleted { message_ids, .. })
                if message_ids == [MessageId(3), MessageId(4)]
        ) {}
        bench.commands.send(Command::FetchHistory { channel_id: ChannelId(7), before: None, after: None, limit: 50 }).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::HistoryPage { .. })) {}
        let shown = bench.cache.read(|cache| cache.messages(ChannelId(7), 50));
        let words = |list: Vec<Message>| list.into_iter().map(|message| message.content).collect::<Vec<_>>();
        let kept = store.recent(ChannelId(7), 50).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!((words(shown), words(kept)), (vec!["one, better".to_owned(), "five".into()], vec!["one, better".to_owned(), "five".into()]));
    }

    #[tokio::test]
    async fn the_last_thing_said_is_not_shown_once_it_was_deleted_while_nobody_was_here() {
        let folder = std::env::temp_dir().join(format!("janem-last-{}", std::process::id()));
        let store = Store::open(&folder).unwrap();
        let said = |id: u64| json!({ "id": id.to_string(), "channel_id": "7", "content": id.to_string(),
            "author": { "id": "9", "username": "zoe" }, "timestamp": "2026-12-20T17:00:00+00:00" });
        let known: Vec<Message> = (1..=5).map(|id| serde_json::from_value(said(id)).unwrap()).collect();
        store.append_page(&known).unwrap();
        // the two newest are not in what discord has
        let page = json!([said(3), said(2), said(1)]).to_string().leak();
        let (base, _asked) = answering(Box::leak(Box::new([("GET /channels/7/messages", &*page)]))).await;
        let mut bench = bench_with(&base, Some(store.clone()));
        bench.commands.send(Command::FetchHistory { channel_id: ChannelId(7), before: None, after: None, limit: 50 }).await.unwrap();
        for from in ["the file", "discord"] {
            let came = tokio::time::timeout(std::time::Duration::from_secs(5), bench.events.recv()).await;
            assert!(matches!(came, Ok(Some(ClientEvent::HistoryPage { .. }))), "{from}: {came:?}");
        }
        let ids = |list: Vec<Message>| list.into_iter().map(|message| message.id.0).collect::<Vec<_>>();
        let (shown, kept) = (bench.cache.read(|cache| cache.messages(ChannelId(7), 50)), store.recent(ChannelId(7), 50).unwrap());
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!((ids(shown), ids(kept)), (vec![1, 2, 3], vec![1, 2, 3]));
    }

    #[tokio::test]
    async fn a_file_somebody_asks_for_is_saved_however_big_it_is() {
        let folder = std::env::temp_dir().join(format!("janem-big-{}", std::process::id()));
        let big = 26 * 1024 * 1024;
        let film = "x".repeat(big).leak();
        let (base, _asked) = answering(Box::leak(Box::new([("GET /film.mp4", &*film)]))).await;
        let mut bench = bench_with(&base, Some(Store::open(&folder).unwrap()));
        let mut fetch = async |keep: bool, what: &str| {
            let (nonce, url, filename) = ("1".to_owned(), format!("{base}/{what}"), what.to_owned());
            bench.commands.send(Command::FetchAttachment { nonce, message_id: MessageId(5), url, filename, keep }).await.unwrap();
            let wait = std::time::Duration::from_secs(20);
            // a file somebody asked to keep says how far it has got while it comes, so the
            // answer is the first thing said about it that is not a progress note
            loop {
                let came = tokio::time::timeout(wait, bench.events.recv())
                    .await
                    .expect("nothing came of it")
                    .unwrap();
                if !matches!(came, ClientEvent::AttachmentProgress { .. }) {
                    return came;
                }
            }
        };
        let drawn = fetch(false, "film.mp4").await;
        let kept = fetch(true, "film.mp4").await;
        let size = match &kept {
            ClientEvent::AttachmentReady { path, .. } => std::fs::metadata(path).unwrap().len(),
            _ => 0,
        };
        let left = std::fs::read_dir(folder.join("attachments")).unwrap().count();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(matches!(drawn, ClientEvent::AttachmentFailed { .. }), "{drawn:?}");
        assert_eq!((size, left), (big as u64, 1), "{kept:?}");
    }

    #[tokio::test]
    async fn a_file_that_comes_is_put_in_place_whole() {
        let folder = std::env::temp_dir().join(format!("janem-whole-{}", std::process::id()));
        // a string literal is already a &'static str, so there is nothing to leak: `leak` is a
        // method on String, and asking a &str for it is what stopped this test module building
        let body = "the whole thing";
        let (base, _asked) = answering(Box::leak(Box::new([("GET /note.txt", &*body)]))).await;
        let mut bench = bench_with(&base, Some(Store::open(&folder).unwrap()));
        let url = format!("{base}/note.txt");
        bench
            .commands
            .send(Command::FetchAttachment {
                nonce: "1".to_owned(),
                message_id: MessageId(6),
                url,
                filename: "note.txt".to_owned(),
                keep: false,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(20), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        let left: Vec<String> = std::fs::read_dir(folder.join("attachments"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(matches!(came, ClientEvent::AttachmentReady { .. }), "{came:?}");
        assert_eq!(left.len(), 1, "one file, and nothing half written beside it: {left:?}");
        assert!(!left[0].ends_with(".part"), "it is put in place under its own name: {left:?}");
    }

    #[tokio::test]
    async fn a_file_that_is_already_there_is_not_fetched_again() {
        let folder = std::env::temp_dir().join(format!("janem-kept-{}", std::process::id()));
        let store = Store::open(&folder).unwrap();
        // an empty attachment is a real attachment, and this one is already on disk under the
        // name the fetch would give it
        let url = "http://127.0.0.1:9/empty.txt".to_owned();
        let directory = store.media_dir().unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(kept_name(MessageId(6), &url, "empty.txt"));
        std::fs::write(&path, b"").unwrap();
        let expected = path.to_string_lossy().into_owned();
        let mut bench = bench_with("http://127.0.0.1:9", Some(store));
        bench
            .commands
            .send(Command::FetchAttachment {
                nonce: "1".to_owned(),
                message_id: MessageId(6),
                url,
                filename: "empty.txt".to_owned(),
                keep: false,
            })
            .await
            .unwrap();
        let came = tokio::time::timeout(std::time::Duration::from_secs(20), bench.events.recv())
            .await
            .expect("nothing came of it")
            .unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        // nothing listens at that address, so a fetch would have come back as a failure
        assert!(
            matches!(&came, ClientEvent::AttachmentReady { path, .. } if path == &expected),
            "{came:?}"
        );
    }

    #[tokio::test]
    async fn whoever_wrote_the_history_is_asked_about_once() {
        let page = r#"[
            { "id": "3", "channel_id": "11", "content": "c", "author": { "id": "42", "username": "hook", "bot": true, "discriminator": "0000" } },
            { "id": "2", "channel_id": "11", "content": "b", "author": { "id": "41", "username": "kim" }, "mentions": [{ "id": "43", "username": "lee" }] },
            { "id": "1", "channel_id": "11", "content": "a", "author": { "id": "40", "username": "zoe" } }]"#;
        let (base, _asked) = answering(Box::leak(Box::new([("GET /channels/11/messages", page)]))).await;
        let mut bench = bench(&base);
        let tell = |name: &str, body: Value| bench.cache.writer().write().unwrap().apply(name, &body).unwrap();
        tell("GUILD_CREATE", json!({ "id": "10", "name": "big", "channels": [{ "id": "11", "type": 0, "name": "general" }],
            "members": [{ "user": { "id": "40", "username": "zoe" }, "roles": [] }] }));
        let read = || Command::FetchHistory { channel_id: ChannelId(11), before: None, after: None, limit: 50 };
        for turn in 0..3 {
            bench.commands.send(read()).await.unwrap();
            while !matches!(bench.events.recv().await, Some(ClientEvent::HistoryPage { .. })) {}
            let mut about = Vec::new();
            while let Ok(said) = bench.outbound.try_recv() {
                if said["op"] == 8 {
                    assert_eq!(said["d"]["guild_id"], "10");
                    about.push(said["d"]["user_ids"].clone());
                }
            }
            match turn {
                // not the one who is known, nor what a webhook posted
                0 => assert_eq!(about, [json!(["41", "43"])]),
                1 => assert!(about.is_empty(), "asked again: {about:?}"),
                _ => assert_eq!(about.len(), 1, "not asked again after discord refused"),
            }
            if turn == 1 {
                tell("RATE_LIMITED", json!({ "opcode": 8, "retry_after": 1.0, "meta": { "guild_id": "10" } }));
            }
        }
    }

    #[tokio::test]
    async fn commands_that_did_not_come_are_asked_for_again() {
        // the answer is not what was asked for, which is not the same as there being none
        let (base, mut asked) = answering(&[("GET /channels/7/application-command-index", "<html>")]).await;
        let bench = bench(&base);
        for _ in 0..2 {
            bench.commands.send(Command::FetchCommands { nonce: "a".into(), channel_id: ChannelId(7) }).await.unwrap();
            let again = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv()).await.expect("it was not asked again");
            assert!(again.unwrap().starts_with("GET /channels/7/application-command-index"));
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    #[tokio::test]
    async fn what_an_app_offers_is_asked_for_and_sent_as_what_it_stands_for() {
        let (base, mut asked) = answering(&[(
            "GET /channels/7/application-command-index",
            r#"{ "applications": [{ "id": "2", "name": "tunes" }], "application_commands": [
                { "id": "9", "name": "play", "application_id": "8", "type": 1, "version": "1" },
                { "id": "1", "name": "play", "application_id": "2", "type": 1, "version": "33", "guild_id": "10",
                "options": [{ "type": 4, "name": "volume" }, { "type": 3, "name": "song", "autocomplete": true }] }] }"#,
        )])
        .await;
        let mut bench = bench(&base);
        bench.commands.send(Command::FetchCommands { nonce: "a".into(), channel_id: ChannelId(7) }).await.unwrap();
        match bench.events.recv().await {
            Some(ClientEvent::Commands { commands, .. }) => {
                assert_eq!(commands.iter().map(|command| command.app.as_str()).collect::<Vec<_>>(), ["", "tunes"]);
            }
            other => panic!("no commands: {other:?}"),
        }
        asked.recv().await.unwrap();
        let body = |sent: String| serde_json::from_str::<Value>(sent.split_once("\r\n\r\n").unwrap().1).unwrap();

        let ask = Command::CompleteCommand {
            channel_id: ChannelId(7), guild_id: None, name: "play".into(), id: "1".into(), args: vec!["3".into(), "red f".into()], line: "/play 3 red f".into(),
        };
        bench.commands.send(ask).await.unwrap();
        let sent = body(asked.recv().await.unwrap());
        assert_eq!((&sent["type"], &sent["data"]["version"], &sent["data"]["guild_id"]), (&json!(4), &json!("33"), &json!("10")));
        assert_eq!(sent["data"]["options"], json!([
            { "type": 4, "name": "volume", "value": 3 },
            { "type": 3, "name": "song", "value": "red f", "focused": true },
        ]));

        let answer = |nonce: &Value| GatewaySignal::Dispatch {
            name: "APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE".to_owned(),
            body: json!({ "nonce": nonce, "choices": [{ "name": "Red Fan (3:20)", "value": "track:9" }] }),
            sequence: 1,
        };
        // an answer to something else is not about this line
        bench.signals.send(answer(&json!("5"))).await.unwrap();
        bench.signals.send(answer(&sent["nonce"])).await.unwrap();
        match bench.events.recv().await {
            Some(ClientEvent::Choices { line, names }) => {
                assert_eq!((line.as_str(), names), ("/play 3 red f", vec!["Red Fan (3:20)".to_owned()]));
            }
            other => panic!("nothing was offered: {other:?}"),
        }

        // the name goes out as what it stands for, and anything else as it was typed
        for (typed, value) in [("Red Fan (3:20)", "track:9"), ("a blue one", "a blue one")] {
            let run = Command::RunCommand {
                nonce: "b".into(), channel_id: ChannelId(7), guild_id: None, name: "play".into(), id: "1".into(), args: vec!["3".into(), typed.into()],
            };
            bench.commands.send(run).await.unwrap();
            let sent = body(asked.recv().await.unwrap());
            assert_eq!((&sent["type"], &sent["data"]["version"]), (&json!(2), &json!("33")));
            assert_eq!(sent["data"]["options"][1]["value"], json!(value));
        }
    }

    #[tokio::test]
    async fn marking_a_server_read_says_so_channel_by_channel_and_here_as_well() {
        let (base, mut asked) = answering(&[]).await;
        let mut bench = bench(&base);
        let body = json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home", "channels": [
            { "id": "11", "type": 0, "last_message_id": "50" },
            { "id": "12", "type": 0, "last_message_id": "60" },
            { "id": "13", "type": 4 },
        ] }], "read_state": { "entries": [{ "id": "12", "last_message_id": "60", "mention_count": 0 }] } });
        bench.signals.send(GatewaySignal::Dispatch { name: "READY".to_owned(), body, sequence: 1 }).await.unwrap();
        match bench.events.recv().await {
            Some(ClientEvent::Ready { guilds, .. }) => assert_eq!(guilds[0].unread_channels, 1),
            other => panic!("no ready: {other:?}"),
        }
        bench.commands.send(Command::AckGuild { nonce: "a".into(), guild_id: GuildId(10) }).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::GuildAcked { .. })) {}
        let sent = loop {
            let sent = asked.recv().await.unwrap();
            if sent.starts_with("POST /read-states/ack-bulk") {
                break sent;
            }
        };
        let sent: Value = serde_json::from_str(sent.split_once("\r\n\r\n").unwrap().1).unwrap();
        let read = json!([{ "channel_id": "11", "message_id": "50", "read_state_type": 0 }]);
        assert_eq!(sent["read_states"], read, "only what was behind, and only what holds messages");
        assert!(bench.cache.read(|cache| cache.to_read(GuildId(10)).is_empty() && !cache.is_unread(ChannelId(11))));
    }

    #[tokio::test]
    async fn everybody_who_is_in_a_call_is_listed_and_not_only_who_comes_after() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        for (name, body) in [
            ("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })),
            ("GUILD_CREATE", json!({ "id": "10", "name": "here", "voice_states": [{ "user_id": "9", "channel_id": "11" }],
                "members": [{ "nick": "captain", "user": { "id": "9", "username": "sam" } }],
                "channels": [{ "id": "11", "guild_id": "10", "type": 2, "name": "talk", "position": 0 }] })),
            ("VOICE_STATE_UPDATE", json!({ "guild_id": "10", "channel_id": "11", "user_id": "1", "session_id": "s",
                "member": { "user": { "id": "1", "username": "me" } } })),
        ] {
            bench.signals.send(hear(name, body)).await.unwrap();
        }
        async fn listed(bench: &mut Bench) -> Vec<String> {
            let wait = std::time::Duration::from_secs(2);
            loop {
                match tokio::time::timeout(wait, bench.events.recv()).await {
                    Ok(Some(ClientEvent::VoiceMembers { members, .. })) => {
                        return members.into_iter().map(|member| member.name).collect();
                    }
                    Ok(Some(_)) => {}
                    _ => panic!("nobody was listed"),
                }
            }
        }
        assert_eq!(listed(&mut bench).await, ["captain", "me"]);
        // somebody this client has never heard of goes by what they are called there
        let stranger = json!({ "guild_id": "10", "channel_id": "11", "user_id": "8",
            "member": { "nick": "bo", "user": { "id": "8", "username": "robert" } } });
        bench.signals.send(hear("VOICE_STATE_UPDATE", stranger)).await.unwrap();
        assert_eq!(listed(&mut bench).await, ["bo", "captain", "me"]);
        // and a call that was left has nobody in it
        let left = json!({ "guild_id": "10", "channel_id": null, "user_id": "1", "session_id": "s" });
        bench.signals.send(hear("VOICE_STATE_UPDATE", left)).await.unwrap();
        assert!(listed(&mut bench).await.is_empty());
    }

    #[tokio::test]
    async fn the_next_call_is_connected_to_however_the_last_one_ended() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        // nothing is said on these. that somebody came to them at all is what is looked at
        let mut rooms = Vec::new();
        for _ in 0..4 {
            rooms.push(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
        }
        let at = |room: usize| rooms[room].local_addr().unwrap().to_string();
        let came = async |room: usize| {
            let wait = std::time::Duration::from_secs(2);
            tokio::time::timeout(wait, rooms[room].accept()).await.is_ok()
        };
        let sat = |channel: Option<&str>| {
            hear("VOICE_STATE_UPDATE", json!({ "guild_id": "10", "channel_id": channel, "user_id": "1", "session_id": "s" }))
        };
        let server = |room: usize| {
            hear("VOICE_SERVER_UPDATE", json!({ "guild_id": "10", "token": format!("t{room}"), "endpoint": at(room) }))
        };
        let join = |channel: u64| Command::JoinVoice {
            guild_id: Some(GuildId(10)), channel_id: Some(ChannelId(channel)), self_mute: false, self_deaf: false, ring: false,
        };
        // the event side is kept empty, or the loop waits for room in it
        let mut events = std::mem::replace(&mut bench.events, mpsc::channel(1).1);
        tokio::spawn(async move { while events.recv().await.is_some() {} });
        // what a command and a dispatch do is in the order they are taken up
        let settle = || tokio::time::sleep(std::time::Duration::from_millis(50));

        bench.commands.send(join(11)).await.unwrap();
        settle().await;
        for signal in [sat(Some("11")), server(0)] {
            bench.signals.send(signal).await.unwrap();
        }
        assert!(came(0).await, "the first call");
        // straight from one channel into another
        bench.commands.send(join(12)).await.unwrap();
        settle().await;
        for signal in [sat(Some("12")), server(1)] {
            bench.signals.send(signal).await.unwrap();
        }
        assert!(came(1).await, "the second channel");
        // discord moves the call to another machine
        bench.signals.send(server(2)).await.unwrap();
        assert!(came(2).await, "the new machine");
        // somebody with the right to takes this account out, and it comes back
        bench.signals.send(sat(None)).await.unwrap();
        settle().await;
        bench.commands.send(join(12)).await.unwrap();
        settle().await;
        for signal in [sat(Some("12")), server(3)] {
            bench.signals.send(signal).await.unwrap();
        }
        assert!(came(3).await, "back after being taken out");
    }

    #[tokio::test]
    async fn a_microphone_that_was_shut_stays_shut_from_one_call_to_the_next() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let mut rooms = Vec::new();
        for _ in 0..3 {
            rooms.push(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
        }
        let at = |room: usize| rooms[room].local_addr().unwrap().to_string();
        let wait = std::time::Duration::from_secs(2);
        let settle = || tokio::time::sleep(std::time::Duration::from_millis(50));
        let shut = |bench: &Bench| !bench.mic_open.load(std::sync::atomic::Ordering::Relaxed);
        let sat = |channel: Option<&str>| {
            hear("VOICE_STATE_UPDATE", json!({ "guild_id": "10", "channel_id": channel, "user_id": "1", "session_id": "s" }))
        };
        let server = |room: usize| {
            hear("VOICE_SERVER_UPDATE", json!({ "guild_id": "10", "token": format!("t{room}"), "endpoint": at(room) }))
        };
        let join = |channel: Option<u64>| Command::JoinVoice {
            guild_id: Some(GuildId(10)), channel_id: channel.map(ChannelId), self_mute: false, self_deaf: false, ring: false,
        };
        // what discord is told about the microphone, each time it is told anything about the call
        async fn told(bench: &mut Bench) -> Value {
            loop {
                let said = tokio::time::timeout(std::time::Duration::from_secs(2), bench.outbound.recv()).await;
                let said = said.expect("discord was not told").unwrap();
                if said["op"] == 4 {
                    return said["d"]["self_mute"].clone();
                }
            }
        }
        let mut events = std::mem::replace(&mut bench.events, mpsc::channel(1).1);
        tokio::spawn(async move { while events.recv().await.is_some() {} });

        bench.commands.send(join(Some(11))).await.unwrap();
        settle().await;
        assert_eq!(told(&mut bench).await, false);
        bench.signals.send(sat(Some("11"))).await.unwrap();
        bench.signals.send(server(0)).await.unwrap();
        assert!(tokio::time::timeout(wait, rooms[0].accept()).await.is_ok());
        // a key that is held is let go of all the time, and nobody is told
        bench.commands.send(Command::Talking { on: false, held: true }).await.unwrap();
        bench.commands.send(Command::Talking { on: true, held: true }).await.unwrap();
        bench.commands.send(Command::Talking { on: false, held: false }).await.unwrap();
        assert_eq!(told(&mut bench).await, true);
        assert!(shut(&bench));
        // discord moves the call to another machine
        bench.signals.send(server(1)).await.unwrap();
        assert!(tokio::time::timeout(wait, rooms[1].accept()).await.is_ok());
        assert!(shut(&bench), "it was opened when the call moved");
        // and another call is joined after leaving this one
        bench.commands.send(join(None)).await.unwrap();
        bench.signals.send(sat(None)).await.unwrap();
        settle().await;
        assert_eq!(told(&mut bench).await, true);
        bench.commands.send(join(Some(12))).await.unwrap();
        assert_eq!(told(&mut bench).await, true);
        bench.signals.send(sat(Some("12"))).await.unwrap();
        bench.signals.send(server(2)).await.unwrap();
        assert!(tokio::time::timeout(wait, rooms[2].accept()).await.is_ok());
        assert!(shut(&bench), "it was opened by the next call");
        bench.commands.send(Command::Talking { on: true, held: false }).await.unwrap();
        assert_eq!(told(&mut bench).await, false);
        assert!(!shut(&bench));
    }

    /// a voice server, as far as a call being up
    #[cfg(not(feature = "audio"))]
    async fn seated(room: &tokio::net::TcpListener) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
        use futures_util::{SinkExt, StreamExt};
        let up = async {
            let mut ws = tokio_tungstenite::accept_async(room.accept().await.unwrap().0).await.unwrap();
            let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            ws.send(json!({ "op": 8, "d": { "heartbeat_interval": 60000 } }).to_string().into()).await.unwrap();
            ws.next().await.unwrap().unwrap();
            let modes = ["aead_aes256_gcm_rtpsize", "aead_xchacha20_poly1305_rtpsize"];
            let port = udp.local_addr().unwrap().port();
            let ready = json!({ "op": 2, "d": { "ssrc": 5, "ip": "127.0.0.1", "port": port, "modes": modes } });
            ws.send(ready.to_string().into()).await.unwrap();
            let mut asked = [0u8; 74];
            let (_, from) = udp.recv_from(&mut asked).await.unwrap();
            asked[1] = 2;
            asked[8..17].copy_from_slice(b"127.0.0.1");
            asked[72..].copy_from_slice(&from.port().to_be_bytes());
            udp.send_to(&asked, from).await.unwrap();
            let chosen = ws.next().await.unwrap().unwrap();
            let chosen: Value = serde_json::from_str(chosen.to_text().unwrap()).unwrap();
            let session = json!({ "op": 4, "d": { "mode": chosen["d"]["data"]["mode"], "secret_key": vec![0; 32] } });
            ws.send(session.to_string().into()).await.unwrap();
            ws
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), up).await.expect("nobody came")
    }

    // with sound this would open the microphone of whoever runs it
    #[cfg(not(feature = "audio"))]
    #[tokio::test]
    async fn a_call_whose_connection_went_is_come_back_to_and_one_that_ended_is_not() {
        use crate::voice::VoiceState;
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let mut rooms = Vec::new();
        for _ in 0..3 {
            rooms.push(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
        }
        let at = |room: usize| rooms[room].local_addr().unwrap().to_string();
        let answer = |room: usize| [
            hear("VOICE_STATE_UPDATE", json!({ "guild_id": "10", "channel_id": "11", "user_id": "1", "session_id": "s" })),
            hear("VOICE_SERVER_UPDATE", json!({ "guild_id": "10", "token": format!("t{room}"), "endpoint": at(room) })),
        ];
        // the channels discord is asked for, up to one that is waited for
        async fn asked(bench: &mut Bench) -> Value {
            loop {
                let said = tokio::time::timeout(std::time::Duration::from_secs(2), bench.outbound.recv()).await;
                let said = said.expect("discord was not told").unwrap();
                if said["op"] == 4 {
                    return said["d"].clone();
                }
            }
        }
        async fn until(bench: &mut Bench, wanted: impl Fn(&VoiceState) -> bool) {
            loop {
                let said = tokio::time::timeout(std::time::Duration::from_secs(2), bench.events.recv()).await;
                if matches!(said.expect("the call never got there"), Some(ClientEvent::Voice { state }) if wanted(&state)) {
                    return;
                }
            }
        }
        let up = |state: &VoiceState| matches!(state, VoiceState::Ready { .. });
        let join = || Command::JoinVoice {
            guild_id: Some(GuildId(10)), channel_id: Some(ChannelId(11)), self_mute: true, self_deaf: false, ring: false,
        };

        bench.commands.send(join()).await.unwrap();
        assert_eq!(asked(&mut bench).await["channel_id"], "11");
        for signal in answer(0) {
            bench.signals.send(signal).await.unwrap();
        }
        let first = seated(&rooms[0]).await;
        until(&mut bench, up).await;
        // the network has a bad moment. it is left and joined, since discord thinks it is there
        drop(first);
        assert_eq!(asked(&mut bench).await["channel_id"], Value::Null);
        let back = asked(&mut bench).await;
        assert_eq!((&back["guild_id"], &back["channel_id"], &back["self_mute"]), (&json!("10"), &json!("11"), &json!(true)));
        for signal in answer(1) {
            bench.signals.send(signal).await.unwrap();
        }
        let mut second = seated(&rooms[1]).await;
        until(&mut bench, up).await;

        // somebody takes this account out, which is not a thing to come back from
        let out = tokio_tungstenite::tungstenite::protocol::CloseFrame { code: 4014.into(), reason: "".into() };
        second.close(Some(out)).await.unwrap();
        until(&mut bench, |state| matches!(state, VoiceState::Closed(why) if why.contains("taken out"))).await;
        let more = tokio::time::timeout(std::time::Duration::from_millis(200), asked(&mut bench)).await;
        assert!(more.is_err(), "{more:?}");
        // and joining again is a new call
        bench.commands.send(join()).await.unwrap();
        assert_eq!(asked(&mut bench).await["channel_id"], "11");
        for signal in answer(2) {
            bench.signals.send(signal).await.unwrap();
        }
        let _third = seated(&rooms[2]).await;
        until(&mut bench, up).await;

        // a session that is new to discord is in no call, whatever the old one was in
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        assert_eq!(asked(&mut bench).await["channel_id"], Value::Null);
        assert_eq!(asked(&mut bench).await["channel_id"], "11");
    }

    #[test]
    fn a_missing_device_costs_its_own_half_of_the_call() {
        let gone = |what: &str| Error::Protocol(format!("no {what}"));
        let (output, input, said) = super::halves(Ok(1), Err::<u8, _>(gone("microphone"))).unwrap();
        assert_eq!((output, input), (Some(1), None));
        let said = said.unwrap().message();
        assert!(said.starts_with("you can listen but not speak") && said.contains("no microphone"), "{said}");
        let (output, input, said) = super::halves(Err::<u8, _>(gone("speaker")), Ok(2)).unwrap();
        assert_eq!((output, input), (None, Some(2)));
        assert!(said.unwrap().message().starts_with("you can speak but not hear"));
        assert!(matches!(super::halves(Ok(1), Ok(2)), Ok((Some(1), Some(2), None))));
        assert!(super::halves::<u8, u8>(Err(gone("speaker")), Err(gone("microphone"))).is_err());
    }

    #[tokio::test]
    async fn a_share_that_cannot_begin_does_not_end_the_call() {
        let mut bench = bench("http://127.0.0.1:9");
        bench.commands.send(Command::ShareScreen { on: true }).await.unwrap();
        let wait = std::time::Duration::from_secs(2);
        let heard = tokio::time::timeout(wait, bench.events.recv()).await;
        assert!(matches!(heard, Ok(Some(ClientEvent::ShareEnded { .. }))), "{heard:?}");
    }

    #[tokio::test]
    async fn what_a_call_started_ends_with_it() {
        let (said, mut heard) = mpsc::channel::<()>(1);
        let call = tokio::spawn(async move {
            let _listener = Ends(tokio::spawn(async move {
                let _said = said;
                std::future::pending::<()>().await
            }));
            std::future::pending::<()>().await
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        call.abort();
        let over = tokio::time::timeout(std::time::Duration::from_secs(2), heard.recv()).await;
        assert_eq!(over, Ok(None), "the listener outlived the call");
    }

    #[tokio::test]
    async fn leaving_a_call_is_said_to_the_server_the_call_is_in() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let sat = json!({ "guild_id": "10", "channel_id": "11", "user_id": "1", "session_id": "s" });
        bench.signals.send(hear("VOICE_STATE_UPDATE", sat)).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::Moved)) {}
        // the direct messages are on screen, so there is no server to name
        let leave = Command::JoinVoice { guild_id: None, channel_id: None, self_mute: false, self_deaf: false, ring: false };
        bench.commands.send(leave).await.unwrap();
        let sent = loop {
            let sent = bench.outbound.recv().await.unwrap();
            if sent["op"] == 4 {
                break sent;
            }
        };
        assert_eq!(sent["d"]["guild_id"], "10");
        assert!(sent["d"]["channel_id"].is_null());
    }

    #[tokio::test]
    async fn every_page_of_the_pins_is_read_and_then_they_are_seen() {
        let (base, mut asked) = answering(&[
            ("GET /channels/70/messages/pins?limit=50&before=", r#"{ "items": [{ "pinned_at": "2026-03-01T00:00:00+00:00",
                "message": { "id": "2", "channel_id": "70", "content": "old", "author": { "id": "8", "username": "wren" },
                "timestamp": "2026-01-01T00:00:00+00:00" } }], "has_more": false }"#),
            ("GET /channels/70/messages/pins", r#"{ "items": [{ "pinned_at": "2026-03-02T00:00:00+00:00",
                "message": { "id": "3", "channel_id": "70", "content": "new", "author": { "id": "8", "username": "wren" },
                "timestamp": "2026-01-01T00:00:00+00:00" } }], "has_more": true }"#),
        ])
        .await;
        let mut bench = bench(&base);
        let tell = |name: &str, body: Value| bench.cache.writer().write().unwrap().apply(name, &body).unwrap();
        tell("CHANNEL_CREATE", json!({ "id": "70", "type": 1 }));
        tell("CHANNEL_PINS_UPDATE", json!({ "channel_id": "70", "last_pin_timestamp": "2026-03-02T00:00:00+00:00" }));
        bench.commands.send(Command::FetchPins { nonce: "n".to_owned(), channel_id: ChannelId(70) }).await.unwrap();
        let pins = loop {
            if let Some(ClientEvent::Pins { messages, .. }) = bench.events.recv().await {
                break messages;
            }
        };
        assert_eq!(pins.iter().map(|pin| pin.content.as_str()).collect::<Vec<_>>(), ["new", "old"]);
        assert!(asked.recv().await.unwrap().starts_with("GET /channels/70/messages/pins?limit=50 "));
        let second = asked.recv().await.unwrap();
        assert!(second.contains("before=2026-03-02T00%3A00%3A00%2B00%3A00 "), "{second}");
        assert!(asked.recv().await.unwrap().starts_with("POST /channels/70/pins/ack "));
    }

    #[test]
    fn a_friend_request_is_said_unless_discord_says_not_to() {
        let cache = CacheView::new(Cache::new());
        let heard = |more: Value| {
            let mut body = json!({ "id": "8", "type": 3, "user": { "id": "8", "username": "wren" } });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            apply_dispatch(&cache, "RELATIONSHIP_ADD", &body)
        };
        assert!(matches!(heard(json!({})), Some(ClientEvent::FriendRequest { name }) if name == "wren"));
        assert!(matches!(heard(json!({ "should_notify": false })), Some(ClientEvent::Moved)));
        // one this account sent is not news to it
        assert!(matches!(heard(json!({ "type": 4 })), Some(ClientEvent::Moved)));
    }

    #[tokio::test]
    async fn watching_a_share_is_asked_for_in_the_call_it_is_in() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let watch = |who: Option<u64>| Command::WatchShare { user: who.map(UserId) };
        async fn over(bench: &mut Bench) -> String {
            loop {
                if let Some(ClientEvent::WatchEnded { reason }) = bench.events.recv().await {
                    break reason.expect("a reason");
                }
            }
        }
        bench.commands.send(watch(Some(2))).await.unwrap();
        let why = over(&mut bench).await;
        if !cfg!(all(feature = "audio", feature = "video")) {
            assert!(why.contains("without the video feature"), "{why}");
            return;
        }
        assert!(why.contains("join that first"), "{why}");

        let sat = json!({ "guild_id": "10", "channel_id": "11", "user_id": "1", "session_id": "s" });
        bench.signals.send(hear("VOICE_STATE_UPDATE", sat)).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::Moved)) {}
        bench.commands.send(watch(Some(2))).await.unwrap();
        async fn asked(bench: &mut Bench, op: u64) -> Value {
            loop {
                let said = bench.outbound.recv().await.unwrap();
                if said["op"] == op {
                    break said["d"]["stream_key"].clone();
                }
            }
        }
        assert_eq!(asked(&mut bench, 20).await, "guild:10:11:2");
        // whoever shows it can stop for a moment, and only a change of that is news
        for (who, paused) in [("3", true), ("2", false), ("2", true), ("2", true), ("2", false)] {
            let body = json!({ "stream_key": format!("guild:10:11:{who}"), "paused": paused, "viewer_ids": ["1"] });
            bench.signals.send(hear("STREAM_UPDATE", body)).await.unwrap();
        }
        for expected in [true, false] {
            let paused = loop {
                if let Some(ClientEvent::WatchPaused { paused }) = bench.events.recv().await {
                    break paused;
                }
            };
            assert_eq!(paused, expected);
        }
        // it ends for whoever watches when it ends for whoever shows it
        for who in ["3", "2"] {
            let body = json!({ "stream_key": format!("guild:10:11:{who}"), "reason": "stream_ended" });
            bench.signals.send(hear("STREAM_DELETE", body)).await.unwrap();
        }
        assert_eq!(over(&mut bench).await, "share: it was ended");
        // and is left without ending it for them
        bench.commands.send(watch(Some(2))).await.unwrap();
        asked(&mut bench, 20).await;
        bench.commands.send(watch(None)).await.unwrap();
        assert_eq!(asked(&mut bench, 19).await, "guild:10:11:2");
    }

    #[test]
    fn undeafening_puts_the_microphone_back_where_it_was() {
        // deafening mutes as well, because discord refuses the other way round
        assert_eq!(deaf_flags(true, false), (true, true));
        // undeafening is not a mute: it goes back to what the microphone was
        assert_eq!(deaf_flags(false, false), (false, false));
        assert_eq!(deaf_flags(false, true), (true, false), "somebody who was muted stays muted");
    }

    #[test]
    fn a_voice_state_is_a_move_a_takeover_or_nothing() {
        // the channel is what decides, and the session only decides when it did not move
        assert_eq!(seat_change(true, "11", "s", "11", "s"), Seat::Same, "nothing happened");
        assert_eq!(seat_change(true, "11", "s", "12", "s"), Seat::Moved, "the channel changed");
        assert_eq!(seat_change(true, "11", "s", "12", "t"), Seat::Moved, "a move is a move, whatever the session did");
        assert_eq!(seat_change(true, "11", "s", "11", "t"), Seat::Taken, "same channel, another session");
        // and there is nothing to move or take when no call is on
        assert_eq!(seat_change(false, "11", "s", "12", "t"), Seat::Same);
    }

    #[test]
    fn both_answers_are_needed_to_watch_and_only_those_about_it() {
        let mut watched = Watched { key: "guild:10:11:2".to_owned(), ..Default::default() };
        let mine = json!({ "stream_key": "guild:10:11:1", "rtc_server_id": "50", "endpoint": "no", "token": "no" });
        watched.hears("STREAM_CREATE", &mine, "s");
        watched.hears("STREAM_SERVER_UPDATE", &mine, "s");
        assert_eq!(watched.ticket, Default::default());
        let theirs = json!({ "stream_key": "guild:10:11:2", "rtc_server_id": "60", "endpoint": "e", "token": "t" });
        // they come in either order
        assert!(!watched.hears("STREAM_SERVER_UPDATE", &theirs, "s") && !watched.ticket.complete());
        assert!(!watched.hears("STREAM_CREATE", &theirs, "s") && watched.ticket.complete());
        assert_eq!((watched.ticket.server_id.as_str(), watched.ticket.session_id.as_str()), ("60", "s"));
        assert!(watched.hears("STREAM_DELETE", &theirs, "s"));
    }

    #[cfg(feature = "video")]
    #[tokio::test]
    async fn a_share_that_discord_ends_is_over_here_too() {
        let mut bench = bench("http://127.0.0.1:9");
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let sat = json!({ "guild_id": "10", "channel_id": "11", "user_id": "1", "session_id": "s" });
        bench.signals.send(hear("VOICE_STATE_UPDATE", sat)).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::Moved)) {}
        bench.commands.send(Command::ShareScreen { on: true }).await.unwrap();
        while bench.outbound.recv().await.unwrap()["op"] != 18 {}
        // somebody else's share ending is theirs
        for who in ["2", "1"] {
            let body = json!({ "stream_key": format!("guild:10:11:{who}"), "reason": "stream_full" });
            bench.signals.send(hear("STREAM_DELETE", body)).await.unwrap();
        }
        let reason = loop {
            if let Some(ClientEvent::ShareEnded { reason }) = bench.events.recv().await {
                break reason;
            }
        };
        assert!(reason.contains("all the people"), "{reason}");
        let said = bench.outbound.recv().await.unwrap();
        assert_eq!((said["op"].as_u64(), said["d"]["self_video"].as_bool()), (Some(4), Some(false)));
        // and another can be started
        bench.commands.send(Command::ShareScreen { on: true }).await.unwrap();
        while bench.outbound.recv().await.unwrap()["op"] != 18 {}
    }

    #[tokio::test]
    async fn calling_somebody_rings_them_once_the_call_is_there() {
        let (base, mut asked) = answering(&[]).await;
        let mut bench = bench(&base);
        let call = |ring| Command::JoinVoice {
            guild_id: None, channel_id: Some(ChannelId(70)), self_mute: false, self_deaf: false, ring,
        };
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.commands.send(call(true)).await.unwrap();
        while bench.outbound.recv().await.unwrap()["op"] != 4 {}
        // somebody else's call is not the one
        bench.signals.send(hear("CALL_CREATE", json!({ "channel_id": "71", "ringing": [] }))).await.unwrap();
        bench.signals.send(hear("CALL_CREATE", json!({ "channel_id": "70", "ringing": [] }))).await.unwrap();
        let sent = asked.recv().await.unwrap();
        assert!(sent.starts_with("POST /channels/70/call/ring "), "{sent}");
        assert!(sent.ends_with(r#"{"recipients":null}"#), "{sent}");
        // one that is going already is only joined, and nobody is rung a second time
        bench.commands.send(call(true)).await.unwrap();
        while bench.outbound.recv().await.unwrap()["op"] != 4 {}
        bench.signals.send(hear("CALL_CREATE", json!({ "channel_id": "70", "ringing": [] }))).await.unwrap();
        let decline = Command::Chore { nonce: "n".to_owned(), chore: crate::Chore::Decline(ChannelId(70)) };
        bench.commands.send(decline).await.unwrap();
        let sent = asked.recv().await.unwrap();
        assert!(sent.starts_with("POST /channels/70/call/stop-ringing "), "{sent}");
    }

    #[tokio::test]
    async fn a_session_that_starts_over_reads_the_open_channel_again() {
        let (base, mut asked) = answering(&[("GET /channels/7/messages", "[]")]).await;
        let mut bench = bench(&base);
        let ready = || GatewaySignal::Dispatch {
            name: "READY".to_owned(),
            body: json!({ "user": { "id": "1", "username": "me" },
                "guilds": [{ "id": "10", "name": "big", "channels": [{ "id": "7", "type": 0, "name": "general" }] }] }),
            sequence: 1,
        };
        bench.signals.send(ready()).await.unwrap();
        assert!(matches!(bench.events.recv().await, Some(ClientEvent::Ready { .. })));
        let open = Command::FetchHistory { channel_id: ChannelId(7), before: None, after: None, limit: 50 };
        bench.commands.send(open).await.unwrap();
        let mut page = async || loop {
            let wait = std::time::Duration::from_secs(2);
            let said = tokio::time::timeout(wait, asked.recv()).await.expect("the page was not asked for").unwrap();
            if said.starts_with("GET /channels/7/messages") {
                break;
            }
        };
        page().await;
        let mut looked_at = || {
            let mut said = std::iter::from_fn(|| bench.outbound.try_recv().ok());
            said.any(|said| said["op"] == 14 && said["d"]["guild_id"] == "10" && said["d"]["channels"].get("7").is_some())
        };
        assert!(looked_at());
        bench.signals.send(ready()).await.unwrap();
        page().await;
        assert!(looked_at(), "discord was not told again what is being looked at");
    }

    #[tokio::test]
    async fn a_vote_is_sent_whole_and_counted_once() {
        let (base, mut asked) = answering(&[]).await;
        let mut bench = bench(&base);
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let poll = json!({ "question": { "text": "tea?" }, "answers": [
            { "answer_id": 1, "poll_media": { "text": "yes" } }, { "answer_id": 2, "poll_media": { "text": "no" } }] });
        let asks = json!({ "id": "5", "channel_id": "7", "author": { "id": "9", "username": "x" }, "content": "",
            "timestamp": "2026-01-01T00:00:00+00:00", "poll": poll });
        bench.signals.send(hear("MESSAGE_CREATE", asks)).await.unwrap();
        let vote = |who: &str, answer: u32| json!({ "channel_id": "7", "message_id": "5", "user_id": who, "answer_id": answer });
        bench.signals.send(hear("MESSAGE_POLL_VOTE_ADD", vote("9", 1))).await.unwrap();
        while !matches!(bench.events.recv().await, Some(ClientEvent::MessageUpdated { .. })) {}
        let counts = |bench: &Bench| {
            let message = bench.cache.read(|cache| cache.message(ChannelId(7), MessageId(5)).cloned()).unwrap();
            let counts = message.poll.unwrap().results.unwrap().answer_counts;
            let mut counts: Vec<_> = counts.iter().map(|count| (count.id, count.count, count.me_voted)).collect();
            counts.sort_unstable();
            counts
        };
        // picking one, picking the other instead, and taking that back
        let steps = [
            (1, "[1]", vec![(1, 2, true)]),
            (2, "[2]", vec![(1, 1, false), (2, 1, true)]),
            (2, "[]", vec![(1, 1, false), (2, 0, false)]),
        ];
        for (answer, sent, after) in steps {
            let pick = Command::VotePoll { nonce: "v".into(), channel_id: ChannelId(7), message_id: MessageId(5), answer };
            bench.commands.send(pick).await.unwrap();
            let said = loop {
                let said = asked.recv().await.unwrap();
                if said.starts_with("PUT") {
                    break said;
                }
            };
            assert!(said.starts_with("PUT /channels/7/polls/5/answers/@me "), "{said}");
            assert!(said.ends_with(&format!("{{\"answer_ids\":{sent}}}")), "{said}");
            while counts(&bench) != after {
                let wait = std::time::Duration::from_secs(2);
                tokio::time::timeout(wait, bench.events.recv()).await.expect("it was not counted").unwrap();
            }
            // discord says it as well, and it is not a second vote
            if sent != "[]" {
                bench.signals.send(hear("MESSAGE_POLL_VOTE_ADD", vote("1", answer))).await.unwrap();
                while !matches!(bench.events.recv().await, Some(ClientEvent::MessageUpdated { .. })) {}
                assert_eq!(counts(&bench), after);
            }
        }
    }

    #[tokio::test]
    async fn a_forum_lists_what_is_going_on_in_it_and_not_only_what_is_over() {
        let (base, _asked) = answering(&[(
            "GET /channels/11/threads/archived/public?limit=50&before=2026-01-02T00%3A00%3A00%2B00%3A00",
            r#"{ "threads": [{ "id": "40", "type": 11, "name": "older", "parent_id": "11",
                "thread_metadata": { "archive_timestamp": "2026-01-01T00:00:00+00:00" } }], "has_more": false }"#,
        ), (
            "GET /channels/11/threads/archived/public?limit=50 ",
            r#"{ "threads": [{ "id": "50", "type": 11, "name": "old", "parent_id": "11" },
                { "id": "51", "type": 11, "name": "rules", "parent_id": "11", "flags": 2,
                "thread_metadata": { "archive_timestamp": "2026-01-02T00:00:00+00:00" } }], "has_more": true }"#,
        )])
        .await;
        let mut bench = bench(&base);
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        let place = json!({ "id": "10", "name": "x", "channels": [{ "id": "11", "type": 15 }, { "id": "12", "type": 0 }] });
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [place] }))).await.unwrap();
        let thread = |id: &str, parent: &str| json!({ "id": id, "type": 11, "name": id, "parent_id": parent });
        let sync = json!({ "guild_id": "10", "threads": [thread("60", "11"), thread("61", "11"), thread("62", "12")] });
        bench.signals.send(hear("THREAD_LIST_SYNC", sync)).await.unwrap();
        while bench.cache.read(|cache| cache.channel(ChannelId(62)).is_none()) {
            bench.events.recv().await.unwrap();
        }
        bench.commands.send(Command::FetchForumPosts { nonce: "f".into(), channel_id: ChannelId(11), before: None }).await.unwrap();
        let (posts, before) = loop {
            if let Some(ClientEvent::ForumPosts { posts, older, .. }) = bench.events.recv().await {
                break (posts, older);
            }
        };
        assert_eq!(posts.iter().map(|post| post.id.0).collect::<Vec<_>>(), [51, 61, 60, 50]);
        // there were more than one page of them
        assert!(before.is_some());
        bench.commands.send(Command::FetchForumPosts { nonce: "g".into(), channel_id: ChannelId(11), before }).await.unwrap();
        let (posts, before) = loop {
            if let Some(ClientEvent::OlderPosts { posts, older, .. }) = bench.events.recv().await {
                break (posts, older);
            }
        };
        assert_eq!((posts.iter().map(|post| post.id.0).collect::<Vec<_>>(), before), (vec![40], None));
        let looked = std::iter::from_fn(|| bench.outbound.try_recv().ok()).any(|sent| {
            sent["op"] == 14 && sent["d"]["channels"].get("11").is_some()
        });
        assert!(looked, "discord was never asked to say what goes on in it");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_is_said_quickly_arrives_in_the_order_it_was_said() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bench = bench(&format!("http://{}", listener.local_addr().unwrap()));
        let say = async |channel: u64, content: &str| {
            let (nonce, content) = (content.to_owned(), content.to_owned());
            let said = Command::SendMessage { nonce, channel_id: ChannelId(channel), content, reply_to: None };
            bench.commands.send(said).await.unwrap();
        };
        let hear = async || {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut said = Vec::new();
            while !said.ends_with(b"}") {
                assert_ne!(socket.read_buf(&mut said).await.unwrap(), 0);
            }
            (socket, String::from_utf8_lossy(&said).into_owned())
        };
        let soon = std::time::Duration::from_millis(300);
        say(7, "one").await;
        say(7, "two").await;
        let (mut first, said) = hear().await;
        assert!(said.contains("\"one\""), "{said}");
        assert!(tokio::time::timeout(soon, hear()).await.is_err(), "the second did not wait for the first to be there");
        // another conversation has nothing to do with it
        say(8, "elsewhere").await;
        let (_other, said) = tokio::time::timeout(soon, hear()).await.expect("it was held up as well");
        assert!(said.contains("elsewhere"), "{said}");
        // one that is refused does not hold up the rest
        first.write_all(b"HTTP/1.1 403 no\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}").await.unwrap();
        let (_second, said) = tokio::time::timeout(soon, hear()).await.expect("the second was never sent");
        assert!(said.contains("\"two\""), "{said}");
    }

    #[tokio::test]
    async fn a_channel_whose_newest_message_was_deleted_can_be_read() {
        // discord goes on naming the one that is gone, and nobody can get as far as that
        for (page, read, first) in [
            (r#"[{ "id": "4", "channel_id": "7", "content": "hey", "author": { "id": "9", "username": "kim" } }]"#, "4", None),
            (r#"[{ "id": "4", "channel_id": "7", "content": "hey", "author": { "id": "9", "username": "kim" } }]"#, "3", Some(4)),
            ("[]", "3", None),
        ] {
            let (base, mut asked) = answering(Box::leak(Box::new([("GET /channels/7/messages", page)]))).await;
            let bench = bench(&base);
            let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
            let place = json!({ "id": "3", "name": "x", "channels": [{ "id": "7", "type": 0, "name": "a", "last_message_id": "5" }] });
            let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [place],
                "read_state": [{ "id": "7", "last_message_id": read, "mention_count": 1 }] });
            bench.signals.send(hear("READY", ready)).await.unwrap();
            let unread = |bench: &Bench| bench.cache.read(|cache| cache.is_unread(ChannelId(7)));
            while !unread(&bench) {
                tokio::task::yield_now().await;
            }
            let open = Command::FetchHistory { channel_id: ChannelId(7), before: None, after: None, limit: 50 };
            bench.commands.send(open).await.unwrap();
            // the one that is there was not read yet, so it is up to whoever looks at it
            if let Some(seen) = first {
                while !asked.recv().await.unwrap().starts_with("GET /channels/7/messages") {}
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                assert!(unread(&bench), "nobody has looked at it yet");
                bench.commands.send(Command::AckMessage { channel_id: ChannelId(7), message_id: MessageId(seen) }).await.unwrap();
            }
            let told = async {
                while !asked.recv().await.unwrap().starts_with("POST /channels/7/messages/5/ack") {}
                while unread(&bench) {
                    tokio::task::yield_now().await;
                }
            };
            let wait = std::time::Duration::from_secs(3);
            assert!(tokio::time::timeout(wait, told).await.is_ok(), "read up to {read}, and it stays unread");
        }
    }

    #[tokio::test]
    async fn a_reaction_picked_twice_is_put_on_and_taken_off() {
        let (base, mut asked) = answering(&[]).await;
        let bench = bench(&base);
        let hear = |name: &str, body: Value| GatewaySignal::Dispatch { name: name.to_owned(), body, sequence: 1 };
        bench.signals.send(hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }))).await.unwrap();
        let said = json!({ "id": "5", "channel_id": "7", "content": "hey", "author": { "id": "9", "username": "kim" } });
        bench.signals.send(hear("MESSAGE_CREATE", said)).await.unwrap();
        while bench.cache.read(|cache| cache.message(ChannelId(7), MessageId(5)).is_none()) {
            tokio::task::yield_now().await;
        }
        // discord has not said a word about the first by the time of the second
        for emoji in ["\u{1f525}", "cat:8"] {
            for way in ["PUT", "DELETE"] {
                let (nonce, emoji) = ("r".to_owned(), emoji.to_owned());
                let pick = Command::AddReaction { nonce, channel_id: ChannelId(7), message_id: MessageId(5), emoji };
                bench.commands.send(pick).await.unwrap();
                let mut line = asked.recv().await.unwrap();
                while line.starts_with("GET") {
                    line = asked.recv().await.unwrap();
                }
                assert!(line.starts_with(way), "{way}: {}", line.lines().next().unwrap_or_default());
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_is_turned_on_and_off_again_ends_up_off() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bench = bench(&format!("http://{}", listener.local_addr().unwrap()));
        let guild = Some(GuildId(5));
        let mute = |minutes| Command::Chore { nonce: "m".to_owned(), chore: crate::Chore::Mute { guild, channel: None, minutes } };
        bench.commands.send(mute(Some(0))).await.unwrap();
        bench.commands.send(mute(None)).await.unwrap();
        let hear = async || {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut said = Vec::new();
            while !said.ends_with(b"}") {
                assert_ne!(socket.read_buf(&mut said).await.unwrap(), 0);
            }
            (socket, String::from_utf8_lossy(&said).into_owned())
        };
        let soon = std::time::Duration::from_millis(300);
        let (mut first, said) = hear().await;
        assert!(said.contains("\"muted\":true"), "{said}");
        assert!(tokio::time::timeout(soon, hear()).await.is_err(), "undoing it did not wait for it to be done");
        // a call that rings is answered at once, whatever else is on its way
        bench.commands.send(Command::Chore { nonce: "d".to_owned(), chore: crate::Chore::Decline(ChannelId(9)) }).await.unwrap();
        let (_call, said) = tokio::time::timeout(soon, hear()).await.expect("the call rang on");
        assert!(said.contains("stop-ringing"), "{said}");
        first.write_all(b"HTTP/1.1 200 ok\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}").await.unwrap();
        let (_second, said) = tokio::time::timeout(soon, hear()).await.expect("it was never undone");
        assert!(said.contains("\"muted\":false"), "{said}");
    }

    #[tokio::test]
    async fn a_channel_that_goes_fast_is_not_marked_read_once_for_every_message() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut bench = bench(&format!("http://{}", listener.local_addr().unwrap()));
        let read = |id: u64| Command::AckMessage { channel_id: ChannelId(7), message_id: MessageId(id) };
        for id in 1..=10 {
            bench.commands.send(read(id)).await.unwrap();
        }
        let mut heard = Vec::new();
        let wait = std::time::Duration::from_secs(3);
        while let Ok(Ok((mut socket, _))) = tokio::time::timeout(wait, listener.accept()).await {
            let mut said = Vec::new();
            while !said.windows(4).any(|end| end == b"\r\n\r\n") {
                assert_ne!(socket.read_buf(&mut said).await.unwrap(), 0);
            }
            let said = String::from_utf8_lossy(&said).into_owned();
            heard.push(said.split_whitespace().nth(1).unwrap().rsplit('/').nth(1).unwrap().to_owned());
            // the last one is refused, which is nothing anybody has to be told
            let answer = if said.contains("/10/ack") { "500 no" } else { "200 ok" };
            socket.write_all(format!("HTTP/1.1 {answer}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}").as_bytes()).await.unwrap();
        }
        assert!(heard.len() <= 2 && heard.last().is_some_and(|id| id == "10"), "{heard:?}");
        while let Ok(event) = bench.events.try_recv() {
            assert!(!matches!(event, ClientEvent::CommandFailed { .. }), "{event:?}");
        }
        // and one after that goes out again
        bench.commands.send(read(11)).await.unwrap();
        assert!(tokio::time::timeout(wait, listener.accept()).await.is_ok());
    }

    #[tokio::test]
    async fn two_answers_to_a_poll_given_quickly_are_both_kept() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bench = bench(&format!("http://{}", listener.local_addr().unwrap()));
        let poll = json!({ "question": { "text": "tea?" }, "allow_multiselect": true, "answers": [
            { "answer_id": 1, "poll_media": { "text": "green" } }, { "answer_id": 2, "poll_media": { "text": "black" } }] });
        let asks = json!({ "id": "5", "channel_id": "7", "author": { "id": "9", "username": "x" }, "content": "", "poll": poll });
        {
            let writer = bench.cache.writer();
            let mut cache = writer.write().unwrap();
            cache.apply("READY", &json!({ "user": { "id": "1", "username": "me" }, "guilds": [] })).unwrap();
            cache.apply("MESSAGE_CREATE", &asks).unwrap();
        }
        for answer in [1, 2] {
            let pick = Command::VotePoll { nonce: "v".into(), channel_id: ChannelId(7), message_id: MessageId(5), answer };
            bench.commands.send(pick).await.unwrap();
        }
        let mut last = String::new();
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut said = Vec::new();
            while !said.ends_with(b"}") {
                assert_ne!(socket.read_buf(&mut said).await.unwrap(), 0);
            }
            // long enough for the other one to go out, if it does not wait
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            socket.write_all(b"HTTP/1.1 204 ok\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await.unwrap();
            last = String::from_utf8_lossy(&said).into_owned();
        }
        assert!(last.ends_with("{\"answer_ids\":[1,2]}") || last.ends_with("{\"answer_ids\":[2,1]}"), "{last}");
    }

    #[tokio::test]
    async fn whoever_reacted_is_listed_past_the_first_hundred() {
        let people = |ids: std::ops::Range<u64>| {
            let people = ids.map(|id| json!({ "id": id.to_string(), "username": format!("p{id}") }));
            &*json!(people.collect::<Vec<_>>()).to_string().leak()
        };
        let (base, _asked) = answering(Box::leak(Box::new([
            ("GET /channels/7/messages/5/reactions/cat%3A8?limit=100&after=299", people(300..303)),
            ("GET /channels/7/messages/5/reactions/cat%3A8?limit=100", people(200..300)),
            ("GET /channels/7/messages/5/reactions/", people(1..3)),
        ])))
        .await;
        let rest = Rest::with_base("t".to_owned(), &base).unwrap();
        let cache = CacheView::new(Cache::new());
        let said = json!({ "id": "5", "channel_id": "7", "content": "hey", "author": { "id": "9", "username": "kim" },
            "reactions": [{ "count": 103, "me": false, "emoji": { "id": "8", "name": "cat" } },
                { "count": 2, "me": false, "emoji": { "id": null, "name": "x" } }] });
        cache.writer().write().unwrap().keep_message(&said).unwrap();
        let rows = answer(&rest, &cache, crate::Ask::Reactors(ChannelId(7), MessageId(5))).await.unwrap();
        assert_eq!(rows.len(), 100 + 1 + 2);
        assert_eq!((rows[100].text.as_str(), rows[102].text.as_str()), ("cat  more of them", "x  p2"));
        let rows = answer(&rest, &cache, rows[100].more.clone().expect("the rest can be asked for")).await.unwrap();
        assert_eq!((rows.len(), rows[2].text.as_str()), (3, "cat  p302"));
        assert!(rows.iter().all(|row| row.more.is_none()));
    }

    #[tokio::test]
    async fn closed_threads_and_mentions_go_on_past_the_first_page() {
        use crate::Ask;
        let said = |id: u64| json!({ "id": id.to_string(), "channel_id": "7", "content": "hey @me" });
        let full = json!((0..25).map(|at| said(100 - at)).collect::<Vec<_>>());
        let shut = |id: &str, more: bool| {
            let at = format!("2026-12-{id}T10:00:00+00:00");
            json!({ "has_more": more, "threads": [{ "id": id, "type": 11, "guild_id": "3", "parent_id": "7",
                "name": format!("thread {id}"), "thread_metadata": { "archived": true, "archive_timestamp": at } }] })
        };
        let page = |path: &'static str, body: Value| (path, &*body.to_string().leak());
        let threads = "GET /channels/7/threads/archived/public?limit=50";
        let (base, _asked) = answering(Box::leak(Box::new([
            page("GET /users/@me/mentions?limit=25&roles=true&everyone=true&before=76", json!([said(5)])),
            page("GET /users/@me/mentions", full),
            page("GET /channels/7/threads/archived/public?limit=50&before=2026-12-20T10%3A00%3A00%2B00%3A00", shut("19", false)),
            page(threads, shut("20", true)),
        ])))
        .await;
        let rest = Rest::with_base("t".to_owned(), &base).unwrap();
        let cache = CacheView::new(Cache::default());
        for (ask, first, last) in [
            (Ask::Mentions(None), 25, "someone: hey @me"),
            (Ask::Archived(ChannelId(7), None), 1, "thread 19"),
        ] {
            let mut rows = answer(&rest, &cache, ask).await.unwrap();
            assert_eq!(rows.len(), first + 1);
            assert!(rows[..first].iter().all(|row| row.more.is_none() && row.channel.is_some()));
            assert!(rows[..first].iter().all(|row| row.mention == (first == 25)));
            let more = rows.pop().unwrap().more.expect("the rest is asked for from the last line");
            let rows = answer(&rest, &cache, more).await.unwrap();
            assert_eq!(rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), [last]);
            assert!(rows[0].more.is_none(), "that was all of them");
        }
    }

    #[tokio::test]
    async fn closed_private_threads_are_listed_with_the_others() {
        use crate::Ask;
        let shut = |id: &str, kind: u8, more: bool| {
            let about = json!({ "archived": true, "archive_timestamp": format!("2026-12-{id}T10:00:00+00:00") });
            json!({ "has_more": more, "threads": [{ "id": id, "type": kind, "guild_id": "3", "parent_id": "7",
                "name": format!("t{id}"), "thread_metadata": about }] })
        };
        let page = |path: &'static str, body: Value| (path, &*body.to_string().leak());
        let texts = |rows: &[crate::ask::Row]| rows.iter().map(|row| row.text.clone()).collect::<Vec<_>>();
        // everybody sees the ones they were in, which go by id, and a moderator sees all of them
        for (can, mine) in [("66560", true), ("17179935744", false)] {
            let (base, mut asked) = answering(Box::leak(Box::new([
                page("GET /channels/7/users/@me/threads/archived/private?limit=50&before=21 ", shut("12", 12, false)),
                page("GET /channels/7/users/@me/threads/archived/private?limit=50 ", shut("21", 12, true)),
                page("GET /channels/7/threads/archived/private?limit=50&before=2026-12-23T10%3A00%3A00%2B00%3A00 ", shut("13", 12, false)),
                page("GET /channels/7/threads/archived/private?limit=50 ", shut("23", 12, true)),
                page("GET /channels/7/threads/archived/public", shut("20", 11, false)),
                page("GET /channels/8/threads/archived/public", shut("19", 11, false)),
            ])))
            .await;
            let rest = Rest::with_base("t".to_owned(), &base).unwrap();
            let cache = CacheView::new(Cache::new());
            let place = json!({ "id": "3", "name": "x", "owner_id": "2", "roles": [{ "id": "3", "name": "all", "permissions": can }],
                "members": [{ "user": { "id": "1", "username": "me" }, "roles": [] }],
                "channels": [{ "id": "7", "type": 0, "name": "a" }, { "id": "8", "type": 15, "name": "b" }] });
            let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [place] });
            cache.writer().write().unwrap().apply("READY", &ready).unwrap();
            let rows = answer(&rest, &cache, Ask::Archived(ChannelId(7), None)).await.unwrap();
            let (first, next) = if mine { ("t21  private", "t12  private") } else { ("t23  private", "t13  private") };
            assert_eq!(texts(&rows), ["t20", first, "older private threads"]);
            assert!(rows[1].thread && rows[1].channel.is_some());
            let rows = answer(&rest, &cache, rows[2].more.clone().unwrap()).await.unwrap();
            assert_eq!(texts(&rows), [next]);
            // a forum has none, and is not asked
            while asked.try_recv().is_ok() {}
            let rows = answer(&rest, &cache, Ask::Archived(ChannelId(8), None)).await.unwrap();
            assert_eq!(texts(&rows), ["t19"]);
            assert!(asked.recv().await.unwrap().contains("/channels/8/threads/archived/public"));
            assert!(asked.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn a_search_takes_the_names_that_are_on_screen() {
        let (base, mut asked) = answering(&[("GET /guilds/3/messages/search", r#"{ "messages": [], "total_results": 0 }"#)]).await;
        let rest = Rest::with_base("t".to_owned(), &base).unwrap();
        let cache = CacheView::new(Cache::new());
        let person = |id: &str, name: &str, shown: &str, nick: Value| json!({ "user": { "id": id, "username": name, "global_name": shown }, "nick": nick, "roles": [] });
        let place = json!({ "id": "3", "name": "x", "channels": [{ "id": "7", "type": 0, "name": "general" }, { "id": "8", "type": 4, "name": "general" }],
            "members": [person("20", "wren.k", "Wren", Value::Null), person("21", "al_1990", "Al", json!("Big Al"))] });
        let other = json!({ "id": "4", "name": "y", "channels": [{ "id": "9", "type": 0, "name": "elsewhere" }] });
        let ready = json!({ "user": { "id": "1", "username": "sam" }, "guilds": [place, other] });
        cache.writer().write().unwrap().apply("READY", &ready).unwrap();
        for (words, sent) in [
            ("from:wren.k tea", "content=tea&author_id=20"),
            ("from:Wren tea", "content=tea&author_id=20"),
            ("from:@wren tea", "content=tea&author_id=20"),
            ("from:\"big al\" tea", "content=tea&author_id=21"),
            ("mentions:me", "mentions=1"),
            ("in:general in:#general tea", "content=tea&channel_id=7&channel_id=7"),
            ("\"from:nobody\"", "content=%22from%3Anobody%22"),
        ] {
            let ask = crate::Ask::Search { guild: Some(GuildId(3)), channel: ChannelId(7), words: words.to_owned(), page: 0 };
            answer(&rest, &cache, ask).await.unwrap();
            let line = asked.recv().await.unwrap();
            assert!(line.starts_with(&format!("GET /guilds/3/messages/search?{sent}&offset=0 ")), "{words}: {line}");
        }
        // a name that is nobody's is said, and not looked for as if it was a word
        for (words, why) in [("from:nobody tea", "nobody called nobody"), ("in:elsewhere tea", "no channel called elsewhere"), ("from: tea", "from: wants")] {
            let ask = crate::Ask::Search { guild: Some(GuildId(3)), channel: ChannelId(7), words: words.to_owned(), page: 0 };
            let rows = answer(&rest, &cache, ask).await.unwrap();
            assert!(rows.len() == 1 && rows[0].text.contains(why), "{rows:?}");
            assert!(asked.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn a_place_that_cannot_be_searched_yet_is_not_one_with_nothing_in_it() {
        let (base, mut asked) = answering(&[(
            "GET /channels/7/messages/search",
            r#"{ "message": "Index not yet available", "code": 110000, "retry_after": 0.01 }"#,
        )])
        .await;
        let rest = Rest::with_base("t".to_owned(), &base).unwrap();
        let said = rest.search_channel(ChannelId(7), "hey", 25).await.expect_err("nothing was searched").message();
        assert!(said.contains("getting this ready"), "{said}");
        let mut times = 0;
        while asked.try_recv().is_ok() {
            times += 1;
        }
        assert!(times >= 3, "it is asked again before giving up");
    }

    #[tokio::test]
    async fn a_slow_answer_does_not_hold_up_what_is_being_said() {
        // a server that takes the call and never answers it
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", silent.local_addr().unwrap());
        let slow = [
            Command::FetchStickers { guild_id: Some(GuildId(1)) },
            Command::SendSticker { nonce: "a".into(), channel_id: ChannelId(7), sticker_id: "5".into() },
            Command::PinMessage { nonce: "b".into(), channel_id: ChannelId(7), message_id: MessageId(1), pinned: true },
        ];
        for command in slow {
            let what = format!("{command:?}");
            let mut bench = bench(&base);
            bench.commands.send(command).await.unwrap();
            // long enough for the loop to have taken it up
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let body = json!({ "id": "11", "channel_id": "7", "content": "hi",
                "author": { "id": "9", "username": "somebody" }, "timestamp": "2026-12-20T17:00:00+00:00" });
            let name = "MESSAGE_CREATE".to_owned();
            bench.signals.send(GatewaySignal::Dispatch { name, body, sequence: 1 }).await.unwrap();
            let heard = tokio::time::timeout(std::time::Duration::from_secs(2), bench.events.recv()).await;
            assert!(matches!(heard, Ok(Some(ClientEvent::MessageCreated { .. }))), "{what} held it up: {heard:?}");
        }
    }

    #[test]
    fn what_only_the_cache_hears_still_reaches_the_screen() {
        let cache = CacheView::new(Cache::new());
        let joined = json!({ "guild_id": "10", "user_id": "9", "channel_id": "11" });
        assert!(matches!(apply_dispatch(&cache, "VOICE_STATE_UPDATE", &joined), Some(ClientEvent::Moved)));
        // the event is built from the name, so a write the cache refused would still send it:
        // this is what says the write landed, and the name of the test would not be true of a
        // cache that heard nothing
        let rooms = cache.read(|cache| cache.voice_rooms(GuildId(10)));
        assert!(
            rooms.iter().any(|(channel, people)| *channel == ChannelId(11)
                && people.iter().any(|person| person.user.0 == 9)),
            "where it went was not kept"
        );
        let quiet = json!({ "guild_id": "10", "muted": true });
        assert!(matches!(apply_dispatch(&cache, "USER_GUILD_SETTINGS_UPDATE", &quiet), Some(ClientEvent::Moved)));
        assert!(cache.read(|cache| cache.is_muted(10)), "the mute was not taken");
    }

    #[test]
    fn a_message_dispatch_carries_the_message() {
        let cache = CacheView::new(Cache::new());
        let body = json!({
            "id": "11",
            "channel_id": "200",
            "author": { "id": "9", "username": "aarav" },
            "content": "hi",
            "timestamp": "2026-12-20T17:00:00+00:00"
        });
        let event = apply_dispatch(&cache, "MESSAGE_CREATE", &body).expect("message event");
        match event {
            ClientEvent::MessageCreated { channel_id, message } => {
                assert_eq!(channel_id, ChannelId(200));
                assert_eq!(message.content, "hi");
            }
            other => panic!("wrong event: {other:?}"),
        }
    }

    #[test]
    fn the_second_frame_of_a_big_account_starts_the_session_too() {
        assert!(starts_the_session("READY"));
        assert!(starts_the_session("READY_SUPPLEMENTAL"));
        assert!(!starts_the_session("MESSAGE_CREATE"));
        assert!(!starts_the_session("GUILD_CREATE"));
    }

    #[tokio::test]
    async fn a_status_changed_elsewhere_keeps_the_words_that_go_with_it() {
        let mut bench = bench("http://127.0.0.1:9");
        let set = Command::SetPresence { status: "online".into(), activity: Some("shipping janem".into()) };
        bench.commands.send(set).await.unwrap();
        let first = bench.outbound.recv().await.unwrap();
        assert_eq!(first["d"]["status"], "online");
        let changed = GatewaySignal::Dispatch { name: "USER_SETTINGS_UPDATE".into(), body: json!({ "status": "dnd" }), sequence: 1 };
        bench.signals.send(changed).await.unwrap();
        let next = bench.outbound.recv().await.unwrap();
        assert_eq!(next["d"]["status"], "dnd");
        assert_eq!(next["d"]["activities"], first["d"]["activities"], "what was written with it is gone");
        // and the screen hears of it, since not being disturbed is up to it
        let told = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !matches!(bench.events.recv().await, Some(ClientEvent::OwnStatus(status)) if status == "dnd") {}
        });
        told.await.expect("the screen was not told");
        // the folders come the same way
        let body = json!({ "guild_folders": [{ "id": 5, "name": "work", "guild_ids": ["10", "11"], "color": null }] });
        bench.signals.send(GatewaySignal::Dispatch { name: "USER_SETTINGS_UPDATE".into(), body, sequence: 2 }).await.unwrap();
        let told = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !matches!(bench.events.recv().await, Some(ClientEvent::UserSettings { folders }) if folders.len() == 1) {}
        });
        told.await.expect("the folders were not taken");
    }

    #[test]
    fn a_status_changed_elsewhere_is_the_one_announced_next() {
        assert_eq!(
            own_status_changed("USER_SETTINGS_UPDATE", &json!({ "status": "invisible" })),
            Some("invisible")
        );
        // a settings change that says nothing about the status leaves it alone
        assert_eq!(
            own_status_changed("USER_SETTINGS_UPDATE", &json!({ "theme": "dark" })),
            None
        );
        // and another dispatch carrying a status is not the account's own
        assert_eq!(
            own_status_changed("PRESENCE_UPDATE", &json!({ "status": "idle" })),
            None
        );
    }

    #[test]
    fn only_the_command_index_dispatch_names_a_server_to_ask_again() {
        assert_eq!(
            command_index_guild(
                "GUILD_APPLICATION_COMMAND_INDEX_UPDATE",
                &json!({ "guild_id": "100", "applications": [], "application_commands": [] })
            ),
            Some(GuildId(100))
        );
        // a dispatch that says nothing about a server's commands is not one
        assert_eq!(command_index_guild("MESSAGE_CREATE", &json!({ "guild_id": "100" })), None);
        assert_eq!(
            command_index_guild("GUILD_APPLICATION_COMMAND_INDEX_UPDATE", &json!({})),
            None
        );
    }

    #[test]
    fn only_a_dm_changing_asks_for_the_dm_list_again() {
        // somebody joining or leaving a group dm
        assert!(dm_list_changed(
            "CHANNEL_RECIPIENT_ADD",
            &json!({ "channel_id": "300", "user": { "id": "3" } })
        ));
        assert!(dm_list_changed("CHANNEL_RECIPIENT_REMOVE", &json!({})));
        // a dm being made, renamed or closed carries no server on it
        assert!(dm_list_changed("CHANNEL_CREATE", &json!({ "id": "300", "type": 1 })));
        assert!(dm_list_changed("CHANNEL_DELETE", &json!({ "id": "300" })));
        assert!(dm_list_changed(
            "CHANNEL_UPDATE",
            &json!({ "id": "300", "guild_id": null })
        ));
        // a server's own channel is drawn from the cache, so the list is left alone
        assert!(!dm_list_changed(
            "CHANNEL_CREATE",
            &json!({ "id": "200", "guild_id": "100", "type": 0 })
        ));
        assert!(!dm_list_changed(
            "CHANNEL_DELETE",
            &json!({ "id": "200", "guild_id": "100" })
        ));
        // and a message is not a change to the list of conversations
        assert!(!dm_list_changed("MESSAGE_CREATE", &json!({ "channel_id": "300" })));
    }

    #[test]
    fn an_uninteresting_dispatch_produces_no_event() {
        let cache = CacheView::new(Cache::new());
        assert!(apply_dispatch(&cache, "SOMETHING_NEW", &json!({})).is_none());
    }
}

/// a filename that cannot escape the directory it is written into
/// where a face or an emoji is on disk, fetching it the first time. only discord's own
/// address is asked, since these are made out of what somebody else's account says
///
/// every failure here is a `None` rather than a sentence, on purpose: a picture that cannot
/// be fetched is the letter the screen already draws for somebody with none, so there is
/// nothing a person could do about it and one line per missing face would bury the diary
async fn small(store: Option<&Store>, rest: &Rest, url: &str) -> Option<String> {
    let kept = url.strip_prefix("https://cdn.discordapp.com/")?;
    let directory = store?.media_dir().ok()?;
    let path = directory.join(safe_filename(&kept.replace(['/', '?', '='], "-")));
    if !path.metadata().is_ok_and(|file| file.len() > 0) {
        let bytes = rest.download(url).await.ok()?;
        std::fs::write(&path, bytes).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

/// what a file that came with a message is called where it is kept
///
/// the name comes from the message, so it is cleaned before it becomes part of a path: no
/// separators, no dots-only names. half the screenshots there are have the same name, so where
/// a file came from is part of what it is called here
#[must_use]
pub fn kept_name(message_id: MessageId, url: &str, filename: &str) -> String {
    let safe = safe_filename(filename);
    let from = url.split('?').next().unwrap_or(url);
    let which = from.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{message_id}-{:08x}-{safe}", which as u32)
}

fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            other if other.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim_matches('.').trim();
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.chars().take(120).collect()
    }
}

#[cfg(test)]
mod filename_tests {
    use super::safe_filename;

    #[test]
    fn a_name_cannot_escape_the_directory() {
        for name in ["../../etc/passwd", "a/b\\c.png", "C:\\windows\\system32\\x.png"] {
            let safe = safe_filename(name);
            assert!(!safe.contains('/'), "{safe} kept a slash");
            assert!(!safe.contains('\\'), "{safe} kept a backslash");
            assert!(!safe.starts_with('.'), "{safe} starts with a dot");
        }
        assert_eq!(safe_filename("../../etc/passwd"), "_.._etc_passwd");
    }

    #[test]
    fn an_empty_or_dotty_name_still_gets_one() {
        assert_eq!(safe_filename(""), "attachment");
        assert_eq!(safe_filename(".."), "attachment");
        assert_eq!(safe_filename("   "), "attachment");
    }

    #[test]
    fn a_normal_name_is_left_alone() {
        assert_eq!(safe_filename("screenshot 2026.png"), "screenshot 2026.png");
    }
}
