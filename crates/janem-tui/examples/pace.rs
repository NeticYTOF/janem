//! How long a frame takes to draw, at the sizes people have, for every look.
//!
//! `cargo run --release --example pace -- [WxH]`. It prints the middle and the worst of two
//! hundred frames, and how many cells changed from one to the next, which is what the
//! terminal has to be sent.

use std::time::Instant;

use janem_tui::app::{App, mock_snapshot};
use janem_tui::{Look, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn main() {
    let only = std::env::args().nth(1);
    let sizes = [(130u16, 36u16), (240, 60), (400, 110)];
    for (width, height) in sizes {
        if only.as_ref().is_some_and(|size| *size != format!("{width}x{height}")) {
            continue;
        }
        for look in Look::ALL {
            let mut app = App::new(Theme::of(look));
            app.snapshot = mock_snapshot();
            app.enter_main();
            app.scenery = true;
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
            let mut took = Vec::new();
            let mut changed = 0;
            let mut last = None;
            for _ in 0..200 {
                app.motion.advance(1000.0 / 60.0);
                let start = Instant::now();
                let frame = terminal.draw(|frame| janem_tui::ui::draw(frame, &app)).expect("a frame");
                took.push(start.elapsed().as_secs_f64() * 1000.0);
                let now = frame.buffer.clone();
                if let Some(last) = &last {
                    changed += now.diff(last).len();
                }
                last = Some(now);
            }
            took.sort_by(f64::total_cmp);
            println!(
                "{width}x{height} {:<10} middle {:>6.2} ms  worst {:>6.2} ms  {:>5} cells a frame",
                look.name(),
                took[100],
                took[199],
                changed / 199
            );
        }
    }
}
