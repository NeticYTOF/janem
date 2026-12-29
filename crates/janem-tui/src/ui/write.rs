//! The box you type in, and the suggestions above it.
//!
//! It is set as the next line of the conversation: the words start in the same column, on a
//! strip as wide as the pane that turns to paper while letters are letters.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::{Column, cell_width, draft_rows, fit, fit_tail, person, wrap};
use crate::app::{App, Pane};
use crate::keymap::Binding;
use crate::paint::{self, Row};
use crate::theme::{Theme, Token};

/// how many rows the box takes, which is what is typed in it and no more than ten
pub(super) fn height(app: &App, column: Column) -> u16 {
    // a line that wraps takes more than one row, so the box grows with what is actually
    // drawn rather than with the newlines in the text
    let width = column.measure as usize;
    let lines: usize = app.composer.split('\n').map(|line| draft_rows(line, width).len()).sum();
    let banner = usize::from(banner(app).is_some());
    (lines.max(1) + banner + 2).clamp(3, 10) as u16
}

/// the rows the box cannot do without: its edges, one line, and what it says over them
pub(super) fn least(app: &App) -> u16 {
    3 + u16::from(banner(app).is_some())
}

/// what the command being typed wants next
///
/// the words after the name pick the option: a word with no space after it is the one
/// being filled in, and once it is followed by a space the next option is the one
/// coming. a name still being typed is left to the suggestions, which are already
/// listing the names it could be
pub(super) fn command_hint(app: &App) -> Option<String> {
    let rest = app.composer.strip_prefix('/')?;
    let at = rest.find(char::is_whitespace)?;
    let name = &rest[..at];
    let args = rest[at..].trim_start();
    if let Some((_, _, takes)) = crate::app::OWN_COMMANDS.iter().find(|(own, ..)| *own == name) {
        // what a search can be narrowed by is worth having there while it is written
        let said = !takes.is_empty() && (args.is_empty() || name == "find") && app.edit_target.is_none();
        return said.then(|| format!("/{name} takes {takes}"));
    }
    let command = app.command(name)?;
    let wanted = command.wanted_next(args)?;
    Some(format!("/{} takes {wanted}", command.name))
}

/// what the box is doing, when it is doing more than sending
fn banner(app: &App) -> Option<(String, Token)> {
    // a message past the limit is the one thing that stops the next enter, so it is said
    // before anything else the box is doing, including an edit that will not save
    let counted = app.sent_length();
    let most = app.snapshot.limits.message;
    if counted > most {
        let over = counted - most;
        return Some((format!("{over} over - enter will not send it"), Token::Danger));
    }
    if app.edit_target.is_some() {
        return Some(("editing this message - enter saves, esc cancels".to_owned(), Token::Accent));
    }
    // held files are the one thing on screen that will go out on the next enter, so they
    // are named with the key that drops them as well as the one that sends them, and with
    // their weight, because a wait followed by a refusal is the worst way to learn it
    if !app.pending_files.is_empty() {
        let size: u64 = app
            .pending_files
            .iter()
            .map(|path| std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0))
            .sum();
        let weighed = janem_discord::size_words(size);
        let said = if app.pending_files.len() == 1 {
            // a long name gives way in the middle, so the extension is still on screen
            let name = crate::app::name_of(&app.pending_files[0]);
            format!("{} {weighed} - enter sends, esc drops", fit_tail(&name, 24))
        } else {
            format!("{} files, {weighed} - enter sends, esc drops", app.pending_files.len())
        };
        return Some((said, Token::Info));
    }
    // a command with more to it than a name says what it is still asking for, so the
    // order of its options and the words a choice will take are never a guess
    if let Some(hint) = command_hint(app) {
        return Some((hint, Token::Info));
    }
    // a suggestion list is a list, so the line says which keys take the one picked and
    // which walk it, and those come from the file as well
    if app.autocomplete.is_some() {
        let said = format!(
            "{} takes the one picked, {} and {} walk it",
            app.keymap.keys_label(Binding::Complete),
            app.keymap.keys_label(Binding::SuggestNext),
            app.keymap.keys_label(Binding::SuggestPrev),
        );
        return Some((said, Token::Muted));
    }
    // nothing typed here will go out, which is better known before it is typed
    if let Some(why) = app.composer_channel().and_then(|_| app.read_only()) {
        return Some((why, if app.barred.is_some() { Token::Warn } else { Token::Muted }));
    }
    // a channel with a slow mode is worth knowing about before the send that waits,
    // because a box that refuses for no visible reason looks broken
    if let Some(channel) = app.composer_channel() {
        if let Some(wait) = crate::app::slow_mode_wait(app, &channel) {
            // the wait is named for what caused it: a channel with no slow mode of its
            // own that says "slow mode" is a sentence about the wrong thing
            let said = if crate::app::rate_limited(app, &channel) {
                format!("discord is holding this channel for {wait}s")
            } else {
                format!("slow mode: {wait}s left before the next message")
            };
            return Some((said, Token::Warn));
        }
        // a thread is not held by the channel it hangs off, and some people are never held
        if let Some(row) = app.selected_channel()
            && row.id == channel
            && row.slow_mode > 0
            && !app.holds(janem_discord::permission::BYPASS_SLOW_MODE)
        {
            let said = format!("slow mode: one message every {}s", row.slow_mode);
            return Some((said, Token::Muted));
        }
    }
    if let Some(forum) = &app.posting {
        let name = app
            .snapshot
            .channels
            .iter()
            .find(|channel| &channel.id == forum)
            .map(|channel| channel.name.clone())
            .unwrap_or_else(|| "this forum".to_owned());
        let chosen: Vec<String> = app
            .post_tags
            .iter()
            .filter_map(|id| {
                app.forum_tag_list
                    .iter()
                    .find(|(known, _)| known == id)
                    .map(|(_, name)| name.clone())
            })
            .collect();
        let tagged = if chosen.is_empty() {
            "tab picks tags".to_owned()
        } else {
            format!("tags: {}", chosen.join(", "))
        };
        let said = format!("posting in {} - {}", fit(&name, 14), fit(&tagged, 26));
        return Some((said, Token::Accent));
    }
    if let Some((_, author)) = &app.reply_to {
        let said = format!("replying to {} - enter sends, esc cancels", fit(author, 16));
        return Some((said, Token::Accent));
    }
    // a thread is a channel of its own with the parent's messages out of sight, so the
    // line says which one a message would answer in, and the way out of it
    app.thread_open.as_ref().map(|(_, name)| {
        let said = match &app.snapshot.thread_parent {
            Some((_, parent)) => {
                format!("{} in #{} - esc leaves", fit(name, 18), fit(parent, 16))
            }
            None => format!("into {} - enter sends here, esc leaves", fit(name, 18)),
        };
        (said, Token::Info)
    })
}

