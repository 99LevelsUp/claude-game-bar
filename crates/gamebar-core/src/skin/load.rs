//! The skin loader of the 3.0.0 format.
//!
//! One skin file per game holds the game's components and its named skins:
//!   version = 2           marks the format; a file without it is the old format and is not loaded
//!   game                  the game the file belongs to (optional)
//!   [skin.<name>]         a skin entry: root (an element id or an inline node), vars, before,
//!                         placements (the surfaces its parts are drawn on, `skin::placements`)
//!   [element.<id>]        one table per component, keyed by id
//!
//! A child is an element id, an inline node (a table with a kind), a reference with its own
//! variables ({ ref = "panel", vars = { accent = "#b03020" } }), or, in a list of children, a
//! repeat ({ kind = "repeat", template = "slot", items = [...] }) that expands to one copy of the
//! template per item, each `{placeholder}` filled from the item and the copy's id taken from the
//! item's `id`. Inline nodes get generated ids: the parent's id and their number among its inline
//! children (`context.1`). An element placed in several places (shared by switch cases) is built
//! once per place; each placement has a path (`bar/tall/left-side/usage`) that keys its script
//! state and its warnings.
//!
//! Nothing that no longer holds stops the rest of the skin from loading. Each skipped part adds one
//! warning, causes:
//!   unreadable, parse-error, old-format, unknown-key, invalid-key, no-skin, no-root,
//!   no-kind, unknown-kind, unavailable, unknown-metric, type-mismatch, missing-child, cycle,
//!   unknown-param, invalid-param, bad-expression, room-outside-switch, jumping-param, bad-vars,
//!   too-many-nodes, too-large
//! except a placements table that does not hold, which skips its whole skin, so the session falls
//! back to the default skin as for a file that does not parse, causes:
//!   invalid-placement, unknown-placement, missing-node, two-under-prompt, bad-frame-cap
//!
//! Three caps keep a skin from stalling the render daemon's one thread, which draws every session:
//!   MAX_BUILT  the nodes an entry builds, every switch case included. References that fan out
//!              build a number of nodes that grows with the power of the depth, all at once; past
//!              the cap the entry is skipped (too-many-nodes).
//!   MAX_BUILT_BYTES  what the whole file's entries copy while they are built: each placement's
//!              path and id and its element's table, and each repeat copy's template as its item
//!              fills it, measured before the copy is made. Long ids or large tables placed many
//!              times stay under MAX_BUILT and still copy gigabytes; past this cap the entry being
//!              built and every later entry of the file are skipped (too-many-nodes; an entry past
//!              MAX_BUILT too keeps that cap's warning), and the build stops at once.
//!   MAX_DRAWN  the most nodes one render can draw: a switch draws one of its cases, so it counts
//!              its largest, and every other node counts all its children; past this cap the entry
//!              is skipped too (too-large).
//!
//! And one limit keeps a skin from overflowing that thread's stack, which aborts the process:
//!   MAX_DEPTH  the most nodes on a path from an entry's root down, however they are placed (by
//!              reference, inline, by a repeat or as a case). Building, resolving, fitting, drawing
//!              and dropping a tree each recurse once per level, so a deeper tree fails the whole
//!              file with 3.x's "Maximum call stack size exceeded" (parse-error), as 3.x failed it
//!              when its own stack ran out, and the default skin is drawn.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::expr::{CompileError, Expr, STACK_MESSAGE, compile, is_computed};
use super::placements::{Placements, read_placements};
use super::toml_doc::parse_toml;
use super::vars::check_vars;
use crate::host::{FsError, Host};
use crate::js::{Obj, Value, js_trim, json_stringify};
use crate::metrics::catalogue::metric;
use crate::nodes::lines::RESERVED_SETS;
use crate::nodes::schema::{
    NODE_KEYS, Param, check_value, describe_allowed, is_structural, lookup, reserved_params,
};
use crate::nodes::{Holds, Kind, is_reserved_kind, kind_of};
use crate::warning::Warning;

const TOP_KEYS: [&str; 4] = ["version", "game", "skin", "element"];
/// The node caps (see the top). The largest bundled entry, DOOM's tall bar, builds 145 nodes; a
/// render costs about 0.03 to 0.05 ms per drawn node.
pub const MAX_BUILT: usize = 20000;
pub const MAX_DRAWN: usize = 2000;
pub const MAX_BUILT_BYTES: usize = 16 << 20;
pub(crate) const VALUE_BYTES: usize = 32;
/// How deep nodes may nest (see the top). The bundled skins nest 6 levels at most.
///
/// Probes built chains of every container kind and of all of
/// them mixed, by reference and inline, at a wide and a narrow width (with long siblings that give
/// way), with nothing, the costliest expression (64 calls around 936 additions, or 64 parentheses
/// with a syntax error innermost), a 136-link variable chain, a chain of variables that are deeply
/// nested tables or the deepest value TOML can hold at the deepest node, in a parameter, its vars
/// or a switch case's condition. Each level takes at most 5.9 KiB of stack to build in an
/// unoptimised build (1.3 KiB in a release build), 6.9 KiB to resolve (2.0), 4.1 KiB to fit (1.5)
/// and 10.5 KiB to draw, a box (3.4). At 48 levels the costliest whole render needed 1.3 MiB of
/// stack unoptimised and 0.57 MiB in release, against the 2 MiB of a test thread and the 1 MiB of
/// a Windows main thread, so a third of the stack stays free. The worst of these run in
/// `a_tree_nests_up_to_the_depth_limit_and_no_further` (tests/load.rs) on a stack smaller than a
/// test thread's, so a change that eats into that margin fails a test. 3.x had no limit and ran
/// out of stack building a chain of about 600 to 870 references (depending on the kinds), which
/// failed the file with the same message.
pub const MAX_DEPTH: usize = 48;
const ENTRY_KEYS: [&str; 4] = ["root", "vars", "before", "placements"];
/// The parameters that name a line set.
const LINE_PARAMS: [&str; 3] = ["border", "lines", "selected_lines"];

