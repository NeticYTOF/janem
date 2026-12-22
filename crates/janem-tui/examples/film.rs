//! A strip of frames from the middle of a movement, for looking at motion the way
//! `--dump-frame` looks at a screen: time is stepped by hand, so the same scene always
//! gives the same frames.
//!
//! `cargo run --example film -- <scene> [WxH] [step in ms] [frames]`
//!
//! Frames are written with their colours and separated by a form feed.

use janem_tui::app::{App, MessageRow, mock_snapshot};
use janem_tui::{OverlayKind, Pane, Screen, Theme, dump_frame_ansi};

const SCENES: &str = "arrive, popup, close, walk, scroll, rail, members, notice, login, typing, page";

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
        "close" => app.close_overlay(),
        "walk" => app.channel_index = 4,
        "scroll" => app.message_index = 0,
        "rail" => app.focus = Pane::Guilds,
        "members" => app.focus = Pane::Members,
        "notice" => {
            app.notice = Some("replying to agneya".into());
            app.age_notices();
        }
        "login" => app.screen = Screen::Login(janem_tui::LoginState::Waiting),
        "page" => app.channel_index = 2,
        "typing" => {}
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
