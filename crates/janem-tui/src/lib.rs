//! janem terminal interface.
//!
//! This crate draws and nothing else. It sends commands to the backend and renders
//! from backend events plus its own view state. Every screen, colour and key lives
//! here, so the whole interface can be replaced without touching the backend.
//! `docs/ui-spec.md` is the spec this crate is meant to satisfy.

#![forbid(unsafe_code)]

pub mod app;
pub mod icons;
pub mod theme;
pub mod ui;

pub use app::{App, Connection, Pane, Snapshot};
pub use theme::{Theme, Token};

/// render one frame into an offscreen buffer and return it as text.
///
/// This is how the interface is checked without a terminal: every screen is drawn
/// at a given size and the buffer is read back, so a layout bug shows up as a
/// wrong character rather than as a screenshot nobody looked at.
pub fn dump_frame(app: &App, width: u16, height: u16) -> String {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| ui::draw(frame, app))
        .expect("draw into the test backend");

    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    let mut out = String::with_capacity((area.width as usize + 1) * area.height as usize);
    for y in 0..area.height {
        let mut line = String::new();
        for x in 0..area.width {
            let cell = &buffer[(x, y)];
            let symbol = cell.symbol();
            line.push_str(if symbol.is_empty() { " " } else { symbol });
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// render one frame and return the same buffer with ansi colour escapes, so the
/// dump can be inspected for colour as well as layout
pub fn dump_frame_ansi(app: &App, width: u16, height: u16) -> String {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).expect("test backend");
    terminal
        .draw(|frame| ui::draw(frame, app))
        .expect("draw into the test backend");

    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    let mut out = String::new();
    for y in 0..area.height {
        for x in 0..area.width {
            let cell = &buffer[(x, y)];
            let style = cell.style();
            let mut codes: Vec<String> = Vec::new();
            if let Some(fg) = style.fg {
                if let ratatui::style::Color::Rgb(r, g, b) = fg {
                    codes.push(format!("38;2;{r};{g};{b}"));
                }
            }
            if let Some(bg) = style.bg {
                if let ratatui::style::Color::Rgb(r, g, b) = bg {
                    codes.push(format!("48;2;{r};{g};{b}"));
                }
            }
            if codes.is_empty() {
                out.push_str(cell.symbol());
            } else {
                out.push_str(&format!("\u{1b}[{}m{}\u{1b}[0m", codes.join(";"), cell.symbol()));
            }
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_draws_at_the_specs_smallest_size() {
        let mut app = App::new(Theme::default());
        app.snapshot = app::mock_snapshot();
        let text = dump_frame(&app, 100, 30);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 30);
        assert!(text.contains("general"), "{text}");
        assert!(text.contains("agneya"), "{text}");
        assert!(text.contains("ready"), "{text}");
    }

    #[test]
    fn a_tiny_terminal_gets_one_clear_message() {
        let app = App::new(Theme::default());
        let text = dump_frame(&app, 40, 10);
        assert!(text.contains("60x20"), "{text}");
    }
}
