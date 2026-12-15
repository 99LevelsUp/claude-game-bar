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

use std::cell::Cell;
use std::collections::HashSet;

use crate::js::{Value, js_trim, math_round, string_to_number, utf16_cmp};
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
#[derive(Debug)]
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

// Cloned by hand rather than derived, so that, as in evaluation, the frame every level of the tree
// goes through holds only the dispatch: a derived clone takes more stack per level than every
// other walk over the tree.
impl Clone for Node {
    fn clone(&self) -> Node {
        match self {
            Node::Lit(v) => Node::Lit(v.clone()),
            Node::Var(path) => Node::Var(path.clone()),
            Node::Join(parts) => Node::Join(clone_all(parts)),
            Node::Neg(a) => Node::Neg(clone_box(a)),
            Node::Not(a) => Node::Not(clone_box(a)),
            Node::Logic(op, a, b) => Node::Logic(*op, clone_box(a), clone_box(b)),
            Node::Bin(op, a, b) => Node::Bin(op.clone(), clone_box(a), clone_box(b)),
            Node::Cmp(op, a, b) => Node::Cmp(op.clone(), clone_box(a), clone_box(b)),
            Node::In(a, list) => Node::In(clone_box(a), clone_all(list)),
            Node::Case(branches, otherwise) => Node::Case(
                clone_branches(branches),
                otherwise.as_deref().map(clone_box),
            ),
            Node::Call(name, args) => Node::Call(name.clone(), clone_all(args)),
        }
    }
}

#[inline(never)]
fn clone_box(node: &Node) -> Box<Node> {
    Box::new(Node::clone(node))
}

#[inline(never)]
fn clone_all(nodes: &[Node]) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        out.push(n.clone());
    }
    out
}

#[inline(never)]
fn clone_branches(branches: &[(Node, Node)]) -> Vec<(Node, Node)> {
    let mut out = Vec::with_capacity(branches.len());
    for (c, v) in branches {
        out.push((c.clone(), v.clone()));
    }
    out
}

/// A compiled expression: its source, its tree, the variable paths it reads and what the loader
/// should report although it compiled ($width outside a switch condition).
#[derive(Clone, Debug)]
pub struct Expr {
    pub source: String,
    pub tree: Node,
    pub refs: Vec<String>,
    pub notes: Vec<String>,
    /// The operators on the tree's longest path.
    height: usize,
}

/// Why an expression did not compile.
#[derive(Clone, Debug, PartialEq)]
pub enum CompileError {
    /// The expression is malformed: the loader reports it and keeps the default.
    Syntax(String),
    /// The expression is nested deeper or taller than the limits below, where the JavaScript ran
    /// out of stack and threw a RangeError past the expression's own errors: the skin file does not
    /// load.
    Fatal(String),
}

const KEYWORDS: [&str; 12] = [
    "case", "when", "then", "else", "end", "and", "or", "not", "in", "true", "false", "null",
];
const ROOM: [&str; 2] = ["width", "rows"];

// The stack an expression may take. 3.x threw a RangeError when an expression ran it out of stack,
// which failed the skin file. Here an expression is refused at a fixed size instead, with the same
// message, so that no expression can overflow the stack of the process that draws every session:
// an overflow aborts the process, and nothing can catch it. Two things take stack, each with its
// own limit:
//
// - The parser recurses once per level of parentheses, case, function call and "in (...)": up to
//   MAX_NESTING levels. Runs of unary "-", "+" and "not", and chains such as 1+1+...+1, are read
//   in loops and take no parser stack.
// - Every walk over a compiled tree (its variable list, evaluation, clone and drop) recurses once
//   per operator on the tree's longest path: up to MAX_HEIGHT, however the tree was written. Each
//   case, call or "in" on that path is also a level of nesting, so at most MAX_NESTING of them
//   are.
//
// The limits are measured, not guessed. Probes ran compile, evaluate, clone and drop on chains,
// unary and "not" runs, nested parentheses, calls, cases and "in" lists and their mixes, at both
// limits at once, including a syntax error at the innermost level (which drops a tree that tall
// while the parser's frames are still on the stack). The costliest needed 1.1 MiB of stack in an
// unoptimised build and 0.4 MiB in a release build, against the 2 MiB of a test thread and the
// 1 MiB of a Windows main thread. The whole render around an expression needs 0.22 MiB and
// 0.1 MiB (the corpus replay's smallest passing stack), so at least a third of the stack stays
// free. At the deepest node of a tree nested MAX_DEPTH levels (skin/load.rs), whose levels take
// stack of their own, the costliest whole render measured 1.3 MiB and 0.57 MiB, which still
// leaves a third of each stack free. 3.x went further (about 700 levels of parentheses, 2000
// unary operators) and refused at its own stack's end; what lies between the two is refused here
// (corpus/divergences.md).
const MAX_NESTING: usize = 64;
const MAX_HEIGHT: usize = 1000;

