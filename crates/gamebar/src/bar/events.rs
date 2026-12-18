//! The mod's events, as lines of the session's journal in memory.
//!
//! The mod forwards Claude Code's hook events as `event` lines (`{"type": "event", "name":
//! "PreToolUse", "ev": {...}}`). Each becomes the line 3.x's hook appends to the journal,
//! `{"name", "ev", "ts"}`, with `ev` cut down to the fields the fold reads, as the hook cuts it
//! (`src/hook.js`, `slim`): a write tool's input carries the whole file body, which the journal
//! never keeps. The render folds the journal into the session's state as it folds 3.x's.

use serde_json::{Map, Value, json};

use gamebar_core::metrics::journal::{WRITE_TOOLS, base};

/// The fields of an event the fold reads, as 3.x's hook keeps them.
pub fn slim(ev: &Value) -> Value {
    let ti = &ev["tool_input"];
    let tool = ev["tool_name"].as_str().unwrap_or_default();
    let tool_input = if tool == "TaskUpdate" {
        json!({ "taskId": ti["taskId"], "status": ti["status"] })
    } else if tool == "Agent" {
        json!({ "subagent_type": ti["subagent_type"], "description": ti["description"] })
    } else if truthy(&ti["subject"]) {
        json!({ "subject": ti["subject"] })
    } else {
        Value::Null
    };
    let mut out = Map::new();
    let mut keep = |k: &str, v: &Value| {
        if !v.is_null() {
            out.insert(k.to_owned(), v.clone());
        }
    };
    keep("tool_name", &ev["tool_name"]);
    keep("tool_input", &tool_input);
    for k in [
        "agent_id",
        "agent_type",
        "task_id",
        "task_title",
        "task_subject",
        "subject",
        "title",
        "permission_mode",
    ] {
        keep(k, &ev[k]);
    }
    Value::Object(out)
}

/// JavaScript's truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// The journal line of an event `name` with the already slim `ev`, at `ts` seconds since the epoch.
pub fn journal_line(name: &str, ev: &Value, ts: f64) -> Vec<u8> {
    let mut text = json!({ "name": name, "ev": ev, "ts": ts }).to_string();
    text.push('\n');
    text.into_bytes()
}

/// Whether event `name` calls for a git probe, as 3.x's hook decides it: the session's start, the
/// end of a turn, and a write tool done.
pub fn wants_git(name: &str, ev: &Value) -> bool {
    match name {
        "SessionStart" | "Stop" => true,
        "PostToolUse" => {
            let tool = base(ev["tool_name"].as_str().unwrap_or_default());
            WRITE_TOOLS.contains(&tool.as_str())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_keeps_only_what_the_fold_reads() {
        let write = json!({
            "tool_name": "Write",
            "tool_input": { "file_path": "/x", "content": "a whole file" },
            "cwd": "/w", "session_id": "s", "agent_id": "a1",
        });
        assert_eq!(
            slim(&write),
            json!({ "tool_name": "Write", "agent_id": "a1" })
        );
        let agent = json!({
            "tool_name": "Agent",
            "tool_input": { "subagent_type": "Explore", "description": "look", "prompt": "long" },
        });
        assert_eq!(
            slim(&agent)["tool_input"],
            json!({ "subagent_type": "Explore", "description": "look" })
        );
        let update = json!({
            "tool_name": "TaskUpdate",
            "tool_input": { "taskId": "3", "status": "completed", "description": "x" },
        });
        assert_eq!(
            slim(&update)["tool_input"],
            json!({ "taskId": "3", "status": "completed" })
        );
        let created = json!({ "task_id": "7", "task_subject": "Do it", "permission_mode": "plan" });
        assert_eq!(slim(&created), created);
    }

    #[test]
    fn a_journal_line_is_one_line_as_the_hook_writes_it() {
        let line = String::from_utf8(journal_line("Stop", &json!({}), 12.5)).unwrap();
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.ends_with('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, json!({ "name": "Stop", "ev": {}, "ts": 12.5 }));
    }

    #[test]
    fn git_is_probed_at_the_start_at_each_turns_end_and_after_a_write() {
        let tool = |t: &str| json!({ "tool_name": t });
        assert!(wants_git("SessionStart", &json!({})));
        assert!(wants_git("Stop", &json!({})));
        assert!(wants_git("PostToolUse", &tool("Edit")));
        assert!(wants_git("PostToolUse", &tool("mcp__lean-ctx__ctx_shell")));
        assert!(!wants_git("PostToolUse", &tool("Read")));
        assert!(!wants_git("PreToolUse", &tool("Edit")));
    }
}
