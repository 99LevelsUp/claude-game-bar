#!/usr/bin/env node
// The Claude Code mod names its version twice: in its manifest and in the hello its hooks module
// sends the bar's process. The mod's own test harness can read neither the manifest nor a file, so
// this test keeps the two in step, and with the binary's own version (the workspace's in
// Cargo.toml): a process whose version is not the one the mod wants looks for that version's binary
// and draws as behind until it finds one, so a release with the two apart would show every session
// as behind.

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

const cargo = readFileSync(path.join(root, "Cargo.toml"), "utf8");
const workspace = /^\[workspace\.package\]\r?\n(?:(?!\[).*\r?\n)*?version = "([^"]+)"/m.exec(cargo);
ok(workspace !== null, "Cargo.toml names the workspace's version");
ok(workspace?.[1] === manifest.version, `the binary's version ${workspace?.[1]} is the manifest's ${manifest.version}`);

if (failures > 0) process.exit(1);
