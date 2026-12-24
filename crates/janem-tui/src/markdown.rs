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
    /// `||a spoiler||`, which is covered until somebody asks for it
    pub hidden: bool,
    /// `-# said quietly`, and where a link with a name of its own goes
    pub small: bool,
}

impl Flags {
    fn style(self, theme: &Theme) -> Style {
        let mut style = if self.code {
            theme.style(Token::Code)
        } else if self.link {
            theme.style(Token::Info)
        } else if self.small {
            theme.style(Token::Faint)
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

/// split one line into runs, following the inline markers the way discord does
pub fn inline(text: &str) -> Vec<Run> {
    let chars: Vec<char> = text.chars().collect();
    let mut runs = Vec::new();
    walk(&chars, Flags::default(), &mut runs);
    if runs.is_empty() {
        runs.push(Run { text: String::new(), flags: Flags::default() });
    }
    runs
}

/// the runs of some text that is already inside of `flags`. what a marker holds is walked on
/// its own, and holds no more of the same marker, so this goes only as deep as there are markers
fn walk(chars: &[char], flags: Flags, runs: &mut Vec<Run>) {
    let mut at = 0;
    while at < chars.len() {
        let rest = &chars[at..];
        // a mark with a backslash before it is only that mark
        if rest[0] == '\\' && rest.get(1).is_some_and(char::is_ascii_punctuation) {
            say(runs, rest[1].to_string(), flags);
            at += 2;
            continue;
        }
        if rest[0] == '`' {
            let ticks = rest.iter().take_while(|ch| **ch == '`').count();
            if let Some(length) = code_length(&rest[ticks..], ticks).filter(|_| ticks < 3) {
                let mut code = &rest[ticks..ticks + length];
                // the spaces that keep a backtick away from the ends of it are not in it
                if ticks > 1 && length > 2 && code[0] == ' ' && code[length - 1] == ' ' {
                    code = &code[1..length - 1];
                }
                say(runs, code.iter().collect(), Flags { code: true, ..flags });
                at += ticks * 2 + length;
            } else {
                say(runs, "`".repeat(ticks), flags);
                at += ticks;
            }
            continue;
        }
        if let Some((words, place, length)) = link_at(rest) {
            say(runs, words, Flags { link: true, ..flags });
            if let Some(place) = place {
                say(runs, format!(" ({place})"), Flags { small: true, ..flags });
            }
            at += length;
            continue;
        }
        let marks: [(&str, bool, Flags); 6] = [
            ("||", flags.hidden, Flags { hidden: true, ..flags }),
            ("**", flags.bold, Flags { bold: true, ..flags }),
            ("__", flags.underline, Flags { underline: true, ..flags }),
            ("~~", flags.strike, Flags { strike: true, ..flags }),
            ("*", flags.italic, Flags { italic: true, ..flags }),
            ("_", flags.italic, Flags { italic: true, ..flags }),
        ];
        let opened = marks.into_iter().find_map(|(mark, already, inside)| {
            let length = if already { None } else { closed(chars, at, mark) }?;
            Some((mark.len(), length, inside))
        });
        if let Some((mark, length, inside)) = opened {
            walk(&rest[mark..mark + length], inside, runs);
            at += mark * 2 + length;
            continue;
        }
        say(runs, rest[0].to_string(), flags);
        at += 1;
    }
}

/// put something over what is hidden, as wide as it is and with its lines and gaps where they
/// were. how it was marked goes too, or a link would still look like one
fn cover(runs: &mut Vec<Run>) {
    for run in runs.iter_mut().filter(|run| run.flags.hidden) {
        run.text = covered(&run.text);
        run.flags = Flags { hidden: true, small: true, ..Flags::default() };
    }
}

fn covered(text: &str) -> String {
    let over = |ch: char| if ch.is_whitespace() { ch.to_string() } else { "\u{2592}".repeat(crate::ui::cell_width(ch.encode_utf8(&mut [0; 4]))) };
    text.chars().map(over).collect()
}

/// does a message hide something
pub fn hides(text: &str) -> bool {
    text.contains("||")
        && blocks(text).iter().any(|block| match block {
            Block::Code(..) => false,
            Block::Text(runs) | Block::Quote(runs) | Block::Bullet(runs) | Block::Heading(runs, _) => {
                runs.iter().any(|run| run.flags.hidden)
            }
        })
}

/// what goes round the hidden words of a card, which is made into plain lines before it is
/// known whether they are to be shown
const HIDDEN: [char; 2] = ['\u{1}', '\u{2}'];

/// a line of a card, with what it hides covered or shown
pub fn card_line(line: &str, open: bool) -> String {
    let mut out = String::with_capacity(line.len());
    for (at, part) in line.split(HIDDEN[0]).enumerate() {
        // one whose end was cut off is hidden to the end
        let (inside, after) = if at == 0 { ("", part) } else { part.split_once(HIDDEN[1]).unwrap_or((part, "")) };
        out += &if open { inside.to_owned() } else { covered(inside) };
        out += after;
    }
    out
}

/// does a line of a card hide something
pub fn card_hides(line: &str) -> bool {
    line.contains(HIDDEN[0])
}

/// put some words after the runs there are, in the last of them when they are drawn the same
fn say(runs: &mut Vec<Run>, text: String, flags: Flags) {
    match runs.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if last.flags == flags && !flags.code && !flags.link => last.text += &text,
        _ => runs.push(Run { text, flags }),
    }
}

/// how much there is before as many backticks again, and no more than that
fn code_length(rest: &[char], ticks: usize) -> Option<usize> {
    let mut at = 0;
    while at < rest.len() {
        let here = rest[at..].iter().take_while(|ch| **ch == '`').count();
        if here == ticks && at > 0 {
            return Some(at);
        }
        at += here.max(1);
    }
    None
}

/// how much a marker at `at` holds, when it is one: something later has to close it, and an
/// asterisk with a space after it or an underscore inside a word is only itself
fn closed(chars: &[char], at: usize, mark: &str) -> Option<usize> {
    let mark: Vec<char> = mark.chars().collect();
    let (size, sign) = (mark.len(), mark[0]);
    if !chars[at..].starts_with(&mark) {
        return None;
    }
    let word = |ch: Option<&char>| ch.is_some_and(|ch| ch.is_alphanumeric() || *ch == '_');
    let start = at + size;
    let tight = sign == '~' || mark == ['*'];
    if tight && chars.get(start).is_none_or(|ch| ch.is_whitespace()) {
        return None;
    }
    if size == 1 && chars.get(start) == Some(&sign) {
        return None;
    }
    if mark == ['_'] && at > 0 && word(chars.get(at - 1)) {
        return None;
    }
    let mut end = start;
    while end < chars.len() {
        if chars[end] == '\\' {
            end += 2;
            continue;
        }
        if chars[end..].starts_with(&mark) {
            let after = chars.get(end + size);
            // two of them are a marker of another kind, and not one that closes this
            if size == 1 && after == Some(&sign) {
                end += 2;
                continue;
            }
            let fits = match sign {
                '_' if size == 1 => !word(after),
                '~' => true,
                _ => after != Some(&sign),
            };
            if end > start && fits && !(tight && chars[end - 1].is_whitespace()) {
                return Some(end - start);
            }
        }
        end += 1;
    }
    None
}

/// a link that starts here: what it is shown as, where it goes when that is not what it is
/// shown as, and how much of the line it takes
fn link_at(rest: &[char]) -> Option<(String, Option<String>, usize)> {
    let url_at = |from: usize| {
        let begins = |start: &str| start.chars().enumerate().all(|(at, ch)| rest.get(from + at) == Some(&ch));
        if !begins("https://") && !begins("http://") {
            return None;
        }
        let word: String = rest[from..].iter().take_while(|ch| !ch.is_whitespace()).collect();
        let url = word[..url_end(&word)].to_owned();
        let length = url.chars().count();
        Some((url, from + length))
    };
    match rest[0] {
        'h' => url_at(0).map(|(url, end)| (url, None, end)),
        // brackets round it keep the preview away
        '<' => {
            let (url, end) = url_at(1)?;
            (rest.get(end) == Some(&'>')).then_some((url, None, end + 1))
        }
        '[' => {
            let middle = rest.iter().position(|ch| *ch == ']').filter(|middle| *middle > 1)?;
            let label: String = rest[1..middle].iter().collect();
            // it can have marks of its own, which are not part of what it says
            if rest.get(middle + 1) != Some(&'(') || find_url(&label).is_some() {
                return None;
            }
            let shy = rest.get(middle + 2) == Some(&'<');
            let (url, end) = url_at(middle + 2 + usize::from(shy))?;
            let end = end + usize::from(shy);
            // a name can say anything, so where it really goes is said beside it
            let place = url.split("://").nth(1)?.split(['/', '?', '#']).next()?.to_owned();
            let label = inline(&label).into_iter().map(|run| run.text).collect();
            (rest.get(end) == Some(&')')).then_some((label, Some(place), end + 1))
        }
        _ => None,
    }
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

/// how far a url runs, stopping at whitespace and dropping trailing punctuation. a bracket that
/// was opened in it is part of it, as at the end of half the addresses of an encyclopedia
fn url_end(text: &str) -> usize {
    let mut end = text
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | '"'))
        .unwrap_or(text.len());
    end = text[..end].find("](").unwrap_or(end);
    // what a link with a name goes to ends where its own bracket does
    let mut open = 0;
    for (at, ch) in text[..end].char_indices() {
        match ch {
            '(' => open += 1,
            ')' if open == 0 => {
                end = at;
                break;
            }
            ')' => open -= 1,
            _ => {}
        }
    }
    text[..end].trim_end_matches(['.', ',', ']', ';', ':', '!', '?', '*', '~', '|', '`', '\'']).len().max(1)
}

/// a message as plain words on one line: what a tile needs
///
/// the markers are the reader's business in the conversation, where they are drawn as
/// what they mean. a tile is too small to draw them, and a tile that says `**bold**`
/// is a tile that looks like a bug
pub fn plain(text: &str) -> String {
    plain_lines(text).join(" ")
}

/// the same, with what is known of who and where the codes in it stand for
pub fn plain_named(text: &str, names: &[(String, String)]) -> String {
    plain_lines(&spoken(text, names, |name, _| format!(":{name}:"))).join(" ")
}

/// the same with its lines kept apart, without the empty ones
pub fn plain_lines(text: &str) -> Vec<String> {
    card_lines(text).iter().map(|line| card_line(line, false)).collect()
}

/// the same, for [`card_line`] to cover or show what they hide
pub fn card_lines(text: &str) -> Vec<String> {
    let text = &spoken(text, &[], |name, _| format!(":{name}:"));
    // a link becomes its label first: the label is what the writer meant, and the url
    // in the middle of a sentence is not
    let text = labels_only(text);
    let words = blocks(&text).into_iter().map(|block| match block {
        Block::Code(line, _) => line.trim().to_owned(),
        Block::Text(runs) | Block::Quote(runs) | Block::Bullet(runs) | Block::Heading(runs, _) => {
            let word = |run: Run| if run.flags.hidden { format!("{}{}{}", HIDDEN[0], run.text, HIDDEN[1]) } else { run.text };
            let said: String = runs.into_iter().map(word).collect();
            said.trim().to_owned()
        }
    });
    words.filter(|line| !line.is_empty()).collect()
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
            (Some(middle), Some(close)) if close > middle + 1 && tail[middle + 2..].trim_start_matches('<').starts_with("http") => {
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
    let mut quoted = false;
    let mut rest = text;
    let mut from = 0;
    while let Some(at) = rest[from..].find("```").map(|at| at + from) {
        let inside = &rest[at + 3..];
        let (code, after) = match inside.split_once("```") {
            Some((code, _)) if code.trim().is_empty() => {
                from = at + 3 + code.len() + 3;
                continue;
            }
            Some(parts) => parts,
            // one that is never closed goes on to the end, where it looks like it was meant to
            None if rest[..at].is_empty() || rest[..at].ends_with('\n') => (inside, ""),
            None => break,
        };
        // code inside of a quote, as in what was forwarded, has the mark of one on every line
        let mut before = &rest[..at];
        let in_quote = before.ends_with("> ") && matches!(before[..before.len() - 2].chars().last(), None | Some('\n'));
        if in_quote {
            before = &before[..before.len() - 2];
        }
        plain_blocks(before.strip_suffix('\n').unwrap_or(before), &mut quoted, &mut out);
        // what the fence said it is, so a block of rust is coloured as rust and a block
        // with no language is left plain
        let named = |name: &str| name.chars().all(|ch| ch.is_ascii_alphanumeric() || "_+-.#".contains(ch));
        let (language, code) = match code.split_once('\n') {
            Some((first, code)) if named(first.trim()) => (first.trim().to_lowercase(), code),
            _ => (String::new(), code),
        };
        let code = if in_quote { code.trim_end_matches("\n> ") } else { code };
        let line = |line: &'_ str| if in_quote { line.strip_prefix("> ").unwrap_or(line).to_owned() } else { line.to_owned() };
        out.extend(code.trim_end().lines().map(|said| Block::Code(line(said), language.clone())));
        rest = after.strip_prefix('\n').unwrap_or_else(|| after.trim_start_matches(' '));
        from = 0;
    }
    plain_blocks(rest, &mut quoted, &mut out);
    if out.is_empty() {
        out.push(Block::Text(vec![Run { text: String::new(), flags: Flags::default() }]));
    }
    out
}

/// the lines of a message that are not code. `quoted` is set by `>>>`, which quotes the rest
fn plain_blocks(text: &str, quoted: &mut bool, out: &mut Vec<Block>) {
    // lines of the same kind are read together, since what is marked can go on over their ends
    let mut same: Vec<&str> = Vec::new();
    let special = |line: &str| {
        let line = line.trim_start();
        line == ">" || ["> ", ">>> ", "- ", "* ", "# ", "## ", "### ", "-# "].iter().any(|start| line.starts_with(start))
    };
    for line in text.lines() {
        if *quoted || !special(line) {
            same.push(line);
            continue;
        }
        together(&mut same, false, out);
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix(">>> ") {
            *quoted = true;
            same.push(rest);
        } else if let Some(rest) = trimmed.strip_prefix("> ").or_else(|| trimmed.strip_prefix('>').filter(|rest| rest.is_empty())) {
            out.push(Block::Quote(inline(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            out.push(Block::Bullet(inline(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            out.push(Block::Heading(inline(rest), 3));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            out.push(Block::Heading(inline(rest), 2));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            out.push(Block::Heading(inline(rest), 1));
        } else if let Some(rest) = trimmed.strip_prefix("-# ") {
            let mut runs = inline(rest);
            runs.iter_mut().for_each(|run| run.flags.small = true);
            out.push(Block::Text(runs));
        }
    }
    together(&mut same, *quoted, out);
}

/// read some lines as one, and put them down as the lines they were
fn together(lines: &mut Vec<&str>, quoted: bool, out: &mut Vec<Block>) {
    if lines.is_empty() {
        return;
    }
    let mut rows: Vec<Vec<Run>> = vec![Vec::new()];
    for run in inline(&lines.join("\n")) {
        for (at, part) in run.text.split('\n').enumerate() {
            if at > 0 {
                rows.push(Vec::new());
            }
            if !part.is_empty() {
                rows.last_mut().expect("there is a row").push(Run { text: part.to_owned(), flags: run.flags });
            }
        }
    }
    lines.clear();
    out.extend(rows.into_iter().map(|mut row| {
        if row.is_empty() {
            row.push(Run { text: String::new(), flags: Flags::default() });
        }
        if quoted { Block::Quote(row) } else { Block::Text(row) }
    }));
}

/// parse a message into lines that fit `width`, styled for `theme`
pub fn lines(text: &str, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    lines_after(text, theme, width, width)
}

/// the same, with the first line held to a width of its own, for a message whose first
/// line shares its row with something else
pub fn lines_after(text: &str, theme: &Theme, first: usize, rest: usize) -> Vec<Line<'static>> {
    laid_out(text, theme, first, rest, false)
}

/// the same, with what it hides shown
pub fn lines_open(text: &str, theme: &Theme, first: usize, rest: usize) -> Vec<Line<'static>> {
    laid_out(text, theme, first, rest, true)
}

fn laid_out(text: &str, theme: &Theme, first: usize, rest: usize, open: bool) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();

    for mut block in blocks(text) {
        if let Block::Text(runs) | Block::Quote(runs) | Block::Bullet(runs) | Block::Heading(runs, _) = &mut block
            && !open
        {
            cover(runs);
        }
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
    fn a_spoiler_is_covered_and_its_marks_are_only_its_own() {
        assert_eq!(plain("it was ||the *cat*|| all along"), "it was \u{2592}\u{2592}\u{2592} \u{2592}\u{2592}\u{2592} all along");
        assert_eq!(plain("a || b"), "a || b", "one that is never closed is only two bars");
        assert_eq!(plain("`a || b || c`"), "a || b || c", "and code is code");
        let words = "||over\ntwo lines||";
        assert!(!text_of(&lines(words, &theme(), 40)).contains("two"));
        assert_eq!(text_of(&lines_open(words, &theme(), 40, 40)), "over\ntwo lines");
        let link = "||https://a.example/x||";
        assert!(!text_of(&lines(link, &theme(), 40)).contains("example"));
        assert!(hides(words) && !hides("a || b") && !hides("`||x||`"));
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

    /// what a line comes to, each run with the marks it is drawn with
    fn drawn(text: &str) -> String {
        let run = |run: Run| {
            let Flags { bold, italic, underline, strike, code, link, small, hidden } = run.flags;
            let marks = [(bold, 'b'), (italic, 'i'), (underline, 'u'), (strike, 's'), (code, 'c'), (link, 'l'), (small, 'q'), (hidden, 'h')];
            let marks: String = marks.into_iter().filter_map(|(on, mark)| on.then_some(mark)).collect();
            if marks.is_empty() { run.text } else { format!("{{{marks} {}}}", run.text) }
        };
        inline(text).into_iter().map(run).collect()
    }

    #[test]
    fn a_mark_that_marks_nothing_is_left_where_it_is() {
        for (text, wanted) in [
            ("my_var_name and foo_bar", "my_var_name and foo_bar"),
            (":cat_jam_x: @some_one_else", ":cat_jam_x: @some_one_else"),
            ("2 * 3 * 4", "2 * 3 * 4"),
            ("_all of_ it, _now_.", "{i all of} it, {i now}."),
            ("***both*** *one **two** one*", "{bi both} {i one }{bi two}{i  one}"),
            ("__under__ ~~gone~~", "{u under} {s gone}"),
            ("**never closed", "**never closed"),
            ("****", "****"),
            // written with a backslash it is only a character, and this is what /shrug sends
            (r"\*not italic\* c:\dir", r"*not italic* c:\dir"),
            (r"¯\\\_(ツ)\_/¯", r"¯\_(ツ)_/¯"),
            // code is what was typed
            ("`__init__` and `a * b * c`", "{c __init__} and {c a * b * c}"),
            ("`` a ` b ``", "{c a ` b}"),
            ("it`s", "it`s"),
        ] {
            assert_eq!(drawn(text), wanted, "{text}");
        }
    }

    #[test]
    fn a_link_keeps_every_letter_of_it() {
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        for (text, wanted, goes) in [
            ("https://x.com/a_b_c?d=__e__ hi", "{l https://x.com/a_b_c?d=__e__} hi", "https://x.com/a_b_c?d=__e__"),
            ("<https://a.b/c>", "{l https://a.b/c}", "https://a.b/c"),
            (wiki, "{l https://en.wikipedia.org/wiki/Rust_(programming_language)}", wiki),
            ("(https://a.b/c)", "({l https://a.b/c})", "https://a.b/c"),
            ("**https://a.b/c**", "{bl https://a.b/c}", "https://a.b/c"),
            ("[docs](https://a.b/c_d_e), here", "{l docs}{q  (a.b)}, here", "https://a.b/c_d_e"),
            // one that says it goes somewhere else is shown as it was written
            ("[https://good.com](https://bad.com/x)", "[{l https://good.com}]({l https://bad.com/x})", "https://good.com"),
        ] {
            assert_eq!(drawn(text), wanted, "{text}");
            assert_eq!(links(text)[0], goes, "{text}");
        }
    }

    #[test]
    fn a_fence_closes_wherever_it_is_closed() {
        let drawn = |text: &str| text_of(&lines(text, &theme(), 40));
        assert_eq!(drawn("```hello there```\nafter"), "▎ hello there\nafter");
        assert_eq!(drawn("```rs\nlet x = 1;```\nafter"), "▎ let x = 1;\nafter");
        assert_eq!(drawn("see ```x = 1``` ok"), "see \n▎ x = 1\nok");
        assert_eq!(drawn("```\none\n\ntwo"), "▎ one\n▎ \n▎ two");
        assert_eq!(drawn("what is ``` for"), "what is ``` for");
        assert_eq!(drawn("*sent*\n> ```\n> one\n>   two\n> ```\n> done"), "sent\n▎ one\n▎   two\n▏done");
        assert_eq!(drawn("``` ``` a"), "``` ``` a");
        assert_eq!(drawn(">>> one\ntwo"), "▏one\n▏two");
        assert_eq!(drawn("-# small"), "small");
        assert_eq!(plain("#general is ```not code``` here"), "#general is not code here");
    }

    #[test]
    fn a_link_with_marks_in_its_name_is_shown_without_them() {
        let said = |text: &str| -> String { lines(text, &theme(), 80).iter().flat_map(|line| &line.spans).map(|span| span.content.as_ref()).collect() };
        assert_eq!(said("see [**the `docs`**](https://a.example/x)").trim_end(), "see the docs (a.example)");
        assert_eq!(said(r"[a\*b](https://a.example/x)").trim_end(), "a*b (a.example)");
    }

    #[test]
    fn a_mark_goes_on_over_the_end_of_a_line() {
        let drawn = |text: &str| -> Vec<String> {
            let line = |line: Line| {
                let run = |span: &Span| {
                    let bold = span.style.add_modifier.contains(Modifier::BOLD);
                    if bold { format!("{{{}}}", span.content.trim()) } else { span.content.trim().to_owned() }
                };
                line.spans.iter().map(run).collect::<Vec<_>>().join(" ").replace("  ", " ").trim().to_owned()
            };
            lines(text, &theme(), 40).into_iter().map(line).collect()
        };
        assert_eq!(drawn("**one\ntwo** three"), ["{one}", "{two} three"]);
        assert_eq!(drawn(">>> **one\n\ntwo**"), ["▏ {one}", "▏", "▏ {two}"]);
        // a line of another kind is not in it
        assert_eq!(drawn("**one\n- two**"), ["**one", "• two**"]);
        assert_eq!(drawn("one\n\ntwo"), ["one", "", "two"]);
        assert_eq!(plain("**one\ntwo**"), "one two");
    }

    #[test]
    fn a_long_line_of_marks_is_read_in_no_time() {
        let began = std::time::Instant::now();
        for mark in ["*", "_", "**a", "_a ", "`", "[", "*a ", "~~ ", "\\", "**__~~*", "*a* "] {
            let text: String = mark.repeat(4000).chars().take(4000).collect();
            assert!(!lines(&text, &theme(), 60).is_empty());
        }
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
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
