// Rate limits: the rate-based mugshot health, and the account-wide rate limits pooled across
// sessions.

import { createHash } from "node:crypto";
import { existsSync, statSync } from "node:fs";
import path from "node:path";
import { runtimeDir, writeAtomic, readLearned, oldStateFile, FILE_PREFIX, OLD_FILE_PREFIX } from "../platform/runtime.js";
import { envGet } from "../platform/env.js";
import { accountKey } from "../platform/account.js";
import { observe, stateFile, wallClock } from "../platform/record.js";

// The account-wide files, one per Claude account (src/platform/account.js): <name>_<key>.json, or
// <name>_global.json, the one file every account shared before accounts were told apart, when the
// account is not known.
export const accountFileName = (name, key) => `${FILE_PREFIX}${name}_${key || "global"}.json`;

// --- Rate-based mugshot health -------------------------------------------------------------
// Health = distance to the FIRST rate-limit wall, in units of the 5h budget. Anthropic exposes
// only used_percentage per window (no caps, no absolutes), but we don't need them: the ratio of
// how fast the two percentages climb IS the ratio of their caps.
//
//   the same usage is a bigger %-step of the smaller cap, so   k = d(p5)/d(p7) = cap7d / cap5h
//
// k is a stable property of the plan (not of how hard you're working), so summing positive
// per-sample deltas converges on it within a few measurements — and summing only positive steps
// is reset-robust (a window rollover is a negative step we skip; the positive climbs already sum
// to total consumption). With cap5h normalised to 100 "health points", the 7d window holds
// k*100, so remaining 7d budget in 5h-units is (100 - p7) * k. Health is the nearer wall:
//
//   rem5 = 100 - p5 ,  rem7 = 100 - p7
//   health = rem5 === 0 || rem7 === 0  ? 0                      // either wall hit -> death
//          : k known                   ? min( rem7 * k , rem5 ) // nearer wall in 5h-units
//          :                             rem5                   // k unknown -> 5h only
//
// This DECLINES as you consume (p rises) and is flat when idle — it depends on how much budget
// is gone, not how fast it went, which is the intuitive "distance to the wall". Until enough 7d
// signal is seen, k is UNKNOWN and we fall back to the 5h clip alone: guessing k=1 would wrongly
// penalise the long window during cold start. The one exception is death — if 7d (or 5h) is fully
// exhausted (rem == 0) you're dead regardless of k: "die Monday, heal Sunday".
const K_MIN_SIGNAL = 1.0;        // percentage-points of 7d movement before the cap ratio is trusted
// k = cap7d / cap5h is physically >= 1: the weekly allowance must exceed a single 5h session's,
// else the 7d cap would never bind. So K_LO is a HARD physical floor, not just noise-clamping.
// Enforcing it also masks a structural flaw in the gross-sum estimator: 5h resets ~33x more often
// than 7d, and each reset that straddles two samples drops the new window's initial climb as a
// skipped negative delta -> sum5 is systematically deflated -> raw ratio can fall below 1 (observed
// 489/1469 = 0.33), which the floor corrects back to a conservative min(rem7, rem5).
// See docs/ideation/2026-07-11-cap-ratio-accumulator-fix.md for the estimator redesign (paired
// instantaneous deltas + EWMA/median, decay/TTL, atomic writes).
const K_LO = 1.0, K_HI = 100;    // clamp the cap-ratio estimate; K_LO is a physical floor (k >= 1)

// Pure: prev { p5, p7, sum5, sum7 } | null (last percents + accumulated positive deltas),
// cur { p5, p7 } (percents 0..100 or null). Returns headroom (0..100) + the state to persist.
export function rateHeadroom(prev, cur) {
  // Accumulate positive per-sample deltas of each window's used%. Their ratio is the cap ratio.
  let sum5 = (prev && prev.sum5) || 0;
  let sum7 = (prev && prev.sum7) || 0;
  if (prev && prev.p5 != null && cur.p5 != null) { const d = cur.p5 - prev.p5; if (d > 0) sum5 += d; }
  if (prev && prev.p7 != null && cur.p7 != null) { const d = cur.p7 - prev.p7; if (d > 0) sum7 += d; }

  // Plain distance-to-wall per window (cap5h normalised to 100 health points).
  const rem5 = cur.p5 != null ? 100 - cur.p5 : 100;
  const rem7 = cur.p7 != null ? 100 - cur.p7 : 100;

  // k = how many times faster 5h% climbs than 7d% = cap7d / cap5h. "Known" only once there's
  // enough 7d signal AND some 5h movement; clamp the estimate against early-sample noise.
  const known = sum7 >= K_MIN_SIGNAL && sum5 > 0;
  const k = known ? Math.max(K_LO, Math.min(K_HI, sum5 / sum7)) : 1;

  // Either wall exhausted -> death. Else: ratio known -> nearer wall in 5h-units; ratio unknown
  // -> 5h clip alone (don't penalise the long window before k is measured).
  let headroom;
  if (rem5 === 0 || rem7 === 0) headroom = 0;
  else if (known) headroom = Math.min(rem7 * k, rem5);
  else headroom = rem5;
  headroom = Math.max(0, Math.min(100, headroom));

  return { headroom, state: { p5: cur.p5, p7: cur.p7, sum5, sum7 } };
}

