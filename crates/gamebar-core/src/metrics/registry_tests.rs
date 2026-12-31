use serde_json::{Value, json};

use super::catalogue::{CATALOGUE, Source};
use super::registry::Registry;
use super::testhost::MemHost;
use super::value::{MetricValue, Values};
use crate::json::{parse, stringify};

const POOL: &str = "/rt/shared.json";
const TRANSCRIPT: &str = "/t/s1.jsonl";

fn payload() -> Value {
    json!({ "session_id": "s1", "cwd": "/work/p", "transcript_path": TRANSCRIPT })
}

fn demanding(keys: &[&str]) -> Registry {
    let mut r = Registry::new();
    for key in keys {
        assert!(r.demand(1, key, None), "{key}");
    }
    r
}

fn at(r: &mut Registry, h: &mut MemHost, now: f64) -> Values {
    r.collect(h, &mut payload(), now).unwrap()
}

fn reads(h: &MemHost, name: &str) -> usize {
    h.observed.iter().filter(|n| *n == name).count()
}

/// One journal line of the session.
fn event(h: &mut MemHost, name: &str, ev: Value, ts: f64) {
    let line = stringify(&json!({ "name": name, "ev": ev, "ts": ts })) + "\n";
    h.append("/rt/gamebar_s1.json.jsonl", &line);
}

fn ram(h: &mut MemHost, used: Option<f64>) {
    let read = used.map_or(
        Value::Null,
        |u| json!({ "free": 100.0 - u, "total": 100.0 }),
    );
    h.live.entry("sys.ram".into()).or_default().push_back(read);
}

fn num(v: &Values, key: &str) -> Option<f64> {
    v.get(key).and_then(MetricValue::as_num)
}

#[test]
fn a_metric_nobody_demands_is_never_measured() {
    let mut h = MemHost::new();
    event(&mut h, "SubagentStart", json!({ "agent_id": "a1" }), 1.0);
    let costly = [
        "advisor",
        "tasks",
        "subagent",
        "sys.ram",
        "sys.cpu",
        "sys.disk",
        "sys.clock",
    ];
    let v = at(&mut Registry::new(), &mut h, 2.0);
    assert!(v.is_empty(), "{v:?}");
    let mut r = demanding(&["session.id", "activity.errors"]);
    let v = at(&mut r, &mut h, 2.0);
    assert_eq!(v.len(), 2);
    assert_eq!(v["session.id"].as_text(), Some("s1"));
    for name in costly {
        assert_eq!(reads(&h, name), 0, "{name}");
    }
    assert!(h.text("/user/models.json").is_none(), "no family learned");
    // Each is read once it is demanded.
    let all: Vec<&str> = CATALOGUE.iter().map(|m| m.key).collect();
    at(&mut demanding(&all), &mut h, 2.0);
    for name in costly {
        assert_eq!(reads(&h, name), 1, "{name}");
    }
    assert!(h.text("/user/models.json").is_some());
}

#[test]
fn only_catalogued_metrics_can_be_demanded() {
    let mut r = Registry::new();
    assert!(!r.demand(1, "sys.cpu", None));
    assert_eq!(r.every("sys.cpu"), None);
    assert!(r.demand(1, "system.cpu", None));
    for m in CATALOGUE {
        let e = &m.every;
        assert!(
            0.0 < e.min && e.min <= e.default && e.default <= e.max,
            "{}",
            m.key
        );
    }
}

#[test]
fn a_source_is_read_at_the_shortest_demanded_frequency() {
    let mut h = MemHost::new();
    let mut r = Registry::new();
    r.demand(1, "system.cpu", Some(2.0));
    r.demand(2, "system.cores", Some(10.0));
    r.demand(3, "system.cpu", Some(10.0));
    let mut read_at = Vec::new();
    for now in 100..=130 {
        if now == 107 {
            r.release(1);
        }
        let before = reads(&h, "sys.cpu");
        at(&mut r, &mut h, f64::from(now));
        match reads(&h, "sys.cpu") - before {
            0 => {}
            1 => read_at.push(now),
            n => panic!("{n} reads for one render"),
        }
    }
    assert_eq!(read_at, [100, 102, 104, 106, 116, 126]);
}

#[test]
fn a_frequency_stays_within_the_metrics_bounds() {
    let mut r = Registry::new();
    for (asked, got) in [(0.5, 1.0), (7.0, 7.0), (1e9, 3600.0), (f64::NAN, 1.0)] {
        r.demand(1, "system.cpu", Some(asked));
        assert_eq!(r.every("system.cpu"), Some(got), "{asked}");
    }
    r.demand(1, "git.branch", Some(1.0));
    assert_eq!(r.wants(Source::Git), Some(4.0));
    r.release(1);
    assert_eq!(r.wants(Source::Git), None);
}

