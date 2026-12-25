//! The rate-limit tests: the rate-based mugshot health and the rate limits shared across sessions.

use super::account::{account_key, key_of_account};
use super::ratelimits::*;
use super::testhost::MemHost;
use crate::json::{parse, stringify};
use serde_json::{Map, Value, json};

/// A reading whose reset time is not known.
fn n(pct: f64) -> Used {
    Used {
        pct,
        resets_at: None,
    }
}

/// A reading of the window that resets at `r`.
fn at(pct: f64, r: f64) -> Used {
    Used {
        pct,
        resets_at: Some(r),
    }
}

/// The headroom after the readings are learned, and the accumulator.
fn headroom(prev: Value, p5: f64, p7: f64) -> (f64, Map<String, Value>) {
    let state = learn_ratio(&prev, n(p5), n(p7));
    let room = rate_headroom(&Value::Object(state.clone()), Some(n(p5)), Some(n(p7)));
    (room, state)
}

fn acc(p5: f64, p7: f64, sum5: f64, sum7: f64) -> Value {
    json!({ "p5": p5, "p7": p7, "sum5": sum5, "sum7": sum7 })
}

fn sums(state: &Map<String, Value>) -> (f64, f64) {
    let sum = |k: &str| state[k].as_f64().unwrap();
    (sum("sum5"), sum("sum7"))
}

#[test]
fn health_is_the_distance_to_the_nearer_wall() {
    // 5h binds through the cap ratio, not 7d by its raw percentage.
    assert_eq!(headroom(acc(25.0, 82.0, 45.0, 9.0), 25.0, 82.0).0, 75.0);
    // 7d binds when its scaled runway is smaller.
    assert_eq!(headroom(acc(10.0, 95.0, 45.0, 9.0), 10.0, 95.0).0, 25.0);
    // An exhausted week kills, with 5h free and whatever the ratio.
    assert_eq!(headroom(acc(0.0, 100.0, 45.0, 9.0), 0.0, 100.0).0, 0.0);
    assert_eq!(headroom(Value::Null, 0.0, 100.0).0, 0.0);
    assert_eq!(headroom(Value::Null, 100.0, 0.0).0, 0.0);
    // Normal use, 7d far: the 5h clip drives.
    assert_eq!(headroom(acc(40.0, 20.0, 45.0, 9.0), 40.0, 20.0).0, 60.0);
    // k below 1 is floored to the physical minimum.
    assert_eq!(headroom(acc(24.0, 34.0, 4.0, 12.0), 24.0, 34.0).0, 66.0);
}

#[test]
fn the_ratio_starts_with_a_typical_one_that_what_is_seen_outweighs() {
    // Nothing seen yet: k = 6, so a week nearly used up shows at once.
    let (h, st) = headroom(Value::Null, 20.0, 95.0);
    assert_eq!((h, sums(&st)), (30.0, (6.0, 1.0)));
    // Sums that cannot be a start are no better than none.
    assert_eq!(headroom(acc(20.0, 95.0, 0.0, 0.0), 20.0, 95.0).0, 30.0);
    // 5h climbs 9 points while 7d climbs 3: k = 15 / 4.
    let (h, st) = headroom(Value::Object(st), 29.0, 98.0);
    assert_eq!((h, sums(&st)), (7.5, (15.0, 4.0)));
    // Idle holds health steady and learns nothing.
    let again = headroom(Value::Object(st.clone()), 29.0, 98.0);
    assert_eq!(again, (h, st));
}

#[test]
fn a_step_over_a_reset_teaches_nothing() {
    let (r5, r7) = (1_000_000.0, 1_500_000.0);
    let start = learn_ratio(&Value::Null, at(40.0, r5), at(50.0, r7));
    let learned = |five: Used, seven: Used| {
        let state = learn_ratio(&Value::Object(start.clone()), five, seven);
        // Whatever the step taught, the next one starts from this reading.
        let last = |k: &str| state[k].as_f64();
        assert_eq!(last("p5"), Some(five.pct));
        assert_eq!(last("p7"), Some(seven.pct));
        assert_eq!(last("r5"), five.resets_at);
        assert_eq!(last("r7"), seven.resets_at);
        sums(&state)
    };
    assert_eq!(learned(at(46.0, r5), at(51.0, r7)), (12.0, 2.0));
    // A new 5h window, below and above the old reading: neither sum moves, the week's climb in
    // the same step included.
    assert_eq!(learned(at(5.0, r5 + 18_000.0), at(51.0, r7)), (6.0, 1.0));
    assert_eq!(learned(at(60.0, r5 + 18_000.0), at(53.0, r7)), (6.0, 1.0));
    // A new week.
    assert_eq!(learned(at(60.0, r5), at(55.0, r7 + 604_800.0)), (6.0, 1.0));
    // Use reset by hand: a drop inside the same window.
    assert_eq!(learned(at(46.0, r5), at(2.0, r7)), (6.0, 1.0));
    // Reset times jitter by a few seconds.
    assert_eq!(learned(at(46.0, r5 + 60.0), at(51.0, r7)), (12.0, 2.0));
    assert_eq!(learned(at(46.0, r5 + 61.0), at(51.0, r7)), (6.0, 1.0));
    // Without a reset time only a drop tells.
    assert_eq!(learned(n(46.0), at(51.0, r7)), (12.0, 2.0));
    assert_eq!(learned(n(5.0), at(51.0, r7)), (6.0, 1.0));
}

