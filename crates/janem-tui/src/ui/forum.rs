//! A forum with nothing open: its posts as tiles, because a channel of pictures is
//! looked at rather than read down a list.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use super::{cell_width, fit, wrap};
use crate::app::{App, Pane};
use crate::keymap::Binding;
use crate::paint;
use crate::theme::Token;

/// the tiles. the list in the sidebar stays the thing the keys walk, so this cannot get
/// out of step with what enter will open
pub(super) fn grid(buf: &mut Buffer, app: &App, area: Rect) {
    let theme = &app.theme;
    let posts = &app.snapshot.posts;
    if posts.is_empty() {
        let said = format!("no posts yet, {} starts one", app.keymap.keys_label(Binding::ThreadNew));
        let x = area.x + area.width.saturating_sub(said.chars().count() as u16) / 2;
        let y = area.y + area.height / 2;
        paint::write(buf, x, y, area.right(), &[Span::styled(said, theme.style(Token::Muted))]);
        return;
    }
    let grid = Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
    // as many tiles as fit at a readable size, each an equal share of the row, and never more columns than there are posts to put in them
    let (gap, narrowest) = (1u16, 26u16);
    let columns = ((grid.width + gap) / (narrowest + gap)).clamp(1, (grid.width / 40).max(4)).min(posts.len() as u16);
    let wide = grid.width.saturating_sub(gap * (columns - 1)) / columns;
    // a wider tile gets taller, because the picture is the point of a media channel and
    // four rows of it on a big screen is a stamp rather than a thumbnail
    let pictures = posts.iter().any(|post| {
        app.post_previews.get(&post.id).is_some_and(|preview| preview.url.is_some())
    });
    let tall = match wide {
        34.. if pictures => (wide / 4).clamp(11, 18),
        34.. => 11,
        _ => 8,
    };
    let visible = (grid.height / tall).max(1);
    let row_of = app.post_index as u16 / columns;
    let first = (row_of + 1).saturating_sub(visible);
    for (index, post) in posts.iter().enumerate() {
        let row = index as u16 / columns;
        if row < first {
            continue;
        }
        let tile = Rect {
            x: grid.x + (index as u16 % columns) * (wide + gap),
            y: grid.y + (row - first) * tall,
            width: wide,
            height: tall,
        };
        if tile.bottom() > grid.bottom() {
            break;
        }
        let here = index == app.post_index;
        let lit = app.motion.to(&format!("tile:{}", post.id), f32::from(here), if here { 0.0 } else { 220.0 });
        // a tile is a line round a post rather than a fill, and the picked one's is lit
        let lamp = if app.focus == Pane::Channels { Token::Accent } else { Token::AccentDim };
        let edge = paint::mix(theme.color(Token::Border), theme.color(lamp), lit);
        paint::outline(buf, theme, tile, edge);
        let inside = Rect {
            x: tile.x + 2,
            y: tile.y + 1,
            width: tile.width.saturating_sub(4),
            height: tall - 2,
        };
        // which tile this is in the row the animation is counting. the list is walked from
        // the top, so this never goes under, but it is the arithmetic that says so
        let shown = index.saturating_sub(first as usize * columns as usize);
        let coming = app.motion.unfold(&format!("tiles:{}", app.forum.as_ref().map_or("", |(id, _)| id)), shown);
        let mut y = inside.y;
        let mut put = |spans: &[Span], y: &mut u16| {
            if *y < inside.bottom() {
                paint::write(buf, inside.x, *y, inside.right(), spans);
                *y += 1;
            }
        };
        let room = inside.width as usize;
        let title = if here { theme.bold(Token::TextStrong) } else { theme.bold(Token::Text) };
        for line in wrap(&post.title, room).into_iter().take(2) {
            put(&[Span::styled(fit(&line, room), title)], &mut y);
        }
        // what a post is that its title cannot say goes on the row the tags keep, because a tile
        // has no room for a line of its own: pinned is why it is at the top, locked is why it
        // cannot be written in, closed is why it does not move
        let marks = {
            let now = post.id.parse().ok().and_then(|id| app.standings.get(&id).copied());
            let mut words: Vec<&str> = Vec::new();
            if now.is_some_and(|now| now.pinned) {
                words.push("pinned");
            }
            match now.map(|now| (now.closed, now.locked)) {
                Some((true, true)) => words.push("closed and locked"),
                Some((true, false)) => words.push("closed"),
                Some((false, true)) => words.push("locked"),
                _ => {}
            }
            words.join(", ")
        };
        let last_row = !marks.is_empty() || !post.tags.is_empty();
        // the tag is how a post is found again, so it keeps the last row whatever the
        // words above it do
        let stop = inside.bottom() - u16::from(last_row);
        let preview = app.post_previews.get(&post.id);
        if let Some(preview) = preview {
            let rows = stop.saturating_sub(y);
            match &preview.path {
                Some(path) if crate::app::hidden_file(path) => {
                    put(&[Span::styled(fit("a hidden picture", room), theme.style(Token::Faint))], &mut y);
                }
                Some(path) if rows > 0 => {
                    let drawn = app.media.borrow_mut().get(path, inside.width, rows);
                    match drawn {
                        Some(image) => {
                            let mark = app.sharp.borrow_mut().mark(path, &image);
                            for line in image.marked(mark) {
                                put(&line.spans, &mut y);
                            }
                        }
                        None => put(&[Span::styled("[picture]", theme.style(Token::Faint))], &mut y),
                    }
                }
                None if preview.url.is_some() => {
                    let light = 0.5 + 0.5 * app.motion.breath(1600.0, 0.0);
                    let color = paint::mix(theme.color(Token::Border), theme.color(Token::Muted), light);
                    put(
                        &[Span::styled(fit("loading the picture", room), Style::default().fg(color))],
                        &mut y,
                    );
                }
                _ => {}
            }
        }
        // a post with no picture is not an empty frame: it gets the first of what it said
        if let Some(preview) = preview.filter(|preview| preview.url.is_none()) {
            let said = crate::markdown::plain(&preview.text);
            if !said.trim().is_empty() {
                for line in wrap(&said, room) {
                    if y >= stop {
                        break;
                    }
                    put(&[Span::styled(line, theme.style(Token::Muted))], &mut y);
                }
            }
        }
        if last_row {
            let mut spans: Vec<Span> = Vec::new();
            if !marks.is_empty() {
                spans.push(Span::styled(marks.clone(), theme.style(Token::Muted)));
            }
            if !post.tags.is_empty() {
                // the tag is cut to what the mark leaves, so a shut post still shows its tags
                let kept: usize = spans.iter().map(|span| cell_width(&span.content)).sum::<usize>() + 3;
                if !spans.is_empty() {
                    spans.push(Span::raw("   "));
                }
                let left = room.saturating_sub(kept);
                spans.push(Span::styled(fit(&post.tags.join(", "), left), theme.style(Token::Info)));
            }
            let mut last = inside.bottom() - 1;
            put(&spans, &mut last);
        }
        if !here {
            paint::veil(buf, tile, theme.paper(), coming);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_in_a_narrow_pane_draw_and_do_not_fall_over() {
        // twenty columns is under the gate the whole screen is drawn behind: the grid asks
        // for as many columns as fit at a readable size, which here is one, and then for a
        // tile narrower than the words it has to hold
        let mut app = App::new(crate::Theme::default());
        app.snapshot = crate::app::mock_snapshot();
        app.forum = Some(("c3".to_owned(), "showcase".to_owned()));
        app.snapshot.messages.clear();
        let area = Rect::new(0, 0, 20, 10);
        let mut buf = Buffer::empty(area);
        grid(&mut buf, &app, area);
        // and a pane with no room for a tile at all, which is a window resized to nothing
        grid(&mut buf, &app, Rect::new(0, 0, 20, 3));
        assert_eq!(buf.area, area, "the tiles are drawn inside the pane they were given");
        // a forum with nothing in it says how to start a post rather than drawing an empty
        // frame, and says it in a pane narrower than the sentence
        app.snapshot.posts.clear();
        grid(&mut buf, &app, area);
        let said: String = (0..area.width * area.height)
            .map(|at| buf[(at % area.width, at / area.width)].symbol().to_owned())
            .collect();
        assert!(said.contains("no posts yet"), "the empty pane says nothing: {said:?}");
    }
}
