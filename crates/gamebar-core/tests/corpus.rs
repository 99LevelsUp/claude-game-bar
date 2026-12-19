//! The conformance corpus: every recorded case (harvested from the 3.x bar, which no longer exists)
//! is drawn again by the core and must match its recording byte for byte: the lines drawn, every
//! state file after the render and the script state. A case that cannot match carries its reason
//! in `corpus/divergences.md`; no recorded file is ever edited to make a case pass. The one
//! exception: when the bundled games moved from `src/games/` to `games/` (19.12.2026), the games
//! path recorded in the script state keys was rewritten to the new folder, and nothing else.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use gamebar_core::host::{DirEntry, Host};
use gamebar_core::js::{Obj, Value};
use gamebar_core::render::{RenderOptions, ScriptState, Scripts, WarningStore, render_session};
use gamebar_core::replay::{Case, CaseHost, PackageFiles, compare, encode};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The repository checkout as the bar's package: games, skins and images read in place.
struct Checkout(PathBuf);

impl PackageFiles for Checkout {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        let p = self.0.join(rel);
        if p.is_file() { fs::read(p).ok() } else { None }
    }
    fn read_dir(&self, rel: &str) -> Option<Vec<DirEntry>> {
        let p = self.0.join(rel);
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

/// The cases `corpus/divergences.md` excuses, with their reasons: lines of the form
/// "- `case-name`: reason".
fn divergences(root: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(root.join("corpus/divergences.md")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("- `")?;
            let (name, reason) = rest.split_once('`')?;
            Some((
                name.to_string(),
                reason.trim_start_matches(':').trim().to_string(),
            ))
        })
        .collect()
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

fn load(dir: &Path) -> Case {
    Case::load(|rel| fs::read(dir.join(rel)).ok()).expect("a readable case")
}

/// The names of the corpus's cases, in order.
fn case_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root.join("corpus"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().join("case.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Draws one case again; its differences, empty when it matches.
fn replay(case: &Case, package: &Checkout) -> Vec<String> {
    let mut host = CaseHost::new(case, package);
    let record = &case.record;
    let mut kept = match record.get("scripts").as_str() {
        Some("kept") => Some(script_state(
            &host.expand_value(record.get("scriptState").get("before")),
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
        Some(alias) => WarningStore::File(host.file_of(alias)),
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
        diverged.extend(host.unread());
    }
    diverged.extend(host.diverged.iter().cloned());
    let after = host.after(case);
    let mut diffs = compare(case, output.as_deref(), &after, &diverged);
    if let Some(state) = &kept {
        let want = encode(&record.get("scriptState").get("after").clone());
        let got = encode(&host.alias_value(&script_state_value(state)));
        if want != got {
            diffs.push("script state after differs".into());
        }
    }
    diffs
}

#[test]
fn every_corpus_case_matches_3x() {
    let root = repo_root();
    let package = Checkout(root.clone());
    let excused = divergences(&root);
    let names = case_names(&root);
    let mut failed = Vec::new();
    let mut excused_count = 0;
    for name in &names {
        let diffs = replay(&load(&root.join("corpus").join(name)), &package);
        if diffs.is_empty() {
            assert!(
                !excused.contains_key(name),
                "{name} matches now: remove its entry from corpus/divergences.md"
            );
            continue;
        }
        if excused.contains_key(name) {
            excused_count += 1;
            continue;
        }
        failed.push(format!("{name}: {}", diffs.join("; ")));
    }
    eprintln!(
        "corpus: {} cases, {} match, {} excused in corpus/divergences.md, {} differ",
        names.len(),
        names.len() - excused_count - failed.len(),
        excused_count,
        failed.len()
    );
    assert!(
        failed.is_empty(),
        "cases that differ from their recorded output:\n{}",
        failed.join("\n")
    );
}

/// A case harvested in one time zone draws the same on a runner in another: the core takes the
/// time of day only from the recorded "sys.clock" read, never from the host's UTC offset. Every
/// case that read the clock is drawn again with its recorded offset (UTC on every harvest) moved
/// to CET's, and must still match its recording byte for byte.
#[test]
fn the_clock_does_not_follow_the_hosts_utc_offset() {
    let root = repo_root();
    let package = Checkout(root.clone());
    let excused = divergences(&root);
    let mut checked = 0;
    for name in case_names(&root) {
        let mut case = load(&root.join("corpus").join(&name));
        if excused.contains_key(&name)
            || !case
                .record
                .get("observed")
                .as_obj()
                .is_some_and(|o| o.has("sys.clock"))
        {
            continue;
        }
        let Value::Obj(record) = &mut case.record else {
            panic!("{name}: the record is an object");
        };
        record.set("utcOffset", Value::Num(3600.0));
        assert_eq!(CaseHost::new(&case, &package).utc_offset(), 3600);
        let diffs = replay(&case, &package);
        assert!(diffs.is_empty(), "{name} at UTC+1: {}", diffs.join("; "));
        checked += 1;
    }
    assert!(checked > 0, "no case read the clock");
}
