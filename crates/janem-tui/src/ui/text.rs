//! Measuring, cutting and wrapping words. Everything here counts cells rather than
//! letters, because a terminal does.

use unicode_width::UnicodeWidthChar;

/// how many cells a string takes on screen
pub(crate) fn cell_width(text: &str) -> usize {
    text.chars().map(|ch| ch.width().unwrap_or(0)).sum()
}

/// cut a string to a width in cells, between words, with an ellipsis where it was cut
pub fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if cell_width(text) <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let wide = ch.width().unwrap_or(0);
        if used + wide > width - 1 {
            break;
        }
        out.push(ch);
        used += wide;
    }
    // a cut goes between words when there is a gap close by. further back than that it throws
    // away more of the name than it tidies
    let next = text[out.len()..].chars().next();
    let breaks = |ch: char| ch.is_whitespace() || ch == '-' || ch == '_';
    if !next.is_some_and(char::is_whitespace)
        && let Some((at, ch)) = out.char_indices().rev().find(|(_, ch)| breaks(*ch))
        && cell_width(&out[at..]) <= if width > 40 { width / 3 } else { 4 }
    {
        out.truncate(at + if ch.is_whitespace() { 0 } else { ch.len_utf8() });
    }
    // a comma before the dots is the end of a thing nobody can see the rest of
    out.truncate(out.trim_end_matches(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ';' | ':')).len());
    out.push('\u{2026}');
    out
}

/// the keys that fit in a width, whole ones only. the first is what the thing is for and `esc`
/// or `q` is the way out of it, so the others go first
pub(super) fn fit_keys(hint: &str, between: &str, room: usize) -> String {
    let mut parts: Vec<&str> = hint.split(between).collect();
    while parts.len() > 1 && cell_width(&parts.join(between)) > room {
        let at = parts.iter().rposition(|part| !part.starts_with("esc") && !part.starts_with("q ")).unwrap_or(parts.len() - 1);
        parts.remove(at);
    }
    fit(&parts.join(between), room)
}

/// a name cut short but for its extension, because that is the part of a file name that
/// says what kind of file will go up
pub(super) fn fit_tail(text: &str, room: usize) -> String {
    if text.chars().count() <= room || room < 4 {
        return fit(text, room);
    }
    // a dot in the first character is a hidden file, not an extension
    let extension: String = match text.rfind('.') {
        Some(at) if at > 0 => text[at..].to_owned(),
        _ => String::new(),
    };
    let kept = extension.chars().count();
    if kept > room - 2 {
        return fit(text, room);
    }
    let head: String = text.chars().take(room - kept - 1).collect();
    format!("{head}\u{2026}{extension}")
}

/// a path cut short but for its end, which is the part that names the file
///
/// a path is read from its end: the folder it is in says where it is, and the name says
/// what it is. a cut one starts with a mark, so half a folder name is never read as one
pub(super) fn fit_path(text: &str, room: usize) -> String {
    if cell_width(text) <= room || room < 4 {
        return fit(text, room);
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let wide = ch.width().unwrap_or(0);
        if used + wide > room - 1 {
            break;
        }
        kept.push(ch);
        used += wide;
    }
    let tail: String = kept.into_iter().rev().collect();
    // a cut through the middle of a folder name says less than nothing, so the tail starts
    // at the separator before it when there is one
    let tail = match tail.find(['\\', '/']) {
        Some(at) => tail[at..].to_owned(),
        None => tail,
    };
    format!("\u{2026}{tail}")
}

/// wrap a paragraph to a width in cells
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        let word_width = cell_width(word);
        if used > 0 && used + 1 + word_width > width {
            lines.push(std::mem::take(&mut current));
            used = 0;
        }
        if used > 0 {
            current.push(' ');
            used += 1;
        }
        // one that is wider than a line of its own is broken where it has to be, or the end of
        // it would be past the edge where nobody can read it
        if word_width > width {
            for ch in word.chars() {
                let wide = ch.width().unwrap_or(0);
                if used > 0 && used + wide > width {
                    lines.push(std::mem::take(&mut current));
                    used = 0;
                }
                current.push(ch);
                used += wide;
            }
            continue;
        }
        current.push_str(word);
        used += word_width;
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// wrap a line that has been laid out already, leaving it alone while it fits
///
/// a poll option is indented on purpose, and wrapping it would eat that
pub(super) fn wrap_kept(text: &str, width: usize) -> Vec<String> {
    if cell_width(text) <= width {
        return vec![text.to_owned()];
    }
    wrap(text, width)
}

/// the rows one line of the draft takes at this width, keeping every space
///
/// a word is broken only when it does not fit a row of its own, which is the rule every
/// text box follows: prose wraps between words and a pasted url wraps wherever it has to
pub(super) fn draft_rows(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let wide = ch.width().unwrap_or(0);
        if used + wide > width && !row.is_empty() {
            // break at the last space so a word is not cut when it does not have to be,
            // and keep the space on the row it ends
            match row.rfind(' ').filter(|at| *at > 0) {
                Some(at) => {
                    let rest = row[at + 1..].to_owned();
                    row.truncate(at + 1);
                    rows.push(std::mem::take(&mut row));
                    row = rest;
                }
                None => rows.push(std::mem::take(&mut row)),
            }
            used = cell_width(&row);
        }
        row.push(ch);
        used += wide;
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn a_word_wider_than_the_line_goes_on_under_itself() {
        assert_eq!(wrap("see https://a.b/cdefgh now", 10), ["see", "https://a.", "b/cdefgh", "now"]);
        assert_eq!(wrap("日本語日本語", 5), ["日本", "語日", "本語"]);
        assert_eq!(wrap("a b", 1), ["a", "b"]);
        assert_eq!(wrap("日", 1), ["日"], "what cannot fit at all is still there");
    }
}
