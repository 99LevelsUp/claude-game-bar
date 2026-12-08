//! Parameter schemas of the skin's nodes. Every parameter a node kind reads is declared with its
//! type, default and meaning, so a skin can be checked and a configurator can offer each parameter
//! without knowing the kind.
//!
//! A schema entry: type, default, meaning, and optionally allowed values, keywords, a range, and
//! whether it is measured.
//!   text       a string; `allowed` lists the only values it may take
//!   integer    a whole number between `min` and `max` when they are given
//!   number     a finite number between `min` and `max` when they are given
//!   boolean    true or false
//!   color      "#rrggbb" or "#rgb", or one of `keywords`
//!   paint      how a value colours itself: "threshold" (green to yellow to red), a colour, a list of
//!              colours spread evenly over 0-100, or a list of [value, colour] stops; "" for the
//!              kind's own colour
//!   map        a table of names to strings, laid over the default
//!   list       a list of strings
//!   asset      a reference to an asset file or folder ("game:path"), "" for none
//!   node       one child: an element id, an inline node, or { ref, vars }
//!   nodes      a list of children
//!   cases      a switch's cases: [{ when?, node }]
//! `measured` marks a parameter the fit reads to size a node: an expression in it that reads a
//! metric is reported, because the bar may then jump with the value.
//!
//! Any parameter (but a node, nodes or cases) may be an expression. The loader compiles it; the
//! render evaluates it and checks the result against the same schema (`check_value`).

use std::sync::LazyLock;

use crate::js::{Value, json_stringify, num_to_string};

/// One parameter's declaration.
#[derive(Clone, Debug)]
pub struct Param {
    pub ty: &'static str,
    pub default: Value,
    pub meaning: &'static str,
    pub allowed: Option<Vec<&'static str>>,
    pub keywords: Vec<&'static str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub measured: bool,
}

/// A kind's parameters in declaration order.
pub type Schema = Vec<(&'static str, Param)>;

pub fn param(ty: &'static str, default: Value, meaning: &'static str) -> Param {
    Param {
        ty,
        default,
        meaning,
        allowed: None,
        keywords: Vec::new(),
        min: None,
        max: None,
        measured: false,
    }
}

impl Param {
    pub fn allowed(mut self, values: &[&'static str]) -> Param {
        self.allowed = Some(values.to_vec());
        self
    }
    pub fn keywords(mut self, values: &[&'static str]) -> Param {
        self.keywords = values.to_vec();
        self
    }
    pub fn min(mut self, v: f64) -> Param {
        self.min = Some(v);
        self
    }
    pub fn max(mut self, v: f64) -> Param {
        self.max = Some(v);
        self
    }
    pub fn measured(mut self) -> Param {
        self.measured = true;
        self
    }
}

/// The entry `name` of a schema.
pub fn lookup<'a>(schema: &'a Schema, name: &str) -> Option<&'a Param> {
    schema.iter().find(|(k, _)| *k == name).map(|(_, p)| p)
}

/// `{ ...a, ...b }`: `b`'s entries replace `a`'s in place, the others follow in order.
pub fn merge(a: &Schema, b: &Schema) -> Schema {
    let mut out = a.clone();
    for (k, p) in b {
        match out.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = p.clone(),
            None => out.push((k, p.clone())),
        }
    }
    out
}

/// `#rrggbb` or `#rgb`.
pub fn is_hex(v: &Value) -> bool {
    v.as_str().is_some_and(is_hex_str)
}

fn is_hex_str(s: &str) -> bool {
    let Some(h) = s.strip_prefix('#') else {
        return false;
    };
    (h.len() == 6 || h.len() == 3) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// "#rgb" as "#rrggbb"; anything else as it is.
pub fn long_hex(v: &Value) -> Value {
    if let Some(s) = v.as_str()
        && let Some(h) = s.strip_prefix('#')
        && h.len() == 3
        && h.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let mut out = String::from("#");
        for c in h.chars() {
            out.push(c);
            out.push(c);
        }
        return Value::Str(out);
    }
    v.clone()
}

fn is_stop(p: &Value) -> bool {
    matches!(p, Value::Arr(a) if a.len() == 2 && matches!(a[0], Value::Num(_)) && is_hex(&a[1]))
}

