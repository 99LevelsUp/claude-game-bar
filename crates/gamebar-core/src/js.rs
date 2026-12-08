//! JavaScript value semantics, ported so the core draws and writes the same bytes as 3.x.
//!
//! 3.x is JavaScript: its metric values, skin trees and state files are dynamic JS values, its
//! numbers print through `Number.prototype.toString`, round through `Math.round` and
//! `toFixed`, and its state files are written by `JSON.stringify`. Byte parity comes from
//! porting those primitives exactly rather than using the Rust equivalents, which differ on
//! ties, negative halves, exponent notation and object key order.

use indexmap::IndexMap;
use std::fmt::Write as _;

/// A JavaScript value as the core uses it.
#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(Obj),
}

/// A plain JavaScript object: string keys in JavaScript's own property order (array-index keys
/// ascending first, then the other keys in insertion order).
#[derive(Clone, Debug, Default)]
pub struct Obj {
    map: IndexMap<String, Value>,
}

/// Is `k` an array index as JavaScript orders it: a canonical decimal integer below 2^32 - 1?
fn array_index(k: &str) -> Option<u32> {
    if k.is_empty() || k.len() > 10 {
        return None;
    }
    if k.len() > 1 && k.starts_with('0') {
        return None;
    }
    if !k.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u64 = k.parse().ok()?;
    if n < u32::MAX as u64 {
        Some(n as u32)
    } else {
        None
    }
}

impl Obj {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.map.get(k)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Value> {
        self.map.get_mut(k)
    }
    /// `obj[k]`: undefined when absent.
    pub fn at(&self, k: &str) -> &Value {
        self.map.get(k).unwrap_or(&UNDEFINED)
    }
    pub fn has(&self, k: &str) -> bool {
        self.map.contains_key(k)
    }
    /// `obj[k] = v`: a new key goes last, an existing key keeps its place.
    pub fn set(&mut self, k: impl Into<String>, v: Value) {
        self.map.insert(k.into(), v);
    }
    /// `delete obj[k]`, keeping the order of the rest.
    pub fn remove(&mut self, k: &str) -> Option<Value> {
        self.map.shift_remove(k)
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    /// The keys in JavaScript property order (`Object.keys`).
    pub fn keys(&self) -> Vec<&String> {
        self.entries().into_iter().map(|(k, _)| k).collect()
    }
    /// The entries in JavaScript property order (`Object.entries`).
    pub fn entries(&self) -> Vec<(&String, &Value)> {
        let mut ints: Vec<(u32, &String, &Value)> = Vec::new();
        let mut rest: Vec<(&String, &Value)> = Vec::new();
        for (k, v) in &self.map {
            match array_index(k) {
                Some(i) => ints.push((i, k, v)),
                None => rest.push((k, v)),
            }
        }
        if ints.is_empty() {
            return rest;
        }
        ints.sort_by_key(|(i, _, _)| *i);
        ints.into_iter()
            .map(|(_, k, v)| (k, v))
            .chain(rest)
            .collect()
    }
    pub fn values(&self) -> Vec<&Value> {
        self.entries().into_iter().map(|(_, v)| v).collect()
    }
}

impl FromIterator<(String, Value)> for Obj {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        let mut o = Obj::new();
        for (k, v) in iter {
            o.set(k, v);
        }
        o
    }
}

