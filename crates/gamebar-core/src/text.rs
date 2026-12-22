//! Text primitives for the bar: display width, OSC 8 hyperlinks, the scroll window for long lists,
//! and the marquee that fits long text into its column budget. Symbols that are emoji by default and
//! East Asian writing are wide, as Unicode has them; of the pictographs, all are.
//!
//! What is measured or cut here is what [`crate::cells::printable`] returned: that alone decides
//! which emoji are joined, and a joiner it would take out is not looked for again.

mod joined;

pub use joined::JoinedEmoji;
pub(crate) use joined::{JOINER, chain_len, joined_len};

use joined::{EMOJI_FORM, is_tone};

/// `s` without SGR escapes (`ESC [ digits/; m`) and OSC 8 hyperlink escapes
/// (`ESC ] 8 ; ... (ESC \ | BEL)`).
pub fn strip_ansi(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\x1b' && i + 1 < c.len() {
            if c[i + 1] == '[' {
                let mut j = i + 2;
                while j < c.len() && (c[j].is_ascii_digit() || c[j] == ';') {
                    j += 1;
                }
                if j < c.len() && c[j] == 'm' {
                    i = j + 1;
                    continue;
                }
            } else if c[i + 1] == ']' && i + 3 < c.len() && c[i + 2] == '8' && c[i + 3] == ';' {
                let mut j = i + 4;
                while j < c.len() && c[j] != '\x07' && c[j] != '\x1b' {
                    j += 1;
                }
                if j < c.len() && c[j] == '\x07' {
                    i = j + 1;
                    continue;
                }
                if j + 1 < c.len() && c[j] == '\x1b' && c[j + 1] == '\\' {
                    i = j + 2;
                    continue;
                }
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

fn char_width(ch: char) -> usize {
    let cp = ch as u32;
    if is_wide_emoji(cp) || is_east_asian(cp) {
        2
    } else {
        1
    }
}

/// The pictographs, and the symbols before them that are emoji without asking for it.
fn is_wide_emoji(cp: u32) -> bool {
    matches!(cp,
        0x1f300..=0x1faff
        | 0x231a..=0x231b
        | 0x23e9..=0x23ec
        | 0x23f0
        | 0x23f3
        | 0x25fd..=0x25fe
        | 0x2614..=0x2615
        | 0x2648..=0x2653
        | 0x267f
        | 0x2693
        | 0x26a1
        | 0x26aa..=0x26ab
        | 0x26bd..=0x26be
        | 0x26c4..=0x26c5
        | 0x26ce
        | 0x26d4
        | 0x26ea
        | 0x26f2..=0x26f3
        | 0x26f5
        | 0x26fa
        | 0x26fd
        | 0x2705
        | 0x270a..=0x270b
        | 0x2728
        | 0x274c
        | 0x274e
        | 0x2753..=0x2755
        | 0x2757
        | 0x2795..=0x2797
        | 0x27b0
        | 0x27bf
        | 0x2b1b..=0x2b1c
        | 0x2b50
        | 0x2b55
        | 0x1f004
        | 0x1f0cf
        | 0x1f18e
        | 0x1f191..=0x1f19a
        | 0x1f200..=0x1f265)
}

/// Hangul, kana, the ideographs with their punctuation, and the full-width forms.
fn is_east_asian(cp: u32) -> bool {
    matches!(cp,
        0x1100..=0x115f
        | 0x2e80..=0x303e
        | 0x3041..=0x33ff
        | 0x3400..=0x4dbf
        | 0x4e00..=0xa4cf
        | 0xa960..=0xa97f
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x20000..=0x3fffd)
}

/// Whether `c` is drawn on the character before it and takes no column of its own.
pub(crate) fn rides(c: char) -> bool {
    matches!(u32::from(c),
        0x300..=0x36f
        | 0x483..=0x489
        | 0x591..=0x5bd
        | 0x64b..=0x65f
        | 0x1ab0..=0x1aff
        | 0x1dc0..=0x1dff
        | 0x200b..=0x200d
        | 0x2060..=0x2064
        | 0x20d0..=0x20ff
        | 0xfe00..=0xfe0f
        | 0xfe20..=0xfe2f
        | 0xfeff
        | 0x1f3fb..=0x1f3ff
        | 0xe0020..=0xe007f)
}

fn is_flag_half(c: char) -> bool {
    matches!(u32::from(c), 0x1f1e6..=0x1f1ff)
}

/// The glyphs of a plain `text`, each with the columns it takes: a character with those that are
/// drawn on it, a flag, or a listed joined emoji, is one glyph.
pub fn glyphs(text: &str) -> impl Iterator<Item = (&str, usize)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if let Some(end) = joined_len(rest) {
            let (glyph, after) = rest.split_at(end);
            rest = after;
            return Some((glyph, 2));
        }
        let mut chars = rest.char_indices().peekable();
        let (_, first) = chars.next()?;
        let mut width = char_width(first);
        if is_flag_half(first) && chars.next_if(|(_, c)| is_flag_half(*c)).is_some() {
            width = 2;
        }
        while let Some((_, c)) = chars.next_if(|(_, c)| rides(*c)) {
            // A skin tone asks for the emoji form too.
            if c == EMOJI_FORM || is_tone(c) {
                width = 2;
            }
        }
        let end = chars.peek().map_or(rest.len(), |(i, _)| *i);
        let (glyph, after) = rest.split_at(end);
        rest = after;
        Some((glyph, width))
    })
}

