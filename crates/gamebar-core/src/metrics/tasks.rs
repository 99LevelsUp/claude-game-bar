//! The session state: the hook journal folded into the checkpoint (`load_state`), and Claude
//! Code's on-disk task list laid over it (`tasks_dir`, `read_disk_tasks`, `merge_disk_tasks`).

use crate::dirs::{StatePaths, state_paths, write_atomic};
use crate::host::{Host, env_get, observe};
use crate::js::{Obj, Value, js_trim, json_parse, json_stringify, num_to_string, parse_int};

use super::journal::fold_batch;
use super::ops::{entries_of, get_key, js_max, js_min, num_truthy, or_empty, spread};

/// Claude Code keeps each session's task list on disk (`~/.claude/tasks/<list id>/<task id>.json`),
/// and that survives a reboot and `claude --resume`; the journal in the runtime directory does
/// not. The list id is `CLAUDE_CODE_TASK_LIST_ID` when set, otherwise the session id.
/// `GAMEBAR_TASKS_DIR` overrides the whole directory. Null when there is no list directory.
pub fn tasks_dir<H: Host + ?Sized>(host: &H, session_id: &Value) -> Value {
    if let Some(set) = env_get(host, "TASKS_DIR").filter(|s| !s.is_empty()) {
        return Value::Str(set);
    }
    let list_id = match host.env("CLAUDE_CODE_TASK_LIST_ID") {
        Some(s) if !s.is_empty() => Value::Str(s),
        _ => session_id.clone(),
    };
    if !list_id.truthy() {
        return Value::Null;
    }
    let home = match host.env("CLAUDE_CONFIG_DIR") {
        Some(s) if !s.is_empty() => s,
        _ => host.paths().join(&[&host.home_dir(), ".claude"]),
    };
    Value::Str(
        host.paths()
            .join(&[&home, "tasks", &list_id.to_js_string()]),
    )
}

/// The task list, outside the bar's directories: a recorded render keeps what is read from it.
pub fn read_disk_tasks<H: Host + ?Sized>(host: &mut H, dir: &Value) -> Result<Value, String> {
    observe(host, "tasks", |h| Ok(read_task_files(h, dir)))
}

fn read_task_files<H: Host + ?Sized>(host: &mut H, dir: &Value) -> Value {
    let Some(dir) = dir.as_str() else {
        return Value::Null;
    };
    let Ok(names) = host.read_dir(dir) else {
        return Value::Null;
    };
    let mut out = Obj::new();
    for entry in names {
        let n = entry.name;
        if !n.ends_with(".json") || n.starts_with('.') {
            continue;
        }
        let f = host.paths().join(&[dir, &n]);
        // A half-written or foreign file is skipped.
        let Ok(text) = host.read_text(&f) else {
            continue;
        };
        let Ok(t) = json_parse(&text) else { continue };
        if !t.truthy() || t.type_of() != "object" {
            continue;
        }
        let id = match t.get("id") {
            v if v.is_nullish() => n[..n.len() - 5].to_string(),
            v => v.to_js_string(),
        };
        let title = first_truthy(&[t.get("subject"), t.get("title")], "task");
        let status = first_truthy(&[t.get("status")], "pending");
        let Ok(stat) = host.stat(&f) else { continue };
        let mut task = Obj::new();
        task.set("title", title);
        task.set("status", status);
        task.set("ts", Value::Num(stat.mtime_ms / 1000.0));
        out.set(id, Value::Obj(task));
    }
    // Once every task is done, Claude Code deletes the task files and records the highest id it
    // handed out in .highwatermark (new tasks continue above it). Ids up to that mark with no file
    // were cleaned up as finished, so they count as completed; `cleaned` keeps them out of the
    // list, since their titles are gone.
    let f = host.paths().join(&[dir, ".highwatermark"]);
    if let Ok(text) = host.read_text(&f) {
        let n = parse_int(js_trim(&text));
        let hwm = js_min(if num_truthy(n) { n } else { 0.0 }, 10000.0);
        if let Ok(stat) = host.stat(&f) {
            let ts = stat.mtime_ms / 1000.0;
            let mut i = 1.0;
            while i <= hwm {
                let key = num_to_string(i);
                if !out.has(&key) {
                    let mut task = Obj::new();
                    task.set("title", Value::str("task"));
                    task.set("status", Value::str("completed"));
                    task.set("ts", Value::Num(ts));
                    task.set("cleaned", Value::Bool(true));
                    out.set(key, Value::Obj(task));
                }
                i += 1.0;
            }
        }
    }
    Value::Obj(out)
}