#[test]
fn a_last_reading_that_cannot_be_real_teaches_nothing() {
    for (p5, p7) in [(-1000.0, 95.0), (20.0, -1.0), (101.0, 95.0)] {
        let (h, st) = headroom(acc(p5, p7, 6.0, 1.0), 20.0, 95.0);
        assert_eq!((h, sums(&st)), (30.0, (6.0, 1.0)), "{p5} {p7}");
    }
}

#[test]
fn sums_that_are_never_left_behind_are_not_taken_over() {
    for (sum5, sum7) in [
        (1e-100, 1e300),
        (300.0, 50.0),
        (6.0, 0.99),
        (6.0, 0.0),
        (-6.0, 1.0),
    ] {
        let (h, st) = headroom(acc(20.0, 95.0, sum5, sum7), 20.0, 95.0);
        assert_eq!((h, sums(&st)), (30.0, (6.0, 1.0)), "{sum5} {sum7}");
    }
}

#[test]
fn a_full_window_stops_while_the_other_goes_on() {
    let start = acc(40.0, 50.0, 6.0, 1.0);
    assert_eq!(sums(&headroom(start.clone(), 100.0, 55.0).1), (6.0, 1.0));
    let full = acc(100.0, 50.0, 6.0, 1.0);
    assert_eq!(sums(&headroom(full, 100.0, 55.0).1), (6.0, 1.0));
    assert_eq!(sums(&headroom(start, 99.0, 55.0).1), (65.0, 6.0));
}

#[test]
fn only_a_pair_that_one_session_told_at_once_teaches() {
    let start = |h: &mut MemHost| {
        let wn = soon(h);
        frame(h, "B", &rl(w(40.0, wn - 7200.0), w(90.0, wn)));
        wn
    };
    // The 5h window is new. A tells only that one, B both, and an idle session looks on.
    let play = |order: &[&str]| {
        let mut h = pool_host();
        let wn = start(&mut h);
        let idle = rl(w(40.0, wn - 7200.0), w(90.0, wn));
        let mut last = None;
        for sid in order {
            h.clock_ms += 5000.0;
            let mine = match *sid {
                "A" => json!({ "five_hour": w(4.0, wn) }),
                "B" => rl(w(10.0, wn), w(93.0, wn)),
                _ => idle.clone(),
            };
            last = frame(&mut h, sid, &mine).1;
        }
        let health = health_of(&h, POOL);
        (last, sums(health.as_object().unwrap()))
    };
    for order in [["A", "idle", "B"], ["B", "A", "idle"], ["idle", "B", "A"]] {
        assert_eq!(play(&order), (Some(42.0), (6.0, 1.0)), "{order:?}");
    }
    // An idle session's pair looks like the pool's when only the window or only the percentage is
    // compared: after use reset by hand, and when the new window shows what the old one did.
    for (reset_by_hand, seen, then) in [(true, 4.0, 10.0), (false, 40.0, 46.0)] {
        let mut h = pool_host();
        let wn = start(&mut h);
        let r5 = wn - 7200.0;
        let new = if reset_by_hand { r5 } else { wn };
        for (sid, mine) in [
            ("idle", rl(w(40.0, r5), w(90.0, wn))),
            ("A", json!({ "five_hour": w(39.0, r5) })),
            ("A", json!({ "five_hour": w(seen, new) })),
            ("idle", rl(w(40.0, r5), w(90.0, wn))),
            ("B", rl(w(then, new), w(93.0, wn))),
        ] {
            h.clock_ms += 5000.0;
            frame(&mut h, sid, &mine);
        }
        let health = health_of(&h, POOL);
        assert_eq!(health["p5"].as_f64(), Some(then));
        assert_eq!(sums(health.as_object().unwrap()), (6.0, 1.0), "{seen}");
    }
    // Inside one window the part that A told is not lost: the next pair climbs from the last pair.
    let mut h = pool_host();
    let wn = start(&mut h);
    let r5 = wn - 7200.0;
    h.clock_ms += 5000.0;
    frame(&mut h, "A", &json!({ "five_hour": w(46.0, r5) }));
    assert_eq!(health_of(&h, POOL)["p5"].as_f64(), Some(40.0));
    h.clock_ms += 5000.0;
    frame(&mut h, "B", &rl(w(49.0, r5), w(92.0, wn)));
    let health = health_of(&h, POOL);
    assert_eq!(sums(health.as_object().unwrap()), (15.0, 3.0));
    // A session that tells the week as the pool holds it, but for a second, told the pair too.
    h.clock_ms += 5000.0;
    frame(&mut h, "C", &rl(w(49.0, r5), w(92.0, wn + 1.0)));
    h.clock_ms += 5000.0;
    frame(&mut h, "B", &rl(w(52.0, r5), w(92.0, wn)));
    let health = health_of(&h, POOL);
    assert_eq!(sums(health.as_object().unwrap()), (18.0, 3.0));
}