// Expressions also nest at run time: a variable's value is evaluated when an expression reads it,
// inside that expression's evaluation, so a chain of variables stacks one evaluation (and the
// compile of each variable's text) on another. Each thread keeps a meter of the stack the
// expressions it is evaluating hold, in units of about one level of evaluation (at most 1.1 KiB
// in an unoptimised build, 0.5 KiB in a release build): an evaluation charges its tree's height
// and EVAL_UNITS for the frames around it, a level of parentheses while parsing charges
// PAREN_UNITS (measured at 15 KiB and 4 KiB). What would take the meter past STACK_BUDGET is not
// evaluated (it gives null, which keeps a parameter's default) or not compiled, and a parse inside
// a chain builds no tree taller than it could evaluate. One expression on its own always fits, so
// the meter only ever stops a chain. Probed chains (plain links, links 1000 or 500 tall, links in
// nested calls, parentheses or cases) needed at most 1.0 MiB of stack in an unoptimised build and
// 0.4 MiB in a release build.
const EVAL_UNITS: usize = 8;
const PAREN_UNITS: usize = 16;
// A variable's value that is a list or a table is evaluated element by element, one level of
// recursion per level of nesting, inside the evaluation that read it (measured at 2.0 KiB and
// 1.1 KiB a level): each level charges NESTED_UNITS, so a chain of variables whose values are
// deeply nested tables stays within the budget too, and a level past it is null. A value that
// arrives whole (a variable's cached value, a metric's value) is charged for its depth the same
// way where it is placed into another, so no value nests deeper than DEEPEST_VALUE however it was
// put together.
const NESTED_UNITS: usize = 3;
const STACK_BUDGET: usize = 1100;
/// The most levels of lists and tables a variable's value can nest: what the budget leaves after
/// the evaluation that reads it.
pub const DEEPEST_VALUE: usize = (STACK_BUDGET - EVAL_UNITS) / NESTED_UNITS;
const _: () =
    assert!(STACK_BUDGET >= MAX_HEIGHT + EVAL_UNITS && STACK_BUDGET >= MAX_NESTING * PAREN_UNITS);
// What walks a value once it is read (its text, its JSON, clone, drop) recurses once per level, at
// whatever depth of the tree reads it. The guard tests run those walks on a fixed stack: on values
// this deep (tests/expr.rs) and on a value 353 levels deep at the deepest node of a tree
// (tests/load.rs). Measure again before letting values nest deeper.
const _: () = assert!(DEEPEST_VALUE <= 364);

thread_local! {
    /// The units of STACK_BUDGET the expressions this thread is evaluating hold.
    static STACK_IN_USE: Cell<usize> = const { Cell::new(0) };
    /// How many compiles or evaluations this thread refused for the stack.
    static STACK_REFUSALS: Cell<u64> = const { Cell::new(0) };
}

/// How many compiles or evaluations this thread has refused for the stack so far. A value
/// computed while this count grew depends on how deep in a chain of variables it was read, so a
/// caller must not cache it.
pub fn stack_refusals() -> u64 {
    STACK_REFUSALS.get()
}

/// The units of the stack budget the expressions this thread is evaluating hold now.
pub(crate) fn stack_in_use() -> usize {
    STACK_IN_USE.get()
}

/// Counts a refusal for the stack: a result that reuses one refused earlier depends on the depth
/// it was read at, just as the refused one did.
pub(crate) fn refuse_for_stack() {
    STACK_REFUSALS.set(STACK_REFUSALS.get() + 1);
}

pub(crate) const STACK_MESSAGE: &str = "Maximum call stack size exceeded";

