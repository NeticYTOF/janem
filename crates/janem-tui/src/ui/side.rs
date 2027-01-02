//! The lists either side of the conversation: the servers, the channels of the one that is
//! open or a forum's posts, and the people.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::{fit, person};
use crate::app::{App, ChannelRow, Connection, Pane};
use crate::keymap::Binding;
use crate::paint::{self, Row};
use crate::theme::{Theme, Token};

/// the first row of a pane: what the pane is a list of. air under it tells it from the list,
/// so there is no line to box it in
fn title(buf: &mut Buffer, app: &App, area: Rect, pane: Pane, words: &str, keys: bool) {
    let theme = &app.theme;
    let room = (area.width as usize).saturating_sub(4);
    let lit = app.motion.to(&format!("title:{pane:?}"), f32::from(keys), if keys { 90.0 } else { 260.0 });
    let tone = paint::mix(theme.color(Token::TextStrong), theme.color(Token::Accent), lit);
    let style = Style::default().fg(tone).add_modifier(Modifier::BOLD);
    if !words.is_empty() {
        // the list the keys are in wears the look's mark, so where you are is never a guess
        let words = if keys {
            let mark = theme.look().recipe().mark;
            let said = fit(words, room.saturating_sub(2));
            [Span::styled(format!("{mark} {said}"), style)]
        } else {
            [Span::styled(fit(words, room), style)]
        };
        paint::write(buf, area.x + 2, area.y, area.right(), &words);
    }
}

/// the line down one side of a list, between it and the pane beside it. the row that is
/// filled stops at it
fn edge(buf: &mut Buffer, app: &App, area: Rect, x: u16, pane: Pane, pulled: bool) {
    let plane = app.theme.color(Token::Surface);
    // quiet enough to divide without being looked at, until it is being pulled
    let color = if pulled { app.theme.color(Token::Accent) } else { paint::mix(app.theme.paper(), app.theme.color(Token::Border), 0.45) };
    // when the keys come to a list a light goes down the side of it, once
    let keys = holds(app, pane);
    let run = app.motion.to(&format!("edge:{pane:?}"), f32::from(keys), if keys { 520.0 } else { 0.0 });
    let run = if keys && run < 1.0 { Some(run) } else { None };
    for y in area.top()..area.bottom() {
        let color = run.map_or(color, |run| {
            let far = (f32::from(y - area.y) - run * f32::from(area.height)).abs();
            let near = (1.0 - far / (f32::from(area.height) / 4.0)).max(0.0);
            paint::mix(color, app.theme.color(Token::Accent), near * (1.0 - run * run))
        });
        let cell = &mut buf[(x, y)];
        // the thumb of a long list runs on the same line and is what that part of it says
        if cell.symbol() != paint::THUMB {
            cell.reset();
            cell.set_symbol(paint::upright()).set_fg(color).set_bg(plane);
        }
    }
}

/// whether the keys are in this list. under a popup they are in the popup, and only one row
/// on the screen is ever filled with saffron
fn holds(app: &App, pane: Pane) -> bool {
    app.focus == pane && app.overlay.is_none()
}

/// what is left of a pane under its title, and under a row of air when there is one to spare
fn body(area: Rect) -> Rect {
    let top = super::grid::title(area.height);
    Rect { y: area.y + top, height: area.height - top, ..area }
}

/// where each entry of a list landed, for the mouse, which only knows rows
fn landed(owners: &[Option<usize>], count: usize, offset: usize, area: Rect) -> Vec<Option<(u16, u16)>> {
    let mut rows = vec![None; count];
    for (item, owner) in owners.iter().enumerate().skip(offset).take(area.height as usize) {
        if let Some(owner) = owner {
            let y = area.y + (item - offset) as u16;
            rows[*owner] = Some((y, y));
        }
    }
    rows
}

/// a count of what is waiting for you, in the colour that means you, bright for a moment
/// when it changes. it is not filled: the only filled row is the one the keys are on
fn badge(app: &App, key: &str, count: u32) -> Span<'static> {
    let shown = app.motion.to(&format!("badge:{key}"), count as f32, 700.0);
    let fresh = ((count as f32 - shown).abs() / (count.max(1) as f32)).min(1.0);
    let color = paint::mix(app.theme.color(Token::Accent), app.theme.color(Token::TextStrong), fresh);
    Span::styled(count.to_string(), Style::default().fg(color).add_modifier(Modifier::BOLD))
}

/// one row of the rail: what it draws, and which servers it stands for
struct RailEntry {
    /// the row itself, which for a folder carries the counts of everything inside it
    row: crate::app::GuildRow,
    /// the server a click on this row selects
    first: usize,
    /// the servers this row stands for
    inside: Vec<usize>,
    /// whether the row is a server under an open folder, which is drawn a step in
    under: bool,
    /// a folder's disclosure marker, pointing at its servers when they are showing
    caret: Option<char>,
    /// the colour the folder was given, which its marker wears
    color: Option<u32>,
}

impl RailEntry {
    /// whether the server being read is one of this row's
    fn holds(&self, index: usize) -> bool {
        self.inside.contains(&index)
    }
}

