//! The markdown subset a chat client needs, parsed into styled lines.
//!
//! Discord's messages are markdown, and a client that prints the asterisks is a
//! client that looks broken. This is deliberately not a full parser: it covers what
//! people actually type in chat - bold, italic, underline, strikethrough, inline
//! code, fenced code, quotes, bullets and headings - and leaves anything else as the
//! words that were typed.
//!
//! Parsing is separate from drawing: this module knows what a line is, the ui knows
//! what colour it is, so a change of palette never touches the parser.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::theme::{Theme, Token};

/// what one run of text is
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    /// `**bold**`
    pub bold: bool,
    /// `*italic*` or `_italic_`
    pub italic: bool,
    /// `__underline__`
    pub underline: bool,
    /// `~~struck~~`
    pub strike: bool,
    /// `` `code` ``
    pub code: bool,
}

impl Flags {
    fn style(self, theme: &Theme) -> Style {
        let mut style = if self.code {
            theme.style(Token::Code)
        } else {
            theme.style(Token::Text)
        };
        if self.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if self.underline {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        if self.strike {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        style
    }
}

/// one piece of text with one set of flags
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// the words
    pub text: String,
    /// how they are drawn
    pub flags: Flags,
}

/// a line of a message, before it is wrapped
#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    /// a normal line of runs
    Text(Vec<Run>),
    /// a line inside a fenced code block, kept exactly as typed
    Code(String),
    /// a quote, which gets a bar down its left side
    Quote(Vec<Run>),
    /// a bullet
    Bullet(Vec<Run>),
    /// a heading, level 1 to 3
    Heading(Vec<Run>, u8),
}

/// split one line into runs, following the inline markers
pub fn inline(text: &str) -> Vec<Run> {
    let chars: Vec<char> = text.chars().collect();
    let mut runs: Vec<Run> = Vec::new();
    let mut current = String::new();
    let mut flags = Flags::default();
    let mut index = 0;

    fn flush(runs: &mut Vec<Run>, current: &mut String, flags: Flags) {
        if !current.is_empty() {
            runs.push(Run { text: std::mem::take(current), flags });
        }
    }

    while index < chars.len() {
        let rest: String = chars[index..].iter().collect();

        // (the marker, how long it is, which flag it flips, is that flag on)
        let marker: Option<(&str, usize, fn(&mut Flags), bool)> = if rest.starts_with("**") {
            Some(("**", 2, |f: &mut Flags| f.bold = !f.bold, flags.bold))
        } else if rest.starts_with("__") {
            Some(("__", 2, |f: &mut Flags| f.underline = !f.underline, flags.underline))
        } else if rest.starts_with("~~") {
            Some(("~~", 2, |f: &mut Flags| f.strike = !f.strike, flags.strike))
        } else if rest.starts_with('`') {
            Some(("`", 1, |f: &mut Flags| f.code = !f.code, flags.code))
        } else if rest.starts_with('*') {
            Some(("*", 1, |f: &mut Flags| f.italic = !f.italic, flags.italic))
        } else if rest.starts_with('_') {
            Some(("_", 1, |f: &mut Flags| f.italic = !f.italic, flags.italic))
        } else {
            None
        };

        match marker {
            Some((token, length, toggle, already_on)) => {
                // a marker closes what it opened; it only opens when something later
                // closes it, so "2 * 3" keeps its asterisk
                let closes = already_on;
                let opens = !already_on && chars[index + length..].iter().collect::<String>().contains(token);
                if closes || opens {
                    flush(&mut runs, &mut current, flags);
                    toggle(&mut flags);
                    index += length;
                } else {
                    current.push(chars[index]);
                    index += 1;
                }
            }
            None => {
                current.push(chars[index]);
                index += 1;
            }
        }
    }
    flush(&mut runs, &mut current, flags);
    if runs.is_empty() {
        runs.push(Run { text: String::new(), flags });
    }
    runs
}

