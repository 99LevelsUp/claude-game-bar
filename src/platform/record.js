// The recorder: capture mode and its replay. Off unless GAMEBAR_CAPTURE names a directory; then
// every render (renderSessionWith, src/render-core.js) writes one case into that directory: what
// the render read from outside and what it drew, so the render can be drawn again from the case
// alone (replayCase), here or by another renderer.
//
// A case is a directory:
//   case.json      what the render was given and read:
//                    now, tick (floor of now), utcOffset (seconds east of UTC at now), platform
//                    env        the variables the render read, of the forwarded set and the bar's
//                               own settings (GAMEBAR_*, the old names), never any other one;
//                               unset ones as null
//                    payload    the session JSON (null for a blank render), blank, session
//                    scripts    false (none run), "kept" (state kept between renders) or "none"
//                    warningStore  "memory" or the state file it is kept in
//                    observed   every other outside read by name, in the order made: the derived
//                               values of files outside the bar's own directories (the advisor
//                               model and time from the transcript, never its text; the account
//                               key, not .claude.json; the disk task list; the savings logs' sums),
//                               the system readings (RAM, CPU sample, disk, local time of day), the
//                               wall clock where the render reads it instead of `now`, and what the
//                               skin's scripts returned
//                    files      each state file of the bar's own directories the render touched:
//                               whether it was there before and after the render
//                    scriptState  the session's script state before and after the render
//                    tags       "scripts" and "conversations" when the skin ran a script or a
//                               conversation library
//   state/before/<root>/<path>, state/after/<root>/<path>   those state files' bytes
//   output.txt     the lines drawn, each ended by a newline
//
// Paths in the bar's own directories are written with a root in braces ({runtime}, {user},
// {package}) instead of where they were, and are expanded again at replay.
//
// The read sites call observe(), stateFile() and tag(); with no render being recorded or replayed
// each is a single test of a variable. A capture writes at most CAPTURE_CAP_BYTES into its
// directory; past that it stops writing and keeps the cases it wrote.

import {
  readFileSync, writeFileSync, mkdirSync, mkdtempSync, readdirSync, statSync, renameSync, rmSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { bothNames, envGet, FORWARDED_ENV } from "./env.js";
import { runtimeDir, userDir } from "./runtime.js";
import { PACKAGE_ROOT } from "../package-root.js";

export const CASE_VERSION = 1;
const CAPTURE_CAP_BYTES = 256 * 1024 * 1024;

// The render being recorded or replayed, or null.
let active = null;

// The value of an outside read: `read()` when nothing is recorded; recorded when capturing; the
// recorded value when replaying. A read that throws is recorded as throwing.
export function observe(name, read) {
  return active ? active.observe(name, read) : read();
}

// The wall clock (Date.now), for the reads that use it instead of the render's `now`.
export const wallClock = () => (active ? active.observe("clock.wall", Date.now) : Date.now());

// A state file of the bar's own directories that the render is about to read or write: its bytes
// before the render are kept the first time it is named.
export function stateFile(file) {
  if (active && file) active.stateFile(file);
}

// `oldFileOf` (the lazy path of a state file's old location, or null) with the old file kept as a
// state file too when it is asked for.
export const trackedOldFile = (oldFileOf) => oldFileOf && (() => { const f = oldFileOf(); stateFile(f); return f; });

// Marks the case: the skin ran a script ("scripts") or a conversation library ("conversations").
export function tag(name) {
  if (active) active.tag(name);
}

// --- Encoding --------------------------------------------------------------------------------
// JSON that keeps what plain JSON loses: Infinity, NaN and undefined (a calm reaction's exprAge is
// Infinity).
export const encode = (v, space) => JSON.stringify(v, (k, x) => {
  if (typeof x === "number" && !Number.isFinite(x)) return { $number: String(x) };
  if (x === undefined) return { $undefined: true };
  return x;
}, space);
export const decode = (text) => JSON.parse(text, (k, x) => {
  if (x && typeof x === "object" && !Array.isArray(x)) {
    const keys = Object.keys(x);
    if (keys.length === 1 && keys[0] === "$number") return Number(x.$number);
    if (keys.length === 1 && keys[0] === "$undefined") return undefined;
  }
  return x;
});
const clone = (v) => (v === undefined ? undefined : decode(encode(v)));

// --- Roots -----------------------------------------------------------------------------------
// The bar's own directories, longest first so a directory inside another (a test's user
// directory inside its runtime directory) is named by the inner one.
const rootList = (roots) => Object.entries(roots).filter(([, dir]) => typeof dir === "string" && dir)
  .sort((a, b) => b[1].length - a[1].length);
const token = (name) => `{${name}}`;

// `file` as "<root>/<path with forward slashes>", or null when it is in none of the roots.
function aliasOf(file, roots) {
  const abs = path.resolve(file);
  for (const [name, dir] of rootList(roots)) {
    const rel = path.relative(path.resolve(dir), abs);
    if (rel && !rel.startsWith("..") && !path.isAbsolute(rel)) return `${name}/${rel.split(path.sep).join("/")}`;
  }
  return null;
}
const fileOf = (alias, roots) => {
  const [name, ...rest] = alias.split("/");
  return path.join(roots[name], ...rest);
};

// Every string inside `v` with the roots written as tokens, or the tokens expanded again.
export function mapStrings(v, fn) {
  if (typeof v === "string") return fn(v);
  if (Array.isArray(v)) return v.map((x) => mapStrings(x, fn));
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [fn(k), mapStrings(x, fn)]));
  return v;
}
const aliasDeep = (v, roots) => mapStrings(v, (s) => rootList(roots).reduce((t, [name, dir]) => t.split(dir).join(token(name)), s));
const expandDeep = (v, roots) => mapStrings(v, (s) => Object.entries(roots).reduce((t, [name, dir]) => t.split(token(name)).join(dir), s));

