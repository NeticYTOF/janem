//! Popups: a card over a room with the lights turned down.
//!
//! A popup opens where it came from. What acts on a message opens under that message and
//! leaves it lit; a person's card opens beside their name; everything that is a list to
//! search hangs from the same place near the top, so the line being typed in never moves
//! while the list under it gets shorter.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::{cell_width, fit, person, side, wrap};
use crate::app::{App, Overlay, OverlayItem, OverlayKind};
use crate::paint::{self, Row};
use crate::theme::{Theme, Token};

/// how dark the room gets
const DARK: f32 = 0.62;

/// whether there is a line to type in
fn typed(kind: OverlayKind) -> bool {
    matches!(
        kind,
        OverlayKind::Palette
            | OverlayKind::Switcher
            | OverlayKind::Keymap
            | OverlayKind::Prompt
            | OverlayKind::Search
            | OverlayKind::Files
            | OverlayKind::Threads
            | OverlayKind::Gifs
    )
}

/// whether the popup is about the message under the cursor
fn about_a_message(kind: OverlayKind) -> bool {
    matches!(
        kind,
        OverlayKind::Actions | OverlayKind::Reactions | OverlayKind::Confirm | OverlayKind::Links
    )
}

/// turn the lights down behind a popup, all but the message it is about
pub(super) fn dim(buf: &mut Buffer, app: &App, area: Rect) {
    let target = if app.overlay.is_some() { DARK } else { 0.0 };
    let share = app.motion.to("dark", target, 170.0);
    if share <= 0.0 {
        return;
    }
    let lit = app
        .overlay
        .as_ref()
        .filter(|overlay| about_a_message(overlay.kind))
        .and_then(|_| message_rows(app));
    let kept = lit.map(|rows| {
        let mut kept = Buffer::empty(rows);
        for y in rows.top()..rows.bottom() {
            for x in rows.left()..rows.right() {
                kept[(x, y)] = buf[(x, y)].clone();
            }
        }
        kept
    });
    paint::veil(buf, area, app.theme.color(Token::Bg), share);
    if let Some(kept) = kept {
        let rows = kept.area;
        for y in rows.top()..rows.bottom() {
            for x in rows.left()..rows.right() {
                buf[(x, y)] = kept[(x, y)].clone();
            }
        }
    }
}

/// where the message under the cursor is on screen
fn message_rows(app: &App) -> Option<Rect> {
    let (top, bottom) = app.message_rows.borrow().get(app.message_index).copied()?;
    let pane = app.regions.get().messages;
    (top <= bottom && pane.height > 0).then(|| {
        Rect { y: top, height: bottom - top + 1, ..pane }.intersection(pane)
    })
}

/// how wide a popup is
fn width(kind: OverlayKind, area: Rect) -> u16 {
    let wide = match kind {
        // a pin, a search hit and an inbox row are an author and a sentence, and the
        // rest of these are a name, what it is and a key: they all need the room
        OverlayKind::Palette
        | OverlayKind::Switcher
        | OverlayKind::Threads
        | OverlayKind::Keymap
        | OverlayKind::Settings
        | OverlayKind::Gifs
        | OverlayKind::Pins
        | OverlayKind::Search
        | OverlayKind::Files
        | OverlayKind::ThreadEdit
        | OverlayKind::Downloads
        | OverlayKind::Debug
        | OverlayKind::Folders
        | OverlayKind::MoveToFolder
        | OverlayKind::Streams
        | OverlayKind::Inbox
        | OverlayKind::Links => (area.width * 6 / 10).clamp(66, 84),
        OverlayKind::Choice
        | OverlayKind::Prompt
        | OverlayKind::Accounts
        | OverlayKind::Colours
        | OverlayKind::Theme
        | OverlayKind::People
        | OverlayKind::Leader => 58,
        OverlayKind::Stickers
        | OverlayKind::Actions
        | OverlayKind::Reactions
        | OverlayKind::Profile
        | OverlayKind::Confirm
        | OverlayKind::Viewer => 52,
    };
    wide.min(area.width.saturating_sub(4))
}