/// break a message into blocks, one per line, with fenced code kept whole
fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push(Block::Code(line.to_owned()));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("> ") {
            out.push(Block::Quote(inline(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            out.push(Block::Bullet(inline(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            out.push(Block::Heading(inline(rest), 3));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            out.push(Block::Heading(inline(rest), 2));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            out.push(Block::Heading(inline(rest), 1));
        } else {
            out.push(Block::Text(inline(line)));
        }
    }
    if out.is_empty() {
        out.push(Block::Text(vec![Run { text: String::new(), flags: Flags::default() }]));
    }
    out
}

/// parse a message into lines that fit `width`, styled for `theme`
pub fn lines(text: &str, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    let width = width.max(4);
    let mut out: Vec<Line<'static>> = Vec::new();

    for block in blocks(text) {
        match block {
            Block::Code(code) => {
                // code is never reflowed: the spaces are the meaning
                out.push(Line::from(Span::styled(
                    format!("▎{}", crate::ui::fit(&code, width.saturating_sub(1))),
                    theme.style(Token::Code),
                )));
            }
            Block::Text(runs) => out.extend(wrap_runs(&runs, width, theme, "", "")),
            Block::Quote(runs) => out.extend(wrap_runs(&runs, width, theme, "▏", "▏")),
            Block::Bullet(runs) => out.extend(wrap_runs(&runs, width, theme, "• ", "  ")),
            Block::Heading(runs, level) => {
                let mut bold = runs.clone();
                for run in &mut bold {
                    run.flags.bold = true;
                }
                let prefix = if level == 1 { "" } else { "" };
                out.extend(wrap_runs(&bold, width, theme, prefix, prefix));
            }
        }
    }
    out
}

/// wrap runs to a width, keeping each run's style across the break
fn wrap_runs(runs: &[Run], width: usize, theme: &Theme, first: &str, rest: &str) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    let mut indent = first;

    for run in runs {
        for word in run.text.split_inclusive(' ') {
            let length = word.chars().count();
            if used > 0 && used + length > width {
                lines.push(Line::from(std::mem::take(&mut current)));
                used = 0;
                indent = rest;
            }
            if used == 0 && !indent.is_empty() {
                let prefix = indent.to_owned();
                used += prefix.chars().count();
                current.push(Span::styled(prefix, theme.style(Token::Faint)));
            }
            used += length;
            current.push(Span::styled(word.to_owned(), run.flags.style(theme)));
        }
    }
    if !current.is_empty() {
        lines.push(Line::from(current));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(first.to_owned(), theme.style(Token::Faint))));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::default()
    }

    fn text_of(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn bold_loses_its_asterisks_and_keeps_the_words() {
        let runs = inline("this is **loud** now");
        assert_eq!(
            runs,
            vec![
                Run { text: "this is ".into(), flags: Flags::default() },
                Run { text: "loud".into(), flags: Flags { bold: true, ..Flags::default() } },
                Run { text: " now".into(), flags: Flags::default() },
            ]
        );
    }

    #[test]
    fn a_lone_asterisk_stays_a_character() {
        let runs = inline("2 * 3 = 6");
        assert_eq!(text_of(&[Line::from(runs[0].text.clone())]), "2 * 3 = 6");
    }

    #[test]
    fn inline_code_keeps_its_spaces() {
        let runs = inline("run `cargo test` first");
        assert!(runs.iter().any(|run| run.flags.code && run.text == "cargo test"));
    }

    #[test]
    fn a_fenced_block_is_not_reflowed() {
        let message = "look:\n```\nfn main() {\n    let x = 1;\n}\n```\ndone";
        let out = lines(message, &theme(), 40);
        let text = text_of(&out);
        assert!(text.contains("fn main() {"), "the code line is missing:\n{text}");
        assert!(text.contains("    let x = 1;"), "the indentation was eaten:\n{text}");
        assert!(text.contains("look:"), "the line before the block is missing");
        assert!(text.contains("done"), "the line after the block is missing");
        assert!(!text.contains("```"), "the fence was printed");
    }

    #[test]
    fn a_quote_gets_a_bar_and_loses_its_arrow() {
        let out = lines("> something quoted", &theme(), 40);
        let text = text_of(&out);
        assert!(text.starts_with('▏'), "no quote bar: {text}");
        assert!(!text.contains('>'));
        assert!(text.contains("something quoted"));
    }

    #[test]
    fn a_bullet_gets_a_dot() {
        let text = text_of(&lines("- one\n- two", &theme(), 40));
        assert!(text.contains("• one"), "{text}");
        assert!(text.contains("• two"), "{text}");
    }

    #[test]
    fn wrapping_keeps_every_word() {
        let message = "the quick brown fox jumps over the lazy dog and keeps going";
        let out = lines(message, &theme(), 20);
        assert!(out.len() > 1, "it did not wrap");
        let joined = text_of(&out).replace('\n', " ");
        for word in message.split(' ') {
            assert!(joined.contains(word), "{word} was lost");
        }
        assert!(out.iter().all(|line| {
            line.spans.iter().map(|span| span.content.chars().count()).sum::<usize>() <= 20
        }));
    }

    #[test]
    fn an_empty_message_is_one_empty_line() {
        assert_eq!(lines("", &theme(), 20).len(), 1);
    }
}
