//! The conversation: the header, what was said, who is typing, and what janem has to say.
//!
//! Who is speaking is a plate of their colour with the clock beside it, on a row over what
//! they said. Whatever they say next goes straight under it, and one row of air comes before
//! somebody else.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::{Column, cell_width, fit, person, plate, tile, wrap, wrap_kept};
use crate::app::{App, Connection, MessageRow, Pane};
use crate::keymap::Binding;
use crate::paint;
use crate::theme::{Theme, Token};

/// what the last frame looked like, which is what tells an arrival from a page load and
/// a scroll from a list that grew
#[derive(Debug, Default)]
pub struct Memory {
    channel: String,
    newest: String,
    newest_pending: bool,
    /// a message and how far its first line was from the top of the window
    anchor: Option<(String, f32)>,
    /// the message the window opens on, while it is not simply at the bottom
    top: Option<String>,
    /// how many rows the window had, and how many each message took in it
    height: usize,
    lengths: Vec<usize>,
    /// every message as it was last laid out, by its id, and what it was laid out from.
    /// a conversation is long and hardly any of it changes from one frame to the next
    laid: HashMap<String, (u64, Rc<Vec<Said>>)>,
    /// the screen rows each message was drawn on last frame
    rows: HashMap<String, (u16, u16)>,
    /// where each message started in line space last frame, by its id: a message that goes
    /// keeps the room it had where it stood, not at the end of the conversation
    spots: HashMap<String, usize>,
    /// the lines of a message that has gone, and where they were, while they take to leave
    going: HashMap<String, ((u16, u16), Rc<Vec<Said>>)>,
    /// how many rows those lines are holding, kept from the frame the message went so the
    /// layout keeps them free on the frame after it as well
    reserved: usize,
    /// how many of those rows stopped being held on this frame
    released: usize,
    /// where the window was drawn on the last frame, which is where it stands when the room a
    /// message gave back comes back
    stood: usize,
    /// where the window stood when the room came back, and the newest message of that moment:
    /// the place is kept while nothing lands and the pane is not scrolled away, so a message
    /// going does not shuffle the conversation under it
    hold: Option<(usize, String)>,
}

impl Memory {
    /// where half a page from the message at `at` is: the message to be on, and how many
    /// lines into it the window should start when that message is taller than the window
    ///
    /// `into` is how far into the message the window already is. a message that is taller
    /// than the window is walked through before the cursor leaves it, because the cursor
    /// moves by messages and the end of a long one could not be read any other way
    pub fn half_page(&self, at: usize, into: Option<usize>, down: bool) -> (usize, Option<usize>) {
        let step = (self.height / 2).max(1);
        let long = |at: usize| {
            let rows = self.lengths.get(at).copied().unwrap_or(1);
            // one row of the window goes to the line that counts what is below
            (self.height > 0 && rows > self.height).then(|| rows + 1 - self.height)
        };
        let last = self.lengths.len().saturating_sub(1);
        if let Some(most) = long(at) {
            // the newest message rests on its end, any other one on its start
            let from = into.unwrap_or(if at == last { most } else { 0 }).min(most);
            if down && from < most {
                return (at, Some((from + step).min(most)));
            }
            if !down && from > 0 {
                return (at, Some(from.saturating_sub(step)));
            }
        }
        let (mut to, mut walked) = (at, 0);
        while walked < step {
            let next = if down { to + 1 } else { to.wrapping_sub(1) };
            if next > last {
                break;
            }
            walked += self.lengths.get(if down { to } else { next }).copied().unwrap_or(1) + 1;
            to = next;
            if long(to).is_some() {
                break;
            }
        }
        let into = long(to).filter(|_| to != at).map(|most| if down { 0 } else { most });
        (to, into)
    }

    /// lay every message out again the next time they are drawn
    pub fn relay(&mut self) {
        self.laid.clear();
    }

    /// open the window on this message the next time it is drawn
    pub fn open_on(&mut self, id: &str) {
        self.top = Some(id.to_owned());
    }
}

/// the channel's name, what it is for, and what else it holds
pub(super) fn header(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    // a thread is a channel with a parent, and the header says so, so nobody wonders
    // why the message list changed under them
    let grid = app.forum.as_ref().filter(|_| app.snapshot.messages.is_empty());
    let (icon, name) = match (&app.thread_open, grid) {
        (_, Some((_, name))) => (theme.icons.forum_channel, name.clone()),
        (Some((_, name)), _) => (theme.icons.thread, name.clone()),
        _ => (theme.icons.text_channel, app.snapshot.channel_name.clone()),
    };
    let here = app.focus == Pane::Messages;
    let lit = app.motion.to("title:talk", f32::from(here), if here { 90.0 } else { 260.0 });
    let mut spans = vec![
        Span::styled(
            format!("{icon} "),
            Style::default().fg(paint::mix(theme.color(Token::Faint), theme.color(Token::Accent), lit)),
        ),
        Span::styled(name, theme.bold(Token::TextStrong)),
    ];
    if let Some((_, parent)) = &app.snapshot.thread_parent {
        spans.push(Span::styled(format!("  in #{parent}"), theme.style(Token::Muted)));
    }
    if grid.is_some() {
        let count = app.snapshot.posts.len();
        let words = if count == 1 { "post" } else { "posts" };
        spans.push(Span::styled(format!("  {count} {words}"), theme.style(Token::Muted)));
    }
    // what the channel holds that is not a message: how many threads there are, and how
    // many have gone on without you. inside a thread the count would be about the parent
    // channel, so it is left off
    let threads = if app.thread_open.is_some() || app.forum.is_some() {
        String::new()
    } else {
        let id = app.reading_channel().unwrap_or_default();
        let all = app.snapshot.threads.iter().filter(|t| t.parent_id == id).count();
        let waiting = app.channel_unread_threads(&id) as usize;
        let glyph = theme.icons.thread;
        match (all, waiting) {
            (0, _) => String::new(),
            (1, 0) => format!("{glyph} 1 thread"),
            (1, _) => format!("{glyph} 1 thread, unread"),
            (n, 0) => format!("{glyph} {n} threads"),
            (n, w) => format!("{glyph} {n} threads, {w} unread"),
        }
    };
    if app.snapshot.new_pins && grid.is_none() {
        let key = app.keymap.keys_label(crate::keymap::Binding::Pins);
        spans.push(Span::styled(format!("  new pins, {key}"), theme.style(Token::Info)));
    }
    let from = area.x + 2;
    let right = cell_width(&threads);
    let used = paint::width_of(&spans);
    if let Some(topic) = app.snapshot.channel_topic.as_ref().filter(|_| grid.is_none()) {
        let taken = used + 6 + if right > 0 { right + 2 } else { 0 };
        let room = (area.width as usize).saturating_sub(taken);
        if room > 8 {
            // a topic can be a paragraph; the header has room for its first line
            let line = topic.lines().next().unwrap_or_default();
            spans.push(Span::styled(format!("  {}", fit(line, room)), theme.style(Token::Muted)));
        }
    }
    paint::write(buf, from, area.y, area.right(), &spans);
    if right > 0 && used + right + 4 < area.width as usize {
        let x = area.right() - right as u16 - 2;
        // where it landed, so a click on it can be answered rather than landing on the
        // conversation underneath
        let mut regions = app.regions.get();
        regions.header_threads = Some((area.y, x, x + right as u16 - 1));
        app.regions.set(regions);
        let token = if threads.ends_with("unread") { Token::Info } else { Token::Muted };
        let words = [Span::raw(" "), Span::styled(threads, theme.style(token)), Span::raw(" ")];
        paint::write(buf, x - 1, area.y, area.right(), &words);
    }
}

/// the colour of everybody who said something here, found in one walk over the members
fn colors(app: &App) -> HashMap<(&str, u8), Color> {
    let mut known: HashMap<&str, Option<&crate::app::MemberRow>> =
        app.snapshot.messages.iter().map(|row| (row.author.as_str(), None)).collect();
    for member in &app.snapshot.members {
        if let Some(slot) = known.get_mut(member.name.as_str())
            && slot.is_none()
        {
            *slot = Some(member);
        }
    }
    let mut out = HashMap::new();
    for row in &app.snapshot.messages {
        let (name, hue) = (row.author.as_str(), row.author_hue);
        out.entry((name, hue))
            .or_insert_with(|| super::tint(app, known[name], name, Some(u64::from(hue))));
    }
    out
}

/// one line of the conversation, before it knows what row it will land on
enum Piece {
    /// a line of air
    Air,
    /// a line across the conversation with words in the middle of it
    Rule(String, Token),
    /// a line of a message, by the message's index
    Said(usize, Said),
    /// the same, out of the lines the message was laid out as
    Line(usize, Rc<Vec<Said>>, usize),
}

/// a line of a message
#[derive(Debug, Default)]
struct Said {
    spans: Vec<Span<'static>>,
    /// what sits at the end of the line, against the right of the measure: the clock of a
    /// message that has no plate to put it beside
    right: Vec<Span<'static>>,
}

impl Said {
    fn of(spans: Vec<Span<'static>>) -> Self {
        Self { spans, ..Self::default() }
    }
}