// --- Recording -------------------------------------------------------------------------------
const FORWARDED = new Set(FORWARDED_ENV);
const CAPTURE_NAMES = new Set(bothNames("CAPTURE"));
const recordable = (k) => typeof k === "string" && !CAPTURE_NAMES.has(k)
  && (FORWARDED.has(k) || /^(GAMEBAR|DOOMBAR)_/.test(k) || k === "MUGSHOT_STATE");

const readOrNull = (file) => { try { return readFileSync(file); } catch { return null; } };

function captureRecorder(roots) {
  const observed = {};
  const files = new Map(); // alias -> { file, before }
  const tags = new Set();
  let unrestorable = 0;
  return {
    observed, files, tags, unrestorable: () => unrestorable,
    observe(name, read) {
      let v;
      try { v = read(); } catch (e) {
        (observed[name] ??= []).push({ throws: String(e && e.message ? e.message : e) });
        throw e;
      }
      (observed[name] ??= []).push({ value: clone(v) });
      return v;
    },
    stateFile(file) {
      const alias = aliasOf(file, roots);
      if (!alias) { unrestorable += 1; return; }
      if (!files.has(alias)) files.set(alias, { file, before: readOrNull(file) });
    },
    tag(name) { tags.add(name); },
  };
}

// The bytes each capture directory holds, counted once per process and kept up to date.
const used = new Map();
function bytesIn(dir) {
  let n = 0;
  let entries = [];
  try { entries = readdirSync(dir, { withFileTypes: true }); } catch { return 0; }
  for (const e of entries) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) n += bytesIn(p);
    else { try { n += statSync(p).size; } catch { /* gone */ } }
  }
  return n;
}
const usedIn = (dir) => {
  if (!used.has(dir)) used.set(dir, bytesIn(dir));
  return used.get(dir);
};

let sequence = 0;
const scriptStateOf = (scripts, roots) => (scripts && scripts.state instanceof Map
  ? aliasDeep(clone([...scripts.state.entries()]), roots) : null);

// The render with `options`, recorded into GAMEBAR_CAPTURE's directory when it is set. `render`
// draws with resolved options and returns the lines. A render being replayed is not recorded.
export function recordRender(options, render) {
  if (active) return render(options);
  const env = options.env === undefined ? process.env : options.env;
  const dir = env ? envGet("CAPTURE", env) : undefined;
  if (!dir) return render(options);
  return capture(path.resolve(dir), options, env, render);
}

function capture(dir, options, env0, render) {
  if (usedIn(dir) >= CAPTURE_CAP_BYTES) return render(options);
  let started;
  try { started = startCase(options, env0); } catch { return render(options); } // never costs the render
  const { now, env, head, roots, recorder, envRead, scriptBefore } = started;
  active = recorder;
  let lines;
  try {
    lines = render({ ...options, env, now });
  } finally {
    active = null;
  }
  try {
    writeCase(dir, roots, head, recorder, envRead, scriptBefore, scriptStateOf(options.scripts, roots), lines);
  } catch { /* a case that cannot be written is left out; the render is not */ }
  return lines;
}

