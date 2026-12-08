#!/usr/bin/env node
// The recorder (src/platform/record.js): with GAMEBAR_CAPTURE set, every render writes a case
// holding everything it read from outside and what it drew, and replayCase draws the case again
// from that alone. With it unset, nothing changes: the same bytes, no file more.
//
// Each render runs in a child process whose whole environment points at a directory of its own
// (test/_sandbox-env.mjs), so the CPU sample and the rate-limit files land there too, as they
// would in the render daemon. Replays run here, each in a directory replayCase makes.
//
// The sanitiser (scripts/sanitize-capture.mjs) is run on a captured case and on cases of the
// committed corpus (corpus/); every corpus case recorded on this platform must replay byte for
// byte.

import "../_temp-sandbox.mjs"; // before the modules that name temp paths
import { TEMP_SANDBOX } from "../_temp-sandbox.mjs";
import { spawnSync } from "node:child_process";
import {
  mkdirSync, writeFileSync, readFileSync, readdirSync, existsSync, rmSync, cpSync, openSync, ftruncateSync, closeSync, statSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { sandboxEnv } from "../_sandbox-env.mjs";
import { testEnv } from "../../scripts/run-tests.mjs";
import { RAW_SAMPLE } from "../_raw-sample.mjs";
import { readCase, replayCase, compareReplay, decode } from "../../src/platform/record.js";
import { renderSessionWith } from "../../src/render-core.js";
import { runScripts } from "../../src/kit/skin/scripts.js";
import { fileStore } from "../../src/kit/skin/warnings.js";
import { statePaths } from "../../src/platform/runtime.js";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const SANITIZE = path.join(ROOT, "scripts", "sanitize-capture.mjs");
const CORPUS = path.join(ROOT, "corpus");
let fails = 0;
const ok = (c, m) => { console.log((c ? "  ok   " : "  FAIL ") + m); if (!c) fails++; };

const NOW = 1793500000.75;
const SID = "rec-0d6f4b1e-session";
const BRANCH = "feature/recorder-branch-x";
const SECRET = "TRANSCRIPT-ONLY-WORDS-7f3a";
const TOKEN = `ghp_${"A1b2C3d4".repeat(5)}`;
const COMPUTER = process.env.COMPUTERNAME || "HOST-NEVER-READ-1";
const USER = os.userInfo().username;

const render = (o) => renderSessionWith(runScripts, o);
const replay = (dir) => replayCase(dir, render, { fileStore });

// Every file under `dir`, relative, with forward slashes.
const listAll = (dir, rel = "") => readdirSync(path.join(dir, rel), { withFileTypes: true }).flatMap((e) => {
  const r = rel ? `${rel}/${e.name}` : e.name;
  return e.isDirectory() ? listAll(dir, r) : [r];
}).sort();
const caseDirs = (dir) => (existsSync(dir) ? readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory() && !e.name.startsWith(".")).map((e) => path.join(dir, e.name)) : []);
const allText = (dir) => listAll(dir).map((f) => `${f}\n${readFileSync(path.join(dir, f), "latin1")}`).join("\n");

// Renders `renders` in turn in a child process whose environment points at `dir`, with one script
// host and one script state for all of them, and returns their output.
const CHILD = `
const a = JSON.parse(process.env.RECORD_TEST_ARGS);
const { renderSession } = await import(a.render);
const { createScriptPass } = await import(a.scripts);
const { createScriptHost } = await import(a.host);
const { calmReaction } = await import(a.reaction);
const host = createScriptHost({ callBudgetMs: 2000, graceMs: 2000, startupMs: 10000 });
const state = new Map();
let out = "";
try {
  for (const r of a.renders) {
    const session = r.values ? { values: r.values, reaction: calmReaction(r.values) } : null;
    const lines = renderSession({ data: r.payload, env: process.env, now: r.now, session,
      scripts: { host, pass: createScriptPass({ budgetMs: 60000, callBudgetMs: 10000 }), state } });
    out += lines.join("\\n") + "\\n";
  }
} finally { host.close(); }
process.stdout.write(out);
`;
const url = (rel) => pathToFileURL(path.join(ROOT, rel)).href;
// A file, not `node -e`: the script host's worker inherits the parent's exec arguments, and with
// `-e` among them it never starts.
const CHILD_FILE = path.join(TEMP_SANDBOX, "render-child.mjs");
writeFileSync(CHILD_FILE, CHILD);
function renderIn(dir, { renders, env = {} }) {
  mkdirSync(dir, { recursive: true });
  const args = { render: url("src/render.js"), scripts: url("src/kit/skin/scripts.js"), host: url("src/platform/scripts/host.js"),
    reaction: url("src/metrics/reaction.js"), renders };
  const r = spawnSync(process.execPath, [CHILD_FILE], {
    encoding: "utf8", env: { ...testEnv(), ...sandboxEnv(dir), ...env, RECORD_TEST_ARGS: JSON.stringify(args) },
  });
  if (r.status !== 0) console.log(r.stderr);
  return r.stdout;
}

