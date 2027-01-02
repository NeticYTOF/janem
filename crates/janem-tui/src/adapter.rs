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
    ChannelRow, Connection, EmojiRow, GuildRow, InboxRow, MemberRow, MessageRow, Snapshot,
    ThreadRow,
};

/// mentions and unread dms, newest first, for the inbox
///
/// this is the question the inbox answers: what happened that i have not read, that
/// was meant for me. it reads the cache only, so it is cheap enough to rebuild on
/// every event.
pub fn inbox(cache: &janem_discord::Cache, dms: &[Channel], limit: usize) -> Vec<InboxRow> {
    let mut rows: Vec<InboxRow> = Vec::new();

    let mut consider = |channel: &Channel, server: Option<&str>| {
        for message in cache.waiting_for_me(channel.id).take(50) {
            if rows.len() >= limit {
                return;
            }
            rows.push(InboxRow {
                guild: match server {
                    None => "dm".to_owned(),
                    Some(_) => channel.guild_id.map(|id| id.to_string()).unwrap_or_default(),
                },
                guild_name: server.unwrap_or_default().to_owned(),
                channel: channel.id.to_string(),
                channel_name: channel.display_name(),
                author: message.author.display_name().to_owned(),
                preview: line_of(cache, message).chars().take(70).collect(),
                message_id: message.id.to_string(),
                quiet: !cache.tells(message),
            });
        }
    };

    // the servers in their own order and the channels in theirs, of the few that have
    // something unread in them and something held to look through
    let order: std::collections::HashMap<GuildId, (usize, &str)> = cache
        .guilds()
        .iter()
        .enumerate()
        .map(|(at, guild)| (guild.id, (at, guild.name.as_str())))
        .collect();
    let mut waiting: Vec<(usize, &str, &Channel)> = cache
        .all_channels()
        .filter(|channel| !channel.is_category() && cache.is_unread(channel.id))
        .filter(|channel| cache.newest(channel.id).next().is_some())
        .filter_map(|channel| {
            let (at, name) = order.get(&channel.guild_id?)?;
            Some((*at, *name, channel))
        })
        .collect();
    waiting.sort_by_key(|(at, _, channel)| (*at, channel.position.unwrap_or(0), channel.id.0));
    for (_, name, channel) in waiting {
        consider(channel, Some(name));
    }
    for channel in dms {
        consider(channel, None);
    }
    rows
}

fn emoji_row(emoji: &janem_discord::Emoji) -> Option<EmojiRow> {
    let name = emoji.name.clone().filter(|name| !name.is_empty())?;
    Some(EmojiRow { id: emoji.id?.to_string(), name, animated: emoji.animated.unwrap_or(false) })
}

/// the emoji of every server, each with the id and the name of its own, for an account that can
/// use them anywhere
pub fn far_emojis(cache: &janem_discord::Cache) -> Vec<(String, String, EmojiRow)> {
    if !cache.has_nitro() {
        return Vec::new();
    }
    let of = |guild: &janem_discord::Guild| {
        let (id, name) = (guild.id.to_string(), guild.name.clone());
        cache.usable_emojis(guild.id).filter_map(emoji_row).map(move |row| (id.clone(), name.clone(), row))
    };
    cache.guilds().iter().flat_map(of).collect()
}

/// what to bring up about a message that was just said and calls nobody by name, when everything
/// is told there
pub fn heard(cache: &janem_discord::Cache, message: &janem_discord::Message) -> Option<(String, crate::notify::Note)> {
    if cache.calls_me(message) || !cache.tells(message) {
        return None;
    }
    let place = cache.channel(message.channel_id)?.display_name();
    let title = format!("{} in #{place}", message.author.display_name());
    Some((message.channel_id.to_string(), crate::notify::Note { title, body: line_of(cache, message) }))
}

/// a message as one line, for a list or a popup: the words and not the marks, with everybody it
/// names by name, or what it carries when it has no words
pub fn line_of(cache: &janem_discord::Cache, message: &Message) -> String {
    let guild = cache.channel(message.channel_id).and_then(|channel| channel.guild_id);
    let mut names = names_in(cache, guild, &message.content);
    for user in &message.mentions {
        let name = guild.and_then(|guild| cache.member_name(guild, user.id)).unwrap_or_else(|| user.display_name().to_owned());
        names.push((format!("<@{}>", user.id), format!("@{name}")));
        names.push((format!("<@!{}>", user.id), format!("@{name}")));
    }
    let words = crate::markdown::plain_named(&with_times(&message.content), &names);
    if !words.is_empty() {
        return words;
    }
    match message.attachments.as_slice() {
        [] => {}
        [file] => return format!("sent {}", file.filename),
        files => return format!("sent {} files", files.len()),
    }
    if let Some(sticker) = message.sticker_items.first() {
        return format!("sent the sticker {}", sticker.name);
    }
    if let Some(poll) = &message.poll {
        return format!("asks: {}", poll.question.text);
    }
    let card = message.embeds.iter().find_map(|embed| embed.title.as_deref().or(embed.description.as_deref()));
    card.map(crate::markdown::plain).unwrap_or_default()
}

/// every channel there is to go to: the dms, then each server's in the order of its own list
pub fn places(cache: &CacheView, dms: &[Channel]) -> Vec<crate::app::Place> {
    cache.read(|cache| {
        let place = |guild: &str, guild_name: &str, channel: &Channel| {
            let row = channel_row(cache, channel);
            crate::app::Place {
                guild: guild.to_owned(),
                guild_name: guild_name.to_owned(),
                channel: row.id,
                name: row.name,
                voice: row.is_voice,
                unread: row.unread,
                mentions: row.mentions,
            }
        };
        let mut out: Vec<_> = dms.iter().map(|dm| place("dm", "dms", dm)).collect();
        for guild in cache.guild_summaries() {
            let id = guild.id.to_string();
            let rows = cache.channels(guild.id);
            let rows = rows.into_iter().filter(|channel| !channel.is_category() && !matches!(channel.kind, 10..=12));
            out.extend(rows.map(|channel| place(&id, &guild.name, channel)));
        }
        out
    })
}

