//! The expression language of skin parameters. A parameter string that starts with "=" is an
//! expression; "$name" on its own is short for "= $name"; any other string may interpolate
//! "${name}".
//!
//! The language computes a value and nothing else: no loops, no side effects, no disk, no network.
//! It is parsed by the tokenizer and precedence parser below, so a skin file cannot run code
//! through it. An expression is compiled once, when the skin loads; a compiled expression is an
//! immutable tree that is evaluated against a scope (`crate::skin::vars`) on every render.
//!
//! Precedence, loosest first:
//!   or  <  and  <  not  <  comparison (= <> < <= > >=, in (...))  <  ||  <  + -  <  * / %  <  unary -
//! and the primaries: numbers, 'text' ('' escapes a quote), true, false, null, $name.field,
//! ( ... ), case when ... then ... [else ...] end, and function calls.
//!
//! Values follow SQL where it matters: arithmetic and comparison with null give null, a case
//! without a matching branch and without else gives null, and null is false as a condition. `||`
//! joins text and reads null as "". A parameter whose expression gives null keeps its default.
//!
//! Positions in messages count UTF-16 code units, as the JavaScript did.

use std::collections::HashSet;

use crate::js::{Value, js_trim, math_round, string_to_number};
use crate::metrics::format::format_value;

/// What an expression reads: a variable or metric by path, and the type of the metric a path
/// names whole.
pub trait Lookup {
    /// (found, value): found is false only for a name nobody knows.
    fn lookup(&self, path: &[String]) -> (bool, Value);
    fn type_of(&self, path: &[String]) -> Option<&'static str>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicOp {
    And,
    Or,
}

/// A compiled expression's tree.
#[derive(Clone, Debug)]
pub enum Node {
    Lit(Value),
    Var(Vec<String>),
    Join(Vec<Node>),
    Neg(Box<Node>),
    Not(Box<Node>),
    Logic(LogicOp, Box<Node>, Box<Node>),
    /// `||`, `+`, `-`, `*`, `/`, `%`
    Bin(String, Box<Node>, Box<Node>),
    /// `=`, `<>`, `<`, `<=`, `>`, `>=`
    Cmp(String, Box<Node>, Box<Node>),
    In(Box<Node>, Vec<Node>),
    Case(Vec<(Node, Node)>, Option<Box<Node>>),
    Call(String, Vec<Node>),
}

/// A compiled expression: its source, its tree, the variable paths it reads and what the loader
/// should report although it compiled ($width outside a switch condition).
#[derive(Clone, Debug)]
pub struct Expr {
    pub source: String,
    pub tree: Node,
    pub refs: Vec<String>,
    pub notes: Vec<String>,
}

/// Why an expression did not compile.
#[derive(Clone, Debug, PartialEq)]
pub enum CompileError {
    /// The expression is malformed: the loader reports it and keeps the default.
    Syntax(String),
    /// The parser ran out of stack on deep nesting, which the JavaScript threw as a RangeError past
    /// the expression's own errors: the skin file does not load.
    Fatal(String),
}

const KEYWORDS: [&str; 12] = [
    "case", "when", "then", "else", "end", "and", "or", "not", "in", "true", "false", "null",
];
const ROOM: [&str; 2] = ["width", "rows"];
/// How deep parentheses and cases may nest before the parse gives up as the JavaScript's stack
/// would.
const MAX_DEPTH: usize = 500;
const STACK_MESSAGE: &str = "Maximum call stack size exceeded";

