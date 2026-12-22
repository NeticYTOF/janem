//! Paint: colour arithmetic, slabs of colour, and lists.
//!
//! The interface is built out of planes rather than boxes. A pane is a tone, a field is
//! a slab of a brighter tone whose top and bottom edges are half a cell tall, and a
//! popup is a slab over a room with the lights turned down. Everything that knows how to
//! do that to a buffer is here.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::app::App;
use crate::theme::{Theme, Token};
use crate::ui::cell_width;

fn rgb(color: Color) -> Option<(u8, u8, u8)> {
    match color {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        _ => None,
    }
}

/// a colour part way between two others. a colour the terminal names itself has no
/// numbers to mix, so it changes over at the half way point
pub fn mix(from: Color, to: Color, share: f32) -> Color {
    let share = share.clamp(0.0, 1.0);
    match (rgb(from), rgb(to)) {
        (Some(a), Some(b)) => {
            let one = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share).round() as u8;
            Color::Rgb(one(a.0, b.0), one(a.1, b.1), one(a.2, b.2))
        }
        _ if share < 0.5 => from,
        _ => to,
    }
}

fn luminance((r, g, b): (u8, u8, u8)) -> f32 {
    let one = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * one(r) + 0.7152 * one(g) + 0.0722 * one(b)
}

/// how far apart two colours are for reading, one to twenty one
pub fn contrast(a: Color, b: Color) -> f32 {
    let (Some(a), Some(b)) = (rgb(a), rgb(b)) else {
        return 21.0;
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// a colour somebody else chose, moved toward the text colour until it can be read
///
/// a role colour is picked on discord's own background by a person who has never seen
/// this one, and navy on pine is a name nobody can read
pub fn legible(color: Color, on: Color, text: Color) -> Color {
    let mut out = color;
    for step in 1..=8 {
        if contrast(out, on) >= 4.5 {
            break;
        }
        out = mix(color, text, step as f32 / 8.0);
    }
    out
}

/// fill a rectangle with a tone, taking whatever was drawn there with it
pub fn fill(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            cell.reset();
            cell.set_bg(color);
        }
    }
}

/// change the tone under a rectangle and leave what is written on it
pub fn tint(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    buf.set_style(area, Style::default().bg(color));
}

/// a slab: a field of colour whose first and last rows are half a cell tall
///
/// the half that is not the slab keeps the tone that was already there, so a slab sits
/// on anything
pub fn slab(buf: &mut Buffer, area: Rect, color: Color) {
    let area = area.intersection(buf.area);
    if area.height < 2 {
        fill(buf, area, color);
        return;
    }
    edge(buf, Rect { height: 1, ..area }, color, "\u{2584}");
    edge(buf, Rect { y: area.bottom() - 1, height: 1, ..area }, color, "\u{2580}");
    fill(buf, Rect { y: area.y + 1, height: area.height - 2, ..area }, color);
}

fn edge(buf: &mut Buffer, area: Rect, color: Color, half: &str) {
    for x in area.left()..area.right() {
        let cell = &mut buf[(x, area.y)];
        let under = cell.bg;
        cell.reset();
        cell.set_symbol(half);
        cell.set_fg(color);
        cell.set_bg(under);
    }
}

/// draw everything in a rectangle nearer to one colour, as if seen through a veil of it
pub fn veil(buf: &mut Buffer, area: Rect, color: Color, share: f32) {
    if share <= 0.0 {
        return;
    }
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            cell.fg = mix(cell.fg, color, share);
            cell.bg = mix(cell.bg, color, share);
        }
    }
}

/// write spans from a point, stopping at `end`. returns the column after the last one
pub fn write(buf: &mut Buffer, x: u16, y: u16, end: u16, spans: &[Span]) -> u16 {
    let mut x = x;
    if y < buf.area.top() || y >= buf.area.bottom() {
        return x;
    }
    let end = end.min(buf.area.right());
    for span in spans {
        if x >= end {
            break;
        }
        x = buf.set_span(x, y, span, end - x).0;
    }
    x
}

/// how many cells a run of spans takes
pub fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(|span| cell_width(&span.content)).sum()
}

/// one row of a list
#[derive(Default)]
pub struct Row<'a> {
    /// what the row is, from the left
    pub left: Vec<Span<'a>>,
    /// what is true of it, against the right edge
    pub right: Vec<Span<'a>>,
    /// what this row is called between frames, so the light it leaves behind can fade
    pub key: String,
    /// open, though the cursor is somewhere else
    pub quiet: bool,
    /// a line of air, a heading or anything else the cursor never lands on
    pub inert: bool,
}

/// where a list is scrolled to
///
/// the row under the cursor sits in the middle of the pane until the list runs out in
/// either direction, so there is always something to see on both sides of it
pub fn window(selected: usize, total: usize, rows: usize) -> usize {
    if total <= rows {
        0
    } else {
        selected.saturating_sub(rows / 2).min(total - rows)
    }
}

