//! The data forms of the bundled skin programs against their JavaScript: DOOM's mugshot, the
//! Minecraft hotbar highlight and the Minecraft conversation library each have a TOML data form
//! next to the JavaScript file, which 4.0 runs instead. `fixtures/scripts/expected.json` holds
//! what the JavaScript returns, recorded by running it with its input and output passed through
//! JSON; every output here must equal it byte for byte (`JSON.stringify`).

mod common;

use std::time::Duration;

use common::{CallClock, TestHost, repo_root};
use gamebar_core::host::Host;
use gamebar_core::js::{Value, json_parse, json_stringify};
use gamebar_core::script::batch::ScriptRunner;
use gamebar_core::script::data::{DataScript, hash};
use gamebar_core::script::{self, Entry, SkinScript, data_form_path};
use gamebar_core::skin::expr::{meter_values, values_built};

/// The budget probe of a call on a clock that does not move: never past its budget.
fn never() -> bool {
    false
}

fn expected() -> Value {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scripts/expected.json");
    json_parse(&std::fs::read_to_string(file).expect("the fixture")).expect("the fixture parses")
}

/// The engine of a bundled script, found from its JavaScript file as the script pass finds it.
fn engine(parts: &[&str]) -> Box<dyn SkinScript> {
    let mut host = TestHost::new();
    let root = repo_root();
    let mut all = vec![root.as_str(), "packages"];
    all.extend(parts);
    let file = host.paths.join(&all);
    script::load(&mut host, &file)
        .expect("a data form next to the script")
        .expect("the data form parses")
}

fn mugshot() -> Box<dyn SkinScript> {
    engine(&["doom", "scripts", "mugshot.js"])
}

fn hotbar() -> Box<dyn SkinScript> {
    engine(&["minecraft", "scripts", "hotbar-highlight.js"])
}

fn minecraft() -> Box<dyn SkinScript> {
    engine(&["minecraft", "conversations", "minecraft.js"])
}

fn json(v: &Value) -> String {
    json_stringify(v, "").unwrap_or_else(|| "undefined".into())
}

fn render(s: &dyn SkinScript, input: &Value) -> Value {
    s.call(Entry::Render, input, &mut never)
        .expect("the call")
        .output
}

fn list(v: &Value) -> &[Value] {
    v.as_arr().expect("a list")
}

/// Runs every `{ input, output }` case of `cases` through `entry`; returns how many ran.
fn differential(s: &dyn SkinScript, entry: Entry, cases: &Value, input_key: &str) -> usize {
    let cases = list(cases);
    let mut failed = Vec::new();
    for case in cases {
        let input = case.get(input_key);
        let got = json(&s.call(entry, input, &mut never).expect("the call").output);
        let want = json(case.get("output"));
        if got != want {
            failed.push(format!("{}\n  got  {got}\n  want {want}", json(input)));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} cases differ:\n{}",
        failed.len(),
        cases.len(),
        failed[..failed.len().min(5)].join("\n")
    );
    cases.len()
}

fn calm(hp: f64) -> Value {
    gamebar_core::obj! {
        "expr" => Value::Null, "exprAge" => Value::Null, "flash" => Value::Null,
        "hp" => hp, "god" => false, "dead" => false,
    }
}

// --- the DOOM mugshot -----------------------------------------------------------------------------

#[test]
fn mugshot_picks_the_idle_frame_of_every_two_second_bucket_of_a_day() {
    let s = mugshot();
    let idle = expected().get("mugshot").get("idle").clone();
    let (start, step, offset) = (
        idle.get("start").to_number(),
        idle.get("step").to_number(),
        idle.get("offset").to_number(),
    );
    let count = idle.get("count").to_number() as usize;
    assert_eq!(count, 43_200);
    for hp in 0..=4 {
        let digits: Vec<char> = idle
            .get("frames")
            .get(&hp.to_string())
            .as_str()
            .expect("the frames")
            .chars()
            .collect();
        assert_eq!(digits.len(), count);
        for (i, d) in digits.iter().enumerate() {
            let now = start + i as f64 * step + offset;
            let input = gamebar_core::obj! { "reaction" => calm(hp as f64), "now" => now };
            let frame = render(s.as_ref(), &input);
            assert_eq!(
                frame.get("frame").as_str(),
                Some(format!("STFST{hp}{d}").as_str()),
                "hp {hp}, now {now}"
            );
        }
    }
}

#[test]
fn mugshot_matches_the_javascript_for_every_expression_clock_and_reaction() {
    let cases = expected().get("mugshot").get("cases").clone();
    let n = differential(mugshot().as_ref(), Entry::Render, &cases, "input");
    assert!(n >= 1000, "{n} cases");
    // The fixture covers each expression, an unknown one and a clock that is not a number.
    let flashes: Vec<String> = list(&cases)
        .iter()
        .map(|c| json(c.get("input").get("reaction").get("flash")))
        .collect();
    for f in [
        "\"dead\"",
        "\"god\"",
        "\"ouch\"",
        "\"kill\"",
        "\"evl\"",
        "\"tl\"",
        "\"tr\"",
        "\"other\"",
        "\"boom\"",
        "null",
    ] {
        assert!(flashes.iter().any(|x| x == f), "no case with flash {f}");
    }
    assert!(
        list(&cases)
            .iter()
            .any(|c| c.get("input").get("now").as_str() == Some("123"))
    );
}

