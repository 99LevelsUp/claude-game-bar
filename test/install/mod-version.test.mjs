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

// The mod reads each forwarded setting by a literal name (`$.env.get` takes no other), so its list
// and the binary's `FORWARDED_ENV` are kept in step here. COLUMNS and LINES are left out on purpose:
// the child draws for the status line's own size.
const host = readFileSync(path.join(root, "crates/gamebar/src/host/mod.rs"), "utf8");
const forwarded = /pub const FORWARDED_ENV: &\[&str\] = &\[([^\]]*)\]/.exec(host);
ok(forwarded !== null, "crates/gamebar/src/host/mod.rs declares FORWARDED_ENV");
const binaryNames = [...(forwarded?.[1] ?? "").matchAll(/"([A-Z_]+)"/g)].map(m => m[1]).filter(n => n !== "COLUMNS" && n !== "LINES").sort();
const modNames = [...shim.matchAll(/\$\.env\.get\('([A-Z_]+)'\)/g)].map(m => m[1]).sort();
ok(binaryNames.length > 0 && JSON.stringify(modNames) === JSON.stringify(binaryNames), `the mod forwards the binary's settings (mod ${modNames.length}, binary ${binaryNames.length})`);

// The mod and the binary each name the line protocol they speak; a bump on one side alone would
// leave every session on its mismatch notice.
const modProtocol = /^const PROTOCOL = (\d+)\r?$/m.exec(shim);
const lines = readFileSync(path.join(root, "crates/gamebar/src/bar/lines.rs"), "utf8");
const binaryProtocol = /^pub const PROTOCOL: u64 = (\d+);\r?$/m.exec(lines);
ok(modProtocol !== null && binaryProtocol !== null, "the mod and the binary each declare PROTOCOL");
ok(modProtocol?.[1] === binaryProtocol?.[1], `the mod speaks protocol ${modProtocol?.[1]} and the binary ${binaryProtocol?.[1]}`);

// The binary's `retire-3x` mode removes 3.x's wiring only for a Claude Code at the mod's lowest
// version or later. It reads that floor from this same manifest, in the `>=X.Y.Z` form it parses.
const retire = readFileSync(path.join(root, "crates/gamebar/src/retire.rs"), "utf8");
ok(retire.includes('include_str!("../../../mod/.claude-plugin/plugin.json")'), "retire-3x reads the mod's manifest");
ok(/^>=\d+\.\d+\.\d+$/.test(manifest.engines?.["claude-code"] ?? ""), `the mod's floor ${manifest.engines?.["claude-code"]} reads as >=X.Y.Z`);

if (failures > 0) process.exit(1);
