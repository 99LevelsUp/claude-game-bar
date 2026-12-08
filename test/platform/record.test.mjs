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
  symlinkSync,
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
const WIN = process.platform === "win32";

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
const url = (rel, root = ROOT) => pathToFileURL(path.join(root, rel)).href;
// A file, not `node -e`: the script host's worker inherits the parent's exec arguments, and with
// `-e` among them it never starts.
const CHILD_FILE = path.join(TEMP_SANDBOX, "render-child.mjs");
writeFileSync(CHILD_FILE, CHILD);
// `root` is the copy of the package the renders run from (this checkout by default).
function renderIn(dir, { renders, env = {}, root = ROOT }) {
  mkdirSync(dir, { recursive: true });
  const args = { render: url("src/render.js", root), scripts: url("src/kit/skin/scripts.js", root), host: url("src/platform/scripts/host.js", root),
    reaction: url("src/metrics/reaction.js", root), renders };
  const r = spawnSync(process.execPath, [CHILD_FILE], {
    encoding: "utf8", env: { ...testEnv(), ...sandboxEnv(dir), ...env, RECORD_TEST_ARGS: JSON.stringify(args) },
  });
  if (r.status !== 0) console.log(r.stderr);
  return r.stdout;
}

// The session's own files, its project folder and its transcript, in `dir`; `events` are more
// journal lines after the first three.
function setUp(dir, events = []) {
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
    ...events,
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

  // The mugshot's face cache is one of the state files, with the bar's directories in it written as
  // their roots: the image paths it is keyed by are the checkout's.
  const faces = Object.keys(record.files).find((f) => /^runtime\/gamebar_faces_[0-9a-f]{12}\.json$/.test(f));
  ok(Boolean(faces), `the face cache is one of the state files (${Object.keys(record.files).join(", ")})`);
  const facesAfter = faces ? readFileSync(path.join(caseDir, "state", "after", ...faces.split("/")), "utf8") : "";
  ok(facesAfter.includes("{package}") && !facesAfter.includes(JSON.stringify(ROOT).slice(1, -1)),
    "the face cache in the case names its images by the {package} root, not where the checkout is");

  // A render that throws while it is replayed is one of the differences, named by its kind.
  {
    const saved = process.env.GAMEBAR_RUNTIME_DIR;
    let re = null, threw = null;
    try { re = replayCase(caseDir, () => { throw new TypeError(`cannot draw ${os.homedir()}`); }); } catch (e) { threw = e; }
    ok(!threw && re && re.diverged.some((d) => d.includes("TypeError")) && !re.diverged.join("\n").includes(os.homedir()),
      `a replay whose render throws returns the error as a difference, without its message (${threw ? `threw ${threw.constructor.name}` : JSON.stringify(re && re.diverged)})`);
    ok(process.env.GAMEBAR_RUNTIME_DIR === saved, "and the environment is restored after it");
  }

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
  // A case that still holds something private, here as the output style, which nothing replaces, is
  // rejected: nothing of it is written, and the reason is printed, never the value. The first check
  // that matches names the reason, and the user name is checked first, so a host name that holds
  // the user name is reported as the user name.
  const userWord = new RegExp(`(?<![A-Za-z0-9])${USER.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![A-Za-z0-9])`, "i");
  const host = os.hostname();
  const rejections = [
    { what: "the host's user name", value: USER, reason: /user name/ },
    { what: "a token", value: TOKEN, reason: /looks like a token/ },
    { what: "the host's computer name", value: host, reason: userWord.test(host) ? /user name|computer name/ : /computer name/ },
    { what: "a path in a user's home", value: WIN ? "notes in C:\\Users\\alice-example\\notes.txt" : "notes in /home/alice-example/notes.txt",
      reason: /user profile path/, secret: "alice-example" },
    { what: "a branch name it replaced, in another case", value: BRANCH.toUpperCase(), reason: /original value it replaced/, secret: BRANCH },
  ];
  rejections.forEach(({ what, value, reason, secret = value }, i) => {
    const named = path.join(TEMP_SANDBOX, `named-${i}`);
    const cap = path.join(TEMP_SANDBOX, `named-${i}-capture`);
    const { payload: p } = setUp(named);
    renderIn(named, { renders: [{ payload: { ...p, output_style: { name: value } }, now: NOW }], env: { ...barEnv(named), GAMEBAR_CAPTURE: cap } });
    const out = path.join(TEMP_SANDBOX, `named-${i}-clean`);
    const r = sanitize(out, ...caseDirs(cap));
    const said = r.stdout + r.stderr;
    ok(caseDirs(cap).length === 1 && r.status === 1 && caseDirs(out).length === 0, `a case that still holds ${what} is rejected and not written`);
    ok(reason.test(said) && !said.toLowerCase().includes(secret.toLowerCase()), `the rejection for ${what} names the reason, not the value (${said.trim()})`);
  });

  // The session's task titles and subagent descriptions are the model's words about the work: they
  // become task-N and agent-N, in the journal, the checkpoint, the disk task list and Claude Code's
  // record of the subagent alike, and the session's state comes out of the sanitised case as it
  // came out of the captured one.
  {
    const TASK = "Fix the invoice export for Example Corp";
    const AGENT = "Review the payroll import of Example Corp";
    const dir = path.join(TEMP_SANDBOX, "free-text");
    const cap = path.join(TEMP_SANDBOX, "free-text-capture");
    const { payload: p, transcript } = setUp(dir, [
      { ts: NOW - 1.9, name: "PreToolUse", ev: { tool_name: "Agent", tool_input: { subagent_type: "Explore", description: AGENT } } },
      { ts: NOW - 1.8, name: "SubagentStart", ev: { agent_id: "a1", agent_type: "Explore" } },
      { ts: NOW - 1.7, name: "TaskCreated", ev: { task_id: "1", task_subject: TASK } },
      { ts: NOW - 1.6, name: "TaskCreated", ev: { task_id: "2", task_subject: "task" } },
    ]);
    const meta = path.join(path.dirname(transcript), "t-0001", "subagents", "agent-a1.meta.json");
    mkdirSync(path.dirname(meta), { recursive: true });
    writeFileSync(meta, JSON.stringify({ description: AGENT }));
    const tasks = path.join(dir, "tasks", SID);
    mkdirSync(tasks, { recursive: true });
    writeFileSync(path.join(tasks, "1.json"), JSON.stringify({ id: "1", subject: TASK, status: "in_progress" }));
    // Two renders: the second reads the checkpoint the first wrote and the journal lines after it.
    const { journal } = statePaths(SID, sandboxEnv(dir));
    renderIn(dir, { renders: [{ payload: p, now: NOW }], env: { ...barEnv(dir), GAMEBAR_CAPTURE: path.join(cap, "first") } });
    writeFileSync(journal, readFileSync(journal, "utf8") + [
      { ts: NOW + 0.2, name: "PreToolUse", ev: { tool_name: "Write" } },
      { ts: NOW + 0.4, name: "PostToolUse", ev: { tool_name: "Write" } },
      { ts: NOW + 0.5, name: "TaskCompleted", ev: { task_id: "2" } },
    ].map((o) => JSON.stringify(o) + "\n").join(""));
    renderIn(dir, { renders: [{ payload: p, now: NOW + 1 }], env: { ...barEnv(dir), GAMEBAR_CAPTURE: path.join(cap, "second") } });
    const [second] = caseDirs(path.join(cap, "second"));
    const captured = second ? readCase(second) : null;
    const observedText = captured ? JSON.stringify(captured.record.observed) : "";
    ok(observedText.includes(TASK) && observedText.includes(AGENT) && captured.before.size > 0,
      "the captured case holds the task title and the subagent description (so the next checks can tell)");

    const out = path.join(TEMP_SANDBOX, "free-text-clean");
    const r = sanitize(out, second);
    ok(r.status === 0, `a case with task titles and subagent descriptions passes the sanitiser${r.status ? ` (${r.stdout}${r.stderr})` : ""}`);
    const clean = caseDirs(out)[0];
    const cleanText = clean ? allText(clean) : "";
    ok(clean && !cleanText.includes(TASK) && !cleanText.includes(AGENT), "the sanitised case holds neither the task title nor the subagent description");
    ok(clean && cleanText.includes("task-1") && cleanText.includes("agent-1"), "they are task-1 and agent-1 there");
    // The checkpoint after the render, titles aside, is the captured one: every journal line after
    // the checkpoint's offset was folded, none torn by a line of another length.
    const checkpointOf = (c) => {
      const f = Object.keys(c.record.files).find((a) => a.startsWith("runtime/") && a.endsWith(".json") && c.after.has(`${a}.jsonl`));
      const st = f && c.after.get(f) ? JSON.parse(c.after.get(f).toString("utf8")) : {};
      return JSON.stringify({ tasks: Object.entries(st.tasks || {}).map(([id, t]) => [id, t.status, t.ts]), squad: Object.keys(st.squad || {}),
        spans: st.spans, errors: st.errors, expr: st.expr, ts: st.ts });
    };
    const want = captured ? checkpointOf(captured) : "", got = clean ? checkpointOf(readCase(clean)) : "";
    ok(clean && want.includes("completed") && got === want, `the sanitised case folds the session as the captured one did (captured ${want}; sanitised ${got})`);

    // A copy of a title anywhere the sanitiser does not rewrite (here the output style) is rejected.
    const leftCap = path.join(TEMP_SANDBOX, "free-text-left-capture");
    renderIn(dir, { renders: [{ payload: { ...p, output_style: { name: TASK } }, now: NOW + 2 }], env: { ...barEnv(dir), GAMEBAR_CAPTURE: leftCap } });
    const leftOut = path.join(TEMP_SANDBOX, "free-text-left-clean");
    const left = sanitize(leftOut, ...caseDirs(leftCap));
    ok(left.status === 1 && caseDirs(leftOut).length === 0 && /original task title/.test(left.stdout) && !(left.stdout + left.stderr).includes(TASK),
      `a case with a copy of a task title left elsewhere is rejected, naming the reason, not the title (${left.stdout.trim()})`);

    // The face cache is shared by every render in the runtime directory: an entry for an image
    // outside the bar's directories (another installation's, say) is not the case's to publish.
    const away = WIN ? "D:\\elsewhere-example\\face.png" : "/srv/elsewhere-example/face.png";
    const facesFile = path.join(dir, readdirSync(dir).find((n) => n.startsWith("gamebar_faces_")));
    writeFileSync(facesFile, JSON.stringify({ ...JSON.parse(readFileSync(facesFile, "utf8")), [`${away}|1@1|3@octant@0,0,0`]: [[["x", null, null]]] }));
    const awayCap = path.join(TEMP_SANDBOX, "free-text-away-capture");
    renderIn(dir, { renders: [{ payload: p, now: NOW + 3 }], env: { ...barEnv(dir), GAMEBAR_CAPTURE: awayCap } });
    const [awayCase] = caseDirs(awayCap);
    const awayOut = path.join(TEMP_SANDBOX, "free-text-away-clean");
    const a = sanitize(awayOut, awayCase);
    const awayClean = caseDirs(awayOut)[0];
    ok(awayCase && allText(awayCase).includes("elsewhere-example") && a.status === 0 && awayClean && !allText(awayClean).includes("elsewhere-example"),
      `a face cache entry for an image outside the bar's directories is left out of the sanitised case${a.status ? ` (${a.stdout}${a.stderr})` : ""}`);
  }

  // A user's own skin drawing an image from its own folder: the images are kept in the case and
  // restored for the replay, and the sanitiser keeps their bytes as they are.
  {
    const dir = path.join(TEMP_SANDBOX, "own-image");
    const cap = path.join(TEMP_SANDBOX, "own-image-capture");
    const skin = path.join(dir, "user", "skins", "own");
    mkdirSync(path.join(skin, "faces"), { recursive: true });
    const mugshot = path.join(ROOT, "packages", "doom", "images", "mugshot");
    for (const f of ["STFST01.png", "STFEVL0.png"]) cpSync(path.join(mugshot, f), path.join(skin, "faces", f));
    writeFileSync(path.join(skin, "own.toml"), [
      "version = 2", "", "[skin.own]", 'root = "bar"', "", "[element.bar]", 'kind = "list"', 'children = ["face"]', "",
      "[element.face]", 'kind = "sprite"', 'frames = "faces"', 'default_frame = "faces/STFST01.png"', "rows = 4",
      'glyphs = "octant"', 'background = "#000000"', "",
    ].join("\n"));
    const drawnOwn = renderIn(dir, { renders: [{ payload: { session_id: SID }, now: NOW, values: RAW_SAMPLE }],
      env: { ...barEnv(dir), GAMEBAR_SKIN: "own", GAMEBAR_CAPTURE: cap } });
    const [own] = caseDirs(cap);
    const ownCase = own ? readCase(own) : null;
    const images = ownCase ? Object.keys(ownCase.record.files).filter((f) => f.endsWith(".png")).sort() : [];
    ok(drawnOwn.includes("\x1b[38;2;") && JSON.stringify(images) === JSON.stringify(["user/skins/own/faces/STFEVL0.png", "user/skins/own/faces/STFST01.png"]),
      `the case keeps the images of the skin's own folder (${images.join(", ")})`);
    const re = own ? replay(own) : { skipped: "no case" };
    const d = re.skipped ? [re.skipped] : compareReplay(own, re);
    ok(d.length === 0, `a case drawing the skin's own image replays byte for byte${d.length ? ` (${d.join("; ")})` : ""}`);
    const out = path.join(TEMP_SANDBOX, "own-image-clean");
    const r = sanitize(out, own);
    const clean = caseDirs(out)[0];
    const png = (c, stage) => readFileSync(path.join(c, "state", stage, "user", "skins", "own", "faces", "STFST01.png"));
    ok(r.status === 0 && clean && png(clean, "before").equals(readFileSync(path.join(mugshot, "STFST01.png")))
      && readFileSync(path.join(clean, "output.txt"), "utf8") === drawnOwn,
      `the sanitised case keeps the image's bytes and draws it as the live render did${r.status ? ` (${r.stdout}${r.stderr})` : ""}`);
  }

  // A capture from an installed bar, which has no packages/ folder: the game's assets come from the
  // asset store in the user directory. The case keeps the store's images and replays from this
  // checkout as it drew live, from the store and with the installation's usage record, not from
  // the checkout's packages/.
  {
    const installed = path.join(TEMP_SANDBOX, "installed");
    cpSync(path.join(ROOT, "src"), path.join(installed, "src"), { recursive: true });
    cpSync(path.join(ROOT, "package.json"), path.join(installed, "package.json"));
    symlinkSync(path.join(ROOT, "node_modules"), path.join(installed, "node_modules"), "junction");
    const version = /^version = "([^"]+)"/m.exec(readFileSync(path.join(ROOT, "src", "games", "doom", "game.toml"), "utf8"))[1];
    const dir = path.join(TEMP_SANDBOX, "store");
    const cap = path.join(TEMP_SANDBOX, "store-capture");
    cpSync(path.join(ROOT, "packages", "doom"), path.join(dir, "user", "assets", `doom@${version}`, "node_modules", "@claude-game-bar", "doom"), { recursive: true });
    const drawnStore = renderIn(dir, { root: installed, renders: [{ payload: { session_id: SID }, now: NOW, values: RAW_SAMPLE }],
      env: { ...barEnv(dir), GAMEBAR_CAPTURE: cap } });
    const [stored] = caseDirs(cap);
    const files = stored ? Object.keys(readCase(stored).record.files) : [];
    ok(drawnStore.includes("\x1b[38;2;") && files.some((f) => f.startsWith(`user/assets/doom@${version}/`) && f.endsWith(".png"))
      && files.some((f) => /^user\/usage-[0-9a-f]+\.json$/.test(f)), `the case of an installed bar keeps the store's images and its usage record (${files.filter((f) => !f.endsWith(".png")).join(", ")})`);
    const re = stored ? replay(stored) : { skipped: "no case" };
    const d = re.skipped ? [re.skipped] : compareReplay(stored, re);
    ok(d.length === 0, `the case of an installed bar replays from this checkout byte for byte${d.length ? ` (${d.join("; ")})` : ""}`);
  }

  // A case the sanitiser cannot replay (its state files are gone) is rejected with the reason, and
  // the next case is still admitted.
  {
    const broken = path.join(TEMP_SANDBOX, "broken", "broken-case");
    cpSync(caseDir, broken, { recursive: true });
    rmSync(path.join(broken, "state", "before"), { recursive: true, force: true });
    const out = path.join(TEMP_SANDBOX, "broken-clean");
    const r = sanitize(out, broken, caseDir);
    const said = r.stdout + r.stderr;
    ok(r.status === 1 && /rejected broken-case: replay failed \(\w+\)/.test(r.stdout) && caseDirs(out).length === 1 && !/\n\s+at /.test(said),
      `a case whose replay fails is rejected by name, without a stack, and the next one is admitted (${said.trim()})`);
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