pub static UNDEFINED: Value = Value::Undefined;

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(s.into())
    }
    pub fn num(n: f64) -> Value {
        Value::Num(n)
    }
    pub fn is_undefined(&self) -> bool {
        matches!(self, Value::Undefined)
    }
    /// `v === undefined || v === null`
    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }
    /// `typeof v === "number" && Number.isFinite(v)`
    pub fn is_finite_num(&self) -> bool {
        matches!(self, Value::Num(n) if n.is_finite())
    }
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Value::Obj(o) => Some(o),
            _ => None,
        }
    }
    pub fn as_obj_mut(&mut self) -> Option<&mut Obj> {
        match self {
            Value::Obj(o) => Some(o),
            _ => None,
        }
    }
    /// `isPlainObject(v)`: an object that is not null and not an array.
    pub fn is_plain_object(&self) -> bool {
        matches!(self, Value::Obj(_))
    }
    /// `v[k]` for an object, undefined for anything else.
    pub fn get(&self, k: &str) -> &Value {
        match self {
            Value::Obj(o) => o.at(k),
            _ => &UNDEFINED,
        }
    }
    /// `v[i]` for an array, undefined for anything else.
    pub fn idx(&self, i: usize) -> &Value {
        match self {
            Value::Arr(a) => a.get(i).unwrap_or(&UNDEFINED),
            _ => &UNDEFINED,
        }
    }
    /// JavaScript truthiness (`Boolean(v)`).
    pub fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => !(*n == 0.0 || n.is_nan()),
            Value::Str(s) => !s.is_empty(),
            Value::Arr(_) | Value::Obj(_) => true,
        }
    }
    /// `typeof v`
    pub fn type_of(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Null | Value::Arr(_) | Value::Obj(_) => "object",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
        }
    }
    /// `String(v)` for the values the core stringifies (arrays join with ",", objects print as
    /// "[object Object]").
    pub fn to_js_string(&self) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Num(n) => num_to_string(*n),
            Value::Str(s) => s.clone(),
            Value::Arr(a) => a
                .iter()
                .map(|v| {
                    if v.is_nullish() {
                        String::new()
                    } else {
                        v.to_js_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(","),
            Value::Obj(_) => "[object Object]".into(),
        }
    }
    /// `Number(v)` (ToNumber).
    pub fn to_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::Num(n) => *n,
            Value::Str(s) => string_to_number(s),
            Value::Arr(a) => match a.len() {
                0 => 0.0,
                1 => Value::Str(a[0].to_js_string()).to_number(),
                _ => f64::NAN,
            },
            Value::Obj(_) => f64::NAN,
        }
    }
    /// `a === b` (strict equality; objects and arrays compare by identity in JavaScript, which
    /// the core never relies on, so they compare unequal here).
    pub fn strict_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            _ => false,
        }
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Num(n)
    }
}
impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Value::Num(n as f64)
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}
impl From<Vec<Value>> for Value {
    fn from(a: Vec<Value>) -> Self {
        Value::Arr(a)
    }
}
impl From<Obj> for Value {
    fn from(o: Obj) -> Self {
        Value::Obj(o)
    }
}
/// `None` is null.
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}

/// `Number(s)` for a string: whitespace-trimmed decimal, hex/octal/binary literals, Infinity;
/// "" is 0; anything else NaN.
pub fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(is_js_whitespace);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            let mut n = 0f64;
            for c in digits.chars() {
                match c.to_digit(radix) {
                    Some(d) => n = n * radix as f64 + d as f64,
                    None => return f64::NAN,
                }
            }
            return n;
        }
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // StrDecimalLiteral: digits, optional fraction, optional exponent; no "inf"/"nan" words.
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let valid = {
        let b = body.as_bytes();
        let mut i = 0;
        let mut digits = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
        if i < b.len() && b[i] == b'.' {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
                digits += 1;
            }
        }
        if digits > 0 && i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            i += 1;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                i += 1;
            }
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == start {
                return f64::NAN;
            }
        }
        digits > 0 && i == b.len()
    };
    if !valid {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// JavaScript's WhiteSpace and LineTerminator characters, as `String.prototype.trim` strips them.
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `String.prototype.trim`
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `Number.prototype.toString()` (radix 10): the shortest round-tripping form, with JavaScript's
/// exponent rules (`1e+21`, `1e-7`) and "-0" printed as "0".
pub fn num_to_string(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    let mut buf = ryu_js::Buffer::new();
    buf.format(n).to_string()
}

/// `parseInt(s, 10)`: leading whitespace, optional sign, then as many decimal digits as there
/// are; NaN when there are none.
pub fn parse_int(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_whitespace);
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: &str = &rest[..rest.bytes().take_while(|b| b.is_ascii_digit()).count()];
    if digits.is_empty() {
        return f64::NAN;
    }
    let n: f64 = digits.parse().unwrap_or(f64::NAN);
    if neg { -n } else { n }
}

