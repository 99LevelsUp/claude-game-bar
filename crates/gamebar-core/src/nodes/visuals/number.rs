//! The `number` visual: a percent, a count or money, formatted by its type and coloured by its
//! value. Its natural width is the type's widest formatted value, its minimum the compact form
//! (`12.3k` -> `12k`, `100%` -> `100`), so a number never moves the bar when it gets a digit.

use super::Leaf;
use super::common::{icon_param, label_of, label_width};
use super::label::align_or;
use crate::ansi::TEXT;
use crate::js::{Obj, Value};
use crate::metrics::format::{format_value, type_width};
use crate::nodes::paint::{block, fg_esc, fit_text, paint_rgb};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, text};
use crate::skin::resolve::RNode;
use crate::text::vlen;

pub const ACCEPTS: [&str; 3] = ["percent", "count", "money"];

pub fn params() -> Schema {
    vec![
        ("icon", icon_param()),
        (
            "prefix",
            param("text", Value::str(""), "Characters drawn before the number").measured(),
        ),
        (
            "suffix",
            param("text", Value::str(""), "Characters drawn after the number").measured(),
        ),
    ]
}

fn extra(p: &Obj) -> f64 {
    label_width(p) + vlen(text(p, "prefix")) as f64 + vlen(text(p, "suffix")) as f64
}

pub fn size(r: &RNode) -> Size {
    let w =
        r.ty.and_then(type_width)
            .or_else(|| type_width("count"))
            .expect("count has widths");
    let e = extra(&r.p);
    Size::new(
        e + w.min as f64,
        e + w.natural as f64,
        e + w.natural as f64,
        1.0,
        1.0,
    )
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let lbl = label_of(p);
    let room = (l.width - vlen(&lbl) as f64).max(0.0);
    let mut s = String::new();
    if !l.value.is_nullish() {
        let ty = match l.ty {
            Some(t) if type_width(t).is_some() => t,
            _ => "count",
        };
        let inner = room - vlen(text(p, "prefix")) as f64 - vlen(text(p, "suffix")) as f64;
        let num = if let Value::Num(_) = l.value {
            let natural = type_width(ty).map_or(0.0, |w| w.natural as f64);
            format_value(ty, l.value, inner < natural)
        } else {
            l.value.to_js_string()
        };
        s = format!("{}{num}{}", text(p, "prefix"), text(p, "suffix"));
    }
    let rgb = paint_rgb(l.color, l.value.as_num().unwrap_or(0.0)).unwrap_or(TEXT);
    let body = fit_text(&s, room, align_or(p, "end"), 0.0, "clip");
    block(
        vec![format!("{lbl}{}{body}\x1b[39m", fg_esc(rgb))],
        l.width,
        l.height,
    )
}
