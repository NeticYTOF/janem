//! Images in the terminal, and the fallback when there is none.
//!
//! - every picture is drawn as half blocks: two pixels per cell, one colour each,
//!   which works in every terminal that has truecolor.
//! - where the terminal takes pictures - sixel, kitty's way or iterm2's - what is drawn
//!   here is then swapped for the real thing. that is in `sharp.rs`; which of them this
//!   terminal takes is found out here.
//! - if the file cannot be read or decoded, the caller draws a placeholder line
//!   instead. A broken image never breaks the frame.
//!
//! Nothing here blocks a frame: a file is read once for each size, on a thread of its own
//! while the interface runs, and the result is kept as rows ready to draw.

use std::collections::HashMap;
use std::rc::Rc;

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// what the terminal can do
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// kitty graphics protocol
    Kitty,
    /// sixel
    Sixel,
    /// iterm2 inline images
    Iterm2,
    /// half blocks, the one that always works
    HalfBlocks,
}

impl Protocol {
    /// what to call it in a sentence
    pub const fn label(self) -> &'static str {
        match self {
            Protocol::Kitty => "kitty",
            Protocol::Sixel => "sixel",
            Protocol::Iterm2 => "iterm2",
            Protocol::HalfBlocks => "half blocks",
        }
    }
}

/// what the settings screen says about pictures
pub fn pictures_line(protocol: Protocol) -> String {
    match protocol {
        Protocol::HalfBlocks => "half blocks, two dots a cell: this terminal takes no pictures".to_owned(),
        other => format!("sharp, as {}", other.label()),
    }
}

/// what the terminal is, going by what it leaves in the environment. `asked` is what the
/// config says to use, which wins when it is one of them
pub fn detect(asked: &str, env: impl Fn(&str) -> String) -> Option<Protocol> {
    match asked.trim().to_ascii_lowercase().as_str() {
        "blocks" => return Some(Protocol::HalfBlocks),
        "sixel" => return Some(Protocol::Sixel),
        "kitty" => return Some(Protocol::Kitty),
        "iterm2" => return Some(Protocol::Iterm2),
        _ => {}
    }
    let (term, program) = (env("TERM"), env("TERM_PROGRAM"));
    // a multiplexer keeps the screen itself, and pictures are not in what it keeps
    if !env("TMUX").is_empty() || term.starts_with("screen") || term.starts_with("tmux") || !env("ZELLIJ").is_empty() {
        return Some(Protocol::HalfBlocks);
    }
    if !env("KITTY_WINDOW_ID").is_empty() || term.contains("kitty") || term.contains("ghostty") || program == "ghostty" {
        return Some(Protocol::Kitty);
    }
    if program == "iTerm.app" || program == "WezTerm" || env("LC_TERMINAL").eq_ignore_ascii_case("iterm2") {
        return Some(Protocol::Iterm2);
    }
    if term.contains("sixel") || term.starts_with("foot") || term.starts_with("mlterm") {
        return Some(Protocol::Sixel);
    }
    // windows terminal takes sixel from 1.22 on, and is asked which it is
    env("WT_SESSION").is_empty().then_some(Protocol::HalfBlocks)
}

/// how this terminal takes pictures, and how many dots it has in a cell. it may have to be
/// asked, so this is once, before anything is drawn
pub fn terminal(asked: &str) -> (Protocol, (u32, u32)) {
    let how = detect(asked, |key| std::env::var(key).unwrap_or_default()).unwrap_or_else(|| {
        if answers_sixel(&ask()) { Protocol::Sixel } else { Protocol::HalfBlocks }
    });
    // windows terminal counts a cell as ten by twenty whatever the size of its letters
    let cell = crossterm::terminal::window_size()
        .ok()
        .filter(|size| size.width > 0 && size.height > 0 && size.columns > 0 && size.rows > 0)
        .map_or((10, 20), |size| (u32::from(size.width / size.columns), u32::from(size.height / size.rows)));
    (how, cell)
}

/// ask the terminal what it can do, and wait a moment for it to say
fn ask() -> String {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind};
    crate::backdrop::send("\x1b[c");
    let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
    let mut said = String::new();
    while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
        if !event::poll(left).unwrap_or(false) {
            break;
        }
        // on windows what a terminal answers comes in as if it had been typed
        if let Ok(Event::Key(key)) = event::read()
            && key.kind != KeyEventKind::Release
            && let KeyCode::Char(ch) = key.code
        {
            said.push(ch);
            if ch == 'c' {
                break;
            }
        }
    }
    said
}

