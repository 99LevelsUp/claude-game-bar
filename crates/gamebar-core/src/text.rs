//! Text primitives for the bar: display width, OSC 8 hyperlinks, the text cap that shrinks with
//! the bar cells, the scroll window for long lists, and the marquee that fits long text into its
//! column budget. Widths follow the bar's own table, not Unicode's East Asian Width, because the
//! terminals the bar was measured on draw it that way.

/// Emoji outside the wide ranges that default to emoji presentation (2 columns).
const WIDE_EMOJI: [u32; 6] = [0x231a, 0x231b, 0x23f0, 0x23f3, 0x2705, 0x274c];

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

pub(crate) fn char_width(ch: char) -> usize {
    let cp = ch as u32;
    if (0x1f300..=0x1faff).contains(&cp)
        || (0x23e9..=0x23ec).contains(&cp)
        || WIDE_EMOJI.contains(&cp)
    {
        2
    } else {
        1
    }
}

/// The display width of `s` in terminal columns, escapes not counted.
pub fn vlen(s: &str) -> usize {
    if !has_esc(s) {
        return s.chars().map(char_width).sum();
    }
    strip_ansi(s).chars().map(char_width).sum()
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

/// Is `s` a whole-string OSC 8 hyperlink?
pub fn is_link(s: &str) -> bool {
    split_link(s).is_some()
}

pub fn wrap_link(text: &str, url: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

/// The first `width` visible columns of `text`, no padding, never splitting a 2-column glyph.
fn head_cols(text: &str, width: usize) -> String {
    let mut col = 0;
    let mut out = String::new();
    for ch in text.chars() {
        let cw = char_width(ch);
        if col + cw > width {
            break;
        }
        out.push(ch);
        col += cw;
    }
    out
}

/// Upper bound for a text box's cap.
pub const TEXTCAP_MAX: f64 = 24.0;
/// Lower bound: the readable floor before falling back.
const TEXTCAP_MIN: f64 = 10.0;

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

/// The display width of a plain text run, capped at `text_cap` columns when it can be sliced by
/// columns (plain text and hyperlinks); other escapes keep their full width.
pub fn cap_len(s: &str, text_cap: f64) -> f64 {
    let w = vlen(s) as f64;
    let sliceable = !has_esc(s) || is_link(s);
    if sliceable { w.min(text_cap) } else { w }
}

/// The coupled text cap for a bar-cell count: 14 cells give 24, 4 give 10, linear between.
pub fn text_cap_for(cells: f64) -> f64 {
    (TEXTCAP_MIN + (cells - 4.0) / (14.0 - 4.0) * (TEXTCAP_MAX - TEXTCAP_MIN)).round()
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

/// A `width`-wide window starting `off` columns in, never splitting a 2-column glyph, padded to
/// exactly `width`.
fn slice_cols(text: &str, off: i64, width: usize) -> String {
    let mut col: i64 = 0;
    let mut taken = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let cw = char_width(ch);
        if col < off {
            col += cw as i64;
            continue;
        }
        if taken + cw > width {
            break;
        }
        out.push(ch);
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
        assert_eq!(vlen("\x1b]8;;http://x\x1b\\ab\x1b]8;;\x1b\\"), 2);
    }

    #[test]
    fn marquee_fits_clips_and_scrolls() {
        assert_eq!(marquee("ab", 4, 0.0, "scroll"), "ab  ");
        assert_eq!(marquee("abcdef", 4, 0.0, "clip"), "abc…");
        assert_eq!(marquee("abcdef", 4, 0.0, "scroll"), "abcd");
        assert_eq!(marquee("abcdef", 4, 4.0, "scroll"), "bcde");
        assert_eq!(marquee("abcdef", 4, 5.0, "scroll"), "cdef");
        let link = wrap_link("abcdef", "u");
        assert_eq!(marquee(&link, 4, 0.0, "clip"), wrap_link("abc…", "u"));
    }

    #[test]
    fn text_cap_scales_with_cells() {
        assert_eq!(text_cap_for(14.0), 24.0);
        assert_eq!(text_cap_for(4.0), 10.0);
        assert_eq!(text_cap_for(9.0), 17.0);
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
