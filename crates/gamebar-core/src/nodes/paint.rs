//! Drawing helpers the node kinds share: blank lines, padding by display width, colours from the
//! skin's colour and paint parameters, and the background escapes a surface needs.
//!
//! The drawing contract: a node draws `height` lines of exactly `width` columns. Each line starts
//! on the node's surface (its background, set by whatever draws around it) and leaves that
//! background set at its end, so the container can go on drawing on it. A node that paints another
//! background sets it and restores its surface before it ends.

use crate::ansi::{CRIT, OK, TERM_RGB, TEXT, sgr_bg, sgr_fg};
use crate::js::{Value, math_round};
use crate::text::{marquee, vlen};

pub type Rgb = [f64; 3];

const WARN: Rgb = [224.0, 184.0, 64.0];

/// `" ".repeat(Math.max(0, width))`
pub fn blank(width: f64) -> String {
    " ".repeat(count(width))
}

/// How many times a loop `for (i = 0; i < n; i++)` runs, and what `"x".repeat(n)` takes for a
/// count that is not negative: NaN and negatives give 0, a fraction rounds toward zero.
pub fn count(n: f64) -> usize {
    if n.is_nan() || n <= 0.0 {
        0
    } else {
        n.trunc() as usize
    }
}

/// `s.repeat(n)`: a negative or infinite count throws, as JavaScript's RangeError does.
pub fn repeat(s: &str, n: f64) -> Result<String, String> {
    if n < 0.0 || n.is_infinite() {
        return Err(format!(
            "Invalid count value: {}",
            crate::js::num_to_string(n)
        ));
    }
    Ok(s.repeat(count(n)))
}

/// Exactly `height` lines: the first `height` of `lines`, then blank lines of `width`.
pub fn block(mut lines: Vec<String>, width: f64, height: f64) -> Vec<String> {
    lines.truncate(count(height));
    while (lines.len() as f64) < height {
        lines.push(blank(width));
    }
    lines
}

/// `text` that fits `width` columns, padded to exactly `width` by `align` (start, center, end).
pub fn pad(text: &str, width: f64, align: &str) -> String {
    let room = (width - vlen(text) as f64).max(0.0);
    if align == "end" || align == "right" {
        return blank(room) + text;
    }
    if align == "center" {
        let left = (room / 2.0).floor();
        return blank(left) + text + &blank(room - left);
    }
    text.to_string() + &blank(room)
}

/// `text` in exactly `width` columns: placed by `align` when it fits, else scrolled with `tick` or
/// cut with an ellipsis, as `overflow` says.
pub fn fit_text(text: &str, width: f64, align: &str, tick: f64, overflow: &str) -> String {
    if vlen(text) as f64 <= width {
        pad(text, width, align)
    } else {
        let mode = if overflow == "ellipsis" {
            "clip"
        } else {
            overflow
        };
        marquee(text, width as i64, tick, mode)
    }
}

/// `#rrggbb` as [r, g, b], or None.
pub fn rgb_of(hex: &Value) -> Option<Rgb> {
    let s = hex.as_str()?;
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0) as f64;
    Some([p(0), p(2), p(4)])
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    math_round(a + (b - a) * t)
}

fn interp(stops: &[(f64, Rgb)], pct: f64) -> Rgb {
    if pct <= stops[0].0 {
        return stops[0].1;
    }
    let last = stops[stops.len() - 1];
    if pct >= last.0 {
        return last.1;
    }
    for i in 1..stops.len() {
        let (v0, c0) = stops[i - 1];
        let (v1, c1) = stops[i];
        if pct <= v1 {
            let t = if v1 == v0 {
                0.0
            } else {
                (pct - v0) / (v1 - v0)
            };
            return [
                lerp(c0[0], c1[0], t),
                lerp(c0[1], c1[1], t),
                lerp(c0[2], c1[2], t),
            ];
        }
    }
    last.1
}

