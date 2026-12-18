#!/usr/bin/env node
// The Claude Code mod names its version twice: in its manifest and in the hello its hooks module
// sends the bridge. The mod's own test harness can read neither the manifest nor a file, so this
// test keeps the two in step.

import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
let failures = 0;
const ok = (cond, msg) => {
  if (cond) console.log(`  ok   ${msg}`);
  else { console.log(`  FAIL ${msg}`); failures++; }
};

const manifest = JSON.parse(readFileSync(path.join(root, "mod/.claude-plugin/plugin.json"), "utf8"));
const shim = readFileSync(path.join(root, "mod/hooks/index.ts"), "utf8");
const found = /^const VERSION = '([^']+)'\r?$/m.exec(shim);
ok(found !== null, "mod/hooks/index.ts declares its VERSION");
ok(found?.[1] === manifest.version, `the hello's version ${found?.[1]} is the manifest's ${manifest.version}`);

if (failures > 0) process.exit(1);