// How long a health file that is there but cannot be read or parsed is left alone before it is
// replaced: long enough to outlast a write of another process in flight, short enough that a file
// left broken heals within a minute.
const UNREAD_KEEP_MS = 60 * 1000;
const keepUnread = (file) => {
  return observe("ratehealth.unread", () => {
    try { return Date.now() - statSync(file).mtimeMs < UNREAD_KEEP_MS; } catch { return false; }
  });
};

// I/O wrapper: pull the rate-limit percentages from the payload, fold the persisted accumulator
// through rateHeadroom, persist it, return the headroom (or null when there are no rate limits
// -> hpRow uses its context fallback).
export function rateHealthValue(data, env = process.env) {
  const rl = data.rate_limits || {};
  // Throw-proof extraction: this runs on the render hot path and main() has no top-level catch,
  // so a malformed payload (e.g. a non-object window) must never blank the HUD. Numbers only.
  // The accumulator is the account's, shared like the pool: a reading that cannot be real stays
  // out of it too (#124), also when sharing is off (GAMEBAR_RATELIMITS_SHARE=0).
  const pct = (k) => { const w = plausibleReading(k, rl[k]); return w ? w.used_percentage : null; };
  const cur = { p5: pct("five_hour"), p7: pct("seven_day") };
  if (cur.p5 == null && cur.p7 == null) return null; // no rate limits -> context fallback
  // Rate limits (and therefore the cap ratio k) are ACCOUNT-wide, not per-session: every session
  // samples the same used_percentage. A per-session accumulator made each session re-learn k from
  // scratch and almost always stall at k=1 (7d moves <1pp per session), so identical accounts
  // showed different health. One global file -> one shared k -> identical health everywhere, and
  // it captures movement that happened while any given session wasn't sampling. One file per
  // Claude account, since k is a property of the account's plan.
  // An account's first file starts from the shared one (the k learned before accounts were told
  // apart), and a release before 1.0.0 kept that under the old name; each is read until the newer
  // one exists.
  const key = accountKey(env);
  const file = path.join(runtimeDir(), accountFileName("ratehealth", key));
  const globalFile = path.join(runtimeDir(), accountFileName("ratehealth", null));
  const oldGlobal = () => oldStateFile(`${OLD_FILE_PREFIX}ratehealth_global.json`);
  stateFile(file);
  const { text: raw, old } = readLearned(file, () => {
    const from = key && existsSync(globalFile) ? globalFile : oldGlobal();
    stateFile(from);
    return from;
  });
  let prev = null;
  try { prev = JSON.parse(raw); } catch { /* no accumulator yet, or one that cannot be read now */ }
  if (prev !== null && (typeof prev !== "object" || Array.isArray(prev))) prev = null;
  const { headroom, state } = rateHeadroom(prev, cur);
  // A window whose reading was dropped keeps the last real one, so the next real reading's climb
  // is still counted.
  for (const [p, k] of [["p5", "five_hour"], ["p7", "seven_day"]]) {
    if (cur[p] == null && isReading(rl[k]) && prev && typeof prev[p] === "number") state[p] = prev[p];
  }
  // Every session of the account (and a second installation's daemon) reads and writes this file.
  // A write is atomic, so no reader sees half of one; and a file that is there but cannot be read or
  // parsed right now is left alone, since writing over it would restart the learned sums from
  // nothing. Only a file that has stayed unreadable for a while is replaced (#56).
  const text = JSON.stringify(state);
  if ((old || text !== raw) && (prev !== null || !keepUnread(file))) {
    try { writeAtomic(file, text); } catch { /* ignore: the next render retries */ }
  }
  return headroom;
}

