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
    /// a url, which is underlined and coloured as a link
    pub link: bool,
}

impl Flags {
    fn style(self, theme: &Theme) -> Style {
        let mut style = if self.code {
            theme.style(Token::Code)
        } else if self.link {
            theme.style(Token::Info)
        } else {
            theme.style(Token::Text)
        };
        if self.link {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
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
    Code(String, String),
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
        // two characters decide it. collecting the rest of the line for every character
        // of it made a long message cost its length squared, on every frame
        let rest: String = chars[index..].iter().take(2).collect();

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
    split_links(runs)
}

/// pull urls out of the runs so they can be drawn as links
fn split_links(runs: Vec<Run>) -> Vec<Run> {
    let mut out = Vec::new();
    for run in runs {
        if run.flags.code || run.flags.link {
            out.push(run);
            continue;
        }
        let mut rest = run.text.as_str();
        while let Some(start) = find_url(rest) {
            if start > 0 {
                out.push(Run { text: rest[..start].to_owned(), flags: run.flags });
            }
            let tail = &rest[start..];
            let end = url_end(tail);
            out.push(Run { text: tail[..end].to_owned(), flags: Flags { link: true, ..run.flags } });
            rest = &tail[end..];
        }
        if !rest.is_empty() {
            out.push(Run { text: rest.to_owned(), flags: run.flags });
        }
    }
    out
}

/// where the first url in a string starts
fn find_url(text: &str) -> Option<usize> {
    for prefix in ["https://", "http://"] {
        if let Some(index) = text.find(prefix) {
            return Some(index);
        }
    }
    None
}

/// how far a url runs, stopping at whitespace and dropping trailing punctuation
fn url_end(text: &str) -> usize {
    let mut end = text
        .find(|ch: char| ch.is_whitespace())
        .unwrap_or(text.len());
    while end > 0 {
        let last = text[..end].chars().next_back().unwrap_or(' ');
        if matches!(last, '.' | ',' | ')' | ']' | ';' | ':' | '!' | '?') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    end.max(1)
}

/// a message as plain words on one line: what a tile needs
///
/// the markers are the reader's business in the conversation, where they are drawn as
/// what they mean. a tile is too small to draw them, and a tile that says `**bold**`
/// is a tile that looks like a bug
pub fn plain(text: &str) -> String {
    let text = &spoken(text, &[], |name, _| format!(":{name}:"));
    // a link becomes its label first: the label is what the writer meant, and the url
    // in the middle of a sentence is not
    let text = labels_only(text);
    let mut words: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        // a fence is punctuation around code, and the code itself is worth keeping
        if trimmed.starts_with("```") {
            continue;
        }
        let trimmed = trimmed.trim_start_matches('#').trim_start_matches('>').trim();
        let trimmed = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .unwrap_or(trimmed);
        if trimmed.is_empty() {
            continue;
        }
        let joined: String = inline(trimmed).into_iter().map(|run| run.text).collect();
        if !joined.trim().is_empty() {
            words.push(joined);
        }
    }
    words.join(" ")
}

/// a message with words where discord writes codes: the names of the people, the roles and the
/// channels in it, and whatever `emoji` puts for an emoji somebody made, given its name and id
pub fn spoken(text: &str, names: &[(String, String)], emoji: impl FnMut(&str, &str) -> String) -> String {
    let mut out = crate::sharp::each_emoji(text, emoji);
    for (code, name) in names {
        if out.contains(code.as_str()) {
            out = out.replace(code.as_str(), name);
        }
    }
    // one nobody here knows the name of is still not a number to be read
    for (start, said) in [("<@&", "@a role"), ("<@!", "@someone"), ("<@", "@someone"), ("<#", "#a channel")] {
        let mut from = 0;
        while let Some(at) = out[from..].find(start).map(|at| at + from) {
            let digits = out[at + start.len()..].bytes().take_while(u8::is_ascii_digit).count();
            let end = at + start.len() + digits;
            if digits > 0 && out[end..].starts_with('>') {
                out.replace_range(at..=end, said);
            }
            from = at + 1;
        }
    }
    out
}

/// `[a label](a url)` becomes `a label`
fn labels_only(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        match (tail.find("]("), tail.find(')')) {
            (Some(middle), Some(close)) if close > middle + 1 => {
                out.push_str(&tail[1..middle]);
                rest = &tail[close + 1..];
            }
            _ => {
                // a bracket that is not a link is a bracket
                out.push('[');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// every url in a message, in the order they appear
pub fn links(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some(start) = find_url(rest) {
            let tail = &rest[start..];
            let end = url_end(tail);
            found.push(tail[..end].to_owned());
            rest = &tail[end..];
        }
    }
    found
}

/// break a message into blocks, one per line, with fenced code kept whole
fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut in_fence = false;
    // what the fence said it is, so a block of rust is coloured as rust and a block
    // with no language is left plain
    let mut language = String::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            language = if in_fence {
                trimmed.trim_start_matches('`').trim().to_lowercase()
            } else {
                String::new()
            };
            continue;
        }
        if in_fence {
            out.push(Block::Code(line.to_owned(), language.clone()));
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
    lines_after(text, theme, width, width)
}

/// the same, with the first line held to a width of its own, for a message whose first
/// line shares its row with something else
pub fn lines_after(text: &str, theme: &Theme, first: usize, rest: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();

    for block in blocks(text) {
        let width = if out.is_empty() { first } else { rest }.max(4);
        let wrap_runs = |runs: &[Run], theme: &Theme, first: &str, after: &str| {
            wrap_runs(runs, width, rest.max(4), theme, first, after)
        };
        match block {
            Block::Code(code, language) => {
                // code is never reflowed: the spaces are the meaning, and the
                // words are coloured by what the fence said the block is
                let mut spans = vec![Span::styled("\u{258e}", theme.style(Token::Code))];
                spans.extend(crate::syntax::line(&code, &language, theme, width));
                out.push(Line::from(spans));
            }
            Block::Text(runs) => out.extend(wrap_runs(&runs, theme, "", "")),
            Block::Quote(runs) => out.extend(wrap_runs(&runs, theme, "▏", "▏")),
            Block::Bullet(runs) => out.extend(wrap_runs(&runs, theme, "• ", "  ")),
            Block::Heading(runs, level) => {
                let mut bold = runs.clone();
                for run in &mut bold {
                    run.flags.bold = true;
                }
                let prefix = if level == 1 { "" } else { "" };
                out.extend(wrap_runs(&bold, theme, prefix, prefix));
            }
        }
    }
    out
}

/// wrap runs to a width, keeping each run's style across the break
fn wrap_runs(
    runs: &[Run],
    width: usize,
    after: usize,
    theme: &Theme,
    first: &str,
    rest: &str,
) -> Vec<Line<'static>> {
    let mut width = width;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    let mut indent = first;

    let words: Vec<(&Run, &str)> = runs
        .iter()
        .flat_map(|run| run.text.split_inclusive(' ').map(move |word| (run, word)))
        .collect();
    // a word can run on into the next style, like a bold one with a comma after it. what
    // is stuck to the end of this piece goes wherever the piece goes
    let stuck = |at: usize| {
        let mut wide = 0;
        for next in at + 1..words.len() {
            if words[next - 1].1.ends_with(' ') {
                break;
            }
            wide += crate::ui::cell_width(words[next].1.trim_end());
        }
        wide
    };

    for (at, (run, word)) in words.iter().copied().enumerate() {
        // the space after the last word on a line can hang over the edge
        let length = crate::ui::cell_width(word);
        let seen = crate::ui::cell_width(word.trim_end());
        let whole = seen + stuck(at);
        let whole = if whole <= after { whole } else { seen };
        if used > 0 && used + whole > width {
            lines.push(Line::from(std::mem::take(&mut current)));
            used = 0;
            indent = rest;
            width = after;
        }
        if used == 0 && !indent.is_empty() {
            let prefix = indent.to_owned();
            used += prefix.chars().count();
            current.push(Span::styled(prefix, theme.style(Token::Faint)));
        }
        // a word wider than the line, which is a url or somebody leaning on a key, is
        // broken where it has to be rather than running off the edge
        if used + seen > width {
            for ch in word.chars() {
                let wide = crate::ui::cell_width(ch.encode_utf8(&mut [0; 4]));
                if used + wide > width && ch != ' ' {
                    lines.push(Line::from(std::mem::take(&mut current)));
                    used = 0;
                    width = after;
                    if !rest.is_empty() {
                        used = crate::ui::cell_width(rest);
                        current.push(Span::styled(rest.to_owned(), theme.style(Token::Faint)));
                    }
                }
                match current.last_mut() {
                    Some(last) if last.style == run.flags.style(theme) && used > 0 => {
                        last.content.to_mut().push(ch);
                    }
                    _ => current.push(Span::styled(ch.to_string(), run.flags.style(theme))),
                }
                used += wide;
            }
            continue;
        }
        used += length;
        current.push(Span::styled(word.to_owned(), run.flags.style(theme)));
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
    fn plain_words_drop_the_markers_a_tile_cannot_draw() {
        assert_eq!(plain("**loud** and _quiet_ words"), "loud and quiet words");
        assert_eq!(plain("run `cargo test` first"), "run cargo test first");
        assert_eq!(plain("# a heading\n> quoted\n- a bullet"), "a heading quoted a bullet");
        // a fence is punctuation, but the code inside it is worth keeping
        assert_eq!(plain("```\nlet x = 1;\n```\nship it"), "let x = 1; ship it");
        assert_eq!(plain(""), "");
        // a link keeps its label, because the label is what was meant
        assert_eq!(plain("see [the docs](https://example.com/docs)"), "see the docs");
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
    fn a_comma_stays_on_the_word_it_follows_when_the_styles_differ() {
        for width in 8..40 {
            let text = text_of(&lines("back up, **finally**, moved to `the switch`. done", &theme(), width));
            for line in text.lines() {
                assert!(!line.starts_with(',') && !line.starts_with('.'), "{width}:\n{text}");
            }
        }
    }

    #[test]
    fn a_url_is_found_and_kept_whole() {
        let found = links("see https://example.com/a?b=c and also http://x.test");
        assert_eq!(found, vec!["https://example.com/a?b=c", "http://x.test"]);
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_link() {
        assert_eq!(links("read https://example.com/page."), vec!["https://example.com/page"]);
        assert_eq!(links("(https://example.com)"), vec!["https://example.com"]);
    }

    #[test]
    fn a_link_is_drawn_as_one() {
        let runs = inline("go to https://example.com now");
        let link = runs.iter().find(|run| run.flags.link).expect("no link run");
        assert_eq!(link.text, "https://example.com");
    }

    #[test]
    fn a_url_inside_code_is_not_a_link() {
        let runs = inline("`curl https://example.com`");
        assert!(runs.iter().all(|run| !run.flags.link), "code became a link");
    }

    #[test]
    fn an_empty_message_is_one_empty_line() {
        assert_eq!(lines("", &theme(), 20).len(), 1);
    }

    #[test]
    fn a_fenced_block_is_coloured_by_the_language_it_names() {
        let theme = theme();
        let out = lines("```rust\nlet x = 42; // the answer\n```", &theme, 40);
        let code = out.last().expect("the code line");
        let accent = Some(theme.color(crate::theme::Token::Accent));
        let info = Some(theme.color(crate::theme::Token::Info));
        let faint = Some(theme.color(crate::theme::Token::Faint));
        assert!(
            code.spans.iter().any(|span| span.content.as_ref() == "let" && span.style.fg == accent),
            "{:?}",
            code.spans
        );
        assert!(
            code.spans.iter().any(|span| span.content.as_ref() == "42" && span.style.fg == info),
            "{:?}",
            code.spans
        );
        assert!(
            code.spans
                .iter()
                .any(|span| span.content.as_ref() == "// the answer" && span.style.fg == faint),
            "{:?}",
            code.spans
        );
        // and the bar is still there, in front of all of it
        assert_eq!(code.spans[0].content.as_ref(), "\u{258e}");
    }

    #[test]
    fn a_fence_with_no_language_is_left_plain() {
        let theme = theme();
        let out = lines("```\nlet x = 42;\n```", &theme, 40);
        let code = out.last().expect("the code line");
        assert_eq!(code.spans.len(), 2, "the bar and the line: {:?}", code.spans);
        assert!(code.spans[1].content.contains("let x = 42;"));
    }

    #[test]
    fn the_codes_in_a_message_are_said_as_names() {
        let names = [("<@12>".to_owned(), "@wren".to_owned()), ("<#4>".to_owned(), "#pets".to_owned())];
        let said = |text: &str| spoken(text, &names, |name, _| format!(":{name}:"));
        assert_eq!(said("<@12> look in <#4> <:hi:99>"), "@wren look in #pets :hi:");
        assert_eq!(said("<@13> <@!13> <@&5> <#9>"), "@someone @someone @a role #a channel");
        assert_eq!(said("a <@ b <@> <@x> 1<2"), "a <@ b <@> <@x> 1<2");
        assert_eq!(plain("**hi** <a:wave:7>"), "hi :wave:");
    }
}
