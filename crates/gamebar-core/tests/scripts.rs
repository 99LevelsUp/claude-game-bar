//! The script pass: what the scripts' results do to the nodes, the session's script state and the
//! warnings, with a host that answers the batch with fixed results.

mod common;

use std::collections::VecDeque;

use common::{Opts, TestHost, build, draw};
use gamebar_core::host::{DirEntry, FileStat, FsError, Host};
use gamebar_core::js::{Obj, Value, json_parse, json_stringify};
use gamebar_core::layout::fit::Fit;
use gamebar_core::nodes::AssetResolver;
use gamebar_core::path::Paths;
use gamebar_core::script::batch::ScriptRunner;
use gamebar_core::skin::scripts::{Pass, ScriptOptions, ScriptRun, ScriptState, run_scripts};

/// A test host whose script host answers each batch with the next of `results`, or with the data
/// engine while `runner` is set.
struct ScriptHost {
    inner: TestHost,
    left: f64,
    results: VecDeque<Value>,
    batches: Vec<Value>,
    runner: Option<ScriptRunner>,
    /// The files read through this host, in order.
    reads: Vec<String>,
}

impl Host for ScriptHost {
    fn paths(&self) -> &Paths {
        self.inner.paths()
    }
    fn utc_offset(&self) -> i64 {
        0
    }
    fn env(&self, key: &str) -> Option<String> {
        self.inner.env(key)
    }
    fn default_runtime_dir(&mut self) -> String {
        self.inner.default_runtime_dir()
    }
    fn home_dir(&self) -> String {
        self.inner.home_dir()
    }
    fn replayed(&mut self, _name: &str) -> Option<Result<Value, String>> {
        None
    }
    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "scripts.left" => Ok(Value::Num(self.left)),
            "scripts.run" => {
                self.batches.push(args.clone());
                match &mut self.runner {
                    Some(runner) => runner.run_batch(&mut self.inner, args),
                    None => self.results.pop_front().ok_or_else(|| "no batch".into()),
                }
            }
            _ => Err(format!("no live read {name}")),
        }
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        self.reads.push(path.to_string());
        self.inner.read(path)
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        self.inner.write(path, bytes)
    }
    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.inner.remove(path)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.inner.rename(from, to)
    }
    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        self.inner.stat(path)
    }
    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        self.inner.read_dir(path)
    }
    fn mkdir_all(&mut self, path: &str) -> Result<(), FsError> {
        self.inner.mkdir_all(path)
    }
}

/// No game assets: only a skin's own paths are used.
struct NoAssets;

impl AssetResolver for NoAssets {
    fn resolve(&mut self, _host: &mut dyn Host, _reference: &str) -> Option<String> {
        None
    }
    fn report(&mut self, _cause: &str, _reference: &str) {}
}

const SKIN: &str = r#"
[skin.t]
root = "row"

[element.row]
kind = "list"
children = ["face", "away"]

[element.face]
kind = "label"
text = "face"
script = "face.js"

[element.away]
kind = "label"
text = "away"
script = "../away.js"
"#;

fn v(json: &str) -> Value {
    json_parse(json).expect("JSON")
}

fn j(v: &Value) -> String {
    json_stringify(v, "").unwrap_or_default()
}

struct Bench {
    host: ScriptHost,
    fit: Fit,
    folder: String,
    file: String,
    state: ScriptState,
}

impl Bench {
    fn new() -> Bench {
        Bench::with(SKIN)
    }

    fn with(skin: &str) -> Bench {
        let mut inner = TestHost::new();
        let folder = inner.at(&["skin"]);
        let file = inner.paths().join(&[&folder, "t.toml"]);
        let script = inner.paths().join(&[&folder, "face.js"]);
        inner.put(&file, skin);
        inner.put(&script, "export function render() {}");
        let f = build(&inner, skin);
        let fit = draw(&mut inner, &f, "t", Opts::default()).fit;
        Bench {
            host: ScriptHost {
                inner,
                left: 100.0,
                results: VecDeque::new(),
                batches: Vec::new(),
                runner: None,
                reads: Vec::new(),
            },
            fit,
            folder,
            file,
            state: ScriptState::default(),
        }
    }

    /// One pass at `now` whose batch the host answers with `results`.
    fn run(&mut self, now: f64, results: &str) -> ScriptRun {
        self.host.results.push_back(v(results));
        let values = Obj::new();
        let reaction = Value::Null;
        let options = ScriptOptions {
            file: Some(&self.file),
            folder: &self.folder,
            values: &values,
            reaction: &reaction,
            now,
            tick: now.floor(),
            pass: Pass::Shared,
        };
        run_scripts(
            &mut self.host,
            &self.fit,
            options,
            &mut self.state,
            &mut NoAssets,
        )
        .expect("the pass runs")
    }

