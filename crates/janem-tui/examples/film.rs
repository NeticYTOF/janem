//! A strip of frames from the middle of a movement, for looking at motion the way
//! `--dump-frame` looks at a screen: time is stepped by hand, so the same scene always
//! gives the same frames.
//!
//! `cargo run --example film -- <scene> [WxH] [step in ms] [frames]`
//!
//! Frames are written with their colours and separated by a form feed.

use janem_tui::app::{App, Connection, MessageRow, VoiceRow, mock_snapshot};
use janem_tui::{OverlayKind, Pane, Screen, Theme, dump_frame_ansi};

const SCENES: &str = "arrive, popup, drawer, close, walk, scroll, rail, members, notice, login, typing, page, \
    offline, lost, call, reply, edit, empty, thread, post, full, forum";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scene = args.first().map(String::as_str).unwrap_or("arrive");
    let (width, height) = args
        .get(1)
        .and_then(|size| size.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((100, 30));
    let step: f64 = args.get(2).and_then(|step| step.parse().ok()).unwrap_or(40.0);
    let frames: usize = args.get(3).and_then(|count| count.parse().ok()).unwrap_or(6);

    let mut app = App::new(Theme::default());
    app.snapshot = mock_snapshot();
    app.guild_index = 1;
    app.channel_index = 1;
    if scene != "login" {
        app.enter_main();
    }
    match scene {
        "close" => app.open_overlay(OverlayKind::Switcher),
        "scroll" => app.focus = Pane::Messages,
        _ => {}
    }
    // the screen as it was, long enough ago that everything on it has come to rest
    if scene != "login" {
        for _ in 0..3 {
            app.motion.advance(1000.0);
            let _ = dump_frame_ansi(&app, width, height);
        }
    }
    match scene {
        "arrive" => {
            let mut row: MessageRow = app.snapshot.messages[0].clone();
            app.snapshot.messages[3].pending = false;
            app.motion.advance(16.0);
            let _ = dump_frame_ansi(&app, width, height);
            row.id = "m9".into();
            row.body = "it is up. go and look at it before i find something wrong with it".into();
            row.time = "9:46 pm".into();
            row.at = app.snapshot.messages[3].at.map(|at| at + 60);
            row.reactions.clear();
            app.snapshot.messages.push(row);
            app.message_index = app.snapshot.messages.len() - 1;
        }
        "popup" => app.open_overlay(OverlayKind::Actions),
        "drawer" => app.open_overlay(OverlayKind::Palette),
        "close" => app.close_overlay(),
        "walk" => app.channel_index = 4,
        "scroll" => app.message_index = 0,
        "rail" => app.focus = Pane::Guilds,
        "members" => app.focus = Pane::Members,
        "notice" => {
            app.notice = Some("replying to agneya".into());
            app.age_notices();
        }
        "login" => app.screen = Screen::Login(janem_discord::SignIn::window(janem_discord::LoginStep::Waiting)),
        "page" => app.channel_index = 2,
        "typing" => {}
        // the rest are states rather than movements, for looking at one frame of each
        "offline" => app.snapshot.connection = Connection::Offline { reason: "the token expired".into() },
        "lost" => app.snapshot.connection = Connection::Reconnecting { resumable: false },
        "call" => {
            app.voice = Some("c6".into());
            app.voice_members = vec![
                VoiceRow::new("1".into(), "agneya".into(), false, false),
                VoiceRow::new("2".into(), "orry".into(), true, false),
            ];
        }
        "reply" => {
            app.focus = Pane::Messages;
            app.message_index = 0;
            app.reply_to = Some((app.snapshot.messages[0].id.clone(), app.snapshot.messages[0].author.clone()));
            app.editing = true;
        }
        "edit" => {
            app.focus = Pane::Messages;
            let message = app.snapshot.messages[0].clone();
            app.message_index = 0;
            app.start_edit(message.id, message.body);
        }
        "empty" => {
            app.snapshot.messages.clear();
            app.snapshot.typing.clear();
        }
        "thread" => {
            app.focus = Pane::Messages;
            app.thread_open = Some(("t1".into(), "the homelab box".into()));
            app.snapshot.thread_parent = Some(("c1".into(), "general".into()));
        }
        // a channel somebody has been talking in all day, which is what a tall window is for
        "full" => {
            let said = app.snapshot.messages.clone();
            let long = "the switch in the hall was dropping every third packet, which looked like \
                the box being down but was not, so i moved it over, watched it for an hour, and \
                wrote down which port is the bad one because i will not remember it in a month";
            app.snapshot.messages = (0..60)
                .map(|at| {
                    let mut row = said[[0, 1, 1, 0, 2][at % 5]].clone();
                    row.id = format!("f{at}");
                    row.at = said[0].at.map(|start| start + at as i64 * 400);
                    if at % 5 == 3 {
                        row.body = long.to_owned();
                    }
                    row
                })
                .collect();
            app.message_index = 59;
        }
        "forum" => {
            app.forum = Some(("c3".into(), "showcase".into()));
            app.snapshot.messages.clear();
        }
        "post" => {
            app.forum = Some(("c3".into(), "showcase".into()));
            app.snapshot.messages.clear();
            app.posting = Some("c3".into());
            app.focus = Pane::Messages;
            app.editing = true;
        }
        other => {
            eprintln!("no scene called {other}. there are: {SCENES}");
            std::process::exit(2);
        }
    }
    for frame in 0..frames {
        app.motion.advance(if frame == 0 { 1.0 } else { step });
        print!("{}\u{c}", dump_frame_ansi(&app, width, height));
    }
}