/// `Number.isInteger(v)`
pub fn is_integer(v: &Value) -> bool {
    matches!(v, Value::Num(n) if n.is_finite() && n.trunc() == *n)
}

/// The structural types: a node's children, places and cases.
pub fn is_structural(ty: &str) -> bool {
    matches!(ty, "node" | "nodes" | "cases")
}

fn passes(ty: &str, v: &Value, s: &Param) -> bool {
    match ty {
        "text" | "asset" => matches!(v, Value::Str(_)),
        "integer" => is_integer(v),
        "number" => v.is_finite_num(),
        "boolean" => matches!(v, Value::Bool(_)),
        "color" => is_hex(v) || v.as_str().is_some_and(|x| s.keywords.contains(&x)),
        "paint" => {
            v.as_str() == Some("threshold")
                || v.as_str() == Some("")
                || is_hex(v)
                || matches!(v, Value::Arr(a) if !a.is_empty() && (a.iter().all(is_hex) || a.iter().all(is_stop)))
        }
        "map" => {
            matches!(v, Value::Obj(o) if o.values().iter().all(|x| matches!(x, Value::Str(_))))
        }
        "list" => matches!(v, Value::Arr(a) if a.iter().all(|x| matches!(x, Value::Str(_)))),
        _ => false,
    }
}

/// Whether `v` is a valid value for `s`, and the value to keep (a normalised colour): None when it
/// is not.
pub fn check_value(s: &Param, v: &Value) -> Option<Value> {
    if v.is_nullish() {
        return None;
    }
    let mut v = v.clone();
    if s.ty == "integer"
        && let Value::Num(n) = v
        && n.is_finite()
        && n.trunc() != n
    {
        v = Value::Num(crate::js::math_round(n));
    }
    if !passes(s.ty, &v, s) {
        return None;
    }
    if let Some(allowed) = &s.allowed
        && !v.as_str().is_some_and(|x| allowed.contains(&x))
    {
        return None;
    }
    // `v < min` and `v > max` compare numbers; any other value converts to a number first.
    if let Some(min) = s.min
        && v.to_number() < min
    {
        return None;
    }
    if let Some(max) = s.max
        && v.to_number() > max
    {
        return None;
    }
    if s.ty == "color" {
        return Some(long_hex(&v));
    }
    if s.ty == "paint" {
        if let Value::Arr(a) = &v {
            return Some(Value::Arr(
                a.iter()
                    .map(|x| match x {
                        Value::Arr(st) if is_stop(x) => {
                            Value::Arr(vec![st[0].clone(), long_hex(&st[1])])
                        }
                        _ => long_hex(x),
                    })
                    .collect(),
            ));
        }
        return Some(long_hex(&v));
    }
    Some(v)
}

/// What a parameter may be, in words.
pub fn describe_allowed(s: &Param) -> String {
    if let Some(allowed) = &s.allowed {
        let list: Vec<String> = allowed
            .iter()
            .map(|a| json_stringify(&Value::str(*a), "").unwrap_or_default())
            .collect();
        return format!("one of {}", list.join(", "));
    }
    if s.ty == "color" {
        let kw: String = s.keywords.iter().map(|k| format!(" or \"{k}\"")).collect();
        return format!("\"#rrggbb\"{kw}");
    }
    if s.ty == "paint" {
        return "a colour, a list of colours, a list of [value, colour] stops, or \"threshold\""
            .into();
    }
    let range = match (s.min, s.max) {
        (Some(a), Some(b)) => format!(" from {} to {}", num_to_string(a), num_to_string(b)),
        (Some(a), None) => format!(" of at least {}", num_to_string(a)),
        _ => String::new(),
    };
    let article = if s.ty.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{article} {}{range}", s.ty)
}

pub const ALIGN: [&str; 3] = ["start", "center", "end"];
pub const PLACES: [&str; 9] = [
    "top_left",
    "top",
    "top_right",
    "left",
    "center",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];
pub const EMPTY: [&str; 4] = ["collapse", "blank", "zero", "full"];

/// The most columns and rows a size setting may ask for. Far beyond any terminal, but bounded, so
/// a mistyped size (or an expression that runs away) is reported and drawn with its default
/// instead of building a line no string can hold.
pub const MAX_COLUMNS: f64 = 1000.0;
pub const MAX_ROWS: f64 = 200.0;

