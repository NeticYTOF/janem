//! janem binary: reads the config, finds a session, starts the backend and hands
//! the terminal to the ui.
//!
//! `janem tui --mock` runs the interface against mock state with no account and no
//! network, `janem probe` runs the backend with no interface, and
//! `janem --dump-frame 140x40` draws one frame and prints it.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use janem_discord::auth::Account;
use janem_discord::{Client, ClientEvent, Command, Config, Secret, SignIn, TokenStore};
use janem_tui::{Action, App, Screen, Theme};

#[derive(Parser)]
#[command(name = "janem", version, about = "a discord client that lives in your terminal")]
struct Cli {
    /// config file to read instead of the default one
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// theme file to read instead of the default one
    #[arg(long, global = true)]
    theme: Option<PathBuf>,

    /// draw one frame of mock state at this size and print it, then exit
    #[arg(long, global = true, value_name = "WxH")]
    dump_frame: Option<String>,

    /// draw the rail with the folders a fixture account would have
    #[arg(long, global = true)]
    folders: bool,

    /// draw the rail with the first of those folders open, so the servers in it show
    #[arg(long, global = true)]
    open_folder: bool,

    /// the look to draw with: creme, marble, porcelain, sakura, matcha, dusk, koi, tide,
    /// rain, aurora, lagoon, kintsugi or mango
    #[arg(long, global = true)]
    look: Option<String>,

    /// draw the look's scenery in the dumped frame
    #[arg(long, global = true)]
    scenery: bool,

    /// print the dumped frame with ansi colours
    #[arg(long, global = true)]
    ansi: bool,

    /// which screen to dump: main or login
    #[arg(long, global = true, default_value = "main")]
    screen: String,

    /// which login state to dump, when --screen login is used: idle, token, token-checking,
    /// token-refused, password, password-checking, password-refused, mfa, mfa-texting,
    /// code-app, code-text, code-refused, qr-fetching, qr, qr-expired, qr-scanned,
    /// qr-cancelled or saving
    #[arg(long, global = true, default_value = "idle")]
    login_state: String,

    /// narrow the dumped channel list to this, so the frame shows a filter at work
    #[arg(long, global = true)]
    channel_filter: Option<String>,

    /// how close the dumped viewer is looking, in doublings
    #[arg(long, global = true, default_value_t = 0)]
    viewer_zoom: u8,

    /// write a post in a forum named here, so the frame shows the box a post is written in
    #[arg(long, global = true)]
    posting: Option<String>,

    /// the words already typed in the search box, so the frame shows what they were read as
    #[arg(long, global = true)]
    search: Option<String>,

    /// which overlay to dump above the screen
    #[arg(long, global = true)]
    overlay: Option<String>,

    /// what the dumped screen has in it: ready, dms, empty, loading, reconnecting, offline, long
    /// or busy
    #[arg(long, global = true, default_value = "ready")]
    state: String,

    /// which pane of the dumped screen the keys are in: servers, channels, messages or members
    #[arg(long, global = true)]
    focus: Option<String>,

    /// which row of the rail the dumped screen is on, counting from nothing, so a server's or a
    /// channel's actions can be drawn
    #[arg(long, global = true, value_name = "ROW")]
    guild: Option<usize>,

    /// draw what is asked for this many milliseconds after it happened, on its way in
    #[arg(long, global = true, value_name = "MS")]
    after: Option<f64>,

    /// with --after and --overlay, the popup on its way out rather than in
    #[arg(long, global = true)]
    closing: bool,

    /// press these keys before drawing, a space between one and the next. what they would ask
    /// discord for is not asked
    #[arg(long, global = true, value_name = "KEYS")]
    press: Option<String>,
    /// draw a notice of this kind before the frame: said, done or wrong
    #[arg(long, global = true, value_name = "KIND")]
    notice: Option<String>,

    /// drag a pane's edge this far before drawing, as in rail+6, channels-4 or members+3
    #[arg(long, global = true, value_name = "EDGE")]
    drag: Option<String>,

    /// put this text in the composer before drawing, for checking the suggestions
    #[arg(long, global = true)]
    composer: Option<String>,

    /// where the cursor sits in that text, counted in characters, for checking the
    /// cursor itself
    #[arg(long, global = true)]
    composer_at: Option<usize>,

    /// draw the frame as if this forum or media channel were open, for checking the
    /// grid of its posts
    #[arg(long, global = true)]
    forum: Option<String>,

    /// say in the dumped frame that this version is out, for checking the notice
    #[arg(long, global = true)]
    latest: Option<String>,

    /// draw the dumped frame as a deafened account, for checking the mark
    #[arg(long, global = true)]
    deafened: bool,