/// a menu about a message stays over the conversation the message is in
fn width_here(app: &App, kind: OverlayKind, area: Rect) -> u16 {
    let wide = width(kind, area);
    match app.regions.get().messages.width {
        pane if about_a_message(kind) && pane > 40 => wide.min(pane - 2),
        _ => wide,
    }
}

/// where a popup goes, once it is known how big it is
fn place(app: &App, kind: OverlayKind, area: Rect, wide: u16, tall: u16) -> Rect {
    let centred = area.x + (area.width - wide) / 2;
    // hung from near the top rather than centred: the list gets shorter as it is
    // filtered, and the line being typed in should not move because of it
    let hung = area.y + (area.height.saturating_sub(tall)).min(area.height / 7).max(1);
    let mut card = Rect { x: centred, y: hung, width: wide, height: tall };
    if about_a_message(kind) && let Some(rows) = message_rows(app) {
        card.x = (rows.x + 3).min(area.right().saturating_sub(wide + 1));
        card.y = if rows.bottom() + tall <= area.bottom() {
            rows.bottom()
        } else if rows.y >= area.y + tall {
            rows.y - tall
        } else {
            // too tall for either side, so it covers the end of the message and leaves
            // the name and the first words
            area.bottom().saturating_sub(tall)
        };
    }
    // a list hung over the middle of a narrow screen would sit on the server rail and
    // cut its names in half, so it keeps clear of the rail, and where that leaves only
    // a sliver on the right it sits flush against that edge instead
    if matches!(
        kind,
        OverlayKind::Switcher
            | OverlayKind::Threads
            | OverlayKind::ThreadEdit
            | OverlayKind::Downloads
        | OverlayKind::Debug
        | OverlayKind::Folders
        | OverlayKind::MoveToFolder
        | OverlayKind::Streams
    ) {
        let rail = app.regions.get().rail;
        if card.x < rail.right() {
            card.x = area.right().saturating_sub(wide + 1).max(rail.right());
        }
    }
    if kind == OverlayKind::Profile {
        let pane = app.regions.get().members;
        let row = app.member_rows.borrow().get(app.member_index).copied().flatten();
        if let (true, Some((top, _))) = (pane.width > 0, row) {
            card.x = pane.x.saturating_sub(wide + 1);
            card.y = top.saturating_sub(1).min(area.bottom().saturating_sub(tall));
        }
    }
    card
}

