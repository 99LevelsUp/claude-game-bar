//! Rate limits: the rate-based mugshot health, and the account-wide rate limits pooled across
//! sessions.

use std::cmp::Ordering;

use crate::dirs::{FILE_PREFIX, read_learned, runtime_dir};
use crate::host::{FsError, Host, env_get, observe};
use crate::js::{Obj, Value, json_parse, json_stringify};

use super::account::account_key;
use super::ops::{js_add, js_max, js_min, or_empty, sha256_hex, spread};
use super::wall_clock;

/// The older account-wide files, one per Claude account: `<name>_<key>.json`, or
/// `<name>_global.json`, the one file every account shared before accounts were told apart, when
/// the account is not known. They are read only as seeds of the shared file
/// (`shared_rates_file_name`).
pub fn account_file_name(name: &str, key: &Value) -> String {
    format!("{FILE_PREFIX}{name}_{}.json", account_label(key))
}

/// How an account's files name it: its key, or `global` when the account is not known.
fn account_label(key: &Value) -> String {
    if key.truthy() {
        key.to_js_string()
    } else {
        "global".to_string()
    }
}

// --- Rate-based mugshot health -------------------------------------------------------------
// Health is the distance to the FIRST rate-limit wall, in units of the 5h budget. Anthropic
// exposes only used_percentage per window (no caps, no absolutes), but the ratio of how fast the
// two percentages climb IS the ratio of their caps:
//
//   the same usage is a bigger %-step of the smaller cap, so   k = d(p5)/d(p7) = cap7d / cap5h
//
// k is a stable property of the plan, so summing positive per-sample deltas converges on it within
// a few measurements, and summing only positive steps is reset-robust (a window rollover is a
// negative step that is skipped). With cap5h normalised to 100 health points the 7d window holds
// k*100, so the remaining 7d budget in 5h units is (100 - p7) * k.
//
// Until enough 7d signal is seen k is unknown and the 5h clip alone counts: guessing k=1 would
// wrongly penalise the long window during a cold start. Death is the exception: a fully exhausted
// window kills whatever k is.

/// Percentage points of 7d movement before the cap ratio is trusted.
const K_MIN_SIGNAL: f64 = 1.0;
/// The clamp of the cap-ratio estimate. k = cap7d / cap5h is physically >= 1 (the weekly allowance
/// exceeds one 5h session's), so the floor is a physical one; it also masks the gross-sum
/// estimator's bias: 5h resets far more often than 7d, and each reset that straddles two samples
/// drops the new window's first climb, so the raw ratio can fall below 1.
const K_LO: f64 = 1.0;
const K_HI: f64 = 100.0;

/// `rateHeadroom(prev, cur)`: `prev` is `{ p5, p7, sum5, sum7 }` or null (the last percents and the
/// accumulated positive deltas), `cur_p5`/`cur_p7` the percents now (numbers or null). Returns the
/// headroom (0..100) and the state to keep.
pub fn rate_headroom(prev: &Value, cur_p5: &Value, cur_p7: &Value) -> (f64, Obj) {
    let start = |k: &str| {
        let v = prev.get(k);
        if prev.truthy() && v.truthy() {
            v.clone()
        } else {
            Value::Num(0.0)
        }
    };
    let mut sum5 = start("sum5");
    let mut sum7 = start("sum7");
    if prev.truthy() && !prev.get("p5").is_nullish() && !cur_p5.is_nullish() {
        let d = cur_p5.to_number() - prev.get("p5").to_number();
        if d > 0.0 {
            sum5 = js_add(&sum5, &Value::Num(d));
        }
    }
    if prev.truthy() && !prev.get("p7").is_nullish() && !cur_p7.is_nullish() {
        let d = cur_p7.to_number() - prev.get("p7").to_number();
        if d > 0.0 {
            sum7 = js_add(&sum7, &Value::Num(d));
        }
    }

    let rem = |p: &Value| {
        if p.is_nullish() {
            100.0
        } else {
            100.0 - p.to_number()
        }
    };
    let rem5 = rem(cur_p5);
    let rem7 = rem(cur_p7);

    let (s5, s7) = (sum5.to_number(), sum7.to_number());
    let known = s7 >= K_MIN_SIGNAL && s5 > 0.0;
    let k = if known {
        js_max(K_LO, js_min(K_HI, s5 / s7))
    } else {
        1.0
    };

    let headroom = if rem5 == 0.0 || rem7 == 0.0 {
        0.0
    } else if known {
        js_min(rem7 * k, rem5)
    } else {
        rem5
    };
    let headroom = js_max(0.0, js_min(100.0, headroom));

    let mut state = Obj::new();
    state.set("p5", cur_p5.clone());
    state.set("p7", cur_p7.clone());
    state.set("sum5", sum5);
    state.set("sum7", sum7);
    (headroom, state)
}