    /// draw the dumped frame as an account in a call, for checking the header's mark
    #[arg(long, global = true)]
    in_call: bool,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// add a see-through "janem" profile to Windows Terminal, changing no other profile
    Translucent {
        /// take it away again
        #[arg(long)]
        remove: bool,
    },
    /// run the interface
    Tui {
        /// draw mock state instead of connecting to discord
        #[arg(long)]
        mock: bool,
    },
    /// list the microphones and speakers this machine has, for naming one in a call
    #[cfg(feature = "audio")]
    Devices,
    /// run the backend headless and print the event stream
    Probe {
        /// discord session token; normally read from the secure store
        #[arg(long)]
        token: Option<String>,
        /// stop after this many seconds instead of running until interrupted
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
}

/// a nonce for one command, unique within the session
fn nonce() -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_micros())
        .unwrap_or(0);
    format!("local-{micros}")
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut theme = load_theme(&cli.theme);
    if let Some(name) = &cli.look {
        let look = janem_tui::Look::named(name)
            .ok_or_else(|| anyhow::anyhow!("there is no theme called {name}"))?;
        theme.wear(look);
    } else if cli.dump_frame.is_none() {
        // a dumped frame is the same on every machine, and somebody who has not picked a theme
        // is shown a different one each time. a new hasher is seeded by the system
        use std::hash::{BuildHasher, Hasher};
        theme.surprise(std::hash::RandomState::new().build_hasher().finish());
    }

    if let Some(size) = &cli.dump_frame {
        let (width, height) = parse_size(size)?;
        let mut app = App::new(theme);
        app.snapshot = janem_tui::app::mock_snapshot();
        app.scenery = cli.scenery;
        if cli.screen == "login" {
            app.screen = Screen::Login(login_fixture(&cli.login_state)?);
        } else {
            main_fixture(&mut app, &cli.state)?;
        // one of the dms is a group, so a frame can show the mark that says so. it goes in
        // both lists because the rail draws the dm list as the channel list when it is on dms
        if let Some(mut group) = app.snapshot.dms.first().cloned() {
            group.id = "900000000000000009".to_owned();
            group.name = "agneya, orry, sleepy".to_owned();
            group.is_group = true;
            if app.snapshot.channels.iter().any(|row| row.id == app.snapshot.dms[0].id) {
                app.snapshot.channels.push(group.clone());
            }
            app.snapshot.dms.push(group);
        }
        }
        if cli.deafened {
            app.self_deaf.set(true);
        }
        if cli.in_call {
            // a call is on: the header says so, and the strip over the conversation says the
            // room and how to leave it
            app.voice = Some("c6".to_owned());
        }
        if let Some(version) = &cli.latest {
            app.latest = std::sync::Arc::new(std::sync::Mutex::new(Some(version.clone())));
        }
        if let Some(name) = &cli.focus {
            use janem_tui::app::Pane;
            app.focus = match name.as_str() {
                "servers" => Pane::Guilds,
                "channels" => Pane::Channels,
                "messages" => Pane::Messages,
                "members" => Pane::Members,
                other => anyhow::bail!("there is no pane called {other}"),
            };
        }
        if let Some(at) = cli.guild {
            app.guild_index = at;
        }
        // the screen before anything happened to it, long enough ago to have settled
        let passes = |app: &App, ms: f64| {
            app.motion.advance(ms);
            janem_tui::dump_frame(app, width, height);
        };
        if cli.after.is_some() {
            passes(&app, 16.0);
            passes(&app, 5000.0);
        }
        if let Some(text) = &cli.composer {
            app.composer = text.clone();
            app.editing = true;
            // a box with typing in it is the box with the keyboard, so the cursor is
            // drawn where a person would see it
            app.focus = janem_tui::app::Pane::Messages;
            janem_tui::suggest(&mut app);
        }
        if let Some(at) = cli.composer_at {
            app.set_composer_cursor(at);
        }
        if let Some(name) = &cli.forum {
            // a forum with nothing open is the grid of its posts, so the messages are
            // cleared to draw the state a person actually sees
            app.forum = Some(("c3".to_owned(), name.clone()));
            app.snapshot.messages.clear();
            app.snapshot.channel_name = name.clone();
            // a forum is narrowed by its tags, so the list has them to offer: the ones
            // the posts wear and one that nothing wears yet
            app.forum_tag_list = vec![
                ("1".to_owned(), "art".to_owned()),
                ("2".to_owned(), "help".to_owned()),
            ];
            // one post is pinned and one is shut, so a frame shows both marks beside the tags of
            // the post that carries one
            if let Some(post) = app.snapshot.posts.first()
                && let Ok(id) = post.id.parse()
            {
                app.standings.insert(id, janem_discord::Standing { pinned: true, ..Default::default() });
            }
            if let Some(post) = app.snapshot.posts.get(1)
                && let Ok(id) = post.id.parse()
            {
                app.standings.insert(id, janem_discord::Standing { locked: true, ..Default::default() });
            }
            // the first post has a picture on its way, so the frame shows what a tile
            // looks like before the picture lands as well as after
            if let Some(post) = app.snapshot.posts.first() {
                app.post_previews.insert(
                    post.id.clone(),
                    janem_tui::app::PostPreview {
                        message: "m1".to_owned(),
                        url: Some("https://cdn.discordapp.com/mock/fan.png".to_owned()),
                        path: None,
                        filename: Some("fan.png".to_owned()),
                        text: "my fan is making a noise".to_owned(),
                    },
                );
            }
        }
        if cli.folders {
            // a dump has no account, so the frame is drawn with the folders a person
            // with two grouped servers and two loose ones would see
            // the ids come from the snapshot rather than being written out here, because a
            // folder that names a server the account does not have groups nothing, and then
            // the frame shows no folder at all
            let ids: Vec<String> = app
                .snapshot
                .guilds
                .iter()
                .map(|row| row.id.clone())
                .filter(|id| id != "dm")
                .collect();
            let mut folders = vec![
                janem_tui::app::FolderRow { id: None, name: None, color: None, guilds: vec!["dm".to_owned()] },
                janem_tui::app::FolderRow {
                    id: Some("1".to_owned()),
                    name: Some("work".to_owned()),
                    color: Some(3_447_003),
                    guilds: ids.iter().take(2).cloned().collect(),
                },
            ];
            folders.extend(ids.iter().skip(2).map(|id| janem_tui::app::FolderRow {
                id: None,
                name: None,
                color: None,
                guilds: vec![id.clone()],
            }));
            app.folders = folders;
            if !cli.open_folder {
                app.closed_folders = vec!["1".to_owned()];
            }
        }
        if let Some(kind) = &cli.overlay {
            // the typed overlays open the way the app opens them, so the frame is
            // the one a person actually sees
            if kind == "prompt" {
                app.edit_activity();
            } else if kind == "bio" {
                app.bio_prompt();
            } else if kind == "name" {
                app.rename_self_prompt("aarav");
            } else if kind == "picture" {
                app.avatar_prompt();
            } else if kind == "pronouns" {
                app.pronouns_prompt();
            } else if kind == "nickname" {
                app.nickname_prompt();
            } else if kind == "pronouns-here" {
                // the server's pronouns prompt: it needs a server open, and a dump has one
                app.guild_pronouns_prompt();
            } else if kind == "avatar-preview" {
                // the picture row's preview: the picture in the viewer, with the line that says
                // what the keys do, before anything is sent
                app.preview_avatar("C:\\Users\\aarav\\.instinct\\viewer-fixture.png");
            } else if kind == "preview" {
                // a held file drawn by the same path the composer uses, so the frame is
                // the preview and not a copy of what the preview would draw
                app.pending_files =
                    vec![r"C:\\Users\\aarav\\.instinct\\viewer-fixture.png".to_owned()];
                let _ = janem_tui::run::view_attachment(&mut app);
            } else if kind == "viewer" {
                // a dump has no message under a cursor and nothing fetched, so the frame
                // is drawn on a picture the laptop writes beside the other captures
                app.viewing = Some(r"C:\Users\aarav\.instinct\viewer-fixture.png".to_owned());
                let mut overlay =
                    janem_tui::app::Overlay::of(janem_tui::OverlayKind::Viewer, Vec::new());
                overlay.title = Some("viewer-fixture.png".to_owned());
                app.overlay = Some(overlay);
            } else if kind == "downloads" {
                // a dump has fetched nothing, so the frame is drawn with one row in each
                // of the three states a row can be in, and the fetching one part way, so the
                // frame shows what a count reads like as well as that there is one
                app.downloads = vec![
                    janem_tui::app::DownloadRow {
                        name: "cron.log".to_owned(),
                        state: janem_tui::app::DownloadState::Fetching {
                            got: 3_400_000,
                            total: Some(9_200_000),
                        },
                    },
                    janem_tui::app::DownloadRow {
                        name: "sample.png".to_owned(),
                        state: janem_tui::app::DownloadState::Saved(
                            "C:\\Users\\aarav\\Downloads\\sample.png".to_owned(),
                        ),
                    },
                    janem_tui::app::DownloadRow {
                        name: "notes.zip".to_owned(),
                        state: janem_tui::app::DownloadState::Failed("no room on the disk".to_owned()),
                    },
                ];
                app.open_overlay(janem_tui::OverlayKind::Downloads);
            } else if kind == "server-levels" {
                // the server's own news levels, opened the way the chord opens them
                let _ = janem_tui::run::open_server_levels(&mut app);
            } else if kind == "pace-lengths" {
                // the thread's own paces, opened the way the chord opens them
                app.focus = janem_tui::app::Pane::Messages;
                app.thread_open = Some(("77".to_owned(), "the homelab box".to_owned()));
                let _ = janem_tui::run::open_pace_lengths(&mut app);
            } else if kind == "quiet-lengths" {
                // the thread's own lengths, opened the way the chord opens them, with a thread
                // open because a dump has none
                app.focus = janem_tui::app::Pane::Messages;
                app.thread_open = Some(("77".to_owned(), "the homelab box".to_owned()));
                let _ = janem_tui::run::open_quiet_lengths(&mut app);
            } else if kind == "delete-thread-confirm" {
                // the thread's own delete question, asked through the function the chord calls.
                // a dump has no thread open, so one is opened the way the app opens it, and the
                // question is asked about that
                app.focus = janem_tui::app::Pane::Messages;
                app.thread_open = Some(("77".to_owned(), "the homelab box".to_owned()));
                let _ = janem_tui::run::ask_to_delete_thread(&mut app);
            } else if kind == "leave-confirm" {
                // leaving a server asks first, so the frame is the question itself, asked
                // through the same function the chord calls rather than written out here
                let _ = janem_tui::run::ask_to_leave(&mut app);
            } else if kind == "row-actions" {
                // the rows about whatever is focused, opened the way the app opens them rather
                // than written out here, so the frame is the list a person actually sees. a
                // server or a channel builds its rows from the chores of the pane, which a dump
                // has no key to fill, so the list is left empty for open_overlay to fill
                if matches!(app.focus, janem_tui::app::Pane::Guilds | janem_tui::app::Pane::Channels) {
                    app.chores.clear();
                    app.open_overlay(janem_tui::OverlayKind::RowActions);
                } else if let Some(member) = app
                    .snapshot
                    .members
                    .iter()
                    // somebody other than the account holder: a person's own rows are a real
                    // list, but a duller thing to look at than somebody else's
                    .find(|row| row.id != app.snapshot.me_id)
                    .or_else(|| app.snapshot.members.first())
                {
                    let id = member.id.parse().map(janem_discord::UserId).unwrap_or(janem_discord::UserId(0));
                    let name = member.name.clone();
                    janem_tui::open_person(&mut app, id, &name);
                }
            } else if kind == "answers" {
                // a dump has searched for nothing, so the list is given the people a "who
                // reacted" would have found, which is the list a person is picked out of
                app.answers = app
                    .snapshot
                    .members
                    .iter()
                    .take(3)
                    .map(|member| janem_discord::Row {
                        text: format!("{} put an emoji on it", member.name),
                        person: member
                            .id
                            .parse()
                            .ok()
                            .map(|id| (janem_discord::UserId(id), member.name.clone())),
                        ..Default::default()
                    })
                    .collect();
                app.open_overlay(janem_tui::OverlayKind::Answers);
                // the title a search across the whole server gives the list
                app.answers_scope = Some("this server".to_owned());
                app.open_overlay(janem_tui::OverlayKind::Answers);
            } else if kind == "call-audio" {
                // a call with two people in it, so the card has something to say
                // a call is in a voice channel, and moving somebody needs the room's number,
                // so the fixture gives its channels numbers rather than the mock's letters
                let room = |id: &str, name: &str| janem_tui::app::ChannelRow { closed: false,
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
                app.snapshot.channels = vec![room("6", "lounge"), room("7", "study"), room("8", "the desk")];
                app.channel_index = 0;
                app.voice = app.snapshot.channels.first().map(|row| row.id.clone());
                app.voice_members = vec![
                    janem_tui::app::VoiceRow::new("7".into(), "agneya".into(), false, false),
                    janem_tui::app::VoiceRow::new("8".into(), "orry".into(), true, false),
                ];
                app.open_overlay(janem_tui::OverlayKind::CallAudio);
            } else if kind == "thread-tags" {
                // the tags a thread read on its own can still change: the forum's tag list is in
                // hand and the thread hangs off that forum, but the forum's post list was never
                // opened, so nothing but the snapshot knows what the thread carries
                app.thread_open = app
                    .snapshot
                    .threads
                    .iter()
                    .find(|row| !row.tags.is_empty())
                    .map(|row| (row.id.clone(), row.name.clone()));
                app.all_posts.clear();
                app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
                app.forum_tag_list = vec![
                    ("1".to_owned(), "ship it".to_owned()),
                    ("2".to_owned(), "help".to_owned()),
                ];
                if let Some((id, _)) = app.thread_open.clone() {
                    if let Ok(id) = id.parse::<u64>() {
                        app.standings.insert(id, janem_discord::Standing { mine: true, ..Default::default() });
                    }
                }
                app.focus = janem_tui::app::Pane::Messages;
                app.chores.clear();
                let _ = janem_tui::run::open_thread_tags(&mut app);
            } else if kind == "thread-form" {
                // the thread form, opened the way the list opens it. the form's values are read
                // back out of the snapshot by the thread's id, so the dump opens the fixture's
                // own thread: an id written out here is a row the snapshot does not have, and
                // then the frame shows empty values that prove nothing
                // a thread that carries tags, so the frame has the tags row to show as well as
                // the name: the fixture's own forum post is the one
                app.thread_open = app
                    .snapshot
                    .threads
                    .iter()
                    .find(|row| !row.tags.is_empty())
                    .or_else(|| app.snapshot.threads.first())
                    .map(|row| (row.id.clone(), row.name.clone()));
                // the slow mode and the quiet time are held on the app rather than in the
                // snapshot, so a dump that shows them has to put them in, the way the dms state
                // puts in its quiet. both values are ones the two lists offer
                if let Some((id, _)) = app.thread_open.clone() {
                    if let Ok(id) = id.parse::<u64>() {
                        app.standings.insert(id, janem_discord::Standing {
                            pace: 10,
                            quiet: Some(1440),
                            ..Default::default()
                        });
                    }
                }
                app.focus = janem_tui::app::Pane::Messages;
                app.chores.clear();
                let _ = janem_tui::run::open_thread_form(&mut app);
            } else if kind == "thread-rows" {
                // a thread's own list, opened the way the app opens it, so the frame is the list a
                // person sees with the key each row stands for beside it
                app.thread_open = Some(("77".to_owned(), "the homelab box".to_owned()));
                app.focus = janem_tui::app::Pane::Messages;
                app.chores.clear();
                app.open_overlay(janem_tui::OverlayKind::RowActions);
            } else if kind == "move-rooms" {
                // moving somebody to a room: a call to move them out of, and the list the chord
                // opens over it, built by the chord's own function rather than written out here
                let room = |id: &str, name: &str| janem_tui::app::ChannelRow { closed: false,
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
                app.snapshot.channels = vec![room("6", "lounge"), room("7", "study"), room("8", "the desk")];
                app.channel_index = 0;
                app.focus = janem_tui::app::Pane::Channels;
                app.voice = Some("6".to_owned());
                app.voice_members = vec![
                    janem_tui::app::VoiceRow::new("7".into(), "agneya".into(), false, false),
                    janem_tui::app::VoiceRow::new("8".into(), "orry".into(), true, false),
                ];
                let _ = janem_tui::run::open_move_rooms(&mut app);
            } else if kind == "settings-images" {
                // the pictures row is below the fold of the settings list, so the frame that
                // shows it opens the list with the cursor already on it
                app.open_overlay(janem_tui::OverlayKind::Settings);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "images"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
            } else if kind == "pins" {
                // a channel's pins, so the list of them can be looked at without a live session.
                // the lines are what the app builds from the messages, time and all
                app.snapshot.pins = vec![
                    (
                        "900000000000000001".to_owned(),
                        "9:41 pm agneya: the homelab box is back up, finally, moved to the other switch. uptime agrees, see https://example.com/uptime".to_owned(),
                    ),
                    (
                        "900000000000000002".to_owned(),
                        "9:44 pm aarav: nice. is orry alive".to_owned(),
                    ),
                    (
                        "900000000000000003".to_owned(),
                        "9:47 pm orry: the backup job was failing, i fixed it".to_owned(),
                    ),
                ];
                app.open_overlay(janem_tui::OverlayKind::Pins);
            } else if kind == "profile-you" {
                // your own card, which is the only one that offers to change your name
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                // and that member is the account, so the card offers what it offers you
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                // a dump has asked for no profile, so the card is given one to say
                app.me_bio = Some("the homelab box, mostly\na second line nobody sees".to_owned());
                app.me_pronouns = Some("he/him".to_owned());
                app.open_overlay(janem_tui::OverlayKind::Profile);
            } else if kind == "profile-nickname" {
                // the nickname field being typed into where it sits, so the row can be looked
                // at without a hand on the keys: the card is opened on the half this server
                // keeps, the cursor is put on the nickname row, and the field is started
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                app.card_here = true;
                app.open_overlay(janem_tui::OverlayKind::Profile);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "nickname"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
                app.nickname_in_place();
            } else if kind == "profile-name" {
                // the name across discord being typed into where it sits: the card is opened
                // on the account's own half and the field is started on the row
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                app.open_overlay(janem_tui::OverlayKind::Profile);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your name"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
                let current = app
                    .snapshot
                    .members
                    .get(app.member_index)
                    .map(|member| member.name.clone())
                    .unwrap_or_default();
                app.name_in_place(&current);
            } else if kind == "profile-bio" {
                // the bio being typed into where it sits: the card is opened on the account's
                // own half, the cursor is put on the row, and the field starts on the bio there
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                app.me_bio = Some("homelab".to_owned());
                app.open_overlay(janem_tui::OverlayKind::Profile);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your bio"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
                app.bio_in_place("homelab");
            } else if kind == "profile-pronouns" {
                // the pronouns being typed into where they sit: the card is opened on the
                // account's own half, the cursor is put on the row, and the field starts there
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                app.me_pronouns = Some("they/them".to_owned());
                app.open_overlay(janem_tui::OverlayKind::Profile);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your pronouns"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
                app.pronouns_in_place("they/them");
            } else if kind == "profile-picture" {
                // the path to a new picture being typed where it sits: the card is opened on the
                // account's own half, the cursor is put on the row, and the field starts empty
                app.member_index = app
                    .snapshot
                    .members
                    .iter()
                    .position(|member| member.id == app.snapshot.me_id)
                    .unwrap_or(0);
                if let Some(member) = app.snapshot.members.get(app.member_index) {
                    app.snapshot.me_id = member.id.clone();
                }
                app.open_overlay(janem_tui::OverlayKind::Profile);
                let at = app
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.items.iter().position(|item| item.label == "change your picture"));
                if let (Some(at), Some(overlay)) = (at, app.overlay.as_mut()) {
                    overlay.selected = at;
                }
                app.picture_in_place();
            } else if kind == "poll" {
                // the mock state carries no poll, so one is given to the message under the
                // cursor: the list is what is being looked at, and an empty list would show
                // neither the rows nor the ticks
                if let Some(row) = app.snapshot.messages.get_mut(app.message_index)
                    && row.poll_answers.is_empty()
                {
                    row.poll_answers = vec![
                        (1, "ship it".to_owned()),
                        (2, "ship it later".to_owned()),
                        (3, "ship it and never speak of it".to_owned()),
                    ];
                }
                // two ticked, so the ticks and the count on the last row are both on screen
                app.poll_ticks = vec![1, 2];
                app.open_overlay(janem_tui::OverlayKind::Poll);
            } else if kind == "thread-edit" {
                // the thread's own card, which has nothing to say until a thread is open
                let thread = app.snapshot.threads.first().cloned();
                app.thread_open = thread.as_ref().map(|row| (row.id.clone(), row.parent_id.clone()));
                app.open_overlay(janem_tui::OverlayKind::ThreadEdit);
            } else if kind == "thread-rename" {
                // the prompt a rename puts on screen, so the frame shows that box and not
                // only the menu that opens it
                let thread = app.snapshot.threads.first().cloned();
                app.thread_open = thread.as_ref().map(|row| (row.id.clone(), row.parent_id.clone()));
                if let Some(row) = thread {
                    // the same prompt the menu opens, so the frame is the one a person sees
                    app.rename_thread_prompt(&row.id, &row.name);
                }
            } else if kind == "settings-parts" {
                // the settings with their parts down one side at a card too narrow for them,
                // which is the shape the chord calls up
                app.open_overlay(janem_tui::OverlayKind::Settings);
                app.settings_parts = true;
            } else if kind == "form-list" {
                // a list opened from a form: the form stays under it, and the list has to
                // leave the form readable rather than showing stray corners at the edge
                app.open_overlay(janem_tui::OverlayKind::Settings);
                let form = app.overlay.take();
                app.open_overlay(janem_tui::OverlayKind::Accounts);
                // put aside after the list is up, because opening a list clears what was
                // put aside: escape still comes back to the form
                app.back_to = form;
            } else {
                app.open_overlay(overlay_kind(kind)?);
            }
            // after the overlay is up, whichever way it went up: the fixture picture is
            // opened by the branch above rather than by open_overlay
            app.viewer_zoom = cli.viewer_zoom;
        }
        if let Some(words) = &cli.search {
            // the search box's words are its filters, and a dump cannot type them: --press takes
            // key names, not text, so they go in here
            if let Some(overlay) = &mut app.overlay {
                overlay.query = words.clone();
            }
        }
        if let Some(forum) = &cli.posting {
            // a post being written: the title on the box's first line, the post under it, and
            // the tags the forum put on offer, which is the shape the row wants made into
            // fields. it is set up here because no state fixture writes a post
            app.forum = Some(("c3".to_owned(), forum.clone()));
            // the forum a post is being written in is held by its id, which is what the banner
            // looks the name up by, so a name put here would come out as "this forum"
            app.posting = Some("c3".to_owned());
            app.forum_tag_list = vec![
                ("1".to_owned(), "ship it".to_owned()),
                ("2".to_owned(), "help".to_owned()),
            ];
            app.post_tags = vec!["1".to_owned()];
            app.composer = "the switch moved\n\nthe backup job runs again at four".to_owned();
            app.editing = true;
        }
        app.channel_filter = cli.channel_filter.as_ref().map(|text| text.to_lowercase());
        if cli.after.is_some() {
            passes(&app, 0.0);
            if cli.closing {
                passes(&app, 5000.0);
                app.close_overlay();
                passes(&app, 0.0);
            }
            if cli.press.is_some() {
                passes(&app, 5000.0);
            }
        }
        // the notice goes up before the keys are pressed, so a dump can show a card being
        // dismissed: --notice wrong --press esc is the card and then esc taking it away
        if let Some(kind) = cli.notice.as_deref() {
            // a notice is drawn for a moment after something happens, so a dumped frame
            // needs a way to ask for one rather than waiting for something to happen
            match kind {
                "done" => app.done("that worked"),
                "wrong" => app.wrong("that did not work"),
                "said" => app.notice = Some("just news".to_owned()),
                // anything else is the words themselves, so a long one can be looked at in
                // a frame the way a short one is
                words => app.notice = Some(words.to_owned()),
            }
            // the card slides in and fades, and a still frame of a card halfway in is no
            // use to anybody: with motion off every value is already where it is going,
            // so what is printed is the card at rest
            app.motion.set(false);
        }
        for name in cli.press.iter().flat_map(|keys| keys.split_whitespace()) {
            let key = janem_tui::Key::parse(name).ok_or_else(|| anyhow::anyhow!("there is no key called {name}"))?;
            janem_tui::handle_key(&mut app, key.pressed());
        }
        if let Some(ms) = cli.after {
            if cli.press.is_some() {
                passes(&app, 0.0);
            }
            app.motion.advance(ms);
        }
        if let Some(said) = cli.drag.as_deref() {
            // the edges the mouse is resolved against come from a draw, so one frame
            // goes out first and is thrown away: what is printed is the frame after the
            // hand has let go
            let _ = janem_tui::dump_frame(&app, width, height);
            janem_tui::run::drag(&mut app, said).map_err(|why| anyhow::anyhow!(why))?;
        }
        let text = if cli.ansi {
            janem_tui::dump_frame_ansi(&app, width, height)
        } else {
            janem_tui::dump_frame(&app, width, height)
        };
        print!("{text}");
        return Ok(());
    }

    // the path is kept as well as the contents, because the settings screen writes
    // back to the same file the next start will read
    let config_path = cli.config.clone().or_else(Config::default_path);
    let config = match &config_path {
        Some(path) => Config::load(path)?,
        None => Config::default(),
    };

    match cli.command.unwrap_or(Cmd::Tui { mock: false }) {
        Cmd::Tui { mock } => run_tui(theme, config, config_path, cli.theme, mock),
        Cmd::Translucent { remove } => translucent(remove),
        #[cfg(feature = "audio")]
        Cmd::Devices => list_devices(),
        Cmd::Probe { token, seconds } => {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            runtime.block_on(probe(token, config, seconds))
        }
    }
}