// --- Tokens ---------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Var(Vec<String>),
    Kw(&'static str),
    Name(String),
    Op(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
struct Token {
    t: Tok,
    at: usize,
}

fn unit_is(u: u16, f: impl Fn(char) -> bool) -> bool {
    char::from_u32(u as u32).is_some_and(f)
}

fn is_digit(u: Option<&u16>) -> bool {
    u.is_some_and(|&u| (b'0' as u16..=b'9' as u16).contains(&u))
}

fn is_word_start(u: u16) -> bool {
    unit_is(u, |c| c.is_ascii_alphabetic() || c == '_')
}

fn is_word(u: u16) -> bool {
    unit_is(u, |c| c.is_ascii_alphanumeric() || c == '_')
}

fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// `[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)*` at `i`: its end, or None.
fn var_path(s: &[u16], i: usize) -> Option<usize> {
    if !s.get(i).is_some_and(|&u| is_word_start(u)) {
        return None;
    }
    let mut j = i + 1;
    while s.get(j).is_some_and(|&u| is_word(u)) {
        j += 1;
    }
    loop {
        if s.get(j) == Some(&(b'.' as u16)) && s.get(j + 1).is_some_and(|&u| is_word(u)) {
            j += 2;
            while s.get(j).is_some_and(|&u| is_word(u)) {
                j += 1;
            }
        } else {
            return Some(j);
        }
    }
}

fn tokenize(src: &[u16]) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if unit_is(c, crate::js::is_js_whitespace) {
            i += 1;
            continue;
        }
        if is_digit(Some(&c)) || (c == b'.' as u16 && is_digit(src.get(i + 1))) {
            // `(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?`
            let mut j = i;
            while is_digit(src.get(j)) {
                j += 1;
            }
            if src.get(j) == Some(&(b'.' as u16)) {
                j += 1;
                while is_digit(src.get(j)) {
                    j += 1;
                }
            }
            if matches!(src.get(j), Some(&u) if u == b'e' as u16 || u == b'E' as u16) {
                let mut k = j + 1;
                if matches!(src.get(k), Some(&u) if u == b'+' as u16 || u == b'-' as u16) {
                    k += 1;
                }
                if is_digit(src.get(k)) {
                    while is_digit(src.get(k)) {
                        k += 1;
                    }
                    j = k;
                }
            }
            out.push(Token {
                t: Tok::Num(string_to_number(&text_of(&src[i..j]))),
                at: i,
            });
            i = j;
            continue;
        }
        if c == b'\'' as u16 {
            let mut s: Vec<u16> = Vec::new();
            let mut j = i + 1;
            loop {
                if j >= src.len() {
                    return Err(format!("unterminated text starting at {}", i + 1));
                }
                if src[j] == b'\'' as u16 {
                    if src.get(j + 1) == Some(&(b'\'' as u16)) {
                        s.push(b'\'' as u16);
                        j += 2;
                        continue;
                    }
                    break;
                }
                s.push(src[j]);
                j += 1;
            }
            out.push(Token {
                t: Tok::Str(text_of(&s)),
                at: i,
            });
            i = j + 1;
            continue;
        }
        if c == b'$' as u16 {
            let Some(end) = var_path(src, i + 1) else {
                return Err(format!("a variable name must follow \"$\" at {}", i + 1));
            };
            let path = text_of(&src[i + 1..end])
                .split('.')
                .map(String::from)
                .collect();
            out.push(Token {
                t: Tok::Var(path),
                at: i,
            });
            i = end;
            continue;
        }
        if is_word_start(c) {
            let mut j = i + 1;
            while src.get(j).is_some_and(|&u| is_word(u)) {
                j += 1;
            }
            let word = text_of(&src[i..j]);
            let lower = word.to_ascii_lowercase();
            out.push(Token {
                t: match KEYWORDS.iter().find(|k| **k == lower) {
                    Some(k) => Tok::Kw(k),
                    None => Tok::Name(word),
                },
                at: i,
            });
            i = j;
            continue;
        }
        let two = if i + 1 < src.len() {
            text_of(&src[i..i + 2])
        } else {
            String::new()
        };
        if let Some(op) = ["||", "<>", "<=", ">=", "!="].iter().find(|o| **o == two) {
            out.push(Token {
                t: Tok::Op(if *op == "!=" { "<>" } else { op }),
                at: i,
            });
            i += 2;
            continue;
        }
        if let Some(op) = ["+", "-", "*", "/", "%", "(", ")", "=", "<", ">", ","]
            .iter()
            .find(|o| o.encode_utf16().next() == Some(c))
        {
            out.push(Token {
                t: Tok::Op(op),
                at: i,
            });
            i += 1;
            continue;
        }
        return Err(format!("unexpected \"{}\" at {}", text_of(&[c]), i + 1));
    }
    out.push(Token {
        t: Tok::Eof,
        at: src.len(),
    });
    Ok(out)
}