/// draw the popup that is open
pub(super) fn draw(buf: &mut Buffer, app: &App, overlay: &Overlay, area: Rect) {
    let theme = &app.theme;
    let kind = overlay.kind;
    let tone = theme.color(Token::Overlay);
    let items = overlay.filtered();
    let wide = width_here(app, kind, area);
    let room = wide.saturating_sub(4) as usize;
    let (rows, selected) = rows(app, overlay, &items, room);

    // an empty list says why, and a prompt has nothing but a line to type in
    let empty = if rows.is_empty() && kind != OverlayKind::Prompt {
        let said = if overlay.query.is_empty()
            || matches!(kind, OverlayKind::Gifs | OverlayKind::Stickers)
        {
            empty_line(kind)
        } else {
            format!("nothing matches {}", overlay.query)
        };
        wrap(&said, room)
    } else {
        Vec::new()
    };

    let field = typed(kind);
    // the two half rows, the title, the hint, the line to type in and a row of air under
    // it, and one above the hint
    let frame = 2 + 1 + 1 + if field { 2 } else { 1 } + 1;
    let wanted = (rows.len().max(empty.len()) as u16).max(u16::from(kind != OverlayKind::Prompt));
    let most = area.height.saturating_sub(if area.height < 30 { 2 } else { 6 });
    let tall = (wanted + frame).min(most);
    let card = place(app, kind, area, wide, tall);

    // the card is drawn whole on a sheet of its own, then as much of it as has opened is
    // laid on the screen
    let sheet = Rect { x: 0, y: 0, width: wide, height: tall };
    let mut page = Buffer::empty(sheet);
    paint::slab(&mut page, sheet, tone);
    let (left, right) = (2, wide - 2);

    let title = overlay.title.clone().unwrap_or_else(|| kind.title().to_owned());
    let list = Rect {
        x: 0,
        y: if field { 4 } else { 3 },
        width: wide,
        height: tall.saturating_sub(frame),
    };
    // a list longer than its box says where in itself it is
    let position = if rows.len() > list.height as usize {
        format!("{} of {}", overlay.selected.min(items.len().saturating_sub(1)) + 1, items.len())
    } else {
        String::new()
    };
    let end = right - cell_width(&position) as u16;
    paint::write(&mut page, end, 1, right, &[Span::styled(position, theme.style(Token::Faint))]);
    let title_room = (end - left) as usize;
    paint::write(
        &mut page,
        left,
        1,
        end,
        &[Span::styled(fit(&title, title_room), theme.bold(Token::TextStrong))],
    );

    if field {
        let line = Rect { x: left, y: 2, width: right - left, height: 1 };
        paint::tint(&mut page, line, theme.color(Token::Canvas));
        let hint = match kind {
            OverlayKind::Prompt => "type your status",
            // these two ask the server, so the line says what is being searched rather
            // than offering to filter what came back
            OverlayKind::Search => "type to search this channel",
            OverlayKind::Gifs => "type to find a gif",
            _ => "type to filter",
        };
        // what is typed last is what is being typed, so a long line shows its end
        let skip = overlay.query.chars().count().saturating_sub(line.width as usize - 4);
        let query: String = overlay.query.chars().skip(skip).collect();
        let at = paint::write(
            &mut page,
            line.x + 1,
            2,
            line.right(),
            &[Span::styled(query, theme.style(Token::TextStrong))],
        );
        page[(at, 2)].set_bg(theme.color(Token::Accent));
        if overlay.query.is_empty() {
            paint::write(
                &mut page,
                at + 1,
                2,
                line.right(),
                &[Span::styled(hint, theme.style(Token::Faint))],
            );
        }
    }

    for (at, line) in empty.iter().enumerate() {
        let y = list.y + at as u16;
        if y < list.bottom() {
            paint::write(
                &mut page,
                left,
                y,
                right,
                &[Span::styled(line.clone(), theme.style(Token::Muted))],
            );
        }
    }
    if !rows.is_empty() {
        let offset =
            paint::list(&mut page, app, "popup", list, &rows, Some(selected), true, tone);
        scrollbar(&mut page, theme, list, offset, rows.len());
    }

    let hint = overlay.hint.clone().unwrap_or_else(|| kind.hint(&app.keymap));
    let from = right.saturating_sub(cell_width(&hint) as u16).max(left);
    let mut spans = Vec::new();
    for (index, part) in hint.split("   ").enumerate() {
        if index > 0 {
            spans.push(Span::raw("   "));
        }
        spans.extend(paint::keys(theme, part));
    }
    paint::write(&mut page, from, tall - 2, right + 1, &spans);

    // open from the edge nearest what it is about, the words coming up as it does
    let open = app.motion.enter(&format!("popup:{kind:?}"), 170.0);
    paint::veil(&mut page, Rect { y: 1, height: tall - 2, ..sheet }, tone, 1.0 - open);
    let shown = ((tall as f32 * (0.35 + 0.65 * open)).round() as u16).clamp(3.min(tall), tall);
    let upward = message_rows(app)
        .is_some_and(|rows| about_a_message(kind) && card.bottom() <= rows.y);
    for row in 0..shown {
        // the bottom edge is always the last row on screen, however far open it is
        let from = if row + 1 == shown { tall - 1 } else { row };
        let y = if upward { card.bottom() - shown + row } else { card.y + row };
        for x in 0..wide {
            let mut cell = page[(x, from)].clone();
            let under = &mut buf[(card.x + x, y)];
            if cell.bg == ratatui::style::Color::Reset {
                cell.bg = under.bg;
            }
            *under = cell;
        }
    }
}