#[test]
fn mugshot_frames_read_as_the_skin_expects() {
    let s = mugshot();
    let with = |flash: Value, now: Value| {
        let mut r = calm(3.0);
        r.as_obj_mut().unwrap().set("flash", flash);
        let input = gamebar_core::obj! { "reaction" => r, "now" => now };
        render(s.as_ref(), &input)
            .get("frame")
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(with(Value::str("dead"), Value::Num(5.0)), "STFDEAD0");
    assert_eq!(with(Value::str("god"), Value::Num(5.0)), "STFGOD0");
    assert_eq!(with(Value::str("ouch"), Value::Num(5.0)), "STFOUCH3");
    assert_eq!(with(Value::str("tl"), Value::Num(5.0)), "STFTL30");
    assert_eq!(with(Value::str("other"), Value::Num(5.0)), "STFST31");
    assert_eq!(with(Value::Null, Value::str("5")), "STFST31");
    let idle = with(Value::Null, Value::Num(5.0));
    assert_eq!(idle, format!("STFST3{}", hash(2.0) % 3));
}

// --- the Minecraft hotbar ------------------------------------------------------------------------

#[test]
fn hotbar_idle_pick_matches_the_javascript_for_every_number_of_children() {
    let s = hotbar();
    let idle = expected().get("hotbar").get("idle").clone();
    let (start, step, offset) = (
        idle.get("start").to_number(),
        idle.get("step").to_number(),
        idle.get("offset").to_number(),
    );
    let ids = [
        "slot-reset",
        "slot-cost",
        "slot-changes",
        "slot-added",
        "slot-agents",
        "slot-tasks",
        "slot-errors",
        "slot-cpu",
        "slot-clock",
    ];
    for n in 1..=9 {
        let children = Value::Arr(
            ids[..n]
                .iter()
                .map(|id| gamebar_core::obj! { "id" => *id, "width" => 4.0 })
                .collect(),
        );
        let digits = idle
            .get("picks")
            .get(&n.to_string())
            .as_str()
            .expect("the picks")
            .to_string();
        for (b, d) in digits.chars().enumerate() {
            let now = start + b as f64 * step + offset;
            let input = gamebar_core::obj! { "children" => children.clone(), "reaction" => calm(0.0), "now" => now, "state" => gamebar_core::obj!() };
            let out = render(s.as_ref(), &input);
            assert_eq!(
                out.get("selected").to_number(),
                d.to_digit(10).unwrap() as f64,
                "{n} children, now {now}"
            );
        }
    }
}

#[test]
fn hotbar_matches_the_javascript_for_every_reaction_age_and_state() {
    let cases = expected().get("hotbar").get("cases").clone();
    let n = differential(hotbar().as_ref(), Entry::Render, &cases, "input");
    assert!(n >= 1000, "{n} cases");
}

#[test]
fn hotbar_keeps_its_cell_across_ticks_from_the_state_it_returned() {
    let s = hotbar();
    let sequences = expected().get("hotbar").get("sequences").clone();
    let mut steps = 0;
    for seq in list(&sequences) {
        let mut state = gamebar_core::obj!();
        for step in list(seq) {
            let mut input = step.get("input").clone();
            assert_eq!(
                json(input.get("state")),
                json(&state),
                "the state the JavaScript was given"
            );
            input.as_obj_mut().unwrap().set("state", state.clone());
            let out = s.call(Entry::Render, &input, &mut never).expect("the call");
            assert_eq!(
                json(&out.output),
                json(step.get("output")),
                "{}",
                json(&input)
            );
            state = out.state.expect("a state");
            steps += 1;
        }
    }
    assert!(steps >= 150, "{steps} steps");
}

#[test]
fn hotbar_jumps_to_what_just_happened_while_it_is_recent() {
    let s = hotbar();
    let ids = [
        "slot-reset",
        "slot-cost",
        "slot-changes",
        "slot-added",
        "slot-agents",
        "slot-tasks",
        "slot-errors",
        "slot-cpu",
        "slot-clock",
    ];
    let children = Value::Arr(
        ids.iter()
            .map(|id| gamebar_core::obj! { "id" => *id })
            .collect(),
    );
    let at = |expr: &str, age: f64| {
        let mut r = calm(0.0);
        r.as_obj_mut().unwrap().set("expr", Value::str(expr));
        r.as_obj_mut().unwrap().set("exprAge", Value::Num(age));
        let input = gamebar_core::obj! { "children" => children.clone(), "reaction" => r, "now" => 1000.0, "state" => gamebar_core::obj!() };
        render(s.as_ref(), &input).get("selected").to_number()
    };
    assert_eq!(at("ouch", 0.0), 6.0);
    assert_eq!(at("kill", 5.9), 3.0);
    assert_eq!(at("evl", 1.0), 5.0);
    let idle = (hash((1000.0f64 / 7.0).floor()) % 9) as f64;
    assert_eq!(at("ouch", 6.0), idle);
    assert_eq!(at("tl", 0.0), idle);

    let none = gamebar_core::obj! { "children" => Value::Arr(vec![]), "now" => 5.0 };
    let out = s.call(Entry::Render, &none, &mut never).unwrap();
    assert_eq!(json(&out.output), "{}");
    assert!(out.state.is_none(), "no state: the kept one stays");
}

// --- the Minecraft conversation library ----------------------------------------------------------

#[test]
fn minecraft_library_matches_the_javascript_for_every_fact() {
    let cases = expected().get("minecraft").get("cases").clone();
    let n = differential(minecraft().as_ref(), Entry::Conversations, &cases, "facts");
    assert!(n >= 150, "{n} cases");
    let labels: Vec<&str> = list(&cases)
        .iter()
        .filter_map(|c| c.get("label").as_str())
        .collect();
    for l in [
        "hour 5",
        "hour 6",
        "hour 20",
        "hour 21",
        "permission plan",
        "permission only",
        "permission bypass",
        "permission default",
        "family of three with the model",
        "family of two",
        "family missing",
        "ctx unknown",
        "ctx only",
    ] {
        assert!(labels.contains(&l), "no case {l}");
    }
}

#[test]
fn minecraft_casts_three_of_the_family_without_the_running_model() {
    let s = minecraft();
    let facts = gamebar_core::obj! {
        "family" => Value::Arr(["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"].iter().map(|m| Value::str(*m)).collect()),
        "model" => "Sonnet 5.5",
    };
    let out = s.call(Entry::Conversations, &facts, &mut never).unwrap();
    assert_eq!(
        json(out.output.get("cast")),
        r#"{"a":"Fable 5.2","b":"Opus 5.5","c":"Haiku 5.5"}"#
    );
    assert!(out.state.is_none());
}

// --- finding and reading data forms --------------------------------------------------------------

#[test]
fn a_data_form_is_found_next_to_its_script_by_name() {
    assert_eq!(
        data_form_path("/g/doom/scripts/mugshot.js").as_deref(),
        Some("/g/doom/scripts/mugshot.toml")
    );
    assert_eq!(
        data_form_path(r"C:\g\x.js").as_deref(),
        Some(r"C:\g\x.toml")
    );
    assert_eq!(data_form_path("/g/scripts/.js"), None);
    assert_eq!(data_form_path("/g/scripts/x.mjs"), None);

    let mut host = TestHost::new();
    let missing = host.at(&["skin", "nothing.js"]);
    assert!(
        script::load(&mut host, &missing).is_none(),
        "no data form: no engine"
    );
    let bad = host.at(&["skin", "bad.js"]);
    host.put(&host.at(&["skin", "bad.toml"]), "kind = \"lua\"\n");
    let err = script::load(&mut host, &bad).unwrap().err().unwrap();
    assert!(err.contains("not a data program"), "{err}");
}

#[test]
fn a_data_form_names_its_mistakes() {
    let err = |text: &str| DataScript::parse(text).expect_err("an error");
    assert!(err("x = 1").contains("kind is missing"));
    assert!(err("kind = \"frame\"\nkey = \"reaction.flash\"\nother = \"x\"\n[frames]\n[idle]\nevery = 2\nchoices = 0\nframe = \"{pick}\"").contains("choices"));
    assert!(err("kind = \"select\"\n[react]\nkey = \"a\"\nage = \"b\"\nhold = 6\nids = {}\n[idle]\nevery = 7\nspeed = 1").contains("unknown key \"speed\""));
    assert!(err("kind = \"conversations\"\n[cast]\nroles = []\nfallback = []\n[[conversation]]\nkey = \"k\"\nwhen = \"$a <\"\nlines = []").contains("conversation k: when"));
}

#[test]
fn a_call_to_a_function_the_program_does_not_define_fails() {
    let err = mugshot()
        .call(Entry::Conversations, &gamebar_core::obj!(), &mut never)
        .err()
        .unwrap();
    assert!(err.contains("conversations() is not defined"), "{err}");
    let err = minecraft()
        .call(Entry::Render, &gamebar_core::obj!(), &mut never)
        .err()
        .unwrap();
    assert!(err.contains("render() is not defined"), "{err}");
}

// --- the script host: batches answered from data forms -------------------------------------------

/// The runner's clock: moves only while a call runs (see [`CallClock`]).
fn clock() -> CallClock {
    CallClock::new(1000.0)
}

fn bundled(host: &TestHost, parts: &[&str]) -> String {
    let root = repo_root();
    let mut all = vec![root.as_str(), "packages"];
    all.extend(parts);
    host.paths.join(&all)
}

fn call(script: &str, f: Option<&str>, input: Value) -> Value {
    let mut c = gamebar_core::obj! { "script" => script, "skin" => "t.toml@1:2", "input" => input };
    if let Some(f) = f {
        c.as_obj_mut().unwrap().set("fn", Value::str(f));
    }
    c
}

fn batch(
    runner: &mut ScriptRunner,
    host: &mut TestHost,
    calls: Vec<Value>,
    deadline: f64,
) -> String {
    let request = gamebar_core::obj! { "calls" => Value::Arr(calls), "deadlineMs" => deadline };
    json(&runner.run_batch(host, &request).expect("a batch"))
}

/// A path as it appears inside a JSON string.
fn esc(path: &str) -> String {
    path.replace('\\', "\\\\")
}

fn calm_face() -> Value {
    gamebar_core::obj! { "reaction" => calm(0.0), "now" => 5.0 }
}

#[test]
fn the_runner_answers_a_batch_as_3x_does() {
    let mut host = TestHost::new();
    let face = bundled(&host, &["doom", "scripts", "mugshot.js"]);
    let library = bundled(&host, &["minecraft", "conversations", "minecraft.js"]);
    let mut runner = clock().runner();
    let mut reaction = calm(3.0);
    reaction
        .as_obj_mut()
        .unwrap()
        .set("flash", Value::str("ouch"));
    let facts = gamebar_core::obj! { "family" => Value::Arr(vec![]) };
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            call(
                &face,
                None,
                gamebar_core::obj! { "reaction" => reaction, "now" => 5.0 },
            ),
            call(&library, Some("conversations"), facts.clone()),
        ],
        40.0,
    );
    let said = json(
        &minecraft()
            .call(Entry::Conversations, &facts, &mut never)
            .unwrap()
            .output,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"ok","output":{{"frame":"STFOUCH3"}}}},{{"status":"ok","output":{said}}}]"#
        )
    );
}