function startCase(options, env0) {
  const now = options.now === undefined ? Date.now() / 1000 : options.now;
  const roots = { runtime: runtimeDir(env0), user: userDir(env0), package: PACKAGE_ROOT };
  const envRead = new Map();
  const note = (k, v) => { if (recordable(k)) envRead.set(k, v === undefined ? null : String(v)); };
  const env = new Proxy(env0, {
    get(t, k, r) { const v = Reflect.get(t, k, r); note(k, v); return v; },
    has(t, k) { const h = Reflect.has(t, k); note(k, h ? t[k] : undefined); return h; },
  });
  const store = options.warningStore;
  const storeFile = store && typeof store.file === "string" ? aliasOf(store.file, roots) : undefined;
  const head = {
    version: CASE_VERSION, now, tick: Math.floor(now), utcOffset: -new Date(now * 1000).getTimezoneOffset() * 60,
    platform: process.platform,
    payload: options.blank ? null : clone(options.data ?? null),
    blank: Boolean(options.blank), session: options.session ? clone(options.session) : null,
    scripts: options.scripts === false ? false : options.scripts && options.scripts.state instanceof Map ? "kept" : "none",
    warningStore: storeFile ?? "memory",
  };
  const scriptBefore = scriptStateOf(options.scripts, roots);
  const recorder = captureRecorder(roots);
  if (storeFile === null) recorder.stateFile(store.file); // a store outside the bar's directories
  return { now, env, head, roots, recorder, envRead, scriptBefore };
}

function writeCase(dir, roots, head, recorder, envRead, scriptBefore, scriptAfter, lines) {
  const files = {};
  const blobs = [];
  for (const [alias, { file, before }] of [...recorder.files.entries()].sort()) {
    const after = readOrNull(file);
    files[alias] = { before: before !== null, after: after !== null };
    if (before !== null) blobs.push([`state/before/${alias}`, before]);
    if (after !== null) blobs.push([`state/after/${alias}`, after]);
  }
  const record = {
    ...head,
    env: aliasDeep(Object.fromEntries([...envRead.entries()].sort()), roots),
    observed: aliasDeep(recorder.observed, roots),
    files,
    scriptState: head.scripts === "kept" ? { before: scriptBefore, after: scriptAfter } : null,
    tags: [...recorder.tags].sort(),
    unrestorable: recorder.unrestorable(),
  };
  blobs.push(["case.json", Buffer.from(encode(record, 2) + "\n")]);
  blobs.push(["output.txt", Buffer.from(lines.join("\n") + "\n")]);
  const size = blobs.reduce((n, [, b]) => n + b.length, 0);
  if (usedIn(dir) + size > CAPTURE_CAP_BYTES) {
    used.set(dir, CAPTURE_CAP_BYTES); // full: nothing more is written into it
    return;
  }
  const name = `${head.tick}-${process.pid}-${String(++sequence).padStart(6, "0")}`;
  const tmp = path.join(dir, `.${name}.tmp`);
  for (const [rel, bytes] of blobs) {
    const p = path.join(tmp, ...rel.split("/"));
    mkdirSync(path.dirname(p), { recursive: true });
    writeFileSync(p, bytes);
  }
  renameSync(tmp, path.join(dir, name)); // a case is there whole or not at all
  used.set(dir, usedIn(dir) + size);
}

// --- Replay ----------------------------------------------------------------------------------
// Reads a case directory: { record, output, before: Map, after: Map } (alias -> bytes).
export function readCase(caseDir) {
  const record = decode(readFileSync(path.join(caseDir, "case.json"), "utf8"));
  const blob = (stage, alias) => readOrNull(path.join(caseDir, "state", stage, ...alias.split("/")));
  const before = new Map(), after = new Map();
  for (const [alias, f] of Object.entries(record.files || {})) {
    if (f.before) before.set(alias, blob("before", alias));
    if (f.after) after.set(alias, blob("after", alias));
  }
  return { record, output: readOrNull(path.join(caseDir, "output.txt")), before, after };
}

