//! The data engine: skin programs written as data instead of code.
//!
//! A data form is a TOML file next to the program's JavaScript file (`mugshot.toml` next to
//! `mugshot.js`). Its `kind` says which of three programs it is:
//!
//! - `frame`: a sprite's frame, `{ frame }`. A table of frames keyed by the value of an input
//!   field (`key`), a frame for any other value (`other`), and an idle frame picked by hash from
//!   the clock while the key is unset. Frames are templates: `{path}` is an input field as
//!   JavaScript prints it, `{pick}` the idle pick.
//! - `select`: a grid's selected child, `{ selected, state: { cell, id, movedAt } }`. The child of
//!   the id a recent reaction maps to (`[react]`), else one picked by hash from the clock
//!   (`[idle]`); the state keeps when the selection last moved.
//! - `conversations`: a chat's conversation library, `{ cast, conversations }`. The cast comes from
//!   the `family` fact without the running model; each conversation plays under its key while its
//!   `when` holds. Conditions and computed texts are written in the skin expression language
//!   (`crate::skin::expr`).
//!
//! Every value the engine computes follows JavaScript's rules (string conversion, strict equality,
//! truthiness, 32-bit integer arithmetic), so a data form gives the same output as its JavaScript
//! for the inputs the platform passes.

use super::{Entry, Outcome, SkinScript};
use crate::js::{Obj, UNDEFINED, Value, imul, num_to_string, to_int32};
use crate::skin::expr::{self, Expr, Lookup};
use crate::skin::toml_doc::parse_toml;

/// A program read from its data form.
#[derive(Clone, Debug)]
pub struct DataScript {
    program: Program,
}

#[derive(Clone, Debug)]
enum Program {
    Frame(FrameProgram),
    Select(SelectProgram),
    Conversations(Library),
}

impl DataScript {
    /// Reads a data form's text.
    pub fn parse(text: &str) -> Result<DataScript, String> {
        let doc = parse_toml(text)?;
        let o = doc.as_obj().ok_or("the data form is not a table")?;
        let program = match o.at("kind") {
            Value::Str(k) if k == "frame" => Program::Frame(FrameProgram::read(o)?),
            Value::Str(k) if k == "select" => Program::Select(SelectProgram::read(o)?),
            Value::Str(k) if k == "conversations" => Program::Conversations(Library::read(o)?),
            Value::Str(k) => {
                return Err(format!(
                    "kind \"{k}\" is not a data program (frame, select, conversations)"
                ));
            }
            _ => return Err("kind is missing (frame, select or conversations)".into()),
        };
        Ok(DataScript { program })
    }

    /// The program's kind, as its data form names it.
    pub fn kind(&self) -> &'static str {
        match self.program {
            Program::Frame(_) => "frame",
            Program::Select(_) => "select",
            Program::Conversations(_) => "conversations",
        }
    }

    /// The function the program defines.
    fn entry(&self) -> Entry {
        match self.program {
            Program::Frame(_) | Program::Select(_) => Entry::Render,
            Program::Conversations(_) => Entry::Conversations,
        }
    }
}

impl SkinScript for DataScript {
    fn defines(&self, entry: Entry) -> bool {
        entry == self.entry()
    }

    /// A frame or select program does a fixed amount of work per call. A conversation library's
    /// work is bounded by the limits on its data form (its size, [`MAX_CONVERSATIONS`],
    /// [`MAX_LINES`], [`MAX_LETS`]) and on the texts it computes ([`MAX_TEXT`]). It asks
    /// `expired` after every expression and stops after the one during which the call ran past
    /// its budget, failing the call; the script host, whose clock `expired` reads, reports such a
    /// call as a timeout. On a clock that does not move the call never stops early.
    fn call(
        &self,
        entry: Entry,
        input: &Value,
        expired: &mut dyn FnMut() -> bool,
    ) -> Result<Outcome, String> {
        if entry != self.entry() {
            return Err(format!(
                "{}() is not defined: the data form is a {} program",
                entry.name(),
                self.kind()
            ));
        }
        let output = match &self.program {
            Program::Frame(p) => p.run(input),
            Program::Select(p) => p.run(input),
            Program::Conversations(p) => p.run(input, expired)?,
        };
        Ok(Outcome::of(output))
    }
}

// --- Shared primitives ---------------------------------------------------------------------------