/// print the microphones and speakers, and say which one a call will use when nobody
/// names one. a person who cannot hear anybody should be able to find out why with one
/// command instead of guessing at their machine.
#[cfg(feature = "audio")]
fn list_devices() -> anyhow::Result<()> {
    let (inputs, outputs) = janem_discord::voice::audio::devices()?;
    println!("microphones");
    if inputs.is_empty() {
        println!("  none. a call cannot send sound without one");
    }
    for (index, name) in inputs.iter().enumerate() {
        let mark = if index == 0 { "  (default)" } else { "" };
        println!("  {}. {name}{mark}", index + 1);
    }
    println!("speakers");
    if outputs.is_empty() {
        println!("  none. a call cannot play sound without one");
    }
    for (index, name) in outputs.iter().enumerate() {
        let mark = if index == 0 { "  (default)" } else { "" };
        println!("  {}. {name}{mark}", index + 1);
    }
    println!();
    println!("a call uses the default of each. to name another, put it in the config:");
    println!("  [voice]");
    println!("  input = \"the microphone name\"");
    println!("  output = \"the speaker name\"");
    Ok(())
}

/// write, or take away, janem's own Windows Terminal profile
fn translucent(remove: bool) -> anyhow::Result<()> {
    let path = janem_tui::backdrop::profile_path()
        .ok_or_else(|| anyhow::anyhow!("this is only for Windows Terminal, on Windows. elsewhere, \
            turn on your terminal's own opacity setting: janem lets it through"))?;
    if remove {
        match std::fs::remove_file(&path) {
            Ok(()) => println!("removed. restart Windows Terminal to see it go."),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => println!("there was nothing to remove."),
            Err(err) => return Err(err.into()),
        }
        return Ok(());
    }
    let program = std::env::current_exe()?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&path, janem_tui::backdrop::profile(&program.to_string_lossy()))?;
    println!("added a see-through profile called janem: {}", path.display());
    println!("close every Windows Terminal window, open it again, and pick janem from the menu beside the tabs.");
    println!("no other profile was changed. `janem translucent --remove` takes it away.");
    Ok(())
}