/// what was said
pub(super) fn messages(buf: &mut Buffer, app: &App, area: Rect, column: Column) {
    let theme = &app.theme;
    let plane = theme.color(Token::Canvas);
    if app.snapshot.messages.is_empty() {
        app.message_rows.borrow_mut().clear();
        app.visible_messages.borrow_mut().clear();
        if app.forum.is_some() {
            super::forum::grid(buf, app, area);
        } else {
            nothing_said(buf, app, area, column);
        }
        return;
    }

    let mut inner = area;
    // while the connection is down the list below is only what janem had. the line takes
    // its row out of the list rather than covering the top message
    if let Some((said, token)) = stale(app) {
        if inner.height > 1 {
            let color = theme.color(token);
            paint::write(
                buf,
                inner.x + column.text,
                inner.y,
                inner.right(),
                &[Span::styled(said, Style::default().fg(color))],
            );
            inner = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };
        }
    }

    let measure = (column.measure - column.hang) as usize;
    let mut pieces: Vec<Piece> = Vec::new();
    // where each message starts and ends in line space
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(app.snapshot.messages.len());
    // and where the window can open on it: its first line, or the rule that comes before it
    let mut opens: Vec<usize> = Vec::with_capacity(app.snapshot.messages.len());
    let mark_at = app.first_unread();
    let mut day_shown: Option<String> = None;
    let focused = app.focus == Pane::Messages;
    // the cursor is on a message until the keys go to the box. then the message that
    // stays lit is the one the words in the box are about, if they are about one
    let about = if app.editing {
        app.edit_target.as_ref().or(app.reply_to.as_ref().map(|(id, _)| id))
    } else {
        app.snapshot.messages.get(app.message_index).filter(|_| focused).map(|row| &row.id)
    };
    let colors = colors(app);
    let color_of = |row: &MessageRow| colors[&(row.author.as_str(), row.author_hue)];
    let by_id: HashMap<&str, &MessageRow> =
        app.snapshot.messages.iter().map(|row| (row.id.as_str(), row)).collect();
    // what every message is laid out with, so that a change of it lays them all out again
    let stamp = {
        let mut state = DefaultHasher::new();
        theme.stamp(&mut state);
        app.sharp.borrow().on().hash(&mut state);
        (column.measure, column.hang, app.thread_open.is_some()).hash(&mut state);
        for binding in [Binding::OpenSelected, Binding::ThreadOpen] {
            app.keymap.keys_label(binding).hash(&mut state);
        }
        state.finish()
    };
    // where each message stood last frame, so one that goes can hold its own place
    let was_spots = std::mem::take(&mut app.talk.borrow_mut().spots);
    let mut spots: HashMap<String, usize> = HashMap::with_capacity(app.snapshot.messages.len());
    let mut before_this = std::mem::take(&mut app.talk.borrow_mut().laid);
    let mut laid = HashMap::with_capacity(app.snapshot.messages.len());
    for (index, message) in app.snapshot.messages.iter().enumerate() {
        let mut together = grouped(index, app);
        let before = pieces.len();
        // a line across the conversation has the air before it and none after
        let mut ruled = false;
        if let Some(day) = message.at.map(|at| crate::app::day_label(at, app.now)) {
            if !day.is_empty() && day_shown.as_deref() != Some(day.as_str()) {
                if index > 0 {
                    pieces.push(Piece::Air);
                }
                ruled = true;
                pieces.push(Piece::Rule(day.clone(), Token::Faint));
                day_shown = Some(day);
            }
        }
        // the line where what arrived since the last visit starts, drawn once
        if mark_at == Some(index) {
            if !ruled && index > 0 {
                pieces.push(Piece::Air);
            }
            ruled = true;
            pieces.push(Piece::Rule(new_since(app, index), Token::Accent));
        }
        together &= !ruled;
        if !together && !ruled && !pieces.is_empty() {
            pieces.push(Piece::Air);
        }
        let color = color_of(message);
        let start = pieces.len();
        opens.push(
            (before..start).find(|at| !matches!(pieces[*at], Piece::Air)).unwrap_or(start),
        );
        let picked = about == Some(&message.id);
        let from = {
            let mut state = DefaultHasher::new();
            let editing = app.edit_target.as_deref() == Some(message.id.as_str());
            let open = app.uncovered.contains(&message.id);
            (stamp, message, color, together, picked, editing, open).hash(&mut state);
            // a reaction that is new, or one more of, is bright for a moment
            for reaction in &message.reactions {
                let known = before_this.contains_key(&message.id);
                ((fresh(app, message, reaction, known) * 12.0) as u8).hash(&mut state);
            }
            // and a vote moves the bar it was for
            for (at, line) in message.extras.iter().enumerate() {
                if let Some(cells) = bar_cells(line) {
                    bar_now(app, message, at, cells).hash(&mut state);
                }
            }
            if let Some(answered) = message.reply_to.as_ref().and_then(|(id, _)| by_id.get(id.as_str())) {
                (&answered.body, color_of(answered)).hash(&mut state);
            }
            if let Some(thread) = &message.thread_id {
                let row = app.snapshot.threads.iter().find(|row| &row.id == thread);
                row.map(|row| &row.name).hash(&mut state);
            }
            if !message.medias.is_empty() {
                app.media.borrow().version.hash(&mut state);
            }
            state.finish()
        };
        let (id, lines) = match before_this.remove_entry(&message.id) {
            Some((id, (known, lines))) if known == from => (id, lines),
            _ => {
                let lines = lines_of(app, message, color, column, together, picked);
                (message.id.clone(), Rc::new(lines))
            }
        };
        pieces.extend((0..lines.len()).map(|line| Piece::Line(index, Rc::clone(&lines), line)));
        laid.insert(id, (from, lines));
        spans.push((start, pieces.len().saturating_sub(1)));
        spots.insert(message.id.clone(), start);
    }

    // a message on its way out keeps the place it stood on every frame of the fade, not only
    // the one it went on: the room it held is put back at that place each frame, and a message
    // with no place on the second frame gets no room at all, which drops everything above it
    // by the rows it was holding
    {
        let live: std::collections::HashSet<&str> =
            app.snapshot.messages.iter().map(|row| row.id.as_str()).collect();
        let memory = app.talk.borrow();
        for (id, spot) in &was_spots {
            if live.contains(id.as_str()) || spots.contains_key(id) {
                continue;
            }
            // it went on this frame, so it is still in the rows of the last one, or it is
            // still taking its leave, so it is in `going`
            if memory.going.contains_key(id) || memory.rows.contains_key(id) {
                spots.insert(id.clone(), *spot);
            }
        }
    }

    app.talk.borrow_mut().laid = laid;
    app.talk.borrow_mut().spots = spots;

    // a message that has gone is drawn for the moment it takes to leave: where it was, under
    // what is still there, veiled toward the paper, the way a row of a list is
    {
        let live: std::collections::HashSet<&str> =
            app.snapshot.messages.iter().map(|row| row.id.as_str()).collect();
        let mut memory = app.talk.borrow_mut();
        let same = memory.channel == showing(app);
        let was = std::mem::take(&mut memory.rows);
        let mut going = if same { std::mem::take(&mut memory.going) } else { HashMap::new() };
        if same {
            for (id, rows) in &was {
                if live.contains(id.as_str()) || going.contains_key(id) {
                    continue;
                }
                if let Some((_, lines)) = before_this.get(id) {
                    app.motion.fire(&format!("gone:talk:{id}"), 190.0);
                    going.insert(id.clone(), (*rows, Rc::clone(lines)));
                }
            }
        }
        going.retain(|id, _| app.motion.fired(&format!("gone:talk:{id}")) < 1.0);
        let before = memory.reserved;
        memory.reserved = going.values().map(|(_, lines)| lines.len() + 1).sum();
        memory.released = before.saturating_sub(memory.reserved);
        memory.going = going;
    }

    // who is typing gets a line of its own under the last thing said, not one that reads
    // as part of it, as long as that line does not cost the pane a message
    // a message that is fading out keeps its rows in the layout while it goes, so the
    // conversation under it does not slide into them and the fade happens where it can be
    // seen. the count comes from the frame the message went, and on that very frame from the
    // rows it had last frame, since `going` is only filled later in this one; the room comes
    // back on the frame after it has gone
    // the room a message that has gone leaves is held where it stood, not at the end of the
    // conversation: held at the end, everything under a message taken out of the middle slid
    // up into the gap and the air turned up at the bottom instead
    {
        let memory = app.talk.borrow();
        let live: std::collections::HashSet<&str> =
            app.snapshot.messages.iter().map(|row| row.id.as_str()).collect();
        let mut placed: Vec<(usize, usize)> = Vec::new();
        let mut at_end = 0usize;
        for (id, spot) in &was_spots {
            if live.contains(id.as_str()) {
                continue;
            }
            // one more than the rows: the air that separates it from the message above goes
            // with it, and without that the window scrolls back a row and everything below
            // slides down while the fade runs
            let lines = match (memory.going.get(id), memory.rows.get(id)) {
                (Some((_, lines)), _) => lines.len() + 1,
                // the frame it went: its rows are only known from where they were drawn
                (None, Some(rows)) => usize::from(rows.1.saturating_sub(rows.0)) + 2,
                _ => continue,
            };
            if *spot <= pieces.len() {
                placed.push((*spot, lines));
            } else {
                at_end += lines;
            }
        }
        placed.sort_by_key(|(spot, _)| *spot);
        // from the top down, so a place already counted for stays a place
        for (spot, lines) in placed.into_iter().rev() {
            for _ in 0..lines {
                pieces.insert(spot, Piece::Air);
            }
        }
        pieces.extend((0..at_end).map(|_| Piece::Air));
    }
    let full = inner.height as usize;
    let lines = pieces.len();
    if inner.height >= 16
        && !app.snapshot.typing.is_empty()
        && floor(&opens, lines + 1, full) == floor(&opens, lines, full)
    {
        pieces.push(Piece::Air);
    }

    // when the room a message gave back comes back, the window does not take it up: it stays
    // where it stood and the empty rows wait under the conversation
    // the window is pinned for the whole of a leave, not only on the frame the room comes
    // back. the pieces under a message that has gone can change while it fades - the message
    // that follows may group with a different one and gain or lose its air, a day rule may
    // move - and a target recomputed from them would ease the conversation up under the
    // reader's eyes, a row or two of jitter in the middle of a fade. the last-message case
    // never showed it because nothing under it changes
    let fading = !app.talk.borrow().going.is_empty();
    let released = app.talk.borrow().released;
    if released > 0 || fading {
        // the anchor may be the message that has just gone, so the place it stood is taken
        // from where the window was drawn last frame rather than from the anchor
        let at = app.talk.borrow().stood;
        let newest = app.snapshot.messages.last().map(|row| row.id.clone()).unwrap_or_default();
        app.talk.borrow_mut().hold = Some((at, newest));
    }

    let window = window(app, &mut pieces, &mut spans, &mut opens, full);
    // the gap stays open until something lands or the pane is scrolled away from the bottom
    let newest_id = app.snapshot.messages.last().map(|row| row.id.clone()).unwrap_or_default();
    let window = {
        let mut memory = app.talk.borrow_mut();
        match memory.hold.clone() {
            // the window stays where it stood, even though that is now past the end of the
            // conversation: the rows the message gave back are the blank ones under it
            // a half page into a message is the pane being scrolled as surely as a walk up the
            // list is, so it lets the hold go too
            Some((at, held_for))
                if held_for == newest_id
                    && memory.top.is_none()
                    && app.reading_into.is_none() =>
            {
                Window { target: at, from: at, more: false }
            }
            // something landed: the gap closes on it
            Some(_) => {
                memory.hold = None;
                window
            }
            None => window,
        }
    };
    // when there is more under the window the bottom row says how much, and which key goes
    // there, so a channel that has grown under the window is not silent
    let below = app.below();
    let counted = window.more && below > 0 && full > 1;
    let height = full - usize::from(counted);
    let total = pieces.len();
    let bottom = total.saturating_sub(height);
    // the rows a message has just stopped holding are let stand past the end of the
    // conversation for as long as the window takes to ease into them, so the conversation
    // above slides instead of dropping by them in one frame
    let skip = settle(app, &spans, window.target, bottom, height);
    app.talk.borrow_mut().stood = skip;
    // at rest nothing is drawn of a message whose start is off the top. on the way there
    // it is, because a line that vanishes half way up a scroll reads as a flicker
    let from = if skip == window.target { window.from } else { skip };

    let shown = |start: usize, end: usize| end >= skip.max(from) && start < skip + height;
    *app.visible_messages.borrow_mut() = spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| shown(*start, *end))
        .map(|(index, _)| index)
        .collect();
    // a conversation shorter than the pane starts on its first row and leaves the rest of
    // the pane under it empty. one that is longer fills the pane, so this is its top as well
    let top = inner.y as usize;
    *app.message_rows.borrow_mut() = spans
        .iter()
        .map(|(start, end)| {
            if !shown(*start, *end) {
                // off the window, so no row on the screen can be it
                return (u16::MAX, 0);
            }
            let last = (*end - skip).min(height - 1);
            ((top + start.saturating_sub(skip)) as u16, (top + last) as u16)
        })
        .collect();

    // where every message is this frame, for the next one to know which has gone
    {
        let rows = app.message_rows.borrow();
        let mut memory = app.talk.borrow_mut();
        memory.rows = rows
            .iter()
            .enumerate()
            .filter(|(_, (top, _))| *top != u16::MAX)
            .filter_map(|(index, rows)| {
                app.snapshot.messages.get(index).map(|row| (row.id.clone(), *rows))
            })
            .collect();
    }
    // the lines of a message that has gone, where they were, under everything still there
    {
        let memory = app.talk.borrow();
        for (id, (rows, lines)) in &memory.going {
            let share = app.motion.fired(&format!("gone:talk:{id}"));
            if share >= 1.0 {
                continue;
            }
            for (offset, said) in lines.iter().enumerate() {
                let y = rows.0.saturating_add(offset as u16);
                if y >= inner.bottom() {
                    break;
                }
                let line = Rect { y, height: 1, ..inner };
                let from = inner.x + column.text + column.hang;
                let end = (from + measure as u16).min(inner.right());
                let right = paint::width_of(&said.right) as u16;
                paint::write(buf, from, y, end.saturating_sub(right), &said.spans);
                paint::write(buf, end.saturating_sub(right), y, end, &said.right);
                paint::veil(buf, line, theme.paper(), share);
            }
        }
    }

    let editing = app.edit_target.as_deref();
    let near = theme.near();
    let mut faces: Vec<(u16, String)> = Vec::new();
    // the lines across a conversation are drawn out from their words when it is opened
    let drawn = app.motion.enter(&format!("ruled:{}", showing(app)), 520.0);
    for (row, piece) in pieces.iter().skip(skip).take(height).enumerate() {
        if skip + row < from {
            continue;
        }
        let y = (top + row) as u16;
        let line = Rect { y, height: 1, ..inner };
        let said = match piece {
            Piece::Air => None,
            Piece::Rule(words, token) => {
                rule(buf, theme, line, column, words, *token, drawn);
                None
            }
            Piece::Said(index, said) => Some((index, said)),
            Piece::Line(index, lines, at) => Some((index, &lines[*at])),
        };
        match said {
            None => {}
            Some((index, said)) => {
                let message = &app.snapshot.messages[*index];
                let here = about == Some(&message.id);
                let glow = {
                    let full = f32::from(here);
                    let cooling = app.motion.to(
                        &format!("said:{}", message.id),
                        full,
                        if here { 0.0 } else { 220.0 },
                    );
                    cooling.max(full)
                };
                let resting =
                    if message.mentions_me { theme.color(Token::MentionBg) } else { plane };
                let tone = if glow > 0.0 {
                    let under = if resting == Color::Reset { theme.paper() } else { resting };
                    paint::mix(under, near, glow)
                } else {
                    resting
                };
                if tone != plane {
                    paint::tint(buf, line, tone);
                }
                let from = inner.x + column.text + column.hang;
                if column.hang > 0 && matches!(piece, Piece::Line(_, _, 0)) && !matches!(pieces.get((skip + row).wrapping_sub(1)), Some(Piece::Line(before, ..)) if before + 1 == *index) {
                    paint::write(buf, inner.x + column.text, y, from, &[tile(app, &message.author, color_of(message))]);
                    // with a face it is a tile two rows tall, for the face to be put on
                    let next = pieces.get(skip + row + 1).filter(|_| row + 1 < height);
                    if let Some(Piece::Line(same, ..)) = next
                        && same == index
                        && let Some(url) = message.face.as_deref().and_then(crate::sharp::face_url)
                    {
                        faces.push((y, url));
                    }
                }
                let end = (from + measure as u16).min(inner.right());
                let right = paint::width_of(&said.right) as u16;
                paint::write(buf, from, y, end.saturating_sub(right), &said.spans);
                paint::write(buf, end.saturating_sub(right), y, end, &said.right);

                let edited = editing == Some(message.id.as_str());
                if message.mentions_me {
                    buf[(inner.x, y)]
                        .set_symbol("\u{258e}")
                        .set_fg(theme.color(Token::Accent));
                }
                if edited {
                    buf[(inner.x + 1, y)]
                        .set_symbol("\u{258e}")
                        .set_fg(theme.color(Token::Accent));
                }
                if here {
                    buf[(inner.x, y)]
                        .set_symbol(theme.icons.selection.trim_end())
                        .set_fg(theme.color(Token::Accent));
                }
                // a message on its way out is quiet until discord has it
                if message.pending {
                    for x in from..end {
                        // the plate has a ground of its own and keeps its ink
                        if buf[(x, y)].bg == tone {
                            buf[(x, y)].set_fg(theme.color(Token::Faint));
                        }
                    }
                }
                // and one that has just come in arrives out of the page
                let landed = app.motion.fired(&format!("landed:{}", message.id));
                if landed < 1.0 {
                    // a pane one cell wide has no room to keep the mark on the left and a
                    // word beside it, and it is the word that gives way
                    let words = Rect { x: inner.x + 1, width: inner.width.saturating_sub(1), ..line };
                    let under = if tone == Color::Reset { theme.paper() } else { tone };
                    paint::veil(buf, words, under, 1.0 - landed);
                }
            }
        }
    }

    for (y, url) in faces {
        let left = inner.x + column.text;
        let tile = buf[(left, y)].bg;
        let Some(mark) = app.sharp.borrow_mut().face(url, tile) else { continue };
        let [high, low] = mark.to_be_bytes();
        for row in 0..crate::sharp::FACE.1 {
            for x in left..left + crate::sharp::FACE.0 {
                let cell = &mut buf[(x, y + row)];
                cell.set_bg(tile);
                cell.underline_color = Color::Rgb(high, low, row as u8);
            }
        }
    }

    if counted {
        let key = app.keymap.keys_label(Binding::Newest);
        let mut said = format!("{below} more below - {key} goes to the newest");
        if cell_width(&said) + 1 > (inner.width.saturating_sub(column.text)) as usize {
            // the count and the key are what the line is for
            said = format!("{below} more below - {key}");
        }
        // the last row of the pane, and a pane with no rows in it is a window being dragged
        let y = inner.bottom().saturating_sub(1);
        let shown = app.motion.enter("below", 200.0);
        paint::write(
            buf,
            inner.x + column.text - 2,
            y,
            inner.right(),
            &[
                Span::styled("\u{2193} ", theme.style(Token::Accent)),
                Span::styled(
                    fit(&said, (inner.width - column.text) as usize),
                    theme.style(Token::Muted),
                ),
            ],
        );
        paint::veil(buf, Rect { y, height: 1, ..inner }, theme.paper(), 1.0 - shown);
    }

    // a channel fades up when it is opened, so the change of subject is seen
    let page = app.motion.enter(&format!("page:{}", app.talk.borrow().channel), 180.0);
    // it starts half there, since walking down the channels should not blink
    paint::veil(buf, area, theme.paper(), (1.0 - page) * 0.5);
}

