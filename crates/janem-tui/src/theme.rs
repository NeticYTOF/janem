//! Theme: a look, its colours by name, and a TOML file that names a look and may change
//! any colour of it.
//!
//! No look fills the window. The paper is a colour the terminal's own background is asked to
//! be (see `backdrop`), so whatever the terminal lets through still comes through it.
//!
//! Nothing in the interface picks a raw colour. A widget asks the theme for a
//! token by name, so a theme file can restyle the whole client without touching a
//! draw call, and a token that a theme forgets keeps its default instead of
//! rendering black on black.

use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;

use crate::looks::{GLAZES, INKS, Look, hex};

/// every colour the interface uses, by name
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// the paper: what the terminal's own background is asked to be, and what is written on
    /// the one row that is filled
    Bg,
    /// the lists either side of the conversation. the paper unless a file says otherwise
    Surface,
    /// everything else that is not a panel. the paper unless a file says otherwise
    Canvas,
    /// the open row while the keys are elsewhere. the paper unless a file says otherwise
    SurfaceAlt,
    /// popups and menus. the paper unless a file says otherwise
    Overlay,
    /// thin rules and the empty part of a bar
    Border,
    /// scroll thumbs and reaction chips
    BorderFocus,
    /// message bodies, list items
    Text,
    /// titles, and what is being typed
    TextStrong,
    /// timestamps, secondary text
    Muted,
    /// disabled and placeholder
    Faint,
    /// you: the row your keys are on, and mentions of you
    Accent,
    /// accent on dim surfaces
    AccentDim,
    /// online, connected
    Ok,
    /// idle, degraded
    Warn,
    /// errors, do not disturb
    Danger,
    /// links, bot tags
    Info,
    /// inline code and code blocks
    Code,
    /// behind a message that mentions you. the paper unless a file says otherwise
    MentionBg,
    /// unread markers
    Unread,
}

impl Token {
    /// the name a theme file uses for this token
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bg => "bg",
            Self::Surface => "surface",
            Self::Canvas => "canvas",
            Self::SurfaceAlt => "surface_alt",
            Self::Overlay => "overlay",
            Self::Border => "border",
            Self::BorderFocus => "border_focus",
            Self::Text => "text",
            Self::TextStrong => "text_strong",
            Self::Muted => "muted",
            Self::Faint => "faint",
            Self::Accent => "accent",
            Self::AccentDim => "accent_dim",
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Danger => "danger",
            Self::Info => "info",
            Self::Code => "code",
            Self::MentionBg => "mention_bg",
            Self::Unread => "unread",
        }
    }

    /// every token, so the loader can walk them
    pub const ALL: [Self; 20] = [
        Self::Bg,
        Self::Surface,
        Self::Canvas,
        Self::SurfaceAlt,
        Self::Overlay,
        Self::Border,
        Self::BorderFocus,
        Self::Text,
        Self::TextStrong,
        Self::Muted,
        Self::Faint,
        Self::Accent,
        Self::AccentDim,
        Self::Ok,
        Self::Warn,
        Self::Danger,
        Self::Info,
        Self::Code,
        Self::MentionBg,
        Self::Unread,
    ];
}

/// a resolved theme: the look it started from, a colour per token and the icon set
#[derive(Debug, Clone)]
pub struct Theme {
    look: Look,
    colors: [Color; Token::ALL.len()],
    /// the single colours somebody chose, kept so that changing the look does not lose them
    asked: Vec<(Token, Color)>,
    /// paint the paper into every cell rather than asking the terminal for it. it cannot be
    /// seen through, so it is only for a terminal that will not change its own background
    pub fill: bool,
    /// draw the scenery in dots, for a terminal that has no character for a small block
    pub coarse: bool,
    /// which glyph set to draw with
    pub icons: crate::icons::Icons,
}

impl Default for Theme {
    fn default() -> Self {
        Self::of(Look::default())
    }
}

impl Theme {
    /// a look as it ships
    pub fn of(look: Look) -> Self {
        let mut theme = Self {
            look,
            colors: [Color::Reset; Token::ALL.len()],
            asked: Vec::new(),
            fill: false,
            coarse: false,
            icons: crate::icons::Icons::nerd(),
        };
        theme.wear(look);
        theme
    }

    /// change the look, keeping the icons and every single colour somebody chose
    pub fn wear(&mut self, look: Look) {
        self.look = look;
        for token in Token::ALL {
            self.colors[token as usize] = look.color(token);
        }
        for (token, color) in &self.asked {
            self.colors[*token as usize] = *color;
        }
    }

    /// which look this is
    pub const fn look(&self) -> Look {
        self.look
    }

    /// what the words are read against: what the terminal's background was asked to be
    pub const fn paper(&self) -> Color {
        self.color(Token::Bg)
    }

    /// what is behind the words on a plane. the paper stands in for a plane that is not
    /// filled, because the terminal's own background has no numbers to work with
    pub fn ground(&self, plane: Token) -> Color {
        match self.color(plane) {
            Color::Reset => self.paper(),
            color => color,
        }
    }