/// the interface, against mock state or against discord
fn run_tui(
    theme: Theme,
    config: Config,
    config_path: Option<std::path::PathBuf>,
    theme_path: Option<PathBuf>,
    mock: bool,
) -> anyhow::Result<()> {
    let mut app = App::new(theme);
    // a newer version is asked about once, in the background: nothing on screen waits on
    // the network to be drawn, and a client that cannot ask simply says nothing
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let latest = app.latest.clone();
        handle.spawn(async move {
            if let Some(version) = janem_discord::update::latest().await
                && let Ok(mut slot) = latest.lock()
            {
                *slot = Some(version);
            }
        });
    }
    // the keys are a file, so they are read before the first frame is drawn
    app.load_keymap();
    // and the settings screen edits the same config the backend was started from
    app.config_path = config_path;
    if let Some(player) = config.ui.get("player").and_then(|value| value.as_str()).filter(|name| !name.trim().is_empty()) {
        app.player = player.to_owned();
    }
    if let Some(images) = config.ui.get("images").and_then(|value| value.as_str()) {
        app.images = images.to_owned();
    }
    app.settings = janem_tui::app::Settings {
        status: config.presence.status.clone(),
        activity: config.presence.activity.clone(),
        messages_per_channel: config.messages_per_channel,
        // which channel was last read in each server, straight out of the ui table
        last_guild: ui_text(&config, "last_guild"),
        last_channels: config
            .ui
            .get("last_channels")
            .and_then(|value| value.as_table())
            .map(|table| {
                table
                    .iter()
                    .filter_map(|(guild, channel)| {
                        Some((guild.clone(), channel.as_str()?.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        // whether a mention or a dm pops up on the desktop, from the ui table
        notifications: ui_flag(&config, "notifications", true),
        // whether the room comes out of the microphone, which is on unless it was
        // turned off
        noise_suppression: ui_flag(&config, "noise_suppression", true),
        // whether anything on screen moves
        motion: ui_flag(&config, "motion", true),
        clock24: ui_flag(&config, "clock24", false),
        one_click: ui_flag(&config, "one_click", true),
        pictures: ui_flag(&config, "pictures", true),
        typing: ui_flag(&config, "typing", true),
        // the categories folded shut last time, from the same ui table
        folded: config
            .ui
            .get("folded")
            .and_then(|value| value.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|value| Some(value.as_str()?.to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        // the folders left open last time, from the same ui table
        open_folders: config
            .ui
            .get("open-folders")
            .and_then(|value| value.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|value| Some(value.as_str()?.to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        // filled in below, once the store has been read
        accounts: Vec::new(),
        account: None,
    };

    // the widths a person set with the keyboard last time, so they do not have to set
    // them again every start
    app.channel_width.set(ui_number(&config, "channel_width", 23).clamp(12, 40));
    app.member_width.set(ui_number(&config, "member_width", 24).clamp(14, 40));
    app.rail_width.set(ui_number(&config, "rail_width", 18).clamp(8, 40));
    app.self_deaf.set(ui_flag(&config, "self_deaf", false));
    // the lists put away last time stay away, and never the conversation
    app.hidden.set((ui_number(&config, "hidden", 0) & 0b111) as u8);

    janem_tui::adapter::use_24_hours(app.settings.clock24);
    app.scenery = ui_flag(&config, "scenery", true);
    // picked in the list, a theme is written here, so it survives the run
    app.theme_path = theme_path.clone().or_else(janem_tui::theme::default_path);

    if mock {
        app.snapshot = janem_tui::app::mock_snapshot();
        app.enter_main();
        janem_tui::run(&mut app, None, |_app, _action| None)?;
        return Ok(());
    }

    // the settings screen shows the real paths, so they are set once here
    app.paths = (
        Config::default_path().map(|path| path.to_string_lossy().into_owned()),
        config.cache_path().ok().map(|path| path.to_string_lossy().into_owned()),
    );
    // where reading got to in each channel, kept beside the cache so a restart does not
    // forget it
    app.read_marks_path = config.cache_path().ok().map(|dir| dir.join("read-marks.json"));
    // and the words left in a box, kept the same way, so a restart does not lose them
    //
    // one file for whichever account is in use, which is right for one account and not yet
    // right for two: switching accounts keeps them apart in memory (`App::set_aside`) but the
    // file is written by whoever is in use when it is written. naming the file for the account
    // fixes the start of a run, and it wants doing when a second account can be tried
    app.drafts_path = config.cache_path().ok().map(|dir| dir.join("drafts.json"));
    // the call is written down beside the read marks, for a stream overlay to read
    app.voice_overlay_path = config.cache_path().ok().map(|dir| dir.join("voice-state.json"));
    app.load_read_marks();
    app.load_drafts();
    // the file picker opens where it was last used, when that folder is still there
    if let Some(folder) = ui_text(&config, "last_folder") {
        let path = std::path::PathBuf::from(folder);
        if path.is_dir() {
            app.files_at = path;
        }
    }

    let mut runtime: Option<tokio::runtime::Runtime> = None;
    let mut handle: Option<janem_discord::Handle> = None;
    let mut live: Option<janem_tui::Live> = None;

    // the accounts janem holds a session for, and the one to open with
    let mut accounts = TokenStore::Secure.accounts().unwrap_or_default();
    let mut current = accounts.first().map(|account| account.id.clone());
    // a store that will not open does not end the program: the way in is the sign-in
    // screen, and it says what went wrong rather than closing the window
    let mut could_not_read: Option<String> = None;
    let stored = match load_token(current.as_deref()) {
        Ok(token) => token,
        Err(why) => {
            could_not_read = Some(format!("could not read the saved session: {why}"));
            None
        }
    };
    match stored {
        Some(token) => {
            // a session stored before janem knew about accounts is filed under the
            // account it belongs to, so the list and the store agree from now on
            if accounts.is_empty()
                && let Some(account) = adopt_session(&token)
            {
                current = Some(account.id.clone());
                accounts.push(account);
            }
            app.set_accounts(account_rows(&accounts), current);
            // a session discord will not take is a reason to sign in again, not a
            // reason to end the program
            match start_backend(&app, &config, token) {
                Ok(started) => {
                    runtime = Some(started.0);
                    handle = Some(started.1);
                    live = Some(started.2);
                    app.enter_main();
                }
                Err(why) => {
                    app.screen = Screen::Login(SignIn::failed(format!(
                        "the saved session was not accepted: {why}"
                    )));
                }
            }
        }
        None => {
            app.set_accounts(account_rows(&accounts), current);
            app.screen = Screen::Login(match could_not_read {
                Some(why) => SignIn::failed(why),
                None => SignIn::default(),
            });
        }
    }

    loop {
        let sender = handle.clone();
        let runtime_handle = runtime.as_ref().map(|runtime| runtime.handle().clone());
        let outcome = janem_tui::run(&mut app, live.as_mut(), move |app, action| match action {
            Action::Send(text) => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let channel = app
                    .composer_channel()
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::ChannelId);
                match channel {
                    Some(channel_id) => {
                        let nonce = nonce();
                        let reply_to = app.answering(&nonce);
                        // the words are remembered against the nonce until discord
                        // answers, so a refusal can put them back in the box
                        let sent = nonce.clone();
                        app.sending_text.push((sent.clone(), channel_id.0.to_string(), text.clone()));
                        let command = Command::SendMessage {
                            nonce,
                            channel_id,
                            content: app.as_sent(&text),
                            reply_to,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => {
                                let back = app.text_refused(&sent);
                                Some(match back {
                                    janem_tui::app::Refusal::Back => format!(
                                        "could not send: {} - the message is back in the box",
                                        err.message()
                                    ),
                                    _ => format!("could not send: {}", err.message()),
                                })
                            }
                        }
                    }
                    None => Some("pick a channel first".to_owned()),
                }
            }
            Action::Invite(channel) => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match channel.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::CreateInvite {
                            nonce: nonce(),
                            channel_id: janem_discord::ChannelId(raw),
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not make an invite: {}", err.message())),
                        }
                    }
                    None => Some("that channel has no id to invite to".to_owned()),
                }
            }
            Action::SelectChannel(id) => {
                // the channel being read is remembered per server, so opening a server
                // later goes back to it
                app.remember_channel(&id);
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match id.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchHistory {
                            channel_id: janem_discord::ChannelId(raw),
                            before: None,
                            after: None,
                            limit: 50,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not load history: {}", err.message())),
                        }
                    }
                    Err(_) => None,
                }
            }
            Action::Edit { channel, message, body } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be edited".to_owned());
                };
                // the words and the message they change are remembered against the
                // nonce, so a refusal puts both back in the box
                let sent = nonce();
                app.sending_edit.push((
                    sent.clone(),
                    channel.clone(),
                    message.clone(),
                    body.clone(),
                ));
                let command = Command::EditMessage {
                    nonce: sent.clone(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    content: app.as_sent(&body),
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => {
                        let back = app.edit_refused(&sent);
                        Some(match back {
                            janem_tui::app::Refusal::Back => format!(
                                "could not save the edit: {} - the edit is back in the box",
                                err.message()
                            ),
                            _ => format!("could not save the edit: {}", err.message()),
                        })
                    }
                }
            }
            Action::Delete { channel, message } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be deleted".to_owned());
                };
                let command = Command::DeleteMessage {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not delete: {}", err.message())),
                }
            }
            Action::Playing { name } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                // discord's activity for a game is a type and a name, and nothing at all when
                // the account has nothing to say it is playing
                let command = Command::Playing(name.map(|name| {
                    serde_json::json!({ "type": 0, "name": name })
                }));
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not say what you are playing: {}", err.message())),
                }
            }
            Action::React { channel, message, emoji } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be reacted to".to_owned());
                };
                let command = Command::AddReaction {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    emoji,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not react: {}", err.message())),
                }
            }
            Action::Unreact { channel, message, emoji } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that reaction cannot be taken off".to_owned());
                };
                let command = Command::RemoveReaction {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    emoji,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not take the reaction off: {}", err.message())),
                }
            }
            Action::Ask(_) | Action::Nickname { .. } | Action::GuildPronouns { .. } | Action::Note { .. } => {
                let (Some(sender), Some(runtime)) = (sender.as_ref(), runtime_handle.as_ref()) else {
                    return Some("not connected yet".to_owned());
                };
                let number = |id: &str| id.parse::<u64>().ok();
                let command = match action {
                    Action::Ask(ask) => Some(Command::Ask { nonce: nonce(), ask }),
            Action::OwnProfile { guild } => Some(Command::OwnProfile { nonce: nonce(), guild }),
                    Action::Nickname { guild, nick } => number(&guild).map(|id| Command::Nickname {
                        nonce: nonce(),
                        guild_id: janem_discord::GuildId(id),
                        nick,
                    }),
                    Action::GuildPronouns { guild, pronouns } => number(&guild).map(|id| Command::GuildPronouns {
                        nonce: nonce(),
                        guild_id: janem_discord::GuildId(id),
                        pronouns,
                    }),
                    Action::Note { user, note } => number(&user).map(|id| Command::Note {
                        nonce: nonce(),
                        user_id: janem_discord::UserId(id),
                        note,
                    }),
                    _ => None,
                };
                command.and_then(|command| {
                    let sent = runtime.block_on(sender.send(command));
                    sent.err().map(|err| format!("could not do that: {}", err.message()))
                })
            }
            Action::Aloud { channel, content } => {
                // kept until discord has it, the way any other message is
                let nonce = nonce();
                app.sending_text.push((nonce.clone(), channel.clone(), format!("/tts {content}")));
                let sent = match (sender.as_ref(), runtime_handle.as_ref(), channel.parse::<u64>()) {
                    (Some(sender), Some(runtime), Ok(raw)) => {
                        let channel_id = janem_discord::ChannelId(raw);
                        let command = Command::Aloud { nonce: nonce.clone(), channel_id, content: app.as_sent(&content) };
                        runtime.block_on(sender.send(command)).map_err(|err| format!("could not send: {}", err.message()))
                    }
                    _ => Err("not connected yet".to_owned()),
                };
                sent.err().inspect(|_| {
                    app.text_refused(&nonce);
                })
            }
            Action::Chore(chore) => {
                let (Some(sender), Some(runtime)) = (sender.as_ref(), runtime_handle.as_ref()) else {
                    return Some("not connected yet".to_owned());
                };
                match runtime.block_on(sender.send(Command::Chore { nonce: nonce(), chore })) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not do that: {}", err.message())),
                }
            }
            Action::Typing { channel } => {
                if let (Some(sender), Some(runtime), Ok(raw)) =
                    (sender.as_ref(), runtime_handle.as_ref(), channel.parse::<u64>())
                {
                    let channel_id = janem_discord::ChannelId(raw);
                    // nothing to say if it does not go: the message is what matters
                    let _ = runtime.block_on(sender.send(Command::Typing { channel_id }));
                }
                None
            }
            Action::Camera { on } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let command = Command::Camera { on };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not change the camera: {}", err.message())),
                }
            }
            Action::SetNoiseSuppression { on } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let command = Command::NoiseSuppression { on };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not set the noise filter: {}", err.message())),
                }
            }
            Action::CreateGroupDm { users } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let mut ids = Vec::new();
                for user in &users {
                    match user.parse::<u64>() {
                        Ok(raw) => ids.push(janem_discord::UserId(raw)),
                        Err(_) => return Some("one of those people has no id".to_owned()),
                    }
                }
                let command = Command::CreateGroupDm { nonce: nonce(), users: ids };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not start that group dm: {}", err.message())),
                }
            }
            Action::FetchPostPreview { post } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(channel) = post.parse::<u64>() else {
                    return Some("that post has no id to ask about".to_owned());
                };
                let command = Command::FetchPostPreview {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel),
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not ask about that post: {}", err.message())),
                }
            }
            Action::FetchAttachment { message_id, url, filename } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(message_id) = message_id.parse::<u64>() else {
                    return Some("that message has no id to hang a file on".to_owned());
                };
                let command = Command::FetchAttachment {
                    keep: app.saving.iter().any(|(saved, _)| *saved == url),
                    nonce: nonce(),
                    message_id: janem_discord::MessageId(message_id),
                    url,
                    filename,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not fetch that file: {}", err.message())),
                }
            }
            Action::FetchSmall { url } => {
                // one that is not to be had is a letter on a tile, which says enough
                if let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref()) {
                    let _ = runtime_handle.block_on(sender.send(Command::FetchSmall { url }));
                }
                None
            }
            Action::OpenThread { id, .. } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match id.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchHistory {
                            channel_id: janem_discord::ChannelId(raw),
                            before: None,
                            after: None,
                            limit: 50,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not open that thread: {}", err.message())),
                        }
                    }
                    Err(_) => Some("that thread has no id".to_owned()),
                }
            }
            Action::FetchPins { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match channel.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchPins {
                            nonce: nonce(),
                            channel_id: janem_discord::ChannelId(raw),
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not load pins: {}", err.message())),
                        }
                    }
                    Err(_) => Some("pick a channel first".to_owned()),
                }
            }
            Action::FetchDirectMessages => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    // not connected yet: let the next frame ask again
                    app.dm_requested = false;
                    return None;
                };
                let command = Command::FetchDirectMessages { nonce: nonce() };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => {
                        app.dm_requested = false;
                        Some(format!("could not load direct messages: {}", err.message()))
                    }
                }
            }
            Action::Ack { channel, message } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::AckMessage {
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                };
                // a failed ack is not worth a notice: the badge simply stays
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::OpenUrl { url } => {
                janem_tui::outside::open(&url).err()
            }
            Action::SendAttachment { paths, content } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let channel = app
                    .composer_channel()
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::ChannelId);
                let Some(channel_id) = channel else {
                    return Some("pick a channel first".to_owned());
                };
                // the files are remembered against the nonce until discord answers, so
                // a refusal can put them back where they were
                let sent = nonce();
                let reply_to = app.answering(&sent);
                app.sending_files.push((
                    sent.clone(),
                    channel_id.0.to_string(),
                    paths.clone(),
                    content.clone(),
                ));
                let command = Command::SendAttachment {
                    nonce: sent.clone(),
                    channel_id,
                    paths,
                    content: app.as_sent(&content),
                    reply_to,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => {
                        // the send never left, so the files go straight back under the box
                        let back = app.files_refused(&sent);
                        Some(match back {
                            janem_tui::app::Refusal::Back => format!(
                                "could not send those files: {} - they are back under the box",
                                err.message()
                            ),
                            _ => format!("could not send those files: {}", err.message()),
                        })
                    }
                }
            }
            Action::FetchThreads { guild } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(guild_id) = guild.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchThreads {
                    nonce: nonce(),
                    guild_id: janem_discord::GuildId(guild_id),
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load the threads: {}", err.message())),
                }
            }
            Action::JumpToMessage { channel, message } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                // the page around the message, so the conversation it belongs to comes
                // with it: landing on a message with nothing around it is a jump into a
                // blank channel
                let command = Command::JumpToMessage {
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    limit: 50,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not jump to that message: {}", err.message())),
                }
            }
            Action::LoadOlder { channel, before } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(before_id)) = (channel.parse::<u64>(), before.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::FetchHistory {
                    channel_id: janem_discord::ChannelId(channel_id),
                    before: Some(janem_discord::MessageId(before_id)),
                    after: None,
                    limit: 50,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load older messages: {}", err.message())),
                }
            }
            Action::LoadNewer { channel, after } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(after_id)) = (channel.parse::<u64>(), after.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::FetchHistory {
                    channel_id: janem_discord::ChannelId(channel_id),
                    before: None,
                    after: Some(janem_discord::MessageId(after_id)),
                    limit: 50,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load the messages after it: {}", err.message())),
                }
            }
            Action::OpenDirectMessage { user } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match user.parse::<u64>() {
                    Ok(id) => {
                        let command = Command::OpenDirectMessage {
                            nonce: nonce(),
                            user_id: janem_discord::ids::UserId(id),
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not open that dm: {}", err.message())),
                        }
                    }
                    Err(_) => Some("that member has no id".to_owned()),
                }
            }
            Action::Search { channel, query } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::Search {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    query,
                    limit: 50,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::MutePerson { user_id, muted } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let _ = runtime_handle.block_on(sender.send(Command::MutePerson { user_id, muted }));
                None
            }
            Action::PersonVolume { user_id, louder } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let _ = runtime_handle
                    .block_on(sender.send(Command::PersonVolume { user_id, louder }));
                None
            }
            Action::WatchShare { user } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    app.watching = None;
                    return Some("not connected yet, so there is nothing to watch".to_owned());
                };
                let _ = runtime_handle.block_on(sender.send(Command::WatchShare { user }));
                None
            }
            Action::ShareScreen { on } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so there is nothing to share to".to_owned());
                };
                if app.voice.is_none() {
                    return Some("screen share needs a call: join a voice channel first".to_owned());
                }
                let _ = runtime_handle.block_on(sender.send(Command::ShareScreen { on }));
                None
            }
            Action::VotePoll { message, answer } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the vote was not sent".to_owned());
                };
                let Some(channel) = app.composer_channel() else {
                    return Some("the vote needs a channel".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::VotePoll {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    answer,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::VotePollMany { message, answers } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the votes were not sent".to_owned());
                };
                let Some(channel) = app.composer_channel() else {
                    return Some("the vote needs a channel".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                // one command for each ticked answer: discord takes a vote on one answer at a
                // time, and a poll that takes several counts them all
                for answer in answers {
                    let command = Command::VotePoll {
                        nonce: nonce(),
                        channel_id: janem_discord::ChannelId(channel_id),
                        message_id: janem_discord::MessageId(message_id),
                        answer,
                    };
                    let _ = runtime_handle.block_on(sender.send(command));
                }
                None
            }
            Action::Talking { on } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match runtime_handle.block_on(sender.send(Command::Talking { on, held: app.hold_to_talk })) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not change the microphone: {}", err.message())),
                }
            }
            Action::SignOut => {
                // the session lives in the platform's own store, and this is the only
                // thing that ever removes it. the running connection stays up until
                // janem is restarted, and the notice says so rather than pretending
                let account = app.settings.account.clone();
                match janem_discord::auth::TokenStore::Secure.clear_for(account.as_deref()) {
                    Ok(()) => {
                        // the account leaves the list with its session, so the next
                        // start does not offer an account with nothing behind it
                        if let Some(id) = account.as_deref() {
                            let _ = janem_discord::auth::TokenStore::Secure.forget_account(id);
                            app.set_accounts(
                                janem_discord::auth::TokenStore::Secure
                                    .accounts()
                                    .map(|list| account_rows(&list))
                                    .unwrap_or_default(),
                                None,
                            );
                        }
                        // the run ends here and comes back with the sign-in screen,
                        // so nobody is asked to restart anything
                        app.sign_out_now = true;
                    }
                    Err(error) => {
                        return Some(format!("could not sign out: {}", error.message()));
                    }
                }
                None
            }
            Action::JoinVoice { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so voice cannot join".to_owned());
                };
                let guild = app
                    .selected_guild()
                    .map(|row| row.id.clone())
                    .filter(|id| id != "dm")
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::GuildId);
                // leaving needs no server on screen: the call knows which one it is in. a call
                // between people is in none
                let between = channel.as_ref().is_some_and(|id| app.snapshot.calls.contains(id));
                if guild.is_none() && channel.is_some() && !between {
                    return Some("voice needs a server channel".to_owned());
                }
                let channel_id = match &channel {
                    Some(id) => match id.parse::<u64>() {
                        Ok(id) => Some(janem_discord::ChannelId(id)),
                        Err(_) => return Some("that channel cannot be joined".to_owned()),
                    },
                    None => None,
                };
                let command = Command::JoinVoice {
                    guild_id: guild,
                    channel_id,
                    // a deafened client joins with the sound already off
                    self_mute: app.deafened(),
                    self_deaf: app.deafened(),
                    ring: false,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::Deafen { on } => {
                // the flag is remembered either way; inside a call the gateway is told as
                // well, and outside one there is nothing to silence until the next join
                if app.voice.is_some()
                    && let (Some(sender), Some(runtime_handle)) =
                        (sender.as_ref(), runtime_handle.as_ref())
                {
                    let command = Command::SetDeaf { nonce: nonce(), on };
                    let _ = runtime_handle.block_on(sender.send(command));
                }
                app.notice = Some(if on { "deafened".to_owned() } else { "undeafened".to_owned() });
                None
            }
            Action::Call { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    app.voice = None;
                    return Some("not connected yet, so nobody was called".to_owned());
                };
                let command = Command::JoinVoice {
                    guild_id: None,
                    channel_id: Some(channel),
                    self_mute: app.deafened(),
                    self_deaf: app.deafened(),
                    ring: true,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::CreateForumPost { forum, title, body, tags } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the post was not sent".to_owned());
                };
                let Ok(forum_id) = forum.parse::<u64>() else {
                    return None;
                };
                // a post is the most anybody writes at once, and comes back if it is refused
                let sent = nonce();
                app.sending_post.push((sent.clone(), forum, format!("{title}\n{body}"), tags.clone()));
                let command = Command::CreateForumPost {
                    nonce: sent.clone(),
                    channel_id: janem_discord::ChannelId(forum_id),
                    title,
                    body: app.as_sent(&body),
                    tags,
                };
                if let Err(err) = runtime_handle.block_on(sender.send(command)) {
                    app.post_refused(&sent);
                    return Some(format!("could not post: {}", err.message()));
                }
                None
            }
            Action::FetchForumPosts { channel, before } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the posts are not here".to_owned());
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchForumPosts {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    before,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::FetchCommands { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchCommands {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::CompleteCommand { name, id, args, line } => {
                let (sender, runtime_handle) = (sender.as_ref()?, runtime_handle.as_ref()?);
                let channel_id = janem_discord::ChannelId(app.composer_channel()?.parse().ok()?);
                let guild = app.selected_guild().filter(|row| row.id != "dm").and_then(|row| row.id.parse().ok());
                let guild_id = guild.map(janem_discord::GuildId);
                let command = Command::CompleteCommand { channel_id, guild_id, name, id, args, line };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::RunCommand { name, id, args } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the command did not run".to_owned());
                };
                let Some(channel) = app.composer_channel() else {
                    return Some("no channel is selected".to_owned());
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return Some("this channel cannot run commands".to_owned());
                };
                let guild = app
                    .selected_guild()
                    .map(|row| row.id.clone())
                    .filter(|id| id != "dm")
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::GuildId);
                // one that wants another word is put right, not typed again
                let sent = nonce();
                app.sending_text.push((sent.clone(), channel.clone(), std::mem::take(&mut app.command_line)));
                let command = Command::RunCommand {
                    nonce: sent.clone(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    guild_id: guild,
                    name,
                    id,
                    args,
                };
                if let Err(err) = runtime_handle.block_on(sender.send(command)) {
                    app.text_refused(&sent);
                    return Some(format!("could not run it: {}", err.message()));
                }
                None
            }
            Action::PinMessage { channel, message, pinned } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) =
                    (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be pinned".to_owned());
                };
                let command = Command::PinMessage {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    pinned,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not pin that message: {}", err.message())),
                }
            }
            Action::FetchStickers { guild } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so there are no stickers".to_owned());
                };
                let guild_id = guild
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::GuildId);
                match runtime_handle.block_on(sender.send(Command::FetchStickers { guild_id })) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load stickers: {}", err.message())),
                }
            }
            Action::SendSticker { sticker } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Some(channel_id) = app
                    .reading_channel()
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::ChannelId)
                else {
                    return Some("pick a channel first".to_owned());
                };
                let command = Command::SendSticker {
                    nonce: nonce(),
                    channel_id,
                    sticker_id: sticker,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not send the sticker: {}", err.message())),
                }
            }
            Action::SearchGifs { query } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so there are no gifs".to_owned());
                };
                let command = Command::SearchGifs { nonce: nonce(), query };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::SetPresence { status, activity } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the new status waits".to_owned());
                };
                let command = Command::SetPresence { status, activity };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::AckGuild { guild } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match guild.parse::<u64>() {
                    Ok(id) => {
                        let command = Command::AckGuild {
                            nonce: nonce(),
                            guild_id: janem_discord::GuildId(id),
                        };
                        let _ = runtime_handle.block_on(sender.send(command));
                        None
                    }
                    Err(_) => None,
                }
            }
            Action::CreateThread { channel, message, name } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot start a thread".to_owned());
                };
                let command = Command::CreateThread {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    name,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not start that thread: {}", err.message())),
                }
            }
            Action::SetFolders { folders } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let folders: Vec<janem_discord::GuildFolder> = folders
                    .iter()
                    .map(|folder| janem_discord::GuildFolder {
                        id: folder.id.as_deref().and_then(|id| id.parse::<u64>().ok()),
                        name: folder.name.clone(),
                        color: folder.color,
                        guild_ids: folder.guilds.clone(),
                    })
                    .collect();
                let command = Command::SetGuildFolders { nonce: nonce(), folders };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not save the folders: {}", err.message())),
                }
            }
            Action::Play { url } => Some(janem_tui::outside::play(&app.player, &url)),
            Action::EditPronouns { pronouns } => {
                let (Some(sender), Some(runtime)) = (sender.as_ref(), runtime_handle.as_ref()) else {
                    return Some("not connected yet".to_owned());
                };
                match runtime.block_on(sender.send(Command::EditPronouns { nonce: nonce(), pronouns })) {
                    Ok(()) => Some("asked discord to change your pronouns".to_owned()),
                    Err(err) => Some(format!("could not change your pronouns: {}", err.message())),
                }
            }
            Action::EditBio { bio } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let command = Command::EditBio { nonce: nonce(), bio };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => Some("asked discord to change your bio".to_owned()),
                    Err(err) => Some(format!("could not change your bio: {}", err.message())),
                }
            }
            Action::EditAvatar { data_uri } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let command = Command::EditAvatar { nonce: nonce(), data_uri };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => Some("asked discord to change your picture".to_owned()),
                    Err(err) => Some(format!("could not change your picture: {}", err.message())),
                }
            }
            Action::EditDisplayName { name } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let command = Command::EditDisplayName { nonce: nonce(), name: name.clone() };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => Some(format!("asked discord to call you {name}")),
                    Err(err) => Some(format!("could not change your name: {}", err.message())),
                }
            }
            Action::EditThread { channel, name, archived } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return Some("that thread cannot be changed".to_owned());
                };
                let command = Command::EditThread {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    name,
                    archived,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not change that thread: {}", err.message())),
                }
            }
            Action::FetchMembers { guild, after, query } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(guild_id) = guild.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchMembers {
                    guild_id: janem_discord::GuildId(guild_id),
                    query,
                    after: after.and_then(|id| id.parse::<u64>().ok()).map(janem_discord::ids::UserId),
                    limit: 100,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load members: {}", err.message())),
                }
            }
            _ => None,
        })?;

        match outcome {
            janem_tui::Outcome::Quit => {
                // the words in the box are work somebody did, so they go down before the
                // window closes, and the backend is stopped rather than dropped: a socket
                // left for the operating system to close is not a way out
                app.keep_the_box();
                app.keep_drafts();
                leave(&mut handle, &mut runtime, &mut live);
                break;
            }
            janem_tui::Outcome::SignedIn(token) => {
                // only now is there a session to swap to: the
                // account in use has been up the whole time and goes before the new one starts
                leave(&mut handle, &mut runtime, &mut live);
                app.change_account();
                let started = open_session(&mut app, &config, token.show().to_owned())?;
                runtime = Some(started.0);
                handle = Some(started.1);
                live = Some(started.2);
            }
            janem_tui::Outcome::Refused { reason } => {
                // the token is dead, so it goes, and the sign-in screen comes up saying
                // what discord said rather than leaving the client on a dead session
                leave(&mut handle, &mut runtime, &mut live);
                let account = app.settings.account.clone();
                // a session that could not be forgotten is said out loud, because the
                // next start would try it again and be refused again with the same words
                let left_behind = TokenStore::Secure
                    .clear_for(account.as_deref())
                    .err()
                    .map(|why| why.message().to_owned());
                if let Some(id) = account.as_deref() {
                    let _ = TokenStore::Secure.forget_account(id);
                }
                let accounts = TokenStore::Secure.accounts().unwrap_or_default();
                app.change_account();
                app.set_accounts(account_rows(&accounts), None);
                app.screen = Screen::Login(SignIn::failed(match left_behind {
                    Some(why) => format!(
                        "discord refused the session ({reason}), and it could not be forgotten ({why})"
                    ),
                    None => format!("discord refused the session ({reason}), so it was forgotten"),
                }));
            }
            janem_tui::Outcome::SignOut => {
                // the session was forgotten before this, so the client goes and the
                // sign-in screen takes its place, with no restart asked for
                leave(&mut handle, &mut runtime, &mut live);
                let accounts = TokenStore::Secure.accounts().unwrap_or_default();
                app.change_account();
                app.set_accounts(account_rows(&accounts), None);
                app.screen = Screen::Login(SignIn::default());
                app.notice = Some("signed out".to_owned());
            }
            janem_tui::Outcome::Switch { account } => {
                // the account being left is closed before the other one is read, so
                // two sessions are never live at once
                leave(&mut handle, &mut runtime, &mut live);
                app.change_account();
                let accounts = TokenStore::Secure.accounts().unwrap_or_default();
                let name = accounts
                    .iter()
                    .find(|known| known.id == account)
                    .map(|known| known.name.clone())
                    .unwrap_or_else(|| "that account".to_owned());
                match load_token(Some(&account))? {
                    Some(token) => {
                        let started = start_backend(&app, &config, token)?;
                        runtime = Some(started.0);
                        handle = Some(started.1);
                        live = Some(started.2);
                        app.set_accounts(account_rows(&accounts), Some(account));
                        app.enter_main();
                        app.notice = Some(format!("signed in as {name}"));
                    }
                    None => {
                        app.set_accounts(account_rows(&accounts), None);
                        app.screen = Screen::Login(SignIn::failed(format!(
                            "the session for {name} is gone, sign in again"
                        )));
                    }
                }
            }
        }
    }

    if let Some(handle) = &handle {
        handle.shutdown();
    }
    Ok(())
}

