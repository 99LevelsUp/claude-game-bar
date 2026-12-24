//! The session state: the hook journal folded into the checkpoint (`load_state`), and Claude
//! Code's on-disk task list laid over it (`tasks_dir`, `read_disk_tasks`, `merge_disk_tasks`).

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::dirs::{StatePaths, state_paths, write_atomic};
use crate::host::{Host, env_get, observe};
use crate::json::{id_text, is_set, num, parse, stringify, text};

use super::journal::{MAX_TASKS, fold_batch};

/// Claude Code keeps each session's task list on disk (`~/.claude/tasks/<list id>/<task id>.json`),
/// and that survives a reboot and `claude --resume`; the journal in the runtime directory does
/// not. The list id is `CLAUDE_CODE_TASK_LIST_ID` when set, otherwise the session id.
/// `GAMEBAR_TASKS_DIR` overrides the whole directory. None when there is no list directory.
pub fn tasks_dir<H: Host + ?Sized>(host: &H, session_id: &str) -> Option<String> {
    let set = |v: Option<String>| v.filter(|s| !s.is_empty());
    if let Some(dir) = set(env_get(host, "TASKS_DIR")) {
        return Some(dir);
    }
    let list_id =
        set(host.env("CLAUDE_CODE_TASK_LIST_ID")).or_else(|| set(Some(session_id.to_owned())))?;
    let home = set(host.env("CLAUDE_CONFIG_DIR"))
        .unwrap_or_else(|| host.paths().join(&[&host.home_dir(), ".claude"]));
    Some(host.paths().join(&[&home, "tasks", &list_id]))
}

/// The task list as `{ id: { title, status, ts } }`, null when there is none. It is outside the
/// bar's directories: a recorded render keeps what is read from it.
pub fn read_disk_tasks<H: Host + ?Sized>(host: &mut H, dir: Option<&str>) -> Result<Value, String> {
    observe(host, "tasks", |h| {
        Ok(dir
            .and_then(|dir| read_task_files(h, dir))
            .map_or(Value::Null, Value::Object))
    })
}

/// The most ids a high-water mark is believed for.
const MAX_MARK: u64 = 10_000;
/// The most bytes of a file that holds such a mark.
const MARK_FILE: u64 = 64;
/// The size of the largest task file that is read.
const MAX_TASK_FILE: u64 = 256 * 1024;

fn read_task_files<H: Host + ?Sized>(host: &mut H, dir: &str) -> Option<Map<String, Value>> {
    let entries = host.read_dir(dir).ok()?.into_iter();
    let mut stems: Vec<String> = entries
        .filter_map(|e| Some(e.name.strip_suffix(".json")?.to_owned()))
        .filter(|stem| !stem.starts_with('.'))
        .collect();
    // The ids count up, so of too many tasks the newest are read.
    stems.sort_by_key(|stem| stem.parse::<u64>().unwrap_or(u64::MAX));
    let older = stems.len().saturating_sub(MAX_TASKS);
    let mut unread: HashSet<String> = stems.drain(..older).collect();
    let mut out = Map::new();
    for stem in stems {
        let f = host.paths().join(&[dir, &format!("{stem}.json")]);
        let stat = host.stat(&f).ok().filter(|s| s.size <= MAX_TASK_FILE);
        // A half-written or foreign file is skipped.
        let read = stat.and_then(|s| Some((parse(&host.read_text(&f).ok()?)?, s)));
        let Some((t, stat)) = read.filter(|(t, _)| t.is_object()) else {
            unread.insert(stem);
            continue;
        };
        let first = |of: &[&str], dflt: &str| {
            let mut texts = of.iter().map(|k| text(&t[*k]));
            texts.find(|s| !s.is_empty()).unwrap_or(dflt).to_owned()
        };
        out.insert(
            id_text(&t["id"]).unwrap_or(stem),
            json!({
                "title": first(&["subject", "title"], "task"),
                "status": first(&["status"], "pending"),
                "ts": num(stat.mtime_ms / 1000.0),
            }),
        );
    }
    // Once every task is done, Claude Code deletes the task files and records the highest id it
    // handed out in .highwatermark (new tasks continue above it). Ids up to that mark with no file
    // were cleaned up as finished, so they count as completed; `cleaned` keeps them out of the
    // list, since their titles are gone.
    let f = host.paths().join(&[dir, ".highwatermark"]);
    if let Ok(stat) = host.stat(&f)
        && stat.size <= MARK_FILE
        && let Ok(mark) = host.read_text(&f)
    {
        let mark = mark.trim().parse::<u64>().unwrap_or(0).min(MAX_MARK);
        let ids = (1..=mark).map(|id| id.to_string());
        for id in ids.filter(|id| !unread.contains(id)) {
            out.entry(id).or_insert_with(|| {
                json!({
                    "title": "task",
                    "status": "completed",
                    "ts": num(stat.mtime_ms / 1000.0),
                    "cleaned": true,
                })
            });
        }
    }
    Some(in_id_order(out))
}