/// draw a list, and say how far it was scrolled
///
/// the cursor's row lights the moment it is reached. the row it came from cools down
/// over a few frames, and the bar at the left runs between the two an eighth of a cell
/// at a time, so the eye is led rather than made to look again
pub fn list(
    buf: &mut Buffer,
    app: &App,
    name: &str,
    area: Rect,
    rows: &[Row],
    selected: Option<usize>,
    focused: bool,
    plane: Color,
) -> usize {
    let theme = &app.theme;
    let height = area.height as usize;
    if height == 0 || area.width < 3 {
        return 0;
    }
    let offset = window(selected.unwrap_or(0), rows.len(), height);
    let lit = theme.color(Token::SurfaceAlt);
    for (index, row) in rows.iter().enumerate().skip(offset).take(height) {
        let y = area.y + (index - offset) as u16;
        let here = selected == Some(index);
        let full = if here && focused {
            1.0
        } else if row.quiet || here {
            0.45
        } else {
            0.0
        };
        let glow = if row.inert {
            0.0
        } else {
            // up at once, down slowly
            let cooling = app.motion.to(
                &format!("{name}:{}", row.key),
                full,
                if full > 0.0 { 0.0 } else { 220.0 },
            );
            cooling.max(full)
        };
        if glow > 0.0 {
            tint(buf, Rect { y, height: 1, ..area }, mix(plane, lit, glow));
        }
        let right = width_of(&row.right) as u16;
        let edge = area.right().saturating_sub(1);
        let limit = if right > 0 { edge.saturating_sub(right + 1) } else { edge };
        write(buf, area.x + 2, y, limit, &row.left);
        write(buf, edge.saturating_sub(right), y, edge, &row.right);
    }
    if let (Some(at), true) = (selected, focused) {
        let to = at.saturating_sub(offset) as f32;
        let at = app.motion.to(&format!("{name}:cursor"), to, 110.0);
        cursor(buf, theme, area, at);
    }
    offset
}

/// the bar beside the row under the cursor, at a height that need not be a whole row
fn cursor(buf: &mut Buffer, theme: &Theme, area: Rect, at: f32) {
    let color = theme.color(Token::Accent);
    let marker = theme.icons.selection.trim_end();
    let eighths = (at.max(0.0) * 8.0).round() as u16;
    let (row, part) = (eighths / 8, eighths % 8);
    let y = area.y + row;
    if y >= area.bottom() {
        return;
    }
    if part == 0 {
        buf[(area.x, y)].set_symbol(marker).set_fg(color);
        return;
    }
    // between two rows the bar is the bottom of one cell and the top of the next. there
    // are glyphs for a cell filled from the bottom and none for one filled from the top,
    // so the lower half is the same glyph with its colours the other way round
    let glyph = |part: u16| char::from_u32(0x2580 + u32::from(part)).unwrap_or('\u{2588}');
    let top = &mut buf[(area.x, y)];
    top.set_char(glyph(8 - part)).set_fg(color);
    if y + 1 < area.bottom() {
        let below = &mut buf[(area.x, y + 1)];
        let under = below.bg;
        below.set_char(glyph(8 - part)).set_fg(under).set_bg(color);
    }
}

/// a run of keys and what they do, the keys brighter than the words
///
/// the hints are written as sentences, `j/k scroll  i type`, with two spaces between
/// one and the next, so they can be read back and searched as words
pub fn keys(theme: &Theme, text: &str) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    for (index, hint) in text.split("  ").filter(|hint| !hint.is_empty()).enumerate() {
        if index > 0 {
            out.push(Span::raw("  "));
        }
        let hint = hint.trim();
        match hint.split_once(' ') {
            Some((key, rest)) => {
                out.push(Span::styled(key.to_owned(), theme.style(Token::Text)));
                out.push(Span::styled(format!(" {rest}"), theme.style(Token::Faint)));
            }
            None => out.push(Span::styled(hint.to_owned(), theme.style(Token::Faint))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mix_starts_at_one_colour_and_ends_at_the_other() {
        let (a, b) = (Color::Rgb(0, 100, 200), Color::Rgb(100, 0, 200));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), Color::Rgb(50, 50, 200));
        // a colour with no numbers changes over rather than turning into something else
        assert_eq!(mix(Color::Red, a, 0.2), Color::Red);
        assert_eq!(mix(Color::Red, a, 0.8), a);
    }

    #[test]
    fn a_role_colour_nobody_could_read_is_moved_until_they_can() {
        let plane = Token::Canvas.default_color();
        let text = Token::TextStrong.default_color();
        for role in [Color::Rgb(0, 0, 90), Color::Rgb(20, 40, 30), Color::Rgb(120, 0, 0)] {
            assert!(contrast(role, plane) < 4.5);
            assert!(contrast(legible(role, plane, text), plane) >= 4.5, "{role:?}");
        }
        // and one that already reads is left exactly as it was chosen
        let fine = Color::Rgb(0xf0, 0xc0, 0x60);
        assert_eq!(legible(fine, plane, text), fine);
    }

    #[test]
    fn a_window_keeps_the_cursor_in_it() {
        for total in [3usize, 10, 40] {
            for rows in [1usize, 5, 12] {
                for selected in 0..total {
                    let from = window(selected, total, rows);
                    assert!(selected >= from && selected < from + rows, "{selected} {total} {rows}");
                }
            }
        }
    }
}