#[test]
fn a_script_without_a_data_form_fails_and_stays_off_until_one_is_there() {
    let mut host = TestHost::new();
    let script = host.at(&["skin", "face.js"]);
    let form = host.at(&["skin", "face.toml"]);
    let mut runner = clock().runner();
    let off = format!(
        r#"{{"status":"disabled","message":"{}: disabled after an earlier failure"}}"#,
        esc(&script)
    );
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            call(&script, None, Value::Null),
            call(&script, None, Value::Null),
        ],
        40.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"error","message":"{}: Error: cannot load: there is no data form {} next to it"}},{off}]"#,
            esc(&script),
            esc(&form)
        )
    );
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, None, Value::Null)],
        20.0,
    );
    assert_eq!(got, format!("[{off}]"));
    // The data form arrives: its stamp changed, so the script runs again.
    host.put(
        &form,
        "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = \"I{pick}\"\n",
    );
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, None, gamebar_core::obj! { "now" => 1.0 })],
        20.0,
    );
    assert_eq!(got, r#"[{"status":"ok","output":{"frame":"I0"}}]"#);
}

#[test]
fn a_call_to_an_entry_the_script_lacks_is_an_error() {
    let mut host = TestHost::new();
    let face = bundled(&host, &["doom", "scripts", "mugshot.js"]);
    let mut runner = clock().runner();
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            call(&face, Some("speak"), Value::Null),
            call(&face, Some("conversations"), Value::Null),
        ],
        40.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"error","message":"{0}: Error: the script defines no function speak()"}},{{"status":"disabled","message":"{0}: disabled after an earlier failure"}}]"#,
            esc(&face)
        )
    );
    // A function another kind of program defines is missing alike, in the same words.
    let got = batch(
        &mut clock().runner(),
        &mut host,
        vec![call(&face, Some("conversations"), Value::Null)],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"error","message":"{}: Error: the script defines no function conversations()"}}]"#,
            esc(&face)
        )
    );
}

