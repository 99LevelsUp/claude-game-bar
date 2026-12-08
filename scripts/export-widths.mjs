#!/usr/bin/env node
// Freezes the display width 3.x gives every character the skins draw (vlen in src/kit/text.js),
// as the width corpus a port of the drawing must match:
//
//   node scripts/export-widths.mjs        writes corpus/widths.json
//
// The characters: every one in the corpus's outputs (escape sequences left out), every one in the
// bundled games' files and the corpus's user skin, and every glyph of the image raster at each
// step (src/kit/raster/glyphs.js). Written as { version, widths: { "U+XXXX": width } }, ordered by
// code point. Run it after scripts/harvest-corpus.mjs.

import { readdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { vlen } from "../src/kit/text.js";
import { STEPS, glyphsFor, glyphByChar } from "../src/kit/raster/glyphs.js";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CORPUS = path.join(ROOT, "corpus");
const GAMES = path.join(ROOT, "src", "games");
const ESCAPES = /\x1b\[[0-9;]*m|\x1b\]8;[^\x07\x1b]*(?:\x1b\\|\x07)/g;

const chars = new Set();
// Control characters (line ends among them) are never drawn.
const take = (text) => { for (const ch of text.replace(ESCAPES, "")) if (ch >= " " && ch !== "\x7f") chars.add(ch); };

const cases = existsSync(CORPUS) ? readdirSync(CORPUS, { withFileTypes: true }).filter((e) => e.isDirectory()) : [];
for (const e of cases) {
  const out = path.join(CORPUS, e.name, "output.txt");
  if (existsSync(out)) take(readFileSync(out, "utf8"));
}
for (const game of readdirSync(GAMES, { withFileTypes: true }).filter((e) => e.isDirectory())) {
  for (const f of readdirSync(path.join(GAMES, game.name)).filter((n) => n.endsWith(".toml"))) take(readFileSync(path.join(GAMES, game.name, f), "utf8"));
}
take(readFileSync(path.join(ROOT, "test", "fixtures", "skins-v2", "mixed.toml"), "utf8"));
for (const step of STEPS) for (const g of glyphsFor(step)) take(g.ch);
// The octant characters the raster table leaves out of its steps but still knows.
for (let cp = 0x1cd00; cp <= 0x1cee5; cp++) { const ch = String.fromCodePoint(cp); if (glyphByChar(ch)) take(ch); }
for (const cp of [0x1fbe6, 0x1fbe7]) { const ch = String.fromCodePoint(cp); if (glyphByChar(ch)) take(ch); }

const hex = (cp) => `U+${cp.toString(16).toUpperCase().padStart(4, "0")}`;
const widths = Object.fromEntries([...chars].map((ch) => ch.codePointAt(0)).sort((a, b) => a - b)
  .map((cp) => [hex(cp), vlen(String.fromCodePoint(cp))]));
writeFileSync(path.join(CORPUS, "widths.json"), JSON.stringify({ version: 1, widths }, null, 2) + "\n");
const wide = Object.values(widths).filter((w) => w !== 1).length;
console.log(`froze the width of ${Object.keys(widths).length} characters into corpus/widths.json (${wide} not 1 column)`);