/// A parameter of a loaded node: a literal, already checked, or an expression, checked when it is
/// evaluated.
#[derive(Clone, Debug)]
pub enum ParamDef {
    Lit(Value),
    Expr(Rc<Expr>),
}

/// A switch's case: its condition (None for the else) and its node.
#[derive(Clone, Debug)]
pub struct NodeCase {
    pub when: Option<Rc<Expr>>,
    pub node: Node,
}

/// A loaded node.
#[derive(Clone)]
pub struct Node {
    pub id: String,
    pub path: String,
    pub kind: &'static Kind,
    pub metric: Option<String>,
    pub vars: Option<Obj>,
    /// Every declared parameter of the kind and the shared settings.
    pub params: Vec<(String, ParamDef)>,
    /// The children (list, box, grid, layers).
    pub children: Vec<Node>,
    /// The places (anchor).
    pub places: Vec<(String, Node)>,
    /// The cases (switch).
    pub cases: Vec<NodeCase>,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("id", &self.id)
            .field("path", &self.path)
            .field("kind", &self.kind.name)
            .field("metric", &self.metric)
            .field("children", &self.children)
            .field("places", &self.places)
            .field("cases", &self.cases)
            .finish()
    }
}

impl Node {
    /// The parameter `name`, as loaded.
    pub fn param(&self, name: &str) -> Option<&ParamDef> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, d)| d)
    }
}

/// A skin entry: its tree, its [vars], the surfaces its parts are drawn on and its node counts.
#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub root: Node,
    pub vars: Option<Obj>,
    /// Where its parts are drawn: its placements table, or its whole tree under the prompt through
    /// the mod.
    pub placements: Placements,
    /// The nodes the entry builds, every switch case included.
    pub built: usize,
    /// The most nodes one render of it can draw.
    pub drawn: usize,
}

/// A loaded skin file.
#[derive(Debug, Default)]
pub struct SkinFile {
    pub file: Option<String>,
    pub game: Option<String>,
    /// The entries in the file's order.
    pub entries: Vec<(String, Rc<Entry>)>,
    /// The entries skipped because their placements table does not hold, each with the number of
    /// entries kept before it: a skin that would draw one draws none (`choose`).
    pub rejected: Vec<(String, usize)>,
    pub warnings: Vec<Warning>,
}

impl SkinFile {
    pub fn entry(&self, name: &str) -> Option<&Rc<Entry>> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, e)| e)
    }

    /// The entry a skin draws: the first of `names` the file holds, else the file's first entry.
    /// None when the file holds no entry, or when the entry found was skipped for its placements,
    /// so the skin falls back as it does for a file that does not load.
    pub fn choose(&self, names: &[&str]) -> Option<&Rc<Entry>> {
        if self.entries.is_empty() {
            return None;
        }
        let rejected = |n: &str| self.rejected.iter().any(|(r, _)| r == n);
        for n in names.iter().filter(|n| !n.is_empty()) {
            if let Some(e) = self.entry(n) {
                return Some(e);
            }
            if rejected(n) {
                return None;
            }
        }
        if self.rejected.iter().any(|(_, kept)| *kept == 0) {
            return None;
        }
        Some(&self.entries[0].1)
    }
}

/// The most nodes one render of `n` can draw: a switch draws one case, anything else all it holds.
pub fn drawn_size(n: &Node) -> usize {
    if n.kind.holds == Holds::Cases {
        return 1 + n
            .cases
            .iter()
            .map(|c| drawn_size(&c.node))
            .max()
            .unwrap_or(0);
    }
    1 + n.children.iter().map(drawn_size).sum::<usize>()
        + n.places.iter().map(|(_, k)| drawn_size(k)).sum::<usize>()
}

/// Does `reference` read a metric: is a prefix of it, by whole segments, a catalogue id?
fn reads_metric(reference: &str) -> bool {
    let segs: Vec<&str> = reference.split('.').collect();
    (1..=segs.len())
        .rev()
        .any(|k| metric(&segs[..k].join(".")).is_some())
}

/// The first line of a message that is not blank.
fn first_line(s: &str) -> String {
    s.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .find(|l| !js_trim(l).is_empty())
        .unwrap_or("")
        .to_string()
}

/// Collects the warnings of one skin file.
pub struct Warner {
    file: Option<String>,
    label: String,
    pub list: Vec<Warning>,
    seen: HashSet<String>,
}

impl Warner {
    pub fn new(host: &dyn Host, file: Option<&str>) -> Warner {
        Warner {
            file: file.map(String::from),
            label: host.paths().basename(file.unwrap_or("skin")),
            list: Vec::new(),
            seen: HashSet::new(),
        }
    }

    pub fn add(&mut self, cause: &str, element: Option<&str>, subject: Option<&str>, text: &str) {
        let key = [
            self.file.as_deref().unwrap_or(""),
            element.unwrap_or(""),
            cause,
            subject.unwrap_or(""),
        ]
        .join("|");
        if !self.seen.insert(key.clone()) {
            return;
        }
        let place = match element {
            None => String::new(),
            Some(e) => format!(", element \"{e}\":"),
        };
        self.list.push(Warning {
            key,
            cause: cause.into(),
            skin: self.file.clone(),
            element: element.map(String::from),
            subject: subject.map(String::from),
            message: format!("skin \"{}\"{place} {text}", self.label),
        });
    }
}