/// How long a file that is there but cannot be read or parsed is left alone before it is replaced:
/// long enough to outlast another process's write in flight, short enough that a file left broken
/// heals within a minute.
const UNREAD_KEEP_MS: f64 = 60.0 * 1000.0;

fn keep_unread<H: Host + ?Sized>(host: &mut H, file: &str) -> Result<bool, String> {
    let kept = observe(host, "ratehealth.unread", |h| {
        let now = h
            .live("clock.wall", &Value::Undefined)
            .map(|v| v.to_number());
        Ok(Value::Bool(match (now, h.stat(file)) {
            (Ok(now), Ok(s)) => now - s.mtime_ms < UNREAD_KEEP_MS,
            _ => false,
        }))
    })?;
    Ok(kept.truthy())
}

/// A window's percentage when its reading can be real, else null.
fn reading_pct(k: &str, rl: &Value, now: f64) -> Value {
    match plausible_reading(k, rl.get(k), now) {
        Some(w) => w.get("used_percentage").clone(),
        None => Value::Null,
    }
}

/// `rateHealthValue`: the rate-limit percentages from the payload folded through the account's
/// accumulator, and the headroom; None when there are no rate limits (the health row then falls
/// back to the context). It also makes the render's one write of the shared rate file: `rates` is
/// the file as `sync_rate_limits` read it, or None when the pool is not shared.
pub fn rate_health_value<H: Host + ?Sized>(
    host: &mut H,
    data: &Value,
    rates: Option<SharedRates>,
) -> Result<Option<f64>, String> {
    let rl = or_empty(data.get("rate_limits"));
    // Numbers only, and the accumulator is the account's, shared like the pool: a reading that
    // cannot be real stays out of it too, also when sharing is off.
    let now5 = wall_clock(host)? / 1000.0;
    let p5 = reading_pct("five_hour", &rl, now5);
    let now7 = wall_clock(host)? / 1000.0;
    let p7 = reading_pct("seven_day", &rl, now7);
    let health = !(p5.is_nullish() && p7.is_nullish());
    if !health && rates.is_none() {
        return Ok(None); // no rate limits: the context fallback
    }
    // Rate limits, and so the cap ratio k, are account-wide: every session samples the same
    // used_percentage. One accumulator per account means one shared k, so identical accounts show
    // identical health, and movement made while a session was not sampling still counts.
    let key = if health {
        Some(account_key(host)?)
    } else {
        None
    };
    let mut rates = match rates {
        Some(r) => r,
        None => SharedRates::open(host, key.as_ref()),
    };
    let mut step = Step {
        pool: rates.pool.take(),
        seed_pool: std::mem::take(&mut rates.seed_pool),
        health: None,
        keep: false,
    };
    if let Some(key) = &key {
        // A file without an accumulator starts from the older one: the account's, else the one
        // learned before accounts were told apart.
        let rt = runtime_dir(host);
        let seed_file = host
            .paths()
            .join(&[&rt, &account_file_name("ratehealth", key)]);
        let (seed, old) = if parse_shared(rates.text.as_deref()).has_health() {
            (None, false)
        } else {
            let global = host
                .paths()
                .join(&[&rt, &account_file_name("ratehealth", &Value::Null)]);
            match host.read_text(&seed_file) {
                Ok(t) => (Some(t), false),
                Err(FsError::NotFound) if key.truthy() && host.exists(&global) => {
                    match host.read_text(&global) {
                        Ok(t) => (Some(t), true),
                        Err(_) => (None, false),
                    }
                }
                Err(_) => (None, false),
            }
        };
        step.health = Some(HealthInput {
            now5,
            now7,
            own: rl,
            seed,
            seed_file,
            old,
        });
    }
    let mut out = step.run(rates.text.as_deref());
    if let Some(of) = out.unread {
        let file = match (of, &step.health) {
            (Unread::Seed, Some(input)) => input.seed_file.clone(),
            _ => rates.file.clone(),
        };
        if keep_unread(host, &file)? {
            step.keep = true;
            out = step.run(rates.text.as_deref());
        }
    }
    let mut headroom = out.headroom;
    if out.write.is_some() {
        // The same step again, on the file as the writer reads it. A file that stopped parsing
        // since the read above was never asked about, so it is left for the next render to judge.
        let asked = out.unread;
        let mut locked = None;
        let written = host.update_shared(&rates.file, &mut |current| {
            let current = current.map(|b| String::from_utf8_lossy(b).into_owned());
            let o = step.run(current.as_deref());
            if o.unread.is_some() && o.unread != asked {
                return None;
            }
            let bytes = o.write.clone().map(String::into_bytes);
            locked = Some(o);
            bytes
        });
        if written.is_ok()
            && let Some(o) = locked
        {
            headroom = o.headroom;
        }
    }
    Ok(headroom)
}