#[test]
fn the_input_travels_as_json_as_through_3x_worker() {
    let mut host = TestHost::new();
    let script = host.at(&["skin", "age.js"]);
    host.put(
        &host.at(&["skin", "age.toml"]),
        "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = \"{reaction.exprAge}\"\n",
    );
    let input = gamebar_core::obj! {
        "reaction" => gamebar_core::obj! { "exprAge" => f64::INFINITY },
        "now" => 1.0,
    };
    let got = batch(
        &mut clock().runner(),
        &mut host,
        vec![call(&script, None, input)],
        20.0,
    );
    // An age of Infinity arrives as null.
    assert_eq!(got, r#"[{"status":"ok","output":{"frame":"null"}}]"#);
}

#[test]
fn a_script_past_its_budget_cools_down_longer_each_time_in_a_row() {
    let mut host = TestHost::new();
    let face = bundled(&host, &["doom", "scripts", "mugshot.js"]);
    let clock = clock();
    let mut runner = clock.runner();
    let late = |streak: u32, retry: u32| {
        format!(
            r#"[{{"status":"timeout","message":"{}: ran past its 20 ms budget and was stopped","retryMs":{retry},"streak":{streak}}}]"#,
            esc(&face)
        )
    };
    // Every call takes 25 ms, longer than its 20 ms budget.
    clock.cost.set(25.0);
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&face, None, calm_face())],
        20.0,
    );
    assert_eq!(got, late(1, 2000));
    // While it cools down it is not called.
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&face, None, calm_face())],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"disabled","cooling":true,"streak":1,"message":"{}: stopped after running past its budget; retried in 2 s"}}]"#,
            esc(&face)
        )
    );
    clock.time.set(clock.time.get() + 2_000.0);
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&face, None, calm_face())],
        20.0,
    );
    assert_eq!(got, late(2, 4000));
    // A call that returns in time ends the streak.
    clock.time.set(clock.time.get() + 4_000.0);
    clock.cost.set(0.0);
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&face, None, calm_face())],
        20.0,
    );
    assert!(got.starts_with(r#"[{"status":"ok""#), "{got}");
    clock.cost.set(25.0);
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&face, None, calm_face())],
        20.0,
    );
    assert_eq!(got, late(1, 2000));
}

// The deadline tests below replay recorded runs of a reference script host (the default 20 ms
// budget and 40 ms grace) on scripts that busy-wait `input.ms`, throw, or loop forever. Each
// recorded result is quoted next to its replay; `<d>` is the scripts' folder. A loop takes 30 ms
// on the test clock: the reference host stopped a loop on its 20 ms budget after 27 to 37 ms.

/// A host with the scripts of the deadline tests: `slow.js` returns `{ frame: "S<i>" }`, `loop.js`
/// returns `{ frame: "M" }` (each call takes its input's `ms` on the test clock), and `throw.js`
/// has no data form, so every call to it fails.
fn deadline_scripts() -> (TestHost, String, String, String) {
    let mut host = TestHost::new();
    let form = |frame: &str| {
        format!(
            "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = \"{frame}\"\n"
        )
    };
    host.put(&host.at(&["skin", "slow.toml"]), &form("S{i}"));
    host.put(&host.at(&["skin", "loop.toml"]), &form("M"));
    let (slow, looping, throw) = (
        host.at(&["skin", "slow.js"]),
        host.at(&["skin", "loop.js"]),
        host.at(&["skin", "throw.js"]),
    );
    (host, slow, looping, throw)
}

/// A call to `script` for `skin`, taking `ms` on the test clock.
fn timed(script: &str, skin: &str, ms: f64, i: f64) -> Value {
    gamebar_core::obj! {
        "script" => script,
        "skin" => skin,
        "input" => gamebar_core::obj! { "now" => 1.0, "i" => i, "ms" => ms },
    }
}

fn skipped(n: usize) -> String {
    format!("[{}]", vec![r#"{"status":"skipped"}"#; n].join(","))
}

#[test]
fn a_batch_still_running_at_its_deadline_is_skipped_whole_as_3x_skips_it() {
    let (mut host, slow, ..) = deadline_scripts();
    let mut runner = clock().runner();
    let skin = "t.toml@1:2";
    // Recorded: [slow 15, slow 15], deadlineMs 0 -> done in 30 ms, within the 40 ms grace:
    // [{"status":"ok","output":{"frame":"S1"}},{"status":"ok","output":{"frame":"S2"}}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![timed(&slow, skin, 15.0, 1.0), timed(&slow, skin, 15.0, 2.0)],
        0.0,
    );
    assert_eq!(
        got,
        r#"[{"status":"ok","output":{"frame":"S1"}},{"status":"ok","output":{"frame":"S2"}}]"#
    );
    // Recorded: [slow 15 x4], deadlineMs 0 -> still running at 40 ms: every call skipped, the two
    // that had returned included: [{"status":"skipped"} x4]
    let got = batch(
        &mut runner,
        &mut host,
        (1..=4)
            .map(|i| timed(&slow, skin, 15.0, i as f64))
            .collect(),
        0.0,
    );
    assert_eq!(got, skipped(4));
    // Recorded, the next batch: [slow 1], deadlineMs 20: [{"status":"ok","output":{"frame":"S5"}}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![timed(&slow, skin, 1.0, 5.0)],
        20.0,
    );
    assert_eq!(got, r#"[{"status":"ok","output":{"frame":"S5"}}]"#);
}

#[test]
fn a_failure_in_a_cut_batch_turns_its_script_off_at_the_next_batch() {
    let (mut host, slow, _, throw) = deadline_scripts();
    let mut runner = clock().runner();
    // Recorded: [throw (skin g@1), slow 15 x4], deadlineMs 0 -> [{"status":"skipped"} x5]
    let mut calls = vec![timed(&throw, "g@1", 0.0, 0.0)];
    calls.extend((1..=4).map(|i| timed(&slow, "t.toml@1:2", 15.0, i as f64)));
    assert_eq!(batch(&mut runner, &mut host, calls, 0.0), skipped(5));
    // Recorded, the next batch once the cut one has finished: [throw (skin g@1)] ->
    // [{"status":"disabled","message":"<d>/throw.js: disabled after an earlier failure"}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![timed(&throw, "g@1", 0.0, 0.0)],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"disabled","message":"{}: disabled after an earlier failure"}}]"#,
            esc(&throw)
        )
    );
}

#[test]
fn a_call_late_in_a_cut_batch_cools_down_from_the_next_batch() {
    let (mut host, slow, looping, _) = deadline_scripts();
    let mut runner = clock().runner();
    let skin = "t.toml@1:2";
    // Recorded: [slow 15, slow 15, loop (skin h@1)], deadlineMs 0 -> the loop had run 10 ms of
    // its 20 ms budget at 40 ms: [{"status":"skipped"} x3]
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            timed(&slow, skin, 15.0, 1.0),
            timed(&slow, skin, 15.0, 2.0),
            timed(&looping, "h@1", 30.0, 0.0),
        ],
        0.0,
    );
    assert_eq!(got, skipped(3));
    // Recorded, the next batch: [loop (skin h@1)] -> [{"status":"disabled","cooling":true,
    // "streak":1,"message":"<d>/maybe.js: stopped after running past its budget; retried in 2 s"}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![timed(&looping, "h@1", 0.0, 0.0)],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"disabled","cooling":true,"streak":1,"message":"{}: stopped after running past its budget; retried in 2 s"}}]"#,
            esc(&looping)
        )
    );
}

