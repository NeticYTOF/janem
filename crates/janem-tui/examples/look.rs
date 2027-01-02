//! What a look looks like, without a terminal: one frame as `x y glyph fg bg` lines for a
//! program that draws pictures.
//!
//! `cargo run --release --example look -- creme 130x36 4.0 [bare|talk|people|looks|menu|login|Palette|..] [busy|dms]`
//!
//! `busy` is an account with fifty servers in folders and one of them open; `dms` is the same
//! account with its messages open. everybody in it is made up

use janem_tui::app::{App, ChannelRow, FolderRow, GuildRow, MemberRow, OverlayKind, Pane, Screen, mock_snapshot};
use janem_tui::{Look, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let look = Look::named(&args[0]).expect("a look");
    let (width, height) = args[1].split_once('x').expect("a size like 130x36");
    let (width, height) = (width.parse().expect("a width"), height.parse().expect("a height"));
    let start: f64 = args[2].parse().expect("a time in seconds");
    let empty = args.get(3).is_some_and(|word| word == "bare");
    let mut app = App::new(Theme::of(look));
    app.snapshot = mock_snapshot();
    app.enter_main();
    if empty {
        app.snapshot.messages.clear();
        app.snapshot.members.clear();
    }
    match args.last().map(String::as_str) {
        Some("busy") => busy(&mut app, false),
        Some("dms") => busy(&mut app, true),
        _ => {}
    }
    match args.get(3).map(String::as_str) {
        Some("talk") => app.focus = Pane::Messages,
        Some("people") => app.focus = Pane::Members,
        Some("looks") => app.open_overlay(OverlayKind::Looks),
        Some("menu") => app.open_overlay(OverlayKind::Settings),
        Some("login") => app.screen = Screen::Login(Default::default()),
        // any other popup, by the name it has in the code
        Some(name) => {
            use OverlayKind::*;
            let all = [
                Palette, Switcher, Threads, Links, Actions, Reactions, Profile, Pins, Inbox, Search, Keymap, Gifs,
                Stickers, Leader, Theme, Colours, Accounts, Choice, Prompt, Confirm, People, Files, ThreadEdit,
                Downloads, Debug, Folders, MoveToFolder, Streams, CallAudio,
            ];
            if let Some(kind) = all.into_iter().find(|kind| format!("{kind:?}") == name) {
                app.open_overlay(kind);
            }
        }
        None => {}
    }
    app.scenery = true;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
    // it runs up to the moment asked for, so everything has had time to arrive
    app.motion.advance((start * 1000.0 - 2500.0).max(0.0));
    let mut last = None;
    for _ in 0..150 {
        app.motion.advance(1000.0 / 60.0);
        last = Some(terminal.draw(|frame| janem_tui::ui::draw(frame, &app)).expect("a frame").buffer.clone());
    }
    let buffer = last.expect("at least one frame");
    let text = |color: Color, or: Color| match if color == Color::Reset { or } else { color } {
        Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
        _ => "808080".to_owned(),
    };
    for y in 0..height {
        for x in 0..width {
            let cell = &buffer[(x, y)];
            let paper = app.theme.paper();
            println!("{x} {y} {} {} {}", text(cell.fg, paper), text(cell.bg, paper), cell.symbol());
        }
    }
}