// --- Account-wide rate limits, shared across sessions --------------------------------------
// Rate limits belong to the account, but Claude Code refreshes a session's copy only when that
// session talks to the API, so an idle chat kept showing old numbers. Every render pools what it
// sees into one shared file and renders the freshest reading any session has seen.
//
// A window is identified by its resets_at: a later one wins (a new window started), an earlier one
// is stale. Within one window usage only rises, except when the account's usage is reset by hand:
// the percentage then drops while resets_at stays. So each reading carries `at`, when the session
// that reported it last saw its own reading change, and within one window the reading that changed
// last wins; without `at` on either side the higher one does. A session whose 5-hour window is
// older than the pool's has not talked to the API since that window started: its readings are
// stale (`at` 0).
//
// A reading whose window has already reset is stale whatever its percentage, and a reading that
// names its window beats one that does not.

/// resets_at readings this close are the same window (rounding jitter).
const SAME_WINDOW_S: f64 = 60.0;

fn is_reading(w: &Value) -> bool {
    w.get("used_percentage").as_num().is_some()
}

/// The fresher of two readings of one window (`{ used_percentage, resets_at }`), or None. `now` is
/// in seconds, like resets_at.
pub fn fresher_window(a: &Value, b: &Value, now: f64) -> Option<Value> {
    if !is_reading(a) {
        return is_reading(b).then(|| b.clone());
    }
    if !is_reading(b) {
        return Some(a.clone());
    }
    let ra = a.get("resets_at").as_num();
    let rb = b.get("resets_at").as_num();
    let over_a = ra.is_some_and(|r| r <= now);
    let over_b = rb.is_some_and(|r| r <= now);
    let pick = |first: bool| Some(if first { a.clone() } else { b.clone() });
    if over_a != over_b {
        return pick(!over_a); // a window that has reset is stale
    }
    if ra.is_none() != rb.is_none() {
        return pick(ra.is_some()); // a known window beats an unknown one
    }
    if let (Some(ra), Some(rb)) = (ra, rb)
        && (ra - rb).abs() > SAME_WINDOW_S
    {
        return pick(ra > rb); // the newer window
    }
    // The same window (or both unknown): the reading that changed last, else the higher one.
    let ta = a.get("at").as_num().unwrap_or(0.0);
    let tb = b.get("at").as_num().unwrap_or(0.0);
    if ta != tb {
        return pick(ta > tb);
    }
    let (pa, pb) = (
        a.get("used_percentage").to_number(),
        b.get("used_percentage").to_number(),
    );
    // `b > a ? b : a`: a NaN keeps `a`.
    pick(pb.partial_cmp(&pa) != Some(Ordering::Greater))
}

const WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
/// A session not seen for longer is forgotten by the pool.
const SESSION_KEEP_S: f64 = 8.0 * 86400.0;
const AHEAD_MARGIN_S: f64 = 3600.0;

fn window_s(k: &str) -> f64 {
    if k == "five_hour" {
        5.0 * 3600.0
    } else {
        7.0 * 86400.0
    }
}

/// A reading that cannot be real never enters the pool, and one already in it is dropped: the pool
/// lets the reading that changed last win, so one made-up reading (a scratch render with a
/// resets_at centuries ahead) once overrode every real session's. A window resets at most its own
/// length from now (plus a margin for clock skew), and a percentage is a finite number not below
/// 0. Above 100 is kept as 100: it can only mean the limit is reached. A reading whose window has
/// already reset is real, only old; `fresher_window` handles it.
pub fn plausible_reading(k: &str, w: &Value, now: f64) -> Option<Value> {
    let up = w.get("used_percentage").as_num()?;
    if !up.is_finite() || up < 0.0 {
        return None;
    }
    let r = w.get("resets_at");
    if !r.is_nullish() {
        match r.as_num() {
            Some(r) if r.is_finite() && r <= now + window_s(k) + AHEAD_MARGIN_S => {}
            _ => return None,
        }
    }
    if up > 100.0 {
        let mut o = spread(w);
        o.set("used_percentage", Value::Num(100.0));
        return Some(Value::Obj(o));
    }
    Some(w.clone())
}