/// The 32-bit mix both JavaScript scripts pick with: `Math.imul` by 0x9e3779b1, `x ^ x >>> 15`,
/// `Math.imul` by 0x85ebca77, `x ^ x >>> 13`, every step `>>> 0`. `bucket` goes through
/// `ToInt32` as `Math.imul` takes it.
pub fn hash(bucket: f64) -> u32 {
    let mut x = imul(to_int32(bucket), 0x9e37_79b1_u32 as i32) as u32;
    x ^= x >> 15;
    x = imul(x as i32, 0x85eb_ca77_u32 as i32) as u32;
    x ^ (x >> 13)
}

/// `hash(Math.floor(now / every)) % n`: the pick of the `every`-second bucket `now` falls in.
fn pick(now: f64, every: f64, n: u32) -> u32 {
    hash((now / every).floor()) % n
}

/// The field a dotted path names, read as JavaScript reads `a.b.c` from JSON: undefined past
/// anything that is not an object.
fn at_path<'a>(v: &'a Value, path: &[String]) -> &'a Value {
    path.iter().fold(v, |v, k| v.get(k))
}

/// The key `table[v]` looks up for a primitive `v` (`String(v)`), or None for an array or object,
/// which no data table is keyed by.
fn table_key(v: &Value) -> Option<String> {
    match v {
        Value::Arr(_) | Value::Obj(_) => None,
        v => Some(v.to_js_string()),
    }
}

/// A dotted path into the input: `reaction.flash`.
fn read_path(v: &Value, what: &str) -> Result<Vec<String>, String> {
    let s = v
        .as_str()
        .ok_or_else(|| format!("{what} must be a field path"))?;
    let path: Vec<String> = s.split('.').map(String::from).collect();
    if path.iter().any(|p| !is_name(p, true)) {
        return Err(format!("{what} \"{s}\" is not a field path"));
    }
    Ok(path)
}

/// `[A-Za-z_][A-Za-z0-9_]*`; a later segment of a path may start with a digit.
fn is_name(s: &str, first: bool) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || (!first && c.is_ascii_digit()) => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn positive(v: &Value, what: &str) -> Result<f64, String> {
    match v {
        Value::Num(n) if n.is_finite() && *n > 0.0 => Ok(*n),
        _ => Err(format!("{what} must be a number above 0")),
    }
}

/// Fails on a key of `o` that is not in `known`, so a misspelt key is not silently ignored.
fn known_keys(o: &Obj, known: &[&str], table: &str) -> Result<(), String> {
    match o.keys().into_iter().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("{table}: unknown key \"{k}\"")),
        None => Ok(()),
    }
}

fn table<'a>(o: &'a Obj, key: &str) -> Result<&'a Obj, String> {
    o.at(key)
        .as_obj()
        .ok_or_else(|| format!("[{key}] is missing or not a table"))
}

/// Text with `{path}` placeholders, each filled with an input field as JavaScript prints it
/// (`String(v)`: undefined as "undefined", null as "null"), and `{pick}`, the idle pick.
#[derive(Clone, Debug)]
struct Template(Vec<Piece>);

#[derive(Clone, Debug)]
enum Piece {
    Text(String),
    Field(Vec<String>),
    Pick,
}

impl Template {
    /// Reads a template; a brace that does not open a placeholder is text.
    fn read(v: &Value, what: &str) -> Result<Template, String> {
        let s = v.as_str().ok_or_else(|| format!("{what} must be text"))?;
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut rest = s;
        while let Some(open) = rest.find('{') {
            text.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            // A name holds no brace, so its end is looked for only up to the next brace: the
            // read stays linear in a run of braces that close nothing.
            let name = after
                .find(['{', '}'])
                .filter(|&i| after.as_bytes()[i] == b'}')
                .map(|close| &after[..close]);
            match name {
                Some(name)
                    if !name.is_empty()
                        && name.split('.').enumerate().all(|(i, p)| is_name(p, i == 0)) =>
                {
                    if !text.is_empty() {
                        pieces.push(Piece::Text(std::mem::take(&mut text)));
                    }
                    pieces.push(if name == "pick" {
                        Piece::Pick
                    } else {
                        Piece::Field(name.split('.').map(String::from).collect())
                    });
                    rest = &after[name.len() + 1..];
                }
                _ => {
                    text.push('{');
                    rest = after;
                }
            }
        }
        text.push_str(rest);
        if !text.is_empty() {
            pieces.push(Piece::Text(text));
        }
        Ok(Template(pieces))
    }

    fn has_pick(&self) -> bool {
        self.0.iter().any(|p| matches!(p, Piece::Pick))
    }