#[test]
fn a_call_past_its_budget_at_the_deadline_is_its_timeout_not_a_cut() {
    let (mut host, slow, looping, _) = deadline_scripts();
    let mut runner = clock().runner();
    // Recorded: [slow 15, loop (skin k@1)], deadlineMs 0 -> the loop is stopped at its budget:
    // [{"status":"ok","output":{"frame":"S1"}},{"status":"timeout","message":"<d>/maybe.js: ran
    // past its 20 ms budget and was stopped","retryMs":2000,"streak":1}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            timed(&slow, "t.toml@1:2", 15.0, 1.0),
            timed(&looping, "k@1", 30.0, 0.0),
        ],
        0.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"ok","output":{{"frame":"S1"}}}},{{"status":"timeout","message":"{}: ran past its 20 ms budget and was stopped","retryMs":2000,"streak":1}}]"#,
            esc(&looping)
        )
    );
}

#[test]
fn the_cut_moves_once_for_a_call_past_its_budget_and_the_calls_after_it_run() {
    // Each of the five recorded batches with deadlineMs 0 below gave the same results in 20 runs
    // of 20, the follow-up batch in 3 of 3. Every call has its own skin, so no timeout cools a
    // later batch's script.
    let (mut host, slow, looping, _) = deadline_scripts();
    let mut runner = clock().runner();
    let timeout = format!(
        r#"{{"status":"timeout","message":"{}: ran past its 20 ms budget and was stopped","retryMs":2000,"streak":1}}"#,
        esc(&looping)
    );
    let ok = |i: u32| format!(r#"{{"status":"ok","output":{{"frame":"S{i}"}}}}"#);
    let mut run = |calls: Vec<Value>| batch(&mut runner, &mut host, calls, 0.0);
    // Recorded: [slow 15, loop (skin p@1), ok], deadlineMs 0 -> the loop, started at 15 ms, is past
    // its budget at the cut (40 ms): the host waits until 15 + 20 + 40 + 1 ms, and the call after
    // the loop returns by then: [{"status":"ok","output":{"frame":"S1"}},{"status":"timeout",
    // "message":"<d>/maybe.js: ran past its 20 ms budget and was stopped","retryMs":2000,
    // "streak":1},{"status":"ok","output":{"frame":"A","n":1}}]
    let got = run(vec![
        timed(&slow, "p@0", 15.0, 1.0),
        timed(&looping, "p@1", 30.0, 0.0),
        timed(&slow, "p@2", 0.0, 3.0),
    ]);
    assert_eq!(got, format!("[{},{timeout},{}]", ok(1), ok(3)));
    // Recorded: [slow 15, loop (skin q@1), slow 15] -> [{"status":"ok","output":{"frame":"S1"}},
    // {"status":"timeout",...},{"status":"ok","output":{"frame":"S3"}}]
    let got = run(vec![
        timed(&slow, "q@0", 15.0, 1.0),
        timed(&looping, "q@1", 30.0, 0.0),
        timed(&slow, "q@2", 15.0, 3.0),
    ]);
    assert_eq!(got, format!("[{},{timeout},{}]", ok(1), ok(3)));
    // Recorded: [slow 14, loop, slow 15] -> [{"status":"ok","output":{"frame":"S1"}},
    // {"status":"timeout",...},{"status":"ok","output":{"frame":"S3"}}]
    let got = run(vec![
        timed(&slow, "r@0", 14.0, 1.0),
        timed(&looping, "r@1", 30.0, 0.0),
        timed(&slow, "r@2", 15.0, 3.0),
    ]);
    assert_eq!(got, format!("[{},{timeout},{}]", ok(1), ok(3)));
    // Recorded: [slow 14, loop, slow 15 x4] -> still running at the moved cut (75 ms), in a call
    // within its budget: [{"status":"skipped"} x6]
    let mut calls = vec![
        timed(&slow, "s@0", 14.0, 1.0),
        timed(&looping, "s@1", 30.0, 0.0),
    ];
    calls.extend((3..=6).map(|i| timed(&slow, &format!("s@{i}"), 15.0, i as f64)));
    assert_eq!(run(calls), skipped(6));
    // Recorded: [loop, slow 18] -> the loop returned before the cut, and the call running at it is
    // within its budget: the cut does not move: [{"status":"skipped"} x2]
    let got = run(vec![
        timed(&looping, "u@1", 30.0, 0.0),
        timed(&slow, "u@2", 18.0, 2.0),
    ]);
    assert_eq!(got, skipped(2));
    // Recorded, after the first batch: [loop (skin p@1), ok], deadlineMs 20 -> the loop cools down:
    // [{"status":"disabled","cooling":true,"streak":1,"message":"<d>/maybe.js: stopped after
    // running past its budget; retried in 2 s"},{"status":"ok","output":{"frame":"A","n":2}}]
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            timed(&looping, "p@1", 0.0, 0.0),
            timed(&slow, "p@2", 0.0, 4.0),
        ],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"disabled","cooling":true,"streak":1,"message":"{}: stopped after running past its budget; retried in 2 s"}},{}]"#,
            esc(&looping),
            ok(4)
        )
    );
    // Not a recording: the call the cut moved for is itself still running at the moved cut
    // (15 + 61 ms). The data engine's call cannot run that long, and here it is the timeout and
    // the call after it is skipped.
    let got = batch(
        &mut runner,
        &mut host,
        vec![
            timed(&slow, "v@0", 15.0, 1.0),
            timed(&looping, "v@1", 70.0, 0.0),
            timed(&slow, "v@2", 0.0, 3.0),
        ],
        0.0,
    );
    assert_eq!(
        got,
        format!(r#"[{},{timeout},{{"status":"skipped"}}]"#, ok(1))
    );
}

// --- bounds on a data form's work ----------------------------------------------------------------

/// A frame data form of exactly `size` bytes, padded with a comment.
fn frame_form_of(size: usize) -> String {
    let body = "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = \"I{pick}\"\n";
    let pad = size - body.len() - 2;
    format!("{body}#{}\n", "x".repeat(pad))
}

