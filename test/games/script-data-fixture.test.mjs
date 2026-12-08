#!/usr/bin/env node
// The skin programs' fixture: crates/gamebar-core/tests/fixtures/scripts/expected.json holds what
// the 3.x JavaScript of DOOM's mugshot, the Minecraft hotbar highlight and the Minecraft
// conversation library returns, and the Rust data engine must give the same from their TOML data
// forms (crates/gamebar-core/tests/script_data.rs). This replays every input of the fixture
// through the JavaScript, run as the script worker runs it (src/platform/scripts/worker.js: a vm
// context without code generation, input and output through JSON), and checks that it still
// returns what the fixture holds, so a change to the JavaScript alone fails here. It also generates
// the whole fixture again and checks it is the same, so a change to the inputs (or to the facts the
// metrics library makes) fails here too.
//
// After a change to one of the three programs, write the fixture again from the JavaScript and
// make the data form match it:
//
//   node test/games/script-data-fixture.test.mjs --update
//
// (an argument, not a variable, so a variable left set in a shell cannot turn npm test into a
// rewrite that always passes)

import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import vm from "node:vm";
import "../_temp-sandbox.mjs"; // before the modules that name temp paths

let fails = 0;
const ok = (c, m) => { console.log((c ? "  ok   " : "  FAIL ") + m); if (!c) fails++; };

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const FIXTURE = path.join(ROOT, "crates", "gamebar-core", "tests", "fixtures", "scripts", "expected.json");

// The call as the worker makes it, inside the script's context: the function, the promise check
// and the serialisation (src/platform/scripts/worker.js, CALL).
const CALL = new vm.Script(`
__gamebarThenable = false;
__gamebarOut = undefined;
{
  const out = globalThis[__gamebarFn](JSON.parse(__gamebarIn));
  if (out !== null && (typeof out === "object" || typeof out === "function") && typeof out.then === "function") {
    __gamebarThenable = true;
  } else {
    __gamebarOut = JSON.stringify(out === undefined ? null : out);
  }
}`, { filename: "gamebar-script-call" });

// A program loaded as the worker loads it; returns a function that calls `fn` on `input` and
// returns the output, after its round trip through JSON.
function load(rel) {
  const file = path.join(ROOT, rel);
  const ctx = vm.createContext({}, { name: file, codeGeneration: { strings: false, wasm: false }, microtaskMode: "afterEvaluate" });
  new vm.Script(readFileSync(file, "utf8"), { filename: file }).runInContext(ctx);
  return (fn, input) => {
    ctx.__gamebarFn = fn;
    ctx.__gamebarIn = JSON.stringify(input ?? null);
    CALL.runInContext(ctx);
    if (ctx.__gamebarThenable || typeof ctx.__gamebarOut !== "string") throw new Error(`${rel}: ${fn}() returned no JSON`);
    return JSON.parse(ctx.__gamebarOut);
  };
}

const mugshot = load("packages/doom/scripts/mugshot.js");
const hotbar = load("packages/minecraft/scripts/hotbar-highlight.js");
const minecraft = load("packages/minecraft/conversations/minecraft.js");

const reaction = (flash, hp, extra = {}) => ({ expr: null, exprAge: null, flash, hp, god: false, dead: false, ...extra });
const hr = (expr, exprAge, flash = null) => reaction(flash, 0, { expr, exprAge });
const SLOTS = ["slot-reset", "slot-cost", "slot-changes", "slot-added", "slot-agents", "slot-tasks", "slot-errors", "slot-cpu", "slot-clock"];
const kids = (ids) => ids.map((id) => ({ id, width: 4 }));

// The mugshot's idle frame of every bucket, one digit per bucket, by health row.
function mugshotIdle({ start, step, offset, count }) {
  const frames = {};
  for (let hp = 0; hp <= 4; hp++) {
    let digits = "";
    for (let i = 0; i < count; i++) {
      const out = mugshot("render", { reaction: reaction(null, hp), now: start + i * step + offset });
      const prefix = `STFST${hp}`;
      if (!out.frame.startsWith(prefix) || out.frame.length !== prefix.length + 1) throw new Error(`unexpected idle frame ${out.frame}`);
      digits += out.frame.slice(prefix.length);
    }
    frames[hp] = digits;
  }
  return frames;
}

// The hotbar's idle pick of every bucket, one digit (the selected index) per bucket, by the number
// of children.
function hotbarIdle({ start, step, offset, count }) {
  const picks = {};
  for (let n = 1; n <= 9; n++) {
    let digits = "";
    for (let b = 0; b < count; b++) {
      const out = hotbar("render", { children: kids(SLOTS.slice(0, n)), reaction: hr(null, null), now: start + b * step + offset, state: {} });
      digits += String(out.selected);
    }
    picks[n] = digits;
  }
  return picks;
}