/// `parseFloat(s)`: the longest decimal prefix (after whitespace), or NaN.
pub fn parse_float(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_whitespace);
    for (word, v) in [
        ("Infinity", f64::INFINITY),
        ("+Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
    ] {
        if t.starts_with(word) {
            return v;
        }
    }
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        let mut frac = 0;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
            frac += 1;
        }
        if digits + frac > 0 {
            i = j;
            digits += frac;
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > start {
            i = j;
        }
    }
    t[..i].parse().unwrap_or(f64::NAN)
}

/// `Math.round`: the nearest integer, ties toward +Infinity.
pub fn math_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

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

/// `Math.trunc`
pub fn math_trunc(x: f64) -> f64 {
    x.trunc()
}

/// `Math.imul`
pub fn imul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

/// `ToInt32(x)`, what `x | 0` and the bitwise operators apply.
pub fn to_int32(x: f64) -> i32 {
    to_uint32(x) as i32
}

/// `ToUint32(x)`, what `x >>> 0` applies.
pub fn to_uint32(x: f64) -> u32 {
    if !x.is_finite() || x == 0.0 {
        return 0;
    }
    let t = x.trunc();
    let m = t.rem_euclid(4294967296.0);
    m as u32
}

/// `x.toFixed(digits)` for 0 <= digits <= 100: the exact decimal value of the double, rounded
/// half up (away from zero on the magnitude) at `digits` places, as ECMAScript specifies; values
/// of 1e21 and more print as `String(x)`.
pub fn to_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.abs() >= 1e21 || !x.is_finite() {
        return num_to_string(x);
    }
    let neg = x < 0.0;
    // Rust prints the exact binary value when asked for enough places (a double's expansion
    // never needs more than 1074 fractional digits).
    let exact = format!("{:.1100}", x.abs());
    let (int_part, frac_part) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut digits_vec: Vec<u8> = int_part.bytes().map(|b| b - b'0').collect();
    let int_len = digits_vec.len();
    let frac_bytes = frac_part.as_bytes();
    digits_vec.extend(frac_bytes.iter().take(digits).map(|b| b - b'0'));
    while digits_vec.len() < int_len + digits {
        digits_vec.push(0);
    }
    let round_up = frac_bytes.get(digits).is_some_and(|b| *b >= b'5');
    if round_up {
        let mut i = digits_vec.len();
        loop {
            if i == 0 {
                digits_vec.insert(0, 1);
                break;
            }
            i -= 1;
            if digits_vec[i] == 9 {
                digits_vec[i] = 0;
            } else {
                digits_vec[i] += 1;
                break;
            }
        }
    }
    let int_len = digits_vec.len() - digits;
    let mut out = String::new();
    // ECMAScript keeps the sign of a negative value even when it rounds to zero ("-0.00"), but
    // not of -0 itself.
    if neg {
        out.push('-');
    }
    for d in &digits_vec[..int_len] {
        out.push((b'0' + d) as char);
    }
    if digits > 0 {
        out.push('.');
        for d in &digits_vec[int_len..] {
            out.push((b'0' + d) as char);
        }
    }
    out
}

/// A string's length in UTF-16 code units (`s.length`).
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `a < b` on strings, and the default sort's order: by UTF-16 code units.
pub fn utf16_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Bytes as lowercase hex (`digest("hex")`).
pub fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// `s.slice(start, end)` with UTF-16 indices (negative counts from the end, as JavaScript does).
/// A cut through a surrogate pair yields U+FFFD for the lone half, which is what Node writes to
/// a stream for a lone surrogate.
pub fn utf16_slice(s: &str, start: isize, end: Option<isize>) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let len = units.len() as isize;
    let norm = |i: isize| -> usize {
        if i < 0 {
            (len + i).max(0) as usize
        } else {
            i.min(len) as usize
        }
    };
    let a = norm(start);
    let b = norm(end.unwrap_or(len));
    if a >= b {
        return String::new();
    }
    String::from_utf16_lossy(&units[a..b])
}

/// `s.padStart(n, fill)` counting UTF-16 code units.
pub fn pad_start(s: &str, n: usize, fill: &str) -> String {
    let len = utf16_len(s);
    if len >= n || fill.is_empty() {
        return s.to_string();
    }
    let need = n - len;
    let fill16: Vec<u16> = fill.encode_utf16().collect();
    let pad: Vec<u16> = fill16.iter().copied().cycle().take(need).collect();
    String::from_utf16_lossy(&pad) + s
}