/// the first message the window can open on and still reach the end of the conversation
fn floor(opens: &[usize], total: usize, height: usize) -> usize {
    opens.iter().position(|open| total - open <= height).unwrap_or(opens.len().saturating_sub(1))
}

/// where the window should be
struct Window {
    /// the line at the top of it
    target: usize,
    /// the first line that is drawn. it is past `target` when the message there does not
    /// fit, and then the rows above are left empty
    from: usize,
    /// whether the conversation goes on under it
    more: bool,
}

/// decide where the window should be
///
/// it opens on a whole message, with the plate on it, and never on the tail of one. it
/// stays where it is while the cursor walks about inside it and moves only as far as it
/// takes to keep the cursor's message in view, so a key press moves one thing and not two
fn window(
    app: &App,
    pieces: &mut Vec<Piece>,
    spans: &mut [(usize, usize)],
    opens: &mut [usize],
    height: usize,
) -> Window {
    let messages = &app.snapshot.messages;
    let mut memory = app.talk.borrow_mut();
    memory.height = height;
    memory.lengths = spans.iter().map(|(start, end)| end + 1 - start).collect();
    let last = spans.len() - 1;
    let picked = app.message_index.min(last);
    let total = pieces.len();
    if total <= height {
        memory.top = None;
        return Window { target: 0, from: 0, more: false };
    }

    // half pages walk through a message that is taller than the window
    let into = app
        .reading_into
        .as_ref()
        .filter(|(id, _)| *id == messages[picked].id && memory.lengths[picked] > height)
        .map(|(_, lines)| spans[picked].0 + lines);
    if let Some(target) = into {
        memory.top = None;
        let target = target.min(total - height);
        return Window { target, from: target, more: target + height < total };
    }


    let floor = floor(opens, total, height);
    let was = if memory.channel == showing(app) {
        memory.top.as_ref().and_then(|id| messages.iter().position(|row| row.id == *id))
    } else {
        None
    };
    // away from the bottom one row goes to the line that counts what is below
    let room = height - 1;
    let fits = |top: usize| spans[picked].1 + 1 - opens[top] <= room;
    let top = match was {
        _ if picked == last => floor,
        None if picked >= floor => floor,
        Some(was) if was <= picked => (was..picked).find(|top| fits(*top)).unwrap_or(picked),
        // coming up to a message brings the one before it along when that is short, so
        // there is something to see on both sides
        _ => {
            let before = picked.saturating_sub(1);
            if fits(before) && opens[picked] - opens[before] <= room / 4 { before } else { picked }
        }
    };
    if top < floor {
        memory.top = Some(messages[top].id.clone());
        return Window { target: opens[top], from: opens[top], more: true };
    }

    // at the bottom, where the newest message is whole. the one the top of the window
    // falls in is drawn only if all of it can be, or as its start and its end with the
    // middle folded away when leaving it out would leave a hole
    memory.top = None;
    let target = total - height;
    let long = spans[last].1 + 1 - spans[last].0 > height;
    if floor == 0 && !long {
        return Window { target, from: target, more: false };
    }
    let cut = if long || floor == 0 { last } else { floor - 1 };
    let (start, end) = spans[cut];
    if total - start <= height {
        return Window { target, from: start, more: false };
    }
    let gone = total - start + 1 - height;
    let kept = (end + 1 - start).saturating_sub(gone);
    if cut != last && kept < 3 {
        return Window { target, from: opens[floor], more: false };
    }
    let head = kept.saturating_sub(1).clamp(1, 2);
    let key = if cut == picked { Binding::HalfPageUp } else { Binding::MoveUp };
    let key = app.keymap.first_label(key);
    let theme = &app.theme;
    let fold = Said::of(vec![
        Span::styled(format!("\u{22ef} {gone} more lines, "), theme.style(Token::Faint)),
        Span::styled(key, theme.style(Token::Text)),
        Span::styled(" reads them", theme.style(Token::Faint)),
    ]);
    pieces.splice(start + head..start + head + gone, [Piece::Said(cut, fold)]);
    spans[cut].1 -= gone - 1;
    for later in cut + 1..=last {
        spans[later].0 -= gone - 1;
        spans[later].1 -= gone - 1;
        opens[later] -= gone - 1;
    }
    let target = pieces.len() - height;
    Window { target, from: target, more: false }
}

