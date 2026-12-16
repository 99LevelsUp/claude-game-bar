#!/usr/bin/env node
// Snapshot tests: pin what every bundled skin draws, byte for byte, so a refactor can prove it
// changes nothing on screen, and so the owner can review a deliberate change by eye.
//
// The skins come from the game registry (every bundled skin entry), plus a user skin fixture that
// mixes two games' parts (test/fixtures/skins-v2/mixed.toml). Each bundled skin is drawn at three
// terminal widths while nothing happens, and on a short panel (56 columns, 5 rows: the Raspberry
// Pi's 58x16 display), at 120 columns in every row budget from 1 to 6 (up to 5 the rows a status
// line under the prompt can grant, and the first budget above them) and at 48 columns in 5 rows,
// and every skin at the widest for each of four reactions: ouch, kill, god, and dead (out of usage,
// with the 5h limit used up as the statusline would have it), and once more calm with no subagents
// and no tasks, so the boxes of empty lists are pinned too.
//
// Each skin is drawn as the render daemon draws it: its entry loaded, resolved, fitted, its scripts
// run, drawn (test/_v2-draw.mjs). renderSession itself is not called: it reads live CPU, RAM, git and
// the time, which change on every run. Here the metric values are a fixed fixture, the clock is
// fixed, and the DOOM mugshot is drawn at the richest glyph step, so the output does not depend on
// the terminal.
//
// Some cases draw exactly what another case draws: a DOOM entry too wide for the terminal draws the
// alternative that fits, and a skin that has no look for a reaction draws it calm. Such a case has
// no file of its own. test/snapshots/index.json maps every case to the file it must match, and no
// two files hold the same drawing, so each file pins something of its own.
//
// Re-record on purpose, never in CI: UPDATE_SNAPSHOTS=1 writes the files and the index, and removes
// files the index no longer names. A missing or stale index or file fails otherwise.

