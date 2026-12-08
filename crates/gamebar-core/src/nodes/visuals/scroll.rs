//! The `scroll` visual: a list one item a row. A longer list shows a window of it, with ↑n and ↓n
//! for the items above and below; a long item scrolls sideways. Items are [left, right] pairs (a
//! running subagent and its time), { status, text } tasks marked by status, or plain values. It
//! takes between `min_rows` and `rows` rows.

use super::Leaf;
use super::common::{icon_param, label_of, label_width};
use crate::ansi::TEXT;
use crate::js::{Obj, Value};
use crate::nodes::paint::{blank, block, fg_esc, paint_rgb, rgb_of};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, jmax, text};
use crate::skin::resolve::RNode;
use crate::text::{marquee, scroll_window, vlen};

pub fn params() -> Schema {
    let map = |pairs: &[(&str, &str)]| {
        let mut o = Obj::new();
        for (k, v) in pairs {
            o.set(*k, Value::str(*v));
        }
        Value::Obj(o)
    };
    vec![
        ("icon", icon_param()),
        ("anchor", param("text", Value::str("top"), "Which part of a long list shows: the top, or the boundary between settled and open tasks").allowed(&["top", "boundary"])),
        ("marks", param("map", map(&[("completed", "✅"), ("deleted", "❌"), ("in_progress", "⏩"), ("pending", "🎯")]), "The mark drawn before a task of each status")),
        ("mark_colors", param("map", map(&[("completed", "#60c868"), ("deleted", "#e05440")]), "Colour of the mark of a task of each status")),
        ("settled", param("list", Value::Arr(vec![Value::str("completed"), Value::str("deleted")]), "Task statuses that count as settled, for the boundary anchor")),
        ("marker_color", param("color", Value::str("#deca80"), "Colour of the ↑n and ↓n markers")),
        ("overflow", param("text", Value::str("scroll"), "How an item longer than its row fits: scroll back and forth, or cut it").allowed(&["scroll", "clip"])),
    ]
}

pub fn size(r: &RNode) -> Size {
    let l = label_width(&r.p);
    Size::new(l + 10.0, l + 22.0, f64::INFINITY, 4.0, 1.0)
}

/// `String(v)` of an item's part.
fn s(v: &Value) -> String {
    v.to_js_string()
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let width = l.width;
    let tick = l.ctx.tick;
    let lbl = label_of(p);
    let text_fg = fg_esc(paint_rgb(l.color, 0.0).unwrap_or(TEXT));
    let marker_fg = fg_esc(rgb_of(p.at("marker_color")).unwrap_or(TEXT));
    let overflow = text(p, "overflow");
    let empty = Vec::new();
    let items = l.value.as_arr().unwrap_or(&empty);
    let settled = p.at("settled").as_arr().cloned().unwrap_or_default();
    let boundary = items
        .iter()
        .filter(|it| it.is_plain_object() && settled.iter().any(|x| x.strict_eq(it.get("status"))))
        .count() as i64;
    let win = scroll_window(
        items.len() as i64,
        l.height as i64,
        text(p, "anchor"),
        boundary,
    );
    let start = win.start as usize;
    let end = (start + l.height.max(0.0) as usize).min(items.len());
    let shown = &items[start.min(items.len())..end];
    let marks = p.at("marks").as_obj().cloned().unwrap_or_default();
    let mark_colors = p.at("mark_colors").as_obj().cloned().unwrap_or_default();
    let lines: Vec<String> = shown
        .iter()
        .enumerate()
        .map(|(k, item)| {
            let first = k == 0;
            let last = k == shown.len() - 1;
            let marker = if first && win.up > 0 {
                format!("↑{}", win.up)
            } else if last && win.down > 0 {
                format!("↓{}", win.down)
            } else {
                String::new()
            };
            let tail = if marker.is_empty() {
                String::new()
            } else {
                format!(" {marker}")
            };
            let tail_w = vlen(&tail) as f64;
            let tail_drawn = if tail.is_empty() {
                String::new()
            } else {
                format!("{marker_fg}{tail}")
            };
            if let Value::Arr(pair) = item {
                let right = s(pair.get(1).unwrap_or(&Value::Undefined));
                let right_w = vlen(&right) as f64 + tail_w;
                let left_text = s(pair.first().unwrap_or(&Value::Undefined));
                let room = jmax(0.0, width - vlen(&lbl) as f64 - right_w - 1.0);
                let left = format!(
                    "{lbl}{text_fg}{}",
                    marquee(&left_text, room as i64, tick, overflow)
                );
                return format!(
                    "{left}{}{text_fg}{right}{tail_drawn}\x1b[39m",
                    blank(width - vlen(&left) as f64 - right_w)
                );
            }
            let line = if let Value::Obj(o) = item {
                let status = o.at("status");
                let status_key = status.to_js_string();
                let mark = marks.get(&status_key).map(s).unwrap_or_else(|| "•".into());
                let mark_rgb = mark_colors.get(&status_key).and_then(rgb_of);
                let m = format!("{mark}{}", if vlen(&mark) < 2 { " " } else { "" });
                let max = jmax(0.0, width - vlen(&m) as f64 - 1.0 - tail_w);
                let t = o.at("text");
                let t = if t.is_nullish() { String::new() } else { s(t) };
                format!(
                    "{}{m} {text_fg}{}",
                    mark_rgb.map(fg_esc).unwrap_or_else(|| text_fg.clone()),
                    marquee(&t, max as i64, tick, overflow)
                )
            } else {
                let room = jmax(0.0, width - vlen(&lbl) as f64 - tail_w);
                format!(
                    "{lbl}{text_fg}{}",
                    marquee(&s(item), room as i64, tick, overflow)
                )
            };
            format!(
                "{line}{}{tail_drawn}\x1b[39m",
                blank(width - tail_w - vlen(&line) as f64)
            )
        })
        .collect();
    block(lines, width, l.height)
}