#[test]
fn old_sums_fade_so_a_new_plan_is_learned() {
    let (_, st) = headroom(acc(10.0, 10.0, 293.0, 48.9), 17.0, 11.0);
    assert_eq!(sums(&st), (300.0, 49.9));
    let (_, st) = headroom(acc(10.0, 10.0, 293.0, 49.0), 17.0, 11.0);
    assert_eq!(sums(&st), (150.0, 25.0), "halved, the ratio kept");
    // A long climb is halved until it is done, so the same reading again changes nothing.
    let (_, long) = headroom(acc(0.0, 0.0, 6.0, 1.0), 98.0, 99.0);
    assert_eq!(sums(&long), (26.0, 25.0));
    assert_eq!(headroom(Value::Object(long.clone()), 98.0, 99.0).1, long);
    // A plan with half the ratio: within two weeks of use k is near it.
    let mut state = Value::Object(st);
    for _ in 0..2 {
        state["p5"] = json!(0.0);
        state["p7"] = json!(0.0);
        for step in 1..=99 {
            let p7 = f64::from(step);
            state["p5"] = json!(0.0);
            state = Value::Object(headroom(state, 3.0, p7).1);
        }
    }
    let (s5, s7) = sums(state.as_object().unwrap());
    assert!((s5 / s7 - 3.0).abs() < 0.2, "{}", s5 / s7);
}

#[test]
fn one_known_window_gives_the_headroom_of_what_it_can_tell() {
    let only = |state: Value, five: Option<f64>, seven: Option<f64>| {
        rate_headroom(&state, five.map(n), seven.map(n))
    };
    // The 5h window missing counts as unused: the week binds through the ratio, learned or not.
    assert_eq!(only(acc(25.0, 82.0, 45.0, 9.0), None, Some(82.0)), 90.0);
    assert_eq!(only(Value::Null, None, Some(80.0)), 100.0);
    assert_eq!(only(Value::Null, None, Some(90.0)), 60.0);
    assert_eq!(only(Value::Null, None, Some(100.0)), 0.0);
    // The 7d window missing: the 5h clip alone.
    assert_eq!(only(acc(25.0, 82.0, 45.0, 9.0), Some(25.0), None), 75.0);
    assert_eq!(only(Value::Null, Some(30.0), None), 70.0);
    assert_eq!(only(Value::Null, Some(100.0), None), 0.0);
}

/// The account's shared rate file when the account is not known.
const SHARED: &str = "/rt/claude-game-bar-ratelimits-global.json";
/// The two files 3.x kept for an account that is not known.
const POOL_3X: &str = "/rt/gamebar_ratelimits_global.json";
const HEALTH_3X: &str = "/rt/gamebar_ratehealth_global.json";

fn read(h: &MemHost, f: &str) -> Value {
    parse(&h.text(f).unwrap()).unwrap()
}

fn pool_of(h: &MemHost, f: &str) -> Value {
    read(h, f)["pool"].clone()
}

fn health_of(h: &MemHost, f: &str) -> Value {
    read(h, f)["health"].clone()
}

/// The health render of a payload with these percentages (no resets), the pool not shared.
fn health(h: &mut MemHost, p5: f64, p7: f64) -> Option<f64> {
    let rl = json!({
        "five_hour": { "used_percentage": p5 },
        "seven_day": { "used_percentage": p7 },
    });
    rate_health_value(h, &json!({ "rate_limits": rl }), None).unwrap()
}

#[test]
fn the_accumulator_is_shared_by_every_session() {
    let mut h = MemHost::new();
    assert_eq!(rate_health_value(&mut h, &json!({}), None).unwrap(), None);
    assert!(h.files.is_empty(), "nothing is written without rate limits");
    health(&mut h, 20.0, 30.0).unwrap();
    assert!(h.text(SHARED).is_some(), "written on the first render");
    health(&mut h, 45.0, 30.0).unwrap();
    let st = health_of(&h, SHARED);
    assert_eq!(st["p5"].as_f64(), Some(45.0));
    assert_eq!(st["sum5"].as_f64(), Some(31.0), "the climb is recorded");
    // Another session goes on from the same file.
    health(&mut h, 50.0, 30.0).unwrap();
    assert!(health_of(&h, SHARED)["sum5"].as_f64() > st["sum5"].as_f64());
    let names: Vec<&String> = h.files.keys().collect();
    assert_eq!(names, [SHARED], "only the shared health file is written");
}

#[test]
fn a_file_that_does_not_parse_is_left_alone_for_a_minute() {
    let mut h = MemHost::new();
    let torn = r#"{"v":1,"health":{"p5":40,"p7":20,"sum5":5"#;
    h.put(SHARED, torn);
    h.touch(SHARED, h.clock_ms); // written just now
    health(&mut h, 42.0, 20.0);
    assert_eq!(h.text(SHARED).unwrap(), torn);
    h.touch(SHARED, h.clock_ms - 120_000.0);
    health(&mut h, 43.0, 20.0);
    assert_eq!(health_of(&h, SHARED)["p5"].as_f64(), Some(43.0));
    health(&mut h, 45.0, 20.0);
    let st = health_of(&h, SHARED);
    assert_eq!(
        (st["p5"].as_f64(), st["sum5"].as_f64()),
        (Some(45.0), Some(8.0))
    );
}