#[test]
fn a_reading_made_elsewhere_holds_for_three_times_its_frequency() {
    let mut h = MemHost::new();
    let mut r = demanding(&["system.gitbash"]);
    let bash = |r: &mut Registry, h: &mut MemHost, now| num(&at(r, h, now), "system.gitbash");
    r.push(Source::GitBash, 100.0, 0, 4.0, &json!(3));
    assert_eq!(bash(&mut r, &mut h, 112.0), Some(3.0));
    assert_eq!(bash(&mut r, &mut h, 112.5), None);
    // One measured less often than this session asks holds as long as its own frequency says.
    r.push(Source::GitBash, 113.0, 1, 10.0, &json!(4));
    assert_eq!(bash(&mut r, &mut h, 143.0), Some(4.0));
    r.push(Source::GitBash, 113.0, 2, 10.0, &json!(4));
    assert_eq!(bash(&mut r, &mut h, 114.0), None);
}

#[test]
fn what_sessions_share_outlives_a_new_session_and_git_not_a_new_directory() {
    let mut h = MemHost::new();
    let mut r = demanding(&["git.branch", "system.gitbash"]);
    let mut data = payload();
    let mut keys = |r: &mut Registry, data: &Value| {
        let v = r.collect(&mut h, &mut data.clone(), 101.0).unwrap();
        v.keys().copied().collect::<Vec<_>>()
    };
    r.push(Source::Git, 100.0, 0, 30.0, &json!({ "branch": "b" }));
    r.push(Source::GitBash, 100.0, 0, 4.0, &json!(3));
    assert_eq!(keys(&mut r, &data).len(), 2);
    data["session_id"] = json!("s2");
    assert_eq!(keys(&mut r, &data).len(), 2);
    data["cwd"] = json!("/other");
    assert_eq!(keys(&mut r, &data), ["system.gitbash"]);
}

#[test]
fn two_failures_in_a_row_end_a_reading_and_one_success_brings_it_back() {
    let mut h = MemHost::new();
    let mut r = Registry::new();
    r.demand(1, "system.memory", Some(5.0));
    let mut memory = |used: Option<f64>, now: f64| {
        ram(&mut h, used);
        num(&at(&mut r, &mut h, now), "system.memory")
    };
    assert_eq!(memory(Some(40.0), 100.0), Some(40.0));
    assert_eq!(memory(None, 105.0), Some(40.0));
    assert_eq!(memory(None, 110.0), None);
    assert_eq!(memory(Some(60.0), 115.0), Some(60.0));
}

#[test]
fn another_directory_or_session_starts_without_the_old_readings() {
    let mut h = MemHost::new();
    let mut r = Registry::new();
    r.demand(1, "system.disk", Some(60.0));
    let disk = json!({ "blocks": 100.0, "bfree": 40.0 });
    h.live.entry("sys.disk".into()).or_default().push_back(disk);
    assert_eq!(num(&at(&mut r, &mut h, 100.0), "system.disk"), Some(60.0));
    let mut moved = payload();
    moved["cwd"] = json!("/other");
    let v = r.collect(&mut h, &mut moved, 101.0).unwrap();
    assert_eq!((num(&v, "system.disk"), reads(&h, "sys.disk")), (None, 2));
    moved["session_id"] = json!("s2");
    r.collect(&mut h, &mut moved, 102.0).unwrap();
    assert_eq!(reads(&h, "sys.disk"), 3);
}

#[test]
fn a_consult_flashes_god_and_then_the_expression_shows() {
    let consult = |at: &str| {
        let block = json!({ "content": [{ "type": "advisor_tool_result" }] });
        stringify(&json!({ "message": block, "timestamp": at })) + "\n"
    };
    let flash = |r: &mut Registry, h: &mut MemHost, now: f64| {
        let v = at(r, h, now);
        v.get("reaction.flash")
            .and_then(MetricValue::as_text)
            .map(str::to_owned)
    };
    let mut h = MemHost::new();
    let mut r = demanding(&["reaction.flash"]);
    // The session's first consult, after a transcript without one.
    assert_eq!(flash(&mut r, &mut h, 100.0), None);
    h.append(TRANSCRIPT, &consult("t1"));
    event(&mut h, "Stop", json!({}), 103.0);
    assert_eq!(flash(&mut r, &mut h, 101.0).as_deref(), Some("god"));
    assert_eq!(flash(&mut r, &mut h, 103.0).as_deref(), Some("god"));
    assert_eq!(flash(&mut r, &mut h, 104.0).as_deref(), Some("evl"));
    assert_eq!(flash(&mut r, &mut h, 105.0), None);
    // One that was there before the bar is old, also when the transcript's path comes later.
    let mut h = MemHost::new();
    h.append(TRANSCRIPT, &consult("t1"));
    let mut r = demanding(&["reaction.flash"]);
    let mut early = payload();
    early["transcript_path"] = Value::Null;
    r.collect(&mut h, &mut early, 98.0).unwrap();
    assert_eq!(flash(&mut r, &mut h, 100.0), None);
    h.append(TRANSCRIPT, &consult("t2"));
    assert_eq!(flash(&mut r, &mut h, 101.0).as_deref(), Some("god"));
}