import "../_temp-sandbox.mjs"; // before the modules that name temp paths
import { readFileSync, writeFileSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { buildReaction } from "../../src/metrics/reaction.js";
import { bundledSkins } from "../../src/games/index.js";
import { findSkin } from "../../src/skin-select.js";
import { createScriptHost } from "../../src/platform/scripts/host.js";
import { RAW_SAMPLE } from "../_raw-sample.mjs";
import { drawEntry } from "../_v2-draw.mjs";

const TEST_DIR = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const SNAP_DIR = path.join(TEST_DIR, "snapshots");
const INDEX = path.join(SNAP_DIR, "index.json");
const MIXED = path.join(TEST_DIR, "fixtures", "skins-v2", "mixed.toml");
const UPDATE = process.env.UPDATE_SNAPSHOTS === "1";
let fails = 0;
const ok = (c, m) => { console.log((c ? "  ok   " : "  FAIL ") + m); if (!c) fails++; };

if (UPDATE && process.env.CI) {
  console.error("UPDATE_SNAPSHOTS=1 records new snapshots for the owner to review; it does not run in CI.");
  process.exit(1);
}

const NOW = 1793500000;              // fixed clock: chat position, idle slot, idle glance
// The terminal widths a bundled skin is drawn at: narrow (parts dropped, or a lower alternative),
// middle (parts shrunk) and wide (the whole skin). The reactions are drawn wide.
const WIDTHS = [60, 100, 200];
const REACTION_WIDTH = 200;
// A short terminal as well: the Raspberry Pi's built-in panel, 58x16, whose bar gets 56 columns and
// a third of the rows. Every bundled skin is drawn calm at it.
const PANEL = { width: 56, rows: 5 };
// The row budgets a status line under the prompt can grant, and the first above them, each drawn calm
// at 120 columns; and the largest of them on a narrow bar, where Minecraft keeps its two status rows.
const BUDGETS = [1, 2, 3, 4, 5, 6].map((rows) => ({ width: 120, rows })).concat([{ width: 48, rows: 5 }]);

// The session at each moment drawn: its metric values and its reaction.
const reactionTo = (o = {}, values = RAW_SAMPLE) => buildReaction({ st: {}, values, godUntil: 0, exhausted: false, now: NOW, ...o });
const EXHAUSTED = Object.freeze({ ...RAW_SAMPLE, "ratelimit.5h": 100 });
const NO_LISTS = Object.freeze({ ...RAW_SAMPLE, "act.subagents": [], "act.tasklist": [] });
const MOMENTS = {
  calm: { values: RAW_SAMPLE, reaction: reactionTo() },
  ouch: { values: RAW_SAMPLE, reaction: reactionTo({ st: { expr: "ouch", ts: NOW - 0.5 } }) },
  kill: { values: RAW_SAMPLE, reaction: reactionTo({ st: { expr: "kill", ts: NOW - 0.5 } }) },
  god: { values: RAW_SAMPLE, reaction: reactionTo({ godUntil: NOW + 1 }) },
  dead: { values: EXHAUSTED, reaction: reactionTo({ exhausted: true }, EXHAUSTED) },
  // No subagents running and no tasks: the boxes of those lists keep only their titles.
  "no-lists": { values: NO_LISTS, reaction: reactionTo({}, NO_LISTS) },
};

// Every skin drawn: the bundled entries in registry order, then the mixed user skin, which is drawn
// calm at one width only.
const SKINS = [
  ...bundledSkins().map((s) => ({ name: s.name, sel: findSkin(s.name), widths: WIDTHS, panel: true })),
  { name: "mixed", sel: { name: "mixed", file: MIXED, entry: null, game: null, user: true }, widths: [REACTION_WIDTH] },
];

// Every case: each skin calm at each of its widths, a bundled skin calm on the panel and in each row
// budget, then each reaction at the widest.
const CASES = SKINS.flatMap((skin) => [
  ...skin.widths.map((width) => ({ name: `${skin.name}-${width}`, skin, width, moment: "calm" })),
  ...(skin.panel ? [{ name: `${skin.name}-${PANEL.width}x${PANEL.rows}`, skin, ...PANEL, moment: "calm" }] : []),
  ...(skin.panel ? BUDGETS.map((b) => ({ name: `${skin.name}-${b.width}x${b.rows}`, skin, ...b, moment: "calm" })) : []),
  ...Object.keys(MOMENTS).filter((m) => m !== "calm")
    .map((moment) => ({ name: `${skin.name}-${REACTION_WIDTH}-${moment}`, skin, width: REACTION_WIDTH, moment })),
]);

// The scripts get budgets a slow worker start cannot use up: one that runs late or is skipped would
// leave its node on its default look, which is not what the snapshot pins.
const host = createScriptHost({ callBudgetMs: 2000, graceMs: 2000, startupMs: 10000 });

// The nodes whose scripts did not run: each scripted node needs its script's output, each chat one
// result per conversation library it names. A skipped script gives no warning.
function scriptsNotRun(tree, scripts) {
  const missing = [];
  const walk = (pl) => {
    const { r } = pl;
    if (typeof r.p.script === "string" && r.p.script !== "" && !Object.hasOwn(scripts, r.path)) missing.push(`${r.path} (${r.p.script})`);
    const libraries = typeof r.desc.libraries === "function" ? r.desc.libraries(r.p) : [];
    if (libraries.length && (scripts[r.path]?.conversations ?? []).length !== libraries.length) missing.push(`${r.path} (conversation libraries)`);
    pl.kids.forEach(walk);
  };
  if (tree) walk(tree);
  return missing;
}

// One case drawn: its lines and what went wrong on the way (warnings, scripts that did not run).
function draw({ skin, width, rows = Infinity, moment }) {
  const { values, reaction } = MOMENTS[moment];
  const d = drawEntry(skin.sel, { width, rows, values, reaction, now: NOW, scripts: host });
  const warnings = [...d.loaded.warnings, ...d.warnings].map((w) => w.message);
  return { text: d.lines.join("\n") + "\n", warnings, notRun: scriptsNotRun(d.fit.tree, d.scripts) };
}

const readIndex = () => { try { return JSON.parse(readFileSync(INDEX, "utf8")); } catch { return null; } };
const snapshotFiles = () => (existsSync(SNAP_DIR) ? readdirSync(SNAP_DIR).filter((f) => f.endsWith(".txt")).map((f) => f.slice(0, -4)) : []);

try {
  // Start the worker and load every script once, so no case pays for it.
  for (const skin of SKINS) draw({ skin, width: REACTION_WIDTH, moment: "calm" });

  const drawn = CASES.map((c) => ({ ...c, ...draw(c) }));
  for (const c of drawn) {
    ok(c.warnings.length === 0, `${c.name}: drawn without a warning${c.warnings.length ? ` (${c.warnings.join("; ")})` : ""}`);
    ok(c.notRun.length === 0, `${c.name}: every script ran${c.notRun.length ? ` (not: ${c.notRun.join(", ")})` : ""}`);
  }

  if (UPDATE) {
    // A drawing with a warning or a script that did not run is not recorded for the owner.
    if (fails) throw new Error("not recorded: fix the failures above first");
    // One file per distinct drawing, named after the first case that drew it.
    const groups = new Map();
    for (const c of drawn) groups.set(c.text, [...(groups.get(c.text) ?? []), c]);
    const index = {};
    mkdirSync(SNAP_DIR, { recursive: true });
    for (const [text, cases] of groups) {
      const file = cases[0].name;
      writeFileSync(path.join(SNAP_DIR, `${file}.txt`), text);
      for (const c of cases) index[c.name] = file;
    }
    const ordered = Object.fromEntries(CASES.map((c) => [c.name, index[c.name]]));
    writeFileSync(INDEX, JSON.stringify(ordered, null, 2) + "\n");
    const named = new Set(Object.values(ordered));
    for (const f of snapshotFiles()) if (!named.has(f)) rmSync(path.join(SNAP_DIR, `${f}.txt`));
    for (const c of CASES) ok(true, `${c.name}: written to test/snapshots/${ordered[c.name]}.txt`);
  } else {
    const index = readIndex();
    if (!index) {
      ok(false, "no snapshot index at test/snapshots/index.json (run with UPDATE_SNAPSHOTS=1)");
    } else {
      const names = new Set(CASES.map((c) => c.name));
      const unindexed = [...names].filter((n) => !Object.hasOwn(index, n));
      const stale = Object.keys(index).filter((n) => !names.has(n));
      ok(unindexed.length === 0, `every case is in the index${unindexed.length ? ` (missing: ${unindexed.join(", ")})` : ""}`);
      ok(stale.length === 0, `the index names no case that is not drawn${stale.length ? ` (stale: ${stale.join(", ")})` : ""}`);
      for (const c of drawn) {
        const name = index[c.name];
        if (!name) continue;
        const file = path.join(SNAP_DIR, `${name}.txt`);
        if (!existsSync(file)) { ok(false, `${c.name}: no snapshot at test/snapshots/${name}.txt`); continue; }
        const expected = readFileSync(file, "utf8");
        ok(!expected.includes("\r"), `${c.name}: snapshot has LF line endings (.gitattributes keeps it binary)`);
        ok(c.text === expected, `${c.name}: matches test/snapshots/${name}.txt`);
      }
      const named = [...new Set(Object.values(index))];
      const present = named.filter((n) => existsSync(path.join(SNAP_DIR, `${n}.txt`)));
      const contents = new Set(present.map((n) => readFileSync(path.join(SNAP_DIR, `${n}.txt`), "utf8")));
      ok(contents.size === present.length, `no two snapshot files hold the same drawing (${present.length} files, ${contents.size} distinct)`);
      const orphans = snapshotFiles().filter((f) => !named.includes(f));
      ok(orphans.length === 0, `every snapshot file is named in the index${orphans.length ? ` (not: ${orphans.join(", ")})` : ""}`);
    }
  }
} catch (e) {
  ok(false, e.message);
} finally {
  host.close();
}

console.log(fails ? `\n${fails} FAILED` : "\nALL PASS");
process.exit(fails ? 1 : 0);