#[test]
fn a_data_form_over_the_size_limit_is_refused_and_one_at_it_loads() {
    let max = script::MAX_DATA_FORM_BYTES as usize;
    // The bundled forms are far below the limit.
    let mut probe = TestHost::new();
    for parts in [
        ["doom", "scripts", "mugshot.toml"],
        ["minecraft", "scripts", "hotbar-highlight.toml"],
        ["minecraft", "conversations", "minecraft.toml"],
    ] {
        let size = probe
            .stat(&bundled(&probe, &parts))
            .expect("a bundled form")
            .size;
        assert!(size * 16 < max as u64, "{parts:?}: {size} bytes");
    }

    let mut host = TestHost::new();
    let script = host.at(&["skin", "big.js"]);
    let form = host.at(&["skin", "big.toml"]);
    host.put(&form, &frame_form_of(max));
    assert!(
        script::load(&mut host, &script).expect("a form").is_ok(),
        "at the limit: loads"
    );
    host.put(&form, &frame_form_of(max + 1));
    let err = script::load(&mut host, &script)
        .expect("a form")
        .err()
        .expect("refused");
    assert_eq!(
        err,
        format!(
            "{form}: the data form is {} bytes, over the limit of {max}",
            max + 1
        )
    );
    // Through the script host: the same error as a form that does not parse.
    let got = batch(
        &mut clock().runner(),
        &mut host,
        vec![call(&script, None, gamebar_core::obj! { "now" => 1.0 })],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"error","message":"{}: Error: cannot load: {}"}}]"#,
            esc(&script),
            esc(&err)
        )
    );
}

/// A conversation library with `lets` values, `conversations` conversations and `lines` lines in
/// all, spread over the conversations; each value, condition and line reads the last value, so
/// every lookup scans all of them.
fn library(lets: usize, conversations: usize, lines: usize) -> String {
    let mut t = String::from("kind = \"conversations\"\n[cast]\nroles = [\"a\"]\nfallback = []\n");
    if lets > 0 {
        t.push_str("[let]\nv0 = \"$n\"\n");
        for i in 1..lets {
            t.push_str(&format!("v{i} = \"$v{} + 1\"\n", i - 1));
        }
    }
    let last = if lets > 0 {
        format!("$v{}", lets - 1)
    } else {
        "$n".into()
    };
    for c in 0..conversations {
        let mine = lines / conversations + usize::from(c < lines % conversations);
        let said: Vec<String> = (0..mine)
            .map(|_| format!("[\"a\", \"={last} + {last}\"]"))
            .collect();
        t.push_str(&format!(
            "[[conversation]]\nkey = \"k{c}\"\nwhen = \"{last} > 0\"\nlines = [{}]\n",
            said.join(", ")
        ));
    }
    t
}

#[test]
fn a_library_is_refused_past_its_counts_and_runs_at_them_within_its_budget() {
    use gamebar_core::script::data::{MAX_CONVERSATIONS, MAX_LETS, MAX_LINES};
    let parse = |t: &str| DataScript::parse(t).map(|_| ()).map_err(|e| e.to_string());
    let at_caps = library(MAX_LETS, MAX_CONVERSATIONS, MAX_LINES);
    assert!(
        at_caps.len() as u64 <= script::MAX_DATA_FORM_BYTES,
        "{} bytes",
        at_caps.len()
    );
    assert_eq!(parse(&at_caps), Ok(()));
    let err = parse(&library(MAX_LETS + 1, 1, 1)).unwrap_err();
    assert!(
        err.contains("holds 65 values, over the limit of 64"),
        "{err}"
    );
    let err = parse(&library(1, MAX_CONVERSATIONS + 1, MAX_CONVERSATIONS + 1)).unwrap_err();
    assert!(
        err.contains("501 conversations, over the limit of 500"),
        "{err}"
    );
    let err = parse(&library(1, 10, MAX_LINES + 1)).unwrap_err();
    assert!(err.contains("more than 2000 lines"), "{err}");
    // A conditional line and the line it guards count as two.
    let nested = |lines: usize| {
        let mut t = library(1, 1, lines - 2);
        t.push_str("[[conversation]]\nkey = \"n\"\nlines = [{ when = \"true\", line = \"x\" }]\n");
        t
    };
    assert_eq!(parse(&nested(MAX_LINES)), Ok(()));
    assert!(parse(&nested(MAX_LINES + 1)).is_err());

    // At every limit at once a call stays well inside its 20 ms budget in a release build; the
    // bound here is loose, for a debug build on a loaded machine. The call runs on a clock that
    // does not move, so a slow run fails the bound below with its time, never the call.
    let s = DataScript::parse(&at_caps).unwrap();
    let facts = gamebar_core::obj! { "n" => 1.0 };
    let start = std::time::Instant::now();
    let out = s
        .call(Entry::Conversations, &facts, &mut never)
        .expect("the call");
    let took = start.elapsed();
    assert_eq!(
        list(out.output.get("conversations").get("k0")).len(),
        MAX_LINES / MAX_CONVERSATIONS
    );
    assert!(took < Duration::from_millis(500), "{took:?}");
    eprintln!("a call at every limit took {took:?}");
}

/// The idle frame a frame program with `template` as its idle frame draws for `input`.
fn idle_frame(template: &str, input: Value) -> String {
    let text = format!(
        "kind = \"frame\"\nkey = \"k\"\nother = \"X\"\n[frames]\n[idle]\nevery = 2\nchoices = 1\nframe = '{template}'\n"
    );
    let s = DataScript::parse(&text).expect("the form parses");
    let out = s.call(Entry::Render, &input, &mut never).expect("the call");
    out.output
        .get("frame")
        .as_str()
        .expect("a frame")
        .to_string()
}

#[test]
fn a_brace_that_opens_no_placeholder_is_text() {
    let input = || {
        gamebar_core::obj! {
            "now" => 1.0, "a" => "A", "b" => "B", "c" => gamebar_core::obj! { "d" => "D" },
        }
    };
    for (template, frame) in [
        ("{", "{"),
        ("}", "}"),
        ("{}", "{}"),
        ("{a}", "A"),
        ("{a{b}", "{aB"),
        ("{{pick}}", "{0}"),
        ("{{a}", "{A"),
        ("{a}}", "A}"),
        ("}{a}{", "}A{"),
        ("{1a}", "{1a}"),
        ("{c.d}", "D"),
        ("{c.}", "{c.}"),
        ("{c.d{a}", "{c.dA"),
        ("{ a}", "{ a}"),
        ("{x}", "undefined"),
        ("{a", "{a"),
    ] {
        assert_eq!(idle_frame(template, input()), frame, "template {template}");
    }
}