/// draw one picture across the pane, with its name above it
///
/// a picture you cannot see without leaving the client is a picture you cannot talk
/// about while you are in it, so this draws one at the size of the pane instead of
/// handing the file to whatever the operating system opens pictures with
pub(super) fn draw_picture(buf: &mut Buffer, app: &App, overlay: &Overlay, area: Rect) {
    let theme = &app.theme;
    let tone = theme.color(Token::Overlay);
    // the status line is the one row the viewer leaves alone, so the connection and the
    // clock stay readable while a picture is up
    let card = Rect { height: area.height.saturating_sub(1), ..area };
    for y in card.y..card.bottom() {
        for x in card.x..card.right() {
            let cell = &mut buf[(x, y)];
            cell.set_symbol(" ");
            cell.set_bg(tone);
        }
    }
    let title = overlay.title.clone().unwrap_or_else(|| "picture".to_owned());
    paint::write(
        buf,
        card.x + 2,
        card.y,
        card.right().saturating_sub(2),
        &[Span::styled(title, theme.bold(Token::TextStrong))],
    );
    let inner = Rect {
        x: card.x + 2,
        y: card.y + 2,
        width: card.width.saturating_sub(4),
        height: card.height.saturating_sub(4),
    };
    if inner.width < 4 || inner.height < 2 {
        return;
    }
    match app.viewing.as_deref() {
        Some(path) => match crate::media::half_blocks_or_why(
            std::path::Path::new(path),
            inner.width * (1 << app.viewer_zoom.min(2)),
            inner.height * (1 << app.viewer_zoom.min(2)),
        ) {
            Ok(rendered) => {
                // zoomed, the picture was asked for in more cells than the pane has and
                // only its middle is drawn: the same picture, seen closer
                let rendered = rendered.centre(inner.width, inner.height);
                // centred, so a picture that is not the shape of the pane sits in the
                // middle of it rather than in a corner
                let left = inner.x + inner.width.saturating_sub(rendered.width) / 2;
                let top = inner.y + inner.height.saturating_sub(rendered.height) / 2;
                for (at, line) in rendered.lines().iter().enumerate() {
                    let y = top + at as u16;
                    if y >= inner.bottom() {
                        break;
                    }
                    paint::write(buf, left, y, inner.right(), &line.spans);
                }
            }
            // a picture that did not draw says why: still downloading, gone, or a format
            // this build cannot read are three different fixes
            Err(why) => {
                paint::write(
                    buf,
                    inner.x,
                    inner.y,
                    inner.right(),
                    &[Span::styled(why, theme.style(Token::Muted))],
                );
            }
        },
        None => {}
    }
    let hint = format!("{} closes", app.keymap.keys_label(crate::keymap::Binding::Dismiss));
    let from = card.right().saturating_sub(cell_width(&hint) as u16 + 2);
    paint::write(buf, from, card.bottom() - 1, card.right(), &paint::keys(theme, &hint));
}

/// how far down a long list the window is
fn scrollbar(buf: &mut Buffer, theme: &Theme, list: Rect, offset: usize, total: usize) {
    let height = list.height as usize;
    if total <= height || height < 3 {
        return;
    }
    let thumb = (height * height / total).max(1);
    let at = offset * (height - thumb) / (total - height);
    for row in at..at + thumb {
        buf[(list.right() - 1, list.y + row as u16)]
            .set_symbol("\u{2590}")
            .set_fg(theme.color(Token::BorderFocus));
    }
}

/// whether a row's description is for the code that picks it rather than for anybody
/// looking: a message id to jump to, a url to send
fn hidden(kind: OverlayKind) -> bool {
    matches!(
        kind,
        OverlayKind::Search
            | OverlayKind::Pins
            | OverlayKind::Inbox
            | OverlayKind::Gifs
            | OverlayKind::Reactions
            // the title already says which folder these are in
            | OverlayKind::Files
    )
}