/// The display width of `s` in terminal columns, escapes not counted.
pub fn vlen(s: &str) -> usize {
    if !has_esc(s) {
        return glyphs(s).map(|(_, width)| width).sum();
    }
    glyphs(&strip_ansi(s)).map(|(_, width)| width).sum()
}

/// A hyperlink in the form `ESC ] 8 ; ; url ST text ESC ] 8 ; ; ST` spanning the whole string:
/// its url and text.
pub fn split_link(s: &str) -> Option<(String, String)> {
    let rest = s.strip_prefix("\x1b]8;;")?;
    // url: up to ESC or BEL
    let url_end = rest.find(['\x1b', '\x07'])?;
    let url = &rest[..url_end];
    let after_url = &rest[url_end..];
    let inner_start = if after_url.starts_with("\x1b\\") {
        2
    } else if after_url.starts_with('\x07') {
        1
    } else {
        return None;
    };
    let body = &after_url[inner_start..];
    // The closing sequence must end the string; the text is everything before it (lazily).
    for close in ["\x1b]8;;\x1b\\", "\x1b]8;;\x07"] {
        // The anchored end forces the lazy text group up to the closing sequence that ends the
        // string.
        if let Some(inner) = body.strip_suffix(close) {
            return Some((url.to_string(), inner.to_string()));
        }
    }
    None
}

pub fn wrap_link(text: &str, url: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

/// The first `width` visible columns of `text`, no padding, never splitting a 2-column glyph.
fn head_cols(text: &str, width: usize) -> String {
    let mut col = 0;
    let mut out = String::new();
    for (glyph, cw) in glyphs(text) {
        if col + cw > width {
            break;
        }
        out.push_str(glyph);
        col += cw;
    }
    out
}

/// The last `width` visible columns of `text`, never splitting a 2-column glyph.
fn tail_cols(text: &str, width: usize) -> &str {
    let mut left = vlen(text);
    let mut start = 0;
    for (glyph, cw) in glyphs(text) {
        if left <= width {
            break;
        }
        left -= cw;
        start += glyph.len();
    }
    &text[start..]
}

/// Where a text that is too long says that something is missing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ellipsis {
    /// It does not: it is only cut.
    None,
    Left,
    Middle,
    #[default]
    Right,
}