/// `rl` (a rate_limits object, or anything else) with each window that cannot be real removed.
pub fn plausible_rate_limits(rl: &Value, now: f64) -> Value {
    if !rl.truthy() || rl.type_of() != "object" {
        return rl.clone();
    }
    let mut out = spread(rl);
    for k in WINDOWS {
        if !out.has(k) {
            continue;
        }
        match plausible_reading(k, out.at(k), now) {
            Some(w) => out.set(k, w),
            None => {
                out.remove(k);
            }
        }
    }
    Value::Obj(out)
}

fn session_key(sid: &Value) -> String {
    sha256_hex(&sid.to_js_string(), 12)
}

/// This session's own readings stamped with `at`, and the pool's record of every session's last
/// readings with this one updated. `shared` is the pool as read (null for none), `sid` the
/// session's id (none: the readings stay unstamped and nothing is recorded).
pub fn stamp_readings(mine: &Value, shared: &Value, sid: &Value, now: f64) -> (Value, Obj) {
    let own = if mine.truthy() && mine.type_of() == "object" {
        mine.clone()
    } else {
        Value::Obj(Obj::new())
    };
    let pooled_sessions = shared.get("sessions");
    let mut sessions =
        if shared.truthy() && pooled_sessions.type_of() == "object" && pooled_sessions.truthy() {
            spread(pooled_sessions)
        } else {
            Obj::new()
        };
    let keys: Vec<String> = sessions.keys().into_iter().cloned().collect();
    for k in keys {
        let s = sessions.at(&k);
        // `!(s.seen >= now - SESSION_KEEP_S)`: a seen that is no number goes too.
        let recent = matches!(
            s.get("seen")
                .to_number()
                .partial_cmp(&(now - SESSION_KEEP_S)),
            Some(Ordering::Greater | Ordering::Equal)
        );
        if !s.truthy() || !recent {
            sessions.remove(&k);
        }
    }
    if !sid.truthy() {
        return (own, sessions);
    }
    let key = session_key(sid);
    let prev = or_empty(sessions.at(&key));
    let pooled5 = shared.get("five_hour");
    let own5 = own.get("five_hour");
    let stale = is_reading(own5)
        && is_reading(pooled5)
        && match (
            pooled5.get("resets_at").as_num(),
            own5.get("resets_at").as_num(),
        ) {
            (Some(p), Some(o)) => p - o > SAME_WINDOW_S,
            _ => false,
        };
    // When the session was last seen, renewed once a day, so the pool is not rewritten on every
    // render.
    let seen = match prev.get("seen").as_num() {
        Some(s) if s >= now - 86400.0 && s <= now => s,
        _ => now,
    };
    let mut stamped = spread(&own);
    let mut record = Obj::new();
    record.set("seen", Value::Num(seen));
    for k in WINDOWS {
        let w = own.get(k);
        if !is_reading(w) {
            continue;
        }
        let p = prev.get(k);
        let same = p.truthy()
            && p.get("used_percentage").strict_eq(w.get("used_percentage"))
            && p.get("resets_at").strict_eq(w.get("resets_at"));
        // Seen for the first time below what the pool holds for the same window: an idle chat with
        // old numbers, not a reset (a reset shows as a change in a session the pool already knows).
        // Only a pool that keeps `at` can tell.
        let pooled = shared.get(k);
        let behind = !p.truthy()
            && is_reading(pooled)
            && pooled.get("at").as_num().is_some_and(|a| a > 0.0)
            && match (
                w.get("resets_at").as_num(),
                pooled.get("resets_at").as_num(),
            ) {
                (Some(wr), Some(pr)) => (pr - wr).abs() <= SAME_WINDOW_S,
                _ => false,
            }
            && w.get("used_percentage").to_number() < pooled.get("used_percentage").to_number();
        let at = if stale || behind {
            0.0
        } else if same && let Some(a) = p.get("at").as_num() {
            a
        } else {
            now
        };
        let mut entry = Obj::new();
        entry.set("used_percentage", w.get("used_percentage").clone());
        entry.set("resets_at", w.get("resets_at").clone());
        entry.set("at", Value::Num(at));
        stamped.set(k, Value::Obj(entry.clone()));
        record.set(k, Value::Obj(entry));
    }
    sessions.set(key, Value::Obj(record));
    (Value::Obj(stamped), sessions)
}