/// the conversation on screen, by id
fn showing(app: &App) -> String {
    match &app.thread_open {
        Some((id, _)) => id.clone(),
        None => app.reading_channel().unwrap_or_default(),
    }
}

/// where the window sits this frame, on its way to where it should be
///
/// the position is remembered against a message rather than as a number of lines, so a
/// page of history loading above does not read as a scroll, and a new message below
/// pushes the conversation up instead of teleporting it
fn settle(app: &App, spans: &[(usize, usize)], target: usize, bottom: usize, height: usize) -> usize {
    let messages = &app.snapshot.messages;
    let mut memory = app.talk.borrow_mut();
    let channel = showing(app);
    let newest = messages.last();
    let newest_id = newest.map(|row| row.id.clone()).unwrap_or_default();
    let mut at = target as f32;
    // where the window stood last frame, which is where it still stands while it eases
    let mut stood = None;
    // a message on its way out pins the window where it stood: the pieces under it can change
    // while it fades, so the target and the place the window is remembered against both move,
    // and easing between them is a row of jitter in the middle of a fade
    let mut pinned = None;
    if memory.channel == channel {
        if let Some((id, rel)) = &memory.anchor
            && let Some(index) = messages.iter().position(|row| &row.id == id)
        {
            let was = spans[index].0 as f32 - rel;
            stood = Some(was);
            if memory.going.is_empty() {
                // a jump of many screens is shown as the last screen of itself
                let far = height as f32 * 1.5;
                let from = was.clamp(target as f32 - far, target as f32 + far);
                at = app.motion.chase(from, target as f32, 45.0);
            } else {
                pinned = Some(memory.stood as f32);
            }
        }
        // a message sent from here comes back with a new id; that is not an arrival
        let known = messages.iter().rev().skip(1).any(|row| row.id == memory.newest);
        if memory.newest != newest_id && newest.is_some_and(|row| row.pending) {
            app.motion.fire("sent", 520.0);
        }
        if memory.newest != newest_id && known && !memory.newest_pending {
            for row in messages.iter().rev().take_while(|row| row.id != memory.newest).take(8) {
                app.motion.fire(&format!("landed:{}", row.id), 320.0);
                app.motion.fire("stir", 2600.0);
            }
        }
    }
    // a window easing into rows that have just been given back stands past the end of the
    // conversation until it arrives, rather than being cut to the new bottom on the first
    // frame of the slide: a message leaving at the bottom would otherwise drop the
    // conversation above it by every row it held in one frame
    let stood = stood.map(|was| was.clamp(0.0, bottom as f32 + height as f32)).unwrap_or(bottom as f32);
    // pinned, the window is not clamped to a bottom that has moved under it: it stays exactly
    // where it stood until the message has gone
    let at = match pinned {
        Some(at) => at,
        None => at.clamp(0.0, stood.max(bottom as f32)),
    };
    let anchor = app.message_index.min(messages.len().saturating_sub(1));
    memory.anchor =
        messages.get(anchor).map(|row| (row.id.clone(), spans[anchor].0 as f32 - at));
    memory.channel = channel;
    memory.newest = newest_id;
    memory.newest_pending = newest.is_some_and(|row| row.pending);
    at.round() as usize
}

/// a line across the conversation: the words where the plates start, and the rule running
/// off the end of them to the edge of the pane
fn rule(buf: &mut Buffer, theme: &Theme, line: Rect, column: Column, words: &str, token: Token, drawn: f32) {
    let yours = token == Token::Accent;
    let end = line.right();
    let words = fit(words, column.measure as usize - 2);
    let from = line.x + column.text;
    let style = if yours { theme.bold(token) } else { theme.style(token) };
    let at = paint::write(buf, from, line.y, end, &[Span::styled(words, style)]) + 1;
    let dash = theme.style(if yours { Token::AccentDim } else { Token::Border });
    let left = (f32::from(end.saturating_sub(at)) * drawn).round() as usize;
    paint::write(buf, at, line.y, end, &[Span::styled("\u{2500}".repeat(left), dash)]);
}

