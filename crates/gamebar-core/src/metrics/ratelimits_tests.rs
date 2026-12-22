//! The rate-limit tests: the rate-based mugshot health and the rate limits shared across sessions.

use super::account::{account_key, key_of_account};
use super::ratelimits::*;
use super::testhost::MemHost;
use crate::js::{Obj, Value, json_parse, json_stringify};
use crate::obj;

fn n(v: f64) -> Value {
    Value::Num(v)
}

fn headroom(prev: Value, p5: f64, p7: f64) -> (f64, Obj) {
    rate_headroom(&prev, &n(p5), &n(p7))
}

fn acc(p5: f64, p7: f64, sum5: f64, sum7: f64) -> Value {
    obj! { "p5" => p5, "p7" => p7, "sum5" => sum5, "sum7" => sum7 }
}

#[test]
fn health_is_the_distance_to_the_nearer_wall() {
    // Cold start: the ratio is unknown, so the 5h clip alone counts.
    let (h, st) = headroom(Value::Null, 20.0, 30.0);
    assert_eq!(h, 80.0);
    assert_eq!(
        (st.at("sum5").as_num(), st.at("sum7").as_num()),
        (Some(0.0), Some(0.0))
    );
    // 5h climbs 5pp while 7d climbs 1pp: k = 5.
    let (h, st) = headroom(acc(0.0, 0.0, 0.0, 0.0), 5.0, 1.0);
    assert_eq!(
        (st.at("sum5").as_num(), st.at("sum7").as_num()),
        (Some(5.0), Some(1.0))
    );
    assert_eq!(h, 95.0);
    // 5h binds through the cap ratio, not 7d by its raw percentage.
    assert_eq!(headroom(acc(25.0, 82.0, 50.0, 10.0), 25.0, 82.0).0, 75.0);
    // 7d binds when its scaled runway is smaller.
    assert_eq!(headroom(acc(10.0, 95.0, 50.0, 10.0), 10.0, 95.0).0, 25.0);
    // An exhausted week kills, with 5h free and whatever the ratio.
    assert_eq!(headroom(acc(0.0, 100.0, 50.0, 10.0), 0.0, 100.0).0, 0.0);
    assert_eq!(headroom(acc(0.0, 100.0, 0.0, 0.0), 0.0, 100.0).0, 0.0);
    // A reset drop is skipped, a positive step kept.
    let (_, st) = headroom(acc(90.0, 50.0, 50.0, 10.0), 5.0, 51.0);
    assert_eq!(
        (st.at("sum5").as_num(), st.at("sum7").as_num()),
        (Some(50.0), Some(11.0))
    );
    // Normal use, 7d far: the 5h clip drives.
    assert_eq!(headroom(acc(40.0, 20.0, 50.0, 10.0), 40.0, 20.0).0, 60.0);
    // Idle holds health steady and learns nothing.
    let a = headroom(acc(50.0, 60.0, 50.0, 10.0), 50.0, 60.0);
    let b = headroom(Value::Obj(a.1.clone()), 50.0, 60.0);
    assert_eq!((a.0, b.0), (50.0, 50.0));
    assert_eq!(
        (b.1.at("sum5").as_num(), b.1.at("sum7").as_num()),
        (Some(50.0), Some(10.0))
    );
    // Before enough 7d signal the 7d window is ignored.
    assert_eq!(headroom(acc(20.0, 80.0, 0.4, 0.2), 20.0, 80.0).0, 80.0);
    // k below 1 is floored to the physical minimum.
    assert_eq!(headroom(acc(24.0, 34.0, 489.0, 1469.0), 24.0, 34.0).0, 66.0);
    // Two sessions through the shared accumulator report the same health.
    let sa = headroom(acc(0.0, 0.0, 0.0, 0.0), 8.0, 1.0);
    let sb = headroom(Value::Obj(sa.1.clone()), 8.0, 1.0);
    assert!((sa.0 - sb.0).abs() <= 0.5);
}