/// `{placeholder}` in every string of `v` filled from `item`; a placeholder the item lacks stays.
fn fill(v: &Value, item: &Obj) -> Value {
    match v {
        Value::Str(s) => Value::Str(fill_text(s, item)),
        Value::Arr(a) => Value::Arr(a.iter().map(|x| fill(x, item)).collect()),
        Value::Obj(o) => Value::Obj(
            o.entries()
                .into_iter()
                .map(|(k, x)| (k.clone(), fill(x, item)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A `{name}` placeholder (`[A-Za-z_][A-Za-z0-9_-]*`) at the start of `s` (after its "{"): the
/// name's length.
fn placeholder(after: &str) -> Option<usize> {
    let b = after.as_bytes();
    if !b
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return None;
    }
    let n = b
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_' || **c == b'-')
        .count();
    (b.get(n) == Some(&b'}')).then_some(n)
}

fn fill_text(s: &str, item: &Obj) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match placeholder(after) {
            Some(n) => {
                out.push_str(&rest[..open]);
                let k = &after[..n];
                match item.get(k) {
                    Some(v) => out.push_str(&v.to_js_string()),
                    None => out.push_str(&rest[open..open + n + 2]),
                }
                rest = &after[n + 1..];
            }
            None => {
                out.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The length of `fill_text(s, item)`, each item value's text measured once into `lens`.
fn filled_len<'t>(s: &'t str, item: &Obj, lens: &mut HashMap<&'t str, usize>) -> usize {
    let mut total = 0usize;
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match placeholder(after) {
            Some(n) => {
                let k = &after[..n];
                let len = match item.get(k) {
                    Some(v) => *lens.entry(k).or_insert_with(|| v.to_js_string().len()),
                    None => n + 2,
                };
                total = total.saturating_add(open).saturating_add(len);
                rest = &after[n + 1..];
            }
            None => {
                total += open + 1;
                rest = after;
            }
        }
    }
    total + rest.len()
}

/// The first placeholder left in `text`, or None.
fn first_placeholder(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        if let Some(n) = placeholder(after) {
            return Some(after[..n].to_string());
        }
        rest = after;
    }
    None
}

/// Checks and compiles one parameter value: None when it is skipped (its default is used).
fn param_value(
    id: &str,
    name: &str,
    s: &Param,
    v: &Value,
    w: &mut Warner,
) -> Result<Option<ParamDef>, String> {
    if let Value::Str(text) = v
        && is_computed(v)
    {
        let c = match compile(text, false) {
            Ok(c) => c,
            Err(CompileError::Syntax(e)) => {
                w.add(
                    "bad-expression",
                    Some(id),
                    Some(name),
                    &format!("parameter \"{name}\" does not parse ({e}); its default is used"),
                );
                return Ok(None);
            }
            Err(CompileError::Fatal(e)) => return Err(e),
        };
        for note in &c.notes {
            w.add(
                "room-outside-switch",
                Some(id),
                Some(name),
                &format!("parameter \"{name}\": {note}; its default is used there"),
            );
        }
        if s.measured && c.refs.iter().any(|r| reads_metric(r)) {
            w.add("jumping-param", Some(id), Some(name), &format!("parameter \"{name}\" sizes the node from a metric, so the bar may move when the value changes"));
        }
        return Ok(Some(ParamDef::Expr(Rc::new(c))));
    }
    match check_value(s, v) {
        Some(value) => Ok(Some(ParamDef::Lit(value))),
        None => {
            w.add(
                "invalid-param",
                Some(id),
                Some(name),
                &format!(
                    "parameter \"{name}\" must be {}; its default is used",
                    describe_allowed(s)
                ),
            );
            Ok(None)
        }
    }
}

/// Where a child is built: its parent's id and path, the elements above it, the parent's counter
/// of inline children, and the parameter it is named in.
struct At<'a> {
    parent_id: Option<&'a str>,
    parent_path: &'a str,
    ancestors: &'a [String],
}

struct Builder<'a> {
    elements: &'a Obj,
    built: usize,
    copied: usize,
    /// The nodes being built, one inside the other.
    depth: usize,
    w: &'a mut Warner,
}

/// `item` is a repeat item: each string then counts as `fill` would write it, without writing it.
fn weight(table: &Obj, item: Option<&Obj>, cap: usize) -> usize {
    let mut total = 0usize;
    let mut tables = vec![table];
    let mut values: Vec<&Value> = Vec::new();
    let mut filled: HashMap<&str, usize> = HashMap::new();
    while total <= cap {
        if let Some(o) = tables.pop() {
            for (k, v) in o.entries() {
                total += k.len();
                values.push(v);
            }
        } else if let Some(v) = values.pop() {
            total += VALUE_BYTES;
            match v {
                Value::Str(s) => {
                    total = total.saturating_add(match item {
                        Some(item) => filled_len(s, item, &mut filled),
                        None => s.len(),
                    })
                }
                Value::Arr(a) => values.extend(a),
                Value::Obj(o) => tables.push(o),
                _ => {}
            }
        } else {
            break;
        }
    }
    total
}

/// A built node, boxed so that the frames of the recursion pass a pointer rather than the node.
type Built = Result<Option<Box<Node>>, String>;
/// A node without its children, places and cases, and the structural parameters that hold them.
type Head = (Box<Node>, Vec<(String, Value)>);
/// A checked case: its compiled condition (None for the else) and its node spec.
type Case<'v> = (Option<Rc<Expr>>, &'v Value);

fn relocate(n: &mut Node, from: &str, to: &str) {
    n.path = format!("{to}{}", &n.path[from.len().min(n.path.len())..]);
    for k in &mut n.children {
        relocate(k, from, to);
    }
    for (_, k) in &mut n.places {
        relocate(k, from, to);
    }
    for c in &mut n.cases {
        relocate(&mut c.node, from, to);
    }
}

/// Keeps the placement paths under one node distinct: a second child at the same path moves to
/// `path#2`, a third to `path#3`.
fn unique(taken: &mut HashMap<String, usize>, n: &mut Node) {
    let k = taken.get(&n.path).copied().unwrap_or(0);
    taken.insert(n.path.clone(), k + 1);
    if k > 0 {
        let from = n.path.clone();
        let to = format!("{from}#{}", k + 1);
        relocate(n, &from, &to);
    }
}