/// how much is new and who said the newest of it, because "something new" and "three
/// things from agneya" are different reasons to read up
fn new_since(app: &App, index: usize) -> String {
    let fresh = app.snapshot.messages.len().saturating_sub(index);
    let last = app.snapshot.messages.last().map(|row| row.author.as_str()).unwrap_or_default();
    if app.unread_beyond_page() {
        // the page does not hold the message the reader stopped at, so what is new is at
        // least this much and a number would be a guess
        format!("more new than this page holds, {last} last")
    } else if fresh == 1 {
        format!("one new message from {last}")
    } else {
        format!("{fresh} new since you were last here, {last} last")
    }
}

/// a channel with nothing in it
fn nothing_said(buf: &mut Buffer, app: &App, area: Rect, column: Column) {
    let theme = &app.theme;
    let middle = area.y + area.height / 2;
    let centre = |buf: &mut Buffer, y: u16, spans: &[Span]| {
        let wide = paint::width_of(spans) as u16;
        let x = area.x + area.width.saturating_sub(wide) / 2;
        paint::write(buf, x, y, area.right(), spans);
    };
    if !matches!(app.snapshot.connection, Connection::Ready) {
        // before the first page arrives there is nothing to be empty yet, so the shape of a
        // conversation is there without the words in it
        for (row, wide) in
            [0.1f32, 0.62, 0.38, 0.0, 0.08, 0.5, 0.7].iter().enumerate()
        {
            let y = middle.saturating_sub(3) + row as u16;
            if y >= area.bottom() {
                break;
            }
            let light = 0.35 + 0.45 * app.motion.breath(1600.0, row as f32 * 0.07);
            let tone = paint::mix(theme.color(Token::Border), theme.color(Token::BorderFocus), light);
            let bar = |wide: u16| [Span::styled("\u{2584}".repeat(wide as usize), Style::default().fg(tone))];
            let from = area.x + column.text;
            let words = (column.measure as f32 * wide) as u16;
            paint::write(buf, from, y, area.right(), &bar(words));
        }
        return;
    }
    // a dm nobody has written in is not an empty channel: it is the start of something, and
    // the line says whose conversation it is rather than asking for a message into the void
    let said = match app.selected_guild() {
        Some(guild) if guild.id == "dm" => app
            .selected_channel()
            .map(|row| format!("the start of your conversation with {}", row.name))
            .unwrap_or_else(|| "no messages yet, say something".to_owned()),
        _ => "no messages yet, say something".to_owned(),
    };
    centre(
        buf,
        middle.saturating_sub(1),
        &[Span::styled(said, theme.style(Token::Muted))],
    );
    let key = app.keymap.keys_label(Binding::Compose);
    if middle < area.bottom() {
        centre(
            buf,
            middle,
            &[
                Span::styled(key, theme.bold(Token::Accent)),
                Span::styled(" to type", theme.style(Token::Faint)),
            ],
        );
    }
}

/// what the pane says while the connection is down, if anything
///
/// the status line names the state; this says what the state means for the messages
/// below, which is a different sentence and the one somebody reading needs
fn stale(app: &App) -> Option<(String, Token)> {
    let waited = app.reconnecting_since.map(|since| since.elapsed().as_secs()).unwrap_or(0);
    let head = if waited >= 5 {
        format!("reconnecting for {waited}s")
    } else {
        "reconnecting".to_owned()
    };
    match &app.snapshot.connection {
        Connection::Reconnecting { resumable: true } => {
            Some((format!("{head} - the list may be behind"), Token::Warn))
        }
        // a fresh session means the events in the gap are gone for good, which is a
        // different thing to tell someone than "wait a moment"
        Connection::Reconnecting { resumable: false } => {
            Some((format!("{head} - some will not arrive"), Token::Warn))
        }
        Connection::Offline { .. } => {
            Some(("offline - nothing new will arrive".to_owned(), Token::Danger))
        }
        _ => None,
    }
}

/// how long somebody can be quiet and still be on the same breath, in seconds
const BREATH: i64 = 7 * 60;

/// whether a message belongs to the one above it: same person, close in time, and
/// neither of them the first in the channel
///
/// two messages with no clock to compare are never grouped, because guessing would put
/// words under the wrong name
fn grouped(index: usize, app: &App) -> bool {
    let Some(message) = app.snapshot.messages.get(index) else {
        return false;
    };
    let Some(before) = index.checked_sub(1).and_then(|at| app.snapshot.messages.get(at)) else {
        return false;
    };
    if message.author != before.author {
        return false;
    }
    match (before.at, message.at) {
        (Some(before), Some(now)) => now >= before && now - before <= BREATH,
        _ => false,
    }
}

/// a message as lines, without the marks the draw pass puts beside them
fn lines_of(
    app: &App,
    message: &MessageRow,
    color: Color,
    column: Column,
    // true when the message above is the same person's, close in time: the name is
    // already on screen, so only the words are drawn
    grouped: bool,
    // the message the cursor is on, which says when it was said even without a plate
    picked: bool,
) -> Vec<Said> {
    let theme = &app.theme;
    let measure = (column.measure - column.hang) as usize;
    let mut out: Vec<Said> = Vec::new();

    let mut state: Vec<Span<'static>> = Vec::new();
    if app.edit_target.as_deref() == Some(message.id.as_str()) {
        state.push(Span::styled("editing", theme.style(Token::Accent)));
    } else if message.failed {
        state.push(Span::styled(
            format!("{} not sent", theme.icons.failed),
            theme.bold(Token::Danger),
        ));
    } else if message.pending {
        state.push(Span::styled("sending", theme.style(Token::Muted)));
    } else if message.edited && !grouped {
        state.push(Span::styled(theme.icons.edited, theme.style(Token::Faint)));
    }
    let time = Span::styled(message.time.clone(), theme.style(Token::Faint));

    // the plate, the clock and how the message is doing, one after the other on one row
    let mut clock: Vec<Span<'static>> = Vec::new();
    if !grouped {
        let taken = cell_width(&message.time) + paint::width_of(&state) + 4;
        let room = measure.saturating_sub(taken);
        // with a tile beside it the name is only words. where there is no room for one the
        // name is the tile
        let name = if column.hang > 0 {
            Span::styled(fit(&message.author, room), Style::default().fg(color).add_modifier(Modifier::BOLD))
        } else {
            plate(app, &message.author, color, room)
        };
        let mut spans = vec![name, Span::raw(if column.hang > 0 { "  " } else { " " }), time];
        if !state.is_empty() {
            spans.push(Span::raw("  "));
            spans.append(&mut state);
        }
        out.push(Said::of(spans));
    } else {
        // with no plate to stand beside, the clock is at the end of the first line, and only
        // while the cursor is there. its place is kept so the words do not move under it
        clock.append(&mut state);
        if picked {
            if !clock.is_empty() {
                clock.push(Span::raw("  "));
            }
            clock.push(time);
        }
    }
    let head = out.len();

    // what a reply answers, over the reply, in the words it answered when they are here
    if let Some((id, author)) = &message.reply_to {
        let answered = app.snapshot.messages.iter().find(|row| &row.id == id);
        let hue = answered.map(|row| u64::from(row.author_hue));
        let mut spans = vec![Span::styled("\u{256d}\u{2500} ", theme.style(Token::Faint))];
        match answered {
            Some(row) => {
                spans.push(Span::styled(
                    format!("{author}  "),
                    Style::default().fg(person(app, author, hue)),
                ));
                let room = measure.saturating_sub(paint::width_of(&spans));
                let words = crate::markdown::spoken(&row.body, &row.names, |name, _| format!(":{name}:"));
                let words = crate::markdown::plain(&words);
                let words = if words.is_empty() { "a file".to_owned() } else { words };
                spans.push(Span::styled(fit(&words, room), theme.style(Token::Faint)));
            }
            None => spans.push(Span::styled(
                format!("replying to {author}"),
                theme.style(Token::Faint),
            )),
        }
        out.push(Said::of(spans));
    }

    // a message that is only a file has no words, and takes no row to say so
    let bare = message.body.trim().is_empty()
        && !(message.extras.is_empty() && message.attachments.is_empty() && message.medias.is_empty());
    if !bare {
        let kept = if grouped { cell_width(&message.time) + 2 } else { 0 };
        let first = measure.saturating_sub(kept.max(paint::width_of(&clock) + 2 * usize::from(grouped)));
        let body = crate::markdown::spoken(&message.body, &message.names, |name, id| {
            app.sharp.borrow_mut().emoji(id).unwrap_or_else(|| format!(":{name}:"))
        });
        let laid = if app.uncovered.contains(&message.id) { crate::markdown::lines_open } else { crate::markdown::lines_after };
        for line in laid(&body, theme, first, measure) {
            out.push(Said::of(line.spans));
        }
    }
    extras(app, message, color, measure, &mut out);
    grounded(theme, measure, &mut out);
    files(theme, message, measure, &mut out);
    pictures(app, message, measure, &mut out);
    reactions(app, message, measure, &mut out);
    if let Some(thread) = &message.thread_id
        && app.thread_open.is_none()
        && let Some(row) = app.snapshot.threads.iter().find(|row| &row.id == thread)
    {
        out.push(Said::of(vec![
            Span::styled(format!("{} ", theme.icons.thread), theme.style(Token::Info)),
            Span::styled(fit(&row.name, measure.saturating_sub(16)), theme.style(Token::Info)),
            Span::styled(
                format!("  {} opens it", app.keymap.keys_label(Binding::ThreadOpen)),
                theme.style(Token::Faint),
            ),
        ]));
    }
    if !clock.is_empty()
        && let Some(line) = out.get_mut(head)
        && paint::width_of(&line.spans) + paint::width_of(&clock) + 2 <= measure
    {
        line.right = clock;
    }
    out
}