/// The tasks with the numbered ones first, by number: the order a directory lists its files in
/// (1, 10, 2) is not the order the tasks were made in.
fn in_id_order(tasks: Map<String, Value>) -> Map<String, Value> {
    let mut list: Vec<(String, Value)> = tasks.into_iter().collect();
    list.sort_by_key(|(id, _)| id.parse::<u64>().unwrap_or(u64::MAX));
    list.into_iter().collect()
}

/// Lays the on-disk task list over the folded state (a copy; the checkpoint is untouched). The newer
/// status wins: the task file's, or the one an event set after the file was written. A task the
/// journal saw deleted stays deleted. A cleaned-up task takes its title from the journal when the
/// journal still has it, and shows in the list again. Journal tasks with no file are kept as the
/// journal last saw them. From the journal the creation time is kept too, for a stable order.
pub fn merge_disk_tasks(mut st: Value, disk: &Value) -> Value {
    let Some(disk) = disk.as_object() else {
        return st;
    };
    let mut tasks = st["tasks"].as_object().cloned().unwrap_or_default();
    let mut latest = st["tasks_ts"].as_f64().unwrap_or(0.0);
    for (id, t) in disk {
        latest = latest.max(t["ts"].as_f64().unwrap_or(0.0));
        match tasks.get_mut(id) {
            Some(seen) if seen["status"] == "deleted" => {}
            Some(seen) if is_set(&t["cleaned"]) => {
                if seen["title"].is_string() {
                    seen["status"] = json!("completed");
                } else {
                    *seen = t.clone();
                }
            }
            Some(seen) => {
                let was = std::mem::replace(seen, t.clone());
                seen["ts"] = was["ts"].clone();
                if was["changed"].as_f64() > t["ts"].as_f64() {
                    seen["status"] = was["status"].clone();
                }
            }
            None => {
                tasks.insert(id.clone(), t.clone());
            }
        }
    }
    st["tasks"] = Value::Object(in_id_order(tasks));
    st["tasks_ts"] = num(latest);
    st
}

/// The size above which a journal that is folded whole is emptied.
const MAX_JOURNAL: u64 = 256 * 1024;