/// the rail's rows: the account's folders when it has any, the plain server list when it
/// does not
///
/// discord keeps the rail's order in the same list as its grouping, so the folders are
/// the order. a folder with no id and one server in it is a server that is not in a
/// folder, and it draws as itself so an ungrouped rail looks exactly as it did
fn rail(app: &App) -> Vec<RailEntry> {
    let plain = || {
        app.snapshot
            .guilds
            .iter()
            .enumerate()
            .map(|(index, guild)| RailEntry {
                row: guild.clone(),
                first: index,
                inside: vec![index],
                under: false,
                caret: None,
                color: None,
            })
            .collect::<Vec<_>>()
    };
    if app.folders.is_empty() {
        return plain();
    }
    // the folders say nothing about the dms, which are above every server
    let mut out: Vec<RailEntry> = plain();
    out.retain(|entry| entry.row.id == "dm");
    let mut placed: std::collections::HashSet<usize> = out.iter().map(|entry| entry.first).collect();
    for folder in &app.folders {
        let inside: Vec<usize> = folder
            .guilds
            .iter()
            .filter_map(|id| app.snapshot.guilds.iter().position(|guild| &guild.id == id))
            .collect();
        if inside.is_empty() {
            continue;
        }
        for index in &inside {
            placed.insert(*index);
        }
        let first = app.snapshot.guilds[inside[0]].clone();
        let alone = folder.id.is_none() && inside.len() == 1;
        let row = if alone {
            first
        } else {
            crate::app::GuildRow {
                id: folder.id.clone().unwrap_or_else(|| first.id.clone()),
                name: folder
                    .name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| format!("{} servers", inside.len())),
                unread: inside.iter().map(|at| app.snapshot.guilds[*at].unread).sum(),
                mentions: inside.iter().map(|at| app.snapshot.guilds[*at].mentions).sum(),
            }
        };
        // a folder shows the servers inside it under its own row until somebody closes it,
        // and the folder row keeps the place and the counts of everything in it
        let open = folder
            .id
            .as_deref()
            .is_some_and(|id| !app.closed_folders.iter().any(|closed| closed == id));
        // a folder says which way it is with a caret in its own row, the way a tree
        // does, and the counts stay where they are: the count is what a folder row is for
        let caret = (!alone).then_some(if open { '\u{25be}' } else { '\u{25b8}' });
        if !alone && open {
            out.push(RailEntry {
                row,
                first: inside[0],
                inside: Vec::new(),
                under: false,
                caret,
                color: folder.color,
            });
            for index in &inside {
                out.push(RailEntry {
                    row: app.snapshot.guilds[*index].clone(),
                    first: *index,
                    inside: vec![*index],
                    under: true,
                    caret: None,
                color: None,
                });
            }
            continue;
        }
        out.push(RailEntry { row, first: inside[0], inside, under: false, caret, color: folder.color });
    }
    // a server the folders do not mention still has to be reachable
    for (index, guild) in app.snapshot.guilds.iter().enumerate() {
        if !placed.contains(&index) {
            out.push(RailEntry {
                row: guild.clone(),
                first: index,
                inside: vec![index],
                under: false,
                caret: None,
                color: None,
            });
        }
    }
    out
}

/// where the server list goes from here: the next row that can be read, the way the rows are
/// drawn, so the keys never go anywhere the eye does not. a closed folder is one row
pub(crate) fn walk(app: &App, delta: isize) -> Option<usize> {
    let rows: Vec<RailEntry> = rail(app).into_iter().filter(|entry| !entry.inside.is_empty()).collect();
    let here = rows.iter().position(|entry| entry.holds(app.guild_index));
    let last = rows.len().checked_sub(1)?;
    let next = here.map_or(0, |here| here.saturating_add_signed(delta).min(last));
    // staying on a closed folder stays on the server that was being read in it
    Some(if here == Some(next) { app.guild_index } else { rows[next].first })
}

/// a server in two letters, for a rail with no room for names: the first of its first two
/// words, or the first two of the only one
fn initials(name: &str) -> String {
    let mut words = name.split(|ch: char| !ch.is_alphanumeric()).filter(|word| !word.is_empty());
    let letters: String = match (words.next(), words.next()) {
        (Some(one), Some(two)) => one.chars().take(1).chain(two.chars().take(1)).collect(),
        (Some(one), None) => one.chars().take(2).collect(),
        _ => name.chars().take(1).collect(),
    };
    letters.to_lowercase()
}

/// every server, the open one lit: by name, or by its initials when the rail is narrow
pub(super) fn guilds(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    if area.width == 0 {
        app.guild_rows.borrow_mut().clear();
        return;
    }
    let focused = holds(app, Pane::Guilds);
    let short = super::grid::initials(area.width);
    let plane = theme.color(Token::Surface);
    paint::fill(buf, area, plane);
    title(buf, app, area, Pane::Guilds, if short { "" } else { "servers" }, focused);
    let inner = body(area);
    let entries = rail(app);
    let mut rows: Vec<Row> = Vec::new();
    let mut owners = Vec::new();
    let mut selected = None;
    // the folder the rows are under, and how far under it
    let (mut folder, mut under) = (0, 0);
    for (at, entry) in entries.iter().enumerate() {
        if entry.under {
            under += 1;
        } else {
            (folder, under) = (entries.get(at + 1).filter(|next| next.under).map_or(at, |next| next.first), 0);
        }
        let veiled = if entry.under { app.motion.unfold(&format!("folder:{folder}"), under - 1) } else { 0.0 };
        let guild = &entry.row;
        let here = entry.holds(app.guild_index);
        if here {
            selected = Some(rows.len());
        }
        // most servers have something new in them most of the time, so that is a step of tone
        // and no more. bold is for the one that is open
        let style = if here {
            theme.bold(Token::TextStrong)
        } else if guild.unread > 0 || guild.mentions > 0 {
            theme.style(Token::Text)
        } else {
            theme.style(Token::Faint)
        };
        let mut right = Vec::new();
        if guild.mentions > 0 {
            right.push(badge(app, &guild.id, guild.mentions));
        } else if guild.id == "dm" && guild.unread > 0 {
            // a dm is a person waiting, not a channel with chatter, so its count is
            // worth a number: a coloured word does not say one person or four
            right.push(badge(app, &guild.id, guild.unread));
        }
        let mut left = Vec::new();
        // a server under an open folder sits a step in, so the folder reads as the
        // thing the servers belong to
        if entry.under && !short {
            left.push(Span::raw("  "));
        }
        if let Some(caret) = entry.caret {
            let color = entry.color.map(|color| {
                Color::Rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
            });
            let color = color.map(|color| paint::legible(color, theme.paper(), theme.color(Token::TextStrong)));
            let style = Style::default().fg(color.unwrap_or(theme.color(Token::Faint)));
            let gap = if short { "" } else { " " };
            left.push(Span::styled(format!("{caret}{gap}"), style));
        }
        if short {
            // the marker takes one of the two cells, so a folder is one letter
            let room = 2 - paint::width_of(&left);
            let letters: String = initials(&guild.name).chars().take(room).collect();
            left.push(Span::styled(letters, style));
            if guild.mentions.max(guild.unread) > 99 {
                right.clear();
            }
            rows.push(Row { left, right, key: guild.id.clone(), quiet: here, veiled, ..Row::default() });
            owners.push(Some(entry.first));
            continue;
        }
        let base = (area.width as usize).saturating_sub(4 + paint::width_of(&left));
        let name = plain(&guild.name);
        // in a tight list the count gives way before the name is cut: a stub of a name beside
        // a number is worse than the name on its own
        if !right.is_empty() && base < 14 && paint::width_of(&right) + name.chars().count() >= base {
            right.clear();
        }
        left.push(Span::styled(fit(name, base.saturating_sub(room_for(&right))), style));
        rows.push(Row { left, right: off_the_edge(right), key: guild.id.clone(), quiet: here, veiled, ..Row::default() });
        owners.push(Some(entry.first));
        // people and servers are two different things to look for
        if guild.id == "dm" && super::grid::title(area.height) > 1 {
            rows.push(Row { inert: true, ..Row::default() });
            owners.push(None);
        }
    }
    let offset = paint::list(buf, app, "guilds", inner, &rows, selected, focused, plane);
    edge(buf, app, area, area.right() - 1, Pane::Guilds, false);
    // the owners are guild indices, so the table is as long as the server list, not as
    // long as the rows: a folder row owns the first server inside it
    *app.guild_rows.borrow_mut() = landed(&owners, app.snapshot.guilds.len(), offset, inner);
}