#[test]
fn a_template_of_a_million_braces_reads_in_linear_time() {
    let braces = "{".repeat(1_000_000);
    let start = std::time::Instant::now();
    let frame = idle_frame(&braces, gamebar_core::obj! { "now" => 1.0 });
    let took = start.elapsed();
    assert!(frame == braces, "the braces are drawn as text");
    // Linear reading takes milliseconds; the quadratic one took about 30 s in a release build.
    assert!(took < Duration::from_secs(3), "{took:?}");
    let mixed = "{a{".repeat(300_000);
    let start = std::time::Instant::now();
    let frame = idle_frame(&mixed, gamebar_core::obj! { "now" => 1.0, "a" => "A" });
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert!(
        frame == "{a{".repeat(300_000),
        "no closing brace: every brace is text"
    );
}

/// Parses `text` as a data form on a thread with a 1 MiB stack, the main thread's on Windows;
/// returns the error, or None when it parses. A stack overflow aborts the test process.
fn parse_on_small_stack(text: String) -> Option<String> {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || DataScript::parse(&text).err())
        .expect("a thread")
        .join()
        .expect("the parse returns")
}

/// A library whose one line is `depth` conditional lines, each guarding the next.
fn nested_lines(depth: usize) -> String {
    let line = (0..depth).fold("\"x\"".to_string(), |inner, _| {
        format!("{{ when = \"true\", line = {inner} }}")
    });
    format!(
        "kind = \"conversations\"\n[cast]\nroles = []\nfallback = []\n[[conversation]]\nkey = \"k\"\nlines = [{line}]\n"
    )
}

#[test]
fn a_hostile_data_form_is_refused_without_overflowing_the_stack() {
    // A nest of 60 conditions is a library like any other, read within the small stack.
    assert_eq!(parse_on_small_stack(nested_lines(60)), None);
    // Deeper nests are refused by the TOML reader's depth limit before the engine reads a line.
    let err = parse_on_small_stack(nested_lines(200)).expect("a 200-deep nest is refused");
    assert!(err.contains("max recursion depth"), "{err}");
    let deep = format!(
        "kind = \"frame\"\nkey = \"k\"\nother = {}{}\n",
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    let err = parse_on_small_stack(deep).expect("a 100000-deep array is refused");
    assert!(err.contains("max recursion depth"), "{err}");
}

/// A library whose `[let]` values are `lets` (name, expression) and whose one conversation says
/// `lines`.
fn library_of(lets: &[(String, String)], lines: &[String]) -> String {
    let mut t =
        String::from("kind = \"conversations\"\n[cast]\nroles = []\nfallback = []\n[let]\n");
    for (name, e) in lets {
        t.push_str(&format!("{name} = \"{e}\"\n"));
    }
    let lines: Vec<String> = lines.iter().map(|l| format!("\"={l}\"")).collect();
    t.push_str(&format!(
        "[[conversation]]\nkey = \"k\"\nlines = [{}]\n",
        lines.join(", ")
    ));
    t
}

#[test]
fn a_library_text_past_its_limit_fails_the_call() {
    use gamebar_core::script::data::{MAX_LETS, MAX_TEXT};
    let call = |t: &str| {
        DataScript::parse(t)
            .expect("the form parses")
            .call(Entry::Conversations, &gamebar_core::obj! {}, &mut never)
            .map(|o| json(o.output.get("conversations")))
    };
    // Each value joins the one before to itself: without a limit, 64 values make a text of
    // 2^63 bytes. The value of 1024 bytes is the last one allowed.
    let mut lets = vec![("v0".to_string(), "'x'".to_string())];
    for i in 1..MAX_LETS {
        lets.push((format!("v{i}"), format!("$v{0} || $v{0}", i - 1)));
    }
    let err = call(&library_of(&lets, &["len($v63)".into()])).unwrap_err();
    assert_eq!(err, "let.v11: a text of 2048 bytes, over the limit of 1024");
    assert_eq!(
        call(&library_of(&lets[..11], &["len($v10)".into()])),
        Ok(format!(r#"{{"k":[{MAX_TEXT}]}}"#))
    );
    // A line is held to the limit too.
    let err = call(&library_of(&lets[..11], &["$v10 || 'x'".into()])).unwrap_err();
    assert_eq!(
        err,
        "conversation k: a text of 1025 bytes, over the limit of 1024"
    );
}

#[test]
fn a_fact_over_the_text_limit_is_passed_on_and_only_a_text_built_from_it_fails() {
    // Claude Code's identifiers (`$effort`, `$advisor`) reach the library unclipped; the
    // JavaScript says a long one like any other (the fixture's "effort and advisor over 1 KiB"
    // case). A condition is only tested, and a value or line that passes a fact on as it is builds
    // nothing.
    let effort = "e".repeat(1500);
    let facts = gamebar_core::obj! { "effort" => effort.as_str() };
    let call = |lets: &str, lines: &str| {
        let t = format!(
            "kind = \"conversations\"\n[cast]\nroles = []\nfallback = []\n[let]\n{lets}\n[[conversation]]\nkey = \"k\"\nwhen = \"$effort || $effort\"\nlines = [{lines}]\n"
        );
        DataScript::parse(&t)
            .expect("the form parses")
            .call(Entry::Conversations, &facts, &mut never)
            .map(|o| json(o.output.get("conversations")))
    };
    assert_eq!(
        call(
            "e = \"$effort\"",
            "\"=$effort\", [\"me\", \"=$e\"], { when = \"$e || 'x'\", line = \"=coalesce($advisor, $effort)\" }"
        ),
        Ok(format!(
            r#"{{"k":["{effort}",["me","{effort}"],"{effort}"]}}"#
        ))
    );
    // A text built from it is held to the limit, as a value and as a line.
    assert_eq!(
        call("e = \"'x' || $effort\"", "\"=$e\""),
        Err("let.e: a text of 1501 bytes, over the limit of 1024".into())
    );
    assert_eq!(
        call("e = \"$effort\"", "[\"me\", \"=$e || '!'\"]"),
        Err("conversation k: a text of 1501 bytes, over the limit of 1024".into())
    );
}

#[test]
fn a_library_call_stops_once_past_its_budget() {
    // A value of 1024 bytes joined to itself 999 times in each line builds 1 MB a line, though the
    // line itself is only a number. The joins are linear and the call stops after the line during
    // which it ran past its budget.
    let mut lets = vec![("v0".to_string(), "'xxxxxxxx'".to_string())];
    lets.push(("v1".into(), vec!["$v0"; 128].join(" || ")));
    let line = format!("len({})", vec!["$v1"; 999].join(" || "));
    let t = library_of(&lets, &vec![line; 32]);
    assert!(
        t.len() as u64 <= script::MAX_DATA_FORM_BYTES,
        "{} bytes",
        t.len()
    );
    let s = DataScript::parse(&t).expect("the form parses");
    // One line: the joins take linear time (quadratic, this line took about 0.5 s in a release
    // build).
    let one = DataScript::parse(&library_of(
        &lets,
        &[format!("len({})", vec!["$v1"; 999].join(" || "))],
    ))
    .expect("the form parses");
    let start = std::time::Instant::now();
    let out = one
        .call(Entry::Conversations, &gamebar_core::obj! {}, &mut never)
        .expect("the call");
    assert_eq!(json(out.output.get("conversations")), r#"{"k":[1022976]}"#);
    let line_took = start.elapsed();
    eprintln!("one line of 1 MB joins: {line_took:?}");
    assert!(line_took < Duration::from_millis(150), "{line_took:?}");
    // The probe says the call is past its budget from its third ask on: after the two values and
    // the first line. The call stops there and does not say the other 31 lines.
    let mut asks = 0;
    let r = s.call(Entry::Conversations, &gamebar_core::obj! {}, &mut || {
        asks += 1;
        asks >= 3
    });
    assert_eq!(r.err().as_deref(), Some("ran past its budget"));
    assert_eq!(asks, 3);
}

/// A host with a conversation library at `skin/lib.toml` saying `lines`; returns the host and the
/// library's script path.
fn library_host(lines: &[String]) -> (TestHost, String) {
    let mut host = TestHost::new();
    host.put(&host.at(&["skin", "lib.toml"]), &library_of(&[], lines));
    let script = host.at(&["skin", "lib.js"]);
    (host, script)
}

#[test]
fn a_library_call_on_a_clock_that_does_not_move_runs_to_its_end() {
    // 32 lines of 1 MB joins take longer than 20 ms of real time, in a release build too, but the
    // budget is measured on the runner's clock alone.
    let mut lets = vec![("v0".to_string(), "'xxxxxxxx'".to_string())];
    lets.push(("v1".into(), vec!["$v0"; 128].join(" || ")));
    let line = format!("len({})", vec!["$v1"; 999].join(" || "));
    let mut host = TestHost::new();
    host.put(
        &host.at(&["skin", "lib.toml"]),
        &library_of(&lets, &vec![line; 32]),
    );
    let script = host.at(&["skin", "lib.js"]);
    let mut runner = ScriptRunner::new(|| 0.0);
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, Some("conversations"), gamebar_core::obj! {})],
        20.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"ok","output":{{"cast":{{}},"conversations":{{"k":[{}]}}}}}}]"#,
            vec!["1022976"; 32].join(",")
        )
    );
}