/// whether sixel, which is number four, is among what it says it can do
fn answers_sixel(said: &str) -> bool {
    said.rsplit('?').next().and_then(|rest| rest.strip_suffix('c')).is_some_and(|list| list.split(';').skip(1).any(|one| one == "4"))
}

/// one image, decoded and resized to what the pane can show
#[derive(Debug, Clone, Default)]
pub struct Rendered {
    /// rows of coloured half blocks
    pub rows: Vec<Vec<(Color, Color)>>,
    /// how many cells wide the picture is
    pub width: u16,
    /// how many cells tall it is
    pub height: u16,
}

impl Rendered {
    /// the middle of the picture, `width` by `height` cells
    ///
    /// a closer look at a picture is the same picture asked for in more cells with only
    /// the middle of it drawn, so this is the crop rather than a second decode
    pub fn centre(&self, width: u16, height: u16) -> Rendered {
        let width = width.min(self.width);
        let height = height.min(self.height);
        let from_x = ((self.width - width) / 2) as usize;
        let from_y = ((self.height - height) / 2) as usize;
        Rendered {
            rows: self
                .rows
                .iter()
                .skip(from_y)
                .take(height as usize)
                .map(|row| row.iter().skip(from_x).take(width as usize).copied().collect())
                .collect(),
            width,
            height,
        }
    }

    /// turn the rows into drawable lines
    pub fn lines(&self) -> Vec<Line<'static>> {
        self.marked(None)
    }

    /// the same, with a mark on every cell saying which picture and which row of it this is,
    /// which is how a finished frame says where its pictures are
    pub fn marked(&self, mark: Option<u16>) -> Vec<Line<'static>> {
        self.rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let mark = mark.filter(|_| at < 256).map(|mark| {
                    let [high, low] = mark.to_be_bytes();
                    Color::Rgb(high, low, at as u8)
                });
                Line::from(
                    row.iter()
                        .map(|(top, bottom)| {
                            let style = Style { underline_color: mark, ..Style::default() };
                            Span::styled("\u{2580}", style.fg(*top).bg(*bottom))
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod centre_tests {
    use super::Rendered;
    use ratatui::style::Color;

    /// a grid where every cell says where it is, so a crop can be checked by what it kept
    fn grid(width: u16, height: u16) -> Rendered {
        Rendered {
            rows: (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| (Color::Indexed(x as u8), Color::Indexed(y as u8)))
                        .collect()
                })
                .collect(),
            width,
            height,
        }
    }

    #[test]
    fn a_closer_look_keeps_the_middle_of_the_picture() {
        let cropped = grid(10, 6).centre(4, 2);
        assert_eq!((cropped.width, cropped.height), (4, 2));
        // the middle four of ten columns, and the middle two of six rows
        assert_eq!(cropped.rows[0][0], (Color::Indexed(3), Color::Indexed(2)));
        assert_eq!(cropped.rows[1][3], (Color::Indexed(6), Color::Indexed(3)));
    }

    #[test]
    fn a_crop_bigger_than_the_picture_keeps_the_whole_picture() {
        let whole = grid(4, 3).centre(20, 20);
        assert_eq!((whole.width, whole.height), (4, 3));
        assert_eq!(whole.rows.len(), 3);
    }
}

/// decode an image file into half blocks that fit `width` by `height` cells
pub fn half_blocks(path: &std::path::Path, width: u16, height: u16) -> Option<Rendered> {
    half_blocks_or_why(path, width, height).ok()
}

/// the same decode, but saying what went wrong in words a person can act on
///
/// a picture that is not on screen is a question, and "could not be drawn" answers
/// none of it: a download that is still running, a file that is gone and a format
/// this build cannot read all look the same and none of them is the same fix
pub fn half_blocks_or_why(
    path: &std::path::Path,
    width: u16,
    height: u16,
) -> Result<Rendered, String> {
    Ok(half_blocks_of(&read(path)?, width, height))
}

/// the most a picture may take once it is unpacked. a small file can say it is any size
const UNPACKED: u64 = 256 * 1024 * 1024;

/// a picture as it is meant to be looked at: a phone writes down which way up it was held
/// rather than turning the picture round
pub fn read(path: &std::path::Path) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    let file = image::ImageReader::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "still downloading".to_owned(),
        std::io::ErrorKind::PermissionDenied => "the file cannot be read".to_owned(),
        _ => format!("the file would not open: {error}"),
    })?;
    // what a file is called is not always what it is
    let file = file.with_guessed_format().map_err(|error| format!("the file cannot be read: {error}"))?;
    let unreadable = |error| format!("not a picture this build can read ({error})");
    let mut file = file.into_decoder().map_err(unreadable)?;
    if file.total_bytes() > UNPACKED {
        let (wide, tall) = file.dimensions();
        return Err(format!("too big to draw here, {wide} by {tall}"));
    }
    let way_up = file.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(file).map_err(unreadable)?;
    image.apply_orientation(way_up);
    Ok(image)
}