/// an account somebody has had for years: what the lists have to stay calm under
fn busy(app: &mut App, dms: bool) {
    let names = [
        "Night Shift Radio", "rust-lang community", "\u{1f33f} Fernhollow", "The Compiler Caf\u{e9}", "Study Hall 24/7",
        "Pixel Orchard", "minecraft but calm", "Linux Users of Nowhere", "\u{2728}Starfall Roleplay\u{2728}", "Keyboards & Keycaps",
        "GMTK Jam 2026", "homelab", "Ferry Terminal", "Synth Club", "Open Source Friends", "chess, badly", "Terminal Lovers",
        "class of 26", "Aquarium People", "Tiny Tools", "Blender Beginners", "Valley Farmers", "Type Foundry", "the group chat",
        "Lo-fi Lounge", "Neovim", "Trackers Anonymous", "Paper Planes", "Moss Appreciation Society", "Speedcubing",
    ];
    app.snapshot.guilds = std::iter::once(GuildRow { id: "dm".into(), name: "dms".into(), unread: 3, mentions: 0 })
        .chain(names.iter().enumerate().map(|(at, name)| GuildRow {
            id: at.to_string(),
            name: (*name).into(),
            unread: if at % 3 == 2 { 0 } else { 7 },
            mentions: [0, 0, 3, 0, 0, 0, 0, 118, 0, 0][at % 10],
        }))
        .collect();
    let folder = |id: Option<&str>, name: Option<&str>, color, inside: std::ops::Range<usize>| FolderRow {
        id: id.map(Into::into),
        name: name.map(Into::into),
        color,
        guilds: inside.map(|at| at.to_string()).collect(),
    };
    app.folders = vec![
        folder(None, None, None, 0..1),
        folder(None, None, None, 1..2),
        folder(Some("f1"), Some("games"), Some(0x57F287), 2..9),
        folder(Some("f2"), None, Some(0x5865F2), 9..13),
        folder(None, None, None, 13..14),
        folder(Some("f3"), Some("school"), Some(0xED4245), 14..18),
    ];
    app.closed_folders = vec!["f2".into(), "f3".into()];
    let row = |at: usize, name: &str| {
        let (kind, name) = name.split_at(1);
        ChannelRow { closed: false,
            id: format!("b{at}"),
            name: name.into(),
            is_category: kind == "=",
            is_voice: kind == "~",
            is_forum: kind == "?",
            is_news: false,
            is_stage: false, is_group: false,
            unread: kind == "+" || kind == "@",
            mentions: if kind == "@" { 4 } else { 0 },
            slow_mode: 0,
            around: dms.then(|| ["online", "idle", "offline", "dnd", "offline"][at % 5]),
        }
    };
    let said: &[&str] = if dms {
        &["+wren", "+Tobias Lindqvist", "@jam team", " mika", " oh no, it is pat", " Priya", " the flat", " sol", " lena.k", " Casper",
            " weekend plans, Priya, sol, mika", " noor", " Ingrid", " dev_null", " Bao", " gran", " Oskar", " june", " Theo Marchetti", " ash", " rin",
            " book club", " Femi", " yuki", " marlow", " Dov", " Sanne", " kit", " Aldo", " bramble"]
    } else {
        &["+\u{1f4e2}\u{2503}announcements", " \u{1f4dc}\u{2503}rules", "=\u{2500}\u{2500} COMMUNITY \u{2500}\u{2500}", "+\u{1f4ac}\u{2503}general", "@\u{1f3a8}\u{2503}art-and-screenshots",
            "+\u{1f602}\u{2503}memes", " \u{1f3b5}\u{2503}what-are-you-listening-to", "+\u{1f436}\u{2503}pets", "?\u{1f4a1}\u{2503}suggestions", "=\u{2500}\u{2500} HELP \u{2500}\u{2500}",
            "+beginners", " advanced-questions-only", "+tooling", " jobs", "=PROJECTS", " showcase", "+work-in-progress", " code-review", " releases",
            "=VOICE", "~Lounge", "~Study room", "~Music", "~AFK"]
    };
    app.snapshot.channels = said.iter().enumerate().map(|(at, name)| row(at, name)).collect();
    if dms {
        app.snapshot.dms = app.snapshot.channels.clone();
        app.guild_index = 0;
        app.channel_index = 1;
    } else {
        app.guild_index = 4;
        app.channel_index = 3;
    }
    let people = ["wren", "Tobias Lindqvist", "mika", "Priya", "sol", "lena.k", "Casper", "noor", "Ingrid", "dev_null", "Bao", "Oskar", "june", "ash", "rin", "yuki", "Dov", "kit"];
    let more: Vec<MemberRow> = people
        .iter()
        .enumerate()
        .map(|(at, name)| MemberRow {
            id: (at + 50).to_string(),
            roles: match at { 0..3 => vec!["Moderators".into()], 3..9 => vec!["Regulars".into()], _ => vec![] },
            joined: None,
            name: (*name).into(),
            username: (*name).into(),
            nick: None,
            avatar: None,
            status: ["online", "idle", "dnd", "online", "offline"][at % 5].into(),
            role_color: match at { 0..3 => Some((0x57, 0xf2, 0x87)), 3..9 => Some((0xeb, 0x9e, 0x45)), _ => None },
            role_position: match at { 0..3 => 9, 3..9 => 7, _ => 0 },
            bot: false,
            doing: ["", "playing Rocket League", "back soon"][at % 3].into(),
        })
        .collect();
    app.snapshot.members = more;
    app.snapshot.members.sort_by_key(|member| (member.status == "offline", -member.role_position));
    app.snapshot.member_count = 4210;
    let place = |guild: &str, server: &str, name: &str, unread, mentions| janem_tui::app::Place {
        guild: guild.into(),
        guild_name: server.into(),
        channel: format!("{guild}-{name}"),
        name: name.into(),
        voice: false,
        unread,
        mentions,
    };
    app.places = vec![
        place("dm", "", "wren", true, 1),
        place("2", "\u{1f33f} Fernhollow", "\u{1f33f}\u{2503}allotment", true, 3),
        place("7", "Linux Users of Nowhere", "support", true, 118),
        place("13", "Synth Club", "patches", false, 0),
        place("25", "Neovim", "plugins", true, 0),
    ];
    app.trail = vec![("25".into(), "25-plugins".into()), ("13".into(), "13-patches".into())];
}