/// what a row says about unread threads: nothing, the glyph, or the glyph and how many
///
/// one thread and four threads are different reasons to open a channel, so the count is
/// there when there is more than one to count
fn thread_badge(theme: &Theme, waiting: u32) -> String {
    match waiting {
        0 => String::new(),
        1 => theme.icons.thread.to_owned(),
        n => format!("{}{n}", theme.icons.thread),
    }
}

/// a channel's name without the emoji, the lines and the dots servers put in front of it: every
/// server has its own, and a column of them is a mess. the title still has all of it
pub(crate) fn plain(name: &str) -> &str {
    let bare = name.trim_start_matches(|ch: char| !ch.is_alphanumeric());
    let bare = bare.trim_end_matches(|ch: char| !ch.is_alphanumeric() && !ch.is_ascii_punctuation());
    if bare.is_empty() { name } else { bare }
}

/// a category's name, said rather than shouted: nearly every server writes them in capitals
fn spoken(name: &str) -> String {
    let bare = plain(name);
    if bare.chars().any(char::is_lowercase) { bare.to_owned() } else { bare.to_lowercase() }
}

/// a cell of air between what is at the end of a row and the line beside the list
fn off_the_edge(mut right: Vec<Span<'static>>) -> Vec<Span<'static>> {
    if !right.is_empty() {
        right.push(Span::raw(" "));
    }
    right
}

/// what is waiting in a channel, against the right edge so a column of them can be read
fn waiting(app: &App, key: &str, threads: u32, mentions: u32, unread: bool) -> Vec<Span<'static>> {
    let theme = &app.theme;
    let mut out = Vec::new();
    let tail = if mentions > 0 {
        Some(badge(app, key, mentions))
    } else if unread {
        // the name is bright and bold, which says it. a dot beside it would say it twice, on
        // nearly every row
        None
    } else {
        // one mark to a row, and the channel's own news says more than its threads'
        Some(thread_badge(theme, threads)).filter(|said| !said.is_empty()).map(|said| Span::styled(said, theme.style(Token::Info)))
    };
    out.extend(tail);
    out
}

/// what a channel is, in one cell
pub(super) fn glyph(theme: &Theme, channel: &ChannelRow) -> &'static str {
    if channel.closed {
        // a room this account may not view: the mark says so before the name is read
        theme.icons.closed_channel
    } else if channel.is_stage {
        // a stage is a voice channel nobody may talk in: the mark says which it is before
        // the row is read
        theme.icons.stage_channel
    } else if channel.is_voice {
        theme.icons.voice_channel
    } else if channel.is_forum {
        theme.icons.forum_channel
    } else if channel.is_group {
        // a dm with several people in it, which the name alone does not say
        theme.icons.group_channel
    } else if channel.is_news {
        // a channel the server posts in reads as one at a glance rather than only by name
        theme.icons.announcement_channel
    } else {
        theme.icons.text_channel
    }
}

/// the channel list, or a forum's posts when one is open
pub(super) fn channels(buf: &mut Buffer, app: &App, area: Rect) {
    if area.width == 0 {
        app.channel_rows.borrow_mut().clear();
        app.post_rows.borrow_mut().clear();
        return;
    }
    let plane = app.theme.color(Token::Surface);
    paint::fill(buf, area, plane);
    if app.forum.is_some() {
        posts(buf, app, area, plane);
    } else {
        channel_list(buf, app, area, plane);
    }
    // the edge between the list and the conversation can be pulled, and says so while it
    // is being pulled
    edge(buf, app, area, area.right() - 1, Pane::Channels, app.dragging.get());
}