// What the expressions of one render build is metered too: the text a concatenation adds, and
// every copy of a list, table or text read from a variable or a metric, each node counted with an
// overhead so that a list of numbers costs as well. Variables that double a value at every link
// stay within the stack budget while the value grows to any size; past MAX_BUILT_VALUE_BYTES what
// would be built is null instead, and the render fails as 3.x's did when a string outgrew V8's
// longest (corpus/divergences.md). A script's expressions are metered each on its own: the script
// host bounds their work, and 3.x ran them in a process of their own.
/// The most bytes the expressions of one render may build.
pub const MAX_BUILT_VALUE_BYTES: usize = 16 << 20;

thread_local! {
    /// The bytes built under this thread's innermost meter, or None outside any.
    static BUILT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Charges `bytes` about to be built; false, and nothing should be built, once the expressions
/// under the meter have built more than MAX_BUILT_VALUE_BYTES. Nothing is charged outside a meter.
pub(crate) fn build(bytes: usize) -> bool {
    let Some(built) = BUILT.get() else {
        return true;
    };
    let total = built.saturating_add(bytes);
    BUILT.set(Some(total));
    total <= MAX_BUILT_VALUE_BYTES
}

/// The bytes this thread's expressions have built under its innermost meter (0 outside any).
pub fn values_built() -> usize {
    BUILT.get().unwrap_or(0)
}

/// Whether the expressions under this thread's innermost meter built more than they may.
pub fn values_too_large() -> bool {
    values_built() > MAX_BUILT_VALUE_BYTES
}

/// Meters what this thread's expressions build, from zero until the returned guard drops; the
/// meter it was started under, if any, then goes on where it was.
pub fn meter_values() -> ValueMeter {
    ValueMeter(BUILT.replace(Some(0)))
}

/// A meter of built values, ended when dropped.
pub struct ValueMeter(Option<usize>);

impl Drop for ValueMeter {
    fn drop(&mut self) {
        BUILT.set(self.0);
    }
}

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
    /// The levels of parentheses, case, function call and "in (...)" the parser is in.
    nesting: usize,
    /// The units of STACK_BUDGET left to this parse by the evaluations around it.
    budget: usize,
    /// The tallest tree this parse may build: MAX_HEIGHT, or less inside a chain of variables, so
    /// that a tree too tall to evaluate is not built (and dropped) either.
    max_height: usize,
}

/// A parsed subtree and its height: the operators on its longest path (a leaf is 0).
struct Tree {
    node: Node,
    height: usize,
}

type PResult = Result<Tree, Fail>;

fn leaf(node: Node) -> Tree {
    Tree { node, height: 0 }
}

/// The nodes of `trees` and the height of the tallest.
fn nodes(trees: Vec<Tree>) -> (Vec<Node>, usize) {
    let height = trees.iter().map(|t| t.height).max().unwrap_or(0);
    (trees.into_iter().map(|t| t.node).collect(), height)
}