fn first_truthy(vs: &[&Value], dflt: &str) -> Value {
    vs.iter()
        .find(|v| v.truthy())
        .map(|v| (*v).clone())
        .unwrap_or_else(|| Value::str(dflt))
}

/// Lays the on-disk task list over the folded state (a copy; the checkpoint is untouched). A task
/// file's status wins. A task the journal saw deleted stays deleted. A cleaned-up task takes its
/// title from the journal when the journal still has it, and shows in the list again. Journal
/// tasks with no file are kept as the journal last saw them. From the journal the creation time is
/// kept too, for a stable order.
pub fn merge_disk_tasks(st: Value, disk: &Value) -> Value {
    if !disk.truthy() {
        return st;
    }
    let seen = or_empty(st.get("tasks"));
    let mut tasks = Obj::new();
    let mut latest = super::ops::or(st.get("tasks_ts"), Value::Num(0.0));
    for (id, t) in entries_of(disk) {
        let j = get_key(&seen, &id);
        let task = if j.truthy() && j.get("status").as_str() == Some("deleted") {
            spread(j)
        } else if j.truthy() && t.get("cleaned").truthy() {
            let mut o = spread(j);
            o.set("status", Value::str("completed"));
            o
        } else {
            let mut o = spread(&t);
            o.set(
                "ts",
                if j.truthy() {
                    j.get("ts").clone()
                } else {
                    t.get("ts").clone()
                },
            );
            o
        };
        tasks.set(id, Value::Obj(task));
        latest = Value::Num(js_max(latest.to_number(), t.get("ts").to_number()));
    }
    for (id, j) in entries_of(&seen) {
        if !tasks.has(&id) {
            tasks.set(id, Value::Obj(spread(&j)));
        }
    }
    let mut out = spread(&st);
    out.set("tasks", Value::Obj(tasks));
    out.set("tasks_ts", latest);
    Value::Obj(out)
}

