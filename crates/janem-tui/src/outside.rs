//! The three things janem asks the rest of the machine for: what is on the clipboard, an
//! editor to write a long message in, and whatever opens a link or a file.
//!
//! Nothing here goes through a shell. A link comes out of a message a stranger wrote, and
//! a shell reads an ampersand in it as the start of another command.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// what is on the clipboard, as text
///
/// a terminal can be asked to fill the clipboard but most of them refuse to read it back,
/// so this asks the system the way a script would
pub fn clipboard() -> Result<String, String> {
    let candidates: &[(&str, &[&str])] = if cfg!(windows) {
        &[(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[Text.Encoding]::UTF8; [Console]::Out.Write((Get-Clipboard -Raw))",
            ],
        )]
    } else if cfg!(target_os = "macos") {
        &[("pbpaste", &[])]
    } else {
        &[
            ("wl-paste", &["--no-newline"]),
            ("xclip", &["-selection", "clipboard", "-o"]),
            ("xsel", &["--clipboard", "--output"]),
        ]
    };
    for (program, args) in candidates {
        let asked = Command::new(program).args(*args).stdin(Stdio::null()).stderr(Stdio::null()).output();
        if let Ok(output) = asked
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            return Ok(text.trim_start_matches('\u{feff}').to_owned());
        }
    }
    Err("the clipboard could not be read".to_owned())
}

/// words from outside, as the composer takes them: plain newlines, and no control
/// characters, which a terminal would act on rather than show
pub fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ")
        .chars()
        .filter(|ch| *ch == '\n' || !ch.is_control())
        .collect()
}

/// the editor this machine is set up with
pub fn editor() -> String {
    ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.to_owned())
}

/// an editor setting as a program and the words after it
///
/// `code --wait` is a program and a word. a path with spaces in it is one program, whether
/// or not somebody thought to put quotes round it
fn split(editor: &str) -> (String, Vec<String>) {
    let editor = editor.trim();
    if Path::new(editor).is_file() {
        return (editor.to_owned(), Vec::new());
    }
    let (program, rest) = match editor.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        Some((program, rest)) => (program, rest),
        None => editor.split_once(' ').unwrap_or((editor, "")),
    };
    (program.to_owned(), rest.split_whitespace().map(str::to_owned).collect())
}

/// open `draft` in `editor`, wait for it to be closed, and give back what was saved
pub fn edit(draft: &str, editor: &str) -> Result<String, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("janem-{}-{stamp}.md", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| file.write_all(draft.as_bytes()));
    if let Err(err) = written {
        return Err(format!("could not write the draft to a file: {err}"));
    }
    let (program, args) = split(editor);
    let run = |program: &str| Command::new(program).args(&args).arg(&path).status();
    let mut ran = run(&program);
    // an editor on windows is often a script, and only a whole name finds one
    if cfg!(windows) && matches!(&ran, Err(err) if err.kind() == std::io::ErrorKind::NotFound) {
        ran = run(&format!("{program}.cmd"));
    }
    let out = match ran {
        Ok(status) if status.success() => std::fs::read_to_string(&path)
            .map(|text| clean(&text).trim_end_matches('\n').to_owned())
            .map_err(|err| format!("could not read the draft back: {err}")),
        Ok(_) => Err(format!("{program} gave up, so the draft is as it was")),
        Err(_) => Err(format!("{program} would not start: set EDITOR to the one you use")),
    };
    let _ = std::fs::remove_file(&path);
    out
}

/// play a link in the player named, or in whatever opens links when there is no such
/// program, and say which it was
pub fn play(player: &str, url: &str) -> String {
    // only ever a web address, so nothing said in a message can become an argument
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return "that is not something a player can open".to_owned();
    }
    let (program, args) = split(player);
    let ran = Command::new(&program)
        .args(&args)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match ran {
        Ok(_) => format!("playing in {program}"),
        Err(_) => match open(url) {
            Ok(()) => format!("no {program} here, so the browser has it. player in the config names another"),
            Err(why) => why,
        },
    }
}

/// hand a link or a file to whatever opens it
pub fn open(target: &str) -> Result<(), String> {
    let link = target.starts_with("https://") || target.starts_with("http://");
    if !link && !Path::new(target).exists() {
        return Err("that file is not on this machine any more".to_owned());
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("could not open that: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_setting_can_carry_words_or_a_path_with_spaces() {
        assert_eq!(split("vi"), ("vi".to_owned(), Vec::new()));
        assert_eq!(split("code --wait"), ("code".to_owned(), vec!["--wait".to_owned()]));
        assert_eq!(
            split("\"C:\\Program Files\\Ed\\ed.exe\" -n"),
            ("C:\\Program Files\\Ed\\ed.exe".to_owned(), vec!["-n".to_owned()])
        );
    }

    #[test]
    fn words_from_outside_lose_what_a_terminal_would_act_on() {
        assert_eq!(clean("one\r\ntwo\rthree\u{1b}[31m\tx"), "one\ntwo\nthree[31m    x");
    }

    #[test]
    fn a_draft_goes_through_an_editor_and_comes_back() {
        // a program that reads the file and changes nothing is the smallest editor there is
        let quiet = if cfg!(windows) { "attrib" } else { "true" };
        assert_eq!(edit("two\nlines", quiet), Ok("two\nlines".to_owned()));
        let said = edit("kept", "no-such-editor-anywhere").unwrap_err();
        assert!(said.contains("set EDITOR"), "{said}");
    }

    #[test]
    fn a_file_that_is_gone_says_so_and_is_not_handed_over() {
        assert!(open("C:/no/such/file.png").unwrap_err().contains("not on this machine"));
        assert!(open("javascript:alert(1)").is_err());
    }
}
