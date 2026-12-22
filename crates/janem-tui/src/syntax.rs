//! Colour for fenced code blocks.
//!
//! A tokeniser, not a parser: it knows comments, strings, numbers and the keywords of
//! the languages people paste into a chat, and leaves everything else in the code
//! colour. A language it does not know gets no colour at all, because a wrong guess is
//! worse than plain text: a block of prose in the wrong colours is harder to read than
//! a block of prose.

use crate::theme::{Theme, Token};
use ratatui::text::Span;

/// the keywords of a language, empty when it is not one we colour
fn keywords(language: &str) -> &'static [&'static str] {
    match language {
        "rust" | "rs" => &[
            "fn", "let", "mut", "pub", "use", "struct", "enum", "impl", "match", "if", "else",
            "for", "while", "loop", "return", "self", "Self", "where", "trait", "mod", "const",
            "static", "async", "await", "move", "ref", "dyn", "unsafe", "crate", "super", "as",
            "in", "break", "continue", "type",
        ],
        "js" | "javascript" | "jsx" => &[
            "const", "let", "var", "function", "return", "if", "else", "for", "while", "class",
            "new", "await", "async", "import", "export", "from", "default", "try", "catch",
            "throw", "typeof", "instanceof", "this", "null", "true", "false", "of", "in",
        ],
        "ts" | "typescript" | "tsx" => &[
            "const", "let", "var", "function", "return", "if", "else", "for", "while", "class",
            "new", "await", "async", "import", "export", "from", "default", "try", "catch",
            "throw", "typeof", "instanceof", "this", "null", "true", "false", "interface",
            "type", "enum", "implements", "readonly", "public", "private", "as",
        ],
        "python" | "py" => &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "import", "from",
            "as", "with", "try", "except", "finally", "raise", "lambda", "None", "True", "False",
            "pass", "break", "continue", "in", "not", "and", "or", "is", "yield", "async",
            "await", "self", "global",
        ],
        "sh" | "bash" | "shell" | "zsh" => &[
            "if", "then", "else", "elif", "fi", "for", "do", "done", "while", "case", "esac",
            "function", "return", "export", "local", "echo", "cd", "set", "source", "exit",
        ],
        "json" | "json5" => &["true", "false", "null"],
        "toml" | "yaml" | "yml" | "ini" => &["true", "false", "null"],
        "go" => &[
            "func", "var", "const", "type", "struct", "interface", "return", "if", "else", "for",
            "range", "switch", "case", "package", "import", "go", "defer", "chan", "map", "nil",
        ],
        "c" | "cpp" | "c++" | "h" | "hpp" | "java" | "cs" | "csharp" => &[
            "int", "char", "void", "struct", "return", "if", "else", "for", "while", "include",
            "define", "const", "static", "class", "public", "private", "new", "delete", "null",
            "true", "false", "using", "namespace", "auto",
        ],
        "sql" => &[
            "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
            "join", "on", "group", "by", "order", "limit", "as", "and", "or", "not", "null",
            "create", "table", "drop",
        ],
        "lua" => &[
            "local", "function", "return", "if", "then", "else", "elseif", "end", "for", "while",
            "do", "nil", "true", "false",
        ],
        _ => &[],
    }
}

/// what starts a comment in a language, empty when nothing does
fn comment_marker(language: &str) -> &'static str {
    match language {
        "rust" | "rs" | "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "go" | "c"
        | "cpp" | "c++" | "h" | "hpp" | "java" | "cs" | "csharp" => "//",
        "python" | "py" | "sh" | "bash" | "shell" | "zsh" | "toml" | "yaml" | "yml" | "ini" => "#",
        "sql" | "lua" => "--",
        _ => "",
    }
}

