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

#[cfg(test)]
mod tests {
    use super::*;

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
