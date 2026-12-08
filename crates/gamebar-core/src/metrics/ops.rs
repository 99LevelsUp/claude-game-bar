//! JavaScript operators the metrics port relies on where Rust's own behave differently: NaN in
//! `Math.max`/`Math.min`, `+` on mixed values, object spread, `in`, and comparators.

use std::cmp::Ordering;

use crate::js::{Obj, Value, num_to_string};

/// `Math.max(a, b)`: NaN when either is NaN, +0 over -0.
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if b > a || (a == b && a.is_sign_negative()) {
        b
    } else {
        a
    }
}

/// `Math.min(a, b)`: NaN when either is NaN, -0 over +0.
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b || (a == b && a.is_sign_negative()) {
        a
    } else {
        b
    }
}

/// `a + b`: string concatenation when either side is (or turns into) a string, else numbers.
pub fn js_add(a: &Value, b: &Value) -> Value {
    let prim = |v: &Value| match v {
        Value::Obj(_) | Value::Arr(_) => Value::Str(v.to_js_string()),
        other => other.clone(),
    };
    let (a, b) = (prim(a), prim(b));
    if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
        Value::Str(a.to_js_string() + &b.to_js_string())
    } else {
        Value::Num(a.to_number() + b.to_number())
    }
}

/// `x || {}`: `x` when truthy, else an empty object.
pub fn or_empty(v: &Value) -> Value {
    if v.truthy() {
        v.clone()
    } else {
        Value::Obj(Obj::new())
    }
}

/// `a || b`
pub fn or(a: &Value, b: Value) -> Value {
    if a.truthy() { a.clone() } else { b }
}

/// `a ?? b`
pub fn nullish_or(a: &Value, b: Value) -> Value {
    if a.is_nullish() { b } else { a.clone() }
}

/// `{ ...v }`: an object's own entries, an array's elements by index, a string's code units by
/// index; nothing for anything else.
pub fn spread(v: &Value) -> Obj {
    match v {
        Value::Obj(o) => o.clone(),
        Value::Arr(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        Value::Str(s) => s
            .encode_utf16()
            .enumerate()
            .map(|(i, u)| (i.to_string(), Value::Str(String::from_utf16_lossy(&[u]))))
            .collect(),
        _ => Obj::new(),
    }
}

/// `Object.entries(v)` for an object or an array; nothing for anything else.
pub fn entries_of(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Obj(o) => o
            .entries()
            .into_iter()
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect(),
        Value::Arr(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// `v[k]` for an object, or an array by index.
pub fn get_key<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Arr(_) => match k.parse::<usize>() {
            Ok(i) if i.to_string() == k => v.idx(i),
            _ => &crate::js::UNDEFINED,
        },
        _ => v.get(k),
    }
}

/// `k in v` for an object (or an array's indices); false for anything else.
pub fn has(v: &Value, k: &str) -> bool {
    match v {
        Value::Obj(o) => o.has(k),
        Value::Arr(a) => k
            .parse::<usize>()
            .is_ok_and(|i| i < a.len() && i.to_string() == k),
        _ => false,
    }
}

/// What a comparator returning `d` means to `Array.prototype.sort` (NaN counts as equal).
pub fn order_of(d: f64) -> Ordering {
    if d < 0.0 {
        Ordering::Less
    } else if d > 0.0 {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// A number's truthiness.
pub fn num_truthy(n: f64) -> bool {
    !(n == 0.0 || n.is_nan())
}

/// `String(n)`
pub fn nts(n: f64) -> String {
    num_to_string(n)
}

/// `createHash("sha256").update(text).digest("hex").slice(0, n)`
pub fn sha256_hex(text: &str, n: usize) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out.truncate(n);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_and_min_keep_nan() {
        assert!(js_max(0.0, f64::NAN).is_nan());
        assert!(js_min(1.0, f64::NAN).is_nan());
        assert_eq!(js_max(0.0, -3.0), 0.0);
        assert!(js_max(0.0, -0.0).is_sign_positive());
        assert!(js_min(0.0, -0.0).is_sign_negative());
    }

    #[test]
    fn plus_concatenates_strings() {
        assert_eq!(
            js_add(&Value::Num(5.0), &Value::Num(1.0)).as_num(),
            Some(6.0)
        );
        assert_eq!(
            js_add(&Value::str("5"), &Value::Num(1.0)).as_str(),
            Some("51")
        );
        assert!(
            js_add(&Value::Undefined, &Value::Num(1.0))
                .to_number()
                .is_nan()
        );
    }

    #[test]
    fn hashes_match_node() {
        // createHash("sha256").update("abc").digest("hex").slice(0, 12)
        assert_eq!(sha256_hex("abc", 12), "ba7816bf8f01");
    }
}