/// the pure part: any image into half blocks
pub fn half_blocks_of(image: &image::DynamicImage, width: u16, height: u16) -> Rendered {
    let width = width.max(1);
    let height = height.max(1);
    // two pixels per cell, so the pixel box is twice as tall as the cell box, and the
    // picture keeps its shape inside that box instead of being stretched to fill it
    let pixels = image.resize(
        width as u32,
        (height as u32) * 2,
        image::imageops::FilterType::Triangle,
    );
    let rgb = pixels.to_rgb8();
    // the picture may be smaller than the box once it keeps its shape, so draw what
    // is actually there rather than the whole box
    let cells_wide = rgb.width().min(width as u32);
    let cells_tall = (((rgb.height() as f32) / 2.0).ceil() as u32)
        .min(height as u32)
        .max(1);
    let mut rows = Vec::with_capacity(cells_tall as usize);
    for row in 0..cells_tall {
        let mut cells = Vec::with_capacity(cells_wide as usize);
        for column in 0..cells_wide {
            let top = rgb.get_pixel(column, row * 2);
            let bottom_y = (row * 2 + 1).min(rgb.height().saturating_sub(1));
            let bottom = rgb.get_pixel(column, bottom_y);
            cells.push((
                Color::Rgb(top[0], top[1], top[2]),
                Color::Rgb(bottom[0], bottom[1], bottom[2]),
            ));
        }
        rows.push(cells);
    }
    let height = rows.len() as u16;
    let width = cells_wide as u16;
    Rendered { rows, width, height }
}

/// what to draw when an image cannot be drawn at all
pub fn placeholder(name: &str, reason: &str) -> String {
    format!("[image: {name} - {reason}]")
}

/// one picture at one size
#[derive(Debug)]
struct Kept {
    size: (u16, u16),
    /// nothing, when it could not be read
    drawn: Option<Rc<Rendered>>,
    /// when it was last asked for, by the cache's own count
    used: u64,
}

impl Kept {
    fn cells(&self) -> usize {
        self.drawn.as_ref().map_or(0, |drawn| drawn.width as usize * drawn.height as usize)
    }
}

/// a picture to read, at a size
type Wanted = (String, (u16, u16));

/// the thread pictures are read on, what it was asked for, and where they come out
#[derive(Debug)]
struct Reader {
    jobs: std::sync::mpsc::Sender<Wanted>,
    made: std::sync::mpsc::Receiver<(Wanted, Result<Rendered, String>)>,
    asked: std::collections::HashSet<Wanted>,
}

/// what the threads that read pictures are called, so that one that falls over a broken file
/// does not write about it over the interface
pub const THREAD: &str = "pictures";

impl Reader {
    fn begin() -> Option<Self> {
        let (jobs, asked) = std::sync::mpsc::channel::<Wanted>();
        let (done, made) = std::sync::mpsc::channel();
        let work = move || {
            for wanted in asked {
                let (path, (width, height)) = &wanted;
                // a file somebody else made can be anything at all
                let read = || half_blocks_or_why(std::path::Path::new(path), *width, *height);
                let broken = || Err("the file is broken".to_owned());
                let drawn = std::panic::catch_unwind(read).unwrap_or_else(|_| broken());
                if done.send((wanted, drawn)).is_err() {
                    return;
                }
            }
        };
        std::thread::Builder::new().name(THREAD.to_owned()).spawn(work).ok()?;
        Some(Self { jobs, made, asked: Default::default() })
    }
}