/// one account's session, from the platform's store and nowhere else
///
/// no file, no environment variable, no argument: one place a session lives, so
/// there is one place to look when it should be gone. `None` is the session stored
/// before janem knew about accounts
fn load_token(account: Option<&str>) -> anyhow::Result<Option<String>> {
    Ok(TokenStore::Secure.load_for(account)?)
}

/// the accounts as the interface lists them, as (id, name)
fn account_rows(accounts: &[Account]) -> Vec<(String, String)> {
    accounts
        .iter()
        .map(|account| (account.id.clone(), account.name.clone()))
        .collect()
}

/// who a session belongs to, asked of discord once
///
/// a name for the list is all this is for, so a request that fails leaves the account
/// unnamed rather than stopping anything
fn who(token: &str) -> Option<Account> {
    let runtime = tokio::runtime::Runtime::new().ok()?;
    let rest = janem_discord::Rest::new(token.to_owned()).ok()?;
    let user = runtime.block_on(rest.current_user()).ok()?;
    let name = user
        .global_name
        .clone()
        .unwrap_or_else(|| user.username.clone());
    Some(Account { id: user.id.to_string(), name })
}

/// file a session under the account it belongs to, and write that account down
fn keep_session(token: &str) -> Option<Account> {
    let account = who(token)?;
    TokenStore::Secure.save_for(Some(&account.id), token).ok()?;
    TokenStore::Secure.remember(&account).ok()?;
    Some(account)
}

