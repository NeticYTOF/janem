//! Images in the terminal, and the fallback when there is none.
//!
//! - every picture is drawn as half blocks: two pixels per cell, one colour each,
//!   which works in every terminal that has truecolor. this is the drawing path.
//! - kitty, sixel and iterm2 are detected from the environment, and that detection
//!   is honest about being only that: it names what the terminal is so the settings
//!   line can say it, and nothing is handed to the terminal yet. an inline image has
//!   to be placed at a cell whose position the app knows, and the message list
//!   scrolls inside ratatui's paragraph widget, so where a picture lands is not a
//!   number janem has. kitty's unicode placeholders or a message list drawn line by
//!   line would be what it takes, and neither has been done.
//! - if the file cannot be read or decoded, the caller draws a placeholder line
//!   instead. A broken image never breaks the frame.
//!
//! Nothing here blocks: decoding happens once per file and the result is cached as
//! rows ready to draw.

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
            Protocol::HalfBlocks => "a terminal without pictures",
        }
    }
}

/// what the settings screen says about pictures
///
/// the terminal is named, because it is the thing a person checks when a picture is
/// not what they expected, and what is drawn is named too: every picture is half
/// blocks in every terminal today, and a line that named only the protocol would
/// promise more than the screen does
pub fn pictures_line(protocol: Protocol) -> String {
    match protocol {
        Protocol::HalfBlocks => "half blocks, two pixels a cell".to_owned(),
        other => format!(
            "half blocks, two pixels a cell - this terminal looks like {} and janem does not draw {} pictures yet",
            other.label(),
            other.label()
        ),
    }
}

/// work out what this terminal supports from the environment, which is the only
/// thing a terminal program can honestly do
pub fn detect() -> Protocol {
    let env = |key: &str| std::env::var(key).unwrap_or_default();
    if !env("KITTY_WINDOW_ID").is_empty() || env("TERM").contains("kitty") {
        return Protocol::Kitty;
    }
    if env("TERM_PROGRAM").eq_ignore_ascii_case("iterm")
        || env("LC_TERMINAL").eq_ignore_ascii_case("iterm2")
    {
        return Protocol::Iterm2;
    }
    if env("TERM").contains("sixel") || !env("SIXEL").is_empty() {
        return Protocol::Sixel;
    }
    Protocol::HalfBlocks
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
        self.rows
            .iter()
            .map(|row| {
                Line::from(
                    row.iter()
                        .map(|(top, bottom)| {
                            Span::styled("\u{2580}", Style::default().fg(*top).bg(*bottom))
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
    let file = image::ImageReader::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "still downloading".to_owned(),
        std::io::ErrorKind::PermissionDenied => "the file cannot be read".to_owned(),
        _ => format!("the file would not open: {error}"),
    })?;
    // what a file is called is not always what it is
    let file = file.with_guessed_format().map_err(|error| format!("the file cannot be read: {error}"))?;
    let image = file
        .decode()
        .map_err(|error| format!("not a picture this build can read ({error})"))?;
    Ok(half_blocks_of(&image, width, height))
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

/// decoded images, kept between frames so scrolling does not re-decode
#[derive(Debug, Default)]
pub struct ImageCache {
    entries: HashMap<String, Vec<Kept>>,
    /// why a picture is not on screen, by path, so the line that says so can say why
    reasons: HashMap<String, String>,
    count: u64,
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
        let drawn = match half_blocks_or_why(std::path::Path::new(path), width, height) {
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
        self.entries.entry(path.to_owned()).or_default().push(kept);
        self.make_room();
        drawn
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
    fn a_picture_that_is_not_there_says_so_and_can_be_tried_again() {
        let mut cache = ImageCache::new();
        let missing = std::env::temp_dir().join("janem-not-a-real-picture.png");
        let _ = std::fs::remove_file(&missing);
        let path = missing.to_string_lossy().to_string();
        assert!(cache.get(&path, 4, 2).is_none(), "a missing file drew something");
        let why = cache.why(&path).unwrap_or_default().to_owned();
        assert!(why.contains("still downloading"), "the reason was {why:?}");

        // the retry forgets what was known, and a picture that is there afterwards draws
        let file = std::env::temp_dir().join("janem-retried-picture.png");
        stripe().save(&file).expect("write the picture");
        cache.forget(&path);
        assert!(cache.why(&path).is_none(), "the reason survived the retry");
        let good = file.to_string_lossy().to_string();
        assert!(cache.get(&good, 4, 2).is_some(), "a real picture did not draw");
        assert!(cache.why(&good).is_none(), "a drawn picture kept a reason");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_file_that_is_not_a_picture_says_which_part_failed() {
        let mut cache = ImageCache::new();
        let file = std::env::temp_dir().join("janem-junk-picture.png");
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
            "half blocks, two pixels a cell"
        );
        let kitty = super::pictures_line(super::Protocol::Kitty);
        assert!(kitty.contains("half blocks"), "{kitty}");
        assert!(kitty.contains("looks like kitty"), "{kitty}");
        assert!(kitty.contains("does not draw kitty pictures yet"), "{kitty}");
        // a terminal that looks like nothing in particular is not named at all
        assert!(!super::pictures_line(super::Protocol::HalfBlocks).contains("looks like"));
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
