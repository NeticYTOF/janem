//! Pictures as pictures: real pixels, in a terminal that takes them.
//!
//! The interface draws every picture in half blocks, and marks the cells of it. When a frame
//! is finished the marks are gathered up here: a picture whose cells are all still as they
//! were drawn, with no popup over it and no veil on it, has its cells emptied and its pixels
//! put there after the frame, as sixel, with kitty's protocol or with iterm2's. Any other one
//! stays the half blocks it already is, so there is never a frame with a hole in it.
//!
//! A big picture is sent when it has come to rest, and is half blocks while the page moves
//! under it: it is a lot to send sixty times a second. Faces and emoji are small, and are
//! sharp always. Reading and shrinking a file is done on a thread of its own.

use std::collections::HashMap;
use std::io::Write;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use base64::Engine;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use crate::media::{Protocol, Rendered};

/// how many cells a face and an emoji take
pub const FACE: (u16, u16) = (3, 2);
const EMOJI: (u16, u16) = (2, 1);
/// a picture of more cells than this waits until the page is still
const SMALL: u32 = 24;
/// how long that is
const STILL: Duration = Duration::from_millis(110);
/// how many bytes of ready pictures are kept
const ROOM: usize = 32 << 20;
/// an emoji in a line of words is one of these and then `REST`, which are two cells wide
/// together and are never written to the terminal
const FIRST: u32 = 0x10_0000;
const REST: char = '\u{10fffd}';

/// what a mark on a cell stands for
#[derive(Debug, Clone)]
enum Mark {
    /// a file, and the half blocks of it
    Picture { path: String, whole: (u16, u16), drawn: Weak<Rendered> },
    /// somebody's face, on a tile of this colour until it is here
    Face { url: String, tile: Color },
}

/// what tells one mark from another: the file, its size, the size of all of it, and its tile
type Known = (String, (u16, u16), (u16, u16), Option<Color>);

/// a picture at a size in cells
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    size: (u16, u16),
    /// how big all of it would be, when this is only its middle, seen closely
    whole: (u16, u16),
    round: bool,
    /// the paper it is half gone into, when a popup has the room dimmed
    dim: Option<[u8; 3]>,
}

/// one picture, or as much of it as is on the screen
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    key: Key,
    x: u16,
    y: u16,
    /// the part of the picture, in cells
    from: (u16, u16),
    size: (u16, u16),
    /// what is behind each row of it
    ground: Vec<Color>,
}

/// a picture ready to be sent
#[derive(Debug)]
struct Plate {
    wide: usize,
    tall: usize,
    rgba: Vec<u8>,
    /// for sixel: at most 255 colours, and which one each dot is. 255 is no colour at all
    colors: Vec<[u8; 3]>,
    dots: Arc<Vec<u8>>,
}

impl Plate {
    /// the same, half gone into the paper
    fn dimmed(&self, paper: [u8; 3]) -> Self {
        let half = |one: u8, other: u8| ((u16::from(one) + u16::from(other)) / 2) as u8;
        let mix = |dot: &[u8]| [half(dot[0], paper[0]), half(dot[1], paper[1]), half(dot[2], paper[2])];
        Self {
            wide: self.wide,
            tall: self.tall,
            rgba: self.rgba.chunks_exact(4).flat_map(|dot| {
                let [r, g, b] = mix(dot);
                [r, g, b, dot[3]]
            }).collect(),
            colors: self.colors.iter().map(|color| mix(color)).collect(),
            dots: Arc::clone(&self.dots),
        }
    }
}

#[derive(Debug)]
enum State {
    Making,
    Ready(Arc<Plate>, u64),
    Failed,
}

/// a face or an emoji, by where it comes from
#[derive(Debug, Clone, PartialEq, Eq)]
enum Small {
    Wanted,
    Asked,
    Here(String),
    Gone,
}

type Job = (Key, (u32, u32), bool);

/// what is known about pictures between one frame and the next
#[derive(Debug)]
pub struct Sharp {
    how: Protocol,
    /// pictures are turned off in the settings
    off: bool,
    /// how many dots the terminal has in a cell
    cell: (u32, u32),
    marks: Vec<Mark>,
    known: HashMap<Known, u16>,
    /// the blocks of a picture that is looked at closely, which nothing else keeps
    held: Option<Rc<Rendered>>,
    emoji: Vec<String>,
    small: HashMap<String, Small>,
    plates: HashMap<Key, State>,
    count: u64,
    makers: Option<(Sender<Job>, Receiver<(Key, Option<Plate>)>)>,
    /// the big pictures of the last frame, and since when they have been just there
    lately: Vec<Placed>,
    since: Instant,
    waiting: bool,
    /// the paper, and how far into it a popup has everything behind it
    hush: (Color, f32),
    window: Rect,
    wanted: Vec<Placed>,
    shown: Vec<(Placed, u32)>,
    number: u32,
}

impl Default for Sharp {
    fn default() -> Self {
        Self {
            how: Protocol::HalfBlocks,
            off: false,
            cell: (10, 20),
            marks: Vec::new(),
            known: HashMap::new(),
            held: None,
            emoji: Vec::new(),
            small: HashMap::new(),
            plates: HashMap::new(),
            count: 0,
            makers: None,
            lately: Vec::new(),
            since: Instant::now(),
            waiting: false,
            hush: (Color::Reset, 0.0),
            window: Rect::ZERO,
            wanted: Vec::new(),
            shown: Vec::new(),
            number: 0,
        }
    }
}