/// This session's rate_limits merged with the shared ones.
pub fn merge_rate_limits(mine: &Value, shared: &Value, now: f64) -> Obj {
    let mut out = if mine.truthy() && mine.type_of() == "object" {
        spread(mine)
    } else {
        Obj::new()
    };
    for k in WINDOWS {
        match fresher_window(out.at(k), shared.get(k), now) {
            Some(w) => out.set(k, w),
            None => {
                out.remove(k);
            }
        }
    }
    out
}

// --- The account's shared rate file ----------------------------------------------------------
// The pool and the rate-health accumulator live in one file per account, `{ v, pool, health }`
// plus any field a newer version added. Every render reads it without a lock and draws the merge
// of the pool with its own readings; only a render that changes something writes, through
// `Host::update_shared`, which a host shared by several processes runs under one cross-process
// lock, so a reading or a climb another process wrote in between is merged, never lost. The pool
// merge and the accumulator's update are one step, run on the file as read and again on the file
// under the lock.
//
// A missing file starts from the two older files, read once as seeds. A file with a higher version
// is read but never written, and fields this version does not know are kept.

/// The shared file's format version this build writes.
const SHARED_V: f64 = 1.0;

/// The start of the shared rate file's name, distinct from the older files' names.
pub const SHARED_RATES_PREFIX: &str = "claude-game-bar-ratelimits-";

/// The account's shared rate file: `claude-game-bar-ratelimits-<key>.json`, or `-global.json` when
/// the account is not known.
pub fn shared_rates_file_name(key: &Value) -> String {
    format!("{SHARED_RATES_PREFIX}{}.json", account_label(key))
}

/// `GAMEBAR_RATELIMITS`: one shared file for every account.
fn rates_file_set<H: Host + ?Sized>(host: &H) -> Option<String> {
    env_get(host, "RATELIMITS").filter(|s| !s.is_empty())
}

/// What one render read of the account's shared rate file, without the lock.
pub struct SharedRates {
    file: String,
    /// The file's text as read; None when it is missing or cannot be read.
    text: Option<String>,
    /// The older pool file, read when the file holds no pool.
    seed_pool: Value,
    /// This session's readings for the pool; None when the pool is not shared.
    pool: Option<PoolInput>,
}

impl SharedRates {
    /// Reads the file of the account `key` (unused when `GAMEBAR_RATELIMITS` names the file).
    fn open<H: Host + ?Sized>(host: &mut H, key: Option<&Value>) -> SharedRates {
        let file = match rates_file_set(host) {
            Some(set) => set,
            None => {
                let rt = runtime_dir(host);
                let name = shared_rates_file_name(key.unwrap_or(&Value::Null));
                host.paths().join(&[&rt, &name])
            }
        };
        let text = read_learned(host, &file);
        SharedRates {
            file,
            text,
            seed_pool: Value::Null,
            pool: None,
        }
    }
}

/// This session's readings, as the pool merges them.
struct PoolInput {
    mine: Value,
    sid: Value,
    now: f64,
}

/// What the accumulator's update needs: the times its two readings were taken at, the session's
/// own rate limits (used when the pool is not shared), and the older accumulator as a seed (its
/// text, and whether it is the one from before accounts were told apart).
struct HealthInput {
    now5: f64,
    now7: f64,
    own: Value,
    seed: Option<String>,
    /// The older accumulator file of the account, the seed's own path.
    seed_file: String,
    old: bool,
}

/// Which file a keep-or-replace question is about.
#[derive(Clone, Copy, PartialEq)]
enum Unread {
    /// The shared file is there but does not parse.
    Shared,
    /// The older accumulator seeds the file but does not parse.
    Seed,
}

/// The shared file as parsed.
struct Parsed {
    /// False for a file of a newer version: read, never written.
    writable: bool,
    /// The file is there but does not parse.
    unreadable: bool,
    pool: Value,
    health: Value,
    /// Top-level fields this version does not know, kept as they are.
    rest: Vec<(String, Value)>,
}

