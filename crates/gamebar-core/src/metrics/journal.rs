//! The reducer of the HUD's session state: the fold of the hook journal. No spawns, no files.
//!
//! Hooks only append raw events to a per-session journal; the render folds that journal into a
//! checkpoint (see `tasks::load_state`). This module is the fold, with one state shape (spans,
//! squad, pending, tasks, tasks_ts, expr, ts, errors, mode, git, msys) every consumer reads.

use serde_json::{Map, Value, json};

use crate::host::Host;
use crate::json::{id_text, is_set, num, num_text, parse, text};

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
pub fn task_title(ev: &Value) -> &str {
    ["task_title", "task_subject", "subject", "title"]
        .into_iter()
        .map(|k| text(&ev[k]))
        .chain([text(&ev["tool_input"]["subject"])])
        .find(|s| !s.is_empty())
        .unwrap_or("task")
}

/// The face expression an event shows, or None. A read tool looks left or right by the wall
/// clock's half second.
pub fn expression<H: Host + ?Sized>(
    host: &mut H,
    name: &str,
    tool: &str,
) -> Result<Option<&'static str>, String> {
    let b = base(tool);
    Ok(match name {
        "PostToolUseFailure" | "StopFailure" | "PermissionDenied" => Some("ouch"),
        "Stop" | "TaskCompleted" => Some("evl"),
        "PostToolUse" if READ_TOOLS.contains(&b.as_str()) => {
            let half = (wall_clock(host)? / 500.0).floor();
            Some(if half % 2.0 == 0.0 { "tl" } else { "tr" })
        }
        "PostToolUse" if WRITE_TOOLS.contains(&b.as_str()) => Some("kill"),
        _ => None,
    })
}

/// `st[k]` as an array to change, replaced by an empty one when it is none.
fn arr_mut<'a>(st: &'a mut Map<String, Value>, k: &str) -> &'a mut Vec<Value> {
    let v = st.entry(k).or_insert(Value::Null);
    if !v.is_array() {
        *v = json!([]);
    }
    v.as_array_mut().expect("set to an array above")
}

/// `st[k]` as an object to change, replaced by an empty one when it is none.
fn obj_mut<'a>(st: &'a mut Map<String, Value>, k: &str) -> &'a mut Map<String, Value> {
    let v = st.entry(k).or_insert(Value::Null);
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("set to an object above")
}