/// The settings every node has. A null default means "the kind's own".
pub static SHARED: LazyLock<Schema> = LazyLock::new(|| {
    vec![
        (
            "width",
            param(
                "integer",
                Value::Null,
                "Natural width in columns: what the node wants",
            )
            .min(0.0)
            .max(MAX_COLUMNS)
            .measured(),
        ),
        (
            "min_width",
            param(
                "integer",
                Value::Null,
                "The fewest columns the node can live with",
            )
            .min(0.0)
            .max(MAX_COLUMNS)
            .measured(),
        ),
        (
            "max_width",
            param("integer", Value::Null, "The most columns the node can use")
                .min(0.0)
                .max(MAX_COLUMNS)
                .measured(),
        ),
        (
            "grow",
            param(
                "number",
                Value::Num(0.0),
                "How much of a parent's spare room the node takes (0 = none)",
            )
            .min(0.0),
        ),
        (
            "rows",
            param("integer", Value::Null, "The rows the node wants")
                .min(0.0)
                .max(MAX_ROWS)
                .measured(),
        ),
        (
            "min_rows",
            param(
                "integer",
                Value::Null,
                "The fewest rows the node can live with",
            )
            .min(0.0)
            .max(MAX_ROWS)
            .measured(),
        ),
        (
            "priority",
            param(
                "integer",
                Value::Null,
                "Marks the node optional: it may be dropped when room runs out, the lowest first",
            ),
        ),
        (
            "empty",
            param(
                "text",
                Value::str("collapse"),
                "What the node does when it has nothing to show",
            )
            .allowed(&EMPTY),
        ),
        (
            "empty_when",
            param(
                "boolean",
                Value::Bool(false),
                "While true, the node counts as having nothing to show",
            ),
        ),
        (
            "align",
            param(
                "text",
                Value::Null,
                "Where the node's content sits inside the width it was given",
            )
            .allowed(&ALIGN),
        ),
        (
            "color",
            param(
                "paint",
                Value::Null,
                "Its text colour; inherited from its parent when not set",
            ),
        ),
        (
            "background",
            param(
                "color",
                Value::Null,
                "Its background; inherited from its parent when not set",
            )
            .keywords(&["none", "term-bg"]),
        ),
        (
            "script",
            param("asset", Value::Null, "A script asset run each render"),
        ),
        (
            "place",
            param(
                "text",
                Value::str("center"),
                "Where the node sits inside a layers container",
            )
            .allowed(&PLACES),
        ),
    ]
});

/// Keys a node table may hold besides its parameters.
pub const NODE_KEYS: [&str; 5] = ["kind", "metric", "vars", "ref", "id"];

/// The parameters the format specifies but 3.0.0 does not build, by kind ("*" for every kind).
pub fn reserved_params(kind: &str) -> &'static [&'static str] {
    match kind {
        "*" => &["value", "type"],
        "number" => &["trend", "trend_window", "currency"],
        "bar" | "meter" => &["trend", "trend_window"],
        "list" | "box" => &["joined"],
        "sprite" => &["draw"],
        _ => &[],
    }
}

/// Node kinds the format specifies but 3.0.0 does not build.
pub const RESERVED_KINDS: [&str; 4] = ["each", "rule", "image", "marks"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_checked_and_normalised() {
        let color = param("color", Value::Null, "").keywords(&["none"]);
        assert_eq!(
            check_value(&color, &Value::str("#abc")).unwrap().as_str(),
            Some("#aabbcc")
        );
        assert_eq!(
            check_value(&color, &Value::str("none")).unwrap().as_str(),
            Some("none")
        );
        assert!(check_value(&color, &Value::str("red")).is_none());
        let int = param("integer", Value::Null, "").min(0.0).max(10.0);
        assert_eq!(
            check_value(&int, &Value::Num(2.5)).unwrap().as_num(),
            Some(3.0)
        );
        assert!(check_value(&int, &Value::Num(11.0)).is_none());
        assert_eq!(describe_allowed(&int), "an integer from 0 to 10");
        assert_eq!(describe_allowed(&color), "\"#rrggbb\" or \"none\"");
        let text = param("text", Value::Null, "").allowed(&["a", "b"]);
        assert_eq!(describe_allowed(&text), "one of \"a\", \"b\"");
    }
}
