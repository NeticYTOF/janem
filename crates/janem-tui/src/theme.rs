//! Theme: named tokens, defaults for every one, and a TOML file that may set any
//! subset of them.
//!
//! Nothing in the interface picks a raw colour. A widget asks the theme for a
//! token by name, so a theme file can restyle the whole client without touching a
//! draw call, and a token that a theme forgets keeps its default instead of
//! rendering black on black.

use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;

/// every colour the interface uses, by name
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// app background
    Bg,
    /// panes
    Surface,
    /// selected rows, composer
    SurfaceAlt,
    /// popups and menus
    Overlay,
    /// unfocused borders
    Border,
    /// the focused pane's border
    BorderFocus,
    /// message bodies, list items
    Text,
    /// author names, titles
    TextStrong,
    /// timestamps, secondary text
    Muted,
    /// disabled and placeholder
    Faint,
    /// selection marker, mentions of you, focus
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
    /// a message that mentions you
    MentionBg,
    /// unread markers
    Unread,
}

impl Token {
    /// the default palette
    pub const fn default_color(self) -> Color {
        match self {
            Self::Bg => Color::Rgb(0x0b, 0x0c, 0x0e),
            Self::Surface => Color::Rgb(0x12, 0x14, 0x17),
            Self::SurfaceAlt => Color::Rgb(0x17, 0x1a, 0x1f),
            Self::Overlay => Color::Rgb(0x1b, 0x1f, 0x25),
            Self::Border => Color::Rgb(0x23, 0x27, 0x2e),
            Self::BorderFocus => Color::Rgb(0x3a, 0x40, 0x49),
            Self::Text => Color::Rgb(0xd7, 0xdb, 0xe0),
            Self::TextStrong => Color::Rgb(0xf2, 0xf4, 0xf6),
            Self::Muted => Color::Rgb(0x8a, 0x91, 0x99),
            Self::Faint => Color::Rgb(0x5c, 0x63, 0x6b),
            Self::Accent => Color::Rgb(0xe3, 0xa4, 0x4b),
            Self::AccentDim => Color::Rgb(0xa8, 0x76, 0x2f),
            Self::Ok => Color::Rgb(0x6f, 0xbf, 0x73),
            Self::Warn => Color::Rgb(0xe3, 0xa4, 0x4b),
            Self::Danger => Color::Rgb(0xd9, 0x61, 0x5b),
            Self::Info => Color::Rgb(0x6f, 0xa8, 0xd9),
            Self::Code => Color::Rgb(0xd8, 0xb4, 0x8a),
            Self::MentionBg => Color::Rgb(0x2a, 0x21, 0x17),
            Self::Unread => Color::Rgb(0xf2, 0xf4, 0xf6),
        }
    }

    /// the name a theme file uses for this token
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bg => "bg",
            Self::Surface => "surface",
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
    pub const ALL: [Self; 19] = [
        Self::Bg,
        Self::Surface,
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

/// a resolved theme: a colour per token plus the icon set name
#[derive(Debug, Clone)]
pub struct Theme {
    colors: [Color; Token::ALL.len()],
    /// which glyph set to draw with
    pub icons: crate::icons::Icons,
}

impl Default for Theme {
    fn default() -> Self {
        let mut colors = [Color::Reset; Token::ALL.len()];
        for (index, token) in Token::ALL.iter().enumerate() {
            colors[index] = token.default_color();
        }
        Self { colors, icons: crate::icons::Icons::nerd() }
    }
}

impl Theme {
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

    /// the dim modifier, for timestamps and secondary text
    pub fn dim(&self, token: Token) -> Style {
        Style::default()
            .fg(self.color(token))
            .add_modifier(Modifier::DIM)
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
        for (name, value) in file.color.iter() {
            let token = Token::ALL
                .iter()
                .copied()
                .find(|token| token.name() == name.as_str());
            match token {
                Some(token) => match parse_color(value) {
                    Some(color) => theme.colors[token as usize] = color,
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
        other => format!("{other:?}").to_lowercase(),
    }
}

/// the colours the settings screen offers: the sixteen the terminal names itself, then
/// every colour this theme ships with, so a token can always be put back the way it was
pub fn palette() -> Vec<String> {
    let mut out: Vec<String> = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "gray", "darkgray",
        "lightred", "lightgreen", "lightyellow", "lightblue", "lightmagenta", "lightcyan",
        "white",
    ]
    .iter()
    .map(|name| (*name).to_owned())
    .collect();
    for token in Token::ALL {
        let text = colour_text(token.default_color());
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
    Some(match value {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "dark_gray" | "dark_grey" => Color::DarkGray,
        "light_red" => Color::LightRed,
        "light_green" => Color::LightGreen,
        "light_yellow" => Color::LightYellow,
        "light_blue" => Color::LightBlue,
        "light_magenta" => Color::LightMagenta,
        "light_cyan" => Color::LightCyan,
        "white" => Color::White,
        "reset" | "terminal_default" => Color::Reset,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_spec_palette() {
        let theme = Theme::default();
        assert_eq!(theme.color(Token::Bg), Color::Rgb(0x0b, 0x0c, 0x0e));
        assert_eq!(theme.color(Token::Accent), Color::Rgb(0xe3, 0xa4, 0x4b));
    }

    #[test]
    fn a_colour_reads_back_the_way_it_was_written() {
        for token in Token::ALL {
            let text = colour_text(token.default_color());
            assert_eq!(
                parse_color(&text),
                Some(token.default_color()),
                "{text} should read back as the colour it came from"
            );
            // and every default is offered in the palette, so it can be put back
            assert!(palette().contains(&text), "{text} is missing from the palette");
        }
        assert_eq!(colour_text(Color::Rgb(0x0b, 0x0c, 0x0e)), "#0b0c0e");
        assert_eq!(colour_text(Color::Red), "red");
    }

    #[test]
    fn setting_a_colour_changes_only_that_one() {
        let mut theme = Theme::default();
        let before = theme.color(Token::Text);
        theme.set(Token::Accent, Color::Rgb(1, 2, 3));
        assert_eq!(theme.color(Token::Accent), Color::Rgb(1, 2, 3));
        assert_eq!(theme.color(Token::Text), before);
    }

    #[test]
    fn hex_and_named_colours_both_parse() {
        assert_eq!(parse_color("#ff0000"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(parse_color("00ff00"), Some(Color::Rgb(0, 255, 0)));
        assert_eq!(parse_color("light_cyan"), Some(Color::LightCyan));
        assert_eq!(parse_color("notacolour"), None);
    }

    #[test]
    fn a_partial_theme_keeps_the_rest() {
        let dir = std::env::temp_dir().join("janem-theme-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("theme.toml");
        std::fs::write(&path, "[color]\naccent = \"#00ff00\"\n").unwrap();
        let (theme, warnings) = Theme::load(&path);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(theme.color(Token::Accent), Color::Rgb(0, 255, 0));
        assert_eq!(theme.color(Token::Bg), Token::Bg.default_color());
    }
}
