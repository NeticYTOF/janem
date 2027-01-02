//! Popups: a drawer that comes up out of the box, and a card beside a thing.
//!
//! Everything that is a list to look through is a drawer. It stands on the status line
//! where the composer was, and the line that filters it is the line that was the composer,
//! so whatever is being typed is typed in the same place and the list grows up out of it.
//! It leaves the index alone. The two things that are about something on screen open
//! beside it instead: what acts on a message opens under that message,
//! and a person's card opens beside their name.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::text::{fit_keys, fit_path};
use super::{cell_width, fit, person, plate, side, wrap};
use crate::app::{App, Overlay, OverlayItem, OverlayKind};
use crate::keymap::Binding;
use crate::paint::{self, Row};
use crate::theme::{Theme, Token};

/// the fields a search's words were read as, by name and value
///
/// the box takes its filters as words - `in:general`, `from:agn`, `has:image` - so the fields
/// are those words split at the colon, in the order they were typed. anything that is not one
/// of the filters is the search itself and stays on the line
fn search_fields(query: &str) -> Vec<(String, String)> {
    const FIELDS: [&str; 6] = ["in", "from", "mentions", "has", "before", "after"];
    query
        .split_whitespace()
        .filter_map(|word| {
            let (name, value) = word.split_once(':')?;
            let name = name.to_ascii_lowercase();
            let known = FIELDS.contains(&name.as_str()) && !value.is_empty();
            known.then(|| (name, value.to_owned()))
        })
        .collect()
}

/// whether the popup is about the message under the cursor
fn about_a_message(kind: OverlayKind) -> bool {
    matches!(
        kind,
        OverlayKind::Actions | OverlayKind::RowActions | OverlayKind::Answers | OverlayKind::Reactions | OverlayKind::Confirm | OverlayKind::Links
    )
}

/// where the message under the cursor is on screen
fn message_rows(app: &App) -> Option<Rect> {
    if app.regions.get().messages.width < 20 {
        return None;
    }
    let (top, bottom) = app.message_rows.borrow().get(app.message_index).copied()?;
    let pane = pane(app);
    (top <= bottom && pane.height > 0).then(|| {
        Rect { y: top, height: bottom - top + 1, ..pane }.intersection(pane)
    })
}

/// where a popup goes and whether it stands on the status line
struct Place {
    card: Rect,
    drawer: bool,
}

/// how wide a popup is, and whether it is a drawer
///
/// the drawer is as wide as the conversation. where that is narrow because the people are
/// out, it goes over them as well, since nobody is reading that list with a popup up
pub(super) fn shape(app: &App, kind: OverlayKind, area: Rect) -> (u16, bool) {
    let pane = pane(app);
    // a list opened from a form is a box over it rather than a drawer across it: the form
    // stays visible round the edges, which is where the person came from and where dismissing
    // goes back to
    // only where there is room for both: a list narrowed to nothing over a form on a narrow
    // terminal leaves stray corners of the form showing at the edges, which reads as a fault
    if app.back_to.is_some() && pane.width >= 70 {
        return (pane.width.min(46).max(30), false);
    }
    if about_a_message(kind) && message_rows(app).is_some() {
        // a pane that is hardly wider than the card is covered from side to side, or the corner
        // of the box shows past the end of it
        return (if pane.width < 54 { pane.width } else { 50 }, false);
    }
    if kind == OverlayKind::Profile && person_row(app).is_some() && pane.width >= 54 {
        return (50, false);
    }
    let wide = if pane.width < 66 { area.right() - pane.x } else { pane.width };
    (wide, true)
}