/// `text` in at most `width` columns.
pub fn cut(text: &str, width: usize, ellipsis: Ellipsis) -> String {
    if vlen(text) <= width {
        return text.into();
    }
    if width == 0 {
        return String::new();
    }
    let room = width - 1;
    match ellipsis {
        Ellipsis::None => head_cols(text, width),
        Ellipsis::Right => format!("{}…", head_cols(text, room)),
        Ellipsis::Left => format!("…{}", tail_cols(text, room)),
        Ellipsis::Middle => {
            let head = head_cols(text, room.div_ceil(2));
            format!("{head}…{}", tail_cols(text, room / 2))
        }
    }
}

/// Bytes as lowercase hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Does `s` hold an escape character?
pub fn has_esc(s: &str) -> bool {
    s.contains('\x1b')
}

/// The visible window of a list of `n` rows in `h` rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollWindow {
    pub start: i64,
    pub up: i64,
    pub down: i64,
}

pub fn scroll_window(n: i64, h: i64, anchor: &str, boundary: i64) -> ScrollWindow {
    if n <= h {
        return ScrollWindow {
            start: 0,
            up: 0,
            down: 0,
        };
    }
    let start = if anchor == "boundary" {
        boundary - (h as f64 / 2.0).floor() as i64
    } else {
        0
    };
    let start = start.min(n - h).max(0);
    ScrollWindow {
        start,
        up: start,
        down: n - start - h,
    }
}

const MARQUEE_STEP: i64 = 1;
const MARQUEE_DWELL: i64 = 3;

/// The triangular offset wave 0..span..0 with a dwell at both ends.
fn marquee_offset(span: i64, tick: f64) -> i64 {
    if span <= 0 {
        return 0;
    }
    let sweep = (span as f64 / MARQUEE_STEP as f64).ceil() as i64;
    let cycle = 2 * (MARQUEE_DWELL + sweep);
    let c = cycle as f64;
    let mut t = (((tick % c) + c) % c) as i64;
    if t < MARQUEE_DWELL {
        return 0;
    }
    t -= MARQUEE_DWELL;
    if t < sweep {
        return span.min(t * MARQUEE_STEP);
    }
    t -= sweep;
    if t < MARQUEE_DWELL {
        return span;
    }
    t -= MARQUEE_DWELL;
    (span - t * MARQUEE_STEP).max(0)
}

/// A `width`-wide window starting `off` columns in, padded to exactly `width`. A 2-column glyph is
/// never split: where the window starts or ends inside one, there is a space.
fn slice_cols(text: &str, off: i64, width: usize) -> String {
    let mut col: i64 = 0;
    let mut taken = 0usize;
    let mut out = String::new();
    for (glyph, cw) in glyphs(text) {
        if col < off {
            col += cw as i64;
            let inside = (col - off).clamp(0, width as i64) as usize;
            out.push_str(&" ".repeat(inside));
            taken += inside;
            continue;
        }
        if taken + cw > width {
            break;
        }
        out.push_str(glyph);
        taken += cw;
        col += cw as i64;
    }
    if taken < width {
        out.push_str(&" ".repeat(width - taken));
    }
    out
}

