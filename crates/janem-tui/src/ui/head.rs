//! The line over the four panes.
//!
//! It says what this is and which build of it, and at the far end the things worth saying
//! above everything else: that a newer version is out, and that the account is deafened.
//! The panes below title themselves, so nothing here repeats them.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use crate::app::App;
use crate::paint;
use crate::theme::Token;

pub(super) fn draw(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    paint::fill(buf, area, theme.color(Token::Surface));
    // the name, then the build. the version is small print: it says which one this is and
    // nothing about who is signed in to it, so it goes before the marks at the far end
    let mut left = vec![Span::styled("janem", theme.bold(Token::TextStrong))];
    if area.width >= 24 {
        left.push(Span::styled(format!("  {}", env!("CARGO_PKG_VERSION")), theme.style(Token::Faint)));
    }
    paint::write(buf, area.x + 1, area.y, area.right(), &left);
    // what is out, at the far end where nothing else moves it
    let mut right: Vec<Span<'static>> = Vec::new();
    if let Some(latest) = app.newer_version() {
        right.push(Span::styled(format!("{latest} is out"), theme.style(Token::Info)));
    }
    // and what you are: a deafened account hears nothing from the call, and this says so
    // above everything else rather than only in the call it happens to be in
    if app.deafened() {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        right.push(Span::styled(format!("{} deafened", theme.icons.deafened), theme.style(Token::Warn)));
    }
    let wide = paint::width_of(&right) as u16;
    // a line with no room for both would run them together, and the name is the one that
    // stays: a version that is out is worth reading only once the rest of it is
    if wide > 0 && area.width > paint::width_of(&left) as u16 + wide + 4 {
        paint::write(buf, area.right().saturating_sub(wide + 1), area.y, area.right(), &right);
    }
}