    fn fill(&self, input: &Value, pick: Option<u32>) -> String {
        let mut out = String::new();
        for p in &self.0 {
            match p {
                Piece::Text(t) => out.push_str(t),
                Piece::Field(path) => out.push_str(&at_path(input, path).to_js_string()),
                Piece::Pick => out.push_str(
                    &pick.map_or_else(|| "undefined".into(), |n| num_to_string(n as f64)),
                ),
            }
        }
        out
    }
}

// --- frame ----------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct FrameProgram {
    key: Vec<String>,
    frames: Vec<(String, Template)>,
    other: Template,
    every: f64,
    choices: u32,
    idle: Template,
}

impl FrameProgram {
    fn read(o: &Obj) -> Result<FrameProgram, String> {
        known_keys(
            o,
            &["kind", "key", "other", "frames", "idle"],
            "the frame program",
        )?;
        let mut frames = Vec::new();
        for (k, v) in table(o, "frames")?.entries() {
            let t = Template::read(v, &format!("frames.{k}"))?;
            if t.has_pick() {
                return Err(format!(
                    "frames.{k}: {{pick}} is only known in the idle frame"
                ));
            }
            frames.push((k.clone(), t));
        }
        let other = Template::read(o.at("other"), "other")?;
        if other.has_pick() {
            return Err("other: {pick} is only known in the idle frame".into());
        }
        let idle = table(o, "idle")?;
        known_keys(idle, &["every", "choices", "frame"], "[idle]")?;
        let choices = match idle.at("choices") {
            Value::Num(n) if n.fract() == 0.0 && *n >= 1.0 && *n <= u32::MAX as f64 => *n as u32,
            _ => return Err("idle.choices must be a whole number above 0".into()),
        };
        Ok(FrameProgram {
            key: read_path(o.at("key"), "key")?,
            frames,
            other,
            every: positive(idle.at("every"), "idle.every")?,
            choices,
            idle: Template::read(idle.at("frame"), "idle.frame")?,
        })
    }

    fn frame(&self, k: &str) -> Option<&Template> {
        self.frames
            .iter()
            .find(|(name, _)| name == k)
            .map(|(_, t)| t)
    }

    fn run(&self, input: &Value) -> Value {
        let key = at_path(input, &self.key);
        let frame = if key.truthy() {
            let t = table_key(key)
                .and_then(|k| self.frame(&k))
                .unwrap_or(&self.other);
            t.fill(input, None)
        } else {
            match input.get("now") {
                Value::Num(now) => self
                    .idle
                    .fill(input, Some(pick(*now, self.every, self.choices))),
                _ => self.other.fill(input, None),
            }
        };
        crate::obj! { "frame" => frame }
    }
}

// --- select ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SelectProgram {
    key: Vec<String>,
    age: Vec<String>,
    hold: f64,
    ids: Vec<(String, Value)>,
    every: f64,
}

impl SelectProgram {
    fn read(o: &Obj) -> Result<SelectProgram, String> {
        known_keys(o, &["kind", "react", "idle"], "the select program")?;
        let react = table(o, "react")?;
        known_keys(react, &["key", "age", "hold", "ids"], "[react]")?;
        let ids = table(react, "ids").map_err(|_| "[react.ids] is missing or not a table")?;
        let mut pairs = Vec::new();
        for (k, v) in ids.entries() {
            if v.as_str().is_none() {
                return Err(format!("react.ids.{k} must be a child's id"));
            }
            pairs.push((k.clone(), v.clone()));
        }
        let idle = table(o, "idle")?;
        known_keys(idle, &["every"], "[idle]")?;
        Ok(SelectProgram {
            key: read_path(react.at("key"), "react.key")?,
            age: read_path(react.at("age"), "react.age")?,
            hold: positive(react.at("hold"), "react.hold")?,
            ids: pairs,
            every: positive(idle.at("every"), "idle.every")?,
        })
    }

    /// The child a recent reaction selects, or None.
    fn reacting(&self, input: &Value, children: &[Value]) -> Option<usize> {
        let expr = at_path(input, &self.key);
        if !expr.truthy() || !matches!(at_path(input, &self.age), Value::Num(a) if *a < self.hold) {
            return None;
        }
        let k = table_key(expr)?;
        let (_, id) = self.ids.iter().find(|(name, _)| *name == k)?;
        children.iter().position(|c| c.get("id").strict_eq(id))
    }

