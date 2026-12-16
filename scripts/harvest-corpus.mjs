#!/usr/bin/env node
// Harvests the conformance corpus (corpus/) from this 3.x: renders are drawn through
// renderSessionWith with capture on (src/platform/record.js), and every case they record passes
// scripts/sanitize-capture.mjs, which replays it through 3.x and admits it only when it draws the
// same bytes again. The corpus is written anew each time.
//
//   node scripts/harvest-corpus.mjs
//
// The cases:
//   snapshot  every case of test/games/render-snapshot.test.mjs, with its name: each bundled skin
//             calm at 60, 100 and 200 columns, on the Raspberry Pi's 56x5 panel, at 120 columns in
//             every row budget from 1 to 6 (up to 5 what a status line under the prompt grants) and at
//             48 columns in 5 rows, every skin at
//             200 columns for each reaction (ouch, kill, god, dead, no lists), and the mixed user
//             skin. The values and the reaction are the snapshot test's (the render's `session`),
//             the clock its NOW; unlike the snapshots, the tick is floor(now), as in production.
//   payload   generated payloads (a session that has just started, a busy one, one out of usage)
//             drawn by every bundled skin at 100 columns, from the payload alone; the blank frame
//             the render daemon draws for a session it has not drawn yet; a skin nobody has, drawn
//             as the default skin with the warning line.
//   journal   one session's hook events folded tick by tick (subagents, tasks, a write, a failure,
//             a read, a stop), drawn by DOOM and Minecraft; an advisor consult arriving; lean-ctx
//             and llmlingua savings; Claude Code's task list on disk.
// A case whose skin's scripts did not all return is not harvested: the harvest fails.
//
// Everything runs in a temp directory of its own (the sanitiser's), never the live runtime
// directory, user directory or Claude Code's config directory.

import fs, { mkdirSync, writeFileSync, appendFileSync, readdirSync, readFileSync, rmSync, cpSync, existsSync } from "node:fs";
import os from "node:os";
import { syncBuiltinESMExports } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

for (const k of Object.keys(process.env)) {
  if (/^(GAMEBAR_|DOOMBAR_|MUGSHOT_)/i.test(k) || /^(CLAUDE_CONFIG_DIR|CLAUDE_CODE_TASK_LIST_ID|COLUMNS|LINES)$/i.test(k)) delete process.env[k];
}

// The corpus is drawn on a fixed machine, so a harvest writes the same bytes on any host and the
// corpus carries nothing of the machine it ran on: UTC, four cores whose busy time grows the same
// way at every reading, RAM 42% used, the disk 61% full, the wall clock at the case's moment, and
// every file of the checkout of one time and size, so what is keyed by them (the face cache's name
// and its images' stamps) is the same in every checkout, whenever it was made and whatever its
// line endings. Only the checkout's files: the session's own files keep theirs.
process.env.TZ = "UTC";
const CHECKOUT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const inCheckout = (p) => {
  const rel = path.relative(CHECKOUT, path.resolve(String(p)));
  return rel !== "" && !rel.startsWith("..") && !path.isAbsolute(rel);
};
const realStatSync = fs.statSync;
fs.statSync = function statSync(p, options) {
  const st = realStatSync(p, options);
  if (st && typeof st.isFile === "function" && st.isFile() && typeof p === "string" && inCheckout(p)) {
    st.mtimeMs = 1793500000000;
    st.size = 0;
  }
  return st;
};
let cpuReadings = 0;
os.cpus = () => {
  cpuReadings += 1;
  return [0, 1, 2, 3].map((i) => ({
    model: "core", speed: 3000,
    times: { user: cpuReadings * (200 + 100 * i), nice: 0, sys: cpuReadings * 50, idle: cpuReadings * (750 - 100 * i), irq: 0 },
  }));
};
os.totalmem = () => 16 * 2 ** 30;
os.freemem = () => 0.58 * 16 * 2 ** 30;
fs.statfsSync = () => ({ blocks: 1000000, bfree: 390000 });
syncBuiltinESMExports();
let wallMs = 0;
Date.now = () => wallMs;
// Sandboxes this process before anything else is loaded (see the sanitiser).
const { admit, PROJECT } = await import("./sanitize-capture.mjs");
const { decode } = await import("../src/platform/record.js");
const { renderSession } = await import("../src/render.js");
const { renderSessionWith } = await import("../src/render-core.js");
const { createScriptPass } = await import("../src/kit/skin/scripts.js");
const { createScriptHost } = await import("../src/platform/scripts/host.js");
const { buildReaction } = await import("../src/metrics/reaction.js");
const { bundledSkins } = await import("../src/games/index.js");
const { statePaths, FACES_PREFIX } = await import("../src/platform/runtime.js");
const { RAW_SAMPLE } = await import("../test/_raw-sample.mjs");

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CORPUS = path.join(ROOT, "corpus");
const SNAPSHOTS = path.join(ROOT, "test", "snapshots");
const SANDBOX = process.env.GAMEBAR_RUNTIME_DIR;
const CAPTURE = path.join(SANDBOX, "capture");
const WIN = process.platform === "win32";