#[test]
fn facts_passed_on_inside_a_render_are_not_charged_to_it() {
    // 17 lines each pass on a 1 MiB fact: told whether a long text was only passed on, the check
    // compares against the fact itself, so nothing is copied after a line's own meter ends.
    let facts = gamebar_core::obj! { "big" => Value::str("x".repeat(1 << 20)) };
    let _render = meter_values();
    let out = DataScript::parse(&library_of(&[], &vec!["$big".to_string(); 17]))
        .expect("the form parses")
        .call(Entry::Conversations, &facts, &mut never)
        .expect("the call succeeds");
    let lines = out.output.get("conversations").get("k").clone();
    assert!(matches!(&lines, Value::Arr(a) if a.len() == 17));
    assert_eq!(values_built(), 0);
}

#[test]
fn a_library_expression_past_the_value_meter_fails_the_call() {
    let facts = gamebar_core::obj! { "big" => Value::str("x".repeat(1 << 20)) };
    let call = |line: String| {
        DataScript::parse(&library_of(&[], &[line]))
            .expect("the form parses")
            .call(Entry::Conversations, &facts, &mut never)
            .map(|o| json(o.output.get("conversations")))
    };
    // Each read of the 1 MiB fact is charged, and so is the text each join adds: 8 reads build
    // 15 MiB, 9 build 17.
    assert_eq!(
        call(format!("len({})", ["$big"; 8].join(" || "))),
        Ok(format!(r#"{{"k":[{}]}}"#, 8 << 20))
    );
    let err = call(format!("len({})", ["$big"; 9].join(" || "))).unwrap_err();
    assert!(
        err.contains("an expression builds more than 16 MiB"),
        "{err}"
    );
}

#[test]
fn a_library_call_inside_a_render_is_not_charged_to_the_render() {
    // 32 lines that each join 1 MB: past the 16 MiB a render's expressions may build together,
    // but each line on its own is well within it.
    let mut lets = vec![("v0".to_string(), "'xxxxxxxx'".to_string())];
    lets.push(("v1".into(), vec!["$v0"; 128].join(" || ")));
    let line = format!("len({})", vec!["$v1"; 999].join(" || "));
    let mut host = TestHost::new();
    host.put(
        &host.at(&["skin", "lib.toml"]),
        &library_of(&lets, &vec![line; 32]),
    );
    let script = host.at(&["skin", "lib.js"]);
    let mut runner = ScriptRunner::new(|| 0.0);
    let _render = meter_values();
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, Some("conversations"), gamebar_core::obj! {})],
        20.0,
    );
    assert!(got.contains(&vec!["1022976"; 32].join(",")), "{got}");
    assert_eq!(values_built(), 0);
}

#[test]
fn a_library_call_past_its_budget_on_the_runners_clock_is_a_timeout() {
    // A clock that moves 1 ms each time it is read: only the probe reads it while the call runs,
    // once after each line, so the call is past its 20 ms budget during its 21st line or so. It
    // stops there and the runner reports a timeout and cools the library down, as for any script
    // that runs past its budget.
    let (mut host, script) = library_host(&vec!["1".to_string(); 64]);
    let mut t = 1000.0;
    let mut runner = ScriptRunner::new(move || {
        t += 1.0;
        t
    });
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, Some("conversations"), gamebar_core::obj! {})],
        1000.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"timeout","message":"{}: ran past its 20 ms budget and was stopped","retryMs":2000,"streak":1}}]"#,
            esc(&script)
        )
    );
    let got = batch(
        &mut runner,
        &mut host,
        vec![call(&script, Some("conversations"), gamebar_core::obj! {})],
        1000.0,
    );
    assert_eq!(
        got,
        format!(
            r#"[{{"status":"disabled","cooling":true,"streak":1,"message":"{}: stopped after running past its budget; retried in 2 s"}}]"#,
            esc(&script)
        )
    );
}