    fn messages(run: &ScriptRun) -> Vec<String> {
        run.warnings.iter().map(|w| w.message.clone()).collect()
    }
}

#[test]
fn a_data_script_past_its_budget_is_skipped_with_the_warning_3x_gives() {
    use std::cell::Cell;
    use std::rc::Rc;

    let mut b = Bench::new();
    let form = b.host.inner.paths().join(&[&b.folder, "face.toml"]);
    b.host.inner.put(
        &form,
        "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = \"I{pick}\"\n",
    );
    // The runner's clock: each read is `step` ms after the last.
    let (time, step) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(0.0)));
    let (t, s) = (time.clone(), step.clone());
    b.host.runner = Some(ScriptRunner::new(move || {
        t.set(t.get() + s.get());
        t.get()
    }));
    let run = b.run(100.0, "null");
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"I0"}"#);

    // Late once: most likely the machine stalling; the node keeps its last output, no warning.
    step.set(25.0);
    let run = b.run(101.0, "null");
    assert_eq!(run.warnings.len(), 1, "only the refused path warns");
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"I0"}"#);

    // Late again in a row once the cooldown is over: skipped, with 3.x's warning.
    time.set(time.get() + 2_000.0);
    let run = b.run(103.0, "null");
    assert_eq!(
        Bench::messages(&run)[1],
        "face: script face.js ran past its 20 ms budget and was stopped; drawn without it for 4 s, then retried"
    );
    assert!(run.scripts.at("row/face").is_undefined());
}

#[test]
fn a_data_form_is_read_again_only_when_its_size_or_mtime_changes() {
    let mut b = Bench::new();
    let script = b.host.inner.paths().join(&[&b.folder, "face.js"]);
    let form = b.host.inner.paths().join(&[&b.folder, "face.toml"]);
    let program = |a: &str| {
        format!(
            "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\na = \"{a}\"\n[idle]\nevery = 2\nchoices = 1\nframe = \"I{{pick}}\"\n"
        )
    };
    b.host.inner.put(&form, &program("A"));
    let request = gamebar_core::obj! {
        "calls" => Value::Arr(vec![gamebar_core::obj! {
            "script" => script.as_str(),
            "input" => gamebar_core::obj! { "k" => "a" },
        }]),
    };
    let mut runner = ScriptRunner::new(|| 0.0);
    let mut batch = |b: &mut Bench| {
        let out = runner.run_batch(&mut b.host, &request).expect("a batch");
        let reads = b.host.reads.iter().filter(|r| **r == form).count();
        (j(out.idx(0).get("output").get("frame")), reads)
    };
    let frame = |f: &str| format!("\"{f}\"");

    assert_eq!(batch(&mut b), (frame("A"), 1));
    assert_eq!(batch(&mut b), (frame("A"), 1), "unchanged: not read again");

    // The same size, a later mtime.
    b.host.inner.put(&form, &program("B"));
    assert_eq!(batch(&mut b), (frame("B"), 2), "a new mtime: read again");
    assert_eq!(batch(&mut b), (frame("B"), 2));

    // Another size, the same mtime.
    let (bytes, _) = b
        .host
        .inner
        .files
        .iter_mut()
        .find(|(k, _)| k.ends_with("face.toml"))
        .map(|(_, f)| f)
        .expect("the data form");
    *bytes = program("BB").into_bytes();
    assert_eq!(batch(&mut b), (frame("BB"), 3), "a new size: read again");
    assert_eq!(batch(&mut b), (frame("BB"), 3));
}

