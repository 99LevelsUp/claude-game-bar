//! The metric catalogue: every key the metric producers emit, with a human name and the type of
//! value it carries. A skin binds metrics by these ids, and a visual says which value types it can
//! draw. A key a session does not report is absent from its values, never empty.
//!
//! The value types and the shape of a value of each:
//!   percent       a number from 0 to 100
//!   count         a whole number of 0 or more
//!   money         US dollars
//!   duration      seconds
//!   time          the local time of day, seconds since midnight
//!   ratio         [done, total]
//!   label         a short name (the skin gives its width)
//!   name          a long name, a string or { text, url } (url null when it does not link)
//!   enum          one of a known set of names (drawn as an icon)
//!   flags         [[flag, "on" | "off"]]
//!   counts        [[part, count]]
//!   items         a list of entries
//!   series        numbers from 0 to 1 over time, oldest first
//!   channels      numbers from 0 to 1 side by side
//!   conversation  a chat log; no producer emits one, a skin's script writes it

use crate::js::{Obj, Value};

pub const VALUE_TYPES: [&str; 15] = [
    "percent",
    "count",
    "money",
    "duration",
    "time",
    "ratio",
    "label",
    "name",
    "enum",
    "flags",
    "counts",
    "items",
    "series",
    "channels",
    "conversation",
];

/// One catalogued metric: its id, human name and value type.
pub struct Metric {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
}

const fn m(key: &'static str, name: &'static str, kind: &'static str) -> Metric {
    Metric { key, name, kind }
}

/// Every metric, in the catalogue's order.
pub const CATALOGUE: &[Metric] = &[
    m("model.name", "Model", "label"),
    m(
        "model.effort",
        "Effort level (low, medium, high, xhigh, max)",
        "enum",
    ),
    m("model.window", "Context window size", "label"),
    m("model.mode", "Thinking and fast mode", "flags"),
    m("model.style", "Output style", "enum"),
    m("model.permission", "Permission mode", "enum"),
    m("advisor.model", "Advisor model", "label"),
    m("model.family", "The Claude model family", "items"),
    m("context.hp", "Context window used", "percent"),
    m("ratelimit.5h", "5-hour usage limit used", "percent"),
    m("ratelimit.7d", "7-day usage limit used", "percent"),
    m(
        "usage.reset5h",
        "Seconds until the 5-hour limit resets",
        "duration",
    ),
    m(
        "usage.reset7d",
        "Seconds until the 7-day limit resets",
        "duration",
    ),
    m("health.headroom", "Usage headroom left", "percent"),
    m("cost.total", "Session cost in US dollars", "money"),
    m(
        "session.name",
        "Session name, or its id when unnamed",
        "name",
    ),
    m("session.title", "Session name", "name"),
    m("sys.session", "Session duration in seconds", "duration"),
    m("loc.cwd", "Project folder", "name"),
    m("loc.added", "Lines added", "count"),
    m("loc.removed", "Lines removed", "count"),
    m("git.branch", "Git branch", "name"),
    m("git.status", "Changed files", "count"),
    m("git.behind", "Commits behind upstream", "count"),
    m("git.ahead", "Commits ahead of upstream", "count"),
    m(
        "git.work",
        "Changed files and commits to pull or push",
        "counts",
    ),
    m("pr.state", "Pull request", "name"),
    m(
        "act.geiger",
        "Tool activity over the last 30 seconds",
        "series",
    ),
    m("act.agents", "Running subagents", "count"),
    m("act.subagents", "Running subagents and their time", "items"),
    m(
        "act.tasks",
        "Tasks done of all tasks: [done, total]",
        "ratio",
    ),
    m("act.tasklist", "Task list", "items"),
    m("act.errors", "Failed tool calls", "count"),
    m("sys.ram", "Memory used", "percent"),
    m("sys.cpu", "CPU used", "percent"),
    m("sys.cores", "CPU use per core", "channels"),
    m("sys.disk", "Disk used", "percent"),
    m(
        "sys.clock",
        "Local time of day in seconds since midnight",
        "time",
    ),
    m("sys.zombies", "Live bash processes (Windows)", "count"),
    m("save.leanctx", "Tokens saved by lean-ctx", "count"),
    m("save.lingua", "Tokens saved by LLMLingua", "count"),
    m(
        "save.leanctx.share",
        "Share of tokens saved by lean-ctx",
        "percent",
    ),
    m(
        "save.lingua.share",
        "Share of tokens saved by LLMLingua",
        "percent",
    ),
];

/// The catalogued metric `key`, or None.
pub fn metric(key: &str) -> Option<&'static Metric> {
    CATALOGUE.iter().find(|m| m.key == key)
}

/// The value type of the catalogued metric `key`, or None.
pub fn type_of(key: &str) -> Option<&'static str> {
    metric(key).map(|m| m.kind)
}

/// A type's empty value: what a blank bar shows before a session's first frame. A time of day,
/// an enum and a conversation have none that would not read as real.
fn empty(kind: &str) -> Option<Value> {
    Some(match kind {
        "percent" | "count" | "money" | "duration" => Value::Num(0.0),
        "ratio" => Value::Arr(vec![Value::Num(0.0), Value::Num(0.0)]),
        "label" | "name" => Value::str(""),
        "flags" | "counts" | "items" | "series" | "channels" => Value::Arr(vec![]),
        _ => return None,
    })
}

/// Every catalogued metric at its type's empty value, where the type has one.
pub fn blank_values() -> Obj {
    let mut out = Obj::new();
    for m in CATALOGUE {
        if let Some(v) = empty(m.kind) {
            out.set(m.key, v);
        }
    }
    out
}