/// What a child spec names: nothing (skipped, with its warning), an element reference with the
/// reference's own variables, or an inline node with its id and path.
enum Target<'v> {
    Skip,
    Ref(&'v str, Option<Value>),
    Inline(&'v Obj, String, String),
}

// The building recurses once per level of the tree: build_table, structure, build_spec, build_ref
// and repeat call one another. Everything that does not recurse (the checks, the warnings, the
// parameters) is done in helpers that are never inlined into them, and built nodes travel boxed,
// so each level of the tree keeps only small frames on the stack (MAX_DEPTH has the figures).
impl<'a> Builder<'a> {
    #[inline(never)]
    fn charge(&mut self, fixed: usize, table: &Obj, item: Option<&Obj>) -> bool {
        if self.spent() {
            return false;
        }
        let room = MAX_BUILT_BYTES - self.copied;
        self.copied = self
            .copied
            .saturating_add(fixed)
            .saturating_add(weight(table, item, room));
        !self.spent()
    }

    fn spent(&self) -> bool {
        self.copied > MAX_BUILT_BYTES
    }

    /// Builds a node from its table. Err past MAX_DEPTH nested nodes, with 3.x's message for a
    /// skin that ran its stack out.
    fn build_table(&mut self, el: &Obj, id: &str, node_path: &str, ancestors: &[String]) -> Built {
        if self.depth >= MAX_DEPTH {
            return Err(STACK_MESSAGE.into());
        }
        let Some((mut node, structural)) = self.head(el, id, node_path)? else {
            return Ok(None);
        };
        self.depth += 1;
        let done = self.structure(&mut node, &structural, id, node_path, ancestors);
        self.depth -= 1;
        done?;
        Ok(Some(node))
    }

    /// A node from its table without its children, places and cases, and the structural
    /// parameters that hold them; None when the node is skipped.
    #[inline(never)]
    fn head(&mut self, el: &Obj, id: &str, node_path: &str) -> Result<Option<Head>, String> {
        self.built += 1;
        if self.built > MAX_BUILT || !self.charge(node_path.len() + id.len(), el, None) {
            return Ok(None);
        }
        let Value::Str(kind) = el.at("kind") else {
            self.w
                .add("no-kind", Some(id), None, "has no kind; skipped");
            return Ok(None);
        };
        let Some(desc) = kind_of(kind) else {
            if is_reserved_kind(kind) {
                self.w.add(
                    "unavailable",
                    Some(id),
                    Some(kind),
                    &format!("kind \"{kind}\" is not available in this version; skipped"),
                );
            } else {
                self.w.add(
                    "unknown-kind",
                    Some(id),
                    Some(kind),
                    &format!("has unknown kind \"{kind}\"; skipped"),
                );
            }
            return Ok(None);
        };

        let mut metric_id = None;
        if el.has("metric") {
            if desc.container || desc.accepts.is_none() {
                self.w.add(
                    "unknown-param",
                    Some(id),
                    Some("metric"),
                    "unknown parameter \"metric\"; ignored",
                );
            } else {
                let m = el.at("metric");
                let found = m.as_str().and_then(metric);
                let Some(found) = found else {
                    let ms = m.to_js_string();
                    self.w.add(
                        "unknown-metric",
                        Some(id),
                        Some(&ms),
                        &format!("binds unknown metric \"{ms}\"; skipped"),
                    );
                    return Ok(None);
                };
                if !desc.accepts.unwrap_or(&[]).contains(&found.kind) {
                    self.w.add(
                        "type-mismatch",
                        Some(id),
                        Some(found.key),
                        &format!(
                            "kind \"{kind}\" cannot show metric \"{}\" ({}); skipped",
                            found.key, found.kind
                        ),
                    );
                    return Ok(None);
                }
                metric_id = Some(found.key.to_string());
            }
        }

        let mut vars = None;
        if el.has("vars") {
            for p in check_vars(el.at("vars"), &format!("element \"{id}\""))? {
                self.w
                    .add("bad-vars", Some(id), p.name.as_deref(), &p.message);
            }
            if let Value::Obj(o) = el.at("vars") {
                vars = Some(o.clone());
            }
        }

        let schema = &desc.schema;
        let mut reserved: Vec<&str> = reserved_params("*").to_vec();
        reserved.extend_from_slice(reserved_params(kind));
        let mut params: Vec<(String, ParamDef)> = Vec::new();
        let mut structural: Vec<(String, Value)> = Vec::new();
        for (k, v) in el.entries() {
            if NODE_KEYS.contains(&k.as_str()) {
                continue;
            }
            let Some(s) = lookup(schema, k) else {
                if reserved.contains(&k.as_str()) {
                    self.w.add(
                        "unavailable",
                        Some(id),
                        Some(k),
                        &format!("parameter \"{k}\" is not available in this version; ignored"),
                    );
                } else {
                    self.w.add(
                        "unknown-param",
                        Some(id),
                        Some(k),
                        &format!("unknown parameter \"{k}\"; ignored"),
                    );
                }
                continue;
            };
            if is_structural(s.ty) {
                structural.push((k.clone(), v.clone()));
                continue;
            }
            if let Some(pv) = param_value(id, k, s, v, self.w)? {
                params.push((k.clone(), pv));
            }
            if LINE_PARAMS.contains(&k.as_str())
                && v.as_str().is_some_and(|x| RESERVED_SETS.contains(&x))
            {
                self.w.add(
                    "unavailable",
                    Some(id),
                    Some(k),
                    &format!(
                        "line set \"{}\" is not available in this version",
                        v.to_js_string()
                    ),
                );
            }
        }
        for (k, s) in schema {
            if !is_structural(s.ty) && !params.iter().any(|(x, _)| x == k) {
                params.push((k.to_string(), ParamDef::Lit(s.default.clone())));
            }
        }
        let node = Box::new(Node {
            id: id.to_string(),
            path: node_path.to_string(),
            kind: desc,
            metric: metric_id,
            vars,
            params,
            children: Vec::new(),
            places: Vec::new(),
            cases: Vec::new(),
        });
        Ok(Some((node, structural)))
    }

    /// Builds a node's children, places and cases. Inline nodes are numbered in the order they are
    /// written.
    #[inline(never)]
    fn structure(
        &mut self,
        node: &mut Node,
        structural: &[(String, Value)],
        id: &str,
        node_path: &str,
        ancestors: &[String],
    ) -> Result<(), String> {
        let mut inline = 0usize;
        // Child paths under this node, to keep placement paths distinct.
        let mut taken: HashMap<String, usize> = HashMap::new();
        let at = At {
            parent_id: Some(id),
            parent_path: node_path,
            ancestors,
        };
        let kind = node.kind;
        for (k, v) in structural {
            if self.spent() {
                return Ok(());
            }
            let s = lookup(&kind.schema, k).expect("a structural parameter is in the schema");
            match s.ty {
                "node" => {
                    if let Some(mut n) = self.build_spec(v, &at, &mut inline, k)? {
                        unique(&mut taken, &mut n);
                        node.places.push((k.clone(), *n));
                    }
                }
                "nodes" => {
                    let Some(specs) = self.children_of(id, k, v) else {
                        continue;
                    };
                    for spec in specs {
                        if self.spent() {
                            return Ok(());
                        }
                        if let Value::Obj(t) = spec
                            && t.at("kind").as_str() == Some("repeat")
                        {
                            for mut n in self.repeat(t, id, node_path, ancestors)? {
                                unique(&mut taken, &mut n);
                                node.children.push(n);
                            }
                        } else if let Some(mut n) = self.build_spec(spec, &at, &mut inline, k)? {
                            unique(&mut taken, &mut n);
                            node.children.push(*n);
                        }
                    }
                }
                "cases" => {
                    let Some(cases) = self.cases_of(id, k, v) else {
                        continue;
                    };
                    for (i, c) in cases.iter().enumerate() {
                        if self.spent() {
                            return Ok(());
                        }
                        let Some((when, spec)) = self.case(id, i + 1, c)? else {
                            continue;
                        };
                        if let Some(mut n) = self.build_spec(spec, &at, &mut inline, "cases")? {
                            unique(&mut taken, &mut n);
                            node.cases.push(NodeCase { when, node: *n });
                        }
                    }
                }
                _ => {}
            }
        }
        // `children` on a switch: cases without when, after any written cases.
        if node.kind.holds == Holds::Cases {
            for n in std::mem::take(&mut node.children) {
                node.cases.push(NodeCase {
                    when: None,
                    node: n,
                });
            }
        }
        Ok(())
    }

    /// The list of children a "nodes" parameter holds, or None (with its warning).
    #[inline(never)]
    fn children_of<'v>(&mut self, id: &str, k: &str, v: &'v Value) -> Option<&'v Vec<Value>> {
        let Value::Arr(specs) = v else {
            self.w.add(
                "invalid-param",
                Some(id),
                Some(k),
                &format!("parameter \"{k}\" must be a list of children; ignored"),
            );
            return None;
        };
        Some(specs)
    }

    /// The list of cases a "cases" parameter holds, or None (with its warning).
    #[inline(never)]
    fn cases_of<'v>(&mut self, id: &str, k: &str, v: &'v Value) -> Option<&'v Vec<Value>> {
        let Value::Arr(cases) = v else {
            self.w.add(
                "invalid-param",
                Some(id),
                Some(k),
                "parameter \"cases\" must be a list of { when, node }; ignored",
            );
            return None;
        };
        Some(cases)
    }

    /// Case `n1` (counted from 1) checked: its compiled condition (None for the else) and its node
    /// spec, or None when the case is skipped (with its warning).
    #[inline(never)]
    fn case<'v>(&mut self, id: &str, n1: usize, c: &'v Value) -> Result<Option<Case<'v>>, String> {
        let Value::Obj(c) = c else {
            self.w.add(
                "invalid-param",
                Some(id),
                Some(&format!("cases.{n1}")),
                &format!("case {n1} must be a table with a node; skipped"),
            );
            return Ok(None);
        };
        if !c.has("node") {
            self.w.add(
                "invalid-param",
                Some(id),
                Some(&format!("cases.{n1}")),
                &format!("case {n1} must be a table with a node; skipped"),
            );
            return Ok(None);
        }
        for ck in c.keys() {
            if ck != "when" && ck != "node" {
                self.w.add(
                    "unknown-param",
                    Some(id),
                    Some(&format!("cases.{n1}.{ck}")),
                    &format!("case {n1} has unknown setting \"{ck}\"; ignored"),
                );
            }
        }
        let mut when = None;
        if c.has("when") {
            let cw = c.at("when");
            let (Value::Str(src), true) = (cw, is_computed(cw)) else {
                self.w.add(
                    "invalid-param",
                    Some(id),
                    Some(&format!("cases.{n1}.when")),
                    &format!(
                        "case {n1}: \"when\" must be an expression (\"= ...\"); the case is skipped"
                    ),
                );
                return Ok(None);
            };
            match compile(src, true) {
                Ok(e) => when = Some(Rc::new(e)),
                Err(CompileError::Syntax(e)) => {
                    self.w.add(
                        "bad-expression",
                        Some(id),
                        Some(&format!("cases.{n1}.when")),
                        &format!("case {n1}: \"when\" does not parse ({e}); the case is skipped"),
                    );
                    return Ok(None);
                }
                Err(CompileError::Fatal(e)) => return Err(e),
            }
        }
        Ok(Some((when, c.at("node"))))
    }

    /// Builds the node a child spec names. `place` names the parameter, for warnings.
    #[inline(never)]
    fn build_spec(&mut self, spec: &Value, at: &At, inline: &mut usize, place: &str) -> Built {
        match self.target(spec, at, inline, place) {
            Target::Skip => Ok(None),
            Target::Ref(r, vars) => self.build_ref(r, vars, at),
            Target::Inline(t, id, path) => self.build_table(t, &id, &path, at.ancestors),
        }
    }

    /// What a child spec names.
    #[inline(never)]
    fn target<'v>(
        &mut self,
        spec: &'v Value,
        at: &At,
        inline: &mut usize,
        place: &str,
    ) -> Target<'v> {
        if let Value::Str(r) = spec {
            return Target::Ref(r, None);
        }
        let Value::Obj(t) = spec else {
            self.w.add(
                "invalid-param",
                at.parent_id,
                Some(place),
                &format!("a child in \"{place}\" must be an element id or a table; skipped"),
            );
            return Target::Skip;
        };
        if t.has("ref") {
            for k in t.keys() {
                if k != "ref" && k != "vars" {
                    self.w.add(
                        "unknown-param",
                        at.parent_id,
                        Some(&format!("{place}.{k}")),
                        &format!("a reference takes only ref and vars, not \"{k}\"; ignored"),
                    );
                }
            }
            let Value::Str(r) = t.at("ref") else {
                self.w.add(
                    "invalid-param",
                    at.parent_id,
                    Some(place),
                    "\"ref\" must be an element id; skipped",
                );
                return Target::Skip;
            };
            return Target::Ref(r, t.get("vars").cloned());
        }
        if t.at("kind").as_str() == Some("repeat") {
            self.w.add(
                "invalid-param",
                at.parent_id,
                Some(place),
                "a repeat belongs in a list of children; skipped",
            );
            return Target::Skip;
        }
        *inline += 1;
        let generated = format!("{}.{}", at.parent_id.unwrap_or("null"), inline);
        let id = match t.at("id") {
            Value::Str(s) if !s.is_empty() => s.clone(),
            _ => generated,
        };
        let path = format!("{}/{id}", at.parent_path);
        Target::Inline(t, id, path)
    }

    /// Builds the element `r` for one place. `vars` are the reference's own variables.
    #[inline(never)]
    fn build_ref(&mut self, r: &str, vars: Option<Value>, at: &At) -> Built {
        let Some((el, path, ancestors)) = self.element(r, at) else {
            return Ok(None);
        };
        match self.build_table(el, r, &path, &ancestors)? {
            Some(node) => self.with_vars(node, r, vars, at).map(Some),
            None => Ok(None),
        }
    }

    /// The element `r` names, its placement path and the elements above it with it; None when it
    /// is missing or contains its place (with its warning).
    #[inline(never)]
    fn element(&mut self, r: &str, at: &At) -> Option<(&'a Obj, String, Vec<String>)> {
        let Some(Value::Obj(el)) = self.elements.get(r) else {
            self.w.add(
                "missing-child",
                at.parent_id,
                Some(r),
                &format!("names \"{r}\", which no element has; skipped"),
            );
            return None;
        };
        if at.ancestors.iter().any(|a| a == r) {
            self.w.add(
                "cycle",
                at.parent_id,
                Some(r),
                &format!("names \"{r}\", which contains it; skipped"),
            );
            return None;
        }
        let path = if at.parent_path.is_empty() {
            r.to_string()
        } else {
            format!("{}/{r}", at.parent_path)
        };
        let mut ancestors = at.ancestors.to_vec();
        ancestors.push(r.to_string());
        Some((el, path, ancestors))
    }

    /// A referenced node with the reference's own variables over its own.
    #[inline(never)]
    fn with_vars(
        &mut self,
        mut node: Box<Node>,
        r: &str,
        vars: Option<Value>,
        at: &At,
    ) -> Result<Box<Node>, String> {
        if let Some(vars) = vars {
            for p in check_vars(&vars, &format!("the reference to \"{r}\""))? {
                self.w
                    .add("bad-vars", at.parent_id, p.name.as_deref(), &p.message);
            }
            if let Value::Obj(v) = vars {
                let mut merged = node.vars.take().unwrap_or_default();
                for (k, x) in v.entries() {
                    merged.set(k.clone(), x.clone());
                }
                node.vars = Some(merged);
            }
        }
        Ok(node)
    }

    /// The copies a repeat expands to.
    #[inline(never)]
    fn repeat(
        &mut self,
        spec: &Obj,
        parent_id: &str,
        parent_path: &str,
        ancestors: &[String],
    ) -> Result<Vec<Node>, String> {
        let Some((t, el, items)) = self.repeated(spec, parent_id, ancestors) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if self.spent() {
                break;
            }
            let Some((id, table, path, anc)) = self.copy(&t, el, i, item, parent_path, ancestors)
            else {
                continue;
            };
            if let Some(n) = self.build_table(&table, &id, &path, &anc)? {
                out.push(*n);
            }
        }
        Ok(out)
    }

    /// A repeat's template (its name and table) and items, or None when the repeat is skipped
    /// (with its warning).
    #[inline(never)]
    fn repeated<'v>(
        &mut self,
        spec: &'v Obj,
        parent_id: &str,
        ancestors: &[String],
    ) -> Option<(String, &'a Obj, &'v Vec<Value>)> {
        for k in spec.keys() {
            if !["kind", "template", "items"].contains(&k.as_str()) {
                self.w.add(
                    "unknown-param",
                    Some(parent_id),
                    Some(&format!("repeat.{k}")),
                    &format!("a repeat takes template and items, not \"{k}\"; ignored"),
                );
            }
        }
        let t = spec.at("template");
        let template = match t {
            Value::Str(name) => match self.elements.get(name) {
                Some(Value::Obj(el)) => Some((name.clone(), el)),
                _ => None,
            },
            _ => None,
        };
        let Some((t, el)) = template else {
            let ts = t.to_js_string();
            self.w.add(
                "missing-child",
                Some(parent_id),
                Some(&ts),
                &format!("repeats \"{ts}\", which no element has; skipped"),
            );
            return None;
        };
        let items = match spec.at("items") {
            Value::Arr(a) if a.iter().all(Value::is_plain_object) => a,
            _ => {
                self.w.add(
                    "invalid-param",
                    Some(parent_id),
                    Some("items"),
                    "a repeat's items must be a list of tables; skipped",
                );
                return None;
            }
        };
        if ancestors.contains(&t) {
            self.w.add(
                "cycle",
                Some(parent_id),
                Some(&t),
                &format!("repeats \"{t}\", which contains it; skipped"),
            );
            return None;
        }
        Some((t, el, items))
    }

    /// Copy `i` of a repeat: its id, its table with the item filled in, its path and the elements
    /// above it; None for an item that is not a table.
    #[inline(never)]
    fn copy(
        &mut self,
        t: &str,
        el: &Obj,
        i: usize,
        item: &Value,
        parent_path: &str,
        ancestors: &[String],
    ) -> Option<(String, Obj, String, Vec<String>)> {
        let Value::Obj(item) = item else {
            return None;
        };
        if !self.charge(0, el, Some(item)) {
            return None;
        }
        let id = match item.at("id") {
            Value::Str(s) if !s.is_empty() => s.clone(),
            _ => format!("{t}.{}", i + 1),
        };
        let Value::Obj(table) = fill(&Value::Obj(el.clone()), item) else {
            return None;
        };
        if let Some(left) =
            first_placeholder(&json_stringify(&Value::Obj(table.clone()), "").unwrap_or_default())
        {
            self.w.add(
                "invalid-param",
                Some(&id),
                Some(&left),
                &format!(
                    "the repeat's item {} has no \"{left}\" for the template \"{t}\"",
                    i + 1
                ),
            );
        }
        let mut anc = ancestors.to_vec();
        anc.push(t.to_string());
        let path = format!("{parent_path}/{id}");
        Some((id, table, path, anc))
    }
}

