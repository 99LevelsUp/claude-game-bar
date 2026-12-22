//! Activity values from the folded session state: permission mode, the geiger counter, the
//! subagent and task lists, errors and the MSYS bash-flood gauge. Raw, like every metric value:
//! names and counts, no icons or colours.

use std::cmp::Ordering;

use serde_json::Value;

use crate::json::{is_set, text};

use super::journal::TASK_LINGER;
use super::session::clip;
use super::subagents::Meta;
use super::value::{Item, MetricValue, Values, put};

/// Must match the fold's window.
const GEIGER_WINDOW: f64 = 30.0;
const GEIGER_BINS: usize = 14;
const TEXT_CLIP: usize = 60;

const PERM_MODES: [&str; 4] = ["plan", "auto", "acceptEdits", "bypassPermissions"];

/// A task's place in the list: settled first, then in progress, then pending, then a status nobody
/// knows.
fn task_rank(status: &str) -> u8 {
    match status {
        "completed" | "deleted" => 0,
        "in_progress" => 1,
        "pending" => 2,
        _ => 3,
    }
}

/// The time in `field`; an entry without one sorts as the earliest.
fn by_time(a: &Value, b: &Value, field: &str) -> Ordering {
    let at = |v: &Value| v[field].as_f64().unwrap_or(0.0);
    at(a).total_cmp(&at(b))
}

fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}

/// The share of each of the last [`GEIGER_BINS`] slices of the window that tools ran in.
fn geiger(spans: &[Value], now: f64) -> Vec<f64> {
    let binw = GEIGER_WINDOW / GEIGER_BINS as f64;
    let start0 = now - GEIGER_WINDOW;
    let mut series = vec![0.0f64; GEIGER_BINS];
    for span in spans {
        let Some(start) = span[0].as_f64() else {
            continue;
        };
        let s = start.max(start0);
        let e = span[1].as_f64().unwrap_or(now).min(now); // no end: still running
        if e <= s {
            continue;
        }
        let first = ((s - start0) / binw).floor() as usize;
        let last = ((e - start0) / binw - 1e-9).floor() as usize;
        for (i, bin) in series.iter_mut().enumerate().take(last + 1).skip(first) {
            let bs = start0 + i as f64 * binw;
            *bin += e.min(bs + binw) - s.max(bs);
        }
    }
    series.into_iter().map(|c| (c / binw).min(1.0)).collect()
}