/// whether a character can be part of a word
fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// one line of code, coloured, without the bar the pane puts in front of it
///
/// the line is cut to `width` first, so a long line ends in an ellipsis rather than
/// running off the edge, and the colours are worked out on what is left
pub fn line(code: &str, language: &str, theme: &Theme, width: usize) -> Vec<Span<'static>> {
    let text = crate::ui::fit(&format!(" {code}"), width.saturating_sub(1));
    let plain = theme.style(Token::Code);
    let words = keywords(language);
    if words.is_empty() {
        return vec![Span::styled(text, plain)];
    }

    let marker = comment_marker(language);
    let chars: Vec<char> = text.chars().collect();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut index = 0;

    while index < chars.len() {
        // a comment runs to the end of the line, and takes everything with it
        if !marker.is_empty() {
            let rest: String = chars[index..].iter().collect();
            if rest.starts_with(marker) {
                if !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), plain));
                }
                spans.push(Span::styled(rest, theme.style(Token::Faint)));
                return spans;
            }
        }
        let ch = chars[index];
        // a string runs to its own quote, so a comment marker inside it stays a string
        if matches!(ch, '"' | '\'' | '`') {
            if !run.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut run), plain));
            }
            let mut literal = String::new();
            literal.push(ch);
            index += 1;
            while index < chars.len() {
                let next = chars[index];
                literal.push(next);
                index += 1;
                if next == ch {
                    break;
                }
            }
            spans.push(Span::styled(literal, theme.style(Token::Ok)));
            continue;
        }
        // a number starts a word, so the 4 in a word like a4 is left alone
        if ch.is_ascii_digit() && (index == 0 || !is_word(chars[index - 1])) {
            if !run.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut run), plain));
            }
            let mut number = String::new();
            while index < chars.len()
                && (chars[index].is_ascii_digit() || chars[index] == '.' || chars[index] == '_')
            {
                number.push(chars[index]);
                index += 1;
            }
            spans.push(Span::styled(number, theme.style(Token::Info)));
            continue;
        }
        // a word may be a keyword
        if ch.is_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len() && is_word(chars[index]) {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            if words.contains(&word.as_str()) {
                if !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), plain));
                }
                spans.push(Span::styled(word, theme.bold(Token::Accent)));
            } else {
                run.push_str(&word);
            }
            continue;
        }
        run.push(ch);
        index += 1;
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, plain));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn painted(code: &str, language: &str) -> Vec<(String, Option<Color>)> {
        let theme = Theme::default();
        line(code, language, &theme, 80)
            .into_iter()
            .map(|span| (span.content.to_string(), span.style.fg))
            .collect()
    }

    #[test]
    fn a_known_language_colours_its_words_its_numbers_and_its_comment() {
        let theme = Theme::default();
        let spans = painted("let x = 42; // the answer", "rust");
        let accent = Some(theme.color(Token::Accent));
        let info = Some(theme.color(Token::Info));
        let faint = Some(theme.color(Token::Faint));
        assert!(
            spans.iter().any(|(text, colour)| text == "let" && *colour == accent),
            "{spans:?}"
        );
        assert!(
            spans.iter().any(|(text, colour)| text == "42" && *colour == info),
            "{spans:?}"
        );
        assert!(
            spans
                .iter()
                .any(|(text, colour)| text == "// the answer" && *colour == faint),
            "{spans:?}"
        );
    }

    #[test]
    fn a_comment_marker_inside_a_string_stays_inside_it() {
        let theme = Theme::default();
        let spans = painted(r#"let url = "https://example.com//x";"#, "rust");
        assert!(
            spans
                .iter()
                .any(|(text, colour)| text == "\"https://example.com//x\"" && *colour == Some(theme.color(Token::Ok))),
            "{spans:?}"
        );
        assert!(
            !spans
                .iter()
                .any(|(text, colour)| text.contains("//x\"") && *colour == Some(theme.color(Token::Faint))),
            "the comment marker inside the string is not a comment: {spans:?}"
        );
    }

    #[test]
    fn a_language_we_do_not_know_is_left_plain() {
        let theme = Theme::default();
        let spans = painted("fn let 42 // nothing", "brainfuck");
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].0, " fn let 42 // nothing");
        assert_eq!(spans[0].1, theme.style(Token::Code).fg);
    }

    #[test]
    fn every_language_it_names_has_a_way_to_colour_it() {
        for language in ["rust", "js", "ts", "python", "sh", "json", "go", "c", "sql", "lua"] {
            assert!(!keywords(language).is_empty(), "{language} has keywords");
        }
    }
}