    fn run(&self, input: &Value) -> Value {
        let children: &[Value] = match input.get("children") {
            Value::Arr(a) => a,
            _ => &[],
        };
        if children.is_empty() {
            return Value::Obj(Obj::new());
        }
        let now = input.get("now").as_num().unwrap_or(0.0);
        let selected = self
            .reacting(input, children)
            .unwrap_or_else(|| pick(now, self.every, children.len() as u32) as usize);
        let id = children[selected].get("id");
        let last = input.get("state");
        let moved_at = match last.get("movedAt") {
            Value::Num(t) if last.get("id").strict_eq(id) => *t,
            _ => now,
        };
        let mut state = Obj::new();
        state.set("cell", Value::Num(selected as f64));
        if !id.is_undefined() {
            state.set("id", id.clone());
        }
        state.set("movedAt", Value::Num(moved_at));
        crate::obj! { "selected" => Value::Num(selected as f64), "state" => Value::Obj(state) }
    }
}

// --- conversations --------------------------------------------------------------------------------

/// The most conversations a library holds. Minecraft's has 30.
pub const MAX_CONVERSATIONS: usize = 500;
/// The most lines a library holds, all conversations together, a conditional line and the line it
/// guards counting as two. Minecraft's has 78.
pub const MAX_LINES: usize = 2_000;
/// The most `[let]` values a library holds. Each expression's lookup scans them, so with the line
/// limit they bound a call's work. Minecraft's has 1.
pub const MAX_LETS: usize = 64;
/// The longest text, in bytes, a library's `[let]` value or line may build. A `[let]` value can
/// join the one before it to itself, so without this limit 64 values could double a text 63 times.
/// A text the expression only passes on, one of the facts or values it reads as it is, is not held
/// to it, nor is a condition's value, which is only tested: some facts are Claude Code's own
/// identifiers, unclipped, and the JavaScript library says them however long. Minecraft's longest
/// line is under 100 bytes.
pub const MAX_TEXT: usize = 1024;

#[derive(Clone, Debug)]
struct Library {
    roles: Vec<String>,
    fallback: Vec<String>,
    lets: Vec<(String, Expr)>,
    conversations: Vec<Conversation>,
}

#[derive(Clone, Debug)]
struct Conversation {
    key: String,
    when: Cond,
    lines: Vec<Line>,
}

/// A condition: a fixed truth, or an expression.
#[derive(Clone, Debug)]
enum Cond {
    Fixed(bool),
    Expr(Expr),
}

#[derive(Clone, Debug)]
enum Line {
    /// A line as written.
    Fixed(Value),
    /// A plain line computed by an expression; left out when it gives null.
    Plain(Expr),
    /// A message whose text an expression computes: `[role, text]`.
    Message(Value, Expr),
    /// A line said only while its condition holds.
    When(Cond, Box<Line>),
}

/// An expression of the skin language; the leading "=" a parameter needs is optional.
fn compile(text: &str, what: &str) -> Result<Expr, String> {
    let body = text.strip_prefix('=').unwrap_or(text);
    expr::compile(&format!("={body}"), false).map_err(|e| match e {
        expr::CompileError::Syntax(m) | expr::CompileError::Fatal(m) => format!("{what}: {m}"),
    })
}

fn strings(v: &Value, what: &str) -> Result<Vec<String>, String> {
    v.as_arr()
        .and_then(|a| a.iter().map(|x| x.as_str().map(String::from)).collect())
        .ok_or_else(|| format!("{what} must be a list of text"))
}

impl Cond {
    fn read(v: &Value, what: &str) -> Result<Cond, String> {
        match v {
            Value::Undefined => Ok(Cond::Fixed(true)),
            Value::Bool(b) => Ok(Cond::Fixed(*b)),
            Value::Str(s) => compile(s, what).map(Cond::Expr),
            _ => Err(format!("{what} must be an expression, true or false")),
        }
    }

    fn holds(&self, scope: &Facts, guard: &mut Guard) -> Result<bool, String> {
        match self {
            Cond::Fixed(b) => Ok(*b),
            Cond::Expr(e) => guard.holds(e, scope),
        }
    }
}

