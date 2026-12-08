//! Text that scrolls back and forth in its width, and the window of a long list. Ported from
//! test/kit/marquee.test.mjs and the scrollWindow part of test/kit/render-scroll.test.mjs.

use std::collections::HashSet;

use gamebar_core::text::{marquee, scroll_window, vlen};

#[test]
fn wide_emoji_count_two_columns() {
    for e in ["⌚", "⌛", "⏰", "⏳", "✅", "❌", "🕓", "⏩"] {
        assert_eq!(vlen(e), 2, "{e}");
    }
    assert_eq!(vlen("⏳ 2h13m"), 8);
}

#[test]
fn text_that_fits_is_padded_and_still() {
    assert_eq!(
        marquee("abc", 5, 0.0, "scroll"),
        "abc  ",
        "short text padded to width"
    );
    assert_eq!(
        marquee("abc", 5, 7.0, "scroll"),
        "abc  ",
        "short text is tick-invariant"
    );
    assert_eq!(
        vlen(&marquee("abc", 5, 99.0, "scroll")),
        5,
        "fit result is exactly width cols"
    );
}

#[test]
fn overflow_scrolls_at_its_width() {
    let text = "ABCDEFGHIJ";
    let mut widths = HashSet::new();
    let mut seen = HashSet::new();
    for t in 0..60 {
        let out = marquee(text, 4, t as f64, "scroll");
        widths.insert(vlen(&out));
        seen.insert(out);
    }
    assert_eq!(widths, HashSet::from([4]), "every tick is exactly 4 cols");
    assert!(seen.contains("ABCD"), "reaches the start");
    assert!(seen.contains("GHIJ"), "reaches the end");
    assert!(seen.len() > 2, "the window moves through several positions");
}

#[test]
fn ping_pong() {
    let text = "0123456789";
    let lead: Vec<i64> = (0..2 * (3 + 6) + 2)
        .map(|t| {
            let out = marquee(text, 4, t as f64, "scroll");
            let first = out.trim().chars().next().unwrap();
            text.find(first).map(|i| i as i64).unwrap_or(-1)
        })
        .collect();
    let peak = *lead.iter().max().unwrap();
    let max_at = lead.iter().position(|v| *v == peak).unwrap();
    let rose = lead[..=max_at].windows(2).all(|w| w[1] >= w[0]);
    let fell = lead[max_at..].windows(2).all(|w| w[1] <= w[0]);
    assert!(
        rose && fell,
        "the offset rises to a peak then falls back: {lead:?}"
    );
}

#[test]
fn a_wide_glyph_is_never_split() {
    for t in 0..30 {
        assert_eq!(
            vlen(&marquee("🤖🤖🤖ab", 5, t as f64, "scroll")),
            5,
            "tick {t}"
        );
    }
}

#[test]
fn a_link_scrolls_inside_its_hyperlink() {
    let url = "https://x.example/very/long/path";
    let inner = "a-very-long-branch-name-here";
    let link = format!("\x1b]8;;{url}\x1b\\{inner}\x1b]8;;\x1b\\");
    let out0 = marquee(&link, 8, 0.0, "scroll");
    assert_eq!(vlen(&out0), 8);
    assert!(
        out0.starts_with(&format!("\x1b]8;;{url}\x1b\\")) && out0.ends_with("\x1b]8;;\x1b\\"),
        "OSC8 intact"
    );
    let mut seen = HashSet::new();
    for t in 0..40 {
        let s = marquee(&link, 8, t as f64, "scroll");
        assert_eq!(vlen(&s), 8, "every frame is exactly width visible cols");
        seen.insert(s);
    }
    assert!(seen.len() > 2, "the inner text scrolls");
}

#[test]
fn clip_mode() {
    let c0 = marquee("0123456789", 6, 0.0, "clip");
    assert_eq!(
        c0,
        marquee("0123456789", 6, 9.0, "clip"),
        "static across ticks"
    );
    assert_eq!(c0, "01234…", "head and ellipsis");
    assert_eq!(vlen(&c0), 6);
    let url = "https://x/y";
    let link = format!("\x1b]8;;{url}\x1b\\0123456789\x1b]8;;\x1b\\");
    let out = marquee(&link, 6, 0.0, "clip");
    assert_eq!(vlen(&out), 6);
    assert!(
        out.starts_with(&format!("\x1b]8;;{url}\x1b\\")) && out.ends_with("\x1b]8;;\x1b\\"),
        "OSC8 intact"
    );
    assert!(out.contains('…'), "the inner text is cut with an ellipsis");
}

#[test]
fn the_window_of_a_long_list() {
    let r = scroll_window(10, 4, "top", 0);
    assert_eq!(
        (r.start, r.up, r.down),
        (0, 0, 6),
        "top: start 0, 6 hidden below"
    );
    let r = scroll_window(3, 4, "top", 0);
    assert_eq!((r.start, r.up, r.down), (0, 0, 0), "top: all fit");
    let r = scroll_window(9, 5, "boundary", 4);
    assert_eq!((r.start, r.up, r.down), (2, 2, 2), "boundary centred");
    let r = scroll_window(9, 5, "boundary", 1);
    assert_eq!((r.start, r.up), (0, 0), "few settled: top clamp");
    let r = scroll_window(9, 5, "boundary", 8);
    assert_eq!((r.start, r.down), (4, 0), "few open: bottom clamp");
    let r = scroll_window(4, 5, "boundary", 2);
    assert_eq!(
        (r.start, r.up, r.down),
        (0, 0, 0),
        "boundary all fit: top aligned"
    );
}
