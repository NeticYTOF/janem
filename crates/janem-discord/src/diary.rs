//! What went wrong between janem and discord, for whoever is looking for a bug.
//!
//! Nothing is written unless `JANEM_LOG` names a file. A line is the kind of thing that
//! failed and why, never what it held: anything quoted and every long number is taken out,
//! so no message, name, id or token can end up in the file.

use std::io::Write;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

/// write one line down, when somebody asked for them
pub(crate) fn note(line: impl FnOnce() -> String) {
    let file = FILE.get_or_init(|| {
        let path = std::env::var_os("JANEM_LOG")?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    });
    if let Some(Ok(mut file)) = file.as_ref().map(Mutex::lock) {
        let _ = writeln!(file, "{}", plain(&line()));
    }
}

/// the line without anything somebody wrote or anything that names somebody
fn plain(line: &str) -> String {
    let mut out = String::new();
    // an error quotes a value the way rust would write it, with its own quotes escaped
    let (mut quoted, mut escaped, mut digits) = (false, false, 0);
    for ch in line.chars() {
        if quoted {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    quoted = false;
                    out.push_str("..\"");
                }
                _ => {}
            }
            continue;
        }
        digits = if ch.is_ascii_digit() { digits + 1 } else { 0 };
        match ch {
            '"' => {
                quoted = true;
                out.push(ch);
            }
            '\n' | '\r' => out.push(' '),
            _ if digits > 5 => {}
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn nothing_anybody_wrote_gets_into_a_line() {
        assert_eq!(
            plain("invalid type: string \"my \\\"own\\\" words\", expected u64"),
            "invalid type: string \"..\", expected u64"
        );
        assert_eq!(plain("GET /channels/1180000000000000001 404"), "GET /channels/11800 404");
        assert_eq!(plain("cut off \"in the middle"), "cut off \"");
    }
}
