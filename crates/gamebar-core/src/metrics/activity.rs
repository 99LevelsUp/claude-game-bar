//! Activity values from the folded session state: permission mode, the geiger counter, the
//! subagent and task lists, errors and the MSYS bash-flood gauge. Raw, like every metric value:
//! names and counts, no icons or colours.

use crate::js::{Obj, Value};

use super::journal::TASK_LINGER;
use super::ops::{entries_of, js_max, js_min, or, order_of};
use super::session::{clip, dur};

/// Must match the fold's window.
const GEIGER_WINDOW: f64 = 30.0;
const GEIGER_BINS: usize = 14;
const TASK_TEXT_CLIP: usize = 60;

const PERM_MODES: [&str; 4] = ["plan", "auto", "acceptEdits", "bypassPermissions"];

/// `TASK_ORDER[status]`: settled first, then in progress, then pending; NaN for anything else.
fn task_order(status: &Value) -> f64 {
    match status.as_str() {
        Some("completed" | "deleted") => 0.0,
        Some("in_progress") => 1.0,
        Some("pending") => 2.0,
        _ => f64::NAN,
    }
}

/// The activity values. `meta(id)` gives what Claude Code says about subagent `id`
/// (`{ description, finished }`, see `subagents`), or null.
pub fn activity_values(
    st: &Value,
    now: f64,
    mut meta: impl FnMut(&str) -> Result<Value, String>,
) -> Result<Obj, String> {
    let mut v = Obj::new();
    if let Some(mode) = st.get("mode").as_str()
        && PERM_MODES.contains(&mode)
    {
        v.set("model.permission", Value::str(mode));
    }
    if super::ops::has(st, "spans") {
        let binw = GEIGER_WINDOW / GEIGER_BINS as f64;
        let start0 = now - GEIGER_WINDOW;
        let mut series = [0.0f64; GEIGER_BINS];
        for span in st.get("spans").as_arr().map(Vec::as_slice).unwrap_or(&[]) {
            let (s0, e0) = (span.idx(0), span.idx(1));
            let e = if matches!(e0, Value::Null) {
                now
            } else {
                e0.to_number()
            };
            let s = js_max(s0.to_number(), start0);
            let e = js_min(e, now);
            if e <= s {
                continue;
            }
            let i0 = js_max(0.0, ((s - start0) / binw).floor());
            let i1 = js_min(
                (GEIGER_BINS - 1) as f64,
                ((e - start0) / binw - 1e-9).floor(),
            );
            let mut i = i0;
            while i <= i1 {
                let bs = start0 + i * binw;
                series[i as usize] += js_min(e, bs + binw) - js_max(s, bs);
                i += 1.0;
            }
        }
        v.set(
            "act.geiger",
            Value::Arr(
                series
                    .iter()
                    .map(|c| Value::Num(js_min(1.0, c / binw)))
                    .collect(),
            ),
        );
    }
    // The AGENTS and TASKS boxes (and their counts) are always shown, even empty. A subagent
    // Claude Code marks finished is left out, even if its SubagentStop was lost; its label is the
    // description of its own launch when Claude Code names it, else what the hooks matched.
    let mut agents: Vec<(Value, Value)> = Vec::new();
    for (id, a) in entries_of(&or(st.get("squad"), Value::Obj(Obj::new()))) {
        let m = meta(&id)?;
        agents.push((a, m));
    }
    agents.retain(|(_, m)| !(m.truthy() && m.get("finished").truthy()));
    agents.sort_by(|(a, _), (b, _)| {
        order_of(a.get("start").to_number() - b.get("start").to_number())
    });
    v.set("act.agents", Value::Num(agents.len() as f64));
    // Clipped generously: the box caps the width and the label scrolls.
    let subagents = agents
        .iter()
        .map(|(a, m)| {
            let described = if m.truthy() { m.get("description") } else { m };
            let label = [described, a.get("desc"), a.get("type")]
                .into_iter()
                .find(|x| x.truthy())
                .cloned()
                .unwrap_or_else(|| Value::str("agent"));
            Value::Arr(vec![
                Value::Str(clip(&label, 60)),
                Value::Str(dur(now - a.get("start").to_number())),
            ])
        })
        .collect();
    v.set("act.subagents", Value::Arr(subagents));

    let tasks: Vec<Value> = match st.get("tasks") {
        t if t.truthy() && t.type_of() == "object" => {
            entries_of(t).into_iter().map(|(_, x)| x).collect()
        }
        _ => Vec::new(),
    };
    // done/total: done = completed, total = done + open (pending, in_progress); deleted tasks
    // count in neither.
    let status_is = |t: &Value, s: &str| t.get("status").as_str() == Some(s);
    let open = tasks
        .iter()
        .filter(|t| status_is(t, "pending") || status_is(t, "in_progress"))
        .count();
    let done = tasks.iter().filter(|t| status_is(t, "completed")).count();
    v.set(
        "act.tasks",
        Value::Arr(vec![
            Value::Num(done as f64),
            Value::Num((done + open) as f64),
        ]),
    );
    // The list shows while anything is open and for TASK_LINGER seconds after the last change;
    // then it empties, but the count still covers every task of the session.
    let tasks_ts = or(st.get("tasks_ts"), Value::Num(0.0)).to_number();
    let show_list = open > 0 || now - tasks_ts <= TASK_LINGER;
    let mut ordered: Vec<Value> = if show_list {
        tasks
            .into_iter()
            .filter(|t| !t.get("cleaned").truthy())
            .collect()
    } else {
        Vec::new()
    };
    ordered.sort_by(|a, b| {
        let d = task_order(a.get("status")) - task_order(b.get("status"));
        let d = if super::ops::num_truthy(d) {
            d
        } else {
            a.get("ts").to_number() - b.get("ts").to_number()
        };
        order_of(d)
    });
    let list = ordered
        .iter()
        .map(|t| {
            let mut o = Obj::new();
            o.set("status", t.get("status").clone());
            o.set("text", Value::Str(clip(t.get("title"), TASK_TEXT_CLIP)));
            Value::Obj(o)
        })
        .collect();
    v.set("act.tasklist", Value::Arr(list));

    if super::ops::has(st, "errors") {
        v.set("act.errors", Value::Num(st.get("errors").to_number()));
    }
    // The MSYS bash-flood gauge: the live bash.exe count the async hook snapshotted (win32 only).
    let msys = st.get("msys");
    if msys.truthy()
        && let Some(n) = msys.get("n").as_num()
    {
        v.set("sys.zombies", Value::Num(n));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obj;

    fn values(st: &Value, now: f64) -> Obj {
        activity_values(st, now, |_| Ok(Value::Null)).unwrap()
    }

    fn task(title: &str, status: &str, ts: f64) -> Value {
        obj! { "title" => title, "status" => status, "ts" => ts }
    }

    #[test]
    fn the_task_list_and_counts() {
        let st = obj! {
            "tasks" => obj! {
                "a" => task("scaffold", "completed", 1.0),
                "b" => task("render", "deleted", 2.0),
                "c" => task("statusbar", "in_progress", 3.0),
                "d" => task("hook", "pending", 4.0),
            },
            "tasks_ts" => 5.0,
        };
        let v = values(&st, 1000.0);
        // done/total (total = done + pending + in_progress), deleted excluded
        assert_eq!(v.at("act.tasks").to_js_string(), "1,3");
        let list = v.at("act.tasklist").as_arr().unwrap();
        let statuses: Vec<&str> = list
            .iter()
            .map(|t| t.get("status").as_str().unwrap())
            .collect();
        // settled on top (completed, deleted), then in progress, then pending
        assert_eq!(statuses, ["completed", "deleted", "in_progress", "pending"]);
        for t in list {
            let keys: Vec<&String> = t.as_obj().unwrap().keys();
            assert_eq!(
                keys,
                ["status", "text"],
                "a status and a title, no mark or colour"
            );
        }

        // The list key is always there (the box is always visible).
        let settled =
            obj! { "tasks" => obj! { "a" => task("x", "completed", 1.0) }, "tasks_ts" => 5.0 };
        assert!(values(&settled, 5.0 + 999.0).has("act.tasklist"));

        // Empty state: the keys are there, with empty lists and zero counts.
        let empty = values(&obj! {}, 1000.0);
        assert!(empty.at("act.tasklist").as_arr().unwrap().is_empty());
        assert_eq!(empty.at("act.tasks").to_js_string(), "0,0");
        assert!(empty.at("act.subagents").as_arr().unwrap().is_empty());
        assert_eq!(empty.at("act.agents").as_num(), Some(0.0));

        // The whole agent list, not capped (the render caps it by height).
        let mut squad = Obj::new();
        for i in 0..7 {
            squad.set(
                format!("g{i}"),
                obj! { "type" => "explore", "start" => i as f64, "desc" => format!("agent {i}") },
            );
        }
        let v = values(&obj! { "squad" => Value::Obj(squad) }, 1000.0);
        assert_eq!(v.at("act.subagents").as_arr().unwrap().len(), 7);
    }

    #[test]
    fn the_geiger_counter_bins_the_run_spans() {
        let st = obj! {
            "spans" => Value::Arr(vec![
                Value::Arr(vec![Value::Num(975.0), Value::Num(980.0)]),
                Value::Arr(vec![Value::Num(995.0), Value::Null]),
            ]),
        };
        let v = values(&st, 1000.0);
        // What 3.x computes for the same spans, to the last bit.
        assert_eq!(
            crate::js::json_stringify(v.at("act.geiger"), "").unwrap(),
            concat!(
                "[0,0,0.6666666666666743,0.9999999999999849,0.6666666666666743,0,0,0,0,0,0,",
                "0.3333333333333106,0.9999999999999849,0.9999999999999849]"
            )
        );
    }
}