fn channel_list(buf: &mut Buffer, app: &App, area: Rect, plane: Color) {
    let theme = &app.theme;
    let focused = holds(app, Pane::Channels);
    let server = match app.snapshot.guilds.get(app.guild_index) {
        Some(guild) if guild.id == "dm" => "direct messages",
        Some(guild) => guild.name.as_str(),
        None => "channels",
    };
    title(buf, app, area, Pane::Channels, server, focused);
    let inner = body(area);
    let width = (inner.width as usize).saturating_sub(4);
    let reading = app.reading_channel();

    let mut rows: Vec<Row> = Vec::new();
    // which channel each row belongs to, so a click on somebody sitting in a call is a
    // click on the call
    let mut owners: Vec<Option<usize>> = Vec::new();
    // which thread each branch row is, by the row it was drawn on: a branch is a thing a click
    // can open, and it is not a channel, so it cannot go in the table above
    let mut branches_drawn: Vec<(usize, usize)> = Vec::new();
    // and which channel each "and N more" row belongs to, by the row it was drawn on
    let mut more_drawn: Vec<(usize, usize)> = Vec::new();
    let mut selected = None;
    let dms = app.selected_guild().is_some_and(|guild| guild.id == "dm");
    // a section that is opened comes down out of its heading, and a server's first one out of
    // the server's name
    let mut section = format!("open:{}", app.selected_guild().map_or("", |guild| guild.id.as_str()));
    let mut under = 0;
    for (index, channel) in app.snapshot.channels.iter().enumerate() {
        // a filter narrows the list to what matches. a category stays when something
        // under it survived, and goes when nothing did: a channel must never end up
        // sitting under another section's heading
        if let Some(wanted) = &app.channel_filter {
            if channel.is_category {
                let mut kept = false;
                for under in app.snapshot.channels.iter().skip(index + 1) {
                    if under.is_category {
                        break;
                    }
                    if crate::plain::plain(&under.name).contains(wanted) {
                        kept = true;
                        break;
                    }
                }
                if !kept {
                    continue;
                }
            } else if !crate::plain::plain(&channel.name).contains(wanted) {
                continue;
            }
        }
        // a folded category is one row standing in for what is under it. a filter is
        // looking for something, so it opens the folds rather than hiding a match in one
        if app.channel_filter.is_none() && app.hidden_by_fold(index) {
            continue;
        }
        let here = index == app.channel_index;
        if channel.is_category {
            // air tells the sections apart, so the rows need no steps and no lines
            if !rows.is_empty() {
                rows.push(Row { inert: true, ..Row::default() });
                owners.push(None);
            }
            if here {
                selected = Some(rows.len());
            }
            let folded = app.folded(&channel.id);
            let (mentions, unread) = app.section_counts(index);
            // a fold must never hide something waiting, so a shut row carries what is
            // inside it. an open one leaves that to the rows underneath: two markers for
            // one thing is noise
            let right = if folded {
                waiting(app, &channel.id, app.section_unread_threads(index), mentions, unread)
            } else {
                Vec::new()
            };
            // only a shut one needs a mark, to say there is something in it
            let mark = if folded { "\u{25b8} " } else { "" };
            let room = width.saturating_sub(mark.chars().count() + room_for(&right));
            let tone = if folded && unread {
                theme.color(Token::Unread)
            } else {
                paint::mix(theme.color(Token::Faint), theme.color(Token::Accent), 0.5)
            };
            rows.push(Row {
                left: vec![
                    Span::styled(mark, theme.style(Token::Faint)),
                    Span::styled(fit(&spoken(&channel.name), room), Style::default().fg(tone)),
                ],
                right: off_the_edge(right),
                key: channel.id.clone(),
                heading: true,
                ..Row::default()
            });
            owners.push(Some(index));
            (section, under) = (format!("open:{}", channel.id), 0);
            continue;
        }

        let veiled = app.motion.unfold(&section, under);
        under += 1;
        if here {
            selected = Some(rows.len());
        }
        let open = reading.as_deref() == Some(channel.id.as_str());
        let mut right = waiting(
            app,
            &channel.id,
            app.channel_unread_threads(&channel.id),
            channel.mentions,
            channel.unread,
        );
        // a person is their name, and has nothing in front of it
        let people = dms && app.snapshot.dms.iter().any(|dm| dm.id == channel.id);
        // nearly everything is a place to talk, so only what is not says what it is, at the end
        // of its row where it leaves the names in one straight column
        if right.is_empty()
            && (channel.closed
                || channel.is_voice
                || channel.is_forum
                || channel.is_news
                || channel.is_stage
                // a group dm says so here too: it has no single person to be around
                || channel.is_group)
        {
            right.push(Span::styled(glyph(theme, channel), theme.style(Token::Faint)));
        }
        // and somebody who is around says so in the same place. who is not goes without: a
        // column of empty rings is most of the people anybody knows
        if let Some(status) = channel.around.filter(|status| right.is_empty() && *status != "offline") {
            let (dot, token) = presence(theme, status);
            right.push(Span::styled(dot, theme.style(token)));
        }
        let name = if people { channel.name.as_str() } else { plain(&channel.name) };
        let room = width.saturating_sub(room_for(&right));
        // a name brightens as it goes unread rather than blinking on
        let loud = app.motion.to(
            &format!("loud:{}", channel.id),
            f32::from(channel.unread || channel.mentions > 0),
            400.0,
        );
        let color = if channel.closed {
            // a room this account may not view: it is drawn, and drawn quiet, because there
            // is nothing in it to go and read
            theme.color(Token::Faint)
        } else if (here && focused) || open {
            theme.color(Token::TextStrong)
        } else {
            paint::mix(theme.color(Token::Muted), theme.color(Token::Unread), loud)
        };
        let mut style = Style::default().fg(color);
        if channel.unread || channel.mentions > 0 || (here && focused) {
            style = style.add_modifier(Modifier::BOLD);
        }
        rows.push(Row {
            left: vec![Span::styled(fit(name, room), style)],
            right: off_the_edge(right),
            key: channel.id.clone(),
            quiet: open,
            veiled,
            ..Row::default()
        });
        owners.push(Some(index));

        // the threads that hang off this channel, under it and indented, so a channel with
        // something moving in it says what rather than only that there is something. they are
        // branches rather than rows the keys land on: the thread list is where they are
        // picked from, and a branch that stole a step would make walking the channels slower
        // a dm has no threads hanging off it, and the dm list has no room for branches either:
        // it is a list of people, and a row under one of them would read as another person
        if !channel.is_voice && !dms {
            let hanging: Vec<(usize, &crate::app::ThreadRow)> = app
                .snapshot
                .threads
                .iter()
                .enumerate()
                .filter(|(_, thread)| thread.parent_id == channel.id)
                .collect();
            for (at, thread) in hanging.iter().take(3) {
                let tone = if thread.unread {
                    theme.style(Token::Unread)
                } else {
                    theme.style(Token::Faint)
                };
                let mark = format!("  {} ", theme.icons.thread);
                let room = width.saturating_sub(mark.chars().count());
                // the row this branch is about to be drawn on, so a click on it opens the thread
                branches_drawn.push((rows.len(), *at));
                rows.push(Row {
                    left: vec![
                        Span::styled(mark, theme.style(Token::Faint)),
                        Span::styled(fit(&plain(&thread.name), room), tone),
                    ],
                    inert: true,
                    ..Row::default()
                });
                owners.push(None);
            }
            // three is as many as a list can show without the channels losing their shape,
            // and the rest are counted rather than drawn
            if hanging.len() > 3 {
                more_drawn.push((rows.len(), index));
                rows.push(Row {
                    left: vec![Span::styled(
                        format!("    and {} more", hanging.len() - 3),
                        theme.style(Token::Faint),
                    )],
                    inert: true,
                    ..Row::default()
                });
                owners.push(None);
            }
        }

        if channel.is_voice {
            let before = rows.len();
            if app.voice.as_deref() == Some(channel.id.as_str()) {
                call(app, &mut rows, width, 0);
            } else if let Some((_, people)) =
                app.snapshot.voice_rooms.iter().find(|(id, _)| id == &channel.id)
            {
                // a voice channel other people are sitting in says who, so a server with
                // four of them is not four blank lines
                for someone in people {
                    let mut left = vec![
                        Span::raw("  "),
                        Span::styled(
                            fit(&someone.name, width.saturating_sub(8)),
                            theme.style(Token::Muted),
                        ),
                    ];
                    hushed(theme, &mut left, someone.muted, someone.deaf);
                    rows.push(Row { left, inert: true, ..Row::default() });
                }
            }
            for _ in before..rows.len() {
                owners.push(Some(index));
            }
        }
    }
    if rows.is_empty() {
        // a filter that matches nothing is not a server with no channels in it, and saying
        // so would send somebody looking for a server to pick
        let said = match (&app.channel_filter, reading.is_none() && app.snapshot.guilds.len() > 1) {
            (Some(wanted), _) => format!("nothing here matches {wanted}"),
            (None, true) => "pick a server, h moves there".to_owned(),
            (None, false) => "no channels here yet".to_owned(),
        };
        for (at, line) in super::wrap(&said, width).into_iter().enumerate() {
            let y = inner.y + at as u16;
            if y < inner.bottom() {
                paint::write(buf, inner.x + 2, y, inner.right(), &[Span::styled(line, theme.style(Token::Faint))]);
            }
        }
    }
    let offset = paint::list(buf, app, "channels", inner, &rows, selected, focused, plane);
    *app.channel_rows.borrow_mut() = landed(&owners, app.snapshot.channels.len(), offset, inner);
    // the branches, in the same shape, so a click lands on the thread under the pointer rather
    // than on the channel it hangs off
    let mut branches = vec![None; app.snapshot.threads.len()];
    for (row, thread) in branches_drawn {
        if row < offset || row >= offset + inner.height as usize {
            continue;
        }
        let y = inner.y + (row - offset) as u16;
        branches[thread] = Some((y, y));
    }
    *app.thread_rows.borrow_mut() = branches;
    // the row that says how many threads are past the third is a thing to press: it opens the
    // channel's threads, which is the list the count is short for
    let mut more = vec![None; app.snapshot.channels.len()];
    for (row, channel) in more_drawn {
        if row < offset || row >= offset + inner.height as usize {
            continue;
        }
        let y = inner.y + (row - offset) as u16;
        more[channel] = Some((y, y));
    }
    *app.more_rows.borrow_mut() = more;
}