function replayRecorder(record, roots, known) {
  const observed = expandDeep(record.observed || {}, roots);
  const at = {};
  const diverged = [];
  return {
    diverged,
    observe(name, read) {
      const list = observed[name] || [];
      const i = at[name] ?? 0;
      at[name] = i + 1;
      if (i >= list.length) {
        diverged.push(`${name}: read ${i + 1} times, recorded ${list.length}`);
        throw new Error(`replay diverged at ${name}`);
      }
      const entry = list[i];
      if (Object.hasOwn(entry, "throws")) throw new Error(entry.throws);
      return clone(entry.value);
    },
    stateFile(file) {
      const alias = aliasOf(file, roots);
      if (!alias || !known.has(alias)) diverged.push(`state file not in the case: ${alias ?? "outside the bar's directories"}`);
    },
    tag() {},
    unread() {
      return Object.entries(observed).filter(([n, l]) => (at[n] ?? 0) < l.length).map(([n, l]) => `${n}: read ${at[n] ?? 0} times, recorded ${l.length}`);
    },
  };
}

// Draws the case in `caseDir` again with `render` (renderSessionWith's options -> lines), in a
// directory of its own under the temp directory, never the live runtime directory: the state files
// as they were before, the recorded reads, the recorded environment with the bar's directories
// moved there. Returns { output, after, scriptState, diverged } (after: alias -> bytes or null), or
// { skipped } for a case that cannot be drawn here (recorded on another platform, or with state
// outside the bar's directories).
export function replayCase(caseDir, render, { fileStore = null } = {}) {
  const { record, before } = readCase(caseDir);
  if (record.platform !== process.platform) return { skipped: `recorded on ${record.platform}` };
  if (record.unrestorable) return { skipped: "state outside the bar's directories" };
  const sandbox = mkdtempSync(path.join(os.tmpdir(), "gamebar-replay-"));
  const roots = { runtime: path.join(sandbox, "runtime"), user: path.join(sandbox, "user"), package: PACKAGE_ROOT };
  mkdirSync(roots.runtime, { recursive: true });
  mkdirSync(roots.user, { recursive: true });
  const saved = {};
  const moved = Object.fromEntries([
    ...bothNames("RUNTIME_DIR").map((k) => [k, roots.runtime]),
    ...bothNames("USER_DIR").map((k) => [k, roots.user]),
  ]);
  try {
    for (const [alias, bytes] of before) {
      const p = fileOf(alias, roots);
      mkdirSync(path.dirname(p), { recursive: true });
      writeFileSync(p, bytes);
    }
    const env = {};
    for (const [k, v] of Object.entries(expandDeep(record.env || {}, roots))) if (v !== null) env[k] = v;
    Object.assign(env, moved);
    // The render also finds the runtime directory from this process's environment (the CPU sample,
    // the rate-limit files): moved too, for the replay only.
    for (const [k, v] of Object.entries(moved)) { saved[k] = process.env[k]; process.env[k] = v; }

    const scripts = record.scripts === false ? false
      : record.scripts === "kept" ? { state: new Map(expandDeep(record.scriptState.before, roots)) } : undefined;
    const store = record.warningStore === "memory" ? undefined
      : fileStore ? fileStore(fileOf(record.warningStore, roots)) : undefined;
    const recorder = replayRecorder(record, roots, new Set(Object.keys(record.files || {})));
    active = recorder;
    let lines;
    try {
      lines = render({
        data: record.blank ? undefined : record.payload, env, now: record.now, blank: record.blank,
        session: record.session ?? null, warningStore: store, scripts,
      });
    } finally {
      active = null;
    }
    const after = new Map();
    for (const alias of Object.keys(record.files || {})) after.set(alias, readOrNull(fileOf(alias, roots)));
    return {
      output: Buffer.from(lines.join("\n") + "\n"),
      after,
      scriptState: scripts ? aliasDeep(clone([...scripts.state.entries()]), roots) : null,
      diverged: [...recorder.diverged, ...recorder.unread()],
    };
  } finally {
    for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
    try { rmSync(sandbox, { recursive: true, force: true }); } catch { /* left for the sweep */ }
  }
}

// Does a replay match its case byte for byte? A list of the differences, empty when it does.
export function compareReplay(caseDir, replay) {
  const { record, output, after } = readCase(caseDir);
  const diffs = [...(replay.diverged || [])];
  if (!output || !replay.output.equals(output)) diffs.push("output.txt differs");
  for (const alias of Object.keys(record.files || {})) {
    const want = after.get(alias) ?? null, got = replay.after.get(alias) ?? null;
    if ((want === null) !== (got === null) || (want && !want.equals(got))) diffs.push(`state after differs: ${alias}`);
  }
  if (record.scriptState && encode(record.scriptState.after) !== encode(replay.scriptState)) diffs.push("script state after differs");
  return diffs;
}
