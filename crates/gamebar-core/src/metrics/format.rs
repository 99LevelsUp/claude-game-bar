//! Bounded formatters: one per formatted value type of the metric catalogue. Each turns a raw
//! value into text that is never wider than its type's natural width, and in its compact form never
//! wider than its minimum width, so a skin can size a value by its type alone and the bar never
//! moves when the value changes.
//!
//! The types and their widths (natural / compact):
//!   percent   0-100                      "100%" 4 / "100" 3
//!   count     a whole number >= 0         "12.3k" 5 / "123k" 4
//!   money     US dollars                  "$12.34" 6 / "$12" 4
//!   duration  seconds                     "4h59m" 5 / "5h" 3 (compact rounds)
//!   time      seconds since midnight      "14:23" 5 / 5
//!   ratio     [done, total]               "12/34" 5 / "12" 2

use super::value::{Kind, MetricValue};

/// A formatted type's widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeWidth {
    pub natural: usize,
    pub min: usize,
}

/// The widths of a formatted type, or None for a type without a bounded formatter.
pub fn type_width(kind: Kind) -> Option<TypeWidth> {
    let (natural, min) = match kind {
        Kind::Percent => (4, 3),
        Kind::Count => (5, 4),
        Kind::Money => (6, 4),
        Kind::Duration => (5, 3),
        Kind::Time => (5, 5),
        Kind::Ratio => (5, 2),
        Kind::Text | Kind::Enum | Kind::Items | Kind::Counts | Kind::Series => return None,
    };
    Some(TypeWidth { natural, min })
}

/// `x` (0 or more) with `digits` decimals, half rounded up. Rust's own formatting rounds an exact
/// half to the even digit, which writes 1250 as 1.2k.
fn fixed(x: f64, digits: usize) -> String {
    let scale = 10f64.powi(digits as i32);
    let scaled = x * scale;
    let exact = x.mul_add(scale, -scaled) == 0.0;
    if exact && scaled.fract() == 0.5 {
        return format!("{:.digits$}", scaled.ceil() / scale);
    }
    format!("{x:.digits$}")
}

fn percent(v: f64, compact: bool) -> String {
    let p = v.clamp(0.0, 100.0).round();
    if compact {
        format!("{p}")
    } else {
        format!("{p}%")
    }
}

fn count(v: f64, compact: bool) -> String {
    let x0 = v.max(0.0).round();
    if x0 < 1000.0 {
        return format!("{x0}");
    }
    for (size, unit) in [(1e3, "k"), (1e6, "M"), (1e9, "G")] {
        let x = x0 / size;
        if x >= 999.5 {
            continue;
        }
        if x < 9.95 || (x < 99.5 && !compact) {
            return format!("{}{unit}", fixed(x, 1));
        }
        return format!("{}{unit}", x.round());
    }
    "999G".into()
}

fn money(v: f64, compact: bool) -> String {
    let x = v.max(0.0);
    if x < 99.995 && !compact {
        return format!("${}", fixed(x, 2));
    }
    if x < 999.5 {
        return format!("${}", x.round());
    }
    format!("${}k", (x / 1000.0).round().min(99.0))
}

/// Whole days, hours, minutes and seconds of `secs`.
fn split_duration(secs: f64) -> [u64; 4] {
    let s = secs.max(0.0) as u64;
    [s / 86400, s % 86400 / 3600, s % 3600 / 60, s % 60]
}

fn duration(v: f64, compact: bool) -> String {
    if compact {
        return compact_duration(v.trunc().max(0.0));
    }
    match split_duration(v) {
        [0, 0, 0, s] => format!("{s}s"),
        [0, 0, m, _] => format!("{m}m"),
        [0, h, m, _] if h < 10 => format!("{h}h{m:02}m"),
        [0, h, _, _] => format!("{h}h"),
        [d, h, _, _] if d < 10 => format!("{d}d{h:02}h"),
        [d, _, _, _] => format!("{}d", d.min(999)),
    }
}

/// The largest unit, rounded to the nearest: a reset 1 h 49 min away reads 2h.
fn compact_duration(secs: f64) -> String {
    if secs < 60.0 {
        return format!("{secs}s");
    }
    let m = (secs / 60.0).round();
    if m < 60.0 {
        return format!("{m}m");
    }
    let h = (secs / 3600.0).round();
    if h < 24.0 {
        return format!("{h}h");
    }
    format!("{}d", (secs / 86400.0).round().min(99.0))
}

fn time(v: f64) -> String {
    let [_, h, m, _] = split_duration(v.trunc().rem_euclid(86400.0));
    format!("{h:02}:{m:02}")
}

