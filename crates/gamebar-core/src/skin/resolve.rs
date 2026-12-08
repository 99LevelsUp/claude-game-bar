//! The first step of every render: a loaded skin tree becomes a tree of resolved nodes for this
//! render's values. Every parameter is evaluated, the variables are scoped to the nodes that set
//! them, colours are inherited, and each node knows whether it has anything to show (the empty
//! rule).
//!
//! The resolved nodes live in one arena (`Tree`), the root first; a node names its parent and its
//! children by their index. The fit keeps its own state on them (dropped, deco, case_idx, ...);
//! they live for one render.

use std::collections::HashSet;
use std::rc::Rc;

use super::expr::{Expr, resolve_param, truthy};
use super::load::{Node, ParamDef};
use super::vars::Scope;
use crate::js::{Obj, Value, json_stringify};
use crate::metrics::catalogue::metric;
use crate::nodes::schema::{check_value, describe_allowed, is_structural, lookup};
use crate::nodes::{Kind, Room, Size};

/// How the fit treats a node: drawn, kept blank at its minimum, or gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Blank,
    Gone,
}

/// A switch's case, resolved: its condition and its node.
#[derive(Clone, Debug)]
pub struct RCase {
    pub when: Option<Rc<Expr>>,
    pub r: usize,
}

/// A resolved node.
#[derive(Clone, Debug)]
pub struct RNode {
    pub id: String,
    pub path: String,
    pub kind: &'static Kind,
    /// Every parameter's value for this render (expressions evaluated, invalid ones defaulted).
    pub p: Obj,
    pub scope: Rc<Scope>,
    pub metric: Option<String>,
    /// The semantic type of the bound metric.
    pub ty: Option<&'static str>,
    /// The metric's value; for empty = "zero" / "full" the stand-in 0 / 100 when absent.
    pub value: Value,
    /// True when the node has nothing to show.
    pub empty: bool,
    /// "zero" or "full" when the value is a stand-in.
    pub stand_in: Option<&'static str>,
    /// The node's own colour and background, else its parent's.
    pub color: Value,
    pub background: Value,
    pub parent: Option<usize>,
    pub depth: usize,
    pub kids: Vec<usize>,
    pub places: Vec<(String, usize)>,
    pub cases: Vec<RCase>,
    // The fit's state for this render.
    pub mode: Mode,
    pub dropped: bool,
    pub deco: f64,
    pub deco_prev: f64,
    pub case_idx: usize,
    pub case_prev: usize,
    pub centre_gives: bool,
    pub when_room: Option<Room>,
    pub(crate) m: Option<Option<Size>>,
    pub(crate) f: Option<Option<Size>>,
    pub(crate) ft: Option<Option<Size>>,
}

/// A resolved tree: every node, the root at index 0.
#[derive(Clone, Debug)]
pub struct Tree {
    pub nodes: Vec<RNode>,
}

impl Tree {
    pub fn root(&self) -> &RNode {
        &self.nodes[0]
    }
}

/// What resolving finds wrong in the skin: { cause, element, path, subject, message }.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub cause: String,
    pub element: String,
    pub path: String,
    pub subject: String,
    pub message: String,
}

fn is_nothing(v: &Value) -> bool {
    match v {
        Value::Undefined | Value::Null => true,
        Value::Str(s) => s.is_empty(),
        Value::Arr(a) => a.is_empty(),
        _ => false,
    }
}

/// `a === b` for a parameter's value and its default: equal primitives (a list or table default
/// is only ever the same object when the default itself was kept).
fn same_primitive(a: &Value, b: &Value) -> bool {
    a.strict_eq(b)
}

struct Env<'a> {
    values: &'a Obj,
    seen: &'a mut HashSet<String>,
    report: &'a mut dyn FnMut(Report),
    nodes: Vec<RNode>,
}

impl Env<'_> {
    fn report(&mut self, cause: &str, node: &Node, subject: &str, text: String) {
        let key = format!("{}|{cause}|{subject}", node.path);
        if !self.seen.insert(key) {
            return;
        }
        (self.report)(Report {
            cause: cause.into(),
            element: node.id.clone(),
            path: node.path.clone(),
            subject: subject.into(),
            message: text,
        });
    }
}

/// The parent's colour, background and depth as a child inherits them.
struct Inherit {
    index: Option<usize>,
    color: Value,
    background: Value,
    depth: usize,
}

