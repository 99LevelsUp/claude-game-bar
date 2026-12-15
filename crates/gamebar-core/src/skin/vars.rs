//! The variable dictionary of a render.
//!
//! One dictionary of names and values, filled in this order, each layer overriding the one before:
//!   1. the game's [vars] (game.toml);
//!   2. the skin entry's [vars] ([skin.<name>] in the game's skin file);
//!   3. the before script's output (reserved: no 3.0.0 skin has a before script);
//!   4. `vars` on a node, for that node's subtree only (`Scope::child`).
//!
//! A variable's value may itself be an expression ("= 100 - $context.hp") or a list of them
//! (["$good", "$warn", "$bad"]); it is evaluated when read, against the scope that reads it, so a
//! node that overrides $accent changes every variable built from $accent inside its subtree.
//! Inside its own definition a name means the value of the layers beneath it, so a node can write
//! accent = "= mix($accent, '#000000', 0.5)".
//!
//! The metric values sit in the same dictionary under their catalogue ids. A path $a.b.c resolves
//! to the longest catalogue id that prefixes it, and the remaining segments read fields of that
//! value: $save.leanctx is one metric and $save.leanctx.share another, $item.time a field. Metric
//! ids are resolved before variables, so a variable can never hide a metric; a variable named like
//! the first part of a catalogue id (`context`) is still reported, because $context.hp would then
//! not read it.
//!
//! Built-in names: $now (seconds) and $tick, and $width and $rows in switch conditions only
//! (`Scope::with_room`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::expr::{
    CompileError, Lookup, build, compile, evaluate, is_computed, nested_levels, refuse_for_stack,
    stack_in_use,
};
use super::load::VALUE_BYTES;
use crate::js::{Obj, UNDEFINED, Value};
use crate::metrics::catalogue::{CATALOGUE, metric};

const RESERVED: [&str; 5] = ["now", "tick", "width", "rows", "item"];