#[test]
fn one_known_window_gives_the_headroom_of_what_it_can_tell() {
    let only = |prev: Value, p5: Value, p7: Value| rate_headroom(&prev, &p5, &p7).0;
    // The 5h window missing counts as unused: the week binds through a trusted ratio (k = 5)...
    assert_eq!(
        only(acc(25.0, 82.0, 50.0, 10.0), Value::Null, n(82.0)),
        90.0
    );
    // ...and tells nothing without one, until it is used up.
    assert_eq!(only(acc(20.0, 80.0, 0.4, 0.2), Value::Null, n(80.0)), 100.0);
    assert_eq!(only(Value::Null, Value::Null, n(80.0)), 100.0);
    assert_eq!(only(Value::Null, Value::Null, n(100.0)), 0.0);
    // The 7d window missing: the 5h clip alone.
    assert_eq!(
        only(acc(25.0, 82.0, 50.0, 10.0), n(25.0), Value::Null),
        75.0
    );
    assert_eq!(only(Value::Null, n(30.0), Value::Null), 70.0);
    assert_eq!(only(Value::Null, n(100.0), Value::Null), 0.0);
}

/// The account's shared rate file when the account is not known.
const SHARED: &str = "/rt/claude-game-bar-ratelimits-global.json";
/// The two files 3.x kept for an account that is not known.
const POOL_3X: &str = "/rt/gamebar_ratelimits_global.json";
const HEALTH_3X: &str = "/rt/gamebar_ratehealth_global.json";

fn read(h: &MemHost, f: &str) -> Value {
    json_parse(&h.text(f).unwrap()).unwrap()
}

fn pool_of(h: &MemHost, f: &str) -> Value {
    read(h, f).get("pool").clone()
}

fn health_of(h: &MemHost, f: &str) -> Value {
    read(h, f).get("health").clone()
}

/// The health render of a payload with these percentages (no resets), the pool not shared.
fn health(h: &mut MemHost, p5: f64, p7: f64) -> Option<f64> {
    let rl = obj! {
        "five_hour" => obj! { "used_percentage" => p5 },
        "seven_day" => obj! { "used_percentage" => p7 },
    };
    rate_health_value(h, &obj! { "rate_limits" => rl }, None).unwrap()
}