impl Parsed {
    fn has_health(&self) -> bool {
        matches!(self.health, Value::Obj(_))
    }

    /// The pool as read, or `seed` when the file holds none.
    fn pool_or(&self, seed: &Value) -> Value {
        if matches!(self.pool, Value::Obj(_)) {
            self.pool.clone()
        } else {
            seed.clone()
        }
    }
}

fn parse_shared(text: Option<&str>) -> Parsed {
    let mut p = Parsed {
        writable: true,
        unreadable: false,
        pool: Value::Null,
        health: Value::Null,
        rest: Vec::new(),
    };
    let Some(text) = text else {
        return p;
    };
    match json_parse(text) {
        Ok(Value::Obj(o)) if o.has("v") => {
            p.writable = !o.at("v").as_num().is_some_and(|v| v > SHARED_V);
            p.pool = o.at("pool").clone();
            p.health = o.at("health").clone();
            for (k, v) in o.entries() {
                if !matches!(k.as_str(), "v" | "pool" | "health") {
                    p.rest.push((k.clone(), v.clone()));
                }
            }
        }
        // A bare pool in the older format at the path GAMEBAR_RATELIMITS names.
        Ok(pool @ Value::Obj(_)) => p.pool = pool,
        _ => p.unreadable = true,
    }
    p
}

fn json(v: &Value) -> String {
    json_stringify(v, "").unwrap_or_default()
}

/// `{ five_hour: o && o.five_hour, seven_day: o && o.seven_day }`
fn pick(o: &Value) -> Value {
    let mut p = Obj::new();
    for k in WINDOWS {
        p.set(
            k,
            if o.truthy() {
                o.get(k).clone()
            } else {
                o.clone()
            },
        );
    }
    Value::Obj(p)
}

/// The pool `as_read` merged with this session's readings: the merged rate limits, and the pool to
/// write when anything in it changed.
fn merge_pool(as_read: &Value, input: &PoolInput) -> (Value, Option<Obj>) {
    let now = input.now;
    // Readings that cannot be real: this session's are not pooled, the pool's are dropped and the
    // file is written without them.
    let shared = plausible_rate_limits(as_read, now);
    let mine = plausible_rate_limits(&input.mine, now);
    let (stamped, sessions) = stamp_readings(&mine, &shared, &input.sid, now);
    let merged = Value::Obj(merge_rate_limits(&stamped, &shared, now));
    // The pool keeps the freshest reading of each window and each session's last readings; it is
    // written only when something in it changed.
    let read_sessions = if as_read.truthy() {
        or_empty(as_read.get("sessions"))
    } else {
        Value::Obj(Obj::new())
    };
    let sessions = Value::Obj(sessions);
    let changed =
        json(&pick(&merged)) != json(&pick(as_read)) || json(&sessions) != json(&read_sessions);
    if !changed {
        return (merged, None);
    }
    let mut out = match pick(&merged) {
        Value::Obj(o) => o,
        _ => Obj::new(),
    };
    out.set("sessions", sessions);
    if let Value::Obj(read) = as_read {
        for (k, v) in read.entries() {
            if !out.has(k) {
                out.set(k.clone(), v.clone());
            }
        }
    }
    (merged, Some(out))
}

/// One render's update of the shared file, pure so it runs again on the file read under the lock.
struct Step {
    pool: Option<PoolInput>,
    seed_pool: Value,
    health: Option<HealthInput>,
    /// The answer to the keep-or-replace question `Outcome::unread` asked: keep the file that does
    /// not parse.
    keep: bool,
}

struct Outcome {
    headroom: Option<f64>,
    /// The file's new text; None when nothing changed or it must not be written.
    write: Option<String>,
    /// A file that does not parse would be replaced: ask whether to keep it for now.
    unread: Option<Unread>,
}

