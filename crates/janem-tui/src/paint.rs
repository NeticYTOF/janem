//! Paint: colour arithmetic, slabs of colour, and lists.
//!
//! The interface is built out of planes rather than boxes. A pane is a tone, a field is
//! a slab whose top and bottom edges are half a cell tall, and a drawer is a slab that
//! stands on the status line. Everything that knows how to do that to a buffer is here.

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
    /// what fills the row when the keys are on it, for a row that is not like the others
    pub fill: Option<Color>,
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

/// the tone of a row that is open or picked while the keys are somewhere else: a step
/// lighter than whatever plane it lies on
pub fn raised(theme: &Theme, plane: Color) -> Color {
    mix(plane, theme.color(Token::TextStrong), 0.15)
}

/// turn a run of cells to ink on one colour, whatever colours the words had
///
/// a swatch is a picture of a colour rather than a word, and a nameplate has a ground of
/// its own rather than the row's, so those two keep what they came with
fn ink(buf: &mut Buffer, theme: &Theme, area: Rect, ground: Color, color: Color) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if cell.bg != ground {
                continue;
            }
            cell.set_bg(color);
            if cell.symbol() != "\u{2588}" {
                cell.set_fg(theme.color(Token::Bg));
            }
        }
    }
}

/// draw a list, and say how far it was scrolled
///
/// the row the keys are on is filled with the accent and written in ink, and it is the
/// only thing on screen that is, so there is never a question of where a key will land.
/// it fills on the frame the key arrives; the row it left cools down behind it
#[allow(clippy::too_many_arguments)]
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
    let lit = raised(theme, plane);
    for (index, row) in rows.iter().enumerate().skip(offset).take(height) {
        let line = Rect { y: area.y + (index - offset) as u16, height: 1, ..area };
        let here = selected == Some(index);
        let full = if here || row.quiet { 1.0 } else { 0.0 };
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
        let ground = mix(plane, lit, glow);
        if glow > 0.0 {
            tint(buf, line, ground);
        }
        let right = width_of(&row.right) as u16;
        let edge = area.right().saturating_sub(1);
        let limit = if right > 0 { edge.saturating_sub(right + 1) } else { edge };
        write(buf, area.x + 2, line.y, limit, &row.left);
        write(buf, edge.saturating_sub(right), line.y, edge, &row.right);
        if here && focused {
            ink(buf, theme, line, ground, row.fill.unwrap_or(theme.color(Token::Accent)));
        }
    }
    thumb(buf, theme, area, offset, rows.len(), plane);
    offset
}

/// how far down a long list the window is, on the edge of the list
fn thumb(buf: &mut Buffer, theme: &Theme, area: Rect, offset: usize, total: usize, plane: Color) {
    let height = area.height as usize;
    if total <= height || height < 3 {
        return;
    }
    let tall = (height * height / total).max(1);
    let at = offset * (height - tall) / (total - height);
    for row in at..at + tall {
        buf[(area.right() - 1, area.y + row as u16)]
            .set_symbol("\u{2590}")
            .set_fg(mix(plane, theme.color(Token::BorderFocus), 0.8));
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
