//! The loop: raw mode, keys in, frames out.
//!
//! Key handling is a pure function ([`handle_key`]) so every binding can be tested
//! without a terminal, and the loop itself only owns the terminal: alternate
//! screen, raw mode, a tick, and a restore that runs even when a draw fails.


use crate::plain::plain;
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::keymap::Binding;
use crate::app::{App, OverlayKind, Pane, Screen};
use janem_discord::sign_in::Step;
use janem_discord::{LoginDriver, LoginEvent, LoginRequest, Secret, SignIn};

/// a running backend the interface reads from
pub struct Live {
    /// the backend's cache, for rebuilding the snapshot
    pub cache: janem_discord::CacheView,
    /// the backend's events
    pub events: tokio::sync::mpsc::Receiver<janem_discord::ClientEvent>,
    /// the connection state as last reported
    pub connection: janem_discord::ConnectionState,
    /// heartbeat round trip, when there is one
    pub latency_ms: Option<u128>,
    /// set when something arrived and the snapshot needs rebuilding
    dirty: bool,
    /// which emoji the ones of every server were listed from
    emoji_turn: Option<(u64, bool)>,
    /// set when something happened that is not in the conversation being read: somebody came
    /// online, or another channel is talking. a busy server says so hundreds of times a
    /// second and nobody can see it that fast, so those are gathered up
    stale: bool,
    /// when the snapshot was last rebuilt
    rebuilt: Option<std::time::Instant>,
    /// the server and the channel the snapshot was made for
    built: Option<(Option<janem_discord::GuildId>, Option<janem_discord::ChannelId>)>,
    /// how many events the backend has sent
    heard: u64,
    /// a page of members that was asked for is here, and is shown at once
    arrived: bool,
    /// whose members the snapshot has, which state of them, and since when
    people: Option<(janem_discord::GuildId, u64, std::time::Instant)>,
    /// attachment paths, keyed by message id
    media: std::collections::HashMap<String, Vec<String>>,
    /// the direct messages, as the backend last sent them
    dms: Vec<janem_discord::model::Channel>,
    /// the active threads of the server last asked about
    threads: Vec<janem_discord::model::Channel>,
    /// the channel the last snapshot was built for, so a page arriving for another one
    /// can be told from a list that grew under the cursor
    channel: Option<janem_discord::ChannelId>,
    /// a thread was made or archived since the list of active threads was last asked for
    threads_dirty: bool,
    /// the posts of the open forum that the cache knew of last time, so one that is deleted
    /// can be told from an old one it never knew
    posts_known: std::collections::HashSet<String>,
    /// when that list was last asked for, so a burst of thread events is one request
    threads_asked_at: Option<std::time::Instant>,
    /// somebody else pinned or unpinned a message in the channel being read
    pins_dirty: bool,
    /// when the pin list was last asked for, so a burst of pins is one request
    pins_asked_at: Option<std::time::Instant>,
}

impl Live {
    /// how often to look whether whoever was typing still is
    const TYPING: std::time::Duration = std::time::Duration::from_secs(1);
    /// how long what is not being read can wait to be shown
    const GATHER: std::time::Duration = std::time::Duration::from_millis(300);
    /// how long the people of a big server can
    const CROWD: std::time::Duration = std::time::Duration::from_secs(2);

    /// wrap the pieces a client hands out
    pub fn new(
        cache: janem_discord::CacheView,
        events: tokio::sync::mpsc::Receiver<janem_discord::ClientEvent>,
    ) -> Self {
        Self {
            cache,
            events,
            connection: janem_discord::ConnectionState::Connecting,
            latency_ms: None,
            dirty: true,
            stale: false,
            rebuilt: None,
            people: None,
            arrived: false,
            heard: 0,
            built: None,
            media: std::collections::HashMap::new(),
            dms: Vec::new(),
            threads: Vec::new(),
            channel: None,
            threads_dirty: false,
            posts_known: std::collections::HashSet::new(),
            threads_asked_at: None,
            pins_dirty: false,
            emoji_turn: None,
            pins_asked_at: None,
        }
    }

    /// whether the list of active threads is worth asking for again
    ///
    /// a thread made or archived makes the list stale, and a busy server can say so many
    /// times a minute: the cooldown turns that churn into one request rather than a
    /// stream of them, which is the difference between keeping up and being rate limited
    pub fn take_threads_refresh(&mut self) -> bool {
        if !self.threads_dirty {
            return false;
        }
        let now = std::time::Instant::now();
        if let Some(last) = self.threads_asked_at {
            if now.duration_since(last) < std::time::Duration::from_secs(30) {
                return false;
            }
        }
        self.threads_dirty = false;
        self.threads_asked_at = Some(now);
        true
    }

    /// whether the pin list is worth asking for again
    ///
    /// a pin somebody else makes arrives as an update to the message, and a burst of them
    /// is one request rather than one per pin
    pub fn take_pins_refresh(&mut self) -> bool {
        if !self.pins_dirty {
            return false;
        }
        let now = std::time::Instant::now();
        if let Some(last) = self.pins_asked_at {
            if now.duration_since(last) < std::time::Duration::from_secs(10) {
                return false;
            }
        }
        self.pins_dirty = false;
        self.pins_asked_at = Some(now);
        true
    }

    /// drain what the backend has said since the last frame
    fn pump(&mut self, app: &mut App) {
        while let Ok(event) = self.events.try_recv() {
            self.heard += 1;
            if let janem_discord::ClientEvent::MessageCreated { message, .. } = &event
                && app.heard.len() < 3
            {
                app.heard.extend(self.cache.read(|cache| crate::adapter::heard(cache, message)));
            }
            match event {
                janem_discord::ClientEvent::Connection(state) => {
                    self.connection = state;
                    self.dirty = true;
                }
                janem_discord::ClientEvent::OwnProfile { bio, pronouns } => {
                    app.me_bio = bio;
                    app.me_pronouns = pronouns;
                    self.dirty = true;
                }
                janem_discord::ClientEvent::OwnGuildProfile { guild, pronouns } => {
                    app.me_guild_pronouns = Some((guild, pronouns));
                    self.dirty = true;
                }
                janem_discord::ClientEvent::Latency(duration) => {
                    self.latency_ms = Some(duration.as_millis());
                }
                janem_discord::ClientEvent::CommandFailed { nonce, error } => {
                    // a rate limit is a wait with a number on it, so the number goes on
                    // the channel rather than only into a sentence, and the sentence
                    // stops being about a nonce, which means nothing to a person
                    if let janem_discord::Error::RateLimit { retry_after_ms, .. } = &error {
                        let seconds = retry_after_ms.div_ceil(1000);
                        // only a message that was held says anything about sending more there
                        if let Some(channel) = app.sending_to(&nonce) {
                            app.hold_channel(&channel, seconds);
                        }
                    }
                    // a refused file send puts its files back under the box, because the
                    // sentence on its own leaves walking the picker again as the only way
                    // to try once more
                    let sent = app.sending_to(&nonce).is_some();
                    let files = app.files_refused(&nonce);
                    let words = app.text_refused(&nonce);
                    let edit = app.edit_refused(&nonce);
                    let post = app.post_refused(&nonce);
                    let said = match &error {
                        janem_discord::Error::RateLimit { retry_after_ms, .. } => format!(
                            "discord {} for {}s",
                            if sent { "is holding this channel" } else { "wants no more of that" },
                            retry_after_ms.div_ceil(1000)
                        ),
                        // the transport's own words are a url and a rust error, and
                        // none of it is something a person can act on
                        janem_discord::Error::Network(_) => "the connection dropped".to_owned(),
                        other => other.message(),
                    };
                    // what became of the send goes first, because the status line is one
                    // line and it is the words or the files a person is looking for, not
                    // the reason they came back
                    let what = if words == crate::app::Refusal::Back {
                        Some("message back in the box".to_owned())
                    } else if edit == crate::app::Refusal::Back {
                        Some("the edit is back in the box".to_owned())
                    } else if files == crate::app::Refusal::Back {
                        Some("files back under the box".to_owned())
                    } else if post == crate::app::Refusal::Back {
                        Some("the post is back in the box".to_owned())
                    } else if post == crate::app::Refusal::Gone {
                        Some("the post is kept for the next one you start there".to_owned())
                    } else if words == crate::app::Refusal::Gone {
                        Some("message saved as a draft there".to_owned())
                    } else if edit == crate::app::Refusal::Gone {
                        Some("the edit is saved as a draft there".to_owned())
                    } else if files == crate::app::Refusal::Gone {
                        Some("files dropped, the channel changed".to_owned())
                    } else {
                        None
                    };
                    app.notice = Some(match what {
                        Some(what) => format!("{what} - {said}"),
                        None => said,
                    });
                }
                janem_discord::ClientEvent::CommandOk { nonce, .. } => {
                    app.files_accepted(&nonce);
                    app.text_accepted(&nonce);
                    app.edit_accepted(&nonce);
                    app.post_accepted(&nonce);
                }
                janem_discord::ClientEvent::Error(error) => {
                    app.notice = Some(error.message());
                }
                janem_discord::ClientEvent::SearchResults { messages, query, .. } => {
                    // the answer to a box that was closed, or to half of what is in it by
                    // now, is not wanted any more
                    let asked = app.overlay.as_ref().filter(|overlay| overlay.kind == OverlayKind::Search);
                    if asked.is_none_or(|overlay| overlay.query.trim() != query.trim()) {
                        continue;
                    }
                    app.snapshot.search_results = messages
                        .iter()
                        .map(|message| {
                            hit_row(
                                message.author.display_name().to_string(),
                                &crate::adapter::clock(&message.timestamp),
                                &self.cache.read(|cache| crate::adapter::line_of(cache, message)),
                                &message.id.to_string(),
                            )
                        })
                        .collect();
                    // keep what was typed, so the box does not clear under the typist
                    let query = app
                        .overlay
                        .as_ref()
                        .map(|overlay| overlay.query.clone())
                        .unwrap_or_default();
                    app.open_overlay(OverlayKind::Search);
                    if let Some(overlay) = &mut app.overlay {
                        overlay.query = query;
                    }
                }
                janem_discord::ClientEvent::GuildAcked { .. } => {
                    self.dirty = true;
                }
                janem_discord::ClientEvent::ThreadCreated { thread_id, name, .. } => {
                    app.thread_open = Some((thread_id.to_string(), name));
                    app.loaded_channel = None;
                }
                janem_discord::ClientEvent::MembersFetched { guild_id, count } => {
                    let _ = (guild_id, count);
                    self.arrived = true;
                    self.dirty = true;
                }
                janem_discord::ClientEvent::MessageUpdated { channel_id, message } => {
                    // a pin is an update to the message, so an open pin list is only as
                    // good as the last answer: ask again when the flag is on a message in
                    // the channel being read, which is the one the box can be showing
                    if message.pinned.is_some()
                        && app.reading_channel().as_deref()
                            == Some(channel_id.to_string().as_str())
                    {
                        self.pins_dirty = true;
                    }
                    if Some(channel_id) == self.channel {
                        self.dirty = true;
                    } else {
                        self.stale = true;
                    }
                }
                janem_discord::ClientEvent::PinsChanged(channel) => {
                    // only the channel it names can be the one whose pins are on screen,
                    // so a pin in somebody else's channel costs nothing
                    if app.reading_channel().as_deref() == Some(channel.to_string().as_str()) {
                        self.pins_dirty = true;
                        self.dirty = true;
                    }
                }
                janem_discord::ClientEvent::ThreadsChanged(_) => {
                    // the list is asked for again on the next tick rather than here: this
                    // only drains events, and a request is a thing the loop sends. one ask
                    // per burst, which the cooldown in take_threads_refresh is for
                    self.threads_dirty = true;
                    self.dirty = true;
                }
                janem_discord::ClientEvent::Threads { threads, .. } => {
                    // the list is replaced rather than added to: discord answers with the
                    // threads that are active now, so one that has gone quiet is gone
                    self.threads = threads;
                    self.dirty = true;
                }
                // they are in the cache by now, which is where the list is made from
                janem_discord::ClientEvent::DirectMessages { .. } => self.dirty = true,
                janem_discord::ClientEvent::VoiceSpeaking { user_ids } => {
                for row in &mut app.voice_members {
                    row.speaking = user_ids.iter().any(|id| *id == row.user_id);
                }
            }
            janem_discord::ClientEvent::WatchPaused { paused } => {
                app.watch_paused = paused;
                if let Some((_, name)) = &app.watching {
                    app.notice = Some(if paused { format!("{name} paused the share") } else { format!("{name}'s share goes on") });
                }
                self.dirty = true;
            }
            janem_discord::ClientEvent::WatchEnded { reason } => {
                app.watching = None;
                (app.preview, app.preview_big) = (None, false);
                app.notice = reason.or(app.notice.take());
                self.dirty = true;
            }
            janem_discord::ClientEvent::Share { user_id, columns, rows, blocks, watched } => {
                // there is one place to draw in, and what was asked for goes before a camera
                if watched != app.watching.is_some() {
                    continue;
                }
                // the name comes from the call roster, and a share from somebody the
                // roster does not know still draws rather than vanishing
                let name = user_id
                    .and_then(|id| {
                        app.voice_members
                            .iter()
                            .find(|row| row.user_id == id)
                            .map(|row| row.name.clone())
                    })
                    .or_else(|| app.watching.as_ref().map(|(_, name)| name.clone()))
                    .unwrap_or_else(|| "someone".to_owned());
                app.preview = Some(crate::app::Preview { name, columns, rows, blocks });
                self.dirty = true;
            }
            janem_discord::ClientEvent::VoiceMembers { channel_id, members } => {
                // a camera that was put away leaves its last picture behind otherwise
                if app.watching.is_none() && !members.iter().any(|member| member.self_video && member.user_id != app.snapshot.me_id) {
                    (app.preview, app.preview_big) = (None, false);
                }
                // somebody else can move this account, and the call is where it is now
                if app.voice.is_some() && !members.is_empty() {
                    app.voice = Some(channel_id.to_string());
                }
                let hushed = app.hushed();
                // the cursor stays on whoever it was on, or the wrong one is muted
                let on = app.voice_members.get(app.voice_index).map(|row| row.user_id.clone());
                app.voice_members = members
                    .iter()
                    .map(|member| crate::app::VoiceRow {
                        user_id: member.user_id.clone(),
                        name: if member.name.is_empty() {
                            member.user_id.clone()
                        } else {
                            member.name.clone()
                        },
                        muted: member.self_mute || member.hush.silent(),
                        deaf: member.self_deaf || member.hush.deaf,
                        hush: member.hush,
                        stream: member.self_stream,
                        video: member.self_video,
                        // what he set here stays set, even when the server speaks again
                        local_muted: app
                            .voice_members
                            .iter()
                            .find(|row| row.user_id == member.user_id)
                            .map(|row| row.local_muted)
                            .unwrap_or(false),
                        gain: app
                            .voice_members
                            .iter()
                            .find(|row| row.user_id == member.user_id)
                            .map(|row| row.gain)
                            .unwrap_or(100),
                        speaking: app
                            .voice_members
                            .iter()
                            .find(|row| row.user_id == member.user_id)
                            .map(|row| row.speaking)
                            .unwrap_or(false),
                    })
                    .collect();
                let at = app.voice_members.iter().position(|row| on.as_ref() == Some(&row.user_id));
                app.voice_index = at.unwrap_or(app.voice_index).min(app.voice_members.len().saturating_sub(1));
                // talking to nobody is the worst way to find this out
                if app.voice.is_some() && !app.voice_members.is_empty() && app.hushed() != hushed {
                    app.notice = Some(app.hushed().unwrap_or("you can be heard again").to_owned());
                }
                // the status line counts who is in the call, because a number is the
                // fastest way to know whether the call is the one you meant to join
                if app.voice.as_deref() == Some(channel_id.as_str())
                    && app.voice_state.starts_with("voice: connected")
                {
                    app.voice_state =
                        format!("voice: connected, {} in the call", app.voice_members.len());
                }
            }
            janem_discord::ClientEvent::ShareEnded { reason } => {
                app.sharing = false;
                app.camera = false;
                app.notice = Some(reason);
            }
            janem_discord::ClientEvent::Call { channel_id, ringing } => {
                let id = channel_id.to_string();
                if !ringing {
                    app.rung.remove(&id);
                } else if app.rung.insert(id) {
                    let known = |cache: &janem_discord::Cache| cache.channel(channel_id).map(|channel| channel.display_name());
                    let who = self.cache.read(known).unwrap_or_else(|| "somebody".to_owned());
                    let key = app.keymap.keys_label(Binding::Voice);
                    app.notice = Some(format!("{who} is calling, {key} on the conversation answers"));
                    app.callers.push((who, "is calling"));
                }
                self.dirty = true;
            }
            janem_discord::ClientEvent::FriendRequest { name } => {
                let key = app.keymap.keys_label(Binding::RowActions);
                app.notice = Some(format!("{name} wants to be friends: {key} on the dms row answers"));
                app.callers.push((name, "wants to be friends"));
                self.dirty = true;
            }
            janem_discord::ClientEvent::Voice { state } => {
                    // taken out of the call by somebody else. one that is only now being
                    // joined is not the one that ended
                    if state == janem_discord::VoiceState::Idle && app.voice_state != "joining voice" {
                        app.out_of_call();
                    }
                    app.voice_state = match &state {
                        janem_discord::VoiceState::Idle => "voice: not in a call".to_owned(),
                        janem_discord::VoiceState::Requesting => "voice: asking to join".to_owned(),
                        janem_discord::VoiceState::Connecting => {
                            "voice: opening the socket".to_owned()
                        }
                        janem_discord::VoiceState::Handshaking => "voice: handshaking".to_owned(),
                        janem_discord::VoiceState::Ready { sound, .. } => {
                            // whether this build can carry sound is kept for the status
                            // line's microphone slot, which is the one place that says it
                            app.voice_sound = *sound;
                            match app.voice_members.len() {
                                0 => "voice: connected".to_owned(),
                                there => format!("voice: connected, {there} in the call"),
                            }
                        }
                        janem_discord::VoiceState::Closed(reason) | janem_discord::VoiceState::Lost(reason) => format!("voice: {reason}"),
                    };
                    if let janem_discord::VoiceState::Closed(reason) = &state {
                        // the call is gone from this side too, and the status line only
                        // says anything about a call while there is one, so the reason
                        // goes to the notice or it is never read
                        app.voice_closed(reason);
                    }
                }
                janem_discord::ClientEvent::ForumPosts {
                    channel_id,
                    posts,
                    tags,
                    by_activity: _,
                    older,
                } => {
                    // somebody who has gone on since is not taken back to it
                    let here = app.selected_channel().is_some_and(|row| row.id == channel_id.to_string());
                    if !here || app.thread_open.is_some() {
                        continue;
                    }
                    self.posts_known.clear();
                    let name = app
                        .snapshot
                        .channels
                        .iter()
                        .find(|row| row.id == channel_id.to_string())
                        .map(|row| row.name.clone())
                        .unwrap_or_else(|| "forum".to_owned());
                    // the tag names live on the forum and a post only carries ids, so
                    // they are matched here once rather than looked up per row
                    app.forum_tag_list = tags
                        .iter()
                        .map(|tag| (tag.id.clone(), tag.name.clone()))
                        .collect();
                    app.forum_tags_kept = tags.iter().filter(|tag| tag.moderated).map(|tag| tag.id.clone()).collect();
                    app.snapshot.posts = posts
                        .iter()
                        .map(|post| crate::app::PostRow {
                            id: post.id.to_string(),
                            title: post.display_name(),
                            tags: post
                                .applied_tags
                                .iter()
                                .filter_map(|id| {
                                    tags.iter().find(|tag| &tag.id == id).map(|tag| tag.name.clone())
                                })
                                .collect(),
                        })
                        .collect();
                    app.all_posts = app.snapshot.posts.clone();
                    (app.older_posts, app.older_dry) = (older, (0, 0));
                    app.post_filter = None;
                    app.forum = Some((channel_id.to_string(), name));
                    app.post_index = 0;
                    app.post_tags.clear();
                    // the first post opens itself, so a forum is never an empty box
                    app.loaded_channel = None;
                }
                // it also says whether there are to be notifications
                janem_discord::ClientEvent::OwnStatus(status) => app.settings.status = status,
                janem_discord::ClientEvent::OlderPosts { channel_id, posts, older } => {
                    if app.forum.as_ref().is_none_or(|(id, _)| *id != channel_id.to_string()) {
                        continue;
                    }
                    let shown = app.snapshot.posts.len();
                    for post in posts {
                        let id = post.id.to_string();
                        if app.all_posts.iter().any(|known| known.id == id) {
                            continue;
                        }
                        let named = |id: &String| {
                            app.forum_tag_list.iter().find(|(tag, _)| tag == id).map(|(_, name)| name.clone())
                        };
                        let tags = post.applied_tags.iter().filter_map(named).collect();
                        app.all_posts.push(crate::app::PostRow { id, title: post.display_name(), tags });
                    }
                    app.sift_posts();
                    app.older_dry.1 = if app.snapshot.posts.len() > shown { 0 } else { app.older_dry.1 + 1 };
                    app.older_posts = older;
                }
                janem_discord::ClientEvent::Commands { channel_id, commands } => {
                    // only the channel being read keeps its list, so switching
                    // channels asks again rather than showing the wrong commands
                    let showing = app.selected_channel().map(|row| row.id.clone());
                    if showing.as_deref() == Some(channel_id.to_string().as_str()) {
                        app.snapshot.commands = commands.iter().map(command_row).collect();
                    }
                }
                janem_discord::ClientEvent::Choices { line, names } => take_choices(app, &line, names),
                janem_discord::ClientEvent::Stickers { stickers } => {
                    app.snapshot.stickers = stickers
                        .iter()
                        .map(|sticker| (sticker.line(), sticker.id.clone()))
                        .collect();
                    // the picker fills in place, so nobody has to press the key twice
                    if app
                        .overlay
                        .as_ref()
                        .is_some_and(|overlay| overlay.kind == OverlayKind::Stickers)
                    {
                        app.open_overlay(OverlayKind::Stickers);
                    }
                    if app.snapshot.stickers.is_empty() {
                        app.notice = Some(
                            "no stickers came back: this server has none and no packs loaded"
                                .to_owned(),
                        );
                    }
                }
                janem_discord::ClientEvent::Answer { rows } => {
                    // the scope belongs to the ask that is answering: another question's rows
                    // must not say they were found where they were not
                    app.answers_scope = app.answers_wanted.take();
                    // asked for by hand, but not worth taking the box away from somebody
                    if app.editing {
                        app.notice = Some("the answer arrived while you were typing, ask again".to_owned());
                    } else {
                        app.answers = rows;
                        // a line that goes to a message has its words as they were written
                        for row in app.answers.iter_mut().filter(|row| row.message.is_some()) {
                            let names = self.cache.read(|cache| crate::adapter::names_in(cache, row.guild, &row.text));
                            row.text = crate::markdown::plain_named(&row.text, &names);
                        }
                        app.open_overlay(OverlayKind::Answers);
                    }
                    self.dirty = true;
                }
                janem_discord::ClientEvent::MentionForgotten(id) => {
                    app.forget_mention(id);
                    self.dirty = true;
                }
                janem_discord::ClientEvent::GifCategories { categories } => {
                    // the strip is the names only: the picture beside each one is what a
                    // terminal would have to draw, and the name is what a search uses
                    app.snapshot.gif_categories =
                        categories.iter().map(|category| category.name.clone()).collect();
                    self.dirty = true;
                }
                janem_discord::ClientEvent::Gifs { gifs, .. } => {
                    if app.overlay.as_ref().is_none_or(|overlay| overlay.kind != OverlayKind::Gifs) {
                        continue;
                    }
                    app.snapshot.gifs = gifs
                        .iter()
                        .map(|gif| (gif.title.clone(), gif.url.clone(), gif.dims()))
                        .collect();
                    // the typed search stays in the box, so a second look does not
                    // mean typing it again
                    let query = app
                        .overlay
                        .as_ref()
                        .filter(|overlay| overlay.kind == OverlayKind::Gifs)
                        .map(|overlay| overlay.query.clone())
                        .unwrap_or_default();
                    let mut overlay =
                        crate::app::overlay_for(OverlayKind::Gifs, &app.snapshot, &app.keymap);
                    overlay.query = query.clone();
                    app.overlay = Some(overlay);
                    app.gif_searched = Some(query);
                }
                janem_discord::ClientEvent::Pins { channel_id, messages } => {
                    // pinning something brings the list as well, and nobody asked to see it
                    let wanted = std::mem::take(&mut app.pins_wanted);
                    let open = app.overlay.as_ref().map(|overlay| overlay.kind);
                    let here = pins_are_here(app, &channel_id.to_string());
                    if !here && !wanted {
                        continue;
                    }
                    app.snapshot.pins = messages
                        .iter()
                        .map(|message| {
                            pin_row(
                                message.author.display_name().to_string(),
                                &crate::adapter::clock(&message.timestamp),
                                &self.cache.read(|cache| crate::adapter::line_of(cache, message)),
                                &message.id.to_string(),
                            )
                        })
                        .collect();
                    // pins belong to one channel: a list that arrives after the cursor has
                    // moved on is kept, but it does not open over the channel being read,
                    // because a list of another channel's pins under this one's name is a
                    // list that lies about where it came from
                    if here && (open == Some(OverlayKind::Pins) || wanted && open.is_none()) {
                        app.open_overlay(OverlayKind::Pins);
                    } else if !here {
                        app.notice = Some(
                            "pins arrived for another channel, shift+p asks again here".to_owned(),
                        );
                    }
                }
                janem_discord::ClientEvent::PostPreview {
                    channel_id,
                    message_id,
                    url,
                    filename,
                    text,
                } => {
                    app.post_previews.insert(
                        channel_id.to_string(),
                        crate::app::PostPreview {
                            message: message_id.to_string(),
                            url,
                            path: None,
                            filename,
                            text,
                        },
                    );
                    self.dirty = true;
                }
                janem_discord::ClientEvent::AttachmentReady { message_id, url, path } => {
                    app.failed_media.remove(&url);
                    let id = message_id.to_string();
                    // a file asked for by a save is copied where a person looks rather
                    // than drawn: it is a log or a zip, not a picture
                    if let Some(at) = app.saving.iter().position(|(wanted, _)| *wanted == url) {
                        let (_, name) = app.saving.remove(at);
                        let (state, said) = save_downloaded(&path, &name);
                        if let Some(row) = app
                            .downloads
                            .iter_mut()
                            .find(|row| row.name == name && matches!(row.state, crate::app::DownloadState::Fetching { .. }))
                        {
                            row.state = state;
                        }
                        app.notice = Some(said);
                    } else {
                        // a picture fetched for a post's tile lands in the same place as
                        // one fetched for a message, and the tile reads it from there
                        for preview in app.post_previews.values_mut() {
                            if preview.message == id {
                                preview.path = Some(path.clone());
                            }
                        }
                        // pictures arrive one at a time and are asked for in the order
                        // they were posted, so appending keeps a four picture post in
                        // order
                        self.media
                            .entry(message_id.to_string())
                            .or_default()
                            .push(path);
                    }
                    self.dirty = true;
                }
                janem_discord::ClientEvent::SmallReady { url, path } => {
                    if app.sharp.borrow_mut().came(url, path) {
                        app.talk.borrow_mut().relay();
                    }
                    self.dirty = true;
                }
                janem_discord::ClientEvent::UserSettings { folders } => {
                    // they start shut, the way a drawer does: a list of everything at once is
                    // not a list anybody can read. after that they stay how they were left
                    let first = app.folders.is_empty();
                    app.folders = folder_rows(&folders);
                    if first {
                        // the ones left open last time stay open: a folder shut is a folder
                        // somebody shut, and that is what the config remembers
                        let open = &app.settings.open_folders;
                        app.closed_folders = app
                            .folders
                            .iter()
                            .filter_map(|folder| folder.id.clone())
                            .filter(|id| !open.contains(id))
                            .collect();
                    }
                    self.dirty = true;
                }
                janem_discord::ClientEvent::AttachmentProgress { filename, got, total } => {
                    // the row says how far the file has got. only a row that is still fetching
                    // takes a count: one that has landed keeps the path it landed at
                    if let Some(row) = app.downloads.iter_mut().find(|row| {
                        row.name == filename
                            && matches!(row.state, crate::app::DownloadState::Fetching { .. })
                    }) {
                        row.state = crate::app::DownloadState::Fetching { got, total };
                    }
                    self.dirty = true;
                }
                janem_discord::ClientEvent::AttachmentFailed { message_id, url, reason } => {
                    // a picture that was only passed by is not worth a sentence, and a file
                    // somebody asked for is
                    if app.saving.iter().any(|(wanted, _)| *wanted == url) {
                        app.notice = Some(format!("could not fetch that file: {reason}"));
                    }
                    download_failed(app, &url, &reason);
                    app.failed_media.insert(url.clone(), reason);
                    // do not ask for this one again, or a broken one retries forever. the
                    // others on the message may be fine
                    let id = message_id.to_string();
                    let at = app
                        .snapshot
                        .messages
                        .iter()
                        .find(|row| row.id == id)
                        .and_then(|row| row.attachment_urls.iter().position(|known| *known == url));
                    if let Some(at) = at {
                        app.requested_media.insert(format!("{id}:{at}"));
                    }
                }
                janem_discord::ClientEvent::MessageCreated { channel_id, .. }
                | janem_discord::ClientEvent::MessageDeleted { channel_id, .. }
                | janem_discord::ClientEvent::TypingStarted { channel_id, .. }
                    if Some(channel_id) != self.channel =>
                {
                    self.stale = true;
                }
                janem_discord::ClientEvent::Jumped { message_id, read, .. } => {
                    self.refresh(app);
                    app.jumped(&message_id.to_string(), read);
                }
                janem_discord::ClientEvent::PresenceUpdated { .. }
                | janem_discord::ClientEvent::Moved => self.stale = true,
                _ => self.dirty = true,
            }
        }

        // the list of posts belongs to the forum the cursor is on, in the server it is in
        let away = self.built.is_some_and(|(guild, _)| guild != selected(app).0);
        let on = app.selected_channel().map(|row| row.id.as_str());
        if app.forum.as_ref().is_some_and(|(forum, _)| away || on != Some(forum.as_str())) {
            app.leave_forum();
        }
        // a server or a channel that was just moved to is shown now, out of what is held of
        // it already, rather than when discord next says something
        self.dirty |= self.built.is_some_and(|built| built != selected(app));
        let due = self.rebuilt.is_none_or(|at| at.elapsed() >= Self::GATHER);
        // discord says when somebody starts typing and never when they stop, so in a quiet
        // conversation nothing else would come to take the line down
        let waited = self.rebuilt.is_none_or(|at| at.elapsed() >= Self::TYPING);
        self.stale |= waited && !app.snapshot.typing.is_empty();
        // nor when a timeout is over
        self.dirty |= app.barred.and_then(janem_discord::Barred::until).is_some_and(|at| at <= app.clock());
        if self.dirty || (self.stale && due) {
            let arrived = self.arrived;
            self.refresh(app);
            if arrived {
                suggest_found(app);
            }
            self.dirty = false;
            self.rebuilt = Some(std::time::Instant::now());
        }
    }

    /// rebuild the snapshot for whatever is selected
    fn refresh(&mut self, app: &mut App) {
        let (guild, channel) = selected(app);
        let moved = self.built.is_none_or(|(was, _)| was != guild);
        self.built = Some((guild, channel));
        // the conversations with somebody are in the order they were last spoken in. they are
        // looked up each time, because anybody can start one at any moment
        self.cache.read(|cache| {
            self.dms = cache.conversations().cloned().collect();
            self.dms.sort_by_key(|dm| {
                let known = cache.channel(dm.id).and_then(|known| known.last_message_id);
                std::cmp::Reverse(known.max(dm.last_message_id).map_or(dm.id.0, |id| id.0))
            });
        });
        // the channel this snapshot is for, so a page that arrives for a different
        // channel can be told apart from one that grew under the cursor
        let opened = channel != self.channel;
        self.channel = channel;
        let was = std::mem::replace(
            &mut app.snapshot.connection,
            crate::adapter::connection_of(&self.connection),
        );
        // a reconnect is timed from the moment it starts, so the status line can say
        // how long it has been going, and the clock stops the moment it is back
        if matches!(app.snapshot.connection, crate::app::Connection::Reconnecting { .. }) {
            if !matches!(was, crate::app::Connection::Reconnecting { .. }) {
                app.reconnecting_since = Some(std::time::Instant::now());
            }
        } else {
            app.reconnecting_since = None;
        }
        // a session discord has refused is not something to sit and watch on the status
        // line: the run ends and the sign-in screen comes up, which is the only place a
        // person can do anything about it
        if let crate::app::Connection::AuthFailed { reason } = &app.snapshot.connection
            && !matches!(was, crate::app::Connection::AuthFailed { .. })
        {
            app.refused = Some(reason.clone());
        }
        // the list of people is made again when somebody in it changed. in a big server
        // somebody always has, so there it is made again every other second at the most
        let crowd = guild.map(|id| (id, self.cache.read(|cache| cache.crowd(id))));
        let kept = match (crowd, self.people) {
            (Some((id, now)), Some((was, then, at))) if id == was => {
                let late = now != then;
                let wait = app.snapshot.members.len() > 1000 && at.elapsed() < Self::CROWD;
                (!late || wait && !self.arrived).then_some(late)
            }
            _ => None,
        };
        self.arrived = false;
        self.stale = kept == Some(true);
        if kept.is_none() {
            self.people = crowd.map(|(id, now)| (id, now, std::time::Instant::now()));
        }
        let person = app.snapshot.members.get(app.member_index).map(|row| row.id.clone());
        let people = kept.map(|_| std::mem::take(&mut app.snapshot.members));
        let next = crate::adapter::snapshot(
            &self.cache,
            &self.dms,
            &self.threads,
            guild,
            channel,
            &self.connection,
            self.latency_ms,
            people,
        );
        // whether the cursor was on the newest message before the rebuild, and which
        // message that was, so the list can follow a conversation that grows while it is
        // being read without moving for anyone who had scrolled up
        // the interface says "today" and "yesterday", so it is told what now is rather
        // than reading the clock itself on every frame
        app.now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_secs() as i64)
            .unwrap_or(app.now);
        // a channel whose first page is still coming is at its end too
        let following = app.at_bottom() || app.snapshot.messages.is_empty();
        let was_last = app.snapshot.messages.last().map(|row| row.id.clone());
        let was_on = app.snapshot.messages.get(app.message_index).map(|row| row.id.clone());
        // a server joined or left moves the others along, and the cursor stays on its own
        let on = app.selected_guild().map(|row| row.id.clone());
        let reading = app.selected_channel().map(|row| row.id.clone());
        // these were asked for and are not in the cache, so they are carried over
        let was = std::mem::replace(&mut app.snapshot, next);
        app.snapshot.posts = was.posts;
        app.snapshot.commands = was.commands;
        app.snapshot.stickers = was.stickers;
        app.snapshot.gifs = was.gifs;
        app.snapshot.pins = was.pins;
        app.snapshot.search_results = was.search_results;
        self.freshen_posts(app);
        app.granted = self.cache.read(|cache| {
            // an old post is not known, and what goes in it is up to its forum
            let forum = app.forum.as_ref().and_then(|(id, _)| id.parse().ok()).map(janem_discord::ChannelId);
            let known = channel.into_iter().chain(forum).find_map(|id| cache.channel(id));
            guild.and_then(|guild| cache.granted(guild, known))
        });
        let rows = app.snapshot.channels.iter().map(|row| row.id.as_str());
        let thread = app.thread_open.as_ref().map(|(id, _)| id.as_str());
        let posts = app.snapshot.posts.iter().map(|post| post.id.as_str());
        let ids = rows.chain(thread).chain(posts).filter_map(|id| id.parse().ok()).chain(guild.map(|guild| guild.0));
        app.standings = self.cache.read(|cache| ids.filter_map(|id| Some((id, cache.standing(id)?))).collect());
        (app.locked, app.needs_tag) = self.cache.read(|cache| {
            let known = |id| cache.channel(id);
            let locked = channel.and_then(known).is_some_and(janem_discord::Channel::is_locked);
            let forum = app.forum.as_ref().and_then(|(id, _)| id.parse().ok()).map(janem_discord::ChannelId);
            (locked, forum.and_then(known).is_some_and(janem_discord::Channel::needs_tag))
        });
        let turn = self.cache.read(|cache| (cache.emoji_turn(), cache.has_nitro()));
        if self.emoji_turn != Some(turn) {
            self.emoji_turn = Some(turn);
            app.far_emojis = self.cache.read(crate::adapter::far_emojis);
        }
        app.full = channel.is_some_and(|channel| self.cache.read(|cache| cache.is_full(channel)));
        app.barred = guild.and_then(|guild| self.cache.read(|cache| cache.barred(guild, app.clock())));
        if let Some(at) = on.and_then(|id| app.snapshot.guilds.iter().position(|row| row.id == id)) {
            app.guild_index = at;
        }
        app.guild_index = app.guild_index.min(app.snapshot.guilds.len().saturating_sub(1));
        // the server that was open when janem was last used is opened once, the first time
        // the list of them is here
        app.restore_remembered_guild();
        if moved && !app.snapshot.channels.is_empty() {
            // the list is another server's now, and the cursor was a place in the old one. what
            // was made for that place is made again before anybody sees it
            app.land();
            if selected(app) != (guild, channel) {
                return self.refresh(app);
            }
        } else if let Some(at) =
            reading.and_then(|id| app.snapshot.channels.iter().position(|row| row.id == id))
        {
            app.channel_index = at;
        }
        app.channel_index = app.channel_index.min(app.snapshot.channels.len().saturating_sub(1));
        app.skip_hidden(1);
        // a list built from the snapshot is only as fresh as the snapshot, so one that is
        // open on screen is rebuilt with it: a mention that arrives while the inbox is
        // open, a thread that starts while the thread list is open, or a channel that
        // goes unread while the switcher is open, appears instead of waiting for the list
        // to be closed and opened again. the cursor and the typed filter stay where the
        // reader put them
        if let Some(overlay) = &app.overlay {
            if matches!(
                overlay.kind,
                crate::app::OverlayKind::Inbox
                    | crate::app::OverlayKind::Threads
                    | crate::app::OverlayKind::Switcher
                    | crate::app::OverlayKind::Pins
            ) {
                let kind = overlay.kind;
                let selected = overlay.selected;
                let on = overlay.filtered().get(selected).map(|item| (item.label.clone(), item.key.clone()));
                let query = overlay.query.clone();
                app.open_overlay(kind);
                if let Some(overlay) = &mut app.overlay {
                    overlay.query = query;
                    let rows = overlay.filtered();
                    let same = |item: &&crate::app::OverlayItem| {
                        on.as_ref().is_some_and(|(label, key)| *label == item.label && *key == item.key)
                    };
                    let at = rows.iter().position(same).unwrap_or(selected).min(rows.len().saturating_sub(1));
                    overlay.selected = at;
                }
            }
        }
        // people come and go and the list is sorted again, and the cursor stays on whoever it
        // was on: a card that is open is about them, and so is what is picked on it
        let there = person.as_ref().and_then(|id| app.snapshot.members.iter().position(|row| row.id == *id));
        app.member_index = there.unwrap_or(app.member_index).min(app.snapshot.members.len().saturating_sub(1));
        let up = app.overlay.as_ref().map(|overlay| overlay.kind);
        if person.is_some() && there.is_none() && up == Some(crate::app::OverlayKind::Profile) {
            app.close_overlay();
            app.notice = Some("they are not in this list any more".to_owned());
        }
        // a menu about a message holds the cursor to that message, or what is picked in it
        // would be done to whatever was said since
        let about = matches!(up, Some(crate::app::OverlayKind::Actions | crate::app::OverlayKind::Reactions));
        if about && was_on.is_some() {
            match app.snapshot.messages.iter().position(|row| Some(&row.id) == was_on.as_ref()) {
                Some(at) => app.message_index = at,
                None => {
                    app.close_overlay();
                    app.message_index = app.message_index.min(app.snapshot.messages.len().saturating_sub(1));
                    app.notice = Some("that message is not there any more".to_owned());
                }
            }
        } else if opened || following && was_last.is_none() {
            // a channel that has just been opened lands on its newest message
            app.message_index = app.snapshot.messages.len().saturating_sub(1);
        } else if following {
            app.follow_newest(was_last.as_deref());
        } else if let Some(at) =
            was_on.and_then(|id| app.snapshot.messages.iter().position(|row| row.id == id))
        {
            // older messages arriving above, or the oldest being let go, move every message
            // along, and the cursor stays on the one it was on
            app.message_index = at;
        }
        // a jump from the inbox lands here, because this is where the page for the
        // channel it pointed at first exists
        app.settle_jump();
        // and a channel that has been acked keeps its dot off across the rebuild, until
        // the server's own read state agrees or something newer arrives
        app.keep_acked();
        // put back every picture that has already been fetched, so scrolling and
        // rebuilding the snapshot does not throw the images away
        self.put_pictures(app);
        // the server is the authority on what has been read, so a mark that is behind
        // a channel the server calls read catches up: reading on a phone would
        // otherwise leave a "3 new" line here for messages already seen
        app.sync_read_mark();
    }

    /// put the pictures that have come on the messages they came with. a small one can come
    /// before a big one that was posted ahead of it, and they are shown the way they were posted
    fn put_pictures(&self, app: &mut App) {
        for row in &mut app.snapshot.messages {
            if !app.settings.pictures {
                row.medias.clear();
            } else if let Some(paths) = self.media.get(&row.id) {
                row.medias = paths.clone();
                if paths.len() > 1 {
                    let names: Vec<_> = row.attachment_urls.iter().map(|url| crate::app::kept_name(&row.id, url)).collect();
                    row.medias.sort_by_cached_key(|path| {
                        let name = Some(crate::app::name_of(path));
                        names.iter().position(|known| *known == name).unwrap_or(usize::MAX)
                    });
                }
            }
        }
    }
}

impl Live {
    /// posts that were written, renamed or deleted since the forum was opened
    fn freshen_posts(&mut self, app: &mut App) {
        let Some(forum) = app.forum.as_ref().and_then(|(id, _)| id.parse().ok()).map(janem_discord::ChannelId) else {
            return;
        };
        let on = app.snapshot.posts.get(app.post_index).map(|post| post.id.clone());
        // its tags can be changed while it is open. none at all is taken for not being told
        let offered = self.cache.read(|cache| cache.channel(forum).map(|forum| forum.available_tags.clone()));
        if let Some(offered) = offered.filter(|offered| !offered.is_empty()) {
            let now: Vec<_> = offered.iter().map(|tag| (tag.id.clone(), tag.name.clone())).collect();
            if now != app.forum_tag_list {
                // a post only has the names of its tags, so those follow the new ones
                let was = std::mem::replace(&mut app.forum_tag_list, now);
                let called = |name: &String| {
                    let (id, _) = was.iter().find(|(_, was)| was == name)?;
                    app.forum_tag_list.iter().find(|(tag, _)| tag == id).map(|(_, name)| name.clone())
                };
                for post in &mut app.all_posts {
                    post.tags = post.tags.iter().filter_map(called).collect();
                }
            }
            app.forum_tags_kept = offered.iter().filter(|tag| tag.moderated).map(|tag| tag.id.clone()).collect();
        }
        let tags = &app.forum_tag_list;
        let posts = &mut app.all_posts;
        self.cache.read(|cache| {
            let known = |id: &str| id.parse().ok().and_then(|id| cache.channel(janem_discord::ChannelId(id)));
            let before = &self.posts_known;
            posts.retain(|post| !before.contains(&post.id) || known(&post.id).is_some());
            let row = |post: &janem_discord::Channel| crate::app::PostRow {
                id: post.id.to_string(),
                title: post.display_name(),
                tags: post
                    .applied_tags
                    .iter()
                    .filter_map(|id| tags.iter().find(|(tag, _)| tag == id).map(|(_, name)| name.clone()))
                    .collect(),
            };
            for post in posts.iter_mut() {
                if let Some(now) = known(&post.id) {
                    *post = row(now);
                }
            }
            // a new one goes under the ones that are pinned
            let pinned = posts.iter().take_while(|post| known(&post.id).is_some_and(|post| post.flags & 2 != 0));
            let top = pinned.count();
            let going = forum_guild(cache, forum).map(|guild| cache.threads(guild)).unwrap_or_default();
            let new = going.iter().filter(|post| post.parent_id == Some(forum)).map(row);
            let new: Vec<_> = new.filter(|new| posts.iter().all(|post| post.id != new.id)).collect();
            posts.splice(top..top, new);
            self.posts_known =
                posts.iter().filter(|post| known(&post.id).is_some()).map(|post| post.id.clone()).collect();
        });
        app.sift_posts();
        let at = on.and_then(|id| app.snapshot.posts.iter().position(|post| post.id == id));
        app.post_index = at.unwrap_or(app.post_index).min(app.snapshot.posts.len().saturating_sub(1));
    }
}

/// the server a forum is in
fn forum_guild(cache: &janem_discord::Cache, forum: janem_discord::ChannelId) -> Option<janem_discord::GuildId> {
    cache.channel(forum)?.guild_id
}

/// the server and the channel that are being read, by id
fn selected(app: &App) -> (Option<janem_discord::GuildId>, Option<janem_discord::ChannelId>) {
    let guild = app
        .snapshot
        .guilds
        .get(app.guild_index)
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(janem_discord::GuildId);
    // a thread being read is just a channel with a parent, so it goes down the
    // same path and the same cache
    let channel = match &app.thread_open {
        Some((id, _)) => id.parse::<u64>().ok().map(janem_discord::ChannelId),
        // in a forum it is the post under the cursor
        None if app.forum.is_some() && app.reading_channel().is_some() => {
            app.reading_channel().and_then(|id| id.parse::<u64>().ok()).map(janem_discord::ChannelId)
        }
        // a folded category under the cursor leaves the channel that was open on screen
        None if app.selected_channel().is_some_and(|row| row.is_category) => {
            app.loaded_channel.as_ref().and_then(|id| id.parse::<u64>().ok()).map(janem_discord::ChannelId)
        }
        None => app
            .snapshot
            .channels
            .get(app.channel_index)
            .and_then(|row| row.id.parse::<u64>().ok())
            .map(janem_discord::ChannelId),
    };
    (guild, channel)
}

/// what a key asked the caller to do
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// nothing beyond what already changed in the app
    None,
    /// draw the whole screen again
    Redraw,
    /// leave
    Quit,
    /// a question whose answer is a list
    Ask(janem_discord::Ask),
    /// ask for this account's own profile, so the card can say what the bio is, and for
    /// what the server being read shows, when one is open
    OwnProfile { guild: Option<String> },
    /// what this account is called in the server being read
    Nickname { guild: String, nick: String },
    /// the pronouns this server shows on your profile in it
    GuildPronouns { guild: String, pronouns: String },
    /// the private note on somebody
    Note { user: String, note: String },
    /// a message read aloud
    Aloud { channel: String, content: String },
    /// do something to a server, a channel or a thread
    Chore(janem_discord::Chore),
    /// tell the channel something is being written in it
    Typing { channel: String },
    /// silence one person in the call, or let them back
    MutePerson {
        /// who
        user_id: String,
        /// silence them when true
        muted: bool,
    },
    /// turn one person in the call up or down
    PersonVolume {
        /// who
        user_id: String,
        /// up when true
        louder: bool,
    },
    /// send this text to the selected channel
    Send(String),
    /// load this channel's history
    SelectChannel(String),
    /// change a message you wrote
    Edit {
        /// where
        channel: String,
        /// which
        message: String,
        /// the new body
        body: String,
    },
    /// delete a message you wrote
    Delete {
        /// where
        channel: String,
        /// which
        message: String,
    },
    /// mark every channel in a server read
    AckGuild {
        /// which server
        guild: String,
    },
    /// start a thread on a message
    CreateThread {
        /// where
        channel: String,
        /// which message
        message: String,
        /// what to call it
        name: String,
    },
    /// the rail's folders, as they should now be saved
    SetFolders {
        /// the whole list, in the order the rail draws it
        folders: Vec<crate::app::FolderRow>,
    },
    /// go to the next channel anywhere with something new in it, which takes the whole list of
    /// them to find
    NextUnread,
    /// fetch a face or an emoji, by where it is kept
    FetchSmall {
        /// the address
        url: String,
    },
    /// a video or a sound, in a player of its own
    Play {
        /// where it is
        url: String,
    },
    /// change the pronouns on this account's profile
    EditPronouns {
        /// what they should say, empty to clear them
        pronouns: String,
    },
    /// change the bio on this account's profile
    EditBio {
        /// what the profile should say, empty to clear it
        bio: String,
    },
    /// change the picture on this account's profile
    EditAvatar {
        /// the picture as a data uri, the shape discord takes
        data_uri: String,
    },
    /// change the name discord shows for this account
    EditDisplayName {
        /// the name to carry from now on
        name: String,
    },
    /// rename a thread, or archive it so it leaves the active list
    EditThread {
        /// which thread
        channel: String,
        /// the name it should carry, when it is being renamed
        name: Option<String>,
        /// whether it should be archived, when that is what is being changed
        archived: Option<bool>,
    },
    /// ask for the next page of members, or for the ones with a name
    FetchMembers {
        /// which server
        guild: String,
        /// the last member of the page before this one
        after: Option<String>,
        /// what the name starts with, when it is somebody in particular
        query: Option<String>,
    },
    /// start or stop sharing the screen into the call
    ShareScreen {
        /// true to start, false to stop
        on: bool,
    },
    /// open or shut the microphone in the call, which is what push to talk changes
    Talking {
        /// true to send sound, false to send silence
        on: bool,
    },
    /// join a voice channel, or leave the one that is joined
    JoinVoice {
        /// which channel, or none to leave
        channel: Option<String>,
    },
    /// deafen or undeafen yourself, which silences the call both ways
    Deafen {
        /// true to be deafened
        on: bool,
    },
    /// watch somebody's share in the call, or stop
    WatchShare {
        /// whose, or none to stop
        user: Option<janem_discord::UserId>,
    },
    /// start a call in a conversation, and ring whoever is in it
    Call {
        /// which conversation
        channel: janem_discord::ChannelId,
    },
    /// start a post in a forum
    CreateForumPost {
        /// which forum
        forum: String,
        /// the first line, which is the title
        title: String,
        /// the rest, which is the post
        body: String,
        /// the tags it carries, by id
        tags: Vec<String>,
    },
    /// forget the stored session and go back to signing in
    SignOut,
    /// switch to another account janem holds a session for
    SwitchAccount {
        /// the account's user id
        account: String,
    },
    /// sign in to another account, by any of the ways in
    AddAccount,
    /// something the sign-in screen wants done, which the loop does itself
    SignIn(LoginRequest),
    /// vote for one answer of a poll on the message under the cursor
    VotePoll {
        /// which message
        message: String,
        /// which answer
        answer: u32,
    },
    /// send the answers ticked in a poll's list, together
    VotePollMany {
        /// which message
        message: String,
        /// the answers, by id
        answers: Vec<u32>,
    },
    /// narrow a forum's post list to one tag, or clear the filter
    ForumFilter,
    /// pin the message under the cursor, or unpin it when it already is
    PinMessage {
        /// which channel
        channel: String,
        /// which message
        message: String,
        /// true to pin, false to unpin
        pinned: bool,
    },
    /// the stickers this server and discord's packs offer
    FetchStickers {
        /// which server, when one is open
        guild: Option<String>,
    },
    /// send one sticker into the channel being read
    SendSticker {
        /// which sticker
        sticker: String,
    },
    /// ask for a forum's posts
    FetchForumPosts {
        /// which forum
        channel: String,
        /// where the ones that are there end, for the ones after them
        before: Option<String>,
    },
    /// ask which slash commands this channel offers
    FetchCommands {
        /// where
        channel: String,
    },
    /// ask what the word being typed in a command could be
    CompleteCommand {
        /// the command, without the slash
        name: String,
        /// which of the commands by that name, when it is known
        id: String,
        /// what was typed after it, the word being typed last
        args: Vec<String>,
        /// the line up to the cursor
        line: String,
    },
    /// run a slash command
    RunCommand {
        /// its name, without the slash
        name: String,
        /// which of the commands by that name, when it is known
        id: String,
        /// what was typed after it
        args: Vec<String>,
    },
    /// find a gif, with an empty query for what is trending
    SearchGifs {
        /// what to look for
        query: String,
    },
    /// search the channel for what has been typed
    Search {
        /// where
        channel: String,
        /// what for
        query: String,
    },
    /// change what janem appears as
    SetPresence {
        /// online, idle, dnd or invisible
        status: String,
        /// the line under the name, when there is one
        activity: Option<String>,
    },
    /// ask for the page of messages before the oldest one loaded
    LoadOlder {
        /// where
        channel: String,
        /// the oldest message id, which is where the next page starts
        before: String,
    },
    /// ask for the page of messages right after one, where something is missing
    LoadNewer {
        /// where
        channel: String,
        /// the message the gap is after
        after: String,
    },
    /// ask for the threads of a server, so the switcher can list them
    FetchThreads {
        /// which server
        guild: String,
    },
    /// ask for the page of messages around one message, so a jump to it has company
    JumpToMessage {
        /// where
        channel: String,
        /// the message to land on
        message: String,
    },
    /// open the dm with someone
    OpenDirectMessage {
        /// who
        user: String,
    },
    /// send files from this machine
    SendAttachment {
        /// the files, in the order they were picked
        paths: Vec<String>,
        /// the words that go with them
        content: String,
    },
    /// open a link in the browser
    OpenUrl {
        /// where
        url: String,
    },
    /// mark a channel read up to this message
    Ack {
        /// where
        channel: String,
        /// how far
        message: String,
    },
    /// ask for the direct message list
    FetchDirectMessages,
    /// ask for the channel's pins
    FetchPins {
        /// where
        channel: String,
    },
    /// read a thread inside this channel
    OpenThread {
        /// the thread's channel id
        id: String,
        /// its name, for the header
        name: String,
    },
    /// start or stop sending the camera into the call
    Camera { on: bool },
    /// turn the room filter on or off, for the microphone and for the next call
    SetNoiseSuppression {
        /// true to filter
        on: bool,
    },
    /// start a group dm with these people
    CreateGroupDm {
        /// their user ids
        users: Vec<String>,
    },
    /// ask what a forum post's first message carries, so its tile can show it
    FetchPostPreview {
        /// the post, which is a thread and therefore a channel
        post: String,
    },
    /// pull an attachment down so it can be drawn
    FetchAttachment {
        /// which message it belongs to
        message_id: String,
        /// where the cdn has it
        url: String,
        /// the name to save it under
        filename: String,
    },
    /// react to a message
    React {
        /// where
        channel: String,
        /// which
        message: String,
        /// the emoji, unicode or `name:id`
        emoji: String,
    },
}

/// apply one key press to the app and say whether the caller needs to do anything
/// turn the person picked in the call up or down by ten percent, and tell the backend,
/// which is what actually changes the sound
fn voice_volume(app: &mut crate::app::App, up: bool) -> Action {
    let Some(row) = app.voice_members.get_mut(app.voice_index) else {
        app.notice = Some("nobody is in the call yet, v joins a voice channel".to_owned());
        return Action::None;
    };
    row.gain = if up {
        row.gain.saturating_add(10)
    } else {
        row.gain.saturating_sub(10)
    }
    .min(200);
    Action::PersonVolume { user_id: row.user_id.clone(), louder: up }
}

/// a key on the sign-in screen
fn login_key(sign_in: &mut SignIn, key: &KeyEvent) -> Action {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    // the key that types the third sign on a key arrives as both at once, and an @ typed
    // that way is still an @
    let letter = ctrl == alt;
    let event = match key.code {
        KeyCode::Enter => LoginEvent::Enter,
        KeyCode::Esc => LoginEvent::Back,
        KeyCode::Up => LoginEvent::Up,
        KeyCode::Down => LoginEvent::Down,
        KeyCode::Tab | KeyCode::BackTab => LoginEvent::NextField,
        KeyCode::Backspace => LoginEvent::Erase,
        KeyCode::Char(ch) if sign_in.typing() => match ch {
            'v' if ctrl && !alt => match crate::outside::clipboard() {
                Ok(text) => LoginEvent::Paste(text.into()),
                Err(why) => {
                    sign_in.error = Some(why);
                    return Action::None;
                }
            },
            ch if letter => LoginEvent::Type(ch),
            _ => return Action::None,
        },
        KeyCode::Char('q') if letter && sign_in.step == Step::Choose => LoginEvent::Back,
        KeyCode::Char('k') if letter => LoginEvent::Up,
        KeyCode::Char('j') if letter => LoginEvent::Down,
        KeyCode::Char(digit @ '1'..='9') if letter => {
            LoginEvent::Pick(digit as usize - '1' as usize)
        }
        _ => return Action::None,
    };
    login_event(sign_in, event)
}

/// what the sign-in screen wants done about something
fn login_event(sign_in: &mut SignIn, event: LoginEvent) -> Action {
    match sign_in.on(event) {
        None => Action::None,
        Some(LoginRequest::Leave) if !sign_in.adding => Action::Quit,
        Some(request) => Action::SignIn(request),
    }
}

/// a key as what it types. windows says that altgr is ctrl and alt together, and hands over the
/// character it made: nobody who types an at sign that way is holding down ctrl
fn as_typed(mut key: KeyEvent) -> KeyEvent {
    let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    if key.modifiers.contains(altgr) && matches!(key.code, KeyCode::Char(ch) if !ch.is_ascii_alphanumeric() && ch != ' ') {
        key.modifiers.remove(altgr);
    }
    key
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Action {
    let key = as_typed(key);
    // a field of your own card is typed into where it sits: letters go into it, enter sends
    // it the way the prompt would, and esc puts the card back the way it was. this comes
    // before everything else, because while a field is being typed into the card is not a
    // list to walk any more
    if app.card_edit.is_some()
        && app.overlay.as_ref().is_some_and(|overlay| overlay.kind == OverlayKind::Profile)
    {
        match key.code {
            KeyCode::Char(ch) if !ch.is_control() => {
                if let Some(text) = app.card_edit.as_mut() {
                    text.push(ch);
                }
            }
            KeyCode::Backspace => {
                if let Some(text) = app.card_edit.as_mut() {
                    text.pop();
                }
            }
            KeyCode::Enter => {
                let text = app.card_edit.take().unwrap_or_default();
                app.card_field = None;
                return pick_prompt(app, &text);
            }
            KeyCode::Esc => {
                app.card_edit = None;
                app.card_field = None;
                app.editing_nickname = false;
                app.editing_bio = false;
                app.prompt_guild = None;
            }
            _ => {}
        }
        return Action::None;
    }
    // the next key pressed after the talk key is asked for is the talk key, whatever else it
    // would have done: nothing else can be reached until one is pressed or the asking is put
    // away, or the key that changes it could change something else on the way
    // q puts a list away rather than the client: a box that takes letters keeps them for what
    // is being typed, and one that does not should not end the session on a stray key
    if let Some(open) = &app.overlay
        && !open.kind.typed()
        // the leader window takes the next key whatever else it would do, and q is a leader
        // letter like any other: closing the window there would lose the chord being typed
        && open.kind != OverlayKind::Leader
        && key.code == KeyCode::Char('q')
        && !key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT)
    {
        app.close_overlay();
        return Action::None;
    }
    if app.capturing_key {
        if app.keymap.lookup(&key) == Some(Binding::Dismiss) {
            app.capturing_key = false;
            app.close_overlay();
            app.notice = Some("the talk key is unchanged".to_owned());
        } else {
            let held = crate::keymap::Key {
                code: key.code,
                ctrl: key.modifiers.contains(KeyModifiers::CONTROL),
                alt: key.modifiers.contains(KeyModifiers::ALT),
            };
            app.set_talk_key(held);
        }
        return Action::None;
    }
    // letting a key go is not doing something else
    let key = if repeats(app, &key) { KeyEvent::new(key.code, key.modifiers) } else { key };
    if key.kind == KeyEventKind::Press {
        app.stepping = false;
        if key.code != KeyCode::Enter {
            app.ringing = None;
        }
    }
    let action = key_press(app, key);
    app.box_follows();
    app.preview_look();
    action
}

/// whether a key being held down goes on doing what it does. some terminals say a held key is
/// a repeat rather than another press, and there it is walking and typing that go on, never
/// something that turns on and off
fn repeats(app: &App, key: &KeyEvent) -> bool {
    use crate::keymap::Binding;
    if key.kind != KeyEventKind::Repeat {
        return false;
    }
    let does = app.keymap.lookup(key);
    match key.code {
        _ if does == Some(Binding::PushToTalk) => false,
        KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => true,
        KeyCode::PageUp | KeyCode::PageDown | KeyCode::Backspace | KeyCode::Delete => true,
        KeyCode::Char(_) if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => false,
        KeyCode::Char(_) => app.editing || matches!(does, Some(Binding::MoveDown | Binding::MoveUp)),
        _ => false,
    }
}

/// a post that is half written is sent or let go of before going anywhere else
fn post_holds(app: &mut App) -> bool {
    let holds = app.posting.is_some() && !app.composer.trim().is_empty();
    if holds {
        app.notice = Some("a post is half written: enter sends it, esc leaves it".to_owned());
    }
    holds
}

fn key_press(app: &mut App, key: KeyEvent) -> Action {
    // a release is only ever the end of holding to talk, and only where the terminal
    // reports one at all
    if key.kind == KeyEventKind::Release {
        if app.keymap.lookup(&key) == Some(crate::keymap::Binding::PushToTalk) {
            app.mic_open = false;
            return Action::Talking { on: false };
        }
        return Action::None;
    }
    if key.kind != KeyEventKind::Press {
        return Action::None;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    if ctrl && key.code == KeyCode::Char('c') {
        // what is in front is a popup, so ctrl+c puts it away rather than the client: quitting
        // is still one press when there is nothing over the screen
        if app.overlay.is_some() {
            app.close_overlay();
            return Action::None;
        }
        return Action::Quit;
    }

    // signing in comes before every other use of a key. there can be a client behind it, and
    // a digit in a password must not vote in a poll there
    if let Screen::Login(sign_in) = &mut app.screen {
        return login_key(sign_in, &key);
    }

    // a key that opens a chord does nothing on its own: it waits for its letter, and the
    // press after it is read as the chord rather than as text in the box
    if app.chord.is_none() {
        // the leader window takes the next key whatever else it would do, and a chord's first
        // key is one of them: ctrl+x can start a leader chord as well as a chord
        if !app.leader
            && let Some(prefix) = app.keymap.chord_prefix(&key)
        {
            app.notice = Some(format!("{prefix} then a letter, ? lists the keys"));
            app.chord = Some(prefix);
            return Action::None;
        }
    }
    if let Some(prefix) = app.chord.take() {
        let letter = match key.code {
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => ch,
            _ => {
                app.notice = Some(format!("{prefix} then a letter, ? lists the keys"));
                return Action::None;
            }
        };
        return match app.keymap.chord(&prefix, letter) {
            Some(crate::keymap::Binding::RemoveLastAttachment) => take_last_file(app),
            Some(crate::keymap::Binding::CopyChannelId) => copy_channel_id(app),
        Some(crate::keymap::Binding::CloseThread) => close_thread(app),
        Some(crate::keymap::Binding::ArchivedThreads) => archived_threads(app),
        Some(crate::keymap::Binding::ReadChannel) => read_channel(app),
        Some(crate::keymap::Binding::LeaveServer) => ask_to_leave(app),
        Some(crate::keymap::Binding::ServerNews) => toggle_server_news(app),
        Some(crate::keymap::Binding::LockThread) => toggle_thread_lock(app),
        Some(crate::keymap::Binding::PinPost) => pin_post_under_keys(app),
        Some(crate::keymap::Binding::MoveToRoom) => open_move_rooms(app),
        Some(crate::keymap::Binding::ThreadNews) => open_thread_news(app),
        // the mentions list is a question the client answers, so the key hands it the same one
        // the row hands it
        Some(crate::keymap::Binding::MentionsInbox) => Action::Ask(janem_discord::Ask::Mentions(None)),
        Some(crate::keymap::Binding::DeleteThread) => ask_to_delete_thread(app),
        Some(crate::keymap::Binding::QuietThread) => open_quiet_lengths(app),
        Some(crate::keymap::Binding::ServerLevels) => open_server_levels(app),
        Some(crate::keymap::Binding::ServerMute) => server_mute_under_keys(app),
        Some(crate::keymap::Binding::ServerDeafen) => server_deafen_under_keys(app),
        Some(crate::keymap::Binding::Disconnect) => disconnect_under_keys(app),
        Some(crate::keymap::Binding::RingAgain) => ring_again(app),
        Some(crate::keymap::Binding::ThreadPace) => open_pace_lengths(app),
            Some(crate::keymap::Binding::OwnProfile) => open_own_card(app),
            Some(other) => {
                app.notice = Some(format!("{} has no chord yet", other.name()));
                Action::None
            }
            None => {
                app.notice = Some(format!(
                    "{prefix} then {letter} is not a chord, ? lists the keys"
                ));
                Action::None
            }
        };
    }

    // the leader window takes the next key, whatever else that key would do. the row
    // under the cursor runs on enter, so the window can be walked with the arrows too
    if app.leader {
        // a chord is one letter or several. one letter runs as soon as it is typed, a
        // longer chord keeps the window open for the letters after it, and anything that
        // starts no chord closes the window and says so rather than doing nothing
        let chord = match key.code {
            KeyCode::Esc => {
                app.leader = false;
                app.leader_typed.clear();
                app.close_overlay();
                return Action::None;
            }
            KeyCode::Enter => app
                .overlay
                .as_ref()
                .and_then(|overlay| {
                    overlay
                        .filtered()
                        .get(overlay.selected)
                        .map(|item| item.label.clone())
                })
                .unwrap_or_default(),
            KeyCode::Char(ch)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                // the letters are kept the way the file writes a chord, with a space
                // between them, so what has been typed can be compared to one
                let mut typed = app.leader_typed.clone();
                if !typed.is_empty() {
                    typed.push(' ');
                }
                typed.push(ch);
                typed
            }
            // a chord may begin with a key that is not a letter, so any other key is written
            // the way the file writes one: ctrl+x, alt+g, f2
            _ => {
                let mut typed = app.leader_typed.clone();
                if !typed.is_empty() {
                    typed.push(' ');
                }
                typed.push_str(&crate::keymap::Key::written(&key));
                typed
            }
        };
        match app.keymap.leader_step(&chord) {
            crate::keymap::LeaderStep::Run(binding) => {
                app.leader = false;
                app.leader_typed.clear();
                app.close_overlay();
                let Some(first) = app.keymap.keys(binding).first().copied() else {
                    app.notice = Some(format!("{} has no key of its own", binding.label()));
                    return Action::None;
                };
                // the chord runs the binding exactly as its own key would, so the two
                // can never drift apart
                let mut modifiers = KeyModifiers::NONE;
                if first.ctrl {
                    modifiers |= KeyModifiers::CONTROL;
                }
                if first.alt {
                    modifiers |= KeyModifiers::ALT;
                }
                return handle_key(app, KeyEvent::new(first.code, modifiers));
            }
            crate::keymap::LeaderStep::Waiting => {
                // the window stays up, listing the chords that start with what has been
                // typed, so the next letter is never a guess
                app.leader_typed = chord;
                app.open_overlay(OverlayKind::Leader);
                return Action::None;
            }
            crate::keymap::LeaderStep::Nothing => {
                app.leader = false;
                app.leader_typed.clear();
                app.close_overlay();
                app.notice = Some(format!(
                    "no leader chord starts with {chord}, ? lists the keys"
                ));
                return Action::None;
            }
        }
    }

    // a number votes for that answer of the poll under the cursor. the digits are only
    // claimed when the message really carries a poll, so typing is never swallowed.
    if !app.editing
        && app.overlay.is_none()
        && let KeyCode::Char(digit @ '0'..='9') = key.code
    {
        let answers = app
            .selected_message()
            .map(|row| row.poll_answers.clone())
            .unwrap_or_default();
        // the tenth is the last there can be, and has the key after the nine
        let pressed = digit.to_digit(10).filter(|digit| *digit > 0).unwrap_or(10) as usize;
        if pressed > 0 && pressed <= answers.len() {
            let (answer, text) = answers[pressed - 1].clone();
            let line = format!("  {pressed}. ");
            let taken = app.selected_message().is_some_and(|row| {
                row.extras.iter().any(|extra| extra.starts_with(&line) && extra.ends_with("your vote"))
            });
            app.notice = Some(if taken { format!("took back the vote for {text}") } else { format!("voted for {text}") });
            let message = app
                .selected_message()
                .map(|row| row.id.clone())
                .unwrap_or_default();
            return Action::VotePoll { message, answer };
        }
    }

    // the four panes answer to 1 to 4, in the order they are drawn. a number that voted
    // for an answer above never reaches this, so a poll under the cursor keeps the digits it
    // was given, and a number typed into the box is text like any other
    if !app.editing
        && app.overlay.is_none()
        && key.modifiers.is_empty()
        && let KeyCode::Char(digit @ '1'..='4') = key.code
    {
        let pane = match digit {
            '1' => Pane::Guilds,
            '2' => Pane::Channels,
            '3' => Pane::Messages,
            _ => Pane::Members,
        };
        // a jump into a pane nobody can see would be a jump into the dark
        app.show(pane);
        app.focus = pane;
        return Action::None;
    }

    // an open overlay takes the keyboard first
    if let Some((kind, typing)) =
        app.overlay.as_ref().map(|overlay| (overlay.kind, overlay.typing()))
    {
        if kind == OverlayKind::Viewer {
            return viewer_key(app, &key);
        }
        if kind == OverlayKind::CallAudio {
            return call_audio_key(app, &key);
        }
        // where there is a line to type in a letter is always a letter, whatever it does
        // out in the panes: a filter that cannot be given a j is not a filter
        let letter = match key.code {
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => Some(ch),
            _ => None,
        };
        let wanted = if typing && letter.is_some() {
            None
        } else if kind == OverlayKind::Reactions {
            app.keymap.lookup_in_emoji_picker(&key).or_else(|| app.keymap.lookup(&key))
        } else {
            app.keymap.lookup(&key)
        };
        // what was copied goes on the line in the popup, never in the box under it
        if kind.typed() && app.keymap.lookup_in_composer(&key) == Some(Binding::PasteClipboard) {
            return paste_clipboard(app);
        }
        // a row with levels moves with the arrows, without going into it and back: the row
        // under the cursor says it takes them, so pressing one does what it says
        // the gif picker's strip walks with the arrows: right and left move along the kinds of
        // gif, and what the box holds becomes what that kind holds
        if matches!(key.code, KeyCode::Left | KeyCode::Right)
            && kind == OverlayKind::Gifs
            && !app.snapshot.gif_categories.is_empty()
        {
            let step = if key.code == KeyCode::Right { 1 } else { -1 };
            return gif_along_strip(app, step);
        }
        if matches!(key.code, KeyCode::Left | KeyCode::Right) && kind == OverlayKind::Settings {
            let step = if key.code == KeyCode::Right { 1 } else { -1 };
            let on = app.overlay.as_ref().and_then(|overlay| {
                overlay.filtered().get(overlay.selected).map(|item| item.label.clone())
            });
            let mut action = Action::None;
            match on.as_deref() {
                Some("images") => {
                    let said = app.cycle_pictures(step);
                    app.notice = Some(said);
                }
                Some("status") => {
                    if let Some(next) = app.step_choice(crate::app::Choice::Status, step) {
                        app.notice = Some(format!("status: {next}"));
                        action = Action::SetPresence {
                            status: next,
                            activity: app.settings.activity.clone(),
                        };
                    }
                }
                Some("notifications") => {
                    if let Some(next) = app.step_choice(crate::app::Choice::Notifications, step) {
                        app.notice = Some(format!("notifications: {next}"));
                    }
                }
                Some("messages kept") => {
                    if let Some(next) = app.step_choice(crate::app::Choice::Cache, step) {
                        app.notice = Some(format!("messages kept: {next}"));
                    }
                }
                // the arrows are not the key of a row that is not a level, and saying so
                // would be noise on every other row of the list
                _ => return Action::None,
            }
            let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            app.open_overlay(OverlayKind::Settings);
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
            return action;
        }
        // the arrows walk what is typed rather than the list, so a correction three words
        // back is three presses away instead of a retype
        if kind.filters() {
            match key.code {
                KeyCode::Left => {
                    if let Some(overlay) = &mut app.overlay {
                        overlay.move_cursor(-1);
                    }
                    return Action::None;
                }
                KeyCode::Right => {
                    if let Some(overlay) = &mut app.overlay {
                        overlay.move_cursor(1);
                    }
                    return Action::None;
                }
                _ => {}
            }
        }
        let page = (app.popup_rows.borrow().len() / 2).max(1) as isize;
        let step = match (wanted, key.code) {
            (Some(Binding::MoveUp), _) | (_, KeyCode::Up) => Some(-1),
            (Some(Binding::MoveDown), _) | (_, KeyCode::Down) => Some(1),
            (Some(Binding::HalfPageUp), _) => Some(-page),
            (Some(Binding::HalfPageDown), _) => Some(page),
            _ => None,
        };
        if let Some(step) = step {
            if let Some(overlay) = &mut app.overlay {
                overlay.move_selection(step);
            }
            return Action::None;
        }
        // the ends of a long list are one key away rather than a page at a time
        match key.code {
            // a line that can only be typed at its end is a line a typo is retyped in, so
            // where there is a line the ends keys walk it and leave the list alone
            KeyCode::Home if kind.filters() => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.set_cursor(0);
                }
                return Action::None;
            }
            KeyCode::End if kind.filters() => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.set_cursor(usize::MAX);
                }
                return Action::None;
            }
            KeyCode::Home => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.select_first();
                }
                return Action::None;
            }
            KeyCode::End => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.select_last();
                }
                return Action::None;
            }
            // and q leaves a list the way esc does, because a list that only leaves on the
            // one key somebody does not press is a list that feels stuck. where a line is
            // being typed in, a q is a q
            _ if !typing && wanted == Some(Binding::Quit) => {
                app.forget_pending();
                app.close_overlay();
                return Action::None;
            }
            _ => {}
        }
        match key.code {
            // the inbox answers "what is waiting" for everywhere or for one server, and
            // the thread list answers it for the server or for one channel: tab asks the
            // other question in both
            KeyCode::Tab if kind == OverlayKind::Threads => {
                app.toggle_threads_scope();
                return Action::None;
            }
            // a row of the inbox is a mention or a dm that has been read: delete marks it
            // read here and tells discord, so it stops being waiting news
            // the downloads list only grows, so a key takes off the ones that are finished
            KeyCode::Delete if kind == OverlayKind::Downloads => {
                let gone = app.forget_finished_downloads();
                app.notice = Some(match gone {
                    0 => "nothing finished to clear".to_owned(),
                    1 => "one finished download cleared".to_owned(),
                    many => format!("{many} finished downloads cleared"),
                });
                let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
                app.open_overlay(OverlayKind::Downloads);
                if let Some(overlay) = &mut app.overlay {
                    overlay.selected = at.min(overlay.items.len().saturating_sub(1));
                }
                return Action::None;
            }
            // a poll's list is ticked with space and the list stays up, because the ticks
            // are the point and one press should not put it away
            _ if app
                .keymap
                .lookup_in_scope(&key, kind.scope())
                .is_some_and(|binding| binding == crate::keymap::Binding::TickPoll) =>
            {
                tick_poll(app);
                return Action::None;
            }
            // a key that belongs to this overlay is read from the overlay's own table, so the
            // same key can mean something else out in the lists
            _ if app
                .keymap
                .lookup_in_scope(&key, kind.scope())
                .is_some_and(|binding| binding == crate::keymap::Binding::ForgetRow) =>
            {
                return match app.forget_inbox_row() {
                    Some(id) => Action::Chore(janem_discord::Chore::Forget(id)),
                    None => Action::None,
                };
            }
            KeyCode::Delete if kind == OverlayKind::Answers => {
                let on = app.overlay.as_ref().map(|overlay| overlay.selected);
                let row = on.and_then(|at| app.answers.get(at)).filter(|row| row.mention);
                let Some(id) = row.and_then(|row| row.message) else { return Action::None };
                app.forget_mention(id);
                return Action::Chore(janem_discord::Chore::Forget(id));
            }
            // your own card has two halves and tab is how the other one is asked for: the
            // fields of the account and the ones this server keeps are not the same fields
            _ if app
                .snapshot
                .members
                .get(app.member_index)
                .is_some_and(|member| member.id == app.snapshot.me_id)
                && app
                    .keymap
                    .lookup_in_scope(&key, kind.scope())
                    .is_some_and(|binding| binding == crate::keymap::Binding::OtherHalf) =>
            {
                app.card_here = !app.card_here;
                let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
                app.open_overlay(OverlayKind::Profile);
                if let Some(overlay) = &mut app.overlay {
                    overlay.selected = at.min(overlay.items.len().saturating_sub(1));
                }
                return Action::None;
            }
            // tab moves between the two answers of a question waiting to be answered, rather
            // than walking the list: there are only ever two, and the list is the question
            KeyCode::Tab if kind == OverlayKind::RowActions && app.chore_asked.is_some() => {
                if let Some(overlay) = &mut app.overlay {
                    let rows = overlay.items.len().max(1);
                    overlay.selected = (overlay.selected + 1) % rows;
                }
                return Action::None;
            }
            KeyCode::Tab if kind == OverlayKind::Inbox => {
                app.toggle_inbox_scope();
                return Action::None;
            }
            // the search box asks the channel as the words are typed. tab asks the whole
            // server instead, and says so on the box while it is on
            KeyCode::Tab if kind == OverlayKind::Search => {
                use crate::app::SearchScope;
                // the box looks at the channel it was opened on, then the whole server, then
                // the people in it, and round again
                app.search_scope = match app.search_scope {
                    SearchScope::Channel => SearchScope::Server,
                    SearchScope::Server => SearchScope::People,
                    SearchScope::People => SearchScope::Channel,
                };
                // the box is closed by the time the ask goes out, so where it was opened is
                // kept now, while there is still a channel to read it from
                app.search_channel = app.reading_channel().or(app.search_channel.take());
                let scope = app.search_scope;
                let title = match scope {
                    SearchScope::Server => "search everywhere".to_owned(),
                    SearchScope::People => "search the people".to_owned(),
                    SearchScope::Channel => format!("search in #{}", app.snapshot.channel_name),
                };
                let hint = match scope {
                    SearchScope::Server => "enter asks the whole server   tab the people",
                    SearchScope::People => "the list narrows to the people here   tab this channel",
                    SearchScope::Channel => "the list narrows as you type   tab everywhere",
                };
                // the people are already here, so turning the box to them fills the list and
                // asks discord nothing; turning it back puts the hits it had back
                let rows: Vec<crate::app::OverlayItem> = match scope {
                    SearchScope::People => app
                        .snapshot
                        .members
                        .iter()
                        .map(|member| crate::app::OverlayItem {
                            label: member.name.clone(),
                            key: None,
                            description: Some(member.id.clone()),
                        })
                        .collect(),
                    _ => app
                        .snapshot
                        .search_results
                        .iter()
                        .map(|(id, label)| crate::app::OverlayItem {
                            label: label.clone(),
                            key: None,
                            description: Some(id.clone()),
                        })
                        .collect(),
                };
                if let Some(overlay) = &mut app.overlay {
                    overlay.title = Some(title);
                    overlay.hint = Some(hint.to_owned());
                    overlay.items = rows;
                    overlay.selected = 0;
                }
                return Action::None;
            }
            // closing and picking are in the file as well, so a list is picked and left
            // with the keys it says rather than with keys only the code knows. on a line that
            // is typed in, a letter the file gave to closing is a letter, so esc closes
            // there whatever the file says: a popup must never trap anybody
            // marking read in the inbox is about the row under the cursor rather than a whole
            // server: it acks that message's channel up to it and puts the list away, because a
            // row that has been read has nothing left to do in a list of what is waiting
            _ if kind == OverlayKind::Inbox && wanted == Some(Binding::Acknowledge) => {
                let row = app.overlay.as_ref().and_then(|overlay| {
                    overlay.filtered().get(overlay.selected).map(|item| crate::app::OverlayItem {
                        label: item.label.clone(),
                        key: item.key.clone(),
                        description: item.description.clone(),
                    })
                });
                let Some((channel, message)) = row
                    .and_then(|item| item.description)
                    .and_then(|said| {
                        said.split_once(':').map(|(channel, message)| {
                            (channel.to_owned(), message.to_owned())
                        })
                    })
                else {
                    return Action::None;
                };
                app.forget_inbox_row();
                app.close_overlay();
                app.notice = Some("marked read up to that one".to_owned());
                return Action::Ack { channel, message };
            }
            // a digit gives the reaction on that row without walking to it: the list is long
            // and the one wanted is usually a few rows down, which is how the reference does it
            KeyCode::Char(digit @ '1'..='9') if kind == OverlayKind::Reactions => {
                let at = digit as usize - '1' as usize;
                let row = app.overlay.as_ref().and_then(|overlay| {
                    let rows = overlay.filtered();
                    rows.get(at).map(|item| crate::app::OverlayItem {
                        label: item.label.clone(),
                        key: item.key.clone(),
                        description: item.description.clone(),
                    })
                });
                let Some(item) = row else {
                    app.notice = Some("that row is not there".to_owned());
                    return Action::None;
                };
                if let Some(overlay) = &mut app.overlay {
                    overlay.selected = at;
                }
                return pick_reaction(app, Some(&item));
            }
            _ if wanted == Some(Binding::Dismiss) || (typing && key.code == KeyCode::Esc) => {
                app.forget_pending();
                app.close_overlay();
                if !app.editing {
                    app.cancel_edit();
                }
                // a prompt left without an answer still gives the card back
                app.return_to_card();
                return Action::None;
            }
            _ if wanted == Some(Binding::PinEmoji) => {
                pin_emoji(app);
                return Action::None;
            }
            _ if wanted == Some(Binding::Open) || (typing && key.code == KeyCode::Enter) => {
                return pick_overlay(app, kind);
            }
            KeyCode::Backspace if kind.filters() => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.erase_before();
                    overlay.selected = 0;
                }
                return search_action(app);
            }
            KeyCode::Delete if kind.filters() => {
                if let Some(overlay) = &mut app.overlay {
                    overlay.erase_at();
                    overlay.selected = 0;
                }
                return search_action(app);
            }
            _ => {}
        }
        let Some(letter) = letter else {
            return Action::None;
        };
        if kind.filters() {
            if let Some(overlay) = &mut app.overlay {
                overlay.type_at_cursor(&letter.to_string());
                overlay.selected = 0;
            }
            return search_action(app);
        }
        // a menu shows a key beside its rows, and the key runs the row
        if matches!(kind, OverlayKind::Actions | OverlayKind::Confirm | OverlayKind::RowActions) {
            let row = app.overlay.as_ref().and_then(|overlay| {
                overlay.items.iter().position(|item| {
                    item.key
                        .as_deref()
                        .and_then(crate::keymap::Key::parse)
                        .is_some_and(|shown| shown.matches(&key))
                })
            });
            if let (Some(row), Some(overlay)) = (row, &mut app.overlay) {
                overlay.selected = row;
                return pick_overlay(app, kind);
            }
        }
        return Action::None;
    }

    // the theme can be flipped while a message is being written, so long as the key for it
    // is not one that would have been typed
    if app.editing
        && !matches!(key.code, KeyCode::Char(_) if !ctrl)
        && app.keymap.lookup(&key) == Some(crate::keymap::Binding::NextLook)
    {
        app.next_look();
        return Action::None;
    }

    // so can everything that goes somewhere, or a conversation would be a place to get stuck in
    if app.editing
        && !matches!(key.code, KeyCode::Char(_) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT))
        && let Some(binding) = app.keymap.lookup(&key)
        && matches!(
            binding,
            Binding::Switcher
                | Binding::Palette
                | Binding::Inbox
                | Binding::Settings
                | Binding::ChannelPrev
                | Binding::ChannelNext
                | Binding::NextUnread
                | Binding::Back
                | Binding::PushToTalk
        )
        && app.keymap.lookup_in_composer(&key).is_none()
    {
        app.autocomplete = None;
        return dispatch(app, binding);
    }

    if app.editing {
        // the composer's own keys come from the file as well, so sending, making a line
        // and taking a suggestion can be moved like every other key
        let wanted = app.keymap.lookup_in_composer(&key);
        return match key.code {
            _ if wanted == Some(crate::keymap::Binding::Dismiss) => {
                // esc closes the suggestions first, and only then leaves the composer
                if let Some(search) = &mut app.choice_search {
                    search.shut = true;
                }
                if let Some(search) = &mut app.name_search {
                    search.shut = true;
                }
                if app.autocomplete.take().is_some() {
                    return Action::None;
                }
                // then whatever the box is holding, a reply or a file, is let go of, and the
                // words stay. only a box with nothing in hand is left
                if app.edit_target.is_none() && app.posting.is_none() {
                    let held = app.reply_to.take().is_some() | !app.pending_files.is_empty();
                    app.pending_files.clear();
                    if held {
                        return Action::None;
                    }
                }
                app.reply_to = None;
                app.posting = None;
                app.pending_files.clear();
                app.cancel_edit();
                app.editing = false;
                Action::None
            }
            // emptying the box is the one composer key that has to work while the
            // words are going in, which is the only time anybody wants it
            _ if wanted == Some(crate::keymap::Binding::ClearInput) => {
                if app.composer.is_empty() {
                    app.notice = Some("the box is already empty".to_owned());
                } else {
                    app.composer.clear();
                    app.composer_at = None;
                    app.autocomplete = None;
                }
                Action::None
            }
            _ if wanted == Some(crate::keymap::Binding::SuggestPrev)
                && app.autocomplete.is_some() => {
                if let Some(autocomplete) = &mut app.autocomplete {
                    autocomplete.move_selection(-1);
                }
                Action::None
            }
            _ if wanted == Some(crate::keymap::Binding::SuggestNext)
                && app.autocomplete.is_some() => {
                if let Some(autocomplete) = &mut app.autocomplete {
                    autocomplete.move_selection(1);
                }
                Action::None
            }
            // while posting in a forum, tab walks the forum's tags: each press adds the
            // next one, and a press with every tag chosen clears them, so a tag is never
            // stuck on a post with no way to take it off
            _ if wanted == Some(crate::keymap::Binding::Complete)
                && app.posting.is_some()
                && app.autocomplete.is_none() => {
                let tags = usable_tags(app);
                if tags.is_empty() {
                    let none = app.forum_tag_list.is_empty();
                    let why = if none { "this forum has no tags" } else { "the tags here are for moderators" };
                    app.notice = Some(why.to_owned());
                } else if app.post_tags.last() == tags.last().map(|(id, _)| id) {
                    app.post_tags.clear();
                    app.notice = Some("no tags on this post".to_owned());
                } else {
                    let on = app.post_tags.last();
                    let at = tags.iter().position(|(id, _)| Some(id) == on).map_or(0, |at| at + 1);
                    let next = tags[at].clone();
                    // a post takes five, so the first of them makes room for the next
                    if app.post_tags.len() == TAGS {
                        app.post_tags.remove(0);
                    }
                    app.post_tags.push(next.0);
                    app.notice = Some(format!("tagged {}", next.1));
                }
                Action::None
            }
            _ if wanted == Some(crate::keymap::Binding::Complete) && app.autocomplete.is_some() => {
                accept_autocomplete(app);
                Action::None
            }
            // with nothing to finish, tab goes on to the next pane, and back to the one before
            _ if wanted == Some(Binding::Complete) || key.code == KeyCode::BackTab => {
                app.editing = false;
                app.focus = Pane::Messages;
                app.focus_next(key.code != KeyCode::BackTab);
                Action::None
            }
            _ if wanted == Some(Binding::OpenInEditor) => {
                app.autocomplete = None;
                app.editor_wanted = true;
                Action::None
            }
            _ if wanted == Some(Binding::PasteClipboard) => paste_clipboard(app),
            _ if wanted == Some(crate::keymap::Binding::Newline) => {
                app.composer_insert("\n");
                suggest(app);
                Action::None
            }
            _ if wanted == Some(crate::keymap::Binding::Send) && app.autocomplete.is_some() => {
                accept_autocomplete(app);
                Action::None
            }
            _ if wanted == Some(crate::keymap::Binding::Send) => {
                // the server it is in has not come yet, and until it has there is nowhere to
                // send this but the place that was left
                if app.box_for.is_some() && app.box_for == app.pending_channel {
                    app.notice = Some("that channel is still opening, the words are kept".to_owned());
                    return Action::None;
                }
                let text = app.take_composer();
                app.autocomplete = None;
                app.editing = false;
                // an empty box sends nothing, unless a file is waiting under it: then
                // the file is the message
                if text.trim().is_empty() && app.pending_files.is_empty() {
                    app.cancel_edit();
                    app.editing = true;
                    return Action::None;
                }
                // a post in a forum is a title and a body, and the title is the
                // first line, because asking for two boxes would be a worse trade
                if app.posting.is_some()
                    && let Some(why) = app.read_only()
                {
                    app.notice = Some(why);
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    return Action::None;
                }
                if let Some(forum) = app.posting.take() {
                    let (title, body) = match text.split_once('\n') {
                        Some((title, body)) => (title.trim().to_owned(), body.trim().to_owned()),
                        None => (text.trim().to_owned(), String::new()),
                    };
                    let untagged = app.needs_tag && app.post_tags.is_empty() && !usable_tags(app).is_empty();
                    if title.is_empty() || body.is_empty() || untagged || title.chars().count() > 100 {
                        // the words are not lost: the composer keeps them and the
                        // notice says what is missing
                        app.posting = Some(forum);
                        app.editing = true;
                        app.composer = text;
                        app.composer_at = None;
                        app.notice = Some(if title.is_empty() || body.is_empty() {
                            "a post needs a title line and the post under it".to_owned()
                        } else if untagged {
                            "a post here needs a tag, tab picks one".to_owned()
                        } else {
                            format!("the title is {} characters and discord takes 100", title.chars().count())
                        });
                        return Action::None;
                    }
                    app.editing = false;
                    return Action::CreateForumPost {
                        forum,
                        title,
                        body,
                        tags: std::mem::take(&mut app.post_tags),
                    };
                }
                // a slash command is not a message: it goes to discord as an
                // interaction, with the words after the name as its arguments
                if app.edit_target.is_none()
                    && let Some(action) = own_command(app, text.trim())
                {
                    return action;
                }
                // one that is to be read aloud is a message like any other until it goes
                let aloud = to_say(&text).filter(|_| app.edit_target.is_none()).map(str::to_owned);
                let (text, plain) = match said_instead(text.trim()) {
                    Some(words) => (words, true),
                    None => (text, false),
                };
                if !plain
                    && aloud.is_none()
                    && app.edit_target.is_none()
                    && let Some((name, args)) = split_command(&app.as_sent(&text))
                {
                    if app.barred.is_some() || !app.may(janem_discord::permission::USE_COMMANDS) {
                        let why = app.read_only().unwrap_or_else(|| "commands cannot be used here".to_owned());
                        app.notice = Some(why);
                        app.composer = text;
                        app.composer_at = None;
                        app.editing = true;
                        return Action::None;
                    }
                    app.command_line = text;
                    let id = app.command(&name).map(|command| command.id.clone()).unwrap_or_default();
                    return Action::RunCommand { name, id, args };
                }
                // somewhere that can be read and not written in says so before anything
                // is typed away
                if app.edit_target.is_none()
                    && let Some(why) = app.read_only()
                {
                    app.notice = Some(why);
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    return Action::None;
                }
                if aloud.is_some() && !app.may(janem_discord::permission::SEND_ALOUD) {
                    app.notice = Some("you cannot have a message read aloud here".to_owned());
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    return Action::None;
                }
                let file = !app.pending_files.is_empty() || text.trim() == "/attach" || split_attach(&text).is_some();
                if file && aloud.is_none() && app.edit_target.is_none() && !app.may(janem_discord::permission::ATTACH) {
                    app.notice = Some(NO_FILES.to_owned());
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    return Action::None;
                }
                // a file goes up with the same enter, because remembering a second
                // command for it is exactly the kind of friction this is meant to lose
                // a bare /attach opens the file list, because remembering a path is
                // the friction this is meant to lose
                if text.trim() == "/attach" {
                    app.composer.clear();
                    app.composer_at = None;
                    app.editing = false;
                    app.open_overlay(OverlayKind::Files);
                    return Action::None;
                }
                if let Some((path, content)) = split_attach(&text) {
                    return Action::SendAttachment { paths: vec![path], content };
                }
                // discord refuses a message over its limit, so the box stops short of
                // the refusal and says how far over it is, keeping the words in the box
                // a name goes out as who it is, which is longer than it looks
                let counted = app.as_sent(aloud.as_deref().unwrap_or(&text)).chars().count();
                let most = app.snapshot.limits.message;
                if counted > most {
                    app.notice = Some(format!(
                        "that is {counted} characters and discord takes {most}: trim it or send it as two"
                    ));
                    // the words go back in the box and the box stays open: a refusal
                    // that eats what was typed is worse than the refusal
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    // or it can go as a file, which has no limit to speak of
                    if aloud.is_none() && app.edit_target.is_none() && app.may(janem_discord::permission::ATTACH) {
                        app.editing = false;
                        // which file is known once the answer is yes
                        ask_first(app, "send it as a file", Action::SendAttachment { paths: Vec::new(), content: String::new() });
                    }
                    return Action::None;
                }
                // a channel with a slow mode refuses a message sent too soon after the
                // last one, so the box waits here rather than letting discord say no.
                // an edit is not a new message and is not held by it
                if app.edit_target.is_none() {
                    let channel = app.composer_channel().unwrap_or_default();
                    if let Some(wait) = crate::app::slow_mode_wait(app, &channel) {
                        app.notice = Some(if crate::app::rate_limited(app, &channel) {
                            format!(
                                "discord is holding #{} for {wait}s",
                                app.snapshot.channel_name
                            )
                        } else {
                            format!(
                                "slow mode: {wait}s to wait in #{}",
                                app.snapshot.channel_name
                            )
                        });
                        app.composer = text;
                        app.composer_at = None;
                        app.editing = true;
                        return Action::None;
                    }
                }
                // a send while the socket is down would come back as a raw network
                // error and cost the wait for the reconnect, so the box says what is
                // happening instead and keeps what was written
                if !matches!(app.snapshot.connection, crate::app::Connection::Ready) {
                    let what = if app.pending_files.is_empty() {
                        "the message is kept, enter retries"
                    } else {
                        "the files are kept, enter retries"
                    };
                    app.wrong(format!("not connected - {what}"));
                    app.composer = text;
                    app.composer_at = None;
                    app.editing = true;
                    return Action::None;
                }
                // it goes out now, and that is what the next one waits from
                if app.edit_target.is_none()
                    && let Some(channel) = app.composer_channel()
                {
                    app.last_sent.insert(channel, std::time::Instant::now());
                }
                // files picked from the list go out with whatever was typed above
                // them, which is the whole reason they are held rather than sent at
                // once
                // whoever said one thing is about to say another, so the box stays open
                app.editing = true;
                if let Some(content) = aloud {
                    return Action::Aloud { channel: app.composer_channel().unwrap_or_default(), content };
                }
                if !app.pending_files.is_empty() && app.edit_target.is_none() {
                    return Action::SendAttachment {
                        paths: std::mem::take(&mut app.pending_files),
                        content: text,
                    };
                }
                // the composer either sends a new message or saves an old one, and
                // the line above the box says which
                match app.edit_target.take() {
                    Some(message) => {
                        app.after_edit();
                        Action::Edit { channel: app.composer_channel().unwrap_or_default(), message, body: text }
                    }
                    None => Action::Send(text),
                }
            }
            // a draft with more than one line in it needs a way to walk them, so up and
            // down move the cursor a line and keep the column where the line allows it
            KeyCode::Up => {
                // an empty box has no line above it, so up does what discord does with
                // it and puts the last thing you said back in the box to fix or say again
                if app.composer.is_empty() && app.edit_target.is_none() {
                    if let Some((id, body)) = app.last_mine() {
                        app.start_edit(id, body);
                        app.composer_at = None;
                        return Action::None;
                    }
                    app.notice = Some("nothing of yours in this channel to bring back".to_owned());
                    return Action::None;
                }
                app.composer_move_line(-1);
                Action::None
            }
            KeyCode::Down => {
                app.composer_move_line(1);
                Action::None
            }
            // reading back while writing is most of what a long answer is, so the page
            // keys move the conversation and leave the draft and its cursor alone. only
            // keys that are not letters do it in here
            KeyCode::PageUp | KeyCode::PageDown
                if matches!(
                    app.keymap.lookup(&key),
                    Some(Binding::HalfPageUp | Binding::HalfPageDown)
                ) =>
            {
                half_page(app, app.keymap.lookup(&key) == Some(Binding::HalfPageDown))
            }
            // the cursor moves inside the box, so a typo three words back is three
            // presses away instead of a retype
            KeyCode::Left => {
                app.composer_move(-1);
                follow_word(app);
                Action::None
            }
            KeyCode::Right => {
                app.composer_move(1);
                follow_word(app);
                Action::None
            }
            KeyCode::Home => {
                app.set_composer_cursor(0);
                follow_word(app);
                Action::None
            }
            KeyCode::End => {
                let end = app.composer.chars().count();
                app.set_composer_cursor(end);
                follow_word(app);
                Action::None
            }
            KeyCode::Delete => {
                app.composer_delete();
                suggest(app);
                Action::None
            }
            KeyCode::Backspace => {
                app.composer_backspace();
                suggest(app);
                Action::None
            }
            KeyCode::Char(ch) if !ctrl => {
                app.composer_insert(&ch.to_string());
                suggest(app);
                Action::None
            }
            _ => Action::None,
        };
    }

    // the shared keys come from the keymap, so every one of them can be changed in
    // a file without touching this code. a key that only the composer knows is looked
    // up after the lists, so pressing it out here does the one thing it can rather than
    // nothing at all
    if let Some(binding) = app
        .keymap
        .lookup(&key)
        .or_else(|| app.keymap.lookup_in_composer(&key))
        .or_else(|| app.keymap.lookup_in_emoji_picker(&key))
        .or_else(|| app.keymap.lookup_in_viewer(&key))
    {
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
            && matches!(binding, Binding::PaneNext | Binding::PanePrev)
        {
            app.focus_next(binding == Binding::PaneNext);
            return Action::None;
        }
        return dispatch(app, binding);
    }
    Action::None
}

/// pick the row under the cursor of the popup that is open
/// mark the channel under the keys read, which is the row the chores list had and nothing else
fn read_channel(app: &mut App) -> Action {
    let Some(channel) = app
        .reading_channel()
        .and_then(|id| id.parse::<u64>().ok())
        .map(janem_discord::ChannelId)
    else {
        app.notice = Some("open a channel first".to_owned());
        return Action::None;
    };
    // the badges go now and the line says so, the way the acknowledge key does
    app.notice = Some("marking the channel read".to_owned());
    Action::Chore(janem_discord::Chore::Read(channel))
}

/// the closed threads in the channel under the keys: a list of its own, which is where the
/// chores row for it went
fn archived_threads(app: &mut App) -> Action {
    let Some(channel) = app
        .reading_channel()
        .and_then(|id| id.parse::<u64>().ok())
        .map(janem_discord::ChannelId)
    else {
        app.notice = Some("open a channel first".to_owned());
        return Action::None;
    };
    Action::Ask(janem_discord::Ask::Archived(channel, None))
}

/// leave the server under the keys, which the chores list offered and no key reached. the
/// list is where it was found, so the chord is the way to it; the question it asks is what
/// keeps it from being a key somebody presses by accident, because leaving takes an
/// invitation to undo
pub fn ask_to_leave(app: &mut App) -> Action {
    let Some((id, name)) = app
        .selected_guild()
        .filter(|row| row.id != "dm")
        .map(|row| (row.id.clone(), row.name.clone()))
    else {
        app.notice = Some("there is no server under the keys".to_owned());
        return Action::None;
    };
    if id.parse::<u64>().is_err() {
        app.notice = Some("this is not a server".to_owned());
        return Action::None;
    }
    // one question at a time: another question's answer is dropped, because the row that
    // says yes here is not the row that says yes there
    forget_questions(app);
    app.leaving_server = Some(id);
    app.open_overlay(OverlayKind::Confirm);
    if let Some(overlay) = &mut app.overlay {
        // the confirmation is the one the delete uses, and its rows are the delete's unless
        // they are replaced: leaving is not a delete, and its answer must not read like one
        overlay.items = vec![
            crate::app::OverlayItem {
                label: "no, stay in it".to_owned(),
                key: Some("n".to_owned()),
                description: Some("nothing happens".to_owned()),
            },
            crate::app::OverlayItem {
                label: "yes, leave it".to_owned(),
                key: Some("y".to_owned()),
                description: Some("needs an invitation".to_owned()),
            },
        ];
        overlay.selected = 0;
        overlay.title = Some(format!("leave {name}"));
        // the box's own hint says what a yes does, and the confirmation's says it deletes:
        // nothing here deletes anything, so it says what the keys do instead
        overlay.hint = Some("y leaves it   esc stays".to_owned());
    }
    app.notice = Some(format!("leave {name}? y says yes, esc stays"));
    Action::None
}

/// turn the server's news off, or back on: the row in its list says which way it stands, and
/// this says the same thing in the status line, so a key pressed without the list open still
/// reports what it did
pub fn toggle_server_news(app: &mut App) -> Action {
    let Some(id) = app.selected_guild().filter(|row| row.id != "dm").map(|row| row.id.clone()) else {
        app.notice = Some("there is no server under the keys".to_owned());
        return Action::None;
    };
    let Ok(guild) = id.parse::<u64>().map(janem_discord::GuildId) else {
        app.notice = Some("this is not a server".to_owned());
        return Action::None;
    };
    // off is the level discord calls only mentions, which is what the row calls news off
    let off = app.standings.get(&guild.0).and_then(|now| now.level) == Some(2);
    let level = if off { 0 } else { 2 };
    app.notice = Some(if off { "turning the news for this server back on" } else { "turning the news for this server off" }.to_owned());
    Action::Chore(janem_discord::Chore::ServerNews(guild, level))
}

/// lock the thread under the keys, or open it again. the list offers lock and unlock as two
/// rows for one state that goes both ways; this is the one key for it, and it says which way
/// it went because the row it stands for is whichever of the two the state calls for
pub fn toggle_thread_lock(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("open a thread first".to_owned());
        return Action::None;
    };
    let locked = app.standings.get(&thread.0).is_some_and(|now| now.locked);
    app.notice = Some(if locked { "opening the thread again" } else { "locking the thread" }.to_owned());
    Action::Chore(janem_discord::Chore::Lock(thread, !locked))
}

/// the news levels for the thread under the keys, opened in the box the row opens them in. the
/// server's own levels are a key of their own, one level up
pub fn open_thread_news(app: &mut App) -> Action {
    let rows = thread_news_rows(app);
    if rows.is_empty() {
        app.notice = Some("there is no thread under the keys to tell you about".to_owned());
        return Action::None;
    }
    app.chores = rows;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("notify me".to_owned());
    }
    Action::None
}

/// every property of the thread under the keys in one list, so there is one place to look: its
/// name, its slow mode and its quiet time. picking a row hands off to the same step the separate
/// rows and keys take, so the form is a way in rather than a second way to change anything
/// the thread under the keys, as the snapshot has it, for the values the form says
fn thread_here(app: &App) -> Option<&crate::app::ThreadRow> {
    let id = about_here(app)?.0.to_string();
    app.snapshot.threads.iter().find(|row| row.id == id)
}

/// whether the thread under the keys was posted in a forum, which is the only place a thread
/// carries tags at all
fn in_a_forum(app: &App) -> bool {
    thread_here(app).is_some_and(|row| {
        !row.tags.is_empty()
            || app
                .snapshot
                .channels
                .iter()
                .any(|channel| channel.id == row.parent_id && channel.is_forum)
    })
}

pub fn open_thread_form(app: &mut App) -> Action {
    if about_here(app).is_none() {
        app.notice = Some("open a thread first".to_owned());
        return Action::None;
    }
    // a post in a forum carries the forum's tags and a thread anywhere else carries none, so the
    // row is there exactly where there is something for it to say
    let mut chores = vec![("the name".to_owned(), Action::None)];
    if in_a_forum(app) {
        chores.push(("the tags".to_owned(), Action::None));
    }
    chores.push(("the slow mode".to_owned(), Action::None));
    chores.push(("the quiet time".to_owned(), Action::None));
    app.chores = chores;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("this thread".to_owned());
    }
    Action::None
}

/// the tags a post carries, each to be put on or taken off, in the box the row list opens them in.
/// the rows are the forum's own, so this is the list the post's row opens; a thread read without
/// its forum open has none to offer, and says so rather than opening an empty box
pub fn open_thread_tags(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("open a thread first".to_owned());
        return Action::None;
    };
    let rows = tag_chores(app, janem_discord::ChannelId(thread.0));
    if rows.is_empty() {
        app.notice = Some("the tags are changed from the forum the post was made in".to_owned());
        return Action::None;
    }
    app.chores = rows;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("the tags".to_owned());
    }
    Action::None
}

/// the rooms a person in a call can be moved to, opened in the box the row list opens them in,
/// the way the hush lengths are. the person is the one the keys are on in the call being read
pub fn open_move_rooms(app: &mut App) -> Action {
    let rows = move_rows(app);
    if rows.is_empty() {
        app.notice = Some("there is nobody in a call here to move".to_owned());
        return Action::None;
    }
    // the title says who is going, because the rooms alone do not say whose move this is
    let who = app.voice_members.get(app.voice_index).map(|member| member.name.clone());
    app.chores = rows;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some(match who {
            Some(name) => format!("move {name} to"),
            None => "move to".to_owned(),
        });
    }
    Action::None
}

/// pin the post under the keys in its forum, or take the pin off. the pin sits on the post the
/// cursor is on, so this is the row's own toggle and needs nothing but the keys
pub fn pin_post_under_keys(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("open a thread first".to_owned());
        return Action::None;
    };
    let pinned = app.standings.get(&thread.0).is_some_and(|now| now.pinned);
    app.notice = Some(if pinned { "taking the pin off" } else { "pinning the post" }.to_owned());
    Action::Chore(janem_discord::Chore::PinPost(thread, !pinned))
}

/// forget whatever question was open, so one put away with esc leaves nothing behind for
/// the next answer to be read as. every opener calls this before it sets its own
fn forget_questions(app: &mut App) {
    app.confirming = None;
    app.leaving_server = None;
    app.deleting_thread = None;
}

/// delete the thread under the keys, after asking. deleting cannot be taken back and the
/// thread takes its posts with it, so it asks the way leaving a server does
pub fn ask_to_delete_thread(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("open a thread first".to_owned());
        return Action::None;
    };
    // the name is the thread's own when it is open, and the post's title when the keys are on
    // a post in a forum, because that is what is being deleted
    let name = app
        .thread_open
        .as_ref()
        .filter(|(id, _)| id.parse::<u64>().ok() == Some(thread.0))
        .map(|(_, name)| name.clone())
        .or_else(|| app.snapshot.posts.get(app.post_index).map(|post| post.title.clone()))
        .unwrap_or_else(|| "this thread".to_owned());
    forget_questions(app);
    app.deleting_thread = Some(thread.0.to_string());
    app.open_overlay(OverlayKind::Confirm);
    if let Some(overlay) = &mut app.overlay {
        overlay.selected = 0;
        overlay.title = Some(format!("delete {name}"));
        overlay.hint = Some("y deletes it   esc keeps it".to_owned());
    }
    app.notice = Some(format!("delete {name}? y says yes, esc keeps it"));
    Action::None
}

fn pick_overlay(app: &mut App, kind: OverlayKind) -> Action {
    // the people list is the one overlay where the pick adds a person instead of
    // closing, because picking several is the whole point of it
    if kind == OverlayKind::People {
        return pick_people(app);
    }
    // a pick is a decision, so the list behind the actions is not put back over what the
    // pick opened. the list itself is kept, because a pick that opens somebody's actions is
    // the one case where it does come back
    app.back_to = None;
    let list = app.overlay.clone();
    // the rows of the list being picked from, kept in case the pick opens a second list: going
    // back to it has to put its own rows back with it
    let rows_before = app.chores.clone();
    let picked = app
        .overlay
        .as_ref()
        .and_then(|overlay| overlay.filtered().get(overlay.selected).map(|item| (*item).clone()));
    // the typed line is taken before the overlay closes, since closing it takes the text
    // with it
    let typed = app.overlay.as_ref().map(|overlay| overlay.query.clone()).unwrap_or_default();
    app.close_overlay();
    let action = match kind {
        OverlayKind::Actions => pick_message_action(app, picked.as_ref()),
        // the overlay is closed by now, so the row it was on is read from the copy taken
        // before it went
        OverlayKind::Onboarding => {
            let at = list.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            pick_onboarding(app, at)
        }
        OverlayKind::Poll => pick_poll(app, picked.as_ref()),
        OverlayKind::RowActions => pick_chore(app, picked.as_ref()),
        OverlayKind::Answers => pick_answer(app, picked.as_ref()),
        OverlayKind::Switcher => pick_switcher(app, picked.as_ref()),
        OverlayKind::Threads => pick_thread(app, picked.as_ref()),
        OverlayKind::Palette => pick_palette(app, picked.as_ref()),
        OverlayKind::Confirm => pick_confirm(app, picked.as_ref()),
        OverlayKind::Pins => pick_pin(app, picked.as_ref()),
        OverlayKind::Links => pick_link(app, picked.as_ref()),
        OverlayKind::Inbox => pick_inbox(app, picked.as_ref()),
        OverlayKind::Streams => pick_stream(app, picked.as_ref()),
        OverlayKind::Profile => pick_profile(app, picked.as_ref()),
        // the box asks one channel as the words are typed, and the whole server on enter
        // when tab has turned it to that: the ask is the same one /find makes
        OverlayKind::Search if app.search_scope == crate::app::SearchScope::Server => {
            let words = typed.trim().to_owned();
            let channel = app
                .search_channel
                .clone()
                .or_else(|| app.reading_channel())
                .or_else(|| {
                    app.snapshot
                        .channels
                        .iter()
                        .find(|row| !row.is_category)
                        .map(|row| row.id.clone())
                })
                .and_then(|id| id.parse::<u64>().ok());
            let guild = app
                .selected_guild()
                .filter(|row| row.id != "dm")
                .and_then(|row| row.id.parse::<u64>().ok())
                .map(janem_discord::GuildId);
            match (words.chars().count() >= 2, channel) {
                (false, _) => {
                    app.notice = Some("two letters at least".to_owned());
                    Action::None
                }
                (true, None) => {
                    app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
                    Action::None
                }
                (true, Some(channel)) => {
                    // the found list will say where it looked, when this ask is the one
                    // that comes back
                    app.answers_wanted = Some("this server".to_owned());
                    Action::Ask(janem_discord::Ask::Search {
                        guild,
                        channel: janem_discord::ChannelId(channel),
                        words,
                        page: 0,
                    })
                }
            }
        }
        OverlayKind::Search => pick_search(app, picked.as_ref()),
        OverlayKind::Reactions => pick_reaction(app, picked.as_ref()),
        OverlayKind::Settings => pick_settings(app, picked.as_ref()),
        OverlayKind::Files => pick_files(app, picked.as_ref()),
        OverlayKind::ThreadEdit => pick_thread_edit(app, picked.as_ref()),
        OverlayKind::Downloads => pick_download(app, picked.as_ref()),
        OverlayKind::Folders => pick_folder(app, picked.as_ref()),
        OverlayKind::MoveToFolder => pick_move_folder(app, picked.as_ref()),
        OverlayKind::Choice => pick_choice(app, picked.as_ref()),
        OverlayKind::Accounts => pick_account(app, picked.as_ref()),
        OverlayKind::Looks => {
            if let Some(look) = picked.as_ref().and_then(|item| crate::looks::Look::named(&item.label)) {
                app.keep_look(look);
            }
            Action::None
        }
        OverlayKind::Theme => pick_theme(app, picked.as_ref()),
        OverlayKind::Colours => pick_colour(app, picked.as_ref()),
        OverlayKind::Prompt => pick_prompt(app, &typed),
        OverlayKind::Gifs => gif_enter(app, picked.as_ref(), &typed),
        OverlayKind::Stickers => pick_sticker(app, picked.as_ref()),
        _ => Action::None,
    };
    // a pick that opened somebody's actions remembers the list they were read in, so putting
    // the actions away goes back to it rather than to the message under it
    if app.back_to.is_none()
        && app.overlay.as_ref().is_some_and(|overlay| overlay.kind == OverlayKind::RowActions)
    {
        app.back_to = list.clone();
        app.back_chores = rows_before;
    }
    // a pin picked out of the list lands on the message it names, and the list is a level of
    // its own: putting the message away comes back to the pins rather than to the channel
    if app.back_to.is_none()
        && list.as_ref().is_some_and(|open| open.kind == OverlayKind::Pins)
        && app.overlay.is_none()
    {
        app.back_to = list.clone();
    }
    // a form that a list was opened from stays under it: the list sits over the form rather
    // than replacing it, and dismissing the list comes back to the form. the pick closes the
    // form before it dispatches, so this is the only place left holding it
    let from_form = list
        .as_ref()
        .is_some_and(|open| matches!(open.kind, OverlayKind::Settings | OverlayKind::Profile));
    let opens_list = app.overlay.as_ref().is_some_and(|open| {
        matches!(open.kind, OverlayKind::Colours | OverlayKind::Theme | OverlayKind::Choice | OverlayKind::Looks)
    });
    if from_form && opens_list && app.back_to.is_none() {
        app.back_to = list.clone();
    }
    action
}

/// the keys of the call's card: how loud the person under the cursor is
fn call_audio_key(app: &mut App, key: &KeyEvent) -> Action {
    // the card's own hint says escape closes it, and none of the keys below know about escape, so
    // without this the box stays up over everything with no way to put it away
    if app.keymap.lookup(key) == Some(Binding::Dismiss) {
        app.close_overlay();
        return Action::None;
    }
    match app.keymap.lookup(key) {
        Some(Binding::VoiceLouder) => return call_audio_step(app, true),
        Some(Binding::VoiceQuieter) => return call_audio_step(app, false),
        // the key the channel list uses for the same job, on the person picked in the call,
        // so muting somebody does not mean leaving the card to find the member list
        Some(Binding::VoiceMute) => {
            let Some((name, user, muted)) = app.voice_members.get(app.voice_index).map(|member| {
                (member.name.clone(), member.user_id.parse::<u64>().ok(), member.muted)
            }) else {
                app.notice = Some("nobody in the call is picked".to_owned());
                return Action::None;
            };
            let Some(guild) = app
                .selected_guild()
                .filter(|row| row.id != "dm")
                .and_then(|row| row.id.parse::<u64>().ok())
                .map(janem_discord::GuildId)
            else {
                app.notice = Some("a server mute belongs to a server".to_owned());
                return Action::None;
            };
            let Some(user) = user.map(janem_discord::UserId) else {
                app.notice = Some("that person has no id to mute".to_owned());
                return Action::None;
            };
            let on = !muted;
            app.notice = Some(format!("{} {name}", if on { "muted" } else { "unmuted" }));
            return Action::Chore(janem_discord::Chore::ServerMute(guild, user, on));
        }
        _ => {}
    }
    Action::None
}

/// the keys of the picture viewer, which has a file up and no list
fn viewer_key(app: &mut App, key: &KeyEvent) -> Action {
    // a picture the picture row was given is looked at before it is sent: enter sends it, esc
    // keeps the one that is there
    if let Some(path) = app.pending_avatar.clone() {
        // enter sends it, the way enter saves the line that named the picture, and the keys the
        // viewer already gives to opening a file send it too
        let sends = key.code == KeyCode::Enter
            || matches!(
                app.keymap.lookup_in_viewer(key),
                Some(Binding::ViewerPlay | Binding::OpenSelected)
            );
        match app.keymap.lookup_in_viewer(key) {
            _ if sends => {
                app.pending_avatar = None;
                app.close_overlay();
                return match App::avatar_data_uri(&path) {
                    Ok(data_uri) => Action::EditAvatar { data_uri },
                    Err(reason) => {
                        app.notice = Some(reason);
                        Action::None
                    }
                };
            }
            Some(Binding::Dismiss) => {
                app.pending_avatar = None;
                app.close_overlay();
                return Action::None;
            }
            // looking closer is part of judging the picture; saving it, copying its link,
            // opening it elsewhere and the next file are all about a file, and this is a
            // question about a picture that has not been sent
            Some(Binding::ZoomIn | Binding::ZoomOut | Binding::ZoomToggle) => {}
            _ => return Action::None,
        }
    }
    let files = app.viewer_files();
    let file = files.get(app.viewer_at).cloned();
    match app.keymap.lookup_in_viewer(key) {
        Some(Binding::MoveDown | Binding::PaneNext) => show_file(app, app.viewer_at + 1),
        Some(Binding::MoveUp | Binding::PanePrev) => {
            show_file(app, app.viewer_at.wrapping_sub(1))
        }
        Some(Binding::ZoomIn) => app.viewer_zoom = (app.viewer_zoom + 1).min(2),
        Some(Binding::ZoomOut) => app.viewer_zoom = app.viewer_zoom.saturating_sub(1),
        Some(Binding::ZoomToggle) => app.viewer_zoom = u8::from(app.viewer_zoom == 0),
        Some(Binding::ViewerCopyUrl) => match file.and_then(|file| file.url) {
            Some(url) => return copy_and_say(app, Some(url), "the link to this file"),
            None => app.notice = Some("this file is not on discord yet, so it has no link".to_owned()),
        },
        Some(Binding::ViewerSave) => match file {
            Some(file) => return save_viewed_into(app, file, &App::save_folder()),
            None => app.notice = Some("there is no file up to save".to_owned()),
        },
        Some(Binding::ViewerPlay | Binding::OpenSelected) => {
            // what is on this machine opens from it, and the rest from where discord has it
            let local = |path: &String| std::path::Path::new(path).exists();
            let target = file.and_then(|file| file.path.filter(local).or(file.url));
            match target {
                Some(url) => return Action::OpenUrl { url },
                None => app.notice = Some("there is nothing to play here yet".to_owned()),
            }
        }
        Some(Binding::Dismiss) => app.close_overlay(),
        _ => {}
    }
    Action::None
}

/// put another of the files being looked at up, when there is one there
fn show_file(app: &mut App, at: usize) {
    let files = app.viewer_files();
    let Some(file) = files.get(at) else {
        app.notice = Some(match files.len() {
            0 | 1 => "this is the only file here".to_owned(),
            _ if at == files.len() => "that is the last file".to_owned(),
            _ => "that is the first file".to_owned(),
        });
        return;
    };
    app.viewer_at = at;
    app.viewing = file.path.clone();
    // a new picture opens fitted, whatever the last one was looked at
    app.viewer_zoom = 0;
    let mut overlay = crate::app::Overlay::of(OverlayKind::Viewer, Vec::new());
    overlay.title = Some(file.name.clone());
    app.overlay = Some(overlay);
}

/// save the file in the viewer, from this machine when it is here and from discord when
/// it is not
fn save_viewed_into(app: &mut App, file: crate::app::ViewFile, folder: &std::path::Path) -> Action {
    use crate::app::{DownloadRow, DownloadState};
    if let Some(path) = file.path.filter(|path| std::path::Path::new(path).exists()) {
        let (state, said) = save_downloaded_into(&path, &file.name, folder);
        app.downloads.push(DownloadRow { name: file.name, state });
        app.notice = Some(said);
        return Action::None;
    }
    let (Some(url), Some(id)) = (file.url, app.viewer_message.clone()) else {
        app.notice = Some("that file is not on this machine any more".to_owned());
        return Action::None;
    };
    app.notice = Some(format!("fetching {}", file.name));
    app.downloads.push(DownloadRow { name: file.name.clone(), state: DownloadState::Fetching { got: 0, total: None } });
    app.saving.push((url.clone(), file.name.clone()));
    Action::FetchAttachment { message_id: id, url, filename: file.name }
}

/// pin the emoji under the cursor to the top of the picker, or let it go
fn pin_emoji(app: &mut App) {
    let Some(overlay) = &app.overlay else {
        return;
    };
    let query = overlay.query.clone();
    let Some(emoji) =
        overlay.filtered().get(overlay.selected).and_then(|item| item.description.clone())
    else {
        return;
    };
    app.toggle_pinned_emoji(&emoji);
    // the list is built again in its new order, and the cursor stays on the same emoji
    app.open_overlay(OverlayKind::Reactions);
    if let Some(overlay) = &mut app.overlay {
        overlay.query = query;
        overlay.selected = overlay
            .filtered()
            .iter()
            .position(|item| item.description.as_ref() == Some(&emoji))
            .unwrap_or(0);
    }
}

/// whether a move left the cursor on the row it was on, with nothing there still to open
///
/// the channel under it is already on screen, so asking discord for it again would be a
/// key that looks dead and spends a request
fn at_the_end(app: &App, was: usize) -> bool {
    focused_index(app) == was
        && match selected_channel_action(app) {
            Action::SelectChannel(channel) => app.loaded_channel.as_deref() == Some(&channel),
            Action::None => true,
            _ => false,
        }
}

/// half a page up or down the pane the keys are on
fn half_page(app: &mut App, down: bool) -> Action {
    let was = (focused_index(app), app.reading_into.clone());
    if app.focus != Pane::Messages {
        // half a page of the list the keys are in, not a fixed ten rows: the same key has
        // to move the same part of what is on screen at every size
        let step = half_a_page(app);
        app.move_selection(if down { step } else { -step });
        if at_the_end(app, was.0) {
            app.say(format!("that is the {} of the list", if down { "bottom" } else { "top" }));
            return Action::None;
        }
        return selected_channel_action(app);
    }
    let Some(id) = app.selected_message().map(|row| row.id.clone()) else {
        app.say("nothing here yet");
        return Action::None;
    };
    let into = app.reading_into.take().filter(|(known, _)| *known == id).map(|(_, lines)| lines);
    let (to, into) = app.talk.borrow().half_page(app.message_index, into, down);
    let from = app.message_index;
    app.message_index = to.min(app.snapshot.messages.len() - 1);
    if let Some(action) = at_a_gap(app, from, down) {
        return action;
    }
    let landed = app.snapshot.messages[app.message_index].id.clone();
    app.reading_into = into.map(|lines| (landed.clone(), lines));
    app.talk.borrow_mut().open_on(&landed);
    if (app.message_index, app.reading_into.clone()) != was {
        return Action::None;
    }
    if down {
        app.say("that is the newest message here");
        return Action::None;
    }
    match load_older(app) {
        Action::None => {
            app.say("that is the top of the loaded history");
            Action::None
        }
        older => older,
    }
}

/// how many rows half a page is in the list the keys are in
///
/// a side list keeps its top row for the title, and half of what is left is what the key
/// promises. one row at least, so the key always moves
fn half_a_page(app: &App) -> isize {
    let regions = app.regions.get();
    let area = match app.focus {
        Pane::Guilds => regions.rail,
        Pane::Channels => regions.channels,
        Pane::Members => regions.members,
        Pane::Messages => regions.messages,
    };
    area.height.saturating_sub(1).div_ceil(2).max(1) as isize
}

/// whether a file from outside has a message to go on: not into a box that is up, a post, or
/// a message that has been sent already
fn takes_files(app: &App) -> bool {
    matches!(app.screen, Screen::Main) && app.overlay.is_none() && app.posting.is_none() && app.edit_target.is_none()
}

/// put files from outside under the box
fn paste_files(app: &mut App, files: Vec<String>) -> Action {
    app.editing = true;
    app.focus = Pane::Messages;
    let many = files.len();
    // one that is there already stays there, where picking it again would take it off
    let fresh: Vec<String> = files.into_iter().filter(|path| !app.pending_files.contains(path)).collect();
    let held = fresh.into_iter().filter(|path| app.hold_file(path.clone())).count();
    if held == many {
        let what = if many == 1 { "the file is".to_owned() } else { format!("{many} files are") };
        app.notice = Some(format!("{what} on the message, enter sends"));
    }
    Action::None
}

/// put text from outside where typing is going
fn paste(app: &mut App, text: &str) -> Action {
    if let Screen::Login(sign_in) = &mut app.screen {
        return login_event(sign_in, LoginEvent::Paste(text.into()));
    }
    // a file dropped on the terminal is pasted as its path
    if takes_files(app) {
        let files = crate::outside::files_in(text);
        if !files.is_empty() {
            return paste_files(app, files);
        }
    }
    let text = crate::outside::clean(text);
    if text.is_empty() {
        return Action::None;
    }
    if let Some(overlay) = &mut app.overlay {
        // a filter is one line, and the first line with words on it is the one that was meant
        if overlay.kind.filters() {
            overlay.query.push_str(text.trim_start().lines().next().unwrap_or_default());
            overlay.selected = 0;
            return search_action(app);
        }
        return Action::None;
    }
    app.editing = true;
    app.focus = Pane::Messages;
    app.composer_insert(&text);
    suggest(app);
    Action::None
}

/// put what is on the clipboard in the box
fn paste_clipboard(app: &mut App) -> Action {
    match crate::outside::clipboard() {
        Ok(text) if text.trim().is_empty() => {
            if !takes_files(app) {
                app.notice = Some("there are no words on the clipboard".to_owned());
                return Action::None;
            }
            let files = crate::outside::clipboard_files();
            if !files.is_empty() {
                return paste_files(app, files);
            }
            app.notice = Some("there is nothing on the clipboard to paste".to_owned());
            Action::None
        }
        Ok(text) => paste(app, &text),
        Err(why) => {
            app.notice = Some(why);
            Action::None
        }
    }
}

impl Action {
    /// whether this is a write that is hard to undo, which is the class that asks before it
    /// happens
    ///
    /// the class is named here once rather than listed at every place that has to ask, so a new
    /// member of it is one line and no caller can forget it. what a member is: something that
    /// cannot be taken back by pressing the same key again - leaving a server, closing or
    /// deleting a thread, blocking somebody, taking somebody out of a call or moving them to
    /// another room
    pub fn asks_first(&self) -> bool {
        matches!(
            self,
            Action::Chore(
                janem_discord::Chore::LeaveGuild(_)
                    | janem_discord::Chore::Close(_)
                    | janem_discord::Chore::DeleteThread(_)
                    | janem_discord::Chore::Block(_)
                    | janem_discord::Chore::Move(..)
            )
        )
    }
}

/// do what a binding asks for, on whatever screen is up
///
/// every shared key arrives here, so the file, the key list and the palette all
/// describe what actually happens
fn dispatch(app: &mut App, binding: Binding) -> Action {
    match binding {
        // the composer's own keys are read while typing and never reach here. the line
        // break key is the one worth doing something with out here: the only place a
        // line break means anything is the box, so it opens the box
        Binding::Newline => {
            app.editing = true;
            Action::None
        }
        Binding::Send
        | Binding::Complete
        | Binding::SuggestNext
        | Binding::SuggestPrev => Action::None,
        // and these belong to a popup that reads them itself, so out here they say which
        Binding::PinEmoji => {
            app.notice = Some(format!(
                "that pins an emoji: {} opens the picker",
                app.keymap.first_label(Binding::React)
            ));
            Action::None
        }
        Binding::ViewerCopyUrl
        | Binding::ViewerSave
        | Binding::ViewerPlay
        | Binding::ZoomIn
        | Binding::ZoomOut
        | Binding::ZoomToggle => {
            app.notice = Some(format!(
                "that is a key for a picture: {} opens the one on this message",
                app.keymap.first_label(Binding::ViewAttachment)
            ));
            Action::None
        }
        Binding::HalfPageDown => half_page(app, true),
        Binding::HalfPageUp => half_page(app, false),
        // a draft can be written in the editor from anywhere, and it comes back to the box
        Binding::OpenInEditor => {
            app.focus = Pane::Messages;
            app.editing = true;
            app.editor_wanted = true;
            Action::None
        }
        Binding::PasteClipboard => paste_clipboard(app),
        Binding::RemoveLastAttachment => take_last_file(app),
        Binding::CopyChannelId => copy_channel_id(app),
        Binding::ClearInput => {
            // the box is emptied, nothing else: what was attached is not text and stays
            // until it is taken off by its own key
            if app.composer.is_empty() {
                app.notice = Some("the box is already empty".to_owned());
                return Action::None;
            }
            app.composer.clear();
            app.composer_at = None;
            Action::None
        }
        // the line above the first unread message says how much is new; this is the key
        // that goes there, and the same answer means the two can never disagree
        Binding::JumpUnread => {
            match app.first_unread() {
                Some(at) => {
                    app.focus = Pane::Messages;
                    app.message_index = at;
                    // the notice says what the line above the messages says, so the two
                    // cannot disagree about how much is new: a page that does not hold the
                    // mark cannot count what came before it
                    app.notice = Some(if app.unread_beyond_page() {
                        "more new than this page holds, this is the top of it".to_owned()
                    } else {
                        format!(
                            "{} new since you were last here",
                            app.snapshot.messages.len() - at
                        )
                    });
                }
                None => app.notice = Some("nothing new here: you have read all of it".to_owned()),
            }
            Action::None
        }
        // end is the bottom of the list, and the bottom of this list is the newest
        // message: one key back from reading history, which the box already answers the
        // same way for the end of a line
        Binding::Newest => {
            app.focus = Pane::Messages;
            app.reading_into = None;
            let newest = app.snapshot.messages.len().saturating_sub(1);
            if app.snapshot.messages.is_empty() {
                app.say("nothing here yet");
            } else if app.message_index == newest {
                app.say("that is the newest message here");
            } else {
                app.message_index = newest;
                app.notice = None;
            }
            Action::None
        }
        // a category with five channels under it is five rows to walk past every time,
        // so the list folds: z shuts the one the cursor is in and opens it again
        Binding::Fold => {
            if app.toggle_fold().is_none() {
                app.notice = Some("no category over this row to fold".to_owned());
            }
            Action::None
        }
        // a screen another program has written over is fixed by forgetting every
        // cache and drawing the lot again, which is the caller's job
        Binding::Redraw => Action::Redraw,
        // a stray q should not close the client: ctrl+c still does it at once
        Binding::Quit => {
            ask_first(app, "quit janem", Action::Quit);
            Action::None
        }
        Binding::Compose => {
            // a server that asks questions before it lets anybody write opens those instead of
            // the box, which would only refuse what was typed into it
            if app.snapshot.onboarding_owed {
                app.open_overlay(OverlayKind::Onboarding);
                return Action::None;
            }
            app.editing = true;
            Action::None
        }
        Binding::Help => {
            app.open_overlay(OverlayKind::Keymap);
            Action::None
        }
        Binding::Looks => {
            app.open_overlay(OverlayKind::Looks);
            Action::None
        }
        Binding::NextLook => {
            app.next_look();
            Action::None
        }
        Binding::Settings => {
            app.open_overlay(OverlayKind::Settings);
            Action::None
        }
        Binding::Palette => {
            app.open_overlay(OverlayKind::Palette);
            Action::None
        }
        Binding::Switcher => {
            app.places_wanted = true;
            app.open_overlay(OverlayKind::Switcher);
            // the threads are not in the cache: they are asked for when the list opens,
            // so a thread can be listed beside the channel it hangs off. the dm list has
            // no threads, and asking for a guild with no id would be asking for nothing
            match app.snapshot.guilds.get(app.guild_index) {
                Some(guild) if guild.id != "dm" => Action::FetchThreads {
                    guild: guild.id.clone(),
                },
                _ => Action::None,
            }
        }
        Binding::Inbox => {
            app.open_overlay(OverlayKind::Inbox);
            Action::None
        }
        Binding::Threads => {
            // the dm list has no threads and never will, so the key says where they live
            // rather than opening a box that can only be empty
            match app.snapshot.guilds.get(app.guild_index) {
                Some(guild) if guild.id == "dm" => {
                    app.notice =
                        Some("threads live in a server: pick one on the rail, then press T".to_owned());
                    return Action::None;
                }
                None => {
                    app.notice = Some("no server is open, so there are no threads to list".to_owned());
                    return Action::None;
                }
                Some(_) => {}
            }
            app.open_overlay(OverlayKind::Threads);
            // a list of threads is only as good as the threads that have been asked for,
            // so opening it asks again: the server answers with what is active now, and a
            // thread that started an hour ago should not need a restart to appear
            match app.snapshot.guilds.get(app.guild_index) {
                Some(guild) => Action::FetchThreads {
                    guild: guild.id.clone(),
                },
                None => Action::None,
            }
        }
        Binding::MoveDown => {
            let was = focused_index(app);
            app.move_selection(1);
            if let Some(action) = at_a_gap(app, was, true) {
                return action;
            }
            if at_the_end(app, was) {
                app.say(match app.focus {
                    Pane::Messages => "that is the newest message here".to_owned(),
                    _ => "that is the bottom of the list".to_owned(),
                });
                return Action::None;
            }
            selected_channel_action(app)
        }
        Binding::MoveUp => {
            let older = load_older(app);
            let was = focused_index(app);
            app.move_selection(-1);
            if let Some(action) = at_a_gap(app, was, false) {
                return action;
            }
            match older {
                Action::None => {
                    // a key that could not move says where the end is, rather than
                    // looking like it was never pressed
                    if at_the_end(app, was) {
                        app.notice = Some(match app.focus {
                            Pane::Messages => "that is the top of the loaded history".to_owned(),
                            _ => "that is the top of the list".to_owned(),
                        });
                        return Action::None;
                    }
                    selected_channel_action(app)
                }
                action => action,
            }
        }
        // the panes are side by side, so going right from the last one goes nowhere. tab is the
        // key that goes round, and it is dealt with where the key is known
        Binding::PaneNext => {
            if app.focus == Pane::Members {
                app.notice = Some("that is the last pane, tab goes round to the first".to_owned());
            } else {
                app.focus_next(true);
            }
            Action::None
        }
        Binding::PanePrev => {
            if app.focus == Pane::Guilds {
                app.notice = Some("that is the first pane, shift+tab goes round to the last".to_owned());
            } else {
                app.focus_next(false);
            }
            Action::None
        }
        Binding::ChannelPrev => step_channel(app, -1),
        Binding::ChannelNext => step_channel(app, 1),
        Binding::NextUnread => Action::NextUnread,
        Binding::Back => {
            let reading = app.reading_channel().unwrap_or_default();
            // out of a thread or a post the way back is the channel it is in
            if app.thread_open.is_some() || app.forum.is_some() {
                let action = dispatch(app, Binding::Dismiss);
                app.notice = Some("back to the channel".to_owned());
                return action;
            }
            match app.trail.iter().rev().find(|(_, channel)| *channel != reading).cloned() {
                Some((guild, channel)) => go_to(app, &guild, &channel),
                None => {
                    app.notice = Some("you have not been anywhere else yet".to_owned());
                    Action::None
                }
            }
        }
        Binding::RowActions => open_chores(app),
        // a closed folder under the cursor is the thing to open
        Binding::Open if app.focus == Pane::Guilds && in_closed_folder(app) => toggle_folder(app),
        Binding::Open => {
            // your own card says what your bio is, and that only comes from the profile
            let mine = app.focus == Pane::Members
                && app.snapshot.members.get(app.member_index).is_some_and(|member| member.id == app.snapshot.me_id);
            // enter on a message that has a thread opens the thread. the menu is still on the
            // key that asks for the actions, so nothing is lost, and a message with no thread
            // keeps the menu it had
            if app.focus == Pane::Messages {
                return open_message(app);
            }
            app.open_overlay(match app.focus {
                Pane::Messages => OverlayKind::Actions,
                Pane::Members => OverlayKind::Profile,
                Pane::Guilds => {
                    app.focus = Pane::Channels;
                    return Action::None;
                }
                Pane::Channels => return go_in(app),
            });
            if mine {
                Action::OwnProfile { guild: app.selected_guild().map(|guild| guild.id.clone()) }
            } else {
                Action::None
            }
        }
        Binding::React => {
            if app.selected_message().is_none() {
                app.notice = Some("there is no message under the cursor".to_owned());
                return Action::None;
            }
            let bare = app.selected_message().is_some_and(|message| message.reacted.is_empty());
            if bare && !app.may(janem_discord::permission::REACT) {
                app.notice = Some("you cannot react here".to_owned());
                return Action::None;
            }
            app.open_overlay(OverlayKind::Reactions);
            Action::None
        }
        Binding::Pins => match app.reading_channel() {
            Some(channel) => {
                app.pins_wanted = true;
                Action::FetchPins { channel }
            }
            None => {
                app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
                Action::None
            }
        },
        Binding::Search => {
            // what was found last time may have been somewhere else
            app.snapshot.search_results.clear();
            // where the box was opened, kept for a search that goes to the whole server
            app.search_channel = app.reading_channel();
            app.open_overlay(OverlayKind::Search);
            Action::None
        }
        Binding::Stickers => {
            app.open_overlay(OverlayKind::Stickers);
            Action::FetchStickers { guild: app.selected_guild().map(|row| row.id.clone()) }
        }
        Binding::Gifs => {
            // the picker opens on what is trending, so it is never an empty box
            app.gif_searched = Some(String::new());
            app.open_overlay(OverlayKind::Gifs);
            Action::SearchGifs { query: String::new() }
        }
        Binding::MembersMore => {
            // only the member list has more to load
            if app.focus != Pane::Members {
                app.notice = Some(
                    "n loads more members, and the member list is its own pane: h and l move between panes"
                        .to_owned(),
                );
                return Action::None;
            }
            let guild = app.snapshot.guilds.get(app.guild_index).map(|row| row.id.clone());
            let after = app.snapshot.members.last().map(|member| member.id.clone());
            match guild {
                Some(guild) if guild != "dm" => Action::FetchMembers { guild, after, query: None },
                _ => {
                    app.notice = Some("a dm has no member list".to_owned());
                    Action::None
                }
            }
        }
        Binding::VoiceMute => {
            if let Some(row) = app.voice_members.get_mut(app.voice_index) {
                row.local_muted = !row.local_muted;
                let muted = row.local_muted;
                let user_id = row.user_id.clone();
                Action::MutePerson { user_id, muted }
            } else {
                app.notice = Some("nobody is in the call yet, v joins a voice channel".to_owned());
                Action::None
            }
        }
        Binding::VoiceLouder => voice_volume(app, true),
        Binding::VoiceQuieter => voice_volume(app, false),
        Binding::VoiceNext => {
            if app.voice_members.is_empty() {
                app.notice = Some("nobody is in the call yet, v joins a voice channel".to_owned());
                return Action::None;
            }
            app.voice_index = (app.voice_index + 1) % app.voice_members.len();
            Action::None
        }
        Binding::VoicePrev => {
            if app.voice_members.is_empty() {
                app.notice = Some("nobody is in the call yet, v joins a voice channel".to_owned());
                return Action::None;
            }
            app.voice_index =
                (app.voice_index + app.voice_members.len() - 1) % app.voice_members.len();
            Action::None
        }
        Binding::OpenSelected => open_selected(app),
        Binding::MuteChannel => open_mute_lengths(app),
        Binding::CloseThread => close_thread(app),
        Binding::ArchivedThreads => archived_threads(app),
        Binding::ReadChannel => read_channel(app),
        Binding::LeaveServer => ask_to_leave(app),
        Binding::ServerNews => toggle_server_news(app),
        Binding::LockThread => toggle_thread_lock(app),
        Binding::PinPost => pin_post_under_keys(app),
        Binding::MoveToRoom => open_move_rooms(app),
        Binding::ThreadNews => open_thread_news(app),
        Binding::MentionsInbox => Action::Ask(janem_discord::Ask::Mentions(None)),
        Binding::DeleteThread => ask_to_delete_thread(app),
        Binding::QuietThread => open_quiet_lengths(app),
        Binding::ServerLevels => open_server_levels(app),
        Binding::ServerMute => server_mute_under_keys(app),
        Binding::ServerDeafen => server_deafen_under_keys(app),
        Binding::Disconnect => disconnect_under_keys(app),
        Binding::RingAgain => ring_again(app),
        Binding::ThreadPace => open_pace_lengths(app),
        Binding::OwnProfile => open_own_card(app),
        // a key of one overlay's own: out in the lists there is no row of the inbox to take
        // anything off, so it says where it does work
        // a poll's list is the only place an answer is under the cursor, so out here the key
        // says where it does work rather than ticking nothing
        Binding::TickPoll => {
            app.notice =
                Some("that ticks an answer: the poll's list opens from the message's actions".to_owned());
            Action::None
        }
        // the two halves are halves of your own card, so out in the lists there is nothing for
        // the key to ask
        Binding::OtherHalf => {
            app.notice = Some(format!(
                "that asks the other half of your card: {} opens it",
                app.keymap.first_label(Binding::OwnProfile)
            ));
            Action::None
        }
        Binding::ForgetRow => {
            app.notice = Some(format!(
                "that takes a row off the inbox: {} opens it",
                app.keymap.first_label(Binding::Inbox)
            ));
            Action::None
        }
        Binding::FollowThread => {
            let Some(thread) = about_here(app) else {
                app.notice = Some("there is no thread under the keys to follow".to_owned());
                return Action::None;
            };
            // the same key does both, because a bell is a thing you ring and ring again
            let followed = app.standings.get(&thread.0).is_some_and(|now| now.followed);
            Action::Chore(janem_discord::Chore::Follow(thread, !followed))
        }
        Binding::Acknowledge => {
            let guild = app.snapshot.guilds.get(app.guild_index).map(|row| row.id.clone());
            match guild {
                Some(guild) if guild != "dm" => {
                    // the badges go now, the same way a single channel's does
                    for row in &mut app.snapshot.channels {
                        row.unread = false;
                        row.mentions = 0;
                    }
                    if let Some(row) = app.snapshot.guilds.get_mut(app.guild_index) {
                        row.unread = 0;
                        row.mentions = 0;
                    }
                    // the badges go now and the line says so, the way every other key that
                    // changes something says what it changed
                    app.notice = Some("marking the server read".to_owned());
                    Action::AckGuild { guild }
                }
                _ => {
                    app.notice = Some("a dm has nothing to mark read".to_owned());
                    Action::None
                }
            }
        }
        Binding::PreviewBig => {
            // S makes the watched share take most of the screen, and pressing it again
            // puts it back in the corner
            if app.preview.is_none() {
                app.notice = Some("nothing is being shared, so there is nothing to enlarge".to_owned());
                return Action::None;
            }
            app.preview_big = !app.preview_big;
            app.notice = Some(if app.preview_big {
                "the share fills the screen, S puts it back".to_owned()
            } else {
                "the share is small again".to_owned()
            });
            Action::None
        }
        Binding::ForumFilter => {
            // F narrows a forum's posts to one of its tags, one press per tag, and a
            // press after the last one shows everything again
            if app.forum.is_none() {
                app.notice = Some("F filters a forum: open one first".to_owned());
                return Action::None;
            }
            if app.forum_tag_list.is_empty() {
                app.notice = Some("this forum has no tags".to_owned());
                return Action::None;
            }
            let next = match &app.post_filter {
                None => Some(app.forum_tag_list[0].clone()),
                Some(current) => {
                    let at = app
                        .forum_tag_list
                        .iter()
                        .position(|(id, _)| id == current)
                        .map(|index| index + 1)
                        .unwrap_or(0);
                    app.forum_tag_list.get(at).cloned()
                }
            };
            app.post_filter = next.as_ref().map(|(id, _)| id.clone());
            app.sift_posts();
            app.post_index = 0;
            app.older_dry = (0, 0);
            app.notice = Some(match &next {
                Some((_, name)) => format!("showing posts tagged {name}"),
                None => "showing every post".to_owned(),
            });
            Action::None
        }
        Binding::ShareScreen => {
            // s shares the screen into the call and stops it again. one key, two
            // directions, and the status line says which one just happened
            if app.voice.is_none() {
                app.notice =
                    Some("s shares your screen: join a voice channel first".to_owned());
                return Action::None;
            }
            let on = !app.sharing;
            app.sharing = on;
            app.voice_state = if on {
                "sharing your screen".to_owned()
            } else {
                "stopped sharing".to_owned()
            };
            Action::ShareScreen { on }
        }
        Binding::PaneWider => {
            app.resize_pane(true);
            Action::None
        }
        Binding::PaneNarrower => {
            app.resize_pane(false);
            Action::None
        }
        Binding::PaneHide => {
            let said = app.toggle_pane();
            app.say(said);
            Action::None
        }
        Binding::VoiceDeafen => {
            let on = !app.deafened();
            app.deafened_set(on);
            Action::Deafen { on }
        }
        // out of a call there is no camera to turn on, and the same letter with shift is the
        // themes, which is what whoever pressed this was after
        Binding::Camera if app.voice.is_none() => dispatch(app, Binding::Looks),
        Binding::Camera => {
            // the camera is the screen share's twin: the same stream, the same three
            // gateway frames, a different place for the picture to come from
            let on = !app.camera;
            app.camera = on;
            app.voice_state = if on {
                "camera on".to_owned()
            } else {
                "camera off".to_owned()
            };
            Action::Camera { on }
        }
        Binding::AttachFile => {
            // the file picker, without typing /attach first: sending a file is a thing
            // people do all day and a command is a thing to remember
            if !app.may(janem_discord::permission::ATTACH) {
                app.notice = Some(NO_FILES.to_owned());
                return Action::None;
            }
            app.open_overlay(OverlayKind::Files);
            Action::None
        }
        Binding::NoiseFilter => {
            // the filter is the one part of a call with nothing to look at, so it is
            // flipped from where the call is listed rather than from the settings list
            if app.voice.is_none() {
                app.notice =
                    Some("f flips the noise filter: join a voice channel first".to_owned());
                return Action::None;
            }
            let on = app.toggle_noise();
            Action::SetNoiseSuppression { on }
        }
        Binding::Voice => {
            // v joins the voice channel under the cursor, and leaves when there is
            // already a call going: one key, two directions, whichever makes sense
            if app.voice.is_some() {
                app.out_of_call();
                app.voice_state = "left voice".to_owned();
                return Action::JoinVoice { channel: None };
            }
            // the id is taken out before the app is written to, since the row is
            // borrowed from the app
            let wanted = app
                .selected_channel()
                .filter(|channel| channel.is_voice || app.snapshot.calls.contains(&channel.id))
                .map(|channel| channel.id.clone());
            match wanted {
                Some(_) if app.shut_out().is_some() => {
                    app.notice = app.shut_out();
                    Action::None
                }
                Some(id) => {
                    if !app.may(janem_discord::permission::SPEAK) {
                        app.notice = Some("you can listen there but not speak".to_owned());
                    }
                    app.voice = Some(id.clone());
                    app.voice_state = "joining voice".to_owned();
                    Action::JoinVoice { channel: Some(id) }
                }
                _ => {
                    let list = app.keymap.keys_label(Binding::RowActions);
                    app.notice = Some(if app.selected_guild().is_some_and(|row| row.id == "dm") {
                        format!("there is no call here: {list} has one to start")
                    } else {
                        "v joins a voice channel: put the cursor on one first".to_owned()
                    });
                    Action::None
                }
            }
        }
        Binding::ThreadNew => {
            // in a forum the new thing is a post, and a post needs a title, so the
            // composer asks for one before it sends anything
            if let Some((forum, name)) = app.forum.clone() {
                app.posting = Some(forum);
                if let Some(why) = app.read_only() {
                    (app.posting, app.notice) = (None, Some(why));
                    return Action::None;
                }
                let forum = app.posting.take().unwrap_or_default();
                app.start_post(forum);
                app.notice = Some(format!(
                    "a post in {name}: the first line is the title, alt+enter for a new line, the rest is the post"
                ));
                return Action::None;
            }
            create_thread(app)
        }
        Binding::ThreadOpen => open_thread(app),
        Binding::ThreadEdit => edit_thread(app),
        Binding::Downloads => show_downloads(app),
        Binding::Debug => {
            app.open_overlay(OverlayKind::Debug);
            Action::None
        }
        Binding::ViewAttachment => view_attachment(app),
        Binding::Folders => {
            app.open_overlay(OverlayKind::Folders);
            Action::None
        }
        Binding::MoveToFolder => move_to_folder(app),
        Binding::FoldFolder => toggle_folder(app),
        Binding::Streams => {
            app.open_overlay(OverlayKind::Streams);
            Action::None
        }
        Binding::CallAudio => {
            app.open_overlay(OverlayKind::CallAudio);
            Action::None
        }
        Binding::PaneFilter => {
            // a prompt rather than a mode of its own: the typed box already exists and
            // already knows how to take a line and give it back
            app.filtering_channels = true;
            app.open_overlay(OverlayKind::Prompt);
            if let Some(overlay) = &mut app.overlay {
                overlay.title = Some("filter the channels".to_owned());
                // starts empty, so pressing enter on a fresh box puts the whole list back
                overlay.query = String::new();
            }
            Action::None
        }
        Binding::MessageEdit => edit_selected(app),
        Binding::MessageDelete => delete_selected(app),
        Binding::MessageReply => {
            match app.snapshot.messages.get(app.message_index) {
                Some(message) => {
                    let to = (message.id.clone(), message.author.clone());
                    app.start_reply(to);
                }
                None => {
                    app.notice = Some("there is no message under the cursor".to_owned());
                }
            }
            Action::None
        }
        Binding::PushToTalk => {
            if app.voice.is_none() {
                app.notice = Some("join a call first, v joins the channel under the cursor".to_owned());
                return Action::None;
            }
            // holding is what the key is for, but only a terminal that reports the
            // release can do it; otherwise one press is one toggle
            if app.hold_to_talk {
                app.mic_open = true;
                app.notice = Some("microphone open, let go to stop".to_owned());
                Action::Talking { on: true }
            } else {
                app.mic_open = !app.mic_open;
                app.notice = Some(if app.mic_open {
                    "microphone open".to_owned()
                } else {
                    "microphone shut, the call still hears silence".to_owned()
                });
                Action::Talking { on: app.mic_open }
            }
        }
        Binding::Leader => {
            app.leader = true;
            app.leader_typed.clear();
            app.open_overlay(OverlayKind::Leader);
            Action::None
        }
        Binding::Dismiss => {
            // a pin list is a level of its own: the message a pin jumped to goes back to the
            // list it was picked from, the way a person's actions go back to the list they
            // were read in
            if app.overlay.is_none()
                && let Some(back) = app.back_to.take().filter(|back| back.kind == OverlayKind::Pins)
            {
                app.overlay = Some(back);
                return Action::None;
            }
            if app.thread_open.take().is_some() {
                // leaving a thread goes to the channel it hangs off rather than to
                // whichever channel happened to be open when the thread was entered: a
                // thread picked out of the switcher was entered from somewhere else
                if let Some((parent, _)) = app.snapshot.thread_parent.clone()
                    && let Some(index) =
                        app.snapshot.channels.iter().position(|row| row.id == parent)
                {
                    app.channel_index = index;
                    return Action::SelectChannel(parent);
                }
                return Action::None;
            }
            // a forum's post list is one step in, so esc goes back to the channels
            if app.forum.is_some() {
                app.leave_forum();
                app.loaded_channel = None;
                return Action::None;
            }
            app.notice = None;
            app.focus = match app.focus {
                Pane::Members => Pane::Messages,
                Pane::Messages => Pane::Channels,
                Pane::Channels | Pane::Guilds => Pane::Guilds,
            };
            Action::None
        }
    }
}

/// what this terminal window calls itself: where it is, and how much is waiting
fn window_title(app: &App) -> String {
    let mut title = format!("janem - #{}", app.snapshot.channel_name);
    let waiting: u32 = app.snapshot.guilds.iter().map(|guild| guild.unread).sum();
    if waiting > 0 {
        title.push_str(&format!(" ({waiting})"));
    }
    title
}

/// a settings row that does something when it is picked
fn pick_settings(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    match item.label.as_str() {
        "talk key" => app.capture_talk_key(),
        "reload keys" => {
            app.reload_keymap();
            app.open_overlay(OverlayKind::Settings);
        }
        "account" => app.open_overlay(OverlayKind::Accounts),
        "theme" => app.open_overlay(OverlayKind::Looks),
        "single colours" => app.open_overlay(OverlayKind::Theme),
        "scenery" => {
            let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            app.toggle_scenery();
            app.open_overlay(OverlayKind::Settings);
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
        }
        "notifications" => app.choose(crate::app::Choice::Notifications),
        "noise filter" => {
            let on = app.toggle_noise();
            return Action::SetNoiseSuppression { on };
        }
        row @ ("24 hour time" | "pictures" | "send typing" | "one click opens") => {
            let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            app.toggle_setting(row);
            app.open_overlay(OverlayKind::Settings);
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
        }
        "motion" => {
            // the list is open and the row is the same row, so it is changed in place
            app.toggle_motion();
            let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            app.open_overlay(OverlayKind::Settings);
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
        }
        "images" => {
            // the levels are stepped where the row is, rather than in a list of their own
            let said = app.cycle_pictures(1);
            app.notice = Some(said);
            let at = app.overlay.as_ref().map(|overlay| overlay.selected).unwrap_or(0);
            app.open_overlay(OverlayKind::Settings);
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
        }
        "status" => app.choose(crate::app::Choice::Status),
        "custom status" => app.edit_activity(),
        "messages kept" => app.choose(crate::app::Choice::Cache),
        "sign out" => return ask_to_sign_out(app, OverlayKind::Settings),
        // every other row is a fact about the running client, not a setting
        _ => {}
    }
    Action::None
}

/// the sign-out row asks before it does anything, and asks from wherever it was pressed
///
/// the card of your own account and the settings both offer it, so the second press has
/// to put the same list back up rather than moving the person somewhere else
fn ask_to_sign_out(app: &mut App, from: OverlayKind) -> Action {
    if app.confirm_signout {
        app.confirm_signout = false;
        app.close_overlay();
        return Action::SignOut;
    }
    app.confirm_signout = true;
    app.open_overlay(from);
    Action::None
}

/// what enter does in the list of colours: opens the palette for that token
fn pick_theme(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(token) = crate::theme::Token::ALL
        .iter()
        .copied()
        .find(|token| token.name() == item.label)
    else {
        return Action::None;
    };
    app.choosing_token = Some(token);
    app.open_overlay(OverlayKind::Colours);
    Action::None
}

/// set one token to the colour picked, write it down, and go back to the list so more
/// than one can be changed without walking back through settings each time
fn pick_colour(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(token) = app.choosing_token else {
        return Action::None;
    };
    let Some(color) = crate::theme::parse_color(&item.label) else {
        app.notice = Some(format!("{} is not a colour", item.label));
        return Action::None;
    };
    app.theme.set(token, color);
    let saved = app.save_theme(token, &item.label);
    let said = app.notice.take();
    app.notice = Some(match said {
        Some(problem) => problem,
        None if saved => format!("{} is now {}", token.name(), item.label),
        None => format!("{} is now {}, for this run only", token.name(), item.label),
    });
    app.open_overlay(OverlayKind::Theme);
    Action::None
}

/// what enter does in the account list
///
/// the row's key is the account id, so picking a name switches to that account even
/// when two of them are called the same thing
fn pick_account(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    match item.key.as_deref() {
        Some(id) if app.settings.account.as_deref() != Some(id) => {
            Action::SwitchAccount { account: id.to_owned() }
        }
        // the account already in use is not a dead end: it says so and stays put
        Some(_) => {
            app.notice = Some("that is the account you are signed in as".to_owned());
            Action::None
        }
        None => Action::AddAccount,
    }
}

/// take the value picked from a setting's list and put it to work
fn pick_choice(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    match app.apply_choice(&item.label) {
        Some(status) => Action::SetPresence { status, activity: app.settings.activity.clone() },
        None => Action::None,
    }
}

/// what enter does in the sticker picker: sends the one under the cursor
fn pick_sticker(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    // the row shows the sticker's line, and the id is looked up by it, so nothing on
    // screen is a column of numbers
    let found = app
        .snapshot
        .stickers
        .iter()
        .find(|(line, _)| line == &item.label)
        .map(|(_, id)| id.clone());
    match found {
        Some(id) => Action::SendSticker { sticker: id },
        None => {
            app.notice = Some("that sticker is not loaded, press G again".to_owned());
            Action::None
        }
    }
}

/// what enter does in the gif picker
///
/// typing a new search and pressing enter searches; pressing enter on the search
/// that is already showing sends the gif under the cursor. one key for both jobs,
/// with no hidden mode.
/// move along the gif picker's strip: what is trending first, then each kind the server
/// offered, and the search follows the one now under the eye
fn gif_along_strip(app: &mut App, step: isize) -> Action {
    let kinds: Vec<String> = std::iter::once(String::new())
        .chain(app.snapshot.gif_categories.iter().cloned())
        .collect();
    let now = app
        .overlay
        .as_ref()
        .map(|overlay| overlay.query.trim().to_owned())
        .unwrap_or_default();
    let at = kinds.iter().position(|kind| kind.eq_ignore_ascii_case(&now)).unwrap_or(0) as isize;
    let next = (at + step).rem_euclid(kinds.len() as isize) as usize;
    let query = kinds[next].clone();
    app.gif_searched = Some(query.clone());
    if let Some(overlay) = &mut app.overlay {
        overlay.query = query.clone();
    }
    Action::SearchGifs { query }
}

fn gif_enter(app: &mut App, picked: Option<&crate::app::OverlayItem>, typed: &str) -> Action {
    if app.gif_searched.as_deref() != Some(typed) {
        app.gif_searched = Some(typed.to_owned());
        return Action::SearchGifs { query: typed.to_owned() };
    }
    // nothing came back for these words, so there is no row to send: enter asks the same
    // question again rather than doing nothing at all, which is what a search that failed
    // on the way home leaves you with
    let Some(item) = picked else {
        app.notice = Some("looking again".to_owned());
        return Action::SearchGifs { query: typed.to_owned() };
    };
    match item.description.clone() {
        Some(url) if url.starts_with("http") => Action::Send(url),
        _ => Action::None,
    }
}

/// whether an answer is longer than discord takes, and what to say about it
///
/// the answer comes back with the count rather than being cut: a word taken off the end is
/// the person's word changed without being told
fn too_long(text: &str, most: usize) -> Option<String> {
    let counted = text.trim().chars().count();
    (counted > most).then(|| format!("that is {counted} characters and discord takes {most}"))
}

/// the prompt again, with the reason it was refused, so the answer can be fixed where it was
/// typed instead of being found again on the card
fn again(app: &mut App, title: &str, typed: &str, reason: &str) {
    app.open_overlay(OverlayKind::Prompt);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some(title.to_owned());
        overlay.query = typed.to_owned();
        overlay.hint = Some(reason.to_owned());
    }
}

/// take the typed custom status and put it to work
fn pick_prompt(app: &mut App, text: &str) -> Action {
    let action = answer_prompt(app, text);
    // a refused answer keeps the prompt up with the reason in its own line, so the card only
    // comes back once the prompt is done with: a prompt about one field is not a reason to
    // lose the card, and a refusal is not a reason to hide why
    let still_asking = app
        .overlay
        .as_ref()
        .is_some_and(|overlay| overlay.kind == OverlayKind::Prompt);
    if !still_asking {
        app.return_to_card();
    }
    action
}

/// what an answer to the open prompt does
fn answer_prompt(app: &mut App, text: &str) -> Action {
    // a prompt about a server answers for the server it was opened in, not for whichever one
    // the rail has been moved to since
    let opened = app.prompt_guild.take();
    // the channel list's filter: what was typed narrows the list, and an empty line
    // takes the narrowing off again
    if std::mem::take(&mut app.filtering_channels) {
        let wanted = plain(text.trim());
        app.channel_filter = (!wanted.is_empty()).then_some(wanted);
        // the cursor goes to the first channel that is still there, so the list is never
        // narrowed to nothing with the cursor somewhere unseen
        if app.channel_filter.is_some()
            && !app.snapshot.channels.get(app.channel_index).is_some_and(|row| {
                !row.is_category && plain(&row.name).contains(
                    app.channel_filter.as_deref().unwrap_or_default(),
                )
            })
        {
            let first = app.snapshot.channels.iter().position(|row| {
                !row.is_category && plain(&row.name).contains(
                    app.channel_filter.as_deref().unwrap_or_default(),
                )
            });
            match first {
                Some(at) => app.channel_index = at,
                None => app.notice = Some("nothing in this server matches that".to_owned()),
            }
        }
        return Action::None;
    }
    // a prompt opened to name a folder answers that, and the whole list goes back because
    // discord replaces the folders rather than patching one of them
    if let Some(at) = app.naming_folder.take() {
        let name = text.trim();
        if name.is_empty() {
            app.notice = Some("a folder keeps the name it had, that was empty".to_owned());
            return Action::None;
        }
        let name: String = name.chars().take(100).collect();
        let next = app
            .folders
            .iter()
            .filter_map(|folder| folder.id.as_deref())
            .filter_map(|id| id.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let Some(folder) = app.folders.get_mut(at) else {
            return Action::None;
        };
        folder.name = Some(name);
        if folder.id.is_none() {
            folder.id = Some(next.to_string());
        }
        return Action::SetFolders { folders: app.folders.clone() };
    }
    // a prompt opened to change your own bio answers that, and an empty line clears it
    if std::mem::take(&mut app.editing_bio) {
        let bio = text.trim().to_owned();
        if let Some(said) = too_long(&bio, 190) {
            app.editing_bio = true;
            again(app, "your bio", text, &said);
            return Action::None;
        }
        return Action::EditBio { bio };
    }
    // a prompt opened to set your picture answers with its path, and the file is read
    // here so a path that does not open says so instead of sending nothing
    if std::mem::take(&mut app.editing_avatar) {
        return match crate::app::App::avatar_data_uri(text) {
            // the picture is looked at before it is sent, and the viewer's enter sends it
            Ok(_) => {
                app.preview_avatar(text);
                Action::None
            }
            Err(reason) => {
                app.editing_avatar = true;
                again(app, "the path to your picture", text, &reason);
                Action::None
            }
        };
    }
    // a prompt opened to change the pronouns this server shows answers that, and an
    // empty line clears them
    if std::mem::take(&mut app.editing_guild_pronouns) {
        let Some(guild) = opened.clone().or_else(|| app.selected_guild().map(|row| row.id.clone())) else {
            app.notice = Some("guild pronouns belong to a server".to_owned());
            return Action::None;
        };
        let pronouns = text.trim().to_owned();
        if let Some(said) = too_long(&pronouns, 40) {
            app.editing_guild_pronouns = true;
            app.prompt_guild = Some(guild);
            again(app, "your pronouns here", text, &said);
            return Action::None;
        }
        return Action::GuildPronouns { guild, pronouns };
    }
    // a prompt opened to change your nickname answers that, and it belongs to the server
    // that is open, which is the one the card was drawn in
    if std::mem::take(&mut app.editing_nickname) {
        let Some(guild) = opened.clone().or_else(|| app.selected_guild().map(|row| row.id.clone())) else {
            app.notice = Some("a nickname belongs to a server".to_owned());
            return Action::None;
        };
        let nick = text.trim().to_owned();
        if let Some(said) = too_long(&nick, 32) {
            app.editing_nickname = true;
            app.prompt_guild = Some(guild);
            again(app, "your nickname here", text, &said);
            return Action::None;
        }
        return Action::Nickname { guild, nick };
    }
    // a prompt opened to change your own pronouns answers that, and an empty line clears them
    if std::mem::take(&mut app.editing_pronouns) {
        let pronouns = text.trim().to_owned();
        if let Some(said) = too_long(&pronouns, 40) {
            app.editing_pronouns = true;
            again(app, "your pronouns", text, &said);
            return Action::None;
        }
        return Action::EditPronouns { pronouns };
    }
    // a prompt opened to change your own name answers that, and nothing else
    if std::mem::take(&mut app.renaming_self) {
        let name = text.trim();
        if name.is_empty() {
            app.renaming_self = true;
            again(app, "your name across discord", text, "a name cannot be empty");
            return Action::None;
        }
        if let Some(said) = too_long(name, 32) {
            app.renaming_self = true;
            again(app, "your name across discord", text, &said);
            return Action::None;
        }
        return Action::EditDisplayName { name: name.to_owned() };
    }
    // a prompt opened to rename a thread answers that, not the custom status
    if let Some(thread) = app.renaming_thread.take() {
        let name = text.trim();
        if name.is_empty() {
            app.notice = Some("a thread keeps the name it had, that was empty".to_owned());
            return Action::None;
        }
        return Action::EditThread {
            channel: thread,
            name: Some(name.chars().take(100).collect()),
            archived: None,
        };
    }
    match app.apply_activity(text) {
        Some(status) => Action::SetPresence { status, activity: app.settings.activity.clone() },
        None => Action::None,
    }
}

/// apply one mouse event to the app
///
/// the wheel walks whatever list the cursor is over, so a hand on the mouse never
/// has to find the right pane first. a click focuses the pane it lands in and picks
/// the row under it. the conversation is the exception: its rows are as tall as
/// their text, so a click there focuses the pane and leaves the selection alone
/// rather than guessing at a message.
pub fn handle_mouse(app: &mut App, mouse: MouseEvent) -> Action {
    let action = mouse_event(app, mouse);
    app.box_follows();
    app.preview_look();
    action
}

/// stage a mouse drag on a pane's edge, for a frame that has to show a hand on the
/// mouse rather than a key press
///
/// the regions the mouse is resolved against are written by a draw, so a frame has to
/// have gone out before this is called. the words are the pane and how far to move it,
/// as in `rail+6`, `channels-4` or `members+3`, which is a width a person could reach
/// for without knowing where the edge sits on a given terminal
pub fn drag(app: &mut App, said: &str) -> Result<(), String> {
    let cut = said
        .find(['+', '-'])
        .ok_or_else(|| format!("{said} does not say how far to move the edge"))?;
    let (what, far) = (&said[..cut], &said[cut..]);
    let far: i32 = far
        .parse()
        .map_err(|_| format!("{far} is not a number of columns"))?;
    let regions = app.regions.get();
    // the edge is one column inside the list's right border, except the member list,
    // whose edge is its left one because it grows to the left
    let (column, row) = match what {
        "rail" if regions.rail.width > 0 => (
            regions.rail.x + regions.rail.width - 1,
            regions.rail.y + 2.min(regions.rail.height.saturating_sub(1)),
        ),
        "channels" if regions.channels.width > 0 => (
            regions.channels.x + regions.channels.width - 1,
            regions.channels.y + 2.min(regions.channels.height.saturating_sub(1)),
        ),
        "members" if regions.members.width > 0 => (
            regions.members.x,
            regions.members.y + 2.min(regions.members.height.saturating_sub(1)),
        ),
        _ => {
            return Err(format!(
                "there is nothing called {what} to drag at this size, or no room for it"
            ));
        }
    };
    let at = |kind| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    handle_mouse(app, at(MouseEventKind::Down(MouseButton::Left)));
    if !(app.dragging.get() || app.dragging_members.get() || app.dragging_rail.get()) {
        return Err(format!("the edge of {what} was not where it was expected"));
    }
    let moved = MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: (i32::from(column) + far).clamp(0, u16::MAX as i32) as u16,
        row,
        modifiers: KeyModifiers::NONE,
    };
    handle_mouse(app, moved);
    handle_mouse(app, MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..moved
    });
    Ok(())
}

fn mouse_event(app: &mut App, mouse: MouseEvent) -> Action {
    // the panes a click would land on are not on the screen while somebody signs in
    if matches!(app.screen, Screen::Login(_)) {
        return Action::None;
    }
    // a notice is drawn over the conversation, so a click on it is not a click on a message
    // under it: what is under it is a message nobody can see
    if app.on_notice(mouse.column, mouse.row) {
        return Action::None;
    }
    let under = app.pane_at(mouse.column, mouse.row);
    let regions = app.regions.get();
    if app.overlay.is_some() {
        return popup_mouse(app, mouse);
    }
    match mouse.kind {
        // a drag that started on the channel list's right edge widens or narrows it,
        // and the width stays where it was let go
        MouseEventKind::Drag(MouseButton::Left)
            if app.dragging.get() || app.dragging_members.get() || app.dragging_rail.get() =>
        {
            if app.dragging_rail.get() {
                let wanted = mouse.column.saturating_sub(regions.rail.x);
                app.rail_width.set(crate::ui::grid::rail_setting(wanted, regions.window));
            } else if app.dragging_members.get() {
                // the member list grows to the left, so its width is what is left
                // between the cursor and its right edge
                let wanted = regions.members.right().saturating_sub(mouse.column);
                app.member_width.set(crate::ui::grid::people_setting(wanted, regions.window));
            } else {
                let wanted = mouse.column.saturating_sub(regions.channels.x);
                app.channel_width.set(crate::ui::grid::channel_setting(wanted, regions.window));
            }
            Action::None
        }
        MouseEventKind::Up(MouseButton::Left)
            if app.dragging.get() || app.dragging_members.get() || app.dragging_rail.get() =>
        {
            // the width is kept, the same way the keyboard keeps it, so a hand on the
            // mouse is not a second class way of setting it
            if app.dragging_rail.get() {
                app.dragging_rail.set(false);
                app.remember_rail_width();
            } else if app.dragging_members.get() {
                app.dragging_members.set(false);
                app.remember_member_width();
            } else {
                app.dragging.set(false);
                app.remember_channel_width();
            }
            Action::None
        }
        // over a list the wheel looks up and down it, and leaves the cursor and the
        // conversation where they are
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            if matches!(under, Some(Pane::Guilds | Pane::Channels | Pane::Members)) =>
        {
            let list = match under {
                Some(Pane::Guilds) => "guilds",
                Some(Pane::Members) => "members",
                _ if app.forum.is_some() => "posts",
                _ => "channels",
            };
            let at = app.list_offsets.borrow().get(list).copied().unwrap_or(0);
            let at = if mouse.kind == MouseEventKind::ScrollDown { at + 3 } else { at.saturating_sub(3) };
            *app.wheel.borrow_mut() = Some((list, at, None));
            app.list_offsets.borrow_mut().insert(list.to_owned(), at);
            Action::None
        }
        MouseEventKind::ScrollDown => {
            if let Some(pane) = under {
                app.focus = pane;
            }
            let was = focused_index(app);
            app.move_selection(1);
            at_a_gap(app, was, true).unwrap_or_else(|| selected_channel_action(app))
        }
        MouseEventKind::ScrollUp => {
            if let Some(pane) = under {
                app.focus = pane;
            }
            let older = load_older(app);
            let was = focused_index(app);
            app.move_selection(-1);
            if let Some(action) = at_a_gap(app, was, false) {
                return action;
            }
            match older {
                Action::None => selected_channel_action(app),
                action => action,
            }
        }
        MouseEventKind::Down(MouseButton::Right) => {
            // a right click is the menu for what is under it, which on a message is the
            // list of things that can be done to that message
            let Some(pane) = under else {
                return Action::None;
            };
            app.focus = pane;
            if pane == Pane::Messages {
                if let Some(found) = app
                    .message_rows
                    .borrow()
                    .iter()
                    .position(|(top, bottom)| mouse.row >= *top && mouse.row <= *bottom)
                {
                    app.message_index = found;
                }
                app.open_overlay(OverlayKind::Actions);
            } else if pane == Pane::Members {
                // a right click on a person is the menu for that person: the same list
                // enter opens on them, without having to put the keys there first
                let found = app.member_rows.borrow().iter().position(|span| {
                    span.is_some_and(|(top, bottom)| mouse.row >= top && mouse.row <= bottom)
                });
                let Some(found) = found else { return Action::None };
                app.member_index = found;
                let (id, name) = match app.snapshot.members.get(found) {
                    Some(member) => match member.id.parse::<u64>() {
                        Ok(id) => (id, member.name.clone()),
                        Err(_) => return Action::None,
                    },
                    None => return Action::None,
                };
                return open_person(app, janem_discord::UserId(id), &name);
            } else {
                // the rows are posts while a forum is open
                let posts = pane == Pane::Channels && app.forum.is_some();
                let rows = match pane {
                    Pane::Guilds => &app.guild_rows,
                    _ if posts => &app.post_rows,
                    _ => &app.channel_rows,
                };
                let found = rows
                    .borrow()
                    .iter()
                    .position(|at| at.is_some_and(|(top, bottom)| mouse.row >= top && mouse.row <= bottom));
                let Some(found) = found else { return Action::None };
                match pane {
                    Pane::Guilds => app.guild_index = found,
                    _ if posts => app.post_index = found,
                    _ => app.channel_index = found,
                }
                return open_chores(app);
            }
            Action::None
        }
        MouseEventKind::Down(MouseButton::Left) => {
            // the servers' edge is the leftmost one, and the same gesture: one column
            // inside the rail's right border
            if regions.rail.width > 0
                && mouse.column + 1 == regions.rail.x + regions.rail.width
                && mouse.row >= regions.rail.y
                && mouse.row < regions.rail.y + regions.rail.height
            {
                app.dragging_rail.set(true);
                return Action::None;
            }
            // the edge itself belongs to no pane, so it is checked first: one column
            // inside the channel list's right border
            if regions.channels.width > 0
                && mouse.column + 1 == regions.channels.x + regions.channels.width
                && mouse.row >= regions.channels.y
                && mouse.row < regions.channels.y + regions.channels.height
            {
                app.dragging.set(true);
                return Action::None;
            }
            // the member list's left edge is the other one worth dragging: the same
            // gesture on the other side of the conversation
            if regions.members.width > 0
                && mouse.column == regions.members.x
                && mouse.row >= regions.members.y
                && mouse.row < regions.members.y + regions.members.height
            {
                app.dragging_members.set(true);
                return Action::None;
            }
            // the channel's thread count is a thing to press: it opens the list narrowed
            // to this channel, which is the question the number just raised
            if let Some((row, from, to)) = regions.look_button
                && mouse.row == row
                && (from..=to).contains(&mouse.column)
            {
                app.open_overlay(OverlayKind::Looks);
                return Action::None;
            }
            if let Some((row, from, to)) = regions.header_threads {
                if mouse.row == row && mouse.column >= from && mouse.column <= to {
                    if let Some(channel) = app.reading_channel() {
                        app.threads_channel = Some(channel);
                        app.open_overlay(OverlayKind::Threads);
                        return match app.snapshot.guilds.get(app.guild_index) {
                            Some(guild) if guild.id != "dm" => Action::FetchThreads {
                                guild: guild.id.clone(),
                            },
                            _ => Action::None,
                        };
                    }
                }
            }
            // the box is for writing in, so pressing it starts that
            if regions.composer.contains((mouse.column, mouse.row).into()) {
                (app.focus, app.editing) = (Pane::Messages, true);
                return Action::None;
            }
            let Some(pane) = under else {
                return Action::None;
            };
            if pane != Pane::Messages {
                app.editing = false;
            }
            app.focus = pane;
            // the messages pane has no fixed row height, so a click is resolved against
            // the spans the last frame recorded rather than against a row number
            if pane == Pane::Messages {
                if let Some(found) = app
                    .message_rows
                    .borrow()
                    .iter()
                    .position(|(top, bottom)| mouse.row >= *top && mouse.row <= *bottom)
                {
                    app.message_index = found;
                }
                // two clicks in the same place, close together, mean the second thing a person
                // expects a message to do, which is what enter does: open it. replying has its
                // own key, and a mouse that cannot help replying is a mouse that writes things
                // nobody asked for
                let now = std::time::Instant::now();
                let mut last = app.last_click.borrow_mut();
                let doubled = matches!(
                    *last,
                    Some((when, column, row))
                        if now.duration_since(when) < std::time::Duration::from_millis(400)
                            && column.abs_diff(mouse.column) <= 2
                            && row.abs_diff(mouse.row) <= 1
                );
                *last = Some((now, mouse.column, mouse.row));
                drop(last);
                if doubled && !app.uncover() {
                    return open_message(app);
                }
                return selected_channel_action(app);
            }
            // the lists that draw rows which are not entries - a category heading, a
            // folded category, the people sitting in a voice channel, an ONLINE heading -
            // say where each entry went, so a click lands on what is under the pointer
            // a row that belongs to nothing - a title, a gap, a heading - picks nothing
            let on = |rows: &std::cell::RefCell<Vec<Option<(u16, u16)>>>| {
                rows.borrow().iter().position(|span| {
                    span.is_some_and(|(top, bottom)| mouse.row >= top && mouse.row <= bottom)
                })
            };
            if pane == Pane::Channels && app.forum.is_some() {
                // the rows are posts while a forum is open, and going to one reads it
                return match on(&app.post_rows) {
                    Some(found) => {
                        app.post_index = found;
                        selected_channel_action(app)
                    }
                    None => Action::None,
                };
            }
            // a click on a branch opens that thread, the way a click on a forum's post reads the
            // post: a thread is a channel of its own, and a branch is the only row in the list
            // that is not its channel
            if pane == Pane::Channels
                && app.forum.is_none()
                && let Some(at) = on(&app.thread_rows)
                && let Some(thread) = app.snapshot.threads.get(at)
            {
                return Action::SelectChannel(thread.id.clone());
            }
            // the row that counts the threads past the third opens the channel's threads, the
            // same list a click on the count in the header opens
            if pane == Pane::Channels
                && app.forum.is_none()
                && let Some(at) = on(&app.more_rows)
                && let Some(channel) = app.snapshot.channels.get(at)
            {
                app.threads_channel = Some(channel.id.clone());
                app.open_overlay(OverlayKind::Threads);
                return match app.snapshot.guilds.get(app.guild_index) {
                    Some(guild) if guild.id != "dm" => Action::FetchThreads {
                        guild: guild.id.clone(),
                    },
                    _ => Action::None,
                };
            }
            let clicked = match pane {
                Pane::Guilds => on(&app.guild_rows),
                Pane::Channels => on(&app.channel_rows),
                Pane::Members => on(&app.member_rows),
                Pane::Messages => None,
            };
            let Some(found) = clicked else {
                return Action::None;
            };
            // with one click opening off, a click only puts the cursor on the row: going in
            // is the second click, or enter, which is what a hand that rests on the mouse
            // expects of a list it is only looking through
            if !app.settings.one_click {
                let already = match pane {
                    Pane::Guilds => app.guild_index == found,
                    Pane::Channels => app.channel_index == found,
                    Pane::Members => app.member_index == found,
                    Pane::Messages => true,
                };
                if !already {
                    match pane {
                        Pane::Guilds => app.guild_index = found,
                        Pane::Channels => app.channel_index = found,
                        Pane::Members => app.member_index = found,
                        Pane::Messages => {}
                    }
                    return Action::None;
                }
            }
            match pane {
                Pane::Guilds => {
                    app.guild_index = found;
                    if in_closed_folder(app) {
                        let _ = toggle_folder(app);
                    }
                    // the cursor goes back to the channel last read there, the way it
                    // does when the server is reached with the keys
                    app.restore_remembered_channel();
                }
                Pane::Channels => {
                    // a category row is a fold, not a channel to open, so the cursor only
                    // moves when the row it was on is folded away
                    if app.snapshot.channels.get(found).is_some_and(|row| row.is_category) {
                        app.toggle_fold_at(found);
                        return Action::None;
                    }
                    app.channel_index = found;
                    // pressing it is going into it: ready to write, or on the way to a call
                    if !app.snapshot.channels[found].is_forum {
                        return go_in(app);
                    }
                }
                Pane::Members => {
                    app.member_index = found;
                    app.open_overlay(OverlayKind::Profile);
                }
                Pane::Messages => {}
            }
            selected_channel_action(app)
        }
        _ => Action::None,
    }
}

/// ask for the channel's slash commands, once per channel
fn wanted_commands(app: &mut App) -> Action {
    let Some(channel) = app.selected_channel() else {
        return Action::None;
    };
    if channel.is_category || channel.is_voice {
        return Action::None;
    }
    if app.commands_for.as_deref() == Some(channel.id.as_str()) {
        return Action::None;
    }
    let id = channel.id.clone();
    app.commands_for = Some(id.clone());
    // the ones of the channel before are not for this one
    app.snapshot.commands.clear();
    Action::FetchCommands { channel: id }
}

/// how long the cursor stays on a channel before it is opened
const RESTED: std::time::Duration = std::time::Duration::from_millis(140);

/// why the loop stopped
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// the person quit
    Quit,
    /// the person signed out, so the session is gone and the sign-in screen is next
    SignOut,
    /// discord refused the session while the client was running
    Refused {
        /// why, in the backend's words
        reason: String,
    },
    /// the person signed in here, and this is the session to file and open
    SignedIn(Secret),
    /// the person asked for another account, so the caller owns the connection again
    Switch {
        /// the account's user id
        account: String,
    },
}

/// the shape the composer needs from a slash command: what it is called, its one line,
/// and what it asks for in the order it asks
///
/// a choice keeps its name and drops its value, because the composer only has to name
/// the words a person can type
fn command_row(command: &janem_discord::AppCommand) -> crate::app::CommandRow {
    crate::app::CommandRow {
        id: command.id.clone(),
        app: command.app.clone(),
        name: command.name.clone(),
        description: command.description.clone(),
        options: command.options.iter().map(command_option_row).collect(),
    }
}

/// one option, with what it holds when it is a subcommand: a command that is really a
/// menu keeps its levels, so the composer can ask one level at a time
fn command_option_row(option: &janem_discord::CommandOption) -> crate::app::CommandOptionRow {
    crate::app::CommandOptionRow {
        name: option.name.clone(),
        kind: option.kind,
        required: option.required,
        autocomplete: option.autocomplete,
        choices: option.choices.iter().map(|choice| choice.name.clone()).collect(),
        options: option.options.iter().map(command_option_row).collect(),
    }
}

/// work out what the composer should be suggesting, from what has been typed
///
/// the token is whatever follows the last `@`, `#` or `:` with no space in between,
/// which is how discord's own composer decides too
pub fn suggest(app: &mut App) {
    // the word at the cursor is the one being typed, wherever in the message that is
    let text = &app.composer[..app.composer_cursor_byte()];
    let start = text
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(index, ch)| index + ch.len_utf8())
        .unwrap_or(0);
    // a slash at the very start is a command, and its name is one word
    if let Some(rest) = text.strip_prefix('/')
        && !rest.contains(' ')
    {
        let needle = rest.to_lowercase();
        // janem has some of its own, and one of those that is typed out goes with the next enter
        let server = app.selected_guild().is_some_and(|row| row.id != "dm");
        let own = |name: &str| crate::app::OWN_COMMANDS.iter().any(|(own, ..)| *own == name);
        if own(&needle) {
            app.autocomplete = None;
            return;
        }
        let mine = crate::app::OWN_COMMANDS.iter().filter(|(name, ..)| app.edit_target.is_none() && (server || *name != "nick"));
        let mine = mine.map(|(name, about, _)| crate::app::CommandRow {
            name: (*name).to_owned(),
            description: (*about).to_owned(),
            ..Default::default()
        });
        // an app that has one by the same name never hears of it, so it is not offered
        let theirs = app.snapshot.commands.iter().filter(|command| !own(&command.name)).cloned();
        let all: Vec<_> = theirs.chain(mine).collect();
        let all = &all;
        // the one that was typed out comes first, since enter takes it, and those that only
        // talk about the word come after every one that is called so
        let found = all.iter().filter_map(|command| {
            let about = || command.description.to_lowercase().contains(&needle).then_some(4);
            let how = if command.name.to_lowercase() == needle { Some(0) } else { answers(&command.name, &needle).map(|how| how + 1) };
            Some((how.or_else(about)?, command))
        });
        let (items, codes): (Vec<_>, Vec<_>) = best(found.collect())
            .map(|command| {
                // whose it is matters when another app has one by the same name
                let twice = all.iter().filter(|other| other.name == command.name).count() > 1;
                let whose = if twice && !command.app.is_empty() { format!("{}: ", command.app) } else { String::new() };
                let said = format!("/{}  {whose}{}", command.name, command.description);
                ((said, format!("/{} ", command.name)), command.id.clone())
            })
            .unzip();
        app.autocomplete = if items.is_empty() {
            None
        } else {
            Some(crate::app::Autocomplete {
                trigger: '/',
                query: rest.to_owned(),
                title: None,
                start: 0,
                items,
                codes,
                selected: 0,
            })
        };
        return;
    }

    // a command's options are filled in order, and an option that only takes some values
    // offers them: the word being typed is the one a pick replaces. a choice spelled out
    // in full is not offered back, which is what keeps enter free to send the command
    if let Some(rest) = text.strip_prefix('/')
        && let Some(at) = rest.find(char::is_whitespace)
    {
        let name = &rest[..at];
        let args = rest[at..].trim_start();
        if name == "find" && app.edit_target.is_none() {
            return suggest_narrowing(app, start);
        }
        if completing(app).is_some() {
            return suggest_offered(app);
        }
        let offered = app
            .command(name)
            .and_then(|command| command.values_for(args));
        let (title, values) = offered.unwrap_or_default();
        // the word being typed is the tail of the line, so the list replaces from where
        // it starts rather than from the last space. one between quotes starts at the quote
        let open = args.match_indices('"').filter(|(at, _)| args[..*at].chars().next_back().is_none_or(char::is_whitespace));
        let open = open.last().map(|(at, _)| &args[at..]).filter(|word| word.matches('"').count() == 1);
        let word = open.or_else(|| args.rsplit(char::is_whitespace).next()).unwrap_or("");
        let needle = plain(word.trim_start_matches('"'));
        let items: Vec<(String, String)> = values
            .iter()
            .filter(|choice| {
                let lower = plain(choice);
                lower.starts_with(&needle) && lower != needle
            })
            .take(8)
            .map(|choice| (choice.clone(), format!("{} ", as_one_word(choice))))
            .collect();
        // a person or a channel can be asked for as well, and those are listed below
        if items.is_empty() && word.starts_with(['@', '#']) {
            return suggest_names(app, start);
        }
        app.autocomplete = if items.is_empty() {
            None
        } else {
            Some(crate::app::Autocomplete {
                trigger: '/',
                query: word.to_owned(),
                title: Some(title),
                start: text.len() - word.len(),
                items,
                codes: Vec::new(),
                selected: 0,
            })
        };
        return;
    }
    suggest_names(app, start);
}

/// what a search can be narrowed to, for the `from:` or `in:` being typed. a name that is there
/// in full is not offered again, so that enter looks for it
fn suggest_narrowing(app: &mut App, start: usize) {
    let token = &app.composer[start..app.composer_cursor_byte()];
    let (by, typed) = token.split_once(':').unwrap_or_default();
    let needle = plain(typed.trim_start_matches(['@', '#']));
    let mut found: Vec<(u8, (String, String))> = Vec::new();
    match by {
        "from" | "mentions" => {
            for member in app.snapshot.members.iter().chain(&app.snapshot.party) {
                // the name of the account is only one person's, and has no spaces in it
                let word = if member.username.is_empty() { &member.name } else { &member.username };
                let how = answers(&member.name, &needle).into_iter().chain(answers(&member.username, &needle)).min();
                let label = if member.name == *word { member.name.clone() } else { format!("{}  {}", member.name, member.username) };
                found.extend(how.filter(|how| *how < 2).map(|how| (how, (label, word.clone()))));
            }
        }
        // a conversation has no channels in it
        "in" if app.selected_guild().is_some_and(|row| row.id != "dm") => {
            let places = app.snapshot.channels.iter().filter(|place| !place.is_category && !place.name.contains(char::is_whitespace));
            found.extend(places.filter_map(|place| Some((answers(&place.name, &needle)?, (place.name.clone(), place.name.clone())))));
        }
        "has" => {
            let kinds = janem_discord::SEARCH_HAS.iter().filter(|kind| kind.starts_with(&needle));
            found.extend(kinds.map(|kind| (0, ((*kind).to_owned(), (*kind).to_owned()))));
        }
        _ => {}
    }
    let whole = found.iter().any(|(_, (_, name))| plain(name) == needle);
    let items: Vec<_> = best(found).map(|(label, name)| (label, format!("{by}:{} ", as_one_word(&name)))).collect();
    app.autocomplete = (!whole && !items.is_empty()).then(|| crate::app::Autocomplete {
        trigger: '/',
        query: typed.to_owned(),
        title: Some(by.to_owned()),
        start,
        items,
        codes: Vec::new(),
        selected: 0,
    });
}

/// a choice as it is typed: one with a space in it goes between quotes
fn as_one_word(choice: &str) -> String {
    if choice.contains(char::is_whitespace) && !choice.contains('"') {
        format!("\"{choice}\"")
    } else {
        choice.to_owned()
    }
}

/// the word at the cursor, when the app behind a command has choices for it: the command, where
/// in the box the word starts, what the option is called and what of the word is there
fn completing(app: &App) -> Option<((String, String), usize, String, String)> {
    let text = &app.composer[..app.composer_cursor_byte()];
    let rest = text.strip_prefix('/').filter(|_| app.edit_target.is_none())?;
    let at = rest.find(char::is_whitespace)?;
    let args = rest[at..].trim_start();
    let command = app.command(&rest[..at])?;
    let (option, start, typed) = command.completing(args)?;
    Some(((command.name.clone(), command.id.clone()), text.len() - args.len() + start, option.name.clone(), typed.to_owned()))
}

/// what the app behind a command offered for the word being typed
fn suggest_offered(app: &mut App) {
    app.autocomplete = None;
    let Some((_, start, title, typed)) = completing(app) else { return };
    if app.choice_search.as_ref().is_some_and(|search| search.shut && search.line == app.composer[..app.composer_cursor_byte()]) {
        return;
    }
    let Some((at, before, names)) = &app.offered else { return };
    if *at != start || app.composer[..start] != **before {
        return;
    }
    // what was offered for less of the word stays while it still fits, until there is more
    let needle = plain(typed.trim());
    if names.iter().any(|name| plain(name) == needle) {
        return;
    }
    let fits = |name: &&String| plain(name).contains(&needle);
    let fresh = app.choice_search.as_ref().is_some_and(|search| search.asked && search.line == app.composer[..app.composer_cursor_byte()]);
    let items: Vec<_> = names
        .iter()
        .filter(|name| fresh || fits(name))
        .take(8)
        .map(|name| (name.clone(), format!("{} ", as_one_word(name))))
        .collect();
    if !items.is_empty() {
        app.autocomplete = Some(crate::app::Autocomplete {
            trigger: '/',
            query: typed,
            title: Some(title),
            start,
            items,
            codes: Vec::new(),
            selected: 0,
        });
    }
}

/// ask the app behind a command what the word being typed could be, once the typing rests
fn wanted_choices(app: &mut App) -> Action {
    let here = app.editing && app.snapshot.connection == crate::app::Connection::Ready;
    let Some(((name, id), start, _, typed)) = completing(app).filter(|_| here) else {
        app.choice_search = None;
        return Action::None;
    };
    let line = app.composer[..app.composer_cursor_byte()].to_owned();
    let Some(search) = app.choice_search.as_mut().filter(|search| search.line == line) else {
        let since = std::time::Instant::now();
        app.choice_search = Some(crate::app::ChoiceSearch { line, since, asked: false, shut: false });
        return Action::None;
    };
    if search.asked || search.shut || search.since.elapsed() < SETTLED {
        return Action::None;
    }
    search.asked = true;
    // one that was picked is not looked for again
    if app.offered.as_ref().is_some_and(|(at, _, names)| *at == start && names.iter().any(|name| *name == typed.trim())) {
        return Action::None;
    }
    let mut args = split_command(&app.as_sent(&line[..start])).map(|(_, args)| args).unwrap_or_default();
    args.push(typed);
    Action::CompleteCommand { name, id, args, line }
}

/// the app behind a command answered, and the line may have moved on since
fn take_choices(app: &mut App, line: &str, names: Vec<String>) {
    let now = app.composer.get(..app.composer_cursor_byte()) == Some(line);
    let shut = app.choice_search.as_ref().is_none_or(|search| search.shut);
    if !now || shut {
        return;
    }
    if let Some((_, start, ..)) = completing(app) {
        app.offered = Some((start, line[..start].to_owned(), names));
        suggest_offered(app);
    }
}

/// how well a name answers to what was typed, the lowest first: it starts so, a word further
/// on does, or it is somewhere inside. many a name begins with a picture or a rank
fn answers(name: &str, needle: &str) -> Option<u8> {
    let name = plain(name);
    if name.starts_with(needle) {
        return Some(0);
    }
    let mut before = ' ';
    let word = name.char_indices().any(|(at, ch)| {
        let begins = ch.is_alphanumeric() && !before.is_alphanumeric();
        before = ch;
        begins && name[at..].starts_with(needle)
    });
    if word { Some(1) } else { name.contains(needle).then_some(2) }
}

/// the best of what was found, as many as there is room for
fn best<T>(mut found: Vec<(u8, T)>) -> impl Iterator<Item = T> {
    found.sort_by_key(|(how, _)| *how);
    found.into_iter().take(8).map(|(_, it)| it)
}

/// who, where or what emoji the word at the cursor could be, when it starts like one
fn suggest_names(app: &mut App, start: usize) {
    let token = &app.composer[start..app.composer_cursor_byte()];
    let mut trigger = None;
    let mut query = String::new();
    for candidate in ['@', '#', ':'] {
        if let Some(rest) = token.strip_prefix(candidate) {
            trigger = Some(candidate);
            query = rest.to_owned();
            break;
        }
    }

    let Some(trigger) = trigger else {
        app.autocomplete = None;
        return;
    };

    let needle = plain(&query);
    let mut items: Vec<(String, String)> = Vec::new();
    let mut codes: Vec<String> = Vec::new();
    match trigger {
        '@' => {
            let people = app.snapshot.members.iter().chain(&app.snapshot.party).filter_map(|member| {
                // somebody can be known by the name of their account, and is shown with it then
                let named = answers(&member.name, &needle).filter(|how| *how < 2);
                let account = || answers(&member.username, &needle).filter(|how| *how == 0);
                named.map(|how| (how, (member, false))).or_else(|| account().map(|how| (how, (member, true))))
            });
            for (member, by_account) in best(people.collect()) {
                let label = if by_account { format!("{}  {}", member.name, member.username) } else { member.name.clone() };
                items.push((label, format!("@{} ", member.name)));
                codes.push(format!("<@{}>", member.id));
            }
            // a role comes after the people, when it is one that can be called
            let any = app.holds(janem_discord::permission::MENTION_EVERYONE);
            let roles = app.snapshot.roles.iter().filter(|role| any || role.mentionable);
            let roles = roles.filter_map(|role| Some((answers(&role.name, &needle).filter(|how| *how < 2)?, role)));
            for role in best(roles.collect()).take(4) {
                items.push((format!("{}  a role", role.name), format!("@{} ", role.name)));
                codes.push(format!("<@&{}>", role.id));
            }
            for (word, who) in [("everyone", "everybody here"), ("here", "everybody who is around")] {
                if any && word.starts_with(&needle) {
                    items.push((format!("{word}  {who}"), format!("@{word} ")));
                    codes.push(String::new());
                }
            }
        }
        '#' => {
            let places = app.snapshot.channels.iter().filter(|channel| !channel.is_category);
            let places = places.filter_map(|channel| Some((answers(&channel.name, &needle)?, channel)));
            for channel in best(places.collect()) {
                items.push((channel.name.clone(), format!("#{} ", channel.name)));
                codes.push(format!("<#{}>", channel.id));
            }
            // a thread is pointed at the same way, and says where it is
            let threads = app.snapshot.threads.iter().filter_map(|thread| Some((answers(&thread.name, &needle)?, thread)));
            for thread in best(threads.collect()).take(4) {
                items.push((format!("{}  in {}", thread.name, thread.parent), format!("#{} ", thread.name)));
                codes.push(format!("<#{}>", thread.id));
            }
        }
        // one letter after a colon is a face more often than the start of a name, and enter
        // would put something else in its place
        ':' if needle.chars().count() < 2 => {}
        ':' => {
            for emoji in crate::emoji::search(&needle, 8) {
                items.push((
                    format!("{} {}", emoji.glyph, emoji.name),
                    format!("{} ", emoji.glyph),
                ));
            }
            // the server's own emoji come after the unicode ones, and go into the
            // message as <:name:id> so discord draws them rather than spelling them
            let here = app.snapshot.emojis.iter().filter_map(|emoji| Some((answers(&emoji.name, &needle)?, emoji)));
            for emoji in best(here.collect()) {
                items.push((
                    format!(":{}:  this server", emoji.name),
                    format!("{} ", emoji.mention()),
                ));
            }
            // and those of the others last, where they can be used
            let far = app.emojis_elsewhere().filter_map(|found| Some((answers(&found.1.name, &needle)?, found)));
            items.extend(best(far.collect()).map(|(server, emoji)| (format!(":{}:  {server}", emoji.name), format!("{} ", emoji.mention()))));
        }
        _ => {}
    }

    if items.is_empty() {
        app.autocomplete = None;
        return;
    }
    app.autocomplete = Some(crate::app::Autocomplete {
        trigger,
        query,
        title: None,
        start,
        items,
        codes,
        selected: 0,
    });
}

const NO_FILES: &str = "files cannot be sent here";
/// how many tags discord takes on one post
const TAGS: usize = 5;

/// how long a name is left alone before discord is asked who has it
const SETTLED: std::time::Duration = std::time::Duration::from_millis(300);

/// the server and the name after the @ at the cursor, when not everybody in it is known here
fn name_typed(app: &App) -> Option<(String, String)> {
    let all = app.snapshot.members.len() >= app.snapshot.member_count as usize;
    if !app.editing || all || app.snapshot.connection != crate::app::Connection::Ready {
        return None;
    }
    let guild = app.selected_guild().filter(|row| row.id != "dm")?;
    let word = app.composer[..app.composer_cursor_byte()].rsplit(char::is_whitespace).next()?;
    let narrowed = || word.strip_prefix("from:").or_else(|| word.strip_prefix("mentions:")).filter(|_| app.composer.starts_with("/find "));
    let needle = word.strip_prefix('@').or_else(narrowed).filter(|needle| !needle.is_empty())?;
    Some((guild.id.clone(), needle.to_lowercase()))
}

/// ask for more of a forum's posts when the end of the ones that are here is near. a tag that
/// few of them carry is not looked for through years of them, unless the cursor goes on
fn wanted_posts(app: &mut App) -> Action {
    if app.post_index + 5 < app.snapshot.posts.len() || app.snapshot.connection != crate::app::Connection::Ready {
        return Action::None;
    }
    if app.older_dry.0 != app.post_index {
        app.older_dry = (app.post_index, 0);
    }
    let Some((channel, _)) = app.forum.clone().filter(|_| app.older_dry.1 < 5) else { return Action::None };
    match app.older_posts.take() {
        Some(before) => Action::FetchForumPosts { channel, before: Some(before) },
        None => Action::None,
    }
}

/// ask discord for the people with the name being typed
///
/// a big server only says who is at the top of its list, so most of the people in one are
/// not known until they are looked for. each name is looked for once, when the typing rests
fn wanted_people(app: &mut App) -> Action {
    let Some((guild, needle)) = name_typed(app) else {
        app.name_search = None;
        return Action::None;
    };
    let same = |search: &&mut crate::app::NameSearch| search.guild == guild && search.needle == needle;
    let Some(search) = app.name_search.as_mut().filter(same) else {
        let since = std::time::Instant::now();
        app.name_search = Some(crate::app::NameSearch { guild, needle, since, done: false, shut: false });
        return Action::None;
    };
    if search.done || search.shut || search.since.elapsed() < SETTLED {
        return Action::None;
    }
    search.done = true;
    // a list that is already full has no room for more of them
    let full = app.autocomplete.as_ref().is_some_and(|list| {
        list.trigger == '@' && list.codes.iter().filter(|code| code.starts_with("<@") && !code.starts_with("<@&")).count() >= 8
    });
    if full || !app.names_asked.insert((guild.clone(), needle.clone())) {
        return Action::None;
    }
    Action::FetchMembers { guild, after: None, query: Some(needle) }
}

/// people came in while a name was being typed, and one of them may be who was meant
fn suggest_found(app: &mut App) {
    let typed = name_typed(app);
    let waiting = app.name_search.as_ref().is_some_and(|search| {
        search.done && !search.shut && typed.is_some_and(|(guild, needle)| guild == search.guild && needle == search.needle)
    });
    if !waiting {
        return;
    }
    // the cursor stays on whoever it was on
    let on = app.autocomplete.as_ref().and_then(|list| list.codes.get(list.selected).cloned());
    suggest(app);
    if let Some(list) = &mut app.autocomplete {
        let at = on.and_then(|on| list.codes.iter().position(|code| *code == on && !code.is_empty()));
        list.selected = at.unwrap_or(0);
    }
}

/// the cursor went to another word while something was being suggested for the one it was in
fn follow_word(app: &mut App) {
    if app.autocomplete.is_some() {
        suggest(app);
    }
}

/// put the highlighted suggestion into the message
fn accept_autocomplete(app: &mut App) -> bool {
    let Some(autocomplete) = app.autocomplete.take() else {
        return false;
    };
    let Some((_, insert)) = autocomplete.picked() else {
        return false;
    };
    let insert = insert.clone();
    let (start, end) = (autocomplete.start, app.composer_cursor_byte());
    if app.composer.get(start..end).is_none() {
        return false;
    }
    if let Some(code) = autocomplete.codes.get(autocomplete.selected).filter(|code| !code.is_empty()) {
        app.name_means(insert.trim_end(), code.clone());
    }
    // only the word that was being typed is replaced, and what comes after it stays
    let at = app.composer[..start].chars().count();
    // the space that comes with it is the one that is there already, when there is one
    let spaced = insert.ends_with(' ') && app.composer[end..].starts_with(' ');
    let end = if spaced { end + 1 } else { end };
    app.composer.replace_range(start..end, "");
    app.set_composer_cursor(at);
    app.composer_insert(&insert);
    true
}

/// load the history for whatever channel is selected now
///
/// one place for it, so moving the rail to another server, picking a channel or
/// opening a dm all end up asking for the right history exactly once
fn wanted_channel(app: &mut App) -> Action {
    let Some(channel) = app.reading_channel() else {
        return Action::None;
    };
    // a post is being written about the forum, whichever of its posts the cursor is on
    let posting = app.posting.is_some() && app.forum.is_some();
    if posting || app.loaded_channel.as_deref() == Some(channel.as_str()) {
        return Action::None;
    }
    // where reading got to in the channel being left, so coming back shows the line the
    // new messages start above. the channel being left is the one whose page is on
    // screen, which is what loaded_channel still holds: reading_channel() has already
    // moved to the channel being opened, and a mark filed under that one would be a
    // message id from another channel, which no page would ever match, so the line
    // would never be drawn and the count would be lost
    if let Some(left) = app.loaded_channel.clone() {
        if let Some(newest) = app.snapshot.messages.last().map(|row| row.id.clone()) {
            app.remember_read_mark(&left, &newest);
        }
    }
    // half a sentence belongs to the channel it was being written for, so it is put
    // away before the new channel's own draft is brought back
    app.stash_draft();
    app.loaded_channel = Some(channel.clone());
    // a jump somewhere else was given up on by going here
    if app.pending_channel.is_none() {
        app.jump_to.take_if(|(wanted, _)| *wanted != channel);
    }
    app.walked(&channel);
    // the newest is what somebody opening a conversation came for
    app.message_index = app.snapshot.messages.len().saturating_sub(1);
    app.restore_draft();
    // a forum has posts and no messages of its own, and asking it for them is refused
    let bare = app.thread_open.is_none() && app.forum.is_none();
    if bare && app.selected_channel().is_some_and(|row| row.is_forum && row.id == channel) {
        return Action::None;
    }
    Action::SelectChannel(channel)
}

/// mark the channel being read as read, once per newest message
///
/// the badge should go the moment the messages are on screen, so the row is cleared
/// here as well as told to discord; the gateway's own ack event then agrees with it
fn wanted_ack(app: &mut App) -> Action {
    let Some(message) = app.snapshot.messages.last().map(|row| row.id.clone()) else {
        return Action::None;
    };
    // with newer ones still to come, this one is not how far anybody has read
    if app.snapshot.gaps.contains(&message) {
        return Action::None;
    }
    let Some(channel) = app.reading_channel() else {
        return Action::None;
    };
    let key = format!("{channel}:{message}");
    let already = !app.acked.insert(key);
    // the badge goes now, not when the round trip comes back
    app.keep_acked();
    if already {
        // this message was acked already, so the dot is only still here because the
        // server has not said so yet: sending it again would be noise
        return Action::None;
    }
    Action::Ack { channel, message }
}

/// ask for a server's threads once, so its channel rows can mark a thread that is unread
///
/// the threads are not in the cache until they are asked for, and a marker that only
/// appeared after the switcher had been opened once would be a marker nobody trusts
fn wanted_threads(app: &mut App) -> Action {
    let Some(guild) = app.snapshot.guilds.get(app.guild_index) else {
        return Action::None;
    };
    if guild.id == "dm" {
        return Action::None;
    }
    let id = guild.id.clone();
    if !app.threads_asked.insert(id.clone()) {
        return Action::None;
    }
    Action::FetchThreads { guild: id }
}

/// ask for the direct message list the first time the client draws
fn wanted_direct_messages(app: &mut App) -> Action {
    if app.dm_requested {
        return Action::None;
    }
    app.dm_requested = true;
    Action::FetchDirectMessages
}

/// the next picture that is on screen and has not been fetched yet
///
/// this is what makes images appear without a keypress. every message the last frame
/// drew is looked at, so a channel of screenshots fills in as it is read rather than
/// only where the cursor happens to sit. one picture a frame, because a burst of
/// twenty requests for a busy channel is not a thing to do to a rate limit
/// put the id of the channel being read on the clipboard
fn copy_channel_id(app: &mut App) -> Action {
    copy_and_say(app, app.reading_channel(), "this channel's id")
}

/// take the last file off the message being written
fn take_last_file(app: &mut App) -> Action {
    match app.pending_files.pop() {
        Some(path) => {
            let name = std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            app.notice = Some(format!("took {name} off the message"));
        }
        None => app.notice = Some("there is no file on the message".to_owned()),
    }
    Action::None
}

fn wanted_attachment(app: &mut App) -> Action {
    if !app.settings.pictures {
        return Action::None;
    }
    // the cursor's message goes first, so what a person is looking at arrives before
    // what is merely nearby
    let mut order = app.visible_messages.borrow().clone();
    if !order.contains(&app.message_index) {
        order.push(app.message_index);
    }
    order.sort_by_key(|index| u8::from(*index != app.message_index));
    for index in order {
        let Some(message) = app.snapshot.messages.get(index) else {
            continue;
        };
        if !message.attachment_is_image {
            continue;
        }
        // one picture at a time, in the order they were posted: a message with four
        // screenshots fills in as four pictures instead of only the first
        let wanted = message
            .attachment_urls
            .iter()
            .enumerate()
            // a message kept from another day has addresses that have run out, and the ones that
            // work come with the page that was just asked for
            .filter(|(_, url)| crate::adapter::is_picture(url) && !ran_out(url, app.now))
            .find(|(at, _)| !app.requested_media.contains(&format!("{}:{at}", message.id)));
        let Some((at, url)) = wanted else {
            continue;
        };
        let message_id = message.id.clone();
        // the name to save it under comes from the url itself, because the line drawn on
        // screen carries a size now and a size is not a file name
        let filename = crate::app::name_in_url(&url);
        let url = url.clone();
        app.requested_media.insert(format!("{message_id}:{at}"));
        return Action::FetchAttachment { message_id, url, filename };
    }
    Action::None
}

/// whether discord's address for a file is past the time written in it
fn ran_out(url: &str, now: i64) -> bool {
    url.split(['?', '&'])
        .find_map(|part| part.strip_prefix("ex="))
        .and_then(|at| i64::from_str_radix(at, 16).ok())
        .is_some_and(|at| at <= now)
}

/// ask what the selected forum post's first message carries, once
///
/// one post at a time, on selection: opening a forum of fifty posts should not send
/// fifty requests, and a tile only needs the picture of the post being looked at
fn wanted_post_preview(app: &mut App) -> Action {
    if app.forum.is_none() || !app.snapshot.messages.is_empty() {
        return Action::None;
    }
    let Some(post) = app.snapshot.posts.get(app.post_index) else {
        return Action::None;
    };
    if app.post_previews.contains_key(&post.id) || !app.post_asked.insert(post.id.clone()) {
        return Action::None;
    }
    Action::FetchPostPreview { post: post.id.clone() }
}

/// fetch the picture a post's preview named, once
fn wanted_post_image(app: &mut App) -> Action {
    let Some(post) = app.snapshot.posts.get(app.post_index) else {
        return Action::None;
    };
    let Some(preview) = app.post_previews.get(&post.id) else {
        return Action::None;
    };
    if preview.path.is_some() || preview.message.is_empty() {
        return Action::None;
    }
    let Some(url) = preview.url.clone() else {
        return Action::None;
    };
    if app.requested_media.contains(&preview.message) {
        return Action::None;
    }
    let message_id = preview.message.clone();
    let filename = preview
        .filename
        .clone()
        .unwrap_or_else(|| "picture".to_owned());
    app.requested_media.insert(message_id.clone());
    Action::FetchAttachment { message_id, url, filename }
}

/// read `/attach <path>` out of what was typed
///
/// the rest of the line is the path, spaces and all, because windows paths have
/// spaces in them and asking someone to quote a path is a way to lose them
fn split_attach(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    let rest = trimmed.strip_prefix("/attach ")?;
    // a path copied from a file manager has quotes round it
    let path = rest.trim().trim_matches('"');
    if path.is_empty() {
        return None;
    }
    Some((path.to_owned(), String::new()))
}

/// what a typed line asks for, when it starts with a slash
///
/// `/attach` is janem's own command and never leaves the client, so it is not one of
/// these. everything else is a command an application offered, with the words after
/// its name as its arguments.
fn split_command(text: &str) -> Option<(String, Vec<String>)> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, mut rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if name.is_empty() || name == "attach" {
        return None;
    }
    // a command is called by one word, and anything else that starts this way is only a line
    // that does: a path, or two people being apart by a stroke
    if name.chars().count() > 32 || !name.chars().all(|ch| ch.is_alphanumeric() || "-_'".contains(ch)) {
        return None;
    }
    // words between quotes are one word, for an option that is not the last and has a space
    let mut words = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let quoted = rest.strip_prefix('"').and_then(|inside| inside.split_once('"'));
        let (word, after) = match quoted.filter(|(_, after)| after.is_empty() || after.starts_with(char::is_whitespace)) {
            Some(parts) => parts,
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        words.push(word.to_owned());
        rest = after;
    }
    Some((name.to_owned(), words))
}

/// ask the backend for results when the search box has enough in it
fn search_action(app: &mut App) -> Action {
    let Some(overlay) = &app.overlay else {
        return Action::None;
    };
    if overlay.kind != OverlayKind::Search {
        return Action::None;
    }
    let query = overlay.query.trim().to_owned();
    // the people are narrowed here rather than asked of discord: the member list is in hand,
    // and a name is a short thing to match
    if app.search_scope == crate::app::SearchScope::People {
        let needle = query.to_lowercase();
        let rows: Vec<crate::app::OverlayItem> = app
            .snapshot
            .members
            .iter()
            .filter(|member| needle.is_empty() || member.name.to_lowercase().contains(&needle))
            .map(|member| crate::app::OverlayItem {
                label: member.name.clone(),
                key: None,
                description: Some(member.id.clone()),
            })
            .collect();
        if let Some(overlay) = &mut app.overlay {
            overlay.items = rows;
            overlay.selected = 0;
        }
        return Action::None;
    }
    // the whole server is asked on enter instead: a search across a server for every letter
    // typed is a request per letter
    if app.search_scope == crate::app::SearchScope::Server {
        return Action::None;
    }
    if query.chars().count() < 2 {
        return Action::None;
    }
    let Some(channel) = app.reading_channel() else {
        return Action::None;
    };
    Action::Search { channel, query }
}

/// the row index of the pane with the focus, so a key that could not move can say so
fn focused_index(app: &App) -> usize {
    match app.focus {
        Pane::Channels => app.channel_index,
        Pane::Members => app.member_index,
        Pane::Messages => app.message_index,
        Pane::Guilds => app.guild_index,
    }
}

/// the messages on screen can have something missing between them, after a jump far back or
/// a while with no connection. the cursor stops there rather than stepping over it, and what
/// is missing is asked for
fn at_a_gap(app: &mut App, was: usize, down: bool) -> Option<Action> {
    if app.focus != Pane::Messages || app.snapshot.gaps.is_empty() {
        return None;
    }
    let rows = &app.snapshot.messages;
    let open = |at: &usize| rows.get(*at).is_some_and(|row| app.snapshot.gaps.contains(&row.id));
    let now = app.message_index;
    let last = rows.len().saturating_sub(1);
    let edge = if down {
        (was..now).find(open).or_else(|| (now == last && was == last && open(&last)).then_some(last))?
    } else {
        (now..was).rev().find(open)? + 1
    };
    let id = rows.get(edge)?.id.clone();
    let channel = app.reading_channel()?;
    app.message_index = edge;
    app.reading_into = None;
    app.notice = Some("fetching the messages that go here".to_owned());
    // a wheel says it moved many times over, and once is enough to be told
    let lately = |(asked, at): &(String, std::time::Instant)| *asked == id && at.elapsed().as_secs() < 3;
    if app.bridging.as_ref().is_some_and(lately) {
        return Some(Action::None);
    }
    app.bridging = Some((id.clone(), std::time::Instant::now()));
    Some(if down { Action::LoadNewer { channel, after: id } } else { Action::LoadOlder { channel, before: id } })
}

/// a jump to a message that is not in the page that came asks for the page it is in
fn wanted_jump(app: &mut App) -> Action {
    let Some((channel, message)) = app.jump_to.clone() else {
        return Action::None;
    };
    let here = app.reading_channel().as_ref() == Some(&channel) && app.loaded_channel.as_ref() == Some(&channel);
    if !here || app.snapshot.messages.is_empty() || app.jump_asked.as_ref() == Some(&message) {
        return Action::None;
    }
    app.jump_asked = Some(message.clone());
    app.notice = Some("fetching the messages around that one".to_owned());
    Action::JumpToMessage { channel, message }
}

/// at the top of the loaded history, ask for the page before it
///
/// the message list only holds what has been fetched, so the honest thing when
/// someone scrolls past the start is to fetch, not to stop
fn load_older(app: &App) -> Action {
    if app.focus != Pane::Messages || app.message_index > 0 {
        return Action::None;
    }
    let Some(first) = app.snapshot.messages.first() else {
        return Action::None;
    };
    let Some(channel) = app.reading_channel() else {
        return Action::None;
    };
    Action::LoadOlder { channel, before: first.id.clone() }
}

/// open whatever the selected message holds: its picture, or its first link
///
/// the message says "o opens it" when a picture cannot be drawn, so o has to mean
/// that, and a link is the same promise in words
fn open_selected(app: &mut App) -> Action {
    // what is hidden is looked at before it is opened
    if app.uncover() {
        return Action::None;
    }
    let Some(message) = app.selected_message() else {
        // in a forum's grid there is no message yet, so enter opens the post under the
        // cursor: the grid is a place to act from, not only one to look at
        if let Some(post) = app.reading_channel() {
            return Action::SelectChannel(post);
        }
        app.notice = Some(if app.forum.is_some() {
            "no post under the cursor yet".to_owned()
        } else {
            "there is no message under the cursor".to_owned()
        });
        return Action::None;
    };
    if let Some(path) = message.medias.first().cloned() {
        return Action::OpenUrl { url: path };
    }
    // a file that is not a picture has no local copy to open, so the url is what opens
    // it: the browser downloads it, which is what opening a file means for a link
    if let Some(url) = message.attachment_urls.first().cloned() {
        return Action::OpenUrl { url };
    }
    // a message with more than one link is a message with a question in it: the
    // links are listed and the row under the cursor opens. one link opens
    // directly, which is what o has always meant
    let links = crate::markdown::links(&message.body);
    if links.len() > 1 {
        app.open_overlay(OverlayKind::Links);
        return Action::None;
    }
    match links.into_iter().next() {
        Some(url) => open_link(app, url),
        None => {
            app.notice = Some("nothing on that message to open".to_owned());
            Action::None
        }
    }
}

/// start a thread on the selected message
///
/// the name comes from the message itself, because asking someone to name a thread
/// before they have said anything in it is a question with no good answer
fn create_thread(app: &mut App) -> Action {
    let Some(message) = app.selected_message() else {
        app.notice = Some("there is no message under the cursor".to_owned());
        return Action::None;
    };
    let Some(channel) = app.reading_channel() else {
        app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
        return Action::None;
    };
    // a conversation outside a server has none, and one is not started inside another
    if app.thread_open.is_some() || app.selected_guild().is_some_and(|row| row.id == "dm") {
        app.notice = Some("a thread is started in a channel of a server".to_owned());
        return Action::None;
    }
    if !app.may(janem_discord::permission::START_THREADS) {
        app.notice = Some("you cannot start a thread here".to_owned());
        return Action::None;
    }
    let words = crate::markdown::plain_named(&message.body, &message.names);
    let words = words.split_whitespace().take(8).collect::<Vec<_>>().join(" ");
    let name = if words.is_empty() || crate::markdown::hides(&message.body) {
        format!("thread on {}", message.author)
    } else {
        words.chars().take(60).collect()
    };
    Action::CreateThread { channel, message: message.id.clone(), name }
}

/// what can be done to the thread that is open
///
/// both of these are the same call to the server, so they belong in one menu rather
/// than on two keys nobody would remember
fn edit_thread(app: &mut App) -> Action {
    if app.thread_open.is_none() {
        app.notice = Some("open a thread first, t opens the one under the cursor".to_owned());
        return Action::None;
    }
    app.open_overlay(OverlayKind::ThreadEdit);
    Action::None
}

/// the rail's folders as rows
///
/// the app keeps its own shape for these so the rail does not have to know about the
/// discord crate's types, and the order is kept because the order is the rail
fn folder_rows(folders: &[janem_discord::GuildFolder]) -> Vec<crate::app::FolderRow> {
    folders
        .iter()
        .map(|folder| crate::app::FolderRow {
            id: folder.id.map(|id| id.to_string()),
            name: folder.name.clone(),
            color: folder.color,
            guilds: folder.guild_ids.clone(),
        })
        .collect()
}

/// a fetch that failed: the row that was waiting on it stops waiting, so nothing sits
/// on "fetching" for ever after the server has already said no
fn download_failed(app: &mut App, url: &str, reason: &str) {
    if let Some(at) = app.saving.iter().position(|(wanted, _)| wanted == url) {
        let (_, name) = app.saving.remove(at);
        if let Some(row) = app
            .downloads
            .iter_mut()
            .find(|row| row.name == name && matches!(row.state, crate::app::DownloadState::Fetching { .. }))
        {
            row.state = crate::app::DownloadState::Failed(reason.to_owned());
        }
    }
}

/// a file that could not even be asked for, which nothing will answer: there is no connection
fn not_asked(app: &mut App, url: Option<&str>, reason: &str) {
    if let Some(url) = url {
        download_failed(app, url, reason);
    }
}

/// ask where the server under the cursor should go
fn move_to_folder(app: &mut App) -> Action {
    if app.snapshot.guilds.get(app.guild_index).is_none() {
        app.notice = Some("there is no server under the cursor".to_owned());
        return Action::None;
    }
    if app.folders.iter().all(|folder| folder.id.is_none()) {
        app.notice = Some("no folders yet, N names one".to_owned());
        return Action::None;
    }
    app.open_overlay(OverlayKind::MoveToFolder);
    Action::None
}

/// put the server under the cursor in the folder that was picked, or take it out
///
/// discord keeps the folders as a list of lists, so a move is: out of wherever it was,
/// then into the one that was picked, and the whole list goes back
fn pick_move_folder(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(row) = picked else {
        return Action::None;
    };
    let Some(guild) = app.snapshot.guilds.get(app.guild_index).map(|guild| guild.id.clone())
    else {
        app.notice = Some("there is no server under the cursor".to_owned());
        return Action::None;
    };
    let target = row.key.clone().filter(|key| key != "out");
    // the folder that was picked is left alone while the server comes out of the
    // others, so picking the folder a server is already the only one in changes
    // nothing instead of emptying it
    let target_at = target
        .as_deref()
        .and_then(|id| app.folders.iter().position(|folder| folder.id.as_deref() == Some(id)));
    for (at, folder) in app.folders.iter_mut().enumerate() {
        if Some(at) != target_at {
            folder.guilds.retain(|id| id != &guild);
        }
    }
    // a folder nobody is left in is not a folder any more
    app.folders.retain(|folder| !folder.guilds.is_empty());
    match target {
        Some(id) => {
            match app
                .folders
                .iter_mut()
                .find(|folder| folder.id.as_deref() == Some(id.as_str()))
            {
                Some(folder) => {
                    if !folder.guilds.contains(&guild) {
                        folder.guilds.push(guild);
                    }
                }
                None => app.notice = Some("that folder is gone".to_owned()),
            }
        }
        // a server in no folder is an unnamed folder of one, at the end of the rail
        None => app.folders.push(crate::app::FolderRow {
            id: None,
            name: None,
            color: None,
            guilds: vec![guild],
        }),
    }
    app.close_overlay();
    Action::SetFolders { folders: app.folders.clone() }
}

/// set how loud the person under the cursor in the call's card is
///
/// the same setting the voice keys change, reached from the card so a person can see what
/// everyone is set to instead of stepping one at a time and guessing
fn call_audio_step(app: &mut App, up: bool) -> Action {
    let Some(at) = app.overlay.as_ref().map(|overlay| overlay.selected) else {
        return Action::None;
    };
    let Some(member) = app.voice_members.get_mut(at) else {
        return Action::None;
    };
    member.gain = if up {
        member.gain.saturating_add(10)
    } else {
        member.gain.saturating_sub(10)
    }
    .min(200);
    let who = member.user_id.clone();
    // the card is built from the rows, so it says the number it was just set to
    let items = crate::app::call_items(app);
    if let Some(overlay) = &mut app.overlay {
        overlay.items = items;
    }
    Action::PersonVolume { user_id: who, louder: up }
}

/// go into the channel under the cursor, ready to write in it: enter on a server goes to its
/// channels, enter on a channel to the box, and esc comes back the same way
fn go_in(app: &mut App) -> Action {
    if app.forum.is_none() {
        let Some(row) = app.selected_channel() else { return Action::None };
        // a room this account may not view is not gone into: there is nothing in it to read
        if row.closed {
            let name = row.name.clone();
            app.notice = Some(format!("{name} is shut to this account"));
            return Action::None;
        }
        if row.is_category {
            app.toggle_fold();
            return Action::None;
        }
        if row.is_voice {
            let (id, name) = (row.id.clone(), row.name.clone());
            let key = app.keymap.keys_label(Binding::Voice);
            if app.voice.as_ref() == Some(&id) {
                app.notice = Some(format!("you are in {name}, {key} leaves"));
                return Action::None;
            }
            // the call that is going on is not left for one that lets nobody in
            if let Some(why) = app.shut_out() {
                app.notice = Some(why);
                return Action::None;
            }
            // others can see somebody join, so it takes the same press twice
            if app.ringing.as_ref() != Some(&id) {
                app.notice = Some(format!("the same again joins {name}"));
                app.ringing = Some(id);
                return Action::None;
            }
            app.ringing = None;
            app.voice = Some(id.clone());
            app.voice_state = "joining voice".to_owned();
            let only = if app.may(janem_discord::permission::SPEAK) { "" } else { ", you can only listen there" };
            app.notice = Some(format!("joining {name}, {key} leaves{only}"));
            return Action::JoinVoice { channel: Some(id) };
        }
        let forum = row.is_forum;
        (app.ringing, app.pending_channel) = (None, None);
        if forum {
            return selected_channel_action(app);
        }
    }
    app.focus = Pane::Messages;
    app.editing = true;
    selected_channel_action(app)
}

/// go to a channel in whichever server it is in, ready to write there. with no channel it is
/// the server that is gone to, and its list
fn go_to(app: &mut App, guild: &str, channel: &str) -> Action {
    if post_holds(app) {
        return Action::None;
    }
    (app.posting, app.pending_channel) = (None, None);
    app.reply_to = None;
    app.cancel_edit();
    app.notice = None;
    let away = app.selected_guild().is_none_or(|row| row.id != guild);
    if away {
        let Some(at) = app.snapshot.guilds.iter().position(|row| row.id == guild) else {
            app.notice = Some("that server is not in your list any more".to_owned());
            return Action::None;
        };
        app.guild_index = at;
    }
    app.thread_open = None;
    app.leave_forum();
    if channel.is_empty() {
        app.editing = false;
        app.focus = Pane::Channels;
        return Action::None;
    }
    if away && guild != "dm" {
        // the list on screen is still the other server's. the cursor lands on the channel when
        // this one's list is there
        app.pending_channel = Some(channel.to_owned());
        (app.focus, app.editing) = (Pane::Messages, true);
        return Action::None;
    }
    let rows = if away { &app.snapshot.dms } else { &app.snapshot.channels };
    let Some(at) = rows.iter().position(|row| row.id == channel) else {
        app.notice = Some("that channel is not in this list any more".to_owned());
        return Action::None;
    };
    let read = !rows[at].is_voice && !rows[at].is_forum;
    app.channel_index = at;
    if away {
        app.pending_channel = Some(channel.to_owned());
    } else {
        app.unfold_row(at);
        app.remember_guild();
        app.remember_channel(channel);
    }
    app.focus = if read { Pane::Messages } else { Pane::Channels };
    app.editing = read;
    if read { Action::SelectChannel(channel.to_owned()) } else { selected_channel_action(app) }
}

/// the next channel up or down the list that can be read, wherever the keys are. they stay
/// where they are, and so does the box if it is open
fn step_channel(app: &mut App, by: isize) -> Action {
    if post_holds(app) {
        return Action::None;
    }
    let rows = &app.snapshot.channels;
    let fits = |at: &usize| {
        let row = &rows[*at];
        // a room this account may not view is stepped over: it is listed so the shape of the
        // server is not a lie, and there is nothing in it to go read
        !(row.is_category || row.is_voice || row.is_forum || row.closed || app.hidden_by_fold(*at))
    };
    let next = if by < 0 {
        (0..app.channel_index.min(rows.len())).rev().find(fits)
    } else {
        (app.channel_index + 1..rows.len()).find(fits)
    };
    match next {
        Some(at) => {
            (app.thread_open, app.reply_to, app.posting) = (None, None, None);
            app.pending_channel = None;
            // letting go of an edit shuts the box, and stepping leaves it as it was
            let editing = app.editing;
            app.cancel_edit();
            app.editing = editing;
            app.leave_forum();
            app.channel_index = at;
            app.stepping = true;
        }
        None => app.notice = Some(format!("that is the {} channel here", if by < 0 { "first" } else { "last" })),
    }
    Action::None
}

/// the next place with something new in it after the one being read, going round. somewhere
/// that names you comes before somewhere that is only busy
fn next_unread(app: &mut App) -> Action {
    let reading = app.reading_channel().unwrap_or_default();
    let from = app.places.iter().position(|place| place.channel == reading).map_or(0, |at| at + 1);
    let (before, after) = app.places.split_at(from);
    let ahead: Vec<&crate::app::Place> =
        after.iter().chain(before).filter(|place| place.channel != reading && !place.voice).collect();
    let next = ahead.iter().find(|place| place.mentions > 0).or_else(|| ahead.iter().find(|place| place.unread));
    match next.map(|place| (place.guild.clone(), place.channel.clone())) {
        Some((guild, channel)) => go_to(app, &guild, &channel),
        None => {
            app.notice = Some("nothing new anywhere, you are all caught up".to_owned());
            Action::None
        }
    }
}

/// the places there are when all there is to go by is what is on screen
fn places_here(app: &App) -> Vec<crate::app::Place> {
    let Some(guild) = app.selected_guild() else { return Vec::new() };
    let place = |guild: &str, guild_name: &str, row: &crate::app::ChannelRow| crate::app::Place {
        guild: guild.to_owned(),
        guild_name: guild_name.to_owned(),
        channel: row.id.clone(),
        name: row.name.clone(),
        voice: row.is_voice,
        unread: row.unread,
        mentions: row.mentions,
    };
    let mut out: Vec<_> = app.snapshot.dms.iter().map(|row| place("dm", "dms", row)).collect();
    if guild.id != "dm" {
        let rows = app.snapshot.channels.iter().filter(|row| !row.is_category);
        out.extend(rows.map(|row| place(&guild.id, &guild.name, row)));
    }
    out
}

/// whether the row under the cursor in the server list is a closed folder
pub(crate) fn in_closed_folder(app: &App) -> bool {
    let Some(guild) = app.selected_guild() else { return false };
    app.folders.iter().any(|folder| {
        folder.guilds.contains(&guild.id)
            && folder.id.as_ref().is_some_and(|id| app.closed_folders.contains(id))
    })
}

/// open the folder the server under the cursor is in, or close it again
///
/// a folder row stands for the first server inside it, so the row and the servers in it
/// all answer to the same key: pressing it on any of them opens or closes the folder
fn toggle_folder(app: &mut App) -> Action {
    let Some(guild) = app.snapshot.guilds.get(app.guild_index).map(|guild| guild.id.clone())
    else {
        app.notice = Some("there is no server under the cursor".to_owned());
        return Action::None;
    };
    let folder = app
        .folders
        .iter()
        .find(|folder| folder.id.is_some() && folder.guilds.contains(&guild))
        .and_then(|folder| folder.id.clone());
    let Some(id) = folder else {
        app.notice = Some("this server is in no folder".to_owned());
        return Action::None;
    };
    match app.closed_folders.iter().position(|closed| closed == &id) {
        Some(at) => {
            app.closed_folders.remove(at);
        }
        None => app.closed_folders.push(id),
    }
    // the rail is how it was left next time: what is open now is what is written down
    app.save_open_folders();
    Action::None
}

/// name the folder under the cursor
///
/// naming a server that is on its own is what makes it a folder: discord has no other
/// way to say "these belong together"
fn pick_folder(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(row) = picked else {
        return Action::None;
    };
    let Some(at) = row.key.as_deref().and_then(|key| key.parse::<usize>().ok()) else {
        return Action::None;
    };
    let Some(folder) = app.folders.get(at) else {
        return Action::None;
    };
    let mut overlay = crate::app::Overlay::of(OverlayKind::Prompt, Vec::new());
    overlay.title = Some("the folder's name".to_owned());
    overlay.query = folder.name.clone().unwrap_or_default();
    overlay.hint = Some(format!(
        "{} saves   {} keeps the name",
        app.keymap.keys_label(crate::keymap::Binding::Open),
        app.keymap.keys_label(crate::keymap::Binding::Dismiss),
    ));
    app.naming_folder = Some(at);
    app.overlay = Some(overlay);
    Action::None
}

/// draw the picture on the selected message across the pane
///
/// the picture has to be on disk already: one that is still coming down says so rather
/// than opening on a blank pane
pub fn view_attachment(app: &mut App) -> Action {
    // a file held in the composer is the one about to be sent, so that is what to look
    // at first: seeing it before it goes is the point of holding it
    app.viewer_message = None;
    if app.pending_files.is_empty() {
        let Some(message) = app.selected_message() else {
            app.notice = Some("there is no message under the cursor".to_owned());
            return Action::None;
        };
        // the message row carries the paths its pictures were cached at, so the viewer
        // draws the same file the pane drew. one still coming down says so in the viewer
        if message.medias.is_empty() && message.attachment_urls.is_empty() {
            app.notice = Some("that message has no picture on it".to_owned());
            return Action::None;
        }
        app.viewer_message = Some(message.id.clone());
    }
    show_file(app, 0);
    Action::None
}

/// show what janem has fetched this session and where each file got to
fn show_downloads(app: &mut App) -> Action {
    app.open_overlay(OverlayKind::Downloads);
    Action::None
}

/// say where a fetched file went, because a name alone does not tell you that
fn pick_download(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(row) = picked else {
        return Action::None;
    };
    let said = app
        .downloads
        .iter()
        .find(|download| download.name == row.label)
        .map(|download| match &download.state {
            crate::app::DownloadState::Fetching { .. } => {
                format!("{} has not come back yet", download.name)
            }
            crate::app::DownloadState::Saved(path) => path.clone(),
            crate::app::DownloadState::Failed(why) => format!("{} failed: {why}", download.name),
        });
    app.close_overlay();
    let Some(said) = said else {
        return Action::None;
    };
    // a file that is on disk opens the way a link does; anything else only has words to
    // give, so it says them in the notice line
    if app.downloads.iter().any(|download| {
        matches!(&download.state, crate::app::DownloadState::Saved(path) if *path == said)
    }) {
        return Action::OpenUrl { url: said };
    }
    app.notice = Some(said);
    Action::None
}

/// carry out what the thread menu was asked for
fn pick_thread_edit(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(thread) = app.thread_open.clone() else {
        app.notice = Some("that thread is no longer open".to_owned());
        return Action::None;
    };
    match picked.map(|item| item.label.as_str()) {
        Some("rename") => {
            // the prompt starts on the name the thread already carries, so a rename is a
            // small change to it rather than the whole name typed again
            let name = app
                .snapshot
                .threads
                .iter()
                .find(|row| row.id == thread.0)
                .map(|row| row.name.clone())
                .unwrap_or_default();
            app.rename_thread_prompt(&thread.0, &name);
            Action::None
        }
        Some("archive") => Action::EditThread {
            channel: thread.0,
            name: None,
            archived: Some(true),
        },
        _ => Action::None,
    }
}

/// open the thread hanging off the selected message, if it has one
fn open_thread(app: &mut App) -> Action {
    let Some(message) = app.selected_message() else {
        app.notice = Some(if app.forum.is_some() {
            "no message under the cursor, enter opens the post".to_owned()
        } else {
            "there is no message under the cursor".to_owned()
        });
        return Action::None;
    };
    let Some(id) = message.thread_id.clone() else {
        app.notice = Some("that message has no thread, shift+m starts one".into());
        return Action::None;
    };
    let name = format!("thread on {}", message.author);
    app.thread_open = Some((id.clone(), name.clone()));
    Action::OpenThread { id, name }
}

/// start editing the selected message, if it is yours
fn edit_selected(app: &mut App) -> Action {
    let Some(message) = app.selected_message() else {
        app.notice = Some("there is no message under the cursor".to_owned());
        return Action::None;
    };
    if !message.mine {
        app.notice = Some("you can only edit your own messages".into());
        return Action::None;
    }
    if !message.can_edit {
        app.notice = Some("that one cannot be edited".into());
        return Action::None;
    }
    let body = message.written.as_ref().unwrap_or(&message.body);
    let (id, body) = (message.id.clone(), body.clone());
    app.start_edit(id, body);
    Action::None
}

/// delete the selected message, if it is yours
fn delete_selected(app: &mut App) -> Action {
    let Some(message) = app.selected_message() else {
        app.notice = Some("there is no message under the cursor".to_owned());
        return Action::None;
    };
    if !message.mine && !app.holds(janem_discord::permission::MANAGE_MESSAGES) {
        app.notice = Some("you can only delete your own messages".into());
        return Action::None;
    }
    let message = message.id.clone();
    let channel = app
        .reading_channel()
        .or_else(|| app.selected_channel().map(|channel| channel.id.clone()));
    let Some(channel) = channel else {
        app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
        return Action::None;
    };
    // deleting cannot be taken back, so it asks first. the answer is held here, and
    // the confirmation runs the delete only when the row that says yes is picked
    // the question that is open is this one, so a prompt put away with esc leaves nothing
    // for this answer to be read as
    forget_questions(app);
    app.confirming = Some((channel, message));
    app.open_overlay(OverlayKind::Confirm);
    app.notice = Some("delete that message? y says yes, esc keeps it".to_owned());
    Action::None
}

/// go to a message a search found
fn pick_search(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(id) = item.description.clone() else {
        return Action::None;
    };
    // a person picked out of the people search is opened rather than jumped to: what the row
    // carries is their id, which is no message anywhere
    if app.search_scope == crate::app::SearchScope::People {
        let name = item.label.clone();
        return match id.parse::<u64>() {
            Ok(id) => open_person(app, janem_discord::UserId(id), &name),
            Err(_) => Action::None,
        };
    }
    // a hit on screen is landed on now; a hit further back asks for the page around it
    // rather than refusing, because the list offered it and a row that cannot be gone
    // to is a row that should not have been offered
    if let Some(index) = app.snapshot.messages.iter().position(|row| row.id == id) {
        app.focus = Pane::Messages;
        app.message_index = index;
        return Action::None;
    }
    let Some(channel) = app.reading_channel() else {
        app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
        return Action::None;
    };
    app.jump_to = Some((channel.clone(), id.clone()));
    app.jump_asked = Some(id.clone());
    app.notice = Some("fetching the messages around that hit".to_owned());
    Action::JumpToMessage { channel, message: id }
}

/// walking the file picker: a folder opens, a file is sent
///
/// the row's description is the full path, so the list never has to guess where it is:
/// what is shown is a name, and what is acted on is a path
fn pick_files(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(path) = item.description.clone() else {
        return Action::None;
    };
    let path = std::path::PathBuf::from(path);
    // a folder goes into the list, a file goes to the channel
    if item.label.ends_with('/') || item.label == ".." {
        app.files_at = path;
        app.remember_folder();
        app.open_overlay(OverlayKind::Files);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        return Action::None;
    }
    // sending from a folder makes it the folder to open in next time
    app.remember_folder();
    // the file is held rather than sent on the spot, so the line that explains it can
    // be typed first, and a second pick adds to the message instead of replacing the
    // first: five screenshots are one message, not five. picking one already held
    // takes it back off, and the box's title counts what is waiting
    if app.hold_file(path.display().to_string()) {
        app.focus = Pane::Messages;
        app.editing = true;
    }
    Action::None
}

/// the only thing on a member card that does something: mention them
/// your own card, from the keys rather than from your row in the member list: it is the same
/// card enter opens on yourself, so the cursor is put on you and the card is asked for the
/// way that path asks for it
fn open_own_card(app: &mut App) -> Action {
    let me = app.snapshot.me_id.clone();
    let Some(index) = app.snapshot.members.iter().position(|member| member.id == me) else {
        // a server that has not said which member you are cannot show your card, and
        // saying so is better than opening somebody else's
        app.notice = Some("this server has not said which member you are".to_owned());
        return Action::None;
    };
    app.member_index = index;
    app.focus = Pane::Members;
    // the account's own half of the card, not the half this server keeps for you
    app.card_here = false;
    app.open_overlay(OverlayKind::Profile);
    Action::OwnProfile {
        guild: app.selected_guild().map(|guild| guild.id.clone()),
    }
}

fn pick_profile(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    if item.label == "sign out" {
        return ask_to_sign_out(app, OverlayKind::Profile);
    }

    if item.label == "dm" {
        // the card is about one member, so the id comes from the selection rather
        // than from the row: nothing raw ends up on screen
        return match app.snapshot.members.get(app.member_index) {
            Some(member) => Action::OpenDirectMessage { user: member.id.clone() },
            None => Action::None,
        };
    }
    if item.label == "full profile" {
        let user = app.snapshot.members.get(app.member_index).and_then(|member| member.id.parse().ok());
        let guild = app.selected_guild().and_then(|row| row.id.parse().ok()).map(janem_discord::GuildId);
        app.close_overlay();
        return user.map_or(Action::None, |user| {
            Action::Ask(janem_discord::Ask::Person(janem_discord::UserId(user), guild))
        });
    }
    if item.label == "friend, ignore or block" {
        let who = app.snapshot.members.get(app.member_index);
        let who = who.and_then(|member| Some((janem_discord::UserId(member.id.parse().ok()?), member.name.clone())));
        return who.map_or(Action::None, |(id, name)| open_person(app, id, &name));
    }
    if item.label == "change your bio" {
        // the field is edited where it sits, the way the nickname and the name are: the pick
        // has already closed the card, so it is put back up with the cursor on this row
        app.open_overlay(OverlayKind::Profile);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your bio"));
        if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
            overlay.selected = at;
        }
        // the field starts on the bio the card drew, so it can be added to without typing the
        // whole thing again, and a bio that is not set starts empty
        let current = app.me_bio.clone().unwrap_or_default();
        app.bio_in_place(&current);
        // the card comes back to this row once the field is done with
        app.card_return = Some("change your bio".to_owned());
        return Action::None;
    }
    if item.label == "change your name" {
        // the card is about one member, and the name it offers to change is the one on
        // the account, so the current name comes from the same row the card drew
        let current = app
            .snapshot
            .members
            .get(app.member_index)
            .map(|member| member.name.clone())
            .unwrap_or_default();
        // the pick has already closed the card, so it is put back up with the cursor on this
        // row and the field is started on it, the way the nickname's is
        app.open_overlay(OverlayKind::Profile);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your name"));
        if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
            overlay.selected = at;
        }
        app.name_in_place(&current);
        // the card comes back to this row once the prompt is done with
        app.card_return = Some("change your name".to_owned());
        return Action::None;
    }
    if item.label == "pronouns" {
        app.close_overlay();
        app.guild_pronouns_prompt();
        // the card comes back to this row once the prompt is done with
        app.card_return = Some("pronouns".to_owned());
        return Action::None;
    }
    if item.label == "nickname" {
        // the field is edited where it sits rather than in a box of its own. the pick has
        // already closed the card by the time this runs - every pick closes what it was
        // picked from - so the card is put back up with the cursor on this row, and then the
        // field is started on it
        app.open_overlay(OverlayKind::Profile);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "nickname"));
        if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
            overlay.selected = at;
        }
        app.nickname_in_place();
        // the card comes back to this row once the field is done with
        app.card_return = Some("nickname".to_owned());
        return Action::None;
    }
    if item.label == "change your pronouns" {
        app.close_overlay();
        app.pronouns_prompt();
        // the card comes back to this row once the prompt is done with
        app.card_return = Some("change your pronouns".to_owned());
        return Action::None;
    }
    if item.label == "change your picture" {
        app.close_overlay();
        app.avatar_prompt();
        // the card comes back to this row once the prompt is done with
        app.card_return = Some("change your picture".to_owned());
        return Action::None;
    }
    if item.label == "start a group dm" {
        app.group_picks.clear();
        app.open_overlay(OverlayKind::People);
        return Action::None;
    }
    if item.label == "copy user id" {
        let id = app
            .snapshot
            .members
            .get(app.member_index)
            .map(|member| member.id.clone());
        return copy_and_say(app, id, "their user id");
    }
    if item.label != "mention" {
        return Action::None;
    }
    if let Some(name) = &item.description {
        if let Some(id) = app.snapshot.members.get(app.member_index).map(|member| member.id.clone()) {
            app.name_means(&format!("@{name}"), format!("<@{id}>"));
        }
        app.composer_insert(&format!("@{name} "));
        app.editing = true;
    }
    Action::None
}

/// add or remove a person from the group dm being started, or start it
fn pick_people(app: &mut App) -> Action {
    let Some(overlay) = app.overlay.as_ref() else {
        return Action::None;
    };
    let index = overlay.selected;
    let starting = overlay
        .filtered()
        .get(index)
        .map(|item| item.label == "start the group dm")
        .unwrap_or(false);
    if starting {
        if app.group_picks.is_empty() {
            app.notice = Some("pick someone first: enter adds a person to it".to_owned());
            return Action::None;
        }
        let users = std::mem::take(&mut app.group_picks);
        app.close_overlay();
        return Action::CreateGroupDm { users };
    }
    // the rows are the member list in order, so the row is the person. a filter leaves
    // some of them out, so the row is found in the whole list first
    let Some(place) = overlay.filtered().get(index).and_then(|picked| {
        overlay.items.iter().position(|item| std::ptr::eq(item, *picked))
    }) else {
        return Action::None;
    };
    let query = overlay.query.clone();
    let Some(member) = app.snapshot.members.get(place) else {
        return Action::None;
    };
    let id = member.id.clone();
    match app.group_picks.iter().position(|picked| picked == &id) {
        Some(at) => {
            app.group_picks.remove(at);
        }
        None => app.group_picks.push(id),
    }
    // the list is rebuilt so the row shows it is added, and the cursor stays where it
    // was so a second person is one press down
    app.open_overlay(OverlayKind::People);
    if let Some(overlay) = &mut app.overlay {
        overlay.query = query;
        overlay.selected = index.min(overlay.items.len().saturating_sub(1));
    }
    Action::None
}

/// go to where an inbox row happened
fn pick_inbox(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(target) = item.description.as_deref() else {
        return Action::None;
    };
    let channel = target.split(':').next().unwrap_or_default().to_owned();
    let message = target.split(':').nth(1).unwrap_or_default().to_owned();

    // the channel may be in another server, and the list only holds the open one
    match app.snapshot.channels.iter().position(|row| row.id == channel) {
        Some(index) => {
            app.channel_index = index;
            app.thread_open = None;
            // a message in a channel that is not open yet is not on screen to point at,
            // and its page has not been asked for, so the jump waits for the page rather
            // than landing at the bottom of the channel with nothing said
            if let Some(position) = app.snapshot.messages.iter().position(|row| row.id == message) {
                app.message_index = position;
            } else {
                app.jump_to = Some((channel.clone(), message));
            }
            Action::SelectChannel(channel)
        }
        None => {
            // the channel is in another server, so the server is switched and the jump
            // waits for that server's channel list: the snapshot only ever holds the
            // channels of the server being read
            let guild = item.key.clone().unwrap_or_default();
            if app.selected_guild().is_some_and(|row| row.id == guild) && !app.snapshot.channels.is_empty() {
                // this server is the open one, and what is not in its list is a thread
                app.open_thread_by_id(&channel);
                app.jump_to = Some((channel.clone(), message));
                return Action::SelectChannel(channel);
            }
            match app.snapshot.guilds.iter().position(|row| row.id == guild) {
                Some(index) => {
                    app.guild_index = index;
                    app.thread_open = None;
                    app.pending_channel = Some(channel.clone());
                    app.jump_to = Some((channel, message));
                    Action::None
                }
                None => {
                    app.notice =
                        Some("that is in another server, open it from the rail first".to_owned());
                    Action::None
                }
            }
        }
    }
}

/// jump to a pinned message when it is in the channel being read
/// one line for a list that shows a message: the author, a colon, and as much of the
/// words as fits the narrowest box the list opens in, so the author's name cannot push
/// the sentence out of the box and the sentence cannot push the author out
/// a pin's row: who sent it and when, and the whole of what it said, because a pin is read as
/// a message and the list wraps it rather than cutting it to one line
fn pin_row(author: String, when: &str, content: &str, id: &str) -> (String, String) {
    let line = if when.is_empty() {
        format!("{author}: {content}")
    } else {
        format!("{when} {author}: {content}")
    };
    (id.to_owned(), line)
}

fn hit_row(author: String, when: &str, content: &str, id: &str) -> (String, String) {
    // a hit that came out of a message says when it was sent as well as who sent it, so a list
    // of them reads down as the conversation they came out of rather than as bare lines
    let prefix = if when.is_empty() {
        format!("{author}: ")
    } else {
        format!("{when} {author}: ")
    };
    (
        id.to_owned(),
        crate::app::fit_words(&prefix, content, crate::app::ROW_ROOM),
    )
}

/// what enter on a message does: one that has a thread opens the thread, and one without keeps
/// the menu the actions key asks for. the mouse asks the same question, so a double click and
/// enter open the same thing rather than each having its own idea
fn open_message(app: &mut App) -> Action {
    if app.selected_message().is_some_and(|message| message.thread_id.is_some()) {
        return open_thread(app);
    }
    app.open_overlay(OverlayKind::Actions);
    Action::None
}

/// whether a pins list that just arrived is about the channel being read
fn pins_are_here(app: &App, channel_id: &str) -> bool {
    app.reading_channel().as_deref() == Some(channel_id)
}

/// where a link to a place in discord goes: the server, the channel and the message in it
fn place_in(url: &str) -> Option<(&str, &str, Option<&str>)> {
    let rest = url.split_once("://")?.1;
    let (host, path) = rest.split_once('/')?;
    let known = ["discord.com", "ptb.discord.com", "canary.discord.com", "discordapp.com"];
    if !known.contains(&host) {
        return None;
    }
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.strip_prefix("channels/")?.split('/').filter(|part| !part.is_empty());
    let (guild, channel, message) = (parts.next()?, parts.next()?, parts.next());
    let number = |id: &str| id.bytes().all(|byte| byte.is_ascii_digit());
    let fits = (guild == "@me" || number(guild)) && number(channel) && message.is_none_or(number);
    fits.then_some((if guild == "@me" { "dm" } else { guild }, channel, message))
}

/// open a link: a place in discord that can be gone to from here is gone to, and the browser
/// has the rest
fn open_link(app: &mut App, url: String) -> Action {
    let Some((guild, channel, message)) = place_in(&url) else {
        return Action::OpenUrl { url };
    };
    if app.snapshot.guilds.iter().all(|row| row.id != guild) {
        return Action::OpenUrl { url };
    }
    let Some(message) = message else {
        // only the ones in the lists can be gone to by themselves
        let listed = app.places.iter().any(|place| place.guild == guild && place.channel == channel)
            || app.snapshot.channels.iter().any(|row| row.id == channel);
        return if listed { go_to(app, guild, channel) } else { Action::OpenUrl { url } };
    };
    let item = crate::app::OverlayItem {
        label: String::new(),
        key: Some(guild.to_owned()),
        description: Some(format!("{channel}:{message}")),
    };
    pick_inbox(app, Some(&item))
}

/// open the link picked out of a message's list
///
/// the row carries the url itself, so the pick is the url and there is nothing
/// to look up afterwards
fn pick_link(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    match picked {
        Some(item) => open_link(app, item.label.clone()),
        None => Action::None,
    }
}

fn pick_pin(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(id) = item.description.as_deref() else {
        return Action::None;
    };
    match app.snapshot.messages.iter().position(|message| message.id == id) {
        Some(index) => {
            // the cursor goes to the conversation as well as to the message: a jump that
            // moves a cursor in a pane nobody is looking at is a jump nobody sees
            app.focus = Pane::Messages;
            app.message_index = index;
            Action::None
        }
        None => {
            app.notice = Some("that pin is further back than the messages loaded".to_owned());
            Action::None
        }
    }
}

/// what picking a row in the message actions overlay does
/// tick or untick the answer under the cursor in a poll's list, keeping the cursor where it
/// was, because somebody ticking four answers does not want to find the list again
fn tick_poll(app: &mut App) {
    let Some(on) = app.overlay.as_ref().map(|overlay| overlay.selected) else {
        return;
    };
    let Some(answer) = app
        .selected_message()
        .and_then(|row| row.poll_answers.get(on))
        .map(|(id, _)| *id)
    else {
        return;
    };
    if let Some(at) = app.poll_ticks.iter().position(|tick| *tick == answer) {
        app.poll_ticks.remove(at);
    } else {
        app.poll_ticks.push(answer);
    }
    app.open_overlay(OverlayKind::Poll);
    if let Some(overlay) = &mut app.overlay {
        overlay.selected = on.min(overlay.items.len().saturating_sub(1));
    }
}

/// the poll's list: a row ticks, and the last row sends what is ticked
/// tick an answer on a server's question, or say why the ticks cannot be sent
///
/// the rows are the questions with their answers under them, in that order, so the row the cursor
/// is on says which answer it is without the row carrying an id the overlay would then draw
fn pick_onboarding(app: &mut App, at: usize) -> Action {
    let mut rows: Vec<Option<(String, String)>> = Vec::new();
    for prompt in &app.snapshot.onboarding {
        rows.push(None);
        for option in &prompt.options {
            rows.push(Some((prompt.id.clone(), option.id.clone())));
        }
    }
    let send = rows.len();
    rows.push(None);
    if at == send {
        app.notice = Some(
            "discord publishes no way to record these answers, so the ticks stay here".to_owned(),
        );
        // the pick closed the list, and this one is not a pick that goes anywhere: the screen
        // stays, with the cursor still on the row that said it
        app.open_overlay(OverlayKind::Onboarding);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = send;
        }
        return Action::None;
    }
    let Some(Some((question, answer))) = rows.get(at).cloned() else { return Action::None };
    let one = app
        .snapshot
        .onboarding
        .iter()
        .find(|prompt| prompt.id == question)
        .is_some_and(|prompt| prompt.dropdown);
    let ticks = app.onboarding_picks.entry(question).or_default();
    match ticks.iter().position(|id| *id == answer) {
        Some(found) => {
            ticks.remove(found);
        }
        None => {
            // a question that takes one answer takes the new one instead of the old
            if one {
                ticks.clear();
            }
            ticks.push(answer);
        }
    }
    // the rows are built again so the tick shows, and the cursor stays on the row it was on
    app.open_overlay(OverlayKind::Onboarding);
    if let Some(overlay) = &mut app.overlay {
        overlay.selected = at;
    }
    Action::None
}

fn pick_poll(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    if !item.label.starts_with("send ") {
        if item.label == "nothing ticked" || item.label == "this message has no poll" {
            app.notice = Some("nothing is ticked yet".to_owned());
            return Action::None;
        }
        tick_poll(app);
        return Action::None;
    }
    let Some(message) = app.selected_message().map(|row| row.id.clone()) else {
        return Action::None;
    };
    if app.poll_ticks.is_empty() {
        app.notice = Some("nothing is ticked yet".to_owned());
        return Action::None;
    }
    let answers = std::mem::take(&mut app.poll_ticks);
    Action::VotePollMany { message, answers }
}

fn pick_message_action(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    // a reply can send the cursor to the message it answers
    if let Some(rest) = item.label.strip_prefix("go to ") {
        if rest.ends_with("'s message") {
            app.notice = app.jump_to_reply();
            return Action::None;
        }
    }
    if item.label.starts_with("about ") {
        let who = app.selected_message().and_then(|row| Some((row.author_id.parse().ok()?, row.author.clone())));
        return who.map_or(Action::None, |(id, name)| open_person(app, janem_discord::UserId(id), &name));
    }
    match item.label.as_str() {
        "reply" => {
            if let Some(message) = app.selected_message() {
                let to = (message.id.clone(), message.author.clone());
                app.start_reply(to);
            }
            Action::None
        }
        "react" => {
            app.open_overlay(OverlayKind::Reactions);
            Action::None
        }
        "open thread" => open_thread(app),
        "vote on the poll" => {
            // a list opened again starts with nothing ticked, so an old answer cannot ride
            // along with this one
            app.poll_ticks.clear();
            app.open_overlay(OverlayKind::Poll);
            Action::None
        }
        "play it" => match app.selected_message().and_then(crate::app::playable) {
            Some(url) => Action::Play { url },
            None => Action::None,
        },
        "who reacted" | "translate" => {
            let message = app.selected_message().and_then(|row| row.id.parse().ok());
            let channel = app.reading_channel().and_then(|id| id.parse().ok());
            match (channel, message) {
                (Some(channel), Some(message)) => {
                    let (channel, message) = (janem_discord::ChannelId(channel), janem_discord::MessageId(message));
                    Action::Ask(if item.label == "translate" {
                        janem_discord::Ask::Translate(channel, message)
                    } else {
                        janem_discord::Ask::Reactors(channel, message)
                    })
                }
                _ => Action::None,
            }
        }
        "pin" | "unpin" => {
            let Some(message) = app.selected_message().map(|row| row.id.clone()) else {
                app.notice = Some("there is no message under the cursor".to_owned());
                return Action::None;
            };
            let Some(channel) = app.reading_channel() else {
                app.notice = Some("pick a channel first, j and k walk the channel list".to_owned());
                return Action::None;
            };
            // the same row pins and unpins: which one it is comes from the message itself,
            // so nobody has to know a second key
            let pinned = app.selected_message().is_some_and(|row| row.pinned);
            if pinned {
                app.notice = Some("unpinned".to_owned());
                return Action::PinMessage { channel, message, pinned: false };
            }
            // pinning puts a message at the top of the channel for everybody in it, so it is
            // asked about first; unpinning puts it back and needs no question
            ask_first(app, "pin this message", Action::PinMessage { channel, message, pinned: true });
            Action::None
        }
        // copying is the one thing a chat client is used for every day, so it goes to
        // the clipboard through the terminal rather than being a row that says it is not
        // wired up yet
        "copy text" => copy_and_say(app, app.selected_message().map(|row| row.body.clone()), "the text"),
        "copy message id" => {
            copy_and_say(app, app.selected_message().map(|row| row.id.clone()), "the message id")
        }
        "copy link" => copy_and_say(app, message_link(app), "a link to the message"),
        "save the picture" => save_picture(app),
        "save the file" => save_file(app),
        "show what is hidden" => {
            app.uncover();
            Action::None
        }
        "hide it again" => {
            if let Some(id) = app.selected_message().map(|row| row.id.clone()) {
                app.uncovered.remove(&id);
            }
            Action::None
        }
        "try the picture again" => {
            // a picture that did not draw is usually a download that had not finished,
            // so this forgets what was known about it and the next frame reads the file
            let pictures: Vec<String> = app
                .selected_message()
                .map(|row| row.medias.clone())
                .unwrap_or_default();
            if pictures.is_empty() {
                app.notice = Some("that message has no picture on it".to_owned());
                return Action::None;
            }
            let mut cache = app.media.borrow_mut();
            for path in &pictures {
                cache.forget(path);
            }
            drop(cache);
            app.notice = Some(format!(
                "reading {} again",
                if pictures.len() == 1 {
                    "the picture".to_owned()
                } else {
                    format!("{} pictures", pictures.len())
                }
            ));
            Action::None
        }
        "open link" => open_selected(app),
        "edit" => edit_selected(app),
        "delete" => delete_selected(app),
        other => {
            app.notice = Some(format!("{other} is not wired to discord yet"));
            Action::None
        }
    }
}

/// ask for the files on the selected message, so they can be copied into downloads when they
/// land. a file that is not a picture has no local copy until something asks for one
fn save_file(app: &mut App) -> Action {
    let Some(message) = app.selected_message() else {
        app.notice = Some("there is no message under the cursor".to_owned());
        return Action::None;
    };
    let id = message.id.clone();
    // the name comes from the url itself, which is where discord puts the file name
    let mut files: std::collections::VecDeque<_> = message
        .attachment_urls
        .iter()
        .map(|url| (id.clone(), url.clone(), crate::app::name_in_url(url)))
        .collect();
    for (_, url, name) in &files {
        app.downloads.push(crate::app::DownloadRow {
            name: name.clone(),
            state: crate::app::DownloadState::Fetching { got: 0, total: None },
        });
        app.saving.push((url.clone(), name.clone()));
    }
    let many = files.len();
    let Some((message_id, url, filename)) = files.pop_front() else {
        app.notice = Some("that message has no file on it".to_owned());
        return Action::None;
    };
    app.notice = Some(if many == 1 { format!("fetching {filename}") } else { format!("fetching {many} files") });
    app.more_files = files.into();
    Action::FetchAttachment { message_id, url, filename }
}

/// copy a file that has just landed where a person looks for it, and say where it went
fn save_downloaded(path: &str, name: &str) -> (crate::app::DownloadState, String) {
    save_downloaded_into(path, name, &App::save_folder())
}

/// where to save a file so that it does not replace one that is already there
fn free_name(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    let (stem, dot) = match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    std::iter::once(folder.join(name))
        .chain((1..1000).map(|copy| folder.join(format!("{stem} ({copy}){dot}"))))
        .find(|at| !at.exists())
        .unwrap_or_else(|| folder.join(name))
}

/// the same, into a folder named here, so a test does not write to a real downloads
fn save_downloaded_into(
    path: &str,
    name: &str,
    folder: &std::path::Path,
) -> (crate::app::DownloadState, String) {
    let at = free_name(folder, name);
    match std::fs::copy(path, &at) {
        Ok(_) => (
            crate::app::DownloadState::Saved(at.display().to_string()),
            format!("saved {name} to {}", folder.display()),
        ),
        Err(error) => (
            crate::app::DownloadState::Failed(error.to_string()),
            format!("{name} came down but could not be copied: {error}"),
        ),
    }
}

/// copy the pictures on the selected message into the folder a person looks in
///
/// a picture you cannot get out of the client is a picture you have to screenshot, so
/// this is the one action that takes something out of janem and puts it where the rest
/// of the machine can see it
fn save_picture(app: &mut App) -> Action {
    save_picture_into(app, &App::save_folder())
}

/// the same, into a folder named here, so a test does not write to a real downloads
fn save_picture_into(app: &mut App, folder: &std::path::Path) -> Action {
    let pictures: Vec<(String, String)> = app
        .selected_message()
        .map(crate::app::files_on)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|file| Some((file.path?, file.name)))
        .collect();
    if pictures.is_empty() {
        app.notice = Some("that message has no picture on it".to_owned());
        return Action::None;
    }
    let mut saved = 0;
    let mut missed = 0;
    for (path, name) in &pictures {
        if std::fs::copy(path, free_name(folder, name)).is_ok() {
            saved += 1;
        } else {
            missed += 1;
        }
    }
    app.notice = Some(match (saved, missed) {
        (0, _) => format!("nothing could be saved to {}", folder.display()),
        (1, 0) => format!("saved the picture to {}", folder.display()),
        (many, 0) => format!("saved {many} pictures to {}", folder.display()),
        (many, missed) => format!(
            "saved {many} pictures to {}, {missed} could not be copied",
            folder.display()
        ),
    });
    Action::None
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn copying_nothing_says_it_as_a_failure() {
        let mut app = App::new(crate::theme::Theme::default());
        copy_and_say(&mut app, None, "the text");
        assert_eq!(app.notice_kind, crate::app::Notice::Wrong);
    }

    #[test]
    fn half_a_page_is_half_the_list_and_not_a_fixed_ten() {
        // the same key has to move the same part of what is on screen at every size, so a
        // tall list moves further than a short one
        let mut app = App::new(crate::theme::Theme::default());
        app.focus = Pane::Channels;
        let mut regions = app.regions.get();
        regions.channels.height = 21;
        app.regions.set(regions);
        assert_eq!(half_a_page(&app), 10);
        regions.channels.height = 7;
        app.regions.set(regions);
        assert_eq!(half_a_page(&app), 3);
        regions.channels.height = 1;
        app.regions.set(regions);
        assert_eq!(half_a_page(&app), 1, "the key has to move even in a list of no height");
    }
}

/// put something on the clipboard and say what went there
///
/// the sentence names what was copied rather than saying "copied", because a clipboard
/// is invisible and the only proof a person gets is the words
fn copy_and_say(app: &mut App, text: Option<String>, what: &str) -> Action {
    let Some(text) = text else {
        app.wrong("there is no message under the cursor");
        return Action::None;
    };
    // a clipboard is invisible, so its answer is either news that it worked or news that
    // it did not, and the card says which by its edge as well as by its words
    match crate::clipboard::copy(&text) {
        Ok(()) => app.done(format!("copied {what}")),
        Err(err) => app.wrong(format!("could not reach the clipboard: {err}")),
    }
    Action::None
}

/// a discord link to the message under the cursor
///
/// the shape is the one discord itself uses: server, channel, message, or @me for a
/// direct message, which has no server
fn message_link(app: &App) -> Option<String> {
    let message = app.selected_message()?;
    let channel = app.reading_channel()?;
    let guild = app
        .snapshot
        .guilds
        .get(app.guild_index)
        .map(|guild| guild.id.clone())
        .filter(|id| !id.is_empty() && id != "dm")
        .unwrap_or_else(|| "@me".to_owned());
    Some(format!("https://discord.com/channels/{guild}/{channel}/{}", message.id))
}

/// open the thread a row names, and move the rail to the channel it hangs off
///
/// a thread is a row of its own in more than one list, so the lookup lives in one place
/// rather than in each list's pick. the label is matched whole, with the thread glyph or
/// without it, so a thread called "general" cannot be found by a row for "general chat"
fn open_thread_row(app: &mut App, item: &crate::app::OverlayItem) -> Option<Action> {
    let wanted = item.key.as_deref()?.strip_prefix("thread:")?;
    let thread = app.snapshot.threads.iter().find(|row| row.id == wanted)?;
    let (id, name, parent_id) = (
        thread.id.clone(),
        thread.name.clone(),
        thread.parent_id.clone(),
    );
    // the rail moves to the channel the thread hangs off, so leaving the thread lands
    // there and the rail is not pointing somewhere else in the meantime
    if let Some(index) = app
        .snapshot
        .channels
        .iter()
        .position(|row| row.id == parent_id)
    {
        app.channel_index = index;
    }
    app.thread_open = Some((id.clone(), name.clone()));
    Some(Action::OpenThread { id, name })
}

/// what enter does in the thread browser: opens the thread the row names
fn pick_thread(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    match open_thread_row(app, item) {
        Some(action) => action,
        None => {
            // the list was built from the threads that were known when it opened, and a
            // thread can be archived while it is on screen
            app.notice = Some("that thread is not in this list any more".to_owned());
            Action::None
        }
    }
}

/// what enter does in the channel switcher: goes to the channel the row names
///
/// the rows carry the name because that is what is worth reading, so the id is looked
/// up from it here
fn pick_switcher(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    // a thread is a row of its own, and going to one is opening its channel
    if let Some(action) = open_thread_row(app, item) {
        return action;
    }
    if let Some((guild, channel)) = item.key.as_deref().and_then(|key| key.split_once(':')) {
        return go_to(app, guild, channel);
    }
    // the row is drawn with the rail's glyph in front of the name, so the channel is the
    // one whose name the row carries, with that glyph or without it. the whole label is
    // compared rather than its end, so a channel called "general" cannot be found by a
    // row for "general chat"
    let found = app
        .snapshot
        .channels
        .iter()
        .find(|row| {
            !row.is_category
                && (item.label == row.name
                    || item.label
                        == format!(
                            "{} {}",
                            if row.is_voice {
                                app.theme.icons.voice_channel
                            } else {
                                app.theme.icons.text_channel
                            },
                            row.name
                        ))
        })
        .map(|row| row.id.clone());
    // a dm lives on the dm list, so going to one is two moves: the rail to the dm list
    // and the channel list to that person. that list is built in the same order as the
    // dms it is made of, so the row's own position is the channel's
    if let Some(index) = app.snapshot.dms.iter().position(|row| row.name == item.label) {
        let dm = app.snapshot.dms[index].clone();
        app.guild_index = 0;
        app.channel_index = index;
        app.pending_channel = Some(dm.id.clone());
        app.focus = Pane::Messages;
        app.editing = true;
        return Action::SelectChannel(dm.id);
    }
    match found {
        Some(id) => {
            app.remember_guild();
            app.remember_channel(&id);
            if let Some(at) = app.snapshot.channels.iter().position(|row| row.id == id) {
                app.channel_index = at;
                app.unfold_row(at);
                app.thread_open = None;
                if !app.snapshot.channels[at].is_voice && !app.snapshot.channels[at].is_forum {
                    app.focus = Pane::Messages;
                    app.editing = true;
                }
            }
            Action::SelectChannel(id)
        }
        None => {
            app.notice = Some("that channel is not in this list any more".to_owned());
            Action::None
        }
    }
}

/// what enter does in the command palette: runs the action the row names
fn pick_palette(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some((_, binding, _)) =
        crate::app::PALETTE.iter().find(|(label, _, _)| *label == item.label)
    else {
        return Action::None;
    };
    // the row runs the same code its key runs, so the two can never disagree
    dispatch(app, *binding)
}

/// watch the share of whoever is on the row, or stop
fn pick_stream(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else { return Action::None };
    let who = crate::app::streams(app).into_iter().find(|(_, row)| row.label == item.label && row.description == item.description);
    let Some(id) = who.and_then(|(id, _)| id) else {
        let shares = item.description.as_deref().is_some_and(|what| what.starts_with("sharing"));
        app.notice = Some(if shares { "a share is watched from the call it is in: join that first" } else { "there is no share to watch there" }.to_owned());
        return Action::None;
    };
    let on = app.watching.as_ref().is_none_or(|(now, _)| *now != id);
    (app.preview, app.preview_big, app.watch_paused) = (None, false, false);
    app.watching = on.then(|| (id.clone(), item.label.clone()));
    app.notice = Some(if on { format!("asking for {}'s share, S makes it big", item.label) } else { "not watching any more".to_owned() });
    Action::WatchShare { user: id.parse().ok().filter(|_| on).map(janem_discord::UserId) }
}

/// what enter does in the delete confirmation
fn pick_confirm(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    // leaving a server is its own question, and it is taken whether or not it is the one that
    // was asked, so a question put away with esc leaves nothing behind for a later answer
    if let Some(thread) = app.deleting_thread.take() {
        let yes = picked.is_some_and(|item| item.label.starts_with("yes"));
        let deleting = thread.parse::<u64>().ok().map(janem_discord::ChannelId);
        return match (yes, deleting) {
            (true, Some(thread)) => Action::Chore(janem_discord::Chore::DeleteThread(thread)),
            _ => Action::None,
        };
    }
    if let Some(guild) = app.leaving_server.take() {
        let yes = picked.is_some_and(|item| item.label.starts_with("yes"));
        let leaving = guild.parse::<u64>().ok().map(janem_discord::GuildId);
        return match (yes, leaving) {
            (true, Some(guild)) => Action::Chore(janem_discord::Chore::LeaveGuild(guild)),
            _ => Action::None,
        };
    }
    let Some((channel, message)) = app.confirming.take() else {
        return Action::None;
    };
    match picked.map(|item| item.label.as_str()) {
        Some(label) if label.starts_with("yes") => Action::Delete { channel, message },
        _ => Action::None,
    }
}

/// the list of what can be done to the thing the keys are on
fn open_chores(app: &mut App) -> Action {
    app.chore_asked = None;
    let rows: Vec<(String, Action, Option<String>)> =
        chores(app).into_iter().filter_map(|(words, action)| as_it_stands(app, words, action)).collect();
    // the ones that cannot be picked stay in the list and are marked with the reason, so the
    // box can draw them faint and say why rather than pretending they were never there
    app.dim_chores = rows.iter().filter_map(|(words, _, why)| why.clone().map(|why| (words.clone(), why))).collect();
    app.chores = rows.into_iter().map(|(words, action, _)| (words, action)).collect();
    if app.chores.is_empty() {
        app.notice = Some("there is nothing to do to this".to_owned());
    } else {
        app.open_overlay(OverlayKind::RowActions);
        // the same rows mean different things over a server, a channel and a thread, so the
        // list says which of them it is about rather than leaving the reader to work it out
        // a forum is the channel the list is about when its posts are what is on screen, and
        // its name is the one the pane is headed with, so the box says that rather than the
        // channel the forum was opened from
        let about = app
            .forum
            .as_ref()
            .filter(|_| app.thread_open.is_none())
            .map(|(_, name)| name.clone())
            .or_else(|| app.thread_open.as_ref().map(|(_, name)| name.clone()))
            .or_else(|| match app.focus {
                Pane::Guilds => app.selected_guild().map(|row| row.name.clone()),
                _ => app.selected_channel().map(|row| row.name.clone()),
            });
        if let Some(about) = about
            && let Some(overlay) = &mut app.overlay
        {
            overlay.title = Some(format!("do what to {about}"));
        }
    }
    Action::None
}

/// the lengths a server or a channel can be quieted for, about whatever the keys are on
fn mute_rows(app: &App) -> Vec<(String, Action)> {
    use janem_discord::{ChannelId, Chore, GuildId};
    let server = app.selected_guild().filter(|row| row.id != "dm").and_then(|row| row.id.parse::<u64>().ok()).map(GuildId);
    // a server is quieted whole; a channel is quieted inside the server it is in
    let channel = (app.focus != Pane::Guilds)
        .then(|| app.selected_channel().and_then(|row| row.id.parse::<u64>().ok()).map(ChannelId))
        .flatten();
    [
        ("15 minutes", Some(15)),
        ("1 hour", Some(60)),
        ("3 hours", Some(180)),
        ("8 hours", Some(480)),
        ("24 hours", Some(1440)),
        ("until unmuted", Some(0)),
    ]
    .into_iter()
    .map(|(words, minutes)| (words.to_owned(), Action::Chore(Chore::Mute { guild: server, channel, minutes })))
    .collect()
}

/// the thread or post the keys are on, the way the list of rows finds it
fn about_here(app: &App) -> Option<janem_discord::ChannelId> {
    let about = match app.focus {
        Pane::Messages => app.thread_open.as_ref().map(|(id, _)| id),
        Pane::Channels if app.forum.is_some() => app.snapshot.posts.get(app.post_index).map(|post| &post.id),
        _ => None,
    };
    about.and_then(|id| id.parse::<u64>().ok()).map(janem_discord::ChannelId)
}

/// a moment in milliseconds since the epoch, as the timestamp a clock reads
fn when(ms: i64) -> String {
    use chrono::{DateTime, Utc};
    DateTime::from_timestamp_millis(ms).map(|at| at.with_timezone(&Utc).to_rfc3339()).unwrap_or_default()
}

/// the rooms somebody in the call can be moved to, about the person the keys are on
fn move_rows(app: &App) -> Vec<(String, Action)> {
    use janem_discord::{ChannelId, Chore, GuildId, UserId};
    let Some(guild) = app.selected_guild().filter(|row| row.id != "dm").and_then(|row| row.id.parse::<u64>().ok()).map(GuildId) else {
        return Vec::new();
    };
    let Some(member) = app.voice_members.get(app.voice_index) else { return Vec::new() };
    let Some(user) = member.user_id.parse::<u64>().ok().map(UserId) else { return Vec::new() };
    let here = app.selected_channel().map(|row| row.id.clone()).unwrap_or_default();
    app.snapshot
        .channels
        .iter()
        .filter(|other| other.is_voice && other.id != here)
        .filter_map(|other| {
            let to = other.id.parse::<u64>().ok().map(ChannelId)?;
            Some((other.name.clone(), Action::Chore(Chore::Move(guild, user, Some(to)))))
        })
        .collect()
}

/// the levels a thread can tell you about, the one that holds marked as it is
fn thread_news_rows(app: &App) -> Vec<(String, Action)> {
    use janem_discord::Chore;
    let Some(thread) = about_here(app) else { return Vec::new() };
    let held = app.standings.get(&thread.0).and_then(|now| now.level);
    [
        ("everything", 2u8),
        ("mentions only", 4),
        ("nothing", 8),
    ]
    .into_iter()
    .map(|(words, flag)| {
        let now = held.is_some_and(|level| 2u64 << level == u64::from(flag));
        (if now { format!("{words} (now)") } else { words.to_owned() }, Action::Chore(Chore::ThreadNews(thread, flag)))
    })
    .collect()
}

/// the levels one channel can tell you about, the one that holds marked as it is
///
/// a channel's own answer sits over its server's, so this is the list to open while the keys
/// are on a channel rather than on the rail
fn channel_news_rows(app: &App) -> Vec<(String, Action)> {
    use janem_discord::{ChannelId, Chore, GuildId};
    let Some(server) = app
        .selected_guild()
        .filter(|row| row.id != "dm")
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(GuildId)
    else {
        return Vec::new();
    };
    let Some(channel) = app
        .selected_channel()
        .or_else(|| app.reading_channel().and_then(|id| app.snapshot.channels.iter().find(|row| row.id == id)))
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(ChannelId)
    else {
        return Vec::new();
    };
    let held = app.standings.get(&channel.0).and_then(|now| now.level);
    [
        ("everything", 0u8),
        ("mentions only", 1),
        ("nothing", 2),
    ]
    .into_iter()
    .map(|(words, level)| {
        let now = held == Some(level);
        (
            if now { format!("{words} (now)") } else { words.to_owned() },
            Action::Chore(Chore::ChannelNews(server, channel, level)),
        )
    })
    .collect()
}

/// the levels a server can tell you about, the one that holds marked as it is
fn news_rows(app: &App) -> Vec<(String, Action)> {
    use janem_discord::{Chore, GuildId};
    let Some(server) = app.selected_guild().filter(|row| row.id != "dm").and_then(|row| row.id.parse::<u64>().ok()).map(GuildId) else {
        return Vec::new();
    };
    let held = app.standings.get(&server.0).and_then(|now| now.level);
    [
        ("everything", 0u8),
        ("mentions only", 1),
        ("nothing", 2),
    ]
    .into_iter()
    .map(|(words, level)| {
        let now = held == Some(level);
        (if now { format!("{words} (now)") } else { words.to_owned() }, Action::Chore(Chore::ServerNews(server, level)))
    })
    .collect()
}

/// a row of that list, and whether it is one that would change nothing right now.
///
/// why this account may not do this to the thread under the keys, and what the list says when
/// it may not. only the thread being looked at is asked about: every other chore is its own
/// business, and a permission it does not need is not one to invent
fn why_not(app: &App, chore: &janem_discord::Chore) -> Option<String> {
    use janem_discord::Chore;
    let thread = about_here(app)?;
    let id = match chore {
        Chore::Lock(id, _) | Chore::PinPost(id, _) | Chore::DeleteThread(id) | Chore::Pace(id, _) => id,
        Chore::Archive(id, _) | Chore::Quiet(id, _) => id,
        _ => return None,
    };
    if *id != thread {
        return None;
    }
    let stands = app.standings.get(&thread.0).copied();
    let locked = stands.is_some_and(|now| now.locked);
    let moderator = app.may(janem_discord::permission::MANAGE_THREADS);
    // whoever started it may close it, and anybody may open one that is not locked
    let allowed = match chore {
        Chore::Lock(..) | Chore::PinPost(..) | Chore::DeleteThread(_) | Chore::Pace(..) => moderator,
        Chore::Archive(_, true) | Chore::Quiet(..) => moderator || stands.is_none_or(|now| now.mine),
        Chore::Archive(_, false) => moderator || !locked,
        _ => true,
    };
    (!allowed).then(|| match chore {
        Chore::Archive(_, false) => "only a moderator can reopen a locked thread".to_owned(),
        _ => "only a moderator can do that to this thread".to_owned(),
    })
}

/// a row about making something what it already is stays in the list, dimmed: a list that
/// quietly drops it is shorter than the thing it describes, and hides that the option is
/// there at all. `None` is for a row that is not this list's business
fn as_it_stands(app: &App, words: String, action: Action) -> Option<(String, Action, Option<String>)> {
    use janem_discord::Chore;
    let Action::Chore(chore) = &action else { return Some((words, action, None)) };
    // a row this account may not use at all is the same shape as one that would change
    // nothing: the option is there, it is just not available, and a notice that names which
    // of the two it is keeps the faint row from being a mystery
    if let Some(why) = why_not(app, chore) {
        return Some((words, action, Some(why)));
    }
    let at = |id: u64| app.standings.get(&id);
    let (known, already) = match *chore {
        Chore::Mute { guild, channel, minutes } => {
            let id = channel.map(|id| id.0).or(guild.map(|id| id.0));
            (id.and_then(at), id.and_then(at).is_some_and(|now| now.muted == minutes.is_some()))
        }
        Chore::Follow(id, on) => (at(id.0), at(id.0).is_some_and(|now| now.followed == on)),
        Chore::Archive(id, on) => (at(id.0), at(id.0).is_some_and(|now| now.closed == on)),
        Chore::Lock(id, on) => (at(id.0), at(id.0).is_some_and(|now| now.locked == on)),
        Chore::PinPost(id, on) => (at(id.0), at(id.0).is_some_and(|now| now.pinned == on)),
        Chore::Quiet(id, minutes) => {
            let now = at(id.0).is_some_and(|now| now.quiet == Some(minutes));
            return Some((if now { format!("{words} (now)") } else { words }, action, already_now(now)));
        }
        Chore::Pace(id, seconds) => {
            let now = at(id.0).is_some_and(|now| now.pace == seconds);
            return Some((if now { format!("{words} (now)") } else { words }, action, already_now(now)));
        }
        Chore::ChannelNews(_, id, level) => {
            let now = at(id.0).and_then(|now| now.level).is_some_and(|held| held == level);
            return Some((if now { format!("{words} (now)") } else { words }, action, already_now(now)));
        }
        Chore::ServerNews(id, level) => {
            let now = at(id.0).is_some_and(|now| now.level.map(u32::from) == Some(u32::from(level)));
            return Some((if now { format!("{words} (now)") } else { words }, action, already_now(now)));
        }
        Chore::ThreadNews(id, flag) => {
            let now = at(id.0).and_then(|now| now.level).is_some_and(|level| 2u64 << level == u64::from(flag));
            return Some((if now { format!("{words} (now)") } else { words }, action, already_now(now)));
        }
        _ => (None, false),
    };
    // a row about something this account knows nothing about is not dimmed: it is a thing that
    // can be done, it is just not done yet
    Some((words, action, already_now(known.is_some() && already)))
}

/// the notice a faint row gives when what it offers is what already is
fn already_now(now: bool) -> Option<String> {
    now.then(|| "that is what it already is".to_owned())
}

/// the tags of the open forum that this account may put on a post or take off
fn usable_tags(app: &App) -> Vec<(String, String)> {
    let any = app.may(janem_discord::permission::MANAGE_THREADS);
    app.forum_tag_list.iter().filter(|(id, _)| any || !app.forum_tags_kept.contains(id)).cloned().collect()
}

/// the tags a post carries, by name, whether it was read in its forum's own list or opened as a
/// thread of its own: the forum's list has the post, and a thread on its own has the snapshot's row
fn tags_of(app: &App, thread: janem_discord::ChannelId) -> Option<Vec<String>> {
    let id = thread.to_string();
    if let Some(post) = app.all_posts.iter().find(|post| post.id == id) {
        return Some(post.tags.clone());
    }
    app.snapshot.threads.iter().find(|row| row.id == id).map(|row| row.tags.clone())
}

/// a post's tags, each to be put on or taken off
fn tag_chores(app: &App, thread: janem_discord::ChannelId) -> Vec<(String, Action)> {
    let stands = app.standings.get(&thread.0).copied().unwrap_or_default();
    let id = thread.to_string();
    let Some(carried) = tags_of(app, thread) else { return Vec::new() };
    // the tag list in hand belongs to the forum that was opened, so a thread read on its own uses
    // it only when the snapshot says the thread hangs off that same forum
    let parent = app.snapshot.threads.iter().find(|row| row.id == id).map(|row| row.parent_id.clone());
    let same_forum = match (&app.forum, &parent) {
        (Some((forum, _)), Some(parent)) => forum == parent,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if !same_forum || stands.closed || !(stands.mine || app.may(janem_discord::permission::MANAGE_THREADS)) {
        return Vec::new();
    }
    let worn: Vec<u64> = app
        .forum_tag_list
        .iter()
        .filter(|(_, name)| carried.contains(name))
        .filter_map(|(id, _)| id.parse().ok())
        .collect();
    let row = |(id, name): (String, String)| {
        let tag: u64 = id.parse().ok()?;
        let on = worn.contains(&tag);
        // a post takes five, and some forums want one at least
        if if on { app.needs_tag && worn.len() == 1 } else { worn.len() >= TAGS } {
            return None;
        }
        let kept = worn.iter().copied().filter(|worn| *worn != tag).chain((!on).then_some(tag));
        let mut tags = [0; TAGS];
        for (place, tag) in tags.iter_mut().zip(kept) {
            *place = tag;
        }
        let words = if on { format!("take off the tag {name}") } else { format!("tag it {name}") };
        Some((words, Action::Chore(janem_discord::Chore::Tags(thread, tags))))
    };
    usable_tags(app).into_iter().filter_map(row).collect()
}

/// what can be done to the server, channel or thread under the keys, as the rows say it
/// the menu the row-actions key opens: the chores of whatever is focused now, with the ones
/// that would change nothing left out, which is what the key fills the list with
pub(crate) fn menu_rows(app: &App) -> Vec<(String, Action, Option<String>)> {
    chores(app).into_iter().filter_map(|(words, action)| as_it_stands(app, words, action)).collect()
}

fn chores(app: &App) -> Vec<(String, Action)> {
    use janem_discord::{ChannelId, Chore, GuildId};
    let number = |id: &str| id.parse::<u64>().ok();
    let mut out: Vec<(String, Action)> = Vec::new();
    // a forum's posts can be narrowed to one of its tags, and the rows say which one is on.
    // they come before the thread's own actions, because they are about which posts are here
    if app.forum.is_some() && !app.forum_tag_list.is_empty() {
        let all = app.post_filter.is_none();
        out.push((
            if all { "tag: all (now)".to_owned() } else { "tag: all".to_owned() },
            Action::None,
        ));
        for (id, name) in &app.forum_tag_list {
            let now = app.post_filter.as_deref() == Some(id.as_str());
            out.push((format!("tag: {name}{}", if now { " (now)" } else { "" }), Action::None));
        }
    }
    let server = app.selected_guild().filter(|row| row.id != "dm").and_then(|row| number(&row.id)).map(GuildId);
    // one row opens the lengths, because seven rows of them push everything else off the list
    let quieting = |out: &mut Vec<(String, Action)>, guild: Option<GuildId>, channel: Option<ChannelId>| {
        // the row says whether the quiet is on and when it runs out. the lengths themselves cannot
        // say which one holds: a mute of a set length is one end time, not a length anybody can
        // work back to, so the row says the end instead
        let held = guild
            .and_then(|id| app.standings.get(&id.0))
            .or_else(|| channel.and_then(|id| app.standings.get(&id.0)));
        let words = match held {
            Some(now) if now.muted && now.muted_until.is_some() => {
                format!("mute for (until {})", crate::adapter::clock(&when(now.muted_until.unwrap_or_default())))
            }
            Some(now) if now.muted => "mute for (muted now)".to_owned(),
            _ => "mute for".to_owned(),
        };
        out.push((words.to_owned(), Action::None));
        out.push(("unmute".to_owned(), Action::Chore(Chore::Mute { guild, channel, minutes: None })));
    };
    // an open thread is what is being looked at, so it is what these are about, and so is the
    // post the cursor is on in a forum
    if let Some(thread) = about_here(app) {
        // a post in a forum is a thread underneath, but it is a post to the person deleting it
        let post = app.forum.is_some();
        // everything about the thread in one list, which is where the form is reached from
        out.push(("everything about this thread".to_owned(), Action::None));
        // the levels are a step of their own, the way the server's are
        out.push(("tell me when it moves".to_owned(), Action::None));
        for (words, chore) in [
            ("follow this thread", Chore::Follow(thread, true)),
            ("stop following", Chore::Follow(thread, false)),
            ("close the thread", Chore::Archive(thread, true)),
            ("reopen the thread", Chore::Archive(thread, false)),
            ("lock", Chore::Lock(thread, true)),
            ("unlock", Chore::Lock(thread, false)),
            ("pin in the forum", Chore::PinPost(thread, true)),
            ("unpin from the forum", Chore::PinPost(thread, false)),
            (if post { "delete the post" } else { "delete the thread" }, Chore::DeleteThread(thread)),
            ("close after an hour of quiet", Chore::Quiet(thread, 60)),
            ("close after a day of quiet", Chore::Quiet(thread, 1440)),
            ("close after three days of quiet", Chore::Quiet(thread, 4320)),
            ("close after a week of quiet", Chore::Quiet(thread, 10080)),
            ("no wait between messages", Chore::Pace(thread, 0)),
            ("10 seconds between messages", Chore::Pace(thread, 10)),
            ("a minute between messages", Chore::Pace(thread, 60)),
            ("5 minutes between messages", Chore::Pace(thread, 300)),
            ("an hour between messages", Chore::Pace(thread, 3600)),
        ] {
            let closed = app.standings.get(&thread.0).is_some_and(|now| now.closed);
            // discord changes nothing about a closed one until it is opened again
            let shut = closed && matches!(chore, Chore::Lock(..) | Chore::PinPost(..) | Chore::Pace(..) | Chore::Quiet(..));
            // a row this account may not use is not dropped here: it is offered faint with the
            // reason instead, which `as_it_stands` asks `why_not` for
            if !shut {
                out.push((words.to_owned(), Action::Chore(chore)));
            }
        }
        out.extend(tag_chores(app, thread));
        return out;
    }
    if app.focus == Pane::Guilds {
        if server.is_none() {
            let waiting = |kind: i64| kind == janem_discord::model::Relationship::INCOMING;
            let words = match app.snapshot.relations.values().filter(|(kind, _)| waiting(*kind)).count() {
                0 => "friends and requests".to_owned(),
                many => format!("friends and requests, {many} waiting"),
            };
            out.push((words, Action::Ask(janem_discord::Ask::Friends)));
        }
        out.push(("recent mentions".to_owned(), Action::Ask(janem_discord::Ask::Mentions(None))));
        let Some(guild) = server else { return out };
        // a server with nothing unread has nothing to mark, so the row is not offered: a row
        // that would do nothing is the same as one that is not there
        let news = app.snapshot.guilds.iter().find(|row| row.id == guild.0.to_string()).is_some_and(|row| row.unread > 0);
        if news {
            out.push(("mark the server read".to_owned(), Action::AckGuild { guild: guild.0.to_string() }));
        }
        // the folders the rail's servers are grouped in, when this one is in a folder: the key
        // for them works from anywhere, but the server's own menu is where somebody looks
        if app
            .folders
            .iter()
            .any(|folder| folder.guilds.iter().any(|at| at == &guild.0.to_string()))
        {
            out.push(("folders".to_owned(), Action::None));
        }
        // one row that turns the server's news on and off, for the case that is nearly always
        // the one wanted: everything when it is off, nothing when it is on. the levels
        // themselves are rows of their own below it
        let off = app.standings.get(&guild.0).and_then(|now| now.level) == Some(2);
        out.push((
            if off { "turn the server's news on".to_owned() } else { "turn the server's news off".to_owned() },
            Action::Chore(Chore::ServerNews(guild, if off { 0 } else { 2 })),
        ));
        quieting(&mut out, Some(guild), None);
        // the levels are a step of their own, the way the mute lengths are
        out.push(("notify me".to_owned(), Action::None));
        out.push(("leave the server".to_owned(), Action::Chore(Chore::LeaveGuild(guild))));
        return out;
    }
    let Some(row) = app.selected_channel() else { return out };
    // the people in the call you are in, when the keys are on it. this is about them rather than
    // about the channel, so it comes before the channel's own number is asked for
    if let Some(guild) = server
        && app.voice.as_deref() == Some(row.id.as_str())
        && let Some(member) = app.voice_members.get(app.voice_index)
        && let Some(user) = number(&member.user_id).map(janem_discord::UserId)
    {
        let name = &member.name;
        use janem_discord::permission;
        if app.may(permission::MUTE) {
            let (words, on) = if member.hush.mute { ("unmute", false) } else { ("mute", true) };
            out.push((format!("server {words} {name}"), Action::Chore(Chore::ServerMute(guild, user, on))));
        }
        if app.may(permission::DEAFEN) {
            let (words, on) = if member.hush.deaf { ("undeafen", false) } else { ("deafen", true) };
            out.push((format!("server {words} {name}"), Action::Chore(Chore::ServerDeafen(guild, user, on))));
        }
        if app.may(permission::MOVE) {
            out.push((format!("disconnect {name}"), Action::Chore(Chore::Move(guild, user, None))));
            // the rooms are a step of their own: a row for each of them pushed everything else
            // off the list, and the person is the one the keys are on either way
            out.push((format!("move {name}"), Action::None));
        }
    }
    let Some(channel) = number(&row.id).map(ChannelId) else { return out };
    if !row.is_category {
        out.push(("mark as read".to_owned(), Action::Chore(Chore::Read(channel))));
        // there are none in a voice channel
        if server.is_some() && !row.is_voice {
            out.push(("closed threads".to_owned(), Action::Ask(janem_discord::Ask::Archived(channel, None))));
        }
    }
    quieting(&mut out, server, Some(channel));
    // a channel has an answer of its own, which sits over its server's, so its levels are a
    // step of their own here the way the server's are on the rail
    if server.is_some() {
        out.push(("notify me".to_owned(), Action::None));
    }
    if server.is_none() {
        if app.rung.contains(&row.id) {
            out.insert(0, ("decline the call".to_owned(), Action::Chore(Chore::Decline(channel))));
        }
        if app.voice.as_deref() == Some(row.id.as_str()) {
            out.insert(0, ("ring them again".to_owned(), Action::Chore(Chore::Ring(channel))));
        } else if !app.snapshot.calls.contains(&row.id) && app.shut_out().is_none() {
            out.push((format!("call {}", row.name), Action::Call { channel }));
        }
        // closing a dm and leaving a group are the same call, so the row says which one it is:
        // a conversation with more than one other person in it is a group
        let words = if app.snapshot.party.len() > 1 { "leave the group" } else { "close the dm" };
        out.push((words.to_owned(), Action::Chore(Chore::Close(channel))));
    }
    out
}

/// say what is about to happen and do it only on a yes
fn ask_first(app: &mut App, what: &str, action: Action) {
    app.chores = vec![("no".to_owned(), Action::None), (format!("yes, {what}"), Action::None)];
    app.open_overlay(OverlayKind::RowActions);
    // the question names the thing being left. "leave the server?" is a question about
    // nothing in particular, and a question with no name in it is the one people answer
    // without looking at
    let named = match &action {
        Action::Chore(janem_discord::Chore::LeaveGuild(_)) => {
            app.selected_guild().map(|row| row.name.clone())
        }
        Action::Chore(janem_discord::Chore::Close(_)) => {
            app.selected_channel().map(|row| row.name.clone())
        }
        // a thread being deleted is named too: the one open in the pane knows its own name,
        // and the list knows the names of the rest
        Action::Chore(janem_discord::Chore::DeleteThread(id)) => {
            let id = id.to_string();
            app.thread_open
                .as_ref()
                .filter(|(open, _)| *open == id)
                .map(|(_, name)| name.clone())
                .or_else(|| app.snapshot.threads.iter().find(|row| row.id == id).map(|row| row.name.clone()))
        }
        _ => None,
    };
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some(match named {
            Some(name) => format!("{what} {name}?"),
            None => format!("{what}?"),
        });
    }
    app.chore_asked = Some(action);
}

/// what can be done about somebody, whichever list or message they were found in
pub fn open_person(app: &mut App, id: janem_discord::UserId, name: &str) -> Action {
    use janem_discord::{Ask, Chore, model::Relationship};
    let (kind, ignored) = app.snapshot.relations.get(&id.0).copied().unwrap_or_default();
    let guild = app.selected_guild().and_then(|row| row.id.parse().ok()).map(janem_discord::GuildId);
    let mut out = Vec::new();
    let mut row = |words: String, action| out.push((words, action));
    if kind == Relationship::INCOMING {
        row(format!("be friends with {name}"), Action::Chore(Chore::Accept(id)));
        row("turn the request down".to_owned(), Action::Chore(Chore::Unrelate(id)));
    }
    if kind != Relationship::BLOCKED {
        row(format!("message {name}"), Action::OpenDirectMessage { user: id.to_string() });
    }
    row("full profile".to_owned(), Action::Ask(Ask::Person(id, guild)));
    match kind {
        Relationship::OUTGOING => row("take the request back".to_owned(), Action::Chore(Chore::Unrelate(id))),
        Relationship::FRIEND => row(format!("remove {name} as a friend"), Action::Chore(Chore::Unrelate(id))),
        _ => {}
    }
    if ignored {
        row(format!("stop ignoring {name}"), Action::Chore(Chore::Ignore(id, false)));
    } else if kind != Relationship::BLOCKED {
        row(format!("ignore {name}"), Action::Chore(Chore::Ignore(id, true)));
    }
    if kind == Relationship::BLOCKED {
        row(format!("unblock {name}"), Action::Chore(Chore::Unrelate(id)));
    } else {
        row(format!("block {name}"), Action::Chore(Chore::Block(id)));
    }
    app.chore_asked = None;
    // where the person was read about is remembered, so putting their actions away goes back
    // to the list they were found in rather than to the message under it
    let back = app.overlay.clone().filter(|overlay| overlay.kind != OverlayKind::RowActions);
    app.chores = out;
    app.open_overlay(OverlayKind::RowActions);
    // the list is about the person it was opened on, and says so, the same way the list about
    // a channel or a server does
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some(format!("do what to {name}"));
    }
    app.back_to = back;
    Action::None
}

/// the slash words that are janem's own, and do something rather than say something
fn own_command(app: &mut App, text: &str) -> Option<Action> {
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = rest.trim().to_owned();
    let server = app.selected_guild().filter(|row| row.id != "dm").map(|row| row.id.clone());
    Some(match name {
        "/nick" => match server {
            Some(guild) => Action::Nickname { guild, nick: rest },
            None => {
                app.notice = Some("a nickname belongs to a server".to_owned());
                Action::None
            }
        },
        // discord keeps forty characters of them
        "/pronouns" => Action::EditPronouns { pronouns: rest.chars().take(40).collect() },
        "/note" => match app.snapshot.members.get(app.member_index) {
            Some(member) => {
                app.notice = Some(format!("note on {}: saving", member.name));
                Action::Note { user: member.id.clone(), note: rest }
            }
            None => {
                app.notice = Some("pick somebody in the people list first".to_owned());
                Action::None
            }
        },
        "/find" if !rest.is_empty() => {
            let channel = janem_discord::ChannelId(app.reading_channel()?.parse().ok()?);
            let guild = server.and_then(|id| id.parse().ok()).map(janem_discord::GuildId);
            Action::Ask(janem_discord::Ask::Search { guild, channel, words: rest, page: 0 })
        }
        _ => return None,
    })
}

/// enter on a line of an answer: go to where it was said, when it says where
fn pick_answer(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(at) = picked.and_then(|item| item.description.as_deref()?.parse::<usize>().ok()) else {
        return Action::None;
    };
    let Some(row) = app.answers.get(at).cloned() else { return Action::None };
    if let Some(more) = row.more {
        app.notice = Some("looking further back".to_owned());
        app.close_overlay();
        return Action::Ask(more);
    }
    if let Some((id, name)) = row.person {
        return open_person(app, id, &name);
    }
    let Some(channel) = row.channel.map(|id| id.to_string()) else { return Action::None };
    app.close_overlay();
    if row.thread {
        app.thread_open = Some((channel.clone(), row.text));
        app.focus = Pane::Messages;
        return Action::SelectChannel(channel);
    }
    let message = row.message.map(|id| id.to_string()).unwrap_or_default();
    let item = crate::app::OverlayItem {
        label: String::new(),
        key: row.guild.map(|id| id.to_string()),
        description: Some(format!("{channel}:{message}")),
    };
    pick_inbox(app, Some(&item))
}

/// what is to be read aloud, when that is what was typed
fn to_say(text: &str) -> Option<&str> {
    let words = text.trim().strip_prefix("/tts")?;
    Some(words.trim()).filter(|said| words.starts_with(char::is_whitespace) && !said.is_empty())
}

/// what is typed with a slash and never leaves as a command: discord's own clients turn these
/// into ordinary words before sending
fn said_instead(text: &str) -> Option<String> {
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = rest.trim();
    let after = |face: &str| if rest.is_empty() { face.to_owned() } else { format!("{rest} {face}") };
    Some(match name.trim_end() {
        "/shrug" => after(r"¯\\\_(ツ)\_/¯"),
        "/tableflip" => after("(\u{256f}\u{b0}\u{25a1}\u{b0})\u{256f}\u{fe35} \u{253b}\u{2501}\u{253b}"),
        "/unflip" => after("\u{252c}\u{2500}\u{252c} \u{30ce}( \u{309c}-\u{309c}\u{30ce})"),
        "/me" if !rest.is_empty() => format!("*{rest}*"),
        "/spoiler" if !rest.is_empty() => format!("||{rest}||"),
        _ => return None,
    })
}

/// enter on a row of that list. what cannot be taken back asks once more first
fn pick_chore(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    use janem_discord::Chore;
    let asked = app.chore_asked.take();
    let Some(label) = picked.map(|item| item.label.clone()) else {
        return Action::None;
    };
    if let Some(action) = asked {
        if !label.starts_with("yes") {
            return Action::None;
        }
        if let Action::SendAttachment { content, .. } = action {
            // it is only written down to be sent, and not for a question answered with no
            let file = match crate::outside::written_out(&app.composer) {
                Ok(file) => file,
                Err(why) => {
                    app.notice = Some(format!("it could not be made a file: {why}"));
                    return Action::None;
                }
            };
            app.composer.clear();
            app.composer_at = None;
            return Action::SendAttachment { paths: vec![file], content };
        }
        return action;
    }
    // a row that would change nothing says why rather than doing nothing at all: it is still
    // in the list, so the option can be read, but it is not a thing that can be picked
    if let Some((_, why)) = app.dim_chores.iter().find(|(words, _)| words == &label) {
        app.notice = Some(why.clone());
        return Action::None;
    }
    // "mute for" and "notify me" open their choices in the same box rather than putting them all
    // in the list, and escape goes back to the list they were picked out of
    // a tag row narrows the posts to that tag, and "tag: all" shows them all again
    if let Some(name) = label.strip_prefix("tag: ") {
        let name = name.trim_end_matches(" (now)");
        app.post_filter = if name == "all" {
            None
        } else {
            app.forum_tag_list.iter().find(|(_, tag)| tag == name).map(|(id, _)| id.clone())
        };
        app.close_overlay();
        return Action::None;
    }
    // the folders are a list of their own rather than a step of this one, so the row opens it
    // the way the key does
    if label == "folders" {
        app.open_overlay(OverlayKind::Folders);
        return Action::None;
    }
    // the thread form's rows are the same steps the separate rows and keys are, so they hand
    // off to those rather than doing anything of their own
    match label.as_str() {
        "everything about this thread" => return open_thread_form(app),
        "the name" => {
            if let Some(thread) = about_here(app) {
                let id = thread.0.to_string();
                let name = app
                    .snapshot
                    .threads
                    .iter()
                    .find(|row| row.id == id)
                    .map(|row| row.name.clone())
                    .unwrap_or_default();
                app.rename_thread_prompt(&id, &name);
            }
            return Action::None;
        }
        "the tags" => return open_thread_tags(app),
        "the slow mode" => return open_pace_lengths(app),
        "the quiet time" => return open_quiet_lengths(app),
        _ => {}
    }
    let second = match label.as_str() {
        "mute for" => Some((mute_rows(app), "mute for".to_owned())),
        // the levels are the server's while the keys are on the rail, and the channel's own
        // once they are on a channel
        "notify me" => Some(match app.focus {
            Pane::Guilds => (news_rows(app), "notify me".to_owned()),
            _ => (channel_news_rows(app), "notify me".to_owned()),
        }),
        "tell me when it moves" => Some((thread_news_rows(app), "tell me when it moves".to_owned())),
        words if words.starts_with("move ") => Some((move_rows(app), words.to_owned())),
        _ => None,
    };
    if let Some((rows, title)) = second {
        app.chores = rows;
        app.open_overlay(OverlayKind::RowActions);
        if let Some(overlay) = &mut app.overlay {
            overlay.title = Some(title);
        }
        return Action::None;
    }
    let Some(action) = app.chores.iter().find(|(words, _)| *words == label).map(|(_, action)| action.clone()) else {
        return Action::None;
    };
    let parting = matches!(action, Action::Chore(Chore::Unrelate(_))) && label.starts_with("remove ");
    // a write that is hard to undo asks first, and the class it belongs to is named in one
    // place rather than listed here: see `Action::asks_first`
    if parting || action.asks_first() {
        ask_first(app, &label, action);
        return Action::None;
    }
    if let Action::Call { channel } = &action {
        // whatever was going on elsewhere is left for it
        (app.sharing, app.camera) = (false, false);
        app.voice_members.clear();
        app.voice = Some(channel.to_string());
        app.voice_state = "joining voice".to_owned();
    }
    app.notice = Some(format!("{label}: asked"));
    action
}

/// close the thread under the keys, said the same way whether a key or a chord asks
fn close_thread(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("there is no thread under the keys to close".to_owned());
        return Action::None;
    };
    app.notice = Some("closing the thread".to_owned());
    Action::Chore(janem_discord::Chore::Archive(thread, true))
}

/// the lengths a hush can be, opened in the box the row list opens them in, so the key
/// and the row end in the same place
fn open_mute_lengths(app: &mut App) -> Action {
    let rows = mute_rows(app);
    if rows.is_empty() {
        app.notice = Some("there is nothing here to hush".to_owned());
        return Action::None;
    }
    app.chores = rows;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("mute for".to_owned());
    }
    Action::None
}

/// the lengths a thread can be told to close itself after, opened in the box the row list
/// opens them in, the way the hush lengths are
pub fn open_quiet_lengths(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("there is no thread under the keys to close after a quiet spell".to_owned());
        return Action::None;
    };
    // discord's own four lengths, and nothing shorter: these are the durations a thread's own
    // settings offer, so the list says what discord would say
    app.chores = [
        ("close after an hour of quiet", 60),
        ("close after a day of quiet", 1440),
        ("close after three days of quiet", 4320),
        ("close after a week of quiet", 10080),
    ]
    .into_iter()
    .map(|(words, minutes)| (words.to_owned(), Action::Chore(janem_discord::Chore::Quiet(thread, minutes))))
    .collect();
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("close after".to_owned());
    }
    Action::None
}

/// the levels a server's news can be at, opened in the box the row list opens them in, the
/// way the hush lengths are. the row that holds is marked, so the list says where it stands
pub fn open_server_levels(app: &mut App) -> Action {
    // the levels are the server's while the keys are on the rail and the channel's own once they
    // are on a channel, which is the same choice the "notify me" row makes with the same words
    let (rows, missing) = match app.focus {
        Pane::Guilds => (news_rows(app), "there is no server under the keys"),
        _ => (channel_news_rows(app), "there is no channel under the keys"),
    };
    if rows.is_empty() {
        app.notice = Some(missing.to_owned());
        return Action::None;
    }
    app.chores = rows;
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("notify me".to_owned());
    }
    Action::None
}

/// server mute the person the keys are on in a call, or unmute them. the row in the call's
/// list says which way it goes; this reads the same hush state and says the same thing in the
/// status line, and it asks for the permission the row asks for
pub fn server_mute_under_keys(app: &mut App) -> Action {
    use janem_discord::permission;
    let Some(guild) = app
        .selected_guild()
        .filter(|row| row.id != "dm")
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(janem_discord::GuildId)
    else {
        app.notice = Some("there is no server under the keys".to_owned());
        return Action::None;
    };
    let Some(member) = app.voice_members.get(app.voice_index) else {
        app.notice = Some("the keys are on nobody in a call".to_owned());
        return Action::None;
    };
    let Ok(user) = member.user_id.parse::<u64>().map(janem_discord::UserId) else {
        app.notice = Some("that person has no id to mute".to_owned());
        return Action::None;
    };
    if !app.may(permission::MUTE) {
        app.notice = Some("you cannot mute people here".to_owned());
        return Action::None;
    }
    let (name, on) = (member.name.clone(), !member.hush.mute);
    app.notice = Some(format!("{} {name} for everyone", if on { "muting" } else { "unmuting" }));
    Action::Chore(janem_discord::Chore::ServerMute(guild, user, on))
}

/// server deafen the person the keys are on in a call, or undeafen them. the row beside
/// muting, and the same shape: the hush state says which way it goes and the permission is the
/// one the row asks for
pub fn server_deafen_under_keys(app: &mut App) -> Action {
    use janem_discord::permission;
    let Some(guild) = app
        .selected_guild()
        .filter(|row| row.id != "dm")
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(janem_discord::GuildId)
    else {
        app.notice = Some("there is no server under the keys".to_owned());
        return Action::None;
    };
    let Some(member) = app.voice_members.get(app.voice_index) else {
        app.notice = Some("the keys are on nobody in a call".to_owned());
        return Action::None;
    };
    let Ok(user) = member.user_id.parse::<u64>().map(janem_discord::UserId) else {
        app.notice = Some("that person has no id to deafen".to_owned());
        return Action::None;
    };
    if !app.may(permission::DEAFEN) {
        app.notice = Some("you cannot deafen people here".to_owned());
        return Action::None;
    }
    let (name, on) = (member.name.clone(), !member.hush.deaf);
    app.notice = Some(format!("{} {name} for everyone", if on { "deafening" } else { "undeafening" }));
    Action::Chore(janem_discord::Chore::ServerDeafen(guild, user, on))
}

/// take the person the keys are on out of the call. it goes one way only, so there is no
/// state to read: the row says "disconnect <name>" and this says the same in the status line,
/// and it asks for the permission the row asks for
pub fn disconnect_under_keys(app: &mut App) -> Action {
    use janem_discord::permission;
    let Some(guild) = app
        .selected_guild()
        .filter(|row| row.id != "dm")
        .and_then(|row| row.id.parse::<u64>().ok())
        .map(janem_discord::GuildId)
    else {
        app.notice = Some("there is no server under the keys".to_owned());
        return Action::None;
    };
    let Some(member) = app.voice_members.get(app.voice_index) else {
        app.notice = Some("the keys are on nobody in a call".to_owned());
        return Action::None;
    };
    let Ok(user) = member.user_id.parse::<u64>().map(janem_discord::UserId) else {
        app.notice = Some("that person has no id to disconnect".to_owned());
        return Action::None;
    };
    if !app.may(permission::MOVE) {
        app.notice = Some("you cannot move people here".to_owned());
        return Action::None;
    }
    app.notice = Some(format!("taking {} out of the call", member.name));
    Action::Chore(janem_discord::Chore::Move(guild, user, None))
}

/// ring the call being read again. it is the dm's own row, and only while this account is in
/// that call, because a call nobody is in is one to start rather than one to ring
pub fn ring_again(app: &mut App) -> Action {
    let Some(channel) = app
        .reading_channel()
        .or_else(|| app.selected_channel().map(|row| row.id.clone()))
        .and_then(|id| id.parse::<u64>().ok())
        .map(janem_discord::ChannelId)
    else {
        app.notice = Some("open the conversation whose call you are in".to_owned());
        return Action::None;
    };
    if app.voice.as_deref() != Some(channel.0.to_string().as_str()) {
        app.notice = Some("you are not in that call".to_owned());
        return Action::None;
    }
    app.notice = Some("ringing them again".to_owned());
    Action::Chore(janem_discord::Chore::Ring(channel))
}

/// the paces a thread can be told to take messages at, opened in the box the row list opens
/// them in, the way the quiet lengths are
pub fn open_pace_lengths(app: &mut App) -> Action {
    let Some(thread) = about_here(app) else {
        app.notice = Some("there is no thread under the keys to slow down".to_owned());
        return Action::None;
    };
    app.chores = [
        ("no wait between messages", 0u32),
        ("10 seconds between messages", 10),
        ("a minute between messages", 60),
        ("5 minutes between messages", 300),
        ("an hour between messages", 3600),
    ]
    .into_iter()
    .map(|(words, seconds)| (words.to_owned(), Action::Chore(janem_discord::Chore::Pace(thread, seconds))))
    .collect();
    app.dim_chores.clear();
    app.open_overlay(OverlayKind::RowActions);
    if let Some(overlay) = &mut app.overlay {
        overlay.title = Some("slow mode".to_owned());
    }
    Action::None
}

/// the key a row's action has, when it has one. the rows are built from what can be done rather
/// than from the keymap, so the two are joined here by the chore each one sends
fn binding_for(action: &Action) -> Option<crate::keymap::Binding> {
    use crate::keymap::Binding;
    use janem_discord::{Ask, Chore};
    let binding = match action {
        Action::Chore(chore) => match chore {
            Chore::Read(_) => Binding::ReadChannel,
            // no key beside the mute rows: x opens the list of lengths, and neither "mute for"
            // nor "unmute" is that list
            // no key beside a level: ctrl+x n turns the news off and back on, which is not
            // the same as picking one of the three levels this list offers
            Chore::LeaveGuild(_) => Binding::LeaveServer,
            Chore::Follow(..) => Binding::FollowThread,
            Chore::Archive(_, true) => Binding::CloseThread,
            Chore::Lock(..) => Binding::LockThread,
            Chore::PinPost(..) => Binding::PinPost,
            Chore::Quiet(..) => Binding::QuietThread,
            Chore::DeleteThread(_) => Binding::DeleteThread,
            Chore::Pace(..) => Binding::ThreadPace,
            Chore::ServerMute(..) => Binding::ServerMute,
            Chore::ServerDeafen(..) => Binding::ServerDeafen,
            Chore::Move(_, _, None) => Binding::Disconnect,
            Chore::Ring(_) => Binding::RingAgain,
            _ => return None,
        },
        Action::Ask(Ask::Archived(..)) => Binding::ArchivedThreads,
        Action::Ask(Ask::Mentions(..)) => Binding::MentionsInbox,
        // marking the server read is the acknowledge key's own action
        Action::AckGuild { .. } => Binding::Acknowledge,
        _ => return None,
    };
    Some(binding)
}

/// the key that does the same as a row, as the list draws it beside the row. it goes in the
/// description column rather than into the row's words: the words are what the dim reasons and
/// the tests match on, and a row that says its own key in its own words is a row nothing can
/// look up
pub(crate) fn key_beside(app: &App, action: &Action, words: &str) -> Option<String> {
    // two rows open a list rather than doing one thing, so their action says nothing and the
    // key that opens the same list is found by the row's own words
    // the form's name row says the name the thread carries, so a field with no key of its own
    // still says what it is set to
    if words == "the name" {
        let name = about_here(app)
            .and_then(|thread| app.snapshot.threads.iter().find(|row| row.id == thread.0.to_string()))
            .map(|row| row.name.clone())
            .filter(|name| !name.is_empty());
        if name.is_some() {
            return name;
        }
    }
    // the tags are the snapshot's, by name, and a post in a forum is the only thread that has any
    if words == "the tags" {
        if let Some(row) = thread_here(app) {
            let tags = row.tags.join(", ");
            return Some(if tags.is_empty() { "none".to_owned() } else { tags });
        }
    }
    // the form's two settings are held on the app rather than in the snapshot, so they are read
    // from there and said in the same column a key would sit in
    if words == "the slow mode" || words == "the quiet time" {
        let now = about_here(app).and_then(|thread| app.standings.get(&thread.0));
        let said = match (words, now) {
            ("the slow mode", Some(now)) => Some(match now.pace {
                0 => "no wait".to_owned(),
                10 => "10 seconds".to_owned(),
                60 => "a minute".to_owned(),
                300 => "5 minutes".to_owned(),
                3600 => "an hour".to_owned(),
                other => format!("{other} seconds"),
            }),
            // a thread that closes after no quiet spell at all is one that never closes by itself
            ("the quiet time", Some(now)) => Some(match now.quiet {
                None => "never".to_owned(),
                Some(60) => "after an hour".to_owned(),
                Some(1440) => "after a day".to_owned(),
                Some(4320) => "after three days".to_owned(),
                Some(10080) => "after a week".to_owned(),
                Some(minutes) => format!("after {minutes} minutes"),
            }),
            _ => None,
        };
        if said.is_some() {
            return said;
        }
    }
    let opening = match words {
        "mute for" => Some(Binding::MuteChannel),
        "tell me when it moves" => Some(Binding::ThreadNews),
        // the levels row and the levels key open the same list on the rail and in a channel
        "notify me" => Some(Binding::ServerLevels),
        // the row that turns the news off and back on is the key that does the same, and the
        // three level rows inside that box are not: picking "mentions only" is not what it does
        "turn the server's news off" | "turn the server's news on" => Some(Binding::ServerNews),
        _ => None,
    };
    let binding = match opening {
        Some(binding) => binding,
        None => binding_for(action)?,
    };
    let key = app.keymap.keys_label(binding);
    (!key.is_empty()).then(|| key.to_owned())
}

/// what picking a row in the reactions overlay does
fn pick_reaction(app: &mut App, picked: Option<&crate::app::OverlayItem>) -> Action {
    let Some(item) = picked else {
        return Action::None;
    };
    let Some(message) = app.selected_message() else {
        return Action::None;
    };
    let emoji = match item.description.as_deref() {
        Some("custom") | None => {
            app.notice = Some("custom emoji need the server's emoji list, not wired yet".into());
            return Action::None;
        }
        Some(emoji) => emoji.to_owned(),
    };
    Action::React {
        // in a thread that is the thread, and not the channel it is in
        channel: app.reading_channel().unwrap_or_default(),
        message: message.id.clone(),
        emoji,
    }
}

/// when the channel pane moved, ask the backend for that channel's history
fn selected_channel_action(app: &App) -> Action {
    if app.focus != Pane::Channels {
        return Action::None;
    }
    // inside a forum the list is its posts, so moving the cursor reads that post
    if app.forum.is_some() {
        return match app.reading_channel() {
            Some(post) => Action::SelectChannel(post),
            None => Action::None,
        };
    }
    match app.selected_channel() {
        Some(channel) if channel.closed => Action::None,
        Some(channel) if !channel.is_category && channel.is_forum => {
            Action::FetchForumPosts { channel: channel.id.clone(), before: None }
        }
        Some(channel) if !channel.is_category => Action::SelectChannel(channel.id.clone()),
        _ => Action::None,
    }
}

/// the mouse while a popup is up: the wheel walks the list, a click picks a row, and a
/// click outside closes it. nothing under the popup hears any of it
fn popup_mouse(app: &mut App, mouse: MouseEvent) -> Action {
    let Some(kind) = app.overlay.as_ref().map(|overlay| overlay.kind) else {
        return Action::None;
    };
    let viewer = kind == OverlayKind::Viewer;
    match mouse.kind {
        MouseEventKind::ScrollUp if viewer => app.viewer_zoom = (app.viewer_zoom + 1).min(2),
        MouseEventKind::ScrollDown if viewer => {
            app.viewer_zoom = app.viewer_zoom.saturating_sub(1);
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let step = if mouse.kind == MouseEventKind::ScrollUp { -1 } else { 1 };
            if let Some(overlay) = &mut app.overlay {
                overlay.move_selection(step);
            }
        }
        MouseEventKind::Down(MouseButton::Left) if !viewer => {
            let inside = app.popup_area.get().contains((mouse.column, mouse.row).into());
            if !inside {
                app.leader = false;
                app.leader_typed.clear();
                app.forget_pending();
                app.close_overlay();
                return Action::None;
            }
            let row = app.popup_rows.borrow().iter().find(|(y, _)| *y == mouse.row).copied();
            if let (Some((_, index)), Some(overlay)) = (row, &mut app.overlay) {
                overlay.selected = index;
                // the leader window runs its rows itself, through the key that picks them
                if kind == OverlayKind::Leader {
                    return handle_key(app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
                return pick_overlay(app, kind);
            }
        }
        _ => {}
    }
    Action::None
}

/// something came back for the sign-in screen. a session is the only thing it hands on
fn login_answer(app: &mut App, event: LoginEvent) -> Option<Secret> {
    let Screen::Login(sign_in) = &mut app.screen else {
        return None;
    };
    match sign_in.on(event) {
        Some(LoginRequest::Keep(token)) => Some(token),
        _ => None,
    }
}

/// restore the terminal however the loop ends
struct Restore;

/// take the terminal over
fn take_terminal() -> std::io::Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    crossterm::execute!(
        std::io::stdout(),
        crossterm::terminal::EnterAlternateScreen,
        crossterm::cursor::Hide,
        crossterm::event::EnableMouseCapture,
        crossterm::event::EnableFocusChange
    )?;
    // releases are what holding to talk needs. a terminal that does not know the
    // sequence ignores it, and the key falls back to a toggle
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::event::PushKeyboardEnhancementFlags(
            crossterm::event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES
        )
    );
    // a paste that arrives as one thing cannot send a message at each of its line breaks.
    // a console that cannot do it says so, and pastes as typing the way it always did
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
    Ok(())
}

/// give the terminal back the way it was
fn give_terminal_back() {
    crate::backdrop::send(crate::backdrop::GIVE_BACK);
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::event::PopKeyboardEnhancementFlags
    );
    let _ = crossterm::execute!(
        std::io::stdout(),
        crossterm::cursor::Show,
        crossterm::event::DisableMouseCapture,
        crossterm::event::DisableFocusChange,
        crossterm::terminal::LeaveAlternateScreen
    );
    let _ = crossterm::terminal::disable_raw_mode();
}

impl Restore {
    fn enter() -> std::io::Result<Self> {
        take_terminal()?;
        Ok(Self)
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        give_terminal_back();
        // the window is not janem's any more, so it stops claiming to be
        crate::notify::set_title("");
    }
}

/// when the next frame is due
///
/// waiting on the terminal for a key is only good to about sixteen milliseconds on windows,
/// which is a whole frame, so while something moves the wait is made of short sleeps instead
struct Pace {
    started: std::time::Instant,
    due: std::time::Instant,
    /// what a frame has been costing, in milliseconds
    cost: f32,
    /// a terminal that cannot keep up is given every other frame, evenly
    half: bool,
}

impl Pace {
    const FRAME: std::time::Duration = std::time::Duration::from_micros(16_667);
    /// anything the motion clock asks for sooner than this is something moving
    const SLOW: std::time::Duration = std::time::Duration::from_millis(40);

    fn new() -> Self {
        // the first frame is due at once
        let now = std::time::Instant::now();
        Self { started: now, due: now, cost: 0.0, half: false }
    }

    /// whether the last frame is so recent that another would hardly be seen
    fn early(&self) -> bool {
        std::time::Instant::now() < self.due
    }

    fn start(&mut self) {
        self.started = std::time::Instant::now();
        let frame = if self.half { Self::FRAME * 2 } else { Self::FRAME };
        // counted from when the last was due, so a sleep that runs over is made up for, and
        // from now when that has already gone by
        self.due = (self.due + frame).max(self.started + frame / 2).min(self.started + frame);
    }

    fn finish(&mut self) {
        let took = self.started.elapsed().as_secs_f32() * 1000.0;
        self.cost += (took - self.cost) * 0.05;
        self.half = self.cost > if self.half { 9.0 } else { 14.0 };
    }

    /// wait for a key or for the next frame, whichever is first. true is a key
    fn key_or_frame(&self) -> std::io::Result<bool> {
        loop {
            if event::poll(std::time::Duration::ZERO)? {
                return Ok(true);
            }
            let left = self.due.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            std::thread::sleep(left.min(std::time::Duration::from_millis(4)));
        }
    }
}

/// a stopwatch for a live session, which only runs when `JANEM_PACE` names a file for it
///
/// it writes a line a second of how long things took and how many of them there were. there
/// is never a name, a word or an id in it, so it can be read by anybody
struct Stopwatch {
    file: std::fs::File,
    since: std::time::Instant,
    frames: u32,
    drawn: f32,
    /// the longest a frame, the backend's news and a key's work each took, in milliseconds
    worst: [f32; 3],
}

impl Stopwatch {
    const FRAME: usize = 0;
    const NEWS: usize = 1;
    const KEYS: usize = 2;

    fn wanted() -> Option<Self> {
        let file = std::fs::File::create(std::env::var_os("JANEM_PACE")?).ok()?;
        let since = std::time::Instant::now();
        Some(Self { file, since, frames: 0, drawn: 0.0, worst: [0.0; 3] })
    }

    fn took(&mut self, what: usize, started: std::time::Instant) {
        let took = started.elapsed().as_secs_f32() * 1000.0;
        self.worst[what] = self.worst[what].max(took);
        if what == Self::FRAME {
            self.frames += 1;
            self.drawn += took;
        }
    }

    fn tell(&mut self, app: &App, news: u64) {
        let passed = self.since.elapsed().as_secs_f32();
        if passed < 1.0 {
            return;
        }
        let of = &app.snapshot;
        let [frame, pumped, keys] = self.worst;
        let _ = std::io::Write::write_fmt(
            &mut self.file,
            format_args!(
                "{:.0} fps, frame {:.1} ms worst {frame:.1}, news worst {pumped:.1}, keys worst {keys:.1}, {news} events so far, {} servers {} channels {} messages {} people, {} {}\n",
                self.frames as f32 / passed,
                self.drawn / self.frames.max(1) as f32,
                of.guilds.len(),
                of.channels.len(),
                of.messages.len(),
                of.members.len(),
                app.theme.look().name(),
                if app.focused { "in front" } else { "behind" },
            ),
        );
        (self.since, self.frames, self.drawn, self.worst) = (std::time::Instant::now(), 0, 0.0, [0.0; 3]);
    }
}

/// what came back from the editor, in the box
fn take_edited(app: &mut App, edited: Result<String, String>) {
    match edited {
        Ok(text) => {
            app.composer = text;
            app.composer_at = None;
            app.notice = None;
        }
        Err(why) => app.notice = Some(why),
    }
}

/// run the interface until the app asks to quit.
///
/// `on_action` is called for everything the interface cannot do itself: sending a
/// message, switching accounts. It returns the notice to show, if any.
pub fn run(
    app: &mut App,
    mut live: Option<&mut Live>,
    mut on_action: impl FnMut(&mut App, Action) -> Option<String>,
) -> std::io::Result<Outcome> {
    let _restore = Restore::enter()?;
    // key releases are what holding to talk needs, and only some terminals send them
    app.hold_to_talk = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    // a frame is gathered up and sent in one piece rather than a line at a time
    let backend = CrosstermBackend::new(std::io::BufWriter::with_capacity(1 << 17, std::io::stdout()));
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    app.motion.set(app.settings.motion);
    app.load_pinned_emoji();
    app.media.borrow_mut().read_aside();
    static HUSH: std::sync::Once = std::sync::Once::new();
    HUSH.call_once(|| {
        let loud = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |about| {
            if std::thread::current().name() != Some(crate::media::THREAD) {
                loud(about);
            }
        }));
    });

    // a terminal that will not change its own background gets the paper painted on
    app.theme.fill |= crate::backdrop::deaf_here();
    app.theme.coarse = !crate::backdrop::fine_here();
    let (how, cell) = crate::media::terminal(&app.images);
    app.sharp.borrow_mut().wear(how, cell);
    // and every start is a new arrangement of whatever the look has in it
    let lot = std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 0u8);
    app.scene_from = (lot % 3000) as f32;
    app.world.replace(crate::scenery::World::begin((lot >> 32) as usize % 1000));
    let mut worn = String::new();
    let mut shown_title = String::new();
    let mut signing_in = LoginDriver::default();
    let mut dissolve = crate::theme::Dissolve::default();
    let mut pace = Pace::new();
    let mut watch = Stopwatch::wanted();
    // what is on screen decides what is asked for next, so it is looked at again whenever
    // discord said something or a key did
    let mut typed = None;
    let (mut look, mut heard, mut built) = (true, 0, None);
    let (mut reading, mut since) = (None, std::time::Instant::now());
    loop {
        while let Some(event) = signing_in.next() {
            if let Some(token) = login_answer(app, event) {
                return Ok(Outcome::SignedIn(token));
            }
        }
        if let Some(live) = live.as_deref_mut() {
            let started = std::time::Instant::now();
            live.pump(app);
            if let Some(watch) = &mut watch {
                watch.took(Stopwatch::NEWS, started);
                watch.tell(app, live.heard);
            }
            look |= live.heard != heard || live.rebuilt != built;
            (heard, built) = (live.heard, live.rebuilt);
        }
        // a thread made or archived means the list the markers come from is out of date.
        // forgetting that the server was asked makes the next tick ask again, which is
        // what wanted_threads already does for a server it has not read yet
        if live.as_deref_mut().is_some_and(Live::take_threads_refresh) {
            app.threads_asked.clear();
            look = true;
        }
        // a pin somebody else made, while the pin list is the box on screen: the box is
        // asked for again rather than sitting there with the pins of a minute ago
        if matches!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(crate::app::OverlayKind::Pins)
        ) && live.as_deref_mut().is_some_and(Live::take_pins_refresh)
        {
            if let Some(channel) = app.reading_channel() {
                let wanted = Action::FetchPins { channel };
                if let Some(notice) = on_action(app, wanted) {
                    app.wrong(notice);
                }
            }
        }
        // a channel that is only being walked past is not opened: it is when the cursor rests
        // on it, or at once when somebody goes in
        let now = app.reading_channel();
        if now != reading {
            (reading, since) = (now, std::time::Instant::now());
        }
        let rested = app.focus == Pane::Messages && !app.stepping || since.elapsed() >= RESTED;
        look |= rested && app.loaded_channel != reading;
        if std::mem::take(&mut look) {
            let asks: &[fn(&mut App) -> Action] = if rested {
                &[wanted_channel, wanted_jump, wanted_commands, wanted_attachment, wanted_post_preview, wanted_post_image]
            } else {
                &[]
            };
            for ask in asks.iter().chain(&[wanted_direct_messages as fn(&mut App) -> Action, wanted_threads]) {
                let wanted = ask(app);
                // one picture is asked for at a time, and the next is looked for after it
                look |= matches!(wanted, Action::FetchAttachment { .. });
                if let Some(notice) = on_action(app, wanted) {
                    app.wrong(notice);
                }
            }
            // faces and emoji are small, and a page of them comes at once
            loop {
                let Some(url) = app.sharp.borrow_mut().ask() else { break };
                on_action(app, Action::FetchSmall { url });
            }
            // a channel is read when somebody is there to read it
            if rested && app.focused {
                let wanted = wanted_ack(app);
                if let Some(notice) = on_action(app, wanted) {
                    app.wrong(notice);
                }
            }
        }
        // the refusal is acted on before anything else in this tick, so nothing is
        // asked of a session that is already gone
        if let Some(reason) = app.refused.take() {
            return Ok(Outcome::Refused { reason });
        }
        // somebody whose name is being typed may not be known here yet
        let wanted = wanted_people(app);
        if wanted != Action::None
            && let Some(notice) = on_action(app, wanted)
        {
            app.wrong(notice);
        }
        let wanted = wanted_posts(app);
        if wanted != Action::None
            && let Some(notice) = on_action(app, wanted)
        {
            app.wrong(notice);
        }
        // and what goes in a command can be up to the app behind it
        let wanted = wanted_choices(app);
        if wanted != Action::None
            && let Some(notice) = on_action(app, wanted)
        {
            app.wrong(notice);
        }
        // the window's own title says where this window is. it is written only when it
        // changes, because a title written every frame is a title that flickers
        let title = window_title(app);
        if title != shown_title {
            crate::notify::set_title(&title);
            shown_title = title;
        }
        // a notice is about something that just happened, so it is aged before the
        // frame that would otherwise show it for the rest of the session
        app.age_notices();
        // the call goes out to a file for an overlay, and only when it changed
        app.export_voice_state();
        // a frame is shown whole or not at all, in a terminal that knows how: half of one
        // is only ever visible while something is moving, which is when it is looked at
        // more than one key can be waiting, and then they are all dealt with before the next
        // frame rather than each being given a frame of its own to wait for
        let hurried = pace.early() && event::poll(std::time::Duration::ZERO)?;
        if !hurried {
            app.media.borrow_mut().collect();
            pace.start();
            crossterm::queue!(std::io::stdout(), crossterm::terminal::BeginSynchronizedUpdate)?;
            dissolve.during(app, |app| {
                let paper = crate::backdrop::wear(&app.theme);
                if paper != worn {
                    crate::backdrop::send(&paper);
                    worn = paper;
                }
                terminal
                    .draw(|frame| {
                        crate::ui::draw(frame, app);
                        // the frame itself is still to be written, so this goes before it
                        let _ = app.sharp.borrow_mut().before(&mut std::io::stdout());
                    })
                    .map(|_| ())
            })?;
            app.sharp.borrow_mut().after(&mut std::io::stdout())?;
            crossterm::execute!(std::io::stdout(), crossterm::terminal::EndSynchronizedUpdate)?;
            pace.finish();
            if let Some(watch) = &mut watch {
                watch.took(Stopwatch::FRAME, pace.started);
            }
        }
        // a popup is written between frames, so it can never tear one
        crate::notify::send(&app.take_notes());

        // scenery moves all the time, while somebody is looking
        let rest = app.motion.wait();
        let rest = if rested { rest } else { rest.min(RESTED) };
        let asking = app.name_search.as_ref().is_some_and(|search| !search.done && !search.shut)
            || app.choice_search.as_ref().is_some_and(|search| !search.asked && !search.shut);
        let rest = if asking { rest.min(SETTLED / 3) } else { rest };
        let coming = app.sharp.borrow().waiting() || app.media.borrow().waiting();
        let rest = if coming { rest.min(std::time::Duration::from_millis(30)) } else { rest };
        let scenery = app.scenery && app.focused && app.motion.on();
        let moving = rest < Pace::SLOW || scenery || dissolve.moving();
        if !hurried && !(if moving { pace.key_or_frame()? } else { event::poll(rest)? }) {
            continue;
        }
        let started = std::time::Instant::now();
        look = true;
        let before = app.composer.len();
        let action = match event::read()? {
            Event::Key(key) => handle_key(app, key),
            Event::Mouse(mouse) => handle_mouse(app, mouse),
            Event::Paste(text) => paste(app, &text),
            // focus is what makes a mention news: reading the channel already means
            // it is on screen, and a popup for something already visible is noise
            Event::FocusGained => {
                app.focused = true;
                look = true;
                continue;
            }
            Event::FocusLost => {
                app.focused = false;
                continue;
            }
            _ => continue,
        };
        // going somewhere takes a list of everywhere, and only here is there one to be had
        let next = action == Action::NextUnread;
        if next || std::mem::take(&mut app.places_wanted) {
            app.places = match live.as_deref() {
                Some(live) => crate::adapter::places(&live.cache, &live.dms),
                None => places_here(app),
            };
            if app.overlay.as_ref().is_some_and(|overlay| overlay.kind == OverlayKind::Switcher) {
                app.open_overlay(OverlayKind::Switcher);
            }
        }
        let action = if next { next_unread(app) } else { action };
        // the editor has the terminal to itself until it is closed, and the draft comes back
        // as whatever was saved
        if std::mem::take(&mut app.editor_wanted) {
            give_terminal_back();
            let edited = crate::outside::edit(&app.composer, &crate::outside::editor());
            take_terminal()?;
            terminal.clear()?;
            app.sharp.borrow_mut().forget();
            worn.clear();
            take_edited(app, edited);
        }
        match action {
            // the channel on screen is opened by the look above, once
            Action::SelectChannel(channel) if app.reading_channel().as_ref() == Some(&channel) => continue,
            Action::OpenUrl { url } => {
                if let Err(why) = crate::outside::open(&url) {
                    app.notice = Some(why);
                }
                continue;
            }
            Action::Play { url } => {
                app.notice = Some(crate::outside::play(&app.player, &url));
                continue;
            }
            Action::Redraw => {
                terminal.clear()?;
                app.sharp.borrow_mut().forget();
                worn.clear();
                continue;
            }
            Action::Quit => return Ok(Outcome::Quit),
            // the client that is running stays up behind this, so somebody who changes their
            // mind has lost nothing
            Action::AddAccount => {
                app.close_overlay();
                app.screen = Screen::Login(SignIn::over(live.is_some()));
                continue;
            }
            Action::SignIn(LoginRequest::Leave) => {
                app.screen = Screen::Main;
                continue;
            }
            Action::SignIn(request) => {
                signing_in.start(request);
                continue;
            }
            Action::SwitchAccount { account } => return Ok(Outcome::Switch { account }),
            _ => {}
        }
        if let Some(channel) = typing_in(app, before, &mut typed) {
            // nobody asked for this, so nobody is told when it does not go
            on_action(app, Action::Typing { channel });
        }
        each_file(app, action, &mut on_action);
        // signing out ends this run rather than the program: the caller closes the
        // session and comes back with the sign-in screen in its place
        if std::mem::take(&mut app.sign_out_now) {
            return Ok(Outcome::SignOut);
        }
        if let Some(watch) = &mut watch {
            watch.took(Stopwatch::KEYS, started);
        }
    }
}

/// do what a key asked for, and ask for the rest of the files when it was to save several
fn each_file(app: &mut App, action: Action, mut on_action: impl FnMut(&mut App, Action) -> Option<String>) {
    let rest = std::mem::take(&mut app.more_files);
    let rest = rest.into_iter().map(|(message_id, url, filename)| Action::FetchAttachment { message_id, url, filename });
    for action in std::iter::once(action).chain(rest) {
        let fetched = match &action {
            Action::FetchAttachment { url, .. } => Some(url.clone()),
            _ => None,
        };
        if let Some(notice) = on_action(app, action) {
            not_asked(app, fetched.as_deref(), &notice);
            app.wrong(notice);
        }
    }
}

/// where somebody is to be seen typing, when they are and it is time to say so again. discord
/// shows the dots for ten seconds, so once in eight keeps them up, and takes them away with the
/// message, so the next one starts over. `last` is where and when it was said before
fn typing_in(app: &App, before: usize, last: &mut Option<(String, std::time::Instant)>) -> Option<String> {
    if app.composer.is_empty() {
        *last = None;
    }
    // putting a message right is not saying something new
    let saying = app.editing && app.composer.len() > before && !app.composer.starts_with('/') && app.edit_target.is_none();
    if !saying || !app.settings.typing {
        return None;
    }
    let channel = app.composer_channel()?;
    let lately = |(there, at): &(String, std::time::Instant)| *there == channel && at.elapsed().as_secs() < 8;
    if last.as_ref().is_some_and(lately) {
        return None;
    }
    *last = Some((channel.clone(), std::time::Instant::now()));
    Some(channel)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_room_this_account_may_not_view_is_listed_and_stepped_over() {
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Channels;
        // one room the account may not look into, as the server says
        let shut = app.snapshot.channels.iter().position(|row| row.name == "showcase").expect("a room");
        app.snapshot.channels[shut].closed = true;
        let on = |app: &App| app.selected_channel().map(|row| row.name.clone()).unwrap_or_default();

        // it is in the list, and the mark at the end of the row says why it cannot be read
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("showcase"), "a shut room is still listed");
        assert!(frame.contains(app.theme.icons.closed_channel), "and it says it is shut");

        // the keys walk past it rather than into it
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(on(&app), "help");
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(on(&app), "off-topic", "the shut room is not a step");
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(on(&app), "help");
    }

    /// enter on a shut room says why it will not open, rather than opening an empty room


    #[test]

    fn enter_on_a_shut_room_says_so_instead_of_opening_it()
    {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let shut = app.snapshot.channels.iter().position(|row| row.name == "showcase").expect("a room");
        app.snapshot.channels[shut].closed = true;
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.channel_index = shut;
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.notice.as_deref().unwrap_or_default().contains("shut"));
        assert_eq!(app.loaded_channel.as_deref(), Some("900000000000000001"), "and the room that was open stays open");
    }


    #[test]
    fn typing_is_seen_in_each_channel_and_again_after_a_message() {
        let mut app = main_app();
        app.editing = true;
        app.settings.typing = true;
        app.thread_open = Some(("70".into(), "one".into()));
        let mut last = None;
        app.composer = "he".into();
        assert_eq!(typing_in(&app, 1, &mut last).as_deref(), Some("70"));
        assert_eq!(typing_in(&app, 1, &mut last), None, "it was just said");
        // somewhere else it was not
        app.thread_open = Some(("71".into(), "two".into()));
        assert_eq!(typing_in(&app, 1, &mut last).as_deref(), Some("71"));
        // the message went, and took the dots with it
        app.composer.clear();
        assert_eq!(typing_in(&app, 2, &mut last), None);
        app.composer = "a".into();
        assert_eq!(typing_in(&app, 0, &mut last).as_deref(), Some("71"));
        app.composer = "/shrug".into();
        assert_eq!(typing_in(&app, 0, &mut None), None);
        app.start_edit("42".to_owned(), "better".to_owned());
        assert_eq!(typing_in(&app, 0, &mut None), None, "an old message is being put right");
    }

    #[test]
    fn m_silences_the_person_picked_and_says_so_to_the_backend() {
        let mut app = crate::app::App::new(crate::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app.voice_members = vec![
            crate::app::VoiceRow::new("7".into(), "sam".into(), false, false),
            crate::app::VoiceRow::new("8".into(), "kim".into(), false, false),
        ];
        app.voice_index = 1;

        let action = handle_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('m'),
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        assert_eq!(action, Action::MutePerson { user_id: "8".into(), muted: true });
        assert!(app.voice_members[1].local_muted);
        assert!(!app.voice_members[0].local_muted);

        // and the same key lets them back
        let action = handle_key(
            &mut app,
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('m'),
                crossterm::event::KeyModifiers::NONE,
            ),
        );
        assert_eq!(action, Action::MutePerson { user_id: "8".into(), muted: false });
    }

    #[test]
    fn the_volume_keys_turn_one_person_down_and_stop_at_silence() {
        let mut app = crate::app::App::new(crate::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app.voice_members = vec![crate::app::VoiceRow::new("7".into(), "sam".into(), false, false)];

        for _ in 0..15 {
            handle_key(
                &mut app,
                crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char('-'),
                    crossterm::event::KeyModifiers::NONE,
                ),
            );
        }
        assert_eq!(app.voice_members[0].gain, 0);
    }

    #[test]
    fn enter_on_a_person_adds_them_to_the_group_dm_and_the_last_row_starts_it() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::People);
        let people = app.snapshot.members.len();
        assert!(people > 1, "the mock server has members to pick from");

        // enter on a person adds them and keeps the list open, because picking
        // several is what the list is for
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(action, Action::None);
        assert_eq!(app.group_picks, vec![app.snapshot.members[0].id.clone()]);
        assert!(app.overlay.is_some(), "the list stays open");
        assert_eq!(
            app.overlay.as_ref().unwrap().items[0].description.as_deref(),
            Some("added")
        );

        // the cursor stayed on the row, so one press down is the next person
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.group_picks.len(), 2);

        // and pressing the same person again takes them back out
        handle_key(&mut app, key(KeyCode::Up));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.group_picks, vec![app.snapshot.members[1].id.clone()]);

        // the last row starts it with whoever is left picked
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = people;
        }
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(
            action,
            Action::CreateGroupDm { users: vec![app.snapshot.members[1].id.clone()] }
        );
        assert!(app.overlay.is_none(), "it closes once the group is on its way");
        assert!(app.group_picks.is_empty(), "and the picks do not linger");
    }

    #[test]
    fn the_people_list_marks_whoever_is_talking() {
        let mut app = main_app();
        let who = app.snapshot.members[0].id.clone();
        let name = app.snapshot.members[0].name.clone();
        app.voice_members = vec![crate::app::VoiceRow {
            speaking: true,
            ..crate::app::VoiceRow::new(who, name.clone(), false, false)
        }];
        app.open_overlay(OverlayKind::People);
        let first = app.overlay.as_ref().expect("no list").items[0].label.clone();
        assert!(first.starts_with('\u{25cf}'), "the talking row should be marked: {first}");
        assert!(first.contains(&name), "and still say who it is: {first}");
    }

    #[test]
    fn starting_a_group_dm_with_nobody_picked_says_so_instead_of_sending_it() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::People);
        let people = app.snapshot.members.len();
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = people;
        }
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(action, Action::None);
        assert!(app.overlay.is_some());
        assert!(app.notice.as_deref().unwrap_or_default().contains("pick someone"));
    }

    #[test]
    fn the_noise_filter_flips_from_the_channel_list_while_in_a_call() {
        let mut app = main_app();
        // outside a call there is nothing to filter, so the key says why it did nothing
        let action = handle_key(&mut app, key(KeyCode::Char('f')));
        assert_eq!(action, Action::None);
        assert!(app.notice.as_deref().unwrap_or_default().contains("join a voice channel"));
        assert!(app.settings.noise_suppression);

        // in a call the key flips it and the backend hears about it
        app.voice = Some("c6".to_owned());
        let action = handle_key(&mut app, key(KeyCode::Char('f')));
        assert_eq!(action, Action::SetNoiseSuppression { on: false });
        assert!(!app.settings.noise_suppression);
        assert!(app
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("noise filter: off"));
    }

    #[test]
    fn the_noise_filter_toggles_from_the_settings_screen_and_tells_the_backend() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        // walk to the row by name, so another setting added above it cannot move this
        // test's finger onto the wrong one
        for _ in 0..20 {
            let at = app
                .overlay
                .as_ref()
                .and_then(|overlay| overlay.filtered().get(overlay.selected).cloned())
                .map(|item| item.label.clone())
                .unwrap_or_default();
            if at == "noise filter" {
                break;
            }
            handle_key(&mut app, key(KeyCode::Char('j')));
        }
        // it starts on, because a call that sounds like a room is the thing worth
        // fixing without anyone asking
        assert!(app.settings.noise_suppression);
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(action, Action::SetNoiseSuppression { on: false });
        assert!(!app.settings.noise_suppression);
        // the box closes on a pick, so the row is read again the way a person would
        // read it: open the list and look at what it says now
        app.open_overlay(OverlayKind::Settings);
        let says = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().find(|item| item.label == "noise filter"))
            .and_then(|item| item.description.clone())
            .unwrap_or_default();
        assert!(says.starts_with("off"), "the row should say off: {says}");
    }

    #[test]
    fn a_drag_staged_for_a_frame_moves_the_edge_it_names() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-stage-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        // the regions are written by the draw pass, which is why the dump draws first
        let _ = crate::dump_frame(&app, 140, 40);
        let before = app.rail_width.get();
        drag(&mut app, "rail+6").expect("the rail has an edge at 140 wide");
        assert!(app.rail_width.get() > before, "the rail did not grow: {} was {}", app.rail_width.get(), before);
        // and it is kept, the same way a hand on the mouse keeps it
        let text = std::fs::read_to_string(&path).expect("the config was written");
        assert!(text.contains("rail_width"), "{text}");
        let _ = std::fs::remove_file(&path);
        // a name that is not a pane is refused rather than silently doing nothing
        assert!(drag(&mut app, "sideways+2").is_err());
    }

    #[test]
    fn a_width_set_by_dragging_is_kept_too() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-drag-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        let regions = app.regions.get();
        app.dragging.set(true);

        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: regions.channels.x + 28,
            row: regions.channels.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, drag);
        // nothing is written while the hand is still moving
        assert!(!path.exists(), "the file should wait for the drag to end");

        let up = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: regions.channels.x + 28,
            row: regions.channels.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, up);
        let text = std::fs::read_to_string(&path).expect("the config was written");
        assert!(text.contains("channel_width = 28"), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_member_lists_edge_can_be_dragged_like_the_channel_lists() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-member-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        // a frame is needed first, because the regions are written by the draw pass
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        assert!(regions.members.width > 0, "140 wide has room for the member list");

        let down = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: regions.members.x,
            row: regions.members.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, down);
        assert!(app.dragging_members.get(), "the edge starts a member drag");
        assert!(!app.dragging.get(), "and not a channel drag");

        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: regions.members.right().saturating_sub(30),
            row: regions.members.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, drag);
        // the setting is a share of the window, so the edge is what is looked at
        let _ = crate::dump_frame(&app, 140, 40);
        assert_eq!(app.regions.get().members.width, 30);

        let up = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: regions.members.right().saturating_sub(30),
            row: regions.members.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, up);
        let text = std::fs::read_to_string(&path).expect("the config was written");
        assert!(text.contains(&format!("member_width = {}", app.member_width.get())), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_width_set_from_the_keyboard_is_written_where_the_next_start_reads_it() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-width-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());

        handle_key(&mut app, key(KeyCode::Char('>')));
        let width = app.channel_width.get();
        let text = std::fs::read_to_string(&path).expect("the config was written");
        assert!(text.contains(&format!("channel_width = {width}")), "{text}");
        // and the file still loads, which is the whole point of writing it
        let loaded = janem_discord::config::Config::load(&path).expect("the config still loads");
        assert_eq!(loaded.ui.get("channel_width").and_then(|value| value.as_integer()), Some(i64::from(width)));

        // a toggle writes a quoted value: `notifications = on` is not toml, and a file
        // that will not load loses every setting in it
        app.choose(crate::app::Choice::Notifications);
        app.apply_choice("off");
        let text = std::fs::read_to_string(&path).expect("the config was written again");
        assert!(text.contains("notifications = \"off\""), "{text}");
        janem_discord::config::Config::load(&path).expect("the config still loads after a toggle");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_file_picker_walks_folders_and_sends_the_file_that_is_picked() {
        let mut app = main_app();
        // a folder of our own to walk, so the test does not depend on what is on this
        // machine
        let root = std::env::temp_dir().join(format!("janem-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("inner")).expect("a folder");
        std::fs::write(root.join("notes.txt"), b"hello").expect("a file");
        app.files_at = root.clone();
        app.open_overlay(OverlayKind::Files);

        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("the picker")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels[0], "..", "the folder above comes first: {labels:?}");
        assert!(labels.contains(&"inner/".to_owned()), "folders before files: {labels:?}");
        // the file's row carries its size beside the name, so two files can be told
        // apart without opening them
        assert!(
            labels.iter().any(|label| label.starts_with("notes.txt  ")),
            "{labels:?}"
        );
        let title = app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).unwrap_or_default();
        assert!(title.contains("janem-pick"), "the box says where it is: {title}");

        // walking into the folder keeps the list open and moves it
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = labels.iter().position(|label| label == "inner/").expect("inner");
        }
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(action, Action::None);
        assert_eq!(app.files_at, root.join("inner"));
        assert!(app.overlay.is_some(), "the list stays open");

        // and picking a file holds it rather than sending it on the spot, so the line
        // that goes with it can be typed first
        app.files_at = root.clone();
        app.open_overlay(OverlayKind::Files);
        let at = app
            .overlay
            .as_ref()
            .expect("the picker")
            .items
            .iter()
            .position(|item| item.label.starts_with("notes.txt"))
            .expect("the file");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(
            app.pending_files
                .first()
                .map(|path| path.ends_with("notes.txt"))
                .unwrap_or(false),
            "{:?}",
            app.pending_files
        );
        // and enter on an empty box sends the file by itself
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SendAttachment { paths, content } => {
                assert_eq!(paths.len(), 1, "{paths:?}");
                assert!(paths[0].ends_with("notes.txt"), "{paths:?}");
                assert!(content.is_empty(), "{content:?}");
            }
            other => panic!("expected the file to be sent, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_picked_file_waits_for_the_line_that_goes_with_it() {
        let mut app = main_app();
        let root = std::env::temp_dir().join(format!("janem-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        std::fs::write(root.join("shot.png"), b"x").expect("a file");
        let pick = |app: &mut App| {
            app.files_at = root.clone();
            app.open_overlay(OverlayKind::Files);
            let at = app
                .overlay
                .as_ref()
                .expect("the picker")
                .items
                .iter()
                .position(|item| item.label.starts_with("shot.png"))
                .expect("the file");
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
            handle_key(app, key(KeyCode::Enter))
        };
        assert_eq!(pick(&mut app), Action::None);
        assert!(app.editing, "the box is ready for the line");

        // the banner over the box names the file and both keys, because a file waiting
        // under a box that says nothing looks like it went already
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("shot.png"), "{frame}");
        assert!(frame.contains("enter sends"), "{frame}");
        assert!(frame.contains("esc drops"), "{frame}");

        // typing a line and pressing enter sends the file with the line
        for ch in "here it is".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SendAttachment { paths, content } => {
                assert_eq!(paths.len(), 1, "{paths:?}");
                assert!(paths[0].ends_with("shot.png"), "{paths:?}");
                assert_eq!(content, "here it is");
            }
            other => panic!("expected the file and the line, got {other:?}"),
        }
        assert!(app.pending_files.is_empty(), "the file goes once");

        // esc drops a held file rather than leaving it to go out later
        assert_eq!(pick(&mut app), Action::None);
        assert!(!app.pending_files.is_empty());
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.pending_files.is_empty(), "esc keeps the file off the channel");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn picking_a_second_file_adds_it_to_the_message() {
        let mut app = main_app();
        let root = std::env::temp_dir().join(format!("janem-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        for name in ["one.png", "two.png"] {
            std::fs::write(root.join(name), b"x").expect("a file");
        }
        let pick = |app: &mut App, name: &str| {
            app.files_at = root.clone();
            app.open_overlay(OverlayKind::Files);
            let at = app
                .overlay
                .as_ref()
                .expect("the picker")
                .items
                .iter()
                .position(|item| item.label.contains(name))
                .expect("the file");
            if let Some(overlay) = &mut app.overlay {
                overlay.selected = at;
            }
            handle_key(app, key(KeyCode::Enter))
        };
        assert_eq!(pick(&mut app, "one.png"), Action::None);
        assert_eq!(pick(&mut app, "two.png"), Action::None);
        assert_eq!(app.pending_files.len(), 2, "{:?}", app.pending_files);

        // the banner counts them and says they go together, and fits the box at 100
        // columns rather than being cut off in the middle of a key
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("2 files,"), "{frame}");
        assert!(frame.contains("enter sends, esc drops"), "{frame}");

        // and one enter sends both
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SendAttachment { paths, content } => {
                assert_eq!(paths.len(), 2, "{paths:?}");
                assert!(paths[0].ends_with("one.png"), "{paths:?}");
                assert!(paths[1].ends_with("two.png"), "{paths:?}");
                assert!(content.is_empty(), "{content:?}");
            }
            other => panic!("expected both files, got {other:?}"),
        }

        // picking one already held takes it off again rather than adding it twice
        assert_eq!(pick(&mut app, "one.png"), Action::None);
        assert_eq!(pick(&mut app, "one.png"), Action::None);
        assert!(app.pending_files.is_empty(), "{:?}", app.pending_files);

        // a message carries ten files, and the eleventh is refused where it can be said
        app.pending_files = (0..crate::app::MAX_ATTACHMENTS)
            .map(|at| format!("f{at}.png"))
            .collect();
        assert_eq!(pick(&mut app, "one.png"), Action::None);
        assert_eq!(app.pending_files.len(), crate::app::MAX_ATTACHMENTS);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("10 files"),
            "{:?}",
            app.notice
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_refused_file_send_puts_the_files_back() {
        let mut app = main_app();
        let channel = app.selected_channel().expect("a channel").id.clone();
        let files = vec![
            "C:\\shots\\one.png".to_owned(),
            "C:\\shots\\two.png".to_owned(),
        ];
        app.sending_files = vec![("nonce-1".to_owned(), channel.clone(), files.clone(), "look".to_owned())];

        // a refusal for another command leaves them alone
        assert_eq!(app.files_refused("nonce-2"), crate::app::Refusal::NotMine);
        assert!(app.pending_files.is_empty());
        assert!(!app.sending_files.is_empty(), "the send is still out");

        // the send's own refusal brings the files back, and the box with them, so the
        // enter the sentence promises is the next key
        assert_eq!(app.files_refused("nonce-1"), crate::app::Refusal::Back);
        assert_eq!(app.pending_files, files);
        assert_eq!(app.composer, "look", "and what was written with them");
        assert!(app.sending_files.is_empty(), "the send is answered");
        assert!(app.editing, "the box takes the cursor");

        // and the banner says they are waiting again
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("2 files,"), "{frame}");

        // a refusal that arrives after the channel changed drops them rather than
        // putting them under a box they were never sent from
        app.pending_files.clear();
        app.sending_files = vec![("nonce-3".to_owned(), "somewhere else".to_owned(), files.clone(), "look".to_owned())];
        assert_eq!(app.files_refused("nonce-3"), crate::app::Refusal::Gone);
        assert!(app.pending_files.is_empty(), "{:?}", app.pending_files);

        // an answer that landed takes the files out of the waiting state for good
        app.sending_files = vec![("nonce-4".to_owned(), channel, files, "look".to_owned())];
        app.files_accepted("nonce-4");
        assert!(app.sending_files.is_empty());
        assert!(app.pending_files.is_empty(), "a send that landed is not put back");
    }

    #[test]
    fn q_puts_a_list_away_rather_than_the_client() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Actions);
        // a list with nothing to type into closes on q, and the client stays up
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert!(app.overlay.is_none(), "the list is put away");

        // a box that takes letters keeps them for what is being typed
        app.open_overlay(OverlayKind::Search);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        let open = app.overlay.as_ref().expect("the search box is still up");
        assert_eq!(open.query, "q", "the letter went into the box instead of closing it");
    }

    #[test]
    fn the_talk_key_can_be_pressed_in_the_settings() {
        let mut app = main_app();
        let dir = std::env::temp_dir().join(format!("janem-talk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a place to keep the keys");
        app.keymap_path = Some(dir.join("keymap.toml"));
        app.open_overlay(OverlayKind::Settings);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "talk key"))
            .expect("the row");
        app.overlay.as_mut().unwrap().selected = at;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);

        // the box asks for a key, and the key that is pressed is taken as the answer rather
        // than doing whatever else it would have done
        assert!(app.capturing_key);
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("the talk key"));
        assert_eq!(handle_key(&mut app, key(KeyCode::F(5))), Action::None);
        assert!(!app.capturing_key);
        assert!(app.overlay.is_none(), "the box goes when it has its answer");
        assert_eq!(app.keymap.keys_label(crate::keymap::Binding::PushToTalk), "f5");
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("f5"), "{said:?}");

        // a key that already does something is refused rather than taken quietly: it would
        // do both, and the talk key would move the list every time it was pressed
        let before = app.keymap.keys_label(crate::keymap::Binding::PushToTalk);
        app.capture_talk_key();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('j'))), Action::None);
        assert_eq!(app.keymap.keys_label(crate::keymap::Binding::PushToTalk), before, "a key that is taken is refused");
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("already does something else"), "{said:?}");
        assert!(app.keymap.keys_label(crate::keymap::Binding::MoveDown).contains('j'), "and the list still moves");

        // and it is written where the keys are read from, so the next run has it
        let path = dir.join("keymap.toml");
        let text = std::fs::read_to_string(&path).expect("the file the keys are kept in");
        let again = crate::keymap::Keymap::load(&path);
        assert!(again.warnings.is_empty(), "{:?}", again.warnings);
        assert_eq!(again.keymap.keys_label(crate::keymap::Binding::PushToTalk), "f5", "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_opened_from_the_settings_is_drawn_over_them() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "single colours"))
            .expect("the row that opens the colours");
        app.overlay.as_mut().unwrap().selected = at;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Theme));
        assert!(app.back_to.is_some(), "the settings stay under the list");

        // both are on the screen at once, which is the whole of it: the list does not take
        // the form away, it sits over it
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(frame.contains("single colours"), "the list is up: {frame}");
        // the form's own title, which the list does not have: the list sits on the form's bottom
        // edge and is as tall as its own list, so which of the form's rows show depends on the
        // list, and the title is the one part of the form that is always above it
        assert!(frame.contains("settings"), "the settings are under it: {frame}");

        // and dismissing the list comes back to them rather than to nothing
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Settings));
    }

    #[test]
    fn a_connection_that_goes_leaves_the_window_open() {
        let mut app = main_app();
        let kept = app.snapshot.messages.len();
        app.snapshot.connection = crate::app::Connection::Offline {
            reason: "the socket closed".to_owned(),
        };

        // the window is still drawn, and it says why it cannot do anything. a client that
        // closes on a dropped socket takes the words on screen with it
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("offline: the socket closed"), "{frame}");
        assert!(frame.contains("nothing new will arrive"), "{frame}");
        assert_eq!(app.snapshot.messages.len(), kept, "nothing on screen is thrown away");

        // and the keys still work, which is the difference between offline and stuck
        app.focus = Pane::Messages;
        let before = app.focus;
        handle_key(&mut app, key(KeyCode::Tab));
        assert_ne!(app.focus, before, "the panes still take the keys with no connection");
    }

    #[test]
    fn a_send_while_the_connection_is_down_keeps_the_words() {
        let mut app = main_app();
        app.snapshot.connection = crate::app::Connection::Offline {
            reason: "the socket closed".to_owned(),
        };
        app.focus = Pane::Messages;
        app.editing = true;
        app.composer = "are you there".to_owned();

        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("not connected"), "{said:?}");
        assert_eq!(app.composer, "are you there", "the words stay");
        assert!(app.editing, "the box is still open");

        // a held file is not sent either, and it is named rather than the message
        app.composer.clear();
        app.pending_files = vec!["C:\\shots\\one.png".to_owned()];
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("files are kept"), "{said:?}");
        assert_eq!(app.pending_files.len(), 1, "the file is still held");

        // and once the connection is back the same enter sends
        app.snapshot.connection = crate::app::Connection::Ready;
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SendAttachment { paths, .. } => assert_eq!(paths.len(), 1, "{paths:?}"),
            other => panic!("expected the file to go once connected, got {other:?}"),
        }
    }

    #[test]
    fn a_refused_edit_puts_the_words_and_the_message_back() {
        let mut app = main_app();
        let channel = app.selected_channel().expect("a channel").id.clone();
        app.sending_edit = vec![(
            "edit-1".to_owned(),
            channel.clone(),
            "m2".to_owned(),
            "fixed the typo".to_owned(),)];

        // a refusal for another command leaves the box alone
        assert_eq!(app.edit_refused("edit-2"), crate::app::Refusal::NotMine);
        assert!(app.composer.is_empty());

        // its own refusal puts the words back with the message they were changing, so
        // the next enter saves the edit rather than sending a new message
        assert_eq!(app.edit_refused("edit-1"), crate::app::Refusal::Back);
        assert_eq!(app.composer, "fixed the typo");
        assert_eq!(app.edit_target.as_deref(), Some("m2"));
        assert!(app.editing, "the box takes the cursor");

        // a box with something else in it keeps the words as a draft instead
        app.composer = "something newer".to_owned();
        app.edit_target = None;
        app.sending_edit = vec![(
            "edit-3".to_owned(),
            channel.clone(),
            "m2".to_owned(),
            "the lost edit".to_owned(),)];
        assert_eq!(app.edit_refused("edit-3"), crate::app::Refusal::Gone);
        assert_eq!(app.composer, "something newer", "the newer words stay");
        assert_eq!(app.drafts.get(&channel).map(String::as_str), Some("the lost edit"));

        // and an edit that landed leaves nothing waiting
        app.sending_edit = vec![(
            "edit-4".to_owned(),
            channel,
            "m2".to_owned(),
            "saved".to_owned(),)];
        app.edit_accepted("edit-4");
        assert!(app.sending_edit.is_empty());
    }

    #[test]
    fn a_refused_post_is_not_lost_wherever_the_cursor_is() {
        let mut app = main_app();
        let words = "my fan is loud\nit hums at night".to_owned();
        let sent = |app: &mut App, nonce: &str| {
            app.sending_post.push((nonce.to_owned(), "c3".to_owned(), words.clone(), vec!["1".to_owned()]));
        };
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        sent(&mut app, "a");
        assert_eq!(app.post_refused("b"), crate::app::Refusal::NotMine);
        assert_eq!(app.post_refused("a"), crate::app::Refusal::Back);
        assert_eq!((app.posting.as_deref(), &app.composer, app.post_tags.len()), (Some("c3"), &words, 1));

        // somewhere else it waits for the next post in that forum, and only that one
        (app.posting, app.forum, app.editing) = (None, None, false);
        app.composer.clear();
        sent(&mut app, "c");
        assert_eq!(app.post_refused("c"), crate::app::Refusal::Gone);
        assert!(app.composer.is_empty() && app.posting.is_none());
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        handle_key(&mut app, key(KeyCode::Char('M')));
        assert_eq!((app.posting.as_deref(), &app.composer), (Some("c3"), &words));
        assert!(app.kept_posts.is_empty());

        app.composer.clear();
        sent(&mut app, "d");
        app.post_accepted("d");
        assert!(app.sending_post.is_empty());
    }

    #[test]
    fn two_messages_on_their_way_are_both_kept_until_they_land() {
        let mut app = main_app();
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        app.loaded_channel = Some("77".to_owned());
        for (sent, words) in [("a", "first"), ("b", "second"), ("c", "third")] {
            app.sending_text.push((sent.to_owned(), "77".to_owned(), words.to_owned()));
        }
        app.text_accepted("c");
        // refused in the thread they were written in, so that is where they come back
        assert_eq!(app.text_refused("a"), crate::app::Refusal::Back);
        assert_eq!(app.composer, "first");
        // the box is taken now, so this one waits, and leaving does not lose it
        assert_eq!(app.text_refused("b"), crate::app::Refusal::Gone);
        app.stash_draft();
        assert_eq!(app.drafts["77"], "second\nfirst");
        app.restore_draft();
        assert_eq!(app.composer, "second\nfirst");
        assert!(app.sending_text.is_empty());
    }

    #[test]
    fn a_refused_message_puts_the_words_back() {
        let mut app = main_app();
        let channel = app.selected_channel().expect("a channel").id.clone();
        app.sending_text = vec![("local-1".to_owned(), channel.clone(), "hello there".to_owned())];

        // a refusal for another command leaves the box alone
        assert_eq!(app.text_refused("local-2"), crate::app::Refusal::NotMine);
        assert!(app.composer.is_empty());
        assert!(!app.sending_text.is_empty(), "the send is still out");

        // its own refusal puts the words back, and the box with them, so the next enter
        // is the retry
        assert_eq!(app.text_refused("local-1"), crate::app::Refusal::Back);
        assert_eq!(app.composer, "hello there");
        assert!(app.editing, "the box takes the cursor");
        assert!(app.sending_text.is_empty());

        // words typed since are not pushed aside: the refused message is kept as that
        // channel's draft instead
        app.composer.clear();
        app.editing = false;
        app.sending_text = vec![("local-3".to_owned(), channel.clone(), "the lost words".to_owned())];
        app.composer = "something newer".to_owned();
        assert_eq!(app.text_refused("local-3"), crate::app::Refusal::Gone);
        assert_eq!(app.composer, "something newer", "the newer words stay");
        assert_eq!(app.drafts.get(&channel).map(String::as_str), Some("the lost words"));

        // and a refusal that arrives after the channel changed is kept there too
        app.drafts.clear();
        app.composer.clear();
        app.sending_text = vec![("local-4".to_owned(), "somewhere else".to_owned(), "elsewhere".to_owned())];
        assert_eq!(app.text_refused("local-4"), crate::app::Refusal::Gone);
        assert!(app.composer.is_empty());
        assert_eq!(app.drafts.get("somewhere else").map(String::as_str), Some("elsewhere"));

        // an answer that landed leaves nothing waiting
        app.sending_text = vec![("local-5".to_owned(), channel, "sent".to_owned())];
        app.text_accepted("local-5");
        assert!(app.sending_text.is_empty());
        assert!(app.composer.is_empty(), "a send that landed is not put back");
    }

    #[test]
    fn a_file_picked_for_one_channel_does_not_follow_to_the_next() {
        let mut app = main_app();
        app.pending_files = vec!["C:\\shots\\shot.png".to_owned()];
        app.stash_draft();
        assert!(app.pending_files.is_empty(), "the file stays with its channel");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("dropped"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn the_folder_a_file_came_from_is_the_one_the_picker_opens_in() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-folder-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        let root = std::env::temp_dir().join(format!("janem-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("inner")).expect("a folder");
        app.files_at = root.clone();

        app.open_overlay(OverlayKind::Files);
        let at = app
            .overlay
            .as_ref()
            .expect("the picker")
            .items
            .iter()
            .position(|item| item.label == "inner/")
            .expect("the folder");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = at;
        }
        handle_key(&mut app, key(KeyCode::Enter));

        let text = std::fs::read_to_string(&path).expect("the config was written");
        assert!(text.contains("last_folder"), "{text}");
        assert!(text.contains("janem-folder-"), "{text}");
        janem_discord::config::Config::load(&path).expect("the config still loads");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_file_list_filters_as_you_type() {
        let mut app = main_app();
        let root = std::env::temp_dir().join(format!("janem-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        std::fs::write(root.join("notes.txt"), b"hello").expect("a file");
        std::fs::write(root.join("other.log"), b"hello").expect("another");
        app.files_at = root.clone();
        app.open_overlay(OverlayKind::Files);
        let all = app.overlay.as_ref().expect("the picker").filtered().len();
        assert!(all >= 3, "the folder above and both files: {all}");

        // typing narrows it the way every other list narrows
        for letter in "not".chars() {
            handle_key(&mut app, key(KeyCode::Char(letter)));
        }
        let shown: Vec<String> = app
            .overlay
            .as_ref()
            .expect("the picker")
            .filtered()
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].starts_with("notes.txt"), "{shown:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn where_reading_got_to_survives_a_restart() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-marks-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.read_marks_path = Some(path.clone());
        app.remember_read_mark("c9", "m5");
        let text = std::fs::read_to_string(&path).expect("the marks were written");
        assert!(text.contains("\"c9\":\"m5\""), "{text}");

        // a second app, as if janem had been started again, reads it back
        let mut again = main_app();
        assert!(again.read_marks.is_empty());
        again.read_marks_path = Some(path.clone());
        again.load_read_marks();
        assert_eq!(again.read_marks.get("c9").map(String::as_str), Some("m5"));

        // and no file at all is the first run, not an error
        let mut fresh = main_app();
        fresh.read_marks_path = Some(std::env::temp_dir().join("janem-marks-not-there.json"));
        fresh.load_read_marks();
        assert!(fresh.read_marks.is_empty());
        assert!(fresh.notice.is_none(), "a missing file should say nothing: {:?}", fresh.notice);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn copying_a_message_has_a_link_to_put_on_the_clipboard() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        app.message_index = 1;
        let link = message_link(&app).expect("a link");
        assert!(link.starts_with("https://discord.com/channels/"), "{link}");
        assert!(link.ends_with(&app.snapshot.messages[1].id), "{link}");
        assert!(link.contains(&app.reading_channel().expect("a channel")), "{link}");

        // and the row that copies it is in the list
        app.open_overlay(OverlayKind::Actions);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("the actions")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert!(labels.contains(&"copy link".to_owned()), "{labels:?}");
        assert!(labels.contains(&"copy text".to_owned()), "{labels:?}");
    }

    #[test]
    fn the_actions_offer_to_go_to_the_message_a_reply_answers() {
        let mut app = main_app();
        // a message that answers the one before it
        app.snapshot.messages[1].reply_to =
            Some((app.snapshot.messages[0].id.clone(), app.snapshot.messages[0].author.clone()));
        app.message_index = 1;
        app.open_overlay(OverlayKind::Actions);
        let first = app.overlay.as_ref().expect("no actions").items[0].label.clone();
        assert!(first.starts_with("go to "), "the first row should go to the reply: {first}");

        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(action, Action::None);
        assert_eq!(app.message_index, 0, "the cursor lands on the message it answers");
        assert!(app.overlay.is_none(), "and the list closes");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("jumped to"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn a_reply_whose_target_is_not_loaded_says_so_instead_of_moving() {
        let mut app = main_app();
        app.snapshot.messages[1].reply_to = Some(("gone".to_owned(), "orry".to_owned()));
        app.message_index = 1;
        app.open_overlay(OverlayKind::Actions);
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.message_index, 1, "the cursor stays where it was");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("older than what is loaded"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn a_message_that_is_not_a_reply_has_no_such_row() {
        let mut app = main_app();
        app.message_index = 1;
        app.open_overlay(OverlayKind::Actions);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("no actions")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels[0], "reply", "the plain list starts with reply: {labels:?}");
        assert!(!labels.iter().any(|label| label.starts_with("go to ")), "{labels:?}");
    }

    #[test]
    fn a_picture_on_screen_is_asked_for_even_when_the_cursor_is_somewhere_else() {
        let mut app = main_app();
        let with_picture = app
            .snapshot
            .messages
            .iter()
            .position(|row| row.attachment_is_image)
            .expect("the mock channel has a picture in it");
        let elsewhere = usize::from(with_picture == 0);
        app.message_index = elsewhere;
        // the last frame drew the picture's message, which is all the list needs to
        // know to ask for it
        *app.visible_messages.borrow_mut() = vec![with_picture];

        match wanted_attachment(&mut app) {
            Action::FetchAttachment { message_id, .. } => assert_eq!(
                message_id, app.snapshot.messages[with_picture].id,
                "the picture on screen is the one to ask for"
            ),
            other => panic!("expected the picture on screen, got {other:?}"),
        }
    }

    #[test]
    fn a_picture_off_screen_waits_until_it_is_read() {
        let mut app = main_app();
        let with_picture = app
            .snapshot
            .messages
            .iter()
            .position(|row| row.attachment_is_image)
            .expect("the mock channel has a picture in it");
        let elsewhere = usize::from(with_picture == 0);
        app.message_index = elsewhere;
        *app.visible_messages.borrow_mut() = vec![elsewhere];

        // nothing on screen carries a picture, so nothing is asked for
        assert_eq!(wanted_attachment(&mut app), Action::None);
    }

    #[test]
    fn the_angle_brackets_resize_the_channel_list_and_stop_at_its_bounds() {
        let mut app = main_app();
        let start = app.channel_width.get();
        handle_key(&mut app, key(KeyCode::Char('>')));
        assert_eq!(app.channel_width.get(), start + 2);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("columns"),
            "{:?}",
            app.notice
        );
        handle_key(&mut app, key(KeyCode::Char('<')));
        assert_eq!(app.channel_width.get(), start);

        // it cannot eat the conversation, and it cannot vanish either: the same two
        // bounds a drag on its edge has
        for _ in 0..30 {
            handle_key(&mut app, key(KeyCode::Char('>')));
        }
        assert_eq!(app.channel_width.get(), 40);
        for _ in 0..30 {
            handle_key(&mut app, key(KeyCode::Char('<')));
        }
        assert_eq!(app.channel_width.get(), 12);
        // the member list has its own width, and the key acts on the list the cursor
        // is in rather than always on the channel list
        let members = app.member_width.get();
        app.focus = Pane::Members;
        handle_key(&mut app, key(KeyCode::Char('>')));
        assert_eq!(app.member_width.get(), members + 2);
        assert_eq!(app.channel_width.get(), 12, "the other list is left alone");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("member list"),
            "{:?}",
            app.notice
        );
        app.focus = Pane::Channels;
        handle_key(&mut app, key(KeyCode::Char('>')));

        // and at the bound it says so rather than pretending something happened
        app.focus = Pane::Messages;
        for _ in 0..30 {
            handle_key(&mut app, key(KeyCode::Char('<')));
        }
        assert_eq!(app.channel_width.get(), 12);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("stays"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn c_turns_the_camera_on_and_off_in_a_call_and_is_the_themes_outside_one() {
        let mut app = main_app();
        let action = handle_key(&mut app, key(KeyCode::Char('c')));
        assert_eq!(action, Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Looks));
        assert!(!app.camera);
        app.close_overlay();

        app.voice = Some("c6".to_owned());
        let action = handle_key(&mut app, key(KeyCode::Char('c')));
        assert_eq!(action, Action::Camera { on: true });
        assert!(app.camera);
        assert_eq!(app.voice_state, "camera on");

        let action = handle_key(&mut app, key(KeyCode::Char('c')));
        assert_eq!(action, Action::Camera { on: false });
        assert!(!app.camera);
    }

    #[test]
    fn the_brackets_walk_the_people_in_the_call_and_come_back_around() {
        let mut app = crate::app::App::new(crate::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app.voice_members = vec![
            crate::app::VoiceRow::new("7".into(), "sam".into(), false, false),
            crate::app::VoiceRow::new("8".into(), "kim".into(), false, false),
        ];

        let next = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(']'),
            crossterm::event::KeyModifiers::NONE,
        );
        let prev = crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('['),
            crossterm::event::KeyModifiers::NONE,
        );
        handle_key(&mut app, next.clone());
        assert_eq!(app.voice_index, 1);
        handle_key(&mut app, next);
        assert_eq!(app.voice_index, 0, "the pick comes back around");
        handle_key(&mut app, prev);
        assert_eq!(app.voice_index, 1, "and goes back the other way");
    }

    use super::*;
    use crate::theme::Theme;

    #[test]
    fn a_fold_hides_its_channels_from_the_keys_and_is_written_down() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-fold-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        app.focus = crate::app::Pane::Channels;
        let general = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.name == "general")
            .expect("the mock has a general channel");
        app.channel_index = general;

        // z folds the category the cursor is in, and the cursor goes to the category
        // because the row it was on is no longer drawn
        handle_key(&mut app, key(KeyCode::Char('z')));
        assert_eq!(
            app.selected_channel().map(|row| row.name.clone()).as_deref(),
            Some("TEXT CHANNELS")
        );
        assert!(app.notice.as_deref().unwrap_or_default().contains("folded"));
        assert!(app.hidden_by_fold(general));

        // the keys step over what is hidden rather than landing on it
        for _ in 0..6 {
            app.move_selection(1);
            let index = app.channel_index;
            assert!(!app.hidden_by_fold(index), "the cursor is on a hidden row");
        }
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.name == "TEXT CHANNELS")
            .expect("the category");
        app.move_selection(-1);
        assert!(!app.hidden_by_fold(app.channel_index));

        // and the fold is in the config, so the list comes back the way it was left
        let written = janem_discord::Config::load(&path).expect("the config still loads");
        let folded: Vec<String> = written
            .ui
            .get("folded")
            .and_then(|value| value.as_array())
            .map(|list| list.iter().filter_map(|v| Some(v.as_str()?.to_owned())).collect())
            .unwrap_or_default();
        assert_eq!(folded.len(), 1, "{folded:?}");
        assert_eq!(app.settings.folded, folded);

        // z again opens it
        handle_key(&mut app, key(KeyCode::Char('z')));
        assert!(!app.hidden_by_fold(general));
        assert!(app.notice.as_deref().unwrap_or_default().contains("open"));
        let written = janem_discord::Config::load(&path).expect("the config still loads");
        let folded = written
            .ui
            .get("folded")
            .and_then(|value| value.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        assert_eq!(folded, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn end_goes_to_the_newest_message_and_says_so_when_it_is_already_there() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.message_index = 0;
        handle_key(&mut app, key(KeyCode::End));
        assert_eq!(app.message_index, app.snapshot.messages.len() - 1);
        // pressed again it says where it already is rather than looking broken
        handle_key(&mut app, key(KeyCode::End));
        assert_eq!(app.notice.as_deref(), Some("that is the newest message here"));
        // and a channel with nothing in it says that instead
        app.snapshot.messages.clear();
        handle_key(&mut app, key(KeyCode::End));
        assert_eq!(app.notice.as_deref(), Some("nothing here yet"));
    }

    #[test]
    fn up_walks_the_lines_of_a_draft_and_brings_back_the_last_thing_you_said() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.editing = true;
        // a draft with lines in it: up and down walk them and keep the column
        app.composer = "one\ntwo\nthree".to_owned();
        app.set_composer_cursor(5);
        handle_key(&mut app, key(KeyCode::Up));
        assert_eq!(app.composer_cursor(), 1, "one line up, same column");
        handle_key(&mut app, key(KeyCode::Down));
        assert_eq!(app.composer_cursor(), 5);
        handle_key(&mut app, key(KeyCode::Down));
        assert_eq!(app.composer_cursor(), 9, "and down past the middle line");
        // a shorter line takes the column it has rather than one it does not
        app.set_composer_cursor(12);
        handle_key(&mut app, key(KeyCode::Up));
        assert_eq!(app.composer_cursor(), 7, "the end of the line above, not past it");
        // the first line has nothing above it, so the cursor stays where it was
        app.set_composer_cursor(2);
        handle_key(&mut app, key(KeyCode::Up));
        assert_eq!(app.composer_cursor(), 2, "there is no line above the first one");
    }

    #[test]
    fn an_empty_box_takes_the_last_message_you_wrote_back_for_an_edit() {
        let mut app = main_app();
        app.focus = crate::app::Pane::Messages;
        app.editing = true;
        let rows = app.snapshot.messages.clone();
        app.snapshot.messages.iter_mut().for_each(|row| row.mine = false);
        handle_key(&mut app, key(KeyCode::Up));
        assert!(app.composer.is_empty());
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("nothing of yours"),
            "{:?}",
            app.notice
        );

        app.snapshot.messages = rows;
        app.notice = None;
        handle_key(&mut app, key(KeyCode::Up));
        let (id, body) = app.last_mine().expect("the mock has a message from aarav");
        assert_eq!(app.edit_target.as_deref(), Some(id.as_str()));
        assert_eq!(app.composer, body);
        assert!(app.editing, "the box is still open, with the message in it");
        // and esc leaves the message alone
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.edit_target.is_none());
        assert!(app.composer.is_empty());
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn main_app() -> App {
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        app
    }

    /// what a state looks like, so a key that changed nothing can be spotted
    fn fingerprint(app: &App) -> String {
        format!(
            "{:?}|{:?}|{}/{}/{}/{}/{}|{}@{}|{:?}|{}|{}|{:?}|{:?}|{:?}|{}|{}|{}|{}",
            app.screen,
            app.focus,
            app.guild_index,
            app.channel_index,
            app.message_index,
            app.member_index,
            app.voice_index,
            app.composer,
            app.composer_cursor(),
            app.notice,
            app.editing,
            app.reply_to.is_some(),
            app.edit_target,
            app.overlay
                .as_ref()
                .map(|overlay| (overlay.kind, overlay.selected, overlay.query.clone())),
            app.thread_open,
            app.autocomplete.is_some(),
            app.voice.is_some(),
            app.sharing,
            app.mic_open,
        )
    }

    /// every key pressed in every state either does something or says why it cannot
    ///
    /// a key that changes nothing and says nothing is the worst kind of dead end: the
    /// screen looks like it took the key and then nothing happens. this walks the keys
    /// over the states the screen can be in and names every silent one.
    #[test]
    fn no_key_is_silent_in_any_state() {
        fn fresh() -> App {
            App::new(Theme::default())
        }
        fn in_a_channel() -> App {
            let mut app = main_app();
            app.focus = Pane::Messages;
            app
        }
        fn in_a_voice_channel() -> App {
            let mut app = main_app();
            if let Some(index) = app.snapshot.channels.iter().position(|row| row.is_voice) {
                app.channel_index = index;
            }
            app
        }
        fn in_a_forum() -> App {
            let mut app = main_app();
            if let Some(index) = app.snapshot.channels.iter().position(|row| row.is_forum) {
                app.channel_index = index;
            }
            app
        }
        fn in_a_forum_grid() -> App {
            let mut app = main_app();
            if let Some(index) = app.snapshot.channels.iter().position(|row| row.is_forum) {
                app.channel_index = index;
            }
            // the grid is what a forum shows with nothing open
            app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
            app.snapshot.messages.clear();
            app
        }
        fn composing() -> App {
            let mut app = main_app();
            app.focus = Pane::Messages;
            app.editing = true;
            app.composer = "one\ntwo\nthree".to_owned();
            // the cursor on the middle line of three, so moving it up or down is a real
            // move whichever way the key goes
            app.set_composer_cursor(5);
            app
        }
        fn in_a_thread() -> App {
            let mut app = main_app();
            app.focus = Pane::Messages;
            app.thread_open = Some(("900000000000000001".to_owned(), "the homelab box".to_owned()));
            app
        }
        fn on_a_member() -> App {
            let mut app = main_app();
            app.focus = Pane::Members;
            app
        }
        let states: [(&str, fn() -> App); 8] = [
            ("nothing loaded", fresh),
            ("a text channel", in_a_channel),
            ("a voice channel", in_a_voice_channel),
            ("a forum", in_a_forum),
            ("a forum grid", in_a_forum_grid),
            ("composing", composing),
            ("a thread open", in_a_thread),
            ("the member list", on_a_member),
        ];

        // every key the keymap offers, which is the set that promises to do something
        let mut keys: Vec<(String, KeyEvent)> = Vec::new();
        for binding in crate::keymap::Binding::ALL {
            // a key that belongs to one overlay is read only there, and none of the states
            // below is an overlay: this walk is about the keys that promise something
            // everywhere, and the scoped ones are walked by their own tests
            if !binding.scopes().is_empty() {
                continue;
            }
            for binding_key in crate::keymap::Keymap::defaults().keys(binding) {
                let mut modifiers = KeyModifiers::NONE;
                if binding_key.ctrl {
                    modifiers |= KeyModifiers::CONTROL;
                }
                if binding_key.alt {
                    modifiers |= KeyModifiers::ALT;
                }
                let event = KeyEvent::new(binding_key.code, modifiers);
                let label = format!("{} ({:?})", binding_key.label(), binding);
                keys.push((label, event));
            }
        }
        assert!(keys.len() > 40, "the keymap is worth walking: {} keys", keys.len());

        // three silences are on purpose: before sign in nothing but the login flow
        // means anything, esc with nothing open has nothing to cancel, and while
        // typing the keys that open a window stay off so a shortcut cannot throw away
        // what is being typed. the arrows are not on the list: they move the cursor
        // through the draft, and the state below has a middle line for them to move to
        let intentional = |state: &str, label: &str| {
            state == "nothing loaded"
                || label.starts_with("esc (Dismiss)")
                || (state == "composing"
                    && (label.contains("ctrl+")
                        || label.starts_with("tab ")
                        || label.starts_with("shift+tab ")))
        };

        let mut silent = Vec::new();
        for (state, make) in states {
            for (label, event) in &keys {
                if intentional(state, label) {
                    continue;
                }
                let mut app = make();
                let before = fingerprint(&app);
                let action = handle_key(&mut app, *event);
                if action == Action::None && fingerprint(&app) == before {
                    silent.push(format!("{state}: {label}"));
                }
            }
        }
        assert!(
            silent.is_empty(),
            "these keys did nothing and said nothing:\n{}",
            silent.join("\n")
        );
    }

    #[test]
    fn half_a_sentence_waits_for_the_channel_it_was_written_for() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        for ch in "half a thought".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // move to another channel the way the rail does: the key picks the row, and
        // the loop asks for that channel's history
        app.focus = Pane::Channels;
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.channel_index = 2;
        assert!(matches!(wanted_channel(&mut app), Action::SelectChannel(_)));
        assert_eq!(app.composer, "", "the new channel starts empty");
        assert_eq!(
            app.drafts.get("900000000000000001").map(String::as_str),
            Some("half a thought"),
            "the words were kept"
        );
        // and going back brings them back
        app.channel_index = 1;
        assert!(matches!(wanted_channel(&mut app), Action::SelectChannel(_)));
        assert_eq!(app.composer, "half a thought");
        assert!(app.drafts.is_empty(), "the draft moved into the box");
    }

    #[test]
    fn a_servers_own_emoji_are_offered_and_sent_by_their_id() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        for ch in ":cat".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let suggestions = app.autocomplete.as_ref().expect("the picker opened");
        assert!(
            suggestions.items.iter().any(|(label, insert)| label.contains("catjam")
                && insert == "<:catjam:1180000000000000009> "),
            "{:?}",
            suggestions.items
        );
        // and the reaction list offers the same emoji, sending the name:id form
        app.autocomplete = None;
        app.composer.clear();
        app.open_overlay(OverlayKind::Reactions);
        let rows = &app.overlay.as_ref().unwrap().items;
        assert!(
            rows.iter().any(|row| row.label.contains("catjam")
                && row.description.as_deref() == Some("catjam:1180000000000000009")),
            "{rows:?}"
        );
        let index = rows
            .iter()
            .position(|row| row.label.contains("catjam"))
            .expect("the custom emoji is in the list");
        app.overlay.as_mut().unwrap().selected = index;
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::React { emoji, .. } => assert_eq!(emoji, "catjam:1180000000000000009"),
            other => panic!("expected a reaction, got {other:?}"),
        }
    }

    #[test]
    fn the_cursor_types_where_it_sits_rather_than_at_the_end() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        for ch in "helo".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // the missing l is one step back and one letter
        handle_key(&mut app, key(KeyCode::Left));
        handle_key(&mut app, key(KeyCode::Char('l')));
        assert_eq!(app.composer, "hello");
        assert_eq!(app.composer_cursor(), 4, "the cursor is after the letter just typed");
    }

    #[test]
    fn backspace_deletes_behind_the_cursor_and_delete_deletes_under_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        app.composer = "helo".to_owned();
        // at the end, backspace takes the o
        handle_key(&mut app, key(KeyCode::Backspace));
        assert_eq!(app.composer, "hel");
        // from the start, delete takes the h and leaves the cursor where it was
        handle_key(&mut app, key(KeyCode::Home));
        handle_key(&mut app, key(KeyCode::Delete));
        assert_eq!(app.composer, "el");
        assert_eq!(app.composer_cursor(), 0);
        // end goes back to the end, where typing appends again
        handle_key(&mut app, key(KeyCode::End));
        handle_key(&mut app, key(KeyCode::Char('l')));
        assert_eq!(app.composer, "ell");
    }

    #[test]
    fn a_multiline_box_moves_the_cursor_across_its_lines() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        app.composer = "one\ntwo".to_owned();
        handle_key(&mut app, key(KeyCode::Home));
        assert_eq!(app.composer_cursor(), 0);
        for _ in 0..4 {
            handle_key(&mut app, key(KeyCode::Right));
        }
        assert_eq!(app.composer_cursor(), 4, "past the newline, at the start of line two");
        handle_key(&mut app, key(KeyCode::Char('X')));
        assert_eq!(app.composer, "one\nXtwo");
        // and backspace at the start of a line joins it to the one above
        handle_key(&mut app, key(KeyCode::Home));
        for _ in 0..4 {
            handle_key(&mut app, key(KeyCode::Right));
        }
        handle_key(&mut app, key(KeyCode::Backspace));
        assert_eq!(app.composer, "oneXtwo");
    }

    #[test]
    fn q_quits_from_the_client_but_types_in_the_composer() {
        let mut app = main_app();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::Quit);
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert_eq!(app.composer, "q");
    }

    #[test]
    fn the_server_that_was_open_last_is_opened_again_once() {
        let mut app = main_app();
        let wanted = app.snapshot.guilds.get(2).map(|row| row.id.clone()).expect("a server");
        app.settings.last_guild = Some(wanted.clone());
        app.guild_restored = false;
        app.guild_index = 0;
        app.restore_remembered_guild();
        assert_eq!(
            app.selected_guild().map(|row| row.id.clone()),
            Some(wanted),
            "the server that was open last is open again"
        );
        // asked once: coming back to the room does not drag the cursor back to it
        app.guild_index = 0;
        app.restore_remembered_guild();
        assert_eq!(app.guild_index, 0);
    }

    #[test]
    fn one_click_opening_is_a_setting_and_the_row_says_which_way_it_is() {
        let mut app = main_app();
        assert!(app.settings.one_click, "a click goes in until it is told not to");
        app.open_overlay(OverlayKind::Settings);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "one click opens"))
            .expect("the row");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = at;
        }
        let said = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items[at].description.clone())
            .unwrap_or_default();
        assert!(said.contains("a click goes in"), "{said}");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(!app.settings.one_click, "the row turned it off");
        let said = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().find(|item| item.label == "one click opens"))
            .and_then(|item| item.description.clone())
            .unwrap_or_default();
        assert!(said.contains("only picks it"), "{said}");
    }

    #[test]
    fn the_settings_are_grouped_and_no_heading_is_a_row() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let overlay = app.overlay.as_ref().expect("the settings are open");
        let names: Vec<&str> = overlay.groups.iter().map(|(_, name)| *name).collect();
        assert_eq!(
            names,
            ["you", "look", "messages", "sound and alerts", "keys", "about"],
            "{names:?}"
        );
        // a heading is drawn over a row rather than being one, so the keys open on a thing
        // that can be picked and no heading can ever be selected
        assert!(overlay.items[overlay.selected].key.is_some(), "{:?}", overlay.items[overlay.selected]);
        for (at, name) in &overlay.groups {
            assert!(*at < overlay.items.len(), "the heading for {name} sits on a row");
        }
        let frame = crate::dump_frame(&app, 200, 50);
        assert!(frame.contains("sound and alerts"), "{frame}");
    }

    #[test]
    fn a_list_opened_from_a_form_comes_back_to_the_form() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        app.open_overlay(OverlayKind::Colours);
        let open = |app: &App| app.overlay.as_ref().map(|overlay| overlay.kind);
        assert_eq!(open(&app), Some(OverlayKind::Colours));
        // escape puts the list away and leaves the form somebody was in, not the room
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(open(&app), Some(OverlayKind::Settings), "the settings come back");
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(open(&app), None);
    }

    #[test]
    fn esc_closes_an_overlay_and_nothing_else() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none());
        assert!(matches!(app.screen, Screen::Main));
    }

    #[test]
    fn a_remapped_key_does_what_the_file_says() {
        let mut app = main_app();
        // q quits until the file says something else
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::Quit);

        let (keymap, warnings) = crate::keymap::Keymap::from_toml("quit = [\"ctrl+q\"]\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        app.keymap = keymap;

        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        let ctrl_q = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_q), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::Quit);
    }

    #[test]
    fn the_key_list_shows_the_keys_that_actually_fire() {
        let mut app = main_app();
        let (keymap, _) = crate::keymap::Keymap::from_toml("compose = [\"c\"]\n");
        app.keymap = keymap;
        app.open_overlay(OverlayKind::Keymap);
        let rows = &app.overlay.as_ref().unwrap().items;
        assert!(
            rows.iter().any(|row| row.label == "c"
                && row.description.as_deref() == Some("any: type a message")),
            "{rows:?}"
        );
        // and the key it names is the key that starts typing
        app.close_overlay();
        handle_key(&mut app, key(KeyCode::Char('c')));
        assert!(app.editing);
    }

    #[test]
    fn settings_says_where_the_keys_live_and_how_to_reread_them() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let rows = &app.overlay.as_ref().unwrap().items;
        assert!(rows.iter().any(|row| row.label == "keys"), "{rows:?}");
        assert!(rows.iter().any(|row| row.label == "reload keys"), "{rows:?}");
        assert!(rows.iter().any(|row| row.label == "keymap problems"), "{rows:?}");
    }

    #[test]
    fn picking_reload_keys_reads_the_file_again() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let index = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "reload keys")
            .expect("the row is there");
        app.overlay.as_mut().unwrap().selected = index;
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            app.notice.as_deref().unwrap_or("").contains("keys reloaded"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn the_status_can_be_changed_from_the_settings_screen() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let index = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "status")
            .expect("the row is there");
        app.overlay.as_mut().unwrap().selected = index;
        handle_key(&mut app, key(KeyCode::Enter));

        // the list of statuses is up, and it says what each one means
        let overlay = app.overlay.as_ref().unwrap();
        assert_eq!(overlay.kind, OverlayKind::Choice);
        assert!(overlay.items.iter().any(|row| row.label == "invisible"), "{overlay:?}");
        assert!(
            overlay
                .items
                .iter()
                .any(|row| row.description.as_deref() == Some("away from the keyboard")),
            "{overlay:?}"
        );

        let idle = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "idle")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = idle;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SetPresence { status: "idle".to_owned(), activity: None }
        );
        assert_eq!(app.settings.status, "idle");
        assert!(app.notice.as_deref().unwrap_or("").contains("idle"), "{:?}", app.notice);
    }

    #[test]
    fn a_status_set_while_offline_says_it_waits_for_the_socket() {
        let dir = std::env::temp_dir().join(format!("janem-presence-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // saved, but the socket is not up yet, so the notice says it waits
        let mut app = main_app();
        app.config_path = Some(dir.join("config.toml"));
        app.snapshot.connection = crate::app::Connection::Connecting;
        app.choosing = Some(crate::app::Choice::Status);
        assert_eq!(app.apply_choice("idle").as_deref(), Some("idle"));
        assert!(
            app.notice.as_deref().unwrap_or("").contains("sent when janem reconnects"),
            "{:?}",
            app.notice
        );

        // connected, so it went out with the change
        app.snapshot.connection = crate::app::Connection::Ready;
        app.choosing = Some(crate::app::Choice::Status);
        app.apply_choice("dnd");
        assert!(
            app.notice.as_deref().unwrap_or("").contains("saved and sent"),
            "{:?}",
            app.notice
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_row_that_is_fetching_says_how_far_it_has_got() {
        use crate::app::{DownloadRow, DownloadState};
        let mut app = main_app();
        app.downloads.push(DownloadRow {
            name: "cron.log".to_owned(),
            state: DownloadState::Fetching { got: 3_400_000, total: Some(9_200_000) },
        });
        app.open_overlay(OverlayKind::Downloads);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("fetching  3.4 MB of 9.2 MB"), "{frame}");
        // and one whose server never said how big it is still says what has come
        app.downloads[0].state = DownloadState::Fetching { got: 512_000, total: None };
        // the list is drawn when it opens, so it is opened again on the row as it is now
        app.open_overlay(OverlayKind::Downloads);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("fetching  512 KB"), "{frame}");
        // and nothing claims a whole it was never told
        assert!(!frame.contains("512 KB of"), "{frame}");
    }

    #[test]
    fn a_channel_can_be_told_what_to_tell_you_about() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        // the rail starts on the dms, so the test walks it to a server first
        app.guild_index = app
            .snapshot
            .guilds
            .iter()
            .position(|row| row.id != "dm")
            .expect("a server on the rail");
        let channel = app.selected_channel().expect("a channel").id.clone();
        let server = app.selected_guild().filter(|row| row.id != "dm").expect("a server").id.clone();
        app.standings.insert(
            channel.parse().expect("an id"),
            janem_discord::Standing { level: Some(1), ..Default::default() },
        );
        // the list says which level holds now
        let rows = channel_news_rows(&app);
        let labels: Vec<String> = rows.iter().map(|(words, _)| words.clone()).collect();
        assert!(labels.contains(&"mentions only (now)".to_owned()), "{labels:?}");
        assert!(labels.contains(&"everything".to_owned()), "{labels:?}");
        // and picking one asks discord to change that channel, not the whole server
        let action = rows
            .iter()
            .find(|(words, _)| words == "everything")
            .map(|(_, action)| action.clone())
            .expect("a row");
        assert!(
            matches!(
                &action,
                Action::Chore(janem_discord::Chore::ChannelNews(guild, where_, 0))
                    if guild.0.to_string() == server && where_.0.to_string() == channel
            ),
            "{action:?}"
        );
    }

    #[test]
    fn a_row_marked_read_in_the_inbox_acks_that_message_and_puts_the_list_away() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Inbox);
        let row = app.overlay.as_ref().expect("the list is up").items[0].clone();
        let (channel, message) = row
            .description
            .clone()
            .expect("where it is")
            .split_once(':')
            .map(|(channel, message)| (channel.to_owned(), message.to_owned()))
            .expect("a channel and a message");
        // A is mark read, and in the inbox it is about the row under the cursor
        let acked = handle_key(&mut app, key(KeyCode::Char('A')));
        assert!(
            matches!(&acked, Action::Ack { channel: where_, message: far } if where_ == &channel && far == &message),
            "acked={acked:?}"
        );
        assert!(app.overlay.is_none(), "the list goes once the row is read");
    }

    #[test]
    fn a_pin_jumped_to_goes_back_to_the_list_it_came_from() {
        let mut app = main_app();
        let id = app.snapshot.messages[0].id.clone();
        app.snapshot.pins = vec![(id, "aarav: the box is back up".to_owned())];
        app.open_overlay(OverlayKind::Pins);
        let _ = handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.overlay.is_none(), "the list goes as the jump is made");
        assert_eq!(app.focus, Pane::Messages);
        // esc comes back to the pins rather than to the channel
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        let back = app.overlay.as_ref().expect("the pins are back");
        assert_eq!(back.kind, OverlayKind::Pins);
        // and esc again puts the list away rather than opening it over itself
        let _ = handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none(), "the second esc puts the list away");
    }

    #[test]
    fn a_fetch_that_fails_turns_its_row_from_fetching_to_failed() {
        let mut app = main_app();
        app.downloads = vec![
            crate::app::DownloadRow {
                name: "cron.log".to_owned(),
                state: crate::app::DownloadState::Fetching { got: 0, total: None },
            },
            crate::app::DownloadRow {
                name: "other.png".to_owned(),
                state: crate::app::DownloadState::Fetching { got: 0, total: None },
            },
        ];
        app.saving.push(("https://cdn/cron.log".to_owned(), "cron.log".to_owned()));

        // a failure for another message leaves both alone
        download_failed(&mut app, "https://cdn/other.png", "not this one");
        assert!(matches!(app.downloads[0].state, crate::app::DownloadState::Fetching { .. }));
        assert_eq!(app.saving.len(), 1);

        download_failed(&mut app, "https://cdn/cron.log", "the server said no");
        assert_eq!(
            app.downloads[0].state,
            crate::app::DownloadState::Failed("the server said no".to_owned())
        );
        assert!(matches!(app.downloads[1].state, crate::app::DownloadState::Fetching { .. }));
        assert!(app.saving.is_empty());
    }

    #[test]
    fn two_files_on_their_way_at_once_both_get_somewhere() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        for name in ["one.log", "two.log"] {
            app.downloads.push(crate::app::DownloadRow {
                name: name.to_owned(),
                state: crate::app::DownloadState::Fetching { got: 0, total: None },
            });
            app.saving.push((format!("https://cdn/{name}"), name.to_owned()));
        }
        // both are on the same message, and so is a picture that is only to be drawn. nothing is
        // where these say it is, so nothing is written to anybody's folder
        for name in ["shot.png", "one.log", "two.log"] {
            let came = janem_discord::ClientEvent::AttachmentReady {
                message_id: janem_discord::MessageId(5),
                url: format!("https://cdn/{name}"),
                path: format!("no/such/folder/{name}"),
            };
            sender.try_send(came).unwrap();
        }
        live.pump(&mut app);
        assert!(app.saving.is_empty());
        for row in &app.downloads {
            assert!(matches!(row.state, crate::app::DownloadState::Failed(_)), "{} is settled", row.name);
        }
        assert_eq!(live.media["5"], ["no/such/folder/shot.png"], "and the picture is a picture");
    }

    #[test]
    fn picking_a_download_that_landed_opens_it_and_one_that_did_not_only_says_so() {
        let mut app = main_app();
        app.downloads = vec![
            crate::app::DownloadRow {
                name: "cron.log".to_owned(),
                state: crate::app::DownloadState::Saved("/tmp/cron.log".to_owned()),
            },
            crate::app::DownloadRow {
                name: "notes.zip".to_owned(),
                state: crate::app::DownloadState::Failed("no room".to_owned()),
            },
        ];
        app.open_overlay(OverlayKind::Downloads);
        let saved = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "cron.log")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = saved;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::OpenUrl { url: "/tmp/cron.log".to_owned() }
        );

        app.open_overlay(OverlayKind::Downloads);
        let failed = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "notes.zip")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = failed;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(
            app.notice.as_deref().unwrap_or("").contains("no room"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn a_server_can_be_moved_into_a_folder_and_taken_out_again() {
        let mut app = main_app();
        // the cursor is on the server that is on its own
        app.guild_index = 3;
        app.folders = vec![
            crate::app::FolderRow {
                id: Some("1".to_owned()),
                name: Some("work".to_owned()),
                color: None,
                guilds: vec!["1".to_owned(), "2".to_owned()],
            },
            crate::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["3".to_owned()],
            },
            crate::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["4".to_owned()],
            },
        ];
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('O'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the places are listed");
        assert_eq!(overlay.kind, OverlayKind::MoveToFolder);
        assert_eq!(overlay.items[0].label, "no folder");
        // only a folder somebody made is a place to put a server in
        assert_eq!(overlay.items.len(), 2);

        app.overlay.as_mut().unwrap().selected = 1;
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetFolders { folders } => {
                // the folder it came out of was left empty, so it is gone
                assert_eq!(folders.len(), 2);
                assert_eq!(folders[0].name.as_deref(), Some("work"));
                assert_eq!(
                    folders[0].guilds,
                    vec!["1".to_owned(), "2".to_owned(), "3".to_owned()]
                );
                assert_eq!(folders[1].guilds, vec!["4".to_owned()]);
            }
            other => panic!("a move saves the list, got {other:?}"),
        }

        // and taking one out puts it back on its own at the end
        app.guild_index = 1;
        let _ = handle_key(&mut app, key(KeyCode::Char('O')));
        app.overlay.as_mut().unwrap().selected = 0;
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetFolders { folders } => {
                assert_eq!(folders.len(), 3);
                assert_eq!(folders[0].guilds, vec!["2".to_owned(), "3".to_owned()]);
                assert_eq!(folders[2].guilds, vec!["1".to_owned()]);
                assert_eq!(folders[2].id, None);
            }
            other => panic!("taking a server out saves the list, got {other:?}"),
        }
    }

    #[test]
    fn picking_the_folder_a_server_is_already_alone_in_leaves_it_there() {
        let mut app = main_app();
        app.guild_index = 1;
        app.folders = vec![
            crate::app::FolderRow {
                id: Some("1".to_owned()),
                name: Some("work".to_owned()),
                color: None,
                guilds: vec!["1".to_owned()],
            },
            crate::app::FolderRow { id: None, name: None, color: None, guilds: vec!["4".to_owned()] },
        ];
        let _ = handle_key(&mut app, key(KeyCode::Char('O')));
        app.overlay.as_mut().unwrap().selected = 1;
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetFolders { folders } => {
                // the server is still there, in the folder it was in, and the folder
                // did not fall over because it was emptied on the way
                assert_eq!(folders.len(), 2);
                assert_eq!(folders[0].name.as_deref(), Some("work"));
                assert_eq!(folders[0].guilds, vec!["1".to_owned()]);
            }
            other => panic!("a move saves the list, got {other:?}"),
        }
    }

    #[test]
    fn a_long_run_of_random_keys_never_leaves_the_app_broken() {
        // the keys a person actually presses, including the ones that open and close
        // things, in an order nobody would write down. a seed makes a failure replayable
        let mut app = main_app();
        let mut seed = 0x5eed_1234_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut keys: Vec<(KeyCode, KeyModifiers)> = Vec::new();
        for ch in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/?.,;:'+-=[]{}()<>*&^%$#@!~`|\\\"".chars() {
            keys.push((KeyCode::Char(ch), KeyModifiers::NONE));
        }
        keys.extend([
            (KeyCode::Char(' '), KeyModifiers::NONE),
            (KeyCode::Char('x'), KeyModifiers::CONTROL),
            (KeyCode::Char('f'), KeyModifiers::CONTROL),
            (KeyCode::Char('u'), KeyModifiers::CONTROL),
            (KeyCode::Char('k'), KeyModifiers::CONTROL),
            (KeyCode::Enter, KeyModifiers::NONE),
            (KeyCode::Esc, KeyModifiers::NONE),
            (KeyCode::Tab, KeyModifiers::NONE),
            (KeyCode::Backspace, KeyModifiers::NONE),
            (KeyCode::Up, KeyModifiers::NONE),
            (KeyCode::Down, KeyModifiers::NONE),
            (KeyCode::Left, KeyModifiers::NONE),
            (KeyCode::Right, KeyModifiers::NONE),
            (KeyCode::PageUp, KeyModifiers::NONE),
            (KeyCode::PageDown, KeyModifiers::NONE),
            (KeyCode::Home, KeyModifiers::NONE),
            (KeyCode::End, KeyModifiers::NONE),
            (KeyCode::BackTab, KeyModifiers::NONE),
            (KeyCode::Delete, KeyModifiers::NONE),
        ]);
        for step in 0..20000 {
            let at = (next() % keys.len() as u64) as usize;
            let (code, modifiers) = keys[at];
            let _ = handle_key(&mut app, KeyEvent::new(code, modifiers));
            let channels = app.snapshot.channels.len();
            assert!(
                channels == 0 || app.channel_index < channels,
                "step {step}: the channel cursor left the list at {code:?}"
            );
            let members = app.snapshot.members.len();
            assert!(
                members == 0 || app.member_index < members,
                "step {step}: the member cursor left the list at {code:?}"
            );
            if let Some(overlay) = &app.overlay {
                assert!(
                    overlay.items.is_empty() || overlay.selected < overlay.items.len(),
                    "step {step}: the popup cursor left its rows at {code:?}"
                );
            }
            assert!(
                app.composer.chars().count() < 100_000,
                "step {step}: the box ran away at {code:?}"
            );
            // and what comes out of the drawing is a frame, not a panic, at a size small
            // enough that every pane has to fight for its room
            if step % 250 == 0 {
                let narrow = crate::dump_frame(&app, 60, 18);
                assert!(!narrow.is_empty(), "step {step}: nothing came out of the drawing");
            }
        }
    }

    #[test]
    fn ctrl_x_then_c_copies_the_id_of_the_channel_being_read() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let id = app.reading_channel().expect("a channel is being read");
        let _ = handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('c'))), Action::None);
        let notice = app.notice.clone().unwrap_or_default();
        assert!(
            notice.contains("this channel's id") || notice.contains(&id),
            "the sentence names what was copied: {notice}"
        );
        assert!(app.chord.is_none(), "the prefix is spent");
    }

    #[test]
    fn ctrl_x_then_p_opens_your_own_card_from_anywhere() {
        let mut app = main_app();
        // the account is one of the server's members, which is what the card reads
        let me = app
            .snapshot
            .members
            .last()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.focus = Pane::Channels;
        let guild = app.selected_guild().map(|guild| guild.id.clone());
        let _ = handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('p'))),
            Action::OwnProfile { guild },
            "the chord asks for your own profile, the way enter on your own row does"
        );
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(
            labels.contains(&"change your bio".to_owned()),
            "the card that opened is your own: {labels:?}"
        );
        assert_eq!(app.focus, Pane::Members, "the keys are on the member you are");
        assert!(app.chord.is_none(), "the prefix is spent");
    }

    #[test]
    fn the_member_card_offers_the_user_id_on_the_clipboard() {
        let mut app = main_app();
        app.member_index = 0;
        let id = app.snapshot.members.first().map(|member| member.id.clone()).unwrap_or_default();
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"copy user id".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "copy user id").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        // the id is what goes to the clipboard, and the sentence says what went there
        let notice = app.notice.clone().unwrap_or_default();
        assert!(
            notice.contains("their user id") || notice.contains(&id),
            "the notice names what was copied: {notice}"
        );
    }

    #[test]
    fn your_own_card_can_change_your_bio_and_an_empty_answer_clears_it() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"change your bio".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "change your bio").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_bio, "the bio is being typed into the card");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "no prompt is opened for the bio"
        );
        assert_eq!(app.card_field.as_deref(), Some("change your bio"));
        // the field starts on the bio the account has, so it is cleared to type a new one
        let so_far = app.card_edit.clone().unwrap_or_default().chars().count();
        for _ in 0..so_far {
            let _ = handle_key(&mut app, key(KeyCode::Backspace));
        }
        for ch in "homelab".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditBio { bio: "homelab".to_owned() }
        );
        assert!(!app.editing_bio);
        assert!(app.card_edit.is_none() && app.card_field.is_none(), "and the field is done with");
        // and an empty field clears it, which is what discord does with a blank bio
        app.bio_in_place("homelab");
        for _ in 0.."homelab".len() {
            let _ = handle_key(&mut app, key(KeyCode::Backspace));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditBio { bio: String::new() }
        );
    }

    #[test]
    fn your_own_card_can_change_the_picture_on_it() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"change your picture".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "change your picture").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_avatar, "the prompt is open for the picture");
        // a file that does not open is said here, and nothing is sent
        for ch in "no-such-file.png".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        // the prompt stays open with the reason in its own line, so the path can be fixed there
        assert!(app.editing_avatar, "the picture prompt is still open");
        let why = app.overlay.as_ref().and_then(|overlay| overlay.hint.clone()).unwrap_or_default();
        assert!(why.contains("could not read that picture"), "{why:?}");
        // and a real picture goes as the data uri discord takes
        let dir = std::env::temp_dir().join(format!("janem-avatar-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("me.png");
        std::fs::write(&path, [1u8, 2, 3, 4]).expect("write");
        app.avatar_prompt();
        for ch in path.to_string_lossy().chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // the picture is looked at before it is sent, and the viewer's enter sends it
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.pending_avatar.is_some(), "the picture is up to be looked at");
        // the keys that are about a file do nothing while this is a question about a picture
        let saves = app.downloads.len();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('s'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::None);
        assert_eq!(app.downloads.len(), saves, "nothing was saved");
        assert!(app.pending_avatar.is_some(), "and it is still up to be sent");
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditAvatar { data_uri: "data:image/png;base64,AQIDBA==".to_owned() }
        );
        assert!(app.pending_avatar.is_none());
        // and esc leaves the one that is there alone
        app.avatar_prompt();
        for ch in path.to_string_lossy().chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.pending_avatar.is_some());
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert!(app.pending_avatar.is_none(), "nothing was sent");
        assert!(!matches!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Viewer)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn your_own_card_can_change_the_pronouns_on_it() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"change your pronouns".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "change your pronouns").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_pronouns, "the prompt is open for the pronouns");
        for ch in "he/him".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditPronouns { pronouns: "he/him".to_owned() }
        );
        assert!(!app.editing_pronouns);
        // and an empty answer clears them, which is what discord does with a blank one
        app.pronouns_prompt();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditPronouns { pronouns: String::new() }
        );
    }

    #[test]
    fn a_nickname_is_typed_into_the_card_and_esc_lets_go_of_it() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "nickname"))
            .expect("the nickname row is on your own card's server half");
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        let before = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items[at].description.clone())
            .unwrap_or_default();

        // enter on the row starts typing into it where it sits, and the card stays open
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.card_edit.is_some(), "the field is being typed into");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "no prompt is opened: the card is where the field is"
        );
        for ch in "xy".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(app.card_edit.as_deref(), Some(format!("{before}xy").as_str()));

        // esc puts the card back the way it was, and nothing is left set to answer later
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.card_edit.is_none(), "esc lets go of the field");
        assert!(!app.editing_nickname, "and nothing is left waiting for an answer");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "the card is still there to walk"
        );
    }

    #[test]
    fn your_own_card_can_change_your_nickname_in_this_server() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"nickname".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "nickname").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_nickname, "the field is being typed into");
        // the field is the row itself, not a box: the card is still up and the words so far
        // are in it, starting from the nickname this server has
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "no prompt is opened for the nickname"
        );
        assert!(app.card_edit.is_some(), "the row is being typed into");
        // the row starts on the nickname the fixture has, so it is cleared to type a new one
        let so_far = app.card_edit.clone().unwrap_or_default().chars().count();
        for _ in 0..so_far {
            let _ = handle_key(&mut app, key(KeyCode::Backspace));
        }
        for ch in "aarav".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Nickname { guild, nick: "aarav".to_owned() }
        );
        assert!(!app.editing_nickname);
        assert!(app.card_edit.is_none(), "and the field is done with");
        // an empty answer puts the name on the account back
        app.nickname_prompt();
        app.overlay.as_mut().unwrap().query.clear();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Nickname { guild: app.selected_guild().map(|row| row.id.clone()).unwrap_or_default(), nick: String::new() }
        );
    }

    #[test]
    fn a_refused_answer_stays_in_the_prompt_with_the_reason() {
        let mut app = main_app();
        let me = app.snapshot.members.first().map(|member| member.id.clone()).expect("a member");
        app.snapshot.me_id = me;
        // a name that is left empty is refused where it was typed, not at the bottom of the screen
        app.rename_self_prompt("aarav");
        if let Some(overlay) = &mut app.overlay {
            overlay.query.clear();
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.renaming_self, "the prompt is still open");
        let overlay = app.overlay.as_ref().expect("the prompt is open");
        assert_eq!(overlay.hint.as_deref(), Some("a name cannot be empty"));
        // and so is a picture path that does not open
        app.avatar_prompt();
        for ch in "C:/nowhere.png".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_avatar, "the picture prompt is still open");
        let overlay = app.overlay.as_ref().expect("the prompt is open");
        assert!(
            overlay.hint.as_deref().is_some_and(|why| why.contains("could not read that picture")),
            "{:?}",
            overlay.hint
        );
    }

    #[test]
    fn every_prompt_on_your_card_says_what_an_answer_looks_like() {
        let mut app = main_app();
        let check = |app: &App| {
            let overlay = app.overlay.as_ref().expect("the prompt is open");
            assert!(overlay.hint.is_some(), "{:?} says nothing about an answer", overlay.title);
        };
        let opens: [fn(&mut App); 5] = [
            App::bio_prompt,
            App::avatar_prompt,
            App::pronouns_prompt,
            App::nickname_prompt,
            App::guild_pronouns_prompt,
        ];
        for open in opens {
            open(&mut app);
            check(&app);
        }
        app.rename_self_prompt("aarav");
        check(&app);
    }

    #[test]
    fn a_nickname_goes_to_the_server_the_card_was_opened_in() {
        let mut app = main_app();
        let me = app.snapshot.members.first().map(|member| member.id.clone()).expect("a member");
        app.snapshot.me_id = me;
        let was = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        app.nickname_prompt();
        // the rail goes somewhere else before the answer is given
        let other = app
            .snapshot
            .guilds
            .iter()
            .position(|guild| guild.id != was)
            .expect("another server to go to");
        app.guild_index = other;
        // the box starts on the nickname the server has, so it is cleared to type a new one
        app.overlay.as_mut().unwrap().query.clear();
        for ch in "aarav".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Nickname { guild: was, nick: "aarav".to_owned() }
        );
    }

    #[test]
    fn the_server_pronouns_row_says_what_this_server_shows_and_nothing_else() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "pronouns"))
                .and_then(|item| item.description.clone())
        };
        // nothing has been asked for yet, so the row says what an empty answer does
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("empty clears them"));
        app.me_guild_pronouns = Some((guild.clone(), Some("they/them".to_owned())));
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("they/them"));
        // a server that shows none says so rather than showing an empty column
        app.me_guild_pronouns = Some((guild.clone(), None));
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("none set"));
        // and an answer for another server is not this one's to show
        app.me_guild_pronouns = Some(("9999".to_owned(), Some("she/her".to_owned())));
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("empty clears them"));
    }

    #[test]
    fn your_own_card_can_change_the_pronouns_this_server_shows() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"pronouns".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "pronouns").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_guild_pronouns, "the prompt is open for the guild pronouns");
        for ch in "she/her".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::GuildPronouns { guild: guild.clone(), pronouns: "she/her".to_owned() }
        );
        assert!(!app.editing_guild_pronouns);
        // an empty answer clears them here, and the account's own pronouns are untouched
        app.guild_pronouns_prompt();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::GuildPronouns { guild, pronouns: String::new() }
        );
    }

    #[test]
    fn your_own_card_can_change_the_name_discord_shows() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"change your name".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "change your name").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.renaming_self, "the name is being typed into the card");
        // the field is the row itself, and it starts on the name the card drew, so it is
        // cleared to type a new one
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "no prompt is opened for the name"
        );
        let so_far = app.card_edit.clone().unwrap_or_default().chars().count();
        assert!(so_far > 0, "the field starts on the name the account has");
        for _ in 0..so_far {
            let _ = handle_key(&mut app, key(KeyCode::Backspace));
        }
        for ch in "Aarav".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditDisplayName { name: "Aarav".to_owned() }
        );
        assert!(!app.renaming_self);
        assert!(app.card_edit.is_none() && app.card_field.is_none(), "and the field is done with");
    }

    #[test]
    fn ctrl_x_then_a_takes_the_last_file_off_the_message() {
        let mut app = main_app();
        app.editing = true;
        app.pending_files =
            vec!["C:\\pics\\one.png".to_owned(), "C:\\pics\\two.png".to_owned()];
        // the prefix does nothing on its own, and puts nothing in the box
        assert_eq!(
            handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)),
            Action::None
        );
        assert!(app.chord.is_some());
        assert!(app.composer.is_empty());
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('a'))), Action::None);
        assert!(app.chord.is_none());
        assert_eq!(app.pending_files, vec!["C:\\pics\\one.png".to_owned()]);
        assert!(app.composer.is_empty(), "the letter is the chord, not text");
        // a letter that runs nothing says so and takes nothing off
        let _ = handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('z'))), Action::None);
        assert_eq!(app.pending_files.len(), 1);
        assert!(app.composer.is_empty());
    }

    #[test]
    fn the_channel_list_can_be_narrowed_and_put_back() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let filter_key = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, filter_key), Action::None);
        assert!(app.filtering_channels);
        for ch in "help".chars() {
            let _ = handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.channel_filter.as_deref(), Some("help"));
        let narrowed = crate::dump_frame(&app, 100, 30);
        assert!(narrowed.contains("help"), "{narrowed}");
        // the heading it belongs to stays, so a text channel never reads as a direct message
        assert!(narrowed.contains("text channels"), "the heading stays:\n{narrowed}");
        assert!(!narrowed.contains("showcase"), "the rest is narrowed away:\n{narrowed}");
        assert!(!narrowed.contains("off-topic"), "the rest is narrowed away:\n{narrowed}");
        // and a section with nothing left in it takes its heading with it
        assert!(!narrowed.contains("voice"), "an empty section goes:\n{narrowed}");
        assert_eq!(app.snapshot.channels[app.channel_index].name, "help");

        // and an empty line puts the whole list back
        assert_eq!(handle_key(&mut app, filter_key), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.channel_filter, None);
        let whole = crate::dump_frame(&app, 100, 30);
        assert!(whole.contains("showcase"), "{whole}");
    }

    #[test]
    fn the_call_card_shows_what_each_person_is_set_to_and_changes_it() {
        let mut app = main_app();
        app.voice = Some(app.snapshot.channels[0].id.clone());
        app.voice_members = vec![
            crate::app::VoiceRow::new("7".into(), "sam".into(), false, false),
            crate::app::VoiceRow::new("8".into(), "kim".into(), true, false),
        ];
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('L'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the card is up");
        assert_eq!(overlay.kind, OverlayKind::CallAudio);
        assert_eq!(overlay.items.len(), 2);
        assert_eq!(overlay.items[0].label, "sam");
        assert_eq!(overlay.items[0].description.as_deref(), Some("100%"));

        // the person under the cursor is turned up, and the card says the new number
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('+'))),
            Action::PersonVolume { user_id: "7".to_owned(), louder: true }
        );
        assert_eq!(app.voice_members[0].gain, 110);
        assert_eq!(
            app.overlay.as_ref().unwrap().items[0].description.as_deref(),
            Some("110%")
        );
        // and down to nothing without wrapping round, leaving the next person alone
        for _ in 0..14 {
            let _ = handle_key(&mut app, key(KeyCode::Char('-')));
        }
        assert_eq!(app.voice_members[0].gain, 0);
        assert_eq!(app.voice_members[1].gain, 100, "the other person is untouched");
    }

    #[test]
    fn the_box_can_be_emptied_without_sending_anything() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        // typing, because that is when anybody wants the box emptied
        app.editing = true;
        app.composer = "half a thought".to_owned();
        app.composer_at = Some(3);
        let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_u), Action::None);
        assert!(app.composer.is_empty(), "the box is emptied");
        assert_eq!(app.composer_at, None, "and the cursor goes with the text");

        // with nothing in it there is nothing to empty, and it says so rather than
        // taking the key and doing nothing at all
        assert_eq!(handle_key(&mut app, ctrl_u), Action::None);
        assert_eq!(app.notice.as_deref(), Some("the box is already empty"));
    }

    #[test]
    fn a_notification_in_another_server_switches_to_that_server_first() {
        let mut app = main_app();
        let elsewhere = crate::app::OverlayItem {
            label: "agneya in #elsewhere: look here".to_owned(),
            key: Some(app.snapshot.guilds[1].id.clone()),
            description: Some("999:m9".to_owned()),
        };
        assert_eq!(pick_inbox(&mut app, Some(&elsewhere)), Action::None);
        // the server is switched now, and the channel waits for its own list: the
        // snapshot only ever holds the channels of the server being read
        assert_eq!(app.snapshot.guilds[app.guild_index].id, elsewhere.key.clone().unwrap());
        assert_eq!(app.pending_channel.as_deref(), Some("999"));
        assert_eq!(app.jump_to, Some(("999".to_owned(), "m9".to_owned())));

        // once that server's channels are here, the channel is taken up and the jump
        // lands on the message
        app.snapshot.channels = vec![crate::app::ChannelRow { closed: false,
            id: "999".to_owned(),
            name: "elsewhere".to_owned(),
            is_category: false,
            ..app.snapshot.channels[0].clone()
        }];
        app.snapshot.messages = vec![crate::app::MessageRow {
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            id: "m9".to_owned(),
            ..app.snapshot.messages[0].clone()
        }];
        app.settle_jump();
        assert_eq!(app.pending_channel, None);
        assert_eq!(app.channel_index, 0);
        assert_eq!(app.jump_to, None);
        assert_eq!(app.message_index, 0);
    }

    #[test]
    fn the_viewer_can_look_closer_and_goes_back_to_fitting() {
        let mut app = main_app();
        app.viewing = Some("/tmp/sample.png".to_owned());
        app.open_overlay(OverlayKind::Viewer);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('+'))), Action::None);
        assert_eq!(app.viewer_zoom, 1);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('+'))), Action::None);
        assert_eq!(app.viewer_zoom, 2);
        // there is a limit, so the picture does not shrink to a speck of itself
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('+'))), Action::None);
        assert_eq!(app.viewer_zoom, 2);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('-'))), Action::None);
        assert_eq!(app.viewer_zoom, 1);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('-'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('-'))), Action::None);
        assert_eq!(app.viewer_zoom, 0);
    }

    #[test]
    fn the_sharing_card_names_who_is_sharing_and_where() {
        let mut app = main_app();
        // nobody is sharing in the mock, so the card says so rather than drawing a blank
        app.snapshot.voice_rooms.clear();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('W'))), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Streams));
        let empty = crate::dump_frame(&app, 100, 30);
        assert!(empty.contains("nobody here is sharing"), "{empty}");
        app.close_overlay();

        // somebody sharing a screen is named with the room they are sharing it in
        app.voice = Some(app.snapshot.channels[0].id.clone());
        let room = app.snapshot.channels[0].name.clone();
        app.voice_members = vec![crate::app::VoiceRow {
            stream: true,
            ..crate::app::VoiceRow::new("7".into(), "zoetrope".into(), false, false)
        }];
        let _ = handle_key(&mut app, key(KeyCode::Char('W')));
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("zoetrope"), "{frame}");
        assert!(frame.contains("sharing a screen"), "{frame}");
        assert!(frame.contains(&room), "the room is named: {frame}");
    }

    #[test]
    fn leaving_a_server_is_asked_twice_and_muting_it_once() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        let pick = |app: &mut App, label: &str| {
            let overlay = app.overlay.as_mut().expect("the list is up");
            overlay.selected = overlay.items.iter().position(|item| item.label == label).expect("the row");
            handle_key(app, key(KeyCode::Enter))
        };
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        // the lengths are a step of their own now
        assert_eq!(pick(&mut app, "mute for"), Action::None);
        assert!(matches!(
            pick(&mut app, "1 hour"),
            Action::Chore(janem_discord::Chore::Mute { minutes: Some(60), channel: None, .. })
        ));
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        assert_eq!(pick(&mut app, "leave the server"), Action::None);
        // the question names the server, because "leave the server?" is the one people answer
        // without looking at
        let name = app.snapshot.guilds[1].name.clone();
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.clone()),
            Some(format!("leave the server {name}?")),
            "the question names the server being left"
        );
        assert_eq!(pick(&mut app, "no"), Action::None);
        assert!(app.overlay.is_none());
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        assert_eq!(pick(&mut app, "leave the server"), Action::None);
        assert_eq!(
            pick(&mut app, "yes, leave the server"),
            Action::Chore(janem_discord::Chore::LeaveGuild(janem_discord::GuildId(1)))
        );
    }

    #[test]
    fn the_folders_left_open_are_written_down_for_the_next_start() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-open-folders-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        app.config_path = Some(path.clone());
        let folders = || {
            vec![
                crate::app::FolderRow {
                    id: Some("1".to_owned()),
                    name: Some("work".to_owned()),
                    color: None,
                    guilds: vec!["1".to_owned()],
                },
                crate::app::FolderRow {
                    id: Some("2".to_owned()),
                    name: Some("play".to_owned()),
                    color: None,
                    guilds: vec!["2".to_owned()],
                },
            ]
        };
        app.folders = folders();
        // they all start shut, so opening one is the thing worth writing down
        app.closed_folders = vec!["1".to_owned(), "2".to_owned()];
        app.guild_index = 1;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('Z'))), Action::None);
        assert_eq!(app.closed_folders, vec!["2".to_owned()]);
        let written = janem_discord::Config::load(&path).expect("the config still loads");
        let open: Vec<String> = written
            .ui
            .get("open-folders")
            .and_then(|value| value.as_array())
            .map(|list| list.iter().filter_map(|v| Some(v.as_str()?.to_owned())).collect())
            .unwrap_or_default();
        assert_eq!(open, vec!["1".to_owned()], "the folder that is open is the one written down");
    }

    #[test]
    fn a_server_in_a_folder_offers_the_folders_and_the_row_opens_them() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        app.folders = vec![crate::app::FolderRow {
            id: Some("1".to_owned()),
            name: Some("work".to_owned()),
            color: None,
            guilds: vec![app.snapshot.guilds[1].id.clone()],
        }];
        let rows = chores(&app);
        assert!(rows.iter().any(|(words, _)| words == "folders"), "{:?}", rows.iter().map(|(w, _)| w).collect::<Vec<_>>());
        // and the row opens the folders rather than doing nothing
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        let overlay = app.overlay.as_mut().expect("the list is up");
        overlay.selected = overlay.items.iter().position(|item| item.label == "folders").expect("the row");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Folders));
    }

    #[test]
    fn a_list_opened_from_the_profile_comes_back_to_the_profile() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Profile);
        app.choose(crate::app::Choice::Status);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Choice));
        assert!(app.back_to.is_some(), "the card stays under the list");
        // escape puts the card back rather than leaving nothing on the screen
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Profile));
    }

    #[test]
    fn the_voice_key_leaves_the_call_it_is_already_in() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.voice = Some("900000000000000001".to_owned());
        match handle_key(&mut app, key(KeyCode::Char('v'))) {
            Action::JoinVoice { channel: None } => {}
            other => panic!("expected the call to be left, got {other:?}"),
        }
        assert!(app.voice.is_none(), "the call is left");
        assert_eq!(app.voice_state, "left voice");
    }

    #[test]
    fn a_forum_can_be_narrowed_to_a_tag_from_its_own_list() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = vec![("1".to_owned(), "art".to_owned()), ("2".to_owned(), "help".to_owned())];
        app.focus = Pane::Messages;
        let labels: Vec<String> = chores(&app).iter().map(|(words, _)| words.clone()).collect();
        assert!(labels.contains(&"tag: all (now)".to_owned()), "{labels:?}");
        assert!(labels.contains(&"tag: art".to_owned()), "{labels:?}");
        // picking a tag narrows the posts to it and puts the box away
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        let overlay = app.overlay.as_mut().expect("the list is up");
        overlay.selected = overlay.items.iter().position(|item| item.label == "tag: art").expect("the row");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.post_filter.as_deref(), Some("1"));
        assert!(app.overlay.is_none(), "the box goes once a tag is picked");
    }

    #[test]
    fn ctrl_c_puts_a_popup_away_before_it_puts_the_client_away() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let ctrl_c = || KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_c()), Action::None);
        assert!(app.overlay.is_none(), "the popup is what is closed first");
        // and with nothing over the screen it is the client that goes
        assert_eq!(handle_key(&mut app, ctrl_c()), Action::Quit);
    }

    #[test]
    fn tab_moves_between_the_two_answers_of_a_question() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        let pick = |app: &mut App, label: &str| {
            let overlay = app.overlay.as_mut().expect("the list is up");
            overlay.selected = overlay.items.iter().position(|item| item.label == label).expect("the row");
            handle_key(app, key(KeyCode::Enter))
        };
        let _ = handle_key(&mut app, key(KeyCode::Char('.')));
        assert_eq!(pick(&mut app, "leave the server"), Action::None);
        // the question is the list with two rows in it, not a box of its own
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("the question")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert_eq!(app.overlay.as_ref().expect("the question").selected, 0);
        // tab puts the keys on the other answer without a walk down the list
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.overlay.as_ref().expect("the question").selected, 1);
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Chore(janem_discord::Chore::LeaveGuild(janem_discord::GuildId(1)))
        );
    }

    #[test]
    fn a_folder_closes_over_the_servers_inside_it_and_opens_again() {
        let mut app = main_app();
        app.folders = vec![
            crate::app::FolderRow {
                id: Some("1".to_owned()),
                name: Some("work".to_owned()),
                color: None,
                guilds: vec!["1".to_owned(), "2".to_owned()],
            },
            crate::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["3".to_owned()],
            },
        ];
        // the cursor is on a server inside the folder, which starts out open
        app.guild_index = 1;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('Z'))), Action::None);
        assert_eq!(app.closed_folders, vec!["1".to_owned()]);
        // and the same key opens it again
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('Z'))), Action::None);
        assert!(app.closed_folders.is_empty());

        // a server in no folder has nothing to open, and says so rather than doing nothing
        app.guild_index = 3;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('Z'))), Action::None);
        assert!(app.closed_folders.is_empty());
        assert_eq!(app.notice.as_deref(), Some("this server is in no folder"));
    }

    #[test]
    fn enter_goes_in_and_escape_comes_back_the_same_way() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        let press = |app: &mut App, code: KeyCode| {
            handle_key(app, key(code));
            (app.focus, app.editing)
        };
        app.land();
        assert_eq!(press(&mut app, KeyCode::Enter), (Pane::Channels, false));
        assert_eq!(app.selected_channel().map(|row| row.name.as_str()), Some("general"));
        assert_eq!(press(&mut app, KeyCode::Enter), (Pane::Messages, true));
        assert!(app.overlay.is_none());
        // a letter is a letter there
        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.composer, "j");
        assert_eq!(press(&mut app, KeyCode::Esc), (Pane::Messages, false));
        assert_eq!(press(&mut app, KeyCode::Esc), (Pane::Channels, false));
        assert_eq!(press(&mut app, KeyCode::Esc), (Pane::Guilds, false));
        // a call is not walked into by accident: it takes two, and anything between them counts
        // as having thought better of it
        app.focus = Pane::Channels;
        app.channel_index = app.snapshot.channels.iter().position(|row| row.is_voice).unwrap();
        assert_eq!(press(&mut app, KeyCode::Enter), (Pane::Channels, false));
        assert_eq!((app.voice.is_none(), app.notice.as_deref()), (true, Some("the same again joins lounge")));
        press(&mut app, KeyCode::Char('j'));
        app.channel_index = app.snapshot.channels.iter().position(|row| row.is_voice).unwrap();
        press(&mut app, KeyCode::Enter);
        assert!(app.voice.is_none());
        press(&mut app, KeyCode::Enter);
        assert!(app.voice.is_some());
    }

    #[test]
    fn a_server_and_a_channel_open_on_what_is_newest_when_the_page_comes() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).unwrap();
        };
        let channels = |at: u64| json!([
            { "id": (at + 3).to_string(), "type": 2, "position": 0, "name": "talk" },
            { "id": (at + 1).to_string(), "type": 0, "position": 1, "name": "one" },
            { "id": (at + 2).to_string(), "type": 0, "position": 2, "name": "two" },
        ]);
        tell("GUILD_CREATE", json!({ "id": "5", "name": "a", "channels": channels(50) }));
        tell("GUILD_CREATE", json!({ "id": "6", "name": "b", "channels": channels(60) }));
        let (_events, receiver) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), receiver);
        let mut app = App::new(Theme::default());
        app.enter_main();
        live.pump(&mut app);
        app.guild_index = 1;
        live.pump(&mut app);
        assert_eq!(app.reading_channel().as_deref(), Some("51"), "not the call");
        app.channel_index = 1;
        live.pump(&mut app);
        app.guild_index = 2;
        live.pump(&mut app);
        assert_eq!(app.reading_channel().as_deref(), Some("61"), "a place in the other server's list");
        assert!(matches!(wanted_channel(&mut app), Action::SelectChannel(_)));
        for page in [[20, 21, 22], [10, 11, 12], [23, 24, 25]] {
            for id in page {
                tell("MESSAGE_CREATE", json!({ "id": id.to_string(), "channel_id": "61", "content": "x",
                    "timestamp": "2026-12-23T10:00:00+00:00", "author": { "id": "9", "username": "x" } }));
            }
            live.dirty = true;
            live.pump(&mut app);
            assert_eq!(app.message_index + 1, app.snapshot.messages.len());
        }
        // somebody who scrolled up stays where they are
        app.message_index = 2;
        tell("MESSAGE_CREATE", json!({ "id": "26", "channel_id": "61", "content": "x",
            "timestamp": "2026-12-23T10:00:00+00:00", "author": { "id": "9", "username": "x" } }));
        live.dirty = true;
        live.pump(&mut app);
        assert_eq!(app.message_index, 2);
    }

    #[test]
    fn a_picture_whose_address_has_run_out_waits_for_a_new_one() {
        let mut app = main_app();
        let at = app.snapshot.messages.iter().position(|row| row.attachment_is_image).unwrap();
        app.visible_messages.replace(vec![at]);
        app.requested_media.clear();
        app.now = 1_000_000;
        let base = "https://cdn.discordapp.com/attachments/1/2/a.png?ex=";
        app.snapshot.messages[at].attachment_urls = vec!["https://cdn.discordapp.com/x/notes.zip".into(), format!("{base}{:x}&is=1", 999_999)];
        assert_eq!(wanted_attachment(&mut app), Action::None);
        app.snapshot.messages[at].attachment_urls[1] = format!("{base}{:x}&is=1", 1_000_001);
        assert!(matches!(wanted_attachment(&mut app), Action::FetchAttachment { url, .. } if url.contains("a.png")));
    }

    #[test]
    fn the_keys_walk_the_servers_in_the_order_they_are_drawn() {
        let mut app = main_app();
        let folder = |id: Option<&str>, inside: &[&str]| crate::app::FolderRow {
            id: id.map(str::to_owned),
            name: id.map(|_| "work".to_owned()),
            color: None,
            guilds: inside.iter().map(|id| (*id).to_owned()).collect(),
        };
        // nothing like the order the servers came in, and one the folders do not mention
        let ids: Vec<String> = app.snapshot.guilds.iter().map(|row| row.id.clone()).collect();
        assert_eq!((ids[0].as_str(), ids.len()), ("dm", 5), "the made up servers changed");
        app.folders = vec![folder(None, &[&ids[4]]), folder(Some("9"), &[&ids[3], &ids[1]])];
        app.focus = Pane::Guilds;
        app.guild_index = 0;
        let walk = |app: &mut App, press: char, times: usize| -> Vec<usize> {
            (0..times)
                .map(|_| {
                    handle_key(app, key(KeyCode::Char(press)));
                    app.guild_index
                })
                .collect()
        };
        assert_eq!(walk(&mut app, 'j', 5), [4, 3, 1, 2, 2]);
        assert_eq!(walk(&mut app, 'k', 5), [1, 3, 4, 0, 0]);
        // every step is one row down the screen
        let _ = crate::dump_frame(&app, 140, 40);
        let rows = app.guild_rows.borrow().clone();
        let tops: Vec<u16> = [0, 4, 3, 1, 2].iter().map(|at| rows[*at].expect("a row").0).collect();
        assert!(tops.is_sorted_by(|above, below| above < below), "{tops:?}");
        // a closed folder is one row, and enter opens it
        app.closed_folders = vec!["9".to_owned()];
        assert_eq!(walk(&mut app, 'j', 3), [4, 3, 2]);
        assert_eq!(walk(&mut app, 'k', 1), [3]);
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.closed_folders.is_empty() && app.overlay.is_none());
    }

    #[test]
    fn a_folder_can_be_named_and_the_whole_list_goes_back() {
        let mut app = main_app();
        app.folders = vec![
            crate::app::FolderRow {
                id: Some("1".to_owned()),
                name: Some("work".to_owned()),
                color: None,
                guilds: vec!["1".to_owned(), "2".to_owned()],
            },
            crate::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["3".to_owned()],
            },
        ];
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('N'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the folder list is open");
        assert_eq!(overlay.kind, OverlayKind::Folders);
        assert_eq!(overlay.items[0].label, "work");
        assert_eq!(overlay.items[0].description.as_deref(), Some("2 servers"));

        // naming the folder asks for a name, then sends the whole list back
        app.overlay.as_mut().unwrap().selected = 0;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Prompt)
        );
        assert_eq!(app.overlay.as_ref().unwrap().query, "work");
        app.overlay.as_mut().unwrap().query = "office".to_owned();
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetFolders { folders } => {
                assert_eq!(folders.len(), 2);
                assert_eq!(folders[0].name.as_deref(), Some("office"));
                assert_eq!(folders[0].id.as_deref(), Some("1"));
            }
            other => panic!("naming a folder saves the list, got {other:?}"),
        }
        assert_eq!(app.folders[0].name.as_deref(), Some("office"));
    }

    #[test]
    fn a_server_on_its_own_becomes_a_folder_when_it_is_named() {
        let mut app = main_app();
        app.folders = vec![
            crate::app::FolderRow {
                id: Some("4".to_owned()),
                name: Some("work".to_owned()),
                color: None,
                guilds: vec!["1".to_owned(), "2".to_owned()],
            },
            crate::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec!["3".to_owned()],
            },
        ];
        let _ = handle_key(&mut app, key(KeyCode::Char('N')));
        app.overlay.as_mut().unwrap().selected = 1;
        let _ = handle_key(&mut app, key(KeyCode::Enter));
        app.overlay.as_mut().unwrap().query = "friends".to_owned();
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetFolders { folders } => {
                // the new folder takes the next number, which is one past the highest
                assert_eq!(folders[1].name.as_deref(), Some("friends"));
                assert_eq!(folders[1].id.as_deref(), Some("5"));
                assert_eq!(folders[1].guilds, vec!["3".to_owned()]);
            }
            other => panic!("naming a lone server saves the list, got {other:?}"),
        }
    }

    #[test]
    fn the_rail_folders_keep_their_order_and_their_servers() {
        let folders = vec![
            janem_discord::GuildFolder {
                id: Some(7),
                name: Some("work".to_owned()),
                color: Some(3_447_003),
                guild_ids: vec!["10".to_owned(), "11".to_owned()],
            },
            janem_discord::GuildFolder::single("12"),
        ];
        let rows = folder_rows(&folders);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id.as_deref(), Some("7"));
        assert_eq!(rows[0].name.as_deref(), Some("work"));
        assert_eq!(rows[0].color, Some(3_447_003));
        assert_eq!(rows[0].guilds, vec!["10".to_owned(), "11".to_owned()]);
        // a server on its own is a row with no id and one server in it, which is how the
        // rail tells it from a folder somebody made
        assert_eq!(rows[1].id, None);
        assert_eq!(rows[1].name, None);
        assert_eq!(rows[1].guilds, vec!["12".to_owned()]);
    }

    #[test]
    fn a_file_held_in_the_composer_is_the_one_the_viewer_opens() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].medias = vec!["/tmp/from-the-message.png".to_owned()];
        app.pending_files = vec!["/tmp/held-picture.png".to_owned()];

        // what is about to be sent wins over what is on screen
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('V'))), Action::None);
        assert_eq!(app.viewing.as_deref(), Some("/tmp/held-picture.png"));
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.as_deref()),
            Some("held-picture.png")
        );

        // with nothing held it falls back to the picture on the message
        app.pending_files.clear();
        app.close_overlay();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('V'))), Action::None);
        assert_eq!(app.viewing.as_deref(), Some("/tmp/from-the-message.png"));
    }

    #[test]
    fn the_viewer_draws_the_picture_under_the_cursor_and_says_when_there_is_none() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].medias = vec!["/tmp/sample.png".to_owned()];

        assert_eq!(handle_key(&mut app, key(KeyCode::Char('V'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the viewer is open");
        assert_eq!(overlay.kind, OverlayKind::Viewer);
        assert_eq!(app.viewing.as_deref(), Some("/tmp/sample.png"));
        assert_eq!(overlay.title.as_deref(), Some("sample.png"));

        // a message with no picture says so rather than opening on a blank pane
        app.snapshot.messages[0].medias.clear();
        app.close_overlay();
        app.viewing = None;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('V'))), Action::None);
        assert!(app.overlay.is_none());
        assert!(
            app.notice.as_deref().unwrap_or("").contains("no picture"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn the_download_list_says_where_each_file_got_to() {
        let mut app = main_app();
        app.downloads = vec![
            crate::app::DownloadRow {
                name: "cron.log".to_owned(),
                state: crate::app::DownloadState::Saved("/tmp/cron.log".to_owned()),
            },
            crate::app::DownloadRow {
                name: "sample.png".to_owned(),
                state: crate::app::DownloadState::Fetching { got: 0, total: None },
            },
            crate::app::DownloadRow {
                name: "notes.zip".to_owned(),
                state: crate::app::DownloadState::Failed("no room on the disk".to_owned()),
            },
        ];
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('D'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the download list is open");
        assert_eq!(overlay.kind, OverlayKind::Downloads);
        // the newest fetch is at the top, because that is the one being waited on
        assert_eq!(overlay.items[0].label, "notes.zip");
        assert_eq!(overlay.items[2].label, "cron.log");
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("cron.log"), "{frame}");
        assert!(frame.contains("fetching"), "{frame}");
        assert!(frame.contains("failed"), "{frame}");
        assert!(frame.contains("no room on the disk"), "{frame}");
    }

    #[test]
    fn a_download_that_lands_is_recorded_where_it_went_and_one_that_cannot_is_not() {
        let folder = std::env::temp_dir().join(format!("janem-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        // the file comes from a cache folder and lands in the save folder, the way a
        // download does, rather than being copied onto itself
        let cache = folder.join("cache");
        std::fs::create_dir_all(&cache).expect("a cache folder");
        let source = cache.join("cron.log");
        std::fs::write(&source, b"0 4 * * * /opt/backup.sh").expect("a file");

        let (state, said) = save_downloaded_into(source.to_str().unwrap(), "cron.log", &folder);
        assert_eq!(
            state,
            crate::app::DownloadState::Saved(folder.join("cron.log").display().to_string())
        );
        assert!(said.contains("saved cron.log"), "{said}");

        // a file that is not there cannot be copied, and the row says so rather than
        // sitting on fetching for ever
        let (state, said) = save_downloaded_into("/nowhere/missing.bin", "missing.bin", &folder);
        assert!(matches!(state, crate::app::DownloadState::Failed(_)), "{state:?}");
        assert!(said.contains("could not be copied"), "{said}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_thread_menu_renames_the_thread_that_is_open() {
        let mut app = main_app();
        app.thread_open = Some(("c6".to_owned(), "900000000000000001".to_owned()));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('E'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the thread menu is open");
        assert_eq!(overlay.kind, OverlayKind::ThreadEdit);

        // rename asks for a name, starting from the one the thread already carries
        let rename = overlay
            .items
            .iter()
            .position(|row| row.label == "rename")
            .expect("the menu offers rename");
        app.overlay.as_mut().unwrap().selected = rename;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let prompt = app.overlay.as_ref().expect("the prompt is open");
        assert_eq!(prompt.kind, OverlayKind::Prompt);
        assert_eq!(app.renaming_thread.as_deref(), Some("c6"));

        // what is typed becomes the name, sent at the thread that was open
        app.overlay.as_mut().unwrap().query = "the homelab box, renamed".to_owned();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditThread {
                channel: "c6".to_owned(),
                name: Some("the homelab box, renamed".to_owned()),
                archived: None,
            }
        );
    }

    /// open a box, put it away with esc, then answer the status prompt: the answer has to
    /// become the status rather than the box that was left
    fn answered_after_esc(mut app: crate::app::App, open: fn(&mut crate::app::App)) -> Action {
        open(&mut app);
        let _ = handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none(), "esc puts the box away");
        app.open_overlay(OverlayKind::Prompt);
        app.overlay.as_mut().unwrap().query = "building".to_owned();
        handle_key(&mut app, key(KeyCode::Enter))
    }

    /// the status an answer became, or a panic saying what it became instead
    fn became_status(action: Action) -> String {
        match action {
            Action::SetPresence { activity, .. } => activity.unwrap_or_default(),
            other => panic!("a plain prompt sets the status, got {other:?}"),
        }
    }

    #[test]
    fn a_bio_prompt_left_with_esc_does_not_write_a_bio_later() {
        let action = answered_after_esc(main_app(), crate::app::App::bio_prompt);
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_picture_prompt_left_with_esc_does_not_send_a_picture_later() {
        let action = answered_after_esc(main_app(), crate::app::App::avatar_prompt);
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_pronouns_prompt_left_with_esc_does_not_change_pronouns_later() {
        let action = answered_after_esc(main_app(), crate::app::App::pronouns_prompt);
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_nickname_prompt_left_with_esc_does_not_set_a_nickname_later() {
        let action = answered_after_esc(main_app(), crate::app::App::nickname_prompt);
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_server_pronouns_prompt_left_with_esc_does_not_change_them_later() {
        let action = answered_after_esc(main_app(), crate::app::App::guild_pronouns_prompt);
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_name_prompt_left_with_esc_does_not_change_the_name_later() {
        let action = answered_after_esc(main_app(), |app| app.rename_self_prompt("aarav"));
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_channel_filter_left_with_esc_does_not_eat_the_next_answer() {
        let action = answered_after_esc(main_app(), |app| {
            app.filtering_channels = true;
            app.open_overlay(OverlayKind::Prompt);
        });
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn a_folder_name_left_with_esc_does_not_eat_the_next_answer() {
        let action = answered_after_esc(main_app(), |app| {
            app.naming_folder = Some(0);
            app.open_overlay(OverlayKind::Prompt);
        });
        assert_eq!(became_status(action), "building");
    }

    #[test]
    fn the_sign_out_row_asks_again_after_the_card_was_left() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let press = |app: &mut crate::app::App| {
            app.open_overlay(OverlayKind::Profile);
            let at = app
                .overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().position(|item| item.label == "sign out"))
                .expect("the card offers signing out");
            app.overlay.as_mut().unwrap().selected = at;
            handle_key(app, key(KeyCode::Enter))
        };
        assert_eq!(press(&mut app), Action::None, "the first press only asks");
        assert!(app.confirm_signout);
        let _ = handle_key(&mut app, key(KeyCode::Esc));
        assert!(!app.confirm_signout, "the question goes with the card");
        assert_eq!(press(&mut app), Action::None, "so the next press asks again");
    }

    #[test]
    fn a_bio_longer_than_discord_takes_comes_back_with_the_count() {
        let mut app = main_app();
        app.bio_prompt();
        app.overlay.as_mut().unwrap().query = "a".repeat(240);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None, "nothing is sent");
        assert!(app.editing_bio, "the prompt is still open for the bio");
        let overlay = app.overlay.as_ref().expect("the prompt is still up");
        assert_eq!(overlay.kind, OverlayKind::Prompt);
        assert_eq!(overlay.query.chars().count(), 240, "what was typed is still there");
        assert_eq!(overlay.hint.as_deref(), Some("that is 240 characters and discord takes 190"));
        // and 190 exactly goes, whole
        app.overlay.as_mut().unwrap().query = "b".repeat(190);
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditBio { bio: "b".repeat(190) }
        );
    }

    #[test]
    fn pronouns_longer_than_discord_takes_come_back_with_the_count() {
        let mut app = main_app();
        app.pronouns_prompt();
        app.overlay.as_mut().unwrap().query = "p".repeat(41);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_pronouns, "the prompt is still open for the pronouns");
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.hint.clone()),
            Some("that is 41 characters and discord takes 40".to_owned())
        );
    }

    #[test]
    fn a_nickname_longer_than_discord_takes_comes_back_with_the_count() {
        let mut app = main_app();
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        app.nickname_prompt();
        app.overlay.as_mut().unwrap().query = "n".repeat(33);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_nickname, "the prompt is still open for the nickname");
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.hint.clone()),
            Some("that is 33 characters and discord takes 32".to_owned())
        );
        // and the shorter answer still goes to the server the prompt was opened in
        app.overlay.as_mut().unwrap().query = "aarav".to_owned();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Nickname { guild, nick: "aarav".to_owned() }
        );
    }

    #[test]
    fn the_server_pronouns_longer_than_discord_takes_come_back_with_the_count() {
        let mut app = main_app();
        app.guild_pronouns_prompt();
        app.overlay.as_mut().unwrap().query = "t".repeat(41);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_guild_pronouns, "the prompt is still open for them");
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.hint.clone()),
            Some("that is 41 characters and discord takes 40".to_owned())
        );
    }

    #[test]
    fn a_name_longer_than_discord_takes_comes_back_with_the_count() {
        let mut app = main_app();
        app.rename_self_prompt("aarav");
        app.overlay.as_mut().unwrap().query = "A".repeat(33);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.renaming_self, "the prompt is still open for the name");
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.hint.clone()),
            Some("that is 33 characters and discord takes 32".to_owned())
        );
    }

    #[test]
    fn the_card_says_what_this_server_calls_you() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "nickname"))
                .and_then(|item| item.description.clone())
        };
        // the fixture account has a nickname, so it is taken off for the first half
        app.snapshot.members[0].nick = None;
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("the name on your account"), "with no nickname the row says so");
        // and with one it says what it is, because that is the thing the row changes
        app.snapshot.members[0].nick = Some("captain".to_owned());
        // the fields this server keeps are the other half of your own card
        app.card_here = true;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("captain"));
    }

    #[test]
    fn the_card_says_which_handle_the_account_has() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.snapshot.members[0].name = "aarav".to_owned();
        app.snapshot.members[0].username = "aarav_s".to_owned();
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"@aarav_s".to_owned()), "the card shows the handle: {labels:?}");
        // and a card whose name and handle are the same does not say it twice
        app.snapshot.members[0].username = "aarav".to_owned();
        app.open_overlay(OverlayKind::Profile);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(!labels.contains(&"@aarav".to_owned()), "said once is enough: {labels:?}");
    }

    #[test]
    fn the_card_says_whether_there_is_a_picture_on_it() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "change your picture"))
                .and_then(|item| item.description.clone())
        };
        app.snapshot.members[0].avatar = None;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("no picture"));
        // and one with a picture says so
        app.snapshot.members[0].avatar = Some("a1b2c3".to_owned());
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("a picture is set"));
    }

    #[test]
    fn the_card_says_what_your_name_is_now() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.snapshot.members[0].name = "aarav".to_owned();
        app.open_overlay(OverlayKind::Profile);
        let said = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().find(|item| item.label == "change your name"))
            .and_then(|item| item.description.clone());
        assert_eq!(said.as_deref(), Some("aarav"), "the row shows the name it would change");
    }

    #[test]
    fn the_card_says_what_the_bio_is() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "change your bio"))
                .and_then(|item| item.description.clone())
        };
        app.me_bio = None;
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("no bio"));
        // the first line is what there is room for, and an empty bio is no bio
        app.me_bio = Some("the homelab box, mostly\na second line".to_owned());
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("the homelab box, mostly \u{00b7} a second line"));
        app.me_bio = Some("   ".to_owned());
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("no bio"));
    }

    #[test]
    fn the_pronouns_row_says_what_they_are_and_none_when_they_are_not() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "change your pronouns"))
                .and_then(|item| item.description.clone())
        };
        // nothing has been asked for yet, so nothing is known and the row says so
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("none set"));
        app.me_pronouns = Some("he/him".to_owned());
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("he/him"));
        // an empty answer to the prompt clears them, and a cleared profile has none
        app.me_pronouns = Some("   ".to_owned());
        app.open_overlay(OverlayKind::Profile);
        assert_eq!(said(&app).as_deref(), Some("none set"));
    }

    #[test]
    fn the_prompts_for_your_name_and_your_nickname_start_on_what_they_are() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.snapshot.members[0].name = "aarav".to_owned();
        app.snapshot.members[0].nick = Some("captain".to_owned());
        app.rename_self_prompt("aarav");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.query.clone()).as_deref(),
            Some("aarav"),
            "the name box starts on the name"
        );
        app.nickname_prompt();
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.query.clone()).as_deref(),
            Some("captain"),
            "the nickname box starts on the nickname"
        );
        // and with no nickname there is nothing to start on
        app.snapshot.members[0].nick = None;
        app.nickname_prompt();
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.query.clone()).as_deref(), Some(""));
    }

    /// the card as a frame, at the two sizes a card is checked at, so the words on it can be
    /// read rather than only asserted
    #[test]
    fn the_pronouns_prompts_start_on_what_they_change() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server to be open");
        let boxed = |app: &App| app.overlay.as_ref().map(|overlay| overlay.query.clone());
        app.me_pronouns = Some("he/him".to_owned());
        app.pronouns_prompt();
        assert_eq!(boxed(&app).as_deref(), Some("he/him"), "the box starts on the pronouns");
        // and the box on screen is the one that says so
        let frame = crate::dump_frame(&app, 80, 24);
        eprintln!("---- pronouns prompt 80x24 ----\n{frame}");
        assert!(frame.contains("he/him"), "{frame}");
        // nothing known yet, so there is nothing to start on and an empty answer still clears
        app.me_pronouns = None;
        app.pronouns_prompt();
        assert_eq!(boxed(&app).as_deref(), Some(""));
        // a server's box starts on what that server shows, and only when it was the one that
        // answered: another server's pronouns are not this one's
        app.me_guild_pronouns = Some((guild.clone(), Some("they/them".to_owned())));
        app.guild_pronouns_prompt();
        assert_eq!(boxed(&app).as_deref(), Some("they/them"), "the server box starts on its own");
        app.me_guild_pronouns = Some(("9999".to_owned(), Some("she/her".to_owned())));
        app.guild_pronouns_prompt();
        assert_eq!(boxed(&app).as_deref(), Some(""));
    }

    #[test]
    fn the_card_at_both_sizes_says_what_the_bio_and_the_nickname_are() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.snapshot.members[0].nick = Some("captain".to_owned());
        app.me_bio = Some("the homelab box, mostly\na second line nobody sees".to_owned());
        app.me_pronouns = Some("he/him".to_owned());
        app.open_overlay(OverlayKind::Profile);
        // the two sizes a card is checked at, then the two a narrow window gives it, where
        // the value under a label and the rows below it have to still fit
        for (width, height) in [(80u16, 24u16), (140, 40), (60, 18), (40, 12)] {
            // the account's own half: the bio and the pronouns
            app.card_here = false;
            app.open_overlay(OverlayKind::Profile);
            let frame = crate::dump_frame(&app, width, height);
            eprintln!("---- {width}x{height} ----\n{frame}");
            if width >= 80 {
                assert!(frame.contains("the homelab box"), "{width}x{height}:\n{frame}");
                assert!(frame.contains("he/him"), "{width}x{height}:\n{frame}");
            }
            // and this server's half: the nickname, which is not the account's
            app.card_here = true;
            app.open_overlay(OverlayKind::Profile);
            let frame = crate::dump_frame(&app, width, height);
            eprintln!("---- {width}x{height}, this server ----\n{frame}");
            if width >= 80 {
                assert!(frame.contains("captain"), "{width}x{height}, this server:\n{frame}");
            }
        }
    }

    #[test]
    fn a_prompt_closed_without_an_answer_does_not_rename_a_thread_later() {
        let mut app = main_app();
        app.thread_open = Some(("c6".to_owned(), "900000000000000001".to_owned()));
        let _ = handle_key(&mut app, key(KeyCode::Char('E')));
        let rename = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "rename")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = rename;
        let _ = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.renaming_thread.as_deref(), Some("c6"));

        // esc closes the prompt with no name given
        let _ = handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none());

        // so the next prompt is the status prompt it says it is
        app.open_overlay(OverlayKind::Prompt);
        app.overlay.as_mut().unwrap().query = "building".to_owned();
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SetPresence { activity, .. } => {
                assert_eq!(activity.as_deref(), Some("building"))
            }
            other => panic!("a plain prompt sets the status, got {other:?}"),
        }
    }

    #[test]
    fn archiving_from_the_thread_menu_says_which_thread() {
        let mut app = main_app();
        app.thread_open = Some(("c6".to_owned(), "900000000000000001".to_owned()));
        let _ = handle_key(&mut app, key(KeyCode::Char('E')));
        let archive = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "archive")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = archive;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::EditThread { channel: "c6".to_owned(), name: None, archived: Some(true) }
        );
    }

    #[test]
    fn the_cache_size_is_written_to_the_config_and_says_when_it_applies() {
        let mut app = main_app();
        // a real file, so the save path is the one that runs on his laptop
        let dir = std::env::temp_dir().join(format!("janem-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.config_path = Some(dir.join("config.toml"));
        app.open_overlay(OverlayKind::Settings);
        let index = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "messages kept")
            .expect("the row is there");
        app.overlay.as_mut().unwrap().selected = index;
        handle_key(&mut app, key(KeyCode::Enter));

        let five_hundred = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "500")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = five_hundred;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.settings.messages_per_channel, 500);
        assert!(
            app.notice.as_deref().unwrap_or("").contains("next start"),
            "{:?}",
            app.notice
        );
        // and the next start would read it back
        let written = janem_discord::Config::load(&dir.join("config.toml")).unwrap();
        assert_eq!(written.messages_per_channel, 500);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_custom_status_is_typed_and_saved() {
        let mut app = main_app();
        let dir = std::env::temp_dir().join(format!("janem-activity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.config_path = Some(dir.join("config.toml"));

        app.open_overlay(OverlayKind::Settings);
        let index = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "custom status")
            .expect("the row is there");
        app.overlay.as_mut().unwrap().selected = index;
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.overlay.as_ref().unwrap().kind, OverlayKind::Prompt);

        for ch in "shipping janem".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SetPresence {
                status: "online".to_owned(),
                activity: Some("shipping janem".to_owned()),
            }
        );
        // and it is on disk for the next start
        let written = janem_discord::Config::load(&dir.join("config.toml")).unwrap();
        assert_eq!(written.presence.activity.as_deref(), Some("shipping janem"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_custom_status_clears_it() {
        let mut app = main_app();
        app.settings.activity = Some("shipping janem".to_owned());
        app.open_overlay(OverlayKind::Settings);
        let index = app
            .overlay
            .as_ref()
            .unwrap()
            .items
            .iter()
            .position(|row| row.label == "custom status")
            .unwrap();
        app.overlay.as_mut().unwrap().selected = index;
        handle_key(&mut app, key(KeyCode::Enter));
        // the box starts with the current line in it, so backspacing clears it
        for _ in 0.."shipping janem".len() {
            handle_key(&mut app, key(KeyCode::Backspace));
        }
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.settings.activity, None);
        assert!(
            app.notice.as_deref().unwrap_or("").contains("cleared"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn the_gif_picker_says_what_kinds_it_can_show() {
        let mut app = main_app();
        app.snapshot.gif_categories = vec!["reactions".to_owned(), "good morning".to_owned()];
        app.open_overlay(OverlayKind::Gifs);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("trending"), "the strip is up: {frame}");
        assert!(frame.contains("reactions"), "the kinds are named: {frame}");
        // right walks the strip and the search follows the kind now under the eye
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Right)),
            Action::SearchGifs { query: "reactions".to_owned() }
        );
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Right)),
            Action::SearchGifs { query: "good morning".to_owned() }
        );
        // and left comes back along it rather than starting over
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Left)),
            Action::SearchGifs { query: "reactions".to_owned() }
        );
    }

    #[test]
    fn the_gif_picker_opens_on_trending_and_sends_what_is_picked() {
        let mut app = main_app();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('g'))),
            Action::SearchGifs { query: String::new() }
        );
        assert_eq!(app.overlay.as_ref().unwrap().kind, OverlayKind::Gifs);
        assert!(
            app.overlay
                .as_ref()
                .unwrap()
                .items
                .iter()
                .any(|row| row.label.contains("cat typing")),
            "the mock gifs are not in the picker"
        );
        // the search has not changed, so enter sends the gif under the cursor
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Send("https://media.tenor.com/abc/cat.gif".to_owned())
        );
    }

    #[test]
    fn typing_in_the_gif_picker_searches_without_hiding_the_rows() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('g')));
        for ch in "cat jam".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // the line is a search box, not a filter, so the rows stay
        assert_eq!(app.overlay.as_ref().unwrap().items.len(), 2);
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SearchGifs { query: "cat jam".to_owned() }
        );
    }

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn wheel(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }
    }

    #[test]
    fn a_click_in_the_channel_list_selects_that_channel() {
        let mut app = main_app();
        // draw one frame so the panes know where they went
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        assert!(regions.channels.width > 0, "no channel pane at this size");

        // the row a channel is drawn on, not its index: the list has a heading over it
        let rows = app.channel_rows.borrow().clone();
        let (top, _) = rows[3].expect("the fourth channel is drawn");
        handle_mouse(&mut app, click(regions.channels.x + 2, top));
        assert_eq!(app.focus, Pane::Channels);
        assert_eq!(app.channel_index, 3);
    }

    #[test]
    fn a_click_on_a_category_folds_it() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let rows = app.channel_rows.borrow().clone();
        let (top, _) = rows[0].expect("the first category is drawn");
        handle_mouse(&mut app, click(regions.channels.x + 2, top));
        assert!(
            app.settings.folded.contains(&app.snapshot.channels[0].id),
            "a category row is a fold: {:?}",
            app.settings.folded
        );
    }

    #[test]
    fn a_click_on_a_person_in_a_voice_room_picks_that_channel() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let rows = app.channel_rows.borrow().clone();
        let lounge = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.name == "lounge")
            .expect("the mock has a lounge");
        // the last row recorded for a voice channel is the last person sitting in it
        let (top, _) = rows[lounge].expect("the room is drawn");
        handle_mouse(&mut app, click(regions.channels.x + 2, top));
        assert_eq!(app.channel_index, lounge);
    }

    #[test]
    fn a_click_in_the_member_list_picks_the_person_drawn_there() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let rows = app.member_rows.borrow().clone();
        // the person with a heading over them is not row zero any more
        let at = rows
            .iter()
            .position(|span| span.is_some())
            .expect("somebody is drawn");
        let (top, _) = rows[at].expect("the row");
        handle_mouse(&mut app, click(regions.members.x + 2, top));
        assert_eq!(app.focus, Pane::Members);
        assert_eq!(app.member_index, at);
    }

    #[test]
    fn a_click_in_the_rail_picks_a_server() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let rows = app.guild_rows.borrow().clone();
        let (top, _) = rows[2].expect("the third server is drawn");
        handle_mouse(&mut app, click(regions.rail.x + 1, top));
        assert_eq!(app.focus, Pane::Guilds);
        assert_eq!(app.guild_index, 2);
    }

    #[test]
    fn a_click_below_the_last_row_does_not_move_the_selection() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let before = app.guild_index;
        // the row of air under the last server, which is still the servers' own pane
        handle_mouse(&mut app, click(regions.rail.x + 1, regions.rail.bottom() - 1));
        assert_eq!(app.focus, Pane::Guilds);
        assert_eq!(app.guild_index, before);
    }

    #[test]
    fn a_click_outside_every_pane_does_nothing() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let before = (app.focus, app.channel_index);
        handle_mouse(&mut app, click(139, 39));
        assert_eq!((app.focus, app.channel_index), before);
    }

    #[test]
    fn the_wheel_looks_down_a_list_and_leaves_the_cursor_and_the_keys_alone() {
        let mut app = main_app();
        for at in 0..60 {
            let mut row = app.snapshot.channels[1].clone();
            (row.id, row.name) = (format!("w{at}"), format!("more-{at}"));
            app.snapshot.channels.push(row);
        }
        app.focus = Pane::Messages;
        app.editing = true;
        let _ = crate::dump_frame(&app, 140, 40);
        let (area, on) = (app.regions.get().channels, app.channel_index);
        let offset = |app: &App| app.list_offsets.borrow()["channels"];
        let from = offset(&app);
        for _ in 0..4 {
            let action = handle_mouse(&mut app, wheel(MouseEventKind::ScrollDown, area.x + 2, area.y + 5));
            assert_eq!(action, Action::None);
            let _ = crate::dump_frame(&app, 140, 40);
        }
        assert!(offset(&app) >= from + 9, "{from} {}", offset(&app));
        assert_eq!((app.channel_index, app.focus, app.editing), (on, Pane::Messages, true));
        // it stops at the end, and the first move of the cursor brings the list back to it
        for _ in 0..80 {
            handle_mouse(&mut app, wheel(MouseEventKind::ScrollDown, area.x + 2, area.y + 5));
        }
        assert!(crate::dump_frame(&app, 140, 40).contains("more-59"));
        (app.editing, app.focus) = (false, Pane::Channels);
        handle_key(&mut app, key(KeyCode::Down));
        let _ = crate::dump_frame(&app, 140, 40);
        assert!(app.channel_rows.borrow()[app.channel_index].is_some());
    }

    #[test]
    fn a_slash_command_goes_to_discord_with_its_arguments() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/ping hello there".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::RunCommand {
                id: String::new(), name: "ping".to_owned(),
                args: vec!["hello".to_owned(), "there".to_owned()],
            }
        );
    }

    #[test]
    fn the_composer_suggests_the_channels_commands() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/pin".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let suggestions = app.autocomplete.as_ref().expect("a suggestion");
        assert!(
            suggestions.items.iter().any(|(label, _)| label.starts_with("/ping")),
            "{:?}",
            suggestions.items
        );
        // tab finishes the name, and then the line is a command with an argument
        handle_key(&mut app, key(KeyCode::Tab));
        for ch in "now".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::RunCommand { id: String::new(), name: "ping".to_owned(), args: vec!["now".to_owned()] }
        );
    }

    #[test]
    fn the_app_behind_a_command_offers_words_for_what_is_typed() {
        use crate::app::{CommandOptionRow, CommandRow};
        let mut app = main_app();
        app.snapshot.connection = crate::app::Connection::Ready;
        let option = |name: &str, autocomplete, choices: &[&str]| CommandOptionRow {
            name: name.into(),
            kind: 3,
            autocomplete,
            choices: choices.iter().map(|&choice| choice.to_owned()).collect(),
            ..Default::default()
        };
        app.snapshot.commands = vec![CommandRow {
            name: "play".into(),
            options: vec![option("where", false, &["living room", "kitchen"]), option("song", true, &[])],
            ..Default::default()
        }];
        let typed = |app: &mut App, words: &str| {
            for ch in words.chars() {
                handle_key(app, key(KeyCode::Char(ch)));
            }
        };
        let labels = |app: &App| {
            let list = app.autocomplete.as_ref().map(|list| list.items.iter().map(|(label, _)| label.clone()).collect());
            list.unwrap_or_else(Vec::<String>::new)
        };
        handle_key(&mut app, key(KeyCode::Char('i')));
        // a choice with a space in it is still one word
        typed(&mut app, "/play \"living r");
        assert_eq!(labels(&app), ["living room"]);
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "/play \"living room\" ");

        // the app is asked when the typing rests, and once
        typed(&mut app, "red f");
        assert_eq!(wanted_choices(&mut app), Action::None);
        app.choice_search.as_mut().expect("a word").since -= SETTLED;
        let line = "/play \"living room\" red f".to_owned();
        let args = vec!["living room".to_owned(), "red f".to_owned()];
        assert_eq!(wanted_choices(&mut app), Action::CompleteCommand { id: String::new(), name: "play".into(), args, line: line.clone() });
        assert_eq!(wanted_choices(&mut app), Action::None);

        // an answer about another line is not about this one
        take_choices(&mut app, "/play x", vec!["no".into()]);
        assert!(labels(&app).is_empty());
        take_choices(&mut app, &line, vec!["Red Fan (3:20)".into(), "crimson".into()]);
        assert_eq!(labels(&app), ["Red Fan (3:20)", "crimson"]);
        // what does not fit any more is not left under the cursor for enter to take
        typed(&mut app, "a");
        assert_eq!(labels(&app), ["Red Fan (3:20)"]);
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "/play \"living room\" \"Red Fan (3:20)\" ");
        assert!(labels(&app).is_empty());
        assert_eq!(wanted_choices(&mut app), Action::None);
        assert!(app.choice_search.is_none(), "there is nothing more to ask");
        let args = vec!["living room".to_owned(), "Red Fan (3:20)".to_owned()];
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::RunCommand { id: String::new(), name: "play".into(), args });
    }

    #[test]
    fn of_two_commands_by_one_name_the_one_picked_is_run() {
        use crate::app::CommandRow;
        let mut app = main_app();
        let row = |id: &str, app: &str| CommandRow {
            id: id.into(), app: app.into(), name: "help".into(), description: "what it does".into(), options: Vec::new(),
        };
        app.snapshot.commands = vec![row("1", "tunes"), row("2", "polls")];
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/hel".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let list = app.autocomplete.as_ref().expect("both are listed");
        let labels: Vec<&str> = list.items.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["/help  tunes: what it does", "/help  polls: what it does"]);
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::RunCommand { name: "help".to_owned(), id: "2".to_owned(), args: Vec::new() }
        );
    }

    #[test]
    fn a_command_offers_the_values_its_option_takes() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/remind ship ".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let suggestions = app.autocomplete.as_ref().expect("the values are offered");
        let labels: Vec<&str> = suggestions.items.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["now", "later"]);
        // tab fills the word in and leaves the space the next option starts after
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "/remind ship now ");
        // a choice spelled out in full is not offered back, so enter still sends
        assert!(app.autocomplete.is_none());
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::RunCommand { id: String::new(), name: "remind".to_owned(), args: vec!["ship".to_owned(), "now".to_owned()] }
        );
    }

    #[test]
    fn the_values_a_command_takes_are_walked_with_the_arrows() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/remind ship ".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "/remind ship later ");
    }

    #[test]
    fn a_word_being_typed_narrows_the_values_offered() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/remind ship l".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let suggestions = app.autocomplete.as_ref().expect("the values are offered");
        let labels: Vec<&str> = suggestions.items.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["later"]);
        // and a command with nothing left to fill in offers nothing
        app.composer = "/remind ship now".into();
        suggest(&mut app);
        assert!(app.autocomplete.is_none());
        // nor does an option that takes any word it is given
        app.composer = "/remind sh".into();
        suggest(&mut app);
        assert!(app.autocomplete.is_none());
    }

    #[test]
    fn a_menu_offers_its_subcommands_the_way_a_choice_offers_values() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/thread ".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let suggestions = app.autocomplete.as_ref().expect("the subcommands are offered");
        assert_eq!(suggestions.title.as_deref(), Some("thread"));
        let labels: Vec<&str> = suggestions.items.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["add", "list"]);
        // tab picks the subcommand and leaves the space its own options start after
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "/thread add ");
        assert!(app.autocomplete.is_none(), "the box closes on the pick");
    }

    #[test]
    fn what_janem_does_itself_is_in_the_list_of_commands() {
        let mut app = main_app();
        app.editing = true;
        let type_out = |app: &mut App, text: &str| {
            app.take_composer();
            app.autocomplete = None;
            app.editing = true;
            for ch in text.chars() {
                handle_key(app, key(KeyCode::Char(ch)));
            }
        };
        let labels = |app: &App| {
            let list = app.autocomplete.as_ref().map(|list| list.items.iter().map(|(label, _)| label.clone()).collect::<Vec<_>>());
            list.unwrap_or_default()
        };
        type_out(&mut app, "/fi");
        assert!(labels(&app)[0].starts_with("/find  "), "{:?}", labels(&app));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "/find ");
        assert!(crate::dump_frame(&app, 120, 40).contains("/find takes words"), "it says what it can do");
        // one that is typed out goes with one enter, as it always did
        type_out(&mut app, "/shrug");
        assert!(matches!(handle_key(&mut app, key(KeyCode::Enter)), Action::Send(face) if face.contains("ツ")));
        // and what a search is narrowed by is offered by the names on screen
        type_out(&mut app, "/find tea from:agn");
        assert!(labels(&app)[0].starts_with("agneya"), "{:?}", labels(&app));
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.composer.starts_with("/find tea from:") && app.composer.ends_with(' '), "{}", app.composer);
        type_out(&mut app, "/find has:im");
        assert_eq!(labels(&app), ["image"]);
        type_out(&mut app, "/find tea has:image");
        assert!(app.autocomplete.is_none(), "there is nothing to finish, so enter looks for it");
        type_out(&mut app, "/find in:gen");
        assert!(app.autocomplete.is_none(), "a conversation has no channels in it");
        app.guild_index = 1;
        type_out(&mut app, "/find in:gen");
        assert_eq!(labels(&app)[0], "general");
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "/find in:general ");
    }

    #[test]
    fn a_thread_can_be_pointed_at_like_a_channel() {
        let mut app = main_app();
        app.guild_index = 1;
        app.editing = true;
        app.snapshot.threads = vec![crate::app::ThreadRow {
            id: "77".to_owned(), name: "gen three plans".to_owned(), parent: "help".to_owned(), ..app.snapshot.threads[0].clone()
        }];
        for ch in "see #gen".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let list = app.autocomplete.as_ref().expect("something is offered");
        let labels: Vec<&str> = list.items.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["general", "gen three plans  in help"], "after the channels");
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "see #gen three plans ");
        assert_eq!(app.as_sent(&app.composer), "see <#77> ");
        app.snapshot.threads[0].name = "1".to_owned();
        assert_eq!(app.as_sent("we are #1"), "we are #1", "nobody meant the thread");
    }

    #[test]
    fn attach_stays_janem_own_command() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "/attach docs/shot.png".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SendAttachment {
                paths: vec!["docs/shot.png".to_owned()],
                content: String::new(),
            }
        );
    }

    #[test]
    fn moving_onto_a_forum_asks_for_its_posts() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.channel_index = 2;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('j'))),
            Action::FetchForumPosts { channel: "c3".to_owned(), before: None }
        );
    }

    #[test]
    fn a_thread_sits_under_the_channel_it_hangs_off_in_the_switcher() {
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_ref().expect("switcher");
        let labels: Vec<&str> = overlay.items.iter().map(|item| item.label.as_str()).collect();
        let parent = labels
            .iter()
            .position(|label| *label == "# general")
            .expect("the parent channel");
        let glyph = app.theme.icons.thread;
        let wanted = format!("{glyph} the homelab box");
        assert_eq!(
            labels.get(parent + 1).copied(),
            Some(wanted.as_str()),
            "{labels:?}"
        );
        // and a thread whose parent is not in the list still has a row of its own
        assert!(
            labels.iter().any(|label| label.contains("fan noise")),
            "{labels:?}"
        );
    }

    #[test]
    fn the_thread_browser_lists_every_thread_and_says_where_each_one_lives() {
        let mut app = main_app();
        app.guild_index = 1;
        // T opens the list, and asks the server what is active on the way: a browser is
        // only as good as the threads that have been asked for
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('T'))),
            Action::FetchThreads {
                guild: "1".to_owned()
            }
        );
        let overlay = app.overlay.as_ref().expect("the thread browser");
        assert_eq!(overlay.kind, OverlayKind::Threads);
        // the title names the server, because a thread name can live in two of them, and
        // says how the list is ordered so the top row is not a guess
        assert_eq!(
            overlay.title.as_deref(),
            Some("threads in hack club, unread first")
        );
        let glyph = app.theme.icons.thread;
        let long = "the homelab box is back up, finally, moved to the other switch, and the fan is quieter than it was";
        let rows: Vec<(String, Option<String>)> = overlay
            .items
            .iter()
            .map(|item| (item.label.clone(), item.description.clone()))
            .collect();
        // the unread one first, then the one that is only alive, each saying which
        // channel it hangs off
        assert_eq!(
            rows,
            vec![
                (
                    format!("{glyph} the homelab box"),
                    // and what was last said in it, so the row reads as a conversation
                    Some(format!("unread in #general, 14 messages, 3 people, 4 reactions. {long}"))
                ),
                (
                    format!("{glyph} fan noise"),
                    Some("in #off-topic, 1 message, 1 person. the fan is quieter now".to_owned())
                ),
                (
                    // a post in a forum is a thread underneath, and the row says the tags
                    // the forum put on it by the names the forum gives them
                    format!("{glyph} how do i ship a card"),
                    Some("in #showcase, 3 messages, 2 people, tagged [ship it], 1 reaction. a card from a bot".to_owned())
                ),
            ]
        );
    }

    #[test]
    fn a_message_with_two_links_lists_them_instead_of_opening_the_first() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].body =
            "see https://example.com/one and also https://example.com/two".to_owned();
        app.snapshot.messages[0].medias.clear();
        app.snapshot.messages[0].attachment_urls.clear();

        let action = open_selected(&mut app);
        assert!(matches!(action, Action::None), "nothing opens until one is picked");
        let (kind, items) = {
            let overlay = app.overlay.as_ref().expect("the links are listed");
            (overlay.kind, overlay.items.clone())
        };
        assert_eq!(kind, OverlayKind::Links);
        assert_eq!(items.len(), 2, "both links, in the order they appear");
        assert_eq!(items[0].label, "https://example.com/one");

        // the row is the url, so picking it is the url that opens
        let picked = items[1].clone();
        match pick_link(&mut app, Some(&picked)) {
            Action::OpenUrl { url } => assert_eq!(url, "https://example.com/two"),
            _ => panic!("the picked row is the link that opens"),
        }
    }

    #[test]
    fn a_message_with_one_link_still_opens_it_directly() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].body = "see https://example.com/one".to_owned();
        app.snapshot.messages[0].medias.clear();
        app.snapshot.messages[0].attachment_urls.clear();

        match open_selected(&mut app) {
            Action::OpenUrl { url } => assert_eq!(url, "https://example.com/one"),
            _ => panic!("one link opens without a list"),
        }
        assert!(app.overlay.is_none(), "no box for a single link");
    }

    #[test]
    fn a_busy_server_is_gathered_up_and_what_is_being_read_is_not() {
        use janem_discord::{ChannelId, ClientEvent, GuildId, MessageId, UserId};
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(64);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().expect("the cache").apply(name, &body).expect(name);
        };
        let say = |id: u64, channel: u64| {
            tell(
                "MESSAGE_CREATE",
                json!({ "id": id.to_string(), "channel_id": channel.to_string(), "content": "hey",
                    "author": { "id": "9", "username": "sam" }, "timestamp": "2026-12-22T17:00:00+00:00" }),
            );
            ClientEvent::MessageDeleted { channel_id: ChannelId(channel), message_id: MessageId(1) }
        };
        tell(
            "GUILD_CREATE",
            json!({ "id": "5", "name": "busy", "channels": [
                { "id": "50", "guild_id": "5", "type": 0, "name": "one", "position": 0 },
                { "id": "51", "guild_id": "5", "type": 0, "name": "two", "position": 1, "last_message_id": "3" }] }),
        );
        tell("GUILD_MEMBERS_CHUNK", json!({ "guild_id": "5", "members": [{ "user": { "id": "9", "username": "sam" } }] }));
        app.guild_index = 1;
        app.channel_index = 0;
        // moving to a server is not something that waits for discord to say anything
        for _ in 0..3 {
            live.pump(&mut app);
        }
        assert_eq!(app.snapshot.channels.len(), 2);

        // three messages here are there at once, and the cursor stays on the one it is on
        // when older ones arrive above it
        for id in [30, 31, 32] {
            sender.try_send(say(id, 50)).expect("room");
        }
        live.pump(&mut app);
        assert_eq!(app.snapshot.messages.len(), 3);
        app.message_index = 1;
        for id in [10, 11] {
            sender.try_send(say(id, 50)).expect("room");
        }
        live.pump(&mut app);
        assert_eq!(app.snapshot.messages[app.message_index].id, "31");

        // somebody coming online can wait a moment, and is not forgotten
        assert_eq!(app.snapshot.members[0].status, "offline");
        tell("PRESENCE_UPDATE", json!({ "user": "9", "guild_id": "5", "status": "online" }));
        let online =
            ClientEvent::PresenceUpdated { guild_id: Some(GuildId(5)), user_id: UserId(9), status: "online".into() };
        sender.try_send(online).expect("room");
        live.pump(&mut app);
        assert_eq!(app.snapshot.members[0].status, "offline");
        live.rebuilt = None;
        live.pump(&mut app);
        assert_eq!(app.snapshot.members[0].status, "online");
    }

    #[test]
    fn who_was_typing_is_taken_down_with_nothing_else_going_on() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let apply = |name: &str, body: serde_json::Value| {
            cache.writer().write().expect("the cache").apply(name, &body).expect("a dispatch");
        };
        apply("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "5", "name": "home",
            "channels": [{ "id": "6", "type": 0, "name": "general" }] }] }));
        sender.try_send(janem_discord::ClientEvent::Moved).expect("room");
        live.pump(&mut app);
        app.guild_index = 1;
        app.channel_index = 0;
        apply("TYPING_START", json!({ "channel_id": "6", "user_id": "9" }));
        live.rebuilt = None;
        live.dirty = true;
        live.pump(&mut app);
        assert_eq!(app.snapshot.typing.len(), 1, "somebody is typing");
        // the time runs out, which is not something anybody sends
        cache.writer().write().expect("the cache").apply("MESSAGE_CREATE", &json!({ "id": "1", "channel_id": "6",
            "author": { "id": "9", "username": "x" }, "timestamp": "2026-12-20T17:00:00+00:00" })).expect("a message");
        live.pump(&mut app);
        assert_eq!(app.snapshot.typing.len(), 1, "not looked at again at once");
        live.rebuilt = Some(std::time::Instant::now() - Live::TYPING);
        live.pump(&mut app);
        assert!(app.snapshot.typing.is_empty(), "{:?}", app.snapshot.typing);
    }

    #[test]
    fn a_pin_somebody_else_makes_asks_for_the_pin_list_again() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        app.guild_index = 1;
        // the thread is what is being read, so a pin in it is a pin in the channel the
        // box could be showing
        let channel = 900000000000000001u64;
        app.thread_open = Some((channel.to_string(), "the homelab box".to_owned()));
        {
            let writer = cache.writer();
            let mut guard = writer.write().expect("the cache");
            guard
                .apply(
                    "MESSAGE_CREATE",
                    &json!({
                        "id": "701",
                        "channel_id": channel.to_string(),
                        "author": { "id": "9", "username": "agneya" },
                        "content": "keep this one",
                        "timestamp": "2026-12-22T17:00:00+00:00",
                        "pinned": false
                    }),
                )
                .expect("a message");
        }
        // nothing pinned yet, so nothing to ask for
        assert!(!live.take_pins_refresh());

        // somebody pins it: discord says so with an update to the message
        let mut pinned = cache
            .read(|cache| {
                cache
                    .message(
                        janem_discord::ChannelId(channel),
                        janem_discord::MessageId(701),
                    )
                    .cloned()
            })
            .expect("the message is in the cache");
        pinned.pinned = Some(true);
        sender
            .try_send(janem_discord::ClientEvent::MessageUpdated {
                channel_id: janem_discord::ChannelId(channel),
                message: Box::new(pinned),
            })
            .expect("the event channel has room");
        live.pump(&mut app);
        assert!(
            live.take_pins_refresh(),
            "the pin list is asked for again when somebody else pins"
        );
        assert!(!live.take_pins_refresh(), "and once per burst, not per pin");
    }

    #[test]
    fn a_pin_or_an_unpin_asks_for_the_pins_of_that_channel_only() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        // what is being read is whatever the app says it is, so the test says it: a
        // thread that is open is the channel the box is on
        let open: u64 = 42;
        app.thread_open = Some((open.to_string(), "1".to_owned()));
        assert_eq!(app.reading_channel().as_deref(), Some("42"));

        // a pin somewhere else is not this list's business
        sender
            .try_send(janem_discord::ClientEvent::PinsChanged(janem_discord::ChannelId(open + 1)))
            .expect("the event channel has room");
        live.pump(&mut app);
        assert!(
            !live.take_pins_refresh(),
            "a pin in another channel leaves the list alone"
        );

        // the channel being read is the one the box can be showing
        sender
            .try_send(janem_discord::ClientEvent::PinsChanged(janem_discord::ChannelId(open)))
            .expect("the event channel has room");
        live.pump(&mut app);
        assert!(
            live.take_pins_refresh(),
            "the pins of the channel being read are asked for again"
        );
        assert!(!live.take_pins_refresh(), "and once per burst, not per event");
    }

    #[test]
    fn a_pin_list_that_is_open_is_rebuilt_when_the_pins_change() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Pins);
        let shown = app.overlay.as_ref().map(|overlay| overlay.items.len()).unwrap_or(0);
        assert!(shown > 0, "the fixture's pins");

        // a pin list is asked for again after a pin or an unpin, and the answer replaces
        // the snapshot: the box that is open follows it rather than showing the pins of a
        // minute ago
        sender
            .try_send(janem_discord::ClientEvent::ThreadsChanged(janem_discord::GuildId(1)))
            .expect("the event channel has room");
        live.pump(&mut app);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Pins)
        );
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.items.len()),
            Some(shown),
            "something else happening leaves the list as it was"
        );
        let answer = |id: u64| janem_discord::ClientEvent::Pins {
            channel_id: janem_discord::ChannelId(id),
            messages: Vec::new(),
        };
        // the server is not one the cache has, so a thread stands for what is being read
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        sender.try_send(answer(77)).unwrap();
        live.pump(&mut app);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.items.len()), Some(0));
    }

    #[test]
    fn a_mention_is_gone_to_wherever_it_is() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        app.enter_main();
        let me = json!({ "id": "1", "username": "me" });
        let guild = |id: &str, channel: &str| json!({ "id": id, "name": "a place",
            "channels": [{ "id": channel, "type": 0, "name": "talk" }] });
        let mut second = guild("20", "21");
        second["threads"] = json!([{ "id": "22", "guild_id": "20", "parent_id": "21", "type": 11, "name": "side" }]);
        let hear = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).unwrap();
        };
        hear("READY", json!({ "user": me, "guilds": [guild("10", "11"), second] }));
        for (id, channel, guild) in [("51", "21", "20"), ("52", "22", "20")] {
            hear("MESSAGE_CREATE", json!({ "id": id, "channel_id": channel, "guild_id": guild,
                "author": { "id": "9", "username": "wren" }, "mentions": [me], "content": "look",
                "timestamp": "2026-01-01T00:00:00+00:00" }));
        }
        let turn = |live: &mut Live, app: &mut App| {
            for _ in 0..3 {
                sender.try_send(janem_discord::ClientEvent::Moved).unwrap();
                live.rebuilt = None;
                live.pump(app);
            }
        };
        turn(&mut live, &mut app);
        let first = app.snapshot.guilds.iter().position(|row| row.id == "10").unwrap();
        for (message, wanted) in [("51", "21"), ("52", "22"), ("52", "22")] {
            // the last time it is the server that is open already
            if app.thread_open.is_none() {
                app.guild_index = first;
            }
            app.thread_open = None;
            turn(&mut live, &mut app);
            app.open_overlay(OverlayKind::Inbox);
            assert!(!crate::dump_frame(&app, 120, 40).contains("20 "), "the server's id is not shown");
            let overlay = app.overlay.as_mut().unwrap();
            let here = |item: &&crate::app::OverlayItem| {
                item.description.as_ref().is_some_and(|at| at.ends_with(message))
            };
            overlay.selected = overlay.filtered().iter().position(here).unwrap();
            handle_key(&mut app, key(KeyCode::Enter));
            turn(&mut live, &mut app);
            assert_eq!(app.reading_channel().as_deref(), Some(wanted), "{:?}", app.notice);
            assert_eq!(app.snapshot.messages[app.message_index].id, message);
        }
        assert_eq!(app.selected_channel().unwrap().id, "21", "and leaving the thread lands beside it");
    }

    #[test]
    fn nothing_pops_up_while_somebody_is_not_to_be_disturbed() {
        let mut app = main_app();
        app.focused = false;
        app.snapshot.inbox.clear();
        app.take_notes();
        app.settings.status = "dnd".to_owned();
        app.snapshot.inbox.push(inbox_row("c9", "m1", "are you there"));
        assert!(app.take_notes().is_empty());
        app.settings.status = "online".to_owned();
        assert!(app.take_notes().is_empty(), "nor when they are back, it is in the inbox");
        for (message, called, title) in [("m2", "agneya", "agneya"), ("m3", "the crew", "agneya in the crew")] {
            let mut row = inbox_row("c9", message, "now?");
            (row.guild, row.channel_name) = ("dm".to_owned(), called.to_owned());
            app.snapshot.inbox.push(row);
            assert_eq!(app.take_notes()[0].title, title);
        }
    }

    #[test]
    fn a_reaction_goes_where_the_message_is_and_only_what_works_is_offered() {
        use janem_discord::permission;
        let mut app = main_app();
        let rows = |app: &mut App| {
            app.open_overlay(OverlayKind::Reactions);
            let overlay = app.overlay.take().expect("a list");
            overlay.items.iter().map(|item| item.label.clone()).collect::<Vec<_>>()
        };
        let far = crate::app::EmojiRow { id: "7".into(), name: "blob".into(), animated: false };
        app.far_emojis = vec![("77".into(), "blobs".into(), far)];
        assert!(rows(&mut app).iter().any(|row| row == ":blob:  blobs"));
        app.granted = Some(permission::REACT);
        assert!(!rows(&mut app).iter().any(|row| row.contains("blob")), "not where they are not taken");

        // without the right to react the ones that are there can still be joined
        app.granted = Some(permission::VIEW);
        app.focus = Pane::Messages;
        handle_key(&mut app, key(KeyCode::Char('r')));
        assert!(app.overlay.is_none() && app.notice.as_deref() == Some("you cannot react here"), "{:?}", app.notice);
        let at = app.message_index;
        app.snapshot.messages[at].reacted = vec![(":cat:".into(), "cat:5".into())];
        assert_eq!(rows(&mut app), [":cat:  on this message"]);

        app.thread_open = Some(("22".to_owned(), "fans".to_owned()));
        handle_key(&mut app, key(KeyCode::Char('r')));
        let message = app.snapshot.messages[at].id.clone();
        let did = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(did, Action::React { channel: "22".into(), message, emoji: "cat:5".into() });
    }

    #[test]
    fn a_call_is_not_left_for_a_channel_that_lets_nobody_in() {
        use janem_discord::permission;
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.channel_index = app.snapshot.channels.iter().position(|row| row.id == "c6").expect("a voice channel");
        app.voice = Some("another".to_owned());
        app.granted = Some(permission::VIEW);
        for _ in 0..2 {
            assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        }
        assert_eq!(app.voice.as_deref(), Some("another"));
        assert_eq!(app.notice.as_deref(), Some("you cannot join that voice channel"));

        // v is the other way in, and a full one is shut to all but those who move people
        app.voice = None;
        app.full = true;
        app.granted = Some(permission::VIEW | permission::CONNECT);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('v'))), Action::None);
        assert!(app.voice.is_none() && app.notice.as_deref() == Some("that voice channel is full"), "{:?}", app.notice);
        app.granted = Some(permission::VIEW | permission::CONNECT | permission::MOVE);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('v'))), Action::JoinVoice { channel: Some("c6".to_owned()) });
        assert_eq!(app.notice.as_deref(), Some("you can listen there but not speak"));
    }

    #[test]
    fn what_somebody_is_doing_is_beside_their_name_and_on_their_card() {
        let mut app = main_app();
        app.snapshot.members[0].doing = "playing Rocket League\nwatching a film".to_owned();
        app.focus = Pane::Members;
        app.member_index = 0;
        let frame = crate::dump_frame(&app, 160, 40);
        let rows: Vec<&str> = frame.lines().collect();
        // the pane is narrow, so the verb is dropped and the thing itself is cut at a whole
        // word: "Rocket..." rather than "playing..." or "playing Rocket Le..."
        let at = rows
            .iter()
            .position(|line| line.contains("Rocket\u{2026}"))
            .unwrap_or_else(|| panic!("{frame}"));
        assert!(!frame.contains("playin"), "a word is never cut in half: {frame}");
        assert!(rows[at - 1].contains("● aarav"), "{frame}");
        // only the first thing has room in the list
        assert!(!frame.contains("watching"), "{frame}");
        // both rows are them, and whoever comes next is one further down
        let landed = app.member_rows.borrow().clone();
        let (top, bottom) = landed[0].unwrap();
        assert_eq!((bottom - top, usize::from(bottom)), (1, at));
        // everybody is two rows now, because a picture is two rows tall
        assert!(landed[1..].iter().flatten().all(|(top, bottom)| bottom - top == 1), "{landed:?}");
        // what they wrote is never taken for one of the card's own rows
        app.snapshot.members[0].doing = "dm\nplaying Rocket League".to_owned();
        app.open_overlay(OverlayKind::Profile);
        let rows = &app.overlay.as_ref().unwrap().items;
        let now: Vec<_> = rows.iter().filter(|row| row.label == "now").filter_map(|row| row.description.as_deref()).collect();
        assert_eq!(now, ["dm", "playing Rocket League"]);
        assert_eq!(rows.iter().filter(|row| row.label == "dm").count(), 1);
    }

    #[test]
    fn a_dimmed_row_can_be_read_but_not_picked() {
        use janem_discord::Standing;
        let mut app = main_app();
        app.snapshot.guilds[app.guild_index].id = "10".to_owned();
        app.standings.insert(10, Standing { level: Some(2), ..Standing::default() });
        app.focus = Pane::Guilds;
        open_chores(&mut app);
        let overlay = app.overlay.as_mut().expect("the list is up");
        overlay.selected = overlay
            .items
            .iter()
            .position(|item| item.label == "unmute")
            .expect("the row is there to be read");
        // picking it says why it does nothing, and the list stays so the next row can be picked
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.notice.as_deref(), Some("that is what it already is"));
    }

    #[test]
    fn ctrl_x_then_t_closes_the_thread_under_the_keys() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        let ctrl_x = || KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_x()), Action::None);
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('t'))),
            Action::Chore(Chore::Archive(ChannelId(77), true))
        );
        // with no thread under the keys it says so rather than closing nothing
        app.thread_open = None;
        assert_eq!(handle_key(&mut app, ctrl_x()), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('t'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("there is no thread under the keys to close"));
    }

    #[test]
    fn a_dm_nobody_has_written_in_says_whose_conversation_it_is() {
        let mut app = main_app();
        // the rail on the dms, and the one dm the fixture has
        let at = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms are on the rail");
        app.guild_index = at;
        // the fixture's channel list is the server's, so the dm the rail would show is put in
        // its place, with nothing written in it yet
        app.snapshot.channels = app.snapshot.dms.clone();
        app.snapshot.messages = Vec::new();
        app.channel_index = 0;
        let frame = crate::dump_frame(&app, 120, 40);
        assert!(frame.contains("the start of your conversation with"), "{frame}");
        // a server's channel is not somebody's conversation, so the line is not there
        let mut app = main_app();
        app.guild_index = 0;
        app.channel_index = 0;
        let frame = crate::dump_frame(&app, 120, 40);
        assert!(!frame.contains("the start of your conversation with"), "{frame}");
    }

    #[test]
    fn the_question_before_deleting_a_thread_names_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "the homelab box".to_owned()));
        open_chores(&mut app);
        // the list of what can be done to a thread is up; pick the one that deletes it
        let overlay = app.overlay.as_mut().expect("the list is up");
        overlay.selected = overlay
            .items
            .iter()
            .position(|item| item.label.starts_with("delete"))
            .expect("the row is there");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let asked = app.overlay.as_ref().expect("the question is up");
        assert_eq!(asked.title.as_deref(), Some("delete the thread the homelab box?"));
    }

    #[test]
    fn x_opens_the_lengths_a_hush_can_be() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('x'))), Action::None);
        let overlay = app.overlay.as_ref().expect("the lengths are up");
        assert_eq!(overlay.kind, OverlayKind::RowActions);
        assert_eq!(overlay.title.as_deref(), Some("mute for"));
        let rows: Vec<&str> = overlay.items.iter().map(|item| item.label.as_str()).collect();
        assert!(rows.iter().any(|row| row.contains("1 hour")), "{rows:?}");
        // a row from the list can be picked straight away, the way it can from the other list
        let overlay = app.overlay.as_mut().unwrap();
        overlay.selected = overlay.items.iter().position(|item| item.label.contains("1 hour")).unwrap();
        assert!(matches!(handle_key(&mut app, key(KeyCode::Enter)), Action::Chore(_)));
    }

    #[test]
    fn w_follows_the_thread_under_the_keys_and_w_again_stops_it() {
        use janem_discord::{ChannelId, Chore, Standing};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('w'))),
            Action::Chore(Chore::Follow(ChannelId(77), true))
        );
        // the same key stops it once the bell is rung
        app.standings.insert(77, Standing { followed: true, ..Standing::default() });
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('w'))),
            Action::Chore(Chore::Follow(ChannelId(77), false))
        );
        // with no thread under the keys it says so rather than following nothing
        app.thread_open = None;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('w'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("there is no thread under the keys to follow"));
    }

    #[test]
    fn ctrl_x_then_k_locks_the_thread_under_the_keys_and_opens_it_again() {
        use janem_discord::{ChannelId, Chore, Standing};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        // the prefix opens the chord and runs nothing by itself
        assert_eq!(handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('k'))), Action::Chore(Chore::Lock(ChannelId(77), true)));
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("locking"),
            "the line says which way it went: {:?}",
            app.notice
        );
        // the same key opens it again once the thread says it is locked, and the chord is
        // pressed again because a chord is the prefix and then the letter, every time
        app.standings.insert(77, Standing { locked: true, ..Standing::default() });
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('k'))), Action::Chore(Chore::Lock(ChannelId(77), false)));
        // with no thread under the keys it says so rather than locking nothing
        app.thread_open = None;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('k'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("open a thread first"));
    }

    #[test]
    fn ctrl_x_then_d_asks_before_deleting_the_thread() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        assert_eq!(handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('d'))), Action::None, "nothing goes until it is answered");
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Confirm));
        assert_eq!(app.deleting_thread.as_deref(), Some("77"), "the thread waits for the answer");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("delete a thread"),
            "the line names what it would delete: {:?}",
            app.notice
        );
        // the yes deletes that thread and nothing else
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(ran, Action::Chore(Chore::DeleteThread(ChannelId(77))));
        assert!(app.deleting_thread.is_none(), "the question is answered once");
    }

    #[test]
    fn a_thread_question_put_away_leaves_the_message_question_its_own_answer() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        app.focus = Pane::Messages;
        app.message_index = 1;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        handle_key(&mut app, key(KeyCode::Char('d')));
        app.close_overlay();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('d'))), Action::None);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert!(matches!(ran, Action::Delete { .. }), "the message delete still deletes: {ran:?}");
        assert!(app.deleting_thread.is_none(), "the thread question is gone");
    }

    #[test]
    fn ctrl_x_then_q_opens_the_four_quiet_lengths_for_the_thread() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        assert_eq!(handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None, "the lengths are picked from the list");
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()), Some("close after".to_owned()));
        let rows: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default();
        assert_eq!(rows.len(), 4, "the four lengths discord offers: {rows:?}");
        assert!(rows[0].contains("an hour"), "the first is the shortest: {rows:?}");
        assert!(rows[3].contains("a week"), "the last is the longest: {rows:?}");
        // the first row is the hour, and picking it is the chore for that many minutes
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::Chore(Chore::Quiet(ChannelId(77), 60)));
    }

    #[test]
    fn the_quiet_lengths_say_so_when_no_thread_is_under_the_keys() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = None;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert!(app.overlay.is_none(), "no list is opened over nothing");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("no thread"),
            "it says why: {:?}",
            app.notice
        );
    }

    #[test]
    fn ctrl_x_then_s_opens_the_servers_news_levels() {
        use janem_discord::{Chore, GuildId};
        let mut app = main_app();
        app.guild_index = 1;
        // the key follows the keys: on the rail it is the server's levels, on a channel that
        // channel's, so this one puts the keys where the server is under them
        app.focus = Pane::Guilds;
        let id = app.snapshot.guilds[1].id.clone();
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('s'))), Action::None, "the level is picked from the list");
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()), Some("notify me".to_owned()));
        let rows: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default();
        assert!(rows.len() >= 3, "the levels discord offers: {rows:?}");
        assert!(rows.iter().any(|row| row.contains("mentions")), "one of them is mentions only: {rows:?}");
        // the first row is a level, and picking it is that level for the server under the keys
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            matches!(ran, Action::Chore(Chore::ServerNews(guild, _)) if guild == GuildId(id.parse().unwrap())),
            "the server under the keys gets the level: {ran:?}"
        );
    }

    #[test]
    fn ctrl_x_then_m_server_mutes_the_person_under_the_keys() {
        use janem_discord::{permission, Chore, GuildId, UserId};
        let mut app = main_app();
        app.guild_index = 1;
        let id = app.snapshot.guilds[1].id.clone();
        app.granted = Some(permission::VIEW | permission::CONNECT | permission::MUTE);
        app.voice = Some("900000000000000001".to_owned());
        app.voice_members = vec![crate::app::VoiceRow::new("5".to_owned(), "orry".to_owned(), false, false)];
        app.voice_index = 0;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        let ran = handle_key(&mut app, key(KeyCode::Char('m')));
        assert!(
            matches!(ran, Action::Chore(Chore::ServerMute(guild, user, true))
                if guild == GuildId(id.parse().unwrap()) && user == UserId(5)),
            "the person under the keys is muted for the server: {ran:?}"
        );
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("muting"),
            "the line says what it did: {:?}",
            app.notice
        );
        // with nobody under the keys it says so rather than muting nobody
        app.voice_members.clear();
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('m'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("the keys are on nobody in a call"));
    }

    #[test]
    fn ctrl_x_then_e_server_deafens_the_person_under_the_keys() {
        use janem_discord::{permission, Chore, GuildId, UserId};
        let mut app = main_app();
        app.guild_index = 1;
        let id = app.snapshot.guilds[1].id.clone();
        app.granted = Some(permission::VIEW | permission::CONNECT | permission::DEAFEN);
        app.voice = Some("900000000000000001".to_owned());
        app.voice_members = vec![crate::app::VoiceRow::new("5".to_owned(), "orry".to_owned(), false, false)];
        app.voice_index = 0;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        let ran = handle_key(&mut app, key(KeyCode::Char('e')));
        assert!(
            matches!(ran, Action::Chore(Chore::ServerDeafen(guild, user, true))
                if guild == GuildId(id.parse().unwrap()) && user == UserId(5)),
            "the person under the keys is deafened for the server: {ran:?}"
        );
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("deafening"),
            "the line says what it did: {:?}",
            app.notice
        );
    }

    #[test]
    fn deafening_says_so_when_the_permission_is_not_held() {
        use janem_discord::permission;
        let mut app = main_app();
        app.guild_index = 1;
        app.granted = Some(permission::VIEW | permission::CONNECT);
        app.voice_members = vec![crate::app::VoiceRow::new("5".to_owned(), "orry".to_owned(), false, false)];
        app.voice_index = 0;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('e'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("you cannot deafen people here"));
    }

    #[test]
    fn ctrl_x_then_o_disconnects_the_person_under_the_keys() {
        use janem_discord::{permission, Chore, GuildId, UserId};
        let mut app = main_app();
        app.guild_index = 1;
        let id = app.snapshot.guilds[1].id.clone();
        app.granted = Some(permission::VIEW | permission::CONNECT | permission::MOVE);
        app.voice = Some("900000000000000001".to_owned());
        app.voice_members = vec![crate::app::VoiceRow::new("5".to_owned(), "orry".to_owned(), false, false)];
        app.voice_index = 0;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        let ran = handle_key(&mut app, key(KeyCode::Char('o')));
        assert!(
            matches!(ran, Action::Chore(Chore::Move(guild, user, None))
                if guild == GuildId(id.parse().unwrap()) && user == UserId(5)),
            "the person under the keys is taken out of the call: {ran:?}"
        );
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("orry"),
            "the line names who it moved: {:?}",
            app.notice
        );
    }

    #[test]
    fn disconnecting_says_so_when_the_permission_is_not_held() {
        use janem_discord::permission;
        let mut app = main_app();
        app.guild_index = 1;
        app.granted = Some(permission::VIEW | permission::CONNECT);
        app.voice_members = vec![crate::app::VoiceRow::new("5".to_owned(), "orry".to_owned(), false, false)];
        app.voice_index = 0;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('o'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("you cannot move people here"));
    }

    #[test]
    fn ctrl_x_then_g_rings_the_call_being_read_again() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Messages;
        app.voice = Some("900000000000000001".to_owned());
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        let ran = handle_key(&mut app, key(KeyCode::Char('g')));
        assert_eq!(ran, Action::Chore(Chore::Ring(ChannelId(900000000000000001))));
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("ringing"),
            "the line says what it did: {:?}",
            app.notice
        );
        // a call this account is not in is one to start, not one to ring
        app.voice = None;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('g'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("you are not in that call"));
    }

    #[test]
    fn ctrl_x_then_c_opens_the_five_paces_for_the_thread() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('b'))), Action::None, "the pace is picked from the list");
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()), Some("slow mode".to_owned()));
        let rows: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default();
        assert_eq!(rows.len(), 5, "the five paces discord offers: {rows:?}");
        assert!(rows[0].contains("no wait"), "the first is no wait at all: {rows:?}");
        // the row picked is the chore for that many seconds
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::Chore(Chore::Pace(ChannelId(77), 10)));
    }

    #[test]
    fn a_row_says_the_key_that_does_it() {
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Messages;
        open_chores(&mut app);
        let overlay = app.overlay.as_ref().expect("the list is open");
        let said = |row: &str| {
            overlay
                .items
                .iter()
                .find(|item| item.label == row)
                .and_then(|item| item.description.clone())
        };
        // the words stay the words, so the dim reasons and every other lookup still match
        assert!(app.chores.iter().any(|(words, _)| words == "mark as read"), "{:?}", app.chores);
        assert_eq!(said("mark as read").as_deref(), Some("ctrl+x r"));
        // a row that opens a list says the key that opens the same list
        assert_eq!(said("mute for").as_deref(), Some("x"));
        // a server's list says its keys the same way
        app.guild_index = 1;
        app.focus = Pane::Guilds;
        open_chores(&mut app);
        let overlay = app.overlay.as_ref().expect("the list is open");
        let said = |row: &str| {
            overlay
                .items
                .iter()
                .find(|item| item.label == row)
                .and_then(|item| item.description.clone())
        };
        assert_eq!(said("leave the server").as_deref(), Some("ctrl+x l"));
        assert_eq!(said("turn the server's news off").as_deref(), Some("ctrl+x n"));
        // the levels row opens the server's own levels here, and the key that opens them says so
        assert_eq!(said("notify me").as_deref(), Some("ctrl+x s"));
        // the mentions row is a question the client answers, and the key that asks it says so
        assert_eq!(said("recent mentions").as_deref(), Some("ctrl+x u"));
    }

    #[test]
    fn the_move_key_says_where_it_does_work_out_of_a_call() {
        let mut app = main_app();
        assert_eq!(app.keymap.chord("ctrl+x", 'v'), Some(crate::keymap::Binding::MoveToRoom));
        // nobody is in a call in this fixture, so the key says so instead of opening an empty box
        assert_eq!(open_move_rooms(&mut app), Action::None);
        assert_eq!(app.notice.as_deref(), Some("there is nobody in a call here to move"));
        assert!(app.overlay.is_none());
    }

    #[test]
    fn a_chord_says_what_it_did() {
        // the chord is pressed the way a terminal reports it: ctrl+x, then the letter
        let mut app = main_app();
        app.channel_index = 1;
        app.loaded_channel = Some("900000000000000001".to_owned());
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(app.notice.as_deref(), Some("ctrl+x then a letter, ? lists the keys"), "the prefix says it is waiting");
        handle_key(&mut app, key(KeyCode::Char('r')));
        assert_eq!(app.notice.as_deref(), Some("marking the channel read"), "the letter says what it did");
    }

    #[test]
    fn the_levels_key_opens_the_levels_of_what_the_keys_are_on() {
        use janem_discord::Chore;
        let mut app = main_app();
        app.guild_index = 1;
        app.focus = Pane::Guilds;
        assert_eq!(open_server_levels(&mut app), Action::None);
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("notify me"));
        // on the rail the list is the server's own levels
        assert!(matches!(app.chores.first().map(|(_, action)| action), Some(Action::Chore(Chore::ServerNews(..)))));
        app.overlay = None;
        // on a channel the same key opens that channel's levels instead
        app.focus = Pane::Channels;
        app.channel_index = 1;
        app.loaded_channel = Some("900000000000000001".to_owned());
        assert_eq!(open_server_levels(&mut app), Action::None);
        assert!(matches!(app.chores.first().map(|(_, action)| action), Some(Action::Chore(Chore::ChannelNews(..)))));
    }

    #[test]
    fn the_pin_key_pins_the_post_under_the_keys() {
        use janem_discord::{ChannelId, Chore};
        let mut app = main_app();
        // the chord is ctrl+x f, and the keymap knows it under that name
        assert_eq!(app.keymap.chord("ctrl+x", 'f'), Some(crate::keymap::Binding::PinPost));
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.post_index = 0;
        let post: u64 = app.snapshot.posts.first().expect("a post in the fixture").id.parse().expect("a post id");
        // a post with no pin on it gets one, and the line says which way it went
        assert_eq!(pin_post_under_keys(&mut app), Action::Chore(Chore::PinPost(ChannelId(post), true)));
        assert_eq!(app.notice.as_deref(), Some("pinning the post"));
        // and the row that does the same thing says the key beside it
        let row = Action::Chore(Chore::PinPost(ChannelId(post), true));
        assert_eq!(key_beside(&app, &row, "pin in the forum").as_deref(), Some("ctrl+x f"));
    }

    #[test]
    fn a_row_the_account_may_not_use_is_offered_dimmed_with_the_reason() {
        use janem_discord::{permission, Standing};
        let mut app = main_app();
        app.snapshot.guilds[app.guild_index].id = "10".to_owned();
        // a thread somebody else started, in a server where this account moderates nothing
        app.focus = Pane::Messages;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        app.granted = Some(permission::VIEW | permission::CONNECT);
        app.standings.insert(77, Standing::default());
        open_chores(&mut app);
        let words: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        // the row is there to be read: a list that drops it says the option does not exist
        assert!(words.iter().any(|row| row == "lock"), "{words:?}");
        let why = |app: &App, row: &str| {
            app.dim_chores.iter().find(|(words, _)| words == row).map(|(_, why)| why.clone())
        };
        assert_eq!(
            why(&app, "lock").as_deref(),
            Some("only a moderator can do that to this thread"),
            "{:?}",
            app.dim_chores
        );
        // what anybody may do is not dimmed for the company it keeps
        assert_eq!(why(&app, "follow this thread"), None, "{:?}", app.dim_chores);
        // the other kind of faint row sits in the same list and gives its own reason: this
        // account follows nothing here, so stopping is what it already is
        assert_eq!(
            why(&app, "stop following").as_deref(),
            Some("that is what it already is"),
            "{:?}",
            app.dim_chores
        );
        // and picking it says which kind of faint row it is, rather than doing nothing at all
        let overlay = app.overlay.as_mut().expect("the list is up");
        overlay.selected = overlay.items.iter().position(|item| item.label == "lock").expect("the row is pickable-looking");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.notice.as_deref(), Some("only a moderator can do that to this thread"));
        // with the word that lets it moderate, the same row is an ordinary one
        app.notice = None;
        app.granted = Some(permission::VIEW | permission::CONNECT | permission::MANAGE_THREADS);
        open_chores(&mut app);
        assert_eq!(why(&app, "lock"), None, "{:?}", app.dim_chores);
    }

    #[test]
    fn a_row_that_would_change_nothing_is_offered_dimmed() {
        use janem_discord::Standing;
        let mut app = main_app();
        app.snapshot.guilds[app.guild_index].id = "10".to_owned();
        let rows = |app: &mut App| {
            open_chores(app);
            app.overlay = None;
            app.chores.iter().map(|(words, _)| words.clone()).collect::<Vec<_>>()
        };
        let has = |rows: &[String], words: &str| rows.iter().any(|row| row == words);
        app.focus = Pane::Guilds;
        // nothing is known, so nothing is left out
        let all = rows(&mut app);
        assert!(has(&all, "unmute") && has(&all, "mute for") && has(&all, "notify me"), "{all:?}");
        app.standings.insert(10, Standing { level: Some(2), ..Standing::default() });
        let now = rows(&mut app);
        // the row is still there, because a list that hides it says the option does not exist:
        // it is marked as the one that would change nothing
        assert!(has(&now, "unmute") && has(&now, "mute for") && has(&now, "notify me"), "{now:?}");
        assert!(app.dim_chores.iter().any(|(words, _)| words == "unmute"), "{:?}", app.dim_chores);
        app.standings.insert(10, Standing { muted: true, ..Standing::default() });
        let now = rows(&mut app);
        // the row says the quiet is on, and the lengths do not pretend to know which one it was
        assert!(has(&now, "unmute") && has(&now, "mute for (muted now)"), "{now:?}");
        // and it says it on the screen, not only in the list it was built into
        open_chores(&mut app);
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("mute for (muted now)"), "the row should say it on screen:\n{frame}");
        app.overlay = None;

        app.focus = Pane::Messages;
        app.thread_open = Some(("22".to_owned(), "fans".to_owned()));
        app.standings.insert(22, Standing { followed: true, locked: true, level: Some(1), ..Standing::default() });
        let now = rows(&mut app);
        for words in ["stop following", "close the thread", "unlock", "pin in the forum", "tell me when it moves"] {
            assert!(has(&now, words), "{words}: {now:?}");
        }
        // the ones about what is already so are still there to be read, marked as such
        for words in ["follow this thread", "reopen the thread", "lock", "unpin from the forum"] {
            assert!(has(&now, words), "{words}: {now:?}");
            assert!(app.dim_chores.iter().any(|(said, _)| said == words), "{words} should be dim: {:?}", app.dim_chores);
        }
        app.standings.insert(22, Standing { quiet: Some(1440), pace: 60, ..Standing::default() });
        let now = rows(&mut app);
        for words in ["close after a day of quiet (now)", "close after a week of quiet", "a minute between messages (now)"] {
            assert!(has(&now, words), "{words}: {now:?}");
        }
        // a closed one has to be opened before anything else about it changes
        app.standings.insert(22, Standing { closed: true, locked: true, ..Standing::default() });
        let now = rows(&mut app);
        assert!(has(&now, "reopen the thread") && has(&now, "delete the thread"), "{now:?}");
        for words in ["unlock", "pin in the forum", "close after a week of quiet", "a minute between messages"] {
            assert!(!has(&now, words), "{words}: {now:?}");
        }
        // somebody who looks after nothing here closes their own and no other: a row they may
        // not use stays in the list to be read, faint, rather than being dropped
        app.granted = Some(janem_discord::permission::VIEW | janem_discord::permission::SEND);
        let closed = |mine, closed, locked| Standing { mine, closed, locked, ..Standing::default() };
        let dim = |app: &App, words: &str| app.dim_chores.iter().any(|(said, _)| said == words);
        for (stands, words, offered) in [
            (closed(false, false, false), "close the thread", false),
            (closed(true, false, false), "close the thread", true),
            (closed(true, false, false), "close after a day of quiet", true),
            (closed(true, false, false), "a minute between messages", false),
            (closed(false, true, false), "reopen the thread", true),
            (closed(true, true, true), "reopen the thread", false),
        ] {
            app.standings.insert(22, stands);
            let now = rows(&mut app);
            // the row is always there; `offered` says whether it can be picked or is faint
            assert!(has(&now, words), "{words}, {stands:?}: {now:?}");
            assert_eq!(!dim(&app, words), offered, "{words}, {stands:?}: {:?}", app.dim_chores);
        }
    }

    #[test]
    fn what_is_told_goes_by_what_was_asked_for() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (tell, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        app.focused = false;
        let apply = |name: &str, body: serde_json::Value| cache.writer().write().unwrap().apply(name, &body).unwrap();
        apply("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home", "member_count": 3,
            "default_message_notifications": 1, "roles": [{ "id": "10", "name": "@everyone", "permissions": "1024" }],
            "channels": [{ "id": "21", "type": 0, "name": "general" }] }] }));
        live.pump(&mut app);
        app.take_notes();
        let said = |live: &mut Live, app: &mut App, id: &str, named: bool| {
            let mentions = if named { json!([{ "id": "1", "username": "me" }]) } else { json!([]) };
            let body = json!({ "id": id, "channel_id": "21", "content": "**hi**", "timestamp": "2024-01-01T00:00:00+00:00",
                "author": { "id": "9", "username": "sam" }, "mentions": mentions });
            apply("MESSAGE_CREATE", body.clone());
            let message = Box::new(serde_json::from_value(body).unwrap());
            tell.try_send(janem_discord::ClientEvent::MessageCreated { channel_id: janem_discord::ChannelId(21), message }).unwrap();
            live.dirty = true;
            live.pump(app);
            app.take_notes().into_iter().map(|note| (note.title, note.body)).collect::<Vec<_>>()
        };
        let one = [("sam in #general".to_owned(), "hi".to_owned())];
        let choose = |level: u8| {
            let body = json!({ "guild_id": "10", "message_notifications": level });
            cache.writer().write().unwrap().apply("USER_GUILD_SETTINGS_UPDATE", &body).unwrap();
        };
        assert!(said(&mut live, &mut app, "101", false).is_empty());
        assert_eq!(said(&mut live, &mut app, "102", true), one);
        choose(0);
        assert_eq!(said(&mut live, &mut app, "103", false), one);
        assert_eq!(said(&mut live, &mut app, "104", true), one, "and once, not twice");
        choose(2);
        assert!(said(&mut live, &mut app, "105", true).is_empty());
        assert!(app.snapshot.inbox.iter().any(|row| row.message_id == "105"), "it is still in the inbox");
    }

    #[test]
    fn a_reply_that_is_refused_is_still_a_reply_and_does_not_leave_its_channel() {
        let mut app = main_app();
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        wanted_channel(&mut app);
        let channel = app.composer_channel().unwrap();
        let to = Some(("42".to_owned(), "wren".to_owned()));
        app.reply_to = to.clone();
        assert_eq!(app.answering("n1"), Some(janem_discord::MessageId(42)));
        assert!(app.reply_to.is_none());
        app.sending_text.push(("n1".to_owned(), channel, "yes".to_owned()));
        app.text_refused("n1");
        assert_eq!((app.reply_to.clone(), app.composer.as_str()), (to.clone(), "yes"));
        // one that landed is over
        app.answering("n2");
        app.text_accepted("n2");
        assert!(app.sending_replies.is_empty());
        // and going somewhere else lets go of what was being answered
        app.reply_to = to;
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        wanted_channel(&mut app);
        assert!(app.reply_to.is_none());
    }

    #[test]
    fn a_link_to_a_message_is_gone_to_here_and_any_other_is_for_the_browser() {
        let mut app = main_app();
        app.guild_index = 1;
        let guild = app.snapshot.guilds[1].id.clone();
        app.snapshot.channels[1].id = "700".to_owned();
        let link = format!("https://ptb.discord.com/channels/{guild}/700/800?x=1");
        assert_eq!(open_link(&mut app, link), Action::SelectChannel("700".to_owned()));
        assert_eq!(app.jump_to, Some(("700".to_owned(), "800".to_owned())));
        // a server this account is not in, a page that is not a place, and somebody else's site
        for url in [
            "https://discord.com/channels/999999/700/800".to_owned(),
            "https://discord.com/channels/@me".to_owned(),
            "https://discord.com/developers/docs".to_owned(),
            format!("https://discord.com.example.org/channels/{guild}/700/800"),
        ] {
            assert_eq!(open_link(&mut app, url.clone()), Action::OpenUrl { url });
        }
        assert_eq!(place_in("https://discord.com/channels/@me/5/6"), Some(("dm", "5", Some("6"))));
    }

    #[test]
    fn a_link_copied_in_a_conversation_is_one_discord_knows() {
        let mut app = main_app();
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").unwrap();
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        app.message_index = 0;
        assert!(message_link(&app).unwrap().starts_with("https://discord.com/channels/@me/"));
    }

    #[test]
    fn a_menu_stays_about_what_it_was_opened_on() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        app.enter_main();
        let hear = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).unwrap();
        };
        let person = |id: &str, name: &str| json!({ "guild_id": "10", "roles": [], "user": { "id": id, "username": name } });
        hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home",
            "channels": [{ "id": "11", "type": 0, "name": "talk" }],
            "members": [person("7", "wren"), person("8", "zed")] }] }));
        let say = |id: &str| hear("MESSAGE_CREATE", json!({ "id": id, "channel_id": "11", "guild_id": "10",
            "author": { "id": "9", "username": "orry" }, "content": id, "timestamp": "2026-01-01T00:00:00+00:00" }));
        let turn = |live: &mut Live, app: &mut App| {
            for _ in 0..2 {
                sender.try_send(janem_discord::ClientEvent::Moved).unwrap();
                (live.rebuilt, live.people) = (None, None);
                live.pump(app);
            }
        };
        say("51");
        turn(&mut live, &mut app);
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "10").unwrap();
        turn(&mut live, &mut app);

        // the menu is on the newest message when somebody says something newer
        app.open_overlay(OverlayKind::Actions);
        say("52");
        turn(&mut live, &mut app);
        assert_eq!(app.selected_message().unwrap().id, "51");
        // the message goes, and the menu goes with it
        hear("MESSAGE_DELETE", json!({ "id": "51", "channel_id": "11", "guild_id": "10" }));
        turn(&mut live, &mut app);
        assert!(app.overlay.is_none() && app.notice.is_some());

        // a card is about one person, and the list is sorted again under it
        let on = |app: &App| app.snapshot.members[app.member_index].id.clone();
        app.member_index = app.snapshot.members.iter().position(|row| row.id == "8").unwrap();
        app.open_overlay(OverlayKind::Profile);
        for id in ["2", "3", "4"] {
            hear("GUILD_MEMBER_ADD", person(id, &format!("a{id}")));
            let here = json!({ "guild_id": "10", "status": "online", "user": { "id": id } });
            hear("PRESENCE_UPDATE", here);
        }
        turn(&mut live, &mut app);
        assert_eq!(app.snapshot.members.len(), 5);
        assert_eq!(on(&app), "8");
        hear("GUILD_MEMBER_REMOVE", json!({ "guild_id": "10", "user": { "id": "8" } }));
        turn(&mut live, &mut app);
        assert!(app.overlay.is_none(), "whoever left has no card to pick from");
    }

    #[test]
    fn an_edit_starts_from_what_was_written_and_gives_the_box_back() {
        let mut app = main_app();
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        wanted_channel(&mut app);
        app.message_index = 0;
        app.snapshot.messages[0].mine = true;
        app.snapshot.messages[0].body = "see you at 5:00 PM".to_owned();
        app.snapshot.messages[0].written = Some("see you at <t:1700000000:t>".to_owned());
        // saved, and then given up on: either way what was half written comes back
        for last in [KeyCode::Enter, KeyCode::Esc] {
            app.composer = "half a thought".to_owned();
            app.editing = false;
            edit_selected(&mut app);
            assert_eq!(app.composer, "see you at <t:1700000000:t>");
            let done = handle_key(&mut app, key(last));
            if last == KeyCode::Enter {
                assert!(matches!(done, Action::Edit { body, .. } if body == "see you at <t:1700000000:t>"));
            }
            assert_eq!(app.composer, "half a thought");
            assert!(app.edit_target.is_none() && app.drafts.is_empty());
        }
    }

    #[test]
    fn people_are_who_they_are_and_not_what_they_are_called() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        app.enter_main();
        let me = json!({ "id": "1", "username": "sam" });
        let role = |id: &str, position: u8, color: u32| json!({ "id": id, "name": id, "position": position,
            "color": color, "permissions": "1024" });
        cache.writer().write().unwrap().apply("READY", &json!({ "user": me, "guilds": [{ "id": "10", "name": "home",
            "channels": [{ "id": "11", "type": 0, "name": "talk" }],
            "roles": [role("10", 0, 0), role("5", 1, 0x00ff00), role("6", 2, 0xff0000), role("7", 3, 0)],
            "members": [{ "roles": [], "nick": "captain", "user": me },
                { "roles": ["5", "7", "6"], "nick": "sam", "user": { "id": "9", "username": "wren" } }] }] })).unwrap();
        for (id, from) in [("51", json!({ "id": "9", "username": "wren" })), ("52", me)] {
            cache.writer().write().unwrap().apply("MESSAGE_CREATE", &json!({ "id": id, "channel_id": "11",
                "guild_id": "10", "author": from, "content": "@everyone hi", "mention_everyone": true,
                "timestamp": "2026-01-01T00:00:00+00:00" })).unwrap();
        }
        for _ in 0..3 {
            if let Some(at) = app.snapshot.guilds.iter().position(|row| row.id == "10") {
                app.guild_index = at;
            }
            sender.try_send(janem_discord::ClientEvent::Moved).unwrap();
            live.rebuilt = None;
            live.pump(&mut app);
        }
        let said: Vec<_> = app.snapshot.messages.iter().map(|row| (row.author.as_str(), row.mine)).collect();
        assert_eq!(said, [("sam", false), ("captain", true)], "each by the name they have here");
        assert_eq!(app.snapshot.messages.iter().map(|row| row.mentions_me).collect::<Vec<_>>(), [true, false]);
        assert_eq!(app.last_mine().unwrap().0, "52");
        // the card that offers to change things is this account's own
        for (id, offered) in [("1", true), ("9", false)] {
            app.member_index = app.snapshot.members.iter().position(|row| row.id == id).unwrap();
            app.open_overlay(OverlayKind::Profile);
            let items = &app.overlay.as_ref().unwrap().items;
            assert_eq!(items.iter().any(|item| item.label == "change your name"), offered);
        }
        let color = app.snapshot.members[app.member_index].role_color;
        assert_eq!(color, Some((255, 0, 0)), "the highest role that has a colour");
    }

    #[test]
    fn a_thread_row_says_how_much_is_in_it_and_how_many_are_in_it() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Threads);
        let overlay = app.overlay.as_ref().expect("the list is up");
        let said = |name: &str| {
            overlay
                .items
                .iter()
                .find(|item| item.label.ends_with(name))
                .and_then(|item| item.description.clone())
                .unwrap_or_else(|| panic!("{name} is not in the list: {:?}", overlay.items))
        };
        assert!(
            said("the homelab box")
                .starts_with("unread in #general, 14 messages, 3 people, 4 reactions. the homelab box is back up"),
            "{:?}",
            said("the homelab box")
        );
        // one of each is said in the singular, not as "1 messages"
        assert!(said("fan noise").starts_with("in #off-topic, 1 message, 1 person"), "{:?}", said("fan noise"));
        // a post says the tags its forum put on it, by name
        assert!(
            said("how do i ship a card").starts_with("in #showcase, 3 messages, 2 people, tagged [ship it], 1 reaction"),
            "{:?}",
            said("how do i ship a card")
        );
        // a thread the server said nothing about says nothing, rather than saying zero
        app.snapshot.threads[0].messages = None;
        app.snapshot.threads[0].people = None;
        app.snapshot.threads[0].reactions = 0;
        app.open_overlay(OverlayKind::Threads);
        let overlay = app.overlay.as_ref().unwrap();
        let bare = overlay.items.iter().find(|item| item.label.ends_with("the homelab box")).unwrap();
        assert_eq!(
            bare.description.as_deref(),
            Some("unread in #general. the homelab box is back up, finally, moved to the other switch, and the fan is quieter than it was")
        );
    }

    #[test]
    fn of_two_threads_with_one_name_the_one_picked_is_opened() {
        for kind in [OverlayKind::Threads, OverlayKind::Switcher] {
            let mut app = main_app();
            let parent = app.snapshot.channels.iter().find(|row| !row.is_category).unwrap().id.clone();
            app.snapshot.threads = ["31", "32"]
                .map(|id| crate::app::ThreadRow {
                    id: id.to_owned(),
                    name: "help".to_owned(),
                    parent: "general".to_owned(),
                    parent_id: parent.clone(),
                    unread: false,
                    last: id.to_owned(),
                    last_words: String::new(),
                    messages: None,
                    people: None,
                    tags: Vec::new(),
                    reactions: 0,
                })
                .into();
            for id in ["31", "32"] {
                app.open_overlay(kind);
                let overlay = app.overlay.as_mut().unwrap();
                let key_of = format!("thread:{id}");
                let rows = overlay.filtered();
                overlay.selected = rows.iter().position(|item| item.key.as_ref() == Some(&key_of)).unwrap();
                let opened = handle_key(&mut app, key(KeyCode::Enter));
                assert!(matches!(opened, Action::OpenThread { id: got, .. } if got == id));
                app.thread_open = None;
            }
            // and the id is for the program to read, not for people
            app.open_overlay(kind);
            assert!(!crate::dump_frame(&app, 120, 40).contains("thread:3"));
        }
    }

    #[test]
    fn an_answer_nobody_is_waiting_for_opens_nothing() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        let here = janem_discord::ChannelId(77);
        let pins = || janem_discord::ClientEvent::Pins { channel_id: here, messages: Vec::new() };
        let found = |query: &str| janem_discord::ClientEvent::SearchResults {
            nonce: String::new(),
            channel_id: here,
            query: query.to_owned(),
            messages: Vec::new(),
        };
        let gifs =
            || janem_discord::ClientEvent::Gifs { nonce: String::new(), query: String::new(), gifs: Vec::new() };
        // the list that comes after pinning a message, a search and a gif search given up on
        for late in [pins(), found("up"), gifs()] {
            sender.try_send(late).unwrap();
            live.pump(&mut app);
            assert!(app.overlay.is_none());
        }
        // and the one that was asked for does open, in the thread it was asked for in
        let asked = handle_key(&mut app, key(KeyCode::Char('P')));
        assert_eq!(asked, Action::FetchPins { channel: "77".to_owned() });
        sender.try_send(pins()).unwrap();
        live.pump(&mut app);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Pins));
        // what was found for half a word does not replace what is there for the whole of it
        app.open_overlay(OverlayKind::Search);
        app.overlay.as_mut().unwrap().query = "upstairs".to_owned();
        app.snapshot.search_results = vec![("5".to_owned(), "wren: upstairs".to_owned())];
        sender.try_send(found("up")).unwrap();
        live.pump(&mut app);
        assert_eq!(app.snapshot.search_results.len(), 1);
        sender.try_send(found("upstairs")).unwrap();
        live.pump(&mut app);
        assert!(app.snapshot.search_results.is_empty());
    }

    /// a test inserted above another one takes the attribute that sat above it, and the one
    /// below stops running without anything failing. this reads this file and fails when a
    /// function that looks like a test has nothing above it, so a lost attribute is a red
    /// suite rather than a quiet one
    #[test]
    fn a_thread_row_keeps_the_whole_of_what_was_last_said() {
        let mut app = main_app();
        let long = "the homelab box is back up, finally, moved to the other switch, and the fan is quieter than it was";
        if let Some(thread) = app.snapshot.threads.first_mut() {
            thread.last_words = long.to_owned();
        }
        app.open_overlay(OverlayKind::Threads);
        let said = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.first())
            .and_then(|item| item.description.clone())
            .unwrap_or_default();
        assert!(said.contains(long), "the row should carry all of it: {said:?}");
    }

    #[test]
    fn a_found_list_only_says_where_its_own_search_looked() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        let rows = || {
            vec![janem_discord::Row {
                text: "agneya: the homelab box".to_owned(),
                ..Default::default()
            }]
        };
        // the search across the server went out, and its answer comes back
        app.answers_wanted = Some("this server".to_owned());
        sender.try_send(janem_discord::ClientEvent::Answer { rows: rows() }).unwrap();
        live.pump(&mut app);
        assert_eq!(app.answers_scope.as_deref(), Some("this server"));
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(),
            Some("found in this server")
        );
        // and a question asked after it does not inherit where the search looked
        app.close_overlay();
        sender.try_send(janem_discord::ClientEvent::Answer { rows: rows() }).unwrap();
        live.pump(&mut app);
        assert_eq!(app.answers_scope, None);
        assert_ne!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(),
            Some("found in this server")
        );
    }

    #[test]
    fn every_test_in_this_file_keeps_its_attribute() {
        let source = include_str!("run.rs");
        let lines: Vec<&str> = source.lines().collect();
        let mut loose: Vec<String> = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            // a test is a function of no arguments that gives nothing back, written at the
            // top of the tests module rather than inside one
            let Some(name) = line.strip_prefix("    fn ").and_then(|rest| rest.strip_suffix("() {")) else {
                continue;
            };
            // an attribute is above it when it is declared; a blank line means the attribute
            // that was there was taken by the test before
            if at == 0 || !lines[at - 1].trim().is_empty() {
                continue;
            }
            loose.push(name.to_owned());
        }
        assert!(
            loose.is_empty(),
            "these look like tests with no #[test] above them: {loose:?}"
        );
    }

    #[test]
    fn the_call_card_can_mute_the_person_it_has_picked() {
        let mut app = main_app();
        // a server mute carries the server's id, and the mock's ids are names
        if let Some(at) = app.snapshot.guilds.iter().position(|row| row.id != "dm") {
            app.snapshot.guilds[at].id = "1".to_owned();
            app.guild_index = at;
        }
        app.voice = app.snapshot.channels.first().map(|row| row.id.clone());
        app.voice_members = vec![
            crate::app::VoiceRow::new("7".into(), "agneya".into(), false, false),
            crate::app::VoiceRow::new("8".into(), "orry".into(), true, false),
        ];
        app.open_overlay(OverlayKind::CallAudio);
        app.voice_index = 0;
        // the key that mutes in the channel list mutes here too, and it says what it did
        match handle_key(&mut app, key(KeyCode::Char('m'))) {
            Action::Chore(janem_discord::Chore::ServerMute(guild, user, on)) => {
                assert_eq!(user.0, 7);
                assert!(on, "the first person is not muted yet");
                assert_eq!(guild.0.to_string(), app.selected_guild().map(|row| row.id.clone()).unwrap_or_default());
            }
            other => panic!("{other:?} notice={:?}", app.notice),
        }
        assert_eq!(app.notice.as_deref(), Some("muted agneya"));
        // and on somebody already muted it takes the mute off
        app.voice_index = 1;
        match handle_key(&mut app, key(KeyCode::Char('m'))) {
            Action::Chore(janem_discord::Chore::ServerMute(_, user, on)) => {
                assert_eq!(user.0, 8);
                assert!(!on, "the second person is muted already");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(app.notice.as_deref(), Some("unmuted orry"));
    }

    #[test]
    fn a_name_typed_in_letters_that_are_apart_is_still_found() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Switcher);
        for letter in "gnrl".chars() {
            handle_key(&mut app, key(KeyCode::Char(letter)));
        }
        let found = |app: &crate::app::App| -> Vec<String> {
            app.overlay
                .as_ref()
                .map(|overlay| overlay.filtered().iter().map(|item| item.label.clone()).collect())
                .unwrap_or_default()
        };
        assert!(
            found(&app).iter().any(|label| label.contains("general")),
            "gnrl should find general: {:?}",
            found(&app)
        );
        // a word that is not in the name at all still finds nothing
        for _ in 0..4 {
            handle_key(&mut app, key(KeyCode::Backspace));
        }
        for letter in "zzz".chars() {
            handle_key(&mut app, key(KeyCode::Char(letter)));
        }
        assert!(found(&app).is_empty(), "zzz should find nothing: {:?}", found(&app));
    }

    #[test]
    fn delete_clears_the_downloads_that_are_finished() {
        let mut app = main_app();
        app.downloads = vec![
            crate::app::DownloadRow { name: "cron.log".to_owned(), state: crate::app::DownloadState::Fetching { got: 0, total: None } },
            crate::app::DownloadRow {
                name: "sample.png".to_owned(),
                state: crate::app::DownloadState::Saved("/downloads/sample.png".to_owned()),
            },
            crate::app::DownloadRow {
                name: "notes.zip".to_owned(),
                state: crate::app::DownloadState::Failed("no room on the disk".to_owned()),
            },
        ];
        app.open_overlay(OverlayKind::Downloads);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.items.len()), Some(3));
        assert_eq!(handle_key(&mut app, key(KeyCode::Delete)), Action::None);
        // the one still coming stays, because it is still news
        let names: Vec<String> =
            app.overlay.as_ref().map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect()).unwrap_or_default();
        assert_eq!(names, ["cron.log"]);
        assert_eq!(app.notice.as_deref(), Some("2 finished downloads cleared"));
        // and with nothing left to clear it says so rather than doing nothing at all
        assert_eq!(handle_key(&mut app, key(KeyCode::Delete)), Action::None);
        assert_eq!(app.notice.as_deref(), Some("nothing finished to clear"));
    }

    #[test]
    fn the_search_box_can_ask_the_whole_server() {
        let mut app = main_app();
        // the id a real account's channel has is a number, and the ask carries one: the mock's
        // ids are names so the frames read
        if let Some(at) = app.snapshot.channels.iter().position(|row| !row.is_category) {
            app.snapshot.channels[at].id = "7".to_owned();
            app.channel_index = at;
        }
        app.open_overlay(OverlayKind::Search);
        // as the words are typed it is the channel that is asked
        for letter in "ups".chars() {
            handle_key(&mut app, key(KeyCode::Char(letter)));
        }
        assert_eq!(app.search_scope, crate::app::SearchScope::Channel);
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('t'))), Action::Search { .. }));
        // tab turns it to the whole server, and then nothing is asked until enter
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.search_scope, crate::app::SearchScope::Server);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('a'))), Action::None);
        // the box says what it will ask before it asks it
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("search everywhere"), "the box should say it is asking the server:\n{frame}");
        let asked = handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            matches!(&asked, Action::Ask(janem_discord::Ask::Search { words, .. }) if words == "upsta"),
            "asked={asked:?} all={} kind={:?} notice={:?}",
            app.search_scope == crate::app::SearchScope::Server,
            app.overlay.as_ref().map(|overlay| overlay.kind),
            app.notice
        );
        assert!(app.overlay.is_none(), "the box closes as the question goes out");
        // the scope rides with the ask, and the answer to it is what puts it on the list
        assert_eq!(app.answers_wanted.as_deref(), Some("this server"));
        // a box opened again still asks the server, so it says so rather than the channel
        app.open_overlay(OverlayKind::Search);
        let title = app.overlay.as_ref().and_then(|overlay| overlay.title.clone());
        assert_eq!(title.as_deref(), Some("search everywhere"));
        // and turning it round the people and back says the channel again
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.search_scope, crate::app::SearchScope::People);
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.search_scope, crate::app::SearchScope::Channel);
        app.open_overlay(OverlayKind::Search);
        let title = app.overlay.as_ref().and_then(|overlay| overlay.title.clone());
        assert!(title.as_deref() != Some("search everywhere"), "{title:?}");
    }

    #[test]
    fn the_search_box_can_be_turned_to_the_people() {
        let mut app = main_app();
        let name = app.snapshot.members[0].name.clone();
        let first = name.chars().next().expect("a name has letters");
        app.open_overlay(OverlayKind::Search);
        // the channel, then the server, then the people
        let _ = handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        let overlay = app.overlay.as_ref().expect("the box is up");
        assert_eq!(overlay.title.as_deref(), Some("search the people"));
        assert!(overlay.items.iter().any(|item| item.label == name), "{:?}", overlay.items.len());
        // typing narrows the list here rather than asking discord for anything
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(first))), Action::None);
        let needle = first.to_lowercase().to_string();
        let overlay = app.overlay.as_ref().expect("the box is up");
        assert!(
            overlay.items.iter().all(|item| item.label.to_lowercase().contains(&needle)),
            "{:?}",
            overlay.items.iter().map(|item| item.label.clone()).collect::<Vec<_>>()
        );
        assert!(overlay.items.iter().any(|item| item.label == name), "the one typed is still there");
        // and the one picked is opened rather than jumped to
        let overlay = app.overlay.as_mut().expect("the box is up");
        overlay.selected = overlay.items.iter().position(|item| item.label == name).expect("the row");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let opened = app.overlay.as_ref().expect("the rows about them");
        assert_eq!(opened.kind, OverlayKind::RowActions);
        assert_eq!(opened.title.as_deref(), Some(format!("do what to {name}").as_str()));
    }

    #[test]
    fn the_rows_about_somebody_are_one_key_each() {
        let mut app = main_app();
        let (id, name) = {
            let member = &app.snapshot.members[0];
            (janem_discord::UserId(member.id.parse().expect("an id")), member.name.clone())
        };
        open_person(&mut app, id, &name);
        let overlay = app.overlay.as_ref().expect("the rows about them");
        assert_eq!(overlay.kind, OverlayKind::RowActions);
        // and the list says who it is about rather than only what can be done
        assert_eq!(overlay.title.as_deref(), Some(format!("do what to {name}").as_str()), "{:?}", overlay.title);
        assert!(overlay.items.len() > 2, "there should be several rows to pick from");
        // every row has a key, and the numbers run down the list in order
        let keys: Vec<Option<&str>> = overlay.items.iter().map(|item| item.key.as_deref()).collect();
        assert_eq!(keys, [Some("1"), Some("2"), Some("3"), Some("4"), Some("5"), Some("6"), Some("7")][..keys.len()].to_vec(), "{keys:?}");
        // and the number does what the row says rather than only saying it
        let wanted = app.chores[1].1.clone();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('2'))), wanted);
    }

    #[test]
    fn a_conversation_row_says_whether_it_closes_or_leaves() {
        let mut app = main_app();
        // stand on the conversations, with the one being read in the channel list
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms row on the rail");
        let conversation = app.snapshot.dms[0].clone();
        app.snapshot.channels = vec![conversation];
        app.channel_index = 0;
        app.snapshot.party.clear();
        let rows = |app: &App| chores(app).into_iter().map(|(words, _)| words).collect::<Vec<_>>();
        // one person on the other end is a dm, and the row says that is what it closes
        let one = rows(&app);
        assert!(one.iter().any(|row| row == "close the dm"), "{one:?}");
        assert!(!one.iter().any(|row| row == "leave the group"), "{one:?}");
        // more than one is a group, and the same call is named for what it does there
        app.snapshot.party = app.snapshot.members.iter().take(2).cloned().collect();
        let many = rows(&app);
        assert!(many.iter().any(|row| row == "leave the group"), "{many:?}");
        assert!(!many.iter().any(|row| row == "close the dm"), "{many:?}");
    }

    #[test]
    fn a_quiet_of_a_set_length_says_when_it_ends() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.snapshot.guilds[app.guild_index].id = "10".to_owned();
        let until = 1_700_000_000_000 + 42 * 60 * 1000;
        app.standings.insert(
            10,
            janem_discord::Standing { muted: true, muted_until: Some(until), ..janem_discord::Standing::default() },
        );
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        let row = rows.iter().find(|row| row.starts_with("mute for")).expect("the row");
        assert!(row.starts_with("mute for (until "), "the row says when it ends: {row:?}");
        // and it says it on the screen, not only in the list it was built into
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("mute for (until "), "the row should say it on screen:\n{frame}");
    }

    #[test]
    fn the_call_card_closes_on_the_key_it_says_it_does() {
        let mut app = main_app();
        app.voice_members = vec![crate::app::VoiceRow::new("7".into(), "agneya".into(), false, false)];
        app.open_overlay(OverlayKind::CallAudio);
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("esc close"), "the card says escape closes it:\n{frame}");
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none(), "escape has to do what the card says");
    }

    #[test]
    fn the_rooms_somebody_can_be_moved_to_are_a_step_of_their_own() {
        let mut app = main_app();
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "1").expect("a server row");
        app.focus = Pane::Channels;
        let room = |id: &str, name: &str| crate::app::ChannelRow { closed: false,
            id: id.to_owned(),
            name: name.to_owned(),
            is_category: false,
            is_voice: true,
            is_forum: false,
            is_news: false,
            is_stage: false, is_group: false,
            unread: false,
            mentions: 0,
            slow_mode: 0,
            around: None,
        };
        app.snapshot.channels = vec![room("6", "lounge"), room("7", "study")];
        app.channel_index = 0;
        app.voice = Some("6".to_owned());
        app.voice_members = vec![crate::app::VoiceRow {
            hush: Default::default(),
            user_id: "7".to_owned(),
            name: "rohan".to_owned(),
            muted: false,
            deaf: false,
            local_muted: false,
            gain: 100,
            speaking: true,
            stream: false,
            video: false,
        }];
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(rows.iter().any(|row| row == "move rohan"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.starts_with("move rohan to")), "the rooms are not in the first list: {rows:?}");
        // the row opens the rooms, and a room picked is the move it says
        let at = rows.iter().position(|row| row == "move rohan").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(one))), Action::None);
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("move rohan"));
        let rooms: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert_eq!(rooms, vec!["study".to_owned()], "{rooms:?}");
        // the move asks first, like every other write that is hard to undo, so the room picked
        // is a question rather than the move
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('1'))),
            Action::None,
            "the question comes first"
        );
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        let yes = labels
            .iter()
            .find(|label| label.starts_with("yes,"))
            .cloned()
            .unwrap_or_else(|| panic!("a yes is offered: {labels:?}"));
        let answer = crate::app::OverlayItem {
            label: yes,
            key: None,
            description: None,
        };
        let said = pick_chore(&mut app, Some(&answer));
        assert!(
            matches!(said, Action::Chore(janem_discord::Chore::Move(_, _, Some(to))) if to.0 == 7),
            "{said:?}"
        );
    }

    #[test]
    fn a_threads_levels_are_a_step_of_their_own() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.thread_open = Some(("22".to_owned(), "fans".to_owned()));
        app.standings.insert(22, janem_discord::Standing { level: Some(1), ..janem_discord::Standing::default() });
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(rows.iter().any(|row| row == "tell me when it moves"), "{rows:?}");
        assert!(!rows.iter().any(|row| row == "tell me mentions only"), "the levels are not in the first list: {rows:?}");
        // the row opens the levels, and the one that holds says so
        let at = rows.iter().position(|row| row == "tell me when it moves").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(one))), Action::None);
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(),
            Some("tell me when it moves")
        );
        let levels: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(levels.iter().any(|row| row == "mentions only (now)"), "{levels:?}");
        // escape goes back to the thread's own list, with its own rows
        handle_key(&mut app, key(KeyCode::Esc));
        let overlay = app.overlay.as_ref().expect("the list it came from");
        assert_eq!(overlay.kind, OverlayKind::RowActions);
        assert!(app.chores.iter().any(|(words, _)| words == "close the thread"), "{:?}", app.chores);
        // and a level picked is the level it says
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        let at = rows.iter().position(|row| row == "tell me when it moves").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        handle_key(&mut app, key(KeyCode::Char(one)));
        let levels: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        let everything = levels.iter().position(|row| row == "everything").expect("the row");
        let two = char::from(b'1' + u8::try_from(everything).expect("a row near the top"));
        let said = handle_key(&mut app, key(KeyCode::Char(two)));
        assert!(matches!(said, Action::Chore(janem_discord::Chore::ThreadNews(_, 2))), "{said:?}");
    }

    #[test]
    fn the_news_levels_are_a_step_of_their_own() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "1").expect("a server row");
        app.standings.insert(1, janem_discord::Standing { level: Some(2), ..janem_discord::Standing::default() });
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(rows.iter().any(|row| row == "notify me"), "{rows:?}");
        assert!(!rows.iter().any(|row| row == "notify me of nothing"), "the levels are not in the first list: {rows:?}");
        // the row opens the levels, and the one that holds says so
        let at = rows.iter().position(|row| row == "notify me").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(one))), Action::None);
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("notify me"));
        let levels: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(levels.iter().any(|row| row == "nothing (now)"), "{levels:?}");
        // and a level picked is the level it says
        let nothing = levels.iter().position(|row| row == "nothing (now)").expect("the row");
        let two = char::from(b'1' + u8::try_from(nothing).expect("a row near the top"));
        let said = handle_key(&mut app, key(KeyCode::Char(two)));
        assert!(matches!(said, Action::Chore(janem_discord::Chore::ServerNews(_, 2))), "{said:?}");
    }

    #[test]
    fn escape_from_a_second_list_goes_back_to_the_first() {
        let mut app = main_app();
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms row on the rail");
        app.snapshot.channels = vec![app.snapshot.dms[0].clone()];
        app.channel_index = 0;
        app.snapshot.party.clear();
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        let at = rows.iter().position(|row| row == "mute for").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        handle_key(&mut app, key(KeyCode::Char(one)));
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("mute for"));
        // escape goes back a step rather than closing the whole box
        handle_key(&mut app, key(KeyCode::Esc));
        let overlay = app.overlay.as_ref().expect("the list it came from is back");
        assert_eq!(overlay.kind, OverlayKind::RowActions);
        assert_eq!(overlay.title.as_deref(), Some("do what to sleepy"));
        // and its rows are its own again, so picking one picks what it says
        let said = handle_key(&mut app, key(KeyCode::Char('1')));
        assert!(
            matches!(said, Action::Chore(janem_discord::Chore::Read(_))),
            "the first row is mark as read, not one of the lengths: {said:?}"
        );
    }

    #[test]
    fn the_mute_lengths_are_a_step_of_their_own() {
        let mut app = main_app();
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms row on the rail");
        app.snapshot.channels = vec![app.snapshot.dms[0].clone()];
        app.channel_index = 0;
        app.snapshot.party.clear();
        open_chores(&mut app);
        let rows: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(rows.iter().any(|row| row == "mute for"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.starts_with("mute for 1")), "the lengths are not in the first list: {rows:?}");
        // the row opens the lengths rather than muting for one of them
        let at = rows.iter().position(|row| row == "mute for").expect("the row");
        let one = char::from(b'1' + u8::try_from(at).expect("a row near the top"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(one))), Action::None);
        let overlay = app.overlay.as_ref().expect("the lengths");
        assert_eq!(overlay.kind, OverlayKind::RowActions);
        assert_eq!(overlay.title.as_deref(), Some("mute for"));
        let lengths: Vec<String> = app.chores.iter().map(|(words, _)| words.clone()).collect();
        assert!(lengths.iter().any(|row| row == "3 hours"), "{lengths:?}");
        // and one of them is the mute it says it is
        let hour = lengths.iter().position(|row| row == "1 hour").expect("an hour");
        let two = char::from(b'1' + u8::try_from(hour).expect("a row near the top"));
        let said = handle_key(&mut app, key(KeyCode::Char(two)));
        assert!(
            matches!(said, Action::Chore(janem_discord::Chore::Mute { minutes: Some(60), .. })),
            "{said:?}"
        );
    }

    #[test]
    fn a_post_is_called_a_post_when_it_is_deleted() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.focus = Pane::Channels;
        app.post_index = 0;
        let rows = |app: &App| chores(app).into_iter().map(|(words, _)| words).collect::<Vec<_>>();
        let said = rows(&app);
        assert!(said.iter().any(|row| row == "delete the post"), "{said:?}");
        assert!(!said.iter().any(|row| row == "delete the thread"), "{said:?}");
        // a thread is still a thread
        app.forum = None;
        app.focus = Pane::Messages;
        app.thread_open = Some((app.snapshot.threads[0].id.clone(), app.snapshot.threads[0].name.clone()));
        let said = rows(&app);
        assert!(said.iter().any(|row| row == "delete the thread"), "{said:?}");
        assert!(!said.iter().any(|row| row == "delete the post"), "{said:?}");
    }

    #[test]
    fn a_post_that_is_pinned_or_shut_says_so_on_its_tile() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        let post = app.snapshot.posts[0].id.parse::<u64>().expect("a post id is a number");
        app.standings.insert(post, janem_discord::Standing { locked: true, ..janem_discord::Standing::default() });
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("locked"), "the tile should say the post is locked:\n{frame}");
        // a pinned one says that too, and says both when it is both
        app.standings.insert(post, janem_discord::Standing { pinned: true, ..janem_discord::Standing::default() });
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("pinned"), "the tile should say the post is pinned:\n{frame}");
        app.standings.insert(post, janem_discord::Standing { pinned: true, locked: true, ..janem_discord::Standing::default() });
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(frame.contains("pinned, locked"), "a post that is both should say both:\n{frame}");
        // a post that is neither says nothing about it, so the mark means something
        app.standings.clear();
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(!frame.contains("locked"), "an open post should carry no mark:\n{frame}");
        assert!(!frame.contains("pinned"), "an open post should carry no mark:\n{frame}");
    }

    #[test]
    fn the_list_of_rows_says_what_it_is_about() {
        let mut app = main_app();
        // over a conversation the rows are about that conversation, and the title names it
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms row on the rail");
        app.snapshot.channels = vec![app.snapshot.dms[0].clone()];
        app.channel_index = 0;
        app.snapshot.party.clear();
        open_chores(&mut app);
        let title = app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).unwrap_or_default();
        assert_eq!(title, "do what to sleepy", "{title:?}");
        // over a server they are about the server, not about whichever channel is under the keys
        app.close_overlay();
        app.focus = Pane::Guilds;
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "1").expect("a server row");
        open_chores(&mut app);
        let title = app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).unwrap_or_default();
        assert_eq!(title, "do what to hack club", "{title:?}");
    }

    #[test]
    fn a_list_longer_than_nine_says_what_the_numbers_are_for() {
        let mut app = main_app();
        // a post in a forum has the longest list of rows there is: news, follow, tags and the rest
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.focus = Pane::Channels;
        app.post_index = 0;
        open_chores(&mut app);
        let overlay = app.overlay.as_ref().expect("the rows about the post");
        assert!(overlay.items.len() > 9, "there should be more than nine rows, there are {}", overlay.items.len());
        // the ninth is the last one with a number on it
        assert!(overlay.items[8].key.is_some(), "{:?}", overlay.items[8].key);
        assert!(overlay.items[9].key.is_none(), "{:?}", overlay.items[9].key);
        // and the box says so rather than leaving those rows looking unpickable
        let hint = overlay.hint.clone().unwrap_or_default();
        assert!(hint.contains("1 to 9 pick"), "{hint:?}");
        assert!(hint.contains("enter"), "the hint still has to say what enter does: {hint:?}");
    }

    #[test]
    fn an_empty_gif_search_is_asked_again_with_enter() {
        let mut app = main_app();
        app.snapshot.gifs.clear();
        app.open_overlay(OverlayKind::Gifs);
        app.gif_searched = Some("cat jam".to_owned());
        if let Some(overlay) = &mut app.overlay {
            overlay.query = "cat jam".to_owned();
            overlay.items.clear();
        }
        // the picker says what enter will do, and it says it before the key is pressed
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(frame.contains("enter tries again"), "the picker should say that enter tries again:\n{frame}");
        // the same words came back with nothing, so enter asks again instead of doing nothing
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SearchGifs { query: "cat jam".to_owned() }
        );
        assert_eq!(app.notice.as_deref(), Some("looking again"));
    }

    #[test]
    fn a_person_picked_out_of_a_list_goes_back_to_it() {
        let mut app = main_app();
        let (id, name) = {
            let member = &app.snapshot.members[0];
            (janem_discord::UserId(member.id.parse().expect("an id")), member.name.clone())
        };
        app.open_overlay(OverlayKind::People);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        open_person(&mut app, id, &name);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        // putting the actions away puts back the list they were picked out of, on its own row
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(
            app.overlay.as_ref().map(|overlay| (overlay.kind, overlay.selected)),
            Some((OverlayKind::People, 1)),
            "the list should come back where it was"
        );
        // and picking an action is a decision: the list does not come back over what it opened
        open_person(&mut app, id, &name);
        handle_key(&mut app, key(KeyCode::Enter));
        assert_ne!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::People),
            "the list should not come back over the action that was picked"
        );
    }

    #[test]
    fn a_filter_is_corrected_where_the_caret_is() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Switcher);
        let typed = |app: &crate::app::App| app.overlay.as_ref().map(|overlay| overlay.query.clone()).unwrap_or_default();
        for letter in "genral".chars() {
            handle_key(&mut app, key(KeyCode::Char(letter)));
        }
        assert_eq!(typed(&app), "genral");
        // three back from the end is between the n and the r, so that is where the missing e goes
        for _ in 0..3 {
            handle_key(&mut app, key(KeyCode::Left));
        }
        handle_key(&mut app, key(KeyCode::Char('e')));
        assert_eq!(typed(&app), "general");
        // and backspace takes out the letter before the caret rather than the last one typed
        handle_key(&mut app, key(KeyCode::Backspace));
        assert_eq!(typed(&app), "genral");
        // delete takes out the letter under the caret
        handle_key(&mut app, key(KeyCode::Delete));
        assert_eq!(typed(&app), "genal");
        // the ends keys walk the line, and leave the list alone
        handle_key(&mut app, key(KeyCode::Home));
        handle_key(&mut app, key(KeyCode::Delete));
        assert_eq!(typed(&app), "enal");
        handle_key(&mut app, key(KeyCode::End));
        handle_key(&mut app, key(KeyCode::Char('s')));
        assert_eq!(typed(&app), "enals");
        // the caret is where it is drawn, so the frame carries it
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("enals"), "the line being typed is on the frame:\n{frame}");
    }

    #[test]
    fn a_switcher_that_is_open_is_rebuilt_when_the_snapshot_changes() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Switcher);
        let shown = app.overlay.as_ref().map(|overlay| overlay.items.len()).unwrap_or(0);
        assert!(shown > 0, "the fixture's channels and threads");

        // an event wakes the snapshot, and the open list follows it rather than going
        // stale behind it: the cache is empty here, so the list empties with it
        sender
            .try_send(janem_discord::ClientEvent::ThreadsChanged(janem_discord::GuildId(1)))
            .expect("the event channel has room");
        live.pump(&mut app);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Switcher)
        );
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.items.len()),
            Some(0),
            "the open switcher followed the snapshot"
        );
    }

    #[test]
    fn a_thread_list_that_is_open_is_rebuilt_when_the_threads_change() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Threads);
        let shown = app.overlay.as_ref().map(|overlay| overlay.items.len()).unwrap_or(0);
        assert_eq!(shown, 3, "the fixture's three threads");

        // the server answers with no active threads at all, and an event wakes the
        // snapshot: the list on screen follows rather than going stale behind it
        live.threads = Vec::new();
        sender
            .try_send(janem_discord::ClientEvent::ThreadsChanged(janem_discord::GuildId(1)))
            .expect("the event channel has room");
        live.pump(&mut app);
        assert!(app.overlay.is_some(), "the list is still open");
        // and it is still the same list rather than a box that lost its title: the server
        // is not named because this cache holds no guilds at all, which is what the
        // fallback title is for
        assert_eq!(
            app.overlay.as_ref().and_then(|overlay| overlay.title.as_deref()),
            Some("threads, unread first")
        );
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.items.len()),
            Some(0),
            "the open list followed the snapshot"
        );
    }

    #[test]
    fn a_message_in_an_open_thread_appears_without_opening_it_again() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        app.guild_index = 1;
        // the thread is what is open, which is what refresh builds the snapshot for
        let thread = 900000000000000001u64;
        app.thread_open = Some((thread.to_string(), "the homelab box".to_owned()));
        {
            let writer = cache.writer();
            let mut guard = writer.write().expect("the cache");
            guard
                .apply(
                    "GUILD_CREATE",
                    &json!({
                        "id": "1",
                        "name": "hack club",
                        "channels": [
                            { "id": "100", "guild_id": "1", "name": "general", "type": 0 },
                            {
                                "id": thread.to_string(),
                                "guild_id": "1",
                                "parent_id": "100",
                                "name": "the homelab box",
                                "type": 11
                            }
                        ]
                    }),
                )
                .expect("a guild with the thread in it");
            guard
                .apply(
                    "MESSAGE_CREATE",
                    &json!({
                        "id": "700",
                        "channel_id": thread.to_string(),
                        "author": { "id": "9", "username": "agneya" },
                        "content": "it is alive again",
                        "timestamp": "2026-12-22T17:00:00+00:00"
                    }),
                )
                .expect("a message in the thread");
        }
        // an event of any kind is what makes the snapshot rebuild, and the rebuild is
        // against the thread, so what arrived is on screen without leaving it
        sender
            .try_send(janem_discord::ClientEvent::ThreadsChanged(janem_discord::GuildId(1)))
            .expect("the event channel has room");
        live.pump(&mut app);
        let bodies: Vec<&str> = app
            .snapshot
            .messages
            .iter()
            .map(|message| message.body.as_str())
            .collect();
        assert!(
            bodies.iter().any(|body| body.contains("it is alive again")),
            "{bodies:?}"
        );
        // and the snapshot is the thread's, not the channel's underneath it: one message
        // in the thread is one message on screen
        assert_eq!(app.snapshot.channel_name, "the homelab box");
        assert_eq!(app.snapshot.messages.len(), 1, "{bodies:?}");
    }

    #[test]
    fn a_thread_event_asks_for_the_list_once_and_then_waits_out_the_cooldown() {
        let (_sender, events) = tokio::sync::mpsc::channel(4);
        let mut live =
            Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        // nothing has happened, so there is nothing to ask for
        assert!(!live.take_threads_refresh());
        // a thread made or archived marks the list stale, and the first ask goes out
        live.threads_dirty = true;
        assert!(live.take_threads_refresh());
        // a second one inside the cooldown waits: a busy server's churn is one request,
        // not a stream of them
        live.threads_dirty = true;
        assert!(!live.take_threads_refresh());
        // and once the cooldown has passed, the wait is over
        live.threads_asked_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(31));
        assert!(live.take_threads_refresh());
        // and the flag is cleared by the ask, so nothing is asked for twice
        assert!(!live.take_threads_refresh());
    }

    #[test]
    fn clicking_the_header_count_opens_the_list_narrowed_to_that_channel() {
        let mut app = main_app();
        app.guild_index = 1;
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.name == "general")
            .expect("the general channel");
        app.channel_index = at;
        // the frame is what records where the count landed
        let _ = crate::dump_frame(&app, 100, 30);
        let (row, from, to) = app
            .regions
            .get()
            .header_threads
            .expect("the header drew a count");
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: (from + to) / 2,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(
            handle_mouse(&mut app, click),
            Action::FetchThreads {
                guild: "1".to_owned()
            }
        );
        // the list is the channel's, not the server's, and the click does not also land
        // on a message underneath
        assert_eq!(app.threads_channel, Some("900000000000000001".to_owned()));
        let overlay = app.overlay.as_ref().expect("the thread list");
        assert_eq!(overlay.kind, OverlayKind::Threads);
        assert_eq!(
            overlay.title.as_deref(),
            Some("threads in #general, tab for the server")
        );
    }

    #[test]
    fn the_thread_list_on_the_dm_list_says_where_threads_live_instead_of_opening_empty() {
        let mut app = main_app();
        app.guild_index = 0;
        assert_eq!(
            app.snapshot.guilds.get(0).map(|guild| guild.id.as_str()),
            Some("dm"),
            "the fixture's first rail row is the dm list"
        );
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('T'))), Action::None);
        // no box that can only be empty, and the notice says where to go instead
        assert!(app.overlay.is_none());
        assert_eq!(
            app.notice.as_deref(),
            Some("threads live in a server: pick one on the rail, then press T")
        );
    }

    #[test]
    fn enter_on_a_message_opens_its_thread_and_the_rest_keep_the_menu() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        let with = app
            .snapshot
            .messages
            .iter()
            .position(|message| message.thread_id.is_some())
            .expect("a message that starts a thread");
        let without = app
            .snapshot
            .messages
            .iter()
            .position(|message| message.thread_id.is_none())
            .expect("a message with no thread");
        // a message with nothing under it keeps the menu it always had
        app.message_index = without;
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            matches!(app.overlay.as_ref().map(|overlay| &overlay.kind), Some(OverlayKind::Actions)),
            "a message with no thread opens the actions"
        );
        app.close_overlay();
        // and one that starts a thread opens the thread, with no box left over it
        app.message_index = with;
        let id = app.snapshot.messages[with].thread_id.clone().expect("its thread");
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::OpenThread { id: got, .. } => assert_eq!(got, id),
            other => panic!("expected the thread to open, got {other:?}"),
        }
        assert!(app.overlay.is_none(), "opening a thread leaves no box over it");
    }

    #[test]
    fn tab_narrows_the_thread_browser_to_the_channel_the_rail_is_on() {
        let mut app = main_app();
        app.guild_index = 1;
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.id == "900000000000000001")
            .expect("the general channel");
        app.channel_index = at;
        app.open_overlay(OverlayKind::Threads);
        handle_key(&mut app, key(KeyCode::Tab));
        let overlay = app.overlay.as_ref().expect("the thread browser");
        let labels: Vec<&str> = overlay.items.iter().map(|item| item.label.as_str()).collect();
        // only the thread that hangs off the channel the rail is on, and the title says
        // which channel that is and how to get the server back
        assert_eq!(labels.len(), 1, "{labels:?}");
        assert!(labels[0].contains("the homelab box"), "{labels:?}");
        assert_eq!(
            overlay.title.as_deref(),
            Some("threads in #general, tab for the server")
        );
        // tab again is the whole server, and the rows are still the server's order
        handle_key(&mut app, key(KeyCode::Tab));
        let overlay = app.overlay.as_ref().expect("the thread browser");
        assert_eq!(overlay.items.len(), 3);
        assert_eq!(
            overlay.title.as_deref(),
            Some("threads in hack club, unread first")
        );
    }

    #[test]
    fn picking_a_thread_in_the_browser_opens_it_and_moves_the_rail_to_its_channel() {
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Threads);
        // the second row: a thread that is not unread is still a place to go
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::OpenThread {
                id: "900000000000000002".to_owned(),
                name: "fan noise".to_owned(),
            }
        );
        // leaving the thread lands on the channel it hangs off rather than wherever the
        // rail happened to be
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.id == "c4")
            .expect("the off-topic channel");
        assert_eq!(app.channel_index, at);
        assert_eq!(
            app.thread_open,
            Some(("900000000000000002".to_owned(), "fan noise".to_owned()))
        );
    }

    #[test]
    fn the_switcher_lists_the_threads_and_picking_one_opens_it() {
        let mut app = main_app();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_ref().expect("switcher");
        let labels: Vec<&str> = overlay.items.iter().map(|item| item.label.as_str()).collect();
        let glyph = app.theme.icons.thread;
        let wanted = format!("{glyph} the homelab box");
        assert!(labels.contains(&wanted.as_str()), "{labels:?}");
        // a thread row says which channel it hangs off, and whether it is unread
        assert!(
            overlay
                .items
                .iter()
                .any(|item| item.description.as_deref().is_some_and(|said| said.starts_with("unread in #general"))),
            "{:?}",
            overlay.items.iter().map(|item| &item.description).collect::<Vec<_>>()
        );

        // picking it opens the thread rather than the parent channel
        let index = labels
            .iter()
            .position(|label| *label == wanted.as_str())
            .expect("the thread row");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = index;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::OpenThread {
                id: "900000000000000001".to_owned(),
                name: "the homelab box".to_owned(),
            }
        );
    }

    #[test]
    fn the_key_to_the_first_unread_says_the_same_as_the_line() {
        let mut app = main_app();
        let first = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = first;
        let channel = app.reading_channel().expect("a channel");
        for (index, row) in app.snapshot.messages.iter_mut().enumerate() {
            row.id = format!("{}", 1000 + index);
        }
        // the mark is older than the page, so the page is all new and cannot be counted
        app.read_marks.insert(channel, "1".to_owned());
        app.message_index = 5;
        let _ = handle_key(&mut app, key(KeyCode::Char('u')));
        assert_eq!(app.message_index, 0);
        assert!(
            app.notice
                .as_deref()
                .unwrap_or_default()
                .contains("more new than this page holds"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn a_mark_off_the_page_still_says_what_is_new() {
        let mut app = main_app();
        let first = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = first;
        let channel = app.reading_channel().expect("a channel");
        // ids that sort like snowflakes, so "older than the page" means something
        for (index, row) in app.snapshot.messages.iter_mut().enumerate() {
            row.id = format!("{}", 1000 + index);
        }

        // the mark is older than everything loaded: all of it is new, so the line goes
        // at the top rather than nowhere
        app.read_marks.insert(channel.clone(), "1".to_owned());
        assert_eq!(app.first_unread(), Some(0));

        // the mark is newer than everything loaded: nothing here is new
        app.read_marks.insert(channel, "999999".to_owned());
        assert_eq!(app.first_unread(), None);
    }

    #[test]
    fn a_channel_switch_marks_the_channel_being_left_not_the_one_being_opened() {
        let mut app = main_app();
        let first = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a channel");
        app.channel_index = first;
        let left = app.reading_channel().expect("a channel");
        app.loaded_channel = Some(left.clone());
        let newest = app.snapshot.messages.last().expect("messages").id.clone();

        // the selection moves on before the next page arrives
        app.channel_index = first + 1;
        let opened = app.reading_channel().expect("another channel");
        assert_ne!(opened, left);
        let _ = wanted_channel(&mut app);

        // the mark belongs to the channel that was being read, not the one being opened
        assert_eq!(
            app.read_marks.get(&left),
            Some(&newest),
            "the mark for the channel that was left: {:?}",
            app.read_marks
        );
        assert_eq!(
            app.read_marks.get(&opened),
            None,
            "the channel being opened has no mark yet: {:?}",
            app.read_marks
        );
    }

    #[test]
    fn the_switcher_offers_the_dms_and_picking_one_goes_there() {
        let mut app = main_app();
        // reading a server, so the dms are somewhere else to go
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_ref().expect("switcher");
        let index = overlay
            .items
            .iter()
            .position(|item| item.label == "sleepy")
            .expect("a dm row");
        assert_eq!(
            overlay.items[index].description.as_deref(),
            Some("dm, unread")
        );
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = index;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SelectChannel("300".to_owned())
        );
        // the rail is on the dm list now, and the cursor is on that person
        assert_eq!(app.guild_index, 0);
        assert_eq!(app.channel_index, 0);

        // and on the dm list itself the dms are the channel rows, so they are not
        // offered twice
        app.open_overlay(OverlayKind::Switcher);
        let twice = app
            .overlay
            .as_ref()
            .expect("switcher")
            .items
            .iter()
            .filter(|item| item.description.as_deref() == Some("dm"))
            .count();
        assert_eq!(twice, 0, "the dm rows are the channel rows here");
    }

    #[test]
    fn the_threads_of_a_server_are_asked_for_once() {
        let mut app = main_app();
        app.guild_index = 1;
        assert_eq!(
            wanted_threads(&mut app),
            Action::FetchThreads {
                guild: "1".to_owned()
            }
        );
        // asking again would be a request every frame for the same answer
        assert_eq!(wanted_threads(&mut app), Action::None);

        // the dm list has no threads to ask about
        app.guild_index = 0;
        assert_eq!(wanted_threads(&mut app), Action::None);
    }

    #[test]
    fn opening_the_switcher_asks_for_the_threads_of_the_server_being_read() {
        let mut app = main_app();
        app.guild_index = 1;
        let ctrl_p = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        assert_eq!(
            handle_key(&mut app, ctrl_p),
            Action::FetchThreads {
                guild: "1".to_owned()
            }
        );
        // the dm list has no threads to ask about
        app.guild_index = 0;
        assert_eq!(handle_key(&mut app, ctrl_p), Action::None);
    }

    #[test]
    fn the_switcher_says_what_kind_of_channel_each_row_is_and_where_it_is() {
        let mut app = main_app();
        // the rail's second row is a server, the first is the dm list
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_ref().expect("switcher");
        assert!(overlay.groups.iter().any(|(_, name)| *name == "here"));
        let labels: Vec<&str> = overlay.items.iter().map(|item| item.label.as_str()).collect();
        // a text channel and a voice channel are drawn the way the rail draws them
        assert!(labels.contains(&"# general"), "{labels:?}");
        assert!(labels.contains(&"♪ lounge"), "{labels:?}");
        // and the count is in words rather than a bare "unread"
        assert!(
            overlay
                .items
                .iter()
                .any(|item| item.description.as_deref() == Some("2 mentions")),
            "{:?}",
            overlay.items.iter().map(|item| &item.description).collect::<Vec<_>>()
        );

        // the dm list is people, so it says so
        app.guild_index = 0;
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_ref().expect("switcher");
        assert!(overlay.groups.iter().any(|(_, name)| *name == "people"));
    }

    #[test]
    fn an_inbox_row_fits_the_narrowest_box_the_list_opens_in() {
        let mut app = main_app();
        app.snapshot.inbox[0].preview = "word ".repeat(40);
        app.snapshot.inbox[0].guild_name = "a server with a very long name".to_owned();
        app.open_overlay(OverlayKind::Inbox);
        let overlay = app.overlay.as_ref().expect("inbox");
        for item in &overlay.items {
            assert!(
                item.label.chars().count() <= crate::app::ROW_ROOM,
                "{}",
                item.label
            );
        }
        // who and where comes first, and the words keep a dozen cells, so a server with
        // a long name is cut rather than the message disappearing
        assert!(
            overlay.items[0].label.contains("on a server"),
            "{}",
            overlay.items[0].label
        );
        assert!(
            overlay.items[0].label.ends_with("..."),
            "{}",
            overlay.items[0].label
        );
    }

    #[test]
    fn the_inbox_names_the_server_until_it_is_narrowed_to_one() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Inbox);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("inbox")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert!(
            labels.iter().any(|label| label.contains("on hack club")),
            "{labels:?}"
        );
        // a dm has no server, so its row does not claim one
        assert!(
            labels
                .iter()
                .any(|label| label.contains("in sleepy") && !label.contains(" on ")),
            "{labels:?}"
        );

        // narrowed to one server: the title says which, so the rows stop repeating it
        app.inbox_server = Some("1".to_owned());
        app.open_overlay(OverlayKind::Inbox);
        let overlay = app.overlay.as_ref().expect("inbox");
        assert!(
            overlay.title.as_deref().unwrap_or_default().contains("hack club"),
            "{:?}",
            overlay.title
        );
        assert!(
            overlay
                .items
                .iter()
                .all(|item| !item.label.contains(" on ")),
            "{:?}",
            overlay.items.iter().map(|item| &item.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_search_hit_on_screen_is_landed_on_now() {
        let mut app = main_app();
        let id = app.snapshot.messages[1].id.clone();
        app.focus = Pane::Channels;
        app.snapshot.search_results = vec![(id, "agneya: the box is back up".to_owned())];
        app.open_overlay(OverlayKind::Search);
        let picked = app.overlay.as_ref().expect("hits").items[0].clone();
        assert_eq!(pick_search(&mut app, Some(&picked)), Action::None);
        assert_eq!(app.focus, Pane::Messages);
        assert_eq!(app.message_index, 1);
        assert_eq!(app.jump_to, None);
    }

    #[test]
    fn a_search_hit_further_back_is_fetched_instead_of_refused() {
        let mut app = main_app();
        app.thread_open = Some(("900000000000000001".to_owned(), "a thread".to_owned()));
        app.snapshot.search_results = vec![("far-back".to_owned(), "agneya: older".to_owned())];
        app.open_overlay(OverlayKind::Search);
        let picked = app.overlay.as_ref().expect("hits").items[0].clone();
        assert_eq!(
            pick_search(&mut app, Some(&picked)),
            Action::JumpToMessage {
                channel: "900000000000000001".to_owned(),
                message: "far-back".to_owned(),
            }
        );
        // the jump is kept until the page arrives, and the line says what is happening
        assert_eq!(
            app.jump_to,
            Some(("900000000000000001".to_owned(), "far-back".to_owned()))
        );
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("fetching"),
            "{:?}",
            app.notice
        );
    }

    #[test]
    fn landing_a_jump_puts_the_cursor_in_the_conversation() {
        let mut app = main_app();
        let channel = app.snapshot.channels[1].id.clone();
        app.focus = Pane::Channels;
        app.jump_to = Some((channel, app.snapshot.messages[1].id.clone()));
        app.settle_jump();
        assert_eq!(app.focus, Pane::Messages);
        assert_eq!(app.message_index, 1);
        assert_eq!(app.jump_to, None);
    }

    #[test]
    fn a_pin_row_fits_the_narrowest_box_the_list_opens_in() {
        let (_, label) = hit_row("agneya".to_owned(), "", &"word ".repeat(60), "m1");
        assert!(label.chars().count() <= 58, "{label}");
        assert!(label.ends_with("..."), "{label}");
        // a long name takes its room from the sentence rather than pushing it out
        let (_, long) = hit_row("a".repeat(40), "", &"word ".repeat(60), "m1");
        assert!(long.chars().count() <= 58, "{long}");
        assert!(long.starts_with(&"a".repeat(40)), "{long}");
        // a short one keeps every word
        let (_, label) = hit_row("agneya".to_owned(), "9:41 pm", "the box is back up", "m1");
        assert!(!label.ends_with("..."), "{label}");
    }

    #[test]
    fn jumping_to_a_pin_lands_the_cursor_in_the_conversation() {
        let mut app = main_app();
        let id = app.snapshot.messages[1].id.clone();
        app.focus = Pane::Channels;
        app.snapshot.pins = vec![(id.clone(), "agneya: the box is back up".to_owned())];
        app.open_overlay(OverlayKind::Pins);
        let picked = app.overlay.as_ref().expect("pins").items[0].clone();
        assert_eq!(picked.description.as_deref(), Some(id.as_str()));
        pick_pin(&mut app, Some(&picked));
        // the cursor is on the conversation, and the pinned message is under it
        assert_eq!(app.focus, Pane::Messages);
        assert_eq!(app.message_index, 1);
    }

    #[test]
    fn a_pin_list_for_another_channel_does_not_belong_here() {
        let mut app = main_app();
        // a thread is a place of its own: its pins are not the parent channel's
        app.thread_open = Some(("900000000000000001".to_owned(), "a thread".to_owned()));
        assert!(pins_are_here(&app, "900000000000000001"));
        assert!(!pins_are_here(&app, "700000000000000009"));
    }

    #[test]
    fn inside_a_forum_the_cursor_walks_the_posts() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.post_index = 0;
        app.channel_index = 0;

        // moving reads the next post rather than moving down the channel list
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('j'))),
            Action::SelectChannel("700000000000000002".to_owned())
        );
        assert_eq!(app.post_index, 1);
        assert_eq!(app.channel_index, 0);
        assert_eq!(app.reading_channel().as_deref(), Some("700000000000000002"));
    }

    #[test]
    fn esc_leaves_the_forum_before_it_clears_anything_else() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.notice = Some("a notice".to_owned());
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.forum.is_none());
        assert!(app.snapshot.posts.is_empty());
        // the notice is a step further back than the forum
        assert!(app.notice.is_some());
    }

    #[test]
    fn a_box_nothing_can_be_written_in_says_why_and_keeps_the_words() {
        use janem_discord::{Barred, permission};
        let drawn = |app: &App| {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
            terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
            terminal.backend().to_string()
        };
        let mut app = main_app();
        let press_enter = |app: &mut App| {
            (app.editing, app.composer, app.composer_at) = (true, "hello".to_owned(), None);
            handle_key(app, key(KeyCode::Enter))
        };
        app.granted = Some(permission::VIEW);
        assert!(drawn(&app).contains("you can read here but not write"));
        assert_eq!(press_enter(&mut app), Action::None);

        // the reason is said when there is a better one than that
        app.barred = Some(Barred::Rules);
        assert!(drawn(&app).contains("accept this server's rules"));
        app.granted = Some(permission::VIEW | permission::SEND);
        assert_eq!(press_enter(&mut app), Action::None);
        assert_eq!(app.composer, "hello");
        app.barred = None;
        assert_eq!(press_enter(&mut app), Action::Send("hello".to_owned()));

        // a forum somebody may only answer in
        app.focus = Pane::Channels;
        app.editing = false;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.granted = Some(permission::VIEW | permission::SEND_IN_THREADS);
        handle_key(&mut app, key(KeyCode::Char('M')));
        assert!(app.posting.is_none() && !app.editing);
        assert!(app.notice.as_deref().is_some_and(|said| said.contains("not make one")), "{:?}", app.notice);
    }

    #[test]
    fn a_post_in_a_forum_is_a_title_line_and_a_body() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));

        // m starts a post, and says how one is written
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('M'))), Action::None);
        assert!(app.editing);
        assert_eq!(app.posting.as_deref(), Some("c3"));
        assert!(app.notice.as_deref().unwrap_or("").contains("first line is the title"));

        for ch in "my fan is loud".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // a newline is alt+enter in the composer
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
        for ch in "it hums at night".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::CreateForumPost {
                forum: "c3".to_owned(),
                title: "my fan is loud".to_owned(),
                body: "it hums at night".to_owned(),
                tags: Vec::new(),
            }
        );
        assert!(!app.editing);
        assert!(app.posting.is_none());
    }



    #[test]
    fn f_narrows_a_forum_to_one_tag_and_then_shows_everything() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = vec![
            ("1".to_owned(), "help".to_owned()),
            ("2".to_owned(), "art".to_owned()),
        ];
        app.all_posts = vec![
            crate::app::PostRow {
                id: "p1".to_owned(),
                title: "my fan is loud".to_owned(),
                tags: vec!["help".to_owned()],
            },
            crate::app::PostRow {
                id: "p2".to_owned(),
                title: "a sketch".to_owned(),
                tags: vec!["art".to_owned()],
            },
        ];
        app.snapshot.posts = app.all_posts.clone();

        // first press: the first tag
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('F'))), Action::None);
        assert_eq!(app.post_filter.as_deref(), Some("1"));
        assert_eq!(app.snapshot.posts.len(), 1);
        assert_eq!(app.snapshot.posts[0].id, "p1");
        assert_eq!(app.notice.as_deref(), Some("showing posts tagged help"));

        // second press: the next tag
        handle_key(&mut app, key(KeyCode::Char('F')));
        assert_eq!(app.snapshot.posts.len(), 1);
        assert_eq!(app.snapshot.posts[0].id, "p2");

        // third press: everything again
        handle_key(&mut app, key(KeyCode::Char('F')));
        assert!(app.post_filter.is_none());
        assert_eq!(app.snapshot.posts.len(), 2);
        assert_eq!(app.notice.as_deref(), Some("showing every post"));
    }


    #[test]
    fn clicking_a_message_selects_the_one_under_the_pointer() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 100, 30);
        let rows = app.message_rows.borrow().clone();
        assert!(rows.len() > 2, "the mock has messages with rows");

        let regions = app.regions.get();
        // the second message's first row, which is not the second row of the pane
        let (top, _) = rows[1];
        let action = handle_mouse(&mut app, click(regions.messages.x + 4, top));
        assert_eq!(action, Action::None);
        assert_eq!(app.message_index, 1, "the click landed on the second message");
        assert_eq!(app.focus, Pane::Messages);
    }


    #[test]
    fn a_double_click_on_a_message_opens_it_the_way_enter_does() {
        // what enter does on that message, from an app nobody has clicked in
        let mut keys = main_app();
        let _ = crate::dump_frame(&keys, 100, 30);
        keys.focus = Pane::Messages;
        keys.message_index = 1;
        let by_key = handle_key(&mut keys, key(KeyCode::Enter));

        let mut app = main_app();
        let _ = crate::dump_frame(&app, 100, 30);
        let rows = app.message_rows.borrow().clone();
        let regions = app.regions.get();
        let (top, _) = rows[1];
        let at = click(regions.messages.x + 4, top);

        // one click selects, and opens nothing
        handle_mouse(&mut app, at);
        assert_eq!(app.message_index, 1);
        assert!(app.overlay.is_none(), "one click opens nothing");

        // the second one, in the same place and straight after, opens what the key opens
        let by_mouse = handle_mouse(&mut app, at);
        assert_eq!(app.message_index, 1);
        assert!(app.reply_to.is_none(), "a double click does not reply");
        assert!(!app.editing, "and the composer stays shut");
        assert_eq!(by_mouse, by_key, "the mouse and the key open the same thing");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            keys.overlay.as_ref().map(|overlay| overlay.kind),
            "and what is on screen is what the key puts there"
        );
    }

    #[test]
    fn a_right_click_on_a_message_opens_its_actions() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 100, 30);
        let rows = app.message_rows.borrow().clone();
        let regions = app.regions.get();
        let (top, _) = rows[2];
        let right = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: regions.messages.x + 6,
            row: top,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_mouse(&mut app, right), Action::None);
        assert_eq!(app.message_index, 2, "the message under the pointer");
        assert!(matches!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Actions)
        ));
    }


    #[test]
    fn dragging_the_servers_edge_widens_them() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let edge = regions.rail.x + regions.rail.width - 1;
        let at = |kind, column| MouseEvent { kind, column, row: regions.rail.y + 2, modifiers: KeyModifiers::NONE };
        // pressing on the edge starts a drag instead of picking a server
        assert_eq!(handle_mouse(&mut app, at(MouseEventKind::Down(MouseButton::Left), edge)), Action::None);
        assert!(app.dragging_rail.get(), "the edge is being dragged");
        // dragging right widens them, and what it came to is what the grid draws
        handle_mouse(&mut app, at(MouseEventKind::Drag(MouseButton::Left), regions.rail.x + 26));
        let _ = crate::dump_frame(&app, 140, 40);
        let want = crate::ui::grid::rail_cells(crate::ui::grid::rail_setting(26, 140), 140);
        assert_eq!(app.regions.get().rail.width, want, "the servers are as wide as the cursor");
        handle_mouse(&mut app, at(MouseEventKind::Up(MouseButton::Left), regions.rail.x + 26));
        assert!(!app.dragging_rail.get());
    }

    #[test]
    fn dragging_the_channel_edge_widens_the_list() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        let regions = app.regions.get();
        let edge = regions.channels.x + regions.channels.width - 1;

        // pressing on the edge starts a drag instead of selecting a channel
        let down = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: edge,
            row: regions.channels.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(handle_mouse(&mut app, down), Action::None);
        assert!(app.dragging.get(), "the edge is being dragged");

        // dragging right widens the list, and the width sticks
        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: regions.channels.x + 30,
            row: regions.channels.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, drag);
        assert_eq!(app.channel_width.get(), 30);

        let up = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: regions.channels.x + 30,
            row: regions.channels.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, up);
        assert!(!app.dragging.get());

        // and the next frame is drawn at the new width
        let _ = crate::dump_frame(&app, 140, 40);
        assert_eq!(app.regions.get().channels.width, 30);
    }

    #[test]
    fn dragging_far_past_the_edge_keeps_the_list_sane() {
        let mut app = main_app();
        let _ = crate::dump_frame(&app, 140, 40);
        app.dragging.set(true);
        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 120,
            row: 4,
            modifiers: KeyModifiers::NONE,
        };
        handle_mouse(&mut app, drag);
        assert_eq!(app.channel_width.get(), 40, "a list cannot eat the conversation");
    }


    fn inbox_row(channel: &str, message_id: &str, preview: &str) -> crate::app::InboxRow {
        crate::app::InboxRow {
            guild: "1".to_owned(),
            guild_name: "hack club".to_owned(),
            channel: channel.to_owned(),
            channel_name: "general".to_owned(),
            author: "agneya".to_owned(),
            preview: preview.to_owned(),
            message_id: message_id.to_owned(),
            quiet: false,
        }
    }

    #[test]
    fn the_inbox_can_be_asked_about_one_server() {
        let mut app = main_app();
        app.snapshot = crate::app::mock_snapshot();
        // the rail starts on the dms row, which has no server to narrow to
        app.guild_index = 0;
        app.open_overlay(OverlayKind::Inbox);
        assert!(app.overlay.is_some(), "the inbox opens");
        let title = app.overlay.as_ref().and_then(|o| o.title.clone()).unwrap_or_default();
        assert!(title.contains("everywhere"), "{title}");
        let all = app.overlay.as_ref().map(|o| o.items.len()).unwrap_or(0);
        assert_eq!(all, 3, "every row to begin with");

        // on a server, tab narrows to it, and the direct messages are not in it
        app.close_overlay();
        app.guild_index = 1;
        app.open_overlay(OverlayKind::Inbox);
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        let title = app.overlay.as_ref().and_then(|o| o.title.clone()).unwrap_or_default();
        assert!(title.contains("in hack club"), "{title}");
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .expect("the inbox")
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(labels.len(), 1, "{labels:?}");
        assert!(labels[0].contains("general"), "{labels:?}");

        // and tab again asks everywhere
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        let title = app.overlay.as_ref().and_then(|o| o.title.clone()).unwrap_or_default();
        assert!(title.contains("everywhere"), "{title}");
        assert_eq!(app.overlay.as_ref().map(|o| o.items.len()).unwrap_or(0), 3);
    }

    #[test]
    fn the_pin_row_pins_and_the_same_row_unpins() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        app.message_index = 0;
        let id = app.snapshot.messages[0].id.clone();
        // the mock ships with pins, so start from none to test the pinning side
        app.snapshot.pins.clear();
        app.open_overlay(OverlayKind::Actions);
        let row = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "pin"))
            .expect("the actions list offers pin");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = row;
        }
        // pinning is asked about first, because it puts the message at the top of the channel
        // for everybody in it
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        assert_eq!(app.overlay.as_ref().and_then(|overlay| overlay.title.clone()).as_deref(), Some("pin this message?"));
        let yes = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label.starts_with("yes")))
            .expect("the question has a yes");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = yes;
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::PinMessage { pinned, message, .. } => {
                assert!(pinned, "an unpinned message is pinned");
                assert_eq!(message, id);
            }
            other => panic!("yes should ask discord to pin: {other:?}"),
        }

        // once it is in the pin list, the same row takes it back out
        app.snapshot.messages[0].pinned = true;
        app.open_overlay(OverlayKind::Actions);
        assert_eq!(app.overlay.as_ref().unwrap().items[row].label, "unpin");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = row;
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::PinMessage { pinned, .. } => assert!(!pinned, "a pinned message is unpinned"),
            other => panic!("the same row should unpin: {other:?}"),
        }
        assert!(app.notice.as_deref().unwrap_or_default().contains("unpinned"));
    }

    #[test]
    fn a_key_that_cannot_work_here_says_what_it_needs() {
        let mut app = main_app();
        // nobody is in a call, so the call keys have nothing to act on and say so
        for key_press in ['m', ']', '+'] {
            app.notice = None;
            let _ = handle_key(&mut app, key(KeyCode::Char(key_press)));
            assert!(
                app.notice.as_deref().unwrap_or_default().contains("nobody is in the call"),
                "{key_press} should say the call is empty: {:?}",
                app.notice
            );
        }
        // the member list has its own pane, and n says which
        app.notice = None;
        app.focus = Pane::Messages;
        let _ = handle_key(&mut app, key(KeyCode::Char('n')));
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("its own pane"),
            "n should say where it works: {:?}",
            app.notice
        );
        // nothing under the cursor, for the keys that act on a message
        app.snapshot.messages.clear();
        for key_press in ['R', 'r', 'e'] {
            app.notice = None;
            let _ = handle_key(&mut app, key(KeyCode::Char(key_press)));
            assert!(
                app.notice.as_deref().unwrap_or_default().contains("no message under the cursor"),
                "{key_press} should say there is no message: {:?}",
                app.notice
            );
        }
    }

    #[test]
    fn the_sticker_picker_opens_and_sends_the_one_under_the_cursor() {
        let mut app = main_app();
        app.snapshot.stickers.clear();
        // before anything has loaded it says so rather than opening a blank box
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('G'))),
            Action::FetchStickers { guild: app.selected_guild().map(|row| row.id.clone()) }
        );
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Stickers));
        // the picker has no rows yet, and the frame says so instead of showing a blank box
        assert!(
            app.overlay
                .as_ref()
                .map(|overlay| overlay.items.is_empty())
                .unwrap_or(false)
        );
        let frame = crate::dump_frame(&app, 100, 30);
        assert!(
            frame.contains("no stickers yet"),
            "the empty picker says it is loading: {frame}"
        );

        app.snapshot.stickers = vec![
            ("wave (discord)".to_owned(), "11".to_owned()),
            ("cat (hack club)".to_owned(), "12".to_owned()),
        ];
        app.open_overlay(OverlayKind::Stickers);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SendSticker { sticker: "12".to_owned() },
            "the id travels with the row, not the name"
        );
    }

    #[test]
    fn a_theme_is_tried_on_as_it_is_walked_to_kept_by_enter_and_put_back_by_esc() {
        use crate::Look;
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-pick-{}.toml", std::process::id()));
        let _ = std::fs::write(&path, "[color]\naccent = \"#010203\"\n");
        app.theme_path = Some(path.clone());

        handle_key(&mut app, key(KeyCode::Char('C')));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Looks));
        handle_key(&mut app, key(KeyCode::Down));
        assert_eq!(app.theme.look(), Look::ALL[1], "the one under the cursor is on");
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.theme.look(), Look::ALL[0], "and esc takes it off again");

        handle_key(&mut app, key(KeyCode::Char('C')));
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.overlay.is_none());
        assert_eq!(app.theme.look(), Look::ALL[2]);
        let (read, warnings) = crate::Theme::load(&path);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(read.look(), Look::ALL[2], "and it is there at the next start");
        assert_eq!(read.color(crate::Token::Accent), ratatui::style::Color::Rgb(1, 2, 3));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_colour_picked_in_settings_is_set_and_written_down() {
        let mut app = main_app();
        let path = std::env::temp_dir().join(format!("janem-theme-{}.toml", std::process::id()));
        let _ = std::fs::write(&path, "# my theme\n");
        app.theme_path = Some(path.clone());

        app.open_overlay(OverlayKind::Settings);
        let theme_row = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "single colours"))
            .expect("settings offers the colours");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = theme_row;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Theme));

        // every colour the interface uses is in the list
        let rows = app.overlay.as_ref().map(|overlay| overlay.items.len()).unwrap_or(0);
        assert_eq!(rows, crate::theme::Token::ALL.len());

        let accent = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "accent"))
            .expect("the accent is listed");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = accent;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Colours),
            "picking a token opens the palette"
        );

        let red = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "red"))
            .expect("red is in the palette");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = red;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.theme.color(crate::theme::Token::Accent),
            ratatui::style::Color::Red
        );
        assert!(app.notice.as_deref().unwrap_or_default().contains("accent is now red"));
        // it goes back to the list, so more than one can be changed in a row
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Theme));

        let written = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(written.contains("# my theme"), "the file keeps what was there: {written}");
        assert!(written.contains("accent = \"red\""), "and gains the colour: {written}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_leader_chord_can_begin_with_a_key_that_is_not_a_letter() {
        let mut app = main_app();
        app.keymap = crate::keymap::Keymap::from_toml("[leader_chords]\n\"ctrl+x g\" = \"voice\"\n").0;
        // space opens the window
        let _ = handle_key(&mut app, key(KeyCode::Char(' ')));
        assert!(app.leader, "the leader window should be open");
        // ctrl+x is not a letter and it starts a chord, so the window waits for the letter after it
        let ctrl_x = crossterm::event::KeyEvent::new(
            KeyCode::Char('x'),
            crossterm::event::KeyModifiers::CONTROL,
        );
        let _ = handle_key(&mut app, ctrl_x);
        assert!(app.leader, "a chord beginning with ctrl+x keeps the window open");
        assert_eq!(app.leader_typed, "ctrl+x");
        // and the letter after it runs the chord
        let _ = handle_key(&mut app, key(KeyCode::Char('g')));
        assert!(!app.leader, "the chord runs and the window closes");
        assert_eq!(app.leader_typed, "");
    }

    #[test]
    fn the_leader_opens_a_window_and_its_letters_run_their_actions() {
        let mut app = main_app();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(' '))), Action::None);
        assert!(app.leader, "space opens the leader");
        let overlay = app.overlay.as_ref().expect("the leader window is open");
        assert_eq!(overlay.kind, OverlayKind::Leader);
        assert!(!overlay.items.is_empty(), "it lists the letters it answers to");
        // q is a leader chord for quit, and it runs quit rather than typing a q
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::Quit);
        assert!(!app.leader);
        assert!(app.overlay.is_none(), "the window closes behind the key");
    }

    #[test]
    fn a_leader_key_that_does_nothing_says_so_and_escape_just_closes() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char(' ')));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('z'))), Action::None);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("no leader chord"),
            "{:?}",
            app.notice
        );
        assert!(app.overlay.is_none());
        // escape closes it without saying anything at all
        app.notice = None;
        handle_key(&mut app, key(KeyCode::Char(' ')));
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert!(app.notice.is_none());
        assert!(!app.leader);
    }

    #[test]
    fn u_goes_to_the_first_message_that_arrived_since_the_last_visit() {
        let mut app = main_app();
        // the first row of the mock is a category heading, which is not a channel
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a text channel");
        let channel = app.reading_channel().expect("a channel");
        // the channel was left after its second message, so the third is the new one
        app.read_marks
            .insert(channel, app.snapshot.messages[1].id.clone());
        app.message_index = app.snapshot.messages.len() - 1;
        app.focus = Pane::Channels;

        assert_eq!(handle_key(&mut app, key(KeyCode::Char('u'))), Action::None);
        assert_eq!(app.message_index, 2, "the cursor did not land on the new one");
        assert_eq!(app.focus, Pane::Messages, "the cursor has to be where it landed");
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.contains("new since you were last here"), "{notice}");
    }

    #[test]
    fn u_says_so_when_there_is_nothing_new() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("a text channel");
        let channel = app.reading_channel().expect("a channel");
        app.read_marks.insert(
            channel,
            app.snapshot.messages.last().expect("messages").id.clone(),
        );
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('u'))), Action::None);
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.contains("nothing new here"), "{notice}");
    }

    #[test]
    fn the_list_follows_a_message_that_arrives_while_it_is_being_read() {
        let mut app = main_app();
        app.message_index = app.snapshot.messages.len() - 1;
        assert!(app.at_bottom());
        let was_last = app.snapshot.messages.last().map(|row| row.id.clone());

        // one arrives
        let mut fresh = app.snapshot.messages.last().expect("messages").clone();
        fresh.id = "m99".into();
        app.snapshot.messages.push(fresh);
        app.follow_newest(was_last.as_deref());
        assert_eq!(app.message_index, app.snapshot.messages.len() - 1);
    }

    #[test]
    fn a_list_scrolled_up_is_not_at_the_bottom() {
        let mut app = main_app();
        app.message_index = 0;
        assert!(!app.at_bottom(), "the first message is not the newest");
        app.snapshot.messages.clear();
        assert!(!app.at_bottom(), "an empty list has no bottom to be at");
    }

    #[test]
    fn a_two_letter_chord_runs_after_its_second_letter() {
        let mut app = main_app();
        let (keymap, warnings) =
            crate::keymap::Keymap::from_toml("[leader_chords]\n\"g i\" = \"inbox\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        app.keymap = keymap;

        handle_key(&mut app, key(KeyCode::Char(' ')));
        assert!(app.leader, "space opens the leader");
        // the first letter only narrows the window: it starts a chord, it is not one
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('g'))), Action::None);
        assert!(app.leader, "the window closed before the chord was whole");
        assert_eq!(app.leader_typed, "g");
        let overlay = app.overlay.as_ref().expect("the window stays open");
        assert_eq!(overlay.items.len(), 1, "{:?}", overlay.items);
        // the second letter runs it, and it does what the action's own key does
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert!(!app.leader);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Inbox)
        );
    }

    #[test]
    fn enter_in_the_leader_window_runs_the_row_under_the_cursor() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char(' ')));
        // the first row is whatever letter sorts first, and it is a real action
        let first = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.first())
            .map(|item| item.label.clone())
            .expect("the first row is a letter");
        assert_eq!(first.chars().count(), 1);
        let _ = handle_key(&mut app, key(KeyCode::Enter));
        assert!(!app.leader, "enter runs the row and closes the window");
    }

    #[test]
    fn a_mention_pops_up_once_and_the_old_inbox_does_not() {
        let mut app = main_app();
        app.snapshot.inbox = vec![inbox_row("c9", "m1", "older")];
        // what was already in the inbox when janem started is history, not news
        assert!(app.take_notes().is_empty());
        app.snapshot.inbox.insert(0, inbox_row("c9", "m2", "are you around"));
        let notes = app.take_notes();
        assert_eq!(notes.len(), 1, "one popup for the new mention");
        assert_eq!(notes[0].title, "agneya in #general");
        assert_eq!(notes[0].body, "are you around");
        assert!(app.take_notes().is_empty(), "one popup per message, ever");
    }

    #[test]
    fn the_channel_being_read_is_silent_until_the_terminal_loses_focus() {
        let mut app = main_app();
        app.take_notes();
        // the mock starts on a category, which is not a channel anyone reads
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        let reading = app.reading_channel().expect("a channel is open");
        app.snapshot.inbox = vec![inbox_row(&reading, "m3", "hello")];
        assert!(app.take_notes().is_empty(), "it is already on screen");
        app.snapshot.inbox = vec![inbox_row(&reading, "m4", "hello again")];
        app.focused = false;
        assert_eq!(app.take_notes().len(), 1, "unfocused, so it is news");
    }

    #[test]
    fn notifications_off_says_nothing_at_all() {
        let mut app = main_app();
        app.settings.notifications = false;
        app.notes_started = true;
        app.snapshot.inbox = vec![inbox_row("c9", "m5", "ping")];
        assert!(app.take_notes().is_empty());
    }

    #[test]
    fn nothing_of_one_account_is_there_for_the_next() {
        let mut app = main_app();
        let accounts = vec![("1".to_owned(), "aarav".to_owned()), ("2".to_owned(), "work".to_owned())];
        app.set_accounts(accounts.clone(), Some("1".to_owned()));
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        app.loaded_channel = app.selected_channel().map(|row| row.id.clone());
        app.focus = Pane::Messages;
        app.editing = true;
        app.composer = "only for them".to_owned();
        app.voice = Some("c6".to_owned());
        app.pending_files = vec!["a.png".to_owned()];
        app.notes_started = true;
        app.settings.status = "invisible".to_owned();
        app.mic_open = false;
        app.channel_width.set(31);

        app.change_account();
        app.set_accounts(accounts.clone(), Some("2".to_owned()));
        app.enter_main();
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(!frame.contains("homelab") && !frame.contains("only for them"), "{frame}");
        // enter in the moment before the next one is there sends nothing as them
        app.focus = Pane::Messages;
        app.editing = true;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.voice.is_none() && app.pending_files.is_empty() && app.drafts.is_empty() && !app.notes_started);
        // what is about the machine and whoever sits at it stays
        assert_eq!((app.settings.status.as_str(), app.mic_open, app.channel_width.get()), ("invisible", false, 31));

        // and the words are where they were left when the first one is back
        app.change_account();
        app.set_accounts(accounts, Some("1".to_owned()));
        assert_eq!(app.drafts.values().map(String::as_str).collect::<Vec<_>>(), ["only for them"]);
    }

    #[test]
    fn the_account_list_switches_to_the_row_that_was_picked() {
        let mut app = main_app();
        app.set_accounts(
            vec![
                ("1".to_owned(), "aarav".to_owned()),
                ("2".to_owned(), "work".to_owned()),
            ],
            Some("1".to_owned()),
        );
        app.open_overlay(OverlayKind::Accounts);
        // the account in use says so, and picking it changes nothing
        let rows = app.overlay.as_ref().map(|overlay| overlay.items.clone()).unwrap_or_default();
        assert_eq!(rows.len(), 3, "two accounts and a way to add one");
        assert_eq!(rows[0].description.as_deref(), Some("in use"));
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        // the other account is a switch, carrying its id rather than its name
        app.open_overlay(OverlayKind::Accounts);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SwitchAccount { account: "2".to_owned() }
        );
        // and the last row is the way to another
        app.open_overlay(OverlayKind::Accounts);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 2;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::AddAccount);
    }

    #[test]
    fn signing_out_takes_two_presses() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        let sign_out = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "sign out"))
            .expect("the settings list offers sign out");

        // the first press asks, and says what the second one will do
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = sign_out;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.confirm_signout, "the first press only asks");
        let said = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().find(|item| item.label == "sign out"))
            .and_then(|item| item.description.clone())
            .unwrap_or_default();
        assert!(said.contains("press enter again"), "the row says what is next: {said}");

        // the second one signs out
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = sign_out;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::SignOut);
        assert!(!app.confirm_signout);
    }


    #[test]
    fn the_channel_last_read_in_a_server_is_remembered_and_restored() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        // the first row is the dms, so the test works in a real server
        app.guild_index = 1;
        let guild = app.selected_guild().map(|row| row.id.clone()).expect("a server");
        assert_ne!(guild, "dm");
        app.remember_channel("c2");
        assert_eq!(
            app.settings.last_channels.get(&guild).map(String::as_str),
            Some("c2")
        );

        // after moving away, coming back to the server puts the cursor on it again
        app.channel_index = 0;
        app.focus = Pane::Guilds;
        app.move_selection(0);
        let row = app
            .snapshot
            .channels
            .iter()
            .position(|channel| channel.id == "c2")
            .expect("the channel is in the list");
        assert_eq!(app.channel_index, row, "the remembered channel is selected");
    }


    #[test]
    fn s_makes_a_shared_screen_big_and_small_again() {
        let mut app = main_app();
        // with nothing shared the key says so instead of pretending
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('S'))), Action::None);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("nothing is being shared"),
            "the notice says why"
        );

        app.preview = Some(crate::app::Preview {
            name: "rohan".to_owned(),
            columns: 34,
            rows: 12,
            blocks: vec![vec![50u8; 34]; 12],
        });
        handle_key(&mut app, key(KeyCode::Char('S')));
        assert!(app.preview_big, "the share grows");
        assert_eq!(app.notice.as_deref(), Some("the share fills the screen, S puts it back"));
        handle_key(&mut app, key(KeyCode::Char('S')));
        assert!(!app.preview_big, "and shrinks again");
        // it goes when the call does, or it is the last picture for ever
        app.voice = Some("c6".to_owned());
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('v'))), Action::JoinVoice { channel: None });
        assert!(app.preview.is_none());
    }

    #[test]
    fn a_share_is_watched_from_the_list_of_them_until_it_ends() {
        use janem_discord::{ClientEvent, UserId};
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.voice = Some("6".to_owned());
        app.voice_members =
            vec![crate::app::VoiceRow { stream: true, ..crate::app::VoiceRow::new("8".into(), "zoetrope".into(), false, false) }];
        let picks = |app: &mut App| {
            app.open_overlay(OverlayKind::Streams);
            handle_key(app, key(KeyCode::Enter))
        };
        assert_eq!(picks(&mut app), Action::WatchShare { user: Some(UserId(8)) });
        let picture = |watched: bool, light: u8| {
            let blocks = vec![vec![light; 34]; 12];
            sender.try_send(ClientEvent::Share { user_id: None, columns: 34, rows: 12, blocks, watched }).unwrap();
        };
        // a camera in the same call does not flicker through it
        picture(true, 70);
        picture(false, 10);
        live.pump(&mut app);
        let shown = app.preview.clone().expect("a picture");
        assert_eq!((shown.name.as_str(), shown.blocks[0][0]), ("zoetrope", 70));
        // one that stands still says so, or it looks like it broke
        for (paused, title) in [(true, "preview: zoetrope, paused"), (false, "preview: zoetrope ")] {
            sender.try_send(ClientEvent::WatchPaused { paused }).unwrap();
            live.pump(&mut app);
            app.overlay = None;
            let frame = crate::dump_frame(&app, 120, 40);
            assert!(frame.contains(title), "{frame}");
        }
        assert_eq!(app.notice.as_deref(), Some("zoetrope's share goes on"));
        assert_eq!(picks(&mut app), Action::WatchShare { user: None }, "enter on it again stops");
        assert!(app.preview.is_none() && app.watching.is_none());

        picks(&mut app);
        sender.try_send(ClientEvent::WatchEnded { reason: Some("share: it was ended".to_owned()) }).unwrap();
        live.pump(&mut app);
        assert!(app.watching.is_none());
        assert_eq!(app.notice.as_deref(), Some("share: it was ended"));
    }

    #[test]
    fn the_picture_of_a_camera_goes_when_it_is_put_away() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.voice = Some("6".to_owned());
        let said = |on: bool| {
            let state = serde_json::json!({ "channel_id": "6", "user_id": "8", "self_video": on });
            let members = vec![janem_discord::voice::member_from_state(&state).unwrap()];
            sender.try_send(janem_discord::ClientEvent::VoiceMembers { channel_id: "6".to_owned(), members }).unwrap();
        };
        said(true);
        let blocks = vec![vec![50u8; 34]; 12];
        sender.try_send(janem_discord::ClientEvent::Share { user_id: Some("8".to_owned()), columns: 34, rows: 12, blocks, watched: false }).unwrap();
        live.pump(&mut app);
        assert!(app.preview.is_some());
        said(false);
        live.pump(&mut app);
        assert!(app.preview.is_none());
    }


    #[test]
    fn a_poll_is_ticked_in_a_list_and_sent_all_at_once() {
        let mut app = main_app();
        if let Some(row) = app.snapshot.messages.get_mut(0) {
            row.poll_answers = vec![
                (1, "yes".to_owned()),
                (2, "no".to_owned()),
                (3, "maybe".to_owned()),
            ];
        }
        app.message_index = 0;
        let message = app.snapshot.messages[0].id.clone();

        // the menu that answers a message offers the list
        app.open_overlay(OverlayKind::Actions);
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert!(labels.contains(&"vote on the poll".to_owned()), "{labels:?}");
        let at = labels.iter().position(|label| label == "vote on the poll").unwrap_or(0);
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Poll),
            "the answers are a list of their own"
        );

        // space ticks the row under the cursor, and the list stays up to tick another
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(' '))), Action::None);
        assert_eq!(app.poll_ticks, vec![1]);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Poll),
            "ticking one answer does not put the list away"
        );
        assert_eq!(handle_key(&mut app, key(KeyCode::Down)), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char(' '))), Action::None);
        assert_eq!(app.poll_ticks, vec![1, 2]);

        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        assert_eq!(labels[0], "[x] yes", "the first answer is ticked");
        assert_eq!(labels[1], "[x] no", "so is the second");
        assert_eq!(labels[2], "[ ] maybe", "and the third is not");
        assert_eq!(labels.last().map(String::as_str), Some("send 2 votes"));

        // the last row sends what is ticked, together
        for _ in 0..2 {
            let _ = handle_key(&mut app, key(KeyCode::Down));
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::VotePollMany { message: said, answers } => {
                assert_eq!(said, message, "the poll under the cursor");
                assert_eq!(answers, vec![1, 2], "both ticks, in the order they were made");
            }
            _ => panic!("the ticks should be sent together"),
        }
        assert!(app.poll_ticks.is_empty(), "the ticks go with the votes");
    }

    #[test]
    fn a_click_on_a_thread_branch_opens_that_thread() {
        let mut app = main_app();
        // the mock opens on the dms, and the dm list has no branches in it: a server's list is
        // where a thread hangs, so the test stands in one
        app.guild_index = app
            .snapshot
            .guilds
            .iter()
            .position(|guild| guild.id != "dm")
            .unwrap_or(0);
        // a thread under the first channel the list draws, because the mock carries none
        let channel = app
            .snapshot
            .channels
            .iter()
            .find(|row| !row.is_category && !row.is_voice && !row.is_forum)
            .map(|row| row.id.clone())
            .expect("a text channel near the top of the list");
        app.snapshot.threads.retain(|thread| thread.parent_id != channel);
        app.snapshot.threads.push(crate::app::ThreadRow {
            id: "t-click".to_owned(),
            name: "the homelab box".to_owned(),
            parent: "general".to_owned(),
            parent_id: channel,
            unread: false,
            last: "9".to_owned(),
            last_words: "it is back".to_owned(),
            messages: Some(3),
            people: Some(2),
            tags: Vec::new(),
            reactions: 0,
        });
        let _ = crate::dump_frame(&app, 80, 24);
        // a branch was drawn, and the table says which row it is on
        let drawn = app
            .thread_rows
            .borrow()
            .iter()
            .position(|span| span.is_some())
            .expect("a thread branch is drawn");
        let thread = app.snapshot.threads[drawn].id.clone();
        let (top, _) = app.thread_rows.borrow()[drawn].expect("the branch's row");
        let regions = app.regions.get();
        let click = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(
            handle_mouse(&mut app, wheel(click, regions.channels.x + 4, top)),
            Action::SelectChannel(thread),
            "a click on the branch opens the thread it is"
        );
    }

    #[test]
    fn delete_in_the_inbox_takes_the_row_off_the_list() {
        let mut app = main_app();
        app.snapshot.inbox = vec![inbox_row("c1", "9", "hello there")];
        app.open_overlay(OverlayKind::Inbox);
        match handle_key(&mut app, key(KeyCode::Delete)) {
            Action::Chore(janem_discord::Chore::Forget(id)) => {
                assert_eq!(id.0, 9, "the message the row was about");
            }
            _ => panic!("delete should take the row off the list"),
        }
        // and the same key in another list is nothing, because it belongs to the inbox
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        assert_eq!(handle_key(&mut app, key(KeyCode::Delete)), Action::None);
    }

    #[test]
    fn the_polls_space_belongs_to_the_polls_list() {
        let keymap = crate::keymap::Keymap::defaults();
        let space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE);
        assert_eq!(
            keymap.lookup_in_scope(&space, "poll"),
            Some(crate::keymap::Binding::TickPoll),
            "the poll's list reads space"
        );
        assert_eq!(
            keymap.lookup_in_scope(&space, "inbox"),
            None,
            "another list does not"
        );
        // and it is written under the poll's own table, with the other keys that belong to one
        // overlay
        let text = keymap.to_toml();
        let at = text.find("[scope.poll]").expect("the poll's own table");
        assert!(text[at..].contains("tick_poll"), "{text}");
        // space is still the leader everywhere else, and the file does not call that a clash
        assert_eq!(
            keymap.lookup(&space),
            Some(crate::keymap::Binding::Leader),
            "space out in the lists"
        );
        assert!(keymap.conflicts().is_empty(), "{:?}", keymap.conflicts());
    }

    #[test]
    fn the_cards_tab_belongs_to_your_own_card() {
        let keymap = crate::keymap::Keymap::defaults();
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(
            keymap.lookup_in_scope(&tab, "profile"),
            Some(crate::keymap::Binding::OtherHalf),
            "the card reads tab"
        );
        assert_eq!(keymap.lookup_in_scope(&tab, "poll"), None, "another overlay does not");
        // tab is still the pane key out in the lists, and the file does not call that a clash
        assert_eq!(
            keymap.lookup(&tab),
            Some(crate::keymap::Binding::PaneNext),
            "tab out in the lists"
        );
        assert!(keymap.conflicts().is_empty(), "{:?}", keymap.conflicts());
        // and the file writes it under the card's own table
        let text = keymap.to_toml();
        let at = text.find("[scope.profile]").expect("the card's own table");
        assert!(text[at..].contains("other_half"), "{text}");
    }

    #[test]
    fn a_click_on_the_and_more_row_opens_that_channels_threads() {
        let mut app = main_app();
        // the mock opens on the dms, and the dm list has no branches: a server's list is where
        // a thread hangs
        app.guild_index = app
            .snapshot
            .guilds
            .iter()
            .position(|guild| guild.id != "dm")
            .unwrap_or(0);
        let channel = app
            .snapshot
            .channels
            .iter()
            .find(|row| !row.is_category && !row.is_voice && !row.is_forum)
            .map(|row| row.id.clone())
            .expect("a text channel near the top of the list");
        // four threads, so the list draws three and counts the fourth
        app.snapshot.threads.retain(|thread| thread.parent_id != channel);
        for at in 0..4 {
            app.snapshot.threads.push(crate::app::ThreadRow {
                id: format!("t-more-{at}"),
                name: format!("thread {at}"),
                parent: "general".to_owned(),
                parent_id: channel.clone(),
                unread: false,
                last: "9".to_owned(),
                last_words: "it is back".to_owned(),
                messages: Some(3),
                people: Some(2),
                tags: Vec::new(),
                reactions: 0,
            });
        }
        let _ = crate::dump_frame(&app, 80, 24);
        let drawn = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.id == channel)
            .expect("the channel's own row");
        let (top, _) = app.more_rows.borrow()[drawn].expect("the and-more row is drawn");
        let regions = app.regions.get();
        let click = MouseEventKind::Down(MouseButton::Left);
        match handle_mouse(&mut app, wheel(click, regions.channels.x + 4, top)) {
            Action::FetchThreads { .. } => {}
            _ => panic!("a click on the count should ask for the channel's threads"),
        }
        assert_eq!(
            app.threads_channel,
            Some(channel),
            "the list is that channel's threads"
        );
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Threads)
        );
    }

    #[test]
    fn disconnecting_somebody_from_a_call_asks_first() {
        let mut app = main_app();
        let move_it = janem_discord::Chore::Move(
            janem_discord::GuildId(1),
            janem_discord::UserId(2),
            None,
        );
        app.chores = vec![(
            "disconnect sleepy".to_owned(),
            Action::Chore(move_it.clone()),
        )];
        let row = crate::app::OverlayItem {
            label: "disconnect sleepy".to_owned(),
            key: None,
            description: None,
        };
        assert_eq!(
            pick_chore(&mut app, Some(&row)),
            Action::None,
            "the question comes first"
        );
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::RowActions)
        );
        let labels: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect())
            .unwrap_or_default();
        let yes = labels
            .iter()
            .find(|label| label.starts_with("yes,"))
            .cloned()
            .unwrap_or_else(|| panic!("a yes is offered: {labels:?}"));
        assert!(yes.contains("disconnect sleepy"), "{yes}");
        let answer = crate::app::OverlayItem {
            label: yes,
            key: None,
            description: None,
        };
        assert_eq!(
            pick_chore(&mut app, Some(&answer)),
            Action::Chore(move_it),
            "and yes is the action it was asking about"
        );
    }

    #[test]
    fn the_class_of_writes_that_ask_first_is_named_once() {
        use janem_discord::Chore;
        let guild = janem_discord::GuildId(1);
        let channel = janem_discord::ChannelId(2);
        let user = janem_discord::UserId(3);
        for (what, action) in [
            ("leaving a server", Action::Chore(Chore::LeaveGuild(guild))),
            ("closing a channel", Action::Chore(Chore::Close(channel))),
            ("deleting a thread", Action::Chore(Chore::DeleteThread(channel))),
            ("blocking somebody", Action::Chore(Chore::Block(user))),
            ("taking somebody out of a call", Action::Chore(Chore::Move(guild, user, None))),
            (
                "moving somebody to a room",
                Action::Chore(Chore::Move(guild, user, Some(channel))),
            ),
        ] {
            assert!(action.asks_first(), "{what} is a write that cannot be taken back");
        }
        // and what can be taken back does not ask
        for (what, action) in [
            ("a mute", Action::Chore(Chore::Mute { guild: Some(guild), channel: None, minutes: None })),
            ("a pin", Action::Chore(Chore::PinPost(channel, true))),
        ] {
            assert!(!action.asks_first(), "{what} can be taken back");
        }
    }

    #[test]
    fn a_number_votes_for_that_answer_of_the_poll() {
        let mut app = main_app();
        // a message with a poll under the cursor
        if let Some(row) = app.snapshot.messages.get_mut(0) {
            row.poll_answers = vec![(1, "yes".to_owned()), (2, "no".to_owned())];
        }
        app.message_index = 0;

        match handle_key(&mut app, key(KeyCode::Char('2'))) {
            Action::VotePoll { answer, message } => {
                assert_eq!(answer, 2, "the second answer");
                assert_eq!(message, app.snapshot.messages[0].id);
            }
            _ => panic!("a number should vote"),
        }
        assert_eq!(app.notice.as_deref(), Some("voted for no"));

        // a number with no poll under the cursor does nothing at all
        app.message_index = 1;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('1'))), Action::None);
        // the same one again takes it back
        app.snapshot.messages[0].extras = vec!["  1. yes  1  bar 100% - your vote".to_owned()];
        app.message_index = 0;
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('1'))), Action::VotePoll { answer: 1, .. }));
        assert_eq!(app.notice.as_deref(), Some("took back the vote for yes"));
        app.snapshot.messages[0].poll_answers = (1..=10).map(|id| (id, format!("n{id}"))).collect();
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('0'))), Action::VotePoll { answer: 10, .. }));
        app.snapshot.messages[0].poll_answers.truncate(2);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('0'))), Action::None);
        // and a number past the last answer does nothing either
        app.message_index = 0;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('9'))), Action::None);
    }

    #[test]
    fn a_number_focuses_the_pane_it_names_unless_a_poll_wants_it() {
        let mut app = main_app();
        // a message with no poll under the cursor: the number is the pane's
        app.message_index = 0;
        app.snapshot.messages[0].poll_answers.clear();
        for (digit, pane) in [
            ('1', Pane::Guilds),
            ('2', Pane::Channels),
            ('3', Pane::Messages),
            ('4', Pane::Members),
        ] {
            app.focus = Pane::Channels;
            assert_eq!(handle_key(&mut app, key(KeyCode::Char(digit))), Action::None);
            assert_eq!(app.focus, pane, "{digit} should focus {pane:?}");
        }
        // and a poll under the cursor takes the number first, without moving the keys
        app.snapshot.messages[0].poll_answers = vec![(1, "yes".to_owned())];
        app.focus = Pane::Members;
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('1'))), Action::VotePoll { .. }));
        assert_eq!(app.focus, Pane::Members, "a vote is not a jump");
    }

    #[test]
    fn typing_a_number_in_the_composer_does_not_vote() {
        let mut app = main_app();
        if let Some(row) = app.snapshot.messages.get_mut(0) {
            row.poll_answers = vec![(1, "yes".to_owned())];
        }
        app.message_index = 0;
        app.editing = true;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('1'))), Action::None);
    }

    #[test]
    fn f_outside_a_forum_says_what_it_needs() {
        let mut app = main_app();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('F'))), Action::None);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("open one first"),
            "the notice says what is missing"
        );
    }

    #[test]
    fn what_a_place_does_not_take_is_said_and_the_words_stay() {
        use janem_discord::permission;
        let mut app = main_app();
        let send = |app: &mut App, words: &str| {
            (app.editing, app.composer, app.composer_at, app.notice) = (true, words.to_owned(), None, None);
            let did = handle_key(app, key(KeyCode::Enter));
            (did, app.notice.clone().unwrap_or_default(), app.composer.clone())
        };
        let kept = |why: &str, words: &str| (Action::None, why.to_owned(), words.to_owned());
        app.granted = Some(permission::VIEW | permission::SEND | permission::SEND_IN_THREADS);
        assert_eq!(send(&mut app, "/ping now"), kept("commands cannot be used here", "/ping now"));
        app.pending_files = vec!["C:\\shots\\one.png".to_owned()];
        assert_eq!(send(&mut app, "look"), kept(NO_FILES, "look"));
        app.pending_files.clear();
        (app.editing, app.notice) = (false, None);
        handle_key(&mut app, key(KeyCode::Char('a')));
        assert!(app.overlay.is_none() && app.notice.as_deref() == Some(NO_FILES), "{:?}", app.notice);

        // a locked thread is only for the people who look after them
        app.locked = true;
        assert_eq!(send(&mut app, "hello"), kept("this thread is locked", "hello"));
        app.granted = Some(permission::SEND | permission::SEND_IN_THREADS | permission::MANAGE_THREADS);
        assert_eq!(send(&mut app, "hello").0, Action::Send("hello".to_owned()));
        app.locked = false;

        // a forum that wants a tag, with more of them than a post takes
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = (1..=7).map(|at| (at.to_string(), format!("tag {at}"))).collect();
        (app.needs_tag, app.posting) = (true, Some("c3".to_owned()));
        let words = "a title\nand a post";
        assert_eq!(send(&mut app, words), kept("a post here needs a tag, tab picks one", words));
        for _ in 0..7 {
            handle_key(&mut app, key(KeyCode::Tab));
        }
        assert_eq!(app.post_tags, ["3", "4", "5", "6", "7"]);
        handle_key(&mut app, key(KeyCode::Tab));
        assert!(app.post_tags.is_empty(), "after the last there are none again");
        handle_key(&mut app, key(KeyCode::Tab));
        let long = format!("{}\nand a post", "a".repeat(101));
        assert_eq!(send(&mut app, &long).1, "the title is 101 characters and discord takes 100");
        assert!(matches!(send(&mut app, words).0, Action::CreateForumPost { tags, .. } if tags == ["1"]));
    }

    #[test]
    fn tab_picks_forum_tags_and_a_post_carries_them() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = vec![
            ("1".to_owned(), "art".to_owned()),
            ("2".to_owned(), "music".to_owned()),
        ];
        handle_key(&mut app, key(KeyCode::Char('M')));
        assert!(app.posting.is_some(), "M starts a post");

        // each press adds the next tag, and the notice says which
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.post_tags, vec!["1".to_owned()]);
        assert_eq!(app.notice.as_deref(), Some("tagged art"));
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.post_tags, vec!["1".to_owned(), "2".to_owned()]);

        // with every tag chosen, a press clears them rather than sticking
        handle_key(&mut app, key(KeyCode::Tab));
        assert!(app.post_tags.is_empty());
        assert_eq!(app.notice.as_deref(), Some("no tags on this post"));

        // one tag on the post, and the words go with it
        handle_key(&mut app, key(KeyCode::Tab));
        for ch in "my fan is loud".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
        for ch in "it hums at night".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::CreateForumPost { tags, title, .. } => {
                assert_eq!(tags, vec!["1".to_owned()]);
                assert_eq!(title, "my fan is loud");
            }
            _ => panic!("enter should have made a post"),
        }
    }

    #[test]
    fn a_post_is_tagged_and_untagged_and_a_moderators_tag_is_left_to_them() {
        use janem_discord::{ChannelId, Chore, Standing, permission};
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.forum_tag_list = (1..=7).map(|at| (at.to_string(), format!("t{at}"))).collect();
        app.forum_tags_kept = vec!["2".to_owned(), "7".to_owned()];
        app.thread_open = Some(("22".to_owned(), "fans".to_owned()));
        app.focus = Pane::Messages;
        let wear = |app: &mut App, tags: &[u64]| {
            let tags = tags.iter().map(|at| format!("t{at}")).collect();
            app.all_posts = vec![crate::app::PostRow { id: "22".to_owned(), title: "fans".to_owned(), tags }];
        };
        let rows = |app: &App| -> Vec<(String, [u64; 5])> {
            let tags = |(words, action)| match action {
                Action::Chore(Chore::Tags(ChannelId(22), tags)) => Some((words, tags)),
                _ => None,
            };
            chores(app).into_iter().filter_map(tags).collect()
        };
        let has = |rows: &[(String, [u64; 5])], words: &str| rows.iter().any(|(row, _)| row == words);

        // a moderator has all of them
        app.granted = Some(permission::VIEW | permission::MANAGE_THREADS);
        wear(&mut app, &[1, 2]);
        let now = rows(&app);
        assert_eq!(now.len(), 7);
        assert_eq!(now[0], ("take off the tag t1".to_owned(), [2, 0, 0, 0, 0]));
        assert_eq!(now[2], ("tag it t3".to_owned(), [1, 2, 3, 0, 0]));
        // five is all it takes, and then only fewer
        wear(&mut app, &[1, 2, 3, 4, 5]);
        assert!(rows(&app).iter().all(|(words, _)| words.starts_with("take off")));

        // somebody else has only their own post, and not the tags that are kept
        app.granted = Some(permission::VIEW | permission::SEND);
        wear(&mut app, &[1, 2]);
        assert!(rows(&app).is_empty(), "not theirs");
        app.standings.insert(22, Standing { mine: true, ..Standing::default() });
        let now = rows(&app);
        assert!(!has(&now, "take off the tag t2") && !has(&now, "tag it t7"), "{now:?}");
        assert!(now.contains(&("take off the tag t1".to_owned(), [2, 0, 0, 0, 0])), "the kept one stays on");
        // the last one stays where one is needed
        app.needs_tag = true;
        wear(&mut app, &[1]);
        assert!(!has(&rows(&app), "take off the tag t1"));
        app.standings.insert(22, Standing { mine: true, closed: true, ..Standing::default() });
        assert!(rows(&app).is_empty(), "a closed one is opened first");

        // and a new post is not offered what it would be refused for
        app.posting = Some("c3".to_owned());
        app.editing = true;
        for _ in 0..3 {
            handle_key(&mut app, key(KeyCode::Tab));
        }
        assert_eq!(app.post_tags, ["1", "3", "4"]);
    }

    #[test]
    fn somebody_a_moderator_muted_is_told_so() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [] });
        cache.writer().write().unwrap().apply("READY", &ready).unwrap();
        live.pump(&mut app);
        (app.voice, app.voice_sound, app.mic_open) = (Some("500".to_owned()), true, true);
        let mut now = |app: &mut App, own: serde_json::Value| {
            let mut state = json!({ "guild_id": "100", "user_id": "1", "channel_id": "500" });
            state.as_object_mut().unwrap().extend(own.as_object().unwrap().clone());
            cache.writer().write().unwrap().apply("VOICE_STATE_UPDATE", &state).unwrap();
            let channel_id = janem_discord::ChannelId(500);
            let members = cache.read(|cache| cache.in_call(channel_id));
            app.notice = None;
            sender.try_send(janem_discord::ClientEvent::VoiceMembers { channel_id: "500".to_owned(), members }).unwrap();
            live.pump(app);
            app.voice_state = "voice: connected, 1 in the call".to_owned();
            let frame = crate::dump_frame(app, 120, 30);
            (app.notice.take(), frame.contains("mic open"), frame)
        };
        let (said, open, _) = now(&mut app, json!({}));
        assert!(said.is_none() && open, "{said:?}");
        let (said, open, frame) = now(&mut app, json!({ "mute": true }));
        assert_eq!(said.as_deref(), Some("muted by a moderator"));
        assert!(!open && frame.contains("muted by a moderator"), "{frame}");
        assert_eq!(now(&mut app, json!({ "mute": true, "self_mute": true })).0, None, "it was said once");
        assert_eq!(now(&mut app, json!({})).0.as_deref(), Some("you can be heard again"));
        assert_eq!(now(&mut app, json!({ "suppress": true })).0.as_deref(), Some("you cannot speak here"));
    }

    #[test]
    fn a_moderators_mute_is_offered_or_its_undoing_and_not_both() {
        let mut app = main_app();
        app.snapshot.guilds[app.guild_index].id = "10".to_owned();
        app.channel_index = app.snapshot.channels.iter().position(|row| row.is_voice).unwrap();
        app.snapshot.channels[app.channel_index].id = "500".to_owned();
        app.voice = Some("500".to_owned());
        app.focus = Pane::Channels;
        app.voice_members = vec![crate::app::VoiceRow::new("7".into(), "sam".into(), true, false)];
        let offered = |app: &App| -> Vec<String> {
            chores(app).into_iter().map(|(words, _)| words).filter(|words| words.starts_with("server ")).collect()
        };
        // their own mute is theirs
        assert_eq!(offered(&app), ["server mute sam", "server deafen sam"]);
        app.voice_members[0].hush.mute = true;
        app.voice_members[0].hush.deaf = true;
        assert_eq!(offered(&app), ["server unmute sam", "server undeafen sam"]);
    }

    #[test]
    fn a_post_with_no_body_is_refused_and_the_words_are_kept() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        handle_key(&mut app, key(KeyCode::Char('M')));
        for ch in "just a title".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.composer, "just a title");
        assert!(app.editing);
        assert!(app.notice.as_deref().unwrap_or("").contains("needs a title line"));
    }

    #[test]
    fn v_joins_the_voice_channel_under_the_cursor_and_leaves_again() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        // the mock has one voice channel, lounge
        let lounge = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.is_voice)
            .expect("a voice channel");
        app.channel_index = lounge;

        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('v'))),
            Action::JoinVoice { channel: Some("c6".to_owned()) }
        );
        assert_eq!(app.voice.as_deref(), Some("c6"));
        assert!(app.voice_state.contains("joining"));

        // the same key leaves
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('v'))),
            Action::JoinVoice { channel: None }
        );
        assert!(app.voice.is_none());
    }


    #[test]
    fn s_shares_the_screen_only_from_inside_a_call() {
        let mut app = main_app();
        // outside a call the key explains itself instead of pretending
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('s'))), Action::None);
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("join a voice channel"),
            "the notice says what is missing"
        );

        // inside a call one press starts the share and the next stops it
        app.voice = Some("c6".to_owned());
        app.notice = None;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('s'))),
            Action::ShareScreen { on: true }
        );
        assert!(app.sharing);
        assert_eq!(app.voice_state, "sharing your screen");
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('s'))),
            Action::ShareScreen { on: false }
        );
        assert!(!app.sharing);
        assert_eq!(app.voice_state, "stopped sharing");
    }

    #[test]
    fn leaving_the_call_drops_the_share_with_it() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.sharing = true;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('v'))),
            Action::JoinVoice { channel: None }
        );
        assert!(!app.sharing, "no share without a call");
    }


    #[test]
    fn the_talk_key_toggles_the_microphone_where_a_release_cannot_be_seen() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.hold_to_talk = false;
        let talk = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, talk), Action::Talking { on: false });
        assert!(!app.mic_open);
        assert_eq!(handle_key(&mut app, talk), Action::Talking { on: true });
        assert!(app.mic_open);
    }

    #[test]
    fn holding_talks_and_letting_go_stops() {
        let mut app = main_app();
        app.voice = Some("c6".to_owned());
        app.hold_to_talk = true;
        let mut talk = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, talk), Action::Talking { on: true });
        assert!(app.mic_open);
        talk.kind = KeyEventKind::Release;
        assert_eq!(handle_key(&mut app, talk), Action::Talking { on: false });
        assert!(!app.mic_open);
    }

    #[test]
    fn the_talk_key_outside_a_call_says_what_it_needs() {
        let mut app = main_app();
        app.voice = None;
        let talk = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, talk), Action::None);
        assert!(app.notice.as_deref().unwrap_or_default().contains("join a call"));
    }

    #[test]
    fn a_call_shows_the_share_key_in_the_hint_line() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.voice = Some("c6".to_owned());
        app.voice_members = vec![crate::app::VoiceRow {
            hush: Default::default(),
            user_id: "7".to_owned(),
            name: "rohan".to_owned(),
            muted: false,
            deaf: false,
            local_muted: false,
            gain: 100,
            speaking: true,
            stream: false,
            video: false,
        }];
        let frame = crate::dump_frame(&app, 100, 30);
        let bottom = frame.lines().last().unwrap_or_default();
        println!("{frame}");
        assert!(
            bottom.contains("s share"),
            "the hint line names the share key: {bottom}"
        );
        assert!(bottom.contains("v leave"), "and still names leaving: {bottom}");
        // the microphone's state and its key are both on screen, since a shut one is
        // silent with no other sign
        assert!(bottom.contains("talk"), "the hint names the talk key: {bottom}");
        assert!(bottom.contains("mic open"), "and says the microphone is open: {bottom}");
    }

    #[test]
    fn v_on_a_text_channel_says_what_it_needs() {
        let mut app = main_app();
        // the mock rail starts with the dms row, where v is about calling somebody
        app.guild_index = 1;
        app.focus = Pane::Channels;
        app.channel_index = 1;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('v'))), Action::None);
        assert!(app.notice.as_deref().unwrap_or("").contains("voice channel"));
    }

    #[test]
    #[test]
    fn the_channel_under_the_keys_can_be_marked_read_by_its_own_chord() {
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Messages;
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        let ran = handle_key(&mut app, key(KeyCode::Char('r')));
        assert!(
            matches!(ran, Action::Chore(janem_discord::Chore::Read(channel)) if channel == janem_discord::ChannelId(900000000000000001)),
            "the channel under the keys is the one marked read: {ran:?}"
        );
    }

    #[test]
    fn the_closed_threads_are_a_chord_of_their_own() {
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Messages;
        // the prefix opens the chord and runs nothing by itself
        let opened = handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(opened, Action::None);
        let ran = handle_key(&mut app, key(KeyCode::Char('h')));
        assert!(
            matches!(ran, Action::Ask(janem_discord::Ask::Archived(channel, None)) if channel == janem_discord::ChannelId(900000000000000001)),
            "the channel under the keys was asked for its closed threads: {ran:?}"
        );
    }

    #[test]
    fn ctrl_x_then_l_asks_before_leaving_the_server() {
        let mut app = main_app();
        app.guild_index = 1;
        // the prefix opens the chord and runs nothing by itself
        let opened = handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(opened, Action::None);
        let asked = handle_key(&mut app, key(KeyCode::Char('l')));
        assert_eq!(asked, Action::None, "nothing is left until the question is answered");
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Confirm));
        assert!(app.leaving_server.is_some(), "the server waits for the answer");
        let rows: Vec<String> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|row| row.label.clone()).collect())
            .unwrap_or_default();
        assert!(rows.iter().any(|row| row.starts_with("yes")), "the question offers a yes: {rows:?}");
        assert!(rows.iter().any(|row| row.starts_with("no")), "and a way to stay: {rows:?}");
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("leave "),
            "the line says which server is being left: {:?}",
            app.notice
        );
        // the row that says no leaves the server alone and puts the question away
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.leaving_server.is_none(), "the question is answered once");
    }

    #[test]
    fn answering_yes_to_leaving_sends_the_leave_of_that_server() {
        let mut app = main_app();
        app.guild_index = 1;
        let id = app.snapshot.guilds[1].id.clone();
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        handle_key(&mut app, key(KeyCode::Char('l')));
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert!(
            matches!(ran, Action::Chore(janem_discord::Chore::LeaveGuild(guild)) if guild.0.to_string() == id),
            "the server that was asked about is the one left: {ran:?}"
        );
        assert!(app.leaving_server.is_none(), "the question is answered once");
    }

    #[test]
    fn a_leave_question_put_away_leaves_the_delete_its_own_answer() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        app.guild_index = 1;
        app.message_index = 1;
        // a leave question put away with esc leaves nothing behind for the delete's answer
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        handle_key(&mut app, key(KeyCode::Char('l')));
        app.close_overlay();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('d'))), Action::None);
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert!(matches!(ran, Action::Delete { .. }), "the delete still deletes: {ran:?}");
        assert!(app.leaving_server.is_none(), "the leave question is gone");
    }

    #[test]
    fn ctrl_x_then_n_turns_the_servers_news_off_and_says_so() {
        let mut app = main_app();
        app.guild_index = 1;
        let id = app.snapshot.guilds[1].id.clone();
        // the prefix opens the chord and runs nothing by itself
        assert_eq!(handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)), Action::None);
        let ran = handle_key(&mut app, key(KeyCode::Char('n')));
        assert!(
            matches!(ran, Action::Chore(janem_discord::Chore::ServerNews(guild, 2)) if guild.0.to_string() == id),
            "the server under the keys has its news turned off: {ran:?}"
        );
        assert!(
            app.notice.as_deref().unwrap_or_default().contains("off"),
            "the line says what the key did: {:?}",
            app.notice
        );
    }

    #[test]
    fn a_tick_on_a_question_is_kept_and_says_it_cannot_be_sent() {
        let mut app = main_app();
        app.snapshot.onboarding = vec![janem_discord::Prompt {
            id: "1".into(),
            title: "what do you do".into(),
            dropdown: false,
            required: true,
            options: vec![
                janem_discord::PromptOption { id: "10".into(), title: "make things".into(), ..Default::default() },
                janem_discord::PromptOption { id: "11".into(), title: "break things".into(), ..Default::default() },
            ],
        }];
        app.open_overlay(OverlayKind::Onboarding);
        // the answers are the rows under the question, so the row after it is the first answer
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.selected), Some(0));
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.selected),
            Some(1),
            "j walks the rows"
        );
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(
            app.onboarding_picks.get("1").map(Vec::as_slice),
            Some(["10".to_owned()].as_slice()),
            "the first answer is ticked"
        );
        // the tick shows on the row it was made on
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("\u{2713} make things"), "the row says it is ticked");
        // and the row that would send them says why it cannot
        for _ in 0..3 {
            handle_key(&mut app, key(KeyCode::Char('j')));
        }
        handle_key(&mut app, key(KeyCode::Enter));
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("no way to record"), "the notice says why: {said}");
    }

    #[test]
    fn a_server_that_owes_answers_opens_its_questions_instead_of_the_box() {
        let mut app = main_app();
        app.snapshot.onboarding_owed = true;
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Onboarding));
        assert!(!app.editing, "the box did not open");
    }

    #[test]
    fn j_and_k_walk_the_channels_and_step_over_the_headings() {
        let mut app = main_app();
        app.loaded_channel = Some("900000000000000001".to_owned());
        app.focus = Pane::Channels;
        let on = |app: &App| app.selected_channel().map(|row| row.name.clone()).unwrap_or_default();
        // it starts on a channel, and the heading over it is not one
        assert_eq!(on(&app), "general");
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(on(&app), "general");
        assert!(app.notice.as_deref().unwrap_or_default().contains("top of the list"));
        for name in ["help", "showcase", "off-topic", "lounge"] {
            handle_key(&mut app, key(KeyCode::Char('j')));
            assert_eq!(on(&app), name);
        }
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(on(&app), "off-topic");

        // a folded category is a row of its own, so it is landed on, and opening it puts
        // the cursor back among the channels
        app.toggle_fold();
        assert_eq!(on(&app), "TEXT CHANNELS");
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(on(&app), "lounge");
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(on(&app), "TEXT CHANNELS");
        app.toggle_fold();
        assert_eq!(on(&app), "general");
    }

    #[test]
    fn a_folded_category_leaves_the_channel_that_was_open_open() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        app.loaded_channel = Some("c2".to_owned());
        app.channel_index = 2;
        app.toggle_fold();
        assert!(app.selected_channel().is_some_and(|row| row.is_category));
        assert_eq!(app.reading_channel().as_deref(), Some("c2"));
        // a message goes there as well, since a category cannot be spoken in
        assert_eq!(app.composer_channel().as_deref(), Some("c2"));
        app.toggle_fold();
        assert_eq!(app.channel_index, 2);
    }

    #[test]
    fn a_line_to_type_in_takes_every_letter_and_the_arrows_walk_the_list() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        for ch in "jk o".chars() {
            assert_eq!(handle_key(&mut app, key(KeyCode::Char(ch))), Action::None);
        }
        assert_eq!(app.overlay.as_ref().unwrap().query, "jk o");
        app.open_overlay(OverlayKind::Gifs);
        handle_key(&mut app, key(KeyCode::Down));
        assert_eq!(app.overlay.as_ref().unwrap().selected, 1);
        // a list with no such line is walked with the letters until something is typed
        app.open_overlay(OverlayKind::Settings);
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(app.overlay.as_ref().unwrap().selected, 1);
        assert!(app.overlay.as_ref().unwrap().query.is_empty());
        handle_key(&mut app, key(KeyCode::Char('t')));
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains(" t"), "what is typed is on screen:\n{frame}");
        assert!(app.overlay.as_ref().unwrap().typing());
    }

    #[test]
    fn every_row_of_the_command_list_runs_something() {
        for (label, _, _) in crate::app::PALETTE {
            // reading the clipboard is asking the real machine, which a test does not do
            if label.starts_with("paste") {
                continue;
            }
            let mut app = main_app();
            app.focus = Pane::Messages;
            app.open_overlay(OverlayKind::Palette);
            let row = app.overlay.as_ref().unwrap().items.iter().position(|item| item.label == *label);
            app.overlay.as_mut().unwrap().selected = row.expect("the row is in the list");
            app.overlay.as_mut().unwrap().query.clear();
            let before = format!("{app:?}").replace("Palette", "");
            let action = handle_key(&mut app, key(KeyCode::Enter));
            app.overlay = app.overlay.take().filter(|overlay| overlay.kind != OverlayKind::Palette);
            let spoke = app.notice.is_some() || app.overlay.is_some() || app.editing;
            assert!(
                action != Action::None || spoke || format!("{app:?}") != before,
                "{label} did nothing"
            );
        }
    }

    #[test]
    fn the_letters_a_menu_shows_run_their_rows() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.open_overlay(OverlayKind::Actions);
        handle_key(&mut app, key(KeyCode::Char('R')));
        assert!(app.reply_to.is_some() && app.overlay.is_none());

        // deleting asks, n keeps it and y is the only letter that does not
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.open_overlay(OverlayKind::Actions);
        handle_key(&mut app, key(KeyCode::Char('d')));
        assert_eq!(app.overlay.as_ref().map(|o| o.kind), Some(OverlayKind::Confirm));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('n'))), Action::None);
        assert!(app.overlay.is_none());
        handle_key(&mut app, key(KeyCode::Char('d')));
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('y'))), Action::Delete { .. }));
    }

    #[test]
    fn a_person_picked_from_a_filtered_list_is_the_person_on_the_row() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::People);
        for ch in "sleepy".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.group_picks, vec!["5".to_owned()]);
    }

    #[test]
    fn a_pinned_emoji_goes_to_the_top_and_stays_there() {
        let folder = std::env::temp_dir().join(format!("janem-pins-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let config = folder.join("config.toml");
        let mut app = main_app();
        app.config_path = Some(config.clone());
        app.open_overlay(OverlayKind::Reactions);
        for ch in "rocket".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let pin = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL);
        handle_key(&mut app, pin);
        let first = |app: &App| app.overlay.as_ref().unwrap().items[0].label.clone();
        assert!(first(&app).ends_with("rocket"), "{}", first(&app));
        assert_eq!(app.overlay.as_ref().unwrap().query, "rocket", "the filter is kept");

        // it is there again after a restart
        let mut again = main_app();
        again.config_path = Some(config);
        again.load_pinned_emoji();
        again.open_overlay(OverlayKind::Reactions);
        assert!(first(&again).ends_with("rocket"));
        assert!(matches!(
            handle_key(&mut again, key(KeyCode::Enter)),
            Action::React { emoji, .. } if emoji == "\u{1f680}"
        ));

        // and the same key lets it go
        handle_key(&mut app, pin);
        assert!(app.pinned_emoji.is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_viewer_walks_saves_copies_and_plays_what_came_with_a_message() {
        let folder = std::env::temp_dir().join(format!("janem-viewer-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("out")).unwrap();
        let here = folder.join("a.png");
        std::fs::write(&here, b"not really a picture").unwrap();
        let here = here.display().to_string();
        let second = "https://cdn.discordapp.com/x/b.mp4?ex=1&is=2".to_owned();
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.message_index = 2;
        app.snapshot.messages[2].medias = vec![here.clone()];
        app.snapshot.messages[2].attachment_urls =
            vec!["https://cdn.discordapp.com/x/a.png?ex=1&is=2".to_owned(), second.clone()];

        handle_key(&mut app, key(KeyCode::Char('V')));
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains("a.png") && frame.contains("1 of 2"), "{frame}");
        for said in ["y link", "s save", "p open", "+/- zoom", "esc closes"] {
            assert!(frame.contains(said), "the viewer does not name {said}:\n{frame}");
        }
        // what is here is opened from here, and saved under its own name, twice if asked
        // twice rather than over the first
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('p'))), Action::OpenUrl { url: here });
        for _ in 0..2 {
            let file = app.viewer_files()[0].clone();
            assert_eq!(save_viewed_into(&mut app, file, &folder.join("out")), Action::None);
        }
        assert!(folder.join("out/a.png").exists() && folder.join("out/a (1).png").exists());

        // the next one is not on this machine, so it is played and fetched from discord
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(app.viewer_at, 1);
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('p'))),
            Action::OpenUrl { url: second.clone() }
        );
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('s'))),
            Action::FetchAttachment { message_id: "m3".into(), url: second, filename: "b.mp4".into() }
        );
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert!(app.notice.as_deref().unwrap_or_default().contains("last file"));

        // closer, closer, no further, and back to all of it with one key
        for wanted in [1, 2, 2] {
            handle_key(&mut app, key(KeyCode::Char('+')));
            assert_eq!(app.viewer_zoom, wanted);
        }
        handle_key(&mut app, key(KeyCode::Char('z')));
        assert_eq!(app.viewer_zoom, 0);
        // letting go of a key is not pressing it again
        let mut up = key(KeyCode::Char('+'));
        up.kind = KeyEventKind::Release;
        handle_key(&mut app, up);
        assert_eq!(app.viewer_zoom, 0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_is_saved_as_itself_when_a_picture_is_on_the_same_message() {
        let folder = std::env::temp_dir().join(format!("janem-mixed-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("out")).unwrap();
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.message_index = 2;
        let url = |name: &str| format!("https://cdn.discordapp.com/x/{name}?ex=1&is=2");
        // only the picture has been fetched, under the name it is kept by here
        let picture = folder.join(kept("7", &url("a.png")));
        std::fs::write(&picture, b"a picture").unwrap();
        let row = &mut app.snapshot.messages[2];
        row.id = "7".to_owned();
        row.medias = vec![picture.display().to_string()];
        row.attachment_urls = vec![url("notes.zip"), url("a.png")];
        app.viewer_message = Some("7".to_owned());
        let files = app.viewer_files();
        assert_eq!(files.len(), 2);
        let asked = save_viewed_into(&mut app, files[0].clone(), &folder.join("out"));
        let wrong = folder.join("out/notes.zip").exists();
        save_viewed_into(&mut app, files[1].clone(), &folder.join("out"));
        let right = std::fs::read(folder.join("out/a.png")).ok();
        // and taking the pictures out calls them what they were called
        let _ = std::fs::remove_file(folder.join("out/a.png"));
        save_picture_into(&mut app, &folder.join("out"));
        let named = folder.join("out/a.png").exists();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(!wrong, "the picture was saved as the zip");
        assert_eq!(asked, Action::FetchAttachment { message_id: "7".into(), url: url("notes.zip"), filename: "notes.zip".into() });
        assert_eq!(right.as_deref(), Some(&b"a picture"[..]));
        assert!(named, "the picture was saved under the name it is kept by");
    }

    /// what a file is called where janem keeps it
    fn kept(id: &str, url: &str) -> String {
        crate::app::kept_name(id, url).unwrap()
    }

    #[test]
    fn pictures_are_in_the_order_they_were_posted_whichever_came_first() {
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        let mut app = main_app();
        app.settings.pictures = true;
        let url = |at: u8| format!("https://cdn.discordapp.com/x/{at}.png?ex=1");
        let path = |at: u8| format!("kept/{}", kept("7", &url(at)));
        for at in [3, 1, 2] {
            let message_id = janem_discord::MessageId(7);
            sender.try_send(janem_discord::ClientEvent::AttachmentReady { message_id, url: url(at), path: path(at) }).unwrap();
        }
        let mut row = app.snapshot.messages[2].clone();
        live.pump(&mut app);
        row.id = "7".to_owned();
        row.attachment_urls = [1, 2, 3].map(url).to_vec();
        app.snapshot.messages = vec![row];
        live.put_pictures(&mut app);
        assert_eq!(app.snapshot.messages[0].medias, [1, 2, 3].map(path));
    }

    #[test]
    fn one_picture_that_does_not_come_leaves_the_others_to_come() {
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        let mut app = main_app();
        let row = &mut app.snapshot.messages[2];
        row.id = "7".to_owned();
        row.attachment_urls = ["a", "b"].map(|name| format!("https://cdn.discordapp.com/x/{name}.png")).to_vec();
        let url = row.attachment_urls[0].clone();
        app.requested_media.insert("7:0".to_owned());
        let message_id = janem_discord::MessageId(7);
        sender.try_send(janem_discord::ClientEvent::AttachmentFailed { message_id, url, reason: "gone".into() }).unwrap();
        live.pump(&mut app);
        assert!(app.requested_media.contains("7:0") && !app.requested_media.contains("7:1"));
    }

    #[test]
    fn the_viewer_says_why_there_is_nothing_to_see() {
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.message_index = 2;
        let mut row = app.snapshot.messages[2].clone();
        row.id = "7".to_owned();
        row.medias.clear();
        row.attachment_is_image = true;
        row.attachment_urls = ["a.png", "b.png", "notes.zip"].map(|name| format!("https://cdn.discordapp.com/x/{name}")).to_vec();
        let message_id = janem_discord::MessageId(7);
        let url = row.attachment_urls[0].clone();
        let gone = janem_discord::ClientEvent::AttachmentFailed { message_id, url, reason: "it is not there any more".into() };
        sender.try_send(gone).unwrap();
        let before = app.snapshot.clone();
        live.pump(&mut app);
        app.snapshot = before;
        app.snapshot.messages[2] = row;
        app.message_index = 2;
        app.settings.pictures = true;
        handle_key(&mut app, key(KeyCode::Char('V')));
        let says = |app: &mut App, at: usize, what: &str| {
            show_file(app, at);
            let frame = crate::dump_frame(app, 100, 30);
            assert!(frame.contains(what), "file {at} does not say {what:?}:\n{frame}");
        };
        says(&mut app, 1, "still downloading");
        says(&mut app, 2, "does not play this one");
        says(&mut app, 0, "it is not there any more");
        app.settings.pictures = false;
        says(&mut app, 1, "pictures are off");
    }

    #[test]
    fn a_mention_is_taken_off_the_list_here_and_from_elsewhere() {
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        let mut app = main_app();
        let row = |id: u64, text: &str| janem_discord::Row {
            text: text.to_owned(),
            message: Some(janem_discord::MessageId(id)),
            mention: true,
            ..Default::default()
        };
        let rows = [row(1, "ana: one"), row(2, "bo: two"), row(3, "cy: one more"), row(4, "di: four")].to_vec();
        sender.try_send(janem_discord::ClientEvent::Answer { rows }).unwrap();
        live.pump(&mut app);
        assert!(crate::dump_frame(&app, 100, 30).contains("delete takes one off"));
        let on = |app: &App| {
            let overlay = app.overlay.as_ref().unwrap();
            overlay.filtered().get(overlay.selected).map(|item| item.label.clone()).unwrap_or_default()
        };
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Down));
        assert_eq!(on(&app), "cy: one more");
        // one above it goes on a phone, and the cursor stays on what it was on
        let gone = |id| janem_discord::ClientEvent::MentionForgotten(janem_discord::MessageId(id));
        sender.try_send(gone(1)).unwrap();
        live.pump(&mut app);
        assert_eq!(on(&app), "cy: one more");
        let asked = handle_key(&mut app, key(KeyCode::Delete));
        assert_eq!(asked, Action::Chore(janem_discord::Chore::Forget(janem_discord::MessageId(3))));
        assert_eq!(on(&app), "di: four");
        assert_eq!(app.answers.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), ["bo: two", "di: four"]);
        // an answer that is no mention has nothing to take off
        app.answers = vec![janem_discord::Row { mention: false, ..row(9, "a search") }];
        app.open_overlay(OverlayKind::Answers);
        assert_eq!(handle_key(&mut app, key(KeyCode::Delete)), Action::None);
        assert!(!crate::dump_frame(&app, 100, 30).contains("delete takes one off"));
    }

    #[test]
    fn a_message_to_be_read_aloud_is_held_by_what_holds_any_other() {
        use janem_discord::permission;
        let type_it = |app: &mut App| {
            app.focus = Pane::Messages;
            app.composer = "/tts mind the gap".to_owned();
            app.composer_at = None;
            app.editing = true;
            handle_key(app, key(KeyCode::Enter))
        };
        let mut app = main_app();
        app.snapshot.connection = crate::app::Connection::Ready;
        let channel = app.composer_channel().unwrap();
        let every = permission::VIEW | permission::SEND | 1 << 12;
        for (can, said) in [(permission::VIEW, "you can read here but not write"), (every & !(1 << 12), "read aloud")] {
            app.granted = Some(can);
            assert_eq!(type_it(&mut app), Action::None, "it went with {can:b}");
            assert_eq!(app.composer, "/tts mind the gap", "the words are kept");
            assert!(app.notice.as_deref().unwrap_or_default().contains(said), "{:?}", app.notice);
        }
        app.granted = Some(every);
        let gone = Action::Aloud { channel: channel.clone(), content: "mind the gap".to_owned() };
        assert_eq!(type_it(&mut app), gone);
        assert!(app.last_sent.contains_key(&channel), "the next one waits from this one");
        app.snapshot.connection = crate::app::Connection::Reconnecting { resumable: true };
        assert_eq!(type_it(&mut app), Action::None);
        assert_eq!(app.composer, "/tts mind the gap");
    }

    #[test]
    fn a_button_that_is_a_link_is_opened() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.message_index = 2;
        let row = &mut app.snapshot.messages[2];
        (row.medias, row.attachment_urls, row.attachments) = Default::default();
        row.body = "now playing\n-# [pause]  [the \\*song\\*](https://example.com/a)\n-# [pick one \u{25be}]".to_owned();
        let frame = crate::dump_frame(&app, 100, 30);
        for said in ["now playing", "[pause]", "the *song*", "[pick one \u{25be}]"] {
            assert!(frame.contains(said), "no {said:?} in\n{frame}");
        }
        assert!(!frame.contains("](") && !frame.contains("-#"), "{frame}");
        assert_eq!(open_selected(&mut app), Action::OpenUrl { url: "https://example.com/a".to_owned() });
    }

    #[test]
    fn a_double_click_opens_a_message_rather_than_answering_it_even_while_one_is_being_changed() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.composer = "half a thought".to_owned();
        app.composer_at = Some(4);
        let mine = app.snapshot.messages.iter().position(|row| row.mine).expect("one of mine");
        app.message_index = mine;
        handle_key(&mut app, key(KeyCode::Char('e')));
        assert!(app.edit_target.is_some());
        assert_eq!(app.composer_cursor(), app.composer.chars().count(), "the cursor is at the end of the words");
        // a double click on another message opens it the way enter does, even with a message
        // being changed and the composer holding words: it does not answer it, because
        // answering has a key of its own and a mouse that writes is a mouse nobody asked for
        let _ = crate::dump_frame(&app, 120, 40);
        let other = (0..app.message_rows.borrow().len()).find(|at| *at != mine).unwrap();
        let (top, _) = app.message_rows.borrow()[other];
        let column = app.regions.get().messages.x + 6;
        for _ in 0..2 {
            handle_mouse(&mut app, MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row: top, modifiers: KeyModifiers::NONE });
        }
        assert_eq!(app.message_index, other, "the click landed on the other message");
        assert!(app.reply_to.is_none(), "a double click opens a message, it does not answer it");
    }

    #[test]
    fn a_right_click_on_a_post_is_about_the_post() {
        let mut app = main_app();
        app.focus = Pane::Channels;
        let at = app.snapshot.channels.iter().position(|row| row.is_forum).expect("a forum");
        app.channel_index = at;
        app.forum = Some((app.snapshot.channels[at].id.clone(), "showcase".to_owned()));
        app.snapshot.posts[1].id = "77".to_owned();
        let _ = crate::dump_frame(&app, 120, 40);
        let (top, _) = app.post_rows.borrow()[1].expect("a second post");
        let column = app.regions.get().channels.x + 4;
        handle_mouse(&mut app, MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column, row: top, modifiers: KeyModifiers::NONE });
        assert_eq!((app.post_index, app.channel_index), (1, at));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::RowActions));
        let follow = Action::Chore(janem_discord::Chore::Follow(janem_discord::ChannelId(77), true));
        assert!(app.chores.iter().any(|(_, action)| *action == follow), "{:?}", app.chores);
    }

    #[test]
    fn what_altgr_types_is_typed() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        let both = KeyModifiers::CONTROL | KeyModifiers::ALT;
        for (ch, held) in [('a', KeyModifiers::NONE), ('@', both), ('\u{20ac}', both), ('\u{104}', both | KeyModifiers::SHIFT), ('\\', both)] {
            handle_key(&mut app, KeyEvent::new(KeyCode::Char(ch), held));
        }
        assert_eq!(app.composer, "a@\u{20ac}\u{104}\\");
        // with a letter it is really both of them held, which types nothing
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('x'), both));
        assert_eq!(app.composer, "a@\u{20ac}\u{104}\\");
    }

    #[test]
    fn a_line_that_starts_with_a_path_is_not_a_command() {
        for said in ["/etc/hosts is wrong", "/ hello", "/o\\ help", "/path.txt"] {
            assert_eq!(split_command(said), None, "{said}");
        }
        for (said, name) in [("/play song", "play"), ("/dj-set", "dj-set"), ("/it's", "it's"), ("/\u{0438}\u{0433}\u{0440}\u{0430} x", "\u{0438}\u{0433}\u{0440}\u{0430}")] {
            assert_eq!(split_command(said).map(|(name, _)| name).as_deref(), Some(name));
        }
        let path = |said: &str| split_attach(said).map(|(path, _)| path);
        assert_eq!(path("/attach \"C:\\a file.png\"").as_deref(), Some(r"C:\a file.png"));
        assert_eq!(path("/attach C:/b.png").as_deref(), Some("C:/b.png"));
        assert_eq!(path("/attach \"\""), None);
    }

    #[test]
    fn an_emoji_and_a_username_typed_out_are_what_they_name() {
        let mut app = main_app();
        app.snapshot.emojis = vec![
            crate::app::EmojiRow { id: "7".into(), name: "catjam".into(), animated: true },
            crate::app::EmojiRow { id: "8".into(), name: "ok".into(), animated: false },
        ];
        app.snapshot.members.truncate(2);
        for (at, (name, username)) in [("Wren", "wren_s"), ("Kim", "kim")].into_iter().enumerate() {
            let row = &mut app.snapshot.members[at];
            (row.id, row.name, row.username) = (format!("4{at}"), name.to_owned(), username.to_owned());
        }
        for (typed, sent) in [
            ("nice :fire: :catjam:", "nice \u{1f525} <a:catjam:7>"),
            ("(:catjam:)", "(<a:catjam:7>)"),
            // what is one already, code, a time and a word nobody has are left alone
            ("<:ok:8> <a:catjam:7>", "<:ok:8> <a:catjam:7>"),
            ("`:fire:` a::fire::b 10:100:20 :nobody:", "`:fire:` a::fire::b 10:100:20 :nobody:"),
            (r"\:fire:", r"\:fire:"),
            ("https://a.example/:fire:", "https://a.example/:fire:"),
            ("hey @wren_s and @Wren, @Kim @kim", "hey <@40> and <@40>, <@41> <@41>"),
        ] {
            assert_eq!(app.as_sent(typed), sent);
        }
    }

    #[test]
    fn a_picture_made_of_several_letters_is_one_to_the_box() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        for emoji in ["\u{2764}\u{fe0f}", "\u{1f1ec}\u{1f1e7}", "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", "\u{1f44d}\u{1f3fd}", "1\u{fe0f}\u{20e3}"] {
            app.composer = format!("a{emoji}");
            app.composer_at = None;
            handle_key(&mut app, key(KeyCode::Backspace));
            assert_eq!(app.composer, "a", "half of {emoji} is left");
            app.composer = format!("a{emoji}b");
            app.set_composer_cursor(1);
            handle_key(&mut app, key(KeyCode::Right));
            handle_key(&mut app, key(KeyCode::Char('c')));
            assert_eq!(app.composer, format!("a{emoji}cb"));
            handle_key(&mut app, key(KeyCode::Left));
            handle_key(&mut app, key(KeyCode::Left));
            handle_key(&mut app, key(KeyCode::Delete));
            assert_eq!(app.composer, "acb");
        }
        // a syllable is taken apart the way it was put together
        app.composer = "\u{915}\u{93f}".to_owned();
        app.composer_at = None;
        handle_key(&mut app, key(KeyCode::Backspace));
        assert_eq!(app.composer, "\u{915}");
    }

    #[test]
    fn a_smiley_is_sent_as_it_was_typed() {
        for smiley in [":D", ":p", ":o", ":3", ":x", ":c", ":"] {
            let mut app = main_app();
            app.focus = Pane::Messages;
            app.editing = true;
            for ch in format!("lol {smiley}").chars() {
                handle_key(&mut app, key(KeyCode::Char(ch)));
            }
            assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::Send(format!("lol {smiley}")), "{}", app.composer);
        }
    }

    #[test]
    fn a_name_picked_in_the_middle_of_a_line_leaves_one_space() {
        let mut app = main_app();
        app.editing = true;
        app.composer = "hi  there".to_owned();
        app.set_composer_cursor(3);
        for ch in "@ag".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "hi @agneya there");
        handle_key(&mut app, key(KeyCode::Char('x')));
        assert_eq!(app.composer, "hi @agneya xthere", "and the next word is typed after the space");
    }

    #[test]
    fn what_somebody_hid_is_hidden_until_it_is_asked_for() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        let last = app.snapshot.messages.len() - 1;
        app.message_index = last;
        let row = &mut app.snapshot.messages[last];
        row.body = "the ending: ||**everybody** lives||, see".to_owned();
        (row.reply_to, row.attachments) = (None, Vec::new());
        let id = row.id.clone();
        let frame = crate::dump_frame(&app, 120, 40);
        assert!(frame.contains("the ending: ") && !frame.contains("everybody lives") && !frame.contains("||"), "{frame}");
        assert!(!crate::markdown::plain(&app.snapshot.messages[last].body).contains("lives"), "nor in a popup or a list");
        // the menu offers it, and enter does it before it opens anything
        app.open_overlay(OverlayKind::Actions);
        assert!(app.overlay.take().unwrap().items.iter().any(|item| item.label == "show what is hidden"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('o'))), Action::None);
        let frame = crate::dump_frame(&app, 120, 40);
        assert!(frame.contains("the ending: everybody lives, see"), "{frame}");
        app.open_overlay(OverlayKind::Actions);
        assert!(app.overlay.take().unwrap().items.iter().any(|item| item.label == "hide it again"));

        // a picture is hidden by its name, and a card by the marks in it
        app.uncovered.clear();
        let row = &mut app.snapshot.messages[last];
        row.body = "look".to_owned();
        row.medias = vec![format!("cache/{id}-SPOILER_end.png")];
        let frame = crate::dump_frame(&app, 120, 40);
        assert!(frame.contains("a hidden picture") && !frame.contains("SPOILER_end"), "{frame}");
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('o'))), Action::None, "it is shown before it is opened");
        assert!(crate::dump_frame(&app, 120, 40).contains("SPOILER_end"));
        assert!(matches!(handle_key(&mut app, key(KeyCode::Char('o'))), Action::OpenUrl { .. }));
    }

    #[test]
    fn every_file_on_a_message_is_saved() {
        let mut app = main_app();
        app.message_index = 2;
        let url = |name: &str| format!("https://cdn.discordapp.com/x/{name}");
        app.snapshot.messages[2].attachment_urls = vec![url("one.log"), url("two.log"), url("three.log")];
        let mut asked = Vec::new();
        let first = save_file(&mut app);
        each_file(&mut app, first, |_, action| {
            if let Action::FetchAttachment { filename, .. } = action {
                asked.push(filename);
            }
            Some("not connected yet".to_owned())
        });
        assert_eq!(asked, ["one.log", "two.log", "three.log"]);
        assert_eq!(app.downloads.iter().filter(|row| matches!(row.state, crate::app::DownloadState::Fetching { .. })).count(), 0);
    }

    #[test]
    fn half_a_page_moves_the_window_and_gets_to_the_end_of_a_long_message() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        // ctrl+u is the box's kill-line, so a page of the view is the page keys
        let (down, up) = (
            KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
        );
        app.snapshot.messages[1].body =
            (0..60).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n\n");
        let _ = crate::dump_frame(&app, 100, 30);
        // up from the newest, through the long one, to the top of what is loaded
        let mut seen = std::collections::HashSet::new();
        for _ in 0..40 {
            handle_key(&mut app, up);
            let frame = crate::dump_frame(&app, 100, 30);
            seen.extend((0..60).filter(|line| {
                frame.lines().any(|row| // the picked message has a line round it, which is not a word of it
                row.trim_end_matches(['\u{2502}', ' ']).split_whitespace().last() == Some(&line.to_string()))
            }));
            assert!(frame.lines().any(|row| row.contains("agneya") || row.contains("aarav")));
        }
        assert_eq!(app.message_index, 0);
        assert!(seen.len() >= 59, "only {} of the lines were ever on screen", seen.len());
        // and all the way back down
        for _ in 0..40 {
            handle_key(&mut app, down);
            let _ = crate::dump_frame(&app, 100, 30);
        }
        assert_eq!(app.message_index, app.snapshot.messages.len() - 1);
    }

    #[test]
    fn the_page_keys_read_back_while_a_draft_is_being_written() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        app.composer = "wait, let me check".to_owned();
        let _ = crate::dump_frame(&app, 80, 24);
        let was = app.message_index;
        handle_key(&mut app, key(KeyCode::PageUp));
        assert!(app.message_index < was);
        assert!(app.editing && app.composer == "wait, let me check");
    }

    #[test]
    fn the_paste_key_over_a_popup_leaves_the_box_under_it_alone() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        // there is nothing copied in a test, and that is said over the popup
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL));
        assert!(app.composer.is_empty() && !app.editing);
        let overlay = app.overlay.as_ref().unwrap();
        assert!(!overlay.query.is_empty() || app.notice.is_some());
    }

    #[test]
    fn somebody_who_writes_for_the_first_time_is_in_the_list_and_heard() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).unwrap();
            sender.try_send(janem_discord::ClientEvent::Moved).unwrap();
        };
        let me = serde_json::json!({ "id": "1", "username": "me" });
        tell("READY", serde_json::json!({ "user": me, "guilds": [] }));
        live.pump(&mut app);
        assert!(app.snapshot.dms.is_empty());
        app.take_notes();

        let wren = serde_json::json!({ "id": "9", "username": "wren" });
        tell("CHANNEL_CREATE", serde_json::json!({ "id": "70", "type": 1, "recipients": [wren] }));
        tell("MESSAGE_CREATE", serde_json::json!({ "id": "71", "channel_id": "70", "author": wren,
            "content": "is this you?", "timestamp": "2026-01-01T00:00:00+00:00" }));
        live.rebuilt = None;
        live.pump(&mut app);
        assert_eq!(app.snapshot.dms.iter().map(|dm| dm.name.as_str()).collect::<Vec<_>>(), ["wren"]);
        assert_eq!(app.snapshot.inbox.len(), 1);
        // what is on screen in front of somebody is not news, so they are looking elsewhere
        app.focused = false;
        assert_eq!(app.take_notes().len(), 1, "and it is news");

        tell("CHANNEL_DELETE", serde_json::json!({ "id": "70", "type": 1 }));
        live.rebuilt = None;
        live.pump(&mut app);
        assert!(app.snapshot.dms.is_empty(), "one that is closed is gone");
    }

    #[test]
    fn a_forum_stays_open_while_other_things_happen_and_its_posts_are_read() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(16);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        app.enter_main();
        let hear = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).unwrap();
        };
        let post = |id: &str, name: &str| json!({ "id": id, "guild_id": "10", "parent_id": "12", "type": 11,
            "name": name, "last_message_id": id });
        hear("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home",
            "channels": [{ "id": "11", "type": 0, "name": "talk", "position": 0 },
                { "id": "12", "type": 15, "name": "help", "position": 1 }],
            "threads": [post("30", "first"), post("31", "second")] }] }));
        let said = |id: &str| json!({ "id": id, "channel_id": id, "author": { "id": "9", "username": "wren" },
            "content": format!("words {id}"), "timestamp": "2026-01-01T00:00:00+00:00" });
        hear("MESSAGE_CREATE", said("30"));
        hear("MESSAGE_CREATE", said("31"));
        let turn = |live: &mut Live, app: &mut App, event| {
            sender.try_send(event).unwrap();
            live.rebuilt = None;
            live.pump(app);
        };
        let moved = || janem_discord::ClientEvent::Moved;
        turn(&mut live, &mut app, moved());
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "10").unwrap();
        turn(&mut live, &mut app, moved());
        let at = |app: &App, id: &str| app.snapshot.channels.iter().position(|row| row.id == id).unwrap();
        let posts = || {
            let posts = cache.read(|cache| cache.threads(janem_discord::GuildId(10)));
            janem_discord::ClientEvent::ForumPosts { channel_id: janem_discord::ChannelId(12),
                posts: posts.into_iter().map(Box::new).collect(), tags: Vec::new(), by_activity: true, older: None }
        };
        // an answer that comes after somebody has gone on does not take them back
        app.channel_index = at(&app, "11");
        turn(&mut live, &mut app, posts());
        assert!(app.forum.is_none());

        app.channel_index = at(&app, "12");
        turn(&mut live, &mut app, posts());
        turn(&mut live, &mut app, moved());
        let titles = |app: &App| app.snapshot.posts.iter().map(|post| post.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&app), ["second", "first"], "the list outlives the next thing that happens");
        app.post_index = 1;
        turn(&mut live, &mut app, moved());
        let read = |app: &App| app.snapshot.messages.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        assert_eq!(read(&app), ["30"], "the post under the cursor is the one on screen");
        assert_eq!(app.composer_channel().as_deref(), Some("30"), "and the one that is answered");

        // a post somebody writes comes in above, one that is renamed says so, one that is
        // deleted goes, and the cursor stays where it was
        hear("THREAD_CREATE", post("32", "third"));
        hear("THREAD_UPDATE", post("30", "first, solved"));
        turn(&mut live, &mut app, moved());
        assert_eq!(titles(&app), ["third", "second", "first, solved"]);
        assert_eq!(app.reading_channel().as_deref(), Some("30"));
        hear("THREAD_DELETE", json!({ "id": "31" }));
        turn(&mut live, &mut app, moved());
        assert_eq!(titles(&app), ["third", "first, solved"]);
        assert_eq!(app.reading_channel().as_deref(), Some("30"));

        // the forum's tags are changed while it is open, and a post says what it is called now,
        // one that is too old to be known as well
        let forum = |name: &str| json!({ "id": "12", "guild_id": "10", "type": 15, "name": "help", "position": 1,
            "available_tags": [{ "id": "7", "name": name, "moderated": false }, { "id": "8", "name": "ours", "moderated": true }] });
        hear("CHANNEL_UPDATE", forum("solved"));
        turn(&mut live, &mut app, moved());
        let tags = |app: &App| app.forum_tag_list.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>();
        assert_eq!(tags(&app), ["solved", "ours"]);
        assert_eq!(app.forum_tags_kept, ["8"]);
        app.all_posts.push(crate::app::PostRow { id: "2".to_owned(), title: "old".to_owned(), tags: vec!["solved".to_owned()] });
        hear("CHANNEL_UPDATE", forum("answered"));
        turn(&mut live, &mut app, moved());
        assert_eq!(tags(&app), ["answered", "ours"]);
        assert_eq!(app.all_posts.last().unwrap().tags, ["answered"]);

        // going somewhere else in the server shuts it
        app.channel_index = at(&app, "11");
        turn(&mut live, &mut app, moved());
        assert!(app.forum.is_none() && app.snapshot.posts.is_empty());
        assert_eq!(app.reading_channel().as_deref(), Some("11"));
    }

    #[test]
    fn a_forum_goes_on_past_its_first_page() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(16);
        let mut live = Live::new(cache.clone(), events);
        let mut app = App::new(Theme::default());
        app.enter_main();
        let ready = json!({ "user": { "id": "1", "username": "me" }, "guilds": [{ "id": "10", "name": "home",
            "channels": [{ "id": "12", "type": 15, "name": "help", "position": 0 }] }] });
        cache.writer().write().unwrap().apply("READY", &ready).unwrap();
        let on = janem_discord::ClientEvent::Connection(janem_discord::ConnectionState::Ready);
        sender.try_send(on).unwrap();
        live.pump(&mut app);
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "10").unwrap();
        live.pump(&mut app);
        app.channel_index = app.snapshot.channels.iter().position(|row| row.id == "12").unwrap();
        live.pump(&mut app);
        let row = |id: u64| crate::app::PostRow { id: id.to_string(), title: format!("post {id}"), tags: Vec::new() };
        app.forum = Some(("12".to_owned(), "help".to_owned()));
        app.forum_tag_list = vec![("7".to_owned(), "solved".to_owned())];
        app.all_posts = (1..=20).map(row).collect();
        app.sift_posts();
        app.older_posts = Some("then".to_owned());
        let ask = |at: &str| Action::FetchForumPosts { channel: "12".to_owned(), before: Some(at.to_owned()) };
        let mut page = |app: &mut App, ids: std::ops::Range<u64>, older: &str| {
            let post = |id: u64| {
                let tags = if id == 23 { vec!["7"] } else { Vec::new() };
                let post = serde_json::json!({ "id": id.to_string(), "type": 11, "name": format!("post {id}"), "applied_tags": tags });
                Box::new(serde_json::from_value(post).unwrap())
            };
            let (channel_id, older) = (janem_discord::ChannelId(12), Some(older.to_owned()));
            sender.try_send(janem_discord::ClientEvent::OlderPosts { channel_id, posts: ids.map(post).collect(), older }).unwrap();
            live.pump(app);
        };
        assert_eq!(wanted_posts(&mut app), Action::None, "there is plenty left to go through");
        app.post_index = 17;
        assert_eq!(wanted_posts(&mut app), ask("then"));
        assert_eq!(wanted_posts(&mut app), Action::None, "it was asked for already");
        page(&mut app, 20..40, "before that");
        assert_eq!((app.all_posts.len(), app.post_index), (39, 17), "under the others, and none of them twice");
        assert_eq!(app.all_posts[22].tags, ["solved"]);

        // looking for a tag goes a few pages back, and further when the cursor does
        app.focus = Pane::Channels;
        handle_key(&mut app, key(KeyCode::Char('F')));
        assert_eq!(app.snapshot.posts.len(), 1);
        for _ in 0..5 {
            assert_eq!(wanted_posts(&mut app), ask("before that"));
            page(&mut app, 40..41, "before that");
        }
        assert_eq!(wanted_posts(&mut app), Action::None);
        app.leave_forum();
        assert!(app.older_posts.is_none());
    }

    #[test]
    fn slash_commands_and_stickers_outlive_the_next_thing_that_happens() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.snapshot.commands = vec![Default::default()];
        app.snapshot.stickers = vec![("a wave".to_owned(), "5".to_owned())];
        sender.try_send(janem_discord::ClientEvent::Moved).unwrap();
        live.pump(&mut app);
        assert_eq!((app.snapshot.commands.len(), app.snapshot.stickers.len()), (1, 1));
    }

    #[test]
    fn a_file_dropped_on_the_terminal_goes_on_the_message() {
        let mut app = main_app();
        let file = std::env::temp_dir().join(format!("janem-drop-{}.png", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let path = file.to_string_lossy().into_owned();
        assert_eq!(paste(&mut app, &format!("\"{path}\"")), Action::None);
        assert_eq!(app.pending_files, [path.clone()]);
        assert!(app.composer.is_empty(), "the path is not said as well");
        assert!(app.editing, "so that enter sends it");
        // the same one again stays on, where picking it again would take it off
        paste(&mut app, &path);
        assert_eq!(app.pending_files, [path.clone()]);
        // a message that is being changed cannot be given a file, so there it is words
        app.pending_files.clear();
        app.edit_target = Some("1".to_owned());
        paste(&mut app, &path);
        assert!(app.pending_files.is_empty());
        assert_eq!(app.composer, path);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_pasted_path_lands_on_the_picture_prompt_and_is_the_one_that_is_read() {
        let mut app = main_app();
        // the prompt the card's "change your picture" opens, with nothing typed into it
        app.editing_avatar = true;
        app.open_overlay(OverlayKind::Prompt);
        let path = std::env::temp_dir().join("janem-pasted-picture-that-is-not-there.png");
        let pasted = format!("{}\r\n", path.to_string_lossy());
        assert_eq!(paste(&mut app, &pasted), Action::None);
        let typed = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.query.clone())
            .unwrap_or_default();
        assert_eq!(
            typed,
            path.to_string_lossy(),
            "the path lands on the line, without the line break the copy left behind"
        );
        // and that line is what the prompt answers with, so a path that does not open says so
        // and leaves the prompt up to try another one
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Prompt),
            "the prompt stays up for another path"
        );
        // the prompt asks again with the reason in the box, so the line it was given is still
        // there to correct rather than lost
        assert_eq!(
            app.overlay
                .as_ref()
                .map(|overlay| overlay.query.clone())
                .unwrap_or_default(),
            path.to_string_lossy(),
            "the path is still on the line to correct"
        );
        assert!(app.editing_avatar, "and it is still the picture it is asking for");
    }

    #[test]
    fn a_paste_goes_where_the_typing_is_and_never_sends_itself() {
        let mut app = main_app();
        assert_eq!(paste(&mut app, "one\r\ntwo"), Action::None);
        assert!(app.editing);
        assert_eq!(app.composer, "one\ntwo");
        app.open_overlay(OverlayKind::Palette);
        paste(&mut app, "\nquit\nnow");
        assert_eq!(app.overlay.as_ref().unwrap().query, "quit");
    }

    #[test]
    fn the_editor_is_asked_for_from_the_box_and_a_failure_keeps_the_draft() {
        let mut app = main_app();
        app.editing = true;
        app.composer = "half a thought".to_owned();
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
        assert!(app.editor_wanted && app.editing);
        take_edited(&mut app, Err("it would not start".to_owned()));
        assert_eq!(app.composer, "half a thought");
        take_edited(&mut app, Ok("a whole one".to_owned()));
        assert_eq!(app.composer, "a whole one");
    }

    #[test]
    fn the_mouse_over_a_popup_works_the_popup_and_nothing_under_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.open_overlay(OverlayKind::Switcher);
        let _ = crate::dump_frame(&app, 80, 24);
        let area = app.popup_area.get();
        let before = (app.focus, app.message_index, app.channel_index);
        handle_mouse(&mut app, wheel(MouseEventKind::ScrollDown, area.x + 4, area.y + 4));
        assert_eq!(app.overlay.as_ref().unwrap().selected, 1);
        assert_eq!((app.focus, app.message_index, app.channel_index), before);
        let row = app.popup_rows.borrow().iter().find(|(_, index)| *index == 2).unwrap().0;
        let click = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(
            handle_mouse(&mut app, wheel(click, area.x + 4, row)),
            Action::SelectChannel("c2".to_owned())
        );
        app.open_overlay(OverlayKind::Switcher);
        handle_mouse(&mut app, wheel(click, 1, 1));
        assert!(app.overlay.is_none(), "a click outside closes it");
        assert_eq!(app.focus, Pane::Messages);
    }

    #[test]
    fn enter_in_the_composer_sends_and_clears() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "hello".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::Send("hello".into()));
        assert!(app.composer.is_empty());
        // and the box is still there for the next thing, until esc
        assert!(app.editing);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing, "enter on nothing is not a way out");
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(!app.editing);
    }

    #[test]
    fn esc_lets_go_of_a_reply_before_it_leaves_the_box() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        handle_key(&mut app, key(KeyCode::Char('R')));
        app.composer = "half a thought".to_owned();
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.reply_to.is_none() && app.editing && app.composer == "half a thought");
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(!app.editing && app.composer == "half a thought");
    }

    #[test]
    fn somebody_who_is_writing_can_still_go_somewhere() {
        let mut app = main_app();
        app.guild_index = 1;
        app.land();
        handle_key(&mut app, key(KeyCode::Enter));
        app.focus = Pane::Channels;
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(app.editing);
        wanted_channel(&mut app);
        let first = app.reading_channel().unwrap();
        // down the list with the box still open
        handle_key(&mut app, KeyEvent::new(KeyCode::Down, KeyModifiers::ALT));
        wanted_channel(&mut app);
        let second = app.reading_channel().unwrap();
        assert!(app.editing && first != second);
        // back, and back again, is to and fro
        for wanted in [&first, &second, &first] {
            handle_key(&mut app, KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            wanted_channel(&mut app);
            assert_eq!(app.reading_channel().as_ref(), Some(wanted));
            assert!(app.editing);
        }
        // and the list of everywhere opens over the box, on the place before this one
        app.places = places_here(&app);
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        let overlay = app.overlay.as_ref().expect("the switcher");
        assert!(overlay.filtered()[0].key.as_ref().is_some_and(|key| key.ends_with(&second)));
        handle_key(&mut app, key(KeyCode::Esc));
        assert!(app.overlay.is_none() && app.editing, "closing it goes back to the box");
    }

    #[test]
    fn what_is_in_the_box_never_follows_into_another_channel() {
        let mut app = main_app();
        app.guild_index = 1;
        app.land();
        wanted_channel(&mut app);
        let first = app.reading_channel().unwrap();
        (app.focus, app.editing) = (Pane::Messages, true);
        let alt = |code| KeyEvent::new(code, KeyModifiers::ALT);
        // half a sentence stays behind at once, before the next page is even asked for
        app.composer = "only for here".to_owned();
        handle_key(&mut app, alt(KeyCode::Down));
        let mut up = alt(KeyCode::Down);
        up.kind = KeyEventKind::Release;
        handle_key(&mut app, up);
        assert!(app.stepping, "letting go of the key is not settling on a channel");
        assert_eq!(app.composer, "");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        // the first letter there belongs there
        handle_key(&mut app, key(KeyCode::Char('h')));
        wanted_channel(&mut app);
        assert_eq!(app.composer, "h");
        handle_key(&mut app, alt(KeyCode::Up));
        wanted_channel(&mut app);
        assert_eq!((app.reading_channel(), app.composer.as_str()), (Some(first), "only for here"));
        // a message being changed is let go of rather than changed from somewhere else
        app.start_edit("m1".into(), "the old words".into());
        handle_key(&mut app, alt(KeyCode::Down));
        assert!(app.edit_target.is_none() && app.editing && app.composer == "h");
        // and somewhere whose server has not come yet is not sent to
        app.places = vec![crate::app::Place {
            guild: "2".into(),
            channel: "x1".into(),
            unread: true,
            ..Default::default()
        }];
        next_unread(&mut app);
        app.box_follows();
        app.composer = "for x1".to_owned();
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.composer, "for x1");
    }

    #[test]
    fn a_held_key_goes_on_walking_and_never_flips_a_switch() {
        let mut app = main_app();
        app.guild_index = 1;
        app.land();
        app.focus = Pane::Channels;
        let held = |code| {
            let mut key = key(code);
            key.kind = KeyEventKind::Repeat;
            key
        };
        let from = app.channel_index;
        handle_key(&mut app, held(KeyCode::Down));
        assert!(app.channel_index > from);
        for code in [KeyCode::Enter, KeyCode::Char('v'), KeyCode::Char('s')] {
            assert_eq!(handle_key(&mut app, held(code)), Action::None);
        }
        assert!(app.voice.is_none());
    }

    #[test]
    fn next_unread_goes_to_what_names_you_first_and_then_round() {
        let mut app = main_app();
        app.guild_index = 1;
        app.land();
        let place = |guild: &str, channel: &str, unread, mentions| crate::app::Place {
            guild: guild.into(),
            channel: channel.into(),
            unread,
            mentions,
            ..Default::default()
        };
        app.places = vec![place("2", "x1", true, 0), place("3", "x2", true, 4)];
        assert_eq!(next_unread(&mut app), Action::None);
        assert_eq!((app.guild_index, app.pending_channel.as_deref()), (3, Some("x2")));
        assert!(app.editing);
        app.places.clear();
        next_unread(&mut app);
        assert!(app.notice.as_deref().is_some_and(|said| said.contains("caught up")));
    }

    #[test]
    fn a_channel_in_another_server_is_found_by_its_name_and_its_server() {
        let mut app = main_app();
        app.guild_index = 1;
        let place = |guild: &str, name: &str| crate::app::Place {
            guild: "2".into(),
            guild_name: guild.into(),
            channel: format!("x{name}"),
            name: name.into(),
            ..Default::default()
        };
        app.places = vec![place("loadout", "not-general"), place("loadout", "general")];
        app.open_overlay(OverlayKind::Switcher);
        let overlay = app.overlay.as_mut().unwrap();
        assert!(!overlay.filtered().iter().any(|item| item.label.contains("not-general")), "quiet until typed");
        overlay.query = "general loadout".into();
        let found: Vec<&str> = overlay.filtered().iter().map(|item| item.label.as_str()).collect();
        assert_eq!(found, ["# general", "# not-general"]);
    }

    #[test]
    fn pressing_the_box_starts_writing_and_pressing_a_channel_goes_into_it() {
        let mut app = main_app();
        app.guild_index = 1;
        let _ = crate::dump_frame(&app, 140, 40);
        let at = app.regions.get().composer;
        handle_mouse(&mut app, click(at.x + 5, at.y + 1));
        assert!(app.editing);
        app.editing = false;
        let help = app.snapshot.channels.iter().position(|row| row.name == "help").unwrap();
        let (row, _) = app.channel_rows.borrow()[help].expect("a row");
        let across = app.regions.get().channels.x + 3;
        handle_mouse(&mut app, click(across, row));
        assert_eq!((app.channel_index, app.focus, app.editing), (help, Pane::Messages, true));
    }

    #[test]
    fn a_name_is_found_without_its_accents_or_its_lettering() {
        let mut app = main_app();
        app.editing = true;
        app.guild_index = 1;
        app.snapshot.members[0].name = "Zo\u{eb}".into();
        app.snapshot.members[1].name = "\u{1d4ea}\u{1d4f7}\u{1d4f7}\u{1d4ea}".into();
        for (typed, name) in [("@zoe", "@Zo\u{eb} "), ("@ann", "@\u{1d4ea}\u{1d4f7}\u{1d4f7}\u{1d4ea} ")] {
            (app.composer, app.composer_at) = (String::new(), None);
            for ch in typed.chars() {
                handle_key(&mut app, key(KeyCode::Char(ch)));
            }
            handle_key(&mut app, key(KeyCode::Tab));
            assert_eq!(app.composer, name);
        }
        // and the list of channels is narrowed the same way
        app.editing = false;
        let at = app.snapshot.channels.iter().position(|row| !row.is_category && !row.is_voice).unwrap();
        app.snapshot.channels[at].name = "\u{262}\u{1d07}\u{274}\u{1d07}\u{280}\u{1d00}\u{29f}".into();
        app.filtering_channels = true;
        pick_prompt(&mut app, "gener");
        assert_eq!(app.channel_index, at);
    }

    #[test]
    fn an_overlay_filter_takes_letters() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        for ch in "re".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let overlay = app.overlay.as_ref().unwrap();
        assert_eq!(overlay.query, "re");
        assert!(overlay.filtered().iter().all(|item| item.label.contains("re")));
    }

    #[test]
    fn enter_on_the_login_card_asks_to_sign_in() {
        let mut app = App::new(Theme::default());
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::SignIn(LoginRequest::FetchQr));
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
    }

    #[test]
    fn a_password_typed_over_a_running_client_reaches_nothing_but_its_field() {
        let mut app = main_app();
        // a poll under the cursor, which a digit votes in on any other screen
        app.focus = Pane::Messages;
        app.message_index = 0;
        app.snapshot.messages[0].poll_answers =
            ["one", "two", "three"].map(|text| (1, text.to_owned())).to_vec();
        app.screen = Screen::Login(SignIn::over(true));
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('2'))), Action::None);
        // every letter that does something elsewhere, and an @ from the key that needs AltGr
        let typed = "1qjk 2/?";
        for ch in typed.chars() {
            assert_eq!(handle_key(&mut app, key(KeyCode::Char(ch))), Action::None, "{ch:?}");
        }
        let altgr = KeyEvent::new(KeyCode::Char('@'), KeyModifiers::CONTROL | KeyModifiers::ALT);
        assert_eq!(handle_key(&mut app, altgr), Action::None);
        let field = |app: &App| match &app.screen {
            Screen::Login(sign_in) => sign_in.login.show().to_owned(),
            Screen::Main => panic!("the screen went away"),
        };
        assert_eq!(field(&app), format!("{typed}@"));
        assert!(app.composer.is_empty() && app.overlay.is_none() && app.notice.is_none());
        paste(&mut app, "pasted\r\n");
        assert_eq!(field(&app), format!("{typed}@pasted"));
        // back to the ways in, and back again to the client that was there all along
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::SignIn(LoginRequest::Leave));
        // with nothing behind it, the same key is the way out
        let mut app = App::new(Theme::default());
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::Quit);
    }

    #[test]
    fn a_session_is_the_only_thing_the_sign_in_screen_hands_on() {
        let mut app = App::new(Theme::default());
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('1'))), Action::SignIn(LoginRequest::FetchQr));
        assert_eq!(login_answer(&mut app, LoginEvent::QrScanned("someone".into())), None);
        let token = login_answer(&mut app, LoginEvent::SignedIn("made up".into()));
        assert_eq!(token, Some("made up".into()));
        // an answer that comes when nobody is signing in goes nowhere
        app.enter_main();
        assert_eq!(login_answer(&mut app, LoginEvent::SignedIn("made up".into())), None);
    }

    #[test]
    fn typing_at_someone_suggests_members_and_tab_takes_one() {
        let mut app = main_app();
        app.editing = true;
        for ch in "hi @ag".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let autocomplete = app.autocomplete.as_ref().expect("no suggestions");
        assert_eq!(autocomplete.trigger, '@');
        assert_eq!(autocomplete.items[0].0, "agneya");
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.composer, "hi @agneya ");
        assert!(app.autocomplete.is_none(), "the box stayed open after a pick");
    }

    #[test]
    fn a_command_is_given_people_and_quoted_words_and_an_edit_is_no_command() {
        let split = |line: &str| split_command(line).map(|(_, words)| words);
        assert_eq!(split("/ask \"the red fan\" now").unwrap(), ["the red fan", "now"]);
        assert_eq!(split("/say 5\" wide \"open").unwrap(), ["5\"", "wide", "\"open"]);
        assert_eq!(split("/attach a.png"), None);

        let mut app = main_app();
        app.editing = true;
        let id = app.snapshot.members.iter().find(|row| row.name == "agneya").unwrap().id.clone();
        for ch in "/give @agn".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(app.autocomplete.as_ref().expect("people are offered").trigger, '@');
        handle_key(&mut app, key(KeyCode::Enter));
        let ran = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(ran, Action::RunCommand { id: String::new(), name: "give".to_owned(), args: vec![format!("<@{id}>")] });

        // a post in a forum is a thread, and asks for what a thread asks for
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.granted = Some(janem_discord::permission::SEND_IN_THREADS);
        app.editing = true;
        app.composer = "hello".to_owned();
        app.composer_at = None;
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::Send("hello".to_owned()));
        app.forum = None;

        // a message can be changed into one that starts with a slash
        app.start_edit("42".to_owned(), "/shrug is a command".to_owned());
        let saved = handle_key(&mut app, key(KeyCode::Enter));
        assert!(matches!(saved, Action::Edit { message, .. } if message == "42"), "{:?}", app.notice);
    }

    #[test]
    fn a_name_is_found_by_any_word_of_it_and_the_ones_that_start_so_come_first() {
        let mut app = main_app();
        app.editing = true;
        let offered = |app: &mut App, typed: &str| -> Vec<String> {
            (app.composer, app.composer_at) = (typed.to_owned(), None);
            suggest(app);
            app.autocomplete.take().map(|list| list.items.into_iter().map(|(label, _)| label).collect()).unwrap_or_default()
        };
        let mut row = app.snapshot.members[0].clone();
        app.snapshot.members = ["\u{1f338} maya", "sam mayall", "amaya", "Maya B"]
            .map(|name| {
                (row.id, row.name, row.username) = (name.to_owned(), name.to_owned(), "x".to_owned());
                row.clone()
            })
            .into();
        assert_eq!(offered(&mut app, "@may"), ["Maya B", "\u{1f338} maya", "sam mayall"]);
        // more people than there is room for do not keep out the one that starts so
        let many = (0..20).map(|n| crate::app::MemberRow { name: format!("the maya {n}"), ..row.clone() });
        app.snapshot.members = many.chain([row.clone()]).collect::<Vec<_>>().into();
        let names = offered(&mut app, "@maya");
        assert_eq!((names.len(), names[0].as_str()), (8, "Maya B"));

        let mut place = app.snapshot.channels.iter().find(|row| !row.is_category).unwrap().clone();
        app.snapshot.channels = ["\u{1f4ac}\u{2503}general", "off-topic", "generated"]
            .map(|name| {
                place.name = name.to_owned();
                place.clone()
            })
            .into();
        assert_eq!(offered(&mut app, "#gen"), ["generated", "\u{1f4ac}\u{2503}general"]);
        assert_eq!(offered(&mut app, "#topic"), ["off-topic"]);
        assert_eq!(offered(&mut app, "#nothing"), [""; 0]);
    }

    #[test]
    fn enter_takes_the_command_that_was_typed_and_not_one_that_talks_about_it() {
        let mut app = main_app();
        app.editing = true;
        let any = app.snapshot.commands[0].clone();
        let command = |name: &str, about: &str| {
            let (name, description) = (name.to_owned(), about.to_owned());
            crate::app::CommandRow { id: name.clone(), name, description, ..any.clone() }
        };
        let talk = (0..9).map(|n| command(&format!("help{n}"), "how to ban somebody"));
        let rest = [command("unban", "let them back in"), command("banner", "a picture"), command("ban", "take somebody out")];
        app.snapshot.commands = talk.chain(rest).collect::<Vec<_>>().into();
        for ch in "/ban".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let names = |app: &App| app.autocomplete.as_ref().unwrap().codes.clone();
        assert_eq!(names(&app)[..4], ["ban", "banner", "unban", "help0"]);
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "/ban ");
    }

    #[test]
    fn a_name_goes_out_as_who_it_is() {
        let mut app = main_app();
        let mut row = app.snapshot.members[0].clone();
        app.snapshot.members = [("7", "sam"), ("8", "sam smith"), ("9", "wren"), ("10", "wren")]
            .map(|(id, name)| {
                (row.id, row.name) = (id.to_owned(), name.to_owned());
                row.clone()
            })
            .into();
        let role = |id: &str, name: &str, mentionable| crate::app::RoleRow {
            id: id.to_owned(),
            name: name.to_owned(),
            mentionable,
        };
        app.snapshot.roles = vec![role("70", "crew", true), role("71", "staff", false)];
        let place = app.snapshot.channels.iter().find(|row| row.name == "showcase").unwrap().id.clone();
        for (said, sent) in [
            ("@sam hi", "<@7> hi".to_owned()),
            ("hi @sam smith, and @sam.", "hi <@8>, and <@7>.".to_owned()),
            ("see #showcase", format!("see <#{place}>")),
            ("#showcase-old is another", "#showcase-old is another".to_owned()),
            ("@crew but not @staff", "<@&70> but not @staff".to_owned()),
            // two people are called this, so it is nobody until one is picked
            ("@wren", "@wren".to_owned()),
            ("sam@sam.com and https://x.com/@sam", "sam@sam.com and https://x.com/@sam".to_owned()),
            ("`@sam` is code, @sam is not", "`@sam` is code, <@7> is not".to_owned()),
            ("```\n@sam\n``` @samuel <@7>", "```\n@sam\n``` @samuel <@7>".to_owned()),
            ("@everyone @here", "@everyone @here".to_owned()),
        ] {
            assert_eq!(app.as_sent(said), sent);
        }
        // whoever may call everyone may call any role
        app.granted = Some(janem_discord::permission::MENTION_EVERYONE);
        assert_eq!(app.as_sent("@staff"), "<@&71>");

        // the second of the two is picked out of the list, in the middle of a sentence
        app.editing = true;
        app.composer = "ask  about it".to_owned();
        app.composer_at = Some(4);
        for ch in "@wr".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, key(KeyCode::Down));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.composer, "ask @wren about it", "the rest of the sentence is still there");
        assert_eq!(app.as_sent(&app.composer), "ask <@10> about it");
        // and a suggestion does not outlive the words it was for
        app.composer = "@sa".to_owned();
        app.composer_at = None;
        suggest(&mut app);
        assert!(app.autocomplete.is_some());
        handle_key(&mut app, key(KeyCode::Home));
        assert!(app.autocomplete.is_none());
    }

    #[test]
    fn enter_takes_a_suggestion_instead_of_sending() {
        let mut app = main_app();
        app.editing = true;
        for ch in "#sh".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert!(app.autocomplete.is_some(), "no suggestions for a channel");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.composer, "#showcase ");
    }

    #[test]
    fn esc_dismisses_the_suggestions_without_losing_the_message() {
        let mut app = main_app();
        app.editing = true;
        for ch in "@ag".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert!(app.autocomplete.is_none());
        assert_eq!(app.composer, "@ag");
        assert!(app.editing, "esc should not leave the composer");
    }

    #[test]
    fn plain_words_suggest_nothing() {
        let mut app = main_app();
        app.editing = true;
        for ch in "hello there".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert!(app.autocomplete.is_none());
    }

    #[test]
    fn opening_a_channel_marks_it_read_once() {
        let mut app = main_app();
        // the first row in the mock channel list is a category header
        let index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        app.channel_index = index;
        // this one channel is the only unread thing in the server, so the rail's dot
        // has nothing left to count once it is read
        for row in &mut app.snapshot.channels {
            row.unread = false;
            row.mentions = 0;
        }
        app.snapshot.channels[index].unread = true;
        // the rail's first row is the dm list, which has no server row to keep tidy
        app.guild_index = 1;
        let action = wanted_ack(&mut app);
        match action {
            Action::Ack { channel, message } => {
                assert_eq!(channel, app.snapshot.channels[index].id);
                assert_eq!(message, app.snapshot.messages.last().unwrap().id);
            }
            other => panic!("expected an ack, got {other:?}"),
        }
        assert!(!app.snapshot.channels[index].unread, "the badge did not clear");
        assert_eq!(wanted_ack(&mut app), Action::None, "it acked twice");
        // the server's rail row counted that channel, so it counts it no longer
        assert_eq!(app.snapshot.guilds[app.guild_index].unread, 0, "the rail kept the dot");
    }

    #[test]
    fn typing_a_colon_completes_an_emoji() {
        let mut app = main_app();
        app.editing = true;
        for ch in "shipped :fi".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let autocomplete = app.autocomplete.as_ref().expect("no emoji suggested");
        assert_eq!(autocomplete.trigger, ':');
        assert!(autocomplete.items[0].0.contains("fire"));
        assert_eq!(handle_key(&mut app, key(KeyCode::Tab)), Action::None);
        assert_eq!(app.composer, "shipped 🔥 ");
    }

    #[test]
    fn a_colon_with_nothing_matching_suggests_nothing() {
        let mut app = main_app();
        app.editing = true;
        for ch in "ratio 1:3".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert!(app.autocomplete.is_none(), "it suggested something for a time");
    }

    #[test]
    fn attach_takes_a_path_with_spaces_in_it() {
        let mut app = main_app();
        app.editing = true;
        for ch in "/attach C:\\Github Code etc v2\\shot.png".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SendAttachment { paths, content } => {
                assert_eq!(paths, vec!["C:\\Github Code etc v2\\shot.png".to_owned()]);
                assert!(content.is_empty());
            }
            other => panic!("expected an attachment, got {other:?}"),
        }
    }

    #[test]
    fn the_server_news_row_turns_it_on_and_off() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        let server = app.snapshot.guilds[1].id.parse::<u64>().expect("a server id");
        fn row(app: &App) -> (String, Action) {
            chores(app)
                .into_iter()
                .find(|(words, _)| words.contains("the server's news"))
                .expect("the news row")
        }
        // nothing is known about the server's level, so the row offers to turn the news off
        let (words, action) = row(&app);
        assert_eq!(words, "turn the server's news off");
        assert!(
            matches!(action, Action::Chore(janem_discord::Chore::ServerNews(_, 2))),
            "{action:?}"
        );
        // with the news already off, the same row turns it back on
        app.standings.insert(server, janem_discord::Standing { level: Some(2), ..Default::default() });
        let (words, action) = row(&app);
        assert_eq!(words, "turn the server's news on");
        assert!(
            matches!(action, Action::Chore(janem_discord::Chore::ServerNews(_, 0))),
            "{action:?}"
        );
    }

    #[test]
    fn a_server_with_nothing_unread_is_not_offered_a_mark() {
        let mut app = main_app();
        app.focus = Pane::Guilds;
        app.guild_index = 1;
        for row in &mut app.snapshot.guilds {
            row.unread = 0;
        }
        let offered = |app: &App| chores(app).iter().any(|(words, _)| words == "mark the server read");
        assert!(!offered(&app), "a caught up server has nothing to mark, so the row is not there");
        app.snapshot.guilds[1].unread = 3;
        assert!(offered(&app), "news on the server brings the row back");
    }

    #[test]
    fn a_message_that_merely_starts_with_attach_still_sends_as_text() {
        assert!(split_attach("attached the log").is_none());
        assert!(split_attach("/attach").is_none());
        assert!(split_attach("/attach   ").is_none());
    }

    #[test]
    fn shift_a_marks_the_whole_server_read() {
        let mut app = main_app();
        app.guild_index = 1;
        for row in &mut app.snapshot.channels {
            row.unread = true;
            row.mentions = 2;
        }
        match handle_key(&mut app, key(KeyCode::Char('A'))) {
            Action::AckGuild { guild } => assert_eq!(guild, app.snapshot.guilds[1].id),
            other => panic!("expected a guild ack, got {other:?}"),
        }
        assert!(
            app.snapshot.channels.iter().all(|row| !row.unread && row.mentions == 0),
            "the badges did not clear"
        );
    }

    #[test]
    fn shift_m_starts_a_thread_named_after_the_message() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        app.message_index = 0;
        // there are none between two people
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id == "dm").expect("the dms");
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('M'))), Action::None);
        app.guild_index = app.snapshot.guilds.iter().position(|row| row.id != "dm").expect("a server");
        match handle_key(&mut app, key(KeyCode::Char('M'))) {
            Action::CreateThread { name, message, .. } => {
                assert_eq!(message, "m1");
                assert!(name.starts_with("the homelab box"), "named {name}");
                assert!(name.chars().count() <= 60, "name too long");
            }
            other => panic!("expected a thread, got {other:?}"),
        }
        // everybody reads the name, so it has no marks or codes in it and gives nothing away
        app.snapshot.messages[0].names = vec![("<@12>".to_owned(), "@wren".to_owned())];
        let author = app.snapshot.messages[0].author.clone();
        for (body, wanted) in [("**ship** it <@12>", "ship it @wren".to_owned()), ("he ||dies||", format!("thread on {author}"))] {
            app.snapshot.messages[0].body = body.to_owned();
            let Action::CreateThread { name, .. } = handle_key(&mut app, key(KeyCode::Char('M'))) else { panic!("no thread") };
            assert_eq!(name, wanted);
        }
    }

    #[test]
    fn somebody_who_is_not_loaded_is_looked_for_by_name() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().expect("the cache").apply(name, &body).expect(name);
        };
        tell(
            "GUILD_CREATE",
            json!({ "id": "5", "name": "big", "member_count": 9000, "channels": [
                { "id": "50", "guild_id": "5", "type": 0, "name": "one", "position": 0 }] }),
        );
        sender.try_send(janem_discord::ClientEvent::Connection(janem_discord::ConnectionState::Ready)).expect("room");
        app.guild_index = 1;
        app.channel_index = 0;
        for _ in 0..3 {
            live.pump(&mut app);
        }
        app.focus = Pane::Messages;
        app.editing = true;
        for ch in "hey @Zo".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert!(app.autocomplete.is_none(), "nobody is known yet");
        // not at every letter, but once the typing rests, and once for each name
        assert_eq!(wanted_people(&mut app), Action::None);
        let rested = |app: &mut App| app.name_search.as_mut().expect("a name").since -= SETTLED;
        rested(&mut app);
        let ask = Action::FetchMembers { guild: "5".into(), after: None, query: Some("zo".into()) };
        assert_eq!(wanted_people(&mut app), ask);
        assert_eq!(wanted_people(&mut app), Action::None);

        let found = |id: &str, username: &str, nick: &str| {
            tell(
                "GUILD_MEMBERS_CHUNK",
                json!({ "guild_id": "5", "members": [{ "nick": nick, "user": { "id": id, "username": username } }],
                    "presences": [{ "user": { "id": id }, "status": "idle" }] }),
            );
            janem_discord::ClientEvent::MembersFetched { guild_id: janem_discord::GuildId(5), count: 1 }
        };
        sender.try_send(found("77", "zoe_1", "Captain")).expect("room");
        live.pump(&mut app);
        let list = app.autocomplete.as_ref().expect("the one who was found is offered");
        assert_eq!(list.items[0].0, "Captain  zoe_1");
        assert_eq!(app.snapshot.members[0].status, "idle");

        // closed is closed, whoever else turns up
        handle_key(&mut app, key(KeyCode::Esc));
        sender.try_send(found("78", "zora", "zora")).expect("room");
        live.pump(&mut app);
        assert!(app.autocomplete.is_none(), "it opened again after being closed");

        // the next letter is another name, and the one picked goes out as who they are
        handle_key(&mut app, key(KeyCode::Char('e')));
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "hey @Captain ");
        assert_eq!(app.as_sent(&app.composer), "hey <@77> ");
    }

    #[test]
    fn the_count_is_of_what_goes_out() {
        let mut app = main_app();
        app.editing = true;
        app.snapshot.members[0].id = "123456789012345678".into();
        let name = format!("@{}", app.snapshot.members[0].name);
        // it fits as it is written, and not as it is sent
        app.composer = format!("{name} {}", "a".repeat(1980));
        assert!(app.composer.chars().count() < 2000);
        assert_eq!(app.sent_length(), 1980 + 1 + "<@123456789012345678>".len());
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, &app)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("2 over"), "{screen}");
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        // a short one is not looked into
        app.composer = format!("{name} hi");
        assert_eq!(app.sent_length(), app.composer.chars().count());
    }

    #[test]
    fn a_conversation_says_what_the_other_one_is_doing() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let tell = |name: &str, body: serde_json::Value| cache.writer().write().unwrap().apply(name, &body).unwrap();
        tell("CHANNEL_CREATE", json!({ "id": "70", "type": 1, "recipients": [{ "id": "8", "username": "wren_x", "global_name": "wren" }] }));
        (app.guild_index, app.channel_index) = (0, 0);
        for _ in 0..3 {
            live.pump(&mut app);
        }
        assert_eq!((app.snapshot.channel_name.as_str(), app.snapshot.channel_topic.as_deref()), ("wren", None));
        tell("PRESENCE_UPDATE", json!({ "user": { "id": "8" }, "status": "online", "activities": [
            { "type": 0, "name": "chess" }, { "type": 4, "state": "back soon" }] }));
        let (user_id, status) = (janem_discord::UserId(8), "online".to_owned());
        sender.try_send(janem_discord::ClientEvent::PresenceUpdated { guild_id: None, user_id, status }).unwrap();
        live.rebuilt = None;
        live.pump(&mut app);
        assert_eq!(app.snapshot.channel_topic.as_deref(), Some("back soon, playing chess"));
    }

    #[test]
    fn the_people_of_a_conversation_can_be_called_in_it() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (_sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let group = json!({ "id": "70", "type": 3, "name": "trip", "recipients": [
            { "id": "8", "username": "wren_x", "global_name": "wren" }, { "id": "9", "username": "sam" }] });
        cache.writer().write().unwrap().apply("CHANNEL_CREATE", &group).unwrap();
        app.guild_index = 0;
        app.channel_index = 0;
        for _ in 0..3 {
            live.pump(&mut app);
        }
        app.focus = Pane::Messages;
        app.editing = true;
        for ch in "@wr".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "@wren ");
        assert_eq!(app.as_sent("@wren and @sam"), "<@8> and <@9>");
    }

    #[test]
    fn somebody_can_be_blocked_from_what_they_said_and_is_not_read_after() {
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).expect(name);
        };
        let wren = json!({ "id": "8", "username": "wren" });
        tell("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }));
        tell("CHANNEL_CREATE", json!({ "id": "70", "type": 1, "recipients": [wren] }));
        tell("MESSAGE_CREATE", json!({ "id": "500", "channel_id": "70", "author": wren, "content": "a rude word",
            "timestamp": "2026-01-01T00:00:00Z" }));
        (app.guild_index, app.channel_index) = (0, 0);
        for _ in 0..3 {
            live.pump(&mut app);
        }
        app.focus = Pane::Messages;
        assert_eq!(app.snapshot.messages[0].body, "a rude word");

        // the row is found in the list the way a person finds it
        fn pick(app: &mut App, words: &str) -> Action {
            let overlay = app.overlay.as_mut().expect("a list");
            overlay.selected = overlay.filtered().iter().position(|item| item.label == words).expect(words);
            handle_key(app, key(KeyCode::Enter))
        }
        app.open_overlay(OverlayKind::Actions);
        assert_eq!(pick(&mut app, "about wren"), Action::None);
        assert_eq!(pick(&mut app, "block wren"), Action::None, "it asks first");
        let block = Action::Chore(janem_discord::Chore::Block(janem_discord::UserId(8)));
        assert_eq!(pick(&mut app, "yes, block wren"), block);

        tell("RELATIONSHIP_ADD", json!({ "id": "8", "type": 2, "user": wren }));
        sender.try_send(janem_discord::ClientEvent::Moved).expect("room");
        for _ in 0..3 {
            live.refresh(&mut app);
        }
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, &app)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(!screen.contains("a rude word"), "{screen}");
        assert!(screen.contains("said by somebody you blocked"), "{screen}");
        // and it can be taken back from the same place
        app.open_overlay(OverlayKind::Actions);
        pick(&mut app, "about wren");
        let undo = Action::Chore(janem_discord::Chore::Unrelate(janem_discord::UserId(8)));
        assert_eq!(pick(&mut app, "unblock wren"), undo);
    }

    #[test]
    fn somebody_who_wants_to_be_friends_is_said_and_can_be_answered() {
        use janem_discord::{Chore, ClientEvent, Row, UserId};
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let asked = serde_json::json!({ "id": "8", "type": 3, "user": { "id": "8", "username": "wren" } });
        cache.writer().write().unwrap().apply("RELATIONSHIP_ADD", &asked).unwrap();
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        app.take_notes();
        sender.try_send(ClientEvent::FriendRequest { name: "wren".to_owned() }).expect("room");
        live.pump(&mut app);
        assert_eq!(app.notice.as_deref(), Some("wren wants to be friends: . on the dms row answers"));
        assert!(app.take_notes().iter().any(|note| note.title == "wren" && note.body == "wants to be friends"));

        app.focus = Pane::Guilds;
        app.guild_index = 0;
        let (words, asks) = chores(&app).into_iter().next().expect("a row");
        assert_eq!(words, "friends and requests, 1 waiting");
        assert_eq!(asks, Action::Ask(janem_discord::Ask::Friends));
        let person = Some((UserId(8), "wren".to_owned()));
        let rows = vec![Row { text: "wren, wants to be friends".to_owned(), person, ..Row::default() }];
        sender.try_send(ClientEvent::Answer { rows }).expect("room");
        live.pump(&mut app);
        handle_key(&mut app, key(KeyCode::Enter));
        let accept = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(accept, Action::Chore(Chore::Accept(UserId(8))));
    }

    #[test]
    fn the_header_says_when_something_was_pinned() {
        let mut app = main_app();
        assert!(!crate::dump_frame(&app, 140, 40).contains("new pins"));
        app.snapshot.new_pins = true;
        let key = app.keymap.keys_label(Binding::Pins);
        let frame = crate::dump_frame(&app, 140, 40);
        assert!(frame.contains(&format!("new pins, {key}")), "{frame}");
    }

    #[test]
    fn a_message_sent_as_a_file_is_written_only_for_that_and_not_kept() {
        let mut app = main_app();
        app.editing = true;
        let long = "private ".repeat(700);
        app.composer = long.clone();
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let mine = format!("janem-message-{}", std::process::id());
        let left = || {
            let there = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
            there.filter(|entry| entry.file_name().to_string_lossy().starts_with(&mine)).count()
        };
        assert_eq!(left(), 0, "it was written down before the answer");
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('n'))), Action::None);
        assert_eq!((app.composer.as_str(), left()), (long.as_str(), 0));

        app.editing = true;
        handle_key(&mut app, key(KeyCode::Enter));
        let Action::SendAttachment { paths, content } = handle_key(&mut app, key(KeyCode::Char('y'))) else {
            panic!("it goes as a file")
        };
        assert_eq!((std::fs::read_to_string(&paths[0]).unwrap(), content.as_str()), (long, ""));
        assert!(paths[0].ends_with("message.txt") && app.composer.is_empty());
        app.sending_files = vec![("n".to_owned(), "900000000000000001".to_owned(), paths, content)];
        app.files_accepted("n");
        assert_eq!(left(), 0, "it stays behind after it is sent");
    }

    #[test]
    fn a_call_from_somebody_is_said_once_and_can_be_answered() {
        use janem_discord::ClientEvent;
        use serde_json::json;
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache.clone(), events);
        let mut app = main_app();
        app.take_notes();
        let tell = |name: &str, body: serde_json::Value| {
            cache.writer().write().unwrap().apply(name, &body).expect(name);
        };
        tell("READY", json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }));
        tell("CHANNEL_CREATE", json!({ "id": "70", "type": 1, "recipients": [{ "id": "8", "username": "wren" }] }));
        app.guild_index = 0;
        app.channel_index = 0;
        for _ in 0..3 {
            live.pump(&mut app);
        }
        app.take_notes();
        app.focus = Pane::Channels;
        // nobody is calling, and one key does not ring somebody up
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('v'))), Action::None);
        assert_eq!(app.notice.as_deref(), Some("there is no call here: . has one to start"));
        let offers = |app: &App| chores(app).into_iter().map(|(words, _)| words).collect::<Vec<_>>();
        assert!(offers(&app).contains(&"call wren".to_owned()), "{:?}", offers(&app));
        assert!(!offers(&app).contains(&"decline the call".to_owned()));
        // picking it is being in it, until discord says otherwise
        open_chores(&mut app);
        let down = app.chores.iter().position(|(words, _)| words == "call wren").expect("a row for it");
        for _ in 0..down {
            handle_key(&mut app, key(KeyCode::Down));
        }
        let picked = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(picked, Action::Call { channel: janem_discord::ChannelId(70) });
        assert_eq!(app.voice.as_deref(), Some("70"));
        assert!(offers(&app).contains(&"ring them again".to_owned()));
        app.voice = None;

        tell("CALL_CREATE", json!({ "channel_id": "70", "ringing": ["1"], "voice_states": [{ "user_id": "8" }] }));
        let ring = || ClientEvent::Call { channel_id: janem_discord::ChannelId(70), ringing: true };
        for _ in 0..2 {
            sender.try_send(ring()).expect("room");
        }
        live.pump(&mut app);
        assert!(app.notice.as_deref().is_some_and(|said| said.starts_with("wren is calling")), "{:?}", app.notice);
        let notes = app.take_notes();
        assert_eq!(notes.iter().filter(|note| note.title == "wren").count(), 1, "{notes:?}");
        assert_eq!(offers(&app).first().map(String::as_str), Some("decline the call"));
        assert!(!offers(&app).contains(&"call wren".to_owned()));
        let answer = handle_key(&mut app, key(KeyCode::Char('v')));
        assert_eq!(answer, Action::JoinVoice { channel: Some("70".to_owned()) });

        // being taken out of it is not being in it
        sender.try_send(ClientEvent::Voice { state: janem_discord::VoiceState::Requesting }).expect("room");
        sender.try_send(ClientEvent::Voice { state: janem_discord::VoiceState::Idle }).expect("room");
        live.pump(&mut app);
        assert_eq!(app.voice, None);
    }

    #[test]
    fn a_file_asked_for_without_a_connection_is_not_waited_for() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].attachment_urls = vec!["https://cdn/cron.log".to_owned()];
        let Action::FetchAttachment { url, .. } = save_file(&mut app) else { panic!("it is asked for") };
        assert_eq!(app.downloads.last().map(|row| row.state.clone()), Some(crate::app::DownloadState::Fetching { got: 0, total: None }));
        not_asked(&mut app, Some(&url), "not connected yet");
        assert!(app.saving.is_empty());
        let state = app.downloads.last().map(|row| row.state.clone());
        assert_eq!(state, Some(crate::app::DownloadState::Failed("not connected yet".to_owned())));
    }

    #[test]
    fn a_share_that_ends_is_not_the_call_ending() {
        let cache = janem_discord::CacheView::new(janem_discord::Cache::new());
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut live = Live::new(cache, events);
        let mut app = main_app();
        (app.voice, app.sharing) = (Some("c6".to_owned()), true);
        let ended = janem_discord::ClientEvent::ShareEnded { reason: "no screen".to_owned() };
        sender.try_send(ended).expect("room");
        live.pump(&mut app);
        assert_eq!(app.voice.as_deref(), Some("c6"));
        assert!(!app.sharing);
        assert_eq!(app.notice.as_deref(), Some("no screen"));
    }

    #[test]
    fn n_in_the_member_list_asks_for_the_next_page() {
        let mut app = main_app();
        app.focus = Pane::Members;
        // the mock rail starts with the dms row, which has no members
        app.guild_index = 1;
        match handle_key(&mut app, key(KeyCode::Char('n'))) {
            Action::FetchMembers { guild, after, .. } => {
                assert_eq!(guild, app.snapshot.guilds[1].id);
                assert_eq!(after, app.snapshot.members.last().map(|member| member.id.clone()));
            }
            other => panic!("expected a member page, got {other:?}"),
        }
    }

    #[test]
    fn a_channel_is_loaded_once_and_only_when_it_changes() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        let channel = app.snapshot.channels[app.channel_index].id.clone();
        match wanted_channel(&mut app) {
            Action::SelectChannel(id) => assert_eq!(id, channel),
            other => panic!("expected a channel load, got {other:?}"),
        }
        assert_eq!(wanted_channel(&mut app), Action::None, "it loaded twice");
    }

    #[test]
    fn settings_says_what_is_actually_true() {
        let mut app = main_app();
        app.paths = (Some("C:/x/config.toml".into()), Some("C:/x/cache".into()));
        app.open_overlay(OverlayKind::Settings);
        let overlay = app.overlay.as_ref().expect("no settings");
        let labels: Vec<String> = overlay.items.iter().map(|item| item.label.clone()).collect();
        for expected in ["version", "account", "connection", "latency", "config", "cache"] {
            assert!(labels.iter().any(|label| label == expected), "{expected} is missing");
        }
        let account = overlay.items.iter().find(|item| item.label == "account").unwrap();
        // the row names who is signed in and says what pressing it does
        assert_eq!(
            account.description.as_deref(),
            Some("aarav - enter to add an account")
        );
        assert_eq!(account.key.as_deref(), Some("enter"));
    }

    #[test]
    fn slash_opens_search_and_two_letters_ask_the_backend() {
        let mut app = main_app();
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('/'))), Action::None);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('u'))), Action::None);
        match handle_key(&mut app, key(KeyCode::Char('p'))) {
            Action::Search { query, .. } => assert_eq!(query, "up"),
            other => panic!("expected a search, got {other:?}"),
        }
    }

    #[test]
    fn a_dm_can_be_opened_from_the_card() {
        let mut app = main_app();
        // by name, because the member list is grouped by role and an index is not a
        // person any more
        app.member_index = app
            .snapshot
            .members
            .iter()
            .position(|member| member.name == "aarav")
            .expect("the mock has aarav");
        app.open_overlay(OverlayKind::Profile);
        // the first row is the member, and the cursor starts on the first thing to do
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::OpenDirectMessage { user } => assert_eq!(user, "2"),
            other => panic!("expected a dm, got {other:?}"),
        }
    }

    #[test]
    fn your_own_card_has_a_half_for_everywhere_and_a_half_for_this_server() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me.clone();
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let labels = |app: &App| {
            app.overlay
                .as_ref()
                .map(|overlay| overlay.items.iter().map(|item| item.label.clone()).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let title = |app: &App| app.overlay.as_ref().and_then(|overlay| overlay.title.clone());
        let everywhere = labels(&app);
        assert!(
            everywhere.iter().any(|label| label == "change your bio"),
            "the account's own fields are on the first half: {everywhere:?}"
        );
        assert!(
            !everywhere.iter().any(|label| label == "nickname"),
            "the server's fields are not on the first half: {everywhere:?}"
        );
        assert_eq!(title(&app).as_deref(), Some("you, everywhere"), "the box says which half it is");
        handle_key(&mut app, key(KeyCode::Tab));
        let here = labels(&app);
        assert!(
            here.iter().any(|label| label == "nickname"),
            "the server's own field is on the second half: {here:?}"
        );
        assert!(
            !here.iter().any(|label| label == "change your bio"),
            "the account's fields are not on the second half: {here:?}"
        );
        assert!(
            here.iter().any(|label| label == "sign out"),
            "the way out is on both halves: {here:?}"
        );
        assert_eq!(title(&app).as_deref(), Some("you, in this server"), "and it says which half that is");
        // somebody else's card is one card: there is nothing of yours to change on it
        let other = app
            .snapshot
            .members
            .iter()
            .position(|row| row.id != me)
            .unwrap_or(0);
        app.close_overlay();
        app.member_index = other;
        app.open_overlay(OverlayKind::Profile);
        let theirs = labels(&app);
        assert!(
            !theirs.iter().any(|label| label == "change your bio"),
            "their card has none of your fields: {theirs:?}"
        );
        assert_eq!(title(&app), None, "and no halves to name");
    }

    /// a stage channel is marked as a stage rather than as a voice channel
    #[test]
    fn a_stage_channel_is_marked_as_one() {
        let mut app = main_app();
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.is_voice)
            .expect("a voice channel to make a stage");
        app.snapshot.channels[at].is_stage = true;
        let stage = app.theme.icons.stage_channel;
        let voice = app.theme.icons.voice_channel;
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains(stage), "the stage is marked as one: {frame}");
        assert!(!frame.contains(voice), "and no longer as a voice channel: {frame}");
        app.snapshot.channels[at].is_stage = false;
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains(voice), "a voice channel keeps its own mark: {frame}");
    }

    /// an announcement channel is marked as one in the list
    #[test]
    fn an_announcement_channel_is_marked_as_one() {
        let mut app = main_app();
        let at = app
            .snapshot
            .channels
            .iter()
            .position(|row| row.is_news)
            .expect("an announcement channel in the list");
        let mark = app.theme.icons.announcement_channel;
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(frame.contains(mark), "the announcement channel is marked: {frame}");
        // and with none in the list the mark is nowhere
        app.snapshot.channels[at].is_news = false;
        let frame = crate::dump_frame(&app, 80, 24);
        assert!(!frame.contains(mark), "a plain channel keeps its own mark: {frame}");
    }

    /// delete in the inbox marks the row read: off the list here, and told to discord
    #[test]
    fn delete_in_the_inbox_marks_the_row_read_and_takes_it_off_the_list() {
        let mut app = main_app();
        // the ids discord sends are numbers, and the row carries the message's own
        app.snapshot.inbox = vec![
            inbox_row("1", "9001", "the first thing waiting"),
            inbox_row("1", "9002", "the second thing waiting"),
        ];
        app.open_overlay(OverlayKind::Inbox);
        let before = app.snapshot.inbox.len();
        assert!(before > 1, "the inbox has rows: {before}");
        let first = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.first())
            .and_then(|item| item.description.clone())
            .unwrap_or_default();
        assert!(first.contains(':'), "the row says where it happened: {first:?}");
        let said = handle_key(&mut app, key(KeyCode::Delete));
        assert!(
            matches!(said, Action::Chore(janem_discord::Chore::Forget(_))),
            "discord is told the message was read: {said:?}"
        );
        assert_eq!(app.snapshot.inbox.len(), before - 1, "and the row is off the list");
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.items.len()),
            Some(before - 1),
            "the list on screen is one shorter"
        );
    }

    /// a prompt opened from the card comes back to the card, on the row it was opened from
    #[test]
    fn a_prompt_from_the_card_gives_the_card_back_on_that_row() {
        let mut app = main_app();
        let me = app
            .snapshot
            .members
            .first()
            .map(|member| member.id.clone())
            .expect("a member to be the account");
        app.snapshot.me_id = me;
        app.member_index = 0;
        app.open_overlay(OverlayKind::Profile);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your pronouns"))
            .expect("the pronouns row");
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Prompt),
            "the pronouns prompt is up"
        );
        // leaving it without an answer puts the card back, on the row it was opened from
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "the card is back"
        );
        let on = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.get(overlay.selected))
            .map(|item| item.label.clone());
        assert_eq!(on.as_deref(), Some("change your pronouns"), "with the cursor on that row");
        // and an answer does the same
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.editing_pronouns, "the pronouns prompt is up again");
        app.overlay.as_mut().unwrap().query = "they/them".to_owned();
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile),
            "the card comes back after the answer too"
        );
        assert!(!app.editing_pronouns, "and the prompt is no longer the one waiting");
    }

    /// a settings row that is a level moves with the arrows, in place
    #[test]
    fn the_arrows_step_the_status_and_the_history_where_they_sit() {
        let mut app = main_app();
        app.settings.status = "online".to_owned();
        app.settings.messages_per_channel = 500;
        app.open_overlay(OverlayKind::Settings);
        let to = |app: &mut App, label: &str| {
            let at = app
                .overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().position(|item| item.label == label))
                .unwrap_or(0);
            if let Some(overlay) = app.overlay.as_mut() {
                overlay.selected = at;
            }
            at
        };
        let at = to(&mut app, "status");
        let said = handle_key(&mut app, key(KeyCode::Right));
        assert!(
            matches!(&said, Action::SetPresence { status, .. } if status == "idle"),
            "the status moved one level and discord is told: {said:?}"
        );
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.selected), Some(at), "the cursor stayed");
        // and back the other way, round the end of the list
        let said = handle_key(&mut app, key(KeyCode::Left));
        assert!(
            matches!(&said, Action::SetPresence { status, .. } if status == "online"),
            "the other arrow goes back: {said:?}"
        );
        let said = handle_key(&mut app, key(KeyCode::Left));
        assert!(
            matches!(&said, Action::SetPresence { status, .. } if status == "invisible"),
            "the first level wraps to the last: {said:?}"
        );
        // the history is a level too
        to(&mut app, "messages kept");
        handle_key(&mut app, key(KeyCode::Right));
        assert_eq!(app.settings.messages_per_channel, 1000, "500 is followed by 1000");
        handle_key(&mut app, key(KeyCode::Right));
        assert_eq!(app.settings.messages_per_channel, 100, "and the last wraps to the first");
    }

    /// the pictures row has levels and the arrows move it, writing each step down
    #[test]
    fn the_arrows_step_the_pictures_row_and_keep_the_cursor_on_it() {
        let mut app = main_app();
        app.images = "auto".to_owned();
        app.open_overlay(OverlayKind::Settings);
        let at = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "images"))
            .expect("the pictures row");
        if let Some(overlay) = app.overlay.as_mut() {
            overlay.selected = at;
        }
        let said = |app: &App| {
            app.overlay
                .as_ref()
                .and_then(|overlay| overlay.items.iter().find(|item| item.label == "images"))
                .and_then(|item| item.description.clone())
                .unwrap_or_default()
        };
        let was = said(&app);
        assert_eq!(handle_key(&mut app, key(KeyCode::Right)), Action::None);
        assert_eq!(app.images, "blocks", "the arrow moved it one level");
        // what the row says is what the terminal makes of the mode, and this terminal makes
        // half blocks of both the first two, so the mode is what is checked above
        assert!(!said(&app).is_empty(), "the row still says what a picture is: {}", said(&app));
        let _ = was;
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.selected),
            Some(at),
            "the cursor stayed on the row that changed"
        );
        // and back the other way, all the way round
        assert_eq!(handle_key(&mut app, key(KeyCode::Left)), Action::None);
        assert_eq!(app.images, "auto", "the other arrow goes back");
        assert_eq!(handle_key(&mut app, key(KeyCode::Left)), Action::None);
        assert_eq!(app.images, "iterm2", "and it wraps rather than stopping");
    }

    /// a digit gives the reaction on that row without walking to it
    #[test]
    fn a_digit_gives_the_reaction_on_that_row() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Reactions);
        let rows: Vec<Option<String>> = app
            .overlay
            .as_ref()
            .map(|overlay| overlay.items.iter().map(|item| item.description.clone()).collect())
            .unwrap_or_default();
        let at = rows
            .iter()
            .position(|row| row.as_deref().is_some_and(|sent| sent != "custom"))
            .expect("a row with a reaction to send");
        assert!(at < 9, "the row is one a digit can reach: {at}");
        let sent = rows[at].clone().unwrap_or_default();
        let digit = char::from(b'1' + at as u8);
        let said = handle_key(&mut app, key(KeyCode::Char(digit)));
        assert_eq!(
            said,
            Action::React {
                channel: app.reading_channel().unwrap_or_default(),
                message: app.selected_message().map(|message| message.id.clone()).unwrap_or_default(),
                emoji: sent,
            },
            "the digit gave the reaction on row {at}"
        );
    }

    #[test]
    fn the_profile_card_is_for_the_selected_member() {
        let mut app = main_app();
        // by name, because the member list is grouped by role and an index is not a
        // person any more
        app.member_index = app
            .snapshot
            .members
            .iter()
            .position(|member| member.name == "aarav")
            .expect("the mock has aarav");
        app.open_overlay(OverlayKind::Profile);
        let overlay = app.overlay.as_ref().expect("no card");
        assert_eq!(overlay.items[0].label, "aarav");
        assert!(overlay.items.iter().any(|item| item.label == "mention"));
    }

    #[test]
    fn q_leaves_a_list_and_the_ends_are_one_key_away() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Settings);
        // q closes a list rather than asking to leave janem
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('q'))), Action::None);
        assert!(app.overlay.is_none(), "q should close the list");

        // a card is a list with no line to type in, so the ends keys are the list's there
        app.open_overlay(OverlayKind::Profile);
        let rows = app.overlay.as_ref().map(|overlay| overlay.filtered().len()).unwrap_or(0);
        handle_key(&mut app, key(KeyCode::End));
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.selected),
            Some(rows.saturating_sub(1)),
            "end should go to the last row"
        );
        handle_key(&mut app, key(KeyCode::Home));
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.selected), Some(0));
    }

    #[test]
    fn your_own_card_offers_to_sign_out_and_asks_first() {
        let mut app = main_app();
        app.member_index = app
            .snapshot
            .members
            .iter()
            .position(|member| member.name == "aarav")
            .expect("the mock has aarav");
        // the card of the account the client is running, which is the one that can
        // offer to leave it
        app.snapshot.me_id = app.snapshot.members[app.member_index].id.clone();
        app.open_overlay(OverlayKind::Profile);
        let item = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().find(|item| item.label == "sign out"))
            .cloned()
            .expect("your own card offers sign out");

        assert_eq!(pick_profile(&mut app, Some(&item)), Action::None);
        assert!(app.confirm_signout, "the first press only asks");
        // and it stays on the card rather than jumping to the settings
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Profile)
        );
        assert_eq!(pick_profile(&mut app, Some(&item)), Action::SignOut);
        assert!(!app.confirm_signout);
    }

    #[test]
    fn mentioning_from_the_card_arms_the_composer() {
        let mut app = main_app();
        // by name, because the member list is grouped by role and an index is not a
        // person any more
        app.member_index = app
            .snapshot
            .members
            .iter()
            .position(|member| member.name == "aarav")
            .expect("the mock has aarav");
        app.open_overlay(OverlayKind::Profile);
        // walk to the "mention" row by name, so adding a row to the card does not
        // move this test's finger onto the wrong one
        for _ in 0..6 {
            let at = app
                .overlay
                .as_ref()
                .and_then(|overlay| overlay.filtered().get(overlay.selected).cloned())
                .map(|item| item.label.clone())
                .unwrap_or_default();
            if at == "mention" {
                break;
            }
            handle_key(&mut app, key(KeyCode::Char('j')));
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.composer, "@aarav ");
        assert!(app.editing);
    }

    #[test]
    fn the_inbox_lists_what_it_has_and_says_where() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Inbox);
        let overlay = app.overlay.as_ref().expect("no inbox");
        assert_eq!(overlay.items.len(), 3);
        // each row says the channel and the server it came from, in words
        assert!(
            overlay.items[0].label.contains("#general"),
            "{:?}",
            overlay.items[0].label
        );
        assert!(
            overlay.items[0].label.contains("hack club"),
            "{:?}",
            overlay.items[0].label
        );
        // that server is known to the row, and the box does not draw it
        assert!(overlay.items.iter().all(|item| item.key.is_some()), "each knows which server it is in");
    }

    #[test]
    fn picking_an_inbox_row_switches_channel() {
        let mut app = main_app();
        // the mock inbox points at the first channel in the list
        let channel = app.snapshot.channels[0].id.clone();
        app.snapshot.inbox[0].channel = channel.clone();
        app.open_overlay(OverlayKind::Inbox);
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::SelectChannel(id) => assert_eq!(id, channel),
            other => panic!("expected a channel switch, got {other:?}"),
        }
    }

    #[test]
    fn a_jump_from_the_inbox_waits_for_the_page_it_is_in() {
        let mut app = main_app();
        let channel = app.snapshot.channels.iter().find(|row| !row.is_category).unwrap().id.clone();
        app.snapshot.inbox[0].channel = channel.clone();
        app.snapshot.inbox[0].message_id = "far-back".into();
        app.open_overlay(OverlayKind::Inbox);
        assert!(matches!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SelectChannel(_)
        ));
        // nothing is on screen to point at yet, so the jump is kept
        assert_eq!(app.jump_to, Some((channel.clone(), "far-back".to_owned())));

        // the page arrives holding it: the cursor lands on that message
        let mut older = app.snapshot.messages[0].clone();
        older.id = "far-back".into();
        app.snapshot.messages = vec![older, app.snapshot.messages[1].clone()];
        app.settle_jump();
        assert_eq!(app.message_index, 0);
        assert_eq!(app.jump_to, None);
    }

    #[test]
    fn a_jump_to_a_message_older_than_the_page_goes_and_gets_it() {
        let mut app = main_app();
        let channel = app.snapshot.channels.iter().find(|row| !row.is_category).unwrap().id.clone();
        app.snapshot.inbox[0].channel = channel.clone();
        app.snapshot.inbox[0].message_id = "far-back".into();
        app.open_overlay(OverlayKind::Inbox);
        handle_key(&mut app, key(KeyCode::Enter));
        app.loaded_channel = Some(channel.clone());

        // the newest page arrives without it, so the page it is in is asked for, once
        app.settle_jump();
        assert_eq!(wanted_jump(&mut app), Action::JumpToMessage { channel, message: "far-back".to_owned() });
        assert_eq!(wanted_jump(&mut app), Action::None);
        // something else being said meanwhile is no reason to give up on it
        app.settle_jump();
        assert!(app.jump_to.is_some());
        // the page came, and it was not in it
        app.jumped("far-back", true);
        assert_eq!((&app.jump_to, &app.jump_asked), (&None, &None));
        assert!(app.notice.as_deref().unwrap_or_default().contains("not there any more"), "{:?}", app.notice);
    }

    #[test]
    fn a_jump_in_a_thread_lands_in_the_thread() {
        let mut app = main_app();
        app.thread_open = Some(("900000000000000001".to_owned(), "a thread".to_owned()));
        app.message_index = 0;
        app.jump_to = Some(("900000000000000001".to_owned(), app.snapshot.messages[1].id.clone()));
        app.settle_jump();
        assert_eq!((app.message_index, app.jump_to), (1, None));
    }

    #[test]
    fn the_cursor_stops_where_messages_are_missing_and_asks_for_them() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        let ids: Vec<String> = app.snapshot.messages.iter().map(|row| row.id.clone()).collect();
        app.snapshot.gaps = vec![ids[1].clone()];
        app.message_index = 0;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('j'))), Action::None);
        assert_eq!(app.message_index, 1, "up to it is only walking");
        match handle_key(&mut app, key(KeyCode::Char('j'))) {
            Action::LoadNewer { after, .. } => assert_eq!(after, ids[1]),
            other => panic!("expected what comes after it, got {other:?}"),
        }
        assert_eq!(app.message_index, 1);
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('j'))), Action::None, "it has been asked for");
        assert_eq!(app.message_index, 1);
        // and from the other side it is what comes before
        app.message_index = 2;
        match handle_key(&mut app, key(KeyCode::Char('k'))) {
            Action::LoadOlder { before, .. } => assert_eq!(before, ids[2]),
            other => panic!("expected what comes before it, got {other:?}"),
        }
        assert_eq!(app.message_index, 2);
        app.snapshot.gaps.clear();
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(app.message_index, 1, "with it filled the way is clear");
    }

    #[test]
    fn ctrl_j_and_alt_enter_write_a_newline_instead_of_sending() {
        let mut app = main_app();
        app.editing = true;
        for ch in "one".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        let ctrl_j = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_j), Action::None);
        let alt_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT);
        assert_eq!(handle_key(&mut app, alt_enter), Action::None);
        assert_eq!(app.composer, "one\n\n");
        assert!(app.editing, "it left the composer");
    }

    #[test]
    fn k_at_the_top_of_the_history_asks_for_the_page_before_it() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.message_index = 0;
        // the first row in the mock channel list is a category header
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category)
            .expect("the mock has a channel");
        match handle_key(&mut app, key(KeyCode::Char('k'))) {
            Action::LoadOlder { before, .. } => {
                assert_eq!(before, app.snapshot.messages.first().unwrap().id)
            }
            other => panic!("expected older messages, got {other:?}"),
        }
    }

    #[test]
    fn o_opens_the_first_link_on_a_message() {
        let mut app = main_app();
        app.message_index = 0;
        app.snapshot.messages[0].medias.clear();
        app.snapshot.messages[0].body = "the docs are at https://example.com/docs.".into();
        match handle_key(&mut app, key(KeyCode::Char('o'))) {
            Action::OpenUrl { url } => assert_eq!(url, "https://example.com/docs"),
            other => panic!("expected a url, got {other:?}"),
        }
    }

    #[test]
    fn o_on_a_message_with_nothing_to_open_says_so() {
        let mut app = main_app();
        app.message_index = 1;
        app.snapshot.messages[1].medias.clear();
        app.snapshot.messages[1].body = "just words".into();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('o'))), Action::None);
        assert!(app.notice.is_some());
    }

    #[test]
    fn the_dm_list_is_asked_for_once() {
        let mut app = main_app();
        assert_eq!(wanted_direct_messages(&mut app), Action::FetchDirectMessages);
        assert_eq!(wanted_direct_messages(&mut app), Action::None, "it asked twice");
    }

    #[test]
    fn picking_a_pin_jumps_to_that_message() {
        let mut app = main_app();
        app.message_index = 0;
        app.open_overlay(OverlayKind::Pins);
        // the mock pins list starts with m1, which is the first message in the channel
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.snapshot.messages[app.message_index].id, "m1");
    }

    #[test]
    fn a_pin_from_further_back_says_it_is_not_loaded() {
        let mut app = main_app();
        app.snapshot.pins = vec![("999".into(), "someone: long gone".into())];
        app.open_overlay(OverlayKind::Pins);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.notice.is_some(), "it should say why nothing moved");
    }

    #[test]
    fn t_opens_the_thread_on_a_message() {
        let mut app = main_app();
        app.message_index = 2;
        match handle_key(&mut app, key(KeyCode::Char('t'))) {
            Action::OpenThread { id, .. } => {
                assert_eq!(id, "900000000000000001");
                assert_eq!(app.thread_open.as_ref().map(|(id, _)| id.clone()), Some(id));
            }
            other => panic!("expected a thread, got {other:?}"),
        }
    }

    #[test]
    fn t_on_a_message_without_a_thread_says_so() {
        let mut app = main_app();
        app.message_index = 0;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('t'))), Action::None);
        assert!(app.notice.is_some());
        assert!(app.thread_open.is_none());
    }

    #[test]
    fn the_composers_keys_come_from_the_file_too() {
        let mut app = main_app();
        app.keymap.set(
            crate::keymap::Binding::Send,
            vec![crate::keymap::Key { code: KeyCode::Enter, ctrl: true, alt: false }],
        );
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "hello".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        // enter is not the send key any more, so it leaves the words where they are
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(app.composer, "hello");
        assert!(app.editing, "enter left the composer");
        // and the key the file named sends
        assert_eq!(
            handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
            Action::Send("hello".to_owned())
        );
    }

    #[test]
    fn the_key_that_takes_a_suggestion_comes_from_the_file() {
        let mut app = main_app();
        app.keymap.set(
            crate::keymap::Binding::Complete,
            vec![crate::keymap::Key { code: KeyCode::Char('y'), ctrl: true, alt: false }],
        );
        handle_key(&mut app, key(KeyCode::Char('i')));
        for ch in "@ag".chars() {
            handle_key(&mut app, key(KeyCode::Char(ch)));
        }
        assert!(app.autocomplete.is_some(), "no suggestions to take");
        // tab is not the key that takes one any more
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.composer, "@ag");
        // the one the file named is
        handle_key(&mut app, KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
        assert_eq!(app.composer, "@agneya ");
    }

    #[test]
    fn a_popup_picks_and_closes_with_the_keys_the_file_names() {
        let mut app = main_app();
        // the file moves picking and closing onto two keys of its own
        app.keymap.set(
            crate::keymap::Binding::Open,
            vec![crate::keymap::Key::plain(KeyCode::Char('x'))],
        );
        app.keymap.set(
            crate::keymap::Binding::Dismiss,
            vec![crate::keymap::Key::plain(KeyCode::Char('z'))],
        );
        app.open_overlay(OverlayKind::Pins);
        // the keys the file took away do nothing now, so nothing is picked by accident
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.overlay.is_some(), "enter still picked");
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert!(app.overlay.is_some(), "esc still closed it");
        // and the keys it named do both
        handle_key(&mut app, key(KeyCode::Char('x')));
        assert!(app.overlay.is_none(), "the pick key did not pick");
        app.open_overlay(OverlayKind::Pins);
        handle_key(&mut app, key(KeyCode::Char('z')));
        assert!(app.overlay.is_none(), "the close key did not close");
    }

    #[test]
    fn a_message_typed_in_a_thread_answers_in_the_thread() {
        let mut app = main_app();
        let channel = app.snapshot.channels[1].id.clone();
        assert_eq!(app.composer_channel(), Some(channel.clone()));
        // a thread open over that channel is where the composer is talking
        app.thread_open = Some(("900000000000000001".into(), "the fan".into()));
        assert_eq!(
            app.composer_channel().as_deref(),
            Some("900000000000000001")
        );
        // and closing it puts the composer back in the channel
        app.thread_open = None;
        assert_eq!(app.composer_channel(), Some(channel));
    }

    #[test]
    fn esc_leaves_a_thread_for_the_channel_it_hangs_off() {
        let mut app = main_app();
        let parent = app.snapshot.channels[0].id.clone();
        app.snapshot.thread_parent = Some((parent.clone(), "general".to_owned()));
        app.thread_open = Some(("900000000000000001".into(), "the fan".into()));
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Esc)),
            Action::SelectChannel(parent)
        );
        assert!(app.thread_open.is_none());
        assert_eq!(app.channel_index, 0);
    }

    #[test]
    fn esc_leaves_a_thread_before_it_does_anything_else() {
        let mut app = main_app();
        app.thread_open = Some(("900000000000000001".into(), "thread".into()));
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert!(app.thread_open.is_none());
    }

    #[test]
    fn a_slow_mode_holds_the_next_message() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        app.channel_index = app
            .snapshot
            .channels
            .iter()
            .position(|row| !row.is_category && !row.is_voice)
            .expect("a text channel");
        let channel = app.selected_channel().expect("a channel").id.clone();
        app.snapshot.channels[app.channel_index].slow_mode = 30;
        // the last message went out a moment ago
        app.last_sent.insert(channel.clone(), std::time::Instant::now());
        app.composer = "hello again".to_owned();

        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("slow mode"), "{said:?}");

        // a hold from discord's own rate limit is not called a slow mode, because the
        // channel may have none
        app.snapshot.channels[app.channel_index].slow_mode = 0;
        app.last_sent.clear();
        app.hold_channel(&channel, 7);
        app.composer = "hello again".to_owned();
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("discord is holding"), "{said:?}");
        assert!(!said.contains("slow mode"), "the wrong cause: {said:?}");
        app.retry_at.clear();
        app.composer = "hello again".to_owned();
        // the words stay, so waiting costs nothing but the wait
        assert_eq!(app.composer, "hello again");

        // once the wait is over the same message goes
        app.last_sent.clear();
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::Send(text) => assert_eq!(text, "hello again"),
            other => panic!("expected a send, got {other:?}"),
        }
    }

    #[test]
    fn a_reaction_asked_for_too_fast_does_not_hold_the_box() {
        let (sender, events) = tokio::sync::mpsc::channel(4);
        let mut live =
            Live::new(janem_discord::CacheView::new(janem_discord::Cache::new()), events);
        let mut app = main_app();
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        let here = app.selected_channel().unwrap().id.clone();
        let refuse = |nonce: &str| {
            let error = janem_discord::Error::RateLimit { retry_after_ms: 60_000, global: false };
            let nonce = nonce.to_owned();
            sender.try_send(janem_discord::ClientEvent::CommandFailed { nonce, error }).unwrap();
        };
        refuse("a reaction");
        live.pump(&mut app);
        assert!(!crate::app::rate_limited(&app, &here));
        // a message held where it was sent holds that channel and not the one on screen
        app.sending_text.push(("m".to_owned(), "77".to_owned(), "hello".to_owned()));
        refuse("m");
        live.pump(&mut app);
        assert!(crate::app::rate_limited(&app, "77"));
        assert!(!crate::app::rate_limited(&app, &here));
    }

    #[test]
    fn a_slow_mode_counts_from_what_was_really_said() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.channel_index = app.snapshot.channels.iter().position(|row| !row.is_category).unwrap();
        app.snapshot.channels[app.channel_index].slow_mode = 21600;
        let channel = app.selected_channel().unwrap().id.clone();
        let enter = |app: &mut App| {
            app.editing = true;
            app.composer = "hello".to_owned();
            handle_key(app, key(KeyCode::Enter))
        };
        // with no connection nothing goes out
        app.snapshot.connection = crate::app::Connection::Offline { reason: "gone".to_owned() };
        assert_eq!(enter(&mut app), Action::None);
        app.snapshot.connection = crate::app::Connection::Ready;
        assert_eq!(enter(&mut app), Action::Send("hello".to_owned()));
        assert_eq!(enter(&mut app), Action::None, "and now there is a wait");
        // one that was refused was not said either
        app.sending_text.push(("a".to_owned(), channel, "hello".to_owned()));
        app.text_refused("a");
        assert_eq!(enter(&mut app), Action::Send("hello".to_owned()));
        // a thread has a slow mode of its own, and some people are never held
        app.thread_open = Some(("77".to_owned(), "a thread".to_owned()));
        assert_eq!(enter(&mut app), Action::Send("hello".to_owned()));
        app.thread_open = None;
        assert_eq!(enter(&mut app), Action::None);
        app.granted = Some(janem_discord::permission::BYPASS_SLOW_MODE | janem_discord::permission::SEND);
        assert_eq!(enter(&mut app), Action::Send("hello".to_owned()));
    }

    #[test]
    fn a_message_over_the_limit_is_refused_before_it_is_sent() {
        let mut app = main_app();
        app.focus = Pane::Messages;
        app.editing = true;
        // one character over what discord takes
        app.composer = "a".repeat(crate::app::MESSAGE_LIMIT + 1);
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("2001"), "the count is not in the sentence: {said:?}");
        assert!(said.contains("discord takes 2000"), "{said:?}");
        // the words stay in the box, so nothing typed is lost to a refusal
        assert_eq!(app.composer.chars().count(), crate::app::MESSAGE_LIMIT + 1);

        // a file is offered, and saying no leaves the words where they are
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('n'))), Action::None);
        app.editing = true;
        // one character under it sends as usual
        app.composer = "a".repeat(crate::app::MESSAGE_LIMIT);
        match handle_key(&mut app, key(KeyCode::Enter)) {
            Action::Send(text) => assert_eq!(text.chars().count(), crate::app::MESSAGE_LIMIT),
            other => panic!("expected a send, got {other:?}"),
        }
    }

    #[test]
    fn a_key_opens_the_file_picker() {
        let mut app = main_app();
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('a'))), Action::None);
        let overlay = app.overlay.as_ref().expect("no file picker");
        assert_eq!(overlay.kind, OverlayKind::Files);
    }

    #[test]
    fn a_file_on_a_message_can_be_saved_to_downloads() {
        let mut app = main_app();
        let index = app
            .snapshot
            .messages
            .iter()
            .position(|row| !row.attachment_urls.is_empty())
            .expect("the mock has a message with an attachment");
        app.message_index = index;
        let url = app.snapshot.messages[index].attachment_urls[0].clone();
        let name = url.rsplit('/').next().unwrap_or_default().to_owned();
        let id = app.snapshot.messages[index].id.clone();
        match save_file(&mut app) {
            Action::FetchAttachment { message_id, url: asked, filename } => {
                assert_eq!(message_id, id);
                assert_eq!(asked, url);
                assert_eq!(filename, name);
            }
            other => panic!("expected a fetch, got {other:?}"),
        }
        // the fetch is remembered, so the file that lands is copied rather than drawn
        assert_eq!(app.saving, [(url, name)]);

        // a message with no file says so instead of asking for nothing
        app.saving.clear();
        app.snapshot.messages[index].attachment_urls.clear();
        assert_eq!(save_file(&mut app), Action::None);
        assert!(app
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("no file on it"));
    }

    #[test]
    fn a_file_on_a_message_can_be_opened() {
        let mut app = main_app();
        // a message with a file on it and no picture: a log, not an image
        let index = app
            .snapshot
            .messages
            .iter()
            .position(|row| !row.attachment_urls.is_empty())
            .expect("the mock has a message with an attachment");
        app.message_index = index;
        app.snapshot.messages[index].medias.clear();
        app.snapshot.messages[index].body = String::new();
        let url = app.snapshot.messages[index].attachment_urls[0].clone();
        assert_eq!(open_selected(&mut app), Action::OpenUrl { url });
    }

    #[test]
    fn a_picture_can_be_saved_out_of_the_client() {
        let mut app = main_app();
        let folder = std::env::temp_dir().join(format!("janem-saved-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("make the folder");

        // a picture the client already has on disk
        let source = std::env::temp_dir().join(format!("janem-to-save-{}.png", std::process::id()));
        std::fs::write(&source, b"pretend this is a picture").expect("write the picture");
        let index = app
            .snapshot
            .messages
            .iter()
            .position(|row| !row.medias.is_empty())
            .expect("the mock has a message with a picture");
        app.message_index = index;
        app.snapshot.messages[index].medias = vec![source.to_string_lossy().to_string()];

        assert_eq!(save_picture_into(&mut app, &folder), Action::None);
        assert!(
            folder.join(source.file_name().unwrap()).is_file(),
            "the picture was not saved: {:?}",
            app.notice
        );
        let said = app.notice.clone().unwrap_or_default();
        assert!(said.contains("saved the picture"), "{said:?}");

        // a message with nothing on it says so rather than doing nothing
        app.snapshot.messages[index].medias.clear();
        assert_eq!(save_picture_into(&mut app, &folder), Action::None);
        assert!(app
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("no picture"));

        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_file(&source);
    }

    #[test]
    fn the_window_title_says_where_this_window_is() {
        let mut app = main_app();
        app.snapshot.channel_name = "general".to_owned();
        for guild in &mut app.snapshot.guilds {
            guild.unread = 0;
        }
        assert_eq!(window_title(&app), "janem - #general");

        // and how much is waiting, so a window you are not looking at still says so
        app.snapshot.guilds[1].unread = 3;
        assert_eq!(window_title(&app), "janem - #general (3)");
    }

    #[test]
    fn a_post_in_the_grid_opens_from_the_grid() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        // the grid is what a forum shows when no post is open, so there are no messages
        app.snapshot.messages.clear();
        app.post_index = 1;
        let post = app.snapshot.posts[1].id.clone();
        assert_eq!(open_selected(&mut app), Action::SelectChannel(post));

        // with no post under the cursor there is nothing to open, and it says so
        app.snapshot.posts.clear();
        assert_eq!(open_selected(&mut app), Action::None);
        assert!(app
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("no post under the cursor"));
    }

    #[test]
    fn a_post_is_asked_about_once_and_its_picture_fetched_once() {
        let mut app = main_app();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        app.post_index = 0;
        let post = app.snapshot.posts[0].id.clone();
        match wanted_post_preview(&mut app) {
            Action::FetchPostPreview { post: asked } => assert_eq!(asked, post),
            other => panic!("expected a post preview request, got {other:?}"),
        }
        assert_eq!(
            wanted_post_preview(&mut app),
            Action::None,
            "the same post is not asked about twice"
        );
        // the answer names the starter message and its picture, which is then fetched
        app.post_previews.insert(
            post,
            crate::app::PostPreview {
                message: "m9".to_owned(),
                url: Some("https://cdn.discordapp.com/x.png".to_owned()),
                path: None,
                filename: Some("x.png".to_owned()),
                text: "which keyboard should i buy".to_owned(),
            },
        );
        match wanted_post_image(&mut app) {
            Action::FetchAttachment { message_id, url, .. } => {
                assert_eq!(message_id, "m9");
                assert_eq!(url, "https://cdn.discordapp.com/x.png");
            }
            other => panic!("expected an attachment fetch, got {other:?}"),
        }
        assert_eq!(
            wanted_post_image(&mut app),
            Action::None,
            "and the picture is not fetched twice"
        );
    }

    #[test]
    fn a_picture_is_asked_for_once_and_only_once() {
        let mut app = main_app();
        app.message_index = 2;
        // the mock row already carries a local file; a fresh message does not
        app.snapshot.messages[2].medias.clear();
        let first = wanted_attachment(&mut app);
        assert!(matches!(first, Action::FetchAttachment { .. }), "got {first:?}");
        assert_eq!(wanted_attachment(&mut app), Action::None, "it asked twice");
    }

    #[test]
    fn a_message_without_a_picture_asks_for_nothing() {
        let mut app = main_app();
        app.message_index = 0;
        assert_eq!(wanted_attachment(&mut app), Action::None);
    }

    #[test]
    fn enter_saves_an_edit_instead_of_sending_a_new_message() {
        let mut app = main_app();
        app.start_edit("42".into(), "old words".into());
        assert_eq!(app.composer, "old words");
        assert!(app.editing);
        app.composer.push('!');
        let channel = app.selected_channel().map(|c| c.id.clone()).unwrap_or_default();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::Edit { channel, message: "42".into(), body: "old words!".into() }
        );
        assert_eq!(app.edit_target, None, "the edit is finished once it is sent");
    }

    #[test]
    fn esc_leaves_an_edit_and_clears_the_box() {
        let mut app = main_app();
        app.start_edit("42".into(), "old words".into());
        assert_eq!(handle_key(&mut app, key(KeyCode::Esc)), Action::None);
        assert_eq!(app.edit_target, None);
        assert!(app.composer.is_empty());
    }

    #[test]
    fn you_can_only_edit_your_own_messages() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        // the first message in the mock is agneya's
        app.message_index = 0;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('e'))), Action::None);
        assert!(app.notice.is_some(), "it should say why nothing happened");
        assert_eq!(app.edit_target, None);
    }

    #[test]
    fn deleting_your_own_message_asks_first_and_then_the_backend() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        app.message_index = 1;
        // the first press asks, and says what the answer will do
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('d'))), Action::None);
        assert_eq!(app.overlay.as_ref().map(|overlay| overlay.kind), Some(OverlayKind::Confirm));
        assert!(app.confirming.is_some(), "the message waits for the answer");
        assert!(app.notice.as_deref().unwrap_or_default().contains("delete that message"));

        // keeping it takes the question away and deletes nothing
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 0;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.confirming.is_none());

        // saying yes deletes exactly the message that was asked about
        handle_key(&mut app, key(KeyCode::Char('d')));
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = 1;
        }
        let action = handle_key(&mut app, key(KeyCode::Enter));
        assert!(matches!(action, Action::Delete { .. }), "got {action:?}");
        assert!(app.confirming.is_none(), "the question is answered once");
    }

    #[test]
    fn the_switcher_goes_to_the_channel_that_was_picked() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Switcher);
        // a channel row found by its name rather than by its place: threads sit under the
        // channel they hang off, so a position is not a channel
        let wanted = app.snapshot.channels[2].clone();
        let row = app
            .overlay
            .as_ref()
            .and_then(|overlay| {
                overlay
                    .items
                    .iter()
                    .position(|row| row.label.ends_with(&wanted.name))
            })
            .expect("the switcher lists that channel");
        let id = wanted.id.clone();
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = row;
        }
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Action::SelectChannel(id),
            "picking a row goes to that channel"
        );
    }

    #[test]
    fn the_palette_runs_the_action_that_was_picked() {
        let mut app = main_app();
        app.open_overlay(OverlayKind::Palette);
        let row = app
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.items.iter().position(|item| item.label == "show keys"))
            .expect("the palette lists the key list");
        if let Some(overlay) = &mut app.overlay {
            overlay.selected = row;
        }
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert_eq!(
            app.overlay.as_ref().map(|overlay| overlay.kind),
            Some(OverlayKind::Keymap),
            "picking show keys opens the key list, the same as pressing its key"
        );
    }

    #[test]
    fn picking_a_reaction_in_the_overlay_reacts() {
        let mut app = main_app();
        app.message_index = 0;
        app.open_overlay(OverlayKind::Reactions);
        let action = handle_key(&mut app, key(KeyCode::Enter));
        match action {
            Action::React { emoji, .. } => assert_eq!(emoji, "\u{1f44d}"),
            other => panic!("expected a reaction, got {other:?}"),
        }
    }

    #[test]
    fn the_actions_overlay_wires_reply() {
        let mut app = main_app();
        app.snapshot.me = "aarav".into();
        app.message_index = 1;
        app.open_overlay(OverlayKind::Actions);
        // "reply" is the first row
        assert_eq!(handle_key(&mut app, key(KeyCode::Enter)), Action::None);
        assert!(app.reply_to.is_some(), "reply should arm the composer");
    }

    #[test]
    fn ctrl_c_quits_even_while_typing() {
        let mut app = main_app();
        handle_key(&mut app, key(KeyCode::Char('i')));
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(handle_key(&mut app, ctrl_c), Action::Quit);
    }

    #[test]
    fn what_discord_would_refuse_is_not_offered() {
        use janem_discord::permission;
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        let rows = |app: &mut App| {
            app.open_overlay(OverlayKind::Actions);
            let overlay = app.overlay.take().expect("menu");
            overlay.items.iter().map(|item| item.label.clone()).collect::<Vec<_>>()
        };
        assert!(rows(&mut app).iter().any(|row| row == "pin"));
        app.granted = Some(permission::VIEW);
        assert!(!rows(&mut app).iter().any(|row| row == "pin"));
        assert!(!app.may(permission::SEND) && !app.holds(permission::MANAGE_MESSAGES));
        app.granted = None;
        assert!(app.may(permission::SEND) && !app.holds(permission::MANAGE_MESSAGES));
    }

    #[test]
    fn what_a_slash_turns_into_reads_as_it_was_meant() {
        for (typed, read) in [
            ("/shrug", "¯\\_(ツ)_/¯"),
            ("/shrug who knows", "who knows ¯\\_(ツ)_/¯"),
            ("/tableflip", "(╯°□°)╯︵ ┻━┻"),
            ("/unflip", "┬─┬ ノ( ゜-゜ノ)"),
            ("/me waves", "waves"),
        ] {
            assert_eq!(crate::markdown::plain(&said_instead(typed).unwrap()), read);
        }
    }

    #[test]
    fn a_video_offers_a_player_and_a_long_answer_offers_the_rest() {
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        let mut row = app.snapshot.messages[0].clone();
        row.attachment_urls = vec!["https://cdn.discordapp.com/a/b.png".into()];
        assert_eq!(crate::app::playable(&row), None);
        row.attachment_urls.push("https://cdn.discordapp.com/a/clip.MP4?ex=1".into());
        assert!(crate::app::playable(&row).is_some_and(|url| url.contains("clip")));
        let more = janem_discord::Ask::Mentions(None);
        app.answers = vec![janem_discord::Row { more: Some(more.clone()), ..Default::default() }];
        let picked = crate::app::OverlayItem { label: String::new(), key: None, description: Some("0".into()) };
        assert_eq!(pick_answer(&mut app, Some(&picked)), Action::Ask(more));
    }
}
