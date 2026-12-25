//! The first thing anybody sees: the name, one sentence, and three ways in.
//!
//! The name is five glazed tiles, a letter to each, because that is what the client is
//! made of once there are people in it. The dot of the j is the only thing that moves. It
//! drops into place when janem starts, and while there is something to wait for it hops,
//! which is the whole progress indicator.
//!
//! Every step has the same shape: a line that says where things are, the rows or the fields,
//! and under them what went wrong or a sentence about what this does. A code to scan is the
//! exception, because it needs the room.

use janem_discord::sign_in::{About, Doing, MfaMethod, QrCode, Step, Way};
use janem_discord::SignIn;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::write::sentence;
use super::text::fit_keys;
use super::{cell_width, fit};
use crate::app::App;
use crate::paint;
use crate::theme::{Theme, Token};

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

/// what a code is drawn on and in. a camera has to tell one from the other whatever the
/// terminal and the theme are, so these two are not the theme's to choose
const PAPER: Color = Color::Rgb(0xff, 0xff, 0xff);
const INK: Color = paint::BLACK;
/// how many squares of margin a code has round it, the most that fits. four is what the
/// standard asks for, and two is as few as a phone can be counted on to put up with
const MARGINS: [usize; 3] = [4, 3, 2];
/// the squares along a side of the code discord asks for, to keep its place while it comes
const SQUARES: usize = 33;
/// the least room the words beside a code can say anything in
const BESIDE: u16 = 20;

/// how many rows the tallest step has under the name
const TALLEST: u16 = 12;