impl Line {
    /// Reads a line; `left` is how many more lines the library may hold (a conditional line and
    /// the line it guards count as two), so a nest of conditions is bounded too.
    fn read(v: &Value, what: &str, left: &mut usize) -> Result<Line, String> {
        *left = left
            .checked_sub(1)
            .ok_or_else(|| format!("{what}: the library holds more than {MAX_LINES} lines"))?;
        match v {
            Value::Str(s) if s.starts_with('=') => compile(s, what).map(Line::Plain),
            Value::Str(_) => Ok(Line::Fixed(v.clone())),
            Value::Arr(a) => match a.as_slice() {
                [role @ Value::Str(_), Value::Str(text)] if text.starts_with('=') => {
                    Ok(Line::Message(role.clone(), compile(text, what)?))
                }
                _ => Ok(Line::Fixed(v.clone())),
            },
            Value::Obj(o) => {
                known_keys(o, &["when", "line"], what)?;
                if o.at("when").is_undefined() || o.at("line").is_undefined() {
                    return Err(format!(
                        "{what}: a conditional line needs `when` and `line`"
                    ));
                }
                Ok(Line::When(
                    Cond::read(o.at("when"), what)?,
                    Box::new(Line::read(o.at("line"), what, left)?),
                ))
            }
            _ => Err(format!("{what} is not a line")),
        }
    }

    /// The line to say, or None when it is left out; `what` names the conversation.
    fn say(&self, scope: &Facts, guard: &mut Guard, what: &str) -> Result<Option<Value>, String> {
        Ok(match self {
            Line::Fixed(v) => Some(v.clone()),
            Line::Plain(e) => Some(guard.value(e, scope, what)?).filter(|v| !v.is_nullish()),
            Line::Message(role, e) => {
                Some(Value::Arr(vec![role.clone(), guard.value(e, scope, what)?]))
            }
            Line::When(c, line) => {
                if c.holds(scope, guard)? {
                    line.say(scope, guard, what)?
                } else {
                    None
                }
            }
        })
    }
}

/// Watches a library call's work: no `[let]` value or line may build a text longer than
/// [`MAX_TEXT`], and the call stops after the expression during which it ran past its budget, as
/// `expired` (a probe of the script host's clock) tells. Together with the limits on a library's
/// size and counts this bounds a call.
struct Guard<'a> {
    expired: &'a mut dyn FnMut() -> bool,
}

impl Guard<'_> {
    /// A `[let]` value or a line: a text over [`MAX_TEXT`] fails the call, unless the expression
    /// only passes it on (see [`passes_on`]).
    fn value(&mut self, e: &Expr, scope: &Facts, what: &str) -> Result<Value, String> {
        let v = self.eval(e, scope)?;
        if let Value::Str(s) = &v
            && s.len() > MAX_TEXT
            && !passes_on(e, scope, s)
        {
            return Err(format!(
                "{what}: a text of {} bytes, over the limit of {MAX_TEXT}",
                s.len()
            ));
        }
        Ok(v)
    }

    /// A condition: only its truth is used, so its value is not held to [`MAX_TEXT`].
    fn holds(&mut self, e: &Expr, scope: &Facts) -> Result<bool, String> {
        Ok(expr::truthy(&self.eval(e, scope)?))
    }

    fn eval(&mut self, e: &Expr, scope: &Facts) -> Result<Value, String> {
        let v = {
            let _meter = expr::meter_values();
            let v = expr::evaluate(e, scope).0;
            if expr::values_too_large() {
                return Err(format!(
                    "an expression builds more than {} MiB",
                    expr::MAX_BUILT_VALUE_BYTES >> 20
                ));
            }
            v
        };
        if (self.expired)() {
            return Err("ran past its budget".into());
        }
        Ok(v)
    }
}

/// Is `text`, the value of `e`, one of the facts or values `e` reads, as it is? Such a text was
/// passed on, not built: it is no longer than a fact, or than a value already held to the limit.
fn passes_on(e: &Expr, scope: &Facts, text: &str) -> bool {
    e.refs.iter().any(|name| {
        let path: Vec<String> = name.split('.').map(String::from).collect();
        matches!(scope.at(&path), Value::Str(s) if s == text)
    })
}

/// What a library's expressions read: its own values first, then the facts. Every name is known
/// (an absent fact reads as null), so `has($fact)` is false for an unknown fact.
struct Facts<'a> {
    facts: &'a Value,
    lets: Vec<(String, Value)>,
}

impl Facts<'_> {
    /// What `path` names, read in place.
    fn at(&self, path: &[String]) -> &Value {
        let Some((first, rest)) = path.split_first() else {
            return &UNDEFINED;
        };
        let base = match self.lets.iter().find(|(n, _)| n == first) {
            Some((_, v)) => v,
            None => self.facts.get(first),
        };
        at_path(base, rest)
    }
}