fn too_many_bytes(w: &mut Warner, name: &str) {
    w.add(
        "too-many-nodes",
        None,
        Some(&format!("skin.{name}")),
        &format!(
            "skin \"{name}\" builds more than {} MiB of nodes; skipped",
            MAX_BUILT_BYTES >> 20
        ),
    );
}

/// A file's built entries and the entries rejected for their placements (`SkinFile`).
type Entries = (Vec<(String, Rc<Entry>)>, Vec<(String, usize)>);

/// Builds every skin entry of a parsed file.
fn build_file(data: &Obj, w: &mut Warner) -> Result<Entries, String> {
    let empty = Obj::new();
    let elements = match data.at("element") {
        Value::Obj(o) => o,
        _ => &empty,
    };
    if data.has("element") && !data.at("element").is_plain_object() {
        w.add(
            "invalid-key",
            None,
            Some("element"),
            "setting \"element\" must be a table of elements; ignored",
        );
    }
    let mut entries = Vec::new();
    let mut rejected = Vec::new();
    let skins = match data.at("skin") {
        Value::Obj(o) if !o.is_empty() => o,
        _ => {
            w.add(
                "no-skin",
                None,
                None,
                "names no skin ([skin.<name>]); nothing to draw",
            );
            return Ok((entries, rejected));
        }
    };
    let mut b = Builder {
        elements,
        built: 0,
        copied: 0,
        depth: 0,
        w,
    };
    for (name, e) in skins.entries() {
        if b.spent() {
            too_many_bytes(b.w, name);
            continue;
        }
        let Value::Obj(e) = e else {
            b.w.add(
                "invalid-key",
                None,
                Some(&format!("skin.{name}")),
                &format!("skin \"{name}\" must be a table; skipped"),
            );
            continue;
        };
        for k in e.keys() {
            if k == "before" {
                b.w.add(
                    "unavailable",
                    None,
                    Some(&format!("skin.{name}.before")),
                    &format!(
                        "skin \"{name}\": a before script is not available in this version; ignored"
                    ),
                );
            } else if !ENTRY_KEYS.contains(&k.as_str()) {
                b.w.add(
                    "unknown-key",
                    None,
                    Some(&format!("skin.{name}.{k}")),
                    &format!("skin \"{name}\" has unknown setting \"{k}\"; ignored"),
                );
            }
        }
        let mut vars = None;
        if e.has("vars") {
            for p in check_vars(e.at("vars"), &format!("skin \"{name}\""))? {
                let subject = format!("skin.{name}.vars.{}", p.name.as_deref().unwrap_or("null"));
                b.w.add("bad-vars", None, Some(&subject), &p.message);
            }
            if let Value::Obj(o) = e.at("vars") {
                vars = Some(o.clone());
            }
        }
        b.built = 0;
        let root = match e.at("root") {
            Value::Str(r) => {
                let at = At {
                    parent_id: None,
                    parent_path: "",
                    ancestors: &[],
                };
                b.build_ref(r, None, &at)?
            }
            Value::Obj(t) => {
                let id = format!("{name}.root");
                b.build_table(t, &id, &id, &[])?
            }
            _ => {
                b.w.add(
                    "no-root",
                    None,
                    Some(&format!("skin.{name}")),
                    &format!("skin \"{name}\" names no root; skipped"),
                );
                None
            }
        };
        if b.built > MAX_BUILT {
            b.w.add(
                "too-many-nodes",
                None,
                Some(&format!("skin.{name}")),
                &format!(
                    "skin \"{name}\" places its elements more than {MAX_BUILT} times; skipped"
                ),
            );
            continue;
        }
        if b.spent() {
            too_many_bytes(b.w, name);
            continue;
        }
        let Some(root) = root else {
            if !e.at("root").is_undefined() {
                b.w.add(
                    "no-root",
                    None,
                    Some(&format!("skin.{name}")),
                    &format!("skin \"{name}\" lost its root; skipped"),
                );
            }
            continue;
        };
        let drawn = drawn_size(&root);
        if drawn > MAX_DRAWN {
            b.w.add("too-large", None, Some(&format!("skin.{name}")), &format!("skin \"{name}\" can draw {drawn} elements at once, more than {MAX_DRAWN}; skipped"));
            continue;
        }
        let placements = if e.has("placements") {
            read_placements(name, e.at("placements"), &root, b.w)
        } else {
            Some(Placements::whole_tree(&root))
        };
        let Some(placements) = placements else {
            rejected.push((name.clone(), entries.len()));
            continue;
        };
        entries.push((
            name.clone(),
            Rc::new(Entry {
                name: name.clone(),
                root: *root,
                vars,
                placements,
                built: b.built,
                drawn,
            }),
        ));
    }
    Ok((entries, rejected))
}