fn ratio(done: f64, total: f64, compact: bool) -> String {
    let done = done.max(0.0).round();
    let total = total.max(0.0).round();
    if compact {
        return format!("{}", done.min(99.0));
    }
    if done <= 99.0 && total <= 99.0 {
        return format!("{done}/{total}");
    }
    format!("{}", done.min(999.0))
}

/// The value as text, compact when asked. A list or a series has no text of its own: "".
pub fn format_value(value: &MetricValue, compact: bool) -> String {
    match value {
        MetricValue::Percent(n) => percent(*n, compact),
        MetricValue::Count(n) => count(*n, compact),
        MetricValue::Money(n) => money(*n, compact),
        MetricValue::Duration(n) => duration(*n, compact),
        MetricValue::Time(n) => time(*n),
        MetricValue::Ratio { done, total } => ratio(*done, *total, compact),
        MetricValue::Text { text, .. } | MetricValue::Enum(text) => text.clone(),
        MetricValue::Items(_) | MetricValue::Counts(_) | MetricValue::Series(_) => String::new(),
    }
}

/// What a value consists of, for a text that puts it together in its own way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    /// The value without its unit; of a ratio, what is done.
    pub value: String,
    pub unit: &'static str,
    /// What the value can reach; empty for one without such an end.
    pub max: String,
}

pub fn parts(value: &MetricValue, compact: bool) -> Parts {
    let whole = |n: f64| format!("{}", n.clamp(0.0, 999.0).round());
    let (value, unit, max) = match value {
        MetricValue::Percent(n) => (percent(*n, true), "%", "100".into()),
        MetricValue::Money(n) => (money(*n, compact).split_off(1), "$", String::new()),
        MetricValue::Ratio { done, total } => (whole(*done), "", whole(*total)),
        other => (format_value(other, compact), "", String::new()),
    };
    Parts { value, unit, max }
}

/// The widest that the value, the unit and the end of a formatted type get.
pub fn part_widths(kind: Kind, compact: bool) -> Option<[usize; 3]> {
    let width = type_width(kind)?;
    let whole = if compact { width.min } else { width.natural };
    Some(match kind {
        Kind::Percent => [3, 1, 3],
        Kind::Money => [whole - 1, 1, 0],
        Kind::Ratio => [3, 0, 3],
        _ => [whole, 0, 0],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use MetricValue::{Count, Duration, Money, Percent, Ratio, Time};

    #[test]
    fn values_are_written_by_their_type() {
        let ratio = |done, total| Ratio { done, total };
        for (value, natural, compact) in [
            (Percent(99.6), "100%", "100"),
            (Percent(42.4), "42%", "42"),
            (Percent(-3.0), "0%", "0"),
            (Count(999.0), "999", "999"),
            (Count(1250.0), "1.3k", "1.3k"),
            (Count(12345.0), "12.3k", "12k"),
            (Count(9950.0), "9.9k", "10k"), // 9.95 is 9.9499999... in binary
            (Count(123456.0), "123k", "123k"),
            (Count(999_600.0), "1.0M", "1.0M"),
            (Count(4e12), "999G", "999G"),
            (Money(0.125), "$0.13", "$0"),
            (Money(1.83), "$1.83", "$2"),
            (Money(12.34), "$12.34", "$12"),
            (Money(123.4), "$123", "$123"),
            (Money(999.6), "$1k", "$1k"),
            (Money(12345.0), "$12k", "$12k"),
            (Money(5e6), "$99k", "$99k"),
            (Duration(5.9), "5s", "5s"),
            (Duration(-3.0), "0s", "0s"),
            (Duration(59.0), "59s", "59s"),
            (Duration(125.0), "2m", "2m"),
            (Duration(17940.0), "4h59m", "5h"),
            (Duration(6540.0), "1h49m", "2h"),
            (Duration(3840.0), "1h04m", "1h"),
            (Duration(39600.0), "11h", "11h"),
            (Duration(90000.0), "1d01h", "1d"),
            (Duration(273600.0), "3d04h", "3d"),
            (Duration(950400.0), "11d", "11d"),
            (Time(51780.0), "14:23", "14:23"),
            (ratio(2.0, 5.0), "2/5", "2"),
            (ratio(120.0, 130.0), "120", "99"),
            (MetricValue::text("x"), "x", "x"),
        ] {
            assert_eq!(format_value(&value, false), natural, "{value:?}");
            assert_eq!(format_value(&value, true), compact, "{value:?} compact");
            for compact in [false, true] {
                if let Some(w) = part_widths(value.kind(), compact) {
                    let p = parts(&value, compact);
                    let got = [p.value.len(), p.unit.len(), p.max.len()];
                    assert!(got.iter().zip(w).all(|(got, w)| *got <= w), "{p:?}");
                }
            }
            if let Some(w) = type_width(value.kind()) {
                assert!(
                    natural.len() <= w.natural && compact.len() <= w.min,
                    "{value:?}"
                );
            }
        }
    }
}
