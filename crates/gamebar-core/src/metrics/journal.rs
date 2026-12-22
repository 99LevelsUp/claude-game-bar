//! The reducer of the HUD's session state: the fold of the event journal. No spawns, no files.
//!
//! The bar appends raw events to a per-session journal; the render folds that journal into a
//! checkpoint (see `tasks::load_state`). This module is the fold, with one state shape (calls,
//! squad, pending, tasks, tasks_ts, expr, ts, errors, mode) every consumer reads.

use serde_json::{Map, Value, json};

use crate::host::Host;
use crate::json::{id_text, is_set, num, num_text, parse, text};

use super::wall_clock;

/// Seconds the start of a tool call is kept. Only the last second's calls are counted, but an event
/// can be a second newer than the frame that counts.
const CALLS_KEPT: f64 = 5.0;
/// The most starts kept.
const MAX_CALLS: usize = 1000;
/// A subagent can run far longer than one tool call, so the squad keeps one until its
/// SubagentStop or until Claude Code marks it finished (see `subagents`); this is only the
/// backstop for a Stop that never came.
pub const MAX_SUBAGENT: f64 = 6.0 * 3600.0;
/// The most subagents kept.
const MAX_SQUAD: usize = 1000;
/// The most tasks kept, in the folded state and in the list.
pub const MAX_TASKS: usize = 1000;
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

/// Every expression `expression` can return.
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

/// Is a task with this status over?
pub fn is_settled(status: &str) -> bool {
    matches!(status, "completed" | "deleted")
}

/// Makes room for one more entry of `n`: the first one `spare` picks goes, else the oldest.
fn make_room(map: &mut Map<String, Value>, n: usize, spare: impl Fn(&Value) -> bool) {
    while map.len() > n {
        let picked = map.iter().find(|(_, v)| spare(v)).or(map.iter().next());
        let Some(id) = picked.map(|(id, _)| id.clone()) else {
            return;
        };
        map.shift_remove(&id);
    }
}

fn keep_last(list: &mut Vec<Value>, n: usize) {
    list.drain(..list.len().saturating_sub(n));
}

/// One event's effect on the activity state: tool calls, the squad, pending launches, tasks and
/// the error count.
pub fn fold_activity(st: &mut Map<String, Value>, name: &str, ev: &Value, now: f64) {
    arr_mut(st, "calls"); // when each call started
    obj_mut(st, "squad");
    arr_mut(st, "pending");
    obj_mut(st, "tasks"); // id -> { title, status, ts, changed: when an event set the status }
    let errors = st.get("errors").and_then(Value::as_f64).unwrap_or(0.0);
    st.insert("errors".into(), num(errors));

    let tool = base(text(&ev["tool_name"]));
    let input = &ev["tool_input"];
    let task = |status: &str| json!({ "title": task_title(ev), "status": status, "ts": num(now) });
    match name {
        "PreToolUse" => {
            arr_mut(st, "calls").push(num(now));
            if tool == "Agent" {
                let pending = arr_mut(st, "pending");
                pending.push(json!({
                    "type": text(&input["subagent_type"]),
                    "desc": text(&input["description"]),
                    "ts": num(now),
                }));
                pending.retain(|p| p["ts"].as_f64().is_some_and(|ts| now - ts < 60.0));
                keep_last(pending, 16);
            }
        }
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
                    t.entry("title").or_insert_with(|| json!(task_title(ev)));
                    t.insert("status".into(), json!("completed"));
                    t.insert("changed".into(), num(now));
                }
                _ => {
                    let mut made = task("completed");
                    made["changed"] = num(now);
                    obj_mut(st, "tasks").insert(id, made);
                }
            }
            st.insert("tasks_ts".into(), num(now));
        }
        "PostToolUse" if ev["tool_name"] == "TaskUpdate" => {
            let id = id_text(&input["taskId"]).unwrap_or_default();
            let status = text(&input["status"]);
            if ["pending", "in_progress", "completed", "deleted"].contains(&status) {
                // One the journal did not see made has no title: its file gives it, and without
                // one it is not shown.
                let tasks = obj_mut(st, "tasks");
                let t = tasks.entry(id).or_insert_with(|| json!({ "ts": num(now) }));
                t["status"] = json!(status);
                t["changed"] = num(now);
                st.insert("tasks_ts".into(), num(now));
            }
        }
        _ => {}
    }

    let calls = arr_mut(st, "calls");
    calls.retain(|at| at.as_f64().is_some_and(|at| at >= now - CALLS_KEPT));
    keep_last(calls, MAX_CALLS);
    let squad = obj_mut(st, "squad");
    squad.retain(|_, a| a["start"].as_f64().is_some_and(|s| now - s < MAX_SUBAGENT));
    make_room(squad, MAX_SQUAD, |_| false);
    // Tasks do not age: the count covers the whole session. Only the task list hides once
    // everything has settled (TASK_LINGER, see `activity`).
    make_room(obj_mut(st, "tasks"), MAX_TASKS, |t| {
        is_settled(text(&t["status"]))
    });
}

