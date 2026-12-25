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
// k is a stable property of the plan, so the climbs of both windows are summed and k is the ratio of
// the sums. The two climbs must come from the same use. So a step goes from one pair of readings to
// the next, each pair told by one session at once: the pool may put together windows seen at different
// times. It counts only when neither window was reset in between. In a step over a reset
// part of the climb is lost with the old window, and the 5h window resets up to 33 times as often as
// the 7d one, so counting such steps makes k too small. With cap5h normalised to 100 health points
// the 7d window holds k*100, so the remaining 7d budget in 5h units is (100 - p7) * k.
//
// The sums start with a typical k that weighs as much as one seen point of the 7d window, and they
// are halved from time to time, so after a change of the plan the old one fades with use: half of it
// with each quarter to half of a 7d window used. A fully exhausted window kills whatever k is.

/// The cap ratio assumed before anything is seen: a guess near what two real accounts showed, 6.0
/// and 7.4, learned in a way that reads somewhat low.
const K_START: f64 = 6.0;
/// How much the assumption weighs, in percentage points of 7d movement.
const START_POINTS: f64 = 1.0;
/// Percentage points of 7d movement at which both sums are halved.
const HALVE_AT: f64 = 50.0;
/// The clamp of the cap-ratio estimate. k = cap7d / cap5h is physically >= 1: the weekly allowance
/// exceeds one 5h session's.
const K_LO: f64 = 1.0;
const K_HI: f64 = 100.0;

/// One window's reading: the percentage used, and when the window resets if that is known.
#[derive(Clone, Copy)]
pub struct Used {
    pub pct: f64,
    pub resets_at: Option<f64>,
}

/// Are the two readings of one window, as far as their reset times tell?
fn same_window(a: Used, b: Used) -> bool {
    match (a.resets_at, b.resets_at) {
        (Some(a), Some(b)) => (a - b).abs() <= SAME_WINDOW_S,
        _ => true,
    }
}

/// How far a window climbed from one reading to the next, or None when that cannot be told: the
/// window was reset in between, or it is full, where use goes on but the percentage does not. When
/// a reset time is not known, only a drop tells of a reset.
fn climb(from: Used, to: Used) -> Option<f64> {
    (same_window(from, to) && from.pct <= to.pct && to.pct < 100.0).then_some(to.pct - from.pct)
}

/// The learned sums of the 5h and the 7d climbs. Sums that this never leaves behind, in a new or a
/// damaged accumulator, are replaced by the assumed ones.
fn learned_sums(state: &Value) -> (f64, f64) {
    let sum = |k: &str| state[k].as_f64().filter(|s| *s > 0.0);
    sum("sum5")
        .zip(sum("sum7").filter(|s| (START_POINTS..HALVE_AT).contains(s)))
        .unwrap_or((START_POINTS * K_START, START_POINTS))
}

/// The accumulator `{ p5, p7, r5, r7, sum5, sum7 }` (the last percents, when their windows reset, and
/// the summed climbs) after a session told `five` and `seven` at once. `prev` is the one before, or
/// null.
pub fn learn_ratio(prev: &Value, five: Used, seven: Used) -> Map<String, Value> {
    let step = |pct: &str, resets_at: &str, to: Used| {
        let from = Used {
            pct: prev[pct].as_f64().filter(|p| (0.0..=100.0).contains(p))?,
            resets_at: prev[resets_at].as_f64(),
        };
        climb(from, to)
    };
    let (mut sum5, mut sum7) = learned_sums(prev);
    if let (Some(d5), Some(d7)) = (step("p5", "r5", five), step("p7", "r7", seven)) {
        sum5 += d5;
        sum7 += d7;
        while sum7 >= HALVE_AT {
            sum5 /= 2.0;
            sum7 /= 2.0;
        }
    }
    let resets_at = |w: Used| w.resets_at.map_or(Value::Null, num);
    Map::from_iter([
        ("p5".to_owned(), num(five.pct)),
        ("p7".to_owned(), num(seven.pct)),
        ("r5".to_owned(), resets_at(five)),
        ("r7".to_owned(), resets_at(seven)),
        ("sum5".to_owned(), num(sum5)),
        ("sum7".to_owned(), num(sum7)),
    ])
}