// --- The snapshot test's moments ----------------------------------------------------------------
const NOW = 1793500000;
const reactionTo = (o = {}, values = RAW_SAMPLE) => buildReaction({ st: {}, values, godUntil: 0, exhausted: false, now: NOW, ...o });
const EXHAUSTED = { ...RAW_SAMPLE, "ratelimit.5h": 100 };
const NO_LISTS = { ...RAW_SAMPLE, "act.subagents": [], "act.tasklist": [] };
const MOMENTS = {
  calm: { values: RAW_SAMPLE, reaction: reactionTo() },
  ouch: { values: RAW_SAMPLE, reaction: reactionTo({ st: { expr: "ouch", ts: NOW - 0.5 } }) },
  kill: { values: RAW_SAMPLE, reaction: reactionTo({ st: { expr: "kill", ts: NOW - 0.5 } }) },
  god: { values: RAW_SAMPLE, reaction: reactionTo({ godUntil: NOW + 1 }) },
  dead: { values: EXHAUSTED, reaction: reactionTo({ exhausted: true }, EXHAUSTED) },
  "no-lists": { values: NO_LISTS, reaction: reactionTo({}, NO_LISTS) },
};
const WIDTHS = [60, 100, 200];
const PANEL = { width: 56, rows: 5 };
const BUDGETS = [1, 2, 3, 4, 5, 6].map((rows) => ({ width: 120, rows })).concat([{ width: 48, rows: 5 }]);

// The mixed user skin is one of the user's own skins.
const userSkins = path.join(SANDBOX, "user", "skins", "mixed");
mkdirSync(userSkins, { recursive: true });
cpSync(path.join(ROOT, "test", "fixtures", "skins-v2", "mixed.toml"), path.join(userSkins, "mixed.toml"));

// --- Drawing --------------------------------------------------------------------------------------
const host = createScriptHost({ callBudgetMs: 2000, graceMs: 2000, startupMs: 10000 });
const sessions = new Map(); // session id -> its script state, kept between its renders
const harvested = [];
let lastSession = null;

