//! The `state` visual: a known value as its icon (an effort level as a moon phase), a list of flags
//! as icons (thinking on, fast off), or a list of [part, count] as icon and count (git work). It is
//! as wide as its icons; with show_text a single value's text follows its icon when there is room,
//! and its minimum is the icon alone.

use super::Leaf;
use super::common::{platform_icons, text_of};
use super::label::align_or;
use crate::ansi::TEXT;
use crate::js::{Obj, Value};
use crate::metrics::format::format_value;
use crate::nodes::paint::{block, fg_esc, fit_text, paint_rgb};
use crate::nodes::schema::{MAX_ROWS, Schema, param};
use crate::nodes::{Size, jmax, jmax_all, jmin, num, text};
use crate::skin::resolve::RNode;
use crate::text::vlen;

pub const ACCEPTS: [&str; 3] = ["enum", "flags", "counts"];

/// A part's count, compact: up to 3 columns ("12k", "999").
const COUNT_W: f64 = 3.0;

pub fn params() -> Schema {
    vec![
        (
            "icons",
            param(
                "map",
                Value::Obj(platform_icons()),
                "The icon for each value or name, and for a list item's `name.value`",
            ),
        ),
        (
            "other",
            param(
                "text",
                Value::str(""),
                "The icon for a value the map has none for; empty draws the value as it is",
            )
            .measured(),
        ),
        (
            "show_text",
            param(
                "boolean",
                Value::Bool(false),
                "Draw a single value's text after its icon when there is room",
            ),
        ),
        (
            "sep",
            param(
                "text",
                Value::str(" "),
                "What separates the items of a list",
            )
            .measured(),
        ),
        (
            "items",
            param(
                "integer",
                Value::Num(2.0),
                "How many items of a list it keeps room for",
            )
            .min(1.0)
            .max(MAX_ROWS)
            .measured(),
        ),
    ]
}

fn icon_of(p: &Obj, name: &str) -> Option<String> {
    p.at("icons").as_obj()?.get(name).map(|v| v.to_js_string())
}

/// The widest icon of a single value: its map's widest, else two columns.
fn icon_width(p: &Obj) -> f64 {
    let icons = p
        .at("icons")
        .as_obj()
        .map(|o| {
            o.values()
                .iter()
                .map(|v| vlen(&v.to_js_string()) as f64)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let other = text(p, "other");
    jmax(
        jmax(1.0, jmax_all(icons)),
        if other.is_empty() {
            0.0
        } else {
            vlen(other) as f64
        },
    )
}

pub fn size(r: &RNode) -> Size {
    let p = &r.p;
    let iw = jmin(2.0, icon_width(p));
    let items = num(p, "items");
    let sep = vlen(text(p, "sep")) as f64;
    match r.ty {
        Some("flags") => {
            let w = items * iw + (items - 1.0) * sep;
            Size::new(w, w, w, 1.0, 1.0)
        }
        Some("counts") => {
            let w = items * (iw + 1.0 + COUNT_W) + (items - 1.0) * sep;
            Size::new(w, w, w, 1.0, 1.0)
        }
        _ => {
            let nat = if p.at("show_text").truthy() {
                iw + 1.0 + 8.0
            } else {
                iw
            };
            Size::new(iw, nat, nat, 1.0, 1.0)
        }
    }
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let mut s = String::new();
    if let Value::Arr(items) = l.value {
        s = items
            .iter()
            .map(|item| {
                let Value::Arr(pair) = item else {
                    let name = item.to_js_string();
                    return icon_of(p, &name).unwrap_or(name);
                };
                let a = pair.first().cloned().unwrap_or_default();
                let b = pair.get(1).cloned().unwrap_or_default();
                let own_key = format!("{}.{}", a.to_js_string(), b.to_js_string());
                if let Some(own) = icon_of(p, &own_key).filter(|x| !x.is_empty()) {
                    return own;
                }
                let n = match b {
                    Value::Num(_) => format_value("count", &b, true),
                    _ => b.to_js_string(),
                };
                let icon = icon_of(p, &a.to_js_string()).unwrap_or_else(|| a.to_js_string());
                format!("{icon} {n}")
            })
            .collect::<Vec<_>>()
            .join(text(p, "sep"));
    } else if !l.value.is_nullish() {
        let (t, _) = text_of(l.value);
        let other = text(p, "other");
        let ic = icon_of(p, &t).or_else(|| (!other.is_empty()).then(|| other.to_string()));
        s = match ic {
            None => t,
            Some(ic) => {
                if p.at("show_text").truthy() && vlen(&ic) as f64 + 1.0 + vlen(&t) as f64 <= l.width
                {
                    format!("{ic} {t}")
                } else {
                    ic
                }
            }
        };
    }
    let rgb = paint_rgb(l.color, 0.0).unwrap_or(TEXT);
    block(
        vec![format!(
            "{}{}\x1b[39m",
            fg_esc(rgb),
            fit_text(&s, l.width, align_or(p, "start"), 0.0, "clip")
        )],
        l.width,
        l.height,
    )
}