#[test]
fn the_effort_is_that_of_the_last_answer_until_the_session_tells_it() {
    let answer = |effort: &str| {
        let line =
            json!({ "type": "assistant", "effort": effort, "advisorModel": "claude-opus-5-5" });
        stringify(&line) + "\n"
    };
    let mut h = MemHost::new();
    // Far behind what is read each time.
    let far = answer("medium") + &(stringify(&json!({ "pad": "x".repeat(2_000_000) })) + "\n");
    let mut r = demanding(&["model.effort", "model.advisor"]);
    let told = |v: &Values| {
        let text = |key| v.get(key).and_then(MetricValue::as_text).map(str::to_owned);
        (text("model.effort"), text("model.advisor"))
    };
    let some = |effort: &str| (Some(effort.to_owned()), Some("Opus 5.5".to_owned()));
    // Before the transcript's place is known there is nothing to read.
    let mut early = payload();
    early["effort"] = Value::Null;
    early["transcript_path"] = Value::Null;
    let v = r.collect(&mut h, &mut early, 96.0).unwrap();
    assert_eq!(told(&v), (None, None));
    let mut session = payload();
    session["effort"] = Value::Null;
    // One that is not there yet or cannot be read is searched as soon as it can.
    let v = r.collect(&mut h, &mut session.clone(), 97.0).unwrap();
    assert_eq!(told(&v), (None, None));
    h.append(TRANSCRIPT, &far);
    h.unreadable = Some(TRANSCRIPT.into());
    let v = r.collect(&mut h, &mut session.clone(), 99.0).unwrap();
    assert_eq!(told(&v), (None, None));
    h.unreadable = None;
    for now in [101.0, 102.0] {
        let v = r.collect(&mut h, &mut session.clone(), now).unwrap();
        assert_eq!(told(&v), some("medium"), "{now}");
    }
    // From then on only the end is read.
    h.put(TRANSCRIPT, &far.replace("medium", "low"));
    let v = r.collect(&mut h, &mut session.clone(), 103.0).unwrap();
    assert_eq!(told(&v), some("medium"));
    h.append(TRANSCRIPT, &answer("high"));
    let v = r.collect(&mut h, &mut session.clone(), 104.0).unwrap();
    assert_eq!(told(&v), some("high"));
    // The level a session starts with counts only while no answer is known.
    session["effort"] = json!({ "start": "low" });
    let v = r.collect(&mut h, &mut session.clone(), 104.5).unwrap();
    assert_eq!(told(&v), some("high"));
    let mut new = demanding(&["model.effort"]);
    let v = new.collect(&mut MemHost::new(), &mut session.clone(), 104.5);
    assert_eq!(told(&v.unwrap()), (Some("low".to_owned()), None));
    session["effort"] = json!({ "level": "max" });
    let v = r.collect(&mut h, &mut session, 105.0).unwrap();
    assert_eq!(told(&v), some("max"));
    // It is read for the effort alone too.
    session["effort"] = Value::Null;
    let v = demanding(&["model.effort"]).collect(&mut h, &mut session, 106.0);
    assert_eq!(told(&v.unwrap()), (Some("high".to_owned()), None));
}

#[test]
fn a_subagent_keeps_its_key_when_its_label_changes() {
    let mut h = MemHost::new();
    let mut r = demanding(&["agents.list"]);
    let ev = json!({ "agent_id": "a1", "agent_type": "Explore" });
    event(&mut h, "SubagentStart", ev, 100.0);
    let listed = |v: &Values| {
        let items = v["agents.list"].as_items().unwrap();
        let label = items[0].get("label").unwrap().as_text().unwrap();
        (items.len(), items[0].key.clone(), label.to_owned())
    };
    let first = listed(&at(&mut r, &mut h, 100.0));
    assert_eq!(first, (1, "a1".into(), "Explore".into()));
    h.put(
        "/t/s1/subagents/agent-a1.meta.json",
        r#"{"description":"look around"}"#,
    );
    // The record is read again when it is due, and a new subagent's at once.
    event(&mut h, "SubagentStart", json!({ "agent_id": "a2" }), 100.5);
    let v = at(&mut r, &mut h, 100.5);
    assert_eq!((listed(&v).0, reads(&h, "subagent")), (2, 2));
    let later = listed(&at(&mut r, &mut h, 101.0));
    assert_eq!(later, (2, "a1".into(), "look around".into()));
}

