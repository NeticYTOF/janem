//! The paper: the colour behind everything, asked of the terminal rather than painted.
//!
//! A cell with a background of its own is solid in every terminal there is, whatever the
//! window's opacity. The terminal's own background is the one thing that can be seen through,
//! so a look changes that instead (OSC 11) and leaves the cells alone. It is this tab's
//! background and nobody else's, and it is given back when janem leaves.

use std::io::Write;

use ratatui::style::Color;

use crate::theme::{Theme, Token};

/// ask for this theme's ink, paper and cursor
pub fn wear(theme: &Theme) -> String {
    let ask = |what: u8, color: Color| match color {
        Color::Rgb(r, g, b) => format!("\x1b]{what};rgb:{r:02x}/{g:02x}/{b:02x}\x1b\\"),
        _ => String::new(),
    };
    [ask(10, theme.color(Token::Text)), ask(11, theme.paper()), ask(12, theme.color(Token::Accent))].concat()
}

/// ask for whatever the terminal had before
pub const GIVE_BACK: &str = "\x1b]110\x1b\\\x1b]111\x1b\\\x1b]112\x1b\\";

/// whether the terminal is one known not to change its background when it is asked. there
/// the paper is painted, because dark ink on somebody's black window cannot be read
pub fn deaf(program: Option<&str>, term: Option<&str>) -> bool {
    program == Some("Apple_Terminal") || matches!(term, Some("linux" | "dumb"))
}

/// the same, for the terminal janem is in
pub fn deaf_here() -> bool {
    deaf(std::env::var("TERM_PROGRAM").ok().as_deref(), std::env::var("TERM").ok().as_deref())
}

/// write one of the above to the terminal
pub fn send(said: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(said.as_bytes());
    let _ = out.flush();
}

/// a profile for Windows Terminal, which only lets a window be seen through when a profile
/// says so: a program cannot ask for that itself. it is a file of janem's own that adds one
/// entry to the menu of new tabs, and changes no other profile
pub fn profile(program: &str) -> String {
    let profile = serde_json::json!({
        "profiles": [{
            "name": "janem",
            "commandline": format!("\"{program}\""),
            "startingDirectory": "%USERPROFILE%",
            "tabTitle": "janem",
            "opacity": 78,
            "useAcrylic": true,
            "padding": "14, 10, 14, 10",
            "scrollbarState": "hidden"
        }]
    });
    serde_json::to_string_pretty(&profile).unwrap_or_default()
}

/// where that file goes, for this person only
pub fn profile_path() -> Option<std::path::PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let folder = ["Microsoft", "Windows Terminal", "Fragments", "janem", "janem.json"];
    Some(folder.iter().fold(std::path::PathBuf::from(local), |path, part| path.join(part)))
}

/// whether a terminal has the octant characters the scenery is drawn in. they are new, and
/// one that does not know them shows an empty box for each
pub fn fine(windows_terminal: bool, program: &str, term: &str) -> bool {
    windows_terminal
        || matches!(program, "WezTerm" | "ghostty")
        || term.contains("kitty")
        || term.contains("ghostty")
}

/// the same, asked of where this is running
pub fn fine_here() -> bool {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    fine(!var("WT_SESSION").is_empty(), &var("TERM_PROGRAM"), &var("TERM"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::Look;

    #[test]
    fn a_look_asks_for_its_paper_and_nothing_is_left_changed_after() {
        let asked = wear(&Theme::of(Look::Marble));
        assert!(asked.contains("\x1b]11;rgb:fb/fa/f6\x1b\\"), "{asked:?}");
        for (what, back) in [("10", "110"), ("11", "111"), ("12", "112")] {
            assert!(asked.contains(&format!("\x1b]{what};")));
            assert!(GIVE_BACK.contains(&format!("\x1b]{back}\x1b\\")), "{what} is not given back");
        }
    }

    #[test]
    fn a_paper_with_no_numbers_is_not_asked_for() {
        let mut theme = Theme::default();
        theme.set(Token::Bg, Color::Reset);
        assert!(!wear(&theme).contains("\x1b]11;"));
    }

    #[test]
    fn the_profile_is_janems_own_and_names_the_program() {
        let said = profile("C:\\some where\\janem.exe");
        let read: serde_json::Value = serde_json::from_str(&said).unwrap();
        assert_eq!(read["profiles"][0]["commandline"], "\"C:\\some where\\janem.exe\"");
        // one profile and nothing else, so it cannot reach the defaults or anybody's own
        assert_eq!(read.as_object().unwrap().len(), 1);
        assert_eq!(read["profiles"].as_array().unwrap().len(), 1);
        assert!(read["profiles"][0].get("updates").is_none());
    }

    #[test]
    fn a_terminal_that_does_not_listen_is_known() {
        assert!(deaf(Some("Apple_Terminal"), None));
        assert!(deaf(None, Some("linux")));
        assert!(!deaf(None, None));
        assert!(!deaf(Some("ghostty"), Some("xterm-256color")));
    }
}
