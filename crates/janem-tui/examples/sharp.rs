//! The real client loop on made up messages, with real pictures in them, to see how a terminal
//! takes pictures. Everything is read from disk and nothing is asked of anybody.
//!
//! `cargo run --release --example sharp -- <look> <auto|sixel|kitty|iterm2|blocks> <picture> <face> <emoji>`

use janem_tui::sharp::{emoji_url, face_url};
use janem_tui::{App, Look, Pane, Screen, Theme};

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let word = |at: usize| args.get(at).cloned().unwrap_or_default();
    let mut app = App::new(Theme::of(Look::named(&word(0)).unwrap_or_default()));
    app.snapshot = janem_tui::app::mock_snapshot();
    app.screen = Screen::Main;
    app.scenery = true;
    app.focus = Pane::Messages;
    app.settings.motion = true;
    app.images = word(1);
    for (at, row) in app.snapshot.messages.iter_mut().enumerate() {
        row.face = Some(format!("{}/face", at % 2 + 1));
        row.medias.clear();
        row.pending = false;
    }
    let rows = &mut app.snapshot.messages;
    rows[1].body = "<@12> nice <:fish:7> two things:\n- is orry alive <:fish:7><:fish:7>\n- does the backup run again".into();
    rows[1].names = vec![("<@12>".into(), "@agneya".into())];
    rows[2].reaction_ids = vec![Some("7".into()), None];
    rows[3].medias = vec![word(2)];
    rows[3].attachment_is_image = true;
    rows[3].attachment_urls = vec!["https://cdn.discordapp.com/mock/sample.png".into()];
    let mut sharp = app.sharp.borrow_mut();
    for who in ["1/face", "2/face"] {
        sharp.came(face_url(who).unwrap_or_default(), Some(word(3)));
    }
    sharp.came(emoji_url("7").unwrap_or_default(), Some(word(4)));
    drop(sharp);
    app.message_index = app.snapshot.messages.len() - 1;
    janem_tui::run(&mut app, None, |_, _| None).map(|_| ())
}