// --- Parser ----------------------------------------------------------------------------------------

/// A function's name and its argument counts (the most None for any number).
fn function(name: &str) -> Option<(usize, Option<usize>)> {
    Some(match name {
        "has" => (1, Some(1)),
        "coalesce" | "min" | "max" => (1, None),
        "clamp" | "mix" => (3, Some(3)),
        "round" => (1, Some(2)),
        "floor" | "len" => (1, Some(1)),
        "format" => (1, Some(3)),
        _ => return None,
    })
}

enum Fail {
    Syntax(String),
    Stack,
}

impl From<String> for Fail {
    fn from(s: String) -> Fail {
        Fail::Syntax(s)
    }
}

struct Parser<'a> {
    src: &'a [u16],
    toks: Vec<Token>,
    p: usize,
    room: bool,
    notes: Vec<String>,
    depth: usize,
}

type PResult = Result<Node, Fail>;

impl Parser<'_> {
    fn peek(&self) -> &Token {
        &self.toks[self.p]
    }

    fn is_op(&self, v: &str) -> bool {
        matches!(&self.toks[self.p].t, Tok::Op(o) if *o == v)
    }

    fn is_kw(&self, v: &str) -> bool {
        matches!(&self.toks[self.p].t, Tok::Kw(k) if *k == v)
    }

    /// Takes the token `v` (an operator or keyword); the error names it.
    fn take(&mut self, v: &str) -> Result<(), Fail> {
        if self.is_op(v) || self.is_kw(v) {
            self.p += 1;
            return Ok(());
        }
        let k = self.peek();
        Err(Fail::Syntax(if k.t == Tok::Eof {
            format!("expected {v} at the end")
        } else {
            format!("expected {v} at {}", k.at + 1)
        }))
    }

    fn unexpected(&self, at: usize) -> String {
        let end = (at + 8).min(self.src.len());
        let piece = text_of(&self.src[at.min(end)..end]);
        format!("unexpected \"{}\" at {}", js_trim(&piece), at + 1)
    }

    fn deeper(&mut self) -> Result<(), Fail> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(Fail::Stack)
        } else {
            Ok(())
        }
    }

    fn or_expr(&mut self) -> PResult {
        self.deeper()?;
        let mut left = self.and_expr()?;
        while self.is_kw("or") {
            self.p += 1;
            let b = self.and_expr()?;
            left = Node::Logic(LogicOp::Or, Box::new(left), Box::new(b));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn and_expr(&mut self) -> PResult {
        let mut left = self.not_expr()?;
        while self.is_kw("and") {
            self.p += 1;
            let b = self.not_expr()?;
            left = Node::Logic(LogicOp::And, Box::new(left), Box::new(b));
        }
        Ok(left)
    }

    fn not_expr(&mut self) -> PResult {
        if self.is_kw("not") {
            self.p += 1;
            self.deeper()?;
            let a = self.not_expr()?;
            self.depth -= 1;
            return Ok(Node::Not(Box::new(a)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> PResult {
        let left = self.concat()?;
        if let Tok::Op(op) = self.peek().t
            && ["=", "<>", "<", "<=", ">", ">="].contains(&op)
        {
            self.p += 1;
            let b = self.concat()?;
            return Ok(Node::Cmp(op.to_string(), Box::new(left), Box::new(b)));
        }
        let mut negate = false;
        if self.is_kw("not") && matches!(self.toks[self.p + 1].t, Tok::Kw("in")) {
            self.p += 1;
            negate = true;
        }
        if self.is_kw("in") {
            self.p += 1;
            self.take("(")?;
            let mut list = vec![self.or_expr()?];
            while self.is_op(",") {
                self.p += 1;
                list.push(self.or_expr()?);
            }
            self.take(")")?;
            let node = Node::In(Box::new(left), list);
            return Ok(if negate {
                Node::Not(Box::new(node))
            } else {
                node
            });
        }
        Ok(left)
    }

    fn binary(&mut self, ops: &[&str], next: fn(&mut Self) -> PResult) -> PResult {
        let mut left = next(self)?;
        loop {
            let op = match &self.peek().t {
                Tok::Op(o) if ops.contains(o) => *o,
                _ => return Ok(left),
            };
            self.p += 1;
            let b = next(self)?;
            left = Node::Bin(op.to_string(), Box::new(left), Box::new(b));
        }
    }

    fn concat(&mut self) -> PResult {
        self.binary(&["||"], Self::additive)
    }

    fn additive(&mut self) -> PResult {
        self.binary(&["+", "-"], Self::multiplicative)
    }

    fn multiplicative(&mut self) -> PResult {
        self.binary(&["*", "/", "%"], Self::unary)
    }

    fn unary(&mut self) -> PResult {
        if self.is_op("-") {
            self.p += 1;
            self.deeper()?;
            let a = self.unary()?;
            self.depth -= 1;
            return Ok(Node::Neg(Box::new(a)));
        }
        if self.is_op("+") {
            self.p += 1;
            self.deeper()?;
            let a = self.unary()?;
            self.depth -= 1;
            return Ok(a);
        }
        self.primary()
    }

    fn primary(&mut self) -> PResult {
        let k = self.peek().clone();
        match &k.t {
            Tok::Num(n) => {
                self.p += 1;
                Ok(Node::Lit(Value::Num(*n)))
            }
            Tok::Str(s) => {
                self.p += 1;
                Ok(Node::Lit(Value::Str(s.clone())))
            }
            Tok::Kw("true") | Tok::Kw("false") => {
                self.p += 1;
                Ok(Node::Lit(Value::Bool(k.t == Tok::Kw("true"))))
            }
            Tok::Kw("null") => {
                self.p += 1;
                Ok(Node::Lit(Value::Null))
            }
            Tok::Var(path) => {
                self.p += 1;
                if path.len() == 1 && ROOM.contains(&path[0].as_str()) && !self.room {
                    self.notes
                        .push(format!("${} is only known in a switch condition", path[0]));
                }
                Ok(Node::Var(path.clone()))
            }
            Tok::Op("(") => {
                self.p += 1;
                let e = self.or_expr()?;
                self.take(")")?;
                Ok(e)
            }
            Tok::Kw("case") => {
                self.p += 1;
                let mut branches = Vec::new();
                while self.is_kw("when") {
                    self.p += 1;
                    let cond = self.or_expr()?;
                    self.take("then")?;
                    branches.push((cond, self.or_expr()?));
                }
                if branches.is_empty() {
                    return Err(Fail::Syntax(format!(
                        "\"case\" needs at least one \"when\" at {}",
                        k.at + 1
                    )));
                }
                let mut otherwise = None;
                if self.is_kw("else") {
                    self.p += 1;
                    otherwise = Some(Box::new(self.or_expr()?));
                }
                self.take("end")?;
                Ok(Node::Case(branches, otherwise))
            }
            Tok::Name(word) => {
                let name = word.to_ascii_lowercase();
                self.p += 1;
                let Some((lo, hi)) = function(&name) else {
                    return Err(Fail::Syntax(format!(
                        "unknown function \"{word}\" at {}",
                        k.at + 1
                    )));
                };
                self.take("(")?;
                let mut args = Vec::new();
                if !self.is_op(")") {
                    args.push(self.or_expr()?);
                    while self.is_op(",") {
                        self.p += 1;
                        args.push(self.or_expr()?);
                    }
                }
                self.take(")")?;
                if args.len() < lo || hi.is_some_and(|h| args.len() > h) {
                    let count = match hi {
                        Some(h) if h == lo => lo.to_string(),
                        Some(h) => format!("{lo} to {h}"),
                        None => format!("{lo} to any number of"),
                    };
                    return Err(Fail::Syntax(format!("{name}() takes {count} arguments")));
                }
                if name == "has" && !matches!(args[0], Node::Var(_)) {
                    return Err(Fail::Syntax("has() takes a variable".into()));
                }
                Ok(Node::Call(name, args))
            }
            Tok::Eof => Err(Fail::Syntax("the expression ends too early".into())),
            _ => Err(Fail::Syntax(self.unexpected(k.at))),
        }
    }
}

fn parse(src: &str, room: bool, notes: &mut Vec<String>) -> Result<Node, Fail> {
    let units: Vec<u16> = src.encode_utf16().collect();
    let toks = tokenize(&units)?;
    let mut p = Parser {
        src: &units,
        toks,
        p: 0,
        room,
        notes: Vec::new(),
        depth: 0,
    };
    let tree = p.or_expr();
    notes.append(&mut p.notes);
    let tree = tree?;
    if !matches!(p.peek().t, Tok::Eof) {
        return Err(Fail::Syntax(p.unexpected(p.peek().at)));
    }
    Ok(tree)
}

/// Every variable path an expression tree reads, in the order the JavaScript walked them.
fn collect_refs(node: &Node, out: &mut Vec<String>) {
    match node {
        Node::Lit(_) => {}
        Node::Var(path) => out.push(path.join(".")),
        Node::Join(parts) => parts.iter().for_each(|p| collect_refs(p, out)),
        Node::Neg(a) | Node::Not(a) => collect_refs(a, out),
        Node::Logic(_, a, b) | Node::Bin(_, a, b) | Node::Cmp(_, a, b) => {
            collect_refs(a, out);
            collect_refs(b, out);
        }
        Node::In(a, list) => {
            collect_refs(a, out);
            list.iter().for_each(|x| collect_refs(x, out));
        }
        Node::Case(branches, otherwise) => {
            for (c, v) in branches {
                collect_refs(c, out);
                collect_refs(v, out);
            }
            if let Some(o) = otherwise {
                collect_refs(o, out);
            }
        }
        Node::Call(_, args) => args.iter().for_each(|x| collect_refs(x, out)),
    }
}

// --- Compiling parameter strings -----------------------------------------------------------------

/// `^\$[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)*$`
fn is_short_var(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().collect();
    units.first() == Some(&(b'$' as u16)) && var_path(&units, 1) == Some(units.len())
}

/// Whether a parameter value is computed: an expression, a "$name", or text with "${name}".
pub fn is_computed(v: &Value) -> bool {
    match v {
        Value::Str(s) => s.starts_with('=') || is_short_var(s) || s.contains("${"),
        _ => false,
    }
}

/// Compiles one parameter value. `room` marks a switch condition, the one place $width and $rows
/// are known.
pub fn compile(text: &str, room: bool) -> Result<Expr, CompileError> {
    let mut notes = Vec::new();
    let tree = if let Some(rest) = text.strip_prefix('=') {
        parse(rest, room, &mut notes)
    } else if is_short_var(text) {
        parse(text, room, &mut notes)
    } else {
        interpolation(text, room, &mut notes).map_err(Fail::Syntax)
    };
    let tree = match tree {
        Ok(t) => t,
        Err(Fail::Syntax(e)) => return Err(CompileError::Syntax(e)),
        Err(Fail::Stack) => return Err(CompileError::Fatal(STACK_MESSAGE.into())),
    };
    let mut all = Vec::new();
    collect_refs(&tree, &mut all);
    let mut seen = HashSet::new();
    let refs = all.into_iter().filter(|r| seen.insert(r.clone())).collect();
    Ok(Expr {
        source: text.to_string(),
        tree,
        refs,
        notes,
    })
}

/// Text with ${name} parts: a join of its literal pieces and variables.
fn interpolation(text: &str, room: bool, notes: &mut Vec<String>) -> Result<Node, String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut parts = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i + 1 < units.len() {
        if units[i] == b'$' as u16
            && units[i + 1] == b'{' as u16
            && let Some(end) = var_path(&units, i + 2)
            && units.get(end) == Some(&(b'}' as u16))
        {
            if i > last {
                parts.push(Node::Lit(Value::Str(text_of(&units[last..i]))));
            }
            let path: Vec<String> = text_of(&units[i + 2..end])
                .split('.')
                .map(String::from)
                .collect();
            if path.len() == 1 && ROOM.contains(&path[0].as_str()) && !room {
                notes.push(format!("${} is only known in a switch condition", path[0]));
            }
            parts.push(Node::Var(path));
            last = end + 1;
            i = end + 1;
            continue;
        }
        i += 1;
    }
    if text_of(&units[last..]).contains("${") {
        return Err("\"${\" without a closing \"}\" or a valid name".into());
    }
    if last < units.len() {
        parts.push(Node::Lit(Value::Str(text_of(&units[last..]))));
    }
    Ok(Node::Join(parts))
}

// --- Evaluation ----------------------------------------------------------------------------------

fn is_num(v: &Value) -> bool {
    v.is_finite_num()
}

/// A condition's truth in the expression language: null, false, 0, "" and [] are false; NaN and
/// every object are true.
pub fn truthy(v: &Value) -> bool {
    !match v {
        Value::Undefined | Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Num(n) => *n == 0.0,
        Value::Str(s) => s.is_empty(),
        Value::Arr(a) => a.is_empty(),
        Value::Obj(_) => false,
    }
}

/// A value as text: null as "", an object's `text` field, anything else as JavaScript prints it.
fn text(v: &Value) -> String {
    match v {
        Value::Undefined | Value::Null => String::new(),
        Value::Obj(o) => match o.at("text") {
            Value::Str(s) => s.clone(),
            _ => v.to_js_string(),
        },
        _ => v.to_js_string(),
    }
}

fn arith(op: &str, a: &Value, b: &Value) -> Value {
    let (Some(a), Some(b)) = (
        a.as_num().filter(|x| x.is_finite()),
        b.as_num().filter(|x| x.is_finite()),
    ) else {
        return Value::Null;
    };
    Value::Num(match op {
        "+" => a + b,
        "-" => a - b,
        "*" => a * b,
        "/" if b == 0.0 => return Value::Null,
        "/" => a / b,
        "%" if b == 0.0 => return Value::Null,
        "%" => a % b,
        _ => return Value::Null,
    })
}

/// Strings compare by UTF-16 code units, as JavaScript's `<` does.
fn str_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn compare(op: &str, a: &Value, b: &Value) -> Value {
    if a.is_nullish() || b.is_nullish() {
        return Value::Null;
    }
    if op == "=" {
        return Value::Bool(a.strict_eq(b));
    }
    if op == "<>" {
        return Value::Bool(!a.strict_eq(b));
    }
    let ord = match (a, b) {
        (Value::Num(x), Value::Num(y)) => match x.partial_cmp(y) {
            Some(o) => o,
            None => return Value::Bool(false),
        },
        (Value::Str(x), Value::Str(y)) => str_cmp(x, y),
        _ => return Value::Null,
    };
    use std::cmp::Ordering::*;
    Value::Bool(match op {
        "<" => ord == Less,
        "<=" => ord != Greater,
        ">" => ord == Greater,
        ">=" => ord != Less,
        _ => return Value::Null,
    })
}

/// "#rgb" or "#rrggbb" as [r, g, b], or None.
fn rgb(c: &Value) -> Option<[f64; 3]> {
    let s = c.as_str()?.strip_prefix('#')?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let p = |h: &str| u8::from_str_radix(h, 16).unwrap_or(0) as f64;
    match s.len() {
        6 => Some([p(&s[0..2]), p(&s[2..4]), p(&s[4..6])]),
        3 => {
            let d: Vec<String> = s.chars().map(|h| format!("{h}{h}")).collect();
            Some([p(&d[0]), p(&d[1]), p(&d[2])])
        }
        _ => None,
    }
}

fn hex(n: f64) -> String {
    let v = math_round(255f64.min(0f64.max(n))) as u32;
    format!("{v:02x}")
}

struct Eval<'a> {
    scope: &'a dyn Lookup,
    unknown: Vec<String>,
}

impl Eval<'_> {
    fn call(&mut self, name: &str, args: &[Node]) -> Value {
        if name == "has" {
            let Node::Var(path) = &args[0] else {
                return Value::Bool(false);
            };
            let (found, value) = self.scope.lookup(path);
            return Value::Bool(found && !value.is_nullish());
        }
        let v: Vec<Value> = args.iter().map(|a| self.ev(a)).collect();
        match name {
            "coalesce" => v
                .into_iter()
                .find(|x| !x.is_nullish())
                .unwrap_or(Value::Null),
            "min" | "max" => {
                let nums: Vec<f64> = v
                    .iter()
                    .filter(|x| is_num(x))
                    .filter_map(Value::as_num)
                    .collect();
                if nums.is_empty() {
                    return Value::Null;
                }
                Value::Num(if name == "min" {
                    crate::nodes::jmin_all(nums)
                } else {
                    crate::nodes::jmax_all(nums)
                })
            }
            "clamp" => {
                if v.iter().all(is_num) {
                    let n = |i: usize| v[i].to_number();
                    Value::Num(crate::nodes::jmin(n(2), crate::nodes::jmax(n(1), n(0))))
                } else {
                    Value::Null
                }
            }
            "round" => {
                if !is_num(&v[0]) {
                    return Value::Null;
                }
                let d = if v.len() > 1 && is_num(&v[1]) {
                    0f64.max(10f64.min(v[1].to_number().trunc()))
                } else {
                    0.0
                };
                let scale = 10f64.powi(d as i32);
                Value::Num(math_round(v[0].to_number() * scale) / scale)
            }
            "floor" => match &v[0] {
                x if is_num(x) => Value::Num(x.to_number().floor()),
                _ => Value::Null,
            },
            "len" => match &v[0] {
                Value::Str(s) => Value::Num(crate::js::utf16_len(s) as f64),
                Value::Arr(a) => Value::Num(a.len() as f64),
                _ => Value::Null,
            },
            "mix" => {
                let (Some(a), Some(b)) = (rgb(&v[0]), rgb(&v[1])) else {
                    return Value::Null;
                };
                if !is_num(&v[2]) {
                    return Value::Null;
                }
                let t = 1f64.min(0f64.max(v[2].to_number()));
                let mut out = String::from("#");
                for i in 0..3 {
                    out += &hex(a[i] + (b[i] - a[i]) * t);
                }
                Value::Str(out)
            }
            "format" => {
                // format(x[, type][, 'compact' | 'natural']): the type defaults to the metric's own.
                let words: Vec<&str> = v[1..].iter().filter_map(Value::as_str).collect();
                let compact = words.contains(&"compact");
                let first = words.iter().find(|x| **x != "compact" && **x != "natural");
                let ty = match first {
                    Some(t) if !t.is_empty() => Some(t.to_string()),
                    _ => match &args[0] {
                        Node::Var(path) => self.scope.type_of(path).map(String::from),
                        _ => None,
                    },
                };
                Value::Str(format_value(ty.as_deref().unwrap_or(""), &v[0], compact))
            }
            _ => Value::Null,
        }
    }

    fn ev(&mut self, node: &Node) -> Value {
        match node {
            Node::Lit(v) => v.clone(),
            Node::Var(path) => {
                let (found, value) = self.scope.lookup(path);
                if !found {
                    let name = path.join(".");
                    if !self.unknown.contains(&name) {
                        self.unknown.push(name);
                    }
                    return Value::Null;
                }
                if value.is_undefined() {
                    Value::Null
                } else {
                    value
                }
            }
            Node::Join(parts) => {
                let mut s = String::new();
                for p in parts {
                    s += &text(&self.ev(p));
                }
                Value::Str(s)
            }
            Node::Neg(a) => match self.ev(a) {
                x if is_num(&x) => Value::Num(-x.to_number()),
                _ => Value::Null,
            },
            Node::Not(a) => {
                let a = self.ev(a);
                if a.is_nullish() {
                    Value::Null
                } else {
                    Value::Bool(!truthy(&a))
                }
            }
            Node::Logic(op, a, b) => {
                let a = self.ev(a);
                match op {
                    LogicOp::And => Value::Bool(truthy(&a) && truthy(&self.ev(b))),
                    LogicOp::Or => Value::Bool(truthy(&a) || truthy(&self.ev(b))),
                }
            }
            Node::Bin(op, a, b) => {
                let a = self.ev(a);
                let b = self.ev(b);
                if op == "||" {
                    Value::Str(text(&a) + &text(&b))
                } else {
                    arith(op, &a, &b)
                }
            }
            Node::Cmp(op, a, b) => {
                let a = self.ev(a);
                let b = self.ev(b);
                compare(op, &a, &b)
            }
            Node::In(a, list) => {
                let a = self.ev(a);
                if a.is_nullish() {
                    return Value::Null;
                }
                for x in list {
                    if self.ev(x).strict_eq(&a) {
                        return Value::Bool(true);
                    }
                }
                Value::Bool(false)
            }
            Node::Case(branches, otherwise) => {
                for (cond, value) in branches {
                    if truthy(&self.ev(cond)) {
                        return self.ev(value);
                    }
                }
                match otherwise {
                    Some(o) => self.ev(o),
                    None => Value::Null,
                }
            }
            Node::Call(name, args) => self.call(name, args),
        }
    }
}

/// An expression's value against a scope, and the names the scope did not know. A caller keeps the
/// parameter's default when a name is unknown or the value is null.
pub fn evaluate(expr: &Expr, scope: &dyn Lookup) -> (Value, Vec<String>) {
    let mut e = Eval {
        scope,
        unknown: Vec::new(),
    };
    let value = e.ev(&expr.tree);
    (
        if value.is_undefined() {
            Value::Null
        } else {
            value
        },
        e.unknown,
    )
}

/// A parameter's value for this render: the expression's value, or None (its default) when the
/// expression reads a name nobody knows or gives null. Each unknown name is passed to `report`
/// once per `seen` set (the caller keeps one per render, so a name is reported once per render).
pub fn resolve_param(
    expr: &Expr,
    scope: &dyn Lookup,
    seen: Option<&mut HashSet<String>>,
    report: &mut dyn FnMut(&str),
) -> Option<Value> {
    let (value, unknown) = evaluate(expr, scope);
    let mut seen = seen;
    for name in &unknown {
        let key = format!("{}\u{0}{name}", expr.source);
        if let Some(s) = seen.as_deref_mut() {
            if s.contains(&key) {
                continue;
            }
            s.insert(key);
        }
        report(name);
    }
    if !unknown.is_empty() || matches!(value, Value::Null) {
        None
    } else {
        Some(value)
    }
}
