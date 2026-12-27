//! The metrics against the recorded corpus: for every case whose render collected the session's
//! values, collecting every metric replayed from the case must make the same outside reads, leave the
//! metrics' own state files byte for byte as recorded, and give the values in the case's
//! `values.json`. Those were recorded before the values were typed; each later change to them was
//! worked out from the case, not from this crate's output. The other state files of a case (the face
//! cache) are not checked here, nor is when an event set a task's status, which the recorded bar did
//! not keep, nor what the rate health has learned, which it learned in another way.

use std::path::{Path, PathBuf};

use gamebar_core::host::Host;
use gamebar_core::json::{num, parse, stringify, text};
use gamebar_core::metrics::catalogue::{CATALOGUE, Source};
use gamebar_core::metrics::format::format_value;
use gamebar_core::metrics::registry::Registry;
use gamebar_core::metrics::value::{Item, MetricValue, Values};
use gamebar_core::replay::{Case, CaseHost};
use serde_json::{Value, json};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

/// The reads the metrics make; other parts of the render make the rest.
const METRIC_READS: [&str; 10] = [
    "clock.wall",
    "tasks",
    "subagent",
    "sys.ram",
    "sys.cpu",
    "sys.disk",
    "sys.clock",
    "advisor",
    "account",
    "ratehealth.unread",
];

/// Is the state file `alias` one the metrics write?
fn metrics_file(alias: &str) -> bool {
    let name = alias.rsplit('/').next().unwrap_or(alias);
    if alias.starts_with("user/") {
        return alias == "user/models.json";
    }
    !name.starts_with("gamebar_faces_")
}

/// A state file without the times events set its tasks' statuses at. One that is not written the way
/// the bar writes JSON stays as it is, so a difference in its bytes is not lost.
fn without_changed(file: &[u8]) -> Vec<u8> {
    let state = std::str::from_utf8(file).ok().and_then(parse);
    let Some(mut state) = state.filter(|s| stringify(s).as_bytes() == file) else {
        return file.to_vec();
    };
    if let Some(Value::Object(tasks)) = state.get_mut("tasks") {
        for task in tasks.values_mut().filter_map(Value::as_object_mut) {
            task.shift_remove("changed");
        }
    }
    stringify(&state).into_bytes()
}

/// The rate health's file as far as the recorded bar kept the same: the last percentages.
fn last_percentages(file: &[u8]) -> Vec<u8> {
    let state = std::str::from_utf8(file).ok().and_then(parse);
    let state = state.expect("the rate health's file");
    stringify(&json!({ "p5": state["p5"], "p7": state["p7"] })).into_bytes()
}