/// how much of a message is left, once that is worth knowing
///
/// it sits on the row above the box rather than in it, and it says what the numbers
/// mean unless the row is too narrow for a sentence
pub(super) fn count(buf: &mut Buffer, app: &App, area: Rect) {
    let counted = app.sent_length();
    let most = app.snapshot.limits.message;
    if counted <= most - 200 {
        return;
    }
    let over = counted.saturating_sub(most);
    let theme = &app.theme;
    let style = theme.bold(if over > 0 { Token::Danger } else { Token::Warn });
    let plain = format!("{counted}/{most}");
    let said = if over > 0 {
        format!("{plain}, {over} over")
    } else {
        format!("{plain}, {} left", most - counted)
    };
    let said = if area.width as usize > cell_width(&said) + 28 { said } else { plain };
    let x = area.right().saturating_sub(cell_width(&said) as u16 + 2);
    paint::write(buf, x, area.y, area.right(), &[Span::styled(said, style)]);
}

/// the box
pub(super) fn composer(buf: &mut Buffer, app: &App, area: Rect, column: Column) {
    let theme = &app.theme;
    // the strip is paper only while it is being typed on, so whether a letter is a letter
    // or a command is something the screen shows rather than something to remember
    let awake = app.motion.to("box", f32::from(app.editing), 140.0);
    let resting = theme.color(Token::BorderFocus);
    let edge = paint::mix(resting, theme.color(Token::Accent), awake);
    // the cell the next letter lands in
    let cursor = Style::default().bg(theme.color(Token::Accent)).fg(theme.paper());
    // the strip is the foot of the column: as wide as the messages over it, edge to edge
    let mut field = area;
    let from = area.x + column.text;
    // the line above the strip says what enter will do, so nothing is a surprise
    if let Some((said, token)) = banner(app) {
        let room = column.measure as usize + 1;
        // the keys are the half that has to be read, so the message gives way to them
        let said = if cell_width(&said) > room {
            let short = said.replacen("editing this message", "editing", 1);
            match short.rsplit_once(" - ") {
                Some((head, keys)) if cell_width(&short) > room => {
                    let left = room.saturating_sub(cell_width(keys) + 3);
                    format!("{} - {keys}", fit(head, left))
                }
                _ => short,
            }
        } else {
            said
        };
        let line = [Span::styled(fit(&said, room), theme.style(token))];
        paint::write(buf, from, field.y, area.right(), &line);
        field = Rect { y: field.y + 1, height: field.height - 1, ..field };
    }
    paint::frame(buf, theme, field, edge);
    // what was in it has gone, and a light goes along the edge it left by
    let sent = app.motion.fired("sent");
    if sent < 1.0 && field.width > 4 {
        let at = field.x as f32 + sent * field.width as f32;
        let reach = field.width as f32 / 6.0;
        for x in field.left()..field.right() {
            let near = (1.0 - (x as f32 - at).abs() / reach).max(0.0);
            let cell = &mut buf[(x, field.y)];
            cell.set_fg(paint::mix(cell.fg, theme.color(Token::TextStrong), near * (1.0 - sent * sent)));
        }
    }
    // a box that is being typed in says so on its own rim
    if app.editing {
        let said = [Span::styled(format!(" {} writing ", theme.look().recipe().mark), theme.bold(Token::Accent))];
        let wide = paint::width_of(&said) as u16;
        if field.width > wide + 6 && field.height > 1 {
            paint::write(buf, field.right() - wide - 2, field.bottom() - 1, field.right(), &said);
        }
    }
    let input = Rect {
        x: from,
        y: field.y + 1,
        width: column.measure,
        height: field.height.saturating_sub(2),
    };
    if input.height == 0 {
        return;
    }
    // a post is two fields in one box: the title on its first line and the post under the blank
    // line after it. each says which it is at the end of its own row, where the words usually
    // stop short, so the two are told apart without a cursor or a key of their own
    if app.posting.is_some() && !app.composer.is_empty() {
        let mark = |said: &str, y: u16, buf: &mut Buffer| {
            let words = [Span::styled(format!(" {said} "), theme.style(Token::Faint))];
            let wide = paint::width_of(&words) as u16;
            if input.width > wide + 6 && y < input.bottom() {
                paint::write(buf, input.right().saturating_sub(wide), y, input.right(), &words);
            }
        };
        mark("title", input.y, buf);
        // the post begins under the title and the blank line it is separated by, and a title
        // long enough to wrap takes more than one row
        let across = (input.width as usize).max(1);
        let title = app.composer.split('\n').next().unwrap_or_default();
        let rows = cell_width(title).div_ceil(across).max(1) as u16;
        mark("post", input.y + rows + 1, buf);
    }
    if app.composer.is_empty() {
        let key = app.keymap.keys_label(Binding::Compose);
        let (place, name) = match &app.thread_open {
            // the placeholder says the same place the header does, or the two lines
            // disagree about where a message goes
            Some((_, name)) => (format!("{} ", theme.icons.thread), name.clone()),
            // in a forum the message goes to the post under the cursor, not to the forum
            None if app.forum.is_some() => {
                let post = app.snapshot.posts.get(app.post_index);
                (String::new(), post.map(|post| post.title.clone()).unwrap_or_default())
            }
            None => (theme.icons.text_channel.to_owned(), app.snapshot.channel_name.clone()),
        };
        let words = if app.posting.is_some() {
            "a title, and the post under it".to_owned()
        } else if app.pending_files.len() > 1 {
            "a line to go with the files, or enter to send them alone".to_owned()
        } else if !app.pending_files.is_empty() {
            "a line to go with the file, or enter to send it alone".to_owned()
        } else if name.is_empty() {
            format!("{key} to type")
        } else if app.editing {
            format!("message {place}{name}")
        } else {
            let whole = format!("message {place}{name}, {key} to type");
            if cell_width(&whole) > input.width as usize {
                format!("{key} to type in {place}{name}")
            } else {
                whole
            }
        };
        let from = if app.editing {
            buf[(input.x, input.y)].set_style(cursor);
            input.x + 1
        } else {
            input.x
        };
        let style = theme.style(Token::Faint).add_modifier(Modifier::ITALIC);
        let words = [Span::styled(fit(&words, input.width as usize), style)];
        paint::write(buf, from, input.y, input.right() + 1, &words);
        return;
    }

    // the box wraps the draft itself, because it has to know which row the cursor landed
    // on to scroll to it, and one wrapper means the drawing and the scrolling can never
    // disagree
    let width = input.width.max(1) as usize;
    let at = app.composer_cursor_byte();
    let (before, after) = app.composer.split_at(at);
    let mut head: Vec<&str> = before.split('\n').collect();
    let tail: Vec<&str> = after.split('\n').collect();
    let prefix = head.pop().unwrap_or("");
    let first = tail.first().copied().unwrap_or("");

    let mut rows: Vec<String> = Vec::new();
    for line in &head {
        rows.extend(draft_rows(line, width));
    }
    // where the cursor sits in the wrapped text. it is found in the whole line rather
    // than in the part before it, because the word it is inside may wrap as one
    let start = rows.len();
    let whole = draft_rows(&format!("{prefix}{first}"), width);
    let mut left = prefix.chars().count();
    let (mut row, mut column) = (start, 0);
    for (index, line) in whole.iter().enumerate() {
        let letters = line.chars().count();
        if left < letters || index + 1 == whole.len() {
            row = start + index;
            column = cell_width(&line.chars().take(left).collect::<String>());
            break;
        }
        left -= letters;
    }
    rows.extend(whole);
    for line in tail.iter().skip(1) {
        rows.extend(draft_rows(line, width));
    }

    // the box stops growing at ten rows, and then scrolls to keep the cursor in it
    let height = input.height as usize;
    let offset =
        if rows.len() > height { (row + 1).saturating_sub(height).min(rows.len() - height) } else { 0 };
    let focused = app.focus == Pane::Messages;
    for (index, text) in rows.iter().enumerate().skip(offset).take(height) {
        let y = input.y + (index - offset) as u16;
        paint::write(
            buf,
            input.x,
            y,
            input.right(),
            &[Span::styled(text.clone(), theme.style(Token::Text))],
        );
        if index == row && focused {
            buf[(input.x + column as u16, y)].set_style(cursor);
        }
    }
}