/// put every run of lines that has a bar down its side - a card, or code - on a ground of
/// its own, as wide as the longest of them
fn grounded(theme: &Theme, measure: usize, out: &mut [Said]) {
    let barred = |said: &Said| said.spans.first().is_some_and(|span| span.content.starts_with('\u{258e}'));
    let ground = theme.wash(theme.color(Token::Info), theme.color(Token::Faint), 0.09);
    // code and a card one after the other are two things, and their bars are two colours
    let bar = |said: &Said| barred(said).then(|| said.spans[0].style.fg);
    for run in out.chunk_by_mut(|one, next| bar(one) == bar(next)) {
        if !barred(&run[0]) {
            continue;
        }
        let wide = run.iter().map(|said| paint::width_of(&said.spans)).max().unwrap_or(0);
        let wide = (wide + 2).max(24).min(measure);
        for said in run {
            let gap = wide.saturating_sub(paint::width_of(&said.spans));
            said.spans.push(Span::raw(" ".repeat(gap)));
            for span in &mut said.spans {
                span.style = span.style.bg(ground);
            }
        }
    }
}

/// an embed, a sticker or a poll, under the words it came with
fn extras(app: &App, message: &MessageRow, color: Color, measure: usize, out: &mut Vec<Said>) {
    const BAR: char = '\u{258e}';
    let theme = &app.theme;
    // the bars of one poll start in the same column, so their lengths can be compared
    let full = |ch: char| ch == '\u{2588}' || ch == '\u{2591}';
    let widest = message
        .extras
        .iter()
        .filter_map(|line| line.find(full).map(|at| cell_width(line[..at].trim_end())))
        .max()
        .unwrap_or(0);
    let mut in_card = false;
    let open = app.uncovered.contains(&message.id);
    for (place, extra) in message.extras.iter().map(|line| crate::markdown::card_line(line, open)).enumerate() {
        let extra = extra.as_str();
        if let Some(words) = extra.strip_prefix(BAR) {
            for line in wrap(words, measure.saturating_sub(3)) {
                let style = if in_card { theme.style(Token::Muted) } else { theme.bold(Token::Text) };
                in_card = true;
                out.push(Said {
                    spans: vec![
                        Span::styled("\u{258e} ", theme.style(Token::Info)),
                        Span::styled(line, style),
                    ],
                    ..Said::default()
                });
            }
            continue;
        }
        in_card = false;
        if let Some(question) = extra.strip_prefix("poll: ") {
            for (at, line) in wrap(question, measure.saturating_sub(6)).into_iter().enumerate() {
                out.push(Said::of(vec![
                    Span::styled(if at == 0 { "poll  " } else { "      " }, theme.style(Token::Faint)),
                    Span::styled(line, theme.bold(Token::Text)),
                ]));
            }
            continue;
        }
        if let Some(at) = extra.find(full) {
            let (name, rest) = extra.split_at(at);
            let end = rest.rfind(full).map(|last| last + '\u{2588}'.len_utf8()).unwrap_or(0);
            let (bar, share) = rest.split_at(end);
            let filled = bar.chars().filter(|ch| *ch == '\u{2588}').count();
            let cells = bar.chars().count();
            let filled = bar_now(app, message, place, filled).min(cells);
            let empty = cells - filled;
            if widest + 2 + bar.chars().count() + cell_width(share) <= measure {
                let name = name.trim_end();
                out.push(Said::of(vec![
                    Span::styled(name.to_owned(), theme.style(Token::Text)),
                    Span::raw(" ".repeat(widest + 2 - cell_width(name))),
                    Span::styled("\u{2501}".repeat(filled), Style::default().fg(color)),
                    Span::styled(
                        "\u{2501}".repeat(empty),
                        Style::default().fg(paint::mix(theme.paper(), theme.color(Token::Faint), 0.35)),
                    ),
                    Span::styled(share.to_owned(), theme.style(Token::Muted)),
                ]));
                continue;
            }
        }
        for line in wrap_kept(extra, measure) {
            out.push(Said::of(vec![Span::styled(line, theme.style(Token::Muted))]));
        }
    }
}

/// the files that came with it, the name first and the weight after
fn files(theme: &Theme, message: &MessageRow, measure: usize, out: &mut Vec<Said>) {
    for attachment in &message.attachments {
        // a long file name wraps under its own icon rather than running off the edge
        for (index, line) in wrap(attachment, measure.saturating_sub(2)).into_iter().enumerate() {
            let icon = if index == 0 { theme.icons.attachment } else { " " };
            let (name, weight) = match line.rfind(" (") {
                Some(at) => line.split_at(at),
                None => (line.as_str(), ""),
            };
            out.push(Said::of(vec![
                Span::styled(format!("{icon} "), theme.style(Token::Info)),
                Span::styled(name.to_owned(), theme.style(Token::Info)),
                Span::styled(weight.to_owned(), theme.style(Token::Faint)),
            ]));
        }
    }
}

/// the pictures, side by side, so a post of four screenshots reads as four pictures
/// rather than one and a promise of more
fn pictures(app: &App, message: &MessageRow, measure: usize, out: &mut Vec<Said>) {
    if message.medias.is_empty() {
        return;
    }
    let theme = &app.theme;
    let hidden = message.medias.iter().filter(|path| crate::app::hidden_file(path)).count();
    if hidden > 0 && app.covers(message) {
        let what = if message.medias.len() == 1 { "a hidden picture".to_owned() } else { format!("{} pictures, some hidden", message.medias.len()) };
        out.push(Said::of(vec![
            Span::styled("\u{2592} ", theme.style(Token::Info)),
            Span::styled(what, theme.style(Token::Text)),
            Span::styled(format!("  {} shows it", app.keymap.keys_label(Binding::OpenSelected)), theme.style(Token::Faint)),
        ]));
        return;
    }
    let count = message.medias.len().min(4);
    let gap = 1u16;
    let room = ((measure as u16).saturating_sub(gap * (count as u16).saturating_sub(1))
        / count as u16)
        .clamp(8, 72);
    // ten rows at most: a picture should sit in the conversation, not be it
    let tall = (room / 2).clamp(3, 10);
    let (rendered, why): (Vec<Option<Rc<crate::media::Rendered>>>, Vec<String>) = {
        let mut cache = app.media.borrow_mut();
        let rendered = message
            .medias
            .iter()
            .take(count)
            .map(|path| cache.get(path, room, tall))
            .collect();
        // the reason is read in the same breath as the miss, so a picture that is not on
        // screen can say why rather than shrugging at the reader
        let why = message
            .medias
            .iter()
            .take(count)
            .map(|path| cache.why(path).unwrap_or("not drawn yet").to_owned())
            .collect();
        (rendered, why)
    };
    let name = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    if rendered.iter().all(Option::is_none) {
        // nothing is drawn yet: say what each picture is and how to open it, rather than
        // leaving the message looking like it carried no pictures
        for (path, why) in message.medias.iter().take(count).zip(why.iter()) {
            let name = fit(&name(path), measure / 2);
            let said = format!("{why}, {} opens it", app.keymap.keys_label(Binding::OpenSelected));
            let room = measure.saturating_sub(cell_width(&name) + 4);
            // one word on a line of its own is a line the conversation could have had
            let said = if cell_width(&said) > room && cell_width(&said) <= room + 3 {
                said.trim_end_matches(" it").to_owned()
            } else {
                said
            };
            let mut lines = wrap(&said, room.max(12)).into_iter();
            out.push(Said::of(vec![
                Span::styled("\u{25a8} ", theme.style(Token::Info)),
                Span::styled(name.clone(), theme.style(Token::Text)),
                Span::styled(
                    format!("  {}", lines.next().unwrap_or_default()),
                    theme.style(Token::Faint),
                ),
            ]));
            for line in lines {
                out.push(Said::of(vec![
                    Span::raw(" ".repeat(cell_width(&name) + 4)),
                    Span::styled(line, theme.style(Token::Faint)),
                ]));
            }
        }
    } else {
        let names: Vec<String> =
            message.medias.iter().take(count).map(|path| name(path)).collect();
        let marks: Vec<Option<u16>> = rendered
            .iter()
            .zip(&message.medias)
            .map(|(drawn, path)| app.sharp.borrow_mut().mark(path, drawn.as_ref()?))
            .collect();
        for line in picture_rows(&rendered, &marks, &names, room, theme) {
            out.push(Said::of(line.spans));
        }
    }
    // the cap is four pictures, so a message with more says how many it did not draw
    // rather than looking like it carried four
    let left = message.medias.len().saturating_sub(count);
    if left > 0 {
        out.push(Said::of(vec![Span::styled(
            format!(
                "and {left} more {}, {} opens the message",
                if left == 1 { "picture" } else { "pictures" },
                app.keymap.keys_label(Binding::OpenSelected),
            ),
            theme.style(Token::Faint),
        )]));
    }
}