/// Builds a skin file from parsed TOML `data`. `file` names it in its warnings. Err when an
/// expression in it is too deeply nested to parse at all.
pub fn build_skin_file(
    host: &dyn Host,
    data: &Value,
    file: Option<&str>,
) -> Result<SkinFile, String> {
    let mut w = Warner::new(host, file);
    let done = |w: Warner, game: Option<String>, (entries, rejected): Entries| SkinFile {
        file: file.map(String::from),
        game,
        entries,
        rejected,
        warnings: w.list,
    };
    let Value::Obj(data) = data else {
        w.add("parse-error", None, None, "is not a table of settings");
        return Ok(done(w, None, Entries::default()));
    };
    if !data.at("version").strict_eq(&Value::Num(2.0)) {
        w.add(
            "old-format",
            None,
            None,
            "is in the skin format before 3.0.0 (it has no version = 2); it is not loaded",
        );
        return Ok(done(w, None, Entries::default()));
    }
    for k in data.keys() {
        if !TOP_KEYS.contains(&k.as_str()) {
            w.add(
                "unknown-key",
                None,
                Some(k),
                &format!("has unknown setting \"{k}\"; ignored"),
            );
        }
    }
    let game = data.at("game").as_str().map(String::from);
    if data.has("game") && game.is_none() {
        w.add(
            "invalid-key",
            None,
            Some("game"),
            "setting \"game\" must be a game's name; ignored",
        );
    }
    let entries = build_file(data, &mut w)?;
    Ok(done(w, game, entries))
}