    /// a pigment any distance round the ring of them, blended into the next one along
    pub fn pigment(&self, at: f32) -> Color {
        let ring = &self.look.recipe().pigments;
        let at = at.rem_euclid(1.0) * ring.len() as f32;
        let one = at as usize % ring.len();
        crate::paint::mix(hex(ring[one]), hex(ring[(one + 1) % ring.len()]), at.fract())
    }

    /// the colour somebody gets when their server has not given them one
    pub fn hue(&self, at: u64) -> Color {
        let hues = if self.look.recipe().light { &INKS } else { &GLAZES };
        hex(hues[(at % hues.len() as u64) as usize])
    }

    /// the colour for a token
    pub const fn color(&self, token: Token) -> Color {
        self.colors[token as usize]
    }

    /// a plain style on a token
    pub fn style(&self, token: Token) -> Style {
        Style::default().fg(self.color(token))
    }

    /// text on a background token
    pub fn on(&self, foreground: Token, background: Token) -> Style {
        Style::default()
            .fg(self.color(foreground))
            .bg(self.color(background))
    }

    /// bold text in a token's colour
    pub fn bold(&self, token: Token) -> Style {
        Style::default()
            .fg(self.color(token))
            .add_modifier(Modifier::BOLD)
    }

    /// change one colour, which is what the settings screen does
    pub fn set(&mut self, token: Token, color: Color) {
        self.colors[token as usize] = color;
        self.asked.retain(|(known, _)| *known != token);
        if color != self.look.color(token) {
            self.asked.push((token, color));
        }
    }

    /// read a theme file. a missing file is the default theme; a bad colour is a
    /// warning and that one token keeps its default.
    pub fn load(path: &std::path::Path) -> (Self, Vec<String>) {
        let mut theme = Self::default();
        let mut warnings = Vec::new();
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => return (theme, warnings),
        };
        let file: ThemeFile = match toml::from_str(&text) {
            Ok(file) => file,
            Err(err) => {
                warnings.push(format!("theme {}: {err}", path.display()));
                return (theme, warnings);
            }
        };
        if let Some(name) = &file.look {
            match Look::named(name) {
                Some(look) => theme.wear(look),
                None => {
                    let known = Look::ALL.map(Look::name).join(", ");
                    warnings.push(format!("theme: no look called {name:?}, there are {known}"));
                }
            }
        }
        theme.fill = file.fill;
        for (name, value) in file.color.iter() {
            let token = Token::ALL
                .iter()
                .copied()
                .find(|token| token.name() == name.as_str());
            match token {
                Some(token) => match parse_color(value) {
                    Some(color) => theme.set(token, color),
                    None => warnings.push(format!("theme: {name} = {value:?} is not a colour")),
                },
                None => warnings.push(format!("theme: unknown token {name:?}")),
            }
        }
        if let Some(set) = file.icons {
            theme.icons = match set.as_str() {
                "unicode" => crate::icons::Icons::unicode(),
                "nerd" => crate::icons::Icons::nerd(),
                other => {
                    warnings.push(format!("theme: unknown icon set {other:?}"));
                    theme.icons
                }
            };
        }
        (theme, warnings)
    }
}

#[derive(Debug, Deserialize, Default)]
struct ThemeFile {
    #[serde(default)]
    look: Option<String>,
    #[serde(default)]
    fill: bool,
    #[serde(default)]
    color: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    icons: Option<String>,
}

/// a colour written the way the theme file writes it
pub fn colour_text(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Black => "black".to_owned(),
        Color::Red => "red".to_owned(),
        Color::Green => "green".to_owned(),
        Color::Yellow => "yellow".to_owned(),
        Color::Blue => "blue".to_owned(),
        Color::Magenta => "magenta".to_owned(),
        Color::Cyan => "cyan".to_owned(),
        Color::Gray => "gray".to_owned(),
        Color::DarkGray => "darkgray".to_owned(),
        Color::LightRed => "lightred".to_owned(),
        Color::LightGreen => "lightgreen".to_owned(),
        Color::LightYellow => "lightyellow".to_owned(),
        Color::LightBlue => "lightblue".to_owned(),
        Color::LightMagenta => "lightmagenta".to_owned(),
        Color::LightCyan => "lightcyan".to_owned(),
        Color::White => "white".to_owned(),
        Color::Reset => "terminal_default".to_owned(),
        other => format!("{other:?}").to_lowercase(),
    }
}