// --- writing the fixture -------------------------------------------------------------------------

async function build() {
  const { facts } = await import(pathToFileURL(path.join(ROOT, "src/kit/chat/metrics-library.js")).href);

  // The mugshot: every 2-second bucket of a day, and every expression, health and clock.
  const DAY_START = 1796083200; // 2026-12-01T00:00:00Z
  const idle = { start: DAY_START, step: 2, offset: 0.731, count: 43200 };
  idle.frames = mugshotIdle(idle);
  const mugCases = [];
  const addMug = (input) => mugCases.push({ input, output: mugshot("render", input) });
  const FLASHES = ["dead", "god", "ouch", "kill", "evl", "tl", "tr", "other", "boom", "", null, 7, true, "constructor", "toString"];
  const NOWS = [DAY_START + 17.25, 0, -3.5, -1e10, 4294967296 * 2 + 5, 2147483648 * 3 + 1.5, 1e15, 9007199254740991, 1.999, "123", null, undefined];
  for (const flash of FLASHES) for (let hp = 0; hp <= 4; hp++) for (const now of NOWS) {
    const input = { reaction: reaction(flash, hp) };
    if (now !== undefined) input.now = now;
    addMug(input);
  }
  for (const now of NOWS) {
    for (const r of [null, undefined, {}, { flash: "ouch" }, { flash: "ouch", hp: null }, { flash: null }, { hp: 2 }, "calm", 0, []]) {
      const input = {};
      if (r !== undefined) input.reaction = r;
      if (now !== undefined) input.now = now;
      addMug(input);
    }
  }
  addMug({});
  addMug({ reaction: reaction(null, 2.5), now: 10 });
  addMug({ reaction: reaction("ouch", 2.5), now: 10 });
  addMug({ reaction: reaction("ouch", "3"), now: 10 });

  // The hotbar: every reaction, age and state, the idle pick over many buckets, and sequences.
  const hotCases = [];
  const addHot = (input) => hotCases.push({ input, output: hotbar("render", input) });
  const CHILD_SETS = [SLOTS, SLOTS.slice(0, 5), SLOTS.slice(3, 7), ["slot-errors"]];
  const EXPRS = ["ouch", "kill", "evl", "tl", "other", "", null];
  const AGES = [0, 5.999, 6, 30, -1, null, "2"];
  const STATES = [undefined, {}, { cell: 6, id: "slot-errors", movedAt: 100 }, { cell: 0, id: "slot-reset", movedAt: 42.5 },
    { id: "slot-errors", movedAt: "100" }, { id: "slot-added" }, null];
  const HOT_NOWS = [DAY_START + 3.3, 0, 13.9, -20, "x", null, undefined, 4294967296 * 7 + 3];
  for (const ch of CHILD_SETS) for (const expr of EXPRS) for (const age of AGES) for (const st of STATES.slice(0, 3)) {
    for (const now of [DAY_START + 3.3, "x"]) {
      const input = { children: kids(ch), reaction: hr(expr, age), now };
      if (st !== undefined) input.state = st;
      addHot(input);
    }
  }
  for (const ch of CHILD_SETS) for (const now of HOT_NOWS) for (const st of STATES) {
    const input = { children: kids(ch), reaction: hr(null, null) };
    if (now !== undefined) input.now = now;
    if (st !== undefined) input.state = st;
    addHot(input);
  }
  const hotIdle = { start: DAY_START, step: 7, offset: 1.5, count: 2000 };
  hotIdle.picks = hotbarIdle(hotIdle);
  addHot({ children: [], reaction: hr("ouch", 0), now: 5 });
  addHot({ reaction: hr("ouch", 0), now: 5 });
  addHot({ children: kids(SLOTS), now: 5 });
  addHot({ children: kids(SLOTS), reaction: null, now: 5 });
  addHot({ children: [{ metric: null }, { id: "slot-errors" }], reaction: hr(null, null), now: 5, state: {} });
  addHot({ children: [{ metric: null }], reaction: hr(null, null), now: 5, state: { movedAt: 1 } });

  // Sequences: one render a second, the state of each render fed to the next, with reactions
  // coming and going.
  const sequences = [];
  const sequence = (ch, start, seconds, events) => {
    const steps = [];
    let state = {};
    for (let t = 0; t < seconds; t++) {
      const now = start + t;
      let expr = null, at = null;
      for (const e of events) if (e.at <= t) { expr = e.expr; at = start + e.at; }
      const input = { children: kids(ch), reaction: hr(expr, expr === null ? null : now - at), now, state };
      const output = hotbar("render", input);
      steps.push({ input, output });
      state = output.state ?? state;
    }
    sequences.push(steps);
  };
  sequence(SLOTS, DAY_START, 90, [{ at: 10, expr: "ouch" }, { at: 30, expr: "kill" }, { at: 33, expr: "evl" }, { at: 60, expr: "tl" }]);
  sequence(SLOTS.slice(0, 4), DAY_START + 5, 60, [{ at: 5, expr: "ouch" }, { at: 20, expr: "kill" }]);
  sequence(SLOTS, 0, 40, []);

  // The conversation library: the facts of the chat test's session values
  // (crates/gamebar-core/tests/chat.rs, `RAW`), with each fact unknown, missing or changed.
  const RAW = JSON.parse(readFileSync(path.join(ROOT, "crates/gamebar-core/tests/chat.rs"), "utf8").match(/const RAW: &str = r##"([\s\S]*?)"##/)[1]);
  const libCases = [];
  const seen = new Set();
  const addLib = (label, F) => {
    const key = JSON.stringify(F);
    if (seen.has(key)) return;
    seen.add(key);
    libCases.push({ label, facts: F, output: minecraft("conversations", F) });
  };
  const full = facts(RAW);
  const empty = facts({});
  addLib("all known", full);
  addLib("all unknown", empty);
  for (const k of Object.keys(full)) {
    if (k === "family") continue;
    addLib(`${k} unknown`, { ...full, [k]: null });
    addLib(`${k} only`, { ...empty, [k]: full[k] });
  }
  for (const k of ["family", "model", "hour", "permission", "ctxLeft", "agents", "fast"]) {
    const F = { ...full };
    delete F[k];
    addLib(`${k} missing`, F);
  }
  const set = (label, patch, base = full) => addLib(label, { ...base, ...patch });
  for (const hour of [0, 5, 6, 12, 20, 21, 23]) { set(`hour ${hour}`, { hour }); set(`hour ${hour}, no clock`, { hour, clock: null }); set(`hour ${hour} only`, { hour, clock: "12:00" }, empty); }
  set("clock without hour", { hour: null, clock: "03:00" });
  for (const ctx of [24, 25, 26, 74, 75, 76, 100, 0]) set(`ctxLeft ${100 - ctx}`, { ctx, ctxLeft: 100 - ctx });
  for (const p5 of [0, 79, 80, 81, 100]) set(`p5 ${p5}`, { p5, p5Left: 100 - p5 });
  for (const processes of [0, 1, 4, 5, 6, -1]) set(`processes ${processes}`, { processes });
  for (const agents of [0, 1, 3, -1]) { set(`agents ${agents}`, { agents }); set(`agents ${agents}, no agent`, { agents, agent: null }); }
  for (const errors of [0, 1, 2]) set(`errors ${errors}`, { errors });
  for (const fast of ["on", "off", "On", null]) set(`fast ${fast}`, { fast });
  for (const permission of ["plan", "auto", "bypass", "default", "acceptEdits", null]) { set(`permission ${permission}`, { permission }); set(`permission ${permission} only`, { permission }, empty); }
  for (const added of [0, 185]) set(`added ${added}`, { added });
  set("no session, project", { session: null });
  set("no session, no project", { session: null, project: null });
  set("session, no project", { project: null });
  set("cost 0 text", { cost: "$0.00" });
  set("family of four with the model", { family: ["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"], model: "Opus 5.5" });
  set("family of three with the model", { family: ["Opus 5.5", "Sonnet 5.5", "Haiku 5.5"], model: "Sonnet 5.5" });
  set("family of five without the model", { family: ["A 1", "B 2", "C 3", "D 4", "E 5"], model: "Opus 5.5" });
  set("family of two", { family: ["Opus 5.5", "Haiku 5.5"], model: "Opus 5.5" });
  set("family of one, the model", { family: ["Opus 5.5"], model: "Opus 5.5" });
  set("family empty", { family: [] });
  set("family odd entries", { family: ["", " ", 5, null, "Opus 5.5", "Haiku 5.5", "Sonnet 5.5", "Fable 5.2"], model: "Haiku 5.5" });
  set("family not a list", { family: "Opus 5.5" });
  set("family missing, no model", { family: undefined, model: null });
  set("family twice the model", { family: ["Opus 5.5", "Opus 5.5", "Haiku 5.5"], model: "Opus 5.5" });
  // Claude Code's own identifiers, passed on unclipped: a long one is said like any other.
  set("effort and advisor over 1 KiB", { effort: "e".repeat(1500), advisor: "a".repeat(1500) });

  return {
    about: "Expected outputs of the 3.x skin programs (packages/doom/scripts/mugshot.js, packages/minecraft/scripts/hotbar-highlight.js, packages/minecraft/conversations/minecraft.js), run through JSON as the script worker runs them. Generated by running the JavaScript with Node; the data forms next to those files must give the same.",
    mugshot: { idle, cases: mugCases },
    hotbar: { idle: hotIdle, cases: hotCases, sequences },
    minecraft: { cases: libCases },
  };
}

if (process.argv.includes("--update")) {
  const out = await build();
  writeFileSync(FIXTURE, JSON.stringify(out) + "\n");
  console.log(`wrote ${path.relative(ROOT, FIXTURE)}: mugshot ${out.mugshot.idle.count} idle buckets x 5, ${out.mugshot.cases.length} cases; hotbar ${out.hotbar.cases.length} cases, ${out.hotbar.sequences.length} sequences; minecraft ${out.minecraft.cases.length} cases`);
  process.exit(0);
}

// --- replaying the fixture -----------------------------------------------------------------------

const fixture = JSON.parse(readFileSync(FIXTURE, "utf8"));
const text = (v) => JSON.stringify(v);

// Runs every case of `cases` through `run` and checks the outputs; `what` names the cases.
function replay(what, cases, run, inputOf = (c) => c.input) {
  const differ = [];
  for (const c of cases) {
    const got = text(run(inputOf(c)));
    if (got !== text(c.output)) differ.push(`${text(inputOf(c))}\n         got  ${got}\n         want ${text(c.output)}`);
  }
  ok(cases.length > 0 && differ.length === 0,
    `${what}: the JavaScript returns the fixture's output for all ${cases.length} inputs${differ.length ? `; ${differ.length} differ, first:\n         ${differ[0]}` : ""}`);
}

// The idle tables: every digit as the fixture holds it.
function idleTable(what, stored, computed) {
  const differ = Object.keys(stored).filter((k) => stored[k] !== computed[k]);
  ok(Object.keys(stored).length > 0 && differ.length === 0 && Object.keys(computed).length === Object.keys(stored).length,
    `${what}: every bucket's pick matches the fixture${differ.length ? ` (differs for ${differ.join(", ")})` : ""}`);
}

console.log("the mugshot (packages/doom/scripts/mugshot.js):");
idleTable(`the idle frame of ${fixture.mugshot.idle.count} buckets at each health row`, fixture.mugshot.idle.frames, mugshotIdle(fixture.mugshot.idle));
replay("every expression, health and clock", fixture.mugshot.cases, (input) => mugshot("render", input));

console.log("the hotbar highlight (packages/minecraft/scripts/hotbar-highlight.js):");
idleTable(`the idle pick of ${fixture.hotbar.idle.count} buckets for each number of children`, fixture.hotbar.idle.picks, hotbarIdle(fixture.hotbar.idle));
replay("every reaction, age and state", fixture.hotbar.cases, (input) => hotbar("render", input));
replay("the steps of the sequences, each given the state the step before returned", fixture.hotbar.sequences.flat(), (input) => hotbar("render", input));
{
  const chained = fixture.hotbar.sequences.every((steps) => steps.every((s, i) =>
    text(s.input.state) === text(i === 0 ? {} : (steps[i - 1].output.state ?? steps[i - 1].input.state))));
  ok(chained, "each step of a sequence was given the state the step before returned");
}

console.log("the conversation library (packages/minecraft/conversations/minecraft.js):");
replay("every set of facts", fixture.minecraft.cases, (facts) => minecraft("conversations", facts), (c) => c.facts);

// The inputs themselves: generated again, as --update generates them, they must be the fixture's,
// so a change to how they are made (or to the metrics library's facts()) fails here until the
// fixture is written again. Compared through JSON, as the fixture is stored.
console.log("the fixture's inputs:");
{
  const fresh = JSON.parse(JSON.stringify(await build()));
  const differ = Object.keys({ ...fresh, ...fixture }).filter((k) => text(fresh[k]) !== text(fixture[k]));
  ok(differ.length === 0,
    `generated again, the fixture is the same${differ.length ? `; it differs in ${differ.join(", ")} (run with --update after changing the inputs)` : ""}`);
}

console.log(fails ? `\n${fails} FAILED` : "\nALL PASS");
process.exit(fails ? 1 : 0);