/// one row of the screen
enum Line {
    Words(Vec<Span<'static>>),
    /// a row of a list: its number, what it is, and whether the keys are on it
    Row(usize, &'static str, bool),
    /// a line to type in: what it is for, what is in it, and whether the keys are
    Field(&'static str, String, bool),
}

/// some rows that belong together, and how soon they go when there is no room: nought never
struct Block(u8, Vec<Line>);

fn words(spans: Vec<Span<'static>>) -> Line {
    Line::Words(spans)
}

fn head(theme: &Theme, text: &str, width: usize, token: Token) -> Block {
    let lines = super::wrap(text, width).into_iter().take(3);
    Block(0, lines.map(|line| words(vec![Span::styled(line, theme.bold(token))])).collect())
}

/// what a step means, in a sentence or two that a short terminal can do without
fn about(theme: &Theme, text: &str, width: usize) -> Block {
    let lines = sentence(theme, text, width, Token::Muted);
    Block(2, lines.into_iter().map(|span| words(vec![span])).collect())
}

fn air() -> Block {
    Block(1, vec![words(Vec::new())])
}

/// a way in, and what choosing it means
fn way(way: Way) -> (&'static str, &'static str) {
    match way {
        Way::Qr => (
            "scan a code with your phone",
            "for a phone that has the discord app signed in. scan the code, say yes, and that is all.",
        ),
        Way::Password => (
            "email or phone, and password",
            "typed here and sent to discord. a code from an app or a text message works too.",
        ),
        Way::Token => (
            "paste a token",
            "for a session token you already have. whoever holds one is you, so only ever use your own.",
        ),
    }
}

fn doing(doing: Doing) -> &'static str {
    match doing {
        Doing::CheckingToken => "asking discord whose token this is",
        Doing::CheckingPassword => "signing in",
        Doing::Texting => "asking discord to text you a code",
        Doing::CheckingCode => "checking the code",
        Doing::FetchingQr => "getting a code from discord",
        Doing::Finishing => "the phone said yes, signing in",
    }
}

/// what a step says, and its keys
fn step(theme: &Theme, sign_in: &SignIn, width: usize) -> (Vec<Block>, &'static str) {
    let mut out: Vec<Block> = Vec::new();
    let title = |text: &str| head(theme, text, width, Token::TextStrong);
    let masked = |count: usize| "\u{2022}".repeat(count);
    let mut keys = "";
    // what went wrong is said where the sentence about the step would be, because once
    // something has gone wrong that is what somebody needs to read
    // a complaint about one field is drawn under that field, so it is clear which one
    // to change; anything else is said where the sentence about the step would be
    let per_field = sign_in.about.is_some()
        && matches!(sign_in.step, Step::Token | Step::Password);
    let outcome = |out: &mut Vec<Block>, text: &str| {
        out.push(air());
        out.push(match (&sign_in.error, sign_in.doing) {
            (_, Some(now)) => head(theme, doing(now), width, Token::Info),
            (Some(why), None) if !per_field => head(theme, why, width, Token::Danger),
            (None, None) => about(theme, text, width),
            // the field itself carries the words, so this says what the step is
            _ => about(theme, text, width),
        });
    };
    let back = |keys| if sign_in.doing.is_some() { "esc stop" } else { keys };
    match &sign_in.step {
        Step::Choose => {
            if let Some(why) = &sign_in.error {
                out.push(head(theme, why, width, Token::Danger));
                out.push(air());
            }
            let rows = Way::ALL.iter().enumerate();
            out.push(Block(
                0,
                rows.map(|(at, one)| Line::Row(at + 1, way(*one).0, at == sign_in.picked)).collect(),
            ));
            out.push(air());
            out.push(about(theme, way(Way::ALL[sign_in.picked]).1, width));
            keys = match (sign_in.error.is_some(), sign_in.adding) {
                (true, true) => "enter try again  j/k move  esc back",
                (true, false) => "enter try again  j/k move  q quit",
                (false, true) => "enter pick  j/k move  esc back",
                (false, false) => "enter pick  j/k move  q quit",
            };
        }
        Step::Saving => {
            out.extend([title("saving your session"), air(), about(theme, "almost there.", width)]);
        }
        Step::Token => {
            out.extend([title("paste a token"), air()]);
            let text = masked(sign_in.token.count());
            out.push(Block(0, vec![Line::Field("token", text, sign_in.typing())]));
            if sign_in.about == Some(About::Token)
                && let Some(why) = &sign_in.error
            {
                out.push(head(theme, why, width, Token::Danger));
            }
            outcome(
                &mut out,
                "janem asks discord whose it is, then keeps it in this machine's own secure store and nowhere else.",
            );
            keys = back("enter sign in  esc back");
        }
        Step::Password => {
            out.extend([title("email or phone, and password"), air()]);
            let typing = sign_in.typing();
            let here = typing && !sign_in.on_password;
            out.push(Block(
                0,
                vec![Line::Field("email or phone", sign_in.login.show().to_owned(), here)],
            ));
            if sign_in.about == Some(About::Login)
                && let Some(why) = &sign_in.error
            {
                out.push(head(theme, why, width, Token::Danger));
            }
            out.push(Block(
                0,
                vec![Line::Field(
                    "password",
                    masked(sign_in.password.count()),
                    typing && sign_in.on_password,
                )],
            ));
            if sign_in.about == Some(About::Password)
                && let Some(why) = &sign_in.error
            {
                out.push(head(theme, why, width, Token::Danger));
            }
            outcome(
                &mut out,
                "discord can lock an account for a while when a password turns up somewhere new, so scanning a code is the safer way in. the password is sent once and never kept. if discord wants a captcha, scan a code instead.",
            );
            keys = back("enter sign in  tab switch  esc back");
        }
        Step::MfaMethod => {
            out.extend([title("discord wants a second step"), air()]);
            let rows = sign_in.methods().iter().enumerate();
            out.push(Block(
                0,
                rows.map(|(at, method)| {
                    let said = match method {
                        MfaMethod::Totp => "your authenticator app",
                        MfaMethod::Sms => "a text message to your phone",
                    };
                    Line::Row(at + 1, said, at == sign_in.picked)
                })
                .collect(),
            ));
            outcome(&mut out, "the password was right. pick where the code comes from.");
            keys = back("enter pick  j/k move  esc back");
        }
        Step::MfaCode(method) => {
            let (said, more) = match (method, &sign_in.sent_to) {
                (MfaMethod::Totp, _) => (
                    "the code from your authenticator app".to_owned(),
                    "open the app, find discord in it, and type the six digits it shows.",
                ),
                (MfaMethod::Sms, Some(to)) => (
                    format!("discord texted a code to {to}"),
                    "it can take a minute. esc goes back, where you can ask for another.",
                ),
                (MfaMethod::Sms, None) => (
                    "discord texted you a code".to_owned(),
                    "it can take a minute. esc goes back, where you can ask for another.",
                ),
            };
            out.extend([title(&said), air()]);
            let text = masked(sign_in.code.count());
            out.push(Block(0, vec![Line::Field("code", text, sign_in.typing())]));
            outcome(&mut out, more);
            keys = back("enter check it  esc back");
        }
        Step::Qr => {
            let said = match (&sign_in.scanned, sign_in.doing, sign_in.again) {
                (Some(name), Some(_), _) => (format!("signing in as {name}"), "the phone said yes. almost there."),
                (Some(name), None, _) => (format!("hello {name}"), "now say yes on the phone."),
                (None, Some(_), Some((again, of))) => (
                    "that code ran out".to_owned(),
                    match of.saturating_sub(again) {
                        0 => "another is on its way, and it is the last one.",
                        _ => "another is on its way.",
                    },
                ),
                (None, Some(now), None) => (doing(now).to_owned(), "it takes a second or two."),
                (None, None, _) => (
                    "scan this with the discord app".to_owned(),
                    "on your phone it is under your picture, settings, scan QR code. when a code runs out another takes its place.",
                ),
            };
            let token = if sign_in.scanned.is_some() { Token::Ok } else { Token::TextStrong };
            out.extend([head(theme, &said.0, width, token), air(), about(theme, said.1, width)]);
            keys = "esc back";
        }
    }
    (out, keys)
}

/// how many rows some blocks take
fn tall(blocks: &[Block]) -> usize {
    blocks.iter().map(|block| block.1.len()).sum()
}

/// let go of what matters least until the rest fits, the last of it first
fn squeeze(blocks: &mut Vec<Block>, room: usize) {
    for weight in [4, 3, 2, 1] {
        while tall(blocks) > room
            && let Some(at) = blocks.iter().rposition(|block| block.0 == weight)
        {
            blocks.remove(at);
        }
    }
}

pub(super) fn draw(buf: &mut Buffer, app: &App, sign_in: &SignIn, area: Rect) {
    let theme = &app.theme;
    let plane = theme.color(Token::Surface);
    paint::fill(buf, area, plane);
    if sign_in.step == Step::Qr {
        scan(buf, app, sign_in, area);
        return;
    }
    let big = area.width >= NAME_WIDTH + 6 && area.height >= 24;
    let name_rows = if big { (TILE / 2) as u16 } else { 1 };
    let wide = 50u16.min(area.width.saturating_sub(4));

    let pitch = "a discord client that lives in your terminal";
    let mut blocks = vec![air()];
    if cell_width(pitch) <= wide as usize {
        let pitch = Span::styled(pitch, theme.style(Token::Muted));
        blocks.insert(0, Block(3, vec![words(vec![pitch])]));
    }
    if big {
        blocks.push(Block(4, vec![words(Vec::new())]));
    }
    let (said, keys) = step(theme, sign_in, wide as usize);
    blocks.extend(said);
    // the keys are on the last row but one, and nothing runs into them
    let gap = u16::from(big);
    squeeze(&mut blocks, (area.height - 2 - name_rows - gap * 2) as usize);

    // the name stays where it is from one step to the next, so its place is worked out from
    // the tallest of them rather than from the one that is up. there are always two rows for
    // the keys under it
    let room = area.height.saturating_sub(name_rows + gap + 2);
    let top = area.y + (room.saturating_sub(TALLEST) / 2).min(room.saturating_sub(tall(&blocks) as u16));
    let left = area.x + (area.width - if big { NAME_WIDTH } else { wide }) / 2;
    if big {
        name(buf, app, left, top, busy(sign_in));
    } else {
        let name = [Span::styled("janem", theme.bold(Token::TextStrong))];
        paint::write(buf, left, top, area.right(), &name);
    }
    // what was turned down shakes its head, once
    let shake = sign_in.error.as_ref().map_or(0.0, |why| {
        let at = app.motion.enter(&format!("refused:{why}"), 520.0);
        (at * std::f32::consts::TAU * 2.0).sin() * (1.0 - at) * 5.0
    });
    let x = left.saturating_add_signed((shake.round() as i16).clamp(-2, 2));
    lines(buf, app, &blocks, Rect { x, y: top + name_rows + gap, width: wide, height: area.height });
    paint::write(buf, left, area.bottom() - 2, area.right(), &paint::keys(theme, &fit_keys(keys, "  ", wide as usize)));
}

/// whether there is something to wait for
fn busy(sign_in: &SignIn) -> bool {
    sign_in.doing.is_some() || sign_in.step == Step::Saving
}

/// write some blocks down from a corner, a row to a line
fn lines(buf: &mut Buffer, app: &App, blocks: &[Block], area: Rect) {
    let theme = &app.theme;
    let end = area.right();
    for (at, line) in blocks.iter().flat_map(|block| &block.1).enumerate() {
        let y = area.y + at as u16;
        if y + 1 >= buf.area.bottom() {
            break;
        }
        match line {
            Line::Words(spans) => {
                paint::write(buf, area.x, y, end, spans);
            }
            Line::Row(number, words, here) => {
                let style = theme.style(if *here { Token::Bg } else { Token::Text });
                let count = theme.style(if *here { Token::Bg } else { Token::Faint });
                if *here {
                    let row = Rect { y, height: 1, ..area };
                    paint::fill(buf, row, theme.color(Token::Accent));
                }
                let weight = if *here { Modifier::BOLD } else { Modifier::empty() };
                let spans = [
                    Span::styled(format!(" {number}  "), count),
                    Span::styled(fit(words, area.width.saturating_sub(4) as usize), style.add_modifier(weight)),
                ];
                paint::write(buf, area.x, y, end, &spans);
            }
            Line::Field(label, text, here) => field(buf, theme, Rect { y, height: 1, ..area }, label, text, *here),
        }
        // the words come up one after another on the first frame, and quicker than that from
        // one step to the next
        let shown = app.motion.enter(&format!("login:{at}"), 260.0 + 90.0 * at as f32);
        let step = match &app.screen {
            crate::app::Screen::Login(state) => format!("step:{:?}:{at}", state.step),
            crate::app::Screen::Main => String::new(),
        };
        let shown = shown.min(app.motion.enter(&step, 130.0 + 30.0 * at as f32));
        let row = Rect { y, height: 1, width: area.width + 1, ..area };
        paint::veil(buf, row, theme.color(Token::Surface), 1.0 - shown);
    }
}

/// a line to type in: ruled under, with a mark in front of the one the letters go to
fn field(buf: &mut Buffer, theme: &Theme, area: Rect, label: &str, text: &str, here: bool) {
    let style = theme.style(if here { Token::TextStrong } else { Token::Muted });
    // the label takes sixteen cells where there are sixteen to spare. a narrow screen gives
    // it less, because a field eleven cells wide shows the end of an address and nothing
    // else, and the address is the thing being typed
    let x = area.x + (area.width / 3).clamp(10, 16);
    paint::write(buf, area.x, area.y, x, &[Span::styled(fit(label, (x - area.x).saturating_sub(2) as usize), style)]);
    let strip = Rect { x, width: area.right() - x, ..area };
    let rule = if here { Token::Accent } else { Token::BorderFocus };
    for at in strip.left()..strip.right() {
        buf[(at, strip.y)]
            .set_fg(theme.color(rule))
            .set_style(Style::default().add_modifier(Modifier::UNDERLINED));
    }
    // what was typed last is what somebody wants to see, so a long line loses its start
    let room = strip.width.saturating_sub(3) as usize;
    let mut start = text.len();
    for (at, _) in text.char_indices().rev() {
        if cell_width(&text[at..]) > room {
            break;
        }
        start = at;
    }
    let ink = theme.style(Token::Text).add_modifier(Modifier::UNDERLINED);
    // a line that lost its start says so, rather than reading as an address that begins
    // with the middle of one
    let words = [Span::styled(
        if start > 0 { format!("\u{2026}{}", &text[start..]) } else { text[start..].to_owned() },
        ink,
    )];
    let at = paint::write(buf, x + 1, area.y, strip.right(), &words);
    if here && at < strip.right() {
        buf[(at, area.y)].set_bg(theme.color(Token::Accent)).set_fg(theme.paper());
    }
}

/// where a code goes: its margin, and whether the words are beside it or under it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    margin: usize,
    beside: bool,
    /// how many cells it takes across and down
    size: (u16, u16),
}

/// the place for a code of so many squares, or nothing when the terminal has none for it
fn place(squares: usize, area: Rect) -> Option<Place> {
    let sized = |margin: usize| {
        let side = squares + margin * 2;
        (side as u16, side.div_ceil(2) as u16)
    };
    let find = |beside: bool| {
        MARGINS.into_iter().find_map(|margin| {
            let size = sized(margin);
            let fits = if beside {
                size.0 + 3 + BESIDE <= area.width && size.1 <= area.height
            } else {
                size.0 <= area.width && size.1 + 8 <= area.height
            };
            fits.then_some(Place { margin, beside, size })
        })
    };
    find(true).or_else(|| find(false))
}

/// a code to scan, with what to do about it beside it, or under it on a narrow screen
fn scan(buf: &mut Buffer, app: &App, sign_in: &SignIn, area: Rect) {
    let theme = &app.theme;
    let squares = sign_in.qr.as_ref().map_or(SQUARES, |code| code.size);
    let Some(place) = place(squares, area) else {
        let width = area.width.saturating_sub(4);
        let margin = MARGINS[MARGINS.len() - 1] * 2;
        let side = squares + margin;
        let need = (side as u16 + 3 + BESIDE, side.div_ceil(2));
        let said = format!(
            "a code needs a terminal of at least {}x{}, and this one is {}x{}",
            need.0, need.1, area.width, area.height
        );
        let mut blocks = vec![
            head(theme, &said, width as usize, Token::Warn),
            air(),
            about(theme, "make it bigger, or its letters smaller, and the code is drawn.", width as usize),
        ];
        squeeze(&mut blocks, area.height.saturating_sub(4) as usize);
        lines(buf, app, &blocks, Rect { x: area.x + 2, y: area.y + 1, width, height: area.height });
        paint::write(buf, area.x + 2, area.bottom() - 2, area.right(), &paint::keys(theme, "esc back"));
        return;
    };
    let (wide, high) = place.size;
    let beside = if place.beside { (area.width - wide - 3).min(40) } else { 0 };
    // a screen with a lot to spare keeps the name over it
    let name_rows = (TILE / 2) as u16 + 1;
    let named = place.beside && area.width >= NAME_WIDTH + 6 && area.height >= high + name_rows + 4;
    let above = if named { name_rows } else { 0 };
    let words = if place.beside { beside } else { wide };
    let (mut said, keys) = step(theme, sign_in, words as usize);
    let under = if place.beside { 0 } else { 8 };
    let across = if place.beside { wide + 3 + beside } else { wide };
    let left = area.x + (area.width - if named { across.max(NAME_WIDTH) } else { across }) / 2;
    let top = area.y + (area.height - high - above - under) / 2;
    if named {
        name(buf, app, left, top, busy(sign_in));
    }
    let card = Rect { x: left, y: top + above, width: wide, height: high };
    match &sign_in.qr {
        Some(code) => squares_of(buf, code, place.margin, card),
        // its place is kept, so the words do not jump when it comes
        None => paint::outline(buf, theme, card, theme.color(Token::BorderFocus)),
    }
    let at = if place.beside {
        Rect { x: card.right() + 3, y: card.y + 1, width: words, height: high }
    } else {
        Rect { x: left, y: card.bottom() + 1, width: words, height: under }
    };
    let last = at.bottom() - 2;
    squeeze(&mut said, last.saturating_sub(at.y + 1) as usize);
    lines(buf, app, &said, at);
    paint::write(buf, at.x, last, area.right(), &paint::keys(theme, &fit_keys(keys, "  ", (area.right() - at.x) as usize)));
}

/// a code, two squares to a cell, dark on light with its margin round it
fn squares_of(buf: &mut Buffer, code: &QrCode, margin: usize, card: Rect) {
    let tone = |x: usize, y: usize| {
        let dark = x >= margin && y >= margin && code.dark(x - margin, y - margin);
        if dark { INK } else { PAPER }
    };
    for row in 0..card.height {
        for column in 0..card.width {
            let (x, y) = (column as usize, row as usize * 2);
            let style = Style::default().fg(tone(x, y)).bg(tone(x, y + 1));
            let cell = &mut buf[(card.x + column, card.y + row)];
            cell.reset();
            cell.set_symbol("\u{2580}").set_style(style);
        }
    }
}

fn name(buf: &mut Buffer, app: &App, left: u16, top: u16, busy: bool) {
    let theme = &app.theme;
    // the letters are the paper showing through a tile of one of the look's colours
    let ink = theme.paper();
    let paper = theme.paper();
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
        let glaze = theme.hue(index as u64);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Screen;
    use janem_discord::LoginEvent::*;
    use janem_discord::sign_in::Challenge;
    use janem_discord::{LoginEvent, Secret};

    const SIZES: [(u16, u16); 12] = [
        (40, 12), (60, 20), (62, 22), (80, 24), (100, 30), (120, 34), (140, 40), (160, 44), (200, 56),
        (240, 60), (320, 90), (400, 110),
    ];

    fn words(text: &str) -> LoginEvent {
        Paste(Secret::from(text))
    }

    /// a code as big as the one discord asks for
    fn code() -> QrCode {
        QrCode::of(&format!("https://discord.com/ra/{}", "x".repeat(43))).unwrap()
    }

    fn at(events: impl IntoIterator<Item = LoginEvent>) -> App {
        let mut sign_in = SignIn::default();
        for event in events {
            sign_in.on(event);
        }
        let mut app = App::new(Theme::default());
        app.screen = Screen::Login(sign_in);
        app
    }

    #[test]
    fn a_notice_is_drawn_on_the_sign_in_screen() {
        // signing out and a session that could not be kept both land on this screen, and
        // the main screen's card is the only place either is ever said
        let mut app = at([Pick(1)]);
        app.wrong("the session could not be kept");
        app.motion.set(false);
        let drawn = cells(&app, 80, 24);
        let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
        assert!(said.contains("could not be kept"), "the sign-in screen said nothing");
    }

    #[test]
    fn a_notice_never_lands_on_a_code_to_scan() {
        // a card across the corner of a code is a code that will not scan
        let mut app = at([Pick(0), Qr(code())]);
        app.wrong("the session could not be kept");
        app.motion.set(false);
        let drawn = cells(&app, 80, 24);
        let said: String = drawn.content.iter().map(|cell| cell.symbol()).collect();
        assert!(!said.contains("could not be kept"), "a card landed on the code");
    }

    fn cells(app: &App, width: u16, height: u16) -> Buffer {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// a password sent off, and this answered
    fn after_password(rest: Vec<LoginEvent>) -> App {
        let first = vec![Pick(1), words("someone@example.com"), NextField, words("sesame"), Enter];
        at(first.into_iter().chain(rest))
    }

    fn challenge() -> LoginEvent {
        NeedsCode(Challenge {
            ticket: "one".into(),
            instance: "two".into(),
            methods: vec![MfaMethod::Totp, MfaMethod::Sms],
        })
    }

    /// the words of a frame with the rows run together, so a sentence that wraps is one
    fn read(app: &App, width: u16, height: u16) -> String {
        crate::dump_frame(app, width, height).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_complaint_sits_under_the_field_it_is_about() {
        // the password step: the words go under the password, not over the whole screen
        let app = after_password(vec![Refused("that is not it".into())]);
        let text = crate::dump_frame(&app, 60, 20);
        let rows: Vec<&str> = text.lines().collect();
        let field = rows
            .iter()
            .position(|row| row.trim_start().starts_with("password"))
            .expect("the password field is drawn");
        // one blank line under the field is where the air between blocks goes
        assert!(
            rows[field + 1..=field + 2].iter().any(|row| row.contains("that is not it")),
            "the complaint should sit under the password: {rows:?}"
        );
        assert_eq!(text.matches("that is not it").count(), 1, "said once, not twice");

        // and the token step puts it under the token
        let app = at([Pick(2), words(&"x".repeat(40)), Enter, Refused("no such token".into())]);
        let text = crate::dump_frame(&app, 60, 20);
        let rows: Vec<&str> = text.lines().collect();
        let field = rows
            .iter()
            .position(|row| row.trim_start().starts_with("token"))
            .expect("the token field is drawn");
        assert!(
            rows[field + 1..=field + 2].iter().any(|row| row.contains("no such token")),
            "{rows:?}"
        );
    }

    #[test]
    fn every_step_says_what_it_is_and_how_to_leave_it_at_every_size() {
        let no = || Refused("a reason to say so".into());
        let steps: Vec<(App, Vec<&str>)> = vec![
            (at([]), vec!["scan a code", "password", "paste a token", "quit"]),
            (at([Pick(2)]), vec!["token", "enter sign in", "esc back"]),
            (at([Pick(2), words(&"x".repeat(40)), Enter]), vec!["whose token", "esc stop"]),
            (at([Pick(2), words(&"x".repeat(40)), Enter, no()]), vec!["a reason to say so", "esc back"]),
            (at([Pick(1)]), vec!["email or phone", "password", "tab switch", "esc back"]),
            (after_password(vec![]), vec!["signing in", "esc stop"]),
            (after_password(vec![no()]), vec!["a reason to say so", "example.com"]),
            (after_password(vec![challenge()]), vec!["authenticator app", "text message", "esc back"]),
            (after_password(vec![challenge(), Pick(1)]), vec!["text you a code", "esc stop"]),
            (after_password(vec![challenge(), Pick(0)]), vec!["from your authenticator app", "code"]),
            (after_password(vec![challenge(), Pick(1), CodeSent(Some("+**00".into()))]), vec!["texted a code to +**00"]),
            (after_password(vec![challenge(), Pick(0), words("123456"), Enter, no()]), vec!["authenticator app", "a reason to say so", "esc back"]),
            (at([Pick(0), QrCancelled]), vec!["turned down on the phone", "try again"]),
            (at([SignedIn("made up".into())]), vec!["saving your session"]),
        ];
        for (width, height) in SIZES {
            for (app, wanted) in &steps {
                let frame = read(app, width, height);
                for words in wanted {
                    assert!(frame.contains(words), "{width}x{height} without {words:?}:\n{}", crate::dump_frame(app, width, height));
                }
            }
        }
    }

    #[test]
    fn a_password_that_is_refused_shakes_and_is_still_again() {
        let app = after_password(vec![Refused("that is not it".into())]);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..60 {
            app.motion.advance(16.0);
            let frame = crate::dump_frame(&app, 80, 24);
            seen.insert(frame.lines().find_map(|line| line.find("that is not it")).unwrap());
        }
        assert!(seen.len() > 2, "{seen:?}");
        app.motion.advance(5000.0);
        let there = crate::dump_frame(&app, 80, 24);
        app.motion.set(false);
        assert_eq!(there, crate::dump_frame(&app, 80, 24));
    }

    #[test]
    fn a_very_small_window_cuts_with_dots_and_keeps_the_way_out() {
        let frame = crate::dump_frame(&at([]), 30, 10);
        assert!(frame.contains("scan a code with your\u{2026}") && frame.contains("q quit"), "{frame}");
        for app in [at([Pick(1)]), after_password(vec![challenge()])] {
            let frame = crate::dump_frame(&app, 30, 10);
            assert!(frame.contains("esc back"), "{frame}");
        }
    }

    #[test]
    fn nothing_secret_is_ever_on_the_screen() {
        for (width, height) in SIZES {
            for app in [
                at([Pick(2), words("sesame-sesame-sesame")]),
                at([Pick(1), NextField, words("sesame")]),
                after_password(vec![challenge(), Pick(0), words("sesame")]),
            ] {
                let frame = crate::dump_frame(&app, width, height);
                assert!(!frame.contains("sesame"), "{frame}");
                assert!(frame.contains("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}"), "{frame}");
            }
        }
    }

    #[test]
    fn the_name_does_not_move_from_one_step_to_the_next() {
        for (width, height) in SIZES {
            let paper = |app: &App| {
                let buffer = cells(app, width, height);
                (0..height).find(|y| (0..width).any(|x| buffer[(x, *y)].symbol() != " "))
            };
            let first = paper(&at([]));
            for app in [at([Pick(2)]), at([Pick(1)]), after_password(vec![challenge()])] {
                assert_eq!(paper(&app), first, "{width}x{height}");
            }
        }
    }

    /// the code read back off the cells, the way a camera would see it
    fn scanned(buffer: &Buffer, place: Place, squares: usize) -> Option<Vec<Vec<bool>>> {
        let half = |x: u16, y: u16| {
            let cell = &buffer[(x, y / 2)];
            let color = if y % 2 == 0 { cell.fg } else { cell.bg };
            (cell.symbol() == "\u{2580}" && [INK, PAPER].contains(&color)).then_some(color == INK)
        };
        let side = (squares + place.margin * 2) as u16;
        let area = buffer.area;
        (0..area.height * 2)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .find(|(x, y)| {
                // its first row of cells is margin from end to end
                x + side <= area.width
                    && y + side <= area.height * 2
                    && (0..side).all(|at| half(x + at, *y) == Some(false))
            })
            .and_then(|(x, y)| {
                (0..side).map(|down| (0..side).map(|at| half(x + at, y + down)).collect()).collect()
            })
    }

    #[test]
    fn a_code_is_drawn_whole_with_its_margin_wherever_there_is_room() {
        let code = code();
        let app = at([Pick(0), Qr(code.clone())]);
        for (width, height) in SIZES.into_iter().chain([(45, 34), (50, 40)]) {
            let buffer = cells(&app, width, height);
            let area = Rect::new(0, 0, width, height);
            let Some(place) = place(code.size, area) else {
                // the one size it cannot be drawn at says what size it can
                assert_eq!((width, height), (40, 12));
                assert!(read(&app, width, height).contains("at least 60x19"));
                assert!(read(&app, width, height).contains("esc back"));
                continue;
            };
            let seen = scanned(&buffer, place, code.size).expect("a code");
            for (y, row) in seen.iter().enumerate() {
                for (x, dark) in row.iter().enumerate() {
                    let inside = x >= place.margin && y >= place.margin;
                    let wanted = inside && code.dark(x - place.margin, y - place.margin);
                    assert_eq!(*dark, wanted, "{width}x{height} at {x}, {y}");
                }
            }
            let words = read(&app, width, height);
            assert!(words.contains("esc back") && words.contains("scan this"), "{width}x{height}: {words}");
            let margin = match width {
                60 => 2,
                62 => 3,
                _ => 4,
            };
            assert_eq!(place.margin, margin, "{width}x{height}");
        }
        assert_eq!(place(code.size, Rect::new(0, 0, 60, 19)).map(|place| place.margin), Some(2));
        assert_eq!(place(code.size, Rect::new(0, 0, 60, 18)), None);
    }

    #[test]
    fn a_code_that_ran_out_is_not_left_up_to_be_scanned() {
        let up = |app: &App| cells(app, 100, 30).content.iter().any(|cell| cell.bg == PAPER);
        let first = || vec![Pick(0), Qr(code())];
        assert!(up(&at(first())));
        let with = |rest: Vec<LoginEvent>| at(first().into_iter().chain(rest));
        let gone = with(vec![QrExpired { again: 1, of: 3 }]);
        assert!(!up(&gone) && read(&gone, 100, 30).contains("ran out"));
        let last = with(vec![QrExpired { again: 3, of: 3 }]);
        assert!(read(&last, 100, 30).contains("last one"));
        assert!(up(&with(vec![QrExpired { again: 1, of: 3 }, Qr(code())])));
        let hello = with(vec![QrScanned("someone".into())]);
        assert!(read(&hello, 100, 30).contains("hello someone"));
    }
}