/// the same, for a session stored before janem knew about accounts
///
/// the plain entry is only cleared once the account's own entry is written, so a
/// failure here leaves the old session exactly where it was
fn adopt_session(token: &str) -> Option<Account> {
    let account = keep_session(token)?;
    let _ = TokenStore::Secure.clear_for(None);
    Some(account)
}

/// file a session under its account and open the client with it, whichever way in it came
fn open_session(
    app: &mut App,
    config: &Config,
    token: String,
) -> anyhow::Result<(tokio::runtime::Runtime, janem_discord::Handle, janem_tui::Live)> {
    let mut accounts = TokenStore::Secure.accounts().unwrap_or_default();
    match keep_session(&token) {
        Some(account) => {
            if !accounts.iter().any(|known| known.id == account.id) {
                accounts.push(account.clone());
            }
            app.set_accounts(account_rows(&accounts), Some(account.id));
        }
        None => {
            // discord did not name the account, which is the only thing that could fail
            // here. the session is kept and named on the next start rather than thrown away
            let _ = TokenStore::Secure.save_for(None, &token);
            app.set_accounts(account_rows(&accounts), None);
            app.notice = Some(
                "signed in, but discord did not answer, so this account is named on the next start"
                    .to_owned(),
            );
        }
    }
    let started = start_backend(app, config, token)?;
    app.enter_main();
    Ok(started)
}