/// the colours the settings screen offers: the sixteen the terminal names itself, then
/// every colour this look ships with, so a token can always be put back the way it was
pub fn palette(look: Look) -> Vec<String> {
    let mut out: Vec<String> = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "gray", "darkgray",
        "lightred", "lightgreen", "lightyellow", "lightblue", "lightmagenta", "lightcyan",
        "white",
    ]
    .iter()
    .map(|name| (*name).to_owned())
    .collect();
    for token in Token::ALL {
        let text = colour_text(look.color(token));
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// where the theme file lives, next to the config, so a change made in settings has a
/// file to go to
pub fn default_path() -> Option<std::path::PathBuf> {
    janem_discord::Config::default_path()
        .and_then(|config| config.parent().map(std::path::Path::to_path_buf))
        .map(|dir| dir.join("theme.toml"))
}

/// parse `#rrggbb`, `rrggbb` or one of the sixteen ansi names
pub fn parse_color(value: &str) -> Option<Color> {
    let value = value.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if hex.len() == 6
        && hex.chars().all(|c| c.is_ascii_hexdigit())
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Color::Rgb(r, g, b));
    }
    // the picker writes the names without the underscore and people write them with it
    Some(match value.to_ascii_lowercase().replace('_', "").as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "darkgray" | "darkgrey" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "white" => Color::White,
        "reset" | "terminaldefault" => Color::Reset,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::contrast;

    #[test]
    fn every_word_can_be_read_on_the_paper_of_every_look() {
        let mut wrong = Vec::new();
        for look in Look::ALL {
            let theme = Theme::of(look);
            let mut least = |what: String, color: Color, least: f32| {
                let ratio = contrast(color, theme.paper());
                if ratio < least {
                    wrong.push(format!("{} {what} is {ratio:.2}, wants {least}", look.name()));
                }
            };
            for token in Token::ALL {
                let wanted = match token {
                    Token::Text | Token::TextStrong | Token::Unread => 9.0,
                    Token::Border => 1.3,
                    Token::BorderFocus | Token::AccentDim => 2.0,
                    Token::Bg | Token::Surface | Token::Canvas => continue,
                    Token::SurfaceAlt | Token::Overlay | Token::MentionBg => continue,
                    _ => 4.5,
                };
                least(token.name().to_owned(), theme.color(token), wanted);
            }
            for at in 0..8 {
                least(format!("hue {at}"), theme.hue(at), 4.5);
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn no_look_fills_the_window_so_all_of_them_can_be_seen_through() {
        for look in Look::ALL {
            let theme = Theme::of(look);
            for plane in [Token::Surface, Token::Canvas, Token::SurfaceAlt, Token::Overlay, Token::MentionBg] {
                assert_eq!(theme.color(plane), Color::Reset, "{} {}", look.name(), plane.name());
            }
            assert!(!theme.fill);
        }
    }

    #[test]
    fn every_look_is_a_place_of_its_own() {
        for look in Look::ALL {
            assert_eq!(Look::named(look.name()), Some(look));
            for other in Look::ALL.into_iter().filter(|other| *other != look) {
                assert_ne!(other.recipe().scene, look.recipe().scene);
                assert_ne!(other.recipe().paper, look.recipe().paper);
                assert_ne!(other.recipe().mark, look.recipe().mark);
            }
        }
        assert_eq!(Look::named(" Marble "), Some(Look::Marble));
        assert_eq!(Look::named("nowhere"), None);
    }

    #[test]
    fn a_colour_reads_back_the_way_it_was_written() {
        for look in Look::ALL {
            // everything the picker offers can be picked, and every default can be put back
            for text in palette(look) {
                assert!(parse_color(&text).is_some(), "{text} is offered and cannot be read");
            }
            for token in Token::ALL {
                let text = colour_text(look.color(token));
                assert_eq!(parse_color(&text), Some(look.color(token)), "{text}");
                assert!(palette(look).contains(&text), "{text} is missing from the palette");
            }
        }
        assert_eq!(colour_text(Color::Rgb(0x0b, 0x0c, 0x0e)), "#0b0c0e");
        assert_eq!(colour_text(Color::Red), "red");
    }

    #[test]
    fn a_colour_somebody_chose_survives_a_change_of_look() {
        let mut theme = Theme::default();
        let before = theme.color(Token::Text);
        theme.set(Token::Accent, Color::Rgb(1, 2, 3));
        assert_eq!(theme.color(Token::Text), before);
        theme.wear(Look::Tide);
        assert_eq!(theme.color(Token::Accent), Color::Rgb(1, 2, 3));
        assert_eq!(theme.color(Token::Text), Look::Tide.color(Token::Text));
    }

    #[test]
    fn hex_and_named_colours_both_parse() {
        assert_eq!(parse_color("#ff0000"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(parse_color("00ff00"), Some(Color::Rgb(0, 255, 0)));
        assert_eq!(parse_color("light_cyan"), Some(Color::LightCyan));
        assert_eq!(parse_color("notacolour"), None);
    }

    #[test]
    fn a_file_names_a_look_and_may_change_one_colour_of_it() {
        let path = std::env::temp_dir().join(format!("janem-look-{}.toml", std::process::id()));
        std::fs::write(&path, "look = \"koi\"\n[color]\naccent = \"#00ff00\"\n").unwrap();
        let (theme, warnings) = Theme::load(&path);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(theme.look(), Look::Koi);
        assert_eq!(theme.color(Token::Accent), Color::Rgb(0, 255, 0));
        assert_eq!(theme.paper(), Look::Koi.color(Token::Bg));

        std::fs::write(&path, "look = \"nowhere\"\n").unwrap();
        let (theme, warnings) = Theme::load(&path);
        assert_eq!(theme.look(), Look::default());
        assert!(warnings[0].contains("creme, marble"), "{warnings:?}");
        let _ = std::fs::remove_file(&path);
    }
}