#[test]
fn a_file_that_stops_parsing_before_the_write_is_left_alone() {
    let mut h = MemHost::new();
    health(&mut h, 20.0, 30.0);
    let torn = r#"{"v":1,"health":{"p5":2"#;
    h.before_update = Some((SHARED.to_string(), torn.to_string()));
    health(&mut h, 25.0, 30.0);
    assert_eq!(h.text(SHARED).unwrap(), torn, "judged by a later render");
}

// --- the pool ---

fn w(p: f64, r: f64) -> Value {
    json!({ "used_percentage": p, "resets_at": r })
}

#[test]
fn readings_merge_by_window() {
    let wn = 2_000_000_000.0;
    let fresher = |a: &Value, b: &Value| fresher_window(a, b, 1_700_000_000.0);
    let pct = |v: Option<Value>| v.unwrap()["used_percentage"].as_f64().unwrap();
    assert_eq!(pct(fresher(&w(12.0, wn), &w(16.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &w(12.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &w(30.0, wn + 10.0))), 30.0);
    assert_eq!(pct(fresher(&w(90.0, wn), &w(2.0, wn + 7.0 * 86400.0))), 2.0);
    assert_eq!(pct(fresher(&w(2.0, wn + 7.0 * 86400.0), &w(90.0, wn))), 2.0);
    assert_eq!(pct(fresher(&Value::Null, &w(16.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &Value::Null)), 16.0);
    assert!(fresher(&json!({ "used_percentage": "x" }), &Value::Null).is_none());
    let now = wn - 7200.0;
    let at_now = |a: &Value, b: &Value| fresher_window(a, b, now).unwrap();
    let unknown = |p: f64| json!({ "used_percentage": p });
    assert_eq!(
        at_now(&w(15.0, wn - 3600.0), &unknown(30.0))["resets_at"].as_f64(),
        Some(wn - 3600.0)
    );
    assert_eq!(
        pct(Some(at_now(&unknown(30.0), &w(15.0, wn - 3600.0)))),
        15.0
    );
    assert_eq!(
        pct(Some(at_now(&w(15.0, wn - 3600.0), &w(80.0, now - 60.0)))),
        15.0
    );
    assert_eq!(
        pct(Some(at_now(&w(80.0, now - 60.0), &w(15.0, wn - 3600.0)))),
        15.0
    );
    assert_eq!(pct(Some(at_now(&unknown(12.0), &unknown(16.0)))), 16.0);
    let m = merge_rate_limits(
        &json!({ "five_hour": w(40.0, wn - 3600.0), "seven_day": w(12.0, wn) }),
        &json!({ "seven_day": w(16.0, wn) }),
        1_700_000_000.0,
    );
    assert_eq!(m["five_hour"]["used_percentage"].as_f64(), Some(40.0));
    assert_eq!(m["seven_day"]["used_percentage"].as_f64(), Some(16.0));
}

#[test]
fn readings_that_cannot_be_real() {
    let now = 2_000_000_000.0 - 7200.0;
    // Some(whether the reading keeps its reset time), None for a dropped reading.
    let kept = |k: &str, w: &Value| Some(plausible_reading(k, w, now)?["resets_at"].is_number());
    let real = |k: &str, w: &Value| kept(k, w) == Some(true);
    let no_reset = |k: &str, w: &Value| kept(k, w) == Some(false);
    assert!(real("five_hour", &w(30.0, now + 5.0 * 3600.0)));
    assert!(
        real("five_hour", &w(30.0, now + 6.0 * 3600.0)),
        "an hour more is clock skew"
    );
    assert!(no_reset("five_hour", &w(30.0, now + 7.0 * 3600.0)));
    assert!(no_reset("five_hour", &w(30.0, 9e9)));
    assert!(real("seven_day", &w(30.0, now + 6.0 * 86400.0)));
    assert!(no_reset("seven_day", &w(30.0, now + 9.0 * 86400.0)));
    assert!(
        real("five_hour", &w(30.0, now - 60.0)),
        "an old window is real, only old"
    );
    assert!(no_reset("five_hour", &json!({ "used_percentage": 30.0 })));
    assert!(no_reset(
        "five_hour",
        &json!({ "used_percentage": 30.0, "resets_at": "soon" })
    ));
    for up in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(kept("five_hour", &w(up, now + 60.0)), None, "{up}");
    }
    let capped = plausible_reading("five_hour", &w(100.4, now + 60.0), now).unwrap();
    assert_eq!(capped["used_percentage"].as_f64(), Some(100.0));
    let pr = plausible_rate_limits(
        &json!({
            "five_hour": w(-30.0, now + 60.0),
            "seven_day": w(40.0, now + 86400.0),
            "sessions": { "a": 1.0 },
        }),
        now,
    );
    assert!(!pr.as_object().unwrap().contains_key("five_hour"));
    assert_eq!(pr["seven_day"]["used_percentage"].as_f64(), Some(40.0));
    assert_eq!(pr["sessions"]["a"].as_f64(), Some(1.0));
}

const POOL: &str = "/rt/shared.json";

fn pool_host() -> MemHost {
    let mut h = MemHost::new();
    h.set_env("GAMEBAR_RATELIMITS", POOL);
    h
}

/// The resets_at of a window 4 hours from the host's clock.
fn soon(h: &MemHost) -> f64 {
    (h.clock_ms / 1000.0).floor() + 4.0 * 3600.0
}

fn rl(five: Value, seven: Value) -> Value {
    json!({ "five_hour": five, "seven_day": seven })
}

/// One render's rate limits as the registry makes them: the pool merged with the session's
/// readings, then the rate health and the shared file's one write. The merged rate limits and the
/// headroom.
fn frame(h: &mut MemHost, sid: &str, mine: &Value) -> (Value, Option<f64>) {
    let (merged, rates) = sync_rate_limits(h, mine, sid).unwrap();
    let data = json!({ "rate_limits": merged.clone() });
    let headroom = rate_health_value(h, &data, Some(rates)).unwrap();
    (merged, headroom)
}

fn pct(v: &Value, k: &str) -> Option<f64> {
    v[k]["used_percentage"].as_f64()
}

/// What a session's bar shows for the week after pooling its own readings.
fn week(h: &mut MemHost, sid: &str, mine: &Value) -> f64 {
    pct(&frame(h, sid, mine).0, "seven_day").unwrap_or(f64::NAN)
}

#[test]
fn sessions_of_one_account_see_the_freshest_reading() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    assert_eq!(week(&mut h, "busy", &rl(w(40.0, r5), w(16.0, wn))), 16.0);
    assert_eq!(
        week(&mut h, "idle", &rl(w(30.0, r5), w(12.0, wn))),
        16.0,
        "the idle chat too"
    );
    assert_eq!(
        week(&mut h, "new", &Value::Null),
        16.0,
        "a chat with no limits yet"
    );
    // The idle chat talks to the API and sees 20: the busy chat, its 16 unchanged, sees 20 too.
    h.clock_ms += 5000.0;
    assert_eq!(week(&mut h, "idle", &rl(w(31.0, r5), w(20.0, wn))), 20.0);
    assert_eq!(week(&mut h, "busy", &rl(w(40.0, r5), w(16.0, wn))), 20.0);
    // The account's usage reset by hand: the reading drops inside the same window.
    h.clock_ms += 5000.0;
    assert_eq!(week(&mut h, "busy", &rl(w(2.0, r5), w(1.0, wn))), 1.0);
    assert_eq!(week(&mut h, "idle", &rl(w(31.0, r5), w(20.0, wn))), 1.0);
    assert_eq!(week(&mut h, "new", &Value::Null), 1.0);
    h.clock_ms += 5000.0;
    assert_eq!(week(&mut h, "busy", &rl(w(3.0, r5), w(2.0, wn))), 2.0);
    // A chat first seen with an older 5-hour window brings stale numbers.
    assert_eq!(
        week(&mut h, "late", &rl(w(60.0, wn - 7200.0), w(95.0, wn))),
        2.0
    );
}

#[test]
fn an_idle_session_draws_the_newer_reading_of_another_and_writes_nothing() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let a = rl(w(30.0, r5), w(10.0, wn));
    frame(&mut h, "A", &a);
    h.clock_ms += 5000.0;
    frame(&mut h, "B", &rl(w(50.0, r5), w(12.0, wn)));
    let (writes, text) = (h.writes, h.text(POOL));
    h.clock_ms += 5000.0;
    let (merged, _) = frame(&mut h, "A", &a);
    assert_eq!(pct(&merged, "five_hour"), Some(50.0));
    assert_eq!(pct(&merged, "seven_day"), Some(12.0));
    assert_eq!(h.writes, writes, "nothing is written");
    assert_eq!(h.text(POOL), text);
}