#[test]
fn the_accumulator_is_shared_by_every_session() {
    let mut h = MemHost::new();
    assert_eq!(rate_health_value(&mut h, &obj! {}, None).unwrap(), None);
    assert!(h.files.is_empty(), "nothing is written without rate limits");
    health(&mut h, 20.0, 30.0).unwrap();
    assert!(h.text(SHARED).is_some(), "written on the first render");
    health(&mut h, 45.0, 30.0).unwrap();
    let st = health_of(&h, SHARED);
    assert_eq!(st.get("p5").as_num(), Some(45.0));
    assert!(st.get("sum5").to_number() > 0.0, "the climb is recorded");
    // Another session goes on from the same file.
    health(&mut h, 50.0, 30.0).unwrap();
    assert!(health_of(&h, SHARED).get("sum5").to_number() > st.get("sum5").to_number());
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
    assert_eq!(health_of(&h, SHARED).get("p5").as_num(), Some(43.0));
    health(&mut h, 45.0, 20.0);
    let st = health_of(&h, SHARED);
    assert_eq!(
        (st.get("p5").as_num(), st.get("sum5").as_num()),
        (Some(45.0), Some(2.0))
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
    obj! { "used_percentage" => p, "resets_at" => r }
}

#[test]
fn readings_merge_by_window() {
    let wn = 2_000_000_000.0;
    let fresher = |a: &Value, b: &Value| fresher_window(a, b, 1_700_000_000.0);
    let pct = |v: Option<Value>| v.unwrap().get("used_percentage").as_num().unwrap();
    assert_eq!(pct(fresher(&w(12.0, wn), &w(16.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &w(12.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &w(30.0, wn + 10.0))), 30.0);
    assert_eq!(pct(fresher(&w(90.0, wn), &w(2.0, wn + 7.0 * 86400.0))), 2.0);
    assert_eq!(pct(fresher(&w(2.0, wn + 7.0 * 86400.0), &w(90.0, wn))), 2.0);
    assert_eq!(pct(fresher(&Value::Null, &w(16.0, wn))), 16.0);
    assert_eq!(pct(fresher(&w(16.0, wn), &Value::Null)), 16.0);
    assert!(fresher(&obj! { "used_percentage" => "x" }, &Value::Null).is_none());
    let now = wn - 7200.0;
    let at_now = |a: &Value, b: &Value| fresher_window(a, b, now).unwrap();
    let unknown = |p: f64| obj! { "used_percentage" => p };
    assert_eq!(
        at_now(&w(15.0, wn - 3600.0), &unknown(30.0))
            .get("resets_at")
            .as_num(),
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
        &obj! { "five_hour" => w(40.0, wn - 3600.0), "seven_day" => w(12.0, wn) },
        &obj! { "seven_day" => w(16.0, wn) },
        1_700_000_000.0,
    );
    assert_eq!(
        m.at("five_hour").get("used_percentage").as_num(),
        Some(40.0)
    );
    assert_eq!(
        m.at("seven_day").get("used_percentage").as_num(),
        Some(16.0)
    );
}

#[test]
fn readings_that_cannot_be_real() {
    let now = 2_000_000_000.0 - 7200.0;
    let real = |k: &str, w: &Value| plausible_reading(k, w, now).is_some();
    assert!(real("five_hour", &w(30.0, now + 5.0 * 3600.0)));
    assert!(
        real("five_hour", &w(30.0, now + 6.0 * 3600.0)),
        "an hour more is clock skew"
    );
    assert!(!real("five_hour", &w(30.0, now + 7.0 * 3600.0)));
    assert!(!real("five_hour", &w(30.0, 9e9)));
    assert!(real("seven_day", &w(30.0, now + 6.0 * 86400.0)));
    assert!(!real("seven_day", &w(30.0, now + 9.0 * 86400.0)));
    assert!(
        real("five_hour", &w(30.0, now - 60.0)),
        "an old window is real, only old"
    );
    assert!(real("five_hour", &obj! { "used_percentage" => 30.0 }));
    assert!(!real(
        "five_hour",
        &obj! { "used_percentage" => 30.0, "resets_at" => "soon" }
    ));
    assert!(!real("five_hour", &w(-1.0, now + 60.0)));
    assert!(!real("five_hour", &w(f64::NAN, now + 60.0)));
    assert!(!real("five_hour", &w(f64::INFINITY, now + 60.0)));
    let capped = plausible_reading("five_hour", &w(100.4, now + 60.0), now).unwrap();
    assert_eq!(capped.get("used_percentage").as_num(), Some(100.0));
    let pr = plausible_rate_limits(
        &obj! {
            "five_hour" => w(30.0, 9e9),
            "seven_day" => w(40.0, now + 86400.0),
            "sessions" => obj! { "a" => 1.0 },
        },
        now,
    );
    assert!(!pr.as_obj().unwrap().has("five_hour"));
    assert_eq!(
        pr.get("seven_day").get("used_percentage").as_num(),
        Some(40.0)
    );
    assert_eq!(pr.get("sessions").get("a").as_num(), Some(1.0));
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
    obj! { "five_hour" => five, "seven_day" => seven }
}

/// One render's rate limits as `collect_values` makes them: the pool merged with the session's
/// readings, then the rate health and the shared file's one write. The merged rate limits and the
/// headroom.
fn frame(h: &mut MemHost, sid: &str, mine: &Value) -> (Value, Option<f64>) {
    let (merged, rates) = sync_rate_limits(h, mine, &Value::str(sid)).unwrap();
    let data = obj! { "rate_limits" => merged.clone() };
    let headroom = rate_health_value(h, &data, Some(rates)).unwrap();
    (merged, headroom)
}

fn pct(v: &Value, k: &str) -> Option<f64> {
    v.get(k).get("used_percentage").as_num()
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
        week(&mut h, "new", &Value::Undefined),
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
    assert_eq!(week(&mut h, "new", &Value::Undefined), 1.0);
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
    let five_only = obj! { "five_hour" => w(11.0, r5) };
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
    let file = obj! {
        "v" => 1.0,
        "pool" => obj! {
            "five_hour" => w(20.0, r5),
            "seven_day" => w(10.0, wn),
            "sessions" => obj! {},
            "burst" => obj! { "x" => 1.0 },
        },
        "health" => acc(20.0, 10.0, 0.0, 0.0),
        "zones" => Value::Arr(vec![Value::str("eu")]),
    };
    h.put(POOL, &json_stringify(&file, "").unwrap());
    frame(&mut h, "A", &rl(w(25.0, r5), w(11.0, wn)));
    let doc = read(&h, POOL);
    assert_eq!(doc.get("v").as_num(), Some(1.0));
    assert_eq!(doc.get("zones").idx(0).as_str(), Some("eu"));
    assert_eq!(doc.get("pool").get("burst").get("x").as_num(), Some(1.0));
    assert_eq!(pct(doc.get("pool"), "five_hour"), Some(25.0));
    assert_eq!(doc.get("health").get("p5").as_num(), Some(25.0));
}

#[test]
fn fields_this_version_does_not_know_are_kept_at_every_level() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    frame(&mut h, "A", &rl(w(20.0, r5), w(10.0, wn)));
    // A newer version adds a field to each record.
    let add = |v: &Value, name: &str| {
        let mut o = v.as_obj().unwrap().clone();
        o.set(name, Value::str("kept"));
        Value::Obj(o)
    };
    let with = |v: &Value, k: &str, inner: Value| {
        let mut o = v.as_obj().unwrap().clone();
        o.set(k, inner);
        Value::Obj(o)
    };
    let doc = read(&h, POOL);
    let pool = doc.get("pool");
    let sessions = pool.get("sessions");
    let key = sessions.as_obj().unwrap().keys()[0].clone();
    let record = sessions.get(&key);
    let record = add(
        &with(
            record,
            "five_hour",
            add(record.get("five_hour"), "window_new"),
        ),
        "record_new",
    );
    let pool = with(pool, "sessions", with(sessions, &key, record));
    let pool = with(&pool, "five_hour", add(pool.get("five_hour"), "pooled_new"));
    let doc = with(&doc, "pool", pool);
    let doc = with(&doc, "health", add(doc.get("health"), "health_new"));
    h.put(POOL, &json_stringify(&doc, "").unwrap());
    // Nothing changed: nothing is written.
    let writes = h.writes;
    h.clock_ms += 5000.0;
    frame(&mut h, "A", &rl(w(20.0, r5), w(10.0, wn)));
    assert_eq!(h.writes, writes);
    // The session's reading changes, so each of those records is written anew.
    frame(&mut h, "A", &rl(w(30.0, r5), w(11.0, wn)));
    let doc = read(&h, POOL);
    let pool = doc.get("pool");
    assert_eq!(pct(pool, "five_hour"), Some(30.0));
    let record = pool.get("sessions").get(&key);
    for (at, field) in [
        (pool.get("five_hour"), "pooled_new"),
        (record, "record_new"),
        (record.get("five_hour"), "window_new"),
        (doc.get("health"), "health_new"),
    ] {
        assert_eq!(at.get(field).as_str(), Some("kept"), "{field}");
    }
    assert_eq!(pct(record, "five_hour"), Some(30.0));
    assert_eq!(doc.get("health").get("sum5").as_num(), Some(10.0));
}

#[test]
fn a_file_of_a_newer_version_is_read_and_never_written() {
    let mut h = pool_host();
    let wn = soon(&h);
    let file = obj! { "v" => 2.0, "pool" => obj! { "seven_day" => w(40.0, wn) } };
    let text = json_stringify(&file, "").unwrap();
    h.put(POOL, &text);
    let writes = h.writes;
    let (merged, _) = frame(&mut h, "A", &rl(w(25.0, wn - 3600.0), Value::Null));
    assert_eq!(pct(&merged, "seven_day"), Some(40.0), "drawn from the file");
    assert_eq!(h.writes, writes);
    assert_eq!(h.text(POOL).as_deref(), Some(text.as_str()));
}

#[test]
fn the_accumulator_follows_the_merged_readings_as_3x_folds_them() {
    let mut h = pool_host();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let renders = [
        ("A", rl(w(10.0, r5), w(2.0, wn))),
        ("B", rl(w(14.0, r5), w(3.0, wn))),
        ("A", rl(w(10.0, r5), w(2.0, wn))),
        ("A", rl(w(22.0, r5), w(4.0, wn))),
        ("C", Value::Undefined),
        ("B", rl(w(30.0, r5), w(6.0, wn))),
    ];
    let mut want = Value::Null;
    for (sid, mine) in &renders {
        h.clock_ms += 5000.0;
        let (merged, headroom) = frame(&mut h, sid, mine);
        let (room, state) = rate_headroom(
            &want,
            merged.get("five_hour").get("used_percentage"),
            merged.get("seven_day").get("used_percentage"),
        );
        want = Value::Obj(state);
        assert_eq!(headroom, Some(room), "after {sid}");
        assert_eq!(
            json_stringify(&health_of(&h, POOL), "").unwrap(),
            json_stringify(&want, "").unwrap(),
            "after {sid}"
        );
    }
}

#[test]
fn files_of_3x_are_not_read() {
    let mut h = MemHost::new();
    let wn = soon(&h);
    let r5 = wn - 3600.0;
    let pool = rl(w(40.0, r5), w(16.0, wn));
    let old = [
        (POOL_3X, json_stringify(&pool, "").unwrap()),
        (
            HEALTH_3X,
            json_stringify(&acc(40.0, 16.0, 20.0, 8.0), "").unwrap(),
        ),
    ];
    for (f, text) in &old {
        h.put(f, text);
    }
    let (merged, headroom) = frame(&mut h, "A", &Value::Undefined);
    assert_eq!(pct(&merged, "seven_day"), None);
    assert_eq!(headroom, None);
    frame(&mut h, "A", &rl(w(10.0, r5), w(2.0, wn)));
    assert_eq!(pct(&pool_of(&h, SHARED), "seven_day"), Some(2.0));
    assert_eq!(health_of(&h, SHARED).get("sum5").as_num(), Some(0.0));
    for (f, text) in &old {
        assert_eq!(h.text(f).as_ref(), Some(text), "{f} is left as it was");
    }
    // A file of this version is merged all the same.
    let (merged, _) = frame(&mut h, "B", &Value::Undefined);
    assert_eq!(pct(&merged, "seven_day"), Some(2.0));
}

#[test]
fn a_bare_3x_pool_at_the_named_path_is_not_read() {
    let mut h = pool_host();
    let wn = soon(&h);
    let bare = json_stringify(&rl(w(40.0, wn - 3600.0), w(16.0, wn)), "").unwrap();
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
    let old = obj! { "v" => 1.0, "pool" => rl(w(4.0, wn - 3600.0), w(100.0, wn)) };
    h.put(POOL, &json_stringify(&old, "").unwrap());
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
    assert_eq!(pool.get("sessions").as_obj().unwrap().len(), 4);
    assert!(
        !h.text(POOL).unwrap().contains("s1"),
        "sessions are kept under a hash of the id"
    );
}

#[test]
fn a_made_up_reading_never_wins_the_pool() {
    let mut h = pool_host();
    let wn = soon(&h);
    let real = rl(w(21.0, wn - 3600.0), w(16.0, wn));
    let scratch = rl(w(30.0, 9e9), w(16.0, wn));
    week(&mut h, "real", &real);
    week(&mut h, "scratch", &scratch);
    let five = pool_of(&h, POOL).get("five_hour").clone();
    assert_eq!(five.get("resets_at").as_num(), Some(wn - 3600.0));
    assert_eq!(five.get("used_percentage").as_num(), Some(21.0));
    // One already in the pool, with the newest `at`, is dropped and the file healed.
    let mut doc = read(&h, POOL).as_obj().unwrap().clone();
    let mut pool = doc.at("pool").as_obj().unwrap().clone();
    pool.set(
        "five_hour",
        obj! { "used_percentage" => 30.0, "resets_at" => 9e9, "at" => 9e9 },
    );
    doc.set("pool", Value::Obj(pool));
    h.put(POOL, &json_stringify(&Value::Obj(doc), "").unwrap());
    week(&mut h, "real", &real);
    assert_eq!(
        pool_of(&h, POOL).get("five_hour").get("resets_at").as_num(),
        Some(wn - 3600.0)
    );
    // Nor does it enter the health accumulator, also with sharing off.
    let before = health_of(&h, POOL);
    rate_health_value(&mut h, &obj! { "rate_limits" => scratch }, None).unwrap();
    let after = health_of(&h, POOL);
    assert_eq!(after.get("sum5").as_num(), before.get("sum5").as_num());
    assert_eq!(after.get("p5").as_num(), before.get("p5").as_num());
}

#[test]
fn the_account_key() {
    let k = key_of_account(&Value::str("acc-a"));
    let ks = k.as_str().unwrap();
    assert!(ks.len() == 12 && ks.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(k.as_str(), key_of_account(&Value::str(" acc-a ")).as_str());
    assert_ne!(k.as_str(), key_of_account(&Value::str("acc-b")).as_str());
    assert!(matches!(key_of_account(&Value::str("")), Value::Null));
    assert!(matches!(key_of_account(&Value::Undefined), Value::Null));
    let mut h = MemHost::new();
    h.set_env("CLAUDE_CONFIG_DIR", "/cfg");
    assert!(
        matches!(account_key(&mut h).unwrap(), Value::Null),
        "no config file"
    );
    let login = |id: &str| {
        let o = obj! { "oauthAccount" => obj! { "accountUuid" => id, "emailAddress" => "x@example.com" } };
        json_stringify(&o, "").unwrap()
    };
    h.put("/cfg/.claude.json", &login("acc-a"));
    assert_eq!(account_key(&mut h).unwrap().as_str(), k.as_str());
    h.put("/cfg/.claude.json", &login("acc-bb"));
    assert_eq!(
        account_key(&mut h).unwrap().as_str(),
        key_of_account(&Value::str("acc-bb")).as_str()
    );
    h.put("/cfg/.claude.json", "{ broken");
    assert!(matches!(account_key(&mut h).unwrap(), Value::Null));
}

#[test]
fn two_accounts_keep_their_own_pools() {
    let mut h = MemHost::new();
    for (dir, id) in [("/acct/cfg-1", "acc-a"), ("/acct/cfg-2", "acc-b")] {
        let o = obj! { "oauthAccount" => obj! { "accountUuid" => id } };
        h.put(
            &format!("{dir}/.claude.json"),
            &json_stringify(&o, "").unwrap(),
        );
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
    assert_eq!(
        as_account(&mut h, "/acct/cfg-1", "a2", &Value::Undefined),
        16.0
    );
    assert_eq!(
        as_account(&mut h, "/acct/cfg-2", "b2", &Value::Undefined),
        70.0
    );
    let key = |id: &str| key_of_account(&Value::str(id));
    let file_a = format!("/rt/{}", shared_rates_file_name(&key("acc-a")));
    let file_b = format!("/rt/{}", shared_rates_file_name(&key("acc-b")));
    assert!(h.text(&file_a).is_some() && h.text(&file_b).is_some());
    assert!(h.text(SHARED).is_none(), "no shared pool");
    assert_eq!(health_of(&h, &file_a).get("p7").as_num(), Some(16.0));
    assert_eq!(health_of(&h, &file_b).get("p7").as_num(), Some(70.0));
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
        let mine = rl(w(30.0, soon(h)), Value::Undefined);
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