/// `s.padEnd(n, fill)` counting UTF-16 code units.
pub fn pad_end(s: &str, n: usize, fill: &str) -> String {
    let len = utf16_len(s);
    if len >= n || fill.is_empty() {
        return s.to_string();
    }
    let need = n - len;
    let fill16: Vec<u16> = fill.encode_utf16().collect();
    let pad: Vec<u16> = fill16.iter().copied().cycle().take(need).collect();
    s.to_string() + &String::from_utf16_lossy(&pad)
}

// --- JSON ---------------------------------------------------------------------------------------

/// `JSON.stringify(v)`, or `JSON.stringify(v, null, indent)` when `indent` is not empty. Returns
/// None where JavaScript returns undefined (an undefined value at the top).
pub fn json_stringify(v: &Value, indent: &str) -> Option<String> {
    let mut out = String::new();
    if write_json(&mut out, v, indent, "") {
        Some(out)
    } else {
        None
    }
}

/// Writes `v` as JSON; false when `v` has no JSON form (undefined).
fn write_json(out: &mut String, v: &Value, indent: &str, cur: &str) -> bool {
    match v {
        Value::Undefined => return false,
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => {
            if n.is_finite() {
                out.push_str(&num_to_string(*n));
            } else {
                out.push_str("null");
            }
        }
        Value::Str(s) => json_quote(out, s),
        Value::Arr(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return true;
            }
            let inner = format!("{cur}{indent}");
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if !indent.is_empty() {
                    out.push('\n');
                    out.push_str(&inner);
                }
                if !write_json(out, x, indent, &inner) {
                    out.push_str("null");
                }
            }
            if !indent.is_empty() {
                out.push('\n');
                out.push_str(cur);
            }
            out.push(']');
        }
        Value::Obj(o) => {
            let inner = format!("{cur}{indent}");
            let mut first = true;
            out.push('{');
            for (k, x) in o.entries() {
                if x.is_undefined() {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                if !indent.is_empty() {
                    out.push('\n');
                    out.push_str(&inner);
                }
                json_quote(out, k);
                out.push(':');
                if !indent.is_empty() {
                    out.push(' ');
                }
                write_json(out, x, indent, &inner);
            }
            if !first && !indent.is_empty() {
                out.push('\n');
                out.push_str(cur);
            }
            out.push('}');
        }
    }
    true
}

/// A string as `JSON.stringify` quotes it.
pub fn json_quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// How deep arrays and objects may nest in [`json_parse`]. The parser recurses once per level,
/// and so do the clone, printing and drop of the value it gives, so text nested deeper is refused
/// like malformed text instead of overflowing the stack (an abort nothing can catch); V8's
/// JSON.parse has no such limit. Measured with probes: parsing, cloning, printing and dropping
/// 256 levels needs at most 0.63 MiB of stack in an unoptimised build (objects, whose clone costs
/// the most) and 0.2 MiB in a release build, against the 2 MiB of a test thread and the 1 MiB of
/// a Windows main thread; 512 levels of objects already needed 1.25 MiB unoptimised.
pub const MAX_JSON_DEPTH: usize = 256;

/// `JSON.parse(text)`: an error for text that is not JSON, or that nests deeper than
/// [`MAX_JSON_DEPTH`].
pub fn json_parse(text: &str) -> Result<Value, String> {
    let mut p = JsonParser {
        s: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!(
            "Unexpected non-whitespace character after JSON at position {}",
            p.i
        ));
    }
    Ok(v)
}