/// the parts of the settings, in the order they are read, and which one the cursor is in: a
/// dialog names its parts down one side, and the rows to the right are where they lead
fn settings_sections(overlay: &Overlay) -> Vec<(&'static str, bool)> {
    let current = overlay
        .items
        .get(overlay.selected.min(overlay.items.len().saturating_sub(1)))
        .map(|item| crate::app::settings_group(&item.label).0);
    let mut parts: Vec<(u8, &'static str)> = Vec::new();
    for item in &overlay.items {
        let (order, name) = crate::app::settings_group(&item.label);
        if !parts.iter().any(|(at, _)| *at == order) {
            parts.push((order, name));
        }
    }
    parts.sort_by_key(|(order, _)| *order);
    parts
        .into_iter()
        .map(|(order, name)| (name, Some(order) == current))
        .collect()
}

/// where the person under the cursor is on screen, when the people are
fn person_row(app: &App) -> Option<u16> {
    let row = app.member_rows.borrow().get(app.member_index).copied().flatten()?;
    (app.regions.get().members.width > 0).then_some(row.0)
}

/// what a popup is laid over: the conversation, or the whole window when that is so narrow
/// that the conversation is not on it, or is still sliding in
fn pane(app: &App) -> Rect {
    let regions = app.regions.get();
    if regions.window < 60 {
        Rect { x: 0, width: regions.window, ..regions.messages }
    } else {
        regions.messages
    }
}

/// where a popup goes, once it is known how big it is
fn place(app: &App, kind: OverlayKind, wide: u16, tall: u16, drawer: bool) -> Place {
    let regions = app.regions.get();
    let pane = pane(app);
    let mut card = Rect {
        x: pane.x,
        y: pane.bottom().saturating_sub(tall),
        width: wide,
        height: tall,
    };
    if drawer {
        return Place { card, drawer };
    }
    // a box over a form sits a little in from the edge of it, so the form shows on every side
    // rather than the two of them sharing one outline
    if app.back_to.is_some() && pane.width >= 70 {
        // centred over the form rather than pushed to one edge, so what shows of the form is
        // the same on both sides instead of one line down the edge that reads as a fault
        card.x = pane.x + pane.width.saturating_sub(wide) / 2;
        card.y = card.y.saturating_sub(1);
    }
    if kind == OverlayKind::Profile {
        card.x = regions.members.x.saturating_sub(wide);
        card.y = person_row(app).unwrap_or(card.y).saturating_sub(1).min(card.y);
    } else if app.back_to.is_none()
        && let Some(rows) = message_rows(app)
    {
        // against the edge of the pane, which is as near the words of the message as it goes
        card.x = pane.x;
        card.y = if rows.bottom() + tall <= pane.bottom() {
            rows.bottom()
        } else if rows.y >= pane.y + tall {
            rows.y - tall
        } else {
            // too tall for either side, so it covers the end of the message and leaves
            // the plate and the first words
            card.y
        };
    }
    Place { card, drawer }
}

/// a popup as it was last drawn, and where
#[derive(Debug)]
pub(crate) struct Leaving {
    page: Buffer,
    card: Rect,
    kind: OverlayKind,
    /// how much of it was open when it came: a popup that takes the place of another starts
    /// from the size of that one
    start: f32,
    /// how many rows at the end of it are there whatever has opened
    fixed: u16,
    upward: bool,
}

impl Leaving {
    /// lay as much of the popup on the screen as is open, and say where that is
    fn lay(&self, buf: &mut Buffer, open: f32) -> Rect {
        let (card, tall) = (self.card, self.card.height);
        let shown = ((tall as f32 * (self.start + (1.0 - self.start) * open)).round() as u16).clamp((self.fixed + 2).min(tall), tall);
        for row in 0..shown {
            // the last rows are there from the first frame - the edge of a card, the line to
            // type in of a drawer - and the title and the picked row come out from behind them
            let from = if row + self.fixed >= shown { tall - shown + row } else { row };
            let y = if self.upward { card.bottom() - shown + row } else { card.y + row };
            for x in 0..card.width {
                buf[(card.x + x, y)] = self.page[(x, from)].clone();
            }
        }
        Rect { y: if self.upward { card.bottom() - shown } else { card.y }, height: shown, ..card }
    }
}

/// keep a box that is not a list - the picture viewer - as a page of its own, so closing it
/// folds the way the rest do rather than cutting to the room
pub(super) fn keep(buf: &Buffer, card: Rect, kind: OverlayKind) -> Leaving {
    let mut page = Buffer::empty(Rect { x: 0, y: 0, width: card.width, height: card.height });
    for y in 0..card.height {
        for x in 0..card.width {
            page[(x, y)] = buf[(card.x + x, card.y + y)].clone();
        }
    }
    Leaving { page, card, kind, start: 0.0, fixed: 1, upward: false }
}

/// the popup that was here goes back the way it came. nothing waits for it: the keys are
/// already in the pane under it
pub(super) fn leave(buf: &mut Buffer, app: &App, area: Rect) {
    let mut last = app.leaving.borrow_mut();
    let Some(gone) = last.as_mut() else { return };
    let left = 1.0 - app.motion.enter("leaving", 130.0);
    if left <= 0.0 || !app.motion.on() || gone.card.intersection(area) != gone.card {
        *last = None;
        return;
    }
    gone.start = 0.35;
    // only what is left of it fades. what it has let go of is the room, coming back
    let rest = gone.lay(buf, left);
    paint::veil(buf, rest, app.theme.paper(), (1.0 - left) * 0.8);
}

/// draw the popup that is open
pub(super) fn draw(buf: &mut Buffer, app: &App, overlay: &Overlay, area: Rect) {
    let theme = &app.theme;
    let kind = overlay.kind;
    let tone = theme.color(Token::Overlay);
    let items = overlay.filtered();
    let (wide, drawer) = shape(app, kind, area);
    // the settings are read as parts, so a dialog names its parts down one side instead of
    // heading the rows they lead to, and the rows sit to the right of that column
    let sections =
        (kind == OverlayKind::Settings && (wide >= 52 || app.settings_parts))
            .then(|| settings_sections(overlay));
    let col = sections
        .as_ref()
        .map(|parts| parts.iter().map(|(name, _)| cell_width(name)).max().unwrap_or(0) + 3)
        .unwrap_or(0) as u16;
    let room = wide.saturating_sub(4 + col) as usize;
    let Listed { rows, owners, selected, cut, whole } =
        rows(app, overlay, &items, room.saturating_sub(1), sections.is_some());

    // an empty list says why, and a prompt has nothing but a line to type in
    let empty = if rows.is_empty() && kind != OverlayKind::Prompt {
        let said = if overlay.query.is_empty()
            || matches!(kind, OverlayKind::Gifs | OverlayKind::Stickers)
        {
            empty_line(kind, app.search_scope)
        } else {
            format!("nothing matches {}", overlay.query)
        };
        wrap(&said, room)
    } else {
        Vec::new()
    };

    let title = overlay.title.clone().unwrap_or_else(|| kind.title().to_owned());
    let most = pane(app).height.saturating_sub(1).min((area.height * 4 / 5).max(22));
    // in a very short window the list comes before the keys that work on it
    let short = most < 9;
    let hint = if short { String::new() } else { overlay.hint.clone().unwrap_or_else(|| kind.hint(&app.keymap)) };
    let hint = fit_keys(&hint, "   ", room);
    let hint_wide = cell_width(&hint);
    // the keys share the title's row when they both fit and get one of their own when not,
    // with room kept for a long list to say where in itself it is
    let counted = if rows.len() > 12 { 12 } else { 0 };
    let stacked = cell_width(&title) + hint_wide + 5 + counted > room;
    let field = overlay.typing();
    // the top edge, the title, the keys, a row of air; then the list; then either the
    // line to type in with its edges or one row to end on
    let head = if short { 2 } else { 3 + u16::from(stacked) };
    // the gif picker says what kinds of gif it can show on a row of its own above the gifs, so
    // the list under it is what the kind now under the eye holds
    let strip = (kind == OverlayKind::Gifs && !app.snapshot.gif_categories.is_empty())
        .then(|| app.snapshot.gif_categories.clone());
    // the search box's words are read as fields, and the fields are said above the line they
    // were typed on, so what "in:general from:agn" became is on screen rather than inferred
    let fields = (kind == OverlayKind::Search).then(|| search_fields(&overlay.query)).filter(|fields| !fields.is_empty());
    let head = head + u16::from(strip.is_some()) + u16::from(fields.is_some());
    let foot = if field { 3 } else { 1 };
    // when something in the list does not fit its row, the row the cursor is on is said
    // whole under the list. the room for it is there for every row or for none, so the box
    // does not change size as the cursor walks
    let said = if cut > 0 { cut as u16 + 1 } else { 0 };
    // and it is only said where that still leaves a list to walk
    let (cut, said) = if most < head + foot + said + 9 { (0, 0) } else { (cut, said) };
    // a drawer that is typed in keeps the height of the whole list while it is filtered:
    // the rows change under the eye and the box they are in does not
    let kept = if field && kind != OverlayKind::Prompt { overlay.items.len().min(overlay.shown) } else { 0 };
    let wanted = rows.len().max(empty.len()).max(kept) as u16;
    // the picker of a reaction is about a message, so it leaves most of the screen to it
    let wanted = if kind == OverlayKind::Reactions { wanted.min(10) } else { wanted };
    let tall = wanted.saturating_add(head + foot + said).min(most);
    let Place { card, drawer } = place(app, kind, wide, tall, drawer);

    // the card is drawn whole on a sheet of its own, then as much of it as has opened is
    // laid on the screen
    let sheet = Rect { x: 0, y: 0, width: wide, height: tall };
    let mut page = Buffer::empty(sheet);
    let edge = theme.color(Token::BorderFocus);
    paint::frame(&mut page, theme, sheet, edge);
    // every width here is a subtraction from the one before it, and a card narrower than
    // what the rows inside it ask for is what a small terminal gives: each step saturates, so
    // the worst a cramped box can do is draw less than it meant to
    let (left, right) = (3, wide.saturating_sub(2));

    // the strip: trending first, because an empty box is what is trending, then each kind the
    // server offered, with the one being looked at said louder than the rest
    if let Some(categories) = &strip {
        let looked_at = overlay.query.trim();
        let mut chips = Vec::new();
        let mut used = 0;
        let kinds = std::iter::once("trending").chain(categories.iter().map(String::as_str));
        for (at, name) in kinds.enumerate() {
            // a chip that does not fit is left out whole rather than cut, and the separator
            // only goes in front of one that does, so a narrow box ends on a name
            let piece = cell_width(name) + if at > 0 { 5 } else { 0 };
            if used + piece > room {
                break;
            }
            used += piece;
            if at > 0 {
                chips.push(Span::styled("  \u{b7}  ", theme.style(Token::Faint)));
            }
            let now = if at == 0 {
                looked_at.is_empty()
            } else {
                looked_at.eq_ignore_ascii_case(name)
            };
            chips.push(Span::styled(
                name.to_owned(),
                if now { theme.bold(Token::TextStrong) } else { theme.style(Token::Muted) },
            ));
        }
        paint::write(&mut page, left, head - 1, right, &chips);
    }
    if let Some(fields) = &fields {
        let mut chips = Vec::new();
        let mut used = 0;
        for (at, (name, value)) in fields.iter().enumerate() {
            let piece = cell_width(name) + cell_width(value) + 7;
            if used + piece > room {
                break;
            }
            used += piece;
            if at > 0 {
                chips.push(Span::styled("  \u{b7}  ", theme.style(Token::Faint)));
            }
            chips.push(Span::styled(format!("{name}:"), theme.bold(Token::TextStrong)));
            chips.push(Span::styled(format!(" {value}"), theme.style(Token::Muted)));
        }
        paint::write(&mut page, left, head - 1, right, &chips);
    }
    let list = Rect {
        x: 1 + col,
        y: head,
        width: wide.saturating_sub(2 + col),
        height: tall.saturating_sub(head + foot + said),
    };
    // the parts down the left, the one the cursor is in said louder than the rest, and a line
    // between them and the rows they lead to
    if let Some(parts) = &sections {
        for (at, (name, now)) in parts.iter().enumerate() {
            let y = list.y + at as u16;
            if y >= list.bottom() {
                break;
            }
            let style = if *now {
                theme.bold(Token::TextStrong)
            } else {
                theme.style(Token::Muted)
            };
            let words = [Span::styled((*name).to_owned(), style)];
            paint::write(&mut page, 2, y, col.saturating_sub(1), &words);
        }
        for y in list.top()..list.bottom() {
            page[(col.saturating_sub(1), y)].set_symbol("\u{2502}").set_fg(theme.color(Token::Faint));
        }
    }
    let keys_at = if stacked { left } else { right.saturating_sub(hint_wide as u16) };
    let mut spans = Vec::new();
    for (index, part) in hint.split("   ").enumerate() {
        if index > 0 {
            spans.push(Span::raw("   "));
        }
        spans.extend(paint::keys(theme, part));
    }
    paint::write(&mut page, keys_at, 1 + u16::from(stacked), wide, &spans);
    let end = if stacked { right } else { keys_at.saturating_sub(2) };
    // a list longer than its box says where in itself it is
    let position = if rows.len() > list.height as usize {
        format!("{} of {}", overlay.selected.min(items.len().saturating_sub(1)) + 1, items.len())
    } else {
        String::new()
    };
    let title_room = (end.saturating_sub(left) as usize).saturating_sub(cell_width(&position) + 2);
    // the files popup is named by the folder it is in, and a path is read from its end
    let named = if kind == OverlayKind::Files { fit_path(&title, title_room) } else { fit(&title, title_room) };
    let heading = [
        Span::styled(named, theme.bold(Token::TextStrong)),
        Span::styled(format!("  {position}"), theme.style(Token::Faint)),
    ];
    paint::write(&mut page, left, 1, end, &heading);

    for (at, line) in empty.iter().enumerate() {
        let y = list.y + at as u16;
        if y < list.bottom() {
            let words = [Span::styled(line.clone(), theme.style(Token::Muted))];
            paint::write(&mut page, left, y, right, &words);
        }
    }
    app.popup_area.set(card);
    app.popup_rows.borrow_mut().clear();
    if !rows.is_empty() {
        let name = format!("popup:{kind:?}");
        let offset = paint::list(&mut page, app, &name, list, &rows, Some(selected), true, tone);
        // how far down the list is goes on the frame itself, not on a second line beside it
        for y in list.top()..list.bottom() {
            if page[(list.right() - 1, y)].symbol() == paint::THUMB {
                page[(list.right() - 1, y)].set_symbol(" ");
                page[(list.right(), y)].set_symbol(paint::THUMB).set_fg(theme.color(Token::Accent));
            }
        }
        *app.popup_rows.borrow_mut() = owners
            .iter()
            .enumerate()
            .skip(offset)
            .take(list.height as usize)
            .filter_map(|(row, owner)| {
                owner.map(|index| (card.y + list.y + (row - offset) as u16, index))
            })
            .collect();
    }
    if cut > 0 {
        let lines = wrap(&whole, room);
        for (at, line) in lines.iter().take(2).enumerate() {
            // two rows is what there is, so a third line's worth ends in dots
            let line = if at == 1 && lines.len() > 2 {
                fit(&format!("{line} {}", lines[2]), room)
            } else {
                line.clone()
            };
            let words = [Span::styled(line, theme.style(Token::Muted))];
            paint::write(&mut page, left, list.bottom() + 1 + at as u16, right, &words);
        }
    }
    if field {
        typing_line(&mut page, theme, overlay, sheet, app.search_scope);
    }

    // up out of the box, or out from the edge nearest what it is about, the words coming
    // up as it does
    let open = app.motion.enter(&format!("popup:{kind:?}"), 170.0);
    let inner = Rect { x: 1, y: 1, width: wide.saturating_sub(2), height: list.bottom().saturating_sub(1) };
    paint::veil(&mut page, inner, theme.paper(), 1.0 - open);
    let fixed = if drawer { foot } else { 1 };
    let upward = drawer || message_rows(app).is_some_and(|rows| about_a_message(kind) && card.bottom() <= rows.y);
    let start = match app.leaving.take() {
        Some(last) if last.kind == kind => last.start,
        Some(last) => (f32::from(last.card.height) / f32::from(tall)).clamp(0.35, 1.0),
        None => 0.35,
    };
    let sheet = Leaving { page, card, kind, start, fixed, upward };
    sheet.lay(buf, open);
    if app.motion.on() {
        app.leaving.replace(Some(sheet));
    }
}

/// the line that is typed in: the foot of the card, edged in the colour of where the keys are
fn typing_line(
    page: &mut Buffer,
    theme: &Theme,
    overlay: &Overlay,
    card: Rect,
    scope: crate::app::SearchScope,
) {
    // the line is the last three rows of the card, and a card with fewer than three of them
    // puts it at its own top rather than three rows above it
    let area = Rect { y: card.bottom().saturating_sub(3), height: 3, ..card };
    paint::shelf(page, theme, card, area.y, theme.color(Token::Accent));
    let asked;
    let hint = match overlay.kind {
        // what is asked for is the title, so the line asks for that and not for something else
        OverlayKind::Prompt => match overlay.title.as_deref() {
            None => "type your status",
            Some(title) if title.starts_with("your ") || title.starts_with("the ") => {
                asked = format!("type {title}");
                &asked
            }
            Some(_) => "type here",
        },
        // these two ask the server, so the line says what is being searched rather than
        // offering to filter what came back
        // the box looks at one channel, the whole server, or the people, and the line says
        // which, so a box over the people does not offer to search a channel
        OverlayKind::Search => match scope {
            crate::app::SearchScope::People => "type a name",
            _ => "type to search this channel",
        },
        OverlayKind::Gifs => "type to find a gif",
        OverlayKind::Reactions => "type to find an emoji",
        _ => "type to filter",
    };
    // the words run to the last cell inside the card's edge, and a card with no width has no
    // cell to run to
    let (y, end) = (area.y + 1, area.right().saturating_sub(1));
    // a line longer than the card scrolls so the caret stays in it. it used to always show
    // the end, which drew a caret in the dropped part at the left edge with words beside it
    // that were not the ones being edited
    let room = (area.width as usize).saturating_sub(7);
    let caret = overlay.cursor();
    let chars: Vec<char> = overlay.query.chars().collect();
    let width_between = |from: usize, to: usize| -> usize {
        let piece: String = chars[from..to.min(chars.len())].iter().collect();
        cell_width(&piece)
    };
    let mut dropped = 0;
    while dropped < caret && width_between(dropped, caret + 1) > room {
        dropped += 1;
    }
    let query: String = chars[dropped..].iter().collect();
    let query = query.as_str();
    let words = theme.style(Token::Text);
    let at = paint::write(page, area.x + 3, y, end, &[Span::styled(query.to_owned(), words)]);
    // the block sits where the caret is rather than always at the end of the line, so a
    // correction in the middle of a word can be seen while it is made
    let before: String = query.chars().take(overlay.cursor().saturating_sub(dropped)).collect();
    let column = (area.x + 3 + cell_width(&before) as u16).min(end.saturating_sub(1));
    page[(column, y)].set_style(Style::default().bg(theme.color(Token::Accent)).fg(theme.paper()));
    if overlay.query.is_empty() {
        let quiet = theme.style(Token::Faint).add_modifier(Modifier::ITALIC);
        // the hint starts after the caret, which is past the end of a card too narrow to hold
        // the caret at all, so the room for it is measured from wherever writing stopped rather
        // than subtracted from the edge and hoped to be positive
        paint::write(page, at + 1, y, end, &[Span::styled(fit(hint, end.saturating_sub(at).saturating_sub(2) as usize), quiet)]);
    }
}

/// draw one picture across the pane, with its name above it
///
/// a picture you cannot see without leaving the client is a picture you cannot talk
/// about while you are in it, so this draws one at the size of the pane instead of
/// handing the file to whatever the operating system opens pictures with
pub(super) fn draw_picture(buf: &mut Buffer, app: &App, overlay: &Overlay, area: Rect) {
    let theme = &app.theme;
    // a picture is looked at on bare paper, with nothing beside it
    // the status line is the one row the viewer leaves alone, so the connection and the
    // clock stay readable while a picture is up
    let card = Rect { height: area.height.saturating_sub(1), ..area };
    for y in card.y..card.bottom() {
        for x in card.x..card.right() {
            let cell = &mut buf[(x, y)];
            cell.reset();
        }
    }
    app.popup_area.set(card);
    let files = app.viewer_files();
    let file = files.get(app.viewer_at);
    let title = overlay.title.clone().unwrap_or_else(|| "picture".to_owned());
    // which of the files this is, and how close it is being looked at, when either is a
    // question
    let mut place = Vec::new();
    if files.len() > 1 {
        place.push(format!("{} of {}", app.viewer_at + 1, files.len()));
    }
    if app.viewer_zoom > 0 {
        place.push(format!("{}x", 1 << app.viewer_zoom.min(2)));
    }
    let place = place.join("  ");
    let end = card.right().saturating_sub(2);
    // the room is the card's own width less its two edges and two cells of inset. the check
    // on the inner rect comes after this line, so the width is taken as it is rather than
    // assumed to be more than four
    let across = end.saturating_sub(card.x).saturating_sub(2);
    let title_room = (across as usize).saturating_sub(cell_width(&place) + 2);
    let heading = [
        Span::styled(fit(&title, title_room), theme.bold(Token::TextStrong)),
        Span::styled(format!("  {place}"), theme.style(Token::Faint)),
    ];
    paint::write(buf, card.x + 2, card.y, end, &heading);
    // the pane a notice is usually said in is under the picture, so it is said here
    if let Some(said) = &app.notice {
        let line = [Span::styled(
            fit(said, across as usize),
            theme.style(Token::Accent),
        )];
        paint::write(buf, card.x + 2, card.y + 1, end, &line);
    }
    let inner = Rect {
        x: card.x + 2,
        y: card.y + 2,
        width: card.width.saturating_sub(4),
        height: card.height.saturating_sub(4),
    };
    if inner.width < 4 || inner.height < 2 {
        return;
    }
    let path = match file {
        Some(file) => file.path.as_deref(),
        None => app.viewing.as_deref(),
    };
    let key = |binding| app.keymap.first_label(binding);
    let mut why = None;
    match path {
        Some(path) => {
            let mut cache = app.media.borrow_mut();
            let close = 1 << app.viewer_zoom.min(2);
            match cache.get(path, inner.width * close, inner.height * close) {
                Some(rendered) => {
                    // zoomed, the picture was asked for in more cells than the pane has and
                    // only its middle is drawn: the same picture, seen closer
                    let whole = (rendered.width, rendered.height);
                    let near = rendered.centre(inner.width, inner.height);
                    let (rendered, mark) = app.sharp.borrow_mut().middle(path, whole, near);
                    // centred, so a picture that is not the shape of the pane sits in the
                    // middle of it rather than in a corner
                    let left = inner.x + inner.width.saturating_sub(rendered.width) / 2;
                    let top = inner.y + inner.height.saturating_sub(rendered.height) / 2;
                    for (at, line) in rendered.marked(mark).iter().enumerate() {
                        paint::write(buf, left, top + at as u16, inner.right(), &line.spans);
                    }
                }
                // a picture that did not draw says why: still downloading, gone, or a
                // format this build cannot read are three different fixes
                None => {
                    why = Some(cache.why(path).unwrap_or("not drawn yet").to_owned());
                    // and a file that is on its way is looked for again on the next frame. one
                    // that is here and cannot be read will not have got better by then
                    if why.as_deref() == Some("still downloading") {
                        cache.forget(path);
                    }
                }
            }
        }
        None => {
            // only pictures are fetched to be shown, and not when they are off
            why = file.and_then(|file| file.url.as_ref()).map(|url| {
                let outside = format!("{} opens it outside", key(Binding::ViewerPlay));
                if !crate::adapter::is_picture(url) {
                    format!("janem does not play this one: {outside}")
                } else if !app.settings.pictures {
                    format!("pictures are off: {outside}")
                } else if let Some(reason) = app.failed_media.get(url) {
                    format!("it did not come: {reason}")
                } else {
                    "still downloading".to_owned()
                }
            });
        }
    }
    if let Some(why) = why {
        for (at, line) in wrap(&why, inner.width as usize).into_iter().enumerate() {
            let x = inner.x + inner.width.saturating_sub(cell_width(&line) as u16) / 2;
            let y = inner.y + inner.height / 2 + at as u16;
            paint::write(buf, x, y, inner.right(), &[Span::styled(line, theme.style(Token::Muted))]);
        }
    }
    // a picture the picture row was given is looked at before it is sent, so the line says what
    // sends it rather than what can be done with a file. the key that sends is the one kept
    // when the line is too long for the card
    let sending = app.pending_avatar.is_some();
    let mut hints = if sending {
        vec![
            format!("{} keeps the one there", key(Binding::Dismiss)),
            format!("{} sends it", key(Binding::Open)),
        ]
    } else {
        vec![
            format!("{} link", key(Binding::ViewerCopyUrl)),
            format!("{} save", key(Binding::ViewerSave)),
            format!("{} open", key(Binding::ViewerPlay)),
            format!("{}/{} zoom", key(Binding::ZoomIn), key(Binding::ZoomOut)),
            format!("{} fit", key(Binding::ZoomToggle)),
        ]
    };
    if files.len() > 1 && !sending {
        hints.insert(0, format!("{}/{} next", key(Binding::MoveDown), key(Binding::MoveUp)));
    }
    if !sending {
        hints.push(format!("{} closes", key(Binding::Dismiss)));
    }
    // whole keys give way from the middle, and the way out is the last to go
    while hints.len() > 1 && cell_width(&hints.join("  ")) + 4 > card.width as usize {
        // the second to last hint goes first, and a list with fewer than three of them has
        // no second to last to take. two that still do not fit are what the card gets: the
        // way out stays and the line is clipped, rather than the loop asking again for a
        // removal it has already decided not to make
        if hints.len() > 2 {
            hints.remove(hints.len() - 2);
        } else {
            break;
        }
    }
    let hint = hints.join("  ");
    let from = card.right().saturating_sub(cell_width(&hint) as u16 + 2);
    paint::write(buf, from, card.bottom() - 1, card.right(), &paint::keys(theme, &hint));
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

/// the rows of a popup
struct Listed {
    rows: Vec<Row<'static>>,
    /// which entry each row is, for the mouse. a heading is none
    owners: Vec<Option<usize>>,
    /// the row the cursor is on, once headings are counted
    selected: usize,
    /// how many lines the longest row that was cut needs to be said whole, two at most
    /// and none when every row fits
    cut: usize,
    /// everything the row under the cursor has to say, when its row had no room for it
    whole: String,
}

/// the columns a row's value keeps for itself before the labels give way
const VALUE_FLOOR: usize = 14;

/// lay the entries of a popup out as rows
fn rows(
    app: &App,
    overlay: &Overlay,
    items: &[&OverlayItem],
    room: usize,
    sectioned: bool,
) -> Listed {
    let theme = &app.theme;
    let kind = overlay.kind;
    // the descriptions start in one column, so they can be read down as well as across.
    // the column comes from the whole list, not from what the filter left of it, so it
    // does not shuffle while somebody types
    // the commands are under headings until something is typed, and then the best match is
    // what matters and each says what it is about
    let grouped = kind == OverlayKind::Palette && overlay.query.is_empty();
    let described = !hidden(kind)
        && overlay.items.iter().any(|item| item.description.as_ref().is_some_and(|d| !d.is_empty()));
    let swatch = match kind {
        OverlayKind::Theme | OverlayKind::Colours => 3,
        OverlayKind::Looks => 6,
        _ => 0,
    };
    let widest =
        overlay.items.iter().map(|item| cell_width(&item.label)).max().unwrap_or(0) + swatch;
    // the card's labels are the longest in any popup of its size, and one cut short reads as a
    // different field, so its labels get the room they ask for before the value does
    let widest = widest + usize::from(kind == OverlayKind::Profile) * 2;
    let place = matches!(kind, OverlayKind::Switcher | OverlayKind::Threads);
    // and the value keeps a floor of its own, so a list of long labels cannot squeeze what
    // a row has to say into a word or two
    let column = if described && !place {
        widest.min(room * 6 / 10).min(room.saturating_sub(VALUE_FLOOR).max(room / 2))
    } else {
        room
    };
    // the commands have a key at the far end of the row as well, so in a wide drawer the
    // three columns are spread over it rather than two of them huddling at the left
    let column = if kind == OverlayKind::Palette { column.max(room * 2 / 5) } else { column };

    let mut out: Vec<Row> = Vec::new();
    let mut owners = Vec::new();
    let mut selected = 0;
    let mut cut = 0;
    let mut whole_words = String::new();
    let mut group = String::new();
    for (index, item) in items.iter().enumerate() {
        // a list with nothing in it has no last row, and the two other places in this file
        // that ask the same question already say so with saturating_sub
        let here = index == overlay.selected.min(items.len().saturating_sub(1));
        let mut description = item.description.clone().unwrap_or_default();
        // a long list that is about several things says which, under a heading each
        let heading = match kind {
            OverlayKind::Keymap => {
                let (name, rest) = match description.split_once(": ") {
                    Some((name, rest)) if !name.contains(' ') => (name.to_owned(), rest.to_owned()),
                    _ => ("always".to_owned(), description.clone()),
                };
                description = rest;
                Some(name)
            }
            // a wide enough card names the parts down its side, so heading each one again over its
        // rows would say the same thing twice
        OverlayKind::Settings if !sectioned => {
            Some(crate::app::settings_group(&item.label).1.to_owned())
        }
            _ if grouped => Some(std::mem::take(&mut description)),
            OverlayKind::Switcher if overlay.query.is_empty() => {
                overlay.groups.iter().rev().find(|(at, _)| *at <= index).map(|(_, name)| (*name).to_owned())
            }
            // the leader window is runs of rows too: what works on a message, what works on
            // the channel, and so on, each said once over its own run
            OverlayKind::Leader => {
                overlay.groups.iter().rev().find(|(at, _)| *at <= index).map(|(_, name)| (*name).to_owned())
            }
            _ => None,
        };
        if let Some(name) = heading
            && name != group
        {
            if !out.is_empty() {
                out.push(Row { inert: true, ..Row::default() });
            }
            out.push(Row {
                left: vec![Span::styled(name.clone(), theme.bold(Token::Info))],
                inert: true,
                ..Row::default()
            });
            group = name;
        }
        if here {
            selected = out.len();
        }
        // a pin is a message, and a message is read wrapped rather than cut: its body takes as
        // many rows as it needs, the rows after the first indented under it, and only the first
        // is a row of the list, so the cursor lands on the pin rather than on its second line
        if kind == OverlayKind::Pins {
            let lines = wrap(&item.label, room.saturating_sub(2));
            if lines.is_empty() {
                out.push(Row { inert: true, ..Row::default() });
                owners.push(None);
            }
            for (at, line) in lines.iter().enumerate() {
                let text = if at == 0 { line.clone() } else { format!("  {line}") };
                let token = if at == 0 { Token::Text } else { Token::Muted };
                out.push(Row {
                    left: vec![Span::styled(text, theme.style(token))],
                    inert: at > 0,
                    ..Row::default()
                });
                owners.push((at == 0).then_some(index));
            }
            continue;
        }

        // a value with more to say than the column allows is said under the label instead
        let mut under: Option<(String, Token)> = None;
        // whether the value did not fit beside its label, which is what decides whether the
        // row under the list has to say it
        let mut long = false;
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
        // a field of your own card being typed into where it sits says what is in it so far,
        // with a caret where the next letter goes
        if let Some(text) = app.card_edit.as_deref()
            && kind == OverlayKind::Profile
            && app.card_field.as_deref() == Some(item.label.as_str())
        {
            // the value column is read off `description`, which was taken from the item above,
            // so both are set: the row says what has been typed and where the next letter goes
            description = format!("{text}\u{258f}");
            named.description = Some(description.clone());
        }
        let item = &named;
        // a row that shows a value rather than a hint: on your own card the rows that
        // change a field say what that field is, and that is worth a line of its own when
        // it will not fit beside the label. a row that says what a command is about keeps
        // its hint cut short beside the label, since a card two rows taller is a card that
        // hides the way out of it
        let is_value = kind == OverlayKind::Profile && item.label.starts_with("change your ");
        if place && !description.is_empty() {
            let token = if description.contains("mention") {
                Token::Accent
            } else if description.contains("unread") {
                Token::TextStrong
            } else {
                Token::Faint
            };
            // a thread's words are what the row is for, so one that does not fit beside the
            // name is said under it whole rather than cut to a line and a half
            if cell_width(&description) > room / 2 {
                under = Some((description.clone(), token));
            } else {
                right.push(Span::styled(fit(&description, room / 2), theme.style(token)));
            }
        }
        // enter picks the row under the cursor in every list there is, so only that row
        // says so. an account's key is its id, which is nobody's business
        if let Some(key) = &item.key
            && kind != OverlayKind::Accounts
            // the folder lists carry the place or the id they stand for as the key, which
            // is plumbing and not something to read on screen
            && !matches!(
                kind,
                OverlayKind::Folders
                    | OverlayKind::MoveToFolder
                    | OverlayKind::Switcher
                    | OverlayKind::Threads
                    | OverlayKind::Inbox
            )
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
        // a person's row is their plate and how they are, not a name in a column
        let whole = kind == OverlayKind::Profile && index == 0;
        let label_room = if whole { room / 2 } else { column.min(room.saturating_sub(gap)) };
        let mut left = label(app, overlay, item, index, here, label_room);
        // a row that fits has said everything already, so nothing under the list repeats it
        let short = !place && !whole && cell_width(&item.label) + swatch > label_room;
        if described && !place && !description.is_empty() {
            let used = paint::width_of(&left);
            left.push(Span::raw(" ".repeat((column + 2).saturating_sub(used).max(2))));
            // something that is on or off is a switch, and the words after it say what that means
            if kind == OverlayKind::Settings {
                let on = description.strip_prefix("on - ");
                if let Some(rest) = on.or_else(|| description.strip_prefix("off - ")) {
                    left.extend(switch(theme, on.is_some()));
                    description = rest.to_owned();
                }
            }
            let used = paint::width_of(&left);
            let token = if kind == OverlayKind::Keymap { Token::Text } else { Token::Muted };
            let room_for_it = room.saturating_sub(used + gap);
            long = cell_width(&description) > room_for_it;
            // a command's group is one word, and half of it is worse than none of it
            if long && kind == OverlayKind::Palette {
                long = false;
                description.clear();
            }
            if long && is_value {
                // the line under the label has the width of the card, not of the column
                under = Some((description.clone(), token));
            } else {
                left.push(Span::styled(fit(&description, room_for_it), theme.style(token)));
            }
        }
        // only the row the keys are on is said whole under the list, so only that row
        // decides how much room the saying takes: a list keeps no rows open for a row that
        // is not being read, which is what left a short one with blanks under it
        // a row whose value was cut beside its label still has its whole words said under
        // the list, unless the value went on a line of its own and has already said them
        let truncated = long && under.is_none();
        if (short || truncated) && here {
            let words = match (short, truncated) {
                (true, true) => format!("{}  {description}", item.label),
                (true, false) => item.label.clone(),
                _ => description.clone(),
            };
            cut = wrap(&words, room).len().min(2);
            whole_words = words;
        }
        owners.resize(out.len(), None);
        owners.push(Some(index));
        out.push(Row {
            left,
            right,
            key: format!("{}:{index}", item.label),
            // the row that takes something away is not the colour of one that does not
            fill: destroys(kind, item).then(|| theme.color(Token::Danger)),
            ..Row::default()
        });
        // a value that had more to say than its column allows says it under the label
        if let Some((said, token)) = under {
            // the words go on under the row whole, over as many lines as they take and no
            // more than three: a card four rows taller hides the way out of it. a value that
            // still has more to say ends its last line with an ellipsis rather than stopping
            // mid-sentence as if that were the end of it
            let wrapped = wrap(&said, room.saturating_sub(2));
            let more = wrapped.len() > 3;
            let last = wrapped.len().min(3);
            for (at, line) in wrapped.into_iter().take(3).enumerate() {
                let line = if more && at + 1 == last { format!("{line}\u{2026}") } else { line };
                owners.push(None);
                out.push(Row {
                    left: vec![Span::raw("  "), Span::styled(line, theme.style(token))],
                    inert: true,
                    ..Row::default()
                });
            }
        }
    }
    Listed { rows: out, owners, selected, cut, whole: whole_words }
}

/// a switch, thrown one way or the other. it says which as well, since a shape alone is a riddle
fn switch(theme: &Theme, on: bool) -> [Span<'static>; 2] {
    let nerd = theme.icons != crate::icons::Icons::unicode();
    let (shape, word, token) = match (on, nerd) {
        (true, true) => ("\u{2501}\u{25cf}", " on   ", Token::Accent),
        (false, true) => ("\u{25cb}\u{2501}", " off  ", Token::Faint),
        (true, false) => ("[x]", " on   ", Token::Accent),
        (false, false) => ("[ ]", " off  ", Token::Faint),
    };
    [Span::styled(shape, theme.bold(token)), Span::styled(word, theme.style(if on { Token::Text } else { Token::Faint }))]
}

/// whether picking a row takes something away for good
fn destroys(kind: OverlayKind, item: &OverlayItem) -> bool {
    match kind {
        OverlayKind::Actions => item.label == "delete",
        OverlayKind::RowActions => item.label.starts_with("yes, "),
        OverlayKind::Confirm => item.label.starts_with("yes"),
        _ => false,
    }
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
    // a row that would change nothing is still in the list so the option can be read, and it is
    // drawn faint whether the keys are on it or not, because it is not a thing that can be picked
    let dim = overlay.kind == OverlayKind::RowActions
        && app.dim_chores.iter().any(|(words, _)| words == &item.label);
    let plain = if dim {
        theme.style(Token::Faint)
    } else if here {
        theme.bold(Token::TextStrong)
    } else {
        theme.style(Token::Text)
    };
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
                Span::styled(
                    format!(" {} ", fit(&item.label, room.saturating_sub(2))),
                    plate(app, "", color, 0).style,
                ),
                Span::styled(format!("  {dot} "), theme.style(token)),
                Span::styled(status, theme.style(Token::Muted)),
            ];
        }
        // a person is their colour wherever they are named, and the last row is not one
        OverlayKind::People if app.snapshot.members.iter().any(|m| item.label.ends_with(&m.name)) => {
            let known = app.snapshot.members.iter().find(|m| item.label.ends_with(&m.name));
            let color = person(app, known.map(|m| m.name.as_str()).unwrap_or(&item.label), None);
            return vec![Span::styled(words, Style::default().fg(color))];
        }
        // a look shows the colours it is made of
        OverlayKind::Looks => {
            if let Some(look) = crate::looks::Look::named(&item.label) {
                let mut spans: Vec<Span<'static>> = look
                    .recipe()
                    .pigments
                    .iter()
                    .map(|pigment| {
                        let color = crate::looks::hex(*pigment);
                        Span::styled("\u{2588}", Style::default().fg(color))
                    })
                    .collect();
                spans.push(Span::raw(" "));
                spans.push(Span::styled(words, plain));
                return spans;
            }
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
        _ if destroys(overlay.kind, item) => {
            return vec![Span::styled(words, theme.bold(Token::Danger))];
        }
        // a fact about the running client is quieter than a thing that can be changed
        OverlayKind::Settings if item.key.is_none() && !here => {
            return vec![Span::styled(words, theme.style(Token::Muted))];
        }
        _ => {}
    }
    // the part of the name that was typed, lit up
    let needle = crate::plain::plain(&overlay.query);
    if !needle.is_empty() && overlay.kind.typed() && words.is_ascii() {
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
pub(super) fn empty_line(kind: OverlayKind, scope: crate::app::SearchScope) -> String {
    match kind {
        OverlayKind::Inbox => "nothing waiting: mentions and dms land here",
        OverlayKind::Pins => "nothing pinned in this channel",
        OverlayKind::Search if scope == crate::app::SearchScope::People => "nobody here by that name yet",
        OverlayKind::Search => "nothing found yet, type to search this channel",
        OverlayKind::Gifs => "no gifs came back, enter tries again",
        OverlayKind::Stickers => "no stickers yet, they load in a moment",
        OverlayKind::Switcher => "no channels to go to yet",
        OverlayKind::Threads => "no threads here, M on a message starts one",
        OverlayKind::Downloads => "nothing fetched yet, save a file from a message",
        OverlayKind::Folders => "no folders yet: discord keeps them in your account settings",
        OverlayKind::Streams => "nobody here is sharing a screen or showing a camera",
        OverlayKind::CallAudio => "nobody is in the call, v joins a voice channel",
        OverlayKind::Palette => "no commands match",
        OverlayKind::Keymap => "no keys match",
        OverlayKind::Reactions => "no emoji to react with",
        OverlayKind::Accounts => "no accounts saved, enter adds one",
        OverlayKind::Colours => "nothing to recolour yet, pick one in theme",
        OverlayKind::Looks => "no theme by that name",
        OverlayKind::Theme => "no colours to change",
        OverlayKind::Leader => "no leader keys, they come from the keymap file",
        OverlayKind::Choice => "nothing to pick from",
        _ => "nothing here yet, esc closes this",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_that_would_change_nothing_is_drawn_faint() {
        // the dim is a colour, and a text frame prints characters only, so it is read here
        // rather than claimed from a dump that cannot show it
        let mut app = App::new(Theme::default());
        app.dim_chores = vec![("unmute".to_owned(), "that is what it already is".to_owned())];
        let overlay = Overlay::of(
            OverlayKind::RowActions,
            vec![
                OverlayItem { label: "unmute".to_owned(), key: None, description: None },
                OverlayItem { label: "mute for".to_owned(), key: None, description: None },
            ],
        );
        let items: Vec<&OverlayItem> = overlay.items.iter().collect();
        let listed = rows(&app, &overlay, &items, 40, false);
        let colour = |at: usize| listed.rows[at].left.first().and_then(|span| span.style.fg);
        assert_eq!(
            colour(0),
            app.theme.style(Token::Faint).fg,
            "the row that would change nothing wears the faint colour"
        );
        assert_eq!(
            colour(1),
            app.theme.style(Token::Text).fg,
            "and a row that would change something does not"
        );
    }

    /// the viewer's own width is the card's less its two edges and two cells of inset, and a
    /// card narrower than that has none to give: it is taken as it is rather than assumed to
    /// be more than four, which is what the subtraction did
    #[test]
    fn a_picture_card_narrower_than_its_own_edges_draws() {
        let app = App::new(Theme::default());
        let viewer = Overlay::of(OverlayKind::Viewer, Vec::new());
        // three columns is narrower than the two edges and the inset together
        let area = Rect::new(0, 0, 3, 4);
        let mut buf = Buffer::empty(area);
        draw_picture(&mut buf, &app, &viewer, area);
        assert_eq!(buf.area, area, "the card is drawn inside the room it was given");
    }

    /// the keys give way from the middle until only the two that matter are left, and then they
    /// stop: a picture being looked at before it is sent has those two and no more to give up, so
    /// a card too narrow for them used to ask again for a removal it had already refused and spin
    /// there forever, with nothing on screen saying why
    #[test]
    fn a_card_too_narrow_for_its_last_two_keys_stops_rather_than_spinning() {
        let mut app = App::new(Theme::default());
        // the one thing that leaves a card with exactly two keys: keep the one there, or send it
        app.pending_avatar = Some("a picture".to_owned());
        let viewer = Overlay::of(OverlayKind::Viewer, Vec::new());
        // tall enough for the picture itself, and narrower than the two keys together
        let area = Rect::new(0, 0, 24, 10);
        let mut buf = Buffer::empty(area);
        draw_picture(&mut buf, &app, &viewer, area);
        let row: String = (0..area.width).map(|x| buf[(x, area.height - 2)].symbol().to_owned()).collect();
        assert!(row.contains("keeps"), "the keys that are left are still said: {row:?}");
    }

    /// the line that is typed in is the last three rows of the card, and a card with fewer
    /// than three of them puts it at its own top rather than three rows above it, and runs to
    /// the last cell inside its edge rather than one past it
    #[test]
    fn a_card_too_short_for_the_typing_line_puts_it_at_its_own_top() {
        let app = App::new(Theme::default());
        let overlay = Overlay::of(OverlayKind::Palette, Vec::new());
        // two rows is shorter than the line is tall, two columns narrower than its inset
        let card = Rect::new(0, 0, 2, 2);
        let area = Rect::new(0, 0, 8, 8);
        let mut buf = Buffer::empty(area);
        typing_line(&mut buf, &app.theme, &overlay, card, crate::app::SearchScope::People);
        assert_eq!(buf.area, area, "the line is drawn inside the box it was given");
    }

    /// a line longer than the card drops its front rather than its end: the caret sits at the
    /// end of what is being typed, so the letters beside it are the ones being edited
    #[test]
    fn a_typing_line_longer_than_the_card_drops_its_front() {
        let app = App::new(Theme::default());
        let mut overlay = Overlay::of(OverlayKind::Palette, Vec::new());
        overlay.query =
            "aaaabbbbccccddddeeeeffffgggghhhhiiiijjjjkkkkllllmmmmnnnnoooopppp".to_owned();
        let card = Rect::new(0, 0, 40, 6);
        let area = Rect::new(0, 0, 40, 6);
        let mut buf = Buffer::empty(area);
        typing_line(&mut buf, &app.theme, &overlay, card, crate::app::SearchScope::People);
        // the line is the last three rows of the card, and its words are the middle one
        let y = card.bottom().saturating_sub(3) + 1;
        let row: String = (0..40).map(|x| buf[(x, y)].symbol().to_owned()).collect();
        assert!(!row.contains("aaaa"), "the front of the line is dropped: {row:?}");
        assert!(row.contains("pppp"), "and the end is what is beside the caret: {row:?}");
    }

    #[test]
    fn a_popup_in_a_narrow_window_draws_and_does_not_fall_over() {
        let app = App::new(Theme::default());
        let mut regions = app.regions.get();
        // a twenty-column terminal, with the member list taking the right hand six
        regions.window = 20;
        regions.messages = Rect::new(0, 0, 20, 10);
        regions.members = Rect::new(14, 0, 6, 10);
        regions.composer = Rect::new(0, 10, 20, 2);
        app.regions.set(regions);
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);
        let long = |label: &str| OverlayItem {
            label: label.to_owned(),
            key: Some("enter".to_owned()),
            description: Some("a description longer than the whole box is wide".to_owned()),
        };
        // a list whose rows are wider than the card, which is every popup in a box this size
        let actions =
            Overlay::of(OverlayKind::Actions, vec![long("reply"), long("copy the message id")]);
        draw(&mut buf, &app, &actions, area);
        // and the card that is placed against the member list rather than against the pane
        let profile = Overlay::of(OverlayKind::Profile, vec![long("dm")]);
        draw(&mut buf, &app, &profile, area);
        assert_eq!(buf.area, area, "the box is drawn inside the window it was given");
    }
}