/// The code of a failed file operation, as Node names it (`ENOENT`), when it has one.
fn error_code(e: &FsError) -> Option<String> {
    match e {
        FsError::NotFound => Some("ENOENT".into()),
        FsError::Other(m) => {
            let code: String = m.chars().take_while(|c| c.is_ascii_uppercase()).collect();
            (!code.is_empty() && m[code.len()..].starts_with(':')).then_some(code)
        }
    }
}

fn failed(host: &dyn Host, file: &str, cause: &str, text: &str) -> SkinFile {
    let mut w = Warner::new(host, Some(file));
    w.add(cause, None, None, text);
    SkinFile {
        file: Some(file.to_string()),
        game: None,
        entries: Vec::new(),
        rejected: Vec::new(),
        warnings: w.list,
    }
}

/// Loaded skin files by path, loaded again when the file's size or modification time changes.
/// Loaded files are shared by every render.
#[derive(Default)]
pub struct SkinCache {
    files: HashMap<String, (String, Rc<SkinFile>)>,
}

impl SkinCache {
    pub fn new() -> SkinCache {
        SkinCache::default()
    }

    /// One skin file, through the cache.
    pub fn load(&mut self, host: &mut dyn Host, file: &str) -> Rc<SkinFile> {
        let st = match host.stat(file) {
            Ok(st) => st,
            Err(e) => {
                let why = error_code(&e).unwrap_or_else(|| first_line(&e.to_string()));
                return Rc::new(failed(
                    host,
                    file,
                    "unreadable",
                    &format!("cannot be read ({why})"),
                ));
            }
        };
        let key = format!("{}:{}", crate::js::num_to_string(st.mtime_ms), st.size);
        if let Some((k, hit)) = self.files.get(file)
            && *k == key
        {
            return hit.clone();
        }
        let result = match host.read_text(file) {
            Err(e) => match error_code(&e) {
                Some(code) => {
                    let cause = if code == "ENOENT" || code == "EACCES" {
                        "unreadable"
                    } else {
                        "parse-error"
                    };
                    failed(host, file, cause, &format!("cannot be read ({code})"))
                }
                None => failed(
                    host,
                    file,
                    "parse-error",
                    &format!("does not parse: {}", first_line(&e.to_string())),
                ),
            },
            Ok(text) => {
                match parse_toml(&text).and_then(|data| build_skin_file(host, &data, Some(file))) {
                    Ok(f) => f,
                    Err(e) => failed(
                        host,
                        file,
                        "parse-error",
                        &format!("does not parse: {}", first_line(&e)),
                    ),
                }
            }
        };
        let result = Rc::new(result);
        self.files.insert(file.to_string(), (key, result.clone()));
        result
    }
}

