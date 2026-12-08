//! The `meter` visual: a percentage as a fixed number of glyphs, such as hearts or shanks. The gaps
//! between glyphs are the only part that shrinks: at its minimum the glyphs stand side by side.

use super::Leaf;
use super::bar::drawn_pct;
use crate::ansi::{TEXT, pyround};
use crate::js::{Obj, Value};
use crate::nodes::paint::{blank, block, fg_esc, pad, paint_rgb, rgb_of};
use crate::nodes::schema::{MAX_COLUMNS, Schema, param};
use crate::nodes::{Size, jmax, jmin, num, text};
use crate::skin::resolve::RNode;
use crate::text::vlen;

pub fn params() -> Schema {
    vec![
        (
            "count",
            param("integer", Value::Num(10.0), "Glyphs in the meter")
                .min(1.0)
                .max(MAX_COLUMNS)
                .measured(),
        ),
        (
            "glyph",
            param("text", Value::str("■"), "A filled glyph").measured(),
        ),
        (
            "half_glyph",
            param(
                "text",
                Value::str(""),
                "A half-filled glyph; empty rounds to whole glyphs",
            )
            .measured(),
        ),
        (
            "empty_glyph",
            param("text", Value::str("■"), "An empty glyph").measured(),
        ),
        (
            "empty_color",
            param("color", Value::str("#5a5f78"), "Colour of the empty glyphs"),
        ),
        (
            "gap",
            param(
                "integer",
                Value::Num(0.0),
                "Spaces between glyphs when there is room",
            )
            .min(0.0)
            .max(MAX_COLUMNS)
            .measured(),
        ),
        (
            "invert",
            param(
                "boolean",
                Value::Bool(false),
                "Fill by what is left (100 minus the value)",
            ),
        ),
        (
            "from",
            param("text", Value::str("start"), "The end the meter fills from")
                .allowed(&["start", "end"]),
        ),
        (
            "direction",
            param(
                "text",
                Value::str("horizontal"),
                "The meter's direction; vertical is not available in this version",
            )
            .allowed(&["horizontal"]),
        ),
    ]
}

fn glyph_width(p: &Obj) -> f64 {
    let half = text(p, "half_glyph");
    jmax(
        jmax(
            vlen(text(p, "glyph")) as f64,
            vlen(text(p, "empty_glyph")) as f64,
        ),
        if half.is_empty() {
            0.0
        } else {
            vlen(half) as f64
        },
    )
}

pub fn size(r: &RNode) -> Size {
    let p = &r.p;
    let count = num(p, "count");
    let base = count * glyph_width(p);
    let nat = base + (count - 1.0) * num(p, "gap");
    // The gaps narrow together: a column less in each takes count - 1 columns at once, so the
    // meter asks for its room in those steps and no column given to it goes unused.
    Size {
        min: base,
        nat,
        max: nat,
        rows: 1.0,
        min_rows: 1.0,
        step: if count > 1.0 { count - 1.0 } else { 1.0 },
    }
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let r = l.r;
    let has = matches!(l.value, Value::Num(_));
    let v = drawn_pct(r, l.value, p.at("invert").truthy());
    let count = num(p, "count");
    let half = text(p, "half_glyph");
    let halves = jmax(
        0.0,
        jmin(
            2.0 * count,
            pyround((v / 100.0) * count * if half.is_empty() { 1.0 } else { 2.0 })
                * if half.is_empty() { 2.0 } else { 1.0 },
        ),
    );
    let spec = if l.color.is_nullish() {
        Value::str("threshold")
    } else {
        l.color.clone()
    };
    let on = fg_esc(paint_rgb(&spec, v).unwrap_or(TEXT));
    let off = fg_esc(rgb_of(p.at("empty_color")).unwrap_or(TEXT));
    let gw = glyph_width(p);
    let mut cells = Vec::new();
    let mut i = 0.0;
    while i < count {
        // The glyph's place from the filling end.
        let k = if text(p, "from") == "end" {
            count - 1.0 - i
        } else {
            i
        };
        if 2.0 * k + 2.0 <= halves {
            cells.push(on.clone() + &pad(text(p, "glyph"), gw, "start"));
        } else if 2.0 * k + 1.0 == halves {
            let g = if half.is_empty() {
                text(p, "glyph")
            } else {
                half
            };
            cells.push(on.clone() + &pad(g, gw, "start"));
        } else {
            cells.push(off.clone() + &pad(text(p, "empty_glyph"), gw, "start"));
        }
        i += 1.0;
    }
    let base = count * gw;
    let gap = if count > 1.0 {
        jmax(
            0.0,
            jmin(num(p, "gap"), ((l.width - base) / (count - 1.0)).floor()),
        )
    } else {
        0.0
    };
    let s = if has || r.stand_in.is_some() {
        cells.join(&blank(gap))
    } else {
        String::new()
    };
    let fill = blank(l.width - vlen(&s) as f64);
    block(vec![format!("{s}{fill}\x1b[39m")], l.width, l.height)
}
