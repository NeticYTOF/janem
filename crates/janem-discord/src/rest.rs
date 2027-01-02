//! The rest client: one place that knows urls, headers, buckets and error mapping.
//!
//! Every call goes through [`Rest::request`], which reserves a slot from the
//! [`RateLimiter`], sends, reads discord's rate limit headers back into the
//! limiter, and maps a failure onto [`Error`]. Nothing else in the backend talks
//! http directly, so there is exactly one place where a 429 can be handled.

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::Error;
use crate::ids::{ChannelId, GuildId, MessageId, UserId};
use crate::ratelimit::RateLimiter;

/// the api base, overridable for tests
pub const API_BASE: &str = "https://discord.com/api/v10";
/// what janem calls itself, signed in or not
pub(crate) const USER_AGENT: &str = "DiscordBot (https://github.com/NeticYTOF/janem, 0.1.0)";

/// a route's shape, used as the limiter key before discord names its bucket
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// current user
    CurrentUser,
    /// the guilds this account is in
    CurrentUserGuilds,
    /// the channels this account has open in dms
    UserChannels,
    /// open a dm with someone
    CreateDm,
    /// start a thread on a message
    CreateThread,
    /// change a thread: what it is called, or whether it is still open
    ThreadModify,
    /// leaving, muting and tidying: things done now and then, by hand
    Chore,
    /// the account's own settings, which is where the server folders live
    UserSettings,
    /// write the account's settings back
    UserSettingsWrite,
    /// mark a whole guild read
    ManyAck,
    /// one guild
    Guild,
    /// a guild's channels
    GuildChannels,
    /// the threads in a guild that are still active
    /// a guild's members, paginated
    GuildMembers,
    /// member search in one guild
    GuildMemberSearch,
    /// one member of a guild, when something is being done to them rather than read
    GuildMember,
    /// banning somebody from a guild
    GuildBanAdd,
    /// lifting that ban
    GuildBanRemove,
    /// everybody banned from a guild
    GuildBans,
    /// changing one member: their timeout, their roles, or the channel they are in
    GuildMemberModify,
    /// the roles a guild has, in the order discord keeps them
    GuildRoles,
    /// changing the server itself: its name, its levels, its system channel
    GuildModify,
    /// what has been done in a guild, and by whom
    GuildAuditLog,
    /// the webhooks a channel has
    ChannelWebhooks,
    /// making one in a channel, which is the only way to get its token
    ChannelWebhookCreate,
    /// the webhooks a guild has, all of them
    GuildWebhooks,
    /// changing one webhook
    Webhook,
    /// removing one
    WebhookDelete,
    /// the auto-moderation rules a guild has
    GuildAutoModRules,
    /// making an emoji in a guild
    GuildEmojiCreate,
    /// changing one
    GuildEmoji,
    /// removing one
    GuildEmojiDelete,
    /// making a sticker in a guild
    GuildStickerCreate,
    /// changing one
    GuildSticker,
    /// removing one
    GuildStickerDelete,
    /// what an invite leads to, before it is accepted
    Invite,
    /// accepting one
    InviteAccept,
    /// this account's own settings, which is where a custom status lives
    UserSettings,
    /// what a server has scheduled
    GuildScheduledEvents,
    /// the invites a channel has
    ChannelInvites,
    /// what a server shows somebody who has just joined
    GuildWelcomeScreen,
    /// changing it
    GuildWelcomeScreenModify,
    /// taking one back
    InviteRevoke,
    /// making one
    GuildScheduledEventCreate,
    /// changing one
    GuildScheduledEvent,
    /// removing one
    GuildScheduledEventDelete,
    /// the boosts this account has, and which are spent
    PremiumSlots,
    /// spending one on a server
    GuildBoost,
    /// making one
    GuildAutoModRuleCreate,
    /// changing one
    GuildAutoModRule,
    /// removing one
    GuildAutoModRuleDelete,
    /// making a channel
    GuildChannelCreate,
    /// changing one
    ChannelModify,
    /// removing one
    ChannelDelete,
    /// moving channels about in their categories
    GuildChannelPositions,
    /// putting a permission overwrite on a channel
    ChannelPermission,
    /// taking one off
    ChannelPermissionDelete,
    /// making a role
    GuildRoleCreate,
    /// changing one
    GuildRoleModify,
    /// removing one
    GuildRoleDelete,
    /// putting one role on one member
    MemberRoleAdd,
    /// taking it off again
    MemberRoleRemove,
    /// one channel
    Channel,
    /// messages in a channel
    ChannelMessages,
    /// sending one. discord counts this apart from reading the channel, so a long
    /// scroll through history never holds a message back
    MessageSend,
    /// one message
    Message,
    /// changing one message's words. a different bucket from reading it, which is
    /// how discord counts them, so an edit is never throttled by a read
    MessageEdit,
    /// taking one message away
    MessageDelete,
    /// reactions on one message
    Reactions,
    /// taking your reaction off again, which is counted apart from putting it there
    ReactionRemove,
    /// typing indicator in a channel
    Typing,
    /// read acknowledgement in a channel
    ReadAck,
    /// pinned messages in a channel
    Pins,
    /// pinning one message, or taking the pin off it
    PinChange,
    /// saying the pins were looked at
    PinsAck,
    /// a forum's posts
    ForumPosts,
    /// a new post in a forum
    ForumPost,
    /// voting for one answer of a poll
    PollVote,
    /// making an invite to a channel
    ChannelInvite,
    /// the slash commands a channel offers
    ChannelCommands,
    /// running one of them
    Interaction,
    /// gif search, through the account's own session
    GifSearch,
    /// trending gifs, the same way
    GifTrending,
    /// the categories the picker's strip offers, and a trending gif for each
    GifCategories,
    /// the stickers one guild offers
    GuildStickers,
    /// the sticker packs discord ships
    StickerPacks,
    /// everyone the account has a relationship with
    Relationships,
    /// one person's profile: bio, banner, mutual servers
    UserProfile,
    /// asking someone to be a friend by name
    AddFriendByName,
    /// searching one channel through discord's own index
    ChannelSearch,
    /// putting somebody else in a group dm
    AddRecipient,
    /// taking somebody out of one
    RemoveRecipient,
    /// leaving a group dm, or closing a dm
    LeaveGroup,
    /// asking someone to be a friend
    FriendRequest,
    /// removing a friend, cancelling a request or lifting a block
    RemoveRelationship,
}

impl Route {
    /// the route template the limiter keys on
    pub const fn key(self) -> &'static str {
        match self {
            Self::CurrentUser => "GET /users/@me",
            Self::CurrentUserGuilds => "GET /users/@me/guilds",
            Self::UserChannels => "GET /users/@me/channels",
            Self::CreateDm => "POST /users/@me/channels",
            Self::CreateThread => "POST /channels/{channel}/messages/{message}/threads",
            Self::ThreadModify => "PATCH /channels/{channel}",
            Self::Chore => "chore",
            Self::UserSettings => "GET /users/@me/settings",
            Self::UserSettingsWrite => "PATCH /users/@me/settings",
            Self::ManyAck => "POST /read-states/ack-bulk",
            Self::Guild => "GET /guilds/{guild}",
            Self::GuildChannels => "GET /guilds/{guild}/channels",
            Self::GuildMembers => "GET /guilds/{guild}/members",
            Self::GuildMemberSearch => "GET /guilds/{guild}/members/search",
            Self::GuildMember => "DELETE /guilds/{guild}/members/{user}",
            Self::GuildBanAdd => "PUT /guilds/{guild}/bans/{user}",
            Self::GuildBanRemove => "DELETE /guilds/{guild}/bans/{user}",
            Self::GuildBans => "GET /guilds/{guild}/bans",
            Self::GuildMemberModify => "PATCH /guilds/{guild}/members/{user}",
            Self::GuildRoles => "GET /guilds/{guild}/roles",
            Self::GuildModify => "PATCH /guilds/{guild}",
            Self::GuildAuditLog => "GET /guilds/{guild}/audit-logs",
            // one variant per method: the key a limiter counts on is the method and the route
            // together, so a variant shared by two methods would put both in one bucket
            Self::ChannelWebhooks => "GET /channels/{channel}/webhooks",
            Self::ChannelWebhookCreate => "POST /channels/{channel}/webhooks",
            Self::GuildWebhooks => "GET /guilds/{guild}/webhooks",
            Self::Webhook => "PATCH /webhooks/{webhook}",
            Self::WebhookDelete => "DELETE /webhooks/{webhook}",
            Self::GuildAutoModRules => "GET /guilds/{guild}/auto-moderation/rules",
            Self::GuildAutoModRuleCreate => "POST /guilds/{guild}/auto-moderation/rules",
            Self::GuildAutoModRule => "PATCH /guilds/{guild}/auto-moderation/rules/{rule}",
            Self::GuildAutoModRuleDelete => "DELETE /guilds/{guild}/auto-moderation/rules/{rule}",
            Self::GuildEmojiCreate => "POST /guilds/{guild}/emojis",
            Self::GuildEmoji => "PATCH /guilds/{guild}/emojis/{emoji}",
            Self::GuildEmojiDelete => "DELETE /guilds/{guild}/emojis/{emoji}",
            Self::GuildStickerCreate => "POST /guilds/{guild}/stickers",
            Self::GuildSticker => "PATCH /guilds/{guild}/stickers/{sticker}",
            Self::GuildStickerDelete => "DELETE /guilds/{guild}/stickers/{sticker}",
            Self::Invite => "GET /invites/{code}",
            Self::InviteAccept => "POST /invites/{code}",
            Self::UserSettings => "PATCH /users/@me/settings",
            Self::GuildScheduledEvents => "GET /guilds/{guild}/scheduled-events",
            Self::ChannelInvites => "GET /channels/{channel}/invites",
            Self::GuildWelcomeScreen => "GET /guilds/{guild}/welcome-screen",
            Self::GuildWelcomeScreenModify => "PATCH /guilds/{guild}/welcome-screen",
            Self::InviteRevoke => "DELETE /invites/{code}",
            Self::GuildScheduledEventCreate => "POST /guilds/{guild}/scheduled-events",
            Self::GuildScheduledEvent => "PATCH /guilds/{guild}/scheduled-events/{event}",
            Self::GuildScheduledEventDelete => "DELETE /guilds/{guild}/scheduled-events/{event}",
            Self::PremiumSlots => "GET /users/@me/guilds/premium/subscription-slots",
            Self::GuildBoost => "PUT /guilds/{guild}/premium/subscriptions",
            Self::GuildChannelCreate => "POST /guilds/{guild}/channels",
            Self::ChannelModify => "PATCH /channels/{channel}",
            Self::ChannelDelete => "DELETE /channels/{channel}",
            Self::GuildChannelPositions => "PATCH /guilds/{guild}/channels",
            Self::ChannelPermission => "PUT /channels/{channel}/permissions/{overwrite}",
            Self::ChannelPermissionDelete => "DELETE /channels/{channel}/permissions/{overwrite}",
            Self::GuildRoleCreate => "POST /guilds/{guild}/roles",
            Self::GuildRoleModify => "PATCH /guilds/{guild}/roles/{role}",
            Self::GuildRoleDelete => "DELETE /guilds/{guild}/roles/{role}",
            Self::MemberRoleAdd => "PUT /guilds/{guild}/members/{user}/roles/{role}",
            Self::MemberRoleRemove => "DELETE /guilds/{guild}/members/{user}/roles/{role}",
            Self::Channel => "GET /channels/{channel}",
            Self::ChannelMessages => "GET /channels/{channel}/messages",
            Self::MessageSend => "POST /channels/{channel}/messages",
            Self::Message => "GET /channels/{channel}/messages/{message}",
            Self::MessageEdit => "PATCH /channels/{channel}/messages/{message}",
            Self::MessageDelete => "DELETE /channels/{channel}/messages/{message}",
            Self::Reactions => "PUT /channels/{channel}/messages/{message}/reactions",
            Self::ReactionRemove => "DELETE /channels/{channel}/messages/{message}/reactions",
            Self::Typing => "POST /channels/{channel}/typing",
            Self::ReadAck => "POST /channels/{channel}/messages/{message}/ack",
            Self::Pins => "GET /channels/{channel}/messages/pins",
            Self::PinsAck => "POST /channels/{channel}/pins/ack",
            Self::PinChange => "PUT /channels/{channel}/messages/pins/{message}",
            Self::ForumPosts => "GET /channels/{channel}/threads/archived/public",
            Self::ForumPost => "POST /channels/{channel}/threads",
            Self::PollVote => "PUT /channels/{channel}/polls/{message}/answers/@me",
            Self::ChannelInvite => "POST /channels/{channel}/invites",
            Self::ChannelCommands => "GET /channels/{channel}/application-command-index",
            Self::Interaction => "POST /interactions",
            Self::GifSearch => "GET /gifs/search",
            Self::GifTrending => "GET /gifs/trending-gifs",
            Self::GifCategories => "GET /gifs/trending",
            Self::GuildStickers => "GET /guilds/{guild}/stickers",
            Self::StickerPacks => "GET /sticker-packs",
            Self::Relationships => "GET /users/@me/relationships",
            Self::UserProfile => "GET /users/{user}/profile",
            Self::AddFriendByName => "POST /users/@me/relationships",
            Self::ChannelSearch => "GET /channels/{channel}/messages/search",
            Self::AddRecipient => "PUT /channels/{channel}/recipients/{user}",
            Self::RemoveRecipient => "DELETE /channels/{channel}/recipients/{user}",
            Self::LeaveGroup => "DELETE /channels/{channel}",
            Self::FriendRequest => "PUT /users/@me/relationships/{user}",
            Self::RemoveRelationship => "DELETE /users/@me/relationships/{user}",
        }
    }
}

/// one http method, spelled out so the route key is stable
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// read
    Get,
    /// create
    Post,
    /// replace
    Put,
    /// change part
    Patch,
    /// remove
    Delete,
}

impl Method {
    const fn as_reqwest(self) -> reqwest::Method {
        match self {
            Self::Get => reqwest::Method::GET,
            Self::Post => reqwest::Method::POST,
            Self::Put => reqwest::Method::PUT,
            Self::Patch => reqwest::Method::PATCH,
            Self::Delete => reqwest::Method::DELETE,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// what to set on a webhook, field by field
///
/// the picture is `Option<Option<String>>` for the same reason the server's channels are: a
/// webhook can have its picture taken away, which discord writes as null, and that is not the
/// same as leaving it alone
#[derive(Debug, Clone, Default)]
pub struct WebhookEdit {
    /// what it posts as
    pub name: Option<String>,
    /// its picture, as a data uri, or none to take it away
    pub avatar: Option<Option<String>>,
    /// the channel it posts into
    pub channel_id: Option<ChannelId>,
}

impl WebhookEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(avatar) = &self.avatar {
            let said = avatar.clone().map_or(Value::Null, Value::String);
            body.insert("avatar".to_owned(), said);
        }
        if let Some(channel) = self.channel_id {
            body.insert("channel_id".to_owned(), Value::String(channel.to_string_id()));
        }
        Value::Object(body)
    }
}

/// what to set on an auto-moderation rule, field by field
///
/// the same rule again: a field left out is a field discord leaves alone. the trigger type is
/// not here because it cannot be changed once a rule exists, and the trigger metadata is a
/// `Value` because its shape depends on the trigger - the keywords list for one, a mention
/// limit for another - and the screen that edits a keyword rule is the one that knows which
#[derive(Debug, Clone, Default)]
pub struct AutoModRuleEdit {
    /// what the rule is called
    pub name: Option<String>,
    /// 1 when a message is sent, 2 when somebody joins
    pub event_type: Option<u8>,
    /// what the trigger looks for, in the shape its trigger type wants
    pub trigger_metadata: Option<Value>,
    /// what to do about it
    pub actions: Option<Vec<crate::model::AutoModAction>>,
    /// whether it is on
    pub enabled: Option<bool>,
    /// roles it does not apply to
    pub exempt_roles: Option<Vec<crate::ids::RoleId>>,
    /// channels it does not apply to
    pub exempt_channels: Option<Vec<ChannelId>>,
}

impl AutoModRuleEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(kind) = self.event_type {
            body.insert("event_type".to_owned(), Value::from(kind));
        }
        if let Some(metadata) = &self.trigger_metadata {
            body.insert("trigger_metadata".to_owned(), metadata.clone());
        }
        if let Some(actions) = &self.actions {
            let said = serde_json::to_value(actions).unwrap_or(Value::Null);
            body.insert("actions".to_owned(), said);
        }
        if let Some(on) = self.enabled {
            body.insert("enabled".to_owned(), Value::Bool(on));
        }
        // the ids are serialized by their own type, which writes them as the strings discord
        // reads, so nothing here has to remember that they are strings
        if let Some(roles) = &self.exempt_roles {
            let said = serde_json::to_value(roles).unwrap_or(Value::Null);
            body.insert("exempt_roles".to_owned(), said);
        }
        if let Some(channels) = &self.exempt_channels {
            let said = serde_json::to_value(channels).unwrap_or(Value::Null);
            body.insert("exempt_channels".to_owned(), said);
        }
        Value::Object(body)
    }
}

/// what to set on the server itself, field by field
///
/// the same rule as `RoleEdit` with one twist: the system channel and the afk channel can be
/// *cleared*, which discord writes as null, and that is a different thing from leaving them
/// alone. so those two are `Option<Option<..>>` - none leaves the field out of the body, some
/// of none sends null, some of some sends the channel. with a plain option there would be no
/// way to say "no system channel" and a person would find their setting came back
#[derive(Debug, Clone, Default)]
pub struct GuildEdit {
    /// what the server is called
    pub name: Option<String>,
    /// how hard it is to join: 0 none, 1 low, 2 medium, 3 high, 4 highest
    pub verification_level: Option<u8>,
    /// 0 all messages, 1 mentions only
    pub default_message_notifications: Option<u8>,
    /// where discord posts its own notices, or none for nowhere
    pub system_channel_id: Option<Option<ChannelId>>,
    /// where people go when idle, or none for nowhere
    pub afk_channel_id: Option<Option<ChannelId>>,
    /// seconds before somebody is moved to it
    pub afk_timeout: Option<u32>,
}

