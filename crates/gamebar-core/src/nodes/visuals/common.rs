//! What the metric visuals share: the icon in front of a value, a value's text, the platform's
//! icons for the names the metrics report, and how a visual reports its size.
//!
//! A leaf reports its size from its parameters and its value's type, never from the current value;
//! the shared settings (width, min_width, ...) are laid over it by the fit. It draws `height` lines
//! of exactly `width` columns; its value is undefined when there is nothing to draw (the node keeps
//! its place blank).

use crate::js::{Obj, Value};
use crate::nodes::schema::{Param, param};
use crate::text::vlen;

pub fn icon_param() -> Param {
    param(
        "text",
        Value::str(""),
        "An icon or word drawn in front of the value",
    )
    .measured()
}

/// The icon in front of a value and the space after it, or nothing.
pub fn label_of(p: &Obj) -> String {
    let icon = p.at("icon");
    if icon.truthy() {
        format!("{} ", icon.to_js_string())
    } else {
        String::new()
    }
}

pub fn label_width(p: &Obj) -> f64 {
    vlen(&label_of(p)) as f64
}

/// A value as (text, url): linked text keeps its address.
pub fn text_of(value: &Value) -> (String, Option<String>) {
    match value {
        Value::Obj(o) => {
            let t = o.at("text");
            let text = if t.is_nullish() {
                String::new()
            } else {
                t.to_js_string()
            };
            let url = o.at("url");
            (
                text,
                if url.truthy() {
                    Some(url.to_js_string())
                } else {
                    None
                },
            )
        }
        Value::Undefined | Value::Null => (String::new(), None),
        v => (v.to_js_string(), None),
    }
}

/// Platform icons for the values the metrics report as names: effort levels, permission modes,
/// the thinking and fast flags, output styles and the parts of a git working state.
pub fn platform_icons() -> Obj {
    let mut o = Obj::new();
    for (k, v) in [
        ("low", "🌒"),
        ("medium", "🌓"),
        ("high", "🌔"),
        ("xhigh", "🌕"),
        ("max", "🌞"),
        ("plan", "📋"),
        ("auto", "⏩"),
        ("acceptEdits", "⏩"),
        ("bypassPermissions", "⏩"),
        ("thinking", "💭"),
        ("fast", "🚀"),
        // A list item [name, state] with an icon of its own for that state is drawn as that icon
        // alone.
        ("thinking.on", "💡"),
        ("thinking.off", "👄"),
        ("fast.on", "🏃"),
        ("fast.off", "🚶"),
        // Output styles as people; every icon is a single code point.
        ("default", "👷"),
        ("explanatory", "💁"),
        ("learning", "🙋"),
        ("changed", "✎"),
        ("behind", "↓"),
        ("ahead", "↑"),
    ] {
        o.set(k, Value::str(v));
    }
    o
}

/// Every semantic type but the conversation: what a picture driven by a script may bind.
pub const ANY_TYPE: [&str; 14] = [
    "percent", "count", "money", "duration", "time", "ratio", "label", "name", "enum", "flags",
    "counts", "items", "series", "channels",
];
