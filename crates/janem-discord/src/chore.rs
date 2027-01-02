//! What can be done to a server, a channel or a thread as a whole, and the call each one is.

use serde_json::{Value, json};

use crate::ids::{ChannelId, GuildId, MessageId, UserId};

/// one thing to do
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chore {
    /// mark a channel read up to its newest message
    Read(ChannelId),
    /// quiet a server or one channel of it: for so many minutes, 0 for until it is undone,
    /// and nothing to undo it. a dm has no server
    Mute { guild: Option<GuildId>, channel: Option<ChannelId>, minutes: Option<u32> },
    /// what a server tells you about: 0 everything, 1 mentions, 2 nothing
    ServerNews(GuildId, u8),
    /// what one channel of a server tells you about: 0 everything, 1 mentions, 2 nothing. it
    /// sits over the server's own answer, the way a thread's sits over its channel's
    ChannelNews(GuildId, ChannelId, u8),
    /// leave a server
    LeaveGuild(GuildId),
    /// take a message off the list of recent mentions
    Forget(MessageId),
    /// close a dm, or leave a group
    Close(ChannelId),
    /// join a thread's members, or leave them
    Follow(ChannelId, bool),
    /// close a thread, or reopen it
    Archive(ChannelId, bool),
    /// stop everyone but moderators writing in a thread, or let them again
    Lock(ChannelId, bool),
    /// close a thread by itself after so many minutes of quiet: 60, 1440, 4320 or 10080
    Quiet(ChannelId, u64),
    /// how many seconds somebody waits between two messages in a thread, 0 for none
    Pace(ChannelId, u32),
    /// the tags a post carries from now on, with 0 for none in the places left over
    Tags(ChannelId, [u64; 5]),
    /// keep a post at the top of its forum, or let it go
    PinPost(ChannelId, bool),
    /// delete a thread and what was said in it
    DeleteThread(ChannelId),
    /// what a followed thread tells you about: 2 everything, 4 mentions, 8 nothing
    ThreadNews(ChannelId, u8),
    /// hush somebody in a call for everybody, or let them be heard
    ServerMute(GuildId, UserId, bool),
    /// stop somebody in a call hearing it, or let them again
    ServerDeafen(GuildId, UserId, bool),
    /// put somebody in another call, or out of this one
    Move(GuildId, UserId, Option<ChannelId>),
    /// ring everybody else in a conversation, whose call has to be going already
    Ring(ChannelId),
    /// stop a call ringing here, and leave it to whoever is in it
    Decline(ChannelId),
    /// say yes to somebody who asked to be friends
    Accept(UserId),
    /// a friend, a request or a block, gone: discord has one call for all three
    Unrelate(UserId),
    /// block somebody, which also ends being friends
    Block(UserId),
    /// fold away what somebody says without telling them, or hear them again
    Ignore(UserId, bool),
}