impl GuildEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(level) = self.verification_level {
            body.insert("verification_level".to_owned(), Value::from(level));
        }
        if let Some(level) = self.default_message_notifications {
            body.insert("default_message_notifications".to_owned(), Value::from(level));
        }
        if let Some(channel) = self.system_channel_id {
            let said = channel.map_or(Value::Null, |id| Value::String(id.to_string_id()));
            body.insert("system_channel_id".to_owned(), said);
        }
        if let Some(channel) = self.afk_channel_id {
            let said = channel.map_or(Value::Null, |id| Value::String(id.to_string_id()));
            body.insert("afk_channel_id".to_owned(), said);
        }
        if let Some(timeout) = self.afk_timeout {
            body.insert("afk_timeout".to_owned(), Value::from(timeout));
        }
        Value::Object(body)
    }
}

/// what to set on a channel, field by field
///
/// the same rule as `RoleEdit`: a field left out is a field discord leaves alone, so a change
/// to the topic cannot clear the slow mode. the type is not here - it is fixed when a channel
/// is made and discord refuses to change it - and neither are the permission overwrites, which
/// are their own request rather than a field of this one
#[derive(Debug, Clone, Default)]
pub struct ChannelEdit {
    /// what it is called
    pub name: Option<String>,
    /// what it is about, on a text channel
    pub topic: Option<String>,
    /// whether it is age restricted
    pub nsfw: Option<bool>,
    /// seconds between messages, for slow mode
    pub rate_limit_per_user: Option<u32>,
    /// bits a second, on a voice channel
    pub bitrate: Option<u32>,
    /// how many people fit in a voice channel, or 0 for as many as come
    pub user_limit: Option<u32>,
    /// the category it sits under
    pub parent_id: Option<ChannelId>,
    /// where it sits among its siblings
    pub position: Option<i32>,
}

impl ChannelEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(topic) = &self.topic {
            body.insert("topic".to_owned(), Value::String(topic.clone()));
        }
        if let Some(nsfw) = self.nsfw {
            body.insert("nsfw".to_owned(), Value::Bool(nsfw));
        }
        if let Some(seconds) = self.rate_limit_per_user {
            body.insert("rate_limit_per_user".to_owned(), Value::from(seconds));
        }
        if let Some(bitrate) = self.bitrate {
            body.insert("bitrate".to_owned(), Value::from(bitrate));
        }
        if let Some(limit) = self.user_limit {
            body.insert("user_limit".to_owned(), Value::from(limit));
        }
        if let Some(parent) = self.parent_id {
            body.insert("parent_id".to_owned(), Value::String(parent.to_string_id()));
        }
        if let Some(position) = self.position {
            body.insert("position".to_owned(), Value::from(position));
        }
        Value::Object(body)
    }
}

/// what to set on a role, field by field
///
/// every field is an `Option` because an absent field in this request means "leave this one
/// alone" rather than "clear it": discord patches only what it is given. so a person changing
/// a colour cannot clear a name by accident, and there is no way to express "set this to
/// nothing" for the fields discord will not take a null for anyway
#[derive(Debug, Clone, Default)]
pub struct RoleEdit {
    /// what it is called
    pub name: Option<String>,
    /// the colour, as discord packs it
    pub color: Option<u32>,
    /// whether it is shown separately in the member list
    pub hoist: Option<bool>,
    /// whether people may mention it
    pub mentionable: Option<bool>,
    /// the permission bitfield, as the decimal string discord writes it in
    pub permissions: Option<String>,
}

impl RoleEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(color) = self.color {
            body.insert("color".to_owned(), Value::from(color));
        }
        if let Some(hoist) = self.hoist {
            body.insert("hoist".to_owned(), Value::Bool(hoist));
        }
        if let Some(mentionable) = self.mentionable {
            body.insert("mentionable".to_owned(), Value::Bool(mentionable));
        }
        if let Some(permissions) = &self.permissions {
            body.insert("permissions".to_owned(), Value::String(permissions.clone()));
        }
        Value::Object(body)
    }
}

/// changing an emoji: what it is called, and which roles may use it
#[derive(Debug, Clone, Default)]
pub struct EmojiEdit {
    /// what it is called
    pub name: Option<String>,
    /// the only roles that may use it. an empty list means everybody, which is why this is not
    /// `Option<Option<..>>`: discord's empty array already says everybody, so unlike a channel's
    /// parent or a webhook's picture there is no third state to write as a null
    pub roles: Option<Vec<crate::ids::RoleId>>,
}

impl EmojiEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        // the ids are serialized by their own type, which writes them as the strings discord
        // reads, so nothing here has to remember that they are strings
        if let Some(roles) = &self.roles {
            let said = serde_json::to_value(roles).unwrap_or(Value::Null);
            body.insert("roles".to_owned(), said);
        }
        Value::Object(body)
    }
}

/// changing a welcome screen: the line at the top, and the channels it offers
#[derive(Debug, Clone, Default)]
pub struct WelcomeScreenEdit {
    /// the line at the top
    pub description: Option<String>,
    /// the channels, in the order they are offered. this is the whole list rather than an
    /// addition to it: discord keeps the order it is given, so a channel left out is a channel
    /// taken off the screen
    pub channels: Option<Vec<crate::model::WelcomeChannel>>,
}

impl WelcomeScreenEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(description) = &self.description {
            body.insert("description".to_owned(), Value::String(description.clone()));
        }
        if let Some(channels) = &self.channels {
            let said = serde_json::to_value(channels).unwrap_or(Value::Null);
            body.insert("welcome_channels".to_owned(), said);
        }
        Value::Object(body)
    }
}

/// changing a scheduled event: what it is called, when it happens, where, and whether it
/// still happens at all
#[derive(Debug, Clone, Default)]
pub struct ScheduledEventEdit {
    /// what it is called
    pub name: Option<String>,
    /// what it is for
    pub description: Option<String>,
    /// when it starts
    pub start: Option<String>,
    /// when it ends
    pub end: Option<String>,
    /// where it is, in words
    pub location: Option<String>,
    /// 1 scheduled, 3 finished, 4 cancelled: discord has no delete, so calling one off is a
    /// status of 4 and the event stays in the list where people can see it was called off
    pub status: Option<u8>,
}

impl ScheduledEventEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(description) = &self.description {
            body.insert("description".to_owned(), Value::String(description.clone()));
        }
        if let Some(start) = &self.start {
            body.insert("scheduled_start_time".to_owned(), Value::String(start.clone()));
        }
        if let Some(end) = &self.end {
            body.insert("scheduled_end_time".to_owned(), Value::String(end.clone()));
        }
        if let Some(location) = &self.location {
            body.insert(
                "entity_metadata".to_owned(),
                serde_json::json!({ "location": location }),
            );
        }
        if let Some(status) = self.status {
            body.insert("status".to_owned(), Value::from(status));
        }
        Value::Object(body)
    }
}

