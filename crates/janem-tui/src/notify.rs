//! Desktop notifications: the one thing a client inside a terminal cannot draw.
//!
//! A terminal has two ways to ask the window manager for a popup and one that always
//! works. OSC 9 carries one line of text, and iterm2, kitty, wezterm,
//! ghostty and foot all understand it. OSC 777 carries a title and a body, which
//! rxvt-unicode, foot and new versions of windows terminal understand. The bell works everywhere and says nothing but
//! "look here", so it is the fallback rather than the default.
//!
//! The sequence is written between frames, never inside one, so a popup can never
//! tear the interface.

use std::io::Write;

/// one line to the desktop
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// who and where, on the popup's title line
    pub title: String,
    /// what was said, on one line
    pub body: String,
}

/// how this terminal wants to be asked
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `ESC ] 9 ; text BEL`, one line of text
    Osc9,
    /// `ESC ] 777 ; notify ; title ; body BEL`
    Osc777,
    /// windows terminal: OSC 9 is something else there, OSC 777 is new and has to be let in by
    /// its settings, and the bell is heard by all of them
    Windows,
    /// the bell: every terminal understands it, and none of them can say who it was
    Bell,
}

/// how the terminal janem is running in wants to be asked
pub fn method() -> Method {
    method_for(
        std::env::var("TERM").ok().as_deref(),
        std::env::var("TERM_PROGRAM").ok().as_deref(),
        std::env::var_os("WT_SESSION").is_some(),
    )
}

/// the same, from values rather than the environment, so it can be tested
pub fn method_for(term: Option<&str>, program: Option<&str>, windows_terminal: bool) -> Method {
    if windows_terminal {
        return Method::Windows;
    }
    let program = program.unwrap_or_default().to_ascii_lowercase();
    if matches!(program.as_str(), "iterm.app" | "wezterm" | "vscode" | "ghostty") {
        return Method::Osc9;
    }
    let term = term.unwrap_or_default().to_ascii_lowercase();
    if term.contains("rxvt") {
        return Method::Osc777;
    }
    if term.contains("kitty") || term.contains("foot") || term.contains("wezterm") {
        return Method::Osc9;
    }
    Method::Bell
}

/// one line of plain text: no control characters, no newlines, and short enough to read
///
/// a message is someone else's text and can hold anything, including the escape that
/// would end the sequence early, so everything a terminal treats as a control goes
fn one_line(text: &str) -> String {
    // a popup is a sentence on a desktop, not a document: the markers are stripped
    // here for the same reason the tiles strip them, because a popup that says
    // `**shipped**` looks like a bug rather than a message
    let plain = crate::markdown::plain(text);
    let cleaned: String = plain
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let squeezed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if squeezed.chars().count() > 160 {
        let cut: String = squeezed.chars().take(157).collect();
        format!("{cut}...")
    } else {
        squeezed
    }
}

/// the bytes that ask for one popup
///
/// inside tmux the sequence has to be wrapped in a passthrough, and every escape in it
/// doubled, or tmux eats it and nothing appears
pub fn sequence(note: &Note, method: Method, tmux: bool) -> String {
    // a name with one of these in it would end the title early, or be read as a command
    let title = one_line(&note.title).replace(';', ",");
    let body = one_line(&note.body);
    let inner = match method {
        Method::Osc9 => match (title.is_empty(), body.is_empty()) {
            (true, _) => format!("\x1b]9;{body}\x07"),
            (false, true) => format!("\x1b]9;{title}\x07"),
            (false, false) => format!("\x1b]9;{title}: {body}\x07"),
        },
        Method::Osc777 | Method::Windows => format!("\x1b]777;notify;{title};{body}\x07"),
        Method::Bell => "\x07".to_owned(),
    };
    let mut out = if tmux {
        format!("\x1bPtmux;{}\x1b\\", inner.replace('\x1b', "\x1b\x1b"))
    } else {
        inner
    };
    if method == Method::Windows {
        out.push('\x07');
    }
    out
}

/// whether janem is inside tmux, where every sequence needs the passthrough
pub fn inside_tmux() -> bool {
    std::env::var_os("TMUX").is_some()
}

/// the terminal window's own title
///
/// a terminal with a dozen tabs in it is a row of identical labels unless the program
/// in each one says where it is, and janem knows where it is. the title is the one
/// thing about a terminal window that is visible while you are looking at another one
pub fn set_title(text: &str) {
    let said = title_sequence(text, inside_tmux());
    let mut out = std::io::stdout();
    let _ = out.write_all(said.as_bytes());
    let _ = out.flush();
}

/// the bytes that set a terminal's title, wrapped for tmux when it needs to be
fn title_sequence(text: &str, tmux: bool) -> String {
    let cleaned: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let inner = format!("\x1b]2;{cleaned}\x07");
    if tmux {
        format!("\x1bPtmux;{}\x1b\\", inner.replace('\x1b', "\x1b\x1b"))
    } else {
        inner
    }
}