/// where discord keeps a face, when what it is called is what a face can be called
pub fn face_url(face: &str) -> Option<String> {
    let (who, which) = face.split_once('/')?;
    let plain = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (plain(who) && plain(which)).then(|| format!("https://cdn.discordapp.com/avatars/{who}/{which}.png?size=80"))
}

/// where discord keeps an emoji somebody made
pub fn emoji_url(id: &str) -> Option<String> {
    let plain = !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit());
    plain.then(|| format!("https://cdn.discordapp.com/emojis/{id}.png?size=48"))
}

/// go over a message for `<:name:id>` and `<a:name:id>`, and put something else for each
pub fn each_emoji(text: &str, mut put: impl FnMut(&str, &str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let found = rest.find('>').and_then(|end| {
            let inside = rest[1..end].strip_prefix("a:").or_else(|| rest[1..end].strip_prefix(':'))?;
            let (name, id) = inside.split_once(':')?;
            let word = !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '~');
            (word && emoji_url(id).is_some()).then(|| (put(name, id), end + 1))
        });
        match found {
            Some((said, end)) => {
                out.push_str(&said);
                rest = &rest[end..];
            }
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

impl Sharp {
    /// draw pictures this way from now on
    pub fn wear(&mut self, how: Protocol, cell: (u32, u32)) {
        self.how = how;
        self.cell = (cell.0.clamp(4, 64), cell.1.clamp(8, 128));
    }

    /// whether there are pictures and not only blocks
    pub fn on(&self) -> bool {
        self.how != Protocol::HalfBlocks && !self.off
    }

    /// whether pictures are wanted at all, which goes for faces and emoji as well
    pub fn allow(&mut self, pictures: bool) {
        self.off = !pictures;
    }

    /// what they are drawn with
    pub fn how(&self) -> Protocol {
        self.how
    }

    /// a mark for a picture that has been drawn in blocks, or none when there is no use for one
    pub fn mark(&mut self, path: &str, drawn: &Rc<Rendered>) -> Option<u16> {
        self.mark_middle(path, (drawn.width, drawn.height), drawn)
    }

    /// a mark for the middle of a picture that would be this big if all of it was there
    pub fn middle(&mut self, path: &str, whole: (u16, u16), drawn: Rendered) -> (Rc<Rendered>, Option<u16>) {
        let drawn = Rc::new(drawn);
        self.held = Some(Rc::clone(&drawn));
        let mark = self.mark_middle(path, whole, &drawn);
        (drawn, mark)
    }

    fn mark_middle(&mut self, path: &str, whole: (u16, u16), drawn: &Rc<Rendered>) -> Option<u16> {
        let mark = Mark::Picture { path: path.to_owned(), whole, drawn: Rc::downgrade(drawn) };
        self.number_of((path.to_owned(), (drawn.width, drawn.height), whole, None), mark)
    }

    /// a mark for somebody's face, on a tile of this colour until it has come
    pub fn face(&mut self, url: String, tile: Color) -> Option<u16> {
        self.number_of((url.clone(), FACE, FACE, Some(tile)), Mark::Face { url, tile })
    }

    fn number_of(&mut self, key: Known, mark: Mark) -> Option<u16> {
        if !self.on() {
            return None;
        }
        if let Some(number) = self.known.get(&key) {
            // the blocks may have been let go of and drawn again since
            // numbers start at one, because nought is what an absent mark looks like in a
            // cell's colour. a nought that ever got into this map would write the first
            // slot rather than subtracting below it in the middle of a frame
            self.marks[usize::from(*number).saturating_sub(1)] = mark;
            return Some(*number);
        }
        if self.marks.len() >= usize::from(u16::MAX) - 1 {
            return None;
        }
        self.marks.push(mark);
        let number = self.marks.len() as u16;
        self.known.insert(key, number);
        Some(number)
    }

    /// the two characters that stand for an emoji in a line of words
    pub fn emoji(&mut self, id: &str) -> Option<String> {
        if !self.on() || matches!(self.small.get(&emoji_url(id)?), Some(Small::Gone)) {
            return None;
        }
        let at = match self.emoji.iter().position(|known| known == id) {
            Some(at) => at,
            None if self.emoji.len() < 0xff00 => {
                self.emoji.push(id.to_owned());
                self.emoji.len() - 1
            }
            None => return None,
        };
        Some([char::from_u32(FIRST + at as u32)?, REST].iter().collect())
    }

    /// the next few small pictures to fetch
    pub fn ask(&mut self) -> Option<String> {
        let (url, state) = self.small.iter_mut().find(|(_, state)| **state == Small::Wanted)?;
        *state = Small::Asked;
        Some(url.clone())
    }

    /// a small picture came, or it will not. true when what was laid out with it in mind has
    /// to be laid out again
    pub fn came(&mut self, url: String, path: Option<String>) -> bool {
        let gone = path.is_none();
        self.small.insert(url, path.map_or(Small::Gone, Small::Here));
        gone
    }

    /// everything on the screen is gone, so none of it is there any more
    pub fn forget(&mut self) {
        self.shown.clear();
    }

    /// whether something is on its way that needs another frame soon
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// where a small picture is, asking for it when nobody has
    fn small(&mut self, url: &str) -> Option<String> {
        match self.small.get(url) {
            Some(Small::Here(path)) => Some(path.clone()),
            Some(_) => None,
            None => {
                self.small.insert(url.to_owned(), Small::Wanted);
                None
            }
        }
    }

    /// whether a picture can be sent, seeing that somebody is making it when it cannot
    fn ready(&mut self, key: &Key) -> bool {
        self.count += 1;
        // a dimmed one is the bright one with its colours changed, which takes no time at all
        if let Some(paper) = key.dim
            && !self.plates.contains_key(key)
        {
            let bright = Key { dim: None, ..key.clone() };
            if !self.ready(&bright) {
                return false;
            }
            if let Some(State::Ready(plate, _)) = self.plates.get(&bright) {
                let plate = Arc::new(plate.dimmed(paper));
                self.plates.insert(key.clone(), State::Ready(plate, self.count));
            }
            return true;
        }
        match self.plates.get_mut(key) {
            Some(State::Ready(_, used)) => {
                *used = self.count;
                true
            }
            Some(State::Making) => {
                self.waiting = true;
                false
            }
            Some(State::Failed) => false,
            None => {
                let (jobs, _) = self.makers.get_or_insert_with(makers);
                let dots = (u32::from(key.size.0) * self.cell.0, u32::from(key.size.1) * self.cell.1);
                let sent = jobs.send((key.clone(), dots, self.how == Protocol::Sixel)).is_ok();
                self.plates.insert(key.clone(), if sent { State::Making } else { State::Failed });
                self.waiting |= sent;
                false
            }
        }
    }

    /// take in what has been made, and let go of what was looked at longest ago
    fn collect(&mut self) {
        let Some((_, made)) = &self.makers else { return };
        for (key, plate) in made.try_iter() {
            let state = plate.map_or(State::Failed, |plate| State::Ready(Arc::new(plate), self.count));
            self.plates.insert(key, state);
        }
        let weight = |state: &State| match state {
            State::Ready(plate, _) => plate.rgba.len() + plate.dots.len(),
            _ => 0,
        };
        let mut held: usize = self.plates.values().map(weight).sum();
        while held > ROOM {
            let used = |state: &State| if let State::Ready(_, used) = state { *used } else { u64::MAX };
            let Some(key) = self.plates.iter().min_by_key(|(_, state)| used(state)).map(|(key, _)| key.clone()) else {
                return;
            };
            held -= self.plates.remove(&key).as_ref().map_or(0, weight);
        }
    }

    /// find the pictures in a finished frame, and empty the cells of the ones to be sent.
    /// `hush` is the paper and how far into it a popup has dimmed what is behind it
    pub fn gather(&mut self, buf: &mut Buffer, hush: (Color, f32)) {
        self.hush = hush;
        if !self.on() {
            // what was there is taken away before the next frame
            self.wanted.clear();
            self.waiting = false;
            // the boxes leave marks of their own, which are not for the terminal either
            for cell in &mut buf.content {
                cell.underline_color = Color::Reset;
            }
            return;
        }
        self.waiting = false;
        self.collect();
        if self.window != buf.area {
            self.window = buf.area;
            self.shown.clear();
        }
        let found = self.find(buf);
        let big = |placed: &Placed| u32::from(placed.key.size.0) * u32::from(placed.key.size.1) > SMALL;
        // going dim behind a popup is not moving
        let bright = |placed: &Placed| Placed { key: Key { dim: None, ..placed.key.clone() }, ..placed.clone() };
        let now: Vec<Placed> = found.iter().filter(|placed| big(placed)).map(bright).collect();
        if now != self.lately {
            (self.lately, self.since) = (now, Instant::now());
        }
        let still = self.since.elapsed() >= STILL;
        let mut wanted = Vec::with_capacity(found.len());
        for placed in found {
            let ready = self.ready(&placed.key);
            let there = self.shown.iter().any(|(shown, _)| bright(shown) == bright(&placed));
            if big(&placed) && !still && !there {
                self.waiting = true;
                continue;
            }
            if !ready {
                continue;
            }
            for (row, ground) in placed.ground.iter().enumerate() {
                for x in placed.x..placed.x + placed.size.0 {
                    let cell = &mut buf[(x, placed.y + row as u16)];
                    cell.reset();
                    cell.set_bg(*ground);
                }
            }
            wanted.push(placed);
        }
        // an emoji that is not here yet is a small square, and its mark is never written
        for cell in &mut buf.content {
            cell.underline_color = Color::Reset;
            match cell.symbol().chars().next() {
                Some(REST) => _ = cell.set_symbol(" "),
                Some(ch) if u32::from(ch) >= FIRST => _ = cell.set_symbol("\u{25aa}"),
                _ => {}
            }
        }
        self.wanted = wanted;
    }

    /// every picture whose cells are as they were drawn
    fn find(&mut self, buf: &Buffer) -> Vec<Placed> {
        let mut found: Vec<Placed> = Vec::new();
        let area = buf.area;
        for y in area.top()..area.bottom() {
            let mut x = area.left();
            while x < area.right() {
                let cell = &buf[(x, y)];
                if let Color::Rgb(high, low, row) = cell.underline_color {
                    let mark = cell.underline_color;
                    let start = x;
                    while x < area.right() && buf[(x, y)].underline_color == mark {
                        x += 1;
                    }
                    let number = usize::from(high) << 8 | usize::from(low);
                    let after = if x < area.right() { buf[(x, y)].bg } else { Color::Reset };
                    if let Some(line) = self.line(buf, number, u16::from(row), (start, y, x - start), after) {
                        join(&mut found, line);
                    }
                    continue;
                }
                let first = cell.symbol().chars().next().map_or(0, u32::from);
                if (FIRST..u32::from(REST)).contains(&first)
                    && x + 1 < area.right()
                    && buf[(x + 1, y)].symbol().starts_with(REST)
                    // a word that is dimmed has an emoji in it that is not to shine through
                    && !cell.modifier.contains(Modifier::DIM)
                {
                    let id = self.emoji.get((first - FIRST) as usize).cloned().unwrap_or_default();
                    if let Some(path) = emoji_url(&id).and_then(|url| self.small(&url)) {
                        let dim = self.dimmed();
                        let key = Key { path, size: EMOJI, whole: EMOJI, round: false, dim };
                        found.push(Placed { key, x, y, from: (0, 0), size: EMOJI, ground: vec![cell.bg] });
                    }
                    x += 1;
                }
                x += 1;
            }
        }
        found
    }

    /// what a picture behind a popup is dimmed with, once the popup is most of the way there
    fn dimmed(&self) -> Option<[u8; 3]> {
        match self.hush {
            (Color::Rgb(r, g, b), much) if much > 0.25 => Some([r, g, b]),
            _ => None,
        }
    }

    /// whether these colours, as they are and as they were drawn, are the same ones: as they
    /// were, or as much dimmed as everything is. nothing when they are neither
    fn over(&self, colors: impl Iterator<Item = (Color, Color)> + Clone) -> Option<Option<[u8; 3]>> {
        if colors.clone().all(|(is, was)| is == was) {
            return Some(None);
        }
        let (paper, much) = self.hush;
        let dim = |was: Color| crate::paint::mix(was, paper, much);
        (much > 0.0 && colors.clone().all(|(is, was)| is == dim(was))).then(|| self.dimmed())
    }

    /// one row of a marked picture, when it is as it was drawn
    fn line(&mut self, buf: &Buffer, number: usize, row: u16, (x, y, wide): (u16, u16, u16), after: Color) -> Option<Placed> {
        let mark = self.marks.get(number.checked_sub(1)?)?.clone();
        match mark {
            Mark::Face { url, tile } => {
                let dim = self.over((x..x + wide).map(|x| (buf[(x, y)].bg, tile)))?;
                if wide != FACE.0 {
                    return None;
                }
                let key = Key { path: self.small(&url)?, size: FACE, whole: FACE, round: true, dim };
                Some(Placed { key, x, y, from: (0, row), size: (wide, 1), ground: vec![after] })
            }
            Mark::Picture { path, whole, drawn } => {
                let drawn = drawn.upgrade()?;
                let cells = drawn.rows.get(usize::from(row))?;
                let cells = cells.get(..usize::from(wide))?;
                let dim = self.over(cells.iter().zip(x..).flat_map(|((top, low), x)| {
                    let cell = &buf[(x, y)];
                    [(cell.fg, *top), (cell.bg, *low)]
                }))?;
                let key = Key { path, size: (drawn.width, drawn.height), whole, round: false, dim };
                Some(Placed { key, x, y, from: (0, row), size: (wide, 1), ground: vec![Color::Reset] })
            }
        }
    }

    /// before the frame is written: take away what is no longer there
    pub fn before(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        let mut said = String::new();
        let (kept, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.shown).into_iter().partition(|(shown, _)| self.wanted.contains(shown));
        self.shown = kept;
        for (placed, number) in gone {
            if self.how == Protocol::Kitty {
                said.push_str(&format!("\x1b_Ga=d,d=I,i={number},q=2\x1b\\"));
                continue;
            }
            // writing over a picture is what takes it away, and what is written is what the
            // frame before this one had there
            for (row, ground) in placed.ground.iter().enumerate() {
                said.push_str(&format!("\x1b[{};{}H\x1b[0", placed.y + row as u16 + 1, placed.x + 1));
                if let Color::Rgb(r, g, b) = ground {
                    said.push_str(&format!(";48;2;{r};{g};{b}"));
                }
                said.push('m');
                said.extend(std::iter::repeat_n(' ', usize::from(placed.size.0)));
            }
            said.push_str("\x1b[0m");
        }
        out.write_all(said.as_bytes())
    }

    /// after the frame is written: put the pictures in the places left for them
    pub fn after(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        for placed in std::mem::take(&mut self.wanted) {
            if self.shown.iter().any(|(shown, _)| *shown == placed) {
                continue;
            }
            let Some(State::Ready(plate, _)) = self.plates.get(&placed.key) else { continue };
            self.number = self.number % 0x00ff_ffff + 1;
            let part = part(plate, &placed, self.cell);
            let said = match self.how {
                Protocol::Sixel => sixel(plate, part),
                Protocol::Kitty => kitty(plate, part, placed.size, self.number),
                Protocol::Iterm2 => iterm(plate, part, placed.size),
                Protocol::HalfBlocks => continue,
            };
            write!(out, "\x1b7\x1b[{};{}H{said}\x1b8", placed.y + 1, placed.x + 1)?;
            self.shown.push((placed, self.number));
        }
        out.flush()
    }

    /// as much as `dump` needs to know: what would be sent
    #[cfg(test)]
    fn places(&self) -> Vec<Rect> {
        self.wanted.iter().map(|placed| Rect::new(placed.x, placed.y, placed.size.0, placed.size.1)).collect()
    }
}

/// put a row under the rows of the same picture it goes on from
fn join(found: &mut Vec<Placed>, line: Placed) {
    let above = found.iter_mut().rev().find(|above| {
        above.key == line.key
            && (above.x, above.size.0, above.from.0) == (line.x, line.size.0, line.from.0)
            && above.y + above.size.1 == line.y
            && above.from.1 + above.size.1 == line.from.1
    });
    match above {
        Some(above) => {
            above.size.1 += 1;
            above.ground.extend(line.ground);
        }
        None => found.push(line),
    }
}

/// which dots of a plate are on the screen: left, top, width and height
fn part(plate: &Plate, placed: &Placed, cell: (u32, u32)) -> [usize; 4] {
    let (w, h) = (cell.0 as usize, cell.1 as usize);
    let (x, y) = (usize::from(placed.from.0) * w, usize::from(placed.from.1) * h);
    [
        x.min(plate.wide),
        y.min(plate.tall),
        (usize::from(placed.size.0) * w).min(plate.wide.saturating_sub(x)),
        (usize::from(placed.size.1) * h).min(plate.tall.saturating_sub(y)),
    ]
}

/// the threads pictures are made on, and where they come out
fn makers() -> (Sender<Job>, Receiver<(Key, Option<Plate>)>) {
    let (jobs, asked) = channel::<Job>();
    let (done, made) = channel();
    let named = std::thread::Builder::new().name(crate::media::THREAD.to_owned());
    let _ = named.spawn(move || {
        for (key, dots, few) in asked {
            // a file somebody else made can be anything at all, and one that cannot be read is
            // one picture less and not the end of the rest
            let plate = std::panic::catch_unwind(|| make(&key, dots, few)).ok().flatten();
            if done.send((key, plate)).is_err() {
                return;
            }
        }
    });
    (jobs, made)
}

fn make(key: &Key, (wide, tall): (u32, u32), few: bool) -> Option<Plate> {
    use image::imageops::FilterType::Lanczos3;
    let picture = crate::media::read(std::path::Path::new(&key.path)).ok()?;
    let mut page = image::RgbaImage::new(wide, tall);
    if key.round || key.size == EMOJI {
        // a face is a circle in the middle of its cells, and an emoji is all of itself
        let side = wide.min(tall);
        let small = if key.round {
            picture.resize_to_fill(side, side, Lanczos3)
        } else {
            picture.resize(wide, tall, Lanczos3)
        }
        .to_rgba8();
        let (left, top) = ((wide - small.width().min(wide)) / 2, (tall - small.height().min(tall)) / 2);
        image::imageops::replace(&mut page, &small, i64::from(left), i64::from(top));
        if key.round {
            let (cx, cy, r) = (wide as f32 / 2.0, tall as f32 / 2.0, side as f32 / 2.0);
            for (x, y, dot) in page.enumerate_pixels_mut() {
                let far = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                dot.0[3] = (f32::from(dot.0[3]) * (r - far + 0.5).clamp(0.0, 1.0)) as u8;
            }
        }
    } else {
        // looked at closely it is the middle that is wanted, with all the dots it has
        let part = |all: u32, size: u16, whole: u16| {
            (all * u32::from(size) / u32::from(whole.max(1))).clamp(1, all.max(1))
        };
        let (w, h) = (part(picture.width(), key.size.0, key.whole.0), part(picture.height(), key.size.1, key.whole.1));
        let near = picture.crop_imm((picture.width() - w) / 2, (picture.height() - h) / 2, w, h);
        page = near.resize_exact(wide, tall, Lanczos3).to_rgba8();
    }
    let rgba = page.into_raw();
    let (colors, dots) = if few { palette(&rgba) } else { (Vec::new(), Vec::new()) };
    // the full colours are only wanted by the terminals that take them
    let rgba = if few { Vec::new() } else { rgba };
    Some(Plate { wide: wide as usize, tall: tall as usize, rgba, colors, dots: Arc::new(dots) })
}

/// at most 255 colours that say what a picture says, and which of them each dot is
fn palette(rgba: &[u8]) -> (Vec<[u8; 3]>, Vec<u8>) {
    const NONE: u8 = 255;
    let solid = |dot: &[u8]| dot[3] >= 128;
    // a small one, or a drawing, often has few enough colours as it is or nearly as it is
    for keep in [0xffu8, 0xfe, 0xfc, 0xf8] {
        let mut colors = Vec::new();
        let mut known: HashMap<[u8; 3], u8> = HashMap::new();
        let mut dots = Vec::with_capacity(rgba.len() / 4);
        for dot in rgba.chunks_exact(4) {
            if !solid(dot) {
                dots.push(NONE);
                continue;
            }
            let color = [dot[0] & keep, dot[1] & keep, dot[2] & keep];
            let next = colors.len();
            let at = *known.entry(color).or_insert_with(|| {
                colors.push([dot[0], dot[1], dot[2]]);
                next.min(254) as u8
            });
            dots.push(at);
            if colors.len() > 255 {
                break;
            }
        }
        if colors.len() <= 255 {
            return (colors, dots);
        }
    }
    let full: Vec<u8> = rgba.chunks_exact(4).filter(|dot| solid(dot)).flat_map(|dot| [dot[0], dot[1], dot[2], 255]).collect();
    let sample = if full.len() < 200_000 { 1 } else { 10 };
    let net = color_quant::NeuQuant::new(sample, 255, &full);
    let colors: Vec<[u8; 3]> = net.color_map_rgb().chunks_exact(3).map(|rgb| [rgb[0], rgb[1], rgb[2]]).collect();
    let last = colors.len().saturating_sub(1).min(254);
    let mut known: HashMap<[u8; 3], u8> = HashMap::new();
    let dots = rgba
        .chunks_exact(4)
        .map(|dot| {
            if !solid(dot) {
                return NONE;
            }
            // two colours this near each other are the same one
            let near = [dot[0] & 0xfc, dot[1] & 0xfc, dot[2] & 0xfc];
            *known.entry(near).or_insert_with(|| net.index_of(&[dot[0], dot[1], dot[2], 255]).min(last) as u8)
        })
        .collect();
    (colors, dots)
}

/// part of a picture the way a sixel terminal takes it: bands of six rows, and each colour of
/// a band in turn
fn sixel(plate: &Plate, [left, top, wide, tall]: [usize; 4]) -> String {
    let mut out = String::with_capacity(wide * tall / 2 + 4096);
    // the second number leaves what has no colour as it was
    out.push_str(&format!("\x1bP0;1;0q\"1;1;{wide};{tall}"));
    for (at, [r, g, b]) in plate.colors.iter().enumerate() {
        let part = |value: u8| (u32::from(value) * 100 + 127) / 255;
        out.push_str(&format!("#{at};2;{};{};{}", part(*r), part(*g), part(*b)));
    }
    let mut bits = vec![0u8; 256 * wide];
    for band in (0..tall).step_by(6) {
        // where each colour starts and ends in this band
        let mut reach = [(usize::MAX, 0usize); 256];
        for down in 0..6.min(tall - band) {
            let from = (top + band + down) * plate.wide + left;
            for (x, dot) in plate.dots[from..from + wide].iter().enumerate() {
                if *dot != 255 {
                    let dot = usize::from(*dot);
                    bits[dot * wide + x] |= 1 << down;
                    reach[dot] = (reach[dot].0.min(x), reach[dot].1.max(x + 1));
                }
            }
        }
        let mut first = true;
        for (color, (start, end)) in reach.iter().enumerate().filter(|(_, (start, end))| start < end) {
            if !std::mem::take(&mut first) {
                out.push('$');
            }
            out.push_str(&format!("#{color}"));
            let row = &mut bits[color * wide..color * wide + end];
            let mut run = |value: u8, count: usize| {
                let glyph = char::from(63 + value);
                if count > 3 {
                    out.push_str(&format!("!{count}{glyph}"));
                } else {
                    out.extend(std::iter::repeat_n(glyph, count));
                }
            };
            run(0, *start);
            for same in row[*start..].chunk_by(|one, next| one == next) {
                run(same[0], same.len());
            }
            row.fill(0);
        }
        out.push('-');
    }
    out.push_str("\x1b\\");
    out
}

/// part of a picture as a png, in letters
fn letters(plate: &Plate, [left, top, wide, tall]: [usize; 4]) -> String {
    let mut dots = Vec::with_capacity(wide * tall * 4);
    for y in top..top + tall {
        let from = (y * plate.wide + left) * 4;
        dots.extend_from_slice(&plate.rgba[from..from + wide * 4]);
    }
    let mut file = std::io::Cursor::new(Vec::new());
    let page = image::RgbaImage::from_raw(wide as u32, tall as u32, dots).unwrap_or_default();
    if page.write_to(&mut file, image::ImageFormat::Png).is_err() {
        return String::new();
    }
    base64::engine::general_purpose::STANDARD.encode(file.into_inner())
}

/// the same for kitty and ghostty, which are given it in pieces and call it by a number
fn kitty(plate: &Plate, part: [usize; 4], cells: (u16, u16), number: u32) -> String {
    let file = letters(plate, part);
    let mut out = String::with_capacity(file.len() + 256);
    let pieces = file.len().div_ceil(4096);
    for (at, piece) in file.as_bytes().chunks(4096).enumerate() {
        let more = u8::from(at + 1 < pieces);
        if at == 0 {
            let (columns, rows) = cells;
            out.push_str(&format!("\x1b_Ga=T,f=100,i={number},c={columns},r={rows},C=1,q=2,m={more};"));
        } else {
            out.push_str(&format!("\x1b_Gm={more};"));
        }
        out.push_str(std::str::from_utf8(piece).unwrap_or_default());
        out.push_str("\x1b\\");
    }
    out
}

/// and for iterm2 and wezterm
fn iterm(plate: &Plate, part: [usize; 4], (columns, rows): (u16, u16)) -> String {
    let file = letters(plate, part);
    format!("\x1b]1337;File=inline=1;width={columns};height={rows};preserveAspectRatio=0:{file}\x07")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::ImageCache;

    /// read a sixel picture back into dots
    fn seen(said: &str, wide: usize, tall: usize) -> Vec<Option<[u8; 3]>> {
        let body = said.strip_prefix("\x1bP0;1;0q\"1;1;").and_then(|rest| rest.strip_suffix("\x1b\\")).expect("a sixel");
        let mut dots = vec![None; wide * (tall + 6)];
        let mut colors: HashMap<usize, [u8; 3]> = HashMap::new();
        let (mut x, mut band, mut color, mut times) = (0, 0, 0, 1);
        let mut rest = &body[body.find('#').unwrap()..];
        while let Some(ch) = rest.chars().next() {
            rest = &rest[1..];
            let mut number = || {
                let end = rest.find(|ch: char| !ch.is_ascii_digit()).unwrap();
                let value: usize = rest[..end].parse().unwrap();
                rest = &rest[end..];
                value
            };
            match ch {
                '#' => {
                    color = number();
                    if rest.starts_with(";2;") {
                        rest = &rest[3..];
                        let parts: Vec<&str> = rest.splitn(3, ';').collect();
                        let end = parts[2].find(|ch: char| !ch.is_ascii_digit()).unwrap();
                        let read = |text: &str| (text.parse::<u32>().unwrap() * 255 / 100) as u8;
                        colors.insert(color, [read(parts[0]), read(parts[1]), read(&parts[2][..end])]);
                        rest = &parts[2][end..];
                    }
                }
                '!' => times = number(),
                '$' => x = 0,
                '-' => (x, band) = (0, band + 6),
                ch => {
                    let bits = ch as u8 - 63;
                    for _ in 0..std::mem::replace(&mut times, 1) {
                        for down in (0..6).filter(|down| bits & (1 << down) != 0) {
                            dots[(band + down) * wide + x] = Some(colors[&color]);
                        }
                        x += 1;
                    }
                }
            }
        }
        dots.truncate(wide * tall);
        dots
    }

    fn file(name: &str, wide: u32, tall: u32) -> String {
        let path = std::env::temp_dir().join(format!("janem-sharp-{}-{name}.png", std::process::id()));
        image::RgbaImage::from_fn(wide, tall, |x, y| {
            image::Rgba([(x * 255 / wide) as u8, (y * 255 / tall) as u8, ((x + y) * 255 / (wide + tall)) as u8, 255])
        })
        .save(&path)
        .unwrap();
        path.to_string_lossy().into_owned()
    }

    /// a mark is numbered from one, because nought is what an absent mark looks like in a
    /// cell's colour. a nought that ever got into the known map writes the first slot rather
    /// than subtracting below it in the middle of a frame
    #[test]
    fn a_mark_number_of_nought_writes_the_first_slot() {
        let mut sharp = Sharp::default();
        sharp.wear(Protocol::Sixel, (10, 20));
        let key: Known = ("someone".to_owned(), FACE, FACE, Some(Color::Red));
        sharp.known.insert(key.clone(), 0);
        sharp.marks.push(Mark::Face { url: "the old one".to_owned(), tile: Color::Red });
        let number = sharp.number_of(key, Mark::Face { url: "the new one".to_owned(), tile: Color::Blue });
        assert_eq!(number, Some(0), "a nought is given back as it was asked for");
        assert!(
            matches!(&sharp.marks[0], Mark::Face { url, .. } if url == "the new one"),
            "and the first slot holds the mark that was asked for rather than the one before it"
        );
    }

    #[test]
    fn a_picture_sent_as_sixel_is_the_picture() {
        let path = file("whole", 300, 200);
        let key = Key { path: path.clone(), size: (12, 4), whole: (12, 4), round: false, dim: None };
        let few = make(&key, (120, 80), true).unwrap();
        let full = make(&key, (120, 80), false).unwrap();
        for part in [[0, 0, 120, 80], [0, 20, 120, 40], [30, 0, 50, 80]] {
            let [left, top, wide, tall] = part;
            let dots = seen(&sixel(&few, part), wide, tall);
            let mut off = 0u32;
            for (at, dot) in dots.iter().enumerate() {
                let dot = dot.expect("no holes in it");
                let from = ((top + at / wide) * 120 + left + at % wide) * 4;
                off += dot.iter().zip(&full.rgba[from..]).map(|(a, b)| u32::from(a.abs_diff(*b))).sum::<u32>();
            }
            let mean = off as f32 / dots.len() as f32 / 3.0;
            assert!(mean < 6.0, "{part:?} is {mean} off");
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_face_is_round_and_what_is_round_it_is_left_alone() {
        let path = file("face", 64, 64);
        let plate = make(&Key { path: path.clone(), size: FACE, whole: FACE, round: true, dim: None }, (30, 40), true).unwrap();
        let dots = seen(&sixel(&plate, [0, 0, 30, 40]), 30, 40);
        assert!(dots[0].is_none() && dots[6 * 30].is_none(), "a corner");
        assert!(dots[20 * 30 + 15].is_some(), "the middle");
        std::fs::remove_file(path).unwrap();
    }

    /// draw a picture into a frame the way the conversation does, until it has been made
    fn settle(sharp: &mut Sharp, draw: impl Fn(&mut Buffer)) -> Buffer {
        for _ in 0..400 {
            let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
            draw(&mut buf);
            sharp.gather(&mut buf, (Color::Reset, 0.0));
            if !sharp.waiting() {
                return buf;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it was never made");
    }

    #[test]
    fn a_picture_is_sent_once_where_it_is_and_taken_away_when_it_goes() {
        let path = file("place", 200, 100);
        let mut sharp = Sharp::default();
        sharp.wear(Protocol::Sixel, (10, 20));
        let mut cache = ImageCache::new();
        let drawn = cache.get(&path, 20, 10).unwrap();
        let mark = sharp.mark(&path, &drawn).unwrap();
        let lines = drawn.marked(Some(mark));
        let put = |buf: &mut Buffer, y: u16, skip: usize| {
            for (row, line) in lines.iter().skip(skip).enumerate() {
                buf.set_line(3, y + row as u16, line, 30);
            }
        };
        let send = |sharp: &mut Sharp| {
            let mut out = Vec::new();
            sharp.before(&mut out).unwrap();
            sharp.after(&mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let buf = settle(&mut sharp, |buf| put(buf, 2, 0));
        assert_eq!(sharp.places(), [Rect::new(3, 2, drawn.width, drawn.height)]);
        assert_eq!((buf[(3, 2)].symbol(), buf[(3, 2)].bg), (" ", Color::Reset));
        assert!(send(&mut sharp).contains("\x1b[3;4H\x1bP0;1;0q"));
        // the next frame has nothing new to say
        settle(&mut sharp, |buf| put(buf, 2, 0));
        assert_eq!(send(&mut sharp), "");
        // something over the middle of it leaves the rows above and below
        settle(&mut sharp, |buf| {
            put(buf, 2, 0);
            buf.set_string(8, 5, "a word", ratatui::style::Style::new().fg(Color::Red).bg(Color::Black));
        });
        assert_eq!(sharp.places().len(), 2, "{:?}", sharp.places());
        // with a popup up it is still there, half gone into the paper
        let dark = Color::Rgb(0, 0, 0);
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
        put(&mut buf, 2, 0);
        let all = buf.area;
        settle(&mut sharp, |buf| put(buf, 2, 0));
        crate::paint::veil(&mut buf, all, dark, 0.5);
        sharp.gather(&mut buf, (dark, 0.5));
        assert_eq!(sharp.places().len(), 1);
        assert_eq!(sharp.wanted[0].key.dim, Some([0, 0, 0]));
        // half way off the top it is the rest of it
        settle(&mut sharp, |buf| put(buf, 0, 4));
        assert_eq!(sharp.places(), [Rect::new(3, 0, drawn.width, drawn.height - 4)]);
        send(&mut sharp);
        // and gone it is written over
        let buf = settle(&mut sharp, |_| {});
        assert!(buf.content.iter().all(|cell| cell.underline_color == Color::Reset));
        let said = send(&mut sharp);
        assert!(said.starts_with("\x1b[1;4H\x1b[0m") && !said.contains("\x1bP"), "{said:?}");
        // turned off, what is there goes as well
        settle(&mut sharp, |buf| put(buf, 2, 0));
        assert!(send(&mut sharp).contains("\x1bP"));
        sharp.allow(false);
        settle(&mut sharp, |buf| put(buf, 2, 0));
        assert!(send(&mut sharp).starts_with("\x1b[3;4H\x1b[0m "));
        assert_eq!((sharp.emoji("123"), sharp.face("x".into(), Color::Red)), (None, None));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn while_the_page_moves_a_big_picture_is_blocks() {
        let path = file("moving", 200, 100);
        let mut sharp = Sharp::default();
        sharp.wear(Protocol::Sixel, (10, 20));
        let mut cache = ImageCache::new();
        let drawn = cache.get(&path, 20, 10).unwrap();
        let mark = sharp.mark(&path, &drawn);
        let frame = |sharp: &mut Sharp, y: u16| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
            for (row, line) in drawn.marked(mark).iter().enumerate() {
                buf.set_line(3, y + row as u16, line, 30);
            }
            sharp.gather(&mut buf, (Color::Reset, 0.0));
            buf
        };
        settle(&mut sharp, |buf| {
            buf.set_line(3, 0, &drawn.marked(mark)[0], 30);
        });
        let buf = frame(&mut sharp, 5);
        assert!(sharp.waiting() && sharp.places().is_empty());
        assert_eq!(buf[(3, 5)].symbol(), "\u{2580}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_emoji_is_two_cells_and_asked_for_once() {
        let path = file("emoji", 48, 48);
        let mut sharp = Sharp::default();
        assert_eq!(sharp.emoji("123"), None, "blocks are too coarse for one");
        sharp.wear(Protocol::Kitty, (10, 20));
        let words = each_emoji("so <a:party:123>! 1 < 2 <:no:x>", |_, id| sharp.emoji(id).unwrap());
        assert_eq!(unicode_width::UnicodeWidthStr::width(words.as_str()), "so ..! 1 < 2 <:no:x>".len());
        let draw = |buf: &mut Buffer| buf.set_string(0, 0, &words, ratatui::style::Style::new());
        let buf = settle(&mut sharp, draw);
        assert_eq!((buf[(3, 0)].symbol(), buf[(4, 0)].symbol()), ("\u{25aa}", " "));
        let url = sharp.ask().unwrap();
        assert!(url.contains("/emojis/123.png"));
        assert_eq!(sharp.ask(), None);
        sharp.came(url, Some(path.clone()));
        settle(&mut sharp, draw);
        assert_eq!(sharp.places(), [Rect::new(3, 0, 2, 1)]);
        let mut out = Vec::new();
        sharp.after(&mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\x1b_Ga=T,f=100,i=1,c=2,r=1"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_address_is_only_made_of_what_one_is_made_of() {
        assert!(face_url("12/a_9f").is_some_and(|url| url.ends_with("/avatars/12/a_9f.png?size=80")));
        for bad in ["12", "12/", "/a", "12/../x", "12/a?b", "1 2/a"] {
            assert_eq!(face_url(bad), None, "{bad}");
        }
        assert_eq!(emoji_url("1/2"), None);
        assert_eq!(each_emoji("<:a:1>", |name, _| format!(":{name}:")), ":a:");
    }
}