/// build the whole snapshot for one guild and one channel
///
/// `people` is the guild's members when they are known already and nothing about them has
/// changed, which in a big server is most of the work
pub fn snapshot(
    cache: &CacheView,
    dms: &[Channel],
    threads: &[Channel],
    guild: Option<GuildId>,
    channel: Option<ChannelId>,
    connection: &ConnectionState,
    latency_ms: Option<u128>,
    people: Option<Vec<MemberRow>>,
) -> Snapshot {
    cache.read(|cache| {
        let me = cache.me().map(|user| user.id);

        let mut guilds: Vec<GuildRow> = vec![GuildRow {
            id: "dm".to_owned(),
            name: "dms".to_owned(),
            // a dm has no server row of its own to count it, so the count is made here:
            // without this, a dm arriving is invisible on the rail and the only way to
            // find it is to open the list
            unread: dms
                .iter()
                .filter(|channel| cache.is_unread(channel.id))
                .count() as u32,
            mentions: 0,
        }];
        guilds.extend(cache.guild_summaries().into_iter().map(|summary| GuildRow {
            id: summary.id.to_string(),
            name: summary.name,
            unread: summary.unread_channels,
            mentions: summary.mentions,
        }));

        // no guild means the dm rail is selected, and the channel list is the dms
        let mut channels: Vec<ChannelRow> = match guild {
            Some(guild_id) => cache
                .channels(guild_id)
                .into_iter()
                // a thread has a list of its own
                .filter(|channel| !matches!(channel.kind, 10..=12))
                .map(|channel| channel_row(cache, channel))
                .collect(),
            None => dms.iter().map(|channel| channel_row(cache, channel)).collect(),
        };

        // a channel this account may not view is listed as shut rather than left out: leaving
        // it out says the room is not there, and somebody then hunts for a room that is right there
        if let Some(guild_id) = guild {
            let shut = cache
                .closed_channels(guild_id)
                .into_iter()
                .filter(|channel| !matches!(channel.kind, 10..=12))
                .map(|channel| channel_row(cache, channel));
            channels.extend(shut);
        }

        // the emoji of the server being read, so a picker can offer what people here
        // actually use rather than only the unicode table
        let emojis: Vec<EmojiRow> =
            guild.map(|guild| cache.usable_emojis(guild).filter_map(emoji_row).collect()).unwrap_or_default();

        let inbox = inbox(cache, dms, 40);

        // looked up once, because it is asked of every message
        let unheard: std::collections::HashMap<UserId, &str> = cache
            .relationships()
            .iter()
            .filter(|row| row.is_unheard())
            .map(|row| (row.id, if row.is_blocked() { "blocked" } else { "ignored" }))
            .collect();
        let messages = match channel {
            Some(channel_id) => cache
                .conversation(channel_id)
                .map(|message| {
                    let mut row = message_row(message, me);
                    if let Some(why) = unheard.get(&message.author.id) {
                        fold_away(&mut row, why);
                        return row;
                    }
                    let places = names_in(cache, guild, &row.body);
                    row.names.extend(places);
                    if let Some(guild) = guild {
                        name_people(cache, guild, message, &mut row);
                    }
                    row
                })
                .collect(),
            None => Vec::new(),
        };

        let known = people.is_some();
        let members = match guild {
            _ if known => people.unwrap_or_default(),
            Some(guild_id) => {
                // each role is looked up for everybody who has it, so they are found by id
                let roles: std::collections::HashMap<_, _> = cache
                    .guild(guild_id)
                    .map(|guild| guild.roles.iter().map(|role| (role.id, role)).collect())
                    .unwrap_or_default();
                cache
                    .members(guild_id)
                    .into_iter()
                    .map(|member| {
                        let user_id = member.user.as_ref().map(|u| u.id).unwrap_or_default();
                        // highest first, which is how discord shows them
                        let mut has: Vec<_> =
                            member.roles.iter().filter_map(|id| roles.get(id).copied()).collect();
                        has.sort_by_key(|role| std::cmp::Reverse(role.position));
                        // the highest one that has a colour gives it, which is not always the highest
                        let role_color = has.iter().find_map(|role| role.rgb());
                        MemberRow {
                            id: user_id.to_string(),
                            role_position: has.first().map_or(0, |role| role.position),
                            roles: has.into_iter().map(|role| role.name.clone()).collect(),
                            joined: member
                                .joined_at
                                .as_ref()
                                .map(|at| at.chars().take(10).collect()),
                            name: member
                                .nick
                                .clone()
                                .or_else(|| member.user.as_ref().map(|u| u.display_name().to_owned()))
                                .unwrap_or_else(|| "someone".to_owned()),
                            username: member.user.as_ref().map(|u| u.username.clone()).unwrap_or_default(),
                            nick: member.nick.clone(),
                            avatar: member.user.as_ref().and_then(|u| u.avatar.clone()),
                            status: cache.presence(guild_id, user_id).to_owned(),
                            role_color,
                            bot: member.user.as_ref().and_then(|u| u.bot).unwrap_or(false),
                            doing: cache.doing(user_id).unwrap_or_default().to_owned(),
                        }
                    })
                    .collect()
            }
            None => Vec::new(),
        };

        // who is sitting in voice, channel by channel, so the list can say it for the
        // channels that are not the one being listened to
        let voice_rooms = match guild {
            Some(guild_id) => cache
                .voice_rooms(guild_id)
                .into_iter()
                .map(|(channel, people)| {
                    let people = people
                        .into_iter()
                        .map(|person| crate::app::VoiceElsewhere {
                            name: match person.name {
                                name if name.is_empty() => person.user.to_string(),
                                name => name,
                            },
                            muted: person.muted,
                            deaf: person.deaf,
                            stream: person.stream,
                            video: person.video,
                        })
                        .collect();
                    (channel.to_string(), people)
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
            // a conversation with one person has no subject, and what they are doing is the nearest
            Some(Channel { kind: 1, recipients: Some(people), .. }) if people.len() == 1 => {
                let doing = cache.doing(people[0].id).map(|lines| lines.replace('\n', ", "));
                (people[0].display_name().to_owned(), doing)
            }
            Some(channel) => (channel.display_name(), channel.topic.clone()),
            None => (String::new(), None),
        };

        Snapshot {
            onboarding: guild
                .and_then(|guild| cache.onboarding(guild))
                .map(<[_]>::to_vec)
                .unwrap_or_default(),
            onboarding_owed: guild.is_some_and(|guild| cache.owes_onboarding(guild)),
            connection: connection_of(connection),
            me: cache.me().map(|u| u.display_name().to_owned()).unwrap_or_default(),
            me_id: me.map(|id| id.to_string()).unwrap_or_default(),
            guilds,
            channels,
            messages,
            gaps: channel.map(|id| cache.gaps(id)).into_iter().flatten().map(|id| id.to_string()).collect(),
            limits: channel.map(|id| cache.limits(id)).unwrap_or_default(),
            pins: Vec::new(),
        stickers: Vec::new(),
        gifs: Vec::new(),
        gif_categories: Vec::new(),
        commands: Vec::new(),
        posts: Vec::new(),
        // a thread hangs off a channel, and the header says which one
        thread_parent: channel
            .and_then(|id| cache.channel(id))
            .and_then(|thread| thread.parent_id)
            .and_then(|id| cache.channel(id))
            .map(|parent| (parent.id.to_string(), parent.display_name())),
        // the dms, kept whether or not the rail is on them: a list that offers every
        // place to go has to be able to offer a dm while a server is being read
        dms: dms.iter().map(|channel| channel_row(cache, channel)).collect(),
        // the threads of the server being read: a thread that belongs to another server
        // is not this list's business, and the row says which channel it hangs off
        threads: threads
            .iter()
            .filter(|thread| thread.guild_id == guild)
            .map(|thread| ThreadRow {
                id: thread.id.to_string(),
                name: thread.display_name(),
                parent: thread
                    .parent_id
                    .and_then(|id| cache.channel(id))
                    .and_then(|channel| channel.name.clone())
                    .unwrap_or_default(),
                parent_id: thread.parent_id.map(|id| id.to_string()).unwrap_or_default(),
                unread: cache.is_unread(thread.id),
                messages: thread.message_count,
                people: thread.member_count,
                // the reactions on that same message: the row already reads it for what it
                // said, so what people made of it comes from the same place
                reactions: thread
                    .last_message_id
                    .and_then(|id| cache.message(thread.id, id))
                    .and_then(|message| message.reactions.as_ref())
                    .map(|reactions| reactions.iter().map(|one| one.count).sum())
                    .unwrap_or(0),
                // a post carries the ids of its forum's tags, and the row says the names
                tags: thread
                    .parent_id
                    .and_then(|id| cache.channel(id))
                    .map(|forum| {
                        thread
                            .applied_tags
                            .iter()
                            .filter_map(|tag| forum.available_tags.iter().find(|known| &known.id == tag))
                            .map(|known| known.name.clone())
                            .collect()
                    })
                    .unwrap_or_default(),
                // the newest message in the thread, which is what the browser sorts by.
                // a thread with no message yet has nothing to sort on
                last: thread
                    .last_message_id
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                // the whole of it: the row fits what it has room for, and a card cut here
                // is a card that cannot show more of the words however wide it is
                last_words: thread
                    .last_message_id
                    .and_then(|id| cache.message(thread.id, id))
                    .map(|message| message.content.trim().to_owned())
                    .unwrap_or_default(),
            })
            .collect(),
            inbox,
            search_results: Vec::new(),
            members: {
                let mut members = members;
                if !known {
                    crate::app::group_members(&mut members);
                }
                members
            },
            // a conversation has no list of people beside it, and they can be called by name
            party: channel
                .filter(|_| guild.is_none())
                .and_then(|id| cache.channel(id))
                .and_then(|channel| channel.recipients.as_ref())
                .into_iter()
                .flatten()
                .map(|user| MemberRow {
                    id: user.id.to_string(),
                    roles: Vec::new(),
                    joined: None,
                    name: user.display_name().to_owned(),
                    username: user.username.clone(),
                    nick: None,
                    avatar: user.avatar.clone(),
                    status: cache.around(user.id).unwrap_or("offline").to_owned(),
                    role_color: None,
                    role_position: 0,
                    bot: user.bot.unwrap_or(false),
                    doing: cache.doing(user.id).unwrap_or_default().to_owned(),
                })
                .collect(),
            member_count: guild
                .and_then(|id| cache.guild(id))
                .and_then(|guild| guild.member_count)
                .unwrap_or(0),
            voice_rooms,
            relations: cache.relationships().iter().map(|row| (row.id.0, (row.kind, row.user_ignored))).collect(),
            calls: cache.calls().map(|channel| channel.to_string()).collect(),
            typing,
            channel_name,
            channel_topic,
            new_pins: channel.is_some_and(|id| cache.has_new_pins(id)),
            latency_ms,
            emojis,
            roles: guild
                .and_then(|id| cache.guild(id))
                .map(|guild| {
                    // the one everybody has carries the server's own id, and is @everyone
                    let named = guild.roles.iter().filter(|role| role.id.0 != guild.id.0);
                    let row = |role: &janem_discord::Role| crate::app::RoleRow {
                        id: role.id.to_string(),
                        name: role.name.clone(),
                        mentionable: role.mentionable,
                    };
                    named.map(row).collect()
                })
                .unwrap_or_default(),
        }
    })
}

pub fn connection_of(state: &ConnectionState) -> Connection {
    match state {
        ConnectionState::Connecting => Connection::Connecting,
        ConnectionState::Ready => Connection::Ready,
        ConnectionState::Reconnecting { resumable } => {
            Connection::Reconnecting { resumable: *resumable }
        }
        ConnectionState::Offline { reason } => Connection::Offline {
            reason: reason.clone(),
        },
        ConnectionState::AuthFailed { reason } => Connection::AuthFailed { reason: reason.clone() },
    }
}

fn channel_row(cache: &janem_discord::Cache, channel: &Channel) -> ChannelRow {
    // a group is not around or away, only a person is
    let person = match channel.recipients.as_deref() {
        Some([person]) if channel.kind == 1 => Some(person.id),
        _ => None,
    };
    ChannelRow {
        closed: cache.closed(channel.id),
        id: channel.id.to_string(),
        name: channel.display_name(),
        is_category: channel.is_category(),
        is_voice: channel.is_spoken(),
        is_forum: channel.is_forum(),
        // an announcement channel is one the server posts in, not one people talk in
        is_news: channel.kind == 5,
        is_stage: channel.kind == 13,
        // a group dm is one with more than one person in it, and its name is the people
        is_group: channel.kind == 3 || channel.recipients.as_ref().is_some_and(|people| people.len() > 1),
        unread: cache.is_unread(channel.id),
        slow_mode: channel.rate_limit_per_user.unwrap_or(0) as u64,
        around: person.and_then(|person| cache.around(person)),
        mentions: cache
            .read_state(channel.id)
            .map(|state| state.mention_count)
            .unwrap_or(0),
    }
}

/// what people are called in the server a message is in, which is what the list beside it says
fn name_people(cache: &janem_discord::Cache, guild: GuildId, message: &Message, row: &mut MessageRow) {
    if let Some(name) = cache.member_name(guild, message.author.id) {
        row.author = name;
    }
    if let (Some(to), Some(answered)) = (&mut row.reply_to, &message.referenced_message)
        && let Some(name) = cache.member_name(guild, answered.author.id)
    {
        to.1 = name;
    }
    for user in &message.mentions {
        if let Some(name) = cache.member_name(guild, user.id) {
            let codes = [format!("<@{}>", user.id), format!("<@!{}>", user.id)];
            for (_, said) in row.names.iter_mut().filter(|(code, _)| codes.contains(code)) {
                *said = format!("@{name}");
            }
        }
    }
    // everybody and a role this account has are ways of being named as well
    row.mentions_me |= cache.calls_me(message);
}

/// the channels and the roles a message names, by the names they have here
pub fn names_in(cache: &janem_discord::Cache, guild: Option<GuildId>, text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for part in text.split('<').skip(1) {
        let Some(code) = part.split_once('>').map(|(code, _)| code) else { continue };
        let name = if let Some(id) = code.strip_prefix("@&").and_then(|id| id.parse().ok()) {
            guild
                .and_then(|guild| cache.guild(guild))
                .and_then(|guild| guild.roles.iter().find(|role| role.id == janem_discord::RoleId(id)))
                .map(|role| format!("@{}", role.name))
        } else if let Some(id) = code.strip_prefix('#').and_then(|id| id.parse().ok()) {
            cache.channel(ChannelId(id)).and_then(|channel| channel.name.as_ref()).map(|name| format!("#{name}"))
        } else {
            None
        };
        if let Some(name) = name {
            found.push((format!("<{code}>"), name));
        }
    }
    found
}

/// leave of a message only that it was said, by somebody whose words are not wanted
fn fold_away(row: &mut MessageRow, why: &str) {
    row.body = format!("*said by somebody you {why}*");
    (row.written, row.thread_id) = (None, None);
    (row.edited, row.mentions_me, row.attachment_is_image) = (false, false, false);
    row.names.clear();
    row.reactions.clear();
    row.reacted.clear();
    row.reaction_ids.clear();
    row.reactions_mine.clear();
    row.attachments.clear();
    row.attachment_urls.clear();
    row.poll_answers.clear();
    row.extras.clear();
}

fn message_row(message: &Message, me: Option<UserId>) -> MessageRow {
    let hue = (message.author.id.0 % 8) as u8;
    let extras = extras(message);
    let mut body = with_times(&message.content);
    // discord makes new kinds of message faster than anybody can follow, and one of those is
    // said to be there rather than drawn as somebody saying nothing
    if body.is_empty() && extras.is_empty() && message.attachments.is_empty() && message.embeds.is_empty() && message.poll.is_none() {
        body = "*something janem cannot show*".to_owned();
    }
    MessageRow {
        face: message.author.avatar.as_ref().map(|face| format!("{}/{face}", message.author.id)),
        names: message
            .mentions
            .iter()
            .flat_map(|user| {
                let name = format!("@{}", user.display_name());
                [(format!("<@{}>", user.id), name.clone()), (format!("<@!{}>", user.id), name)]
            })
            .collect(),
        reaction_ids: message
            .reactions
            .iter()
            .flatten()
            .map(|reaction| reaction.emoji.id.map(|id| id.to_string()))
            .collect(),
        reactions_mine: message.reactions.iter().flatten().map(|reaction| reaction.me).collect(),
        id: message.id.to_string(),
        author: message.author.display_name().to_owned(),
        // what a webhook sends has an id that is nobody's
        author_id: if message.is_from_nobody() { String::new() } else { message.author.id.to_string() },
        initials: message.author.initials(),
        author_hue: hue,
        mine: me == Some(message.author.id),
        time: clock(&message.timestamp),
        at: message.at(),
        // the reply target travels with the message, so the list can say who it answers
        // and the keys can go there without asking discord again
        reply_to: message
            .referenced_message
            .as_ref()
            .map(|answered| (answered.id.to_string(), answered.author.display_name().to_owned())),
        body,
        can_edit: message.is_written(),
        written: message.content.contains("<t:").then(|| message.content.clone()),
        edited: message.is_edited(),
        pinned: message.pinned == Some(true),
        mentions_me: me.is_some_and(|id| message.mentions_user(id)),
        pending: false,
        failed: false,
        reacted: message
            .reactions
            .iter()
            .flatten()
            .map(|reaction| {
                let name = reaction.emoji.name.clone().unwrap_or_default();
                let shown = if reaction.emoji.id.is_some() { format!(":{name}:") } else { name };
                (shown, reaction.emoji.reaction_text())
            })
            .collect(),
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
        extras,
        // every file, each with its size, because a file's size is the thing a person
        // wants before deciding whether to download it
        attachments: message
            .attachments
            .iter()
            .map(|attachment| match human_size(attachment.size) {
                Some(size) => format!("{} ({size})", attachment.filename),
                None => attachment.filename.clone(),
            })
            .collect(),
        // filled once the attachments have been fetched and cached locally
        medias: Vec::new(),
        // a sticker is drawn the same way an image attachment is: the png comes off
        // discord's sticker route. a lottie sticker has no still picture to fetch, so
        // it keeps its name line and nothing pretends otherwise.
        attachment_urls: message
            .attachments
            .iter()
            .map(|attachment| attachment.url.clone())
            .filter(|url| !url.is_empty())
            .chain(sticker_url(message))
            .chain(message.embeds.iter().filter_map(embed_picture))
            .collect(),
        // a thread hangs off the message in the raw payload; a client that ignored
        // it would hide half the conversation
        thread_id: message
            .thread
            .as_ref()
            .and_then(|thread| thread.get("id"))
            .and_then(|id| id.as_str())
            .map(|id| id.to_owned()),
        attachment_is_image: message.attachments.iter().any(|file| {
            file.content_type.as_deref().is_some_and(|kind| kind.starts_with("image/")) || is_picture(&file.url)
        }) || sticker_url(message).is_some()
            || message.embeds.iter().any(|embed| embed_picture(embed).is_some()),
        // the answers a poll offers, by id, so a number key can vote for one
        poll_answers: message
            .poll
            .as_ref()
            .filter(|poll| !poll_over(poll))
            .map(|poll| {
                poll.answers
                    .iter()
                    .map(|answer| (answer.answer_id, poll_answer(answer)))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// whether what is at an address can be drawn here, going by how the address ends
pub(crate) fn is_picture(url: &str) -> bool {
    let (path, asked) = url.split_once('?').unwrap_or((url, ""));
    let path = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|end| path.ends_with(end))
        || asked.split('&').any(|part| part == "format=png")
}

/// the picture a card or a link carries, from discord's own copy of it: whoever runs the page
/// it is on is not told who is looking
fn embed_picture(embed: &janem_discord::model::Embed) -> Option<String> {
    let still = matches!(embed.kind.as_deref(), Some("image" | "gifv" | "video"));
    // a small picture beside a link is a badge, and is not worth ten rows
    let big = |about: &&serde_json::Value| {
        still || about.get("width").and_then(|wide| wide.as_u64()).is_some_and(|wide| wide >= 300)
    };
    let about = embed.image.as_ref().or(embed.thumbnail.as_ref().filter(big))?;
    let url = about.get("proxy_url")?.as_str()?;
    let join = if url.contains('?') { '&' } else { '?' };
    Some(format!("{url}{join}format=png"))
}

/// where a sticker's still picture lives, when it has one
///
/// discord numbers sticker formats: 1 is png, 2 is animated png, 3 is lottie and 4 is
/// gif. a terminal can show the first two, so those are fetched and the others are not.
fn sticker_url(message: &Message) -> Option<String> {
    message
        .sticker_items
        .iter()
        .find(|sticker| sticker.format_type == 1 || sticker.format_type == 2)
        .map(|sticker| format!("https://media.discordapp.net/stickers/{}.png?size=160", sticker.id))
}

/// the lines an embed, a sticker or a poll adds under a message
///
/// discord carries all three beside the content, so a client that reads only the
/// content shows a blank message where a bot posted a card. these are the shapes a
/// terminal can show honestly in a few lines: an embed's author, title, description
/// and fields, a sticker's name, a poll's question and its counts. what a bot says is its card, so
/// there is room for one; the page behind a link is only pointed at, so a preview can never push
/// a conversation off the screen.
fn extras(message: &Message) -> Vec<String> {
    const BAR: char = '\u{258e}';
    let mut lines: Vec<String> = Vec::new();

    for embed in &message.embeds {
        // a bot's own card, and not what discord made of a link
        let own = embed.kind.as_deref().is_none_or(|kind| kind == "rich");
        let most = if own { 24 } else { 8 };
        // the marks in a card are not drawn, and neither are the codes for people and times
        let said = |text: &str| crate::markdown::card_lines(&with_times(text));
        let mut card: Vec<String> = Vec::new();
        let author = embed.author.as_ref().and_then(|author| author.get("name")?.as_str());
        card.extend(author.map(str::to_owned));
        card.extend(embed.title.as_deref().map(|title| said(title).join(" ")));
        if let Some(description) = &embed.description {
            let words = said(description);
            if own {
                card.extend(words.iter().map(|line| shorten(line, 600)));
            } else {
                card.push(shorten(&words.join(" "), 160));
            }
        }
        for field in &embed.fields {
            let value = said(&field.value).join(" ");
            card.push(format!("{}: {}", said(&field.name).join(" "), shorten(&value, if own { 300 } else { 60 })));
        }
        let footer = embed.footer.as_ref().and_then(|footer| footer.get("text")?.as_str());
        card.extend(footer.filter(|_| own).map(|footer| shorten(footer, 160)));
        if embed.title.is_none() && embed.description.is_none() {
            card.extend(embed.url.clone());
        }
        card.retain(|line| !line.trim().is_empty());
        if card.len() > most {
            // the card keeps one of its rows for the ellipsis, and a budget of no rows at all
            // keeps none rather than subtracting below zero
            card.truncate(most.saturating_sub(1));
            if most > 0 {
                card.push("\u{2026}".to_owned());
            }
        }
        // several cards on one message share the room, and the first has the most to say
        let room = 32usize.saturating_sub(lines.len());
        lines.extend(card.into_iter().take(room).map(|line| format!("{BAR} {line}")));
    }
    let mut push = |line: String| lines.push(line);

    for sticker in &message.sticker_items {
        if !sticker.name.is_empty() {
            push(format!("sticker: {}", sticker.name));
        }
    }

    if let Some(poll) = &message.poll {
        let question = if poll.question.text.is_empty() {
            "a poll"
        } else {
            poll.question.text.as_str()
        };
        push(format!("poll: {question}"));
        // how many votes there are in all, so each answer can show its share rather
        // than only its count
        let total: f64 = poll
            .results
            .as_ref()
            .map(|results| {
                results
                    .answer_counts
                    .iter()
                    .map(|count| count.count as f64)
                    .sum()
            })
            .unwrap_or(0.0);
        // the answers are numbered, because a number is what votes for one
        for (index, answer) in poll.answers.iter().enumerate() {
            let text = poll_answer(answer);
            let count = poll.results.as_ref().and_then(|results| {
                results
                    .answer_counts
                    .iter()
                    .find(|count| count.id == answer.answer_id)
            });
            match count {
                Some(count) if count.me_voted => push(format!(
                    "  {}. {text}  {}  {} - your vote",
                    index + 1,
                    count.count,
                    poll_bar(count.count as f64, total)
                )),
                Some(count) => push(format!(
                    "  {}. {text}  {}  {}",
                    index + 1,
                    count.count,
                    poll_bar(count.count as f64, total)
                )),
                None => push(format!("  {}. {text}", index + 1)),
            }
        }
        match poll.answers.len() {
            0 => {}
            _ if poll_over(poll) => push("  the poll is over".to_owned()),
            // there are never more than ten
            10.. => push("  press 1-9, or 0 for the tenth, to vote".to_owned()),
            many => push(format!("  press 1-{many} to vote")),
        }
    }

    lines
}

/// one answer of a poll in words, with the emoji in front of it. it can be only that
fn poll_answer(answer: &janem_discord::model::PollAnswer) -> String {
    let media = &answer.poll_media;
    let emoji = media.emoji.as_ref().and_then(|emoji| {
        let name = emoji.name.as_ref().filter(|name| !name.is_empty())?;
        Some(if emoji.id.is_some() { format!(":{name}:") } else { name.clone() })
    });
    match (emoji, media.text.as_str()) {
        (Some(emoji), "") => emoji,
        (Some(emoji), text) => format!("{emoji} {text}"),
        (None, "") => "an answer".to_owned(),
        (None, text) => text.to_owned(),
    }
}

/// whether nobody can vote in it any more
fn poll_over(poll: &janem_discord::model::Poll) -> bool {
    let ends = poll.expiry.as_deref().and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok());
    poll.results.as_ref().is_some_and(|results| results.is_finalized) || ends.is_some_and(|at| at <= chrono::Local::now())
}

/// a small bar and a share, so a poll answer reads as a result and not only a count
fn poll_bar(count: f64, total: f64) -> String {
    if total <= 0.0 {
        return String::new();
    }
    let share = (count / total).clamp(0.0, 1.0);
    let filled = (share * 8.0).round() as usize;
    let mut out = String::new();
    for cell in 0..8 {
        out.push(if cell < filled { '\u{2588}' } else { '\u{2591}' });
    }
    out.push_str(&format!(" {:>3}%", (share * 100.0).round() as i64));
    out
}

/// one string on one line, cut with an ellipsis at `max`
fn shorten(text: &str, max: usize) -> String {
    let flat = text.replace(['\r', '\n'], " ");
    // where the cut falls is counted once, not once per character: this runs for every row of
    // every message on every frame, and counting the output again each time is the square of the
    // message's length - a long post was thousands of times more work than a short one
    match flat.char_indices().nth(max) {
        Some((at, _)) => {
            let mut out = String::with_capacity(at + 3);
            out.push_str(&flat[..at]);
            out.push('\u{2026}');
            out
        }
        None => flat,
    }
}

/// an iso timestamp as a 12 hour clock time, in the machine's local zone
/// a size in bytes, said the way a person says it: 9 bytes, 812 KB, 1.4 MB
///
/// rounded rather than exact, because nobody reads a byte count to decide anything, and
/// a whole number of bytes is only worth saying while it is small enough to count
pub fn human_size(bytes: u64) -> Option<String> {
    Some(match bytes {
        0 => return None,
        _ if bytes < 1000 => format!("{bytes} bytes"),
        _ if bytes < 1000 * 1000 => format!("{} KB", (bytes + 500) / 1000),
        _ if bytes < 1000 * 1000 * 1000 => {
            format!("{:.1} MB", bytes as f64 / (1000.0 * 1000.0))
        }
        _ => format!("{:.1} GB", bytes as f64 / (1000.0 * 1000.0 * 1000.0)),
    })
}

#[cfg(test)]
mod shorten_tests {
    use super::shorten;

    #[test]
    fn a_line_is_cut_at_the_same_place_however_long_it_is() {
        assert_eq!(shorten("abcdef", 3), "abc\u{2026}");
        assert_eq!(shorten("abc", 3), "abc", "a line that fits is left alone");
        assert_eq!(shorten("ab\ncd", 10), "ab cd", "a newline becomes a space");
        assert_eq!(shorten("ab\r\ncd", 10), "ab  cd", "and a carriage return with it");
        // the same answer for a body a hundred thousand characters long, which is the one that
        // used to be counted out again for every character
        assert_eq!(shorten(&"x".repeat(100_000), 5), "xxxxx\u{2026}");
        assert_eq!(shorten("", 5), "");
    }
}

#[cfg(test)]
mod size_tests {
    use super::human_size;

    #[test]
    fn a_size_is_said_the_way_a_person_says_it() {
        assert_eq!(human_size(9).as_deref(), Some("9 bytes"));
        assert_eq!(human_size(812_000).as_deref(), Some("812 KB"));
        assert_eq!(human_size(1_400_000).as_deref(), Some("1.4 MB"));
        assert_eq!(human_size(2_500_000_000).as_deref(), Some("2.5 GB"));
        // a file of no size has no size worth saying
        assert_eq!(human_size(0), None);
    }
}

/// `<t:1700000000:R>` is how discord writes a moment so each reader sees their own clock
fn with_times(content: &str) -> String {
    use chrono::{Local, TimeZone};
    let mut out = String::new();
    let mut rest = content;
    while let Some(at) = rest.find("<t:") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let said = from.find('>').and_then(|end| {
            let mut parts = from[3..end].split(':');
            // the hour the clocks go back has two of every minute, and `single` gives up on both of
    // them: a message from that hour would have no time on it at all
    let when = Local.timestamp_opt(parts.next()?.parse().ok()?, 0).earliest()?;
            let (day, seconds) = match parts.next() {
                Some("t") => ("", false),
                Some("T") => ("", true),
                Some("d") => return Some((when.format("%-d/%-m/%Y").to_string(), end)),
                Some("D") => return Some((when.format("%-d %B %Y").to_string(), end)),
                Some("s") => ("%-d/%-m/%Y ", false),
                Some("S") => ("%-d/%-m/%Y ", true),
                Some("F") => ("%A %-d %B %Y ", false),
                Some("R") => return Some((ago(when.timestamp() - Local::now().timestamp()), end)),
                _ => ("%-d %B %Y ", false),
            };
            let time = match (HOURS24.load(std::sync::atomic::Ordering::Relaxed), seconds) {
                (true, false) => "%H:%M",
                (true, true) => "%H:%M:%S",
                (false, false) => "%-I:%M %p",
                (false, true) => "%-I:%M:%S %p",
            };
            Some((when.format(&format!("{day}{time}")).to_string(), end))
        });
        match said {
            Some((words, end)) => {
                out.push_str(&words);
                rest = &from[end + 1..];
            }
            None => {
                out.push_str("<t:");
                rest = &from[3..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// how far off a moment is, `seconds` from now
fn ago(seconds: i64) -> String {
    let far = seconds.unsigned_abs();
    let (count, unit) = match far {
        0..60 => (far, "second"),
        60..3600 => (far / 60, "minute"),
        3600..86_400 => (far / 3600, "hour"),
        86_400..2_592_000 => (far / 86_400, "day"),
        2_592_000..31_536_000 => (far / 2_592_000, "month"),
        _ => (far / 31_536_000, "year"),
    };
    let unit = if count == 1 { unit.to_owned() } else { format!("{unit}s") };
    if seconds > 0 { format!("in {count} {unit}") } else { format!("{count} {unit} ago") }
}

static HOURS24: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// how times are written from here on
pub fn use_24_hours(on: bool) {
    HOURS24.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// the shape a clock takes, given the setting. it is a function of its own so it can be
/// tested without the process-wide flag the running client sets
fn form(hours24: bool) -> &'static str {
    if hours24 { "%H:%M" } else { "%-I:%M %p" }
}

pub fn clock(timestamp: &str) -> String {
    use chrono::{DateTime, Local};
    match DateTime::parse_from_rfc3339(timestamp) {
        Ok(parsed) => {
            let form = form(HOURS24.load(std::sync::atomic::Ordering::Relaxed));
            parsed.with_timezone(&Local).format(form).to_string().to_lowercase()
        }
        Err(_) => String::new(),
    }
}


#[cfg(test)]
mod extras_tests {
    use super::*;
    use serde_json::json;

    fn parse(raw: serde_json::Value) -> Message {
        serde_json::from_value(raw).expect("a message")
    }

    #[test]
    fn a_moment_reads_as_a_time_and_a_broken_one_is_left_alone() {
        assert!(with_times("at <t:1700000000:D>.").starts_with("at 1"), "{}", with_times("at <t:1700000000:D>."));
        assert!(with_times("<t:1700000000:R>").ends_with(" ago"));
        assert_eq!(with_times("<t:soon> and <t:"), "<t:soon> and <t:");
        assert_eq!(ago(120), "in 2 minutes");
        assert_eq!(ago(-3600), "1 hour ago");
    }

    #[test]
    fn a_moment_is_said_on_the_clock_that_was_asked_for() {
        let at = |form: &str| with_times(&format!("<t:1700000000{form}>"));
        for form in ["", ":t", ":T", ":f", ":F", ":s", ":S"] {
            assert!(at(form).ends_with('M'), "{form}: {}", at(form));
        }
        use_24_hours(true);
        let said = ["", ":t", ":T", ":f", ":F", ":s", ":S"].map(at);
        use_24_hours(false);
        for said in said {
            assert!(!said.ends_with('M'), "{said}");
        }
    }

    #[test]
    fn what_cannot_be_changed_or_shown_is_known_for_it() {
        let row = |more: serde_json::Value| {
            let mut body = json!({ "id": "1", "channel_id": "2", "author": { "id": "3", "username": "me" }, "content": "" });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            message_row(&parse(body), Some(UserId(3)))
        };
        assert!(row(json!({ "content": "hey" })).can_edit);
        assert!(row(json!({ "content": "hey", "type": 19 })).can_edit);
        assert!(!row(json!({ "content": "*joined the server*", "type": 7 })).can_edit);
        assert!(!row(json!({ "content": "*forwarded*", "flags": 1 << 14 })).can_edit);
        assert_eq!(row(json!({ "activity": { "type": 1 } })).body, "*something janem cannot show*");
        assert_eq!(row(json!({ "poll": { "question": { "text": "?" }, "answers": [] } })).body, "");
        // a webhook is nobody, and there is nobody to write to
        assert!(row(json!({ "webhook_id": "8" })).author_id.is_empty());
        assert_eq!(row(json!({ "content": "hey" })).author_id, "3");
    }

    #[test]
    fn the_inbox_leaves_out_what_was_read_and_who_was_muted() {
        let mut cache = janem_discord::Cache::new();
        let body = serde_json::json!({
            "user": { "id": "1", "username": "me" }, "guilds": [],
            "private_channels": [{ "id": "70", "type": 1, "last_message_id": "5" }],
            "read_state": { "entries": [{ "id": "70", "last_message_id": "5", "mention_count": 0 }] }
        });
        cache.apply("READY", &body).unwrap();
        for id in [4u64, 5, 6] {
            let said = serde_json::json!({ "id": id.to_string(), "channel_id": "70", "content": format!("word {id}"),
                "author": { "id": "9", "username": "somebody" }, "timestamp": "2026-12-20T17:00:00+00:00" });
            cache.apply("MESSAGE_CREATE", &said).unwrap();
        }
        let dms = [cache.channel(ChannelId(70)).unwrap().clone()];
        let said: Vec<String> = inbox(&cache, &dms, 40).into_iter().map(|row| row.preview).collect();
        assert_eq!(said, ["word 6"], "4 and 5 were read already");
        let quiet = serde_json::json!({ "guild_id": null, "channel_overrides": [{ "channel_id": "70", "muted": true }] });
        cache.apply("USER_GUILD_SETTINGS_UPDATE", &quiet).unwrap();
        assert!(inbox(&cache, &dms, 40).is_empty(), "a muted conversation does not ask to be read");
    }

    #[test]
    fn an_inbox_line_says_the_words_without_the_markers() {
        let line = |text: &str| line_of(&janem_discord::Cache::new(), &parse(json!({ "id": "1", "channel_id": "2",
            "author": { "id": "3", "username": "wren" }, "content": text })));
        let said = line("**shipped** `v2`\nand the second line too");
        assert!(!said.contains('*'), "the markers reached the inbox: {said:?}");
        assert!(!said.contains('`'), "a code marker reached the inbox: {said:?}");
        assert!(said.starts_with("shipped v2 and the second line"), "{said:?}");
    }

    #[test]
    fn a_line_about_a_message_says_who_it_names_and_what_it_carries() {
        let mut cache = janem_discord::Cache::new();
        let body = json!({
            "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home",
                "roles": [{ "id": "5", "name": "helpers" }], "channels": [{ "id": "11", "type": 0, "name": "pets" }],
                "members": [{ "user": { "id": "1", "username": "me" }, "nick": "captain", "roles": [] }] }],
        });
        cache.apply("READY", &body).unwrap();
        let line = |more: serde_json::Value| {
            let mut body = json!({ "id": "1", "channel_id": "11", "author": { "id": "9", "username": "wren" }, "content": "" });
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            line_of(&cache, &parse(body))
        };
        let named = json!({ "content": "<@1> **look** in <#11>, <@&5>", "mentions": [{ "id": "1", "username": "me" }] });
        assert_eq!(line(named), "@captain look in #pets, @helpers");
        assert_eq!(line(json!({ "attachments": [{ "id": "3", "filename": "cat.png" }] })), "sent cat.png");
        let two = json!({ "attachments": [{ "id": "3", "filename": "a.png" }, { "id": "4", "filename": "b.png" }] });
        assert_eq!(line(two), "sent 2 files");
        assert_eq!(line(json!({ "sticker_items": [{ "id": "3", "name": "hi", "format_type": 1 }] })), "sent the sticker hi");
        assert_eq!(line(json!({ "poll": { "question": { "text": "lunch?" }, "answers": [] } })), "asks: lunch?");
        assert_eq!(line(json!({ "embeds": [{ "title": "build **passed**" }] })), "build passed");
    }

    #[test]
    fn a_message_knows_its_face_and_the_names_of_who_and_where_it_says() {
        let message = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "wren", "avatar": "a_12ab" },
            "content": "<@7> see <#5>",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "mentions": [{ "id": "7", "username": "sol", "global_name": "Sol" }],
            "reactions": [
                { "count": 2, "me": false, "emoji": { "id": "44", "name": "fish" } },
                { "count": 1, "me": false, "emoji": { "id": null, "name": "ok" } }
            ]
        }));
        let row = message_row(&message, None);
        assert_eq!(row.face.as_deref(), Some("9/a_12ab"));
        assert!(row.names.contains(&("<@7>".to_owned(), "@Sol".to_owned())));
        assert_eq!(row.reaction_ids, [Some("44".to_owned()), None]);
        // the body itself keeps the codes, or changing the message would lose them
        assert_eq!(row.body, "<@7> see <#5>");
    }

    #[test]
    fn an_embed_becomes_lines_under_the_body() {
        let message = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "webhook" },
            "content": "",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "embeds": [{
                "title": "a release",
                "description": "version 0.2 is out",
                "author": { "name": "janem" },
                "fields": [{ "name": "size", "value": "3 MB" }]
            }]
        }));
        let row = message_row(&message, None);
        assert_eq!(row.extras[0], "▎ janem");
        assert!(row.extras.iter().any(|line| line.contains("a release")), "{:?}", row.extras);
        assert!(row.extras.iter().any(|line| line.contains("size: 3 MB")), "{:?}", row.extras);
    }

    #[test]
    fn a_sticker_and_a_poll_become_lines_too() {
        let message = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "aarav" },
            "content": "vote",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "sticker_items": [{ "id": "1", "name": "catjam", "format_type": 1 }],
            "poll": {
                "question": { "text": "ship it?" },
                "answers": [
                    { "answer_id": 1, "poll_media": { "text": "yes" } },
                    { "answer_id": 2, "poll_media": { "text": "no" } }
                ],
                "results": { "answer_counts": [ { "id": 1, "count": 3 }, { "id": 2, "count": 1 } ] }
            }
        }));
        let row = message_row(&message, None);
        assert!(row.extras.iter().any(|line| line.contains("sticker: catjam")), "{:?}", row.extras);
        assert!(row.extras.iter().any(|line| line.contains("poll: ship it?")), "{:?}", row.extras);
        // each answer carries its share as a bar and a percentage, so a poll reads as
        // a result rather than a pair of counts
        assert!(
            row.extras
                .iter()
                .any(|line| line.as_str() == "  1. yes  3  \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2591}\u{2591}  75%"),
            "{:?}",
            row.extras
        );
        assert!(
            row.extras
                .iter()
                .any(|line| line.as_str() == "  2. no  1  \u{2588}\u{2588}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}  25%"),
            "{:?}",
            row.extras
        );
        assert!(
            row.extras.iter().any(|line| line.as_str() == "  press 1-2 to vote"),
            "the answers say how to vote: {:?}",
            row.extras
        );
        assert_eq!(row.poll_answers, vec![(1, "yes".to_owned()), (2, "no".to_owned())]);
    }


    #[test]
    fn a_png_sticker_is_fetched_like_an_image_and_a_lottie_is_not() {
        let png = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "aarav" },
            "content": "",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "sticker_items": [{ "id": "77", "name": "catjam", "format_type": 1 }]
        }));
        let row = message_row(&png, None);
        assert!(row.attachment_is_image, "a png sticker is a picture");
        assert_eq!(
            row.attachment_urls.first().map(String::as_str),
            Some("https://media.discordapp.net/stickers/77.png?size=160")
        );

        let lottie = parse(json!({
            "id": "3", "channel_id": "2",
            "author": { "id": "9", "username": "aarav" },
            "content": "",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "sticker_items": [{ "id": "78", "name": "party", "format_type": 3 }]
        }));
        let row = message_row(&lottie, None);
        assert!(!row.attachment_is_image, "a lottie has no still picture to fetch");
        assert!(row.attachment_urls.is_empty());
        assert!(
            row.extras.iter().any(|line| line.contains("sticker: party")),
            "the name still shows: {:?}",
            row.extras
        );
    }

    #[test]
    fn a_message_with_nothing_attached_has_no_extra_lines() {
        let message = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "aarav" },
            "content": "just words",
            "timestamp": "2026-12-21T02:00:00+00:00"
        }));
        assert!(message_row(&message, None).extras.is_empty());
    }

    #[test]
    fn a_huge_embed_is_capped_so_it_cannot_take_the_screen() {
        let fields: Vec<serde_json::Value> = (0..30)
            .map(|index| json!({ "name": format!("field {index}"), "value": "x" }))
            .collect();
        let message = parse(json!({
            "id": "1", "channel_id": "2",
            "author": { "id": "9", "username": "webhook" },
            "content": "",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "embeds": [{ "title": "a long card", "fields": fields }]
        }));
        let shown = message_row(&message, None).extras;
        assert_eq!((shown.len(), shown[23].as_str()), (24, "\u{258e} \u{2026}"), "and it says there is more");
        // what discord made of a link is shorter still
        let mut preview = message;
        preview.embeds[0].kind = Some("article".to_owned());
        assert_eq!(message_row(&preview, None).extras.len(), 8);
    }

    #[test]
    fn what_a_bot_says_in_its_card_is_all_there_and_reads_as_words() {
        let message = parse(json!({
            "id": "1", "channel_id": "2", "author": { "id": "9", "username": "bot" }, "content": "",
            "timestamp": "2026-12-21T02:00:00+00:00",
            "embeds": [{ "type": "rich", "title": "**now** playing",
                "description": format!("[a song](https://a.b/c_d) for <@5>\n\n**up next**\n{}", "word ".repeat(40)),
                "fields": [{ "name": "__by__", "value": "`some_body`" }], "footer": { "text": "page 1 of 3" } }]
        }));
        let shown = message_row(&message, None).extras;
        let long = format!("▎ {}", "word ".repeat(40).trim_end());
        assert_eq!(shown, ["▎ now playing", "▎ a song for @someone", "▎ up next", &long, "▎ by: some_body", "▎ page 1 of 3"]);
    }

    #[test]
    fn every_answer_of_a_poll_is_there_until_it_is_over() {
        let poll = |more: serde_json::Value| {
            let answers: Vec<_> = (1..=10).map(|id| json!({ "answer_id": id, "poll_media": { "text": format!("n{id}") } })).collect();
            let mut poll = json!({ "question": { "text": "which" }, "answers": answers });
            poll["answers"][1]["poll_media"] = json!({ "emoji": { "id": null, "name": "🍵" } });
            poll["answers"][2]["poll_media"] = json!({ "text": "cat", "emoji": { "id": "5", "name": "meow" } });
            poll.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            message_row(&parse(json!({ "id": "1", "channel_id": "2", "author": { "id": "9", "username": "x" }, "content": "",
                "timestamp": "2026-12-21T02:00:00+00:00", "poll": poll })), None)
        };
        let open = poll(json!({ "expiry": "2999-01-01T00:00:00+00:00" }));
        assert_eq!(open.extras.len(), 12);
        assert_eq!((open.extras[2].as_str(), open.extras[3].as_str(), open.extras[10].as_str()), ("  2. 🍵", "  3. :meow: cat", "  10. n10"));
        assert!(open.extras[11].contains("0 for the tenth"));
        assert_eq!(open.poll_answers.len(), 10);
        for over in [json!({ "expiry": "2020-01-01T00:00:00+00:00" }), json!({ "results": { "is_finalized": true, "answer_counts": [] } })] {
            let over = poll(over);
            assert_eq!((over.extras[11].as_str(), over.poll_answers.len()), ("  the poll is over", 0));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_session_keeps_the_words_discord_used() {
        let state = janem_discord::ConnectionState::AuthFailed {
            reason: "closed 4004".to_owned(),
        };
        assert_eq!(
            super::connection_of(&state),
            crate::app::Connection::AuthFailed {
                reason: "closed 4004".to_owned(),
            },
            "the reason is what the sign-in screen says, so it has to survive the trip"
        );
    }

    use super::*;

    #[test]
    fn a_timestamp_becomes_a_lowercase_clock() {
        // which hours are shown is one flag for the whole process, and the other tests in
        // this binary can turn it over while this one runs, so what is asked for here is the
        // shape every clock has. the choice itself is tested below, where nothing can move
        let text = clock("2026-12-20T17:41:00+00:00");
        assert!(!text.contains('T'), "{text}");
        assert!(!text.chars().any(|c| c.is_ascii_uppercase()), "{text}");
        assert!(text.contains(':'), "{text}");
    }

    #[test]
    fn the_hour_form_follows_the_setting() {
        assert_eq!(super::form(true), "%H:%M");
        assert_eq!(super::form(false), "%-I:%M %p");
    }

    #[test]
    fn a_broken_timestamp_is_empty_not_a_panic() {
        assert_eq!(clock("not a date"), "");
    }
}
