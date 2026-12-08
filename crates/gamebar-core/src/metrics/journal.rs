//! The reducer of the HUD's session state: the fold of the hook journal. No spawns, no files.
//!
//! Hooks only append raw events to a per-session journal; the render folds that journal into a
//! checkpoint (see `tasks::load_state`). This module is the fold, with one state shape (spans,
//! squad, pending, tasks, tasks_ts, expr, ts, errors, mode, git, msys) every consumer reads.

use crate::host::Host;
use crate::js::{Obj, Value, json_parse};

use super::ops::{entries_of, js_add, nullish_or, or, order_of};
use super::wall_clock;

/// Seconds of tool-run history kept for the sparkline.
pub const GEIGER_WINDOW: f64 = 30.0;
/// An unclosed span is dropped after this (its Post was lost).
pub const MAX_RUN: f64 = 300.0;
/// A subagent can run far longer than one tool call, so the squad keeps one until its
/// SubagentStop or until Claude Code marks it finished (see `subagents`); this is only the
/// backstop for a Stop that never came.
pub const MAX_SUBAGENT: f64 = 6.0 * 3600.0;
/// Seconds the task list lingers after all tasks settle (the count stays).
pub const TASK_LINGER: f64 = 10.0;

pub const READ_TOOLS: [&str; 9] = [
    "Read",
    "Grep",
    "Glob",
    "ctx_read",
    "ctx_multi_read",
    "ctx_search",
    "ctx_semantic_search",
    "ctx_tree",
    "ctx_overview",
];
pub const WRITE_TOOLS: [&str; 7] = [
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Bash",
    "ctx_shell",
    "ctx_edit",
];

/// Every expression `expression` can return. The reaction and the games read this list.
pub const EXPRESSIONS: [&str; 5] = ["ouch", "kill", "evl", "tl", "tr"];

/// The tool's own name: an MCP tool's last `__` part.
pub fn base(tool: &str) -> String {
    if tool.starts_with("mcp__") {
        tool.split("__").last().unwrap_or("").to_string()
    } else {
        tool.to_string()
    }
}

/// A task event's subject: the exact key is not documented, so the likely ones are tried.
pub fn task_title(ev: &Value) -> Value {
    for k in ["task_title", "task_subject", "subject", "title"] {
        if ev.get(k).truthy() {
            return ev.get(k).clone();
        }
    }
    let ti = ev.get("tool_input");
    let sub = if ti.truthy() { ti.get("subject") } else { ti };
    or(sub, Value::str("task"))
}

/// The face expression an event shows, or None. A read tool looks left or right by the wall
/// clock's half second.
pub fn expression<H: Host + ?Sized>(
    host: &mut H,
    name: &str,
    tool: &Value,
) -> Result<Option<&'static str>, String> {
    let b = base(&tool.to_js_string());
    if ["PostToolUseFailure", "StopFailure", "PermissionDenied"].contains(&name) {
        return Ok(Some("ouch"));
    }
    if ["Stop", "TaskCompleted"].contains(&name) {
        return Ok(Some("evl"));
    }
    if name == "PostToolUse" {
        if READ_TOOLS.contains(&b.as_str()) {
            let half = ((wall_clock(host)? / 1000.0) * 2.0).floor();
            return Ok(Some(if half % 2.0 == 0.0 { "tl" } else { "tr" }));
        }
        if WRITE_TOOLS.contains(&b.as_str()) {
            return Ok(Some("kill"));
        }
    }
    Ok(None)
}

/// `st[k] ??= dflt`
fn default_key(st: &mut Obj, k: &str, dflt: Value) {
    if st.at(k).is_nullish() {
        st.set(k, dflt);
    }
}

/// `st[k]` as an array to change. (A state where it is no array cannot come from the fold; it is
/// replaced by an empty one.)
fn arr_mut<'a>(st: &'a mut Obj, k: &str) -> &'a mut Vec<Value> {
    if !matches!(st.at(k), Value::Arr(_)) {
        st.set(k, Value::Arr(Vec::new()));
    }
    match st.get_mut(k) {
        Some(Value::Arr(a)) => a,
        _ => unreachable!("set to an array above"),
    }
}