struct JsonParser<'a> {
    s: &'a [u8],
    i: usize,
    /// The arrays and objects the parser is in.
    depth: usize,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn err<T>(&self) -> Result<T, String> {
        Err(format!("Unexpected token in JSON at position {}", self.i))
    }
    fn value(&mut self) -> Result<Value, String> {
        let open = self.s.get(self.i).copied();
        if !matches!(open, Some(b'{' | b'[')) {
            return self.scalar();
        }
        // A refusal ends the parse, so only a level that succeeds is left again.
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(format!(
                "JSON nested deeper than {MAX_JSON_DEPTH} levels at position {}",
                self.i
            ));
        }
        let v = if open == Some(b'{') {
            self.object()
        } else {
            self.array()
        };
        self.depth -= 1;
        v
    }
    // Arrays and objects are functions of their own (never inlined), so the frames each level of
    // nesting goes through hold only what that level needs.
    #[inline(never)]
    fn object(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut o = Obj::new();
        self.ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Value::Obj(o));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return self.err();
            }
            let k = self.string()?;
            self.ws();
            if self.s.get(self.i) != Some(&b':') {
                return self.err();
            }
            self.i += 1;
            self.ws();
            let v = self.value()?;
            // JSON.parse keeps the last value of a repeated key, at the first key's place.
            o.set(k, v);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Obj(o));
                }
                _ => return self.err(),
            }
        }
    }
    #[inline(never)]
    fn array(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut a = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Value::Arr(a));
        }
        loop {
            self.ws();
            a.push(self.value()?);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Value::Arr(a));
                }
                _ => return self.err(),
            }
        }
    }
    #[inline(never)]
    fn scalar(&mut self) -> Result<Value, String> {
        match self.s.get(self.i) {
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Value::Bool(false))
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Value::Null)
            }
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.err(),
        }
    }
    fn number(&mut self) -> Result<Value, String> {
        let start = self.i;
        if self.s[self.i] == b'-' {
            self.i += 1;
        }
        match self.s.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                    self.i += 1;
                }
            }
            _ => return self.err(),
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                return self.err();
            }
            while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
            }
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                return self.err();
            }
            while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?;
        Ok(Value::Num(
            text.parse().map_err(|_| "bad number".to_string())?,
        ))
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut units: Vec<u16> = Vec::new();
        loop {
            let Some(&b) = self.s.get(self.i) else {
                return Err("Unterminated string in JSON".into());
            };
            match b {
                b'"' => {
                    self.i += 1;
                    return Ok(String::from_utf16_lossy(&units));
                }
                b'\\' => {
                    self.i += 1;
                    let Some(&e) = self.s.get(self.i) else {
                        return self.err();
                    };
                    self.i += 1;
                    match e {
                        b'"' => units.push(b'"' as u16),
                        b'\\' => units.push(b'\\' as u16),
                        b'/' => units.push(b'/' as u16),
                        b'b' => units.push(8),
                        b'f' => units.push(12),
                        b'n' => units.push(10),
                        b'r' => units.push(13),
                        b't' => units.push(9),
                        b'u' => {
                            let hex = self.s.get(self.i..self.i + 4).ok_or("bad escape")?;
                            let hex = std::str::from_utf8(hex).map_err(|e| e.to_string())?;
                            units.push(u16::from_str_radix(hex, 16).map_err(|e| e.to_string())?);
                            self.i += 4;
                        }
                        _ => return self.err(),
                    }
                }
                0..=0x1f => return self.err(),
                _ => {
                    // One UTF-8 character.
                    let len = match b {
                        0x00..=0x7f => 1,
                        0xc0..=0xdf => 2,
                        0xe0..=0xef => 3,
                        _ => 4,
                    };
                    let end = (self.i + len).min(self.s.len());
                    let ch = String::from_utf8_lossy(&self.s[self.i..end]);
                    units.extend(ch.encode_utf16());
                    self.i = end;
                }
            }
        }
    }
}