/// the sign-in screen at one of its steps, for looking at. it gets there the way a person
/// would, by the same events, and nothing in it is anybody's
fn login_fixture(name: &str) -> anyhow::Result<SignIn> {
    use janem_discord::LoginEvent::*;
    use janem_discord::sign_in::{Challenge, MfaMethod, QrCode};
    let words = |text: &str| Paste(Secret::from(text));
    let sent = || {
        vec![Pick(1), words("someone@example.com"), NextField, words("not a password"), Enter]
    };
    let both = || {
        NeedsCode(Challenge {
            ticket: "made up".into(),
            instance: "made up".into(),
            methods: vec![MfaMethod::Totp, MfaMethod::Sms],
        })
    };
    // the shape of the address a phone is given, with no handshake behind it
    let code = QrCode::of(&format!("https://discord.com/ra/{}", "not-a-handshake-".repeat(3).split_at(43).0))
        .map_err(anyhow::Error::msg)?;
    let with = |mut first: Vec<janem_discord::LoginEvent>, rest: Vec<janem_discord::LoginEvent>| {
        first.extend(rest);
        first
    };
    let events = match name {
        "idle" => vec![],
        "token" => vec![Pick(2), words("not-a-token-not-a-token-not-a-token")],
        "token-checking" => vec![Pick(2), words("not-a-token-not-a-token-not-a-token"), Enter],
        "token-refused" => vec![
            Pick(2),
            words("not-a-token-not-a-token-not-a-token"),
            Enter,
            Refused("discord does not know that token. it may have been signed out since".into()),
        ],
        "password" => vec![Pick(1), words("someone@example.com"), NextField, words("not a password")],
        "password-checking" => sent(),
        "password-refused" => with(sent(), vec![Refused("discord says the email, the phone number or the password is wrong".into())]),
        "mfa" => with(sent(), vec![both()]),
        "mfa-texting" => with(sent(), vec![both(), Pick(1)]),
        "code-app" => with(sent(), vec![both(), Pick(0), words("123")]),
        "code-text" => with(sent(), vec![both(), Pick(1), CodeSent(Some("+*******00".into())), words("123")]),
        "code-refused" => with(sent(), vec![both(), Pick(0), words("123456"), Enter, Refused("discord says that code is not right, or has run out".into())]),
        "qr-fetching" => vec![Pick(0)],
        "qr" => vec![Pick(0), Qr(code)],
        "qr-expired" => vec![Pick(0), Qr(code), QrExpired { again: 1, of: 3 }],
        "qr-scanned" => vec![Pick(0), Qr(code), QrScanned("someone".into())],
        "qr-cancelled" => vec![Pick(0), Qr(code), QrCancelled],
        "saving" => vec![SignedIn("made up".into())],
        other => anyhow::bail!("there is no login state called {other}"),
    };
    let mut sign_in = SignIn::default();
    for event in events {
        sign_in.on(event);
    }
    Ok(sign_in)
}

/// the main screen in one of the states it can be in, made of the mock and nothing else
fn main_fixture(app: &mut App, name: &str) -> anyhow::Result<()> {
    use janem_tui::app::Connection;
    // the channels of the mock are a server's, so that is the server that is open
    app.guild_index = 1;
    let room = &mut app.snapshot;
    match name {
        // a server that asks questions when somebody joins, and the screen it opens with
        "questions" => {
            room.onboarding = vec![janem_discord::Prompt {
                id: "1".to_owned(),
                title: "what do you do".to_owned(),
                dropdown: false,
                required: true,
                options: vec![
                    janem_discord::PromptOption {
                        id: "10".to_owned(),
                        title: "make things".to_owned(),
                        description: None,
                        emoji: None,
                        roles: vec![],
                        channels: vec![],
                    },
                    janem_discord::PromptOption {
                        id: "11".to_owned(),
                        title: "break things".to_owned(),
                        description: Some("and put them back".to_owned()),
                        emoji: None,
                        roles: vec![],
                        channels: vec![],
                    },
                ],
            }];
            room.onboarding_owed = true;

        }
        // a server with one room in it the account may not look into: the room is in the list,
        // drawn quiet, and the mark at the end of its row says why
        "shut" => {
            if let Some(at) = room.channels.iter().position(|row| row.name == "showcase") {
                room.channels[at].closed = true;
            }
        }
        "ready" => {}
        "dms" => {
            app.guild_index = 0;
            // the conversation is quiet until half past the hour, so a frame shows the row that
            // opens the lengths saying when the quiet runs out
            let until = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_millis() as i64 + 30 * 60 * 1000)
                .unwrap_or_default();
            room.channels = room.dms.clone();
            room.channel_name = "sleepy".to_owned();
            room.channel_topic = None;
            // a dm is with the other person: the account holder is not one of its recipients,
            // and listing them here made a one-to-one conversation read as a group
            room.party = room.members.iter().filter(|member| member.name == "sleepy").cloned().collect();
            room.members.clear();
            room.member_count = 0;
            room.threads.clear();
            // the quiet lives on the app rather than on the snapshot, and the snapshot is
            // borrowed above, so it goes in once the room is finished with
            app.standings.insert(300, janem_discord::Standing { muted: true, muted_until: Some(until), ..Default::default() });
        }
        // a server somebody has just made: a channel, and nobody in it who has said anything
        "empty" => {
            room.messages.clear();
            room.typing.clear();
            room.threads.clear();
            room.inbox.clear();
            room.pins.clear();
            room.gifs.clear();
            room.stickers.clear();
            room.search_results.clear();
            room.dms.clear();
            room.channel_topic = None;
            room.members.retain(|member| member.name == "aarav");
            room.member_count = 1;
        }
        // signed in, and nothing has come yet
        "loading" => {
            app.guild_index = 0;
            *room = janem_tui::app::Snapshot { connection: Connection::Connecting, ..Default::default() };
        }
        "reconnecting" => room.connection = Connection::Reconnecting { resumable: false },
        "offline" => {
            room.connection = Connection::Offline { reason: "the network went away and has not come back".to_owned() };
        }
        // a name with nowhere to break, one that is two cells to a letter, and one that goes on
        "long" => {
            let names = [
                "a-server-with-a-name-that-goes-on-for-longer-than-anybody-would-read".to_owned(),
                "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{540d}\u{524d}".repeat(6),
                "w".repeat(90),
                "the one that everybody calls something shorter but nobody ever renamed".to_owned(),
            ];
            let of = |at: usize| names[at % names.len()].clone();
            for (at, guild) in room.guilds.iter_mut().enumerate().skip(1) {
                (guild.name, guild.mentions) = (of(at - 1), 1234);
            }
            for (at, channel) in room.channels.iter_mut().enumerate() {
                channel.name = of(at);
                channel.mentions = if channel.mentions > 0 { 1234 } else { 0 };
            }
            for (at, member) in room.members.iter_mut().enumerate() {
                (member.name, member.doing) = (of(at), of(at + 3));
                member.roles.iter_mut().for_each(|role| *role = of(at + 1));
            }
            for (at, message) in room.messages.iter_mut().enumerate() {
                message.author = of(at);
                message.body = format!("{} {} https://example.com/{}", of(at + 1), of(at + 2), "deep/".repeat(30));
                message.attachments.iter_mut().for_each(|file| *file = format!("{}.log (1.2 KB)", of(at)));
            }
            for (at, thread) in room.threads.iter_mut().enumerate() {
                (thread.name, thread.parent) = (of(at + 3), of(at));
            }
            for (at, row) in room.inbox.iter_mut().enumerate() {
                (row.author, row.guild_name, row.channel_name, row.preview) = (of(at), of(at + 1), of(at + 2), of(at + 3));
            }
            room.pins.iter_mut().chain(&mut room.search_results).for_each(|(_, said)| *said = format!("{}: {}", of(3), of(0)));
            room.typing = (0..3).map(of).collect();
            room.channel_name = of(0);
            room.channel_topic = Some(of(3));
            room.me = of(0);
        }
        // more of everything than any screen has rows for
        "busy" => {
            let grown = |count: usize, len: usize| (0..count).map(move |at| (at, at % len));
            room.guilds = grown(60, 4)
                .map(|(at, of)| {
                    let mut guild = room.guilds[of + 1].clone();
                    (guild.id, guild.name) = (format!("g{at}"), format!("{} {at}", guild.name));
                    guild
                })
                .collect();
            room.channels = grown(140, room.channels.len())
                .map(|(at, of)| {
                    let mut channel = room.channels[of].clone();
                    (channel.id, channel.name) = (format!("ch{at}"), format!("{} {at}", channel.name));
                    channel
                })
                .collect();
            let first = room.messages[0].at.unwrap_or(0);
            let earlier: Vec<_> = grown(200, 3)
                .map(|(at, of)| {
                    let mut message = room.messages[of].clone();
                    message.id = format!("old{at}");
                    message.at = Some(first - (200 - at as i64) * 240);
                    message
                })
                .collect();
            room.messages.splice(0..0, earlier);
            room.members = grown(400, room.members.len())
                .map(|(at, of)| {
                    let mut member = room.members[of].clone();
                    (member.id, member.name) = (format!("p{at}"), format!("{} {at}", member.name));
                    member
                })
                .collect();
            janem_tui::app::group_members(&mut room.members);
            room.member_count = 123_456;
            let inbox = room.inbox.clone();
            room.inbox = inbox.iter().cycle().take(60).cloned().collect();
            let threads = room.threads.clone();
            room.threads = threads.iter().cycle().take(80).cloned().collect();
        }
        other => anyhow::bail!("there is no state called {other}"),
    }
    app.enter_main();
    Ok(())
}