fn resolve_node(node: &Node, scope: &Rc<Scope>, parent: &Inherit, env: &mut Env) -> usize {
    let s = match &node.vars {
        Some(v) => scope.child(Some(v)),
        None => scope.clone(),
    };
    let schema = &node.kind.schema;
    let mut p = Obj::new();
    for (k, def) in &node.params {
        let Some(sch) = lookup(schema, k) else {
            continue;
        };
        if is_structural(sch.ty) {
            continue;
        }
        let expr = match def {
            ParamDef::Lit(v) => {
                p.set(k.clone(), v.clone());
                continue;
            }
            ParamDef::Expr(e) => e,
        };
        let mut unknown = Vec::new();
        let v = resolve_param(expr, s.as_ref(), Some(env.seen), &mut |name| {
            unknown.push(name.to_string())
        });
        for name in unknown {
            env.report(
                "unknown-name",
                node,
                k,
                format!("parameter \"{k}\" reads \"${name}\", which nothing defines; its default is used"),
            );
        }
        let Some(v) = v else {
            p.set(k.clone(), sch.default.clone());
            continue;
        };
        if same_primitive(&v, &sch.default) {
            p.set(k.clone(), v);
            continue;
        }
        match check_value(sch, &v) {
            Some(c) => p.set(k.clone(), c),
            None => {
                p.set(k.clone(), sch.default.clone());
                let shown = json_stringify(&v, "").unwrap_or_else(|| "undefined".into());
                env.report(
                    "invalid-param",
                    node,
                    k,
                    format!(
                        "parameter \"{k}\" is {shown}, not {}; its default is used",
                        describe_allowed(sch)
                    ),
                );
            }
        }
    }
    let metric_id = node.metric.clone();
    let ty = metric_id.as_deref().and_then(metric).map(|m| m.kind);
    let mut value = match &metric_id {
        Some(m) => env.values.get(m).cloned().unwrap_or(Value::Undefined),
        None => Value::Undefined,
    };
    let mut empty = metric_id.is_some() && is_nothing(&value);
    if truthy(p.at("empty_when")) {
        empty = true;
    }
    let mut stand_in = None;
    let fill = p.at("empty").as_str().unwrap_or("");
    if metric_id.is_some()
        && is_nothing(&value)
        && (fill == "zero" || fill == "full")
        && !truthy(p.at("empty_when"))
    {
        // Drawn as if the value were 0 % or 100 %: there is something to show. The stand-in says
        // how the visual looks (full: a bar filled to its end, every glyph of a meter lit),
        // whatever `invert` says.
        value = Value::Num(if fill == "full" { 100.0 } else { 0.0 });
        stand_in = Some(if fill == "full" { "full" } else { "zero" });
        empty = false;
    }
    let color = match p.at("color") {
        Value::Undefined | Value::Null => parent.color.clone(),
        c => c.clone(),
    };
    let background = match p.at("background") {
        Value::Undefined | Value::Null => parent.background.clone(),
        b => b.clone(),
    };
    let depth = if parent.index.is_some() {
        parent.depth + 1
    } else {
        0
    };
    let index = env.nodes.len();
    // A container with a surface (a box's fill) draws its children on it.
    let surface = node.kind.surface(&p);
    env.nodes.push(RNode {
        id: node.id.clone(),
        path: node.path.clone(),
        kind: node.kind,
        p,
        scope: s.clone(),
        metric: metric_id,
        ty,
        value,
        empty,
        stand_in,
        color: color.clone(),
        background: background.clone(),
        parent: parent.index,
        depth,
        kids: Vec::new(),
        places: Vec::new(),
        cases: Vec::new(),
        mode: Mode::Normal,
        dropped: false,
        deco: 0.0,
        deco_prev: 0.0,
        case_idx: 0,
        case_prev: 0,
        centre_gives: false,
        when_room: None,
        m: None,
        f: None,
        ft: None,
    });
    let me = Inherit {
        index: Some(index),
        color: color.clone(),
        background: background.clone(),
        depth,
    };
    let inner = Inherit {
        index: Some(index),
        color,
        background: surface.unwrap_or(background),
        depth,
    };
    let kids: Vec<usize> = node
        .children
        .iter()
        .map(|c| resolve_node(c, &s, &inner, env))
        .collect();
    let places: Vec<(String, usize)> = node
        .places
        .iter()
        .map(|(k, c)| (k.clone(), resolve_node(c, &s, &me, env)))
        .collect();
    let cases: Vec<RCase> = node
        .cases
        .iter()
        .map(|c| RCase {
            when: c.when.clone(),
            r: resolve_node(&c.node, &s, &me, env),
        })
        .collect();
    if node.kind.container {
        // A container has nothing to show when nothing under it has.
        let under: Vec<usize> = if node.kind.holds == crate::nodes::Holds::Cases {
            cases.iter().map(|c| c.r).collect()
        } else {
            kids.iter()
                .copied()
                .chain(places.iter().map(|(_, k)| *k))
                .collect()
        };
        let all_empty = under.iter().all(|&k| env.nodes[k].empty);
        let r = &mut env.nodes[index];
        r.empty = truthy(r.p.at("empty_when")) || all_empty;
    }
    let r = &mut env.nodes[index];
    r.kids = kids;
    r.places = places;
    r.cases = cases;
    index
}

/// Resolves a skin entry's tree. `scope` is the render's variable scope, `values` the session's
/// metric values. Warnings found while resolving go to `report`, each once per render.
pub fn resolve_tree(
    root: &Node,
    scope: &Rc<Scope>,
    values: &Obj,
    report: &mut dyn FnMut(Report),
) -> Tree {
    let mut seen = HashSet::new();
    let mut env = Env {
        values,
        seen: &mut seen,
        report,
        nodes: Vec::new(),
    };
    let top = Inherit {
        index: None,
        color: Value::Null,
        background: Value::Null,
        depth: 0,
    };
    resolve_node(root, scope, &top, &mut env);
    Tree { nodes: env.nodes }
}
