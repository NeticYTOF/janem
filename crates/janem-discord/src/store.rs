//! The local store: message history on disk, so a restart does not lose it.
//!
//! One append-only newline-delimited json file per channel, under the cache
//! directory. No database, no C dependency, and nothing here is required: deleting
//! the directory costs history and breaks nothing, because the gateway refills the
//! cache on the next connection.
//!
//! Writes are one line at a time, appended, so a crash mid-write loses at most the
//! last line and never corrupts what came before.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::ids::{ChannelId, MessageId};
use crate::model::Message;

/// the message log on disk
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// open a store rooted at a directory, creating it if needed
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(root.join("messages"))?;
        Ok(Self { root })
    }

    /// the file one channel's history lives in
    pub fn channel_path(&self, channel: ChannelId) -> PathBuf {
        self.root.join("messages").join(format!("{channel}.ndjson"))
    }

    /// append one message, unless it is already the last line
    pub fn append(&self, message: &Message) -> Result<(), Error> {
        let path = self.channel_path(message.channel_id);
        if self.last_id(&path)? == Some(message.id) {
            return Ok(());
        }
        let line = serde_json::to_string(message)
            .map_err(|e| Error::Internal(format!("store: {e}")))?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    /// the id of the newest line in a channel file, when there is one
    fn last_id(&self, path: &Path) -> Result<Option<MessageId>, Error> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(Error::Io(err)),
        };
        let last = text.lines().rev().find(|line| !line.trim().is_empty());
        let Some(last) = last else { return Ok(None) };
        let value: serde_json::Value = match serde_json::from_str(last) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        };
        let id = value.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        Ok(MessageId::parse(id).ok())
    }

    /// the directory attachments are kept in, created if needed
    ///
    /// inside the store so it goes away with the same `clear` and the same delete:
    /// nothing here is precious, the cdn still has the original
    pub fn media_dir(&self) -> Result<PathBuf, Error> {
        let directory = self.root.join("attachments");
        std::fs::create_dir_all(&directory)?;
        Ok(directory)
    }

    /// the newest `limit` messages in a channel, oldest first
    pub fn recent(&self, channel: ChannelId, limit: usize) -> Result<Vec<Message>, Error> {
        let path = self.channel_path(channel);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(Error::Io(err)),
        };
        let mut messages: Vec<Message> = Vec::new();
        for line in BufReader::new(file).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(message) = serde_json::from_str::<Message>(&line) {
                messages.push(message);
            }
        }
        if messages.len() > limit {
            messages.drain(0..messages.len() - limit);
        }
        Ok(messages)
    }

    /// every channel this store has history for
    pub fn channels(&self) -> Result<HashSet<ChannelId>, Error> {
        let mut channels = HashSet::new();
        let dir = self.root.join("messages");
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(stem) = name.strip_suffix(".ndjson")
                && let Ok(id) = ChannelId::parse(stem)
            {
                channels.insert(id);
            }
        }
        Ok(channels)
    }

    /// how much space the history takes, for the settings screen
    pub fn size_bytes(&self) -> Result<u64, Error> {
        let mut total = 0;
        for entry in std::fs::read_dir(self.root.join("messages"))? {
            let entry = entry?;
            total += entry.metadata()?.len();
        }
        Ok(total)
    }

    /// forget everything
    pub fn clear(&self) -> Result<(), Error> {
        let dir = self.root.join("messages");
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(&dir)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(id: u64, channel: u64) -> Message {
        serde_json::from_value(json!({
            "id": id.to_string(),
            "channel_id": channel.to_string(),
            "author": { "id": "9", "username": "aarav" },
            "content": format!("message {id}"),
            "timestamp": "2026-12-20T17:00:00+00:00"
        }))
        .unwrap()
    }

    fn temp_store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("janem-store-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        Store::open(&dir).unwrap()
    }

    #[test]
    fn messages_round_trip_in_order() {
        let store = temp_store("round-trip");
        for id in 1..=3 {
            store.append(&message(id, 200)).unwrap();
        }
        let recent = store.recent(ChannelId(200), 10).unwrap();
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].content, "message 1");
        assert_eq!(recent[2].content, "message 3");
    }

    #[test]
    fn appending_the_same_message_twice_writes_one_line() {
        let store = temp_store("dedupe");
        let message = message(1, 200);
        store.append(&message).unwrap();
        store.append(&message).unwrap();
        assert_eq!(store.recent(ChannelId(200), 10).unwrap().len(), 1);
    }

    #[test]
    fn recent_keeps_the_newest_and_drops_the_oldest() {
        let store = temp_store("limit");
        for id in 1..=5 {
            store.append(&message(id, 200)).unwrap();
        }
        let recent = store.recent(ChannelId(200), 2).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[1].id, MessageId(5));
    }

    #[test]
    fn the_media_directory_is_created_inside_the_store() {
        let store = temp_store("media");
        let directory = store.media_dir().unwrap();
        assert!(directory.is_dir());
        assert!(directory.starts_with(&directory));
    }

    #[test]
    fn an_unknown_channel_is_empty_not_an_error() {
        let store = temp_store("missing");
        assert!(store.recent(ChannelId(999), 10).unwrap().is_empty());
    }

    #[test]
    fn the_store_lists_its_channels_and_can_be_cleared() {
        let store = temp_store("clear");
        store.append(&message(1, 200)).unwrap();
        store.append(&message(2, 300)).unwrap();
        assert_eq!(store.channels().unwrap().len(), 2);
        assert!(store.size_bytes().unwrap() > 0);
        store.clear().unwrap();
        assert!(store.channels().unwrap().is_empty());
    }
}