impl Lookup for Facts<'_> {
    fn lookup(&self, path: &[String]) -> (bool, Value) {
        (true, crate::skin::vars::charged_copy(self.at(path)))
    }

    fn type_of(&self, _path: &[String]) -> Option<&'static str> {
        None
    }
}

impl Library {
    fn read(o: &Obj) -> Result<Library, String> {
        known_keys(
            o,
            &["kind", "cast", "let", "conversation"],
            "the conversations program",
        )?;
        let cast = table(o, "cast")?;
        known_keys(cast, &["roles", "fallback"], "[cast]")?;
        let mut lets = Vec::new();
        match o.at("let") {
            Value::Undefined => {}
            Value::Obj(l) => {
                let n = l.entries().len();
                if n > MAX_LETS {
                    return Err(format!(
                        "[let] holds {n} values, over the limit of {MAX_LETS}"
                    ));
                }
                for (name, v) in l.entries() {
                    let text = v
                        .as_str()
                        .ok_or_else(|| format!("let.{name} must be an expression"))?;
                    lets.push((name.clone(), compile(text, &format!("let.{name}"))?));
                }
            }
            _ => return Err("[let] must be a table".into()),
        }
        let mut conversations = Vec::new();
        let list = match o.at("conversation") {
            Value::Undefined => &[][..],
            Value::Arr(a) => a.as_slice(),
            _ => return Err("[[conversation]] must be a list of tables".into()),
        };
        if list.len() > MAX_CONVERSATIONS {
            return Err(format!(
                "the library holds {} conversations, over the limit of {MAX_CONVERSATIONS}",
                list.len()
            ));
        }
        let mut left = MAX_LINES;
        for (i, c) in list.iter().enumerate() {
            let c = c
                .as_obj()
                .ok_or_else(|| format!("conversation {} is not a table", i + 1))?;
            let key = c
                .at("key")
                .as_str()
                .ok_or_else(|| format!("conversation {} has no key", i + 1))?
                .to_string();
            known_keys(c, &["key", "when", "lines"], &format!("conversation {key}"))?;
            let lines = c
                .at("lines")
                .as_arr()
                .ok_or_else(|| format!("conversation {key}: lines must be a list"))?
                .iter()
                .enumerate()
                .map(|(j, l)| {
                    Line::read(l, &format!("conversation {key}, line {}", j + 1), &mut left)
                })
                .collect::<Result<_, _>>()?;
            conversations.push(Conversation {
                when: Cond::read(c.at("when"), &format!("conversation {key}: when"))?,
                key,
                lines,
            });
        }
        Ok(Library {
            roles: strings(cast.at("roles"), "cast.roles")?,
            fallback: strings(cast.at("fallback"), "cast.fallback")?,
            lets,
            conversations,
        })
    }

    /// The cast: the family's names (non-empty text), else the fallback, without the running
    /// model, given to the roles in order. A role left without a name is left out.
    fn cast(&self, facts: &Value) -> Value {
        let family: Vec<&str> = match facts.get("family") {
            Value::Arr(a) => a
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        let family = if family.is_empty() {
            self.fallback.iter().map(String::as_str).collect()
        } else {
            family
        };
        let model = facts.get("model");
        let mut others = family
            .into_iter()
            .filter(|m| !Value::str(*m).strict_eq(model));
        let mut cast = Obj::new();
        for role in &self.roles {
            match others.next() {
                Some(name) => cast.set(role.clone(), Value::str(name)),
                None => break,
            }
        }
        Value::Obj(cast)
    }

    fn run(&self, facts: &Value, expired: &mut dyn FnMut() -> bool) -> Result<Value, String> {
        let mut guard = Guard { expired };
        let mut scope = Facts {
            facts,
            lets: Vec::new(),
        };
        for (name, e) in &self.lets {
            let v = guard.value(e, &scope, &format!("let.{name}"))?;
            scope.lets.push((name.clone(), v));
        }
        let mut said = Obj::new();
        for c in &self.conversations {
            let what = format!("conversation {}", c.key);
            if c.when.holds(&scope, &mut guard)? {
                let mut lines = Vec::new();
                for l in &c.lines {
                    lines.extend(l.say(&scope, &mut guard, &what)?);
                }
                said.set(c.key.clone(), Value::Arr(lines));
            }
        }
        Ok(crate::obj! { "cast" => self.cast(facts), "conversations" => Value::Obj(said) })
    }
}