/// Builds a `Value::Obj` from `key => value` pairs.
#[macro_export]
macro_rules! obj {
    () => { $crate::js::Value::Obj($crate::js::Obj::new()) };
    ($($k:expr => $v:expr),+ $(,)?) => {{
        let mut o = $crate::js::Obj::new();
        $( o.set($k, $crate::js::Value::from($v)); )+
        $crate::js::Value::Obj(o)
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_javascript_does() {
        for (n, s) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.5, "-1.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1e+21"),
            (1e-7, "1e-7"),
            (123456789012345680000.0, "123456789012345680000"),
            (0.000001, "0.000001"),
            (23.08, "23.08"),
        ] {
            assert_eq!(num_to_string(n), s, "{n}");
        }
    }

    #[test]
    fn to_fixed_rounds_the_exact_value_half_up() {
        assert_eq!(to_fixed(2.675, 2), "2.67"); // 2.67499999... in binary
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(0.125, 2), "0.13"); // exact tie rounds up
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(9.95, 1), "9.9");
        assert_eq!(to_fixed(99.995, 2), "100.00"); // 99.99500000000000454... in binary
        assert_eq!(to_fixed(12.3, 1), "12.3");
        assert_eq!(to_fixed(999.96, 1), "1000.0");
        assert_eq!(to_fixed(-1.5, 0), "-2");
        assert_eq!(to_fixed(0.0, 2), "0.00");
        assert_eq!(to_fixed(-0.001, 2), "-0.00");
        assert_eq!(to_fixed(5.0, 0), "5");
    }

    #[test]
    fn math_round_ties_go_up() {
        assert_eq!(math_round(2.5), 3.0);
        assert_eq!(math_round(-2.5), -2.0);
        assert_eq!(math_round(-0.5), -0.0);
        assert_eq!(math_round(0.49999999999999994), 0.0);
        assert_eq!(math_round(1.4), 1.0);
    }

    #[test]
    fn int32_conversions_wrap() {
        assert_eq!(to_int32(4294967296.0 + 5.0), 5);
        assert_eq!(to_int32(2147483648.0), -2147483648);
        assert_eq!(to_uint32(-1.0), 4294967295);
        assert_eq!(imul(0x7fffffff, 3), 2147483645);
    }

    #[test]
    fn objects_keep_javascript_key_order() {
        let mut o = Obj::new();
        o.set("b", Value::Num(1.0));
        o.set("2", Value::Num(2.0));
        o.set("a", Value::Num(3.0));
        o.set("1", Value::Num(4.0));
        let keys: Vec<&str> = o.keys().into_iter().map(String::as_str).collect();
        assert_eq!(keys, ["1", "2", "b", "a"]);
    }

    #[test]
    fn json_round_trips_like_javascript() {
        let text = r#"{"a":1,"b":[1.5,"x\n",null,true],"c":{"d":-0},"e":"é"}"#;
        let v = json_parse(text).unwrap();
        assert_eq!(
            json_stringify(&v, "").unwrap(),
            r#"{"a":1,"b":[1.5,"x\n",null,true],"c":{"d":0},"e":"é"}"#
        );
        assert_eq!(
            json_stringify(&json_parse("[1,{\"a\":[]}]").unwrap(), "  ").unwrap(),
            "[\n  1,\n  {\n    \"a\": []\n  }\n]"
        );
        assert_eq!(
            json_stringify(&json_parse("{}").unwrap(), "  ").unwrap(),
            "{}"
        );
        assert!(json_parse("{").is_err());
        assert!(json_parse("01").is_err());
    }

    #[test]
    fn strings_convert_to_numbers_as_javascript_does() {
        assert_eq!(string_to_number(" 12 "), 12.0);
        assert_eq!(string_to_number(""), 0.0);
        assert!(string_to_number("12px").is_nan());
        assert_eq!(string_to_number("0x10"), 16.0);
        assert_eq!(parse_int("104abc"), 104.0);
        assert!(parse_int("abc").is_nan());
        assert_eq!(parse_float("1.5e3x"), 1500.0);
    }

    #[test]
    fn utf16_slices_count_code_units() {
        assert_eq!(utf16_len("a😀"), 3);
        assert_eq!(utf16_slice("abcdef", 1, Some(3)), "bc");
        assert_eq!(utf16_slice("abcdef", -2, None), "ef");
        assert_eq!(pad_start("7", 2, "0"), "07");
    }

    #[test]
    fn json_nested_past_the_limit_is_refused_not_a_crash() {
        assert!(json_parse(&"[".repeat(100_000)).is_err());
        assert!(json_parse(&"{\"a\":".repeat(100_000)).is_err());
        let arrays = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(json_parse(&arrays(MAX_JSON_DEPTH)).is_ok());
        assert!(json_parse(&arrays(MAX_JSON_DEPTH + 1)).is_err());
        let deepest = json_parse(&objects(MAX_JSON_DEPTH)).unwrap();
        assert_eq!(json_stringify(&deepest, ""), Some(objects(MAX_JSON_DEPTH)));
        assert!(json_parse(&objects(MAX_JSON_DEPTH + 1)).is_err());
    }
}
