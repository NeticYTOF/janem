//! The looks: thirteen papers, each with its own inks, line, ornament and scenery.
//!
//! A look is a place rather than a set of colours. What it is made of is all here, one block
//! to a look, and adding one is adding a block.

use ratatui::style::Color;

use crate::theme::Token;

pub(crate) const fn hex(value: u32) -> Color {
    Color::Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// what people are written in on light paper, each as dark as the others
pub(crate) const INKS: [u32; 8] =
    [0x1f6785, 0x3f702a, 0xa8345a, 0x0b6b63, 0xa33f18, 0x6b46a8, 0x7c5010, 0x4a5a73];
/// and on dark paper, each as light as the others
pub(crate) const GLAZES: [u32; 8] =
    [0xb0d2f0, 0xb8d993, 0xf6c1c9, 0x91dcd0, 0xf8c2b1, 0xd7c8f0, 0xddccaf, 0xc7cfdc];

/// what moves in the empty parts of the window
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Garden,
    Veins,
    Seigaiha,
    Petals,
    Bamboo,
    Hills,
    Pond,
    Ocean,
    Rainfall,
    Curtains,
    Glow,
    Cracks,
    Mango,
}

/// the hand a look's lines are drawn in
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    /// one even line with soft corners
    Plain,
    /// running stitch
    Stitch,
    /// a fine line set with a stone at each corner
    Inlay,
    /// the two rings round the rim of a plate
    Double,
    /// a brush that presses and lifts
    Brush,
    /// short dashes
    Dash,
    /// a string of beads
    Dots,
    /// a mended crack, never the same width twice
    Seam,
}

/// a whole look
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Creme,
    Marble,
    Porcelain,
    Sakura,
    Matcha,
    Dusk,
    Koi,
    Tide,
    Rain,
    Aurora,
    Lagoon,
    Kintsugi,
    Mango,
}

/// what a look is made of
#[derive(Debug)]
pub struct Recipe {
    pub name: &'static str,
    pub about: &'static str,
    /// whether the paper is light and the ink dark
    pub light: bool,
    pub scene: Scene,
    pub stroke: Stroke,
    /// the ornament beside the name and in the empty places
    pub mark: &'static str,
    pub paper: u32,
    /// text, titles, secondary, quiet
    pub inks: [u32; 4],
    pub accent: u32,
    pub accent_dim: u32,
    /// a line at rest, and a brighter one
    pub lines: [u32; 2],
    /// ok, warn, danger, info, code
    pub signs: [u32; 5],
    /// what the lines and the scenery are coloured with, as a ring
    pub pigments: [u32; 5],
}

const ON_LIGHT: [u32; 5] = [0x2f7337, 0x855200, 0xb3202f, 0x1c6a86, 0x7a3e8e];
const ON_DARK: [u32; 5] = [0x85e1a4, 0xf6c177, 0xff9d9d, 0x8bd5e8, 0xcfe3b0];

impl Look {
    /// every look, light paper first
    pub const ALL: [Self; 13] = [
        Self::Creme,
        Self::Marble,
        Self::Porcelain,
        Self::Sakura,
        Self::Matcha,
        Self::Dusk,
        Self::Koi,
        Self::Tide,
        Self::Rain,
        Self::Aurora,
        Self::Lagoon,
        Self::Kintsugi,
        Self::Mango,
    ];

    /// the two the list of themes recommends, one of each kind
    pub const LIGHT: Self = Self::Marble;
    pub const DARK: Self = Self::Kintsugi;