#[test]
fn the_family_learns_a_changed_model_at_once() {
    let mut h = MemHost::new();
    let mut r = demanding(&["model.family"]);
    let mut opus = |model: &str, now: f64| {
        let mut data = payload();
        data["model"] = json!({ "display_name": model });
        let v = r.collect(&mut h, &mut data, now).unwrap();
        let items = v["model.family"].as_items().unwrap();
        let opus = items.iter().find(|i| i.key == "opus").unwrap();
        opus.get("name").unwrap().as_text().unwrap().to_owned()
    };
    assert_eq!(opus("Opus 7", 100.0), "Opus 7");
    assert_eq!(opus("Opus 8", 101.0), "Opus 8");
}

#[test]
fn the_task_list_empties_ten_seconds_after_nothing_is_open() {
    let mut h = MemHost::new();
    let mut r = demanding(&["tasks.list", "tasks.progress"]);
    event(&mut h, "TaskCreated", json!({ "task_id": "1" }), 100.0);
    event(&mut h, "TaskCompleted", json!({ "task_id": "1" }), 200.0);
    let listed = |v: Values| v["tasks.list"].as_items().unwrap().len();
    assert_eq!(listed(at(&mut r, &mut h, 210.0)), 1);
    let v = at(&mut r, &mut h, 211.0);
    assert_eq!(
        v["tasks.progress"],
        MetricValue::Ratio {
            done: 1.0,
            total: 1.0
        }
    );
    assert_eq!(listed(v), 0);
}

fn window(p: f64, r: f64) -> Value {
    json!({ "used_percentage": p, "resets_at": r })
}

#[test]
fn a_payload_without_windows_shows_the_pooled_ones() {
    let limits = ["limits.per5h", "limits.per7d", "limits.reset5h"];
    let collect = |h: &mut MemHost, data: &mut Value| {
        let now = h.clock_ms / 1000.0;
        demanding(&limits).collect(h, data, now).unwrap()
    };
    let mut h = MemHost::new();
    h.set_env("GAMEBAR_RATELIMITS", POOL);
    let soon = (h.clock_ms / 1000.0).floor() + 4.0 * 3600.0;
    let pool = json!({
        "five_hour": window(40.0, soon - 3600.0),
        "seven_day": window(16.0, soon),
    });
    h.put(POOL, &stringify(&json!({ "v": 1.0, "pool": pool })));
    let mut data = json!({ "session_id": "new", "cwd": "/work/p" });
    let v = collect(&mut h, &mut data);
    assert_eq!(num(&v, "limits.per7d"), Some(16.0));
    assert_eq!(num(&v, "limits.per5h"), Some(40.0));
    let after = parse(&h.text(POOL).unwrap()).unwrap();
    assert_eq!(
        after["pool"]["seven_day"]["used_percentage"].as_f64(),
        Some(16.0),
        "the pool keeps its values"
    );

    // With sharing off a session keeps its own numbers, and one without any has none.
    h.set_env("GAMEBAR_RATELIMITS_SHARE", "0");
    let own = json!({ "five_hour": window(30.0, soon - 3600.0), "seven_day": window(12.0, soon) });
    let mut data = json!({ "session_id": "idle", "rate_limits": own });
    assert_eq!(num(&collect(&mut h, &mut data), "limits.per7d"), Some(12.0));
    let v = collect(&mut h, &mut json!({ "session_id": "new" }));
    assert!(!v.contains_key("limits.per7d"));
    // A reset time that cannot be real is not shown; its percentage is.
    let far = json!({ "five_hour": window(30.0, 9e9) });
    let mut data = json!({ "session_id": "far", "rate_limits": far });
    let v = collect(&mut h, &mut data);
    assert_eq!(num(&v, "limits.per5h"), Some(30.0));
    assert!(!v.contains_key("limits.reset5h"));
}

#[test]
fn a_session_writes_its_limits_to_the_pool_whatever_it_draws() {
    let mut h = MemHost::new();
    h.set_env("GAMEBAR_RATELIMITS", POOL);
    let now = h.clock_ms / 1000.0;
    let mut data = payload();
    data["rate_limits"] = json!({ "seven_day": window(12.0, now + 3600.0) });
    Registry::new().collect(&mut h, &mut data, now).unwrap();
    let pool = parse(&h.text(POOL).unwrap()).unwrap();
    assert_eq!(
        pool["pool"]["seven_day"]["used_percentage"].as_f64(),
        Some(12.0)
    );
}
