//! Bounded formatters: one per formatted value type of the metric catalogue, shared by the bar's
//! visuals and the chat's facts. Each turns a raw value into text that is never wider than its
//! type's natural width, and in its compact form never wider than its minimum width, so a skin can
//! size a value by its type alone and the bar never moves when the value changes.
//!
//! The types and their widths (natural / compact):
//!   percent   0-100                      "100%" 4 / "100" 3
//!   count     a whole number >= 0         "12.3k" 5 / "123k" 4
//!   money     US dollars                  "$12.34" 6 / "$12" 4
//!   duration  seconds                     "4h59m" 5 / "5h" 3 (compact rounds)
//!   time      seconds since midnight      "14:23" 5 / 5
//!   ratio     [done, total]               "12/34" 5 / "12" 2

use crate::js::{Value, math_round, num_to_string, to_fixed};

/// A formatted type's widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeWidth {
    pub natural: usize,
    pub min: usize,
}

/// The widths of a formatted type, or None for a type without a bounded formatter.
pub fn type_width(kind: &str) -> Option<TypeWidth> {
    let (natural, min) = match kind {
        "percent" => (4, 3),
        "count" => (5, 4),
        "money" => (6, 4),
        "duration" => (5, 3),
        "time" => (5, 5),
        "ratio" => (5, 2),
        _ => return None,
    };
    Some(TypeWidth { natural, min })
}

fn n(x: f64) -> String {
    num_to_string(x)
}

fn pad2(x: f64) -> String {
    crate::js::pad_start(&n(x), 2, "0")
}

fn percent(v: f64, compact: bool) -> String {
    let p = math_round(v.clamp(0.0, 100.0));
    if compact { n(p) } else { format!("{}%", n(p)) }
}

fn count(v: f64, compact: bool) -> String {
    let x0 = math_round(v).max(0.0);
    if x0 < 1000.0 {
        return n(x0);
    }
    for (size, unit) in [(1e3, "k"), (1e6, "M"), (1e9, "G")] {
        let x = x0 / size;
        if x >= 999.5 {
            continue;
        }
        if x < 9.95 || (x < 99.5 && !compact) {
            return format!("{}{unit}", to_fixed(x, 1));
        }
        return format!("{}{unit}", n(math_round(x)));
    }
    "999G".into()
}

fn money(v: f64, compact: bool) -> String {
    let x = v.max(0.0);
    if compact {
        if x < 999.5 {
            return format!("${}", n(math_round(x)));
        }
        return format!("${}k", n(math_round(x / 1000.0).min(99.0)));
    }
    if x < 99.995 {
        return format!("${}", to_fixed(x, 2));
    }
    if x < 9999.5 {
        return format!("${}", n(math_round(x)));
    }
    format!("${}k", n(math_round(x / 1000.0).min(9999.0)))
}

fn duration(v: f64, compact: bool) -> String {
    if compact {
        return compact_duration(v.trunc().max(0.0));
    }
    let mut secs = v.trunc().max(0.0);
    let d = (secs / 86400.0).floor();
    secs %= 86400.0;
    let h = (secs / 3600.0).floor();
    secs %= 3600.0;
    let m = (secs / 60.0).floor();
    let s = secs % 60.0;
    if d != 0.0 {
        return if d >= 10.0 {
            format!("{}d", n(d.min(999.0)))
        } else {
            format!("{}d{}h", n(d), n(h))
        };
    }
    if h != 0.0 {
        return if h >= 10.0 {
            format!("{}h", n(h))
        } else {
            format!("{}h{}m", n(h), pad2(m))
        };
    }
    if m != 0.0 {
        return format!("{}m", n(m));
    }
    format!("{}s", n(s))
}

/// The largest unit, rounded to the nearest: a reset 1 h 49 min away reads 2h.
fn compact_duration(secs: f64) -> String {
    if secs < 60.0 {
        return format!("{}s", n(secs));
    }
    let m = math_round(secs / 60.0);
    if m < 60.0 {
        return format!("{}m", n(m));
    }
    let h = math_round(secs / 3600.0);
    if h < 24.0 {
        return format!("{}h", n(h));
    }
    format!("{}d", n(math_round(secs / 86400.0).min(99.0)))
}

fn time(v: f64) -> String {
    let secs = ((v.trunc() % 86400.0) + 86400.0) % 86400.0;
    format!(
        "{}:{}",
        pad2((secs / 3600.0).floor()),
        pad2(((secs % 3600.0) / 60.0).floor())
    )
}

fn ratio(v: &Value, compact: bool) -> String {
    let Some(a) = v.as_arr() else {
        return String::new();
    };
    if a.len() < 2 || !a[0].is_finite_num() || !a[1].is_finite_num() {
        return String::new();
    }
    let done = math_round(a[0].to_number()).max(0.0);
    let total = math_round(a[1].to_number()).max(0.0);
    if compact {
        return n(done.min(99.0));
    }
    if done <= 99.0 && total <= 99.0 {
        return format!("{}/{}", n(done), n(total));
    }
    n(done.min(999.0))
}

/// Does `kind` have a bounded formatter?
pub fn is_formatted_type(kind: &str) -> bool {
    type_width(kind).is_some()
}

/// `value` of `kind` as text, compact when asked. A value that is already text is returned as it
/// is; a missing value is "".
pub fn format_value(kind: &str, value: &Value, compact: bool) -> String {
    match value {
        Value::Undefined | Value::Null => return String::new(),
        Value::Str(s) => return s.clone(),
        _ => {}
    }
    if !is_formatted_type(kind) {
        return value.to_js_string();
    }
    if kind == "ratio" {
        return ratio(value, compact);
    }
    let Some(x) = value.as_num().filter(|x| x.is_finite()) else {
        return String::new();
    };
    match kind {
        "percent" => percent(x, compact),
        "count" => count(x, compact),
        "money" => money(x, compact),
        "duration" => duration(x, compact),
        "time" => time(x),
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(kind: &str, v: f64, compact: bool) -> String {
        format_value(kind, &Value::Num(v), compact)
    }

    #[test]
    fn formats_stay_within_their_widths() {
        assert_eq!(f("percent", 99.6, false), "100%");
        assert_eq!(f("percent", 42.4, true), "42");
        assert_eq!(f("count", 999.0, false), "999");
        assert_eq!(f("count", 12345.0, false), "12.3k");
        assert_eq!(f("count", 12345.0, true), "12k");
        assert_eq!(f("count", 9950.0, false), "9.9k"); // 9.95 is 9.9499999... in binary
        assert_eq!(f("count", 123456.0, false), "123k");
        assert_eq!(f("count", 999_600.0, false), "1.0M");
        assert_eq!(f("money", 1.83, false), "$1.83");
        assert_eq!(f("money", 123.4, false), "$123");
        assert_eq!(f("money", 12345.0, true), "$12k");
        assert_eq!(f("duration", 17940.0, false), "4h59m");
        assert_eq!(f("duration", 6540.0, true), "2h");
        assert_eq!(f("duration", 273600.0, false), "3d4h");
        assert_eq!(f("duration", 59.0, false), "59s");
        assert_eq!(f("time", 51780.0, false), "14:23");
        assert_eq!(
            format_value("ratio", &Value::Arr(vec![2.0.into(), 5.0.into()]), false),
            "2/5"
        );
        assert_eq!(format_value("label", &Value::str("x"), false), "x");
        assert_eq!(format_value("percent", &Value::Undefined, false), "");
        assert_eq!(f("percent", f64::NAN, false), "");
    }
}