function draw(name, { skin, width, rows = null, payload, now = NOW, session = null, blank = false }) {
  const env = {
    GAMEBAR_RUNTIME_DIR: SANDBOX, GAMEBAR_USER_DIR: path.join(SANDBOX, "user"), CLAUDE_CONFIG_DIR: SANDBOX,
    GAMEBAR_NPM: process.env.GAMEBAR_NPM, NPM_STUB_ROOT: process.env.NPM_STUB_ROOT,
    GAMEBAR_EVENTS: path.join(SANDBOX, "events.jsonl"), GAMEBAR_LLMLINGUA: path.join(SANDBOX, "llmlingua.json"),
    GAMEBAR_THEME_FILE: path.join(SANDBOX, "theme.json"),
    // A rate-limit pool per session: one pool for all would let the session out of usage pool its
    // 100% into every later case.
    GAMEBAR_RATELIMITS: path.join(SANDBOX, `pool_${payload.session_id}.json`),
    GAMEBAR_SKIN: skin, GAMEBAR_GLYPHS: "octant", COLUMNS: String(width + 4),
    ...(rows ? { LINES: String(rows * 3) } : {}),
    GAMEBAR_CAPTURE: path.join(CAPTURE, name),
  };
  const sid = payload.session_id;
  if (!sessions.has(sid)) sessions.set(sid, new Map());
  // Each session starts with no face cache and keeps the one its renders write, so a case holds
  // the images of its own session only.
  if (sid !== lastSession) {
    for (const n of readdirSync(SANDBOX)) if (n.startsWith(FACES_PREFIX)) rmSync(path.join(SANDBOX, n), { force: true });
    lastSession = sid;
  }
  wallMs = Math.round(now * 1000);
  // The blank frame is drawn as the render daemon draws it: no payload, no scripts.
  if (blank) renderSessionWith(null, { env, now, blank: true });
  else {
    renderSession({ data: payload, env, now, session,
      scripts: { host, pass: createScriptPass({ budgetMs: 60000, callBudgetMs: 10000 }), state: sessions.get(sid) } });
  }
  const dirs = readdirSync(env.GAMEBAR_CAPTURE).filter((n) => !n.startsWith("."));
  if (dirs.length !== 1) throw new Error(`${name}: ${dirs.length} cases recorded`);
  harvested.push({ name, dir: path.join(env.GAMEBAR_CAPTURE, dirs[0]) });
}

// The snapshot cases.
const SKINS = [
  ...bundledSkins().map((s) => ({ name: s.name, widths: WIDTHS, panel: true })),
  { name: "mixed", widths: [200], panel: false },
];
for (const skin of SKINS) {
  const at = (name, o) => draw(name, { skin: skin.name, payload: { session_id: `snapshot-${skin.name}` }, ...o });
  for (const width of skin.widths) at(`${skin.name}-${width}`, { width, session: MOMENTS.calm });
  if (skin.panel) at(`${skin.name}-${PANEL.width}x${PANEL.rows}`, { width: PANEL.width, rows: PANEL.rows, session: MOMENTS.calm });
  for (const moment of Object.keys(MOMENTS).filter((m) => m !== "calm")) at(`${skin.name}-200-${moment}`, { width: 200, session: MOMENTS[moment] });
  // Last, so the cases before them keep the face cache they were harvested with.
  if (skin.panel) for (const b of BUDGETS) at(`${skin.name}-${b.width}x${b.rows}`, { width: b.width, rows: b.rows, session: MOMENTS.calm });
}

// Generated payloads. The values a skin's scripts are given (the session's name, the project, the
// branch, the task titles and subagent descriptions) are already what the sanitiser makes of them,
// so what the scripts returned is what they return for the case as committed.
const busy = (sid) => ({
  session_id: sid, session_name: "session", cwd: PROJECT, workspace: { current_dir: PROJECT, repo: { host: "example.com", owner: "owner", name: "project" } },
  model: { display_name: "Opus 5.5" }, effort: { level: "high" }, thinking: { enabled: true }, fast_mode: false, output_style: { name: "default" },
  context_window: { used_percentage: 61.4, context_window_size: 1000000 },
  rate_limits: { five_hour: { used_percentage: 47, resets_at: NOW + 7980 }, seven_day: { used_percentage: 22, resets_at: NOW + 273600 } },
  cost: { total_cost_usd: 3.27, total_duration_ms: 5432000, total_lines_added: 412, total_lines_removed: 97 },
  pr: { number: 42, url: "https://example.com/owner/project/pull/42" },
});
const journalOf = (sid) => statePaths(sid, { GAMEBAR_RUNTIME_DIR: SANDBOX }).journal;
const events = (sid, list) => appendFileSync(journalOf(sid), list.map((e) => JSON.stringify(e) + "\n").join(""));
const git = (now) => ({ ts: now, name: "git", ev: { git: { br: "branch-1", lr: "1\t2", st: " M src/a.js\n?? notes.txt\n", cwd: PROJECT } } });