fn room_for(right: &[Span]) -> usize {
    match paint::width_of(right) {
        0 => 0,
        wide => wide + 1,
    }
}

fn hushed(theme: &Theme, spans: &mut Vec<Span<'static>>, muted: bool, deaf: bool) {
    if muted {
        spans.push(Span::styled(" muted", theme.style(Token::Faint)));
    }
    if deaf {
        spans.push(Span::styled(" deaf", theme.style(Token::Faint)));
    }
}

/// the call you are in, under the channel it is in
fn call(app: &App, rows: &mut Vec<Row<'static>>, width: usize, under: usize) {
    let theme = &app.theme;
    for (position, member) in app.voice_members.iter().enumerate() {
        // the person the keys act on is marked, so a key press is never a guess
        let picked = position == app.voice_index;
        let color = person(app, &member.name, member.user_id.parse().ok());
        let mut left = vec![
            Span::raw(" ".repeat(under)),
            Span::styled(if picked { "\u{203a}" } else { " " }, theme.style(Token::Accent)),
            Span::raw(" "),
            // a filled dot for someone talking, a hollow one for someone quiet, so a
            // call can be read at a glance with the sound off
            Span::styled(
                if member.speaking { "\u{25cf} " } else { "\u{25cb} " },
                theme.style(if member.speaking { Token::Ok } else { Token::Faint }),
            ),
            Span::styled(
                fit(&member.name, width.saturating_sub(under + 10)),
                if member.speaking || picked {
                    Style::default().fg(color).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(color)
                },
            ),
        ];
        hushed(theme, &mut left, member.muted || member.local_muted, member.deaf);
        let right = if member.gain != 100 {
            vec![Span::styled(format!("{}%", member.gain), theme.style(Token::Faint))]
        } else if member.speaking {
            vec![Span::styled(voiceprint(app, position), theme.style(Token::Ok))]
        } else {
            Vec::new()
        };
        rows.push(Row { left, right, inert: true, ..Row::default() });
    }
    // the filter is the one part of a call with no sound of its own, so the channel says
    // whether it is on rather than leaving it to be guessed
    let mut said = vec![if app.settings.noise_suppression { "f filter on" } else { "f filter off" }];
    if app.camera {
        said.push("camera on");
    }
    if app.sharing {
        said.push("sharing");
    }
    for line in said {
        rows.push(Row {
            left: vec![Span::raw("  "), Span::styled(line, theme.style(Token::Faint))],
            inert: true,
            ..Row::default()
        });
    }
}

/// three bars that move while somebody talks
fn voiceprint(app: &App, seed: usize) -> String {
    [0.0f32, 0.31, 0.67]
        .iter()
        .enumerate()
        .map(|(bar, lag)| {
            let level = match app.motion.cycle(700.0 + 130.0 * bar as f64) {
                Some(at) => {
                    ((at + lag + seed as f32 * 0.17) * std::f32::consts::TAU).sin().abs()
                }
                None => [0.45, 0.9, 0.6][bar],
            };
            char::from_u32(0x2582 + (level * 5.0) as u32).unwrap_or('\u{2584}')
        })
        .collect()
}

/// a forum's posts, in place of the channel list
fn posts(buf: &mut Buffer, app: &App, area: Rect, plane: Color) {
    let theme = &app.theme;
    let Some((_, name)) = &app.forum else {
        return;
    };
    // the heading says when the list is narrowed, so a short list is never a mystery
    let tag = app.post_filter.as_ref().and_then(|id| {
        app.forum_tag_list.iter().find(|(known, _)| known == id).map(|(_, name)| name)
    });
    let heading = match tag {
        Some(tag) => format!("{} {name} \u{b7} {tag}", theme.icons.forum_channel),
        None => format!("{} {name}", theme.icons.forum_channel),
    };
    title(buf, app, area, Pane::Channels, &heading, holds(app, Pane::Channels));
    let inner = body(area);
    let width = (inner.width as usize).saturating_sub(3);
    let focused = holds(app, Pane::Channels);
    let rows: Vec<Row> = app
        .snapshot
        .posts
        .iter()
        .enumerate()
        .map(|(index, post)| {
            // the tag is what tells one post from another at a glance, but never at the
            // cost of the title
            let tags = fit(&post.tags.join(", "), width / 3);
            let right = if tags.is_empty() {
                Vec::new()
            } else {
                vec![Span::styled(tags, theme.style(Token::Info))]
            };
            let here = index == app.post_index;
            Row {
                left: vec![Span::styled(
                    fit(&post.title, width.saturating_sub(room_for(&right))),
                    if here { theme.bold(Token::TextStrong) } else { theme.style(Token::Text) },
                )],
                right,
                key: post.id.clone(),
                ..Row::default()
            }
        })
        .collect();
    let selected = (!rows.is_empty()).then(|| app.post_index.min(rows.len() - 1));
    let offset = paint::list(buf, app, "posts", inner, &rows, selected, focused, plane);
    let owners: Vec<Option<usize>> = (0..rows.len()).map(Some).collect();
    *app.post_rows.borrow_mut() = landed(&owners, rows.len(), offset, inner);
    app.channel_rows.borrow_mut().clear();
}