    /// the look with this name
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|look| look.name().eq_ignore_ascii_case(name.trim()))
    }

    /// what it is called, in the picker and in the file
    pub const fn name(self) -> &'static str {
        self.recipe().name
    }

    /// the colour a token has in this look before anybody changes it
    pub const fn color(self, token: Token) -> Color {
        let made = self.recipe();
        hex(match token {
            Token::Surface | Token::Canvas | Token::SurfaceAlt | Token::Overlay | Token::MentionBg => {
                return Color::Reset;
            }
            Token::Bg => made.paper,
            Token::Border => made.lines[0],
            Token::BorderFocus => made.lines[1],
            Token::Text => made.inks[0],
            Token::TextStrong | Token::Unread => made.inks[1],
            Token::Muted => made.inks[2],
            Token::Faint => made.inks[3],
            Token::Accent => made.accent,
            Token::AccentDim => made.accent_dim,
            Token::Ok => made.signs[0],
            Token::Warn => made.signs[1],
            Token::Danger => made.signs[2],
            Token::Info => made.signs[3],
            Token::Code => made.signs[4],
        })
    }

    /// what it is made of
    pub const fn recipe(self) -> &'static Recipe {
        match self {
            Self::Creme => &Recipe {
                name: "creme",
                about: "cream paper, cut-paper colours, a garden in a breeze",
                light: true,
                scene: Scene::Garden,
                stroke: Stroke::Stitch,
                mark: "\u{273f}",
                paper: 0xfbf3e0,
                inks: [0x3b2f2a, 0x241a17, 0x6b574c, 0x75604f],
                accent: 0xbb3a22,
                accent_dim: 0xd98a5b,
                lines: [0xd0a467, 0xae7530],
                signs: ON_LIGHT,
                pigments: [0xe4572e, 0xeea220, 0x2a9d8f, 0x3d6fb4, 0xd65a8c],
            },
            Self::Marble => &Recipe {
                name: "marble",
                about: "white marble, and light running down its veins of gold",
                light: true,
                scene: Scene::Veins,
                stroke: Stroke::Inlay,
                mark: "\u{25c6}",
                paper: 0xfbfaf6,
                inks: [0x2e2b28, 0x171513, 0x5f584e, 0x6f6659],
                accent: 0x85590c,
                accent_dim: 0xc9a24a,
                lines: [0xc99f3e, 0xa5761a],
                signs: ON_LIGHT,
                pigments: [0xd4a52a, 0xb8892b, 0xe8c766, 0x9a6c14, 0xcfae5e],
            },
            Self::Porcelain => &Recipe {
                name: "porcelain",
                about: "blue brush on white glaze, waves that never stop",
                light: true,
                scene: Scene::Seigaiha,
                stroke: Stroke::Double,
                mark: "\u{2756}",
                paper: 0xf3f7fc,
                inks: [0x16294d, 0x0b1a38, 0x46597d, 0x566a8e],
                accent: 0x1f4fa8,
                accent_dim: 0x6f93d1,
                lines: [0x86a9de, 0x2f62b0],
                signs: ON_LIGHT,
                pigments: [0x1f4fa8, 0x3f74c9, 0x7ba3e0, 0x2a5cb4, 0x9dbbe8],
            },
            Self::Sakura => &Recipe {
                name: "sakura",
                about: "blush paper, a branch in flower, petals on the wind",
                light: true,
                scene: Scene::Petals,
                stroke: Stroke::Brush,
                mark: "\u{2740}",
                paper: 0xfdf0f2,
                inks: [0x43262f, 0x2a141b, 0x74505c, 0x835c68],
                accent: 0xb02c5c,
                accent_dim: 0xdd86a4,
                lines: [0xdb93a8, 0xb8466f],
                signs: ON_LIGHT,
                pigments: [0xe87fa0, 0xc75b7f, 0xf09ab3, 0xa8657a, 0xe3a0a8],
            },
            Self::Matcha => &Recipe {
                name: "matcha",
                about: "tea-green paper and a stand of bamboo swaying",
                light: true,
                scene: Scene::Bamboo,
                stroke: Stroke::Brush,
                mark: "\u{2767}",
                paper: 0xf1f5e4,
                inks: [0x2b3a24, 0x182312, 0x53654a, 0x5b6c50],
                accent: 0x456b1e,
                accent_dim: 0x93b35f,
                lines: [0x9bb766, 0x567a28],
                signs: ON_LIGHT,
                pigments: [0x6f9a3c, 0x4a7321, 0x93b85a, 0xb98a3e, 0x5d8a4e],
            },
            Self::Dusk => &Recipe {
                name: "dusk",
                about: "a washed sunset, hill behind hill, birds going home",
                light: true,
                scene: Scene::Hills,
                stroke: Stroke::Plain,
                mark: "\u{263c}",
                paper: 0xfdeadb,
                inks: [0x40263a, 0x2a1426, 0x74506a, 0x7d576f],
                accent: 0xa93c2c,
                accent_dim: 0xdd8a6c,
                lines: [0xdb9a78, 0xb75645],
                signs: ON_LIGHT,
                pigments: [0xe8825a, 0xd9638a, 0x9b5fb0, 0x6d5aa8, 0xeda24f],
            },
            Self::Koi => &Recipe {
                name: "koi",
                about: "a green pond, lily pads, and koi that take their time",
                light: false,
                scene: Scene::Pond,
                stroke: Stroke::Plain,
                mark: "\u{25c9}",
                paper: 0x0b211f,
                inks: [0xdcece4, 0xf4fbf6, 0xa3c4b8, 0x8fb3a6],
                accent: 0xff9a5c,
                accent_dim: 0xb8683a,
                lines: [0x24504a, 0x3f8574],
                signs: ON_DARK,
                pigments: [0x2f8f74, 0x58b893, 0xff8a4c, 0x8fd6b8, 0xe8a76a],
            },
            Self::Tide => &Recipe {
                name: "tide",
                about: "a moon over open water, and the swell coming in",
                light: false,
                scene: Scene::Ocean,
                stroke: Stroke::Plain,
                mark: "\u{2248}",
                paper: 0x0a1530,
                inks: [0xdbe6f7, 0xf5f9ff, 0xa4b8da, 0x92a8cd],
                accent: 0x8fd3ff,
                accent_dim: 0x4a7fae,
                lines: [0x2a4076, 0x4a78b8],
                signs: ON_DARK,
                pigments: [0x2b6cb8, 0x4a90d9, 0x7fd0e8, 0xa9dcf5, 0xe9d9a4],
            },
            Self::Rain => &Recipe {
                name: "rain",
                about: "rain on a slate evening, rings where it lands",
                light: false,
                scene: Scene::Rainfall,
                stroke: Stroke::Dash,
                mark: "\u{274d}",
                paper: 0x161c26,
                inks: [0xdbe3ec, 0xf6f9fc, 0xa9b8c8, 0x97a8ba],
                accent: 0xf2b872,
                accent_dim: 0xa97c4a,
                lines: [0x3a4a5e, 0x5f7f9f],
                signs: ON_DARK,
                pigments: [0x5f7f9f, 0x86a8c8, 0xb4cfe6, 0x6d90b2, 0xf2b872],
            },
            Self::Aurora => &Recipe {
                name: "aurora",
                about: "curtains of light over a cold ridge",
                light: false,
                scene: Scene::Curtains,
                stroke: Stroke::Plain,
                mark: "\u{2726}",
                paper: 0x0b1026,
                inks: [0xdfe6f8, 0xf7f9ff, 0xa9b4d8, 0x98a4cb],
                accent: 0x6ff0b4,
                accent_dim: 0x3f9a78,
                lines: [0x2e3968, 0x5a6fc0],
                signs: ON_DARK,
                pigments: [0x3fe0a0, 0x58b7f0, 0xa77bf3, 0xe07bd8, 0x6ff0b4],
            },
            Self::Lagoon => &Recipe {
                name: "lagoon",
                about: "deep water at night, and everything in it glowing",
                light: false,
                scene: Scene::Glow,
                stroke: Stroke::Dots,
                mark: "\u{25cc}",
                paper: 0x04131f,
                inks: [0xd3ecf2, 0xeffcff, 0x93bcc8, 0x82adba],
                accent: 0x4ff2e0,
                accent_dim: 0x2a9a94,
                lines: [0x1b506e, 0x2b8fa8],
                signs: ON_DARK,
                pigments: [0x1fb5c9, 0x4ff2e0, 0x7a8cff, 0xc77bf0, 0x8ff5e6],
            },
            Self::Kintsugi => &Recipe {
                name: "kintsugi",
                about: "black glaze, broken once and mended with gold",
                light: false,
                scene: Scene::Cracks,
                stroke: Stroke::Seam,
                mark: "\u{2727}",
                paper: 0x15131a,
                inks: [0xede6da, 0xfffaf0, 0xbfb4a2, 0xada18e],
                accent: 0xe8b84a,
                accent_dim: 0x96742c,
                lines: [0x463f4a, 0x9a7a3a],
                signs: ON_DARK,
                pigments: [0xe8b84a, 0xf6dc94, 0xc9973a, 0xa8782a, 0xe0a848],
            },
            Self::Mango => &Recipe {
                name: "mango",
                about: "netic going down with the sun, and a dolphin with a mango on its head",
                light: false,
                scene: Scene::Mango,
                stroke: Stroke::Brush,
                mark: "\u{25d3}",
                paper: 0x1f0d2b,
                inks: [0xfbe4dc, 0xfff8f0, 0xd9adb9, 0xc495ac],
                accent: 0xffb52e,
                accent_dim: 0xb8702a,
                lines: [0x5c2a5e, 0xc4517e],
                signs: ON_DARK,
                pigments: [0xff5e7a, 0xff8a3c, 0xffc23c, 0xe0489a, 0x46c8c0],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// how bright a colour is, the way a screen is measured rather than the way its numbers
    /// are written: a recipe can be wrong on paper and right to the eye, and this is the eye
    fn lum(value: u32) -> f64 {
        let channel = |shift: u32| {
            let cell = ((value >> shift) & 0xff) as f64 / 255.0;
            if cell <= 0.03928 { cell / 12.92 } else { ((cell + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    /// how far apart two colours are, as the ratio a person reading a screen can tell apart
    fn contrast(one: u32, other: u32) -> f64 {
        let (a, b) = (lum(one), lum(other));
        let (high, low) = if a > b { (a, b) } else { (b, a) };
        (high + 0.05) / (low + 0.05)
    }

    #[test]
    fn every_look_is_found_by_its_own_name_whatever_way_it_is_written() {
        let mut names: Vec<&str> = Vec::new();
        for look in Look::ALL {
            let name = look.name();
            assert_eq!(Look::named(name), Some(look), "{name} does not find itself");
            assert_eq!(Look::named(&name.to_uppercase()), Some(look), "{name} is case sensitive");
            assert_eq!(Look::named(&format!("  {name} ")), Some(look), "{name} keeps its spaces");
            assert!(!names.contains(&name), "two looks are called {name}");
            names.push(name);
        }
        assert_eq!(Look::named("no such look"), None);
        // the picker offers these two as the first of each kind, so both have to be there
        assert!(Look::ALL.contains(&Look::LIGHT), "the light one is not in the list");
        assert!(Look::ALL.contains(&Look::DARK), "the dark one is not in the list");
    }

    #[test]
    fn the_inks_are_as_dark_as_each_other_and_the_glazes_as_light() {
        let spread = |colors: [u32; 8]| {
            let (low, high) = colors
                .iter()
                .fold((f64::MAX, 0.0f64), |(low, high), color| (low.min(lum(*color)), high.max(lum(*color))));
            high / low
        };
        // the file says each is as dark as the others. a shade either way is taste; twice as
        // light as the rest is a name that will not be read on the paper it is written on
        assert!(spread(INKS) < 1.5, "the inks are not equally dark: {:.2}x apart", spread(INKS));
        assert!(spread(GLAZES) < 1.1, "the glazes are not equally light: {:.2}x apart", spread(GLAZES));
    }

    #[test]
    fn every_look_can_be_read_on_its_own_paper() {
        for look in Look::ALL {
            let made = look.recipe();
            let name = made.name;
            // the paper says which kind of look it is, and the inks were chosen for that kind
            assert_eq!(made.light, lum(made.paper) > 0.5, "{name}: the paper is not what it says");
            let said = |what: &str, color: u32, least: f64| {
                let ratio = contrast(color, made.paper);
                assert!(ratio >= least, "{name}: {what} is {ratio:.1}:1 on its paper, under {least}:1");
            };
            said("the text", made.inks[0], 7.0);
            said("a strong word", made.inks[1], 7.0);
            said("a faint word", made.inks[3], 4.5);
            said("the accent", made.accent, 4.5);
            said("a focused line", made.lines[1], 3.0);
        }
    }

    #[test]
    fn the_signs_are_the_ones_for_the_paper_the_look_is_on() {
        for look in Look::ALL {
            let made = look.recipe();
            let wanted = if made.light { ON_LIGHT } else { ON_DARK };
            assert_eq!(made.signs, wanted, "{}: the signs are for the other paper", made.name);
        }
    }

    #[test]
    fn a_token_is_the_colour_the_recipe_names() {
        // the one conversion in the file: three bytes out of a number, high to low
        assert_eq!(hex(0x1f6785), Color::Rgb(0x1f, 0x67, 0x85));
        assert_eq!(hex(0x000000), Color::Rgb(0, 0, 0));
        for look in Look::ALL {
            let made = look.recipe();
            assert_eq!(look.color(Token::Text), hex(made.inks[0]), "{}: text", made.name);
            assert_eq!(look.color(Token::TextStrong), hex(made.inks[1]), "{}: strong", made.name);
            assert_eq!(look.color(Token::Danger), hex(made.signs[2]), "{}: danger", made.name);
            assert_eq!(look.color(Token::BorderFocus), hex(made.lines[1]), "{}: focus", made.name);
            assert_eq!(look.color(Token::Bg), hex(made.paper), "{}: paper", made.name);
        }
        // the surfaces are whatever the terminal has behind it, not a colour of the look's
        for token in [Token::Surface, Token::Canvas, Token::SurfaceAlt, Token::Overlay, Token::MentionBg] {
            assert_eq!(Look::Creme.color(token), Color::Reset, "{token:?} is not the terminal's own");
        }
    }
}
