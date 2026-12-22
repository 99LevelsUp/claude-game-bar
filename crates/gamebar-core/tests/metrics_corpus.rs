//! The metrics against the recorded corpus: for every case whose render collected the session's
//! values, `collect_values` replayed from the case must make the same outside reads and leave the
//! metrics' own state files byte for byte as recorded. The drawing is not checked
//! here, and neither are the state files other parts of the render write (the face cache, skins).

use std::path::{Path, PathBuf};

use gamebar_core::host::{DirEntry, Host};
use gamebar_core::metrics::collect_values;
use gamebar_core::replay::{Case, CaseHost, PackageFiles};

struct NoPackage;

impl PackageFiles for NoPackage {
    fn read(&self, _rel: &str) -> Option<Vec<u8>> {
        None
    }
    fn read_dir(&self, _rel: &str) -> Option<Vec<DirEntry>> {
        None
    }
}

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
        let package = NoPackage;
        let mut host = CaseHost::new(&case, &package);
        let mut data = host.expand_value(case.record.get("payload"));
        let now = case.record.get("now").as_num().unwrap_or(0.0);
        let _ = collect_values(&mut host, &mut data, now);
        let mut diffs: Vec<String> = host.diverged.clone();
        // The recorded bar looked the account up for its own file of the rate health; this one
        // keeps the health in the rate file, and needs no account when the case names that file.
        let names_rate_file = host.env("GAMEBAR_RATELIMITS").is_some_and(|f| !f.is_empty());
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