for (const s of bundledSkins()) {
  draw(`payload-fresh-${s.name}-100`, { skin: s.name, width: 100, payload: { session_id: `fresh-${s.name}` } });
  const sid = `busy-${s.name}`;
  events(sid, [git(NOW - 30)]);
  draw(`payload-busy-${s.name}-100`, { skin: s.name, width: 100, payload: busy(sid) });
  const out = busy(`exhausted-${s.name}`);
  out.rate_limits.five_hour.used_percentage = 100;
  draw(`payload-exhausted-${s.name}-100`, { skin: s.name, width: 100, payload: out });
  draw(`blank-${s.name}-100`, { skin: s.name, width: 100, payload: { session_id: `blank-${s.name}` }, blank: true });
}

// A skin nobody has: the default skin with the warning line under it.
draw("warning-unknown-skin-100", { skin: "no-such-skin", width: 100, payload: busy("warning-unknown-skin") });

// One session's hook events folded tick by tick.
for (const skin of ["doom", "minecraft"]) {
  const sid = `journal-${skin}`;
  const T = NOW + 100;
  const payload = busy(sid);
  const ticks = [
    [git(T - 40), { ts: T - 30, name: "PreToolUse", ev: { tool_name: "Agent", tool_input: { subagent_type: "Explore", description: "agent-1" } } },
      { ts: T - 29, name: "SubagentStart", ev: { agent_id: "a1", agent_type: "Explore" } },
      { ts: T - 20, name: "TaskCreated", ev: { task_id: "1", task_subject: "task-1" } },
      { ts: T - 19, name: "TaskCreated", ev: { task_id: "2", task_subject: "task-2" } },
      { ts: T - 18, name: "TaskCreated", ev: { task_id: "3", task_subject: "task-3" } }],
    [{ ts: T + 0.5, name: "PreToolUse", ev: { tool_name: "Write" } }, { ts: T + 0.8, name: "PostToolUse", ev: { tool_name: "Write" } }],
    [{ ts: T + 1.5, name: "PreToolUse", ev: { tool_name: "Bash" } }, { ts: T + 1.9, name: "PostToolUseFailure", ev: { tool_name: "Bash" } }],
    [{ ts: T + 2.5, name: "PreToolUse", ev: { tool_name: "Read" } }, { ts: T + 2.7, name: "PostToolUse", ev: { tool_name: "Read" } },
      { ts: T + 2.8, name: "PostToolUse", ev: { tool_name: "TaskUpdate", tool_input: { taskId: "1", status: "in_progress" } } }],
    [{ ts: T + 3.2, name: "TaskCompleted", ev: { task_id: "1" } }, { ts: T + 3.3, name: "SubagentStop", ev: { agent_id: "a1" } },
      { ts: T + 3.5, name: "Stop", ev: {} }],
  ];
  ticks.forEach((list, i) => {
    events(sid, list);
    draw(`journal-${skin}-200-tick${i + 1}`, { skin, width: 200, payload, now: T + i + 1 });
  });
}

// An advisor consult arriving: the first one the session sees is not a flash, the next one is.
{
  const sid = "advisor-doom";
  const transcript = path.join(SANDBOX, "advisor.jsonl");
  const line = (ts) => JSON.stringify({ timestamp: ts, advisorModel: "claude-opus-5-5", message: { content: [{ type: "advisor_tool_result" }] } }) + "\n";
  writeFileSync(transcript, line("2026-11-01T10:00:00.000Z"));
  const payload = { ...busy(sid), transcript_path: transcript };
  draw("advisor-doom-200-seen", { skin: "doom", width: 200, payload, now: NOW + 200 });
  appendFileSync(transcript, line("2026-11-01T10:05:00.000Z"));
  draw("advisor-doom-200-flash", { skin: "doom", width: 200, payload, now: NOW + 201 });
}

