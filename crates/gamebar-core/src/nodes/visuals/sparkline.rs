//! The `sparkline` visual: a one-row graph of a time series, two samples a column, newest on the
//! right. A graph narrower than the series shows its newest samples.

use super::Leaf;
use super::common::{icon_param, label_of, label_width};
use crate::ansi::pyround;
use crate::js::Value;
use crate::nodes::paint::{bg_esc, blank, block, fg_esc, paint_rgb, track_rgb};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, jmax, jmax_all, jmin, jmin_all, num, text};
use crate::skin::resolve::RNode;
use crate::text::vlen;

// Glyph tables: rows are the left sample's height 0..4, columns the right one's.
const OCTANT: [&str; 5] = [
    " ▗▗\u{1cd96}▐",
    "▖▂\u{1cdcb}\u{1cdd3}\u{1cdd5}",
    "▖\u{1cdbb}▄\u{1cde1}▟",
    "\u{1cd48}\u{1cdbf}\u{1cdde}▆\u{1cde5}",
    "▌\u{1cdc0}▙\u{1cde4}█",
];
const BRAILLE: [&str; 5] = ["⠀⢀⢠⢰⢸", "⡀⣀⣠⣰⣸", "⡄⣄⣤⣴⣼", "⡆⣆⣦⣶⣾", "⡇⣇⣧⣷⣿"];
const BLOCKS: &str = "▁▂▃▄▅▆▇";

pub fn params() -> Schema {
    vec![
        ("icon", icon_param()),
        (
            "style",
            param(
                "text",
                Value::str("block"),
                "Glyphs of the graph: block, octant or braille",
            )
            .allowed(&["block", "octant", "braille"]),
        ),
        (
            "max",
            param(
                "number",
                Value::Num(0.0),
                "The value drawn as a full column; 0 scales the graph to the series' own range",
            )
            .min(0.0),
        ),
    ]
}

pub fn size(r: &RNode) -> Size {
    let l = label_width(&r.p);
    Size::new(l + 4.0, l + 15.0, f64::INFINITY, 1.0, 1.0)
}

/// `table[row][col]` as JavaScript indexes an array of code points: "undefined" off its end.
fn glyph(table: &str, i: f64) -> String {
    if i >= 0.0 && i.fract() == 0.0 {
        table
            .chars()
            .nth(i as usize)
            .map(String::from)
            .unwrap_or_else(|| "undefined".into())
    } else {
        "undefined".into()
    }
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let lbl = label_of(p);
    let cols = jmax(0.0, l.width - vlen(&lbl) as f64);
    let all: Vec<f64> = match l.value {
        Value::Arr(a) => a
            .iter()
            .map(|v| {
                let n = v.to_number();
                if n == 0.0 || n.is_nan() { 0.0 } else { n }
            })
            .collect(),
        _ => Vec::new(),
    };
    // `.slice(-2 * cols)`: the newest samples; slice(-0) keeps them all.
    let take = 2.0 * cols;
    let series: Vec<f64> = if take > 0.0 && (take as usize) < all.len() {
        all[all.len() - take as usize..].to_vec()
    } else {
        all
    };
    let mut body = String::new();
    if !series.is_empty() {
        let max = num(p, "max");
        let lo = jmin_all(series.iter().copied());
        let span = jmax_all(series.iter().copied()) - lo;
        let nrm = |v: f64| {
            if max > 0.0 {
                jmax(0.0, jmin(1.0, v / max))
            } else if span == 0.0 {
                0.0
            } else {
                (v - lo) / span
            }
        };
        let style = text(p, "style");
        let mut i = 0;
        while i < series.len() {
            if style == "block" {
                let hi = jmax_all(series[i..(i + 2).min(series.len())].iter().copied());
                body += &glyph(BLOCKS, pyround(nrm(hi) * 6.0));
            } else {
                let table = if style == "octant" { &OCTANT } else { &BRAILLE };
                let h = |v: f64| pyround(nrm(v) * 4.0);
                let row = h(series[i]);
                let col = if i + 1 < series.len() {
                    h(series[i + 1])
                } else {
                    0.0
                };
                body += &if row >= 0.0 && row.fract() == 0.0 && (row as usize) < table.len() {
                    glyph(table[row as usize], col)
                } else {
                    // `table[undefined][...]` throws in JavaScript; a series of 0-1 never gets here.
                    "undefined".into()
                };
            }
            i += 2;
        }
    }
    let body = blank(cols - vlen(&body) as f64) + &body;
    let rgb = paint_rgb(l.color, 0.0).unwrap_or([120.0, 184.0, 232.0]);
    block(
        vec![format!(
            "{lbl}{}{}{body}{}\x1b[39m",
            bg_esc(track_rgb(l.surface)),
            fg_esc(rgb),
            bg_esc(l.surface)
        )],
        l.width,
        l.height,
    )
}