/// Folds the session's journal into its checkpoint and returns the folded state.
///
/// Only journal bytes past the stored offset are folded, so a long session never folds old events
/// twice. Invariant: the checkpoint's state always equals the fold of the journal up to its offset;
/// state and offset are written together, so the reducer's push and increment never double-count.
/// A journal past `MAX_JOURNAL` is emptied once all of it is folded: nothing appends to it during a
/// render, and the state it gave stays.
pub fn load_state<H: Host + ?Sized>(host: &mut H, session_id: &str) -> Result<Value, String> {
    let StatePaths {
        checkpoint,
        journal,
    } = state_paths(host, session_id);
    let size = host.stat(&journal).ok().map(|s| s.size); // None: no journal yet

    let fresh = || Map::from_iter([("offset".to_owned(), json!(0))]);
    let kept = host.read_text(&checkpoint).ok().and_then(|t| parse(&t));
    let mut st = match kept {
        Some(Value::Object(mut o)) => {
            if !o.get("offset").is_some_and(Value::is_number) {
                // an externally supplied state is current
                o.insert("offset".into(), json!(size.unwrap_or(0)));
            }
            o
        }
        // No checkpoint, or a corrupt one: recompute from what the journal still holds.
        _ => fresh(),
    };
    let Some(size) = size else {
        return Ok(Value::Object(st)); // no journal: the state stands as it is
    };

    let offset_of = |st: &Map<String, Value>| st["offset"].as_f64().unwrap_or(0.0).max(0.0) as u64;
    let mut offset = offset_of(&st);
    if offset > size {
        st = fresh(); // the journal was truncated or reset: recompute from 0
        offset = 0;
    }
    if size > offset {
        let bytes = host.read(&journal).unwrap_or_default();
        let end = (size as usize).min(bytes.len());
        let start = (offset as usize).min(end);
        let chunk = &bytes[start..end];
        // Complete lines only; a partial tail waits for its newline.
        if let Some(last_nl) = chunk.iter().rposition(|b| *b == b'\n') {
            let lines = String::from_utf8_lossy(&chunk[..last_nl]);
            fold_batch(host, &mut st, lines.split('\n'))?;
            st.insert("offset".into(), json!(offset + last_nl as u64 + 1));
        }
    }

    if size > MAX_JOURNAL && offset_of(&st) == size && host.write(&journal, b"").is_ok() {
        st.insert("offset".into(), json!(0));
    }

    // State and offset together, atomically.
    let st = Value::Object(st);
    let _ = write_atomic(host, &checkpoint, &stringify(&st));
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::activity::activity_values;
    use crate::metrics::journal::fold_batch;
    use crate::metrics::testhost::MemHost;
    use crate::metrics::value::MetricValue;

    const CHECKPOINT: &str = "/s/gamebar_x.json";
    const JOURNAL: &str = "/s/gamebar_x.json.jsonl";

    fn line(name: &str, ev: Value, ts: f64) -> String {
        stringify(&json!({ "name": name, "ev": ev, "ts": ts })) + "\n"
    }

    fn host() -> MemHost {
        let mut h = MemHost::new();
        h.set_env("GAMEBAR_RUNTIME_DIR", "/s");
        h
    }

    fn load(h: &mut MemHost) -> Value {
        load_state(h, "x").unwrap()
    }

    fn counts(st: &Value, now: f64) -> (f64, f64) {
        match activity_values(st, now, |_| Ok(None)).unwrap()["tasks.progress"] {
            MetricValue::Ratio { done, total } => (done, total),
            ref v => panic!("{v:?}"),
        }
    }

    #[test]
    fn of_too_many_task_files_the_newest_are_read_and_of_a_huge_one_nothing() {
        let mut h = host();
        for id in 1..=MAX_TASKS + 2 {
            h.put(&format!("/t/{id}.json"), r#"{"subject":"one"}"#);
        }
        let huge = format!("{{\"subject\":\"{}\"}}", "x".repeat(MAX_TASK_FILE as usize));
        h.put(&format!("/t/{}.json", MAX_TASKS + 2), &huge);
        // They are there, so the mark does not make them finished ones.
        h.put("/t/.highwatermark", "3");
        let read = read_disk_tasks(&mut h, Some("/t")).unwrap();
        let ids: Vec<&String> = read.as_object().unwrap().keys().collect();
        assert_eq!(ids.len(), MAX_TASKS - 1);
        assert_eq!(ids[0], "3");
        assert_eq!(*ids[ids.len() - 1], (MAX_TASKS + 1).to_string());
    }

    #[test]
    fn list_entries_keep_their_keys_through_the_checkpoint() {
        let mut h = host();
        for (id, ts) in [("10", 100.0), ("2", 101.0)] {
            let created = json!({ "task_id": id, "task_title": "same title" });
            h.append(JOURNAL, &line("TaskCreated", created, ts));
            let started = json!({ "agent_id": format!("a{id}"), "agent_type": "Explore" });
            h.append(JOURNAL, &line("SubagentStart", started, ts));
        }
        let keys = |st: &Value, metric: &str| -> Vec<String> {
            let v = activity_values(st, 102.0, |_| Ok(None)).unwrap();
            let items = v[metric].as_items().unwrap();
            items.iter().map(|i| i.key.clone()).collect()
        };
        load(&mut h);
        let kept = load(&mut h); // nothing new: the checkpoint as written
        assert_eq!(keys(&kept, "tasks.list"), ["10", "2"]);
        assert_eq!(keys(&kept, "agents.list"), ["a10", "a2"]);
    }

    #[test]
    fn the_journal_folds_into_the_checkpoint_incrementally() {
        let mut h = host();
        let created = json!({ "task_id": "t1", "task_title": "scaffold" });
        h.append(JOURNAL, &line("TaskCreated", created, 100.0));
        let st = load(&mut h);
        assert_eq!(st["tasks"]["t1"]["status"].as_str(), Some("pending"));
        let off1 = st["offset"].as_f64().unwrap();
        assert!(off1 > 0.0, "the offset moves past the folded bytes");
        let cp = parse(&h.text(CHECKPOINT).unwrap()).unwrap();
        assert_eq!(cp["offset"].as_f64(), Some(off1));
        assert!(
            cp["tasks"]["t1"].is_object(),
            "state and offset are kept together"
        );

        // A second render folds only the new line.
        let done = json!({ "task_id": "t1" });
        h.append(JOURNAL, &line("TaskCompleted", done, 200.0));
        let st = load(&mut h);
        assert_eq!(st["tasks"]["t1"]["status"].as_str(), Some("completed"));
        assert!(st["offset"].as_f64().unwrap() > off1);

        // Events before the stored offset are never read again.
        let size = h.text(JOURNAL).unwrap().len() as f64;
        let seeded = json!({ "offset": size, "errors": 5.0 });
        h.put(CHECKPOINT, &stringify(&seeded));
        h.append(JOURNAL, &line("PostToolUseFailure", json!({}), 300.0));
        let st = load(&mut h);
        assert_eq!(st["errors"].as_f64(), Some(6.0));
        assert!(
            !st["tasks"]["t1"].is_object(),
            "the tasks before the offset are not folded again"
        );

        // A partial last line waits for its newline.
        let before = load(&mut h)["offset"].as_f64().unwrap();
        let partial = line("PostToolUseFailure", json!({}), 400.0);
        h.append(JOURNAL, partial.trim_end());
        assert_eq!(load(&mut h)["offset"].as_f64(), Some(before));
        h.append(JOURNAL, "\n");
        assert_eq!(load(&mut h)["errors"].as_f64(), Some(7.0));
    }

    #[test]
    fn a_batch_folds_in_time_order() {
        let mut h = MemHost::new();
        let mut st = Map::new();
        let stop = line("SubagentStop", json!({ "agent_id": "a1" }), 50.0);
        let start_ev = json!({ "agent_id": "a1", "agent_type": "x" });
        let start = line("SubagentStart", start_ev, 40.0);
        fold_batch(&mut h, &mut st, [stop.trim_end(), start.trim_end()]).unwrap();
        assert!(
            st["squad"].as_object().unwrap().is_empty(),
            "no ghost agent"
        );
    }

    #[test]
    fn a_corrupt_checkpoint_folds_the_whole_journal_once() {
        let mut h = host();
        h.append(JOURNAL, &line("PostToolUseFailure", json!({}), 10.0));
        h.append(JOURNAL, &line("PostToolUseFailure", json!({}), 20.0));
        h.put(CHECKPOINT, "{ this is not valid json");
        assert_eq!(load(&mut h)["errors"].as_f64(), Some(2.0));
    }

    #[test]
    fn task_create_update_and_complete_fold_into_the_counts() {
        let mut h = host();
        let update = |id: &str, status: &str, ts: f64| {
            let input = json!({ "taskId": id, "status": status });
            line(
                "PostToolUse",
                json!({ "tool_name": "TaskUpdate", "tool_input": input }),
                ts,
            )
        };
        let created = |id: &str, key: &str, title: &str, ts: f64| {
            line("TaskCreated", json!({ "task_id": id, (key): title }), ts)
        };
        for l in [
            created("1", "task_title", "scaffold", 100.0),
            created("2", "task_subject", "render", 101.0),
            created("3", "subject", "hook", 102.0),
            update("1", "in_progress", 103.0),
            update("2", "deleted", 104.0),
            update("3", "bogus", 105.0),
            line("TaskCompleted", json!({ "task_id": "1" }), 106.0),
        ] {
            h.append(JOURNAL, &l);
        }
        let st = load(&mut h);
        let tasks = &st["tasks"];
        assert_eq!(tasks["1"]["status"].as_str(), Some("completed"));
        assert_eq!(tasks["2"]["status"].as_str(), Some("deleted"));
        assert_eq!(tasks["3"]["status"].as_str(), Some("pending"));
        assert_eq!(tasks["2"]["title"].as_str(), Some("render"));
        assert_eq!(st["tasks_ts"].as_f64(), Some(106.0));
        assert_eq!(st["expr"].as_str(), Some("evl"));
        // done 1 (task 1), open 1 (task 3), the deleted one in neither
        assert_eq!(counts(&st, 200.0), (1.0, 2.0));
        // The checkpoint as written: keys in the fold's order.
        let want = format!(
            concat!(
                r#"{{"offset":{},"calls":[],"squad":{{}},"pending":[],"tasks":{{"#,
                r#""1":{{"title":"scaffold","status":"completed","ts":100,"changed":106}},"#,
                r#""2":{{"title":"render","status":"deleted","ts":101,"changed":104}},"#,
                r#""3":{{"title":"hook","status":"pending","ts":102}}}},"#,
                r#""errors":0,"tasks_ts":106,"expr":"evl","ts":106}}"#
            ),
            h.text(JOURNAL).unwrap().len()
        );
        assert_eq!(h.text(CHECKPOINT).unwrap(), want);
    }

    #[test]
    fn a_journal_cut_below_the_offset_folds_from_its_start() {
        let mut h = host();
        h.append(JOURNAL, &line("PostToolUseFailure", json!({}), 10.0));
        h.append(JOURNAL, &line("PostToolUseFailure", json!({}), 20.0));
        assert_eq!(load(&mut h)["errors"].as_f64(), Some(2.0));
        // SessionStart truncates the journal; one new event follows.
        h.put(JOURNAL, &line("PostToolUseFailure", json!({}), 30.0));
        let st = load(&mut h);
        assert_eq!(st["errors"].as_f64(), Some(1.0), "the fold starts again");
        assert_eq!(
            st["offset"].as_f64(),
            Some(h.text(JOURNAL).unwrap().len() as f64)
        );
    }

    #[test]
    fn a_long_sessions_journal_is_bounded_and_its_counts_stay() {
        let mut h = host();
        let mut longest = 0;
        for i in 0..100 {
            for j in 0..100 {
                let ts = f64::from(i * 100 + j);
                let ev = json!({ "tool_name": "Bash", "task_id": ts, "task_subject": "a task" });
                let name = ["PostToolUseFailure", "TaskCreated"][j as usize % 2];
                h.append(JOURNAL, &line(name, ev, ts));
            }
            longest = longest.max(h.text(JOURNAL).unwrap().len() as u64);
            load(&mut h);
        }
        assert!(longest < MAX_JOURNAL + 20_000, "{longest}");
        let st = load(&mut h);
        assert_eq!(st["errors"].as_f64(), Some(5000.0));
        assert_eq!(st["tasks"].as_object().unwrap().len(), 1000);
        // A line still being written keeps the journal.
        h.put(JOURNAL, &" ".repeat(MAX_JOURNAL as usize + 1));
        load(&mut h);
        assert!(!h.text(JOURNAL).unwrap().is_empty());
    }

    #[test]
    fn a_read_tool_looks_by_the_wall_clock() {
        let mut h = host();
        h.clock_ms = 1_000_500.0; // an odd half second
        let ctx_read = json!({ "tool_name": "mcp__lean-ctx__ctx_read" });
        h.append(JOURNAL, &line("PostToolUse", ctx_read, 10.0));
        assert_eq!(load(&mut h)["expr"].as_str(), Some("tr"));
        h.clock_ms = 1_001_000.0;
        h.append(
            JOURNAL,
            &line("PostToolUse", json!({ "tool_name": "Read" }), 11.0),
        );
        assert_eq!(load(&mut h)["expr"].as_str(), Some("tl"));
        h.append(
            JOURNAL,
            &line("PostToolUse", json!({ "tool_name": "Bash" }), 12.0),
        );
        assert_eq!(load(&mut h)["expr"].as_str(), Some("kill"));
    }

    // --- Claude Code's on-disk task list ---

    fn task_file(h: &mut MemHost, dir: &str, id: &str, subject: &str, status: &str, mtime: f64) {
        let f = format!("{dir}/{id}.json");
        let body = json!({ "id": id, "subject": subject, "description": "", "status": status });
        h.put(&f, &stringify(&body));
        h.touch(&f, mtime);
    }

    fn task(title: &str, status: &str, ts: f64) -> Value {
        json!({ "title": title, "status": status, "ts": ts })
    }

    #[test]
    fn the_task_list_directory() {
        let mut h = MemHost::new();
        let s1 = "s1";
        h.set_env("GAMEBAR_TASKS_DIR", "/x/y");
        assert_eq!(tasks_dir(&h, s1).as_deref(), Some("/x/y"));
        h.unset_env("GAMEBAR_TASKS_DIR");
        h.set_env("CLAUDE_CONFIG_DIR", "/cfg");
        assert_eq!(tasks_dir(&h, s1).as_deref(), Some("/cfg/tasks/s1"));
        h.set_env("CLAUDE_CODE_TASK_LIST_ID", "shared");
        assert_eq!(tasks_dir(&h, s1).as_deref(), Some("/cfg/tasks/shared"));
        h.unset_env("CLAUDE_CODE_TASK_LIST_ID");
        h.unset_env("CLAUDE_CONFIG_DIR");
        assert_eq!(
            tasks_dir(&h, s1).as_deref(),
            Some("/home/u/.claude/tasks/s1")
        );
        assert_eq!(tasks_dir(&h, ""), None);
    }

    #[test]
    fn task_files_are_read_and_laid_over_the_journal() {
        let mut h = MemHost::new();
        let dir = "/tasks";
        let missing = read_disk_tasks(&mut h, Some("/tasks/missing")).unwrap();
        assert!(matches!(missing, Value::Null), "no directory: null");
        let now = 1_000_000.0;
        task_file(
            &mut h,
            dir,
            "1",
            "first",
            "pending",
            (now - 5000.0) * 1000.0,
        );
        task_file(
            &mut h,
            dir,
            "2",
            "second",
            "completed",
            (now - 4000.0) * 1000.0,
        );
        h.put("/tasks/.lock", "");
        h.put("/tasks/3.json", "{broken");
        let disk = read_disk_tasks(&mut h, Some(dir)).unwrap();
        let keys: Vec<&String> = disk.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["1", "2"], "without .lock and broken JSON");
        assert_eq!(disk["1"]["title"].as_str(), Some("first"));
        assert_eq!(disk["1"]["status"].as_str(), Some("pending"));
        assert_eq!(disk["1"]["ts"].as_f64(), Some(now - 5000.0));

        // After a reboot: an empty journal state, the open task still shows.
        let resumed = merge_disk_tasks(json!({ "offset": 0.0 }), &disk);
        assert_eq!(counts(&resumed, now), (1.0, 2.0));

        // The file's status wins over a stale journal one; the journal's creation time is kept.
        let st = json!({ "tasks": { "1": task("first", "pending", 10.0) }, "tasks_ts": 10.0 });
        let fresh = json!({ "1": task("first", "completed", now - 1.0) });
        let m = merge_disk_tasks(st.clone(), &fresh);
        let t1 = &m["tasks"]["1"];
        assert_eq!(t1["status"].as_str(), Some("completed"));
        assert_eq!(t1["ts"].as_f64(), Some(10.0));
        assert_eq!(st["tasks"]["1"]["status"].as_str(), Some("pending"));

        // An event after the file was read is newer than the file, one before it is not.
        for (changed, want) in [(now, "completed"), (now - 2.0, "in_progress")] {
            let mut seen = task("first", "completed", 10.0);
            seen["changed"] = json!(changed);
            let file = json!({ "1": task("renamed", "in_progress", now - 1.0) });
            let m = merge_disk_tasks(json!({ "tasks": { "1": seen } }), &file);
            assert_eq!(m["tasks"]["1"]["status"], want);
            assert_eq!(m["tasks"]["1"]["title"], "renamed");
        }

        // A task the journal saw deleted stays deleted.
        let gone = json!({ "tasks": { "9": task("gone", "deleted", 5.0) }, "tasks_ts": now });
        let d = merge_disk_tasks(gone, &disk);
        assert_eq!(d["tasks"]["9"]["status"].as_str(), Some("deleted"));

        // Settled and quiet: the list empties after the linger, the count keeps the task.
        let all = merge_disk_tasks(
            json!({}),
            &json!({ "1": task("a", "completed", now - 100.0) }),
        );
        let late = activity_values(&all, now, |_| Ok(None)).unwrap();
        assert_eq!(counts(&all, now), (1.0, 1.0));
        assert!(late["tasks.list"].as_items().unwrap().is_empty());
        let soon = activity_values(&all, now - 95.0, |_| Ok(None)).unwrap();
        assert_eq!(soon["tasks.list"].as_items().unwrap().len(), 1);

        let same = merge_disk_tasks(json!({ "a": 1.0 }), &Value::Null);
        assert_eq!(
            same["a"].as_f64(),
            Some(1.0),
            "no disk list: the state as it is"
        );

        // A journal task with no file is kept as the journal saw it.
        let journal_only = json!({ "tasks": { "7": task("j", "completed", 1.0) } });
        let kept = merge_disk_tasks(journal_only, &json!({}));
        assert_eq!(kept["tasks"]["7"]["status"].as_str(), Some("completed"));
    }

    #[test]
    fn a_task_whose_file_cannot_be_read_is_not_a_finished_one() {
        let mut h = MemHost::new();
        h.put("/hw/.highwatermark", "2");
        h.put("/hw/2.json", "{ half");
        let read = read_disk_tasks(&mut h, Some("/hw")).unwrap();
        assert!(read["1"]["cleaned"] == true);
        assert!(read["2"].is_null(), "{read}");
        h.put("/hw/.highwatermark", &format!("2{}", " ".repeat(64)));
        let read = read_disk_tasks(&mut h, Some("/hw")).unwrap();
        assert!(read["1"].is_null(), "a file that large holds no mark");
    }

    #[test]
    fn a_cleaned_up_list_counts_up_to_its_high_water_mark() {
        let mut h = MemHost::new();
        let now = 1_000_000.0;
        h.put("/hw/.highwatermark", "2");
        h.put("/hw/.lock", "");
        let new = json!({ "id": "3", "subject": "new", "status": "pending" });
        h.put("/hw/3.json", &stringify(&new));
        let cleaned = read_disk_tasks(&mut h, Some("/hw")).unwrap();
        assert_eq!(cleaned["1"]["status"].as_str(), Some("completed"));
        assert!(cleaned["1"]["cleaned"] == true);
        assert!(cleaned["2"]["cleaned"] == true);
        assert_eq!(cleaned["3"]["status"].as_str(), Some("pending"));
        assert!(cleaned["3"]["cleaned"].is_null());
        let merged = merge_disk_tasks(json!({ "offset": 0.0 }), &cleaned);
        let after = activity_values(&merged, now, |_| Ok(None)).unwrap();
        assert_eq!(counts(&merged, now), (2.0, 3.0));
        let list = after["tasks.list"].as_items().unwrap();
        assert_eq!(list.len(), 1, "cleaned-up tasks stay out of the list");
        assert_eq!(list[0].get("title").unwrap().as_text(), Some("new"));
        // The journal still knows a cleaned-up task: its title comes back and it shows again.
        let journal = json!({ "tasks": { "1": task("first", "pending", now - 2.0) } });
        let with_j = merge_disk_tasks(journal, &cleaned);
        let t1 = &with_j["tasks"]["1"];
        assert_eq!(t1["status"].as_str(), Some("completed"));
        assert_eq!(t1["title"].as_str(), Some("first"));
        assert!(t1["cleaned"].is_null());
    }
}