/// A game's style: its [vars] and its custom [lines] (11 characters each), each checked, and the
/// warnings of the check.
#[derive(Clone, Debug, Default)]
pub struct GameStyle {
    pub vars: Obj,
    pub lines: Obj,
    pub warnings: Vec<Warning>,
}

/// A game's style from its manifest's `vars` and `lines`. `file` (the manifest) names it in the
/// warnings. Err when a variable's expression is too deeply nested to parse at all.
pub fn game_style(
    host: &dyn Host,
    vars: &Value,
    lines: &Value,
    file: Option<&str>,
) -> Result<GameStyle, String> {
    let mut w = Warner::new(host, file);
    let mut style = GameStyle::default();
    if !vars.is_undefined() {
        for p in check_vars(vars, "the game")? {
            w.add(
                "bad-vars",
                None,
                Some(&format!("vars.{}", p.name.as_deref().unwrap_or("null"))),
                &p.message,
            );
        }
        if let Value::Obj(o) = vars {
            style.vars = o.clone();
        }
    }
    if !lines.is_undefined() {
        match lines {
            Value::Obj(o) => {
                for (name, v) in o.entries() {
                    match v {
                        Value::Str(s) if s.chars().count() == 11 => {
                            style.lines.set(name.clone(), v.clone())
                        }
                        _ => w.add(
                            "invalid-key",
                            None,
                            Some(&format!("lines.{name}")),
                            &format!("line set \"{name}\" must be 11 characters; ignored"),
                        ),
                    }
                }
            }
            _ => w.add(
                "invalid-key",
                None,
                Some("lines"),
                "setting \"lines\" must be a table of line sets; ignored",
            ),
        }
    }
    style.warnings = w.list;
    Ok(style)
}