#[test]
fn a_reading_written_as_a_fraction_is_the_same_reading() {
    let mut h = pool_host();
    let wn = soon(&h) as i64;
    let whole = rl(
        json!({ "used_percentage": 30, "resets_at": wn }),
        Value::Null,
    );
    let fraction = rl(
        json!({ "used_percentage": 30.0, "resets_at": wn as f64 }),
        Value::Null,
    );
    frame(&mut h, "A", &whole);
    let (writes, text) = (h.writes, h.text(POOL));
    for mine in [&fraction, &whole, &fraction] {
        h.clock_ms += 5000.0;
        frame(&mut h, "A", mine);
    }
    assert_eq!(h.writes, writes, "nothing is written");
    assert_eq!(h.text(POOL), text);
}

#[test]
fn a_session_the_pool_knows_lowers_a_window_after_a_reset() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    frame(&mut h, "A", &rl(w(80.0, r5), w(30.0, wn)));
    h.clock_ms += 5000.0;
    frame(&mut h, "A", &rl(w(10.0, r5), w(30.0, wn)));
    assert_eq!(pct(&pool_of(&h, POOL), "five_hour"), Some(10.0));
}

#[test]
fn a_window_left_out_once_does_not_make_its_old_reading_new() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    frame(&mut h, "B", &rl(w(10.0, r5), w(79.0, wn)));
    let old = rl(w(10.0, r5), w(80.0, wn));
    frame(&mut h, "A", &old);
    // The week is reset by hand and B sees it.
    h.clock_ms += 5000.0;
    assert_eq!(week(&mut h, "B", &rl(w(10.0, r5), w(30.0, wn))), 30.0);
    h.clock_ms += 5000.0;
    let five_only = json!({ "five_hour": w(11.0, r5) });
    assert_eq!(week(&mut h, "A", &five_only), 30.0);
    h.clock_ms += 5000.0;
    assert_eq!(week(&mut h, "A", &old), 30.0);
}

