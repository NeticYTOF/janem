//! Config: one TOML file, every field optional, unknown keys ignored.
//!
//! The backend reads the connection and cache settings. The `[ui]` section is
//! parsed but left alone: it belongs to the interface crate, and the backend must
//! not care what a colour is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// the default gateway url, encoding json
pub const DEFAULT_GATEWAY: &str = "wss://gateway.discord.gg/?v=10&encoding=json";
/// the default rest base
pub const DEFAULT_API: &str = "https://discord.com/api/v10";

/// the whole config file
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// websocket url
    pub gateway_url: String,
    /// rest base url
    pub api_base: String,
    /// log filter, same syntax as RUST_LOG
    pub log_level: String,
    /// where the cache lives; defaults to the platform config dir
    pub cache_dir: Option<PathBuf>,
    /// how many messages to keep per channel in memory
    pub messages_per_channel: usize,
    /// presence to set after identify
    pub presence: Presence,
    /// the interface's own settings; the backend never reads inside
    pub ui: toml::Value,
    /// which microphone and speaker a call should use
    pub voice: VoiceConfig,
    /// show what other programs on this machine say they are doing
    pub rich_presence: bool,
    /// who translates a message when asked
    pub translate: TranslateConfig,
}

/// a translation service, and the language to get back
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateConfig {
    /// the whole address to post to
    pub url: String,
    /// its key, when it wants one
    pub key: String,
    /// a two letter language, english when empty
    pub to: String,
}

/// the sound devices a call should use. empty means the system default, which is what
/// most people want and what the machine will pick on its own.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceConfig {
    /// the microphone, by the name `janem devices` prints
    pub input: Option<String>,
    /// the speaker, by the name `janem devices` prints
    pub output: Option<String>,
}

/// what to appear as
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Presence {
    /// online, idle, dnd or invisible
    pub status: String,
    /// the custom status text, when there is one
    pub activity: Option<String>,
}

impl Default for Presence {
    fn default() -> Self {
        Self { status: "online".to_owned(), activity: None }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            gateway_url: DEFAULT_GATEWAY.to_owned(),
            api_base: DEFAULT_API.to_owned(),
            log_level: "info".to_owned(),
            cache_dir: None,
            messages_per_channel: crate::state::MESSAGES_PER_CHANNEL,
            presence: Presence::default(),
            ui: toml::Value::Table(Default::default()),
            voice: VoiceConfig::default(),
            rich_presence: false,
            translate: TranslateConfig::default(),
        }
    }
}

impl Config {
    /// read a config file. a missing file is not an error: defaults are valid.
    pub fn load(path: &Path) -> Result<Self, Error> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| Error::Internal(format!("config {}: {e}", path.display())))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(Error::Io(err)),
        }
    }

    /// where the config lives on this platform
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("janem").join("config.toml"))
    }

    /// the cache directory, created if it does not exist
    pub fn cache_path(&self) -> Result<PathBuf, Error> {
        let dir = match &self.cache_dir {
            Some(dir) => dir.clone(),
            None => dirs::config_dir()
                .map(|d| d.join("janem").join("cache"))
                .ok_or_else(|| Error::Internal("no config directory on this system".into()))?,
        };
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

/// a string as a toml value, quoted and escaped
///
/// the interface passes values it has just built, and a status line can hold a
/// quote or a backslash, so quoting is not left to whoever calls the patch
pub fn toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// write a few keys into one section of a config file, leaving the rest alone
///
/// a config someone edited by hand keeps its comments, its ordering and every
/// section this does not touch, because the surgery is line by line. `section` is
/// empty for a key at the top level. values are already toml, so a string comes
/// through [`toml_string`].
pub fn patch(path: &Path, section: &str, entries: &[(String, String)]) -> Result<(), Error> {
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(Error::Io(err)),
    };
    let patched = patch_text(&existing, section, entries);
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, patched)?;
    Ok(())
}