/// the rows that draw a message's pictures side by side
///
/// a picture that has not been drawn yet keeps its column, so the ones beside it do not
/// jump about as they arrive
pub(super) fn picture_rows(
    images: &[Option<impl std::borrow::Borrow<crate::media::Rendered>>],
    marks: &[Option<u16>],
    names: &[String],
    room: u16,
    theme: &Theme,
) -> Vec<ratatui::text::Line<'static>> {
    let drawn: Vec<Option<Vec<ratatui::text::Line<'static>>>> =
        images
        .iter()
        .enumerate()
        .map(|(at, image)| image.as_ref().map(|image| image.borrow().marked(marks.get(at).copied().flatten())))
        .collect();
    let rows = drawn.iter().flatten().map(Vec::len).max().unwrap_or(0);
    (0..rows)
        .map(|row| {
            let mut spans = Vec::new();
            for (index, lines) in drawn.iter().enumerate() {
                if index > 0 {
                    spans.push(Span::raw(" "));
                }
                let wide = images[index].as_ref().map(|image| image.borrow().width).unwrap_or(room);
                match lines {
                    Some(lines) => match lines.get(row) {
                        Some(line) => spans.extend(line.spans.iter().cloned()),
                        // a shorter picture leaves its columns empty rather than pulling
                        // the next one left and breaking the row
                        None => spans.push(Span::raw(" ".repeat(wide as usize))),
                    },
                    None => {
                        let name = names.get(index).cloned().unwrap_or_default();
                        let words =
                            if row == 0 { fit(&format!("[{name}]"), room as usize) } else { String::new() };
                        let gap = (room as usize).saturating_sub(cell_width(&words));
                        spans.push(Span::styled(words, theme.style(Token::Faint)));
                        spans.push(Span::raw(" ".repeat(gap)));
                    }
                }
            }
            ratatui::text::Line::from(spans)
        })
        .collect()
}

/// how much of the bar on a line of a poll is full, when there is one
fn bar_cells(line: &str) -> Option<usize> {
    line.contains(['\u{2588}', '\u{2591}']).then(|| line.chars().filter(|ch| *ch == '\u{2588}').count())
}

/// and how much of it is on the way there
fn bar_now(app: &App, message: &MessageRow, at: usize, cells: usize) -> usize {
    app.motion.to(&format!("bar:{}:{at}", message.id), cells as f32, 480.0).round() as usize
}

/// how new the count on a reaction is, from one down to nothing. on a message that was here
/// before, one nobody had given yet starts from none
fn fresh(app: &App, message: &MessageRow, reaction: &str, known: bool) -> f32 {
    let (name, count) = reaction.rsplit_once(' ').unwrap_or((reaction, ""));
    let count = count.parse().unwrap_or(1.0f32);
    let first = if known { 0.0 } else { count };
    let shown = app.motion.from(&format!("chip:{}:{name}", message.id), first, count, 520.0);
    ((count - shown).abs()).min(1.0)
}

/// what people thought of it, as chips that go onto another line rather than off the edge
fn reactions(app: &App, message: &MessageRow, measure: usize, out: &mut Vec<Said>) {
    let theme = &app.theme;
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (at, reaction) in message.reactions.iter().enumerate() {
        let (name, count) = reaction.rsplit_once(' ').unwrap_or((reaction, ""));
        let picture = message.reaction_ids.get(at).and_then(Option::as_ref).and_then(|id| app.sharp.borrow_mut().emoji(id));
        let name = picture.as_deref().unwrap_or(name);
        let wide = cell_width(name) + cell_width(count) + 3;
        if !spans.is_empty() && paint::width_of(&spans) + 1 + wide > measure {
            out.push(Said::of(std::mem::take(&mut spans)));
        }
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
        }
        let words = theme.color(Token::Info);
        let new = fresh(app, message, reaction, true);
        let chip = Style::default().bg(theme.wash(words, words, 0.18 + 0.32 * new));
        let count_in = paint::mix(words, theme.color(Token::TextStrong), new);
        spans.push(Span::styled(format!(" {name} "), chip.fg(theme.color(Token::Text))));
        spans.push(Span::styled(format!("{count} "), chip.fg(count_in).add_modifier(Modifier::BOLD)));
    }
    if !spans.is_empty() {
        out.push(Said::of(spans));
    }
}

/// who is typing, with three dots that take turns
pub(super) fn typing(buf: &mut Buffer, app: &App, area: Rect, column: Column) {
    let theme = &app.theme;
    if app.snapshot.typing.is_empty() {
        return;
    }
    let mut dots = Vec::new();
    for dot in 0..3 {
        let light = app.motion.breath(1100.0, dot as f32 * 0.16);
        let color = paint::mix(theme.color(Token::Border), theme.color(Token::Text), light);
        dots.push(Span::styled("\u{2022}", Style::default().fg(color)));
    }
    let mut spans = Vec::new();
    let people: Vec<&str> = app
        .snapshot
        .typing
        .iter()
        .map(|line| line.strip_suffix(" is typing").unwrap_or(line))
        .collect();
    let words = |text: &str| Span::styled(text.to_owned(), theme.style(Token::Muted));
    // the dots are where the next plate will be, and what is left after them is what the
    // sentence has to fit in
    let start = area.x + column.text;
    let from = (start + 4).max(start + column.hang);
    let room = area.right().saturating_sub(from) as usize;
    if people.len() > 3 {
        spans.push(words("several people are typing"));
    } else {
        for (index, name) in people.iter().enumerate() {
            if index > 0 {
                spans.push(words(if index + 1 == people.len() { " and " } else { ", " }));
            }
            spans.push(Span::styled(
                fit(name, 20),
                Style::default().fg(person(app, name, None)),
            ));
        }
        spans.push(words(if people.len() == 1 { " is typing" } else { " are typing" }));
        // a sentence cut in the middle ends on "and" and nothing after it, so when the names do
        // not fit the rest of them become a count rather than a cut
        if paint::width_of(&spans) > room {
            let first = people.first().copied().unwrap_or_default();
            let rest = if people.len() > 1 {
                format!(" and {} more are typing", people.len() - 1)
            } else {
                " is typing".to_owned()
            };
            spans = vec![
                Span::styled(fit(first, 20), Style::default().fg(person(app, first, None))),
                words(&rest),
            ];
            if paint::width_of(&spans) > room {
                let many = format!("{} people are typing", people.len());
                spans = vec![words(&fit(&many, room))];
            }
        }
    }
    paint::write(buf, start, area.y, from, &dots);
    paint::write(buf, from, area.y, area.right(), &spans);
    let shown = app.motion.enter("typing", 220.0);
    paint::veil(buf, area, theme.paper(), 1.0 - shown);
}

/// something janem has to say, on a card that slides in under the header and leaves by
/// itself. it covers the oldest thing on screen rather than the newest
pub(super) fn notice(buf: &mut Buffer, app: &App, area: Rect) -> bool {
    let Some(said) = &app.notice else {
        return false;
    };
    let theme = &app.theme;
    let most = (area.width as usize).saturating_sub(8).min(72);
    let wrapped = wrap(said, most);
    let mut lines: Vec<String> = wrapped.iter().take(4).cloned().collect();
    if wrapped.len() > lines.len()
        && let Some(last) = lines.last_mut()
    {
        // the card holds four lines. the last of them ends in a mark that there is more,
        // rather than stopping mid-sentence as if that were the whole of it
        last.push('\u{2026}');
    }
    let wide = lines.iter().map(|line| cell_width(line)).max().unwrap_or(0) as u16 + 4;
    let tall = lines.len() as u16 + 2;
    // the edge says which kind of news this is: a card that something worked and a card
    // that something did not should not look the same
    let edge = match app.notice_kind {
        crate::app::Notice::Wrong => Token::Danger,
        crate::app::Notice::Done => Token::Info,
        crate::app::Notice::Said => Token::Accent,
    };
    if area.height < tall || area.width < wide + 1 {
        // there is no room for a card. the news goes on one line at the top instead, cut
        // to what fits and in the colour of its kind, because news said nowhere is worse
        // than news that covers the oldest line for the few seconds it is up
        if area.height > 0 && area.width > 6 {
            let one = fit(said, area.width.saturating_sub(2) as usize);
            paint::write(buf, area.x + 1, area.y, area.right(), &[Span::styled(one, theme.style(edge))]);
            return true;
        }
        return false;
    }
    let shown = app.motion.enter(&format!("notice:{said}"), 200.0);
    // the last quarter second is the way out
    let left = crate::app::NOTICE_LIFE.saturating_sub(app.notice_since.elapsed()).as_secs_f32();
    let shown = if app.motion.on() { shown.min((left / 0.25).clamp(0.0, 1.0)) } else { shown };
    let late = ((1.0 - shown) * 6.0).round() as u16;
    let card = Rect {
        x: area.right().saturating_sub(wide + 1) + late,
        y: area.y,
        width: wide.saturating_sub(late),
        height: tall,
    };
    // the mouse has to know where it went, or a click on the card lands on a message the
    // person cannot see
    let mut regions = app.regions.get();
    regions.notice_card = Some(card);
    app.regions.set(regions);
    paint::frame(buf, theme, card, theme.color(edge));
    for (row, line) in lines.iter().enumerate() {
        let y = card.y + 1 + row as u16;
        paint::write(
            buf,
            card.x + 2,
            y,
            card.right().saturating_sub(1),
            &[Span::styled(line.clone(), theme.style(Token::TextStrong))],
        );
    }
    paint::veil(buf, card, theme.paper(), 1.0 - shown);
    true
}