/// ask the desktop for a popup per note, between frames
pub fn send(notes: &[Note]) {
    if notes.is_empty() {
        return;
    }
    let method = method();
    let tmux = inside_tmux();
    let mut out = std::io::stdout();
    for note in notes {
        let _ = out.write_all(sequence(note, method, tmux).as_bytes());
    }
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str) -> Note {
        Note { title: title.to_owned(), body: body.to_owned() }
    }

    #[test]
    fn the_window_title_says_where_this_window_is() {
        // the sequence is the terminal's own: OSC 2, the words, then BEL
        assert_eq!(
            title_sequence("janem - #general", false),
            "\x1b]2;janem - #general\x07"
        );
        // a control character in a channel name cannot break out of the sequence
        assert_eq!(
            title_sequence("janem - #gene\u{7}ral", false),
            "\x1b]2;janem - #gene ral\x07"
        );
        // inside tmux it has to be wrapped, or tmux eats it
        let said = title_sequence("janem", true);
        assert!(said.starts_with("\x1bPtmux;"), "{said:?}");
        assert!(said.ends_with("\x1b\\"), "{said:?}");
    }

    #[test]
    fn a_popup_says_the_words_without_the_markers() {
        let note = note("**aarav** in #general", "shipped `v2` at **9pm**");
        let said = sequence(&note, Method::Osc777, false);
        assert!(!said.contains('*'), "the markers reached the popup: {said:?}");
        assert!(!said.contains('`'), "a code marker reached the popup: {said:?}");
        assert!(said.contains("shipped v2 at 9pm"), "{said:?}");
    }

    #[test]
    fn the_terminal_decides_how_to_be_asked() {
        assert_eq!(method_for(Some("xterm-256color"), None, false), Method::Bell);
        assert_eq!(method_for(Some("xterm-256color"), Some("iTerm.app"), false), Method::Osc9);
        assert_eq!(method_for(Some("xterm-kitty"), None, false), Method::Osc9);
        assert_eq!(method_for(Some("rxvt-unicode-256color"), None, false), Method::Osc777);
        assert_eq!(method_for(None, None, false), Method::Bell);
    }

    #[test]
    fn windows_terminal_is_asked_in_a_way_it_hears() {
        let method = method_for(Some("xterm-256color"), None, true);
        let said = sequence(&note("aarav in #general", "hi"), method, false);
        assert!(said.contains("\x1b]777;notify;aarav in #general;hi"), "{said:?}");
        assert!(said.ends_with("\x07\x07"), "older ones only know the bell: {said:?}");
        assert!(!said.contains("\x1b]9;"), "that is progress and folders there");
        let inside = sequence(&note("a", "b"), method, true);
        assert!(inside.ends_with("\x1b\\\x07"), "tmux hears a bell by itself: {inside:?}");
    }

    #[test]
    fn a_name_cannot_split_the_popup_or_be_a_command() {
        let said = sequence(&note("9;C:/ in #a;b", "one; two"), Method::Osc777, false);
        assert_eq!(said, "\x1b]777;notify;9,C:/ in #a,b;one; two\x07");
        assert!(sequence(&note("4;3", "x"), Method::Osc9, false).starts_with("\x1b]9;4,3"));
    }

    #[test]
    fn a_message_cannot_end_the_sequence_early() {
        let note = note("aarav in #general", "hi\u{7}there\nsecond line");
        let sequence = sequence(&note, Method::Osc9, false);
        assert_eq!(sequence.matches('\u{7}').count(), 1, "only the sequence's own bell");
        assert!(!sequence.contains('\n'), "one line, always");
        assert!(sequence.ends_with('\u{7}'));
    }

    #[test]
    fn a_long_message_is_cut_rather_than_swallowed_by_the_terminal() {
        let note = note("t", &"word ".repeat(100));
        let sequence = sequence(&note, Method::Osc777, false);
        assert!(sequence.contains("..."));
        assert!(sequence.len() < 300);
    }

    #[test]
    fn inside_tmux_every_escape_is_doubled() {
        let plain = sequence(&note("a", "b"), Method::Osc9, false);
        let wrapped = sequence(&note("a", "b"), Method::Osc9, true);
        assert!(wrapped.starts_with("\x1bPtmux;\x1b"));
        assert!(wrapped.ends_with("\x1b\\"));
        assert_eq!(wrapped.matches("\x1b\x1b").count(), plain.matches('\x1b').count());
    }

    #[test]
    fn the_bell_is_the_fallback_and_says_nothing() {
        assert_eq!(sequence(&note("a", "b"), Method::Bell, false), "\x07");
    }
}