impl Step {
    fn run(&self, text: Option<&str>) -> Outcome {
        let doc = parse_shared(text);
        let pool_read = doc.pool_or(&self.seed_pool);
        let (merged, new_pool) = match &self.pool {
            Some(input) => {
                let (m, p) = merge_pool(&pool_read, input);
                (Some(m), p)
            }
            None => (None, None),
        };
        let mut out = Outcome {
            headroom: None,
            write: None,
            unread: None,
        };
        let mut health_kept = if doc.has_health() {
            doc.health.clone()
        } else {
            Value::Null
        };
        let mut new_health = None;
        if let Some(input) = &self.health {
            // The accumulator follows the merged readings, the ones every session draws.
            let rl = match &merged {
                Some(m) => or_empty(m),
                None => input.own.clone(),
            };
            let p5 = reading_pct("five_hour", &rl, input.now5);
            let p7 = reading_pct("seven_day", &rl, input.now7);
            if !(p5.is_nullish() && p7.is_nullish()) {
                let (raw, old) = if doc.has_health() {
                    (Some(json(&doc.health)), false)
                } else {
                    (input.seed.clone(), input.old)
                };
                let prev = match raw.as_deref().map(json_parse) {
                    Some(Ok(v @ Value::Obj(_))) => v,
                    _ => Value::Null,
                };
                if !doc.has_health() {
                    health_kept = prev.clone(); // a seed moves into the file with it
                }
                let (headroom, mut state) = rate_headroom(&prev, &p5, &p7);
                // A window whose reading was dropped keeps the last real one, so the next real
                // reading's climb is still counted.
                for (p, k, cur) in [("p5", "five_hour", &p5), ("p7", "seven_day", &p7)] {
                    if cur.is_nullish()
                        && is_reading(rl.get(k))
                        && prev.truthy()
                        && prev.get(p).as_num().is_some()
                    {
                        state.set(p, prev.get(p).clone());
                    }
                }
                // An accumulator that is there but cannot be parsed right now is left alone for a
                // while, since writing over it would restart the learned sums.
                let state = Value::Obj(state);
                let changed = old || raw.as_deref() != Some(json(&state).as_str());
                let unparsed = matches!(prev, Value::Null);
                if changed && unparsed {
                    out.unread = Some(Unread::Seed);
                }
                if changed && (!unparsed || !self.keep) {
                    new_health = Some(state);
                }
                out.headroom = Some(headroom);
            }
        }
        if doc.unreadable {
            out.unread = Some(Unread::Shared);
        }
        let blocked = !doc.writable || (doc.unreadable && self.keep);
        // A part the file lacks and a seed supplies is written even when nothing else changed,
        // so the older files are read once.
        let seeded = (!matches!(doc.pool, Value::Obj(_)) && matches!(pool_read, Value::Obj(_)))
            || (!doc.has_health() && matches!(health_kept, Value::Obj(_)));
        if blocked || (new_pool.is_none() && new_health.is_none() && !seeded) {
            return out;
        }
        let mut file = Obj::new();
        file.set("v", Value::Num(SHARED_V));
        let pool = new_pool.map(Value::Obj).unwrap_or(pool_read);
        if matches!(pool, Value::Obj(_)) {
            file.set("pool", pool);
        }
        let health = new_health.unwrap_or(health_kept);
        if matches!(health, Value::Obj(_)) {
            file.set("health", health);
        }
        for (k, v) in doc.rest {
            file.set(k, v);
        }
        out.write = Some(json(&Value::Obj(file)));
        out
    }
}

/// `syncRateLimits`: reads the account's shared rate file without the lock and merges this
/// session's readings with its pool. Returns the merged rate limits, and the file as read, which
/// `rate_health_value` writes back once when anything in it changed.
pub fn sync_rate_limits<H: Host + ?Sized>(
    host: &mut H,
    mine: &Value,
    sid: &Value,
) -> Result<(Value, SharedRates), String> {
    let now = wall_clock(host)? / 1000.0;
    // One file per Claude account, or the shared one without a known account. GAMEBAR_RATELIMITS
    // names one file for every account.
    let key = match rates_file_set(host) {
        Some(_) => None,
        None => Some(account_key(host)?),
    };
    let mut rates = SharedRates::open(host, key.as_ref());
    let doc = parse_shared(rates.text.as_deref());
    if !matches!(doc.pool, Value::Obj(_))
        && let Some(key) = &key
    {
        let rt = runtime_dir(host);
        let seed = host
            .paths()
            .join(&[&rt, &account_file_name("ratelimits", key)]);
        if let Some(Ok(v @ Value::Obj(_))) = read_learned(host, &seed).as_deref().map(json_parse) {
            rates.seed_pool = v;
        }
    }
    let input = PoolInput {
        mine: mine.clone(),
        sid: sid.clone(),
        now,
    };
    let (merged, _) = merge_pool(&doc.pool_or(&rates.seed_pool), &input);
    rates.pool = Some(input);
    Ok((merged, rates))
}