/// what the member list says about its dots while the connection is down
///
/// a presence dot is a claim about somebody else right now, so it is the one thing in
/// the lists that is actively misleading when it is old. an unread count is a count of
/// what already arrived, which stays true whether or not the socket is up.
fn presence_note(app: &App, width: usize) -> Option<&'static str> {
    match &app.snapshot.connection {
        Connection::Reconnecting { .. } | Connection::Offline { .. } => {
            Some(if width >= 18 { "presence is old" } else { "dots are old" })
        }
        _ => None,
    }
}

/// somebody in the list of people
fn person_row<'a>(app: &App, member: &crate::app::MemberRow, width: usize, face: bool) -> Row<'a> {
    let theme = &app.theme;
    let (dot, token) = presence(theme, &member.status);
    // a colour here is a role somebody was given. a made up one for everybody else would be a
    // column of confetti
    let color = match member.role_color {
        Some(_) => super::tint(app, Some(member), &member.name, member.id.parse().ok()),
        None => theme.color(Token::Text),
    };
    // somebody who is out keeps their colour, with the light off
    let color = if member.status != "offline" {
        color
    } else {
        let faint = theme.color(Token::Faint);
        paint::quiet(paint::mix(color, faint, 0.7), theme.paper(), faint)
    };
    let right = if member.bot {
        vec![Span::styled(theme.icons.bot, theme.style(Token::Faint))]
    } else {
        Vec::new()
    };
    let mut left = Vec::new();
    // a picture is three cells wide and two rows tall, so the top half of it goes on this
    // row and the bottom half on the row under it, and the name starts after both
    let mut taken = 0;
    if face {
        left.push(face_top(app, member));
        taken = crate::sharp::FACE.0 as usize;
    }
    left.push(Span::styled(format!("{dot} "), theme.style(token)));
    left.push(Span::styled(
        fit(&member.name, width.saturating_sub(2 + room_for(&right) + taken)),
        Style::default().fg(color),
    ));
    Row { left, right, key: member.id.clone(), ..Row::default() }
}



/// the top of the block a person is drawn with: their first letter on a quiet ground, which
/// the sharp pass swaps for the picture itself once it has come down
fn face_top(app: &App, member: &crate::app::MemberRow) -> Span<'static> {
    let letter = member
        .name
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_default();
    // no ground of its own: the pane is one colour, and a box round every person would be
    // a column of boxes. the picture brings its own when it lands
    Span::styled(format!(" {letter} "), Style::default().fg(app.theme.color(Token::Muted)))
}

/// the row under it, which carries the lower half of the same block
fn face_foot() -> Span<'static> {
    Span::styled(" ".repeat(crate::sharp::FACE.0 as usize), Style::default())
}