#[test]
fn a_session_the_pool_does_not_know_cannot_lower_a_window() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    frame(&mut h, "A", &rl(w(80.0, r5), w(30.0, wn)));
    h.clock_ms += 5000.0;
    let (merged, _) = frame(&mut h, "N", &rl(w(10.0, r5), w(30.0, wn)));
    assert_eq!(pct(&pool_of(&h, POOL), "five_hour"), Some(80.0));
    assert_eq!(pct(&merged, "five_hour"), Some(80.0));
}

#[test]
fn fields_this_version_does_not_know_are_kept() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let file = json!({
        "v": 1.0,
        "pool": {
            "five_hour": w(20.0, r5),
            "seven_day": w(10.0, wn),
            "sessions": {},
            "burst": { "x": 1.0 },
        },
        "health": acc(20.0, 10.0, 0.0, 0.0),
        "zones": ["eu"],
    });
    h.put(POOL, &stringify(&file));
    frame(&mut h, "A", &rl(w(25.0, r5), w(11.0, wn)));
    let doc = read(&h, POOL);
    assert_eq!(doc["v"].as_f64(), Some(1.0));
    assert_eq!(doc["zones"][0].as_str(), Some("eu"));
    assert_eq!(doc["pool"]["burst"]["x"].as_f64(), Some(1.0));
    assert_eq!(pct(&doc["pool"], "five_hour"), Some(25.0));
    assert_eq!(doc["health"]["p5"].as_f64(), Some(25.0));
}

#[test]
fn fields_this_version_does_not_know_are_kept_at_every_level() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    frame(&mut h, "A", &rl(w(20.0, r5), w(10.0, wn)));
    // A newer version adds a field to each record.
    let add = |v: &Value, name: &str| {
        let mut o = v.clone();
        o[name] = json!("kept");
        o
    };
    let with = |v: &Value, k: &str, inner: Value| {
        let mut o = v.clone();
        o[k] = inner;
        o
    };
    let doc = read(&h, POOL);
    let pool = &doc["pool"];
    let sessions = &pool["sessions"];
    let key = sessions.as_object().unwrap().keys().next().unwrap();
    let record = &sessions[key];
    let record = add(
        &with(record, "five_hour", add(&record["five_hour"], "window_new")),
        "record_new",
    );
    let pool = with(pool, "sessions", with(sessions, key, record));
    let pool = with(&pool, "five_hour", add(&pool["five_hour"], "pooled_new"));
    let newer = with(&doc, "pool", pool);
    let newer = with(&newer, "health", add(&doc["health"], "health_new"));
    h.put(POOL, &stringify(&newer));
    // Nothing changed: nothing is written.
    let writes = h.writes;
    h.clock_ms += 5000.0;
    frame(&mut h, "A", &rl(w(20.0, r5), w(10.0, wn)));
    assert_eq!(h.writes, writes);
    // The session's reading changes, so each of those records is written anew.
    frame(&mut h, "A", &rl(w(30.0, r5), w(11.0, wn)));
    let doc = read(&h, POOL);
    let pool = &doc["pool"];
    assert_eq!(pct(pool, "five_hour"), Some(30.0));
    let record = &pool["sessions"][key];
    for (at, field) in [
        (&pool["five_hour"], "pooled_new"),
        (record, "record_new"),
        (&record["five_hour"], "window_new"),
        (&doc["health"], "health_new"),
    ] {
        assert_eq!(at[field].as_str(), Some("kept"), "{field}");
    }
    assert_eq!(pct(record, "five_hour"), Some(30.0));
    assert_eq!(doc["health"]["sum5"].as_f64(), Some(16.0));
}

#[test]
fn a_file_of_a_newer_version_is_read_and_never_written() {
    let mut h = pool_host();
    let wn = soon(&h);
    let file = json!({ "v": 2.0, "pool": { "seven_day": w(40.0, wn) } });
    let text = stringify(&file);
    h.put(POOL, &text);
    let writes = h.writes;
    let (merged, _) = frame(&mut h, "A", &rl(w(25.0, wn - 3600.0), Value::Null));
    assert_eq!(pct(&merged, "seven_day"), Some(40.0), "drawn from the file");
    assert_eq!(h.writes, writes);
    assert_eq!(h.text(POOL).as_deref(), Some(text.as_str()));
}

#[test]
fn the_accumulator_follows_the_merged_readings() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let renders = [
        ("A", rl(w(10.0, r5), w(2.0, wn))),
        ("B", rl(w(14.0, r5), w(3.0, wn))),
        ("A", rl(w(10.0, r5), w(2.0, wn))),
        ("A", rl(w(22.0, r5), w(4.0, wn))),
        ("C", Value::Null),
        ("B", rl(w(30.0, r5), w(6.0, wn))),
        ("A", rl(w(4.0, r5 + 7200.0), w(7.0, wn))),
        ("B", rl(w(9.0, r5 + 7200.0), w(8.0, wn))),
    ];
    let mut want = Value::Null;
    for (sid, mine) in &renders {
        h.clock_ms += 5000.0;
        let (merged, headroom) = frame(&mut h, sid, mine);
        let used = |k: &str| {
            at(
                pct(&merged, k).unwrap(),
                merged[k]["resets_at"].as_f64().unwrap(),
            )
        };
        let (five, seven) = (used("five_hour"), used("seven_day"));
        want = Value::Object(learn_ratio(&want, five, seven));
        let room = rate_headroom(&want, Some(five), Some(seven));
        assert_eq!(headroom, Some(room), "after {sid}");
        assert_eq!(
            stringify(&health_of(&h, POOL)),
            stringify(&want),
            "after {sid}"
        );
    }
    // From 10 to 30 beside 2 to 6, and from 4 to 9 beside 7 to 8 in the next window.
    assert_eq!(sums(want.as_object().unwrap()), (31.0, 6.0));
}