#[test]
fn only_a_tasks_own_event_time_is_left_out_of_the_comparison() {
    let left = |s: &str| String::from_utf8(without_changed(s.as_bytes())).unwrap();
    let written = r#"{"tasks":{"1":{"title":"a","changed":5}},"errors":0}"#;
    assert_eq!(left(written), r#"{"tasks":{"1":{"title":"a"}},"errors":0}"#);
    for other in [
        r#"{"tasks":{},"changed":42,"errors":0}"#,
        r#"{"tasks":{"changed":42},"errors":0}"#,
        r#"{"tasks":{"1":{"by":{"changed":42}}},"errors":0}"#,
        r#"{"offset":10,"changed":42}"#,
        r#"{"tasks": {"1":{"title":"a","changed":5}},"errors":0}"#,
    ] {
        assert_eq!(left(other), other);
    }
}

/// The collected values as `values.json` holds them: one metric a line, in the catalogue's order.
/// An entry's key is not there, and a subagent's time is text.
fn values_json(values: &Values) -> String {
    let lines: Vec<String> = CATALOGUE
        .iter()
        .filter_map(|m| Some((m, values.get(m.key)?)))
        .map(|(m, v)| {
            assert_eq!(v.kind(), m.kind, "{}", m.key);
            format!("  \"{}\": {}", m.key, stringify(&recorded(m.key, v)))
        })
        .collect();
    assert_eq!(lines.len(), values.len(), "a value no metric names");
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

/// JSON would write a number that is not finite as null.
fn finite(n: f64) -> Value {
    assert!(n.is_finite(), "{n}");
    num(n)
}

fn recorded(key: &str, v: &MetricValue) -> Value {
    match v {
        MetricValue::Percent(n)
        | MetricValue::Count(n)
        | MetricValue::Money(n)
        | MetricValue::Duration(n)
        | MetricValue::Time(n) => finite(*n),
        MetricValue::Ratio { done, total } => json!([finite(*done), finite(*total)]),
        MetricValue::Text { text, url } => match key {
            "git.branch" => json!({ "text": text, "url": url }),
            _ => json!(text),
        },
        MetricValue::Enum(name) => json!(name),
        MetricValue::Counts(counts) => counts.iter().map(|(k, n)| json!([k, finite(*n)])).collect(),
        MetricValue::Series(s) => s.iter().map(|n| finite(*n)).collect(),
        MetricValue::Items(items) => items.iter().map(|i| recorded_item(key, i)).collect(),
    }
}

/// The case's git state as it is measured now: the recorded bar kept git's own output in the
/// journal.
fn recorded_git(case: &Case) -> Option<Value> {
    let journal = case.before.iter().find(|(f, _)| f.ends_with(".jsonl"))?.1;
    let lines = String::from_utf8_lossy(journal);
    let last = lines
        .lines()
        .filter_map(parse)
        .rfind(|l| l["name"] == "git")?;
    let git = &last["ev"]["git"];
    let (behind, ahead) = text(&git["lr"]).split_once('\t').unzip();
    let commits = |n: Option<&str>| n.and_then(|n| n.parse::<f64>().ok());
    let changed = git["st"].as_str().map(|s| s.lines().count());
    Some(json!({
        "branch": git["br"], "changed": changed, "behind": commits(behind), "ahead": commits(ahead),
    }))
}

/// What the transcript said, as it is read now: the recorded bar took the advisor alone.
fn recorded_transcript(record: &mut Value) {
    let reads = record["observed"]["advisor"].as_array_mut();
    let is_old = |read: &&mut Value| read["value"].as_array().is_some_and(|v| v.len() == 2);
    for read in reads.into_iter().flatten().filter(is_old) {
        let (advisor, consulted) = (read["value"][0].take(), read["value"][1].take());
        let has_answer = !advisor.is_null();
        read["value"] = json!([advisor, consulted, null, has_answer]);
    }
}

fn recorded_item(key: &str, item: &Item) -> Value {
    let field = |name: &str| recorded("", item.get(name).expect("a field"));
    match key {
        "agents.list" => {
            let elapsed = item.get("elapsed").expect("a start");
            json!([field("label"), format_value(elapsed, false)])
        }
        "tasks.list" => json!({ "status": field("status"), "title": field("title") }),
        "model.family" => field("name"),
        _ => panic!("{key} holds no items"),
    }
}

#[test]
fn collected_values_replay_the_corpus_byte_for_byte() {
    let dir = corpus_dir();
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("the corpus directory")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("case.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut ran = 0;
    let mut compared = 0;
    let mut failures: Vec<String> = Vec::new();
    for name in &names {
        let case_dir = dir.join(name);
        let case = Case::load(|rel| std::fs::read(case_dir.join(rel)).ok());
        let mut case = case.expect("a case");
        if case.record["observed"].get("tasks").is_none() {
            continue; // a blank or fixed-session render: no values collected
        }
        ran += 1;
        recorded_transcript(&mut case.record);
        let mut host = CaseHost::new(&case);
        let mut data = host.expand_value(&case.record["payload"]);
        let has_transcript = !text(&data["transcript_path"]).is_empty();
        let now = case.record["now"].as_f64().unwrap_or(0.0);
        let mut registry = Registry::new();
        for m in CATALOGUE {
            registry.demand(1, m.key, None);
        }
        if let Some(git) = recorded_git(&case) {
            registry.push(Source::Git, now, 0, 30.0, &git);
        }
        let collected = registry.collect(&mut host, &mut data, now).expect("values");
        let mut diffs: Vec<String> = host.diverged.clone();
        let got = values_json(&collected);
        let file = case_dir.join("values.json");
        match std::fs::read_to_string(&file) {
            Ok(want) if want == got => {}
            Ok(want) => diffs.push(format!("values: want {want} got {got}")),
            Err(e) => diffs.push(format!("values.json: {e}")),
        }
        // The recorded bar looked the account up for its own file of the rate health; this one
        // keeps the health in the rate file, and needs no account when the case names that file.
        let names_rate_file = host
            .env("GAMEBAR_RATELIMITS")
            .is_some_and(|f| !f.is_empty());
        for unread in host.unread() {
            if names_rate_file && unread.starts_with("account: read 0 times") {
                continue;
            }
            // Without a path there is no transcript to read.
            if !has_transcript && unread.starts_with("advisor: read 0 times") {
                continue;
            }
            if METRIC_READS
                .iter()
                .any(|r| unread.starts_with(&format!("{r}:")))
            {
                diffs.push(format!("unread {unread}"));
            }
        }
        for (alias, got) in host.after(&case) {
            if !metrics_file(&alias) {
                continue;
            }
            let same_part = if alias.contains("/gamebar_ratehealth_") {
                last_percentages
            } else {
                without_changed
            };
            let got = got.map(|g| same_part(&g));
            let want = case.after.get(&alias).map(|w| same_part(w));
            if want.is_some() {
                compared += 1;
            }
            match (want.as_ref(), got.as_ref()) {
                (None, None) => {}
                (Some(w), Some(g)) if w == g => {}
                (Some(w), Some(g)) => diffs.push(format!(
                    "{alias}: want {} got {}",
                    String::from_utf8_lossy(w),
                    String::from_utf8_lossy(g)
                )),
                (Some(_), None) => diffs.push(format!("{alias}: not written")),
                (None, Some(_)) => diffs.push(format!("{alias}: should not exist")),
            }
        }
        if !diffs.is_empty() {
            failures.push(format!("{name}:\n  {}", diffs.join("\n  ")));
        }
    }
    assert!(ran > 0, "no corpus case collected values");
    assert!(compared > 0, "no state file of the metrics was compared");
    eprintln!("{ran} cases, {compared} state files compared");
    assert!(
        failures.is_empty(),
        "{} of {ran} cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