// Savings: lean-ctx counts from the session's first sight of its log, llmlingua per session.
{
  const sid = "savings-doom";
  const log = path.join(SANDBOX, "events.jsonl");
  const call = (file, saved, original) => JSON.stringify({ kind: { type: "ToolCall", path: file, tokens_saved: saved, tokens_original: original } }) + "\n";
  const under = (f) => `${PROJECT.replaceAll("\\", "/")}/${f}`;
  writeFileSync(log, call(under("old.js"), 999, 1000));
  writeFileSync(path.join(SANDBOX, "llmlingua.json"), JSON.stringify({ sessions: { [sid]: { tokens_saved: 1200, last_saved_pct: 23.08 } } }));
  draw("savings-doom-200-first", { skin: "doom", width: 200, payload: busy(sid), now: NOW + 300 });
  appendFileSync(log, call(under("src/a.js"), 800, 1300) + call(WIN ? "C:/elsewhere/b.js" : "/elsewhere/b.js", 50, 60) + call(under("src/c.js"), 7500, 11900));
  draw("savings-doom-200-counted", { skin: "doom", width: 200, payload: busy(sid), now: NOW + 301 });
}

// Claude Code's task list on disk, with tasks cleaned up below the high-water mark.
{
  const sid = "disk-tasks-doom";
  const dir = path.join(SANDBOX, "tasks", sid);
  mkdirSync(dir, { recursive: true });
  writeFileSync(path.join(dir, "4.json"), JSON.stringify({ id: "4", subject: "task-4", status: "in_progress" }));
  writeFileSync(path.join(dir, "5.json"), JSON.stringify({ id: "5", subject: "task-5", status: "pending" }));
  writeFileSync(path.join(dir, ".highwatermark"), "3");
  for (const f of ["4.json", "5.json", ".highwatermark"]) fs.utimesSync(path.join(dir, f), NOW + 300, NOW + 300);
  draw("disk-tasks-doom-200", { skin: "doom", width: 200, payload: busy(sid), now: NOW + 400 });
}
host.close();

// --- Admission ------------------------------------------------------------------------------------
const notRun = [];
for (const { name, dir } of harvested) {
  const record = decode(readFileSync(path.join(dir, "case.json"), "utf8"));
  for (const entry of record.observed["scripts.results"] ?? []) {
    const bad = (entry.value ?? []).filter((r) => r.status !== "ok");
    if (entry.throws || bad.length) notRun.push(`${name} (${entry.throws ?? bad.map((r) => r.status).join(", ")})`);
  }
}
if (notRun.length) {
  console.error(`scripts did not all return: ${notRun.join("; ")}`);
  process.exit(1);
}

const staged = path.join(SANDBOX, "corpus");
let rejected = 0;
for (const { name, dir } of harvested) {
  const r = admit(dir, staged, name);
  if (!r.ok) { rejected += 1; console.log(`rejected ${name}: ${r.reason}`); }
}
if (rejected) {
  console.error(`${rejected} of ${harvested.length} cases rejected; corpus/ left as it was`);
  process.exit(1);
}

// The corpus anew: the cases, nothing else of the old one but the files that are not cases.
mkdirSync(CORPUS, { recursive: true });
for (const e of readdirSync(CORPUS, { withFileTypes: true })) if (e.isDirectory()) rmSync(path.join(CORPUS, e.name), { recursive: true, force: true });
for (const { name } of harvested) cpSync(path.join(staged, name), path.join(CORPUS, name), { recursive: true });

// How many snapshot cases draw their snapshot file's bytes (a draw-layer check only: the snapshots
// are drawn at tick 0).
const index = existsSync(path.join(SNAPSHOTS, "index.json")) ? JSON.parse(readFileSync(path.join(SNAPSHOTS, "index.json"), "utf8")) : {};
const same = Object.entries(index).filter(([c, f]) => existsSync(path.join(CORPUS, c, "output.txt"))
  && readFileSync(path.join(CORPUS, c, "output.txt"), "utf8") === readFileSync(path.join(SNAPSHOTS, `${f}.txt`), "utf8"));
const tagged = harvested.filter(({ name }) => decode(readFileSync(path.join(CORPUS, name, "case.json"), "utf8")).tags.length).length;
console.log(`harvested ${harvested.length} cases into corpus/ (${tagged} run scripts or conversation libraries); `
  + `${same.length} of ${Object.keys(index).length} snapshot cases draw their snapshot file's bytes`);