#[test]
fn files_of_3x_are_not_read() {
    let mut h = MemHost::new();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let pool = rl(w(40.0, r5), w(16.0, wn));
    let old = [
        (POOL_3X, stringify(&pool)),
        (HEALTH_3X, stringify(&acc(40.0, 16.0, 20.0, 8.0))),
    ];
    for (f, text) in &old {
        h.put(f, text);
    }
    let (merged, headroom) = frame(&mut h, "A", &Value::Null);
    assert_eq!(pct(&merged, "seven_day"), None);
    assert_eq!(headroom, None);
    frame(&mut h, "A", &rl(w(10.0, r5), w(2.0, wn)));
    assert_eq!(pct(&pool_of(&h, SHARED), "seven_day"), Some(2.0));
    let start = health_of(&h, SHARED);
    assert_eq!(sums(start.as_object().unwrap()), (6.0, 1.0));
    for (f, text) in &old {
        assert_eq!(h.text(f).as_ref(), Some(text), "{f} is left as it was");
    }
    // A file of this version is merged all the same.
    let (merged, _) = frame(&mut h, "B", &Value::Null);
    assert_eq!(pct(&merged, "seven_day"), Some(2.0));
}

#[test]
fn a_bare_3x_pool_at_the_named_path_is_not_read() {
    let mut h = pool_host();
    let wn = soon(&h);
    let bare = stringify(&rl(w(40.0, wn - 3600.0), w(16.0, wn)));
    h.put(POOL, &bare);
    h.touch(POOL, h.clock_ms);
    let mine = rl(w(10.0, wn - 3600.0), w(2.0, wn));
    assert_eq!(week(&mut h, "A", &mine), 2.0);
    // It is no file of this version: left alone for a minute, as one that does not parse.
    assert_eq!(h.text(POOL).as_deref(), Some(bare.as_str()));
    h.touch(POOL, h.clock_ms - 120_000.0);
    assert_eq!(week(&mut h, "A", &mine), 2.0);
    assert_eq!(pct(&pool_of(&h, POOL), "seven_day"), Some(2.0));
}

#[test]
fn a_pool_from_before_readings_carried_at() {
    let mut h = pool_host();
    let wn = soon(&h);
    let old = json!({ "v": 1.0, "pool": rl(w(4.0, wn - 3600.0), w(100.0, wn)) });
    h.put(POOL, &stringify(&old));
    let sessions = [
        ("s1", w(4.0, wn - 3600.0), w(1.0, wn)),
        ("s2", w(2.0, wn - 3600.0), w(0.0, wn)),
        ("s3", w(67.0, wn - 7.0 * 3600.0), w(95.0, wn)),
        ("s4", w(4.0, wn - 3600.0), w(1.0, wn)),
    ];
    for _ in 0..3 {
        for (sid, f, s) in &sessions {
            assert_eq!(week(&mut h, sid, &rl(f.clone(), s.clone())), 1.0, "{sid}");
        }
    }
    let pool = pool_of(&h, POOL);
    assert_eq!(pct(&pool, "seven_day"), Some(1.0));
    assert_eq!(pool["sessions"].as_object().unwrap().len(), 4);
    assert!(
        !h.text(POOL).unwrap().contains("s1"),
        "sessions are kept under a hash of the id"
    );
}

#[test]
fn a_made_up_reset_time_never_wins_the_pool() {
    let mut h = pool_host();
    let wn = soon(&h);
    let real = rl(w(21.0, wn - 3600.0), w(16.0, wn));
    let scratch = rl(w(30.0, 9e9), w(16.0, wn));
    week(&mut h, "real", &real);
    week(&mut h, "scratch", &scratch);
    let five = pool_of(&h, POOL)["five_hour"].clone();
    assert_eq!(five["resets_at"].as_f64(), Some(wn - 3600.0));
    assert_eq!(five["used_percentage"].as_f64(), Some(21.0));
    // One already in the pool, with the newest `at`, loses too and the file is healed.
    let mut doc = read(&h, POOL);
    doc["pool"]["five_hour"] = json!({ "used_percentage": 30.0, "resets_at": 9e9, "at": 9e9 });
    h.put(POOL, &stringify(&doc));
    week(&mut h, "real", &real);
    assert_eq!(
        pool_of(&h, POOL)["five_hour"]["resets_at"].as_f64(),
        Some(wn - 3600.0)
    );
    // With sharing off the session's own percentage counts, whatever its reset time.
    let before = health_of(&h, POOL);
    rate_health_value(&mut h, &json!({ "rate_limits": scratch }), None).unwrap();
    let after = health_of(&h, POOL);
    assert_eq!(before["p5"].as_f64(), Some(21.0));
    assert_eq!(after["p5"].as_f64(), Some(30.0));
    assert_eq!(
        after["sum5"].as_f64(),
        before["sum5"].as_f64().map(|s| s + 9.0),
        "only a drop tells of a reset then"
    );
}

