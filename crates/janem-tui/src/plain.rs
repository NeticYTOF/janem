//! What a name comes to when somebody types it: no accents, no capitals, and none of the
//! lettering that names are dressed up in.

use icu_normalizer::DecomposingNormalizerBorrowed;

/// a name the way a keyboard has it, for looking one up. both what is typed and what is looked
/// through go in here
pub fn plain(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    // this takes accents off their letters, and script, bold and wide letters back to ordinary ones
    for ch in DecomposingNormalizerBorrowed::new_nfkd().normalize_iter(text.chars()) {
        match ch {
            '\u{300}'..='\u{36f}' => {}
            // letters of their own to unicode, and not to whoever is typing
            '\u{d8}' | '\u{f8}' => out.push('o'),
            '\u{110}' | '\u{111}' => out.push('d'),
            '\u{141}' | '\u{142}' => out.push('l'),
            '\u{131}' => out.push('i'),
            '\u{df}' => out.push_str("ss"),
            '\u{c6}' | '\u{e6}' => out.push_str("ae"),
            '\u{152}' | '\u{153}' => out.push_str("oe"),
            _ => match SMALL.iter().find(|(small, _)| *small == ch) {
                Some((_, letter)) => out.push(*letter),
                None => out.extend(ch.to_lowercase()),
            },
        }
    }
    out
}

/// small capitals, which half the channels of discord are written in
const SMALL: [(char, char); 25] = [
    ('\u{1d00}', 'a'), ('\u{299}', 'b'), ('\u{1d04}', 'c'), ('\u{1d05}', 'd'), ('\u{1d07}', 'e'),
    ('\u{a730}', 'f'), ('\u{262}', 'g'), ('\u{29c}', 'h'), ('\u{26a}', 'i'), ('\u{1d0a}', 'j'),
    ('\u{1d0b}', 'k'), ('\u{29f}', 'l'), ('\u{1d0d}', 'm'), ('\u{274}', 'n'), ('\u{1d0f}', 'o'),
    ('\u{1d18}', 'p'), ('\u{a7af}', 'q'), ('\u{280}', 'r'), ('\u{a731}', 's'), ('\u{1d1b}', 't'),
    ('\u{1d1c}', 'u'), ('\u{1d20}', 'v'), ('\u{1d21}', 'w'), ('\u{28f}', 'y'), ('\u{1d22}', 'z'),
];

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_name_is_what_a_keyboard_has_for_it() {
        for (written, typed) in [
            ("Zo\u{eb}", "zoe"),
            ("Zoe\u{308}", "zoe"),
            ("S\u{f8}ren \u{141}uk", "soren luk"),
            ("\u{1d4ea}\u{1d4f7}\u{1d4f7}\u{1d4ea}", "anna"),
            ("\u{1d5e6}\u{1d5fc}\u{1d5f9}", "sol"),
            ("\u{ff37}\u{ff41}\u{ff56}\u{ff45}", "wave"),
            ("\u{262}\u{1d07}\u{274}\u{1d07}\u{280}\u{1d00}\u{29f}", "general"),
            ("General", "general"),
        ] {
            assert_eq!(plain(written), typed, "{written}");
        }
        // a script that is not latin is left what it is, however it was put together
        assert_eq!(plain("\u{41c}\u{438}\u{440}"), "\u{43c}\u{438}\u{440}");
        assert_eq!(plain("\u{d55c}"), plain("\u{1112}\u{1161}\u{11ab}"));
    }
}
