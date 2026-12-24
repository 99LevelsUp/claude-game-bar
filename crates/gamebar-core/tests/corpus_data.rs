//! The corpus with no script VM: every case whose render ran scripts is drawn again, but the
//! script batch is answered by the data engine (`ScriptRunner::run_batch`, reading the data forms
//! from the checkout) instead of the recorded results. The lines drawn, every state file after
//! the render and the script state must still match the recording byte for byte, and so must
//! each batch's results, but for the cases `corpus/divergences.md` excuses.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{divergences, on_disk, repo_root};
use gamebar_core::host::{DirEntry, FileStat, FsError, Host};
use gamebar_core::js::{Obj, Value};
use gamebar_core::path::Paths;
use gamebar_core::render::{RenderOptions, ScriptState, Scripts, WarningStore, render_session};
use gamebar_core::replay::{Case, CaseHost, PackageFiles, compare, encode};
use gamebar_core::script::batch::ScriptRunner;

/// The repository checkout as the bar's package: games, skins, images and data forms read in
/// place.
struct Checkout(PathBuf);

impl PackageFiles for Checkout {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        let p = on_disk(&self.0.join(rel));
        if p.is_file() { fs::read(p).ok() } else { None }
    }
    fn read_dir(&self, rel: &str) -> Option<Vec<DirEntry>> {
        let p = on_disk(&self.0.join(rel));
        if !p.is_dir() {
            return None;
        }
        let mut out: Vec<DirEntry> = fs::read_dir(p)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: e.path().is_dir(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Some(out)
    }
}

/// A case's host whose script batches the data engine answers: the recorded `scripts.results`
/// read is taken off the case (kept for comparison) and the pass's live `scripts.run` read goes
/// to the runner instead. Every other read replays as recorded.
struct DataHost<'a> {
    case: CaseHost<'a>,
    runner: ScriptRunner,
    /// The batches' results as recorded, in order.
    recorded: Vec<Value>,
    /// The batches' results as the runner gave them, in order.
    answered: Vec<Value>,
}

impl Host for DataHost<'_> {
    fn paths(&self) -> &Paths {
        self.case.paths()
    }
    fn utc_offset(&self) -> i64 {
        self.case.utc_offset()
    }
    fn env(&self, key: &str) -> Option<String> {
        self.case.env(key)
    }
    fn default_runtime_dir(&mut self) -> String {
        self.case.default_runtime_dir()
    }
    fn home_dir(&self) -> String {
        self.case.home_dir()
    }
    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        let recorded = self.case.replayed(name);
        if name != "scripts.results" {
            return recorded;
        }
        self.recorded.push(match recorded {
            Some(Ok(v)) => v,
            other => Value::str(format!("{other:?}")),
        });
        None
    }
    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        if name != "scripts.run" {
            return self.case.live(name, args);
        }
        let results = self.runner.run_batch(&mut self.case, args)?;
        self.answered.push(results.clone());
        Ok(results)
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        self.case.read(path)
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        self.case.write(path, bytes)
    }
    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.case.remove(path)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.case.rename(from, to)
    }
    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        self.case.stat(path)
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        self.case.read_dir(path)
    }
    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        self.case.mkdir_all(path)
    }
}