/// close the connection in use, and the state that belonged to it
///
/// switching or signing in again starts a fresh client, so the account being left
/// takes its guilds, its messages and its half-typed line with it
fn leave(
    handle: &mut Option<janem_discord::Handle>,
    runtime: &mut Option<tokio::runtime::Runtime>,
    live: &mut Option<janem_tui::Live>,
) {
    if let Some(handle) = handle.take() {
        handle.shutdown();
    }
    *runtime = None;
    *live = None;
}

/// start the backend and the pieces the interface reads from it
/// the settings as they are now. the ones the file had when janem was opened are what a second
/// account would be signed in with otherwise, whatever the screen says by then
fn as_set(app: &App, config: &Config) -> Config {
    let mut config = config.clone();
    config.presence.status = app.settings.status.clone();
    config.presence.activity = app.settings.activity.clone();
    config
}

/// what a client starts out not knowing: that the filter is off, and that the microphone is shut
fn first_told(app: &App) -> [Command; 2] {
    [
        Command::NoiseSuppression { on: app.settings.noise_suppression },
        Command::Talking { on: app.mic_open, held: app.hold_to_talk },
    ]
}

fn start_backend(
    app: &App,
    config: &Config,
    token: String,
) -> anyhow::Result<(
    tokio::runtime::Runtime,
    janem_discord::Handle,
    janem_tui::Live,
)> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        // it waits for the network nearly all the time, and a thread for every core is a stack
        // for every core
        .worker_threads(4)
        .enable_all()
        .build()?;
    // the client starts its tasks where it is made, and this thread is not one of the runtime's
    let inside = runtime.enter();
    let janem_discord::Client { handle, events } = Client::spawn(as_set(app, config), token)?;
    let live = janem_tui::Live::new(handle.cache().clone(), events);
    drop(inside);
    for command in first_told(app) {
        runtime.block_on(handle.send(command))?;
    }
    Ok((runtime, handle, live))
}

/// a yes or no out of the ui table, however it was written there
///
/// a person editing the file by hand writes `notifications = true`, and the settings
/// screen writes `notifications = "on"`, because that is what reads well in the file.
/// both have to mean the same thing on the next start
fn ui_flag(config: &Config, key: &str, fallback: bool) -> bool {
    match config.ui.get(key) {
        Some(value) => match (value.as_bool(), value.as_str()) {
            (Some(flag), _) => flag,
            (None, Some(text)) => !matches!(text, "off" | "no" | "false"),
            _ => fallback,
        },
        None => fallback,
    }
}

/// a string out of the ui table, when it is one
fn ui_text(config: &Config, key: &str) -> Option<String> {
    config.ui.get(key).and_then(|value| value.as_str()).map(str::to_owned)
}

/// a number out of the ui table, or the fallback when it is missing or is not one
fn ui_number(config: &Config, key: &str, fallback: u16) -> u16 {
    match config.ui.get(key) {
        Some(value) => match value.as_integer() {
            Some(number) => u16::try_from(number).unwrap_or(fallback),
            // a number written in quotes is still a number
            None => value
                .as_str()
                .and_then(|text| text.trim().parse::<u16>().ok())
                .unwrap_or(fallback),
        },
        None => fallback,
    }
}

fn overlay_kind(kind: &str) -> anyhow::Result<janem_tui::OverlayKind> {
    Ok(match kind {
        "switcher" => janem_tui::OverlayKind::Switcher,
        "leader" => janem_tui::OverlayKind::Leader,
        "themes" => janem_tui::OverlayKind::Looks,
        "theme" => janem_tui::OverlayKind::Theme,
        "actions" => janem_tui::OverlayKind::Actions,
        "pins" => janem_tui::OverlayKind::Pins,
        "links" => janem_tui::OverlayKind::Links,
        "inbox" => janem_tui::OverlayKind::Inbox,
        "search" => janem_tui::OverlayKind::Search,
        "reactions" => janem_tui::OverlayKind::Reactions,
        "profile" => janem_tui::OverlayKind::Profile,
        "settings" => janem_tui::OverlayKind::Settings,
        "keymap" => janem_tui::OverlayKind::Keymap,
    // the thread list, so a change to it can be looked at without a live session
    "threads" => janem_tui::OverlayKind::Threads,
    "choice" => janem_tui::OverlayKind::Choice,
    "prompt" => janem_tui::OverlayKind::Prompt,
    "gifs" => janem_tui::OverlayKind::Gifs,
    "stickers" => janem_tui::OverlayKind::Stickers,
    "accounts" => janem_tui::OverlayKind::Accounts,
    "colours" => janem_tui::OverlayKind::Colours,
    "people" => janem_tui::OverlayKind::People,
    "answers" => janem_tui::OverlayKind::Answers,
    "poll" => janem_tui::OverlayKind::Poll,
    "onboarding" => janem_tui::OverlayKind::Onboarding,
    "row-actions" => janem_tui::OverlayKind::RowActions,
    "files" => janem_tui::OverlayKind::Files,
    "thread-edit" => janem_tui::OverlayKind::ThreadEdit,
    "downloads" => janem_tui::OverlayKind::Downloads,
    "debug" => janem_tui::OverlayKind::Debug,
    "viewer" => janem_tui::OverlayKind::Viewer,
    "folders" => janem_tui::OverlayKind::Folders,
    "move-to-folder" => janem_tui::OverlayKind::MoveToFolder,
    "streams" => janem_tui::OverlayKind::Streams,
    "call-audio" => janem_tui::OverlayKind::CallAudio,
    // the rooms a person in a call can be moved to, drawn in the same box the row list uses
    "move-rooms" => janem_tui::OverlayKind::RowActions,
    // a thread's own row list, drawn in the same box
    "thread-rows" => janem_tui::OverlayKind::RowActions,
    // the thread form, drawn in the same box
    "thread-form" => janem_tui::OverlayKind::RowActions,
    "thread-tags" => janem_tui::OverlayKind::RowActions,
        "confirm" => janem_tui::OverlayKind::Confirm,
        // the palette is a name of its own now: anything else is a misspelling, and a dump
        // that drew the palette for a name nobody checked is a frame that proves nothing
        "palette" => janem_tui::OverlayKind::Palette,
        other => anyhow::bail!("there is no overlay called {other}"),
    })
}

fn load_theme(path: &Option<PathBuf>) -> Theme {
    // the file the theme picker writes to is the one read at the next start
    match path.clone().or_else(janem_tui::theme::default_path) {
        Some(path) => {
            let (theme, warnings) = Theme::load(&path);
            for warning in warnings {
                eprintln!("{warning}");
            }
            theme
        }
        None => Theme::default(),
    }
}

/// parse `140x40` into a size
fn parse_size(value: &str) -> anyhow::Result<(u16, u16)> {
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| anyhow::anyhow!("size must look like 140x40"))?;
    Ok((width.trim().parse()?, height.trim().parse()?))
}

/// run the backend with no interface and print what it does
async fn probe(token: Option<String>, config: Config, seconds: u64) -> anyhow::Result<()> {
    let token = match token {
        Some(token) => token,
        None => TokenStore::Secure
            .load()?
            .ok_or_else(|| anyhow::anyhow!("no session saved yet, run `janem tui` to sign in"))?,
    };
    let mut client = Client::spawn(config, token)?;
    println!("probe: connecting");

    let deadline = (seconds > 0)
        .then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(seconds));

    loop {
        let received = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, client.events.recv())
                .await
                .unwrap_or(None),
            None => client.events.recv().await,
        };

        let Some(event) = received else { break };

        match event {
            ClientEvent::Connection(state) => println!("connection: {state:?}"),
            ClientEvent::Ready { user, guilds } => {
                println!("ready as {} in {} guilds", user.username, guilds.len());
                let cache = client.handle.cache();
                if let Some(guild) = guilds.first() {
                    let channels = cache.read(|c| c.channels(guild.id).len());
                    println!("first guild: {} with {} channels", guild.name, channels);
                    let _ = client
                        .handle
                        .send(Command::FetchMembers {
                            guild_id: guild.id,
                            query: None,
                            after: None,
                            limit: 100,
                        })
                        .await;
                }
            }
            ClientEvent::MessageCreated { channel_id, message } => println!(
                "message in {channel_id} from {}: {}",
                message.author.username, message.content
            ),
            ClientEvent::Latency(duration) => println!("latency: {} ms", duration.as_millis()),
            ClientEvent::CommandFailed { nonce, error } => {
                println!("command failed ({nonce}): {} [{}]", error.message(), error.class())
            }
            ClientEvent::Error(error) => println!("error: {} [{}]", error.message(), error.class()),
            other => println!("{other:?}"),
        }
    }

    client.handle.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_opens_from_a_thread_that_is_no_runtimes() {
        // the interface's own thread, which is where every way in ends. nothing listens at
        // these addresses, so this is only about the client starting and stopping
        let folder = std::env::temp_dir().join(format!("janem-opens-{}", std::process::id()));
        let config = Config {
            gateway_url: "ws://127.0.0.1:1".to_owned(),
            api_base: "http://127.0.0.1:1".to_owned(),
            cache_dir: Some(folder.clone()),
            ..Config::default()
        };
        let app = App::new(Theme::default());
        let (runtime, handle, live) = start_backend(&app, &config, "made up".to_owned()).expect("a client");
        // and the thread is left as it was, or the first command sent from it would panic
        assert!(tokio::runtime::Handle::try_current().is_err());
        runtime.block_on(async { tokio::task::yield_now().await });
        handle.shutdown();
        drop((live, handle, runtime));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_client_starts_with_what_the_screen_says() {
        let mut app = App::new(Theme::default());
        app.settings.status = "invisible".to_owned();
        app.settings.activity = Some("away".to_owned());
        app.settings.noise_suppression = false;
        app.mic_open = false;
        // the file said something else when janem was opened
        let config = as_set(&app, &Config::default());
        assert_eq!((config.presence.status.as_str(), config.presence.activity.as_deref()), ("invisible", Some("away")));
        let told = first_told(&app);
        assert!(matches!(told, [Command::NoiseSuppression { on: false }, Command::Talking { on: false, held: false }]), "{told:?}");
    }
}