/// `st[k]` as an object to change, replaced by an empty one when it is no object.
fn obj_mut<'a>(st: &'a mut Obj, k: &str) -> &'a mut Obj {
    if !matches!(st.at(k), Value::Obj(_)) {
        st.set(k, Value::Obj(Obj::new()));
    }
    match st.get_mut(k) {
        Some(Value::Obj(o)) => o,
        _ => unreachable!("set to an object above"),
    }
}

/// One event's effect on the activity state: run spans, the squad, pending launches, tasks and
/// the error count.
pub fn fold_activity(st: &mut Obj, name: &str, ev: &Value, now: f64) {
    default_key(st, "spans", Value::Arr(Vec::new()));
    default_key(st, "squad", Value::Obj(Obj::new()));
    default_key(st, "pending", Value::Arr(Vec::new()));
    default_key(st, "tasks", Value::Obj(Obj::new())); // keyed map: id -> { title, status, ts }
    default_key(st, "errors", Value::Num(0.0));

    let tool = base(&or(ev.get("tool_name"), Value::str("")).to_js_string());
    if name == "PreToolUse" {
        arr_mut(st, "spans").push(Value::Arr(vec![Value::Num(now), Value::Null])); // open a run
        if tool == "Agent" {
            let ti = super::ops::or_empty(ev.get("tool_input"));
            let mut p = Obj::new();
            p.set("type", or(ti.get("subagent_type"), Value::str("")));
            p.set("desc", or(ti.get("description"), Value::str("")));
            p.set("ts", Value::Num(now));
            let pending = arr_mut(st, "pending");
            pending.push(Value::Obj(p));
            let kept: Vec<Value> = pending
                .iter()
                .filter(|p| now - p.get("ts").to_number() < 60.0)
                .cloned()
                .collect();
            let from = kept.len().saturating_sub(16);
            *pending = kept[from..].to_vec();
        }
    } else if ["PostToolUse", "PostToolUseFailure", "PermissionDenied"].contains(&name) {
        // close the most recent open span
        for span in arr_mut(st, "spans").iter_mut().rev() {
            if let Value::Arr(s) = span
                && s.len() > 1
                && matches!(s[1], Value::Null)
            {
                s[1] = Value::Num(now);
                break;
            }
        }
    }

    if ["PostToolUseFailure", "StopFailure", "PermissionDenied"].contains(&name) {
        let errors = js_add(st.at("errors"), &Value::Num(1.0));
        st.set("errors", errors);
    } else if name == "SubagentStart" {
        let aid = or(ev.get("agent_id"), Value::Num(now)).to_js_string();
        let atype = or(ev.get("agent_type"), Value::str("agent"));
        let mut desc = Value::str("");
        // FIFO match of the launch by agent type; a launch that names no type starts a
        // general-purpose agent. Only the fallback: the render takes the label from Claude Code's
        // own record of the subagent when there is one.
        let general = atype.as_str() == Some("general-purpose");
        let pending = arr_mut(st, "pending");
        if let Some(i) = pending.iter().position(|p| {
            p.get("type").strict_eq(&atype) || (p.get("type").as_str() == Some("") && general)
        }) {
            desc = pending[i].get("desc").clone();
            pending.remove(i);
        }
        let mut a = Obj::new();
        a.set("type", atype);
        a.set("start", Value::Num(now));
        a.set("desc", desc);
        obj_mut(st, "squad").set(aid, Value::Obj(a));
    } else if name == "SubagentStop" {
        let aid = or(ev.get("agent_id"), Value::str("")).to_js_string();
        obj_mut(st, "squad").remove(&aid);
    } else if name == "TaskCreated" {
        let id = nullish_or(ev.get("task_id"), Value::Num(now)).to_js_string();
        let mut t = Obj::new();
        t.set("title", task_title(ev));
        t.set("status", Value::str("pending"));
        t.set("ts", Value::Num(now));
        obj_mut(st, "tasks").set(id, Value::Obj(t));
        st.set("tasks_ts", Value::Num(now));
    } else if name == "TaskCompleted" {
        let id = nullish_or(ev.get("task_id"), Value::str("")).to_js_string();
        let tasks = obj_mut(st, "tasks");
        if tasks.at(&id).truthy() {
            if let Some(Value::Obj(t)) = tasks.get_mut(&id) {
                t.set("status", Value::str("completed"));
            }
        } else {
            let mut t = Obj::new();
            t.set("title", task_title(ev));
            t.set("status", Value::str("completed"));
            t.set("ts", Value::Num(now));
            tasks.set(id, Value::Obj(t));
        }
        st.set("tasks_ts", Value::Num(now));
    } else if name == "PostToolUse"
        && ev.get("tool_name").as_str() == Some("TaskUpdate")
        && ev.get("tool_input").truthy()
    {
        let ti = ev.get("tool_input");
        let id = nullish_or(ti.get("taskId"), Value::str("")).to_js_string();
        let s = ti.get("status");
        let known = ["pending", "in_progress", "completed", "deleted"]
            .iter()
            .any(|k| s.as_str() == Some(k));
        let tasks = obj_mut(st, "tasks");
        if !id.is_empty() && tasks.at(&id).truthy() && known {
            if let Some(Value::Obj(t)) = tasks.get_mut(&id) {
                t.set("status", s.clone());
            }
            st.set("tasks_ts", Value::Num(now));
        }
    }

    // prune: closed spans out of the window, orphaned open spans
    let win = now - GEIGER_WINDOW;
    let spans = arr_mut(st, "spans");
    spans.retain(|s| {
        if matches!(s.idx(1), Value::Null) {
            s.idx(0).to_number() >= now - MAX_RUN
        } else {
            s.idx(1).to_number() >= win
        }
    });
    let squad: Obj = entries_of(st.at("squad"))
        .into_iter()
        .filter(|(_, v)| now - v.get("start").to_number() < MAX_SUBAGENT)
        .collect();
    st.set("squad", Value::Obj(squad));
    // Tasks are never pruned here: the count covers the whole session. Only the task list hides
    // once everything has settled (TASK_LINGER, see `activity`).
}

