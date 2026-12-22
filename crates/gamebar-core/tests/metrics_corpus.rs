//! The metrics against the recorded corpus: for every case whose render collected the session's
//! values, `collect_values` replayed from the case must make the same outside reads and leave the
//! metrics' own state files byte for byte as recorded, and give the values in the case's
//! `values.json`, recorded from this crate when the metrics still used JavaScript values. The other state files of a case (the face
//! cache) are not checked here.

use std::path::{Path, PathBuf};

use gamebar_core::host::Host;
use gamebar_core::js::{Value, json_stringify};
use gamebar_core::metrics::{Collected, collect_values};
use gamebar_core::replay::{Case, CaseHost};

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

/// The collected values as `values.json` holds them: one metric a line.
fn values_json(c: &Collected) -> String {
    let mut lines: Vec<String> = c
        .values
        .entries()
        .into_iter()
        .map(|(k, v)| format!("  \"{k}\": {}", json(v)))
        .collect();
    lines.push(format!("  \"god_until\": {}", json(&c.god_until)));
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

fn json(v: &Value) -> String {
    all_finite(v);
    json_stringify(v, "").expect("a value")
}

/// JSON would write a number that is not finite as null.
fn all_finite(v: &Value) {
    match v {
        Value::Num(n) => assert!(n.is_finite(), "{n}"),
        Value::Undefined => panic!("undefined"),
        Value::Arr(a) => a.iter().for_each(all_finite),
        Value::Obj(o) => o.values().into_iter().for_each(all_finite),
        _ => {}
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
        let case = Case::load(|rel| std::fs::read(case_dir.join(rel)).ok()).expect("a case");
        let observed = case.record.get("observed");
        if observed.get("tasks").is_undefined() {
            continue; // a blank or fixed-session render: no values collected
        }
        ran += 1;
        let mut host = CaseHost::new(&case);
        let mut data = host.expand_value(case.record.get("payload"));
        let now = case.record.get("now").as_num().unwrap_or(0.0);
        let collected = collect_values(&mut host, &mut data, now);
        let mut diffs: Vec<String> = host.diverged.clone();
        let got = values_json(&collected);
        let file = case_dir.join("values.json");
        if std::env::var("RECORD_VALUES").is_ok() {
            std::fs::write(&file, &got).unwrap();
        }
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
            let want = case.after.get(&alias);
            if want.is_some() {
                compared += 1;
            }
            match (want, got.as_ref()) {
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