/// The activity values. `meta(id)` gives what Claude Code says about subagent `id` (see
/// `subagents`).
pub fn activity_values(
    st: &Value,
    now: f64,
    mut meta: impl FnMut(&str) -> Result<Option<Meta>, String>,
) -> Result<Values, String> {
    let mut v = Values::new();
    let mode = text(&st["mode"]);
    if PERM_MODES.contains(&mode) {
        v.insert("model.permission", MetricValue::Enum(mode.to_owned()));
    }
    if let Some(spans) = st["spans"].as_array() {
        v.insert("activity.tools", MetricValue::Series(geiger(spans, now)));
    }
    // The subagents and the tasks (and their counts) are always there, even empty. A subagent
    // Claude Code marks finished is left out, even if its SubagentStop was lost; its label is the
    // description of its own launch when Claude Code names it, else what the hooks matched.
    let mut agents: Vec<(&String, &Value, Option<Meta>)> = Vec::new();
    for (id, a) in entries(&st["squad"]) {
        let m = meta(id)?;
        if !m.as_ref().is_some_and(|m| m.finished) {
            agents.push((id, a, m));
        }
    }
    agents.sort_by(|(_, a, _), (_, b, _)| by_time(a, b, "start"));
    v.insert("agents.running", MetricValue::Count(agents.len() as f64));
    let subagents = agents
        .into_iter()
        .map(|(id, a, m)| {
            let described = m.and_then(|m| m.description).unwrap_or_default();
            let label = [described.as_str(), text(&a["desc"]), text(&a["type"])]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("agent");
            let mut fields = vec![("label", MetricValue::text(clip(label, TEXT_CLIP)))];
            if let Some(start) = a["start"].as_f64() {
                fields.push(("elapsed", MetricValue::Duration((now - start).max(0.0))));
            }
            Item {
                key: id.clone(),
                fields,
            }
        })
        .collect();
    v.insert("agents.list", MetricValue::Items(subagents));

    // done/total: done = completed, total = done + open (pending, in_progress); deleted tasks
    // count in neither.
    let mut tasks: Vec<(&String, &Value)> = entries(&st["tasks"]).collect();
    let having = |wanted: &[&str]| {
        let status = tasks.iter().map(|(_, t)| text(&t["status"]));
        status.filter(|s| wanted.contains(s)).count()
    };
    let open = having(&["pending", "in_progress"]);
    let done = having(&["completed"]);
    v.insert(
        "tasks.progress",
        MetricValue::Ratio {
            done: done as f64,
            total: (done + open) as f64,
        },
    );
    // The list shows while anything is open and for TASK_LINGER seconds after the last change;
    // then it empties, but the count still covers every task of the session.
    let tasks_ts = st["tasks_ts"].as_f64().unwrap_or(0.0);
    if open == 0 && now - tasks_ts > TASK_LINGER {
        tasks.clear();
    }
    tasks.retain(|(_, t)| !is_set(&t["cleaned"]));
    tasks.sort_by(|(_, a), (_, b)| {
        let rank = |t: &Value| task_rank(text(&t["status"]));
        rank(a).cmp(&rank(b)).then_with(|| by_time(a, b, "ts"))
    });
    let list = tasks
        .into_iter()
        .map(|(id, t)| Item {
            key: id.clone(),
            fields: vec![
                ("status", MetricValue::Enum(text(&t["status"]).to_owned())),
                (
                    "text",
                    MetricValue::text(clip(text(&t["title"]), TEXT_CLIP)),
                ),
            ],
        })
        .collect();
    v.insert("tasks.list", MetricValue::Items(list));

    put(
        &mut v,
        "activity.errors",
        MetricValue::Count,
        st["errors"].as_f64(),
    );
    // The live bash.exe count of the last snapshot (Windows only).
    put(
        &mut v,
        "system.gitbash",
        MetricValue::Count,
        st["msys"]["n"].as_f64(),
    );
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    fn values(st: &Value, now: f64) -> Values {
        activity_values(st, now, |_| Ok(None)).unwrap()
    }

    fn ratio(done: f64, total: f64) -> MetricValue {
        MetricValue::Ratio { done, total }
    }

    fn task(title: &str, status: &str, ts: f64) -> Value {
        json!({ "title": title, "status": status, "ts": ts })
    }

    #[test]
    fn the_task_list_and_counts() {
        let st = json!({
            "tasks": {
                "a": task("scaffold", "completed", 1.0),
                "b": task("render", "deleted", 2.0),
                "c": task("statusbar", "in_progress", 3.0),
                "d": task("hook", "pending", 4.0),
            },
            "tasks_ts": 5.0,
        });
        let v = values(&st, 1000.0);
        // done/total (total = done + pending + in_progress), deleted excluded
        assert_eq!(v["tasks.progress"], ratio(1.0, 3.0));
        let list = v["tasks.list"].as_items().unwrap();
        let statuses: Vec<&str> = list
            .iter()
            .map(|t| t.get("status").unwrap().as_text().unwrap())
            .collect();
        // settled on top (completed, deleted), then in progress, then pending
        assert_eq!(statuses, ["completed", "deleted", "in_progress", "pending"]);
        for t in list {
            let names: Vec<&str> = t.fields.iter().map(|(name, _)| *name).collect();
            assert_eq!(names, ["status", "text"], "no mark or colour");
        }

        // The list key is always there (the box is always visible).
        let settled = json!({ "tasks": { "a": task("x", "completed", 1.0) }, "tasks_ts": 5.0 });
        assert!(values(&settled, 5.0 + 999.0).contains_key("tasks.list"));

        // Empty state: the keys are there, with empty lists and zero counts.
        let empty = values(&json!({}), 1000.0);
        assert!(empty["tasks.list"].as_items().unwrap().is_empty());
        assert_eq!(empty["tasks.progress"], ratio(0.0, 0.0));
        assert!(empty["agents.list"].as_items().unwrap().is_empty());
        assert_eq!(empty["agents.running"].as_num(), Some(0.0));

        // The whole agent list, not capped (the render caps it by height).
        let mut squad = Map::new();
        for i in 0..7 {
            squad.insert(
                format!("g{i}"),
                json!({ "type": "explore", "start": i as f64, "desc": format!("agent {i}") }),
            );
        }
        let v = values(&json!({ "squad": Value::Object(squad) }), 1000.0);
        assert_eq!(v["agents.list"].as_items().unwrap().len(), 7);
    }

    /// The task list's statuses, titles in order.
    fn listed(st: &Value) -> Vec<String> {
        values(st, 1000.0)["tasks.list"]
            .as_items()
            .unwrap()
            .iter()
            .map(|t| t.get("text").unwrap().as_text().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn tasks_with_unknown_statuses_or_no_time_sort_without_panicking() {
        // Known statuses with times sort by status first, then time.
        let known = json!({
            "tasks": {
                "a": task("p2", "pending", 2.0),
                "b": task("p1", "pending", 1.0),
                "c": task("i", "in_progress", 9.0),
                "d": task("c3", "completed", 3.0),
                "e": task("d1", "deleted", 1.0),
            },
            "tasks_ts": 999.0,
        });
        assert_eq!(listed(&known), ["d1", "c3", "i", "p1", "p2"]);
        // A status nobody knows goes after the known ones, and a missing time counts as 0.
        let odd = json!({
            "tasks": {
                "a": task("pending", "pending", 1.0),
                "b": task("weird", "blocked", 0.0),
                "c": task("done", "completed", 2.0),
                "d": { "title": "untimed", "status": "in_progress" },
                "e": { "title": "late", "status": "in_progress", "ts": 5.0 },
            },
            "tasks_ts": 999.0,
        });
        assert_eq!(
            listed(&odd),
            ["done", "untimed", "late", "pending", "weird"]
        );
        // Long enough for the full sort rather than the small-slice one.
        let mut many = Map::new();
        for i in 0..64 {
            let status = ["pending", "?", "completed", "in_progress"][i % 4];
            let mut t = json!({ "title": format!("t{i}"), "status": status });
            if i % 3 != 0 {
                t["ts"] = json!((i * 7 % 11) as f64);
            }
            many.insert(format!("k{i}"), t);
        }
        let st = json!({ "tasks": Value::Object(many), "tasks_ts": 999.0 });
        let list = values(&st, 1000.0);
        let statuses: Vec<String> = list["tasks.list"]
            .as_items()
            .unwrap()
            .iter()
            .map(|t| t.get("status").unwrap().as_text().unwrap().to_owned())
            .collect();
        assert!(
            statuses.iter().map(|s| task_rank(s)).is_sorted(),
            "{statuses:?}"
        );
    }

    #[test]
    fn agents_without_a_start_sort_as_starting_at_zero() {
        let squad = json!({
            "a": { "desc": "late", "start": 5.0 },
            "b": { "desc": "unstarted" },
            "c": { "desc": "early", "start": -1.0 },
            "d": { "desc": "zero", "start": 0.0 },
        });
        let v = values(&json!({ "squad": squad }), 1000.0);
        let labels: Vec<String> = v["agents.list"]
            .as_items()
            .unwrap()
            .iter()
            .map(|a| a.get("label").unwrap().as_text().unwrap().to_owned())
            .collect();
        assert_eq!(labels, ["early", "unstarted", "zero", "late"]);
    }

    #[test]
    fn the_geiger_counter_bins_the_run_spans() {
        let st = json!({
            "spans": Value::Array(vec![
                Value::Array(vec![json!(975.0), json!(980.0)]),
                Value::Array(vec![json!(995.0), Value::Null]),
            ]),
        });
        let v = values(&st, 1000.0);
        // The expected values for these spans, to the last bit.
        let (two, full) = (0.6666666666666743, 0.9999999999999849);
        let mut want = vec![0.0; GEIGER_BINS];
        want[2..5].copy_from_slice(&[two, full, two]);
        want[11..].copy_from_slice(&[0.3333333333333106, full, full]);
        assert_eq!(v["activity.tools"], MetricValue::Series(want));
    }
}