/// `^[A-Za-z_][A-Za-z0-9_]*$`
fn is_name(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

/// Reads `segs` as fields of `value`: an object's own property, a list's index.
fn read_fields(value: &Value, segs: &[String]) -> Value {
    let mut v = value;
    for (n, s) in segs.iter().enumerate() {
        if v.is_nullish() {
            return Value::Null;
        }
        v = match v {
            Value::Arr(a) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s
                .parse::<usize>()
                .ok()
                .and_then(|i| a.get(i))
                .unwrap_or(&UNDEFINED),
            // An array's own `length`: a number, which has no fields to read further.
            Value::Arr(a) if s == "length" => {
                return if n + 1 == segs.len() {
                    Value::Num(a.len() as f64)
                } else {
                    Value::Null
                };
            }
            Value::Obj(o) if o.has(s) => o.at(s),
            _ => return Value::Null,
        };
    }
    if v.is_undefined() {
        Value::Null
    } else {
        charged_copy(v)
    }
}

/// A copy of `v`, charged to what the expressions under the meter build (null once they have
/// built too much).
pub(crate) fn charged_copy(v: &Value) -> Value {
    copy_charged(v, shape(v).1)
}

/// One problem of a [vars] table: the variable's name (None when the table itself is wrong) and
/// the message.
#[derive(Clone, Debug, PartialEq)]
pub struct VarProblem {
    pub name: Option<String>,
    pub message: String,
}

/// The problems of one [vars] table, for the loader to report. `place` names the table in
/// messages ("the game", "skin doom", "element usage"). Err when a value's expression is too deep
/// to parse at all (the JavaScript threw past its own errors).
pub fn check_vars(table: &Value, place: &str) -> Result<Vec<VarProblem>, String> {
    let mut problems = Vec::new();
    if table.is_nullish() {
        return Ok(problems);
    }
    let Value::Obj(t) = table else {
        return Ok(vec![VarProblem {
            name: None,
            message: format!("the vars of {place} must be a table"),
        }]);
    };
    fn check_value(
        name: &str,
        v: &Value,
        place: &str,
        problems: &mut Vec<VarProblem>,
    ) -> Result<(), String> {
        if let Value::Arr(a) = v {
            for x in a {
                check_value(name, x, place, problems)?;
            }
            return Ok(());
        }
        let Value::Str(s) = v else { return Ok(()) };
        if !is_computed(v) {
            return Ok(());
        }
        match compile(s, false) {
            Err(CompileError::Syntax(e)) => problems.push(VarProblem {
                name: Some(name.into()),
                message: format!("variable \"{name}\" of {place} does not parse: {e}"),
            }),
            Err(CompileError::Fatal(e)) => return Err(e),
            Ok(c) => {
                for n in &c.notes {
                    problems.push(VarProblem {
                        name: Some(name.into()),
                        message: format!("variable \"{name}\" of {place}: {n}"),
                    });
                }
            }
        }
        Ok(())
    }
    for (name, v) in t.entries() {
        if !is_name(name) {
            problems.push(VarProblem {
                name: Some(name.clone()),
                message: format!("\"{name}\" in the vars of {place} is not a variable name"),
            });
            continue;
        }
        if RESERVED.contains(&name.as_str()) {
            problems.push(VarProblem {
                name: Some(name.clone()),
                message: format!("\"{name}\" in the vars of {place} is a built-in name"),
            });
            continue;
        }
        let group = CATALOGUE
            .iter()
            .any(|m| m.key.split('.').next() == Some(name.as_str()));
        if group || metric(name).is_some() {
            problems.push(VarProblem {
                name: Some(name.clone()),
                message: format!(
                    "\"{name}\" in the vars of {place} is a metric's name; give the variable a name of its own"
                ),
            });
            continue;
        }
        check_value(name, v, place, &mut problems)?;
    }
    Ok(problems)
}

/// A scope: what expressions read during one render.
#[derive(Debug)]
pub struct Scope {
    /// The [vars] tables of the layers, outermost first (game, skin entry, script output, then
    /// nodes); None for a layer without one.
    layers: Vec<Option<Rc<Obj>>>,
    /// The session's metric values by catalogue id.
    values: Rc<Obj>,
    now: f64,
    tick: f64,
    /// The room of a switch condition (width, rows), else None.
    room: Option<(Value, Value)>,
    /// The variables evaluated so far.
    cache: RefCell<HashMap<String, Kept>>,
    /// The variables whose evaluation the stack limit cut short, by the stack in use when they
    /// were read: read again from the same depth before the cache takes another value, they would
    /// be cut short the same way.
    refused: RefCell<HashMap<(String, usize), Kept>>,
    resolving: RefCell<HashSet<String>>,
}

fn layer(table: Option<&Obj>) -> Option<Rc<Obj>> {
    table.map(|t| Rc::new(t.clone()))
}

impl Scope {
    /// The scope of one render. `game`, `skin` and `script` are the [vars] tables of the layers
    /// above (each may be missing); `values` the metric values.
    pub fn new(
        game: Option<&Obj>,
        skin: Option<&Obj>,
        script: Option<&Obj>,
        values: &Obj,
        now: f64,
        tick: f64,
    ) -> Rc<Scope> {
        Rc::new(Scope {
            layers: vec![layer(game), layer(skin), layer(script)],
            values: Rc::new(values.clone()),
            now,
            tick,
            room: None,
            cache: RefCell::new(HashMap::new()),
            refused: RefCell::new(HashMap::new()),
            resolving: RefCell::new(HashSet::new()),
        })
    }

    fn with(&self, layers: Vec<Option<Rc<Obj>>>, room: Option<(Value, Value)>) -> Scope {
        Scope {
            layers,
            values: self.values.clone(),
            now: self.now,
            tick: self.tick,
            room,
            cache: RefCell::new(HashMap::new()),
            refused: RefCell::new(HashMap::new()),
            resolving: RefCell::new(HashSet::new()),
        }
    }

    /// A scope for a node's subtree, with the node's own vars on top.
    pub fn child(self: &Rc<Self>, vars: Option<&Obj>) -> Rc<Scope> {
        match vars {
            Some(v) if !v.is_empty() => {
                let mut layers = self.layers.clone();
                layers.push(Some(Rc::new(v.clone())));
                Rc::new(self.with(layers, self.room.clone()))
            }
            _ => self.clone(),
        }
    }

    /// A scope for a switch condition, where $width and $rows are the room the switch was given
    /// (null for a side nothing bounds).
    pub fn with_room(&self, width: Option<f64>, rows: Option<f64>) -> Scope {
        let v = |x: Option<f64>| x.map(Value::Num).unwrap_or(Value::Null);
        self.with(self.layers.clone(), Some((v(width), v(rows))))
    }

    /// The metric id a path starts with: the longest catalogue id (or reported value key) that is
    /// a prefix of it, by whole segments. Returns the number of segments it takes, or 0.
    fn metric_prefix(&self, path: &[String]) -> usize {
        for k in (1..=path.len()).rev() {
            let id = path[..k].join(".");
            if metric(&id).is_some() || self.values.has(&id) {
                return k;
            }
        }
        0
    }

    /// Resolves a path; `below` limits the search for a name being defined to the layers beneath
    /// its own.
    fn lookup_below(&self, path: &[String], below: Option<(&str, usize)>) -> (bool, Value) {
        let head = path[0].as_str();
        if path.len() == 1 {
            match head {
                "now" => return (true, Value::Num(self.now)),
                "tick" => return (true, Value::Num(self.tick)),
                "width" | "rows" => {
                    if let Some((w, r)) = &self.room {
                        return (
                            true,
                            if head == "width" {
                                w.clone()
                            } else {
                                r.clone()
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        let k = self.metric_prefix(path);
        if k > 0 {
            let id = path[..k].join(".");
            let v = self.values.get(&id).unwrap_or(&Value::Null);
            return (true, read_fields(v, &path[k..]));
        }
        // Variables, innermost layer first.
        let top: i64 = match below {
            Some((name, layer)) if name == head => layer as i64 - 1,
            _ => self.layers.len() as i64 - 1,
        };
        let mut i = top;
        while i >= 0 {
            if let Some(t) = &self.layers[i as usize]
                && t.has(head)
            {
                let v = self.var_value(head, i as usize);
                if path.len() == 1 && !v.is_undefined() {
                    return (true, v);
                }
                return (true, read_fields(&v, &path[1..]));
            }
            i -= 1;
        }
        (false, Value::Null)
    }

    /// The value of variable `name` as layer `layer` defines it, evaluated.
    fn var_value(&self, name: &str, layer: usize) -> Value {
        let key = format!("{name}@{layer}");
        if let Some(v) = self.cached(&key).or_else(|| self.refused_here(&key)) {
            return v;
        }
        if self.resolving.borrow().contains(&key) {
            // A cycle: reported by the loader's check, null here.
            return Value::Null;
        }
        self.resolving.borrow_mut().insert(key.clone());
        let view = View {
            scope: self,
            name,
            layer,
        };
        let raw = self.layers[layer]
            .as_ref()
            .map(|t| t.at(name).clone())
            .unwrap_or_default();
        let refusals = crate::skin::expr::stack_refusals();
        let read_at = stack_in_use();
        let value = eval_value(&raw, &view);
        // A null forced by the stack limit somewhere below depends on how deep this read started,
        // so it is not kept for a later, shallower read.
        if crate::skin::expr::stack_refusals() == refusals {
            self.keep(&key, &value);
        } else {
            self.keep_refused(&key, read_at, &value);
        }
        self.resolving.borrow_mut().remove(&key);
        value
    }

    /// A variable's kept value, placed where it is read. Kept whole, it is not evaluated again, so
    /// it is charged for its levels here: else every read could nest a kept value one level deeper
    /// than the last, and the walks over it (this clone among them) would overflow the stack.
    /// None where it is not kept or no longer fits; then the caller evaluates it again, so it
    /// reads as an evaluation from here reads, with the levels past the budget null.
    #[inline(never)]
    fn cached(&self, key: &str) -> Option<Value> {
        let cache = self.cache.borrow();
        cache.get(key)?.place()
    }

    /// Keeps a variable's value for the rest of the render. The values refused so far are dropped:
    /// a read that reaches this one may now finish where it was cut short.
    #[inline(never)]
    fn keep(&self, key: &str, value: &Value) {
        self.cache
            .borrow_mut()
            .insert(key.to_string(), Kept::new(value));
        let mut refused = self.refused.borrow_mut();
        if !refused.is_empty() {
            refused.clear();
        }
    }

    /// The value a read of `key` from the stack in use now was cut short to, read before from the
    /// same depth. Reusing it counts as a refusal, so the reads above it are not kept either.
    #[inline(never)]
    fn refused_here(&self, key: &str) -> Option<Value> {
        let refused = self.refused.borrow();
        if refused.is_empty() {
            return None;
        }
        let v = refused.get(&(key.to_string(), stack_in_use()))?.place()?;
        refuse_for_stack();
        Some(v)
    }

    /// Keeps a value the stack limit cut short, for reads of `key` from the stack in use `read_at`.
    #[inline(never)]
    fn keep_refused(&self, key: &str, read_at: usize, value: &Value) {
        self.refused
            .borrow_mut()
            .insert((key.to_string(), read_at), Kept::new(value));
    }
}

/// A variable's value kept for the render, with the levels of lists and tables it nests and the
/// bytes a copy of it builds.
#[derive(Debug)]
struct Kept {
    value: Value,
    levels: usize,
    bytes: usize,
}

impl Kept {
    /// A copy of `value` to keep, charged to what the render's expressions build (null once
    /// they have built too much).
    fn new(value: &Value) -> Kept {
        let (levels, bytes) = shape(value);
        Kept {
            value: copy_charged(value, bytes),
            levels,
            bytes,
        }
    }

    /// A copy of the value placed where it is read. Kept whole, it is not evaluated again, so it
    /// is charged for its levels here (see `Scope::cached`) and for its bytes; null once the
    /// render's expressions have built too much.
    fn place(&self) -> Option<Value> {
        nested_levels(self.levels, || copy_charged(&self.value, self.bytes))
    }
}

/// A variable's raw value: expressions evaluated, lists and tables element by element. Each level
/// of nesting draws on the stack budget of the expressions being evaluated (`nested_levels`), and
/// so does each level of what an expression gives (a variable's or a metric's list or table) where
/// it is placed; a level past the budget is null. This recurses once per level, so it keeps
/// nothing of its own on the stack: the work of a leaf is done in `eval_leaf`.
fn eval_value(v: &Value, view: &dyn Lookup) -> Value {
    match v {
        Value::Arr(a) => nested_levels(1, || {
            Value::Arr(a.iter().map(|x| eval_value(x, view)).collect())
        })
        .unwrap_or(Value::Null),
        Value::Str(s) if is_computed(v) => eval_leaf(s, view),
        Value::Obj(o) => nested_levels(1, || {
            Value::Obj(
                o.entries()
                    .into_iter()
                    .map(|(k, x)| (k.clone(), eval_value(x, view)))
                    .collect(),
            )
        })
        .unwrap_or(Value::Null),
        other => other.clone(),
    }
}

/// An expression in a variable's value, evaluated and placed: charged for the levels its value
/// nests.
#[inline(never)]
fn eval_leaf(s: &str, view: &dyn Lookup) -> Value {
    let value = match compile(s, false) {
        Ok(c) => evaluate(&c, view).0,
        Err(_) => Value::Null,
    };
    let levels = depth(&value);
    nested_levels(levels, || value).unwrap_or(Value::Null)
}

/// How many levels of lists and tables `v` nests (0 for anything else).
fn depth(v: &Value) -> usize {
    shape(v).0
}

/// How many levels of lists and tables `v` nests, and the bytes a copy of it builds: each value
/// VALUE_BYTES, with a text's bytes and a table's keys on top. Walked with a list of its own
/// rather than by recursion, so a value of any depth can be measured.
fn shape(v: &Value) -> (usize, usize) {
    match v {
        Value::Str(s) => return (0, VALUE_BYTES.saturating_add(s.len())),
        Value::Arr(_) | Value::Obj(_) => {}
        _ => return (0, VALUE_BYTES),
    }
    let mut deepest = 0;
    let mut bytes = 0usize;
    let mut todo = vec![(v, 0)];
    while let Some((v, above)) = todo.pop() {
        bytes = bytes.saturating_add(VALUE_BYTES);
        match v {
            Value::Str(s) => bytes = bytes.saturating_add(s.len()),
            Value::Arr(a) => {
                deepest = deepest.max(above + 1);
                todo.extend(a.iter().map(|x| (x, above + 1)));
            }
            Value::Obj(o) => {
                deepest = deepest.max(above + 1);
                for (k, x) in o.entries() {
                    bytes = bytes.saturating_add(k.len());
                    todo.push((x, above + 1));
                }
            }
            _ => {}
        }
    }
    (deepest, bytes)
}

/// A copy of `v`, charged `bytes` to what the render's expressions build; null once they have
/// built too much.
fn copy_charged(v: &Value, bytes: usize) -> Value {
    if build(bytes) { v.clone() } else { Value::Null }
}

impl Lookup for Scope {
    fn lookup(&self, path: &[String]) -> (bool, Value) {
        self.lookup_below(path, None)
    }

    /// The semantic type of the metric a path names whole, or None.
    fn type_of(&self, path: &[String]) -> Option<&'static str> {
        let k = self.metric_prefix(path);
        if k == 0 || k != path.len() {
            return None;
        }
        metric(&path.join(".")).map(|m| m.kind)
    }
}

/// A scope as the definition of one variable reads it.
struct View<'a> {
    scope: &'a Scope,
    name: &'a str,
    layer: usize,
}

impl Lookup for View<'_> {
    fn lookup(&self, path: &[String]) -> (bool, Value) {
        self.scope.lookup_below(path, Some((self.name, self.layer)))
    }

    fn type_of(&self, path: &[String]) -> Option<&'static str> {
        self.scope.type_of(path)
    }
}