// The session's own files, its project folder and its transcript, in `dir`.
function setUp(dir) {
  const project = path.join(dir, "work", "proj-recorder");
  mkdirSync(project, { recursive: true });
  const transcript = path.join(dir, "work", "t-0001.jsonl");
  writeFileSync(transcript, [
    { type: "user", message: { content: SECRET } },
    { advisorModel: "claude-opus-5-5", message: { content: [{ type: "text", text: SECRET }] } },
    { timestamp: "2026-11-30T10:00:00.000Z", message: { content: [{ type: "advisor_tool_result", content: SECRET }] } },
  ].map((o) => JSON.stringify(o)).join("\n") + "\n");
  const { journal } = statePaths(SID, sandboxEnv(dir));
  writeFileSync(journal, [
    { ts: NOW - 5, name: "git", ev: { git: { br: BRANCH, lr: "0\t1", st: " M a.js\n", cwd: project } } },
    { ts: NOW - 3, name: "PreToolUse", ev: { tool_name: "Read" } },
    { ts: NOW - 2, name: "PostToolUse", ev: { tool_name: "Read" } },
  ].map((o) => JSON.stringify(o)).join("\n") + "\n");
  const payload = {
    session_id: SID, cwd: project, transcript_path: transcript, model: { display_name: "Opus 5.5" },
    context_window: { used_percentage: 42, context_window_size: 1000000 },
    rate_limits: { five_hour: { used_percentage: 30, resets_at: Math.floor(NOW) + 3600 }, seven_day: { used_percentage: 12, resets_at: Math.floor(NOW) + 86400 } },
    cost: { total_cost_usd: 1.5, total_duration_ms: 600000, total_lines_added: 10, total_lines_removed: 2 },
    workspace: { current_dir: project },
  };
  return { project, transcript, payload };
}
const barEnv = (dir) => ({
  COLUMNS: "104", GAMEBAR_SKIN: "doom", GAMEBAR_GLYPHS: "octant",
  GAMEBAR_EVENTS: path.join(dir, "events.jsonl"), GAMEBAR_LLMLINGUA: path.join(dir, "llmlingua.json"),
  GAMEBAR_THEME_FILE: path.join(dir, "theme.json"),
  COMPUTERNAME: COMPUTER, SECRET_API_TOKEN: TOKEN,
});