/// the line surgery behind [`patch`], split out so it is tested without a file
pub fn patch_text(text: &str, section: &str, entries: &[(String, String)]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header = if section.is_empty() { String::new() } else { format!("[{section}]") };

    // the body is the lines after the section header and before the next header,
    // or from the top to the first header when there is no section
    let (start, mut end) = if section.is_empty() {
        let end = lines
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .unwrap_or(lines.len());
        (0, end)
    } else {
        match lines.iter().position(|line| line.trim() == header) {
            Some(index) => {
                let end = lines[index + 1..]
                    .iter()
                    .position(|line| line.trim_start().starts_with('['))
                    .map(|offset| index + 1 + offset)
                    .unwrap_or(lines.len());
                (index + 1, end)
            }
            None => {
                // no such section yet, so it goes at the end after a blank line
                if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(header.clone());
                (lines.len(), lines.len())
            }
        }
    };

    for (key, value) in entries {
        let replacement = format!("{key} = {value}");
        let found = (start..end).find(|index| {
            let line = lines[*index].trim_start();
            line.strip_prefix(key.as_str())
                .map(|rest| rest.trim_start().starts_with('='))
                .unwrap_or(false)
        });
        match found {
            Some(index) => lines[index] = replacement,
            None => {
                lines.insert(end, replacement);
                end += 1;
            }
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_section_names_the_devices_a_call_should_use() {
        let config: Config = toml::from_str(
            "[voice]\ninput = \"Microphone Array\"\noutput = \"Speakers\"\n",
        )
        .expect("the config reads");
        assert_eq!(config.voice.input.as_deref(), Some("Microphone Array"));
        assert_eq!(config.voice.output.as_deref(), Some("Speakers"));
    }

    #[test]
    fn a_config_without_a_voice_section_uses_the_system_defaults() {
        let config: Config = toml::from_str("log_level = \"info\"\n").expect("the config reads");
        assert_eq!(config.voice.input, None);
        assert_eq!(config.voice.output, None);
    }

    #[test]
    fn a_patch_replaces_a_key_and_keeps_the_comments() {
        let before = "# my config\nlog_level = \"info\"\n\n[presence]\n# what i look like\nstatus = \"online\"\nactivity = \"shipping\"\n";
        let after = patch_text(before, "presence", &[("status".to_owned(), toml_string("idle"))]);
        assert!(after.contains("# my config"), "{after}");
        assert!(after.contains("# what i look like"), "{after}");
        assert!(after.contains("status = \"idle\""), "{after}");
        assert!(after.contains("activity = \"shipping\""), "{after}");
        assert!(after.contains("log_level = \"info\""), "{after}");
    }

    #[test]
    fn a_patch_adds_a_key_the_section_did_not_have() {
        let before = "[presence]\nstatus = \"online\"\n";
        let after = patch_text(before, "presence", &[("activity".to_owned(), toml_string("shipping"))]);
        assert!(after.contains("activity = \"shipping\""), "{after}");
        // inside the section, not after it
        assert!(after.find("activity").unwrap() > after.find("[presence]").unwrap(), "{after}");
    }

    #[test]
    fn a_patch_makes_the_section_when_it_is_missing() {
        let before = "log_level = \"info\"\n";
        let after = patch_text(before, "presence", &[("status".to_owned(), toml_string("dnd"))]);
        assert!(after.contains("[presence]"), "{after}");
        assert!(after.contains("status = \"dnd\""), "{after}");
        assert!(after.contains("log_level = \"info\""), "{after}");
        // and it parses as the config it was meant to be
        let config: Config = toml::from_str(&after).unwrap();
        assert_eq!(config.presence.status, "dnd");
        assert_eq!(config.log_level, "info");
    }

    #[test]
    fn a_top_level_key_is_written_above_the_first_section() {
        let before = "log_level = \"info\"\n\n[presence]\nstatus = \"online\"\n";
        let after = patch_text(before, "", &[("messages_per_channel".to_owned(), "500".to_owned())]);
        let config: Config = toml::from_str(&after).unwrap();
        assert_eq!(config.messages_per_channel, 500);
        assert_eq!(config.presence.status, "online");
    }

    #[test]
    fn a_value_with_quotes_and_slashes_survives_the_round_trip() {
        let text = patch_text("", "presence", &[("activity".to_owned(), toml_string("he said \"hi\" \\ bye"))]);
        let config: Config = toml::from_str(&text).unwrap();
        assert_eq!(config.presence.activity.as_deref(), Some("he said \"hi\" \\ bye"));
    }

    #[test]
    fn a_patch_writes_a_file_and_reads_back_as_a_config() {
        let dir = std::env::temp_dir().join(format!("janem-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        patch(&path, "presence", &[("status".to_owned(), toml_string("idle"))]).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.presence.status, "idle");
        // a second patch keeps the first
        patch(&path, "presence", &[("activity".to_owned(), toml_string("shipping"))]).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.presence.status, "idle");
        assert_eq!(config.presence.activity.as_deref(), Some("shipping"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn defaults_are_valid() {
        let config = Config::default();
        assert_eq!(config.gateway_url, DEFAULT_GATEWAY);
        assert_eq!(config.presence.status, "online");
    }

    #[test]
    fn a_partial_file_keeps_the_defaults() {
        let config: Config = toml::from_str("log_level = \"debug\"\n").unwrap();
        assert_eq!(config.log_level, "debug");
        assert_eq!(config.api_base, DEFAULT_API);
    }

    #[test]
    fn a_ui_section_is_kept_but_not_interpreted() {
        let config: Config = toml::from_str("[ui]\ntheme = \"dark\"\n").unwrap();
        assert_eq!(config.ui.get("theme").and_then(|v| v.as_str()), Some("dark"));
    }
}
