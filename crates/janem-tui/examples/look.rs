//! What a look looks like, without a terminal: one frame as `x y glyph fg bg` lines for a
//! program that draws pictures.
//!
//! `cargo run --release --example look -- creme 130x36 4.0 [bare|looks|menu|login]`

use janem_tui::app::{App, OverlayKind, Screen, mock_snapshot};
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
    match args.get(3).map(String::as_str) {
        Some("looks") => app.open_overlay(OverlayKind::Looks),
        Some("menu") => app.open_overlay(OverlayKind::Settings),
        Some("login") => app.screen = Screen::Login(Default::default()),
        _ => {}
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