/// The headroom (0..100) by what the accumulator `state` has learned. A window that is not known
/// counts as unused.
pub fn rate_headroom(state: &Value, five: Option<Used>, seven: Option<Used>) -> f64 {
    let (sum5, sum7) = learned_sums(state);
    let k = (sum5 / sum7).clamp(K_LO, K_HI);
    let left = |w: Option<Used>| 100.0 - w.map_or(0.0, |w| w.pct);
    left(five).min(left(seven) * k).clamp(0.0, 100.0)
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

/// A window's reading when it can be real.
fn reading(k: &str, rl: &Value, now: f64) -> Option<Used> {
    let w = plausible_reading(k, &rl[k], now)?;
    Some(Used {
        pct: w["used_percentage"].as_f64()?,
        resets_at: w["resets_at"].as_f64(),
    })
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
    // cannot be real stays out of it too.
    let now5 = wall_clock(host)? / 1000.0;
    let five = reading("five_hour", rl, now5);
    let now7 = wall_clock(host)? / 1000.0;
    let seven = reading("seven_day", rl, now7);
    let health = five.is_some() || seven.is_some();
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
const HEALTH_FIELDS: [&str; 6] = ["p5", "p7", "r5", "r7", "sum5", "sum7"];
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

/// The reading as far as it can be real, or None when its percentage cannot: a percentage is a
/// finite number not below 0, and above 100 it is kept as 100, since it can only mean the limit is
/// reached. A window resets at most its own length from now (plus a margin for clock skew); a
/// reset time later than that is dropped and the percentage kept, so in the pool any reading that
/// names its window beats it. A reading whose window has already reset is real, only old;
/// `fresher_window` handles it.
pub fn plausible_reading(k: &str, w: &Value, now: f64) -> Option<Value> {
    let up = w["used_percentage"].as_f64().filter(|up| *up >= 0.0)?;
    let mut w = w.clone();
    if up > 100.0 {
        w["used_percentage"] = json!(100);
    }
    let latest = now + window_s(k) + AHEAD_MARGIN_S;
    if !w["resets_at"].as_f64().is_some_and(|r| r <= latest)
        && let Value::Object(w) = &mut w
    {
        w.shift_remove("resets_at");
    }
    Some(w)
}

/// `rl` (a rate_limits object, or anything else) with what cannot be real removed.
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
pub const SHARED_RATES_PREFIX: &str = "claude-game-bar-ratelimits-";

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
    // What cannot be real is neither pooled nor kept in the file.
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
            // The headroom is of the merged readings, the ones every session draws.
            let rl = merged.as_ref().unwrap_or(&input.own);
            let five = reading("five_hour", rl, input.now5);
            let seven = reading("seven_day", rl, input.now7);
            if five.is_some() || seven.is_some() {
                let prev = &doc.health;
                // The session's own pair teaches the ratio when it is what the pool holds now.
                let own = self.pool.as_ref().map_or(&input.own, |p| &p.mine);
                let told = |k: &str, now: f64, pooled: Option<Used>| {
                    let own = reading(k, own, now)?;
                    pooled.filter(|p| p.pct == own.pct && same_window(*p, own))
                };
                if let (Some(five), Some(seven)) = (
                    told("five_hour", input.now5, five),
                    told("seven_day", input.now7, seven),
                ) {
                    let state = learn_ratio(prev, five, seven);
                    let state = Value::Object(carry(prev, &state, &HEALTH_FIELDS));
                    if stringify(&state) != stringify(prev) {
                        new_health = Some(state);
                    }
                }
                let state = new_health.as_ref().unwrap_or(prev);
                out.headroom = Some(rate_headroom(state, five, seven));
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
