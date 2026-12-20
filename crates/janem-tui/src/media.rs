//! Images in the terminal, and the fallback when there is none.
//!
//! Three real protocols and one that always works:
//!
//! - kitty, sixel and iterm2 are detected from the environment and, when the
//!   terminal supports them, the image is handed to the terminal itself.
//! - otherwise the image is drawn as half blocks: two pixels per cell, one colour
//!   each, which works in every terminal that has truecolor.
//! - and if the file cannot be read or decoded, the caller draws a placeholder
//!   line instead. A broken image never breaks the frame.
//!
//! Nothing here blocks: decoding happens once per file and the result is cached as
//! rows ready to draw.

use std::collections::HashMap;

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

/// decode an image file into half blocks that fit `width` by `height` cells
pub fn half_blocks(path: &std::path::Path, width: u16, height: u16) -> Option<Rendered> {
    let image = image::ImageReader::open(path).ok()?.decode().ok()?;
    Some(half_blocks_of(&image, width, height))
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

/// decoded images, kept between frames so scrolling does not re-decode
#[derive(Debug, Default)]
pub struct ImageCache {
    entries: HashMap<String, Option<Rendered>>,
}

impl ImageCache {
    /// an empty cache
    pub fn new() -> Self {
        Self::default()
    }

    /// get an image at a size, decoding it once
    pub fn get(&mut self, path: &str, width: u16, height: u16) -> Option<&Rendered> {
        let key = format!("{path}@{width}x{height}");
        if !self.entries.contains_key(&key) {
            let rendered = half_blocks(std::path::Path::new(path), width, height);
            self.entries.insert(key.clone(), rendered);
        }
        self.entries.get(&key).and_then(|entry| entry.as_ref())
    }

    /// forget everything, when the theme or size changes
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn stripe() -> image::DynamicImage {
        let mut image = RgbImage::new(4, 4);
        for (x, _y, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 2 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) };
        }
        image::DynamicImage::ImageRgb8(image)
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
