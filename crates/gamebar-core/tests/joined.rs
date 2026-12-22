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

fn is_joined(emoji: &str) -> bool {
    let drawn = printable(emoji, JoinedEmoji::Together);
    let is_one = glyphs(&drawn).collect::<Vec<_>>() == [(emoji, 2)];
    assert_eq!(is_one, drawn == emoji, "{emoji}: a joiner is left in it");
    is_one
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
fn what_is_not_on_the_list_is_drawn_apart() {
    let family = "👨\u{200d}👩\u{200d}👧";
    let boat = "🚣";
    for (text, drawn, width) in [
        // Two adults without a child, and a child too many.
        ("👨\u{200d}👩", "👨👩".to_owned(), 4),
        (
            "👨\u{200d}👩\u{200d}👧\u{200d}👦\u{200d}👦",
            format!("{family}\u{200d}👦👦"),
            4,
        ),
        ("👨\u{200d}👩\u{200d}👧\u{200d}👩", format!("{family}👩"), 4),
        // The sign of a doctor and of a flag not in its emoji form.
        ("👩\u{200d}⚕", "👩⚕".to_owned(), 3),
        ("🏳\u{200d}🌈", "🏳🌈".to_owned(), 4),
        // A tone after the whole, a joiner at an end, and one with nothing to join.
        ("👩\u{200d}🚀🏽", "👩🚀🏽".to_owned(), 4),
        ("👩\u{200d}⚕\u{fe0f}🏽", "👩⚕\u{fe0f}🏽".to_owned(), 4),
        ("🚣\u{200d}", boat.to_owned(), 2),
        ("a\u{200d}b", "ab".to_owned(), 2),
        // One joined to another emoji.
        (
            "🚣\u{200d}👨\u{200d}👩\u{200d}👧",
            format!("{boat}{family}"),
            4,
        ),
    ] {
        let out = printable(text, JoinedEmoji::Together);
        assert_eq!(out, drawn, "{text}");
        assert_eq!(vlen(&out), width, "{text}");
        assert_eq!(printable(&out, JoinedEmoji::Together), out, "{text}");
    }
}

#[test]
fn with_joining_off_every_emoji_stands_alone() {
    for (emoji, _) in listed() {
        let drawn = printable(&emoji, JoinedEmoji::Apart);
        assert_eq!(drawn, emoji.replace(JOINER, ""));
        let parts = emoji.split(JOINER).count();
        assert_eq!(glyphs(&drawn).count(), parts, "{emoji}");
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
