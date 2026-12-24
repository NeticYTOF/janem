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
    // what somebody copied is not for a test to read, and asking takes a second each time
    if cfg!(test) {
        return Ok(String::new());
    }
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

/// what a picture taken off the clipboard is called, until it is sent
const PASTED: &str = "janem-pasted-";

/// where a message too long to say is while it is sent as a file: a folder of its own, because
/// whoever gets it reads what the file is called
const SAID: &str = "janem-message-";

/// write a message out so that it can be sent as a file. two windows have one each
pub fn written_out(text: &str) -> std::io::Result<String> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let stamp = since.map_or(0, |since| since.as_millis());
    let folder = std::env::temp_dir().join(format!("{SAID}{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    let path = folder.join("message.txt");
    std::fs::write(&path, text)?;
    Ok(path.to_string_lossy().into_owned())
}

/// the files on the clipboard: the ones that were copied, or a picture that was, written out
/// so that it can be sent like any other file
pub fn clipboard_files() -> Vec<String> {
    if cfg!(test) {
        return Vec::new();
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0);
    let picture = std::env::temp_dir().join(format!("{PASTED}{stamp}.png"));
    let quiet = |command: &mut Command| {
        let asked = command.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        asked.status.success().then_some(asked.stdout)
    };
    if cfg!(windows) {
        // the place to write to goes in beside the script, never inside it
        let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
            Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
            $c=[Windows.Forms.Clipboard]; \
            if ($c::ContainsFileDropList()) { $c::GetFileDropList() } \
            elseif ($c::ContainsImage()) { \
            $c::GetImage().Save($env:JANEM_PICTURE, [Drawing.Imaging.ImageFormat]::Png); $env:JANEM_PICTURE }";
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script]).env("JANEM_PICTURE", &picture);
        let said = quiet(&mut command).unwrap_or_default();
        return files_in(&String::from_utf8_lossy(&said));
    }
    let bytes = if cfg!(target_os = "macos") {
        let mut command = Command::new("osascript");
        command.args([
            "-e", "on run argv",
            "-e", "set shot to the clipboard as «class PNGf»",
            "-e", "set out to open for access POSIX file (item 1 of argv) with write permission",
            "-e", "write shot to out",
            "-e", "close access out",
            "-e", "end run",
        ]);
        quiet(command.arg(&picture)).and_then(|_| std::fs::read(&picture).ok())
    } else {
        quiet(Command::new("wl-paste").args(["--type", "image/png"]))
            .or_else(|| quiet(Command::new("xclip").args(["-selection", "clipboard", "-t", "image/png", "-o"])))
    };
    // some of them answer with words when there is no picture
    let real = bytes.is_some_and(|bytes| bytes.starts_with(b"\x89PNG") && std::fs::write(&picture, bytes).is_ok());
    if real { vec![picture.to_string_lossy().into_owned()] } else { Vec::new() }
}

/// the files some words name, when that is all they do: a file dropped on a terminal arrives
/// as its path, with quotes round it if it needs them. one line that is anything else makes
/// the whole of it words
pub fn files_in(text: &str) -> Vec<String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let paths = lines.map(|line| {
        let quoted = ['"', '\''].iter().find_map(|mark| line.strip_prefix(*mark)?.strip_suffix(*mark));
        let path = Path::new(quoted.unwrap_or(line));
        // only a whole path, or a word that happens to be the name of a file here would go
        (path.is_absolute() && path.is_file()).then(|| path.to_string_lossy().into_owned())
    });
    paths.collect::<Option<Vec<String>>>().unwrap_or_default()
}

/// a picture or a message that was only written out to be sent is not kept once it has been
pub fn drop_pasted(path: &str) {
    let path = Path::new(path);
    let folder = path.parent().filter(|folder| folder.parent() == Some(std::env::temp_dir().as_path()));
    if let Some(folder) = folder
        && folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with(SAID))
    {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir(folder);
    }
    let ours = path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(PASTED));
    if ours && path.parent() == Some(std::env::temp_dir().as_path()) {
        let _ = std::fs::remove_file(path);
    }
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

/// what an editor saved, in whichever way it writes words down. a letter that cannot be read is
/// one letter, and not a reason to lose the rest
fn words(bytes: &[u8]) -> String {
    let text = match bytes.strip_prefix(b"\xff\xfe") {
        Some(wide) => {
            let units: Vec<u16> = wide.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.trim_start_matches('\u{feff}').to_owned()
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
        Ok(status) if status.success() => std::fs::read(&path)
            .map(|bytes| clean(&words(&bytes)).trim_end_matches('\n').to_owned())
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
    fn words_that_only_name_files_are_the_files() {
        let one = std::env::temp_dir().join(format!("janem drop {}.txt", std::process::id()));
        std::fs::write(&one, "x").unwrap();
        let path = one.to_string_lossy().into_owned();
        assert_eq!(files_in(&path), [path.clone()]);
        assert_eq!(files_in(&format!("\"{path}\"\r\n'{path}'\n")), [path.clone(), path.clone()]);
        assert!(files_in(&format!("look at {path}")).is_empty(), "that is a sentence");
        assert!(files_in(&format!("{path}\nand this")).is_empty(), "and so is this");
        assert!(files_in("Cargo.toml").is_empty(), "a word that is also a file here is a word");
        assert!(files_in("").is_empty());
        drop_pasted(&path);
        assert!(one.exists(), "only what was written out for a paste is taken away");
        std::fs::remove_file(&one).unwrap();
    }

    #[test]
    fn a_draft_goes_through_an_editor_and_comes_back() {
        // a program that reads the file and changes nothing is the smallest editor there is
        let quiet = if cfg!(windows) { "attrib" } else { "true" };
        assert_eq!(edit("two\nlines", quiet), Ok("two\nlines".to_owned()));
        let said = edit("kept", "no-such-editor-anywhere").unwrap_err();
        assert!(said.contains("set EDITOR"), "{said}");
    }

    #[cfg(windows)]
    #[test]
    fn a_draft_is_not_lost_to_how_an_editor_saved_it() {
        let folder = std::env::temp_dir().join(format!("janem-editor-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (saved, editor) = (folder.join("saved"), folder.join("editor.cmd"));
        std::fs::write(&editor, format!("@copy /y \"{}\" %1 >nul", saved.display())).unwrap();
        let wide: Vec<u8> = "\u{feff}/shrug é".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let came: Vec<_> = [&b"\xef\xbb\xbf/shrug \xc3\xa9\r\n"[..], &wide, b"caf\xe9 today"]
            .map(|bytes| {
                std::fs::write(&saved, bytes).unwrap();
                edit("before", editor.to_str().unwrap())
            })
            .into();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(came, [Ok("/shrug é".to_owned()), Ok("/shrug é".to_owned()), Ok("caf\u{fffd} today".to_owned())]);
    }

    #[test]
    fn a_file_that_is_gone_says_so_and_is_not_handed_over() {
        assert!(open("C:/no/such/file.png").unwrap_err().contains("not on this machine"));
        assert!(open("javascript:alert(1)").is_err());
    }
}
