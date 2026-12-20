//! Emoji, by shortcode.
//!
//! A chat client needs two things from emoji: a picker, and `:name:` completion in
//! the composer. Both read the same table, so a shortcode that completes is a
//! shortcode that exists in the picker.
//!
//! This is a hand-picked set of the ones people actually use in a work chat, not the
//! whole unicode catalogue: a picker nobody can find anything in is worse than a
//! short list. The table is data, so it grows without touching the rest.

/// one emoji: the shortcode people type and the glyph it becomes
pub struct Emoji {
    /// the shortcode, without colons
    pub name: &'static str,
    /// what gets inserted
    pub glyph: &'static str,
    /// a word for what it means, for the picker
    pub meaning: &'static str,
}

/// the table, roughly in order of how often a work chat uses them
pub const ALL: &[Emoji] = &[
    Emoji { name: "thumbsup", glyph: "👍", meaning: "yes, agreed" },
    Emoji { name: "thumbsdown", glyph: "👎", meaning: "no, disagreed" },
    Emoji { name: "ok", glyph: "🆗", meaning: "understood" },
    Emoji { name: "wave", glyph: "👋", meaning: "hello or bye" },
    Emoji { name: "pray", glyph: "🙏", meaning: "please, thanks" },
    Emoji { name: "fire", glyph: "🔥", meaning: "good" },
    Emoji { name: "eyes", glyph: "👀", meaning: "looking at it" },
    Emoji { name: "thinking", glyph: "🤔", meaning: "not sure" },
    Emoji { name: "shrug", glyph: "🤷", meaning: "no idea" },
    Emoji { name: "laugh", glyph: "😂", meaning: "funny" },
    Emoji { name: "joy", glyph: "😄", meaning: "happy" },
    Emoji { name: "cry", glyph: "😭", meaning: "bad news" },
    Emoji { name: "sad", glyph: "🙁", meaning: "unhappy" },
    Emoji { name: "angry", glyph: "😠", meaning: "not pleased" },
    Emoji { name: "heart", glyph: "❤️", meaning: "love" },
    Emoji { name: "star", glyph: "⭐", meaning: "favourite" },
    Emoji { name: "check", glyph: "✅", meaning: "done" },
    Emoji { name: "cross", glyph: "❌", meaning: "no" },
    Emoji { name: "warning", glyph: "⚠️", meaning: "careful" },
    Emoji { name: "bug", glyph: "🐛", meaning: "a bug" },
    Emoji { name: "rocket", glyph: "🚀", meaning: "shipped" },
    Emoji { name: "tada", glyph: "🎉", meaning: "celebrate" },
    Emoji { name: "coffee", glyph: "☕", meaning: "break" },
    Emoji { name: "beer", glyph: "🍺", meaning: "after work" },
    Emoji { name: "pizza", glyph: "🍕", meaning: "food" },
    Emoji { name: "cat", glyph: "🐈", meaning: "a cat" },
    Emoji { name: "dog", glyph: "🐕", meaning: "a dog" },
    Emoji { name: "skull", glyph: "💀", meaning: "it died" },
    Emoji { name: "100", glyph: "💯", meaning: "exactly" },
    Emoji { name: "salute", glyph: "🫡", meaning: "understood, sir" },
    Emoji { name: "clap", glyph: "👏", meaning: "well done" },
    Emoji { name: "point_up", glyph: "☝️", meaning: "this one" },
    Emoji { name: "point_down", glyph: "👇", meaning: "see below" },
    Emoji { name: "sweat", glyph: "😅", meaning: "nervous laugh" },
    Emoji { name: "sleep", glyph: "😴", meaning: "tired" },
    Emoji { name: "sparkles", glyph: "✨", meaning: "nice" },
    Emoji { name: "zap", glyph: "⚡", meaning: "fast" },
    Emoji { name: "wrench", glyph: "🔧", meaning: "fixing" },
    Emoji { name: "hammer", glyph: "🔨", meaning: "building" },
    Emoji { name: "lock", glyph: "🔒", meaning: "locked" },
    Emoji { name: "key", glyph: "🔑", meaning: "access" },
    Emoji { name: "package", glyph: "📦", meaning: "a release" },
    Emoji { name: "memo", glyph: "📝", meaning: "notes" },
    Emoji { name: "chart", glyph: "📈", meaning: "going up" },
    Emoji { name: "clock", glyph: "🕒", meaning: "time" },
    Emoji { name: "hourglass", glyph: "⏳", meaning: "waiting" },
    Emoji { name: "stop", glyph: "🛑", meaning: "stop" },
    Emoji { name: "question", glyph: "❓", meaning: "a question" },
];

/// every shortcode that starts with `query`, case folded, capped at `limit`
pub fn search(query: &str, limit: usize) -> Vec<&'static Emoji> {
    let needle = query.to_lowercase();
    ALL.iter()
        .filter(|emoji| emoji.name.starts_with(&needle) || emoji.meaning.contains(&needle))
        .take(limit)
        .collect()
}

/// the glyph for a shortcode, if the table has it
pub fn glyph(name: &str) -> Option<&'static str> {
    ALL.iter()
        .find(|emoji| emoji.name.eq_ignore_ascii_case(name))
        .map(|emoji| emoji.glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcode_finds_itself() {
        assert_eq!(glyph("fire"), Some("🔥"));
        assert_eq!(glyph("FIRE"), Some("🔥"), "shortcodes are case folded");
        assert_eq!(glyph("notanemoji"), None);
    }

    #[test]
    fn searching_by_prefix_works() {
        let found = search("th", 10);
        assert!(found.iter().any(|emoji| emoji.name == "thumbsup"));
        assert!(found.iter().any(|emoji| emoji.name == "thumbsdown"));
    }

    #[test]
    fn searching_by_meaning_works() {
        let found = search("shipped", 5);
        assert_eq!(found.first().map(|emoji| emoji.name), Some("rocket"));
    }

    #[test]
    fn the_limit_is_respected() {
        assert_eq!(search("", 5).len(), 5);
    }

    #[test]
    fn every_shortcode_is_unique() {
        let mut names: Vec<&str> = ALL.iter().map(|emoji| emoji.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "two emoji share a shortcode");
    }
}