/// the rows of a popup, and which of them the cursor is on once headings are counted
fn rows(
    app: &App,
    overlay: &Overlay,
    items: &[&OverlayItem],
    room: usize,
) -> (Vec<Row<'static>>, usize) {
    let theme = &app.theme;
    let kind = overlay.kind;
    let room = room.saturating_sub(1);
    // the descriptions start in one column, so they can be read down as well as across.
    // the column comes from the whole list, not from what the filter left of it, so it
    // does not shuffle while somebody types
    let described = !hidden(kind)
        && overlay.items.iter().any(|item| item.description.as_ref().is_some_and(|d| !d.is_empty()));
    let swatch = if matches!(kind, OverlayKind::Theme | OverlayKind::Colours) { 3 } else { 0 };
    let widest =
        overlay.items.iter().map(|item| cell_width(&item.label)).max().unwrap_or(0) + swatch;
    let place = matches!(kind, OverlayKind::Switcher | OverlayKind::Threads);
    let column = if described && !place { widest.min(room * 6 / 10) } else { room };

    let mut out: Vec<Row> = Vec::new();
    let mut selected = 0;
    let mut group = String::new();
    for (index, item) in items.iter().enumerate() {
        let here = index == overlay.selected.min(items.len() - 1);
        let mut description = item.description.clone().unwrap_or_default();
        // the key list is grouped the way the file is, under a heading each
        if kind == OverlayKind::Keymap {
            let (name, rest) = match description.split_once(": ") {
                Some((name, rest)) if !name.contains(' ') => (name.to_owned(), rest.to_owned()),
                _ => ("always".to_owned(), description.clone()),
            };
            if name != group {
                if !out.is_empty() {
                    out.push(Row { inert: true, ..Row::default() });
                }
                out.push(Row {
                    left: vec![Span::styled(name.clone(), theme.bold(Token::Accent))],
                    inert: true,
                    ..Row::default()
                });
                group = name;
            }
            description = rest;
        }
        if here {
            selected = out.len();
        }

        let mut right: Vec<Span<'static>> = Vec::new();
        // a file's size is read down the right edge, like the weight it is
        let mut named = (*item).clone();
        if kind == OverlayKind::Files
            && let Some((name, size)) = item.label.rsplit_once("  ")
            && size.starts_with(|first: char| first.is_ascii_digit())
        {
            right.push(Span::styled(size.to_owned(), theme.style(Token::Muted)));
            named.label = name.to_owned();
        }
        let item = &named;
        if place && !description.is_empty() {
            let token = if description.contains("mention") {
                Token::Accent
            } else if description.contains("unread") {
                Token::TextStrong
            } else {
                Token::Faint
            };
            right.push(Span::styled(fit(&description, room / 2), theme.style(token)));
        }
        // enter picks the row under the cursor in every list there is, so only that row
        // says so. an account's key is its id, which is nobody's business
        if let Some(key) = &item.key
            && kind != OverlayKind::Accounts
            // the folder lists carry the place or the id they stand for as the key, which
            // is plumbing and not something to read on screen
            && !matches!(kind, OverlayKind::Folders | OverlayKind::MoveToFolder)
            && !(kind == OverlayKind::Profile && index == 0)
            && (key != "enter" || here)
        {
            right.push(Span::styled(key.clone(), theme.style(if here { Token::Text } else { Token::Muted })));
        }

        if !right.is_empty() {
            // in line with the margin the title and the hint keep
            right.push(Span::raw(" "));
        }
        let gap = if right.is_empty() { 0 } else { paint::width_of(&right) + 1 };
        let label_room = column.min(room.saturating_sub(gap));
        let mut left = label(app, overlay, item, index, here, label_room);
        if described && !place && !description.is_empty() {
            let used = paint::width_of(&left);
            left.push(Span::raw(" ".repeat((column + 2).saturating_sub(used).max(2))));
            let used = paint::width_of(&left);
            let token = if kind == OverlayKind::Keymap { Token::Text } else { Token::Muted };
            left.push(Span::styled(
                fit(&description, room.saturating_sub(used + gap)),
                theme.style(token),
            ));
        }
        out.push(Row {
            left,
            right,
            key: format!("{}:{index}", item.label),
            ..Row::default()
        });
    }
    (out, selected)
}