/// One event's effect on the activity state: run spans, the squad, pending launches, tasks and
/// the error count.
pub fn fold_activity(st: &mut Map<String, Value>, name: &str, ev: &Value, now: f64) {
    arr_mut(st, "spans");
    obj_mut(st, "squad");
    arr_mut(st, "pending");
    obj_mut(st, "tasks"); // id -> { title, status, ts }
    let errors = st.get("errors").and_then(Value::as_f64).unwrap_or(0.0);
    st.insert("errors".into(), num(errors));

    let tool = base(text(&ev["tool_name"]));
    let input = &ev["tool_input"];
    let task = |status: &str| json!({ "title": task_title(ev), "status": status, "ts": num(now) });
    match name {
        "PreToolUse" => {
            arr_mut(st, "spans").push(json!([num(now), null])); // open a run
            if tool == "Agent" {
                let pending = arr_mut(st, "pending");
                pending.push(json!({
                    "type": text(&input["subagent_type"]),
                    "desc": text(&input["description"]),
                    "ts": num(now),
                }));
                pending.retain(|p| p["ts"].as_f64().is_some_and(|ts| now - ts < 60.0));
                let from = pending.len().saturating_sub(16);
                pending.drain(..from);
            }
        }
        "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => {
            let open = arr_mut(st, "spans")
                .iter_mut()
                .rev()
                .filter_map(Value::as_array_mut)
                .find(|s| s.len() > 1 && s[1].is_null());
            if let Some(span) = open {
                span[1] = num(now);
            }
        }
        _ => {}
    }

    match name {
        "PostToolUseFailure" | "StopFailure" | "PermissionDenied" => {
            st.insert("errors".into(), num(errors + 1.0));
        }
        "SubagentStart" => {
            let id = id_text(&ev["agent_id"]).filter(|id| !id.is_empty());
            let kind = Some(text(&ev["agent_type"])).filter(|k| !k.is_empty());
            let kind = kind.unwrap_or("agent");
            // FIFO match of the launch by agent type; a launch that names no type starts a
            // general-purpose agent. Only the fallback: the render takes the label from Claude
            // Code's own record of the subagent when there is one.
            let pending = arr_mut(st, "pending");
            let launch = pending.iter().position(|p| {
                let launched = text(&p["type"]);
                launched == kind || (launched.is_empty() && kind == "general-purpose")
            });
            let desc = launch.map(|i| pending.remove(i)["desc"].take());
            obj_mut(st, "squad").insert(
                id.unwrap_or_else(|| num_text(now)),
                json!({ "type": kind, "start": num(now), "desc": desc.unwrap_or_else(|| json!("")) }),
            );
        }
        "SubagentStop" => {
            let id = id_text(&ev["agent_id"]).unwrap_or_default();
            obj_mut(st, "squad").shift_remove(&id);
        }
        "TaskCreated" => {
            let id = id_text(&ev["task_id"]).unwrap_or_else(|| num_text(now));
            obj_mut(st, "tasks").insert(id, task("pending"));
            st.insert("tasks_ts".into(), num(now));
        }
        "TaskCompleted" => {
            let id = id_text(&ev["task_id"]).unwrap_or_default();
            match obj_mut(st, "tasks").get_mut(&id) {
                Some(Value::Object(t)) => {
                    t.insert("status".into(), json!("completed"));
                }
                _ => {
                    obj_mut(st, "tasks").insert(id, task("completed"));
                }
            }
            st.insert("tasks_ts".into(), num(now));
        }
        "PostToolUse" if ev["tool_name"] == "TaskUpdate" => {
            let id = id_text(&input["taskId"]).unwrap_or_default();
            let status = text(&input["status"]);
            if ["pending", "in_progress", "completed", "deleted"].contains(&status)
                && let Some(Value::Object(t)) = obj_mut(st, "tasks").get_mut(&id)
            {
                t.insert("status".into(), json!(status));
                st.insert("tasks_ts".into(), num(now));
            }
        }
        _ => {}
    }

    arr_mut(st, "spans").retain(|s| match s[1].as_f64() {
        Some(end) => end >= now - GEIGER_WINDOW,
        None => s[0].as_f64().is_some_and(|start| start >= now - MAX_RUN),
    });
    obj_mut(st, "squad").retain(|_, a| a["start"].as_f64().is_some_and(|s| now - s < MAX_SUBAGENT));
    // Tasks are never pruned here: the count covers the whole session. Only the task list hides
    // once everything has settled (TASK_LINGER, see `activity`).
}

/// One full event fold: activity, face expression, permission mode, git and MSYS snapshots.
pub fn fold_event<H: Host + ?Sized>(
    host: &mut H,
    st: &mut Map<String, Value>,
    name: &str,
    ev: &Value,
    now: f64,
) -> Result<(), String> {
    fold_activity(st, name, ev, now);
    if let Some(expr) = expression(host, name, text(&ev["tool_name"]))? {
        st.insert("expr".into(), json!(expr));
        st.insert("ts".into(), num(now));
    }
    if is_set(&ev["permission_mode"]) {
        st.insert("mode".into(), ev["permission_mode"].clone());
    }
    // git: { br, lr, st, cwd }, or { cwd } outside a repository. msys: { n }, the live bash.exe
    // count (Windows only).
    for snapshot in ["git", "msys"] {
        if name == snapshot && is_set(&ev[snapshot]) {
            st.insert(snapshot.into(), ev[snapshot].clone());
        }
    }
    Ok(())
}

/// Folds a batch of journal lines (each `{ name, ev, ts }`) into `st`, sorted by `ts` first:
/// async hooks give no append-order guarantee, so a SubagentStop can land before its Start.
pub fn fold_batch<'a, H: Host + ?Sized>(
    host: &mut H,
    st: &mut Map<String, Value>,
    lines: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let mut evs: Vec<(f64, Value)> = lines
        .into_iter()
        .filter_map(parse) // a torn or partial line is skipped
        .filter(|o| o["name"].is_string())
        .filter_map(|o| Some((o["ts"].as_f64()?, o)))
        .collect();
    evs.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    for (ts, o) in &evs {
        fold_event(host, st, text(&o["name"]), &o["ev"], *ts)?;
    }
    Ok(())
}