/// the request for a chore: the method, the path and what goes with it. `until` is when a
/// mute of a set length ends
pub(crate) fn request(chore: Chore, until: Option<String>) -> Option<(&'static str, String, Option<Value>)> {
    Some(match chore {
        Chore::Read(_) => return None,
        Chore::Mute { guild, channel, minutes } => {
            let mut settings = json!({ "muted": minutes.is_some() });
            if let Some(minutes) = minutes {
                let seconds = if minutes == 0 { -1 } else { i64::from(minutes) * 60 };
                settings["mute_config"] = json!({ "selected_time_window": seconds, "end_time": until });
            }
            let body = match channel {
                Some(channel) => json!({ "channel_overrides": { channel.to_string(): settings } }),
                None => settings,
            };
            let server = guild.map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
            ("PATCH", format!("/users/@me/guilds/{server}/settings"), Some(body))
        }
        Chore::ChannelNews(guild, channel, level) => (
            "PATCH",
            format!("/users/@me/guilds/{guild}/settings"),
            Some(json!({ "channel_overrides": { channel.to_string(): { "message_notifications": level } } })),
        ),
        Chore::ServerNews(guild, level) => {
            ("PATCH", format!("/users/@me/guilds/{guild}/settings"), Some(json!({ "message_notifications": level })))
        }
        Chore::LeaveGuild(guild) => ("DELETE", format!("/users/@me/guilds/{guild}"), Some(json!({ "lurking": false }))),
        Chore::Close(channel) | Chore::DeleteThread(channel) => ("DELETE", format!("/channels/{channel}"), None),
        Chore::Forget(message) => ("DELETE", format!("/users/@me/mentions/{message}"), None),
        Chore::Follow(channel, join) => {
            (if join { "PUT" } else { "DELETE" }, format!("/channels/{channel}/thread-members/@me"), None)
        }
        Chore::Archive(channel, on) => ("PATCH", format!("/channels/{channel}"), Some(json!({ "archived": on }))),
        Chore::Lock(channel, on) => ("PATCH", format!("/channels/{channel}"), Some(json!({ "locked": on }))),
        Chore::Quiet(channel, minutes) => {
            ("PATCH", format!("/channels/{channel}"), Some(json!({ "auto_archive_duration": minutes })))
        }
        Chore::Pace(channel, seconds) => {
            ("PATCH", format!("/channels/{channel}"), Some(json!({ "rate_limit_per_user": seconds })))
        }
        Chore::Tags(channel, tags) => {
            let tags: Vec<String> = tags.iter().filter(|tag| **tag != 0).map(u64::to_string).collect();
            ("PATCH", format!("/channels/{channel}"), Some(json!({ "applied_tags": tags })))
        }
        Chore::ThreadNews(channel, flags) => {
            ("PATCH", format!("/channels/{channel}/thread-members/@me/settings"), Some(json!({ "flags": flags })))
        }
        Chore::ServerMute(guild, user, on) => member(guild, user, json!({ "mute": on })),
        Chore::ServerDeafen(guild, user, on) => member(guild, user, json!({ "deaf": on })),
        Chore::Move(guild, user, to) => member(guild, user, json!({ "channel_id": to.map(|id| id.to_string()) })),
        Chore::Ring(channel) => ("POST", format!("/channels/{channel}/call/ring"), Some(json!({ "recipients": null }))),
        // nobody named is this account
        Chore::Decline(channel) => ("POST", format!("/channels/{channel}/call/stop-ringing"), Some(json!({}))),
        Chore::Accept(user) => ("PUT", format!("/users/@me/relationships/{user}"), Some(json!({}))),
        Chore::Unrelate(user) => ("DELETE", format!("/users/@me/relationships/{user}"), None),
        Chore::Block(user) => ("PUT", format!("/users/@me/relationships/{user}"), Some(json!({ "type": 2 }))),
        Chore::Ignore(user, on) => {
            (if on { "PUT" } else { "DELETE" }, format!("/users/@me/relationships/{user}/ignore"), None)
        }
        Chore::PinPost(channel, on) => {
            ("PATCH", format!("/channels/{channel}"), Some(json!({ "flags": if on { 2 } else { 0 } })))
        }
    })
}

fn member(guild: GuildId, user: UserId, body: Value) -> (&'static str, String, Option<Value>) {
    ("PATCH", format!("/guilds/{guild}/members/{user}"), Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_a_relationship_of_its_own_kind() {
        let call = |chore| request(chore, None).expect("a call");
        let path = "/users/@me/relationships/9".to_owned();
        assert_eq!(call(Chore::Block(UserId(9))), ("PUT", path.clone(), Some(json!({ "type": 2 }))));
        // with no kind it is a friend, asked for or accepted
        assert_eq!(call(Chore::Accept(UserId(9))), ("PUT", path.clone(), Some(json!({}))));
        assert_eq!(call(Chore::Unrelate(UserId(9))), ("DELETE", path.clone(), None));
        assert_eq!(call(Chore::Ignore(UserId(9), false)), ("DELETE", format!("{path}/ignore"), None));
        assert_eq!(call(Chore::Forget(MessageId(5))), ("DELETE", "/users/@me/mentions/5".to_owned(), None));
    }

    #[test]
    fn a_thread_closes_by_itself_and_goes_as_slowly_as_it_was_told_to() {
        let call = |chore| request(chore, None).expect("a call");
        let path = "/channels/9".to_owned();
        let (quiet, pace) = (Chore::Quiet(ChannelId(9), 4320), Chore::Pace(ChannelId(9), 60));
        assert_eq!(call(quiet), ("PATCH", path.clone(), Some(json!({ "auto_archive_duration": 4320 }))));
        assert_eq!(call(pace), ("PATCH", path.clone(), Some(json!({ "rate_limit_per_user": 60 }))));
        let tagged = |tags| call(Chore::Tags(ChannelId(9), tags));
        assert_eq!(tagged([7, 8, 0, 0, 0]), ("PATCH", path.clone(), Some(json!({ "applied_tags": ["7", "8"] }))));
        assert_eq!(tagged([0; 5]), ("PATCH", path, Some(json!({ "applied_tags": [] }))));
    }

    #[test]
    fn a_mute_says_how_long_and_an_unmute_says_only_that() {
        let (guild, channel) = (Some(GuildId(1)), Some(ChannelId(2)));
        let (method, path, body) = request(Chore::Mute { guild, channel, minutes: Some(60) }, None).expect("a call");
        assert_eq!((method, path.as_str()), ("PATCH", "/users/@me/guilds/1/settings"));
        assert_eq!(body.expect("a body")["channel_overrides"]["2"]["mute_config"]["selected_time_window"], 3600);
        let (_, path, body) = request(Chore::Mute { guild: None, channel: None, minutes: None }, None).expect("a call");
        assert_eq!(path, "/users/@me/guilds/@me/settings");
        assert_eq!(body, Some(json!({ "muted": false })));
    }
}
