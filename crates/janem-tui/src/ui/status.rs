//! The bottom line: whether janem is connected, what the call is doing, and the keys
//! that mean something right now.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::{cell_width, fit};
use crate::app::{App, Connection, Pane};
use crate::keymap::Binding;
use crate::paint;
use crate::theme::Token;

pub(super) fn draw(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    let (label, token) = connection(app);
    let ready = matches!(app.snapshot.connection, Connection::Ready);
    let pulse = if ready { 1.0 } else { 0.35 + 0.65 * app.motion.breath(1400.0, 0.0) };
    // what the left of the foot says is cut to the room there is, between words and with a
    // mark: a reason cut mid-word reads like a fault in the client rather than a long line
    let room = area.width.saturating_sub(6) as usize;
    let mut spans = vec![
        Span::styled(
            "\u{25cf} ",
            ratatui::style::Style::default().fg(paint::mix(theme.color(Token::Border), theme.color(token), pulse)),
        ),
        // while it is working the dot says so, and the words are who is signed in. how fast
        // the connection is can be looked up, and is not worth a place on every screen
        if ready && !app.snapshot.me.is_empty() {
            Span::styled(fit(&app.snapshot.me, room), theme.style(Token::Muted))
        } else {
            Span::styled(fit(&label, room), theme.style(if ready { Token::Muted } else { token }))
        },
    ];
    if app.voice.is_some() {
        call(app, &mut spans);
    }
    // the theme by name, which is also the button that changes it. a narrow line has
    // better things to say
    if area.width >= 100 && app.overlay.is_none() {
        let made = theme.look().recipe();
        let key = app.keymap.keys_label(Binding::NextLook);
        let name = format!("{} {}  {key}", made.mark, made.name);
        let from = area.x + 1 + paint::width_of(&spans) as u16 + 2;
        let mut regions = app.regions.get();
        // the button runs from where the name starts to its last cell, and a name that
        // measured nothing would end before it began
        let last = from.saturating_add((cell_width(&name) as u16).saturating_sub(1));
        regions.look_button = Some((area.y, from, last));
        app.regions.set(regions);
        spans.push(Span::raw("  "));
        spans.push(Span::styled(format!("{} {}", made.mark, made.name), theme.style(Token::Accent)));
        spans.push(Span::styled(format!("  {key}"), theme.style(Token::Faint)));
    }
    let used = paint::width_of(&spans) + 2;
    paint::write(buf, area.x + 1, area.y, area.right(), &spans);
    // a connection that comes or goes is said in a new line, not in a word that was swapped
    let told = app.motion.enter(&format!("connection:{token:?}"), 320.0);
    paint::veil(buf, Rect { width: area.width.min(used as u16), ..area }, theme.paper(), (1.0 - told) * 0.8);

    // the keys sit at the far end, where they stay put while the left side changes. a
    // hint that does not fit gives way whole keys at a time, never half a word
    let hint = hint(app);
    let mut parts: Vec<&str> = hint.split("  ").collect();
    while !parts.is_empty() {
        let said = parts.join("  ");
        let wide = cell_width(&said);
        if used + wide + 2 <= area.width as usize {
            let x = area.right() - wide as u16 - 1;
            paint::write(buf, x, area.y, area.right(), &paint::keys(theme, &said));
            break;
        }
        // the key that lists every other key is the last one to go
        let last = parts.len() - 1;
        parts.remove(if last > 0 && parts[last] == "? keys" { last - 1 } else { last });
    }
}

/// what the connection is, in words
fn connection(app: &App) -> (String, Token) {
    match &app.snapshot.connection {
        Connection::Ready => ("ready".to_owned(), Token::Ok),
        Connection::Connecting => ("connecting".to_owned(), Token::Warn),
        // the count is the difference between a blip and an outage, and it only appears
        // once it is worth reading, so a two second hiccup does not flash a number
        Connection::Reconnecting { resumable } => {
            let waited =
                app.reconnecting_since.map(|since| since.elapsed().as_secs()).unwrap_or(0);
            let mut said = if waited >= 5 {
                format!("reconnecting for {waited}s")
            } else {
                "reconnecting".to_owned()
            };
            // a reconnect that cannot resume means the events in between are gone
            if !resumable {
                said.push_str(", some events were missed");
            }
            (said, Token::Warn)
        }
        Connection::Offline { reason } if !reason.is_empty() => {
            (format!("offline: {reason}"), Token::Danger)
        }
        Connection::Offline { .. } => ("offline".to_owned(), Token::Danger),
        Connection::AuthFailed { .. } => ("auth failed".to_owned(), Token::Danger),
    }
}