/// One full event fold: activity, face expression, permission mode.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn call_at(st: &mut Map<String, Value>, ts: f64) {
        fold_activity(st, "PreToolUse", &json!({ "tool_name": "Read" }), ts);
    }

    #[test]
    fn the_starts_of_calls_are_bounded_in_age_and_count() {
        let mut st = Map::new();
        for ts in [100.0, 102.0, 106.0] {
            call_at(&mut st, ts);
        }
        assert_eq!(st["calls"], json!([102, 106]), "older than five seconds");
        for i in 0..10_000 {
            call_at(&mut st, 110.0 + f64::from(i) / 10_000.0);
        }
        let calls = st["calls"].as_array().unwrap();
        assert_eq!(calls.len(), 1000);
        assert_eq!(calls[999], json!(110.9999), "the newest are kept");
    }

    #[test]
    fn an_event_of_a_task_known_from_its_file_alone_is_kept() {
        let mut st = Map::new();
        fold_activity(&mut st, "TaskCompleted", &json!({ "task_id": 1 }), 100.0);
        let update = json!({
            "tool_name": "TaskUpdate",
            "tool_input": { "taskId": "2", "status": "completed" },
        });
        fold_activity(&mut st, "PostToolUse", &update, 100.0);
        let file = |ts: f64| json!({ "title": "made before", "status": "in_progress", "ts": ts });
        for (written, want) in [(90.0, "completed"), (110.0, "in_progress")] {
            let disk = json!({ "1": file(written), "2": file(written) });
            let st = Value::Object(st.clone());
            let merged = crate::metrics::tasks::merge_disk_tasks(st, &disk);
            for id in ["1", "2"] {
                let task = &merged["tasks"][id];
                assert_eq!(
                    (&task["status"], &task["title"]),
                    (&json!(want), &json!("made before"))
                );
            }
        }
    }

    #[test]
    fn a_task_known_from_an_update_alone_is_not_shown() {
        let mut st = Map::new();
        let update = json!({
            "tool_name": "TaskUpdate",
            "tool_input": { "taskId": "7", "status": "in_progress" },
        });
        fold_activity(&mut st, "PostToolUse", &update, 100.0);
        let shown = |disk: Value| {
            let st = crate::metrics::tasks::merge_disk_tasks(Value::Object(st.clone()), &disk);
            let v = crate::metrics::activity::activity_values(&st, 100.0, |_| Ok(None)).unwrap();
            let listed = v["tasks.list"].as_items().unwrap().len();
            (listed, v["tasks.progress"].clone())
        };
        let ratio = |done, total| crate::metrics::value::MetricValue::Ratio { done, total };
        assert_eq!(shown(Value::Null), (0, ratio(0.0, 0.0)));
        assert_eq!(shown(json!({})), (0, ratio(0.0, 0.0)));
        // One whose file was cleaned up is finished, and its title is gone.
        let cleaned =
            json!({ "title": "task", "status": "completed", "ts": 90.0, "cleaned": true });
        assert_eq!(shown(json!({ "7": cleaned })), (0, ratio(1.0, 1.0)));
        // Its completion brings the title.
        let completed = json!({ "task_id": "7", "task_subject": "Deploy" });
        fold_activity(&mut st, "TaskCompleted", &completed, 130.0);
        assert_eq!(st["tasks"]["7"]["title"], "Deploy");
        assert_eq!(st["tasks"]["7"]["ts"], num(100.0), "its place in the list");
        assert_eq!(st["tasks"]["7"]["status"], "completed");
    }

    #[test]
    fn tasks_and_subagents_are_bounded_in_count() {
        let mut st = Map::new();
        let mut fold = |name: &str, ev: Value| fold_activity(&mut st, name, &ev, 100.0);
        for i in 0..1000 {
            fold("TaskCreated", json!({ "task_id": i }));
            fold("SubagentStart", json!({ "agent_id": format!("a{i}") }));
        }
        fold("TaskCompleted", json!({ "task_id": 5 }));
        for i in 1000..1002 {
            fold("TaskCreated", json!({ "task_id": i }));
            fold("SubagentStart", json!({ "agent_id": format!("a{i}") }));
        }
        let ids = |k: &str| -> Vec<String> { st[k].as_object().unwrap().keys().cloned().collect() };
        let tasks = ids("tasks");
        assert_eq!(tasks.len(), 1000);
        // The settled one went first, then the oldest open one.
        assert_eq!((tasks[0].as_str(), tasks[999].as_str()), ("1", "1001"));
        assert!(!tasks.contains(&"5".to_owned()));
        let squad = ids("squad");
        assert_eq!(squad.len(), 1000);
        assert_eq!((squad[0].as_str(), squad[999].as_str()), ("a2", "a1001"));
    }
}