impl Parser<'_> {
    /// A node over children whose tallest is `below` high; refused past `max_height`.
    fn tree(&self, node: Node, below: usize) -> PResult {
        if below + 1 > self.max_height {
            return Err(Fail::Stack);
        }
        Ok(Tree {
            node,
            height: below + 1,
        })
    }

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

    /// An expression one level of parentheses, case, function call or "in (...)" deeper;
    /// refused past MAX_NESTING. A refusal ends the parse, so only a level that succeeds is left
    /// again.
    fn nested(&mut self) -> PResult {
        self.nesting += 1;
        if self.nesting > MAX_NESTING || self.nesting * PAREN_UNITS > self.budget {
            return Err(Fail::Stack);
        }
        let e = self.or_expr()?;
        self.nesting -= 1;
        Ok(e)
    }

    fn or_expr(&mut self) -> PResult {
        let mut left = self.and_expr()?;
        while self.is_kw("or") {
            self.p += 1;
            let b = self.and_expr()?;
            let below = left.height.max(b.height);
            left = self.tree(
                Node::Logic(LogicOp::Or, Box::new(left.node), Box::new(b.node)),
                below,
            )?;
        }
        Ok(left)
    }

    fn and_expr(&mut self) -> PResult {
        let mut left = self.not_expr()?;
        while self.is_kw("and") {
            self.p += 1;
            let b = self.not_expr()?;
            let below = left.height.max(b.height);
            left = self.tree(
                Node::Logic(LogicOp::And, Box::new(left.node), Box::new(b.node)),
                below,
            )?;
        }
        Ok(left)
    }

    /// A run of "not" is read in a loop, so it takes no stack however long it is.
    fn not_expr(&mut self) -> PResult {
        let mut nots = 0;
        while self.is_kw("not") {
            self.p += 1;
            nots += 1;
        }
        let mut a = self.comparison()?;
        for _ in 0..nots {
            a = self.tree(Node::Not(Box::new(a.node)), a.height)?;
        }
        Ok(a)
    }

    fn comparison(&mut self) -> PResult {
        let left = self.concat()?;
        if let Tok::Op(op) = self.peek().t
            && ["=", "<>", "<", "<=", ">", ">="].contains(&op)
        {
            self.p += 1;
            let b = self.concat()?;
            let below = left.height.max(b.height);
            return self.tree(
                Node::Cmp(op.to_string(), Box::new(left.node), Box::new(b.node)),
                below,
            );
        }
        let negate = self.is_kw("not") && matches!(self.toks[self.p + 1].t, Tok::Kw("in"));
        if negate {
            self.p += 1;
        }
        if self.is_kw("in") {
            return self.in_list(left, negate);
        }
        Ok(left)
    }

    // The rarer forms below are functions of their own (never inlined) so that their locals stay
    // off the stack frames every level of nesting goes through.

    /// `left [not] in ( ... )`, at "in".
    #[inline(never)]
    fn in_list(&mut self, left: Tree, negate: bool) -> PResult {
        self.p += 1;
        self.take("(")?;
        let mut list = vec![self.nested()?];
        while self.is_op(",") {
            self.p += 1;
            list.push(self.nested()?);
        }
        self.take(")")?;
        let (list, tallest) = nodes(list);
        let node = self.tree(
            Node::In(Box::new(left.node), list),
            left.height.max(tallest),
        )?;
        if negate {
            self.tree(Node::Not(Box::new(node.node)), node.height)
        } else {
            Ok(node)
        }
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
            let below = left.height.max(b.height);
            left = self.tree(
                Node::Bin(op.to_string(), Box::new(left.node), Box::new(b.node)),
                below,
            )?;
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

    /// A run of unary "-" and "+" is read in a loop, so it takes no stack however long it is; a
    /// "+" changes nothing.
    fn unary(&mut self) -> PResult {
        let mut negations = 0;
        loop {
            if self.is_op("-") {
                negations += 1;
            } else if !self.is_op("+") {
                break;
            }
            self.p += 1;
        }
        let mut a = self.primary()?;
        for _ in 0..negations {
            a = self.tree(Node::Neg(Box::new(a.node)), a.height)?;
        }
        Ok(a)
    }

    fn primary(&mut self) -> PResult {
        let at = self.peek().at;
        let lit = match &self.peek().t {
            Tok::Num(n) => Value::Num(*n),
            Tok::Str(s) => Value::Str(s.clone()),
            Tok::Kw("true") => Value::Bool(true),
            Tok::Kw("false") => Value::Bool(false),
            Tok::Kw("null") => Value::Null,
            Tok::Var(_) => return self.variable(),
            Tok::Op("(") => return self.parenthesised(),
            Tok::Kw("case") => return self.case(at),
            Tok::Name(_) => return self.call(at),
            Tok::Eof => return Err(Fail::Syntax("the expression ends too early".into())),
            _ => return Err(Fail::Syntax(self.unexpected(at))),
        };
        self.p += 1;
        Ok(leaf(Node::Lit(lit)))
    }

    #[inline(never)]
    fn variable(&mut self) -> PResult {
        let Tok::Var(path) = self.peek().t.clone() else {
            unreachable!("primary dispatches only variables here")
        };
        self.p += 1;
        if path.len() == 1 && ROOM.contains(&path[0].as_str()) && !self.room {
            self.notes
                .push(format!("${} is only known in a switch condition", path[0]));
        }
        Ok(leaf(Node::Var(path)))
    }

    #[inline(never)]
    fn parenthesised(&mut self) -> PResult {
        self.p += 1;
        let e = self.nested()?;
        self.take(")")?;
        Ok(e)
    }

    /// `case when ... then ... [else ...] end`, at "case", which starts at `at`.
    #[inline(never)]
    fn case(&mut self, at: usize) -> PResult {
        self.p += 1;
        let mut branches = Vec::new();
        let mut tallest = 0;
        while self.is_kw("when") {
            self.p += 1;
            let cond = self.nested()?;
            self.take("then")?;
            let value = self.nested()?;
            tallest = tallest.max(cond.height).max(value.height);
            branches.push((cond.node, value.node));
        }
        if branches.is_empty() {
            return Err(Fail::Syntax(format!(
                "\"case\" needs at least one \"when\" at {}",
                at + 1
            )));
        }
        let mut otherwise = None;
        if self.is_kw("else") {
            self.p += 1;
            let o = self.nested()?;
            tallest = tallest.max(o.height);
            otherwise = Some(Box::new(o.node));
        }
        self.take("end")?;
        self.tree(Node::Case(branches, otherwise), tallest)
    }

    /// A function call, at its name, which starts at `at`.
    #[inline(never)]
    fn call(&mut self, at: usize) -> PResult {
        let Tok::Name(word) = self.peek().t.clone() else {
            unreachable!("primary dispatches only names here")
        };
        let name = word.to_ascii_lowercase();
        self.p += 1;
        let Some((lo, hi)) = function(&name) else {
            return Err(Fail::Syntax(format!(
                "unknown function \"{word}\" at {}",
                at + 1
            )));
        };
        self.take("(")?;
        let mut args = Vec::new();
        if !self.is_op(")") {
            args.push(self.nested()?);
            while self.is_op(",") {
                self.p += 1;
                args.push(self.nested()?);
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
        if name == "has" && !matches!(args[0].node, Node::Var(_)) {
            return Err(Fail::Syntax("has() takes a variable".into()));
        }
        let (args, tallest) = nodes(args);
        self.tree(Node::Call(name, args), tallest)
    }
}

fn parse(src: &str, room: bool, notes: &mut Vec<String>, budget: usize) -> PResult {
    let units: Vec<u16> = src.encode_utf16().collect();
    let toks = tokenize(&units)?;
    let mut p = Parser {
        src: &units,
        toks,
        p: 0,
        room,
        notes: Vec::new(),
        nesting: 0,
        budget,
        max_height: MAX_HEIGHT.min(budget.saturating_sub(EVAL_UNITS)),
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
    let budget = STACK_BUDGET.saturating_sub(STACK_IN_USE.get());
    let tree = if let Some(rest) = text.strip_prefix('=') {
        parse(rest, room, &mut notes, budget)
    } else if is_short_var(text) {
        parse(text, room, &mut notes, budget)
    } else {
        interpolation(text, room, &mut notes)
            .map(|node| Tree { node, height: 1 })
            .map_err(Fail::Syntax)
    };
    let tree = match tree {
        // Listing the variables walks the tree, as evaluating it does.
        Ok(t) if t.height + EVAL_UNITS <= budget => t,
        Ok(_) | Err(Fail::Stack) => {
            refuse_for_stack();
            return Err(CompileError::Fatal(STACK_MESSAGE.into()));
        }
        Err(Fail::Syntax(e)) => return Err(CompileError::Syntax(e)),
    };
    let mut all = Vec::new();
    collect_refs(&tree.node, &mut all);
    let mut seen = HashSet::new();
    let refs = all.into_iter().filter(|r| seen.insert(r.clone())).collect();
    Ok(Expr {
        source: text.to_string(),
        tree: tree.node,
        refs,
        notes,
        height: tree.height,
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

/// `a || b`. The left text is extended in place, not copied: a chain `a || b || c ...` is read
/// left to right, so copying it at every step would take time quadratic in its length. Kept out
/// of `bin`, whose frame every level of a chain stacks, so the text's locals do not grow it.
#[inline(never)]
fn concat(a: Value, b: &Value) -> Value {
    let mut s = match a {
        Value::Str(s) => s,
        a => text(&a),
    };
    let b_text;
    let tail = match b {
        Value::Str(t) => t,
        b => {
            b_text = text(b);
            &b_text
        }
    };
    if !build(tail.len()) {
        return Value::Null;
    }
    s.push_str(tail);
    Value::Str(s)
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
        (Value::Str(x), Value::Str(y)) => utf16_cmp(x, y),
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

// Every level of a tree is a call of `ev`; each form is a function of its own (never inlined), so
// the frame every level goes through holds only the dispatch.
impl Eval<'_> {
    fn ev(&mut self, node: &Node) -> Value {
        match node {
            Node::Lit(v) => v.clone(),
            Node::Var(path) => self.var(path),
            Node::Join(parts) => self.join(parts),
            Node::Neg(a) => self.neg(a),
            Node::Not(a) => self.not(a),
            Node::Logic(op, a, b) => self.logic(*op, a, b),
            Node::Bin(op, a, b) => self.bin(op, a, b),
            Node::Cmp(op, a, b) => self.cmp(op, a, b),
            Node::In(a, list) => self.within(a, list),
            Node::Case(branches, otherwise) => self.case(branches, otherwise.as_deref()),
            Node::Call(name, args) => self.call(name, args),
        }
    }

    #[inline(never)]
    fn var(&mut self, path: &[String]) -> Value {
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

    #[inline(never)]
    fn join(&mut self, parts: &[Node]) -> Value {
        let mut s = String::new();
        for p in parts {
            s += &text(&self.ev(p));
        }
        Value::Str(s)
    }

    #[inline(never)]
    fn neg(&mut self, a: &Node) -> Value {
        match self.ev(a) {
            x if is_num(&x) => Value::Num(-x.to_number()),
            _ => Value::Null,
        }
    }

    #[inline(never)]
    fn not(&mut self, a: &Node) -> Value {
        let a = self.ev(a);
        if a.is_nullish() {
            Value::Null
        } else {
            Value::Bool(!truthy(&a))
        }
    }

    #[inline(never)]
    fn logic(&mut self, op: LogicOp, a: &Node, b: &Node) -> Value {
        let a = truthy(&self.ev(a));
        Value::Bool(match op {
            LogicOp::And => a && truthy(&self.ev(b)),
            LogicOp::Or => a || truthy(&self.ev(b)),
        })
    }

    #[inline(never)]
    fn bin(&mut self, op: &str, a: &Node, b: &Node) -> Value {
        let a = self.ev(a);
        let b = self.ev(b);
        if op == "||" {
            concat(a, &b)
        } else {
            arith(op, &a, &b)
        }
    }

    #[inline(never)]
    fn cmp(&mut self, op: &str, a: &Node, b: &Node) -> Value {
        let a = self.ev(a);
        let b = self.ev(b);
        compare(op, &a, &b)
    }

    #[inline(never)]
    fn within(&mut self, a: &Node, list: &[Node]) -> Value {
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

    #[inline(never)]
    fn case(&mut self, branches: &[(Node, Node)], otherwise: Option<&Node>) -> Value {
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

    #[inline(never)]
    fn call(&mut self, name: &str, args: &[Node]) -> Value {
        if name == "has" {
            let Node::Var(path) = &args[0] else {
                return Value::Bool(false);
            };
            let (found, value) = self.scope.lookup(path);
            return Value::Bool(found && !value.is_nullish());
        }
        let mut v = Vec::with_capacity(args.len());
        for a in args {
            v.push(self.ev(a));
        }
        self.apply(name, v, args)
    }

    /// A function's value from its evaluated arguments `v` (`args` are their trees).
    #[inline(never)]
    fn apply(&self, name: &str, v: Vec<Value>, args: &[Node]) -> Value {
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
}

struct Held(usize);

impl Drop for Held {
    fn drop(&mut self) {
        STACK_IN_USE.set(self.0);
    }
}

/// Takes `units` of STACK_BUDGET until the returned guard drops, or None (a refusal for the stack)
/// when the evaluations around leave no room for them.
fn charge(units: usize) -> Option<Held> {
    let base = STACK_IN_USE.get();
    if base.saturating_add(units) > STACK_BUDGET {
        refuse_for_stack();
        return None;
    }
    STACK_IN_USE.set(base + units);
    Some(Held(base))
}

/// Runs `f`, which evaluates or places `levels` levels of nested lists and tables in a variable's
/// value, charging NESTED_UNITS a level while it runs; None (a refusal for the stack) when the
/// expressions being evaluated leave no room for them.
pub fn nested_levels<R>(levels: usize, f: impl FnOnce() -> R) -> Option<R> {
    let _held = charge(levels.saturating_mul(NESTED_UNITS))?;
    Some(f())
}

/// An expression's value against a scope, and the names the scope did not know. A caller keeps the
/// parameter's default when a name is unknown or the value is null.
pub fn evaluate(expr: &Expr, scope: &dyn Lookup) -> (Value, Vec<String>) {
    // Evaluated inside a chain of variables too deep for the stack: null, the default.
    let Some(_held) = charge(expr.height + EVAL_UNITS) else {
        return (Value::Null, Vec::new());
    };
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