/// whether a string is an iso instant rather than a bare date or a time of day.
///
/// discord wants `2027-01-02T20:00:00+05:30` or its Z form and answers anything else with a
/// 400 that does not say which field it minded, so the shape is checked here: a date, then a
/// `T`, then a time, and something for the zone after it
fn looks_like_an_instant(said: &str) -> bool {
    let Some((date, rest)) = said.split_once('T') else {
        return false;
    };
    let date_parts: Vec<&str> = date.split('-').collect();
    if date_parts.len() != 3 || date_parts.iter().any(|part| part.len() < 2) {
        return false;
    }
    if !date_parts.iter().all(|part| part.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    // the zone is written three ways: `+05:30`, `-05:00`, and `Z` for utc. the Z one has
    // nothing after it, so it cannot be found by splitting on the letter and reading what
    // follows - that would leave an empty zone and refuse every utc timestamp discord sends
    let (time, zone) = if let Some((time, zone)) = rest.split_once('+') {
        (time, zone)
    } else if let Some((time, zone)) = rest.split_once('-') {
        (time, zone)
    } else if let Some(time) = rest.strip_suffix('Z') {
        (time, "Z")
    } else {
        return false;
    };
    let time_parts: Vec<&str> = time.split(':').collect();
    if time_parts.len() < 2 || time_parts.iter().any(|part| part.is_empty()) {
        return false;
    }
    !zone.is_empty() && time_parts.iter().all(|part| part.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// changing a sticker: what it is called, what it is for, and the words it is found by
#[derive(Debug, Clone, Default)]
pub struct StickerEdit {
    /// what it is called
    pub name: Option<String>,
    /// what it is for
    pub description: Option<String>,
    /// the words it is found by, which discord wants comma separated
    pub tags: Option<String>,
}

impl StickerEdit {
    /// the body, with only the fields that were named in it
    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        if let Some(name) = &self.name {
            body.insert("name".to_owned(), Value::String(name.clone()));
        }
        if let Some(description) = &self.description {
            body.insert("description".to_owned(), Value::String(description.clone()));
        }
        if let Some(tags) = &self.tags {
            body.insert("tags".to_owned(), Value::String(tags.clone()));
        }
        Value::Object(body)
    }
}

/// the code out of whatever was pasted.
///
/// a person joins a server by pasting what they were given, which is a link from discord's own
/// client (`https://discord.gg/abc`), the same link without its scheme (`discord.gg/abc`), or
/// the bare code (`abc`). all three are the same code, so the code is taken out here rather
/// than in whatever draws the field, and anything that is not a code or a link to one is
/// refused instead of being sent to discord as a path
pub fn invite_code(pasted: &str) -> Result<String, Error> {
    let trimmed = pasted.trim().trim_end_matches('/');
    let last = trimmed.rsplit('/').next().unwrap_or_default();
    let code = last.split('?').next().unwrap_or_default();
    let code = code.split('#').next().unwrap_or_default();
    // discord's codes are letters and digits, sometimes with a dash or an underscore. anything
    // else in the path would be a different request than the one that was meant
    let sound = !code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !sound {
        return Err(Error::Internal(
            "that is not an invite code, or a link to one".to_owned(),
        ));
    }
    Ok(code.to_owned())
}

/// whether a refused request is worth sending again. discord answers 429 without
/// running the request, so one more try after the wait it named is safe; anything
/// else is handed back rather than repeated
fn worth_another_try(attempt: u32, status: u16) -> bool {
    status == 429 && attempt < 2
}

/// whether a request that never got an answer at all may be asked again
///
/// once, and only when the method changes nothing. a dropped connection is the most ordinary
/// thing a network does, and a screen that will not load because of one is a fault the person
/// feels, so a read is given a second try. a write is not: the first one may have landed, and a
/// message sent twice is worse than one that failed and said so.
///
/// the count is one and not a few because a second drop is not the first event happening again:
/// two in a row mean the network is gone, and a third attempt only delays the sentence the
/// person needs to read.
fn repeats(method: Method, attempt: u32) -> bool {
    attempt < 2 && method == Method::Get
}

/// how long a request is held back for without a word. discord can ask for hours, and what is
/// asked for has to come to something while whoever asked still remembers it
const HELD: Duration = Duration::from_secs(10);

/// whether a refusal is a channel's slow mode. it is about one person's messages there, and
/// not about how many requests are left
fn is_slow_mode(text: &str) -> bool {
    let said = serde_json::from_str::<Value>(text).ok();
    said.and_then(|said| said.get("code")?.as_u64()) == Some(20_016)
}

/// how long discord wants to be given before it is asked to search again, when that is all it
/// has to say
fn not_ready(text: &str) -> Option<Duration> {
    // a long answer is a real one, and is not read twice to find that out
    if text.len() > 1000 {
        return None;
    }
    let said: Value = serde_json::from_str(text).ok()?;
    if said.get("code")?.as_u64()? != 110_000 {
        return None;
    }
    let seconds = said.get("retry_after").and_then(Value::as_f64).unwrap_or(1.0);
    Duration::try_from_secs_f64(seconds.min(5.0)).ok()
}

/// the largest attachment janem will pull into memory: discord's own cap
const MAX_DOWNLOAD: u64 = 25 * 1024 * 1024;

/// the rest client
#[derive(Debug)]
pub struct Rest {
    http: reqwest::Client,
    token: String,
    base: String,
    limiter: RateLimiter,
}

impl Rest {
    /// build a client. the token is never logged and never put in a url.
    pub fn new(token: String) -> Result<Self, Error> {
        Self::with_base(token, API_BASE)
    }

    /// build a client against another base, for tests
    pub fn with_base(token: String, base: &str) -> Result<Self, Error> {
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static(USER_AGENT),
        );
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| Error::Internal(format!("http client: {e}")))?;
        Ok(Self { http, token, base: base.trim_end_matches('/').to_owned(), limiter: RateLimiter::new() })
    }

    /// the rate limiter, so the client can report a global wait
    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    /// send one request and decode the body.
    ///
    /// `major` is the id the bucket is scoped to (a channel or a guild), so two
    /// channels never share a counter even when discord gives them the same bucket.
    pub async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        route: Route,
        path: &str,
        major: Option<u64>,
        body: Option<Value>,
        audit_reason: Option<&str>,
    ) -> Result<T, Error> {
        let url = format!("{}{}", self.base, path);
        let route_key = format!("{} {}", method.as_str(), route.key());

        let mut attempt = 0;
        let (status, text) = loop {
            attempt += 1;
            self.turn(&route_key, major).await?;

            let mut request = self
                .http
                .request(method.as_reqwest(), &url)
                .header(reqwest::header::AUTHORIZATION, &self.token);
            if let Some(reason) = audit_reason {
                request = request.header("X-Audit-Log-Reason", reason);
            }
            if let Some(body) = body.as_ref() {
                request = request.json(body);
            }

            let response = match request.send().await {
                Ok(response) => response,
                Err(err) => {
                    // the request never reached discord, so give the slot back
                    self.limiter.refund(&route_key, major);
                    if repeats(method, attempt) {
                        continue;
                    }
                    return Err(Error::Network(err.to_string()));
                }
            };

            self.absorb_headers(&route_key, major, response.headers());

            let status = response.status();
            // one that broke off is not an answer with nothing in it
            let text = response.text().await.map_err(|err| Error::Network(err.to_string()))?;

            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                self.refused(&route_key, major, &text, attempt)?;
                continue;
            }

            // a place nobody has searched for a while is made ready first, and the answer until
            // then looks like one with nothing found in it. this retry does not look at the
            // method, which is safe only because 110000 is search's own code and no other route
            // answers with it: if a write can ever come back with that code, this is the line
            // that would send it twice, and it needs a method check before that day
            if let Some(wait) = not_ready(&text) {
                if attempt < 4 {
                    tokio::time::sleep(wait).await;
                    continue;
                }
                return Err(Error::Internal(
                    "discord is still getting this ready to search, try again in a moment".to_owned(),
                ));
            }

            break (status, text);
        };

        if !status.is_success() {
            let err = Error::from_http(status.as_u16(), &text);
            crate::diary::note(|| format!("{route_key} {}: {}", status.as_u16(), err.message()));
            return Err(err);
        }

        if text.is_empty() {
            return serde_json::from_str("null")
                .map_err(|e| Error::Protocol(format!("empty body: {e}")));
        }

        serde_json::from_str(&text).map_err(|e| {
            crate::diary::note(|| format!("{route_key} could not be read: {e}"));
            Error::Protocol(format!("bad json from {path}: {e}"))
        })
    }

    /// take in a request that was refused for coming too soon, and say whether it is worth
    /// another try. the wait it asked for is sat through by the next turn
    fn refused(&self, route_key: &str, major: Option<u64>, text: &str, attempt: u32) -> Result<(), Error> {
        let (retry_after_ms, global) = match Error::from_http(429, text) {
            Error::RateLimit { retry_after_ms, global } => (retry_after_ms, global),
            _ => (1000, false),
        };
        if is_slow_mode(text) {
            return Err(Error::RateLimit { retry_after_ms, global: false });
        }
        self.limiter.penalise(route_key, major, Duration::from_millis(retry_after_ms), global);
        // a refusal is not a request that ran, so one more try after the wait it asked for
        // cannot double anything up
        if worth_another_try(attempt, 429) { Ok(()) } else { Err(Error::RateLimit { retry_after_ms, global }) }
    }

    /// wait until a request may go. having waited is not having a place: whoever else was
    /// waiting woke up at the same moment, so it is asked for again. a wait too long to sit
    /// through is handed back at once
    async fn turn(&self, route_key: &str, major: Option<u64>) -> Result<(), Error> {
        loop {
            let wait = self.limiter.reserve(route_key, major).wait;
            if wait.is_zero() {
                return Ok(());
            }
            if wait > HELD {
                let retry_after_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
                return Err(Error::RateLimit { retry_after_ms, global: false });
            }
            tokio::time::sleep(wait).await;
        }
    }

    fn absorb_headers(&self, route_key: &str, major: Option<u64>, headers: &HeaderMap) {
        let bucket = headers
            .get("x-ratelimit-bucket")
            .and_then(|v| v.to_str().ok());
        let limit = headers
            .get("x-ratelimit-limit")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let remaining = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let reset_after = headers
            .get("x-ratelimit-reset-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f64>().ok())
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        if bucket.is_some() || limit.is_some() || remaining.is_some() {
            self.limiter.observe(route_key, major, bucket, limit, remaining, reset_after);
        }
    }

    /// a forum's posts
    ///
    /// every post in a forum is a thread, so this is the channel's public thread
    /// list. the page is the newest first, which is the order a forum reads in.
    /// a post created in this session arrives through the gateway instead, so it is
    /// on screen before discord has archived it. `before` is where the page above this one
    /// ended, and what comes with the posts is where this one does, when there are more
    pub async fn forum_posts(
        &self,
        channel: ChannelId,
        before: Option<&str>,
    ) -> Result<(Vec<crate::model::Channel>, Option<String>), Error> {
        self.closed_threads(channel, "threads/archived/public", "/thread_metadata/archive_timestamp", before).await
    }

    /// the closed private threads of a channel, which are asked for like the posts of a forum.
    /// `all` is for whoever may manage threads, and otherwise it is the ones this account was
    /// in, whose pages go by id and not by when they were closed
    pub async fn private_threads(
        &self,
        channel: ChannelId,
        all: bool,
        before: Option<&str>,
    ) -> Result<(Vec<crate::model::Channel>, Option<String>), Error> {
        let (list, ends) = if all {
            ("threads/archived/private", "/thread_metadata/archive_timestamp")
        } else {
            ("users/@me/threads/archived/private", "/id")
        };
        self.closed_threads(channel, list, ends, before).await
    }

    /// a page of closed threads, and where it ended when there are more. `ends` is what the
    /// list is in the order of
    async fn closed_threads(
        &self,
        channel: ChannelId,
        list: &str,
        ends: &str,
        before: Option<&str>,
    ) -> Result<(Vec<crate::model::Channel>, Option<String>), Error> {
        let from = before.map(|at| format!("&before={}", encode_query(at))).unwrap_or_default();
        let path = format!("/channels/{channel}/{list}?limit=50{from}");
        let body: Value = self
            .request(Method::Get, Route::ForumPosts, &path, Some(channel.0), None, None)
            .await?;
        let threads = body
            .get("threads")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let more = body.get("has_more").and_then(Value::as_bool) == Some(true);
        let ends = threads.last().and_then(|last| last.pointer(ends)?.as_str());
        let older = ends.filter(|at| more && before != Some(at)).map(str::to_owned);
        Ok((threads.into_iter().filter_map(|thread| serde_json::from_value(thread).ok()).collect(), older))
    }

    /// say which answers of a poll this account picks. it is all of them at once, and none is
    /// taking the vote back
    pub async fn vote_poll(&self, channel: ChannelId, message: MessageId, answers: &[u32]) -> Result<(), Error> {
        let path = format!("/channels/{channel}/polls/{message}/answers/@me");
        let body = serde_json::json!({ "answer_ids": answers });
        let _: Value =
            self.request(Method::Put, Route::PollVote, &path, Some(channel.0), Some(body), None).await?;
        Ok(())
    }

    /// what a server shows somebody who has just joined
    pub async fn welcome_screen(
        &self,
        guild: GuildId,
    ) -> Result<crate::model::WelcomeScreen, Error> {
        let path = format!("/guilds/{guild}/welcome-screen");
        let answer: Value = self
            .request(Method::Get, Route::GuildWelcomeScreen, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("welcome screen: the answer was not one: {e}")))
    }

    /// change what a server shows somebody who has just joined.
    ///
    /// discord answers with the whole screen rather than a part of it, so this hands the answer
    /// back instead of dropping it: the caller has just changed a list of channels, and reading
    /// back what discord kept is the only way to know the list it settled on
    pub async fn edit_welcome_screen(
        &self,
        guild: GuildId,
        edit: &WelcomeScreenEdit,
    ) -> Result<crate::model::WelcomeScreen, Error> {
        let path = format!("/guilds/{guild}/welcome-screen");
        let answer: Value = self
            .request(
                Method::Patch,
                Route::GuildWelcomeScreenModify,
                &path,
                Some(guild.0),
                Some(edit.body()),
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("welcome screen: the answer was not one: {e}")))
    }

    /// the invites a channel has made, with how many times each was used
    pub async fn invites(&self, channel: ChannelId) -> Result<Vec<crate::model::Invite>, Error> {
        let path = format!("/channels/{channel}/invites");
        let answer: Value = self
            .request(Method::Get, Route::ChannelInvites, &path, Some(channel.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("invites: the answer was not a list: {e}")))
    }

    /// take an invite back, so the code stops working
    pub async fn revoke_invite(&self, code: &str) -> Result<(), Error> {
        let code = invite_code(code)?;
        let path = format!("/invites/{code}");
        let _: Value = self
            .request(Method::Delete, Route::InviteRevoke, &path, None, None, None)
            .await?;
        Ok(())
    }

    /// what a server has scheduled, with how many said they are coming
    pub async fn scheduled_events(
        &self,
        guild: GuildId,
    ) -> Result<Vec<crate::model::ScheduledEvent>, Error> {
        let path = format!("/guilds/{guild}/scheduled-events?with_user_count=true");
        let answer: Value = self
            .request(Method::Get, Route::GuildScheduledEvents, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("scheduled events: the answer was not a list: {e}")))
    }

    /// schedule an event that happens somewhere named in words.
    ///
    /// this makes an external one, entity type 3 with a place, because an event in a voice or
    /// stage channel is a different shape and wants a channel id the caller would have to know
    /// to pass. the start is an iso timestamp and is checked for looking like one: discord
    /// answers a bare date with a 400 that does not say which field it minded
    pub async fn create_scheduled_event(
        &self,
        guild: GuildId,
        name: &str,
        description: Option<&str>,
        start: &str,
        end: Option<&str>,
        location: &str,
    ) -> Result<crate::model::ScheduledEvent, Error> {
        if name.trim().is_empty() {
            return Err(Error::Internal("a scheduled event needs a name".to_owned()));
        }
        if location.trim().is_empty() {
            return Err(Error::Internal("a scheduled event needs a place".to_owned()));
        }
        if !looks_like_an_instant(start) {
            return Err(Error::Internal(format!(
                "a start is an iso timestamp, and {start:?} is not one"
            )));
        }
        if let Some(end) = end {
            if !looks_like_an_instant(end) {
                return Err(Error::Internal(format!(
                    "an end is an iso timestamp, and {end:?} is not one"
                )));
            }
        }
        let mut body = serde_json::Map::new();
        body.insert("name".to_owned(), Value::String(name.to_owned()));
        body.insert("scheduled_start_time".to_owned(), Value::String(start.to_owned()));
        body.insert("privacy_level".to_owned(), Value::from(2));
        body.insert("entity_type".to_owned(), Value::from(3));
        body.insert(
            "entity_metadata".to_owned(),
            serde_json::json!({ "location": location }),
        );
        if let Some(description) = description {
            body.insert("description".to_owned(), Value::String(description.to_owned()));
        }
        if let Some(end) = end {
            body.insert("scheduled_end_time".to_owned(), Value::String(end.to_owned()));
        }
        let path = format!("/guilds/{guild}/scheduled-events");
        let answer: Value = self
            .request(
                Method::Post,
                Route::GuildScheduledEventCreate,
                &path,
                Some(guild.0),
                Some(Value::Object(body)),
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("scheduled event: the answer was not one: {e}")))
    }

    /// change a scheduled event, or call it off
    pub async fn edit_scheduled_event(
        &self,
        guild: GuildId,
        event: &str,
        edit: &ScheduledEventEdit,
    ) -> Result<crate::model::ScheduledEvent, Error> {
        let path = format!("/guilds/{guild}/scheduled-events/{event}");
        let answer: Value = self
            .request(
                Method::Patch,
                Route::GuildScheduledEvent,
                &path,
                Some(guild.0),
                Some(edit.body()),
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("scheduled event: the answer was not one: {e}")))
    }

    /// remove a scheduled event
    pub async fn delete_scheduled_event(&self, guild: GuildId, event: &str) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/scheduled-events/{event}");
        let _: Value = self
            .request(Method::Delete, Route::GuildScheduledEventDelete, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// set this account's custom status, or clear it.
    ///
    /// discord writes the status as an object and its absence as a null, which is the
    /// difference this keeps: `Some` sets one, and nothing at all clears it. an empty object
    /// would leave the old status where it was, which is the fault this shape exists to make
    /// impossible. `expires_at` is an iso timestamp, and discord clears the status itself when
    /// it passes
    pub async fn set_custom_status(
        &self,
        text: Option<&str>,
        emoji: Option<&str>,
        expires_at: Option<&str>,
    ) -> Result<(), Error> {
        let body = match (text, emoji) {
            (None, None) => serde_json::json!({ "custom_status": Value::Null }),
            (text, emoji) => {
                let mut said = serde_json::Map::new();
                if let Some(text) = text {
                    said.insert("text".to_owned(), Value::String(text.to_owned()));
                }
                if let Some(emoji) = emoji {
                    said.insert("emoji_name".to_owned(), Value::String(emoji.to_owned()));
                }
                if let Some(expires_at) = expires_at {
                    said.insert("expires_at".to_owned(), Value::String(expires_at.to_owned()));
                }
                serde_json::json!({ "custom_status": Value::Object(said) })
            }
        };
        let _: Value = self
            .request(Method::Patch, Route::UserSettings, "/users/@me/settings", None, Some(body), None)
            .await?;
        Ok(())
    }

    /// the boosts this account pays for, spent and free
    pub async fn boost_slots(&self) -> Result<Vec<crate::model::BoostSlot>, Error> {
        let answer: Value = self
            .request(
                Method::Get,
                Route::PremiumSlots,
                "/users/@me/guilds/premium/subscription-slots",
                None,
                None,
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("boosts: the answer was not a list: {e}")))
    }

    /// spend one boost slot on a server. discord answers with the server's new boost list,
    /// and the answer is dropped: the gateway sends GUILD_UPDATE with the new count
    pub async fn boost(&self, guild: GuildId, slot: &str) -> Result<(), Error> {
        if slot.is_empty() || !slot.chars().all(|c| c.is_ascii_digit()) {
            return Err(Error::Internal("that is not a boost slot".to_owned()));
        }
        let path = format!("/guilds/{guild}/premium/subscriptions");
        let body = serde_json::json!({ "user_premium_guild_subscription_slot_ids": [slot] });
        let _: Value = self
            .request(Method::Put, Route::GuildBoost, &path, Some(guild.0), Some(body), None)
            .await?;
        Ok(())
    }

    /// what an invite leads to, before accepting it. this is what a pasted link is checked
    /// against: the name and the size, so the person can see where they are going
    pub async fn invite(&self, code: &str) -> Result<crate::model::Invite, Error> {
        let code = invite_code(code)?;
        let path = format!("/invites/{code}");
        let answer: Value = self.request(Method::Get, Route::Invite, &path, None, None, None).await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("invite: the answer was not one: {e}")))
    }

    /// join the server an invite leads to. discord answers with the invite, and the answer is
    /// dropped: the gateway sends GUILD_CREATE for the server that was joined, which is the
    /// same road every other server in the list arrived by
    pub async fn accept_invite(&self, code: &str) -> Result<(), Error> {
        let code = invite_code(code)?;
        let path = format!("/invites/{code}");
        let _: Value = self
            .request(Method::Post, Route::InviteAccept, &path, None, Some(Value::Object(serde_json::Map::new())), None)
            .await?;
        Ok(())
    }

    /// make an invite to a channel: a code that lets somebody in, good for a day
    ///
    /// discord answers with the whole invite, and the code is the only part of it that is
    /// anybody's to paste, so that is what comes back here
    pub async fn create_invite(&self, channel: ChannelId) -> Result<String, Error> {
        let path = format!("/channels/{channel}/invites");
        let body = serde_json::json!({ "max_age": 86_400, "max_uses": 0, "unique": true });
        let answer: Value =
            self.request(Method::Post, Route::ChannelInvite, &path, Some(channel.0), Some(body), None).await?;
        answer
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Protocol("an invite with no code".to_owned()))
    }

    /// take somebody out of a guild
    ///
    /// discord answers a kick with no body at all: the guild member remove it sends over the
    /// gateway is what tells everybody, this client included, that it happened. so there is
    /// nothing to hand back here, and the caller's confirmation is that the request did not
    /// fail rather than anything the server said
    pub async fn kick_member(&self, guild: GuildId, user: UserId) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/members/{user}");
        let _: Value = self
            .request(Method::Delete, Route::GuildMember, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// ban somebody from a guild, with the reason discord keeps in its audit log
    ///
    /// the reason is not in the body: discord reads it from the audit log reason header, which
    /// is why `request` takes one. a ban without a reason sends none rather than an empty one,
    /// since an empty header is a reason that reads as blank in the log
    pub async fn ban_member(
        &self,
        guild: GuildId,
        user: UserId,
        reason: Option<&str>,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/bans/{user}");
        let _: Value = self
            .request(Method::Put, Route::GuildBanAdd, &path, Some(guild.0), None, reason)
            .await?;
        Ok(())
    }

    /// lift a ban, which discord answers with no body either
    pub async fn unban_member(&self, guild: GuildId, user: UserId) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/bans/{user}");
        let _: Value = self
            .request(Method::Delete, Route::GuildBanRemove, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// the webhooks a channel has
    pub async fn webhooks(&self, channel: ChannelId) -> Result<Vec<crate::model::Webhook>, Error> {
        let path = format!("/channels/{channel}/webhooks");
        let answer: Value = self
            .request(Method::Get, Route::ChannelWebhooks, &path, Some(channel.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("webhooks: the answer was not a list: {e}")))
    }

    /// every webhook a guild has, which is the list an admin screen wants
    pub async fn guild_webhooks(
        &self,
        guild: GuildId,
    ) -> Result<Vec<crate::model::Webhook>, Error> {
        let path = format!("/guilds/{guild}/webhooks");
        let answer: Value = self
            .request(Method::Get, Route::GuildWebhooks, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("webhooks: the answer was not a list: {e}")))
    }

    /// change a webhook: its name, its picture, or the channel it posts into
    pub async fn edit_webhook(
        &self,
        webhook: u64,
        edit: &WebhookEdit,
    ) -> Result<crate::model::Webhook, Error> {
        let path = format!("/webhooks/{webhook}");
        let answer: Value = self
            .request(Method::Patch, Route::Webhook, &path, None, Some(edit.body()), None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("webhook: the answer was not one: {e}")))
    }

    /// remove a webhook
    pub async fn delete_webhook(&self, webhook: u64) -> Result<(), Error> {
        let path = format!("/webhooks/{webhook}");
        let _: Value = self
            .request(Method::Delete, Route::WebhookDelete, &path, None, None, None)
            .await?;
        Ok(())
    }

    /// post a form and read the json answer, with the same rate limit handling as `request`.
    ///
    /// `upload_message` builds its own form inside its own loop because it reads the files
    /// again on every try rather than holding them twice. a sticker's file is small enough to
    /// build the form again, so this takes a closure that builds it. it is a second copy of the
    /// loop on purpose: folding the two together would mean rewriting the working upload path
    /// with no compiler to check the rewrite
    async fn post_form(
        &self,
        route: Route,
        path: &str,
        major: Option<u64>,
        bytes: u64,
        build: impl Fn() -> Result<reqwest::multipart::Form, Error>,
    ) -> Result<Value, Error> {
        let url = format!("{}{}", self.base, path);
        let route_key = format!("{} {}", Method::Post.as_str(), route.key());
        let mut attempt = 0;
        let (status, text) = loop {
            attempt += 1;
            self.turn(&route_key, major).await?;
            let form = build()?;
            let sent = self
                .http
                .post(&url)
                .header(reqwest::header::AUTHORIZATION, &self.token)
                .timeout(patience(bytes))
                .multipart(form)
                .send()
                .await;
            let response = match sent {
                Ok(response) => response,
                Err(err) => {
                    self.limiter.refund(&route_key, major);
                    return Err(Error::Network(err.to_string()));
                }
            };
            self.absorb_headers(&route_key, major, response.headers());
            let status = response.status();
            let text = response.text().await.map_err(|err| Error::Network(err.to_string()))?;
            if status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                break (status, text);
            }
            self.refused(&route_key, major, &text, attempt)?;
        };
        if !status.is_success() {
            let err = Error::from_http(status.as_u16(), &text);
            crate::diary::note(|| format!("{route_key} {}: {}", status.as_u16(), err.message()));
            return Err(err);
        }
        serde_json::from_str(&text)
            .map_err(|err| Error::Protocol(format!("bad json from {path}: {err}")))
    }

    /// make a sticker in a guild. the picture goes up as a file, because a sticker is too big
    /// for the data uri an emoji travels in
    pub async fn create_sticker(
        &self,
        guild: GuildId,
        name: &str,
        description: &str,
        tags: &str,
        picture: &std::path::Path,
    ) -> Result<crate::model::Sticker, Error> {
        // discord takes half a mebibyte, and it is checked from the file's own size before the
        // file is pulled into memory
        let most: u64 = 512 * 1024;
        let size = std::fs::metadata(picture).map(|meta| meta.len()).unwrap_or(0);
        if size == 0 {
            return Err(Error::Internal("there is no picture to send".to_owned()));
        }
        if size > most {
            return Err(Error::Internal(format!(
                "a sticker is at most {} kib, and that picture is {} kib",
                most / 1024,
                size / 1024
            )));
        }
        let filename = picture
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("sticker.png")
            .to_owned();
        let path = format!("/guilds/{guild}/stickers");
        let answer = self
            .post_form(Route::GuildStickerCreate, &path, Some(guild.0), size, || {
                let bytes = std::fs::read(picture)?;
                let part = reqwest::multipart::Part::bytes(bytes)
                    .file_name(filename.clone())
                    .mime_str(mime_for(&filename))
                    .map_err(|err| Error::Internal(format!("sticker type: {err}")))?;
                Ok(reqwest::multipart::Form::new()
                    .text("name", name.to_owned())
                    .text("description", description.to_owned())
                    .text("tags", tags.to_owned())
                    .part("file", part))
            })
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("sticker: the answer was not one: {e}")))
    }

    /// change a sticker: its name, what it is for, or the words it is found by
    pub async fn edit_sticker(
        &self,
        guild: GuildId,
        sticker: &str,
        edit: &StickerEdit,
    ) -> Result<crate::model::Sticker, Error> {
        let path = format!("/guilds/{guild}/stickers/{sticker}");
        let answer: Value = self
            .request(
                Method::Patch,
                Route::GuildSticker,
                &path,
                Some(guild.0),
                Some(edit.body()),
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("sticker: the answer was not one: {e}")))
    }

    /// remove a sticker
    pub async fn delete_sticker(&self, guild: GuildId, sticker: &str) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/stickers/{sticker}");
        let _: Value = self
            .request(Method::Delete, Route::GuildStickerDelete, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// make an emoji in a guild. `image` is a data uri, which is the only thing discord takes:
    /// the picture goes in the body rather than as an upload
    pub async fn create_emoji(
        &self,
        guild: GuildId,
        name: &str,
        image: &str,
        roles: Option<&[crate::ids::RoleId]>,
    ) -> Result<crate::model::Emoji, Error> {
        let path = format!("/guilds/{guild}/emojis");
        let mut body = serde_json::Map::new();
        body.insert("name".to_owned(), Value::String(name.to_owned()));
        body.insert("image".to_owned(), Value::String(image.to_owned()));
        if let Some(roles) = roles {
            let said = serde_json::to_value(roles).unwrap_or(Value::Null);
            body.insert("roles".to_owned(), said);
        }
        let answer: Value = self
            .request(
                Method::Post,
                Route::GuildEmojiCreate,
                &path,
                Some(guild.0),
                Some(Value::Object(body)),
                None,
            )
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("emoji: the answer was not one: {e}")))
    }

    /// change an emoji: its name, or which roles may use it. discord answers with the emoji,
    /// and the answer is dropped because the gateway announces the same change to everyone
    pub async fn edit_emoji(
        &self,
        guild: GuildId,
        emoji: crate::ids::EmojiId,
        edit: &EmojiEdit,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/emojis/{emoji}");
        let _: Value = self
            .request(
                Method::Patch,
                Route::GuildEmoji,
                &path,
                Some(guild.0),
                Some(edit.body()),
                None,
            )
            .await?;
        Ok(())
    }

    /// remove an emoji
    pub async fn delete_emoji(
        &self,
        guild: GuildId,
        emoji: crate::ids::EmojiId,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/emojis/{emoji}");
        let _: Value = self
            .request(Method::Delete, Route::GuildEmojiDelete, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// make a webhook in a channel, which is the only way to get its token.
    ///
    /// the answer is the webhook and the url that carries its token. the token is read out of
    /// the answer here, put into the url, and the url is what leaves: no `String` holding the
    /// token outlives this function, and nothing that holds the url can print it. that is why
    /// `model::Webhook` has no field for a token and this returns a second value instead.
    pub async fn create_webhook(
        &self,
        channel: ChannelId,
        name: &str,
        avatar: Option<&str>,
    ) -> Result<(crate::model::Webhook, crate::secret::SecretUrl), Error> {
        let path = format!("/channels/{channel}/webhooks");
        let mut body = serde_json::Map::new();
        body.insert("name".to_owned(), Value::String(name.to_owned()));
        if let Some(avatar) = avatar {
            body.insert("avatar".to_owned(), Value::String(avatar.to_owned()));
        }
        let answer: Value = self
            .request(
                Method::Post,
                Route::ChannelWebhookCreate,
                &path,
                Some(channel.0),
                Some(Value::Object(body)),
                None,
            )
            .await?;
        let token = answer
            .get("token")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Protocol("a new webhook came back with no token".to_owned()))?;
        let webhook: crate::model::Webhook = serde_json::from_value(answer.clone())
            .map_err(|e| Error::Protocol(format!("webhook: the answer was not one: {e}")))?;
        let url = crate::secret::SecretUrl::new(format!(
            "https://discord.com/api/webhooks/{}/{}",
            webhook.id, token
        ));
        Ok((webhook, url))
    }

    /// the auto-moderation rules a guild has
    pub async fn auto_mod_rules(
        &self,
        guild: GuildId,
    ) -> Result<Vec<crate::model::AutoModRule>, Error> {
        let path = format!("/guilds/{guild}/auto-moderation/rules");
        let answer: Value = self
            .request(Method::Get, Route::GuildAutoModRules, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer).map_err(|e| {
            Error::Protocol(format!("auto-mod: the answer was not a list of rules: {e}"))
        })
    }

    /// make an auto-moderation rule of a given trigger type
    ///
    /// the trigger type is a parameter of its own for the same reason a channel's type is:
    /// discord will not change it afterwards, so it is not something an edit can carry
    pub async fn create_auto_mod_rule(
        &self,
        guild: GuildId,
        trigger_type: u8,
        edit: &AutoModRuleEdit,
    ) -> Result<crate::model::AutoModRule, Error> {
        let path = format!("/guilds/{guild}/auto-moderation/rules");
        let mut body = edit.body();
        if let Value::Object(fields) = &mut body {
            fields.insert("trigger_type".to_owned(), Value::from(trigger_type));
        }
        let answer: Value = self
            .request(Method::Post, Route::GuildAutoModRuleCreate, &path, Some(guild.0), Some(body), None)
            .await?;
        serde_json::from_value(answer).map_err(|e| {
            Error::Protocol(format!("auto-mod: the answer was not a rule: {e}"))
        })
    }

    /// change an auto-moderation rule, leaving alone every field the edit does not name
    pub async fn edit_auto_mod_rule(
        &self,
        guild: GuildId,
        rule: u64,
        edit: &AutoModRuleEdit,
    ) -> Result<crate::model::AutoModRule, Error> {
        let path = format!("/guilds/{guild}/auto-moderation/rules/{rule}");
        let answer: Value = self
            .request(Method::Patch, Route::GuildAutoModRule, &path, Some(guild.0), Some(edit.body()), None)
            .await?;
        serde_json::from_value(answer).map_err(|e| {
            Error::Protocol(format!("auto-mod: the answer was not a rule: {e}"))
        })
    }

    /// remove an auto-moderation rule
    pub async fn delete_auto_mod_rule(&self, guild: GuildId, rule: u64) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/auto-moderation/rules/{rule}");
        let _: Value = self
            .request(Method::Delete, Route::GuildAutoModRuleDelete, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// a page of what has been done in a guild
    ///
    /// the page is asked for by the id of the entry before it rather than by an offset, which
    /// is what discord offers: an entry added while somebody is reading does not shift the
    /// page they are on. the answer carries the people as well as the entries, because an
    /// entry names its actor by id
    pub async fn audit_log(
        &self,
        guild: GuildId,
        before: Option<u64>,
        limit: Option<u8>,
    ) -> Result<crate::model::AuditPage, Error> {
        let mut path = format!("/guilds/{guild}/audit-logs");
        let mut first = true;
        let mut add = |said: &str| {
            let joiner = if first { '?' } else { '&' };
            first = false;
            path.push(joiner);
            path.push_str(said);
        };
        if let Some(before) = before {
            add(&format!("before={before}"));
        }
        if let Some(limit) = limit {
            add(&format!("limit={limit}"));
        }
        let answer: Value = self
            .request(Method::Get, Route::GuildAuditLog, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer).map_err(|e| {
            Error::Protocol(format!("audit log: the answer was not a page of it: {e}"))
        })
    }

    /// change the server itself
    ///
    /// the answer is the guild, and it is not handed back: the gateway sends GUILD_UPDATE for the
    /// same change and `state.rs` applies it, so a second copy through an event would be two
    /// answers to one question. this is the same shape as a nickname, which the gateway also
    /// says back
    pub async fn edit_guild(&self, guild: GuildId, edit: &GuildEdit) -> Result<(), Error> {
        let path = format!("/guilds/{guild}");
        let _: Value = self
            .request(Method::Patch, Route::GuildModify, &path, Some(guild.0), Some(edit.body()), None)
            .await?;
        Ok(())
    }

    /// make a channel of a given type
    ///
    /// the type is a parameter of its own rather than a field of the edit, because discord will
    /// not change a channel's type after it exists: putting it where the edit cannot reach is
    /// how that is said once, in a signature, instead of in a comment somebody will not read
    pub async fn create_channel(
        &self,
        guild: GuildId,
        kind: u8,
        edit: &ChannelEdit,
    ) -> Result<crate::model::Channel, Error> {
        let path = format!("/guilds/{guild}/channels");
        let mut body = edit.body();
        if let Value::Object(fields) = &mut body {
            fields.insert("type".to_owned(), Value::from(kind));
        }
        let answer: Value = self
            .request(Method::Post, Route::GuildChannelCreate, &path, Some(guild.0), Some(body), None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("create channel: the answer was not a channel: {e}")))
    }

    /// change a channel, leaving alone every field the edit does not name
    pub async fn edit_channel(
        &self,
        channel: ChannelId,
        edit: &ChannelEdit,
    ) -> Result<crate::model::Channel, Error> {
        let path = format!("/channels/{channel}");
        let answer: Value = self
            .request(Method::Patch, Route::ChannelModify, &path, Some(channel.0), Some(edit.body()), None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("edit channel: the answer was not a channel: {e}")))
    }

    /// set what a role or a person may do in one channel
    ///
    /// the allow and deny sets are given whole because discord replaces the overwrite whole: it
    /// does not merge them into what is there, so a caller that sent only what it was changing
    /// would silently clear everything else. taking both makes that impossible to do by
    /// accident rather than a thing to remember. `kind` is 0 for a role and 1 for a person
    pub async fn set_permission(
        &self,
        channel: ChannelId,
        overwrite: u64,
        kind: u8,
        allow: &str,
        deny: &str,
    ) -> Result<(), Error> {
        let path = format!("/channels/{channel}/permissions/{overwrite}");
        let body = serde_json::json!({ "type": kind, "allow": allow, "deny": deny });
        let _: Value = self
            .request(Method::Put, Route::ChannelPermission, &path, Some(channel.0), Some(body), None)
            .await?;
        Ok(())
    }

    /// take an overwrite off a channel, so it goes back to what its category says
    pub async fn clear_permission(&self, channel: ChannelId, overwrite: u64) -> Result<(), Error> {
        let path = format!("/channels/{channel}/permissions/{overwrite}");
        let _: Value = self
            .request(Method::Delete, Route::ChannelPermissionDelete, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// move channels about
    ///
    /// discord takes the whole set in one request, as ids and their new positions, and answers
    /// with nothing. it is the only way to reorder: one channel at a time would renumber the
    /// rest around it and leave the order depending on the order the requests arrived in
    pub async fn reorder_channels(
        &self,
        guild: GuildId,
        positions: &[(u64, i32)],
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/channels");
        let body = Value::Array(
            positions
                .iter()
                .map(|(id, at)| serde_json::json!({ "id": id.to_string(), "position": at }))
                .collect(),
        );
        let _: Value = self
            .request(Method::Patch, Route::GuildChannelPositions, &path, Some(guild.0), Some(body), None)
            .await?;
        Ok(())
    }

    /// remove a channel. discord answers with the channel it removed, and the gateway says so too
    pub async fn delete_channel(&self, channel: ChannelId) -> Result<(), Error> {
        let path = format!("/channels/{channel}");
        let _: Value = self
            .request(Method::Delete, Route::ChannelDelete, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// make a role
    pub async fn create_role(
        &self,
        guild: GuildId,
        edit: &RoleEdit,
    ) -> Result<crate::model::Role, Error> {
        let path = format!("/guilds/{guild}/roles");
        let answer: Value = self
            .request(Method::Post, Route::GuildRoleCreate, &path, Some(guild.0), Some(edit.body()), None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("create role: the answer was not a role: {e}")))
    }

    /// change a role, leaving alone every field the edit does not name
    pub async fn edit_role(
        &self,
        guild: GuildId,
        role: crate::ids::RoleId,
        edit: &RoleEdit,
    ) -> Result<crate::model::Role, Error> {
        let path = format!("/guilds/{guild}/roles/{role}");
        let answer: Value = self
            .request(Method::Patch, Route::GuildRoleModify, &path, Some(guild.0), Some(edit.body()), None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("edit role: the answer was not a role: {e}")))
    }

    /// remove a role. discord answers with no body, and the gateway says it is gone
    pub async fn delete_role(
        &self,
        guild: GuildId,
        role: crate::ids::RoleId,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/roles/{role}");
        let _: Value = self
            .request(Method::Delete, Route::GuildRoleDelete, &path, Some(guild.0), None, None)
            .await?;
        Ok(())
    }

    /// put a role on somebody, or take it off
    ///
    /// one path and two methods, and discord answers either with no body at all: the gateway's
    /// member update is what tells everybody, this client included, that the roles changed
    pub async fn member_role(
        &self,
        guild: GuildId,
        user: UserId,
        role: crate::ids::RoleId,
        on: bool,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/members/{user}/roles/{role}");
        let (method, route) = if on {
            (Method::Put, Route::MemberRoleAdd)
        } else {
            (Method::Delete, Route::MemberRoleRemove)
        };
        let _: Value = self.request(method, route, &path, Some(guild.0), None, None).await?;
        Ok(())
    }

    /// every role a guild has
    ///
    /// discord returns them highest first, which is the order a role list is read in, so they
    /// are handed back as they came rather than sorted here. the permissions are a bitfield
    /// written as a decimal string, which is how `model::Role` keeps it: a number that large
    /// does not survive a json number
    pub async fn roles(&self, guild: GuildId) -> Result<Vec<crate::model::Role>, Error> {
        let path = format!("/guilds/{guild}/roles");
        let answer: Value = self
            .request(Method::Get, Route::GuildRoles, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("roles: the answer was not a list of roles: {e}")))
    }

    /// time somebody out until a moment, or lift a timeout with none
    ///
    /// the moment is an instant rather than a duration here: the caller works out when the
    /// timeout ends, because a duration is what a person chooses and the clock is the client's.
    /// discord takes it as an rfc3339 instant and takes `null` as a timeout lifted
    pub async fn time_out_member(
        &self,
        guild: GuildId,
        user: UserId,
        until: Option<i64>,
        reason: Option<&str>,
    ) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/members/{user}");
        let body = serde_json::json!({ "communication_disabled_until": until.map(crate::barred::instant) });
        let _: Value = self
            .request(Method::Patch, Route::GuildMemberModify, &path, Some(guild.0), Some(body), reason)
            .await?;
        Ok(())
    }

    /// everybody banned from a guild, and the reason each of them was given
    ///
    /// this comes back as a list rather than as a `Value`: the drawer that shows it needs a
    /// name and a reason, and a `Value` would push json into the interface, which is the one
    /// layer that is not allowed to know about it. `onboarding` returns a `Value` because it is
    /// passed straight back to discord as it came; this is read
    pub async fn bans(&self, guild: GuildId) -> Result<Vec<crate::model::Ban>, Error> {
        let path = format!("/guilds/{guild}/bans");
        let answer: Value = self
            .request(Method::Get, Route::GuildBans, &path, Some(guild.0), None, None)
            .await?;
        serde_json::from_value(answer)
            .map_err(|e| Error::Protocol(format!("bans: the answer was not a list of bans: {e}")))
    }

    /// one channel, which is how a forum's tags and its sort order are learned
    pub async fn channel(&self, channel: ChannelId) -> Result<crate::model::Channel, Error> {
        let path = format!("/channels/{channel}");
        let body: Value = self
            .request(Method::Get, Route::Channel, &path, Some(channel.0), None, None)
            .await?;
        serde_json::from_value(body)
            .map_err(|e| Error::Protocol(format!("channel: the answer was not a channel: {e}")))
    }

    /// the questions a server asks when somebody joins, as discord writes them
    pub async fn onboarding(&self, guild: GuildId) -> Result<Value, Error> {
        let path = format!("/guilds/{guild}/onboarding");
        self.request(Method::Get, Route::Guild, &path, Some(guild.0), None, None)
            .await
    }

    /// start a post in a forum
    ///
    /// a forum post is a thread with a title, and the first message is what the
    /// title sits above. both are required by discord, so a post with no body is
    /// refused here rather than at the other end.
    pub async fn create_forum_post(
        &self,
        channel: ChannelId,
        title: &str,
        body: &str,
        tags: &[String],
    ) -> Result<crate::model::Channel, Error> {
        if title.trim().is_empty() {
            return Err(Error::Internal("a post needs a title".into()));
        }
        if body.trim().is_empty() {
            return Err(Error::Internal("a post needs something in it".into()));
        }
        let path = format!("/channels/{channel}/threads");
        let payload = serde_json::json!({
            "name": title.trim(),
            "message": { "content": body },
            // the tags the post carries, by id. an empty list is what discord means by
            // no tags, so it is sent either way rather than left out
            "applied_tags": tags,
        });
        self.request(Method::Post, Route::ForumPost, &path, Some(channel.0), Some(payload), None)
            .await
    }

    /// the slash commands a server offers, or a conversation outside one
    pub async fn commands(
        &self,
        guild: Option<GuildId>,
        channel: ChannelId,
    ) -> Result<Vec<crate::model::AppCommand>, Error> {
        let (path, major) = match guild {
            Some(guild) => (format!("/guilds/{guild}/application-command-index"), guild.0),
            None => (format!("/channels/{channel}/application-command-index"), channel.0),
        };
        let body: Value = self
            .request(Method::Get, Route::ChannelCommands, &path, Some(major), None, None)
            .await?;
        let apps = body.get("applications").and_then(Value::as_array).into_iter().flatten();
        let apps: std::collections::HashMap<&str, &str> =
            apps.filter_map(|app| Some((app.get("id")?.as_str()?, app.get("name")?.as_str()?))).collect();
        let list = body
            .get("application_commands")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(list
            .into_iter()
            .filter_map(|command| serde_json::from_value(command).ok())
            // the ones for a person or a message are not typed
            .filter(|command: &crate::model::AppCommand| command.kind <= 1)
            .map(|command| crate::model::AppCommand {
                app: apps.get(command.application_id.as_str()).map_or_else(String::new, |&name| name.to_owned()),
                ..command
            })
            .collect())
    }

    /// run one, as an interaction
    ///
    /// the words typed after the name are the options, in the order the command asks
    /// for them. a text option takes the word as it is; a number, a whole number and a
    /// yes or no are sent as what they are, because discord checks the type and a `3`
    /// where it wanted `3` as a number comes back refused with nothing in the sentence
    /// a person can act on. a command that is a menu sends its subcommand as an option
    /// holding the options inside it, one level at a time, because a flat list is not
    /// what discord reads there
    pub async fn run_command(
        &self,
        channel: ChannelId,
        guild: Option<GuildId>,
        command: &crate::model::AppCommand,
        args: &[String],
        session: &str,
        nonce: &str,
    ) -> Result<(), Error> {
        // a required option with nothing after it is refused here, with the names in
        // the sentence, rather than letting discord say the command was invalid
        let missing = missing_required(command, args);
        if !missing.is_empty() {
            return Err(Error::Internal(format!(
                "/{} needs {}: type the command with a word for each",
                command.name,
                missing.join(" and ")
            )));
        }
        let options = build_options(&command.options, args)?;
        self.interact(2, (channel, guild), command, options, session, nonce).await
    }

    /// ask the app behind a command what the last of these words could be. the answer comes over
    /// the gateway, with the same nonce
    pub async fn complete_command(
        &self,
        place: (ChannelId, Option<GuildId>),
        command: &crate::model::AppCommand,
        args: &[String],
        session: &str,
        nonce: &str,
    ) -> Result<(), Error> {
        let options = partial_options(&command.options, args);
        self.interact(4, place, command, options, session, nonce).await
    }

    async fn interact(
        &self,
        kind: u8,
        (channel, guild): (ChannelId, Option<GuildId>),
        command: &crate::model::AppCommand,
        options: Vec<Value>,
        session: &str,
        nonce: &str,
    ) -> Result<(), Error> {
        let mut data = serde_json::json!({
            "version": command.version,
            "id": command.id,
            "name": command.name,
            "type": 1,
            "options": options,
        });
        if kind == 2 {
            data["attachments"] = serde_json::json!([]);
        }
        if let Some(home) = &command.guild_id {
            data["guild_id"] = serde_json::json!(home);
        }
        let mut payload = serde_json::json!({
            "type": kind,
            "application_id": command.application_id,
            "channel_id": channel.to_string(),
            "session_id": session,
            "data": data,
            "nonce": nonce,
        });
        if let Some(guild) = guild {
            payload["guild_id"] = serde_json::json!(guild.to_string());
        }
        let _: Value = self
            .request(Method::Post, Route::Interaction, "/interactions", None, Some(payload), None)
            .await?;
        Ok(())
    }

    /// gifs for what was typed
    ///
    /// this is discord's own gif route, the one its clients use, so it needs the
    /// account session rather than a key. a query with spaces or emoji is encoded
    /// here rather than left to the caller.
    pub async fn gif_search(&self, query: &str, limit: u8) -> Result<Vec<crate::Gif>, Error> {
        let path = format!(
            "/gifs/search?q={}&limit={}&provider=tenor&locale=en-US&media_format=gif",
            urlencode(query),
            // discord refuses to be asked for fewer than twenty
            limit.clamp(20, 50)
        );
        let body: Value = self
            .request(Method::Get, Route::GifSearch, &path, None, None, None)
            .await?;
        Ok(crate::gifs::parse_results(&body))
    }

    /// the stickers one guild offers
    ///
    /// guild stickers are the ones an ordinary account can send; discord's own packs
    /// need nitro, and are fetched separately so the picker can say which is which
    pub async fn guild_stickers(
        &self,
        guild: GuildId,
    ) -> Result<Vec<crate::model::Sticker>, Error> {
        let path = format!("/guilds/{guild}/stickers");
        let list: crate::model::Each<crate::model::Sticker> = self
            .request(Method::Get, Route::GuildStickers, &path, Some(guild.0), None, None)
            .await?;
        Ok(list.0)
    }

    /// every sticker pack discord ships, flattened, each sticker knowing its pack
    pub async fn sticker_packs(&self) -> Result<Vec<crate::model::Sticker>, Error> {
        let body: Value = self
            .request(Method::Get, Route::StickerPacks, "/sticker-packs", None, None, None)
            .await?;
        let packs = body
            .get("sticker_packs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for pack in packs {
            let name = pack
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let stickers = pack
                .get("stickers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for sticker in stickers {
                if let Ok(mut sticker) = serde_json::from_value::<crate::model::Sticker>(sticker) {
                    sticker.pack = Some(name.clone());
                    out.push(sticker);
                }
            }
        }
        Ok(out)
    }

    /// send one sticker, which is a message with no text
    pub async fn send_sticker(
        &self,
        channel: ChannelId,
        sticker: &str,
        nonce: &str,
    ) -> Result<crate::model::Message, Error> {
        let body = serde_json::json!({
            "sticker_ids": [sticker],
            "nonce": nonce
        });
        let path = format!("/channels/{channel}/messages");
        self.request(Method::Post, Route::MessageSend, &path, Some(channel.0), Some(body), None)
            .await
    }

    /// what is worth showing before anything is typed
    pub async fn gif_trending(&self, limit: u8) -> Result<Vec<crate::Gif>, Error> {
        let path = format!(
            "/gifs/trending-gifs?limit={}&provider=tenor&locale=en-US&media_format=gif",
            limit.clamp(20, 50)
        );
        let body: Value = self
            .request(Method::Get, Route::GifTrending, &path, None, None, None)
            .await?;
        Ok(crate::gifs::parse_results(&body))
    }

    /// the categories the gif picker's strip offers
    ///
    /// discord's answer at `/gifs/trending` carries the categories and one trending gif for each,
    /// which is the strip and its pictures in one call
    pub async fn gif_categories(&self) -> Result<Vec<crate::gifs::GifCategory>, Error> {
        let path = "/gifs/trending?provider=tenor&locale=en-US&media_format=gif";
        let body: Value = self
            .request(Method::Get, Route::GifCategories, path, None, None, None)
            .await?;
        Ok(crate::gifs::parse_categories(&body))
    }

    /// the account this token belongs to
    pub async fn current_user(&self) -> Result<crate::model::User, Error> {
        self.request(Method::Get, Route::CurrentUser, "/users/@me", None, None, None)
            .await
    }

    /// change the name discord shows for this account
    pub async fn edit_display_name(&self, name: &str) -> Result<crate::model::User, Error> {
        let body = serde_json::json!({ "global_name": name });
        self.request(Method::Patch, Route::CurrentUser, "/users/@me", None, Some(body), None)
            .await
    }

    /// change the pronouns on this account's profile
    pub async fn edit_pronouns(&self, pronouns: &str) -> Result<(), Error> {
        let body = serde_json::json!({ "pronouns": pronouns });
        let _: Value = self
            .request(Method::Patch, Route::CurrentUser, "/users/@me/profile", None, Some(body), None)
            .await?;
        Ok(())
    }

    /// change the bio on this account's profile
    pub async fn edit_bio(&self, bio: &str) -> Result<crate::model::User, Error> {
        let body = serde_json::json!({ "bio": bio });
        self.request(Method::Patch, Route::CurrentUser, "/users/@me", None, Some(body), None)
            .await
    }

    /// change the picture on this account's profile
    pub async fn edit_avatar(&self, data_uri: &str) -> Result<crate::model::User, Error> {
        let body = serde_json::json!({ "avatar": data_uri });
        self.request(Method::Patch, Route::CurrentUser, "/users/@me", None, Some(body), None)
            .await
    }

    /// the guilds this account is in
    pub async fn current_user_guilds(&self) -> Result<Vec<Value>, Error> {
        self.request(Method::Get, Route::CurrentUserGuilds, "/users/@me/guilds", None, None, None)
            .await
    }

    /// one guild's channels
    pub async fn guild_channels(&self, guild: GuildId) -> Result<Vec<crate::model::Channel>, Error> {
        let path = format!("/guilds/{guild}/channels");
        let page: crate::model::Each<_> = self.request(Method::Get, Route::GuildChannels, &path, Some(guild.0), None, None)
            .await?;
        Ok(page.0)
    }

    /// the query for a page of messages: a limit, and one direction at most
    ///
    /// both directions at once is not a page discord will answer, so the one that was
    /// asked for last wins rather than sending something it will refuse
    fn message_page(before: Option<MessageId>, after: Option<MessageId>, limit: u8) -> String {
        let mut query = format!("limit={}", limit.clamp(1, 100));
        if let Some(after) = after {
            query.push_str(&format!("&after={after}"));
        } else if let Some(before) = before {
            query.push_str(&format!("&before={before}"));
        }
        query
    }

    /// the query for a page around one message: one message in the middle, and the
    /// same number either side of it, up to the hundred discord will answer with
    fn around_page(around: MessageId, limit: u8) -> String {
        format!("around={around}&limit={}", limit.clamp(1, 100))
    }

    /// a page of messages, newest first, before the given id when one is passed
    ///
    /// `after` pages the other way, which is how a thread's first message is asked
    /// for: a post's starter message is the one message a forum tile needs, and
    /// discord only hands it out from the beginning of the thread
    pub async fn channel_messages(
        &self,
        channel: ChannelId,
        before: Option<MessageId>,
        after: Option<MessageId>,
        limit: u8,
    ) -> Result<Vec<crate::model::Message>, Error> {
        let path = format!("/channels/{channel}/messages?{}", Rest::message_page(before, after, limit));
        let page: crate::model::Each<_> = self.request(Method::Get, Route::ChannelMessages, &path, Some(channel.0), None, None)
            .await?;
        Ok(page.0)
    }

    /// a page of messages with one message in the middle of it
    ///
    /// this is what a jump to an old message needs: the page is asked for around the
    /// message rather than before or after it, so the conversation either side of it
    /// comes with it instead of the message arriving alone at the edge of a page
    pub async fn channel_messages_around(
        &self,
        channel: ChannelId,
        around: MessageId,
        limit: u8,
    ) -> Result<Vec<crate::model::Message>, Error> {
        let path = format!(
            "/channels/{channel}/messages?{}",
            Rest::around_page(around, limit)
        );
        let page: crate::model::Each<_> = self.request(Method::Get, Route::ChannelMessages, &path, Some(channel.0), None, None)
            .await?;
        Ok(page.0)
    }

    /// send a message, optionally as a reply
    /// send files with a message, as multipart/form-data
    ///
    /// the payload and the files go in one request, which is how discord wants it: a
    /// message with attachments is one call, not an upload followed by a message. the
    /// files are numbered from zero in the order they are given, which is the order
    /// discord draws them in under the message
    pub async fn upload_message(
        &self,
        channel: ChannelId,
        paths: &[std::path::PathBuf],
        content: &str,
        reply_to: Option<MessageId>,
        nonce: &str,
        most: u64,
    ) -> Result<crate::model::Message, Error> {
        if paths.is_empty() {
            return Err(Error::Internal("there is no file to send".to_owned()));
        }

        let mut payload = serde_json::json!({ "content": content, "nonce": nonce });
        if let Some(reply) = reply_to {
            payload["message_reference"] = serde_json::json!({
                "message_id": reply.to_string(),
                "channel_id": channel.to_string(),
                "fail_if_not_exists": false
            });
        }

        // the limit is on each file rather than all of them together, and it is counted from
        // the files' own sizes: one too big to send is refused before it is pulled into
        // memory, which is the difference between a refusal and a machine that swaps
        let sizes: Vec<u64> = paths
            .iter()
            .map(|path| std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0))
            .collect();
        if let Some(said) = over_limit(&sizes, most) {
            return Err(Error::Internal(said));
        }
        let path_string = format!("/channels/{channel}/messages");
        let url = format!("{}{}", self.base, path_string);
        // spelled out rather than taken from `Route::MessageSend.key()` because the path above is
        // built here, but it is that same string on purpose: discord counts an upload and an
        // ordinary send as one bucket, and a second key here would quietly give them two
        let route_key = "POST /channels/{channel}/messages";

        let mut attempt = 0;
        let (status, text) = loop {
            attempt += 1;
            self.turn(route_key, Some(channel.0)).await?;
            // sending uses the form up, so a second try reads the files again rather than
            // every upload holding them twice
            let mut form = reqwest::multipart::Form::new().text("payload_json", payload.to_string());
            for (at, path) in paths.iter().enumerate() {
                let bytes = std::fs::read(path)?;
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let part = reqwest::multipart::Part::bytes(bytes)
                    .file_name(name.clone())
                    .mime_str(mime_for(&name))
                    .map_err(|err| Error::Internal(format!("attachment type: {err}")))?;
                form = form.part(format!("files[{at}]"), part);
            }

            let sent = self
                .http
                .post(&url)
                .header(reqwest::header::AUTHORIZATION, &self.token)
                .timeout(patience(sizes.iter().sum()))
                .multipart(form)
                .send()
                .await;
            let response = match sent {
                Ok(response) => response,
                Err(err) => {
                    self.limiter.refund(route_key, Some(channel.0));
                    return Err(Error::Network(err.to_string()));
                }
            };
            self.absorb_headers(route_key, Some(channel.0), response.headers());

            let status = response.status();
            // one that broke off is not an answer with nothing in it
            let text = response.text().await.map_err(|err| Error::Network(err.to_string()))?;
            if status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                break (status, text);
            }
            self.refused(route_key, Some(channel.0), &text, attempt)?;
        };
        if !status.is_success() {
            let err = Error::from_http(status.as_u16(), &text);
            crate::diary::note(|| format!("{route_key} {}: {}", status.as_u16(), err.message()));
            return Err(err);
        }
        serde_json::from_str(&text)
            .map_err(|err| Error::Protocol(format!("bad json from {path_string}: {err}")))
    }

    /// fetch an attachment from discord's cdn.
    ///
    /// attachments are served from cdn.discordapp.com, not the api base, so this
    /// takes the url the gateway handed us instead of building a path. the session
    /// header goes along because signed urls expect it and unsigned ones ignore it.
    /// anything over 25 mib is refused rather than pulled into memory.
    pub async fn download(&self, url: &str) -> Result<Vec<u8>, Error> {
        let response = self
            .http
            // where files are kept is not where the account is, so it is not told who asks
            .get(url)
            .timeout(patience(MAX_DOWNLOAD))
            .send()
            .await
            .map_err(|err| Error::Network(err.to_string()))?;

        let status = response.status();
        if !status.is_success() {
            return Err(Error::from_http(status.as_u16(), ""));
        }
        if let Some(length) = response.content_length() {
            if length > MAX_DOWNLOAD {
                return Err(Error::Internal(format!(
                    "that file is {} mib, janem stops at {} mib",
                    length / (1024 * 1024),
                    MAX_DOWNLOAD / (1024 * 1024)
                )));
            }
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|err| Error::Network(err.to_string()))?;
        if bytes.len() as u64 > MAX_DOWNLOAD {
            return Err(Error::Internal("that file is larger than janem will keep".into()));
        }
        Ok(bytes.to_vec())
    }

    /// fetch a file straight onto the disk, however big it is, a piece at a time.
    ///
    /// it is written beside where it goes and moved there once all of it came, so half a file
    /// is never taken for the whole one
    pub async fn download_to(&self, url: &str, path: &std::path::Path) -> Result<(), Error> {
        self.download_to_with(url, path, |_, _| {}).await
    }

    /// the same fetch, saying how far it has got: the bytes so far, and the whole file when the
    /// server said how big it is. the count is handed over as it comes rather than kept here,
    /// because what to do with it is the caller's business and the row that shows it is not here
    pub async fn download_to_with(
        &self,
        url: &str,
        path: &std::path::Path,
        report: impl FnMut(u64, Option<u64>),
    ) -> Result<(), Error> {
        static ONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let one = ONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let beside = path.with_extension(format!("{}-{one}.part", std::process::id()));
        let came = self
            .pour(url, &beside, report)
            .await
            .and_then(|()| Ok(std::fs::rename(&beside, path)?));
        if came.is_err() {
            let _ = std::fs::remove_file(&beside);
        }
        came
    }

    async fn pour(
        &self,
        url: &str,
        path: &std::path::Path,
        mut report: impl FnMut(u64, Option<u64>),
    ) -> Result<(), Error> {
        use std::io::Write;
        // hours are fine while something is coming, and half a minute of nothing is not
        let quiet = |_| Error::Network("the file stopped coming".to_owned());
        let broken = |err: reqwest::Error| Error::Network(err.to_string());
        let asked = self.http.get(url).timeout(Duration::from_secs(24 * 3600)).send();
        let mut response = tokio::time::timeout(patience(0), asked).await.map_err(quiet)?.map_err(broken)?;
        if !response.status().is_success() {
            return Err(Error::from_http(response.status().as_u16(), ""));
        }
        let mut file = std::fs::File::create(path)?;
        // the whole file when the server said, and nothing when it did not: a bar with no end
        // is a lie, and a count with no end is just a count
        let total = response.content_length();
        let mut got = 0u64;
        report(got, total);
        while let Some(piece) =
            tokio::time::timeout(patience(0), response.chunk()).await.map_err(quiet)?.map_err(broken)?
        {
            file.write_all(&piece)?;
            got += piece.len() as u64;
            report(got, total);
        }
        Ok(())
    }

    /// mark many channels read at once, each up to a message. discord takes a hundred of them
    /// in one request
    pub async fn ack_many(&self, read: &[(ChannelId, MessageId)]) -> Result<(), Error> {
        for some in read.chunks(100) {
            let states: Vec<Value> = some
                .iter()
                .map(|(channel, message)| serde_json::json!({
                    "channel_id": channel.to_string(),
                    "message_id": message.to_string(),
                    "read_state_type": 0,
                }))
                .collect();
            let body = serde_json::json!({ "read_states": states });
            let _: Value = self
                .request(Method::Post, Route::ManyAck, "/read-states/ack-bulk", None, Some(body), None)
                .await?;
        }
        Ok(())
    }

    /// start a thread on a message
    ///
    /// a thread is a channel with a parent, so what comes back is the channel the
    /// interface then reads and writes like any other
    pub async fn create_thread(
        &self,
        channel: ChannelId,
        message: MessageId,
        name: &str,
    ) -> Result<crate::model::Channel, Error> {
        let path = format!("/channels/{channel}/messages/{message}/threads");
        self.request(
            Method::Post,
            Route::CreateThread,
            &path,
            Some(channel.0),
            Some(serde_json::json!({ "name": name })),
            None,
        )
        .await
    }

    /// rename a thread, or archive it so it leaves the active list
    ///
    /// a thread is a channel with a parent, so changing it is the same call as changing
    /// any channel: the name it carries and whether it is still open. only the fields
    /// that are being changed go in the body, because a missing field is left alone
    pub async fn modify_thread(
        &self,
        channel: ChannelId,
        name: Option<&str>,
        archived: Option<bool>,
    ) -> Result<crate::model::Channel, Error> {
        let mut body = serde_json::Map::new();
        if let Some(name) = name {
            body.insert("name".to_owned(), serde_json::json!(name));
        }
        if let Some(archived) = archived {
            body.insert("archived".to_owned(), serde_json::json!(archived));
        }
        let path = format!("/channels/{channel}");
        self.request(
            Method::Patch,
            Route::ThreadModify,
            &path,
            Some(channel.0),
            Some(serde_json::Value::Object(body)),
            None,
        )
        .await
    }

    /// the account's own settings, which is where the rail's folders are kept
    pub async fn user_settings(&self) -> Result<crate::model::UserSettings, Error> {
        self.request(
            Method::Get,
            Route::UserSettings,
            "/users/@me/settings",
            None,
            None,
            None,
        )
        .await
    }

    /// write the folders back, in the order the rail should draw them
    ///
    /// discord keeps the rail's order in this same list, so writing the folders is
    /// also how a server is moved up or down
    pub async fn update_guild_folders(
        &self,
        folders: &[crate::model::GuildFolder],
    ) -> Result<(), Error> {
        self.request(
            Method::Patch,
            Route::UserSettingsWrite,
            "/users/@me/settings",
            None,
            Some(serde_json::json!({ "guild_folders": folders })),
            None,
        )
        .await
    }

    /// put somebody else in a group dm
    ///
    /// a one to one dm has no room for a third, so discord refuses this there rather
    /// than turning the dm into a group behind your back
    pub async fn add_group_recipient(
        &self,
        channel: crate::ids::ChannelId,
        user: crate::ids::UserId,
    ) -> Result<(), Error> {
        self.request(
            Method::Put,
            Route::AddRecipient,
            &format!("/channels/{channel}/recipients/{user}"),
            None,
            None,
            None,
        )
        .await
    }

    /// take somebody out of a group dm
    pub async fn remove_group_recipient(
        &self,
        channel: crate::ids::ChannelId,
        user: crate::ids::UserId,
    ) -> Result<(), Error> {
        self.request(
            Method::Delete,
            Route::RemoveRecipient,
            &format!("/channels/{channel}/recipients/{user}"),
            None,
            None,
            None,
        )
        .await
    }

    /// leave a group dm, or close a dm: the channel stays for the other people
    pub async fn leave_group(&self, channel: crate::ids::ChannelId) -> Result<(), Error> {
        self.request(
            Method::Delete,
            Route::LeaveGroup,
            &format!("/channels/{channel}"),
            None,
            None,
            None,
        )
        .await
    }

    /// search one channel through discord's own index
    ///
    /// the local store only knows what this client has already read, so a search there
    /// cannot find a message that was never opened; this asks the server, which knows
    /// the whole channel
    pub async fn search_channel(
        &self,
        channel: crate::ids::ChannelId,
        query: &str,
        limit: u8,
    ) -> Result<crate::model::SearchResults, Error> {
        let path = format!(
            "/channels/{channel}/messages/search?content={}&limit={}",
            encode_query(query),
            limit.clamp(1, 25),
        );
        self.request(Method::Get, Route::ChannelSearch, &path, None, None, None)
            .await
    }

    /// ask someone to be a friend by name
    ///
    /// discord dropped the discriminator, so a username is the whole address now and
    /// there is nothing else to send
    pub async fn add_friend_by_name(&self, username: &str) -> Result<(), Error> {
        self.request(
            Method::Post,
            Route::AddFriendByName,
            "/users/@me/relationships",
            None,
            Some(serde_json::json!({ "username": username })),
            None,
        )
        .await
    }

    /// one person's profile, which is where the bio, the banner colour and the
    /// servers you share with them come from
    pub async fn user_profile(
        &self,
        user: crate::ids::UserId,
    ) -> Result<crate::model::Profile, Error> {
        self.request(
            Method::Get,
            Route::UserProfile,
            &format!("/users/{user}/profile"),
            None,
            None,
            None,
        )
        .await
    }

    /// the profile one server shows for someone. the pronouns a server sets for you
    /// live here and nowhere else, which is why it is a second call
    pub async fn guild_profile(
        &self,
        user: crate::ids::UserId,
        guild: &str,
    ) -> Result<crate::model::Profile, Error> {
        self.request(
            Method::Get,
            Route::UserProfile,
            &format!("/users/{user}/profile?guild_id={guild}"),
            None,
            None,
            None,
        )
        .await
    }

    /// everyone the account has a relationship with: friends, blocked people and
    /// requests in both directions
    pub async fn relationships(&self) -> Result<Vec<crate::model::Relationship>, Error> {
        self.request(
            Method::Get,
            Route::Relationships,
            "/users/@me/relationships",
            None,
            None,
            None,
        )
        .await
    }

    /// ask someone to be a friend
    pub async fn send_friend_request(&self, user: crate::ids::UserId) -> Result<(), Error> {
        self.request(
            Method::Put,
            Route::FriendRequest,
            &format!("/users/@me/relationships/{user}"),
            None,
            Some(serde_json::json!({})),
            None,
        )
        .await
    }

    /// remove a friend, cancel a request or lift a block: discord has one call for all
    /// three, because all three are the same relationship going away
    pub async fn remove_relationship(&self, user: crate::ids::UserId) -> Result<(), Error> {
        self.request(
            Method::Delete,
            Route::RemoveRelationship,
            &format!("/users/@me/relationships/{user}"),
            None,
            None,
            None,
        )
        .await
    }

    /// open the dm with someone, or get the one that already exists
    ///
    /// discord treats this as idempotent: asking twice gives the same channel back,
    /// which is why the interface can offer it on every member card
    pub async fn create_dm(&self, user: crate::ids::UserId) -> Result<crate::model::Channel, Error> {
        self.request(
            Method::Post,
            Route::CreateDm,
            "/users/@me/channels",
            None,
            Some(serde_json::json!({ "recipient_id": user.to_string() })),
            None,
        )
        .await
    }

    /// open a group dm with these people
    ///
    /// the same endpoint as a one to one dm, with a list of recipients instead of one:
    /// discord decides from the count whether the channel is a dm or a group, so there
    /// is nothing else to say here
    pub async fn create_group_dm(
        &self,
        users: &[crate::ids::UserId],
    ) -> Result<crate::model::Channel, Error> {
        let recipients: Vec<String> = users.iter().map(|user| user.to_string()).collect();
        self.request(
            Method::Post,
            Route::CreateDm,
            "/users/@me/channels",
            None,
            Some(serde_json::json!({ "recipients": recipients })),
            None,
        )
        .await
    }

    /// one page of a guild's members, starting after `after`
    ///
    /// discord pages members by user id, not by an offset, so the cursor is the last
    /// id of the previous page
    pub async fn guild_members(
        &self,
        guild: GuildId,
        after: Option<crate::ids::UserId>,
        limit: u16,
    ) -> Result<Vec<crate::model::Member>, Error> {
        let limit = limit.clamp(1, 1000);
        let mut path = format!("/guilds/{guild}/members?limit={limit}");
        if let Some(after) = after {
            path.push_str(&format!("&after={after}"));
        }
        self.request(Method::Get, Route::GuildMembers, &path, Some(guild.0), None, None)
            .await
    }

    /// members whose name starts with what has been typed
    pub async fn search_members(
        &self,
        guild: GuildId,
        query: &str,
        limit: u16,
    ) -> Result<Vec<crate::model::Member>, Error> {
        let limit = limit.clamp(1, 1000);
        let encoded = query.replace(' ', "%20").replace('#', "%23");
        let path = format!("/guilds/{guild}/members/search?query={encoded}&limit={limit}");
        self.request(
            Method::Get,
            Route::GuildMemberSearch,
            &path,
            Some(guild.0),
            None,
            None,
        )
        .await
    }

    /// every direct message and group dm this account has open
    pub async fn direct_messages(&self) -> Result<Vec<crate::model::Channel>, Error> {
        let page: crate::model::Each<_> = self.request(
            Method::Get,
            Route::UserChannels,
            "/users/@me/channels",
            None,
            None,
            None,
        )
        .await?;
        Ok(page.0)
    }

    pub async fn send_message(
        &self,
        channel: ChannelId,
        content: &str,
        reply_to: Option<MessageId>,
        nonce: &str,
    ) -> Result<crate::model::Message, Error> {
        let mut body = serde_json::json!({ "content": content, "nonce": nonce });
        if let Some(reply) = reply_to {
            body["message_reference"] = serde_json::json!({
                "message_id": reply.to_string(),
                "channel_id": channel.to_string(),
                "fail_if_not_exists": false
            });
        }
        let path = format!("/channels/{channel}/messages");
        self.request(Method::Post, Route::MessageSend, &path, Some(channel.0), Some(body), None)
            .await
    }

    /// send a poll, which is a message carrying a poll object rather than text.
    ///
    /// discord takes between two and ten answers and a duration from one hour to 768, and it
    /// answers a poll that breaks either with a 400 that says nothing useful. both are checked
    /// here, where the refusal can say what is wrong, rather than leaving the screen to explain
    /// a bare number. an answer that is only spaces is refused for the same reason: discord
    /// counts it as an answer and the people voting see an empty row
    pub async fn send_poll(
        &self,
        channel: ChannelId,
        question: &str,
        answers: &[String],
        hours: u32,
        multiselect: bool,
        nonce: &str,
    ) -> Result<crate::model::Message, Error> {
        if question.trim().is_empty() {
            return Err(Error::Internal("a poll needs a question".to_owned()));
        }
        if !(2..=10).contains(&answers.len()) {
            return Err(Error::Internal(format!(
                "a poll takes two to ten answers, and this one has {}",
                answers.len()
            )));
        }
        if answers.iter().any(|answer| answer.trim().is_empty()) {
            return Err(Error::Internal("a poll answer cannot be blank".to_owned()));
        }
        if !(1..=768).contains(&hours) {
            return Err(Error::Internal(format!(
                "a poll runs for one to 768 hours, and this one was asked for {hours}"
            )));
        }
        let body = serde_json::json!({
            "content": "",
            "nonce": nonce,
            "poll": {
                "question": { "text": question },
                "answers": answers
                    .iter()
                    .map(|text| serde_json::json!({ "poll_media": { "text": text } }))
                    .collect::<Vec<Value>>(),
                "duration": hours,
                "allow_multiselect": multiselect,
            }
        });
        let path = format!("/channels/{channel}/messages");
        // the same route as any other message: it is the same method on the same path, and a
        // second variant for it would be a second rate limit bucket for one endpoint
        self.request(Method::Post, Route::MessageSend, &path, Some(channel.0), Some(body), None)
            .await
    }

    /// forward a message into another channel.
    ///
    /// a forward is a message with no text of its own and a reference of type 1, which is what
    /// tells discord to copy the original in rather than quote a line of it - a reply is type 0
    /// and carries the person's own words. the reference names the channel the original is in
    /// as well as the message, because a forward may cross from one channel to another and
    /// discord looks the message up in the channel it is told
    pub async fn forward_message(
        &self,
        channel: ChannelId,
        message: MessageId,
        from: ChannelId,
        nonce: &str,
    ) -> Result<crate::model::Message, Error> {
        let body = serde_json::json!({
            "content": "",
            "nonce": nonce,
            "message_reference": {
                "type": 1,
                "message_id": message.to_string(),
                "channel_id": from.to_string(),
                "fail_if_not_exists": false,
            }
        });
        let path = format!("/channels/{channel}/messages");
        // the same route as any other message: same method, same path, one bucket
        self.request(Method::Post, Route::MessageSend, &path, Some(channel.0), Some(body), None)
            .await
    }

    /// edit one of your own messages
    pub async fn edit_message(
        &self,
        channel: ChannelId,
        message: MessageId,
        content: &str,
    ) -> Result<crate::model::Message, Error> {
        let path = format!("/channels/{channel}/messages/{message}");
        let body = serde_json::json!({ "content": content });
        self.request(Method::Patch, Route::MessageEdit, &path, Some(channel.0), Some(body), None)
            .await
    }

    /// delete one of your own messages
    pub async fn delete_message(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<(), Error> {
        let path = format!("/channels/{channel}/messages/{message}");
        let _: Value = self
            .request(Method::Delete, Route::MessageDelete, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// add a reaction; `emoji` is `name:id` for custom emoji and the glyph otherwise
    pub async fn add_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<(), Error> {
        let encoded = urlencode(emoji);
        let path = format!("/channels/{channel}/messages/{message}/reactions/{encoded}/@me");
        let _: Value = self
            .request(Method::Put, Route::Reactions, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// add a super reaction, which discord calls a burst.
    ///
    /// it is the same endpoint as an ordinary reaction with a body that says which, so it shares
    /// the route: one method on one path is one rate limit bucket, and a second variant would be
    /// a second bucket for the same endpoint. it does not toggle the way `add_reaction` does,
    /// because a burst is asked for on purpose rather than by pressing the same key twice
    pub async fn add_burst_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<(), Error> {
        let encoded = urlencode(emoji);
        let path = format!("/channels/{channel}/messages/{message}/reactions/{encoded}/@me");
        let body = serde_json::json!({ "burst": true });
        let _: Value = self
            .request(Method::Put, Route::Reactions, &path, Some(channel.0), Some(body), None)
            .await?;
        Ok(())
    }

    /// remove your own reaction
    pub async fn remove_reaction(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<(), Error> {
        let encoded = urlencode(emoji);
        let path = format!("/channels/{channel}/messages/{message}/reactions/{encoded}/@me");
        let _: Value = self
            .request(Method::Delete, Route::ReactionRemove, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// run one chore. a mute of a set length is told when it ends
    pub async fn chore(&self, chore: crate::Chore) -> Result<(), Error> {
        let until = match chore {
            crate::Chore::Mute { minutes: Some(minutes), .. } if minutes > 0 => {
                Some((chrono::Utc::now() + chrono::Duration::minutes(i64::from(minutes))).to_rfc3339())
            }
            _ => None,
        };
        let Some((method, path, body)) = crate::chore::request(chore, until) else {
            return Ok(());
        };
        let method = match method {
            "PUT" => Method::Put,
            "POST" => Method::Post,
            "DELETE" => Method::Delete,
            _ => Method::Patch,
        };
        let _: Value = self.request(method, Route::Chore, &path, None, body, None).await?;
        Ok(())
    }

    /// read something that only a person asking for it wants
    pub async fn read(&self, path: &str) -> Result<Value, Error> {
        self.request(Method::Get, Route::Chore, path, None, None, None).await
    }

    /// change what this account is called in one server, and nothing puts it back to nothing
    pub async fn nickname(&self, guild: GuildId, nick: &str) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/members/@me");
        let body = serde_json::json!({ "nick": nick });
        let _: Value = self.request(Method::Patch, Route::Chore, &path, None, Some(body), None).await?;
        Ok(())
    }

    /// change the pronouns this server shows on your profile in it
    pub async fn guild_pronouns(&self, guild: GuildId, pronouns: &str) -> Result<(), Error> {
        let path = format!("/guilds/{guild}/profile/@me");
        let body = serde_json::json!({ "pronouns": pronouns });
        let _: Value = self.request(Method::Patch, Route::Chore, &path, None, Some(body), None).await?;
        Ok(())
    }

    /// the note only you can see on somebody
    pub async fn set_note(&self, user: crate::ids::UserId, note: &str) -> Result<(), Error> {
        let path = format!("/users/@me/notes/{user}");
        let body = serde_json::json!({ "note": note });
        let _: Value = self.request(Method::Put, Route::Chore, &path, None, Some(body), None).await?;
        Ok(())
    }

    /// a message read aloud to whoever has that switched on
    pub async fn send_aloud(&self, channel: ChannelId, content: &str) -> Result<(), Error> {
        let path = format!("/channels/{channel}/messages");
        let body = serde_json::json!({ "content": content, "tts": true });
        let _: Value = self.request(Method::Post, Route::Chore, &path, None, Some(body), None).await?;
        Ok(())
    }

    /// start a typing indicator
    pub async fn typing(&self, channel: ChannelId) -> Result<(), Error> {
        let path = format!("/channels/{channel}/typing");
        let _: Value = self
            .request(Method::Post, Route::Typing, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// mark a channel read up to a message
    pub async fn ack(&self, channel: ChannelId, message: MessageId) -> Result<(), Error> {
        let path = format!("/channels/{channel}/messages/{message}/ack");
        let _: Value = self
            .request(Method::Post, Route::ReadAck, &path, Some(channel.0), Some(serde_json::json!({})), None)
            .await?;
        Ok(())
    }

    /// the pinned messages in a channel
    pub async fn pins(&self, channel: ChannelId) -> Result<Vec<crate::model::Message>, Error> {
        // a page is fifty, and a channel holds two hundred and fifty
        const PAGES: usize = 5;
        let mut found = Vec::new();
        let mut before = String::new();
        for _ in 0..PAGES {
            let path = format!("/channels/{channel}/messages/pins?limit=50{before}");
            let page: Value = self.request(Method::Get, Route::Pins, &path, Some(channel.0), None, None).await?;
            let items = page.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            found.extend(items.iter().filter_map(|item| serde::Deserialize::deserialize(item.get("message")?).ok()));
            let last = items.last().and_then(|item| item.get("pinned_at")?.as_str());
            match last {
                Some(at) if page.get("has_more").and_then(Value::as_bool) == Some(true) => {
                    before = format!("&before={}", encode_query(at));
                }
                _ => break,
            }
        }
        Ok(found)
    }

    /// say that the pins of a channel were looked at
    pub async fn ack_pins(&self, channel: ChannelId) -> Result<(), Error> {
        let path = format!("/channels/{channel}/pins/ack");
        let _: Value = self.request(Method::Post, Route::PinsAck, &path, Some(channel.0), None, None).await?;
        Ok(())
    }

    /// pin a message in a channel, or unpin it
    pub async fn pin_message(
        &self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> Result<(), Error> {
        let path = format!("/channels/{channel}/messages/pins/{message}");
        let method = if pinned { Method::Put } else { Method::Delete };
        // pinning writes, and reading the pin list is its own bucket
        let _: Value = self
            .request(method, Route::PinChange, &path, Some(channel.0), None, None)
            .await?;
        Ok(())
    }

    /// one user by id
    pub async fn user(&self, user: UserId) -> Result<crate::model::User, Error> {
        let path = format!("/users/{user}");
        self.request(Method::Get, Route::CurrentUser, &path, None, None, None)
            .await
    }
}

/// how long to give a request that carries this much. half a minute is plenty for words, and a
/// big file on a slow line is still on its way then
fn patience(bytes: u64) -> Duration {
    Duration::from_secs(30 + bytes / (64 * 1024))
}

/// what to say about files that weigh too much, when they do
///
/// the sizes are the files' own, so this answers before anything is read
fn over_limit(sizes: &[u64], most: u64) -> Option<String> {
    let over = sizes.iter().copied().find(|size| *size > most)?;
    let which = if sizes.len() == 1 { "that file" } else { "one of those files" };
    let (over, most) = (crate::size_words(over), crate::size_words(most));
    Some(format!("{which} is {over}, and discord takes at most {most}"))
}

/// percent-encode an emoji for a path segment
/// the options discord wants for the words typed after a command name
///
/// a level made of subcommands is a menu: its word picks one, and that one goes in as an
/// option of its own kind holding what was typed inside it, which is the shape discord
/// reads for a subcommand. anything else is a value at its place in the order the
/// command asks for it
fn build_options(
    options: &[crate::model::CommandOption],
    args: &[String],
) -> Result<Vec<serde_json::Value>, Error> {
    let mut built = Vec::new();
    if options.iter().any(is_subcommand) {
        let names: Vec<&str> = options.iter().map(|option| option.name.as_str()).collect();
        let Some(word) = args.first() else {
            return Ok(built);
        };
        let Some(sub) = options
            .iter()
            .find(|option| option.name.eq_ignore_ascii_case(word.trim()))
        else {
            return Err(Error::Internal(format!(
                "that subcommand is not one of {}",
                names.join(", ")
            )));
        };
        let inside = build_options(&sub.options, &args[1..])?;
        let mut picked = serde_json::json!({
            "type": sub.kind,
            "name": sub.name,
        });
        // a subcommand with nothing inside it sends no options at all rather than an
        // empty list, which discord reads as a different thing
        if !inside.is_empty() {
            picked["options"] = serde_json::json!(inside);
        }
        built.push(picked);
        return Ok(built);
    }
    // words that nothing asks for are said rather than left out of what is sent
    let loose = |option: &crate::model::CommandOption| {
        option.kind == 3 && (option.choices.is_empty() || option.autocomplete)
    };
    if args.len() > options.len() && !options.last().is_some_and(loose) {
        return Err(Error::Internal(match options.len() {
            0 => "that command takes nothing after it".to_owned(),
            1 => "that command takes one word after it".to_owned(),
            many => format!("that command takes {many} words after it"),
        }));
    }
    for (index, option) in options.iter().enumerate() {
        let Some(word) = args.get(index) else { break };
        // the last thing a command asks for is the rest of the line, when it is text
        let rest = (index + 1 == options.len() && loose(option)).then(|| args[index..].join(" "));
        let word = rest.as_ref().unwrap_or(word);
        built.push(serde_json::json!({
            "type": option.kind.max(3),
            "name": option.name,
            "value": option_value(option, word)?,
        }));
    }
    Ok(built)
}

/// the options as far as they are typed, the last of the words being the one asked about
fn partial_options(options: &[crate::model::CommandOption], args: &[String]) -> Vec<Value> {
    if options.iter().any(is_subcommand) {
        let named = |word: &String| options.iter().find(|option| option.name.eq_ignore_ascii_case(word.trim()));
        let Some(sub) = args.first().and_then(named) else { return Vec::new() };
        let inside = partial_options(&sub.options, &args[1..]);
        return vec![serde_json::json!({ "type": sub.kind, "name": sub.name, "options": inside })];
    }
    let mut built = Vec::new();
    for (at, (option, word)) in options.iter().zip(args).enumerate() {
        let mut one = serde_json::json!({ "type": option.kind.max(3), "name": option.name });
        if at + 1 == args.len() {
            one["value"] = serde_json::json!(word);
            one["focused"] = serde_json::json!(true);
        } else if let Ok(value) = option_value(option, word) {
            one["value"] = value;
        } else {
            // one that is wrong so far is said when the command is sent
            continue;
        }
        built.push(one);
    }
    built
}

/// whether an option is a subcommand, which makes the level it sits in a menu
///
/// 1 is a subcommand and 2 is a group of them, in discord's own numbering
fn is_subcommand(option: &crate::model::CommandOption) -> bool {
    option.kind == 1 || option.kind == 2
}

/// the required options that have no word after them
///
/// the words are matched to the options in order, so an option counts as given when
/// there is a word at its place and the word is not blank. a menu is a different
/// question: it needs one of its subcommands named, and then whatever that one needs
fn missing_required(command: &crate::model::AppCommand, args: &[String]) -> Vec<String> {
    missing_in(&command.options, args)
}

/// the required options missing from one level of a command
fn missing_in(options: &[crate::model::CommandOption], args: &[String]) -> Vec<String> {
    if options.iter().any(is_subcommand) {
        let names: Vec<&str> = options.iter().map(|option| option.name.as_str()).collect();
        let one_of = vec![format!("one of {}", names.join(", "))];
        let Some(word) = args.first() else {
            return one_of;
        };
        return match options
            .iter()
            .find(|option| option.name.eq_ignore_ascii_case(word.trim()))
        {
            Some(sub) => missing_in(&sub.options, &args[1..]),
            None => one_of,
        };
    }
    options
        .iter()
        .enumerate()
        .filter(|(index, option)| {
            option.required
                && args
                    .get(*index)
                    .map(|word| word.trim().is_empty())
                    .unwrap_or(true)
        })
        .map(|(_, option)| option.name.clone())
        .collect()
}

/// the value discord wants for one option, from the word that was typed
///
/// the types are discord's own numbers: 4 is a whole number, 5 is yes or no, 10 is a
/// number, and everything else is taken as text
fn option_value(
    option: &crate::model::CommandOption,
    word: &str,
) -> Result<serde_json::Value, Error> {
    let trimmed = word.trim();
    let wants = |what: &str| {
        Error::Internal(format!("the {} option wants {what}", option.name))
    };
    // a choice is sent as the value the command declared rather than the word that was
    // typed, because the two can differ and discord checks against the value
    if !option.choices.is_empty() {
        let typed = trimmed.to_lowercase();
        let found = option.choices.iter().find(|choice| {
            choice.name.to_lowercase() == typed
                || choice
                    .value
                    .as_str()
                    .map(|value| value.to_lowercase())
                    .is_some_and(|value| value == typed)
                || choice.value.to_string() == trimmed
        });
        match found {
            Some(choice) => return Ok(choice.value.clone()),
            // what an app offers while somebody types is not all that it takes
            None if option.autocomplete => {}
            None => {
                let names: Vec<&str> = option
                    .choices
                    .iter()
                    .map(|choice| choice.name.as_str())
                    .collect();
                return Err(Error::Internal(format!(
                    "the {} option takes {}",
                    option.name,
                    names.join(", ")
                )));
            }
        }
    }
    match option.kind {
        4 => trimmed
            .parse::<i64>()
            .map(|value| serde_json::json!(value))
            .map_err(|_| wants("a whole number")),
        10 => trimmed
            .parse::<f64>()
            .map(|value| serde_json::json!(value))
            .map_err(|_| wants("a number")),
        5 => match trimmed.to_lowercase().as_str() {
            "true" | "yes" | "y" | "on" | "1" => Ok(serde_json::json!(true)),
            "false" | "no" | "n" | "off" | "0" => Ok(serde_json::json!(false)),
            _ => Err(wants("yes or no")),
        },
        // somebody, somewhere or a role goes by its id, out of the code a name is sent as
        6..=9 => {
            let id = trimmed.trim_start_matches(['<', '@', '!', '&', '#']).trim_end_matches('>');
            if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Ok(serde_json::json!(id));
            }
            Err(wants(match option.kind {
                6 => "a person, @ lists them",
                7 => "a channel, # lists them",
                8 => "a role, @ lists them",
                _ => "a person or a role, @ lists them",
            }))
        }
        11 => Err(wants("a file, and that cannot be sent from here yet")),
        _ => Ok(serde_json::json!(word)),
    }
}

/// a snowflake-shaped number, for the nonce an interaction wants
///
/// discord only asks that it be unique per send, so the clock in milliseconds
/// padded past the epoch is enough and needs no random source
pub(crate) fn nonce() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0);
    format!("{millis}")
}

fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod encode_tests {
    use super::urlencode;

    #[test]
    fn a_query_keeps_its_words_and_escapes_the_rest() {
        assert_eq!(urlencode("cat jam"), "cat%20jam");
        assert_eq!(urlencode("a&b=c"), "a%26b%3Dc");
        assert_eq!(urlencode("100%"), "100%25");
        assert_eq!(urlencode("naive-cat_1.0~"), "naive-cat_1.0~");
        // emoji are bytes, not characters, and each byte is escaped
        assert_eq!(urlencode("\u{1F408}"), "%F0%9F%90%88");
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{AppCommand, CommandOption};

    fn option(name: &str, kind: u8, required: bool) -> CommandOption {
        CommandOption {
            name: name.to_owned(),
            kind,
            required,
            ..CommandOption::default()
        }
    }

    /// answer each request in turn with a refusal or a message, and count them
    async fn refusing(answers: &'static [(u16, &'static str)]) -> (super::Rest, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let asked = std::sync::Arc::clone(&count);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let at = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (status, said) = answers[at.min(answers.len() - 1)];
                let _ = socket.read(&mut [0u8; 8192]).await;
                let reply = format!("HTTP/1.1 {status} so\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len());
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (super::Rest::with_base("not a token".to_owned(), &base).unwrap(), count)
    }

    /// a server that drops the first connection without an answer, then answers properly
    async fn drops_once() -> (super::Rest, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let asked = std::sync::Arc::clone(&count);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let at = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = socket.read(&mut [0u8; 8192]).await;
                if at == 0 {
                    // nothing said at all: the socket goes away when it is dropped here
                    continue;
                }
                let said = r#"{ "id": "1" }"#;
                let reply = format!(
                    "HTTP/1.1 200 ok\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}",
                    said.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (super::Rest::with_base("not a token".to_owned(), &base).unwrap(), count)
    }

    #[tokio::test]
    async fn a_read_that_was_dropped_is_asked_for_once_more() {
        let (rest, asked) = drops_once().await;
        let read: Result<serde_json::Value, _> = rest
            .request(super::Method::Get, super::Route::Message, "/channels/7/messages/1", Some(7), None, None)
            .await;
        assert!(read.is_ok(), "{read:?}");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2, "the read was asked for again");
    }

    #[tokio::test]
    async fn a_write_that_was_dropped_is_not_sent_twice() {
        let (rest, asked) = drops_once().await;
        let wrote: Result<serde_json::Value, _> = rest
            .request(
                super::Method::Post,
                super::Route::MessageSend,
                "/channels/7/messages",
                Some(7),
                Some(serde_json::json!({ "content": "once" })),
                None,
            )
            .await;
        assert!(matches!(wrote, Err(crate::Error::Network(_))), "{wrote:?}");
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a write that may have landed is not sent again"
        );
    }

    /// a server that drops every connection without an answer
    async fn drops_every() -> (super::Rest, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let asked = std::sync::Arc::clone(&count);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = socket.read(&mut [0u8; 8192]).await;
                // nothing said at all: the socket goes away when it is dropped here
            }
        });
        (super::Rest::with_base("not a token".to_owned(), &base).unwrap(), count)
    }

    #[tokio::test]
    async fn a_form_that_was_dropped_is_not_sent_again() {
        let (rest, asked) = drops_every().await;
        let said = rest
            .post_form(super::Route::MessageSend, "/channels/7/messages", Some(7), 8, || {
                Ok::<_, crate::Error>(reqwest::multipart::Form::new().text("payload_json", "{}"))
            })
            .await;
        assert!(matches!(said, Err(crate::Error::Network(_))), "{said:?}");
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a form is not sent twice: the first one may have landed"
        );
    }

    #[tokio::test]
    async fn an_upload_that_was_dropped_is_not_sent_again() {
        let (rest, asked) = drops_every().await;
        let path = std::env::temp_dir().join("janem-rest-upload-dropped.txt");
        std::fs::write(&path, b"one").unwrap();
        let said = rest
            .upload_message(crate::ChannelId(7), std::slice::from_ref(&path), "", None, "1", 1024)
            .await;
        let _ = std::fs::remove_file(&path);
        assert!(matches!(said, Err(crate::Error::Network(_))), "{said:?}");
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a file is not sent twice: the first one may have landed"
        );
    }

    const SENT: &str = r#"{ "id": "1", "channel_id": "7", "author": { "id": "9", "username": "me" }, "content": "hey" }"#;

    #[tokio::test]
    async fn an_answer_that_broke_off_is_not_an_empty_one() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 8192]).await;
                let _ = socket.write_all(b"HTTP/1.1 200 ok\r\ncontent-length: 500\r\n\r\n[{ \"id\": \"1\"").await;
            }
        });
        let rest = super::Rest::with_base("not a token".to_owned(), &base).unwrap();
        let said = rest.read("/users/@me/mentions").await;
        assert!(matches!(said, Err(crate::Error::Network(_))), "{said:?}");
    }

    #[tokio::test]
    async fn a_message_refused_for_hours_is_handed_back_now() {
        let soon = std::time::Duration::from_secs(5);
        for (refusal, asked_again) in [
            // slow mode is over when a moderator says so, so the next one is let through
            (r#"{ "message": "slow", "code": 20016, "retry_after": 21600 }"#, 2),
            // with no requests left there is no use in asking
            (r#"{ "message": "too many", "retry_after": 21600.5, "global": false }"#, 1),
        ] {
            let answers: &'static [(u16, &'static str)] = Box::leak(Box::new([(429, refusal), (200, SENT)]));
            let (rest, count) = refusing(answers).await;
            let send = || rest.send_message(crate::ChannelId(7), "hey", None, "1");
            let first = tokio::time::timeout(soon, send()).await.expect("it is waiting for hours");
            assert!(matches!(first, Err(crate::Error::RateLimit { retry_after_ms: 21_600_000.., .. })), "{first:?}");
            let second = tokio::time::timeout(soon, send()).await.expect("the next one is waiting for hours");
            assert_eq!(second.is_ok(), asked_again == 2, "{second:?}");
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), asked_again);
        }
        // a short wait is sat through, and nobody hears of it
        let (rest, count) = refusing(&[(429, r#"{ "message": "too many", "retry_after": 0.2, "global": false }"#), (200, SENT)]).await;
        assert!(rest.send_message(crate::ChannelId(7), "hey", None, "1").await.is_ok());
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_file_told_to_wait_is_sent_after_the_wait() {
        let file = std::env::temp_dir().join(format!("janem-wait-{}.txt", std::process::id()));
        std::fs::write(&file, "hey").unwrap();
        let send = async |rest: &super::Rest| {
            rest.upload_message(crate::ChannelId(7), std::slice::from_ref(&file), "", None, "1", 1000).await
        };
        let many = r#"{ "message": "too many", "retry_after": 0.2, "global": false }"#;
        let (rest, count) = refusing(Box::leak(Box::new([(429, many), (200, SENT)]))).await;
        let sent = send(&rest).await;
        assert!(sent.is_ok(), "{sent:?}");
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
        // slow mode is not waited out, and says how long it is
        let slow = r#"{ "message": "slow", "code": 20016, "retry_after": 60 }"#;
        let (rest, count) = refusing(Box::leak(Box::new([(429, slow)]))).await;
        let held = send(&rest).await;
        assert!(matches!(held, Err(crate::Error::RateLimit { retry_after_ms: 60_000, .. })), "{held:?}");
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn the_headers_of_an_answer_are_what_fills_a_bucket() {
        use reqwest::header::{HeaderMap, HeaderValue};
        let rest = super::Rest::with_base("not a token".to_owned(), "http://127.0.0.1:1").unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-bucket", HeaderValue::from_static("abc"));
        headers.insert("x-ratelimit-limit", HeaderValue::from_static("5"));
        headers.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        headers.insert("x-ratelimit-reset-after", HeaderValue::from_static("7.5"));
        rest.absorb_headers("POST /channels/{id}/messages", Some(1), &headers);
        // the bucket is known now and empty, so the next slot waits what the header said
        let wait = rest.limiter().reserve("POST /channels/{id}/messages", Some(1)).wait;
        assert!(wait > std::time::Duration::from_secs(7), "{wait:?}");
        // and a response carrying none of the three teaches nothing at all
        let plain = super::Rest::with_base("not a token".to_owned(), "http://127.0.0.1:1").unwrap();
        plain.absorb_headers("POST /channels/{id}/messages", Some(1), &HeaderMap::new());
        let wait = plain.limiter().reserve("POST /channels/{id}/messages", Some(1)).wait;
        assert_eq!(wait, std::time::Duration::ZERO);
    }

    #[test]
    fn a_slow_mode_refusal_is_handed_back_and_parks_nothing() {
        let rest = super::Rest::with_base("not a token".to_owned(), "http://127.0.0.1:1").unwrap();
        let slow = r#"{ "message": "slow", "code": 20016, "retry_after": 60 }"#;
        let said = rest.refused("POST /channels/{id}/messages", Some(1), slow, 1);
        assert!(
            matches!(said, Err(crate::Error::RateLimit { retry_after_ms: 60_000, global: false })),
            "{said:?}"
        );
        // nothing is parked: slow mode is one person in one channel, not the whole bucket
        let wait = rest.limiter().reserve("POST /channels/{id}/messages", Some(1)).wait;
        assert_eq!(wait, std::time::Duration::ZERO);
        assert_eq!(rest.limiter().global_wait(), std::time::Duration::ZERO);
    }

    #[test]
    fn a_refusal_with_no_retry_after_waits_a_second_rather_than_none() {
        let rest = super::Rest::with_base("not a token".to_owned(), "http://127.0.0.1:1").unwrap();
        // words and nothing else: the number is missing, so a second is assumed
        let said = rest.refused("POST /channels/{id}/messages", Some(1), r#"{ "message": "too many" }"#, 2);
        assert!(
            matches!(said, Err(crate::Error::RateLimit { retry_after_ms: 1_000, .. })),
            "{said:?}"
        );
        // and the bucket is parked for that second rather than left open
        let wait = rest.limiter().reserve("POST /channels/{id}/messages", Some(1)).wait;
        assert!(wait > std::time::Duration::from_millis(500), "{wait:?}");
    }

    #[tokio::test]
    async fn a_wait_too_long_to_sit_through_is_handed_back_at_once() {
        let rest = super::Rest::with_base("not a token".to_owned(), "http://127.0.0.1:1").unwrap();
        // eleven seconds is longer than a request may be held back without a word
        rest.limiter().penalise(
            "POST /channels/{id}/messages",
            Some(1),
            std::time::Duration::from_secs(11),
            false,
        );
        let route = "POST /channels/{id}/messages";
        let said = tokio::time::timeout(std::time::Duration::from_secs(1), rest.turn(route, Some(1))).await;
        match said {
            Ok(Err(crate::Error::RateLimit { retry_after_ms, .. })) => {
                assert!(retry_after_ms >= 10_000, "{retry_after_ms} is shorter than the hold limit");
            }
            other => panic!("a wait this long has to come back as a refusal: {other:?}"),
        }
    }

    #[test]
    fn a_refused_request_is_tried_once_more_and_then_handed_back() {
        // a 429 means discord did not run it, so one more try after the wait it
        // named cannot double anything up
        assert!(super::worth_another_try(1, 429));
        // the second refusal is the answer, and the person is told
        assert!(!super::worth_another_try(2, 429));
        // anything else may have run, so it is handed back rather than repeated
        assert!(!super::worth_another_try(1, 500));
        assert!(!super::worth_another_try(1, 403));
    }

    #[test]
    fn a_number_option_is_sent_as_a_number() {
        // discord checks the type, so "3" where it wanted 3 is a refusal
        let whole = option("count", 4, true);
        assert_eq!(super::option_value(&whole, "3").unwrap(), serde_json::json!(3));
        assert!(super::option_value(&whole, "three").is_err());

        let number = option("ratio", 10, false);
        assert_eq!(super::option_value(&number, "1.5").unwrap(), serde_json::json!(1.5));

        // a text option keeps what was typed, spaces and all
        let text = option("reason", 3, true);
        assert_eq!(
            super::option_value(&text, "the build broke").unwrap(),
            serde_json::json!("the build broke")
        );
    }

    #[test]
    fn a_yes_or_no_option_takes_the_words_people_type() {
        let yes = option("loud", 5, false);
        for word in ["true", "yes", "y", "on", "1"] {
            assert_eq!(super::option_value(&yes, word).unwrap(), serde_json::json!(true), "{word}");
        }
        for word in ["false", "no", "n", "off", "0"] {
            assert_eq!(super::option_value(&yes, word).unwrap(), serde_json::json!(false), "{word}");
        }
        let wrong = super::option_value(&yes, "maybe").unwrap_err();
        assert!(wrong.message().contains("loud"), "{}", wrong.message());
        assert!(wrong.message().contains("yes or no"), "{}", wrong.message());
    }

    #[test]
    fn a_choice_is_sent_as_its_value_not_its_name() {
        let mut colour = option("colour", 4, true);
        colour.choices = vec![
            crate::model::CommandChoice {
                name: "blue".to_owned(),
                value: serde_json::json!(3),
            },
            crate::model::CommandChoice {
                name: "red".to_owned(),
                value: serde_json::json!(7),
            },
        ];
        // the name is what people type, the value is what the command gets
        assert_eq!(super::option_value(&colour, "blue").unwrap(), serde_json::json!(3));
        assert_eq!(super::option_value(&colour, " Blue ").unwrap(), serde_json::json!(3));
        // and the value itself is taken too, for anyone who knows it
        assert_eq!(super::option_value(&colour, "7").unwrap(), serde_json::json!(7));

        // a word that is not one of them is refused with the ones that are
        let wrong = super::option_value(&colour, "green").unwrap_err();
        assert!(wrong.message().contains("blue, red"), "{}", wrong.message());
        assert!(wrong.message().contains("colour"), "{}", wrong.message());
    }

    #[test]
    fn a_required_option_with_no_word_is_named_before_discord_is_asked() {
        let command = AppCommand {
            name: "remind".to_owned(),
            options: vec![option("what", 3, true), option("when", 3, true), option("loud", 5, false)],
            ..AppCommand::default()
        };
        assert_eq!(
            super::missing_required(&command, &["ship it".to_owned()]),
            vec!["when".to_owned()]
        );
        assert!(super::missing_required(&command, &["ship it".to_owned(), "tomorrow".to_owned()]).is_empty());
        // a blank word is not a word
        assert_eq!(
            super::missing_required(&command, &["ship it".to_owned(), "  ".to_owned()]),
            vec!["when".to_owned()]
        );
    }

    #[test]
    fn the_rest_of_the_line_is_said_and_people_go_by_their_ids() {
        let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let ask = [option("who", 6, true), option("what", 3, true)];
        let built = super::build_options(&ask, &words("<@!12> what is life")).unwrap();
        assert_eq!(built[0]["value"], "12");
        assert_eq!(built[1]["value"], "what is life");
        for (kind, said) in [(7, "<#5>"), (8, "<@&5>"), (9, "<@5>"), (6, "5")] {
            assert_eq!(super::option_value(&option("it", kind, true), said).unwrap(), "5");
        }
        let refused = super::option_value(&option("who", 6, true), "@wren").unwrap_err();
        assert!(refused.message().contains("a person"), "{}", refused.message());
        // what nothing asks for is not dropped without a word
        let count = [option("many", 4, true)];
        assert!(super::build_options(&count, &words("3 4")).unwrap_err().message().contains("one word"));
        assert!(super::build_options(&[], &words("hello")).is_err());
    }

    /// a command that is really a menu: /thread add <title> [private] | list
    fn thread_command() -> AppCommand {
        let mut add = option("add", 1, true);
        add.options = vec![option("title", 3, true), option("private", 5, false)];
        AppCommand {
            name: "thread".to_owned(),
            options: vec![add, option("list", 1, false)],
            ..AppCommand::default()
        }
    }

    #[test]
    fn a_subcommand_is_sent_as_the_nested_option_discord_reads() {
        let command = thread_command();
        let built = super::build_options(
            &command.options,
            &["add".to_owned(), "the fan".to_owned(), "yes".to_owned()],
        )
        .unwrap();
        // one option at the top, of the kind a subcommand is, holding the rest
        assert_eq!(built.len(), 1, "{built:?}");
        assert_eq!(built[0]["type"], serde_json::json!(1));
        assert_eq!(built[0]["name"], serde_json::json!("add"));
        assert_eq!(built[0]["options"][0]["name"], serde_json::json!("title"));
        assert_eq!(built[0]["options"][0]["value"], serde_json::json!("the fan"));
        assert_eq!(built[0]["options"][1]["name"], serde_json::json!("private"));
        assert_eq!(built[0]["options"][1]["value"], serde_json::json!(true));

        // a subcommand with nothing inside it sends no options rather than an empty list
        let list = super::build_options(&command.options, &["list".to_owned()]).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"], serde_json::json!("list"));
        assert!(list[0].get("options").is_none(), "{list:?}");
    }

    #[test]
    fn a_menu_needs_one_of_its_subcommands_named() {
        let command = thread_command();
        assert_eq!(
            super::missing_required(&command, &[]),
            vec!["one of add, list".to_owned()]
        );
        // a word that is not one of them is the same answer, with the ones that are
        assert_eq!(
            super::missing_required(&command, &["remove".to_owned()]),
            vec!["one of add, list".to_owned()]
        );
        // and once one is named, what it holds is what is missing
        assert_eq!(
            super::missing_required(&command, &["add".to_owned()]),
            vec!["title".to_owned()]
        );
        assert!(super::missing_required(&command, &["add".to_owned(), "the fan".to_owned()]).is_empty());
        assert!(super::missing_required(&command, &["list".to_owned()]).is_empty());
    }

    use super::*;

    #[test]
    fn a_big_file_is_given_the_time_it_takes() {
        assert_eq!(patience(0), Duration::from_secs(30));
        // ten megabytes a minute is a slow line, and it gets there
        assert!(patience(50 * 1024 * 1024) > Duration::from_secs(5 * 60));
    }

    #[test]
    fn a_file_that_weighs_too_much_is_named_with_its_size() {
        let limit = crate::MAX_UPLOAD_BYTES;
        // one file over the limit, said in the words a person reads
        let said = super::over_limit(&[limit + 1], limit).expect("over the limit");
        assert!(said.contains("that file is 10.0 mb"), "{said}");
        assert!(said.contains("discord takes at most 10.0 mb"), "{said}");
        assert!(super::over_limit(&[limit + 1], limit * 5).is_none(), "a boosted server takes it");
        // several files are weighed one by one, since the limit is on each
        assert!(super::over_limit(&[limit, limit], limit).is_none());
        let said = super::over_limit(&[limit / 2, limit * 2], limit).expect("over the limit");
        assert!(said.contains("one of those files is 20.0 mb"), "{said}");
        // and a size under a megabyte is not "0 mb"
        assert_eq!(crate::size_words(2048), "2 kb");
        assert_eq!(crate::size_words(limit), "10.0 mb");
    }

    #[test]
    fn a_scheduled_start_has_to_be_an_instant_and_a_z_one_counts() {
        for good in [
            "2027-01-09T20:00:00+05:30",
            "2027-01-09T20:00:00Z",
            "2027-01-09T20:00:00.000Z",
            "2027-01-09T14:30:00-05:00",
        ] {
            assert!(super::looks_like_an_instant(good), "{good} was refused");
        }
        // a bare date is the one discord answers with a 400 about, and so is a time of day
        for bad in ["2027-01-09", "20:00:00Z", "", "2027-01-09T20:00:00", "tomorrow"] {
            assert!(!super::looks_like_an_instant(bad), "{bad} was taken as an instant");
        }
    }

    fn an_invite_code_comes_out_of_a_link_or_a_bare_code() {
        for pasted in [
            "abc123",
            "abc123/",
            " abc123 ",
            "discord.gg/abc123",
            "https://discord.gg/abc123",
            "https://discord.gg/abc123/",
            "https://discord.com/invite/abc123",
            "https://discord.gg/abc123?event=1",
            "https://discord.gg/abc123#x",
            "https://discord.gg/a-b_c",
        ] {
            let code = super::invite_code(pasted).expect(pasted);
            assert!(code == "abc123" || code == "a-b_c", "{pasted} gave {code}");
        }
        // and what is not a code or a link to one is refused rather than sent as a path
        for pasted in ["", "   ", "https://discord.gg/", "https://discord.com/", "not a code", "../users/@me"] {
            assert!(super::invite_code(pasted).is_err(), "{pasted} was taken as a code");
        }
    }

    fn a_unicode_emoji_is_percent_encoded() {
        assert_eq!(urlencode("🔥"), "%F0%9F%94%A5");
    }

    #[test]
    fn a_custom_emoji_keeps_its_colon() {
        assert_eq!(urlencode("catjam:118"), "catjam%3A118");
    }

    #[test]
    fn a_page_goes_one_way_and_says_which() {
        let before = Some(MessageId(10));
        let after = Some(MessageId(0));
        assert_eq!(Rest::message_page(None, None, 50), "limit=50");
        assert_eq!(Rest::message_page(before, None, 50), "limit=50&before=10");
        // after wins when both are set, because discord refuses both at once and the
        // forward page is the one a post's first message needs
        assert_eq!(Rest::message_page(before, after, 1), "limit=1&after=0");
        // and the limit is what discord accepts
        assert_eq!(Rest::around_page(MessageId(10), 50), "around=10&limit=50");
        assert_eq!(Rest::around_page(MessageId(10), 0), "around=10&limit=1");
        assert_eq!(Rest::around_page(MessageId(10), 200), "around=10&limit=100");
        assert_eq!(Rest::message_page(None, None, 0), "limit=1");
        assert_eq!(Rest::message_page(None, None, 200), "limit=100");
    }

    #[test]
    fn a_group_dm_call_has_its_own_bucket() {
        assert_eq!(
            Route::AddRecipient.key(),
            "PUT /channels/{channel}/recipients/{user}"
        );
        assert_eq!(
            Route::RemoveRecipient.key(),
            "DELETE /channels/{channel}/recipients/{user}"
        );
        assert_eq!(Route::LeaveGroup.key(), "DELETE /channels/{channel}");
        assert_ne!(Route::LeaveGroup.key(), Route::RemoveRecipient.key());
        // the same path as leaving, a different method: one closes a dm for you, the
        // other changes a thread for everyone, so they cannot share a bucket
        assert_eq!(Route::ThreadModify.key(), "PATCH /channels/{channel}");
        assert_ne!(Route::ThreadModify.key(), Route::LeaveGroup.key());
        // reading the folders and writing them are the same path with different methods,
        // so they must not share a bucket either
        assert_eq!(Route::UserSettings.key(), "GET /users/@me/settings");
        assert_eq!(Route::UserSettingsWrite.key(), "PATCH /users/@me/settings");
        assert_ne!(Route::UserSettings.key(), Route::UserSettingsWrite.key());
    }

    #[test]
    fn the_rail_folders_read_back_and_write_the_shape_discord_expects() {
        // a named folder of two servers, then one server standing on its own
        let settings: crate::model::UserSettings = serde_json::from_str(
            r#"{"guild_folders":[{"id":1,"name":"work","color":3447003,"guild_ids":["10","11"]},{"guild_ids":["12"]}]}"#,
        )
        .expect("the settings parse");
        let folders = settings.guild_folders.expect("there are folders");
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].id, Some(1));
        assert_eq!(folders[0].name.as_deref(), Some("work"));
        assert_eq!(folders[0].color, Some(3_447_003));
        assert_eq!(folders[0].guild_ids, vec!["10".to_owned(), "11".to_owned()]);
        assert_eq!(folders[1].id, None);

        // a folder is labelled by its name, a lone server by its own
        assert_eq!(folders[0].label(|_| "unused".to_owned()), "work");
        assert_eq!(folders[1].label(|id| format!("server {id}")), "server 12");

        // writing one back sends no nulls: discord leaves a field alone when it is absent
        let written = serde_json::to_value(&folders[1]).expect("a folder writes");
        assert_eq!(written["guild_ids"][0], "12");
        assert!(written.get("name").is_none(), "{written}");
        assert!(written.get("id").is_none(), "{written}");
    }

    #[test]
    fn a_search_term_is_escaped_so_it_cannot_become_two_parameters() {
        assert_eq!(encode_query("backup job"), "backup+job");
        assert_eq!(encode_query("a&b"), "a%26b", "an ampersand is not a separator here");
        assert_eq!(encode_query("café"), "caf%C3%A9");
        assert_eq!(
            Route::ChannelSearch.key(),
            "GET /channels/{channel}/messages/search"
        );
    }

    #[test]
    fn route_keys_are_stable_strings() {
        assert_eq!(Route::ChannelMessages.key(), "GET /channels/{channel}/messages");
        assert_eq!(Method::Post.as_str(), "POST");
        // the relationship calls share a path but not a bucket: a put, a delete and
        // a post on one path would otherwise throttle each other
        assert_eq!(Route::Relationships.key(), "GET /users/@me/relationships");
        assert_eq!(Route::FriendRequest.key(), "PUT /users/@me/relationships/{user}");
        assert_eq!(Route::RemoveRelationship.key(), "DELETE /users/@me/relationships/{user}");
        assert_eq!(Route::AddFriendByName.key(), "POST /users/@me/relationships");
        assert_eq!(Route::UserProfile.key(), "GET /users/{user}/profile");
        assert_ne!(Route::FriendRequest.key(), Route::AddFriendByName.key());
    }
}

/// percent-encode a search term the way a query string needs it
///
/// a space is a plus and everything that is not unreserved is escaped, because a
/// search for `a&b` must not arrive as two parameters
pub(crate) fn encode_query(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// the content type for a file, guessed from its extension
///
/// discord only needs a sensible type for the preview; getting it wrong is not an
/// error, so anything unknown is sent as a binary stream
fn mime_for(name: &str) -> &'static str {
    let extension = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}
