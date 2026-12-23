//! Data written as Luau table literals, read without running anything.
//!
//! A literal is a table, a string in quotes, a finite number or a boolean; a table's keys are
//! strings and whole numbers. Comments are read over. Everything else is refused, with its line.

use std::collections::BTreeMap;
use std::fmt::Write;

/// From this whole number on, others are read as the same number.
const WHOLE: f64 = 9_007_199_254_740_992.0;

/// A key of a table.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Index(i64),
    Name(Vec<u8>),
}

impl Key {
    /// The key that the number `n` is; None when it is not a whole one.
    pub fn number(n: f64) -> Option<Key> {
        (n.fract() == 0.0 && n.abs() < WHOLE).then_some(Key::Index(n as i64))
    }

    /// The key as it is written before an equals sign.
    pub fn write(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Key::Index(n) => {
                let _ = write!(out, "[{n}]");
            }
            Key::Name(name) if is_name(name) => out.push_str(&String::from_utf8_lossy(name)),
            Key::Name(name) => {
                out.push('[');
                write_text(name, out);
                out.push(']');
            }
        }
    }
}

impl From<&str> for Key {
    fn from(name: &str) -> Key {
        Key::Name(name.into())
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Key::Index(n) => write!(f, "[{n}]"),
            Key::Name(name) => f.write_str(&String::from_utf8_lossy(name)),
        }
    }
}

/// A piece of data. A string may hold any bytes.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Flag(bool),
    Number(f64),
    Text(Vec<u8>),
    Table(BTreeMap<Key, Literal>),
}

impl From<&str> for Literal {
    fn from(text: &str) -> Literal {
        Literal::Text(text.into())
    }
}

/// Words that cannot be written as a key without quotes.
const RESERVED: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

fn is_name(text: &[u8]) -> bool {
    let is_part = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_';
    text.iter().all(is_part)
        && text.first().is_some_and(|c| !c.is_ascii_digit())
        && !RESERVED.iter().any(|word| word.as_bytes() == text)
}

fn write_text(text: &[u8], out: &mut String) {
    out.push('"');
    for chunk in text.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '"' | '\\' => out.extend(['\\', c]),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c.is_ascii_control() => {
                    let _ = write!(out, "\\{:03}", c as u32);
                }
                c => out.push(c),
            }
        }
        for byte in chunk.invalid() {
            let _ = write!(out, "\\{byte:03}");
        }
    }
    out.push('"');
}

impl Literal {
    /// How many entries its tables have together.
    pub fn entries(&self) -> usize {
        match self {
            Literal::Table(entries) => entries.values().map(|value| 1 + value.entries()).sum(),
            _ => 0,
        }
    }

