//! The first thing anybody sees: the name, one sentence, one key.
//!
//! The name is five glazed tiles, a letter to each, because that is what the client is
//! made of once there are people in it. The dot of the j is the only thing that moves. It
//! drops into place when janem starts, and while discord's window is open it hops, which
//! is the whole progress indicator.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::Span;

use super::write::sentence;
use crate::app::{App, LoginState};
use crate::paint;
use crate::theme::Token;

/// the name in pixels, two to a cell, without the dot
const NAME: [&str; 14] = [
    "                                             ",
    "                                             ",
    "                                             ",
    "  ##   #####   ######    #####   ########### ",
    "  ##   ######  #######  #######  ############",
    "  ##       ##  ##   ##  ##   ##  ##   ##   ##",
    "  ##   ######  ##   ##  #######  ##   ##   ##",
    "  ##  #######  ##   ##  #######  ##   ##   ##",
    "  ##  ##   ##  ##   ##  ##       ##   ##   ##",
    "  ##  #######  ##   ##  #######  ##   ##   ##",
    "  ##   ######  ##   ##   ######  ##   ##   ##",
    "  ##                                         ",
    "####                                         ",
    "###                                          ",
];
/// which columns of the name each letter is, one tile to a letter
const LETTERS: [(usize, usize); 5] = [(0, 4), (6, 13), (15, 22), (24, 31), (33, 45)];
/// glaze either side of a letter
const RIM: usize = 2;
/// every letter with its rim, and a cell of wall between one tile and the next
const NAME_WIDTH: u16 = 61;
/// pixels of glaze above the name for the dot to move in
const SKY: usize = 4;
/// how tall a tile is in pixels: the sky, the name, and a rim under it
const TILE: usize = SKY + NAME.len() + RIM;

pub(super) fn draw(buf: &mut Buffer, app: &App, state: &LoginState, area: Rect) {
    let theme = &app.theme;
    let plane = theme.color(Token::Surface);
    paint::fill(buf, area, plane);
    let big = area.width >= NAME_WIDTH + 6 && area.height >= 23;
    let name_rows = if big { (TILE / 2) as u16 } else { 1 };
    let wide = 50u16.min(area.width.saturating_sub(4));

    // every state has the same shape, so nothing jumps when one turns into the next: a
    // line that says where things are, and a sentence or two about what that means
    let width = wide as usize;
    let key = |key: &str, words: &str| {
        vec![
            Span::styled(format!(" {key} "), theme.bold(Token::Bg).bg(theme.color(Token::Accent))),
            Span::styled(format!("  {words}"), theme.bold(Token::TextStrong)),
        ]
    };
    let line = |words: &str, token| vec![Span::styled(words.to_owned(), theme.bold(token))];
    let mut busy = false;
    let (head, more): (Vec<Vec<Span>>, &str) = match state {
        LoginState::Idle => (
            vec![key("enter", "sign in with discord")],
            "a small window opens on discord's own login page. sign in there, it closes itself after.",
        ),
        LoginState::Opening => {
            busy = true;
            (vec![line("opening the sign-in window", Token::TextStrong)], "it can take a second or two.")
        }
        LoginState::Waiting => {
            busy = true;
            (
                vec![line("waiting for you to finish signing in", Token::TextStrong)],
                "the window is titled discord, it closes itself when it is done.",
            )
        }
        LoginState::Capturing => {
            busy = true;
            (vec![line("saving your session", Token::TextStrong)], "almost there.")
        }
        LoginState::Failed(reason) => {
            let mut head: Vec<Vec<Span>> = sentence(theme, reason, width, Token::Danger)
                .into_iter()
                .take(3)
                .map(|span| vec![span])
                .collect();
            head.push(Vec::new());
            head.push(key("enter", "try again"));
            (head, "")
        }
        LoginState::Blocked(reason) => {
            busy = true;
            let head = sentence(theme, reason, width, Token::Warn)
                .into_iter()
                .take(3)
                .map(|span| vec![span])
                .collect();
            (head, "the window is still open, finish what discord asked for there.")
        }
    };

    let mut lines: Vec<Vec<Span>> = vec![vec![Span::styled(
        "a discord client that lives in your terminal",
        theme.style(Token::Muted),
    )]];
    lines.push(Vec::new());
    if big {
        lines.push(Vec::new());
    }
    lines.extend(head);
    if !more.is_empty() {
        lines.push(Vec::new());
        lines.extend(sentence(theme, more, width, Token::Muted).into_iter().map(|span| vec![span]));
    }

    let tall = name_rows + 1 + lines.len() as u16;
    let top = area.y + (area.height.saturating_sub(tall + 2)) / 2;
    let left = area.x + (area.width - if big { NAME_WIDTH } else { wide }) / 2;
    if big {
        name(buf, app, left, top, busy);
    } else {
        paint::write(
            buf,
            left,
            top,
            area.right(),
            &[Span::styled("janem", theme.bold(Token::TextStrong))],
        );
    }
    let mut y = top + name_rows + u16::from(big);
    for (at, spans) in lines.iter().enumerate() {
        if y >= area.bottom() - 1 {
            break;
        }
        paint::write(buf, left, y, area.right(), spans);
        // the words come up one after another on the first frame, and never again
        let shown = app.motion.enter(&format!("login:{at}"), 260.0 + 90.0 * at as f32);
        paint::veil(buf, Rect { x: left, y, width: wide + 1, height: 1 }, plane, 1.0 - shown);
        y += 1;
    }
    let quit = [
        Span::styled("q", theme.style(Token::Text)),
        Span::styled("  quit", theme.style(Token::Faint)),
    ];
    paint::write(buf, left, area.bottom() - 2, area.right(), &quit);
}

fn name(buf: &mut Buffer, app: &App, left: u16, top: u16, busy: bool) {
    let theme = &app.theme;
    let ink = theme.color(Token::Bg);
    let paper = theme.color(Token::TextStrong);
    // how high the dot is off its seat, in pixels
    let lift = if busy {
        match app.motion.cycle(760.0) {
            // thrown up and pulled back: a parabola, not a slide
            Some(at) => (4.0 * at * (1.0 - at) * SKY as f32).round() as usize,
            None => 0,
        }
    } else {
        ((1.0 - app.motion.enter("login:dot", 420.0)) * SKY as f32).round() as usize
    };
    let seat = SKY - lift.min(SKY);
    let mut x = left;
    for (index, (from, to)) in LETTERS.iter().enumerate() {
        let glaze = super::HUES[index];
        let pixel = |column: usize, y: usize| -> Color {
            let Some(column) = column.checked_sub(RIM).filter(|at| from + at < *to) else {
                return glaze;
            };
            if index == 0 && column >= 2 && (y == seat || y == seat + 1) {
                return paper;
            }
            let row = y.checked_sub(SKY).and_then(|y| NAME.get(y));
            match row {
                Some(row) if row.as_bytes().get(from + column) == Some(&b'#') => ink,
                _ => glaze,
            }
        };
        for column in 0..to - from + RIM * 2 {
            for row in 0..TILE / 2 {
                let at = (x + column as u16, top + row as u16);
                if at.0 < buf.area.right() && at.1 < buf.area.bottom() {
                    buf[at]
                        .set_symbol("\u{2580}")
                        .set_fg(pixel(column, row * 2))
                        .set_bg(pixel(column, row * 2 + 1));
                }
            }
        }
        x += (to - from + RIM * 2) as u16 + 1;
    }
}