#[test]
fn a_percentage_alone_is_pooled_until_a_window_is_known() {
    let mut h = pool_host();
    let wn = soon(&h);
    let far = rl(w(30.0, 9e9), w(16.0, wn));
    week(&mut h, "scratch", &far);
    let five = pool_of(&h, POOL)["five_hour"].clone();
    assert_eq!(five["used_percentage"].as_f64(), Some(30.0));
    assert!(five.get("resets_at").is_none(), "{five}");
    week(&mut h, "real", &rl(w(5.0, wn - 3600.0), w(16.0, wn)));
    assert_eq!(pct(&pool_of(&h, POOL), "five_hour"), Some(5.0));
}

#[test]
fn the_account_key() {
    let k = key_of_account("acc-a").unwrap();
    assert!(k.len() == 12 && k.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(key_of_account("abc").as_deref(), Some("ba7816bf8f01"));
    assert_eq!(key_of_account(" acc-a ").as_ref(), Some(&k));
    assert_ne!(key_of_account("acc-b").as_ref(), Some(&k));
    assert_eq!(key_of_account(""), None);
    let mut h = MemHost::new();
    h.set_env("CLAUDE_CONFIG_DIR", "/cfg");
    assert_eq!(account_key(&mut h).unwrap(), None, "no config file");
    let login = |id: &str| {
        let o = json!({ "oauthAccount": { "accountUuid": id, "emailAddress": "x@example.com" } });
        stringify(&o)
    };
    h.put("/cfg/.claude.json", &login("acc-a"));
    assert_eq!(account_key(&mut h).unwrap(), Some(k));
    h.put("/cfg/.claude.json", &login("acc-bb"));
    assert_eq!(account_key(&mut h).unwrap(), key_of_account("acc-bb"));
    h.put("/cfg/.claude.json", "{ broken");
    assert_eq!(account_key(&mut h).unwrap(), None);
}

#[test]
fn two_accounts_keep_their_own_pools() {
    let mut h = MemHost::new();
    for (dir, id) in [("/acct/cfg-1", "acc-a"), ("/acct/cfg-2", "acc-b")] {
        let o = json!({ "oauthAccount": { "accountUuid": id } });
        h.put(&format!("{dir}/.claude.json"), &stringify(&o));
    }
    let wn = soon(&h);
    let as_account = |h: &mut MemHost, cfg: &str, sid: &str, mine: &Value| {
        h.set_env("CLAUDE_CONFIG_DIR", cfg);
        week(h, sid, mine)
    };
    let a = rl(w(40.0, wn - 3600.0), w(16.0, wn));
    let b = rl(w(10.0, wn - 3600.0), w(70.0, wn + 3.0 * 86400.0));
    assert_eq!(as_account(&mut h, "/acct/cfg-1", "a1", &a), 16.0);
    assert_eq!(as_account(&mut h, "/acct/cfg-2", "b1", &b), 70.0);
    assert_eq!(as_account(&mut h, "/acct/cfg-1", "a2", &Value::Null), 16.0);
    assert_eq!(as_account(&mut h, "/acct/cfg-2", "b2", &Value::Null), 70.0);
    let file = |id: &str| {
        let key = key_of_account(id);
        format!("/rt/{}", shared_rates_file_name(key.as_deref()))
    };
    let file_a = file("acc-a");
    let file_b = file("acc-b");
    assert!(h.text(&file_a).is_some() && h.text(&file_b).is_some());
    assert!(h.text(SHARED).is_none(), "no shared pool");
    assert_eq!(health_of(&h, &file_a)["p7"].as_f64(), Some(16.0));
    assert_eq!(health_of(&h, &file_b)["p7"].as_f64(), Some(70.0));
    for (f, (bytes, _)) in &h.files {
        if f.starts_with("/rt/") {
            let text = String::from_utf8_lossy(bytes);
            assert!(
                !text.contains("acc-a") && !text.contains("acc-b"),
                "{f} holds no account id"
            );
        }
    }
}

#[test]
fn a_frame_looks_the_account_up_once_and_only_for_a_file_named_by_it() {
    let lookups = |h: &mut MemHost| {
        h.observed.clear();
        let mine = rl(w(30.0, soon(h)), Value::Null);
        frame(h, "s", &mine);
        h.observed.iter().filter(|n| *n == "account").count()
    };
    let mut h = MemHost::new();
    assert_eq!(lookups(&mut h), 1);
    h.set_env("GAMEBAR_RATELIMITS", "/rt/one.json");
    assert_eq!(lookups(&mut h), 0);
    // Without the pool the health alone opens the file.
    h.unset_env("GAMEBAR_RATELIMITS");
    h.observed.clear();
    health(&mut h, 30.0, 10.0);
    assert_eq!(h.observed.iter().filter(|n| *n == "account").count(), 1);
}
