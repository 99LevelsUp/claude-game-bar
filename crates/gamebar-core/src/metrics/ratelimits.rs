//! Rate limits: the rate-based mugshot health, and the account-wide rate limits pooled across
//! sessions.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::dirs::runtime_dir;
use crate::host::{Host, SharedUpdate, Updated, env_get, observe};
use crate::json::{num, parse, stringify};

use super::account::{account_key, short_hash};
use super::wall_clock;

/// `new` in place of `old`, with the fields of `old` this version does not know (those not in
/// `known`) kept, in the order `old` has them.
fn carry(old: &Value, new: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in old.as_object().into_iter().flatten() {
        if let Some(v) = new.get(k) {
            out.insert(k.clone(), v.clone());
        } else if !known.contains(&k.as_str()) {
            out.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in new {
        out.entry(k.clone()).or_insert_with(|| v.clone());
    }
    out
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

/// `prev` is the accumulator `{ p5, p7, sum5, sum7 }` or null (the last percents and the summed
/// positive deltas), `p5` and `p7` the percents now. Returns the headroom (0..100) and the
/// accumulator to keep. A window that is not known counts as unused.
pub fn rate_headroom(prev: &Value, p5: Option<f64>, p7: Option<f64>) -> (f64, Map<String, Value>) {
    let sum = |sum: &str, last: &str, now: Option<f64>| {
        let climb = match (prev[last].as_f64(), now) {
            (Some(last), Some(now)) => (now - last).max(0.0),
            _ => 0.0,
        };
        prev[sum].as_f64().unwrap_or(0.0) + climb
    };
    let sum5 = sum("sum5", "p5", p5);
    let sum7 = sum("sum7", "p7", p7);
    let left = |p: Option<f64>| 100.0 - p.unwrap_or(0.0);
    let (left5, left7) = (left(p5), left(p7));

    let known = sum7 >= K_MIN_SIGNAL && sum5 > 0.0;
    let headroom = if left5 == 0.0 || left7 == 0.0 {
        0.0
    } else if known {
        left5.min(left7 * (sum5 / sum7).clamp(K_LO, K_HI))
    } else {
        left5
    };

    let mut state = Map::new();
    state.insert("p5".into(), p5.map_or(Value::Null, num));
    state.insert("p7".into(), p7.map_or(Value::Null, num));
    state.insert("sum5".into(), num(sum5));
    state.insert("sum7".into(), num(sum7));
    (headroom.clamp(0.0, 100.0), state)
}

/// How long a file that is there but cannot be read or parsed is left alone before it is replaced:
/// long enough to outlast another process's write in flight, short enough that a file left broken
/// heals within a minute.
pub const UNREAD_KEEP: Duration = Duration::from_secs(60);

fn keep_unread<H: Host + ?Sized>(host: &mut H, file: &str) -> Result<bool, String> {
    let kept = observe(host, "ratehealth.unread", |h| {
        let now = h.live("clock.wall", &Value::Null).ok();
        let written = h.stat(file).map(|s| s.mtime_ms).ok();
        let age = now.and_then(|n| Some(n.as_f64()? - written?));
        Ok(json!(
            age.is_some_and(|a| a < UNREAD_KEEP.as_millis() as f64)
        ))
    })?;
    Ok(kept == true)
}

/// A window's percentage when its reading can be real.
fn reading_pct(k: &str, rl: &Value, now: f64) -> Option<f64> {
    plausible_reading(k, &rl[k], now)?["used_percentage"].as_f64()
}

/// The rate-limit percentages from the payload folded through the account's
/// accumulator, and the headroom; None when there are no rate limits (the health row then falls
/// back to the context). It also hands over the render's one update of the shared rate file: `rates`
/// is the file as `sync_rate_limits` read it, or None when the pool is not shared. The headroom is
/// the one of the file as read: the render does not wait for the write.
pub fn rate_health_value<H: Host + ?Sized>(
    host: &mut H,
    data: &Value,
    rates: Option<SharedRates>,
) -> Result<Option<f64>, String> {
    let rl = &data["rate_limits"];
    // Numbers only, and the accumulator is the account's, shared like the pool: a reading that
    // cannot be real stays out of it too, also when sharing is off.
    let now5 = wall_clock(host)? / 1000.0;
    let p5 = reading_pct("five_hour", rl, now5);
    let now7 = wall_clock(host)? / 1000.0;
    let p7 = reading_pct("seven_day", rl, now7);
    let health = p5.is_some() || p7.is_some();
    if !health && rates.is_none() {
        return Ok(None); // no rate limits: the context fallback
    }
    // Rate limits, and so the cap ratio k, are account-wide: every session samples the same
    // used_percentage. One accumulator per account means one shared k, so identical accounts show
    // identical health, and movement made while a session was not sampling still counts.
    let mut rates = match rates {
        Some(r) => r,
        None => SharedRates::open(host)?,
    };
    let mut step = Step {
        pool: rates.pool.take(),
        health: health.then_some(HealthInput {
            now5,
            now7,
            own: rl.clone(),
        }),
        replace: false,
    };
    let mut out = step.run(rates.text.as_deref(), false);
    if out.unread && !keep_unread(host, &rates.file)? {
        step.replace = true;
        out = step.run(rates.text.as_deref(), true);
    }
    if out.write.is_some() {
        // A host that cannot take the update leaves the file as it is; the frame is drawn anyway.
        let _ = host.update_shared(&rates.file, Arc::new(step));
    }
    Ok(out.headroom)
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
    w["used_percentage"].is_number()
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
    let (ra, rb) = (a["resets_at"].as_f64(), b["resets_at"].as_f64());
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
    let at = |w: &Value| w["at"].as_f64().unwrap_or(0.0);
    if at(a) != at(b) {
        return pick(at(a) > at(b));
    }
    pick(a["used_percentage"].as_f64() >= b["used_percentage"].as_f64())
}

const WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
/// The fields of one window's reading.
const READING_FIELDS: [&str; 3] = ["used_percentage", "resets_at", "at"];
/// The fields of the rate-health accumulator.
const HEALTH_FIELDS: [&str; 4] = ["p5", "p7", "sum5", "sum7"];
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
    let up = w["used_percentage"].as_f64().filter(|up| *up >= 0.0)?;
    let r = &w["resets_at"];
    let latest = now + window_s(k) + AHEAD_MARGIN_S;
    if !r.is_null() && !r.as_f64().is_some_and(|r| r <= latest) {
        return None;
    }
    let mut w = w.clone();
    if up > 100.0 {
        w["used_percentage"] = json!(100);
    }
    Some(w)
}

/// `rl` (a rate_limits object, or anything else) with each window that cannot be real removed.
pub fn plausible_rate_limits(rl: &Value, now: f64) -> Value {
    let mut out = rl.clone();
    if let Value::Object(o) = &mut out {
        o.retain(|k, w| {
            if !WINDOWS.contains(&k.as_str()) {
                return true;
            }
            let real = plausible_reading(k, w, now);
            let keep = real.is_some();
            *w = real.unwrap_or_default();
            keep
        });
    }
    out
}

/// This session's own readings stamped with `at`, and the pool's record of every session's last
/// readings with this one updated. `shared` is the pool as read (null for none), `sid` the
/// session's id ("" for none: the readings stay unstamped and nothing is recorded).
pub fn stamp_readings(
    mine: &Value,
    shared: &Value,
    sid: &str,
    now: f64,
) -> (Value, Map<String, Value>) {
    let mut stamped = mine.as_object().cloned().unwrap_or_default();
    let mut sessions = shared["sessions"].as_object().cloned().unwrap_or_default();
    sessions.retain(|_, s| {
        s["seen"]
            .as_f64()
            .is_some_and(|seen| seen >= now - SESSION_KEEP_S)
    });
    if sid.is_empty() {
        return (Value::Object(stamped), sessions);
    }
    let key = short_hash(sid);
    let prev = sessions.get(&key).cloned().unwrap_or_default();
    // How much later the pool's window resets than this session's.
    let pool_ahead = |k: &str| {
        let (pooled, own) = (&shared[k], &mine[k]);
        if !is_reading(pooled) || !is_reading(own) {
            return None;
        }
        Some(pooled["resets_at"].as_f64()? - own["resets_at"].as_f64()?)
    };
    let stale = pool_ahead("five_hour").is_some_and(|s| s > SAME_WINDOW_S);
    // When the session was last seen, renewed once a day, so the pool is not rewritten on every
    // render.
    let seen = prev["seen"].as_f64();
    let seen = seen.filter(|s| (now - 86400.0..=now).contains(s));
    let mut record = Map::new();
    record.insert("seen".into(), num(seen.unwrap_or(now)));
    for k in WINDOWS {
        let w = &mine[k];
        if !is_reading(w) {
            continue;
        }
        let p = &prev[k];
        // As numbers: the reading comes as the payload wrote it, 5 or 5.0, and the record as the
        // file has it.
        let same = ["used_percentage", "resets_at"]
            .iter()
            .all(|f| p[*f].as_f64() == w[*f].as_f64());
        // Seen for the first time below what the pool holds for the same window: an idle chat with
        // old numbers, not a reset (a reset shows as a change in a session the pool already knows).
        // Only a pool that keeps `at` can tell.
        let pooled = &shared[k];
        let behind = p.is_null()
            && pooled["at"].as_f64().is_some_and(|a| a > 0.0)
            && pool_ahead(k).is_some_and(|s| s.abs() <= SAME_WINDOW_S)
            && w["used_percentage"].as_f64() < pooled["used_percentage"].as_f64();
        let at = if stale || behind {
            0.0
        } else {
            p["at"].as_f64().filter(|_| same).unwrap_or(now)
        };
        let mut entry = Map::new();
        for f in ["used_percentage", "resets_at"] {
            if let Some(v) = w.get(f) {
                entry.insert(f.into(), v.clone());
            }
        }
        entry.insert("at".into(), num(at));
        record.insert(k.into(), Value::Object(carry(p, &entry, &READING_FIELDS)));
        stamped.insert(k.into(), Value::Object(entry));
    }
    // A window the payload left out keeps its last record: without it the same old reading, sent
    // again later, would look like a change and win over a newer one of another session.
    let record = carry(&prev, &record, &["seen"]);
    sessions.insert(key, Value::Object(record));
    (Value::Object(stamped), sessions)
}

/// This session's rate_limits merged with the shared ones.
pub fn merge_rate_limits(mine: &Value, shared: &Value, now: f64) -> Map<String, Value> {
    let mut out = mine.as_object().cloned().unwrap_or_default();
    for k in WINDOWS {
        match fresher_window(&mine[k], &shared[k], now) {
            Some(w) => {
                out.insert(k.into(), w);
            }
            None => {
                out.shift_remove(k);
            }
        }
    }
    out
}

// --- The account's shared rate file ----------------------------------------------------------
// The pool and the rate-health accumulator live in one file per account, `{ v, pool, health }`
// plus any field a newer version added. Every render reads it without a lock and draws the merge
// of the pool with its own readings; only a render that changes something hands over an update,
// through `Host::update_shared`, which a host shared by several processes applies later, under one
// cross-process lock, so a reading or a climb another process wrote in between is merged, never
// lost. The pool merge and the accumulator's update are one step, run on the file as read and again
// on the file under the lock.
//
// A file with a higher version is read but never written, and fields this version does not know
// are kept at every level: in the file, the pool, a window, a session's record and the accumulator.

/// The shared file's format version this build writes.
const SHARED_V: f64 = 1.0;

/// The start of the shared rate file's name.
const SHARED_RATES_PREFIX: &str = "claude-game-bar-ratelimits-";

/// The account's shared rate file: `claude-game-bar-ratelimits-<key>.json`, or `-global.json` when
/// the account is not known.
pub fn shared_rates_file_name(key: Option<&str>) -> String {
    format!("{SHARED_RATES_PREFIX}{}.json", key.unwrap_or("global"))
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
    /// This session's readings for the pool; None when the pool is not shared.
    pool: Option<PoolInput>,
}

impl SharedRates {
    /// Reads the account's file, or the one `GAMEBAR_RATELIMITS` names for every account. The
    /// account is looked up only for a file named by it, and the render keeps what is opened here,
    /// so one frame reads Claude Code's config file at most once.
    fn open<H: Host + ?Sized>(host: &mut H) -> Result<SharedRates, String> {
        let file = match rates_file_set(host) {
            Some(set) => set,
            None => {
                let name = shared_rates_file_name(account_key(host)?.as_deref());
                let rt = runtime_dir(host);
                host.paths().join(&[&rt, &name])
            }
        };
        let text = host
            .read_shared(&file)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        Ok(SharedRates {
            file,
            text,
            pool: None,
        })
    }
}

/// This session's readings, as the pool merges them.
struct PoolInput {
    mine: Value,
    sid: String,
    now: f64,
}

/// What the accumulator's update needs: the times its two readings were taken at, and the session's
/// own rate limits (used when the pool is not shared).
struct HealthInput {
    now5: f64,
    now7: f64,
    own: Value,
}

/// The shared file as parsed.
struct Parsed {
    /// False for a file of a newer version: read, never written.
    writable: bool,
    /// The file is there but is not one of this format: it does not parse, or names no version.
    unreadable: bool,
    /// An object, or null when the file holds none.
    pool: Value,
    /// An object, or null when the file holds none.
    health: Value,
    /// Top-level fields this version does not know, kept as they are.
    rest: Vec<(String, Value)>,
}

fn parse_shared(text: Option<&str>) -> Parsed {
    let part = |v: Option<&Value>| v.filter(|v| v.is_object()).cloned().unwrap_or_default();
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
    match parse(text) {
        Some(Value::Object(o)) if o.contains_key("v") => {
            p.writable = !o["v"].as_f64().is_some_and(|v| v > SHARED_V);
            p.pool = part(o.get("pool"));
            p.health = part(o.get("health"));
            p.rest = o
                .into_iter()
                .filter(|(k, _)| !matches!(k.as_str(), "v" | "pool" | "health"))
                .collect();
        }
        _ => p.unreadable = true,
    }
    p
}

/// The pool `as_read` merged with this session's readings: the merged rate limits, and the pool to
/// write when anything in it changed.
fn merge_pool(as_read: &Value, input: &PoolInput) -> (Value, Option<Value>) {
    let now = input.now;
    // Readings that cannot be real: this session's are not pooled, the pool's are dropped and the
    // file is written without them.
    let shared = plausible_rate_limits(as_read, now);
    let mine = plausible_rate_limits(&input.mine, now);
    let (stamped, sessions) = stamp_readings(&mine, &shared, &input.sid, now);
    let merged = merge_rate_limits(&stamped, &shared, now);
    // The pool keeps the freshest reading of each window and each session's last readings; it is
    // written only when something in it changed.
    let mut out = Map::new();
    for k in WINDOWS {
        if let Some(Value::Object(w)) = merged.get(k) {
            out.insert(k.into(), carry(&as_read[k], w, &READING_FIELDS).into());
        }
    }
    out.insert("sessions".into(), Value::Object(sessions));
    let changed = ["five_hour", "seven_day", "sessions"]
        .iter()
        .any(|k| out.get(*k).map(stringify) != as_read.get(*k).map(stringify));
    if !changed {
        return (Value::Object(merged), None);
    }
    for (k, v) in as_read.as_object().into_iter().flatten() {
        if !WINDOWS.contains(&k.as_str()) {
            out.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    (Value::Object(merged), Some(Value::Object(out)))
}

/// One render's update of the shared file, pure so it runs again on the file read under the lock.
struct Step {
    pool: Option<PoolInput>,
    health: Option<HealthInput>,
    /// The answer to the keep-or-replace question `Outcome::unread` asked: the file that does not
    /// parse has been so for long enough to be replaced.
    replace: bool,
}

struct Outcome {
    headroom: Option<f64>,
    /// The file's new text; None when nothing changed or it must not be written.
    write: Option<String>,
    /// The file does not parse: ask whether to keep it for now.
    unread: bool,
}

impl SharedUpdate for Step {
    fn apply(&self, current: Option<&[u8]>, may_replace: bool) -> Updated {
        let text = current.map(String::from_utf8_lossy);
        // A file that stopped parsing since the render read it was never asked about, so it is
        // replaced only when the host has seen it broken for long enough.
        let replace = self.replace || may_replace;
        let out = self.run(text.as_deref(), replace);
        match out.write {
            Some(text) => Updated::Write(text.into_bytes()),
            None if out.unread && !replace => Updated::Later,
            None => Updated::Same,
        }
    }
}

impl Step {
    /// The step on the file's text; `replace`: a file that does not parse is written over.
    fn run(&self, text: Option<&str>, replace: bool) -> Outcome {
        let doc = parse_shared(text);
        let (merged, new_pool) = match &self.pool {
            Some(input) => {
                let (m, p) = merge_pool(&doc.pool, input);
                (Some(m), p)
            }
            None => (None, None),
        };
        let mut out = Outcome {
            headroom: None,
            write: None,
            unread: doc.unreadable,
        };
        let mut new_health = None;
        if let Some(input) = &self.health {
            // The accumulator follows the merged readings, the ones every session draws.
            let rl = merged.as_ref().unwrap_or(&input.own);
            let p5 = reading_pct("five_hour", rl, input.now5);
            let p7 = reading_pct("seven_day", rl, input.now7);
            if p5.is_some() || p7.is_some() {
                let prev = &doc.health;
                let (headroom, mut state) = rate_headroom(prev, p5, p7);
                // A window whose reading was dropped keeps the last real one, so the next real
                // reading's climb is still counted.
                for (p, k, cur) in [("p5", "five_hour", p5), ("p7", "seven_day", p7)] {
                    if cur.is_none() && is_reading(&rl[k]) && prev[p].is_number() {
                        state.insert(p.into(), prev[p].clone());
                    }
                }
                let state = Value::Object(carry(prev, &state, &HEALTH_FIELDS));
                if stringify(&state) != stringify(prev) {
                    new_health = Some(state);
                }
                out.headroom = Some(headroom);
            }
        }
        // A file that does not parse right now is left alone for a while, since writing over it
        // would restart the learned sums.
        let blocked = !doc.writable || (doc.unreadable && !replace);
        if blocked || (new_pool.is_none() && new_health.is_none()) {
            return out;
        }
        let mut file = Map::from_iter([("v".to_owned(), num(SHARED_V))]);
        let parts = [
            ("pool", new_pool.unwrap_or(doc.pool)),
            ("health", new_health.unwrap_or(doc.health)),
        ];
        for (k, part) in parts {
            if part.is_object() {
                file.insert(k.into(), part);
            }
        }
        file.extend(doc.rest);
        out.write = Some(stringify(&Value::Object(file)));
        out
    }
}

/// Reads the account's shared rate file without the lock and merges this
/// session's readings with its pool. Returns the merged rate limits, and the file as read, which
/// `rate_health_value` writes back once when anything in it changed.
pub fn sync_rate_limits<H: Host + ?Sized>(
    host: &mut H,
    mine: &Value,
    sid: &str,
) -> Result<(Value, SharedRates), String> {
    let now = wall_clock(host)? / 1000.0;
    let mut rates = SharedRates::open(host)?;
    let doc = parse_shared(rates.text.as_deref());
    let input = PoolInput {
        mine: mine.clone(),
        sid: sid.to_owned(),
        now,
    };
    let (merged, _) = merge_pool(&doc.pool, &input);
    rates.pool = Some(input);
    Ok((merged, rates))
}