/// what somebody is doing, in whole words only. a word cut in half reads as a fault in the
/// drawing, so the line gives way at a word and says there was more. and if the verb is all
/// that fits, the verb goes: "playing" on its own says nothing, "Rocket League" says what
fn activity(line: &str, width: usize) -> String {
    if line.chars().count() <= width {
        return line.to_owned();
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut said = String::new();
    for word in &words {
        let next = if said.is_empty() { (*word).to_owned() } else { format!("{said} {word}") };
        if next.chars().count() + 1 > width {
            break;
        }
        said = next;
    }
    // only the first word fit, and there is more behind it
    if said == words.first().copied().unwrap_or_default() && words.len() > 1 {
        let mut rest = String::new();
        for word in words.iter().skip(1) {
            let next = if rest.is_empty() { (*word).to_owned() } else { format!("{rest} {word}") };
            if next.chars().count() + 1 > width {
                break;
            }
            rest = next;
        }
        if !rest.is_empty() {
            return format!("{rest}\u{2026}");
        }
    }
    if said.is_empty() {
        // one word longer than the whole pane: there is nothing to give way at
        return fit(line, width).to_string();
    }
    format!("{said}\u{2026}")
}

/// the people in the server, under the highest role each of them has
pub(super) fn members(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    let focused = holds(app, Pane::Members);
    let plane = theme.color(Token::Surface);
    paint::fill(buf, area, plane);
    let shown = app.snapshot.members.len();
    let total = (app.snapshot.member_count as usize).max(shown);
    let people = if total == 1 { "1 person".to_owned() } else { format!("{total} people") };
    let mut inner = body(area);
    title(buf, app, area, Pane::Members, &people, focused);
    if let Some(said) = presence_note(app, area.width as usize) {
        if inner.height > 3 {
            paint::write(
                buf,
                inner.x + 2,
                inner.y,
                inner.right(),
                &[Span::styled(said, theme.style(Token::Warn))],
            );
            inner = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };
        }
    }

    let width = (inner.width as usize).saturating_sub(3);
    // a pane narrow enough that a block would eat the name is drawn the way it was: a picture
    // is worth two rows of people, and only where the name survives it
    let faces = inner.width >= 18;
    // a big server has thousands of people in it and a pane has room for forty, so the list
    // is counted out first and only the rows that show are made
    let members = &app.snapshot.members;
    // the members arrive sorted this way, so a heading only changes when the group does: a
    // role says what somebody is, and everyone who is out is out whatever they are
    let group_of = |index: usize| {
        let member = &members[index];
        let here = member.status != "offline";
        (here, if here { member.roles.first().map(String::as_str).unwrap_or_default() } else { "" })
    };
    // each group, by its first member and how many are in it
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut owners: Vec<Option<usize>> = Vec::with_capacity(shown + 16);
    let mut selected = None;
    for index in 0..shown {
        match groups.last_mut() {
            Some((first, count)) if group_of(*first) == group_of(index) => *count += 1,
            _ => {
                if index > 0 {
                    owners.push(None);
                }
                owners.push(None);
                groups.push((index, 1));
            }
        }
        if index == app.member_index {
            selected = Some(owners.len());
        }
        owners.push(Some(index));
        // a picture is two rows tall, so everybody takes two rows when pictures are drawn,
        // and what they are doing sits on the second one beside the lower half of it
        if faces || !members[index].doing.is_empty() {
            owners.push(Some(index));
        }
    }
    // the server is usually bigger than the page of people the gateway has sent, and a
    // list that looks complete when it is not is the thing this row exists to stop
    if total > shown {
        let key = app.keymap.keys_label(Binding::MembersMore);
        let long = format!("{} more, {key} loads them", total - shown);
        // the key is the half that matters, so the words give way before it does
        let said = if long.chars().count() > width + 1 {
            // the count first, because that is what the row is for, and the key in
            // brackets after it, because "n  18 more" reads like a typo
            format!("{} more ({key})", total - shown)
        } else {
            long
        };
        // it is the last row of the pane, so it is there however long the list is
        if inner.height > 5 {
            let y = area.bottom() - 1;
            let words = [Span::styled(fit(&said, width + 1), theme.style(Token::Faint))];
            paint::write(buf, area.x + 2, y, area.right(), &words);
            inner.height -= 1;
        }
    }
    let first = paint::offset(app, "members", selected, owners.len(), inner);
    // the people of another server come in from the top of the pane down
    let whose = format!("people:{}", app.selected_guild().map_or("", |guild| guild.id.as_str()));
    let come = |row: usize| app.motion.unfold(&whose, (row - first) / 2);
    let rows: Vec<Row> = (first..owners.len())
        .take(inner.height as usize)
        .map(|row| match (owners[row], owners.get(row + 1).copied().flatten()) {
            (Some(index), _) if row > 0 && owners[row - 1] == Some(index) => {
                let line = members[index].doing.lines().next().unwrap_or_default();
                // the block is three cells wide, so the words start under it and lose only
                // the cell the block took: a pane this narrow cannot spare three
                let (lead, room) = if faces { (3, 3) } else { (2, 2) };
                let room = width.saturating_sub(room);
                let said = if faces { activity(line, room) } else { fit(line, room).to_string() };
                let words = Span::styled(format!("{}{said}", " ".repeat(lead)), theme.style(Token::Faint));
                let mut left = vec![words];
                if faces {
                    left.insert(0, face_foot());
                }
                Row { left, inert: true, veiled: come(row), ..Row::default() }
            }
            (Some(index), _) => {
                Row { veiled: come(row), ..person_row(app, &members[index], width, faces) }
            }
            // the row over somebody is their group's heading
            (None, Some(index)) => {
                let (here, role) = group_of(index);
                let count = groups.iter().find(|(first, _)| *first == index).map_or(0, |(_, count)| *count);
                let label = match (here, role) {
                    (false, _) => "offline",
                    (true, "") => "online",
                    (true, role) => role,
                };
                let style = match members[index].role_color {
                    Some((r, g, b)) if here && !role.is_empty() => {
                        let color = Color::Rgb(r, g, b);
                        Style::default()
                            .fg(paint::quiet(color, theme.paper(), theme.color(Token::TextStrong)))
                            .add_modifier(Modifier::BOLD)
                    }
                    _ => theme.bold(Token::Faint),
                };
                let room = width.saturating_sub(count.to_string().len() + 1);
                Row {
                    left: vec![
                        Span::styled(fit(label, room), style),
                        Span::styled(format!(" {count}"), theme.style(Token::Faint)),
                    ],
                    inert: true,
                    veiled: come(row),
                    ..Row::default()
                }
            }
            (None, None) => Row { inert: true, ..Row::default() },
        })
        .collect();
    let list = (&rows[..], first, owners.len());
    let offset = paint::long_list(buf, app, "members", inner, list, selected, focused, plane);
    let mut places = landed(&owners, shown, offset, inner);
    // the picture itself. every cell of the block is marked with which picture it is and
    // which row of it, and the sharp pass puts the pixels there once the frame is done. a
    // person with no picture, or one that has not come down yet, keeps their letter
    if faces {
        let left = inner.x + 2;
        for (index, place) in places.iter().enumerate() {
            let Some((top, _)) = *place else { continue };
            if top + crate::sharp::FACE.1 > inner.bottom() {
                continue;
            }
            let member = &members[index];
            // a face is asked for by who it is and which picture it is, the same pair a
            // message's face is built from, so the url a member and their own message ask for
            // is one request for one account rather than two
            let Some(url) = member
                .avatar
                .as_deref()
                .and_then(|hash| crate::sharp::face_url(&format!("{}/{hash}", member.id)))
            else {
                continue;
            };
            let tile = buf[(left, top)].bg;
            let Some(mark) = app.sharp.borrow_mut().face(url, tile) else { continue };
            let [high, low] = mark.to_be_bytes();
            for row in 0..crate::sharp::FACE.1 {
                for x in left..left + crate::sharp::FACE.0 {
                    let cell = &mut buf[(x, top + row)];
                    cell.set_bg(tile);
                    cell.underline_color = Color::Rgb(high, low, row as u8);
                }
            }
        }
    }
    // somebody who takes two rows is under the mouse on both
    for (item, pair) in owners.windows(2).enumerate().skip(offset).take((inner.height as usize).saturating_sub(1)) {
        if let (Some(owner), true) = (pair[0], pair[0] == pair[1])
            && let Some((top, _)) = &mut places[owner]
        {
            *top = inner.y + (item - offset) as u16;
        }
    }
    *app.member_rows.borrow_mut() = places;
    // the edge can be pulled, so there is something there to pull
    edge(buf, app, area, area.x, Pane::Members, app.dragging_members.get());
}