/// One full event fold: activity, face expression, permission mode, git and MSYS snapshots.
pub fn fold_event<H: Host + ?Sized>(
    host: &mut H,
    st: &mut Obj,
    name: &str,
    ev: &Value,
    now: f64,
) -> Result<(), String> {
    fold_activity(st, name, ev, now);
    let tool = or(ev.get("tool_name"), Value::str(""));
    if let Some(expr) = expression(host, name, &tool)? {
        st.set("expr", Value::str(expr));
        st.set("ts", Value::Num(now));
    }
    if ev.get("permission_mode").truthy() {
        st.set("mode", ev.get("permission_mode").clone());
    }
    if name == "git" && ev.get("git").truthy() {
        st.set("git", ev.get("git").clone()); // { br, lr, st, cwd } or { cwd } when no repo
    }
    if name == "msys" && ev.get("msys").truthy() {
        st.set("msys", ev.get("msys").clone()); // { n }: the live bash.exe count (win32 only)
    }
    Ok(())
}

/// Folds a batch of journal lines (each `{ name, ev, ts }`) into `st`, sorted by `ts` first:
/// async hooks give no append-order guarantee, so a SubagentStop can land before its Start.
pub fn fold_batch<'a, H: Host + ?Sized>(
    host: &mut H,
    st: &mut Obj,
    lines: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let mut evs: Vec<Value> = Vec::new();
    for ln in lines {
        if ln.is_empty() {
            continue;
        }
        let Ok(o) = json_parse(ln) else { continue }; // torn or partial line
        if !o.truthy() || o.get("ts").as_num().is_none() || o.get("name").as_str().is_none() {
            continue;
        }
        evs.push(o);
    }
    evs.sort_by(|a, b| order_of(a.get("ts").to_number() - b.get("ts").to_number()));
    for o in &evs {
        let ev = super::ops::or_empty(o.get("ev"));
        let name = o.get("name").as_str().unwrap_or("").to_string();
        fold_event(host, st, &name, &ev, o.get("ts").to_number())?;
    }
    Ok(())
}