/// what a row is called, in the colour of what it is
fn label(
    app: &App,
    overlay: &Overlay,
    item: &OverlayItem,
    index: usize,
    here: bool,
    room: usize,
) -> Vec<Span<'static>> {
    let theme = &app.theme;
    let plain = if here { theme.bold(Token::TextStrong) } else { theme.style(Token::Text) };
    let words = fit(&item.label, room);
    match overlay.kind {
        // who said it in their own colour, then where, then the words
        OverlayKind::Pins | OverlayKind::Search | OverlayKind::Inbox => {
            if let Some((head, said)) = words.split_once(": ") {
                let (who, place) = match head.split_once(" in ") {
                    Some((who, place)) => (who, format!(" in {place}")),
                    None => (head, String::new()),
                };
                let color = person(app, who, None);
                return vec![
                    Span::styled(
                        who.to_owned(),
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(place, theme.style(Token::Faint)),
                    Span::raw("  "),
                    Span::styled(said.to_owned(), plain),
                ];
            }
        }
        OverlayKind::Profile if index == 0 => {
            let status = item.key.clone().unwrap_or_default();
            let (dot, token) = side::presence(theme, &status);
            let color = person(app, &item.label, None);
            return vec![
                Span::styled(format!("{dot} "), theme.style(token)),
                Span::styled(words, Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {status}"), theme.style(Token::Muted)),
            ];
        }
        // a colour is shown as well as named
        OverlayKind::Theme | OverlayKind::Colours => {
            let value = match overlay.kind {
                OverlayKind::Theme => item.description.as_deref().unwrap_or_default(),
                _ => &item.label,
            };
            let color = crate::theme::parse_color(value).unwrap_or(theme.color(Token::Border));
            return vec![
                Span::styled("\u{2588}\u{2588} ", Style::default().fg(color)),
                Span::styled(words, plain),
            ];
        }
        OverlayKind::Keymap => return vec![Span::styled(words, theme.bold(Token::TextStrong))],
        OverlayKind::Actions if item.label == "delete" => {
            return vec![Span::styled(words, theme.style(Token::Danger))];
        }
        OverlayKind::Confirm if item.label.starts_with("yes") => {
            return vec![Span::styled(words, theme.bold(Token::Danger))];
        }
        // a fact about the running client is quieter than a thing that can be changed
        OverlayKind::Settings if item.key.is_none() && !here => {
            return vec![Span::styled(words, theme.style(Token::Muted))];
        }
        _ => {}
    }
    // the part of the name that was typed, lit up
    let needle = overlay.query.to_lowercase();
    if !needle.is_empty() && typed(overlay.kind) && words.is_ascii() {
        if let Some(at) = words.to_lowercase().find(&needle) {
            let (before, rest) = words.split_at(at);
            let (hit, after) = rest.split_at(needle.len());
            return vec![
                Span::styled(before.to_owned(), plain),
                Span::styled(hit.to_owned(), theme.bold(Token::Accent)),
                Span::styled(after.to_owned(), plain),
            ];
        }
    }
    vec![Span::styled(words, plain)]
}

/// what an empty list says, so a screen with nothing in it is never a blank box
pub(super) fn empty_line(kind: OverlayKind) -> String {
    match kind {
        OverlayKind::Inbox => "nothing waiting: mentions and dms land here",
        OverlayKind::Pins => "nothing pinned in this channel",
        OverlayKind::Search => "nothing found yet, type to search this channel",
        OverlayKind::Gifs => "no gifs came back, type to search",
        OverlayKind::Stickers => "no stickers yet, they load in a moment",
        OverlayKind::Switcher => "no channels to go to yet",
        OverlayKind::Threads => "no threads here, M on a message starts one",
        OverlayKind::Downloads => "nothing fetched yet, save a file from a message",
        OverlayKind::Folders => "no folders yet: discord keeps them in your account settings",
        OverlayKind::Streams => "nobody here is sharing a screen or showing a camera",
        OverlayKind::Palette => "no commands match",
        OverlayKind::Keymap => "no keys match",
        OverlayKind::Reactions => "no emoji to react with",
        OverlayKind::Accounts => "no accounts saved, enter adds one",
        OverlayKind::Colours => "nothing to recolour yet, pick one in theme",
        OverlayKind::Theme => "no colours to change",
        OverlayKind::Leader => "no leader keys, they come from the keymap file",
        OverlayKind::Choice => "nothing to pick from",
        _ => "nothing here yet, esc closes this",
    }
    .to_owned()
}