/// decoded images, kept between frames so scrolling does not re-decode
#[derive(Debug, Default)]
pub struct ImageCache {
    entries: HashMap<String, Vec<Kept>>,
    /// why a picture is not on screen, by path, so the line that says so can say why
    reasons: HashMap<String, String>,
    count: u64,
    /// where pictures are read while the interface runs. without it they are read on the spot
    reader: Option<Reader>,
    /// goes up when something is forgotten, so what was drawn from it is drawn again
    pub version: u64,
}

impl ImageCache {
    /// how many cells of picture are kept: about thirty megabytes of them,
    /// so that scrolling back past a picture does not have to read it again
    const ROOM: usize = 4_000_000;

    /// an empty cache
    pub fn new() -> Self {
        Self::default()
    }

    /// get an image at a size, decoding it once
    pub fn get(&mut self, path: &str, width: u16, height: u16) -> Option<Rc<Rendered>> {
        self.count += 1;
        let size = (width, height);
        if let Some(kept) =
            self.entries.get_mut(path).and_then(|list| list.iter_mut().find(|kept| kept.size == size))
        {
            kept.used = self.count;
            return kept.drawn.clone();
        }
        if let Some(reader) = &mut self.reader {
            let wanted = (path.to_owned(), size);
            if reader.asked.insert(wanted.clone()) {
                let _ = reader.jobs.send(wanted);
            }
            // until it is here, the same picture at another size is better than none of it
            let fits = |kept: &&mut Kept| {
                kept.drawn.as_ref().is_some_and(|drawn| drawn.width <= width && drawn.height <= height)
            };
            let near = self.entries.get_mut(path).into_iter().flatten().filter(fits).max_by_key(|kept| kept.cells());
            return match near {
                Some(kept) => {
                    kept.used = self.count;
                    kept.drawn.clone()
                }
                None => {
                    self.reasons.entry(path.to_owned()).or_insert_with(|| "being read".to_owned());
                    None
                }
            };
        }
        let drawn = half_blocks_or_why(std::path::Path::new(path), width, height);
        self.keep(path, size, drawn)
    }

    fn keep(&mut self, path: &str, size: (u16, u16), drawn: Result<Rendered, String>) -> Option<Rc<Rendered>> {
        let drawn = match drawn {
            Ok(rendered) => {
                self.reasons.remove(path);
                Some(Rc::new(rendered))
            }
            Err(why) => {
                self.reasons.insert(path.to_owned(), why);
                None
            }
        };
        let kept = Kept { size, drawn: drawn.clone(), used: self.count };
        let list = self.entries.entry(path.to_owned()).or_default();
        list.retain(|kept| kept.size != size);
        list.push(kept);
        self.make_room();
        drawn
    }

    /// read pictures away from the frames from now on
    pub fn read_aside(&mut self) {
        self.reader = Reader::begin();
    }

    /// take in the pictures that were read since the last frame
    pub fn collect(&mut self) {
        let Some(reader) = &mut self.reader else { return };
        let made: Vec<_> = reader.made.try_iter().collect();
        for (wanted, _) in &made {
            reader.asked.remove(wanted);
        }
        self.version += u64::from(!made.is_empty());
        for ((path, size), drawn) in made {
            self.keep(&path, size, drawn);
        }
    }

    /// whether a picture is on its way, and needs another frame soon
    pub fn waiting(&self) -> bool {
        self.reader.as_ref().is_some_and(|reader| !reader.asked.is_empty())
    }

    /// let go of whatever was looked at longest ago, until the rest fits
    fn make_room(&mut self) {
        let mut held: usize = self.entries.values().flatten().map(Kept::cells).sum();
        while held > Self::ROOM {
            let oldest = self
                .entries
                .values()
                .flatten()
                .filter(|kept| kept.drawn.is_some() && kept.used != self.count)
                .map(|kept| kept.used)
                .min();
            let Some(oldest) = oldest else { return };
            self.entries.retain(|_, list| {
                list.retain(|kept| {
                    if kept.used == oldest {
                        held -= kept.cells();
                    }
                    kept.used != oldest
                });
                !list.is_empty()
            });
        }
    }

    /// why a picture is not on screen, when it is not
    pub fn why(&self, path: &str) -> Option<&str> {
        self.reasons.get(path).map(String::as_str)
    }

