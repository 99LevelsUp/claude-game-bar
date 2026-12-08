//! The rate-limit tests of 3.x (`test/metrics/rate-health.test.mjs`,
//! `test/metrics/ratelimit-share.test.mjs`), against the port.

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

/// The health render of a payload with these percentages (no resets).
fn health(h: &mut MemHost, p5: f64, p7: f64) -> Option<f64> {
    let rl = obj! {
        "five_hour" => obj! { "used_percentage" => p5 },
        "seven_day" => obj! { "used_percentage" => p7 },
    };
    rate_health_value(h, &obj! { "rate_limits" => rl }).unwrap()
}

fn read(h: &MemHost, f: &str) -> Value {
    json_parse(&h.text(f).unwrap()).unwrap()
}

const GLOBAL_HEALTH: &str = "/rt/gamebar_ratehealth_global.json";

#[test]
fn the_accumulator_is_shared_by_every_session() {
    let mut h = MemHost::new();
    assert_eq!(rate_health_value(&mut h, &obj! {}).unwrap(), None);
    health(&mut h, 20.0, 30.0).unwrap();
    assert!(
        h.text(GLOBAL_HEALTH).is_some(),
        "written on the first render"
    );
    health(&mut h, 45.0, 30.0).unwrap();
    let st = read(&h, GLOBAL_HEALTH);
    assert_eq!(st.get("p5").as_num(), Some(45.0));
    assert!(st.get("sum5").to_number() > 0.0, "the climb is recorded");
    // Another session goes on from the same file.
    health(&mut h, 50.0, 30.0).unwrap();
    assert!(read(&h, GLOBAL_HEALTH).get("sum5").to_number() > st.get("sum5").to_number());
    let names: Vec<&String> = h
        .files
        .keys()
        .filter(|f| f.contains("ratehealth"))
        .collect();
    assert_eq!(names, [GLOBAL_HEALTH]);
}

#[test]
fn a_file_that_does_not_parse_is_left_alone_for_a_minute() {
    let mut h = MemHost::new();
    let torn = r#"{"p5":40,"p7":20,"sum5":5"#;
    h.put(GLOBAL_HEALTH, torn);
    h.touch(GLOBAL_HEALTH, h.clock_ms); // written just now
    health(&mut h, 42.0, 20.0);
    assert_eq!(h.text(GLOBAL_HEALTH).unwrap(), torn);
    h.touch(GLOBAL_HEALTH, h.clock_ms - 120_000.0);
    health(&mut h, 43.0, 20.0);
    assert_eq!(read(&h, GLOBAL_HEALTH).get("p5").as_num(), Some(43.0));
    health(&mut h, 45.0, 20.0);
    let st = read(&h, GLOBAL_HEALTH);
    assert_eq!(
        (st.get("p5").as_num(), st.get("sum5").as_num()),
        (Some(45.0), Some(2.0))
    );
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

/// What a session's bar shows for the week after pooling its own readings.
fn week(h: &mut MemHost, sid: &str, mine: &Value) -> f64 {
    let merged = sync_rate_limits(h, mine, &Value::str(sid)).unwrap();
    merged.get("seven_day").get("used_percentage").to_number()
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
fn a_pool_from_before_readings_carried_at() {
    let mut h = pool_host();
    let wn = soon(&h);
    let old = rl(w(4.0, wn - 3600.0), w(100.0, wn));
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
    let pool = read(&h, POOL);
    assert_eq!(
        pool.get("seven_day").get("used_percentage").as_num(),
        Some(1.0)
    );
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
    let five = read(&h, POOL).get("five_hour").clone();
    assert_eq!(five.get("resets_at").as_num(), Some(wn - 3600.0));
    assert_eq!(five.get("used_percentage").as_num(), Some(21.0));
    // One already in the pool, with the newest `at`, is dropped and the file healed.
    let mut pool = read(&h, POOL).as_obj().unwrap().clone();
    pool.set(
        "five_hour",
        obj! { "used_percentage" => 30.0, "resets_at" => 9e9, "at" => 9e9 },
    );
    h.put(POOL, &json_stringify(&Value::Obj(pool), "").unwrap());
    week(&mut h, "real", &real);
    assert_eq!(
        read(&h, POOL).get("five_hour").get("resets_at").as_num(),
        Some(wn - 3600.0)
    );
    // Nor does it enter the health accumulator.
    rate_health_value(&mut h, &obj! { "rate_limits" => real.clone() }).unwrap();
    let before = read(&h, GLOBAL_HEALTH);
    rate_health_value(&mut h, &obj! { "rate_limits" => scratch }).unwrap();
    let after = read(&h, GLOBAL_HEALTH);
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
    // The rate-health accumulator learned before accounts were told apart.
    h.put(
        GLOBAL_HEALTH,
        &json_stringify(&acc(10.0, 2.0, 40.0, 4.0), "").unwrap(),
    );
    let wn = soon(&h);
    let as_account = |h: &mut MemHost, cfg: &str, sid: &str, mine: &Value| {
        h.set_env("CLAUDE_CONFIG_DIR", cfg);
        let v = week(h, sid, mine);
        rate_health_value(h, &obj! { "rate_limits" => mine.clone() }).unwrap();
        v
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
    let pool_a = format!("/rt/{}", account_file_name("ratelimits", &key("acc-a")));
    let pool_b = format!("/rt/{}", account_file_name("ratelimits", &key("acc-b")));
    assert!(h.text(&pool_a).is_some() && h.text(&pool_b).is_some());
    assert!(
        h.text("/rt/gamebar_ratelimits_global.json").is_none(),
        "no shared pool"
    );
    let health_a = read(
        &h,
        &format!("/rt/{}", account_file_name("ratehealth", &key("acc-a"))),
    );
    assert!(health_a.get("sum5").to_number() >= 40.0 && health_a.get("sum7").to_number() >= 4.0);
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