/// the dot beside a person, a different shape for each state as well as a colour
pub(super) fn presence(theme: &Theme, status: &str) -> (&'static str, Token) {
    match status {
        "online" => (theme.icons.online, Token::Ok),
        "idle" => (theme.icons.idle, Token::Warn),
        "dnd" => (theme.icons.dnd, Token::Danger),
        _ => (theme.icons.offline, Token::Faint),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_marker_wears_the_colour_the_account_gave_it() {
        // a colour is a colour: no text frame can show one, so it is read off the drawn cell
        // rather than claimed from a dump that prints characters only
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.enter_main();
        // a folder holds a server, and the rail draws a folder around one it can find
        let server = app
            .snapshot
            .guilds
            .iter()
            .position(|row| row.id != "dm")
            .expect("a server on the rail");
        app.folders = vec![crate::app::FolderRow {
            id: Some("1".to_owned()),
            name: Some("work".to_owned()),
            color: Some(0xE01B24),
            guilds: vec![server.to_string()],
        }];
        let area = Rect::new(0, 0, 30, 12);
        let mut buf = Buffer::empty(area);
        guilds(&mut buf, &app, area);
        let wanted = paint::legible(
            Color::Rgb(0xE0, 0x1B, 0x24),
            app.theme.paper(),
            app.theme.color(Token::TextStrong),
        );
        let seen = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .any(|(x, y)| buf[(x, y)].style().fg == Some(wanted));
        assert!(seen, "the folder's marker should wear the colour the account gave it");
    }


    #[test]
    fn somebody_who_is_around_has_a_dot_and_nobody_else_does() {
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        let dm = app.snapshot.guilds.iter().position(|guild| guild.id == "dm").expect("the direct messages");
        app.guild_index = dm;
        let mut person = app.snapshot.dms[0].clone();
        person.unread = false;
        let row = |app: &mut App, around: Option<&'static str>, mentions: u32| {
            app.snapshot.dms = vec![ChannelRow { around, mentions, ..person.clone() }];
            app.snapshot.channels = app.snapshot.dms.clone();
            let area = Rect::new(0, 0, 30, 12);
            let mut buf = Buffer::empty(area);
            channels(&mut buf, app, area);
            let line = |y: u16| (0..area.width).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>();
            (0..area.height).map(line).find(|line| line.contains("sleepy")).expect("the row")
        };
        let dot = app.theme.icons.dnd;
        assert!(row(&mut app, Some("dnd"), 0).contains(dot));
        assert!(!row(&mut app, Some("dnd"), 3).contains(dot), "what is waiting comes first");
        for quiet in [Some("offline"), None] {
            let line = row(&mut app, quiet, 0);
            let icons = &app.theme.icons;
            let dots = [icons.online, icons.idle, icons.dnd, icons.offline];
            assert!(dots.iter().all(|dot| !line.contains(dot)), "{line}");
        }
    }

    #[test]
    fn a_name_is_said_without_what_a_server_dressed_it_in() {
        assert_eq!(plain("\u{1f4ac}\u{2503}general"), "general");
        assert_eq!(plain("\u{2728}Starfall\u{2728}"), "Starfall");
        assert_eq!(plain("\u{1f33f}"), "\u{1f33f}", "a name that is only a picture stays");
        assert_eq!(spoken("\u{2500}\u{2500} COMMUNITY \u{2500}\u{2500}"), "community");
        assert_eq!(spoken("Off Topic"), "Off Topic", "a name nobody shouted is left alone");
    }

    #[test]
    fn a_person_with_a_picture_has_their_block_marked_for_it() {
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        // a terminal that can take a picture is the only place a mark is worth making
        app.sharp.borrow_mut().wear(crate::media::Protocol::Kitty, (8, 16));
        app.sharp.borrow_mut().allow(true);
        // one person has the hash discord gave their account, and the rest have none
        app.snapshot.members[0].avatar = Some("a_12ab".to_owned());
        let area = Rect::new(0, 0, 24, 14);
        let mut buf = Buffer::empty(area);
        members(&mut buf, &app, area);

        let marked = buf
            .content
            .iter()
            .filter(|cell| matches!(cell.underline_color, Color::Rgb(..)))
            .count();
        assert_eq!(
            marked,
            (crate::sharp::FACE.0 * crate::sharp::FACE.1) as usize,
            "one block of marks, for the one person who has a picture"
        );
    }

    #[test]
    fn a_folder_with_no_name_says_how_many_are_in_it() {
        let mut app = App::new(Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.folders = vec![crate::app::FolderRow {
            id: Some("9".into()),
            name: None,
            color: None,
            guilds: vec!["1".into(), "2".into()],
        }];
        app.closed_folders = vec!["9".into()];
        assert!(rail(&app).iter().any(|entry| entry.row.name == "2 servers"));
    }

    #[test]
    fn a_row_that_has_gone_is_drawn_for_the_moment_it_takes_to_leave() {
        let app = App::new(Theme::default());
        app.motion.advance(0.0);
        let area = Rect::new(0, 0, 20, 6);
        let said = |buf: &Buffer| {
            (0..area.height)
                .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let row = |key: &str, words: &str| Row {
            key: key.to_owned(),
            left: vec![Span::raw(words.to_owned())],
            ..Row::default()
        };
        let three = [row("a", "one"), row("b", "two"), row("c", "three")];
        let mut buf = Buffer::empty(area);
        paint::list(&mut buf, &app, "gone-test", area, &three, Some(0), true, Color::Reset);
        assert!(said(&buf).contains("three"), "{}", said(&buf));
        // the third row goes, and is drawn where it was while it goes
        let two = [row("a", "one"), row("b", "two")];
        let mut buf = Buffer::empty(area);
        paint::list(&mut buf, &app, "gone-test", area, &two, Some(0), true, Color::Reset);
        assert!(said(&buf).contains("three"), "still drawn as it goes: {}", said(&buf));
        // and it is gone once the moment is over
        app.motion.advance(200.0);
        let mut buf = Buffer::empty(area);
        paint::list(&mut buf, &app, "gone-test", area, &two, Some(0), true, Color::Reset);
        assert!(!said(&buf).contains("three"), "gone when it has gone: {}", said(&buf));
    }

    #[test]
    fn a_list_that_is_another_list_altogether_fades_nothing() {
        let app = App::new(Theme::default());
        app.motion.advance(0.0);
        let area = Rect::new(0, 0, 20, 6);
        let said = |buf: &Buffer| {
            (0..area.height)
                .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol().to_owned()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let row = |key: &str, words: &str| Row {
            key: key.to_owned(),
            left: vec![Span::raw(words.to_owned())],
            ..Row::default()
        };
        let mine = [row("a", "one"), row("b", "two"), row("c", "three")];
        let mut buf = Buffer::empty(area);
        paint::list(&mut buf, &app, "swap-test", area, &mine, Some(0), true, Color::Reset);
        assert!(said(&buf).contains("one"), "{}", said(&buf));
        // another list with none of the same rows is not rows leaving: nothing of it is left
        let theirs = [row("d", "four"), row("e", "five"), row("f", "six")];
        let mut buf = Buffer::empty(area);
        paint::list(&mut buf, &app, "swap-test", area, &theirs, Some(0), true, Color::Reset);
        let screen = said(&buf);
        assert!(!screen.contains("one") && !screen.contains("three"), "left behind: {screen}");
        assert!(screen.contains("four") && screen.contains("six"), "{screen}");
    }
}