/// Fits `text` into exactly `width` columns: padded when it fits; otherwise the marquee window
/// for `tick` (mode "scroll") or a cut with an ellipsis (mode "clip").
pub fn marquee(text: &str, width: i64, tick: f64, mode: &str) -> String {
    if width <= 0 {
        return String::new();
    }
    let width_u = width as usize;
    if let Some((url, inner)) = split_link(text) {
        return wrap_link(&marquee(&inner, width, tick, mode), &url);
    }
    let tw = vlen(text);
    if tw <= width_u {
        return format!("{text}{}", " ".repeat(width_u - tw));
    }
    if mode == "clip" {
        if width_u == 1 {
            return "…".into();
        }
        let h = head_cols(text, width_u - 1);
        let pad = (width_u as i64 - vlen(&h) as i64 - 1).max(0) as usize;
        return format!("{h}…{}", " ".repeat(pad));
    }
    slice_cols(text, marquee_offset(tw as i64 - width, tick), width_u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_the_bar_table() {
        assert_eq!(vlen("abc"), 3);
        assert_eq!(vlen("\x1b[38;2;1;2;3mab\x1b[0m"), 2);
        assert_eq!(vlen("😀"), 2);
        assert_eq!(vlen("✅"), 2);
        assert_eq!(vlen("█"), 1);
        for emoji in "⌚⏩⏳⚡☕⛔⭐⭕✨❓❗⬛⬜⚪⚽♈🆗🃏".chars() {
            assert_eq!(vlen(&emoji.to_string()), 2, "{emoji}");
        }
        // Symbols that are emoji only in their emoji form.
        for symbol in "✈❤♀♂⚕⚖☀☎✔■▲●→".chars() {
            assert_eq!(vlen(&symbol.to_string()), 1, "{symbol}");
        }
        assert_eq!(vlen("\x1b]8;;http://x\x1b\\ab\x1b]8;;\x1b\\"), 2);
    }

    #[test]
    fn a_glyph_is_what_the_terminal_draws_as_one() {
        let of = |s| glyphs(s).collect::<Vec<_>>();
        assert_eq!(of("ae\u{301}b"), [("a", 1), ("e\u{301}", 1), ("b", 1)]);
        assert_eq!(of("❤\u{fe0f}x"), [("❤\u{fe0f}", 2), ("x", 1)]);
        assert_eq!(of("👩\u{200d}🚀a"), [("👩\u{200d}🚀", 2), ("a", 1)]);
        assert_eq!(of("⛹🏽⛹"), [("⛹🏽", 2), ("⛹", 1)]);
        assert_eq!(of("🇨🇿🇸🇰"), [("🇨🇿", 2), ("🇸🇰", 2)]);
        assert_eq!(of("漢字"), [("漢", 2), ("字", 2)]);
        assert_eq!(of(""), []);
        assert_eq!(marquee("👍🏽👍🏽", 3, 0.0, "clip"), "👍🏽…");
    }

    #[test]
    fn a_cut_text_says_where_it_was_cut() {
        use Ellipsis::*;
        let all = |text, width| [None, Left, Middle, Right].map(|e| cut(text, width, e));
        assert_eq!(all("abcdef", 6), ["abcdef"; 4]);
        assert_eq!(all("abcdef", 4), ["abcd", "…def", "ab…f", "abc…"]);
        assert_eq!(all("abcdef", 1), ["a", "…", "…", "…"]);
        assert_eq!(all("abcdef", 0), [""; 4]);
        // Half of a wide glyph is not drawn.
        assert_eq!(all("漢字漢", 4), ["漢字", "…漢", "漢…", "漢…"]);
    }

    #[test]
    fn marquee_fits_clips_and_scrolls() {
        assert_eq!(marquee("ab", 4, 0.0, "scroll"), "ab  ");
        assert_eq!(marquee("abcdef", 4, 0.0, "clip"), "abc…");
        assert_eq!(marquee("abcdef", 4, 0.0, "scroll"), "abcd");
        assert_eq!(marquee("abcdef", 4, 4.0, "scroll"), "bcde");
        assert_eq!(marquee("abcdef", 4, 5.0, "scroll"), "cdef");
        // A window that starts inside a wide glyph moves the text by one column, not by two.
        let steps = [3.0, 4.0, 5.0].map(|t| marquee("🤖abc", 3, t, "scroll"));
        assert_eq!(steps, ["🤖a", " ab", "abc"]);
        let link = wrap_link("abcdef", "u");
        assert_eq!(marquee(&link, 4, 0.0, "clip"), wrap_link("abc…", "u"));
    }

    #[test]
    fn scroll_window_centres_the_boundary() {
        assert_eq!(
            scroll_window(10, 4, "boundary", 5),
            ScrollWindow {
                start: 3,
                up: 3,
                down: 3
            }
        );
        assert_eq!(
            scroll_window(3, 4, "top", 0),
            ScrollWindow {
                start: 0,
                up: 0,
                down: 0
            }
        );
    }
}