try {
  // --- Capture off: the same bytes, no file more -----------------------------------------------
  {
    const fixed = [{ payload: { session_id: SID }, now: NOW, values: RAW_SAMPLE }];
    const off = path.join(TEMP_SANDBOX, "off"), on = path.join(TEMP_SANDBOX, "on"), cap = path.join(TEMP_SANDBOX, "on-capture");
    const a = renderIn(off, { renders: fixed, env: barEnv(off) });
    const b = renderIn(on, { renders: fixed, env: { ...barEnv(on), GAMEBAR_CAPTURE: cap } });
    ok(a.length > 0 && a === b, "a render draws the same bytes with capture off and on");
    // A render from the payload as well, which reads and writes the session's state files. Its
    // bytes hold this moment's RAM and CPU, so only the files are compared.
    renderIn(off, { renders: [{ payload: setUp(off).payload, now: NOW }], env: barEnv(off) });
    renderIn(on, { renders: [{ payload: setUp(on).payload, now: NOW }], env: { ...barEnv(on), GAMEBAR_CAPTURE: cap } });
    ok(JSON.stringify(listAll(off)) === JSON.stringify(listAll(on)),
      `capture writes nothing into the bar's own directories (off: ${listAll(off).join(", ")}; on: ${listAll(on).join(", ")})`);
    ok(!listAll(off).some((f) => f.endsWith("case.json")), "with capture off no case is written");
    ok(caseDirs(cap).length === 2, `with capture on each render writes one case (${caseDirs(cap).length} for 2)`);
  }

  // --- Capture on: DOOM at width 100, replayed through 3.x --------------------------------------
  const live = path.join(TEMP_SANDBOX, "live");
  const capture = path.join(TEMP_SANDBOX, "capture");
  const { payload } = setUp(live);
  const drawn = renderIn(live, { renders: [{ payload, now: NOW }], env: { ...barEnv(live), GAMEBAR_CAPTURE: capture } });
  const cases = caseDirs(capture);
  ok(cases.length === 1, `one render, one case (${cases.length})`);
  const caseDir = cases[0];
  const { record, output } = readCase(caseDir);
  ok(output && output.toString("utf8") === drawn, "the case holds the bytes the render drew");
  ok(record.tick === Math.floor(NOW) && record.tick !== 0, `the case records tick = floor(now) (${record.tick})`);
  ok(record.now === NOW && record.platform === process.platform && Number.isFinite(record.utcOffset),
    "the case records now, the platform and the UTC offset");
  ok(Object.keys(record.files).some((f) => f.startsWith("runtime/") && f.endsWith(".jsonl")), "the journal is one of the state files");
  const results = (record.observed["scripts.results"] || []).flatMap((e) => e.value || []);
  ok(record.tags.includes("scripts") && results.length > 0 && results.every((r) => r.status === "ok"),
    `the DOOM case is tagged as running scripts, and they ran (${results.map((r) => r.status).join(", ")})`);
  ok(record.scripts === "kept" && record.scriptState.after.length > 0, "the case holds the script state after the render");

  const again = replay(caseDir);
  const diffs = again.skipped ? [again.skipped] : compareReplay(caseDir, again);
  ok(diffs.length === 0, `the case replays through 3.x to the same bytes and state files${diffs.length ? ` (${diffs.join("; ")})` : ""}`);
  ok(again.output && again.output.toString("utf8") === drawn, "the replay draws what the live render drew");

  // The advisor: its model and the time of its last answer, never the transcript's text.
  const advisor = (record.observed.advisor || []).map((e) => e.value);
  ok(advisor.length > 0 && advisor.every((v) => v[0] === "Opus 5.5" && v[1] === "2026-11-30T10:00:00.000Z"),
    `the case records the advisor model and time (${JSON.stringify(advisor)})`);
  const text = allText(caseDir);
  ok(!text.includes(SECRET), "no transcript text is in the case");

  // Only the variables the render reads.
  ok(!text.includes("COMPUTERNAME") && !text.includes(COMPUTER), "a variable the render never reads (COMPUTERNAME) is not in the case");
  ok(!text.includes("SECRET_API_TOKEN") && !text.includes(TOKEN), "a token in the environment is not in the case");
  ok(record.env.COLUMNS === "104" && record.env.GAMEBAR_SKIN === "doom", "the variables the render reads are");
  ok(!("GAMEBAR_CAPTURE" in record.env), "the capture setting itself is not recorded");

  // --- The size cap ------------------------------------------------------------------------------
  {
    const full = path.join(TEMP_SANDBOX, "full");
    mkdirSync(full, { recursive: true });
    const earlier = path.join(full, path.basename(caseDir));
    cpSync(caseDir, earlier, { recursive: true });
    const before = allText(earlier);
    const filler = path.join(full, "filler.bin");
    const fd = openSync(filler, "w");
    ftruncateSync(fd, 512 * 1024 * 1024); // far above the cap
    closeSync(fd);
    const out = renderIn(path.join(TEMP_SANDBOX, "live-full"), { renders: [{ payload: { session_id: SID }, now: NOW, values: RAW_SAMPLE }, { payload: { session_id: SID }, now: NOW + 1, values: RAW_SAMPLE }], env: { ...barEnv(path.join(TEMP_SANDBOX, "live-full")), GAMEBAR_CAPTURE: full } });
    ok(out.length > 0, "a render over the cap still draws");
    ok(caseDirs(full).length === 1, `a capture over its cap writes no case (${caseDirs(full).length - 1} new)`);
    ok(allText(earlier) === before, "the cases written before stay as they were");
    rmSync(filler, { force: true });
  }

  // --- The sanitiser -------------------------------------------------------------------------------
  mkdirSync(path.join(TEMP_SANDBOX, "sanitize"), { recursive: true });
  const sanitize =(out, ...dirs) => spawnSync(process.execPath, [SANITIZE, "--out", out, ...dirs], {
    encoding: "utf8", env: { ...testEnv(), ...sandboxEnv(path.join(TEMP_SANDBOX, "sanitize")) },
  });
  {
    const out = path.join(TEMP_SANDBOX, "clean");
    const r = sanitize(out, caseDir);
    ok(r.status === 0, `a captured case passes the sanitiser${r.status ? ` (${r.stdout}${r.stderr})` : ""}`);
    const clean = caseDirs(out)[0];
    const cleanText = clean ? allText(clean) : "";
    const home = os.homedir();
    ok(clean && !cleanText.toLowerCase().includes(home.toLowerCase())
      && !cleanText.toLowerCase().includes(home.replace(/\\/g, "/").toLowerCase())
      && !cleanText.toLowerCase().includes(home.replace(/\\/g, "\\\\").toLowerCase()), "the sanitised case holds no home path");
    ok(clean && !cleanText.includes(BRANCH), "the sanitised case holds no branch name");
    ok(clean && !cleanText.includes(SID), "the sanitised case holds no session id");
    ok(clean && !cleanText.includes("proj-recorder"), "the sanitised case holds no project name");
    const re = clean ? replay(clean) : { skipped: "no case" };
    const d = re.skipped ? [re.skipped] : compareReplay(clean, re);
    ok(d.length === 0, `the sanitised case replays byte for byte${d.length ? ` (${d.join("; ")})` : ""}`);
  }
  {
    // A case that still names the host's user (here as the output style, which nothing replaces).
    const named = path.join(TEMP_SANDBOX, "named");
    const cap = path.join(TEMP_SANDBOX, "named-capture");
    const { payload: p } = setUp(named);
    renderIn(named, { renders: [{ payload: { ...p, output_style: { name: USER } }, now: NOW }], env: { ...barEnv(named), GAMEBAR_CAPTURE: cap } });
    const out = path.join(TEMP_SANDBOX, "named-clean");
    const r = sanitize(out, ...caseDirs(cap));
    ok(r.status !== 0 && caseDirs(out).length === 0, "a case that still holds the host's user name is rejected");
    ok(/user name/.test(r.stdout + r.stderr) && !(r.stdout + r.stderr).includes(USER), "the rejection names the reason, not the value");
  }

  // --- The corpus: harvested cases pass the sanitiser and replay byte for byte -----------------------
  const corpus = caseDirs(CORPUS);
  ok(corpus.length > 0, `the corpus holds cases (${corpus.length})`);
  const here = corpus.filter((d) => decode(readFileSync(path.join(d, "case.json"), "utf8")).platform === process.platform);
  if (!here.length) console.log(`  info none of the ${corpus.length} corpus cases was recorded on ${process.platform}; none replayed`);
  if (here.length) {
    const r = sanitize(path.join(TEMP_SANDBOX, "corpus-again"), here[0]);
    ok(r.status === 0, `a harvested case passes the sanitiser${r.status ? ` (${r.stdout}${r.stderr})` : ""}`);
  }
  const failed = [];
  for (const d of here) {
    const re = replay(d);
    const diff = re.skipped ? [re.skipped] : compareReplay(d, re);
    if (diff.length) failed.push(`${path.basename(d)}: ${diff.join("; ")}`);
  }
  ok(failed.length === 0, `every corpus case recorded on ${process.platform} replays byte for byte (${here.length})${failed.length ? `: ${failed.join(" | ")}` : ""}`);
} catch (e) {
  ok(false, e.stack || e.message);
}

console.log(fails ? `\n${fails} FAILED` : "\nALL PASS");
process.exit(fails ? 1 : 0);
