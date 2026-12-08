//! The `label` chrome leaf: fixed text or glyphs in a colour, as wide as its text.

use super::Leaf;
use crate::js::Value;
use crate::nodes::paint::{block, fg_esc, fit_text, paint_rgb};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, text};
use crate::skin::resolve::RNode;

pub fn params() -> Schema {
    vec![(
        "text",
        param("text", Value::str(""), "The text or glyphs it draws").measured(),
    )]
}

/// `p.align || fallback`
pub fn align_or<'a>(p: &'a crate::js::Obj, fallback: &'a str) -> &'a str {
    match p.at("align").as_str() {
        Some(a) if !a.is_empty() => a,
        _ => fallback,
    }
}

pub fn size(r: &RNode) -> Size {
    let w = crate::text::vlen(text(&r.p, "text")) as f64;
    Size::new(w, w, w, 1.0, 1.0)
}

pub fn draw(l: Leaf) -> Vec<String> {
    let rgb = paint_rgb(l.color, 0.0);
    let t = fit_text(
        text(l.params, "text"),
        l.width,
        align_or(l.params, "start"),
        0.0,
        "clip",
    );
    let line = match rgb {
        Some(c) => format!("{}{t}\x1b[39m", fg_esc(c)),
        None => t,
    };
    block(vec![line], l.width, l.height)
}