fn script_state(v: &Value) -> ScriptState {
    ScriptState(
        v.as_arr()
            .map(|a| {
                a.iter()
                    .map(|e| (e.idx(0).to_js_string(), e.idx(1).clone()))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

fn script_state_value(s: &ScriptState) -> Value {
    Value::Arr(
        s.0.iter()
            .map(|(k, v)| Value::Arr(vec![Value::str(k.clone()), v.clone()]))
            .collect(),
    )
}

/// Does the case's render run a script batch?
fn runs_scripts(case: &Case) -> bool {
    case.record
        .get("observed")
        .get("scripts.results")
        .as_arr()
        .is_some_and(|a| !a.is_empty())
}

/// Draws one case again with the data engine answering its script batches; its differences
/// (empty when it matches) and the number of script calls the engine answered.
fn replay(case: &Case, package: &Checkout) -> (Vec<String>, usize) {
    let mut host = DataHost {
        case: CaseHost::new(case, package),
        // A fixed clock: no call can look late, whatever the machine running the test is doing.
        runner: ScriptRunner::new(|| 0.0),
        recorded: Vec::new(),
        answered: Vec::new(),
    };
    let record = &case.record;
    let mut kept = match record.get("scripts").as_str() {
        Some("kept") => Some(script_state(
            &host
                .case
                .expand_value(record.get("scriptState").get("before")),
        )),
        _ => None,
    };
    let scripts = match (&mut kept, record.get("scripts")) {
        (Some(state), _) => Scripts::Kept(state),
        (None, Value::Bool(false)) => Scripts::Off,
        _ => Scripts::Fresh,
    };
    let mut memory = Obj::new();
    let warning_store = match record.get("warningStore").as_str() {
        Some("memory") | None => WarningStore::Memory(&mut memory),
        Some(alias) => WarningStore::File(host.case.file_of(alias)),
    };
    let blank = record.get("blank").truthy();
    let session = match record.get("session") {
        Value::Null | Value::Undefined => None,
        s => Some(s.clone()),
    };
    let options = RenderOptions {
        data: if blank {
            Value::Undefined
        } else {
            record.get("payload").clone()
        },
        now: record.get("now").to_number(),
        blank,
        session,
        warning_store,
        scripts,
    };
    let (output, mut diverged) = match render_session(&mut host, options) {
        Ok(lines) => (
            Some(format!("{}\n", lines.join("\n")).into_bytes()),
            Vec::new(),
        ),
        Err(e) => (None, vec![format!("the render failed: {e}")]),
    };
    if output.is_some() {
        diverged.extend(host.case.unread());
    }
    diverged.extend(host.case.diverged.iter().cloned());
    let after = host.case.after(case);
    let mut diffs = compare(case, output.as_deref(), &after, &diverged);
    if let Some(state) = &kept {
        let want = encode(&record.get("scriptState").get("after").clone());
        let got = encode(&host.case.alias_value(&script_state_value(state)));
        if want != got {
            diffs.push("script state after differs".into());
        }
    }
    if host.answered.len() != host.recorded.len() {
        diffs.push(format!(
            "{} script batches recorded, {} answered by the data engine",
            host.recorded.len(),
            host.answered.len()
        ));
    }
    let mut calls = 0;
    for (want, got) in host.recorded.iter().zip(&host.answered) {
        calls += got.as_arr().map_or(0, Vec::len);
        let (want, got) = (encode(want), encode(got));
        if want != got {
            diffs.push(format!(
                "script results differ\n  got  {got}\n  want {want}"
            ));
        }
    }
    (diffs, calls)
}

#[test]
fn every_script_case_matches_3x_with_the_data_engine() {
    let root = PathBuf::from(repo_root());
    let package = Checkout(root.clone());
    let mut names: Vec<String> = fs::read_dir(root.join("corpus"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().join("case.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let excused = divergences(&root);
    let mut failed = Vec::new();
    let (mut cases, mut calls) = (0, 0);
    for name in &names {
        let dir: &Path = &root.join("corpus").join(name);
        let case = Case::load(|rel| fs::read(dir.join(rel)).ok()).expect("a readable case");
        if excused.contains_key(name) || !runs_scripts(&case) {
            continue;
        }
        cases += 1;
        let (diffs, n) = replay(&case, &package);
        calls += n;
        if !diffs.is_empty() {
            failed.push(format!("{name}: {}", diffs.join("; ")));
        }
    }
    eprintln!(
        "corpus with the data engine: {cases} cases run scripts ({calls} calls), {} match, {} differ",
        cases - failed.len(),
        failed.len()
    );
    assert!(cases >= 60, "only {cases} cases run scripts");
    assert!(
        failed.is_empty(),
        "cases that differ from their recorded output with the data engine:\n{}",
        failed.join("\n")
    );
}