/// news the conversation had no room to say, in the foot of the window
///
/// the foot is drawn at every size, so it is where the news goes when neither the card nor
/// the line over the conversation has anywhere to be: a window too short for both, or one
/// whose conversation is not on screen at all
pub(super) fn notice_in_foot(buf: &mut Buffer, app: &App, area: Rect) {
    let Some(said) = &app.notice else {
        return;
    };
    if area.height == 0 || area.width < 8 {
        return;
    }
    let theme = &app.theme;
    let edge = match app.notice_kind {
        crate::app::Notice::Wrong => Token::Danger,
        crate::app::Notice::Done => Token::Info,
        crate::app::Notice::Said => Token::Accent,
    };
    // the dot at the start of the foot is how the connection is going, and that is the one
    // thing the news does not get to cover: everything after it is the news's
    let after = area.x.saturating_add(2);
    paint::fill(buf, Rect { x: after, width: area.width.saturating_sub(2), ..area }, theme.color(Token::Surface));
    // the foot is where a person looks for the keys, so it keeps them: the news takes what
    // it needs from the left and the way to the keys stays at the far end
    let keys = format!("{} keys", app.keymap.keys_label(crate::keymap::Binding::Help));
    let keys_wide = cell_width(&keys) as u16;
    let room = area.width.saturating_sub(4 + keys_wide + 2).max(8);
    let one = fit(said, room as usize);
    paint::write(buf, after + 1, area.y, area.right(), &[Span::styled(one, theme.style(edge))]);
    if area.width > keys_wide + 4 {
        paint::write(
            buf,
            area.right().saturating_sub(keys_wide + 1),
            area.y,
            area.right(),
            &[Span::styled(keys, theme.style(Token::Faint))],
        );
    }
}

/// the one line a narrow screen gets about the call it is sitting in
///
/// the channel list holds this on a wide screen, and it is the only place the keys for
/// leaving a call are written down, so a narrow screen needs its own copy
pub(super) fn call_strip(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    let name = app
        .voice
        .as_ref()
        .and_then(|id| app.snapshot.channels.iter().find(|channel| &channel.id == id))
        .map(|channel| channel.name.clone())
        .unwrap_or_else(|| "call".to_owned());
    // the way out comes straight after the name, because a line this short can end up
    // clipped and the thing it can least afford to lose is how to leave
    let mut spans = vec![
        Span::styled(format!(" {} {name} ", theme.icons.voice_channel), theme.style(Token::Ok)),
        Span::styled("m mute  v leave", theme.style(Token::Text)),
    ];
    let mut extras = Vec::new();
    if let Some(why) = app.hushed() {
        extras.push(("  ", Token::Danger));
        extras.push((why, Token::Danger));
    } else if app.mic_open {
        extras.push(("  mic open", Token::Ok));
    }
    if app.sharing {
        extras.push(("  sharing", Token::Info));
    }
    if app.camera {
        extras.push(("  camera on", Token::Info));
    }
    for (text, token) in extras {
        if paint::width_of(&spans) + cell_width(text) <= area.width as usize {
            spans.push(Span::styled(text, theme.style(token)));
        }
    }
    paint::write(buf, area.x, area.y, area.right(), &spans);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_is_the_last_message_that_fits_whole_in_the_window() {
        // three messages starting on lines 0, 5 and 12 of 20
        let opens = [0, 5, 12];
        let total = 20;
        assert_eq!(floor(&opens, total, 20), 0, "everything fits, so the floor is the first message");
        assert_eq!(floor(&opens, total, 15), 1, "the second fits and the third does not");
        assert_eq!(floor(&opens, total, 8), 2);
        assert_eq!(floor(&opens, total, 5), 2, "nothing fits whole, so it is the last message");
        assert_eq!(floor(&[], 0, 5), 0, "no messages is no floor to find");
    }

    #[test]
    fn half_a_page_walks_through_a_message_taller_than_the_window_first() {
        // one message of ten lines in a window of six
        let memory = Memory { height: 6, lengths: vec![10], ..Memory::default() };
        assert_eq!(memory.half_page(0, None, false), (0, Some(2)), "up from nothing goes into it");
        assert_eq!(memory.half_page(0, Some(0), true), (0, Some(3)), "and down from its start");
        assert_eq!(
            memory.half_page(0, Some(5), true),
            (0, None),
            "at its end there is nowhere down to go, and it does not leave the message"
        );
    }

    #[test]
    fn half_a_page_between_short_messages_moves_one_and_stops_at_the_ends() {
        let memory = Memory { height: 6, lengths: vec![2, 2, 2], ..Memory::default() };
        assert_eq!(memory.half_page(1, None, true), (2, None), "half a page down is the next message");
        assert_eq!(memory.half_page(1, None, false), (0, None), "and up is the one before it");
        assert_eq!(memory.half_page(2, None, true), (2, None), "the last message is the end");
        assert_eq!(memory.half_page(0, None, false), (0, None), "and the first is the top");
    }

    #[test]
    fn the_window_never_settles_past_the_end_of_the_conversation() {
        let app = App::new(Theme::default());
        // nothing has been drawn yet, so there is no message to remember the window against
        let spans: Vec<(usize, usize)> = Vec::new();
        assert_eq!(settle(&app, &spans, 5, 10, 4), 5, "a target inside the conversation is where it sits");
        assert_eq!(settle(&app, &spans, 20, 10, 4), 10, "and one past the bottom is the bottom");
    }

    /// one message row with only the parts these tests read filled in. every field is named
    /// on purpose: a field added to `MessageRow` stops this compiling, which is the loud way
    /// to find out that a row is not what it was
    fn row(id: &str, author: &str, at: Option<i64>) -> MessageRow {
        MessageRow {
            id: id.to_owned(),
            author: author.to_owned(),
            author_id: String::new(),
            mine: false,
            initials: String::new(),
            author_hue: 0,
            time: String::new(),
            at,
            body: String::new(),
            written: None,
            can_edit: false,
            edited: false,
            pinned: false,
            mentions_me: false,
            pending: false,
            failed: false,
            reactions: Vec::new(),
            reacted: Vec::new(),
            attachments: Vec::new(),
            poll_answers: Vec::new(),
            extras: Vec::new(),
            medias: Vec::new(),
            attachment_urls: Vec::new(),
            attachment_is_image: false,
            thread_id: None,
            reply_to: None,
            face: None,
            names: Vec::new(),
            reaction_ids: Vec::new(),
            reactions_mine: Vec::new(),
        }
    }

    #[test]
    fn a_message_with_nothing_above_it_is_never_grouped() {
        let app = App::new(Theme::default());
        assert!(!grouped(0, &app), "an empty conversation has nothing to group");
    }

    #[test]
    fn messages_group_by_who_and_when_and_never_across_a_missing_clock() {
        let mut app = App::new(Theme::default());
        app.snapshot.messages = vec![
            row("1", "agn", Some(1_000)),
            row("2", "agn", Some(1_060)),
            row("3", "agn", Some(1_060 + BREATH + 1)),
            row("4", "zoe", Some(1_060 + BREATH + 2)),
            row("5", "zoe", None),
            row("6", "zoe", Some(1_000)),
        ];
        assert!(!grouped(0, &app), "the first message in a channel is never grouped");
        assert!(grouped(1, &app), "a minute later, by the same person");
        assert!(!grouped(2, &app), "past the breath, so the name goes back on");
        assert!(!grouped(3, &app), "somebody else's message is never a group");
        assert!(!grouped(4, &app), "a message with no clock is not put under one");
        assert!(!grouped(5, &app), "and nothing is put under a message with no clock");
    }

    #[test]
    fn what_is_new_says_how_much_and_who_said_the_last_of_it() {
        let mut app = App::new(Theme::default());
        app.snapshot.messages =
            vec![row("1", "agn", None), row("2", "agn", None), row("3", "zoe", None)];
        assert_eq!(new_since(&app, 2), "one new message from zoe");
        assert_eq!(new_since(&app, 1), "2 new since you were last here, zoe last");
        assert_eq!(new_since(&app, 3), "0 new since you were last here, zoe last", "nothing new is not one");
    }

    #[test]
    fn the_conversation_in_a_narrow_pane_draws_and_does_not_fall_over() {
        // twenty columns is under the gate the whole screen is drawn behind, and a message is
        // drawn with a mark, two cells of gutter and the words in whatever is left of that
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);
        messages(&mut buf, &app, area, Column::of(20));
        // and a pane of one column, where every one of those cells has gone
        messages(&mut buf, &app, Rect::new(0, 0, 4, 6), Column::of(4));
        assert_eq!(buf.area, area, "the conversation is drawn inside the pane it was given");
    }
}
