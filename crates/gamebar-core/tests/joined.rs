//! The joined emoji against Unicode's own list (`fixtures/emoji-zwj-sequences.txt`, unchanged).
//! One the bar takes for joined and a terminal does not moves the rest of the row, so the bar
//! joins what the list holds up to Emoji 15.0 and nothing else.

use std::collections::{BTreeMap, BTreeSet};

use gamebar_core::cells::printable;
use gamebar_core::text::{JoinedEmoji, glyphs, marquee, vlen};

const LIST: &str = include_str!("fixtures/emoji-zwj-sequences.txt");
const JOINER: char = '\u{200d}';
const EMOJI_FORM: char = '\u{fe0f}';
const TONES: [char; 5] = [
    '\u{1f3fb}',
    '\u{1f3fc}',
    '\u{1f3fd}',
    '\u{1f3fe}',
    '\u{1f3ff}',
];

/// The list's emoji with the Emoji version each came with.
fn listed() -> Vec<(String, f64)> {
    LIST.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (codes, rest) = l.split_once(';').expect("a row has fields");
            let emoji = codes
                .split_whitespace()
                .map(|c| u32::from_str_radix(c, 16).ok().and_then(char::from_u32))
                .collect::<Option<String>>()
                .expect("a row starts with code points");
            let note = rest.split_once('#').expect("a row has a note").1;
            let version = note.trim_start().split(['[', ' ']).next();
            let version = version.and_then(|v| v.strip_prefix('E')?.parse().ok());
            (emoji, version.expect("a note starts with the version"))
        })
        .collect()
}

/// Whether `emoji` is drawn as one glyph; it must fall apart whole when it is not.
fn is_joined(emoji: &str) -> bool {
    let drawn = printable(emoji, JoinedEmoji::Together);
    if drawn == emoji {
        assert_eq!(glyphs(&drawn).collect::<Vec<_>>(), [(emoji, 2)]);
        return true;
    }
    assert_eq!(drawn, emoji.replace(JOINER, ""));
    false
}

#[test]
fn an_emoji_is_joined_as_the_list_has_it() {
    let listed = listed();
    assert_eq!(listed.len(), 1468);
    for (emoji, version) in &listed {
        assert_eq!(is_joined(emoji), *version <= 15.0, "{emoji} of {version}");
    }
}

#[test]
fn no_other_skin_tones_join() {
    let known: BTreeSet<String> = listed()
        .into_iter()
        .filter(|(_, version)| *version <= 15.0)
        .map(|(emoji, _)| emoji)
        .collect();
    let mut has_form = BTreeMap::new();
    let mut plain = BTreeSet::new();
    for emoji in &known {
        let parts: Vec<&str> = emoji.split(JOINER).collect();
        for part in &parts {
            if !part.contains(TONES) {
                has_form.insert(part.chars().next().unwrap(), part.contains(EMOJI_FORM));
            }
        }
        plain.insert(
            parts
                .iter()
                .map(|p| p.chars().next().unwrap())
                .collect::<Vec<_>>(),
        );
    }
    let mut tried = 0;
    for bases in &plain {
        let mut all = vec![String::new()];
        for (i, base) in bases.iter().enumerate() {
            let form = if has_form.get(base) == Some(&true) {
                "\u{fe0f}"
            } else {
                ""
            };
            let mut written = vec![format!("{base}{form}")];
            written.extend(TONES.iter().map(|t| format!("{base}{t}")));
            let joiner = if i == 0 { "" } else { "\u{200d}" };
            all = all
                .iter()
                .flat_map(|head| written.iter().map(move |w| format!("{head}{joiner}{w}")))
                .collect();
        }
        for emoji in all {
            assert_eq!(is_joined(&emoji), known.contains(&emoji), "{emoji}");
            tried += 1;
        }
    }
    assert!(tried > 20_000, "{tried}");
}