/// where the call has got to, and whether the microphone is open: a shut one is silent,
/// and silence with no explanation is the worst way to find out
fn call(app: &App, spans: &mut Vec<Span<'static>>) {
    let theme = &app.theme;
    // the "voice:" prefix is the state machine's own words, and once the call is up the
    // count is the whole story
    let state = app.voice_state.strip_prefix("voice: ").unwrap_or(&app.voice_state);
    let state = state.strip_prefix("connected, ").unwrap_or(state);
    spans.push(Span::styled(format!("  {} ", theme.icons.voice_channel), theme.style(Token::Ok)));
    if !state.is_empty() && state != "not in a call" {
        spans.push(Span::styled(format!("{state}  "), theme.style(Token::Muted)));
    }
    // a build without sound says so instead of claiming a microphone it cannot use:
    // "mic open" over a call that sends nothing costs somebody a whole conversation
    spans.push(if !app.voice_sound {
        Span::styled("no sound in this build", theme.style(Token::Warn))
    } else if let Some(why) = app.hushed() {
        Span::styled(why, theme.bold(Token::Danger))
    } else if app.mic_open {
        Span::styled("mic open", theme.style(Token::Ok))
    } else {
        Span::styled("mic shut", theme.bold(Token::Danger))
    });
}

/// the keys worth naming, given where the keys are going
fn hint(app: &App) -> String {
    let key = |binding| app.keymap.keys_label(binding);
    if app.overlay.is_some() {
        // the popup names its own keys, and two sets of keys on screen is one too many
        return String::new();
    }
    match app.focus {
        Pane::Guilds if crate::run::in_closed_folder(app) => "enter opens the folder  ? keys".to_owned(),
        Pane::Guilds => format!(
            "enter its channels  {} go anywhere  {} next unread  ? keys",
            key(Binding::Switcher),
            app.keymap.first_label(Binding::NextUnread),
        ),
        // in a call the channel pane also drives the people in it
        Pane::Channels if !app.voice_members.is_empty() => format!(
            "[/] pick  m mute  +/- vol  s share  {} talk  v leave",
            key(Binding::PushToTalk),
        ),
        // a forum's keys are its own: the list is posts, and the two things a person
        // wants from it are opening one and starting one
        Pane::Channels if app.forum.is_some() => format!(
            "j/k pick a post  enter opens it  {} new post  {} tag  esc back",
            key(Binding::ThreadNew),
            key(Binding::ForumFilter),
        ),
        Pane::Channels => format!(
            "enter {}  esc servers  {} go anywhere  {} next unread  ? keys",
            match app.selected_channel() {
                Some(row) if row.is_voice => "twice joins the call",
                Some(row) if row.is_category => "fold",
                Some(row) if row.is_forum => "its posts",
                _ => "write here",
            },
            key(Binding::Switcher),
            app.keymap.first_label(Binding::NextUnread),
        ),
        // the grid is a view of the list beside it, so the hint says where the keys that
        // walk it live rather than pretending the tiles are the thing
        Pane::Messages if app.forum.is_some() && app.snapshot.messages.is_empty() && !app.editing => {
            "h goes to the list of posts  i type  ? keys".to_owned()
        }
        // while a message is being written the letters are letters, so naming what they
        // do outside the box would be naming keys that do not work
        Pane::Messages if app.editing => {
            format!(
                "enter sends  esc stops typing  {} go anywhere  alt+enter new line  @ mention  : emoji",
                key(Binding::Switcher),
            )
        }
        // what can be done to the message the cursor is on, at every width: a line this
        // short gives up whole keys from the end, so the ones people reach for come first
        Pane::Messages => format!(
            "i type  {} reply  {} react  {} more  esc channels  ? keys",
            key(Binding::MessageReply),
            key(Binding::React),
            key(Binding::Open),
        ),
        Pane::Members => "enter opens them  esc back  ? keys".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foot_line_draws_in_a_narrow_window() {
        // the foot is drawn at widths the screen gate never lets it reach: a dot and a word
        // on the left, and keys at the far end that give way a whole one at a time
        let mut app = App::new(crate::Theme::default());
        let area = Rect::new(0, 0, 20, 1);
        let mut buf = Buffer::empty(area);
        draw(&mut buf, &app, area);
        // and at six columns, where the room for the left side is nothing at all
        draw(&mut buf, &app, Rect::new(0, 0, 6, 1));
        assert_eq!(buf.area, area, "the foot is drawn inside the line it was given");
        // the theme's name is the one thing here placed by a sum of two widths, and its
        // button is the cell the mouse has to land on
        let wide = Rect::new(0, 0, 120, 1);
        let mut buf = Buffer::empty(wide);
        draw(&mut buf, &app, wide);
        let button = app.regions.get().look_button;
        let (_, from, to) = button.expect("the theme is named on a line wide enough for it");
        assert!(from < to, "the button ends before it begins: {from}..{to}");
        assert!(to < wide.width, "the button runs off the line: {from}..{to}");
    }
}
