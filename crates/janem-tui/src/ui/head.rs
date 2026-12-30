//! The line over the four panes.
//!
//! It says what this is and which build of it, and at the far end the things worth saying
//! above everything else: that a newer version is out, and that the account is deafened.
//! The panes below title themselves, so nothing here repeats them.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use crate::app::App;
use super::text::fit;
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
    // and the call the account is in, which is the other thing worth saying above the
    // panes: the strip over the conversation says the room and how to leave it, and this
    // says one is going at all
    if let Some(call) = app.call_label() {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        right.push(Span::styled(call, theme.style(Token::Info)));
    }
    let wide = paint::width_of(&right) as u16;
    let began = paint::width_of(&left) as u16;
    // a line with no room for both would run them together, and the name is the one that
    // stays: a version that is out is worth reading only once the rest of it is
    if wide > 0 && area.width > began + wide + 4 {
        paint::write(buf, area.right().saturating_sub(wide + 1), area.y, area.right(), &right);
    }
    // and where the keys are, in the middle, in the room the two ends leave. it is the
    // first thing to go when the window is narrow, because the panes below say the same
    // thing and they say it in full
    let spare = area.width.saturating_sub(began + wide + 6);
    if spare > 8
        && let Some(place) = place(app)
    {
        let said = fit(&place, spare as usize - 2);
        let at = area.x + 1 + began + 2;
        paint::write(buf, at, area.y, area.right(), &[Span::styled(said, theme.style(Token::Faint))]);
    }
}

/// where the keys are: the server and the channel in it
///
/// the direct messages are a server with no name of its own, so there the channel is
/// what the middle says
fn place(app: &App) -> Option<String> {
    let guild = app.selected_guild()?;
    let channel = app.selected_channel()?;
    let server = guild.name.trim();
    Some(if server.is_empty() {
        channel.name.clone()
    } else {
        format!("{server} / {}", channel.name)
    })
}
