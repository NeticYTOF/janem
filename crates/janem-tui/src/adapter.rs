//! Turning backend state into the rows the interface draws.
//!
//! This is the only place that knows both sides: it reads the backend's cache and
//! produces the plain [`Snapshot`] the interface renders. Formatting lives here,
//! not in the draw code, so a change of format is a change in one file and the ui
//! stays a renderer.

use janem_discord::ids::{ChannelId, GuildId, UserId};
use janem_discord::model::Message;
use janem_discord::{CacheView, Channel, ConnectionState};

use crate::app::{
    ChannelRow, Connection, GuildRow, InboxRow, MemberRow, MessageRow, Snapshot,
};

/// mentions and unread dms, newest first, for the inbox
///
/// this is the question the inbox answers: what happened that i have not read, that
/// was meant for me. it reads the cache only, so it is cheap enough to rebuild on
/// every event.
pub fn inbox(cache: &janem_discord::Cache, dms: &[Channel], limit: usize) -> Vec<InboxRow> {
    let me = cache.me().map(|user| user.id);
    let mut rows: Vec<InboxRow> = Vec::new();

    let mut consider = |channel: &Channel, direct: bool| {
        if !cache.is_unread(channel.id) && !direct {
            return;
        }
        for message in cache.messages(channel.id, 50).iter().rev() {
            let mine = me.is_some_and(|id| message.author.id == id);
            if mine {
                continue;
            }
            let for_me = direct || me.is_some_and(|id| message.mentions_user(id));
            if !for_me {
                continue;
            }
            let preview: String = message
                .content
                .replace('\n', " ")
                .chars()
                .take(70)
                .collect();
            rows.push(InboxRow {
                channel: channel.id.to_string(),
                channel_name: channel.display_name(),
                author: message.author.display_name().to_owned(),
                preview,
                message_id: message.id.to_string(),
            });
            if rows.len() >= limit {
                return;
            }
        }
    };

    for guild in cache.guilds() {
        for channel in cache.channels(guild.id) {
            if channel.is_category() {
                continue;
            }
            consider(channel, false);
        }
    }
    for channel in dms {
    consider(channel, true);
    }
    rows
}

/// build the whole snapshot for one guild and one channel
pub fn snapshot(
    cache: &CacheView,
    dms: &[Channel],
    guild: Option<GuildId>,
    channel: Option<ChannelId>,
    connection: &ConnectionState,
    latency_ms: Option<u128>,
) -> Snapshot {
    cache.read(|cache| {
        let me = cache.me().map(|user| user.id);

        let mut guilds: Vec<GuildRow> = vec![GuildRow {
            id: "dm".to_owned(),
            name: "dms".to_owned(),
            unread: 0,
            mentions: 0,
        }];
        guilds.extend(cache.guilds().iter().map(|guild| {
                let summary = cache.guild_summary(guild.id);
                GuildRow {
                    id: guild.id.to_string(),
                    name: guild.name.clone(),
                    unread: summary.unread_channels,
                    mentions: summary.mentions,
                }
            }));

        // no guild means the dm rail is selected, and the channel list is the dms
        let channels = match guild {
            Some(guild_id) => cache
                .channels(guild_id)
                .into_iter()
                .map(|channel| channel_row(cache, channel))
                .collect(),
            None => dms.iter().map(|channel| channel_row(cache, channel)).collect(),
        };

        let inbox = inbox(cache, dms, 40);

        let messages = match channel {
            Some(channel_id) => cache
                .messages(channel_id, 200)
                .iter()
                .map(|message| message_row(message, me))
                .collect(),
            None => Vec::new(),
        };

        let members = match guild {
            Some(guild_id) => cache
                .members(guild_id)
                .into_iter()
                .map(|member| {
                    let user_id = member.user.as_ref().map(|u| u.id).unwrap_or_default();
                    MemberRow {
                        id: user_id.to_string(),
                        // role names, highest first, which is how discord shows them
                        roles: {
                            let guild = cache.guild(guild_id);
                            let mut names: Vec<(i32, String)> = member
                                .roles
                                .iter()
                                .filter_map(|id| {
                                    guild
                                        .and_then(|g| g.roles.iter().find(|role| role.id == *id))
                                        .map(|role| (role.position, role.name.clone()))
                                })
                                .collect();
                            names.sort_by(|a, b| b.0.cmp(&a.0));
                            names.into_iter().map(|(_, name)| name).collect()
                        },
                        joined: member.joined_at.as_ref().map(|at| at.chars().take(10).collect()),
                        name: member
                            .nick
                            .clone()
                            .or_else(|| member.user.as_ref().map(|u| u.display_name().to_owned()))
                            .unwrap_or_else(|| "someone".to_owned()),
                        status: cache.presence(guild_id, user_id).to_owned(),
                        role_color: member
                            .roles
                            .first()
                            .and_then(|role| cache.guild(guild_id)?.roles.iter().find(|r| r.id == *role))
                            .and_then(|role| role.rgb()),
                        bot: member.user.as_ref().and_then(|u| u.bot).unwrap_or(false),
                    }
                })
                .collect(),
            None => Vec::new(),
        };

        let typing = match channel {
            Some(channel_id) => cache
                .typing(channel_id)
                .iter()
                .map(|entry| format!("{} is typing", entry.name))
                .collect(),
            None => Vec::new(),
        };

        let (channel_name, channel_topic) = match channel.and_then(|id| cache.channel(id)) {
            Some(channel) => (channel.display_name(), channel.topic.clone()),
            None => (String::new(), None),
        };

        Snapshot {
            connection: connection_of(connection),
            me: cache.me().map(|u| u.display_name().to_owned()).unwrap_or_default(),
            guilds,
            channels,
            messages,
            pins: Vec::new(),
        gifs: Vec::new(),
            inbox,
            search_results: Vec::new(),
            members,
            typing,
            channel_name,
            channel_topic,
            latency_ms,
        }
    })
}