/// The colour a paint parameter gives a value of `pct` percent (0-100), or None for the kind's
/// own: a colour; a list of colours spread evenly from 0 to 100; [value, colour] stops;
/// "threshold".
pub fn paint_rgb(spec: &Value, pct: f64) -> Option<Rgb> {
    if spec.is_nullish() || spec.as_str() == Some("") {
        return None;
    }
    let v = if pct.is_finite() { pct } else { 0.0 };
    if spec.as_str() == Some("threshold") {
        return Some(interp(&[(0.0, OK), (50.0, WARN), (100.0, CRIT)], v));
    }
    if let Value::Str(_) = spec {
        return rgb_of(spec);
    }
    if let Value::Arr(a) = spec
        && !a.is_empty()
    {
        let stops: Vec<(f64, Rgb)> = if matches!(a[0], Value::Arr(_)) {
            let mut s: Vec<(f64, Rgb)> = a
                .iter()
                .filter_map(|x| {
                    let at = x.idx(0).to_number();
                    rgb_of(x.idx(1)).map(|c| (at, c))
                })
                .collect();
            // A stable sort by value, as `sort((a, b) => a[0] - b[0])` gives for numbers.
            s.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
            s
        } else {
            let n = a.len();
            a.iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let at = if n == 1 {
                        0.0
                    } else {
                        (100.0 * i as f64) / (n as f64 - 1.0)
                    };
                    rgb_of(c).map(|c| (at, c))
                })
                .collect()
        };
        return if stops.is_empty() {
            None
        } else {
            Some(interp(&stops, v))
        };
    }
    None
}

/// The colour a paint spec has when it does not depend on a value: its first colour.
pub fn plain_rgb(spec: &Value, fallback: Rgb) -> Rgb {
    paint_rgb(spec, 0.0).unwrap_or(fallback)
}

/// `plainRgb(spec)` with the text colour as the fallback.
pub fn plain_or_text(spec: &Value) -> Rgb {
    plain_rgb(spec, TEXT)
}

/// The background a node's `background` gives, as [r, g, b]; the terminal's own for term-bg.
pub fn surface_rgb(spec: &Value, fallback: Rgb) -> Rgb {
    if spec.as_str() == Some("term-bg") {
        return TERM_RGB;
    }
    rgb_of(spec).unwrap_or(fallback)
}

pub fn is_term(rgb: Rgb) -> bool {
    rgb == TERM_RGB
}

/// The escape that sets a surface as the background: the terminal's own as the default
/// background.
pub fn bg_esc(rgb: Rgb) -> String {
    if is_term(rgb) {
        "\x1b[49m".into()
    } else {
        sgr_bg(rgb)
    }
}

pub fn fg_esc(rgb: Rgb) -> String {
    sgr_fg(rgb)
}

/// Halfway between the surface and the terminal background: the empty part of a bar or graph.
pub fn track_rgb(surface: Rgb) -> Rgb {
    [
        ((surface[0] + TERM_RGB[0]) / 2.0).floor(),
        ((surface[1] + TERM_RGB[1]) / 2.0).floor(),
        ((surface[2] + TERM_RGB[2]) / 2.0).floor(),
    ]
}

/// `surface.join(";")`
pub fn surface_key(rgb: Rgb) -> String {
    rgb.iter()
        .map(|x| crate::js::num_to_string(*x))
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_spreads_colours_and_stops() {
        assert_eq!(paint_rgb(&Value::str("threshold"), 0.0), Some(OK));
        assert_eq!(paint_rgb(&Value::str("threshold"), 100.0), Some(CRIT));
        assert_eq!(
            paint_rgb(&Value::str("threshold"), 25.0),
            Some([160.0, 192.0, 84.0])
        );
        let two = Value::Arr(vec![Value::str("#000000"), Value::str("#ffffff")]);
        assert_eq!(paint_rgb(&two, 50.0), Some([128.0, 128.0, 128.0]));
        assert_eq!(paint_rgb(&Value::str(""), 50.0), None);
        assert_eq!(pad("ab", 5.0, "center"), " ab  ");
        assert_eq!(track_rgb([31.0, 32.0, 33.0]), [15.0, 16.0, 16.0]);
    }
}