    /// forget a picture, so the next frame reads the file again
    pub fn forget(&mut self, path: &str) {
        self.reasons.remove(path);
        self.entries.remove(path);
        self.version += 1;
    }

    /// forget everything, when the theme or size changes
    pub fn clear(&mut self) {
        self.entries.clear();
        self.version += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn pictures_looked_at_longest_ago_make_room_for_new_ones() {
        let mut cache = ImageCache::new();
        for n in 0..300u64 {
            let drawn = Rendered { rows: Vec::new(), width: 200, height: 100 };
            cache.count += 1;
            let kept = Kept { size: (200, 100), drawn: Some(Rc::new(drawn)), used: cache.count };
            cache.entries.entry(n.to_string()).or_default().push(kept);
            cache.make_room();
        }
        assert_eq!(cache.entries.len(), ImageCache::ROOM / 20_000);
        assert!(cache.entries.contains_key("299") && !cache.entries.contains_key("0"));
    }

    fn stripe() -> image::DynamicImage {
        let mut image = RgbImage::new(4, 4);
        for (x, _y, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 2 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) };
        }
        image::DynamicImage::ImageRgb8(image)
    }

    #[test]
    fn a_picture_is_read_away_from_the_frame_that_asks_for_it() {
        let file = std::env::temp_dir().join(format!("janem-aside-{}.png", std::process::id()));
        stripe().save(&file).unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut cache = ImageCache::new();
        cache.read_aside();
        let wait = |cache: &mut ImageCache| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while cache.waiting() && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(5));
                cache.collect();
            }
        };
        assert!(cache.get(&path, 4, 2).is_none(), "a frame waited for it");
        assert_eq!(cache.why(&path), Some("being read"));
        let version = cache.version;
        wait(&mut cache);
        assert!(cache.version > version, "what was laid out without it has to be laid out again");
        let small = cache.get(&path, 4, 2).expect("it was read");
        // at another size it is still there while that is made
        assert!(Rc::ptr_eq(&small, &cache.get(&path, 40, 20).expect("it went away")));
        assert!(cache.get(&path, 2, 1).is_none(), "and not where it would not fit");
        wait(&mut cache);
        assert_eq!(cache.get(&path, 40, 20).unwrap().width, 40);
        // one that is not a picture is asked for once, and says so
        std::fs::write(&file, b"no").unwrap();
        cache.forget(&path);
        cache.get(&path, 4, 2);
        wait(&mut cache);
        assert!(cache.get(&path, 4, 2).is_none() && !cache.waiting());
        assert!(cache.why(&path).unwrap().contains("not a picture"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_photo_is_the_right_way_up_and_one_that_unpacks_to_too_much_is_left() {
        let file = std::env::temp_dir().join(format!("janem-way-up-{}", std::process::id()));
        let mut jpeg = Vec::new();
        let photo = RgbImage::new(40, 10);
        photo.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        // what a phone puts after the first two bytes when it was held on its side
        let turned = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, turned.iter().copied());
        std::fs::write(&file, &jpeg).unwrap();
        let photo = read(&file).unwrap();
        assert_eq!((photo.width(), photo.height()), (10, 40));

        let mut png = Vec::new();
        RgbImage::new(1, 1).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        // the same few bytes, saying it is fifty thousand dots each way
        png[16..24].copy_from_slice(&[0, 0, 0xc3, 0x50, 0, 0, 0xc3, 0x50]);
        let mut sum = !0u32;
        for byte in &png[12..29] {
            sum ^= u32::from(*byte);
            for _ in 0..8 {
                sum = if sum & 1 == 1 { sum >> 1 ^ 0xedb8_8320 } else { sum >> 1 };
            }
        }
        png[29..33].copy_from_slice(&(!sum).to_be_bytes());
        std::fs::write(&file, &png).unwrap();
        assert_eq!(read(&file).unwrap_err(), "too big to draw here, 50000 by 50000");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_picture_that_is_not_there_says_so_and_can_be_tried_again() {
        let mut cache = ImageCache::new();
        let missing = std::env::temp_dir().join("janem-not-a-real-picture.png");
        let _ = std::fs::remove_file(&missing);
        let path = missing.to_string_lossy().to_string();
        assert!(cache.get(&path, 4, 2).is_none(), "a missing file drew something");
        let why = cache.why(&path).unwrap_or_default().to_owned();
        assert!(why.contains("still downloading"), "the reason was {why:?}");

        // the retry forgets what was known, and a picture that is there afterwards draws
        let file = std::env::temp_dir().join(format!("janem-retried-picture-{}.png", std::process::id()));
        stripe().save(&file).expect("write the picture");
        cache.forget(&path);
        assert!(cache.why(&path).is_none(), "the reason survived the retry");
        let good = file.to_string_lossy().to_string();
        let drew = cache.get(&good, 4, 2).is_some();
        assert!(drew, "a real picture did not draw: {:?}", cache.why(&good));
        assert!(cache.why(&good).is_none(), "a drawn picture kept a reason");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_file_that_is_not_a_picture_says_which_part_failed() {
        let mut cache = ImageCache::new();
        let file = std::env::temp_dir().join(format!("janem-junk-picture-{}.png", std::process::id()));
        std::fs::write(&file, b"this is not a picture").expect("write the junk");
        let path = file.to_string_lossy().to_string();
        assert!(cache.get(&path, 4, 2).is_none(), "junk bytes drew something");
        let why = cache.why(&path).unwrap_or_default().to_owned();
        assert!(
            why.contains("not a picture this build can read"),
            "the reason was {why:?}"
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn half_blocks_fit_inside_the_box_and_keep_their_shape() {
        let rendered = half_blocks_of(&stripe(), 10, 3);
        assert!(rendered.width <= 10, "wider than the box");
        assert!(rendered.height <= 3, "taller than the box");
        assert_eq!(rendered.rows.len(), rendered.height as usize);
        assert!(rendered.rows.iter().all(|row| row.len() == rendered.width as usize));
        // a square picture is twice as many cells wide as it is tall, because a cell
        // is two pixels high
        assert!((rendered.width as i32 - (rendered.height as i32) * 2).abs() <= 1);
    }

    #[test]
    fn colours_come_from_the_image() {
        let rendered = half_blocks_of(&stripe(), 8, 2);
        assert_eq!(rendered.width, 4, "the stripe is four pixels wide");
        let (top, _) = rendered.rows[0][0];
        assert_eq!(top, Color::Rgb(255, 0, 0));
        let (top, _) = rendered.rows[0][3];
        assert_eq!(top, Color::Rgb(0, 0, 255));
    }

    #[test]
    fn the_settings_line_says_what_is_drawn_not_only_what_the_terminal_is() {
        assert_eq!(
            super::pictures_line(super::Protocol::HalfBlocks),
            "half blocks, two dots a cell: this terminal takes no pictures"
        );
        assert_eq!(super::pictures_line(super::Protocol::Sixel), "sharp, as sixel");
    }

    #[test]
    fn a_terminal_is_known_by_what_it_leaves_and_by_what_it_answers() {
        use super::Protocol::*;
        let with = |asked: &str, set: &[(&str, &str)]| {
            super::detect(asked, |key| set.iter().find(|(name, _)| *name == key).map_or("", |(_, value)| value).to_owned())
        };
        assert_eq!(with("", &[]), Some(HalfBlocks));
        assert_eq!(with("auto", &[("WT_SESSION", "x")]), None, "it has to be asked");
        assert_eq!(with("blocks", &[("WT_SESSION", "x")]), Some(HalfBlocks));
        assert_eq!(with("auto", &[("TERM", "xterm-kitty")]), Some(Kitty));
        assert_eq!(with("auto", &[("TERM", "xterm-kitty"), ("TMUX", "1")]), Some(HalfBlocks));
        assert_eq!(with("auto", &[("TERM_PROGRAM", "WezTerm")]), Some(Iterm2));
        assert_eq!(with("auto", &[("TERM", "foot")]), Some(Sixel));
        assert!(super::answers_sixel("[?61;4;6;7;14;21;22;23;24;28;32;42;52c"));
        assert!(!super::answers_sixel("[?61;6;7;14;21;22;23;24;28;32;42c"));
        assert!(!super::answers_sixel(""));
    }

    #[test]
    fn a_missing_file_is_none_not_a_panic() {
        assert!(half_blocks(std::path::Path::new("/nope/not-here.png"), 10, 10).is_none());
    }

    #[test]
    fn the_placeholder_says_what_and_why() {
        let text = placeholder("cat.png", "no image support");
        assert!(text.contains("cat.png"));
        assert!(text.contains("no image support"));
    }
}
