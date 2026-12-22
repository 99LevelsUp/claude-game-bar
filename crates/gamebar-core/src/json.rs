//! JSON documents: the session's payload, its journal and checkpoint, and the files the bar's
//! processes share. They are read as loose documents, since their fields come and go with the
//! version that wrote them: a field that is missing or of another type than expected counts as
//! absent.

use std::io;

use serde_json::ser::{CompactFormatter, Formatter};
use serde_json::{Serializer, Value};

/// The document in `text`, or None when it is not JSON.
pub fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// Whole numbers up to here have an exact integer form.
const WHOLE: f64 = 9_007_199_254_740_992.0;

fn is_whole(n: f64) -> bool {
    n.fract() == 0.0 && n.abs() < WHOLE
}

/// Writes a whole number without a fraction, whether it is held as an integer or not.
struct WholeNumbers;

impl Formatter for WholeNumbers {
    fn write_f64<W: ?Sized + io::Write>(&mut self, w: &mut W, n: f64) -> io::Result<()> {
        if is_whole(n) {
            write!(w, "{}", n as i64)
        } else {
            CompactFormatter.write_f64(w, n)
        }
    }
}

/// The document as compact JSON. Every file of the bar is written with this, and two documents are
/// compared by it: `Value`'s own `==` and text tell `5` from `5.0`.
pub fn stringify(v: &Value) -> String {
    let mut out = Vec::new();
    let mut ser = Serializer::with_formatter(&mut out, WholeNumbers);
    if serde::Serialize::serialize(v, &mut ser).is_err() {
        return String::new(); // a document written to memory does not fail
    }
    String::from_utf8(out).unwrap_or_default()
}

/// `n` as a document's number; null when it is not finite.
pub fn num(n: f64) -> Value {
    if is_whole(n) {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// `n` as text, as [`stringify`] writes it.
pub fn num_text(n: f64) -> String {
    stringify(&num(n))
}

/// Does the field say something: is it other than null, false, zero and an empty text?
pub fn is_set(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// The field's text, "" when it holds none.
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// An id, which may be written as a text or a number.
pub fn id_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) => Some(stringify(v)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_numbers_are_written_without_a_fraction() {
        let v = json!({ "a": 5.0, "b": 5, "c": [0.5, -0.0, 1_793_500_000.25], "d": "x" });
        assert_eq!(
            stringify(&v),
            r#"{"a":5,"b":5,"c":[0.5,0,1793500000.25],"d":"x"}"#
        );
        assert_eq!(stringify(&num(100.0)), "100");
        assert_eq!(num(f64::NAN), Value::Null);
        assert_eq!(num_text(1_793_500_000.0), "1793500000");
    }

    #[test]
    fn every_fraction_reads_back_as_it_was_written() {
        // A reader that rounds in the last place gives 0.45, and the file changes on every render.
        for t in ["0.44999999999999996", "0.6666666666666743", "0.1"] {
            assert_eq!(stringify(&parse(t).unwrap()), t);
        }
    }

    #[test]
    fn a_field_is_set_when_it_says_something() {
        for v in [json!(null), json!(false), json!(0), json!(0.0), json!("")] {
            assert!(!is_set(&v), "{v}");
        }
        for v in [json!(true), json!(0.1), json!("0"), json!([]), json!({})] {
            assert!(is_set(&v), "{v}");
        }
    }
}
