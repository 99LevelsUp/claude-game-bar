//! TOML as 3.x reads it: skin files and game manifests parsed into JavaScript-shaped values, the
//! way smol-toml hands them to the JavaScript (tables in document order, every integer and float a
//! number).

use crate::js::{Obj, Value};

/// The largest integer a JavaScript number holds exactly. smol-toml refuses an integer beyond it
/// rather than round it.
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// `parse(text)` of smol-toml: the document as a table, or the parser's message.
///
/// The message after 3.x's `does not parse: ` prefix comes from the `toml` crate and may read
/// differently from smol-toml's; only its first line is ever shown.
pub fn parse_toml(text: &str) -> Result<Value, String> {
    let table: ::toml::Table = text
        .parse()
        .map_err(|e: ::toml::de::Error| format!("Invalid TOML document: {}", e.message()))?;
    convert_table(table)
}

fn convert_table(table: ::toml::Table) -> Result<Value, String> {
    let mut o = Obj::new();
    for (k, v) in table {
        o.set(k, convert(v)?);
    }
    Ok(Value::Obj(o))
}

fn convert(v: ::toml::Value) -> Result<Value, String> {
    Ok(match v {
        ::toml::Value::String(s) => Value::Str(s),
        ::toml::Value::Integer(i) => {
            if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&i) {
                return Err(
                    "Invalid TOML document: integer value cannot be represented losslessly".into(),
                );
            }
            Value::Num(i as f64)
        }
        ::toml::Value::Float(f) => Value::Num(f),
        ::toml::Value::Boolean(b) => Value::Bool(b),
        // smol-toml gives a date object; no skin or manifest uses one, so its text stands in.
        ::toml::Value::Datetime(d) => Value::Str(d.to_string()),
        ::toml::Value::Array(a) => {
            Value::Arr(a.into_iter().map(convert).collect::<Result<_, _>>()?)
        }
        ::toml::Value::Table(t) => convert_table(t)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_keep_document_order_and_numbers() {
        let v = parse_toml("b = 1\na = 2.5\n[t]\nz = [1, \"x\"]\ny = true\n").unwrap();
        let keys: Vec<&str> = v
            .as_obj()
            .unwrap()
            .keys()
            .into_iter()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["b", "a", "t"]);
        assert_eq!(v.get("b").as_num(), Some(1.0));
        let t: Vec<&str> = v
            .get("t")
            .as_obj()
            .unwrap()
            .keys()
            .into_iter()
            .map(String::as_str)
            .collect();
        assert_eq!(t, ["z", "y"]);
        assert!(parse_toml("x = 9007199254740993").is_err());
        assert!(parse_toml("x = [").is_err());
        assert!(
            parse_toml("x = inf")
                .unwrap()
                .get("x")
                .as_num()
                .unwrap()
                .is_infinite()
        );
    }
}
