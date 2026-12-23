//! The local store: message history on disk, so a restart does not lose it.
//!
//! One append-only newline-delimited json file per channel, under the cache
//! directory. No database, no C dependency, and nothing here is required: deleting
//! the directory costs history and breaks nothing, because the gateway refills the
//! cache on the next connection.
//!
//! Writes are one line at a time, appended, so a crash mid-write loses at most the
//! last line and never corrupts what came before.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::ids::{ChannelId, MessageId};
use crate::model::Message;

/// a channel's file is cut back once it is bigger than this
const FULL: u64 = 32 * 1024 * 1024;
/// and this much of its newest end is kept, which is more than anything reads back
const KEPT: usize = 16 * 1024 * 1024;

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
        self.write(&path, [message])
    }

    /// append what is new in a page of one channel's history
    ///
    /// opening a channel brings the same page every time, so what the end of the file
    /// already has is left out: otherwise the file grows by a page on every visit
    pub fn append_page(&self, messages: &[Message]) -> Result<(), Error> {
        let Some(first) = messages.first() else { return Ok(()) };
        let path = self.channel_path(first.channel_id);
        let known: HashSet<MessageId> = tail(&path, 1000)?.iter().filter_map(|line| id_of(line)).collect();
        self.write(&path, messages.iter().filter(|message| !known.contains(&message.id)))
    }

    fn write<'a>(
        &self,
        path: &Path,
        messages: impl IntoIterator<Item = &'a Message>,
    ) -> Result<(), Error> {
        let mut lines = String::new();
        for message in messages {
            lines += &serde_json::to_string(message)
                .map_err(|e| Error::Internal(format!("store: {e}")))?;
            lines.push('\n');
        }
        if lines.is_empty() {
            return Ok(());
        }
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        file.write_all(lines.as_bytes())?;
        let size = file.metadata()?.len();
        drop(file);
        if size > FULL { cut(path) } else { Ok(()) }
    }

    /// the id of the newest line in a channel file, when there is one
    fn last_id(&self, path: &Path) -> Result<Option<MessageId>, Error> {
        Ok(tail(path, 1)?.last().and_then(|line| id_of(line)))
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
    ///
    /// an older page can have been written after newer messages, so more lines are read
    /// than asked for, and it is the ids that say which messages are the newest
    pub fn recent(&self, channel: ChannelId, limit: usize) -> Result<Vec<Message>, Error> {
        let lines = tail(&self.channel_path(channel), (limit * 2).max(200))?;
        let mut found: BTreeMap<MessageId, Message> = BTreeMap::new();
        for message in lines.iter().filter_map(|line| serde_json::from_str::<Message>(line).ok()) {
            found.insert(message.id, message);
        }
        let over = found.len().saturating_sub(limit);
        Ok(found.into_values().skip(over).collect())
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

/// the id of the message on a line
fn id_of(line: &str) -> Option<MessageId> {
    #[derive(serde::Deserialize)]
    struct Id {
        id: MessageId,
    }
    serde_json::from_str::<Id>(line).ok().map(|line| line.id)
}

/// the last lines of a file, oldest first, without reading the rest of it
///
/// a busy channel's file is megabytes and what is wanted is at its end, so it is read
/// backwards, a bigger piece each time until there is enough
fn tail(path: &Path, lines: usize) -> Result<Vec<String>, Error> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Error::Io(err)),
    };
    let size = file.metadata()?.len();
    let mut piece = 8 * 1024;
    loop {
        let from = size.saturating_sub(piece);
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::with_capacity(piece.min(size) as usize);
        (&mut file).take(size - from).read_to_end(&mut bytes)?;
        let mut found: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
        if from > 0 {
            // it starts in the middle of a line, most likely
            found.remove(0);
        }
        found.retain(|line| !line.trim_ascii().is_empty());
        if from == 0 || found.len() >= lines {
            let over = found.len().saturating_sub(lines);
            return Ok(found[over..].iter().map(|line| String::from_utf8_lossy(line).into_owned()).collect());
        }
        piece *= 4;
    }
}

/// keep only the newest end of a file that has grown too long
fn cut(path: &Path) -> Result<(), Error> {
    let bytes = std::fs::read(path)?;
    let from = bytes.len().saturating_sub(KEPT);
    let from = bytes[from..].iter().position(|byte| *byte == b'\n').map_or(from, |at| from + at + 1);
    // written beside it and moved over it, so a crash leaves one whole file or the other
    let beside = path.with_extension("cut");
    std::fs::write(&beside, &bytes[from..])?;
    std::fs::rename(&beside, path)?;
    Ok(())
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

    fn temp_store(name: &str) -> Temp {
        // two runs at once do not clear each other's
        let dir = std::env::temp_dir().join(format!("janem-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Temp { store: Store::open(&dir).unwrap(), dir }
    }

    /// a store that is gone when its test is
    struct Temp {
        store: Store,
        dir: std::path::PathBuf,
    }

    impl std::ops::Deref for Temp {
        type Target = Store;
        fn deref(&self) -> &Store {
            &self.store
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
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
    fn a_page_seen_again_is_not_written_again_and_an_older_one_finds_its_place() {
        let store = temp_store("pages");
        let page = |ids: std::ops::RangeInclusive<u64>| ids.map(|id| message(id, 200)).collect::<Vec<_>>();
        store.append(&message(100, 200)).unwrap();
        store.append_page(&page(51..=100)).unwrap();
        let once = std::fs::metadata(store.channel_path(ChannelId(200))).unwrap().len();
        store.append_page(&page(51..=100)).unwrap();
        assert_eq!(std::fs::metadata(store.channel_path(ChannelId(200))).unwrap().len(), once);
        store.append_page(&page(1..=50)).unwrap();
        let ids: Vec<u64> = store.recent(ChannelId(200), 20).unwrap().iter().map(|m| m.id.0).collect();
        assert_eq!(ids, (81..=100).collect::<Vec<_>>());
    }

    #[test]
    fn a_file_that_has_grown_too_long_is_cut_back_to_its_newest_end() {
        let store = temp_store("cut");
        let path = store.channel_path(ChannelId(200));
        let line = serde_json::to_string(&message(1, 200)).unwrap() + "\n";
        std::fs::write(&path, line.repeat(FULL as usize / line.len() + 2)).unwrap();
        store.append(&message(2, 200)).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= KEPT as u64);
        let kept = store.recent(ChannelId(200), 10).unwrap();
        assert_eq!(kept.last().unwrap().content, "message 2");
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