// --- Account-wide rate limits, shared across sessions --------------------------------------
// Rate limits belong to the ACCOUNT, but Claude Code only refreshes a session's copy when that
// session itself talks to the API. An idle chat kept showing its last numbers (12% on the 7-day
// bar) while another chat was already at 16%. So every render pools what it sees into one
// shared file and renders the freshest reading any session has seen.
//
// A window is identified by its resets_at. Per window: a later resets_at wins (a new window
// started), an earlier one is stale. Within one window usage only rises, EXCEPT when the account's
// usage is reset by hand (the user's admin grants it back): the percentage then drops while
// resets_at stays. So each reading carries `at`, when the session that reported it last saw its
// own reading change (a session's reading changes only when it talks to the API), and within one
// window the reading that changed last wins; without `at` on either side, the higher one does.
// A session whose 5-hour window is older than the pool's has not talked to the API since that
// window started: its readings are stale, whatever they say (`at` 0).
//
// A reading whose window has already reset (resets_at in the past) is stale whatever its
// percentage, and a reading that names its window beats one that does not: a reading without
// resets_at cannot be placed, and once it was pooled with a higher percentage it used to win
// every later merge, hiding the live window's reset time.
const SAME_WINDOW_S = 60; // resets_at readings this close are the same window (rounding jitter)

// Pure: the fresher of two readings of one window, { used_percentage, resets_at } | null.
// `now` is in seconds, like resets_at.
export function fresherWindow(a, b, now = Date.now() / 1000) {
  const ok = (w) => w && typeof w === "object" && typeof w.used_percentage === "number";
  if (!ok(a)) return ok(b) ? b : null;
  if (!ok(b)) return a;
  const ra = typeof a.resets_at === "number" ? a.resets_at : null;
  const rb = typeof b.resets_at === "number" ? b.resets_at : null;
  const overA = ra !== null && ra <= now, overB = rb !== null && rb <= now;
  if (overA !== overB) return overA ? b : a; // a window that has reset is stale
  if ((ra === null) !== (rb === null)) return ra === null ? b : a; // a known window beats an unknown one
  if (ra !== null && rb !== null && Math.abs(ra - rb) > SAME_WINDOW_S) return ra > rb ? a : b; // newer window
  // Same window (or both unknown): the reading that changed last, else the higher one.
  const ta = typeof a.at === "number" ? a.at : 0, tb = typeof b.at === "number" ? b.at : 0;
  if (ta !== tb) return ta > tb ? a : b;
  return b.used_percentage > a.used_percentage ? b : a;
}

const WINDOWS = ["five_hour", "seven_day"];
const SESSION_KEEP_S = 8 * 86400; // a session not seen for longer is forgotten by the pool
const isReading = (w) => w && typeof w === "object" && typeof w.used_percentage === "number";

// A reading that cannot be real never enters the pool, and one already in it is dropped (#124):
// the pool lets the reading that changed last win, so one made-up reading (a scratch render with a
// resets_at in the year 2255) overrode every real session's and showed `999d` on every bar of the
// account. A window resets at most its own length from now (plus a margin for clock skew), and a
// percentage is a finite number not below 0. Above 100 is kept as 100, not dropped: it can only
// mean the limit is reached, and dropping it would hide exactly that (the dead mugshot). A reading
// whose window has already reset is real, only old; fresherWindow handles it.
const WINDOW_S = { five_hour: 5 * 3600, seven_day: 7 * 86400 };
const AHEAD_MARGIN_S = 3600;
export function plausibleReading(k, w, now = wallClock() / 1000) {
  if (!isReading(w) || !Number.isFinite(w.used_percentage) || w.used_percentage < 0) return null;
  const r = w.resets_at;
  if (r != null && (typeof r !== "number" || !Number.isFinite(r) || r > now + WINDOW_S[k] + AHEAD_MARGIN_S)) return null;
  return w.used_percentage > 100 ? { ...w, used_percentage: 100 } : w;
}

// Pure: `rl` (a rate_limits object, or null) with each window that cannot be real removed.
export function plausibleRateLimits(rl, now = Date.now() / 1000) {
  if (!rl || typeof rl !== "object") return rl;
  const out = { ...rl };
  for (const k of WINDOWS) {
    if (!(k in out)) continue;
    const w = plausibleReading(k, out[k], now);
    if (w) out[k] = w; else delete out[k];
  }
  return out;
}
const sessionKey = (sid) => createHash("sha256").update(String(sid)).digest("hex").slice(0, 12);