    /// The literal as text that [`parse`] reads back.
    pub fn write(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Literal::Flag(is) => out.push_str(if *is { "true" } else { "false" }),
            Literal::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => {
                let _ = write!(out, "{n}");
            }
            Literal::Number(n) => {
                let _ = write!(out, "{n:?}");
            }
            Literal::Text(text) => write_text(text, out),
            Literal::Table(entries) => {
                out.push('{');
                let mut next = 1;
                for (at, (key, value)) in entries.iter().enumerate() {
                    if at > 0 {
                        out.push_str(", ");
                    }
                    if *key == Key::Index(next) {
                        next += 1;
                    } else {
                        key.write_to(out);
                        out.push_str(" = ");
                    }
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

/// Reads the one literal in `text`, whose tables are at most `levels` deep and have at most `entries`
/// entries together.
pub fn parse(text: &[u8], levels: usize, entries: usize) -> Result<Literal, String> {
    let text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
    let mut reader = Reader {
        text,
        at: 0,
        left: entries,
    };
    let read = reader.value(levels).and_then(|value| {
        reader.skip_space()?;
        match reader.peek() {
            None => Ok(value),
            Some(_) => Err("there is more after the data".to_owned()),
        }
    });
    read.map_err(|e| {
        let before = &text[..reader.at.min(text.len())];
        let line = 1 + before.iter().filter(|c| **c == b'\n').count();
        format!("line {line}: {e}")
    })
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    /// How many entries there may still be.
    left: usize,
}

type Read<T> = Result<T, String>;

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn take(&mut self, what: &[u8]) -> bool {
        let is_there = self.text[self.at..].starts_with(what);
        if is_there {
            self.at += what.len();
        }
        is_there
    }

    fn take_while(&mut self, is_part: impl Fn(u8) -> bool) -> &[u8] {
        let start = self.at;
        while self.peek().is_some_and(&is_part) {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    /// Goes past white space and comments.
    fn skip_space(&mut self) -> Read<()> {
        loop {
            self.take_while(|c| c.is_ascii_whitespace() || c == 0x0B);
            if !self.take(b"--") {
                return Ok(());
            }
            let start = self.at;
            if self.take(b"[") {
                let level = self.take_while(|c| c == b'=').len();
                if self.take(b"[") {
                    let end = [&b"]"[..], &vec![b'='; level], b"]"].concat();
                    let rest = &self.text[self.at..];
                    let length = rest.windows(end.len()).position(|part| part == end);
                    self.at += length.ok_or("a comment does not end")? + end.len();
                    continue;
                }
                self.at = start;
            }
            self.take_while(|c| c != b'\n');
        }
    }

    fn word(&mut self) -> &[u8] {
        self.take_while(|c| c.is_ascii_alphanumeric() || c == b'_')
    }

    fn value(&mut self, levels: usize) -> Read<Literal> {
        self.skip_space()?;
        let start = self.at;
        match self.peek() {
            Some(b'{') => {
                let inner = levels.checked_sub(1).ok_or("the tables are too deep")?;
                self.at += 1;
                self.table(inner)
            }
            Some(b'"' | b'\'') => self.quoted().map(Literal::Text),
            Some(b'-' | b'.' | b'0'..=b'9') => self.number().map(Literal::Number),
            Some(_) => match self.word() {
                b"true" => Ok(Literal::Flag(true)),
                b"false" => Ok(Literal::Flag(false)),
                word => {
                    let word = String::from_utf8_lossy(word).into_owned();
                    self.at = start;
                    Err(format!(
                        "{word:?} is no data: only tables, strings in quotes, numbers, true and false are"
                    ))
                }
            },
            None => Err("the data ends too early".into()),
        }
    }

    fn table(&mut self, levels: usize) -> Read<Literal> {
        let mut entries = BTreeMap::new();
        let mut next = 1;
        loop {
            self.skip_space()?;
            if self.take(b"}") {
                return Ok(Literal::Table(entries));
            }
            self.left = self
                .left
                .checked_sub(1)
                .ok_or("there are too many entries")?;
            let key = match self.key()? {
                Some(key) => key,
                None => {
                    next += 1;
                    Key::Index(next - 1)
                }
            };
            let value = self.value(levels)?;
            entries.insert(key, value);
            self.skip_space()?;
            if !self.take(b",") && !self.take(b";") && self.peek() != Some(b'}') {
                return Err("a comma or a closing brace is missing".into());
            }
        }
    }

    /// The key of an entry and what is up to its value; None for one without a key.
    fn key(&mut self) -> Read<Option<Key>> {
        let start = self.at;
        let key = if self.take(b"[") {
            let key = match self.value(0)? {
                Literal::Text(name) => Some(Key::Name(name)),
                Literal::Number(n) => Key::number(n),
                _ => None,
            };
            self.skip_space()?;
            if !self.take(b"]") {
                return Err("a closing bracket is missing".into());
            }
            key.ok_or("a key is a string or a whole number between -2^53 and 2^53")?
        } else {
            let name = self.word().to_vec();
            self.skip_space()?;
            if !is_name(&name) || self.peek() != Some(b'=') {
                self.at = start;
                return Ok(None);
            }
            Key::Name(name)
        };
        self.skip_space()?;
        if !self.take(b"=") {
            return Err("an equals sign is missing".into());
        }
        Ok(Some(key))
    }

    fn number(&mut self) -> Read<f64> {
        let is_negative = self.take(b"-");
        let start = self.at;
        while let Some(c) = self.peek() {
            let is_power = matches!(self.text[start..self.at].last(), Some(b'e' | b'E'))
                && !self.text[start..].starts_with(b"0x")
                && !self.text[start..].starts_with(b"0X");
            if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
                && !(is_power && matches!(c, b'+' | b'-'))
            {
                break;
            }
            self.at += 1;
        }
        let written = String::from_utf8_lossy(&self.text[start..self.at]).into_owned();
        let digits = written.replace('_', "").to_ascii_lowercase();
        let whole = |digits: &str, base| Some(u64::from_str_radix(digits, base).ok()? as f64);
        let n = if let Some(digits) = digits.strip_prefix("0x") {
            whole(digits, 16)
        } else if let Some(digits) = digits.strip_prefix("0b") {
            whole(digits, 2)
        } else {
            let starts = digits.starts_with(|c: char| c.is_ascii_digit() || c == '.');
            digits.parse::<f64>().ok().filter(|_| starts)
        };
        let n = n
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{written:?} is not a finite number"))?;
        Ok(if is_negative { -n } else { n })
    }

    fn quoted(&mut self) -> Read<Vec<u8>> {
        const OPEN: &str = "a string does not end";
        let quote = self.next();
        let mut out = Vec::new();
        loop {
            let c = self.next().ok_or(OPEN)?;
            match c {
                _ if Some(c) == quote => return Ok(out),
                b'\n' => {
                    self.at -= 1;
                    return Err(OPEN.into());
                }
                b'\\' => self.escaped(&mut out)?,
                c => out.push(c),
            }
        }
    }

    /// What a backslash and the characters after it stand for.
    fn escaped(&mut self, out: &mut Vec<u8>) -> Read<()> {
        const WRONG: &str = "a string has an unknown escape";
        let c = self.next().ok_or("a string does not end")?;
        out.push(match c {
            b'n' | b'\n' => b'\n',
            b'\r' => {
                self.take(b"\n");
                b'\n'
            }
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 0x07,
            b'b' => 0x08,
            b'f' => 0x0C,
            b'v' => 0x0B,
            b'\\' | b'"' | b'\'' => c,
            b'z' => {
                self.take_while(|c| c.is_ascii_whitespace() || c == 0x0B);
                return Ok(());
            }
            b'0'..=b'9' => {
                let mut code = u32::from(c - b'0');
                for _ in 0..2 {
                    if let Some(digit) = self.peek().filter(u8::is_ascii_digit) {
                        code = code * 10 + u32::from(digit - b'0');
                        self.at += 1;
                    }
                }
                u8::try_from(code).map_err(|_| WRONG)?
            }
            b'x' => {
                let digits = self.text.get(self.at..self.at + 2).ok_or(WRONG)?;
                self.at += 2;
                hex(digits)
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or(WRONG)?
            }
            b'u' => {
                if !self.take(b"{") {
                    return Err(WRONG.into());
                }
                let c = hex(self.take_while(|c| c.is_ascii_hexdigit())).and_then(char::from_u32);
                let c = c.filter(|_| self.take(b"}")).ok_or(WRONG)?;
                out.extend(c.encode_utf8(&mut [0; 4]).bytes());
                return Ok(());
            }
            _ => return Err(WRONG.into()),
        });
        Ok(())
    }
}

fn hex(digits: &[u8]) -> Option<u32> {
    let is_all = digits.iter().all(u8::is_ascii_hexdigit);
    let digits = std::str::from_utf8(digits).ok().filter(|_| is_all)?;
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Literal, String> {
        parse(text.as_bytes(), 3, 20)
    }

    fn table(entries: Vec<(Key, Literal)>) -> Literal {
        Literal::Table(entries.into_iter().collect())
    }

    #[test]
    fn a_table_with_every_kind_of_entry() {
        let text = "\u{feff}-- by hand\r\n{ 1, 'two'; name = true, ['a b'] = \"x\", --[=[ ]] ]=] [7] = {},\n\
            [-1] = -0x1F, 1_000.5e-1, }  --[[ end ]]";
        let want = table(vec![
            (Key::Index(1), Literal::Number(1.0)),
            (Key::Index(2), "two".into()),
            ("name".into(), Literal::Flag(true)),
            ("a b".into(), "x".into()),
            (Key::Index(7), table(vec![])),
            (Key::Index(-1), Literal::Number(-31.0)),
            (Key::Index(3), Literal::Number(100.05)),
        ]);
        assert_eq!(read(text), Ok(want));
    }

    #[test]
    fn strings_have_the_escapes_of_luau() {
        let text = r#""\65\066\x43\u{1F600}\n\\\"\'\z
            é\0001""#;
        assert_eq!(read(text), Ok("ABC😀\n\\\"'é\u{0}1".into()));
        assert_eq!(read(r"'\255'"), Ok(Literal::Text(vec![255])));
        for wrong in [
            r"'\256'",
            r"'\q'",
            r"'\x4'",
            r"'\x+1'",
            r"'\u{110000}'",
            r"'\u{41'",
        ] {
            assert!(
                read(wrong).unwrap_err().contains("unknown escape"),
                "{wrong}"
            );
        }
    }

    #[test]
    fn what_is_written_reads_back() {
        let text = Literal::Text((0..=255).collect());
        let all = table(vec![
            (Key::Index(1), text.clone()),
            (Key::Index(2), Literal::Number(0.1)),
            (Key::Index(4), Literal::Number(1e300)),
            (Key::Index(-3), Literal::Number(-1.5e-7)),
            ("end".into(), Literal::Number(123_456_789.0)),
            ("a_1".into(), Literal::Flag(false)),
            ("žluť".into(), table(vec![(Key::Index(1), "\u{7f}".into())])),
        ]);
        assert_eq!(read(&all.write()), Ok(all.clone()), "{}", all.write());
        let inner = table(vec![(Key::Index(1), 5.0), (Key::Index(2), 6.0)].map_into());
        let outer = table(vec![("a".into(), inner), ("b".into(), table(vec![]))]);
        assert_eq!(outer.write(), "{a = {5, 6}, b = {}}");
        assert_eq!(Key::Index(1).write(), "[1]");
    }

    trait MapInto {
        fn map_into(self) -> Vec<(Key, Literal)>;
    }

    impl MapInto for Vec<(Key, f64)> {
        fn map_into(self) -> Vec<(Key, Literal)> {
            let numbers = self.into_iter().map(|(key, n)| (key, Literal::Number(n)));
            numbers.collect()
        }
    }

    #[test]
    fn what_is_not_data_is_refused_with_its_line() {
        for (text, want) in [
            ("{\n a = os.exit() }", "line 2: \"os\" is no data"),
            ("{ a = f'x' }", "line 1: \"f\" is no data"),
            ("return {}", "line 1: \"return\" is no data"),
            ("{ function() end }", "\"function\" is no data"),
            ("{ a = nil }", "\"nil\" is no data"),
            ("{ [[x]] }", "\"\" is no data"),
            ("{ `x` }", "\"\" is no data"),
            ("{ 1 + 1 }", "a comma or a closing brace is missing"),
            ("{ 'a' .. 'b' }", "a comma or a closing brace is missing"),
            ("{} {}", "there is more after the data"),
            ("{ [true] = 1 }", "a key is a string or a whole number"),
            ("{ [1.5] = 1 }", "a key is a string or a whole number"),
            (
                "{ [9007199254740993] = 1 }",
                "a whole number between -2^53 and 2^53",
            ),
            ("{ [{}] = 1 }", "the tables are too deep"),
            ("{ ['a' = 1 }", "a closing bracket is missing"),
            ("{ ['a'] 1 }", "an equals sign is missing"),
            ("{ 1e999 }", "\"1e999\" is not a finite number"),
            ("{ -inf }", "is not a finite number"),
            ("{ 0x }", "\"0x\" is not a finite number"),
            ("{ 1..2 }", "\"1..2\" is not a finite number"),
            ("{ a = ", "the data ends too early"),
            ("{ 'a\n' }", "line 1: a string does not end"),
            ("{ 'a", "a string does not end"),
            ("{} --[[ x", "a comment does not end"),
            ("", "line 1: the data ends too early"),
            ("{{{{}}}}", "the tables are too deep"),
            (
                "{ {1,2,3,4,5,6,7,8,9},\n {1,2,3,4,5,6,7,8,9,10} }",
                "line 2: there are too many entries",
            ),
        ] {
            let error = read(text).unwrap_err();
            assert!(error.contains(want), "{text:?}: {error}");
        }
        assert!(read("{{{}}}").is_ok());
        assert!(read("{ [9007199254740991] = 1, [-9007199254740991] = 1 }").is_ok());
        let most = read("{ {1,2,3,4,5,6,7,8,9}, {1,2,3,4,5,6,7,8,9} }");
        assert_eq!(most.unwrap().entries(), 20);
        // Far deeper than the stack would bear.
        assert!(parse("{".repeat(1 << 20).as_bytes(), 40, 1 << 20).is_err());
    }
}