#[test]
fn a_script_outside_the_skins_folder_is_refused_and_the_rest_run_in_one_batch() {
    let mut b = Bench::new();
    let run = b.run(
        100.0,
        r#"[{"status":"ok","output":{"frame":"A","state":{"n":1}}}]"#,
    );
    assert_eq!(
        Bench::messages(&run),
        vec!["away: script ../away.js is outside the skin's folder; not run".to_string()]
    );
    let batch = &b.host.batches[0];
    assert_eq!(batch.get("calls").as_arr().map(Vec::len), Some(1));
    assert_eq!(batch.get("deadlineMs").as_num(), Some(20.0));
    let call = batch.get("calls").idx(0);
    assert!(call.get("script").to_js_string().ends_with("face.js"));
    assert_eq!(j(call.get("input").get("state")), "{}");
    assert_eq!(
        j(run.scripts.at("row/face")),
        r#"{"frame":"A","state":{"n":1}}"#
    );
    let kept = b.state.get("row/face").expect("the node's state");
    assert_eq!(j(kept.get("state")), r#"{"n":1}"#);
    assert_eq!(kept.get("lastAt").as_num(), Some(100.0));

    // The next run gets the state back; a result without `state` keeps it.
    let run = b.run(101.0, r#"[{"status":"ok","output":{"frame":"B"}}]"#);
    assert_eq!(
        j(b.host.batches[1]
            .get("calls")
            .idx(0)
            .get("input")
            .get("state")),
        r#"{"n":1}"#
    );
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"B"}"#);
    assert_eq!(
        j(b.state.get("row/face").unwrap().get("state")),
        r#"{"n":1}"#
    );
}

#[test]
fn a_script_late_once_keeps_its_last_output_and_late_again_is_warned_about() {
    let mut b = Bench::new();
    b.run(100.0, r#"[{"status":"ok","output":{"frame":"A"}}]"#);
    let file = b.host.batches[0]
        .get("calls")
        .idx(0)
        .get("script")
        .to_js_string();
    let late = format!(
        r#"[{{"status":"timeout","message":"{}: stopped after 20 ms","retryMs":2000,"streak":1}}]"#,
        file.replace('\\', "\\\\")
    );
    let run = b.run(102.0, &late);
    assert!(run.warnings.len() == 1, "only the refused path warns");
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"A"}"#);

    let again = late
        .replace("\"streak\":1", "\"streak\":2")
        .replace("2000", "4000");
    let run = b.run(103.0, &again);
    assert_eq!(
        Bench::messages(&run)[1],
        "face: script face.js stopped after 20 ms; drawn without it for 4 s, then retried"
    );
    assert!(run.scripts.at("row/face").is_undefined());

    // Turned off: the host only says so, and the warning keeps naming why.
    let run = b.run(104.0, r#"[{"status":"disabled","message":"off"}]"#);
    assert_eq!(
        Bench::messages(&run)[1],
        "face: script face.js stopped after 20 ms; drawn without it for 4 s, then retried"
    );
}

#[test]
fn a_skipped_call_holds_the_last_output_for_five_seconds() {
    let mut b = Bench::new();
    b.run(100.0, r#"[{"status":"ok","output":{"frame":"A"}}]"#);
    let run = b.run(105.0, r#"[{"status":"skipped"}]"#);
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"A"}"#);
    let run = b.run(105.5, r#"[{"status":"skipped"}]"#);
    assert!(run.scripts.at("row/face").is_undefined());

    // No time left in the pass: nothing is run, the last output holds.
    b.run(110.0, r#"[{"status":"ok","output":{"frame":"C"}}]"#);
    b.host.left = 0.0;
    let batches = b.host.batches.len();
    let run = b.run(111.0, "[]");
    assert_eq!(b.host.batches.len(), batches, "no batch is sent");
    assert_eq!(j(run.scripts.at("row/face")), r#"{"frame":"C"}"#);
}

#[test]
fn a_script_that_throws_names_its_error() {
    let mut b = Bench::new();
    let run = b.run(100.0, r#"[{"status":"error","message":"boom"}]"#);
    assert_eq!(
        Bench::messages(&run)[1],
        "face: script face.js failed: boom; drawn without it"
    );
    let w = &run.warnings[1];
    assert_eq!(w.cause, "script-failed");
    assert_eq!(w.element.as_deref(), Some("face"));
    assert_eq!(w.key, format!("{}|row/face|script-failed|face.js", b.file));
}

/// One pass of the 3.x sequence: its time, the host's results, the scripts drawn and the warnings.
type Pass3x<'a> = (f64, String, &'a str, Vec<(&'a str, &'a str)>);

const CHAT: &str = r#"
[skin.t]
root = "row"

[element.row]
kind = "list"
children = ["face", "away", "chat"]

[element.face]
kind = "label"
text = "face"
script = "face.js"

[element.away]
kind = "label"
text = "away"
script = "../away.js"

[element.chat]
kind = "chat"
libraries = ["lib.js", "lib2.js"]
"#;

/// The sequence of results drawn by 3.x's `runScripts` with the same nodes: what each pass gives
/// the draw and its warnings (each `<path>|<cause>|<subject>` after the skin file, and the
/// message).
#[test]
fn a_sequence_of_passes_matches_3x() {
    let mut b = Bench::with(CHAT);
    let sep = b.host.paths().sep().to_string();
    let face = format!("{}{sep}face.js", b.folder);
    let lib = format!("{}{sep}lib.js", b.folder);
    let lib2 = format!("{}{sep}lib2.js", b.folder);
    let quoted = |s: &str| json_stringify(&Value::str(s), "").unwrap();
    let away = (
        "row/away|script-outside|../away.js",
        "away: script ../away.js is outside the skin's folder; not run",
    );
    let passes: Vec<Pass3x> = vec![
        (
            100.0,
            format!(
                r#"[{{"status":"ok","output":{{"frame":"A","state":{{"n":1}}}}}},{{"status":"ok","output":{{"a":1}}}},{{"status":"error","message":{}}}]"#,
                quoted(&format!("{lib2}: boom"))
            ),
            r#"{"row/face":{"frame":"A","state":{"n":1}},"row/chat":{"conversations":[{"a":1}]}}"#,
            vec![
                away,
                (
                    "row/chat|script-failed|lib2.js",
                    "chat: conversation library lib2.js failed: boom; the chat plays without it",
                ),
            ],
        ),
        (
            101.0,
            format!(
                r#"[{{"status":"ok","output":{{"frame":"B"}}}},{{"status":"timeout","message":{},"retryMs":2000,"streak":2}},{{"status":"ok","output":5}}]"#,
                quoted(&format!("{lib}: stopped after 20 ms"))
            ),
            r#"{"row/face":{"frame":"B"},"row/chat":{"conversations":[]}}"#,
            vec![
                away,
                (
                    "row/chat|script-failed|lib.js",
                    "chat: conversation library lib.js stopped after 20 ms; the chat plays without it for 2 s, then the library is retried",
                ),
            ],
        ),
        (
            102.0,
            format!(
                r#"[{{"status":"timeout","message":{},"retryMs":2000,"streak":1}},{{"status":"skipped"}},{{"status":"skipped"}}]"#,
                quoted(&format!("{face}: stopped after 20 ms"))
            ),
            r#"{"row/face":{"frame":"B"},"row/chat":{"conversations":[]}}"#,
            vec![away],
        ),
        (
            103.0,
            format!(
                r#"[{{"status":"timeout","message":{},"retryMs":4000,"streak":2}},{{"status":"skipped"}},{{"status":"skipped"}}]"#,
                quoted(&format!("{face}: stopped after 20 ms"))
            ),
            r#"{"row/chat":{"conversations":[]}}"#,
            vec![
                away,
                (
                    "row/face|script-failed|face.js",
                    "face: script face.js stopped after 20 ms; drawn without it for 4 s, then retried",
                ),
            ],
        ),
        (
            104.0,
            r#"[{"status":"disabled","message":"off"},{"status":"skipped"},{"status":"skipped"}]"#
                .to_string(),
            r#"{"row/chat":{"conversations":[]}}"#,
            vec![
                away,
                (
                    "row/face|script-failed|face.js",
                    "face: script face.js stopped after 20 ms; drawn without it for 4 s, then retried",
                ),
            ],
        ),
        (
            105.0,
            format!(
                r#"[{{"status":"error","message":{}}},{{"status":"skipped"}},{{"status":"skipped"}}]"#,
                quoted(&format!("{face}: boom"))
            ),
            r#"{"row/chat":{"conversations":[]}}"#,
            vec![
                away,
                (
                    "row/face|script-failed|face.js",
                    "face: script face.js failed: boom; drawn without it",
                ),
            ],
        ),
    ];
    for (now, results, scripts, warnings) in passes {
        let run = b.run(now, &results);
        assert_eq!(j(&Value::Obj(run.scripts.clone())), scripts, "at {now}");
        let got: Vec<(String, String)> = run
            .warnings
            .iter()
            .map(|w| (w.key.clone(), w.message.clone()))
            .collect();
        let want: Vec<(String, String)> = warnings
            .iter()
            .map(|(k, m)| (format!("{}|{k}", b.file), m.to_string()))
            .collect();
        assert_eq!(got, want, "at {now}");
    }
    let fns: Vec<String> = b.host.batches[0]
        .get("calls")
        .as_arr()
        .unwrap()
        .iter()
        .map(|c| c.get("fn").to_js_string())
        .collect();
    assert_eq!(fns, ["undefined", "conversations", "conversations"]);
    let kept = b.state.get("row/face").expect("the face's state");
    assert_eq!(j(kept.get("state")), r#"{"n":1}"#);
    assert_eq!(j(kept.get("last")), r#"{"frame":"B"}"#);
    assert_eq!(kept.get("lastAt").as_num(), Some(101.0));
    assert_eq!(b.state.0.len(), 1, "a library keeps no state");
}
