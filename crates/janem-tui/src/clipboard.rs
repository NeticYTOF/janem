//! the system clipboard, through the terminal
//!
//! a terminal program has no clipboard of its own, but almost every terminal that
//! matters understands one escape sequence that asks the terminal to put text on the
//! clipboard for it: osc 52. the text is base64 because the sequence is a stream of
//! bytes and a message can contain anything at all, newlines and escapes included.
//!
//! this is written to stdout rather than to the screen, and it is written before the
//! next frame is drawn, so the terminal sees it as a request rather than as text.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// the escape sequence that asks the terminal to copy this text
///
/// kept separate from the writing so it can be looked at in a test: the sequence is the
/// only part of this that can be wrong in a way nobody sees
pub fn sequence(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{1b}\\", STANDARD.encode(text.as_bytes()))
}

/// put text on the clipboard, and say whether the terminal was told
///
/// a terminal that does not understand osc 52 ignores it, which is the same as the
/// clipboard not changing: nothing here can tell the difference, so the caller says what
/// it did rather than claiming the text is somewhere it might not be
pub fn copy(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout();
    out.write_all(sequence(text).as_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sequence_asks_for_the_clipboard_and_carries_the_text_in_base64() {
        let made = sequence("hello");
        assert!(made.starts_with("\u{1b}]52;c;"), "{made:?}");
        assert!(made.ends_with("\u{1b}\\"), "{made:?}");
        assert!(made.contains("aGVsbG8="), "hello in base64: {made:?}");
    }

    #[test]
    fn a_message_with_newlines_and_escapes_still_travels() {
        let made = sequence("two\nlines and an \u{1b} escape");
        // the text itself is never in the sequence, so nothing in it can end the
        // sequence early
        assert!(!made.contains('\n'), "{made:?}");
        let carried = made
            .trim_start_matches("\u{1b}]52;c;")
            .trim_end_matches("\u{1b}\\");
        let decoded = STANDARD.decode(carried).expect("base64");
        assert_eq!(String::from_utf8(decoded).expect("utf8"), "two\nlines and an \u{1b} escape");
    }
}
