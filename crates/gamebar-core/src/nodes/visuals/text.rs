//! The `text` visual: the value as text. A value of a formatted type (a duration, a time, money, a
//! ratio, a count, a percent) is formatted by its type's bounded formatter and takes its width from
//! the type; a name or label takes the skin's width. Text longer than its columns scrolls back and
//! forth with the render tick, or is cut; linked text is drawn as a terminal hyperlink.

use super::Leaf;
use super::common::{icon_param, label_of, label_width, text_of};
use super::label::align_or;
use crate::ansi::TEXT;
use crate::js::{Value, js_trim};
use crate::metrics::format::{format_value, is_formatted_type, type_width};
use crate::nodes::paint::{block, fg_esc, pad, paint_rgb};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, num, text};
use crate::skin::resolve::RNode;
use crate::text::{marquee, vlen, wrap_link};

pub const ACCEPTS: [&str; 9] = [
    "label", "name", "enum", "duration", "time", "ratio", "money", "count", "percent",
];

pub fn params() -> Schema {
    vec![
        ("icon", icon_param()),
        ("overflow", param("text", Value::str("scroll"), "How a value longer than its columns fits: scroll back and forth, or cut it with an ellipsis (clip; ellipsis is the same)").allowed(&["scroll", "clip", "ellipsis"])),
        ("link", param("boolean", Value::Bool(true), "Draw a value that links somewhere as a terminal hyperlink")),
        ("words", param("integer", Value::Num(0.0), "Draw only the value's first this many words (a model's name without its version); 0 draws it all").min(0.0)),
    ]
}

pub fn size(r: &RNode) -> Size {
    let lbl = label_width(&r.p);
    if let Some(w) = r.ty.and_then(type_width) {
        return Size::new(
            lbl + w.min as f64,
            lbl + w.natural as f64,
            lbl + w.natural as f64,
            1.0,
            1.0,
        );
    }
    Size::new(lbl + 10.0, lbl + 24.0, f64::INFINITY, 1.0, 1.0)
}

/// `s.trim().split(/\s+/)`
fn words_of(s: &str) -> Vec<String> {
    let t = js_trim(s);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_space = false;
    for c in t.chars() {
        if crate::js::is_js_whitespace(c) {
            if !in_space {
                out.push(std::mem::take(&mut cur));
                in_space = true;
            }
        } else {
            cur.push(c);
            in_space = false;
        }
    }
    out.push(cur);
    out
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let lbl = label_of(p);
    let room = l.width - vlen(&lbl) as f64;
    if room < 0.0 {
        return block(
            vec![marquee(&lbl, l.width as i64, 0.0, "clip")],
            l.width,
            l.height,
        );
    }
    let ty = l.ty.unwrap_or("");
    let (mut t, url) = if l.value.is_nullish() {
        (String::new(), None)
    } else if is_formatted_type(ty) && !matches!(l.value, Value::Str(_)) {
        let natural = type_width(ty).map_or(0.0, |w| w.natural as f64);
        (format_value(ty, l.value, room < natural), None)
    } else {
        text_of(l.value)
    };
    let words = num(p, "words");
    if words > 0.0 {
        let w = words_of(&t);
        let take = crate::nodes::paint::count(words.ceil()).min(w.len());
        t = w[..take].join(" ");
    }
    let shown = match (&url, p.at("link").truthy()) {
        (Some(u), true) => wrap_link(&t, u),
        _ => t.clone(),
    };
    let body = if vlen(&t) as f64 <= room {
        pad(&shown, room, align_or(p, "start"))
    } else {
        let mode = if text(p, "overflow") == "scroll" {
            "scroll"
        } else {
            "clip"
        };
        marquee(&shown, room as i64, l.ctx.tick, mode)
    };
    let pct = l.value.as_num().unwrap_or(0.0);
    let rgb = paint_rgb(l.color, pct).unwrap_or(TEXT);
    block(
        vec![format!("{lbl}{}{body}\x1b[39m", fg_esc(rgb))],
        l.width,
        l.height,
    )
}