fn connection_of(state: &ConnectionState) -> Connection {
    match state {
        ConnectionState::Connecting => Connection::Connecting,
        ConnectionState::Ready => Connection::Ready,
        ConnectionState::Reconnecting { .. } => Connection::Reconnecting,
        ConnectionState::Offline { .. } => Connection::Offline,
        ConnectionState::AuthFailed { .. } => Connection::AuthFailed,
    }
}

fn channel_row(cache: &janem_discord::Cache, channel: &Channel) -> ChannelRow {
    ChannelRow {
        id: channel.id.to_string(),
        name: channel.display_name(),
        is_category: channel.is_category(),
        is_voice: channel.kind == janem_discord::model::CHANNEL_VOICE,
        unread: cache.is_unread(channel.id),
        mentions: cache
            .read_state(channel.id)
            .map(|state| state.mention_count)
            .unwrap_or(0),
    }
}

fn message_row(message: &Message, me: Option<UserId>) -> MessageRow {
    let hue = (message.author.id.0 % 8) as u8;
    MessageRow {
        id: message.id.to_string(),
        author: message.author.display_name().to_owned(),
        initials: message.author.initials(),
        author_hue: hue,
        time: clock(&message.timestamp),
        body: message.content.clone(),
        edited: message.is_edited(),
        mentions_me: me.is_some_and(|id| message.mentions_user(id)),
        pending: false,
        failed: false,
        reactions: message
            .reactions
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|reaction| {
                        let name = reaction
                            .emoji
                            .name
                            .clone()
                            .unwrap_or_else(|| "?".to_owned());
                        format!("{name} {}", reaction.count)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        attachment: message
            .attachments
            .first()
            .map(|attachment| attachment.filename.clone()),
        // filled once the attachment has been fetched and cached locally
        media: None,
        attachment_url: message.attachments.first().map(|a| a.url.clone()).filter(|u| !u.is_empty()),
        // a thread hangs off the message in the raw payload; a client that ignored
        // it would hide half the conversation
        thread_id: message
            .raw
            .as_ref()
            .and_then(|raw| raw.get("thread"))
            .and_then(|thread| thread.get("id"))
            .and_then(|id| id.as_str())
            .map(|id| id.to_owned()),
        attachment_is_image: message
            .attachments
            .first()
            .and_then(|a| a.content_type.as_deref())
            .is_some_and(|kind| kind.starts_with("image/")),
    }
}

/// an iso timestamp as a 12 hour clock time, in the machine's local zone
pub fn clock(timestamp: &str) -> String {
    use chrono::{DateTime, Local};
    match DateTime::parse_from_rfc3339(timestamp) {
        Ok(parsed) => parsed.with_timezone(&Local).format("%-I:%M %p").to_string().to_lowercase(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timestamp_becomes_a_lowercase_twelve_hour_clock() {
        let text = clock("2026-12-20T17:41:00+00:00");
        assert!(text.ends_with("pm") || text.ends_with("am"), "{text}");
        assert!(!text.contains('T'), "{text}");
    }

    #[test]
    fn a_broken_timestamp_is_empty_not_a_panic() {
        assert_eq!(clock("not a date"), "");
    }
}