/// Folds the session's journal into its checkpoint and returns the folded state.
///
/// Only journal bytes past the stored offset are folded, so a long session never folds old events
/// twice. Invariant: the checkpoint's state always equals the fold of the journal up to its offset;
/// state and offset are written together, so the reducer's push and increment never double-count.
pub fn load_state<H: Host + ?Sized>(host: &mut H, data: &Value) -> Result<Value, String> {
    let StatePaths {
        checkpoint,
        journal,
    } = state_paths(host, data.get("session_id"));

    let size: f64 = match host.stat(&journal) {
        Ok(s) => s.size as f64,
        Err(_) => -1.0, // no journal yet
    };

    let fresh = || {
        let mut o = Obj::new();
        o.set("offset", Value::Num(0.0));
        o
    };
    let mut st: Obj = match host.read_text(&checkpoint) {
        Err(_) => fresh(), // no checkpoint: recompute from the journal's start
        Ok(raw) => match json_parse(&raw) {
            // A corrupt checkpoint means a full recompute (the journal has the full history).
            Ok(Value::Obj(mut o)) => {
                if o.at("offset").as_num().is_none() {
                    // an externally supplied state is current
                    o.set("offset", Value::Num(js_max(0.0, size)));
                }
                o
            }
            _ => fresh(),
        },
    };

    if size < 0.0 {
        return Ok(Value::Obj(st)); // no journal: the state stands as it is
    }
    if st.at("offset").to_number() > size {
        st = fresh(); // the journal was truncated or reset: recompute from 0
    }

    let offset = st.at("offset").to_number();
    if size > offset {
        let chunk = match host.read(&journal) {
            Ok(bytes) => {
                let end = (size as usize).min(bytes.len());
                let start = (offset.max(0.0) as usize).min(end);
                String::from_utf8_lossy(&bytes[start..end]).into_owned()
            }
            Err(_) => String::new(),
        };
        // Complete lines only; a partial tail waits for its newline.
        if let Some(last_nl) = chunk.rfind('\n') {
            fold_batch(host, &mut st, chunk[..last_nl].split('\n'))?;
            let consumed = chunk[..=last_nl].len() as f64;
            let next = st.at("offset").to_number() + consumed;
            st.set("offset", Value::Num(next));
        }
    }

    // State and offset together, atomically.
    let st = Value::Obj(st);
    if let Some(text) = json_stringify(&st, "") {
        let _ = write_atomic(host, &checkpoint, &text);
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::activity::activity_values;
    use crate::metrics::journal::fold_batch;
    use crate::metrics::testhost::MemHost;
    use crate::obj;

    const CHECKPOINT: &str = "/s/gamebar_x.json";
    const JOURNAL: &str = "/s/gamebar_x.json.jsonl";

    fn line(name: &str, ev: Value, ts: f64) -> String {
        json_stringify(&obj! { "name" => name, "ev" => ev, "ts" => ts }, "").unwrap() + "\n"
    }

    fn host() -> MemHost {
        let mut h = MemHost::new();
        h.set_env("GAMEBAR_RUNTIME_DIR", "/s");
        h
    }

    fn load(h: &mut MemHost) -> Value {
        load_state(h, &obj! { "session_id" => "x" }).unwrap()
    }

    fn counts(st: &Value, now: f64) -> String {
        activity_values(st, now, |_| Ok(Value::Null))
            .unwrap()
            .at("act.tasks")
            .to_js_string()
    }

    #[test]
    fn the_journal_folds_into_the_checkpoint_incrementally() {
        let mut h = host();
        let created = obj! { "task_id" => "t1", "task_title" => "scaffold" };
        h.append(JOURNAL, &line("TaskCreated", created, 100.0));
        let st = load(&mut h);
        assert_eq!(
            st.get("tasks").get("t1").get("status").as_str(),
            Some("pending")
        );
        let off1 = st.get("offset").to_number();
        assert!(off1 > 0.0, "the offset moves past the folded bytes");
        let cp = json_parse(&h.text(CHECKPOINT).unwrap()).unwrap();
        assert_eq!(cp.get("offset").as_num(), Some(off1));
        assert!(
            cp.get("tasks").get("t1").truthy(),
            "state and offset are kept together"
        );

        // A second render folds only the new line.
        let done = obj! { "task_id" => "t1" };
        h.append(JOURNAL, &line("TaskCompleted", done, 200.0));
        let st = load(&mut h);
        assert_eq!(
            st.get("tasks").get("t1").get("status").as_str(),
            Some("completed")
        );
        assert!(st.get("offset").to_number() > off1);

        // Events before the stored offset are never read again.
        let size = h.text(JOURNAL).unwrap().len() as f64;
        let seeded = obj! { "offset" => size, "errors" => 5.0 };
        h.put(CHECKPOINT, &json_stringify(&seeded, "").unwrap());
        h.append(JOURNAL, &line("PostToolUseFailure", obj! {}, 300.0));
        let st = load(&mut h);
        assert_eq!(st.get("errors").as_num(), Some(6.0));
        assert!(
            !st.get("tasks").get("t1").truthy(),
            "the tasks before the offset are not folded again"
        );

        // A partial last line waits for its newline.
        let before = load(&mut h).get("offset").to_number();
        let partial = line("PostToolUseFailure", obj! {}, 400.0);
        h.append(JOURNAL, partial.trim_end());
        assert_eq!(load(&mut h).get("offset").as_num(), Some(before));
        h.append(JOURNAL, "\n");
        assert_eq!(load(&mut h).get("errors").as_num(), Some(7.0));
    }

    #[test]
    fn a_batch_folds_in_time_order() {
        let mut h = MemHost::new();
        let mut st = Obj::new();
        let stop = line("SubagentStop", obj! { "agent_id" => "a1" }, 50.0);
        let start_ev = obj! { "agent_id" => "a1", "agent_type" => "x" };
        let start = line("SubagentStart", start_ev, 40.0);
        fold_batch(&mut h, &mut st, [stop.trim_end(), start.trim_end()]).unwrap();
        assert!(
            st.at("squad").as_obj().unwrap().is_empty(),
            "no ghost agent"
        );
    }

    #[test]
    fn a_corrupt_checkpoint_folds_the_whole_journal_once() {
        let mut h = host();
        h.append(JOURNAL, &line("PostToolUseFailure", obj! {}, 10.0));
        h.append(JOURNAL, &line("PostToolUseFailure", obj! {}, 20.0));
        h.put(CHECKPOINT, "{ this is not valid json");
        assert_eq!(load(&mut h).get("errors").as_num(), Some(2.0));
    }

    #[test]
    fn task_create_update_and_complete_fold_into_the_counts() {
        let mut h = host();
        let update = |id: &str, status: &str, ts: f64| {
            let input = obj! { "taskId" => id, "status" => status };
            line(
                "PostToolUse",
                obj! { "tool_name" => "TaskUpdate", "tool_input" => input },
                ts,
            )
        };
        let created = |id: &str, key: &str, title: &str, ts: f64| {
            line("TaskCreated", obj! { "task_id" => id, key => title }, ts)
        };
        for l in [
            created("1", "task_title", "scaffold", 100.0),
            created("2", "task_subject", "render", 101.0),
            created("3", "subject", "hook", 102.0),
            update("1", "in_progress", 103.0),
            update("2", "deleted", 104.0),
            update("3", "bogus", 105.0),
            line("TaskCompleted", obj! { "task_id" => "1" }, 106.0),
        ] {
            h.append(JOURNAL, &l);
        }
        let st = load(&mut h);
        let tasks = st.get("tasks");
        assert_eq!(tasks.get("1").get("status").as_str(), Some("completed"));
        assert_eq!(tasks.get("2").get("status").as_str(), Some("deleted"));
        assert_eq!(tasks.get("3").get("status").as_str(), Some("pending"));
        assert_eq!(tasks.get("2").get("title").as_str(), Some("render"));
        assert_eq!(st.get("tasks_ts").as_num(), Some(106.0));
        assert_eq!(st.get("expr").as_str(), Some("evl"));
        // done 1 (task 1), open 1 (task 3), the deleted one in neither
        assert_eq!(counts(&st, 200.0), "1,2");
        // The checkpoint as written: keys in the fold's order.
        let want = format!(
            concat!(
                r#"{{"offset":{},"spans":[],"squad":{{}},"pending":[],"tasks":{{"#,
                r#""1":{{"title":"scaffold","status":"completed","ts":100}},"#,
                r#""2":{{"title":"render","status":"deleted","ts":101}},"#,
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
        h.append(JOURNAL, &line("PostToolUseFailure", obj! {}, 10.0));
        h.append(JOURNAL, &line("PostToolUseFailure", obj! {}, 20.0));
        assert_eq!(load(&mut h).get("errors").as_num(), Some(2.0));
        // SessionStart truncates the journal; one new event follows.
        h.put(JOURNAL, &line("PostToolUseFailure", obj! {}, 30.0));
        let st = load(&mut h);
        assert_eq!(
            st.get("errors").as_num(),
            Some(1.0),
            "the fold starts again"
        );
        assert_eq!(
            st.get("offset").as_num(),
            Some(h.text(JOURNAL).unwrap().len() as f64)
        );
    }

    #[test]
    fn a_read_tool_looks_by_the_wall_clock() {
        let mut h = host();
        h.clock_ms = 1_000_500.0; // an odd half second
        let ctx_read = obj! { "tool_name" => "mcp__lean-ctx__ctx_read" };
        h.append(JOURNAL, &line("PostToolUse", ctx_read, 10.0));
        assert_eq!(load(&mut h).get("expr").as_str(), Some("tr"));
        h.clock_ms = 1_001_000.0;
        h.append(
            JOURNAL,
            &line("PostToolUse", obj! { "tool_name" => "Read" }, 11.0),
        );
        assert_eq!(load(&mut h).get("expr").as_str(), Some("tl"));
        h.append(
            JOURNAL,
            &line("PostToolUse", obj! { "tool_name" => "Bash" }, 12.0),
        );
        assert_eq!(load(&mut h).get("expr").as_str(), Some("kill"));
    }

    // --- Claude Code's on-disk task list ---

    fn task_file(h: &mut MemHost, dir: &str, id: &str, subject: &str, status: &str, mtime: f64) {
        let f = format!("{dir}/{id}.json");
        let body =
            obj! { "id" => id, "subject" => subject, "description" => "", "status" => status };
        h.put(&f, &json_stringify(&body, "").unwrap());
        h.touch(&f, mtime);
    }

    fn task(title: &str, status: &str, ts: f64) -> Value {
        obj! { "title" => title, "status" => status, "ts" => ts }
    }

    #[test]
    fn the_task_list_directory() {
        let mut h = MemHost::new();
        let s1 = Value::str("s1");
        h.set_env("GAMEBAR_TASKS_DIR", "/x/y");
        assert_eq!(tasks_dir(&h, &s1).as_str(), Some("/x/y"));
        h.unset_env("GAMEBAR_TASKS_DIR");
        h.set_env("CLAUDE_CONFIG_DIR", "/cfg");
        assert_eq!(tasks_dir(&h, &s1).as_str(), Some("/cfg/tasks/s1"));
        h.set_env("CLAUDE_CODE_TASK_LIST_ID", "shared");
        assert_eq!(tasks_dir(&h, &s1).as_str(), Some("/cfg/tasks/shared"));
        h.unset_env("CLAUDE_CODE_TASK_LIST_ID");
        h.unset_env("CLAUDE_CONFIG_DIR");
        assert_eq!(
            tasks_dir(&h, &s1).as_str(),
            Some("/home/u/.claude/tasks/s1")
        );
        assert!(matches!(tasks_dir(&h, &Value::Undefined), Value::Null));
    }

    #[test]
    fn task_files_are_read_and_laid_over_the_journal() {
        let mut h = MemHost::new();
        let dir = "/tasks";
        let missing = read_disk_tasks(&mut h, &Value::str("/tasks/missing")).unwrap();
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
        let disk = read_disk_tasks(&mut h, &Value::str(dir)).unwrap();
        let keys: Vec<&String> = disk.as_obj().unwrap().keys();
        assert_eq!(keys, ["1", "2"], "without .lock and broken JSON");
        assert_eq!(disk.get("1").get("title").as_str(), Some("first"));
        assert_eq!(disk.get("1").get("status").as_str(), Some("pending"));
        assert_eq!(disk.get("1").get("ts").as_num(), Some(now - 5000.0));

        // After a reboot: an empty journal state, the open task still shows.
        let resumed = merge_disk_tasks(obj! { "offset" => 0.0 }, &disk);
        assert_eq!(counts(&resumed, now), "1,2");

        // The file's status wins over a stale journal one; the journal's creation time is kept.
        let st =
            obj! { "tasks" => obj! { "1" => task("first", "pending", 10.0) }, "tasks_ts" => 10.0 };
        let fresh = obj! { "1" => task("first", "completed", now - 1.0) };
        let m = merge_disk_tasks(st.clone(), &fresh);
        let t1 = m.get("tasks").get("1");
        assert_eq!(t1.get("status").as_str(), Some("completed"));
        assert_eq!(t1.get("ts").as_num(), Some(10.0));
        assert_eq!(
            st.get("tasks").get("1").get("status").as_str(),
            Some("pending")
        );

        // A task the journal saw deleted stays deleted.
        let gone =
            obj! { "tasks" => obj! { "9" => task("gone", "deleted", 5.0) }, "tasks_ts" => now };
        let d = merge_disk_tasks(gone, &disk);
        assert_eq!(
            d.get("tasks").get("9").get("status").as_str(),
            Some("deleted")
        );

        // Settled and quiet: the list empties after the linger, the count keeps the task.
        let all = merge_disk_tasks(
            obj! {},
            &obj! { "1" => task("a", "completed", now - 100.0) },
        );
        let late = activity_values(&all, now, |_| Ok(Value::Null)).unwrap();
        assert_eq!(late.at("act.tasks").to_js_string(), "1,1");
        assert!(late.at("act.tasklist").as_arr().unwrap().is_empty());
        let soon = activity_values(&all, now - 95.0, |_| Ok(Value::Null)).unwrap();
        assert_eq!(soon.at("act.tasklist").as_arr().unwrap().len(), 1);

        let same = merge_disk_tasks(obj! { "a" => 1.0 }, &Value::Null);
        assert_eq!(
            same.get("a").as_num(),
            Some(1.0),
            "no disk list: the state as it is"
        );

        // A journal task with no file is kept as the journal saw it.
        let journal_only = obj! { "tasks" => obj! { "7" => task("j", "completed", 1.0) } };
        let kept = merge_disk_tasks(journal_only, &obj! {});
        assert_eq!(
            kept.get("tasks").get("7").get("status").as_str(),
            Some("completed")
        );
    }

    #[test]
    fn a_cleaned_up_list_counts_up_to_its_high_water_mark() {
        let mut h = MemHost::new();
        let now = 1_000_000.0;
        h.put("/hw/.highwatermark", "2");
        h.put("/hw/.lock", "");
        let new = obj! { "id" => "3", "subject" => "new", "status" => "pending" };
        h.put("/hw/3.json", &json_stringify(&new, "").unwrap());
        let cleaned = read_disk_tasks(&mut h, &Value::str("/hw")).unwrap();
        assert_eq!(cleaned.get("1").get("status").as_str(), Some("completed"));
        assert!(cleaned.get("1").get("cleaned").truthy());
        assert!(cleaned.get("2").get("cleaned").truthy());
        assert_eq!(cleaned.get("3").get("status").as_str(), Some("pending"));
        assert!(!cleaned.get("3").get("cleaned").truthy());
        let merged = merge_disk_tasks(obj! { "offset" => 0.0 }, &cleaned);
        let after = activity_values(&merged, now, |_| Ok(Value::Null)).unwrap();
        assert_eq!(after.at("act.tasks").to_js_string(), "2,3");
        let list = after.at("act.tasklist").as_arr().unwrap();
        assert_eq!(list.len(), 1, "cleaned-up tasks stay out of the list");
        assert_eq!(list[0].get("text").as_str(), Some("new"));
        // The journal still knows a cleaned-up task: its title comes back and it shows again.
        let journal = obj! { "tasks" => obj! { "1" => task("first", "pending", now - 2.0) } };
        let with_j = merge_disk_tasks(journal, &cleaned);
        let t1 = with_j.get("tasks").get("1");
        assert_eq!(t1.get("status").as_str(), Some("completed"));
        assert_eq!(t1.get("title").as_str(), Some("first"));
        assert!(!t1.get("cleaned").truthy());
    }
}