// Pure: this session's own readings stamped with `at` (see above), and the pool's record of every
// session's last readings with this one updated. `shared` is the pool as read (null for none),
// `sid` the session's id (none: the readings stay unstamped and nothing is recorded).
export function stampReadings(mine, shared, sid, now = Date.now() / 1000) {
  const own = mine && typeof mine === "object" ? mine : {};
  const sessions = shared && typeof shared.sessions === "object" && shared.sessions ? { ...shared.sessions } : {};
  for (const [k, s] of Object.entries(sessions)) if (!s || !(s.seen >= now - SESSION_KEEP_S)) delete sessions[k];
  if (!sid) return { stamped: own, sessions };
  const key = sessionKey(sid);
  const prev = sessions[key] || {};
  const pooled5 = shared && shared.five_hour;
  const stale = isReading(own.five_hour) && isReading(pooled5) && typeof own.five_hour.resets_at === "number"
    && typeof pooled5.resets_at === "number" && pooled5.resets_at - own.five_hour.resets_at > SAME_WINDOW_S;
  // When the session was last seen, renewed once a day, so the pool is not rewritten on every render.
  const seen = typeof prev.seen === "number" && prev.seen >= now - 86400 && prev.seen <= now ? prev.seen : now;
  const stamped = { ...own }, record = { seen };
  for (const k of WINDOWS) {
    const w = own[k];
    if (!isReading(w)) continue;
    const p = prev[k];
    const same = p && p.used_percentage === w.used_percentage && p.resets_at === w.resets_at;
    // Seen for the first time below what the pool holds for the same window: an idle chat with old
    // numbers, not a reset (a reset shows as a change in a session the pool already knows). Only a
    // pool that keeps `at` can tell; an older pool's reading is beaten by a fresh one.
    const pooled = shared && shared[k];
    const behind = !p && isReading(pooled) && typeof pooled.at === "number" && pooled.at > 0
      && typeof w.resets_at === "number" && typeof pooled.resets_at === "number"
      && Math.abs(pooled.resets_at - w.resets_at) <= SAME_WINDOW_S && w.used_percentage < pooled.used_percentage;
    const at = stale || behind ? 0 : same && typeof p.at === "number" ? p.at : now;
    stamped[k] = { used_percentage: w.used_percentage, resets_at: w.resets_at, at };
    record[k] = stamped[k];
  }
  sessions[key] = record;
  return { stamped, sessions };
}

// Pure: merge this session's rate_limits with the shared ones; returns the merged object.
export function mergeRateLimits(mine, shared, now = Date.now() / 1000) {
  const out = { ...(mine && typeof mine === "object" ? mine : {}) };
  for (const k of WINDOWS) {
    const w = fresherWindow(out[k], shared && shared[k], now);
    if (w) out[k] = w; else delete out[k];
  }
  return out;
}

// The pool: one file per Claude account. An account's pool starts empty rather than from the shared
// file, which may hold another account's readings. Without a known account it is the shared file,
// and where a release before 1.0.0 kept that. GAMEBAR_RATELIMITS names one file for every account.
function rateLimitsFiles(env) {
  const set = envGet("RATELIMITS", env);
  if (set) return { file: set, oldFileOf: null };
  const key = accountKey(env);
  const file = path.join(runtimeDir(), accountFileName("ratelimits", key));
  return { file, oldFileOf: key ? null : () => oldStateFile(`${OLD_FILE_PREFIX}ratelimits_global.json`) };
}

// I/O wrapper: read the shared snapshot, merge, write it back if anything got fresher.
// Throw-proof: the render path has no top-level catch, so failures keep the session's own.
export function syncRateLimits(mine, env, sid = null, now = wallClock() / 1000) {
  const { file, oldFileOf } = rateLimitsFiles(env);
  stateFile(file);
  const { text, old } = readLearned(file, oldFileOf && (() => { const f = oldFileOf(); stateFile(f); return f; }));
  let shared = null;
  try { shared = JSON.parse(text); } catch { /* first reading */ }
  if (!shared || typeof shared !== "object" || Array.isArray(shared)) shared = null;
  // Readings that cannot be real: this session's are not pooled, the pool's are dropped (#124) and
  // the file is written without them.
  const asRead = shared;
  shared = plausibleRateLimits(shared, now);
  mine = plausibleRateLimits(mine, now);
  const { stamped, sessions } = stampReadings(mine, shared, sid, now);
  const merged = mergeRateLimits(stamped, shared, now);
  // The pool: the freshest reading of each window, and each session's last readings; written only
  // when something in it changed.
  const pick = (o) => ({ five_hour: o && o.five_hour, seven_day: o && o.seven_day });
  const changed = JSON.stringify(pick(merged)) !== JSON.stringify(pick(asRead))
    || JSON.stringify(sessions) !== JSON.stringify((asRead && asRead.sessions) || {});
  if (old || changed) {
    try { // atomic: concurrent sessions never read a half-written file
      writeAtomic(file, JSON.stringify({ ...pick(merged), sessions }));
    } catch { /* ignore: next render retries */ }
  }
  return merged;
}