#[test]
fn no_other_pair_joins() {
    let known: BTreeSet<String> = listed()
        .into_iter()
        .filter(|(_, version)| *version <= 15.0)
        .map(|(emoji, _)| emoji)
        .collect();
    let firsts: BTreeSet<char> = known.iter().filter_map(|e| e.chars().next()).collect();
    let symbols = ('\u{2190}'..='\u{2bff}').chain('\u{1f300}'..='\u{1faff}');
    let seconds: Vec<char> = symbols.filter(|c| !TONES.contains(c)).collect();
    let mut joined = 0;
    for first in firsts {
        for second in &seconds {
            for (a, b) in [
                ("", ""),
                ("", "\u{fe0f}"),
                ("\u{fe0f}", ""),
                ("\u{fe0f}", "\u{fe0f}"),
            ] {
                let emoji = format!("{first}{a}{JOINER}{second}{b}");
                let is_known = known.contains(&emoji);
                assert_eq!(is_joined(&emoji), is_known, "{emoji:?}");
                joined += usize::from(is_known);
            }
        }
    }
    assert!(joined > 100, "{joined}");
}

#[test]
fn what_is_not_on_the_list_is_drawn_apart_whole() {
    for (text, width) in [
        // Two adults without a child, a child too many, and a third adult.
        ("👨\u{200d}👩", 4),
        ("👨\u{200d}👩\u{200d}👧\u{200d}👦\u{200d}👦", 10),
        ("👨\u{200d}👩\u{200d}👧\u{200d}👩", 8),
        // A listed one at the end of another, and at the start of a newer one.
        ("🚣\u{200d}👨\u{200d}👩\u{200d}👧", 8),
        ("🚶\u{200d}♀\u{fe0f}\u{200d}➡\u{fe0f}", 6),
        // The sign of a doctor and of a flag not in its emoji form.
        ("👩\u{200d}⚕", 3),
        ("🏳\u{200d}🌈", 4),
        // Something drawn on the whole, with a joiner before it or without one.
        ("👩\u{200d}🚀🏽", 4),
        ("👩\u{200d}🚀\u{200d}🏽", 4),
        ("👩\u{200d}🚀\u{200d}\u{fe0f}", 4),
        ("👩\u{200d}🚀\u{200d}\u{301}", 4),
        ("👩\u{200d}⚕\u{fe0f}🏽", 4),
        // A joiner with nothing to join, and two of them.
        ("👩\u{200d}🚀\u{200d}", 4),
        ("\u{200d}👩\u{200d}🚀", 4),
        ("👩\u{200d}\u{200d}🚀", 4),
        ("a\u{200d}b", 2),
    ] {
        let out = printable(text, JoinedEmoji::Together);
        assert_eq!(out, text.replace(JOINER, ""), "{text}");
        assert_eq!(vlen(&out), width, "{text}");
        assert_eq!(printable(&out, JoinedEmoji::Together), out, "{text}");
    }
    let among = "a👩\u{200d}🚀b\x1b👩\u{200d}🚀";
    let out = printable(among, JoinedEmoji::Together);
    assert_eq!(out, among.replace('\x1b', "\u{fffd}"));
    assert_eq!(vlen(&out), 7);
}

#[test]
fn with_joining_off_every_emoji_stands_alone() {
    for (emoji, _) in listed() {
        let drawn = printable(&emoji, JoinedEmoji::Apart);
        assert_eq!(drawn, emoji.replace(JOINER, ""));
        let parts = emoji.split(JOINER).count();
        assert_eq!(glyphs(&drawn).count(), parts, "{emoji}");
        // The list writes each part so that it is an emoji by itself.
        assert_eq!(vlen(&drawn), 2 * parts, "{emoji}");
    }
}

#[test]
fn a_cut_leaves_a_joined_emoji_whole() {
    let two = "👩\u{200d}🚀👩\u{200d}🚀";
    assert_eq!(vlen(two), 4);
    assert_eq!(marquee(two, 4, 0.0, "clip"), two);
    assert_eq!(marquee(two, 3, 0.0, "clip"), "👩\u{200d}🚀…");
    assert_eq!(marquee(two, 2, 0.0, "clip"), "… ");
}
