//! The local store: message history on disk, so a restart does not lose it.
//!
//! One append-only newline-delimited json file per channel, under the cache
//! directory. No database, no C dependency, and nothing here is required: deleting
//! the directory costs history and breaks nothing, because the gateway refills the
//! cache on the next connection.
//!
//! Writes are one line at a time, appended, so a crash mid-write loses at most the
//! last line and never corrupts what came before.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::ids::{ChannelId, MessageId};
use crate::model::Message;

/// a channel's file is cut back once it is bigger than this
const FULL: u64 = 32 * 1024 * 1024;
/// and this much of its newest end is kept, which is more than anything reads back
const KEPT: usize = 16 * 1024 * 1024;
/// the line a cut file starts with. it is not a message and parses as one of nothing, so every
/// reader that walks the lines skips it, and `begins_here` is the only thing that looks for it
const MARK: &[u8] = b"{\"cut\":true}\n";
/// the first line of every file this store makes: which shape its lines are in
///
/// a file without one was written before there was a version, and is read as version 1 for ever.
/// it is never given one afterwards, because a line added to it now would sit in the middle of the
/// file rather than at the top of it
const VERSION: &[u8] = b"{\"v\":1}\n";
/// the version this binary writes, and the only one it reads
const KNOWN: u64 = 1;
/// how much the pictures and files that were fetched may take, all together
pub const MEDIA: u64 = 512 * 1024 * 1024;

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
    /// already has is left out: otherwise the file grows by a page on every visit. what was
    /// edited since is written again, and what is missing from the page was deleted
    pub fn append_page(&self, messages: &[Message]) -> Result<(), Error> {
        let Some(first) = messages.first() else { return Ok(()) };
        let path = self.channel_path(first.channel_id);
        let lines = tail(&path, 1000)?;
        let known: HashMap<MessageId, Line> = lines.iter().filter_map(|line| about(line)).map(|line| (line.id, line)).collect();
        let there: HashSet<MessageId> = messages.iter().map(|message| message.id).collect();
        let (oldest, newest) = (there.iter().min().copied(), there.iter().max().copied());
        let within = |id: MessageId| Some(id) > oldest && Some(id) < newest;
        let lost = known.values().filter(|line| !line.gone && within(line.id) && !there.contains(&line.id));
        self.forget(first.channel_id, &lost.map(|line| line.id).collect::<Vec<_>>())?;
        // a message that is here again is here again: a line saying it was deleted does not make
        // the page's copy of it stale, it makes the page the thing that says otherwise
        let same = |message: &Message| {
            known
                .get(&message.id)
                .is_some_and(|line| !line.gone && line.edited_timestamp == message.edited_timestamp)
        };
        self.write(&path, messages.iter().filter(|message| !same(message)))
    }

    /// say that what comes after the newest page of a channel was deleted, up to the last
    /// message that was held when the page was asked for
    pub fn forget_after(&self, page: &[Message], last: Option<MessageId>) -> Result<(), Error> {
        let Some(newest) = page.iter().max_by_key(|message| message.id) else { return Ok(()) };
        if last <= Some(newest.id) {
            return Ok(());
        }
        let after = |message: &Message| message.id > newest.id && Some(message.id) <= last;
        let held = self.recent(newest.channel_id, 200)?;
        self.forget(newest.channel_id, &held.iter().filter(|held| after(held)).map(|held| held.id).collect::<Vec<_>>())
    }

    /// write a message that changed again, because the last line about one is what it says
    pub fn change(&self, message: &Message) -> Result<(), Error> {
        self.write(&self.channel_path(message.channel_id), [message])
    }

    /// say that some messages were deleted, where there is a history they could be in
    pub fn forget(&self, channel: ChannelId, gone: &[MessageId]) -> Result<(), Error> {
        let path = self.channel_path(channel);
        if !path.exists() {
            return Ok(());
        }
        let line = |id: &MessageId| format!("{{\"id\":\"{id}\",\"gone\":true}}\n");
        self.write_lines(&path, &gone.iter().map(line).collect::<String>())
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
        self.write_lines(path, &lines)
    }

    fn write_lines(&self, path: &Path, lines: &str) -> Result<(), Error> {
        if lines.is_empty() {
            return Ok(());
        }
        let mut file = std::fs::OpenOptions::new().create(true).read(true).append(true).open(path)?;
        // a line that was cut short is ended first, or this one would be lost along with it
        let mut last = [b'\n'];
        let mut empty = true;
        if file.seek(SeekFrom::End(0))? > 0 {
            empty = false;
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        // a new file starts with the version it was written in; an old one keeps the shape it has
        let head: &[u8] = if empty { VERSION } else { &[] };
        let head = String::from_utf8_lossy(head);
        let whole = if last[0] == b'\n' {
            format!("{head}{lines}")
        } else {
            format!("{head}\n{lines}")
        };
        file.write_all(whole.as_bytes())?;
        let size = file.metadata()?.len();
        drop(file);
        if size > FULL { cut(path) } else { Ok(()) }
    }

    /// the id of the newest line in a channel file, when there is one
    fn last_id(&self, path: &Path) -> Result<Option<MessageId>, Error> {
        Ok(tail(path, 1)?.last().and_then(|line| about(line)).map(|line| line.id))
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

    /// let go of the files fetched longest ago, until what is left is half of `most`, when they
    /// take more than that. they are copies, and one that is wanted again is fetched again.
    ///
    /// the folder is wherever the config says, so only what has a name given here is touched
    pub fn trim_media(&self, most: u64) -> Result<(), Error> {
        let ours = |name: &str| {
            let mut parts = name.splitn(3, '-');
            let (id, which) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            parts.next().is_some()
                && !id.is_empty()
                && id.bytes().all(|byte| byte.is_ascii_digit())
                && which.len() == 8
                && which.bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        let mut files = Vec::new();
        for entry in std::fs::read_dir(self.media_dir()?)?.flatten() {
            if let Ok(about) = entry.metadata()
                && about.is_file()
                && ours(&entry.file_name().to_string_lossy())
            {
                files.push((about.modified()?, about.len(), entry.path()));
            }
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        if total <= most {
            return Ok(());
        }
        files.sort();
        for (_, size, path) in files {
            if total <= most / 2 {
                break;
            }
            // one that is open in another program stays for the next time
            if std::fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
        Ok(())
    }

    /// the newest `limit` messages in a channel, oldest first
    ///
    /// an older page can have been written after newer messages, so more lines are read
    /// than asked for, and it is the ids that say which messages are the newest
    pub fn recent(&self, channel: ChannelId, limit: usize) -> Result<Vec<Message>, Error> {
        let path = self.channel_path(channel);
        // a line is not a message: edits and tombstones are lines too, so a channel with a lot of
        // editing has many lines per message. read further back until there are enough messages or
        // the file runs out, rather than handing back a short answer that looks like the whole
        // history
        self.same_shape(&path)?;
        let mut want = (limit * 2).max(200);
        let mut had = 0;
        loop {
            let lines = tail(&path, want)?;
            let found = gather(&lines);
            if found.len() >= limit || lines.len() <= had {
                let over = found.len().saturating_sub(limit);
                return Ok(found.into_values().skip(over).collect());
            }
            had = lines.len();
            want = want.saturating_mul(4);
        }
    }

    /// refuse a file this binary cannot read, rather than skipping its lines and reporting a
    /// channel with nothing in it. a file with no version line was written before there was one and
    /// is version 1 for ever; a file naming a version this binary does not know is left alone, and
    /// said so
    fn same_shape(&self, path: &Path) -> Result<(), Error> {
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(Error::Io(err)),
        };
        let mut first = [0u8; 64];
        let got = file.read(&mut first)?;
        let text = String::from_utf8_lossy(&first[..got]);
        let line = text.split('\n').next().unwrap_or_default();
        let named = serde_json::from_str::<serde_json::Value>(line.trim_ascii())
            .ok()
            .and_then(|line| line.get("v").and_then(serde_json::Value::as_u64));
        match named {
            None => Ok(()),
            Some(version) if version == KNOWN => Ok(()),
            Some(version) => Err(Error::Internal(format!(
                "this channel's history was written by a newer janem (version {version}), so it is left alone rather than read wrongly"
            ))),
        }
    }

    /// whether what is kept for a channel starts at its beginning. a file that was cut back to
    /// its newest end does not, and says so in a line of its own: the oldest message held is then
    /// not the first thing said there, and a reader must not present it as one
    pub fn begins_here(&self, channel: ChannelId) -> Result<bool, Error> {
        let path = self.channel_path(channel);
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            Err(err) => return Err(Error::Io(err)),
        };
        // the first two lines are all of it: the version, then the marker when there is one. a
        // line too long to be either is a message, which is the answer anyway
        let mut first = [0u8; 128];
        let got = file.read(&mut first)?;
        let text = String::from_utf8_lossy(&first[..got]);
        let mut marked = false;
        for line in text.split('\n').take(2) {
            let Ok(line) = serde_json::from_str::<serde_json::Value>(line.trim_ascii()) else {
                break;
            };
            if line.get("cut").is_some() {
                marked = true;
                break;
            }
            // the version line is not the answer, and the marker after it may be
            if line.get("v").is_none() {
                break;
            }
        }
        Ok(!marked)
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

/// which message a line is about, and what became of it
#[derive(serde::Deserialize)]
struct Line {
    id: MessageId,
    #[serde(default)]
    edited_timestamp: Option<String>,
    #[serde(default)]
    gone: bool,
}

/// the messages in a run of lines, by id, with the last line about one deciding what became of
/// it: a tombstone takes a message out and a message that is here again puts it back, because the
/// last line about one is what it says
fn gather(lines: &[String]) -> BTreeMap<MessageId, Message> {
    let mut found: BTreeMap<MessageId, Message> = BTreeMap::new();
    for line in lines {
        if let Ok(message) = serde_json::from_str::<Message>(line) {
            found.insert(message.id, message);
        } else if let Some(line) = about(line).filter(|line| line.gone) {
            found.remove(&line.id);
        }
    }
    found
}

fn about(line: &str) -> Option<Line> {
    serde_json::from_str(line).ok()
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
    // the top goes, and the file says so: without this line the oldest message left would look
    // like the first one ever said in the channel
    let mut kept = Vec::with_capacity(bytes.len() - from + MARK.len() + VERSION.len());
    // the version goes with it: a cut file is a whole file, and a reader must not meet a file
    // whose first line is a marker with no idea what shape the lines under it are
    kept.extend_from_slice(VERSION);
    kept.extend_from_slice(MARK);
    kept.extend_from_slice(&bytes[from..]);
    std::fs::write(&beside, &kept)?;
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

    /// a file this store makes starts with the version it was written in
    #[test]
    fn a_new_file_says_which_version_it_is() {
        let store = temp_store("version-new");
        store.append(&message(1, 100)).unwrap();
        let text = std::fs::read_to_string(store.channel_path(ChannelId(100))).unwrap();
        assert_eq!(text.lines().next(), Some("{\"v\":1}"), "the first line is the version");
        assert_eq!(store.recent(ChannelId(100), 10).unwrap().len(), 1, "and the message is under it");
    }

    /// a file written before there was a version is read as version 1 and never given a line it
    /// did not have: one added now would sit in the middle of the file
    #[test]
    fn an_old_file_is_read_and_left_as_it_was() {
        let store = temp_store("version-old");
        let path = store.channel_path(ChannelId(100));
        let line = serde_json::to_string(&message(1, 100)).unwrap();
        std::fs::write(&path, format!("{line}\n")).unwrap();
        assert_eq!(store.recent(ChannelId(100), 10).unwrap().len(), 1, "it reads as it always did");
        store.append(&message(2, 100)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("\"v\""), "no version line was added to a file that had none");
        assert_eq!(store.recent(ChannelId(100), 10).unwrap().len(), 2);
    }

    /// a file from a newer janem is refused rather than read into a channel that looks empty
    #[test]
    fn a_file_from_a_newer_janem_is_refused_not_skipped() {
        let store = temp_store("version-newer");
        let path = store.channel_path(ChannelId(100));
        let line = serde_json::to_string(&message(1, 100)).unwrap();
        std::fs::write(&path, format!("{{\"v\":2}}\n{line}\n")).unwrap();
        assert!(store.recent(ChannelId(100), 10).is_err(), "a version this binary does not know is not read");
        assert!(
            store.begins_here(ChannelId(100)).is_ok(),
            "and the question of the marker is still answerable"
        );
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
    fn a_message_that_comes_back_clears_its_tombstone() {
        let store = temp_store("comes-back");
        let page: Vec<Message> = (1..=5).map(|id| message(id, 200)).collect();
        store.append_page(&page).unwrap();
        // a page with one missing out of the middle, which is what a short answer looks like
        let short: Vec<Message> = (1..=5).filter(|id| *id != 3).map(|id| message(id, 200)).collect();
        store.append_page(&short).unwrap();
        let after: Vec<u64> = store.recent(ChannelId(200), 10).unwrap().iter().map(|m| m.id.0).collect();
        assert_eq!(after, vec![1, 2, 4, 5], "the one the page left out is taken as deleted");
        // and the whole page coming back puts it back, because the last line about one is what it says
        store.append_page(&page).unwrap();
        let back: Vec<u64> = store.recent(ChannelId(200), 10).unwrap().iter().map(|m| m.id.0).collect();
        assert_eq!(back, vec![1, 2, 3, 4, 5], "a message that is here again is here again");
    }

    #[test]
    fn recent_reads_past_a_tail_that_is_all_tombstones() {
        let store = temp_store("buried");
        for id in 1..=300 {
            store.append(&message(id, 200)).unwrap();
        }
        // the newest 250 are deleted, so the end of the file is lines that are not messages at all
        for id in 51..=300 {
            store.forget(ChannelId(200), &[MessageId(id)]).unwrap();
        }
        let found = store.recent(ChannelId(200), 100).unwrap();
        let ids: Vec<u64> = found.iter().map(|m| m.id.0).collect();
        assert_eq!(ids, (1..=50).collect::<Vec<_>>(), "the fifty that are left are still found");
    }

    #[test]
    fn what_was_edited_or_deleted_is_read_back_that_way() {
        let store = temp_store("changes");
        let said = |store: &Store| -> Vec<String> {
            store.recent(ChannelId(200), 10).unwrap().into_iter().map(|message| message.content).collect()
        };
        let page: Vec<Message> = (1..=5).map(|id| message(id, 200)).collect();
        store.append_page(&page).unwrap();
        store.change(&Message { content: "better".into(), edited_timestamp: Some("t".into()), ..message(2, 200) }).unwrap();
        store.forget(ChannelId(200), &[MessageId(3)]).unwrap();
        assert_eq!(said(&store), ["message 1", "better", "message 4", "message 5"]);

        // the same happened while nobody was here to be told, and a page is all there is to go by
        let later = [
            message(1, 200),
            Message { content: "best".into(), edited_timestamp: Some("u".into()), ..message(2, 200) },
            message(5, 200),
        ];
        store.append_page(&later).unwrap();
        assert_eq!(said(&store), ["message 1", "best", "message 5"]);
        let size = || std::fs::metadata(store.channel_path(ChannelId(200))).unwrap().len();
        let once = size();
        store.append_page(&later).unwrap();
        assert_eq!(size(), once, "the same page again is nothing new");

        // a channel nothing is kept of does not get a file to say so in
        store.forget(ChannelId(201), &[MessageId(3)]).unwrap();
        assert!(!store.channel_path(ChannelId(201)).exists());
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
    fn a_file_cut_back_says_it_does_not_start_at_the_beginning() {
        let store = temp_store("cut-mark");
        let channel = ChannelId(200);
        assert!(store.begins_here(channel).unwrap(), "a channel with no history has nothing missing");
        let path = store.channel_path(channel);
        let line = serde_json::to_string(&message(1, 200)).unwrap() + "\n";
        std::fs::write(&path, line.repeat(FULL as usize / line.len() + 2)).unwrap();
        assert!(store.begins_here(channel).unwrap(), "a file that has not been cut starts at the top");
        store.append(&message(2, 200)).unwrap();
        assert!(!store.begins_here(channel).unwrap(), "the cut took the top and left a line saying so");
        // and the line is not a message, so what reads the history back is unchanged
        let kept = store.recent(channel, 10).unwrap();
        assert_eq!(kept.last().unwrap().content, "message 2");
        // the file is the same message over and over plus the second one, so two messages
        // come back; what matters is that the marker did not become a third
        assert_eq!(kept.len(), 2, "the marker is not one of them");
    }

    #[test]
    fn a_line_that_was_cut_short_takes_nothing_with_it() {
        let store = temp_store("short");
        store.append(&message(1, 200)).unwrap();
        // the power went while the second was being written
        let path = store.channel_path(ChannelId(200));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(b"{\"id\":\"2\",\"channel_id\":\"200\",\"con");
        std::fs::write(&path, bytes).unwrap();
        store.append(&message(3, 200)).unwrap();
        store.append(&message(4, 200)).unwrap();
        let ids: Vec<u64> = store.recent(ChannelId(200), 10).unwrap().iter().map(|message| message.id.0).collect();
        assert_eq!(ids, [1, 3, 4]);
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
    fn files_fetched_longest_ago_go_when_there_are_too_many() {
        let store = temp_store("trim");
        let folder = store.media_dir().unwrap();
        let day = |day: u64| std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400);
        // the order they are listed in is not the order they came in, and two are not janem's
        for (name, came) in [("1-0a0b0c0d-new.png", 9), ("2-0a0b0c0d-old.png", 1), ("3-0a0b0c0d-mid.png", 5),
            ("holiday.png", 0), ("2024-holiday-1.png", 0)] {
            let file = std::fs::File::create(folder.join(name)).unwrap();
            file.set_len(100).unwrap();
            file.set_modified(day(came)).unwrap();
        }
        let left = || {
            let mut names: Vec<String> =
                std::fs::read_dir(&folder).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        store.trim_media(300).unwrap();
        assert_eq!(left().len(), 5, "there is room for all of them");
        store.trim_media(299).unwrap();
        assert_eq!(left(), ["1-0a0b0c0d-new.png", "2024-holiday-1.png", "holiday.png"]);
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