/// the suggestions, over the bottom of the conversation so they never push the layout
/// around, with the one that will be taken lit
pub(super) fn suggestions(buf: &mut Buffer, app: &App, area: Rect, column: Column) {
    let Some(offered) = &app.autocomplete else {
        return;
    };
    let theme = &app.theme;
    let title = match &offered.title {
        // a box offering the values of one option says which one it is filling in,
        // rather than looking like a command name being typed
        Some(title) => title.clone(),
        None => format!("{}{}", offered.trigger, offered.query),
    };
    let wide = offered
        .items
        .iter()
        .map(|(label, _)| cell_width(label))
        .chain([cell_width(&title)])
        .max()
        .unwrap_or(0) as u16;
    let wide = (wide + 6).clamp(26, 46).min(area.width.saturating_sub(4));
    let most = area.height.saturating_sub(5);
    let count = (offered.items.len() as u16).min(most);
    if count == 0 || wide < 10 {
        return;
    }
    let tall = count + 3;
    let shown = app.motion.enter("suggestions", 120.0);
    let up = ((tall as f32) * shown).round().max(3.0) as u16;
    // it stands on the strip, in line with the words being typed
    let x = (area.x + column.text - 1).min(area.right() - wide);
    let card = Rect { x, y: area.bottom() - up, width: wide, height: up };
    let tone: Color = theme.color(Token::Overlay);
    paint::frame(buf, theme, card, theme.color(Token::BorderFocus));
    let end = card.right() - 1;
    paint::write(
        buf,
        card.x + 2,
        card.y + 1,
        end,
        &[Span::styled(fit(&title, wide as usize - 4), theme.style(Token::Faint))],
    );
    let rows: Vec<Row> = offered
        .items
        .iter()
        .enumerate()
        .map(|(index, (label, _))| {
            let here = index == offered.selected;
            Row {
                left: vec![Span::styled(
                    fit(label, wide as usize - 4),
                    if offered.trigger == '@' {
                        let color = person(app, label.trim_start_matches('@'), None);
                        let style = Style::default().fg(color);
                        if here { style.add_modifier(Modifier::BOLD) } else { style }
                    } else if here {
                        theme.bold(Token::TextStrong)
                    } else {
                        theme.style(Token::Text)
                    },
                )],
                key: label.clone(),
                ..Row::default()
            }
        })
        .collect();
    let list = Rect {
        x: card.x + 1,
        y: card.y + 2,
        width: card.width - 2,
        height: up.saturating_sub(3),
    };
    paint::list(buf, app, "suggestions", list, &rows, Some(offered.selected), true, tone);
}

/// lines of a sentence, for the places that have to say one in a narrow box
pub(super) fn sentence(theme: &Theme, text: &str, width: usize, token: Token) -> Vec<Span<'static>> {
    wrap(text, width).into_iter().map(|line| Span::styled(line, theme.style(token))).collect()
}
