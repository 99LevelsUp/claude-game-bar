#!/usr/bin/env node
// Admits recorded cases (src/platform/record.js) into the corpus, harvested and captured alike:
//
//   node scripts/sanitize-capture.mjs --out <corpus dir> <case dir>...
//
// For each case:
//   1. it must replay through this 3.x to the bytes and state files it holds (recorded on another
//      platform it cannot be checked here and is rejected);
//   2. its inputs are rewritten: every absolute path in the payload and the session's state (the
//      project folder, the transcript, the home directory, anything else) becomes a placeholder,
//      the project's name becomes "project", the session id "session-1", the session's name
//      "session", the repository's owner and name "owner" and "project" (and the pull request's
//      link with them), each branch name "branch-N", and the files git reports changed "file-N".
//      What the skin's scripts returned stays as recorded: a chat line made from a value replaced
//      here still names it, and step 4 then rejects the case;
//   3. the rewritten case is drawn again through 3.x, and what that draws becomes its output and
//      its state after;
//   4. it fails closed: a case in which any file name or byte still holds the host's user name,
//      computer name or domain, a home path (in any slash form, JSON-escaped or in a file URL), one
//      of the values step 2 replaced, or something that looks like a token is rejected, and nothing
//      of it is written. The reason is printed, never the value.
// Admitted cases are written to <corpus dir>/<case name>. The exit code is 1 when any case was
// rejected.
//
// It runs in a temp directory of its own: nothing it draws touches the live runtime directory.

import { mkdtempSync, mkdirSync, writeFileSync, readdirSync, readFileSync, renameSync, rmSync, existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { sandboxEnv } from "../test/_sandbox-env.mjs";

const SANDBOX = mkdtempSync(path.join(os.tmpdir(), "gamebar-sanitize-"));
Object.assign(process.env, sandboxEnv(SANDBOX));
delete process.env.GAMEBAR_CAPTURE;
delete process.env.DOOMBAR_CAPTURE;
process.on("exit", () => { try { rmSync(SANDBOX, { recursive: true, force: true }); } catch { /* left for the sweep */ } });

const { readCase, replayCase, compareReplay, encode } = await import("../src/platform/record.js");
const { renderSessionWith } = await import("../src/render-core.js");
const { runScripts } = await import("../src/kit/skin/scripts.js");
const { fileStore } = await import("../src/kit/skin/warnings.js");
const { sidKey } = await import("../src/platform/runtime.js");

const render = (o) => renderSessionWith(runScripts, o);
export const replay = (dir) => replayCase(dir, render, { fileStore });

const WIN = process.platform === "win32";
const WORK = WIN ? "C:\\work" : "/work";
const PROJECT = WIN ? "C:\\work\\project" : "/work/project";
const HOME = WIN ? "C:\\home" : "/home/user";
const NEW_SID = "session-1";

const isAbsolute = (s) => typeof s === "string" && (/^[A-Za-z]:[\\/]/.test(s) || /^\\\\/.test(s) || /^\/[^/]/.test(s));
const walkStrings = (v, fn) => {
  if (typeof v === "string") fn(v);
  else if (Array.isArray(v)) v.forEach((x) => walkStrings(x, fn));
  else if (v && typeof v === "object") Object.entries(v).forEach(([k, x]) => { fn(k); walkStrings(x, fn); });
};
const mapStrings = (v, fn) => {
  if (typeof v === "string") return fn(v);
  if (Array.isArray(v)) return v.map((x) => mapStrings(x, fn));
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [fn(k), mapStrings(x, fn)]));
  return v;
};
const parseJson = (text) => { try { return { ok: true, v: JSON.parse(text) }; } catch { return { ok: false }; } };
const jsonLines = (text) => text.split("\n").map((l) => (l ? parseJson(l) : { ok: false }));

// --- What is replaced ----------------------------------------------------------------------------
// The session's git snapshots: the checkpoint's `git` and the journal's git events.
function gitSnapshots(before) {
  const out = [];
  for (const [alias, bytes] of before) {
    if (!alias.startsWith("runtime/")) continue;
    const text = bytes.toString("utf8");
    if (alias.endsWith(".jsonl")) {
      for (const l of jsonLines(text)) if (l.ok && l.v && l.v.ev && l.v.ev.git) out.push(l.v.ev.git);
    } else {
      const j = parseJson(text);
      if (j.ok && j.v && typeof j.v === "object" && j.v.git) out.push(j.v.git);
    }
  }
  return out;
}

// [found, replacement] pairs, longest found first.
function replacements(record, before) {
  const pairs = new Map();
  const add = (from, to) => { if (typeof from === "string" && from && from !== to && !pairs.has(from)) pairs.set(from, to); };
  const p = record.payload && typeof record.payload === "object" ? record.payload : {};
  const ws = p.workspace && typeof p.workspace === "object" ? p.workspace : {};
  const cwd = p.cwd || ws.current_dir;
  if (cwd) {
    add(cwd, PROJECT);
    const name = path.basename(String(cwd).replace(/[/\\]+$/, ""));
    if (name.length >= 3) add(name, "project");
  }
  if (p.transcript_path) add(p.transcript_path, path.join(WORK, `${NEW_SID}.jsonl`));
  if (p.session_id) { add(String(p.session_id), NEW_SID); add(sidKey(p.session_id), sidKey(NEW_SID)); }
  if (p.session_name) add(String(p.session_name), "session");
  const repo = ws.repo && typeof ws.repo === "object" ? ws.repo : {};
  if (repo.host) add(String(repo.host), "example.com");
  if (repo.owner) add(String(repo.owner), "owner");
  if (repo.name) add(String(repo.name), "project");
  const pr = p.pr && typeof p.pr === "object" ? p.pr : {};
  if (typeof pr.url === "string" && pr.url) add(pr.url, `https://example.com/owner/project/pull/${Number.isInteger(pr.number) ? pr.number : 1}`);
  let n = 0;
  for (const g of gitSnapshots(before)) {
    if (typeof g.br === "string" && g.br && !pairs.has(g.br)) add(g.br, `branch-${++n}`);
  }
  add(os.homedir(), HOME);
  // Every other absolute path in the payload, the environment and the session's state.
  let k = 0;
  const placeholder = (s) => [WORK, HOME].some((p) => s === p || s.startsWith(p + path.sep));
  const other = (s) => { if (isAbsolute(s) && !pairs.has(s) && !placeholder(s)) add(s, path.join(WORK, `path-${++k}${path.extname(s)}`)); };
  walkStrings(record.payload, other);
  walkStrings(record.env, other);
  for (const g of gitSnapshots(before)) walkStrings(g, other);
  return [...pairs.entries()].sort((a, b) => b[0].length - a[0].length);
}

// `s` with every pair replaced, in its plain, forward-slash and JSON-escaped forms.
function replaceAll(s, pairs) {
  let t = s;
  for (const [from, to] of pairs) {
    const forms = [[from, to], [from.replace(/\\/g, "/"), to.replace(/\\/g, "/")], [JSON.stringify(from).slice(1, -1), JSON.stringify(to).slice(1, -1)]];
    for (const [a, b] of forms) if (a && t.includes(a)) t = t.split(a).join(b);
  }
  return t;
}

// The files git reports changed, one line each: their names go, their count stays.
const STATUS_LINE = /^(.{2}) .*$/;
function scrubStatus(st) {
  let n = 0;
  return typeof st === "string" ? st.split("\n").map((l) => (l.trim() && STATUS_LINE.test(l) ? l.replace(STATUS_LINE, (m, x) => `${x} file-${++n}`) : l)).join("\n") : st;
}
function scrubFile(alias, bytes, pairs) {
  let text = bytes.toString("utf8");
  if (alias.startsWith("runtime/")) {
    if (alias.endsWith(".jsonl")) {
      text = text.split("\n").map((l) => {
        const j = l ? parseJson(l) : { ok: false };
        if (!j.ok || !j.v || !j.v.ev || !j.v.ev.git) return l;
        j.v.ev.git.st = scrubStatus(j.v.ev.git.st);
        return JSON.stringify(j.v);
      }).join("\n");
    } else {
      const j = parseJson(text);
      if (j.ok && j.v && typeof j.v === "object" && j.v.git && typeof j.v.git.st === "string") {
        j.v.git.st = scrubStatus(j.v.git.st);
        text = JSON.stringify(j.v);
      }
    }
  }
  return Buffer.from(replaceAll(text, pairs));
}

// --- The fail-closed scan ------------------------------------------------------------------------
const TOKENS = [
  /\bsk-[A-Za-z0-9_-]{20,}/, /\bgh[pousr]_[A-Za-z0-9]{20,}/, /\bgithub_pat_[A-Za-z0-9_]{20,}/, /\bxox[abprs]-[A-Za-z0-9-]{10,}/,
  /\bAKIA[0-9A-Z]{16}\b/, /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/, /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
  /\bBearer\s+[A-Za-z0-9._~+/-]{20,}/,
];
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const word = (s) => new RegExp(`(?<![A-Za-z0-9])${escapeRe(s)}(?![A-Za-z0-9])`, "i");
const pathForms = (p) => [p, p.replace(/\\/g, "/"), JSON.stringify(p).slice(1, -1), pathToFileURL(p).href.replace(/^file:\/+/, "")];

function needles(originals) {
  const host = [];
  const add = (what, v) => { if (typeof v === "string" && v.trim()) host.push([what, word(v.trim())]); };
  add("the host's user name", os.userInfo().username);
  add("the host's computer name", os.hostname());
  add("the host's computer name", process.env.COMPUTERNAME);
  add("the host's domain", process.env.USERDOMAIN);
  add("the host's domain", process.env.USERDNSDOMAIN);
  const home = os.homedir();
  for (const f of pathForms(home)) host.push(["a home path", new RegExp(escapeRe(f), "i")]);
  host.push(["a user profile path", WIN ? /[A-Za-z]:(\\\\|\\|\/)Users(\\\\|\\|\/)/i : /\/(home|Users)\/(?!user\b)[^/\s"]+/]);
  // A path anywhere, a name as a word of its own ("main" is not in "domain").
  for (const [what, v] of originals) {
    if (v.length < 3) continue;
    if (/[\\/]/.test(v)) for (const f of pathForms(v)) host.push([`the original ${what}`, new RegExp(escapeRe(f), "i")]);
    else host.push([`the original ${what}`, word(v)]);
  }
  for (const t of TOKENS) host.push(["something that looks like a token", t]);
  return host;
}

// The reason a case directory is not clean, or null.
function scan(dir, originals) {
  const checks = needles(originals);
  const files = [];
  const walk = (rel) => {
    for (const e of readdirSync(path.join(dir, rel), { withFileTypes: true })) {
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) walk(r); else files.push(r);
    }
  };
  walk("");
  for (const f of files) {
    const text = `${f}\n${readFileSync(path.join(dir, f), "utf8")}`;
    for (const [what, re] of checks) if (re.test(text)) return `${f} still holds ${what}`;
  }
  return null;
}

// --- Admission -----------------------------------------------------------------------------------
function writeTree(dir, entries) {
  for (const [rel, bytes] of entries) {
    const p = path.join(dir, ...rel.split("/"));
    mkdirSync(path.dirname(p), { recursive: true });
    writeFileSync(p, bytes);
  }
}

// Admits the case at `caseDir` as <outDir>/<name>: { ok: true } or { ok: false, reason }.
export function admit(caseDir, outDir, name = path.basename(caseDir)) {
  let read;
  try { read = readCase(caseDir); } catch (e) { return { ok: false, reason: `not a case (${e.message})` }; }
  const { record, before } = read;
  if (record.platform !== process.platform) return { ok: false, reason: `recorded on ${record.platform}, cannot be replayed on ${process.platform}` };
  const first = replay(caseDir);
  const diffs = first.skipped ? [first.skipped] : compareReplay(caseDir, first);
  if (diffs.length) return { ok: false, reason: `does not reproduce through 3.x: ${diffs.join("; ")}` };

  const pairs = replacements(record, before);
  const originals = pairs.filter(([from]) => from !== os.homedir()).map(([from]) => ["value it replaced", from]);
  const clean = mapStrings(record, (s) => replaceAll(s, pairs));
  const fresh = (alias) => replaceAll(alias, pairs);
  const files = {};
  const entries = [];
  for (const [alias, f] of Object.entries(record.files || {})) files[fresh(alias)] = { ...f };
  for (const [alias, bytes] of before) entries.push([`state/before/${fresh(alias)}`, scrubFile(alias, bytes, pairs)]);
  clean.files = files;

  mkdirSync(outDir, { recursive: true });
  const tmp = mkdtempSync(path.join(outDir, `.${name}-`));
  try {
    // Drawn again from the rewritten inputs: its output and state after are the case's.
    writeTree(tmp, [...entries, ["case.json", Buffer.from(encode(clean, 2) + "\n")], ["output.txt", Buffer.alloc(0)]]);
    const again = replay(tmp);
    if (again.skipped) return { ok: false, reason: again.skipped };
    if (again.diverged.length) return { ok: false, reason: `the rewritten case does not replay: ${again.diverged.join("; ")}` };
    for (const [alias, bytes] of again.after) {
      files[alias].after = bytes !== null;
      if (bytes !== null) entries.push([`state/after/${alias}`, bytes]);
    }
    if (clean.scriptState) clean.scriptState.after = again.scriptState;
    rmSync(tmp, { recursive: true, force: true });
    mkdirSync(tmp);
    writeTree(tmp, [...entries, ["case.json", Buffer.from(encode(clean, 2) + "\n")], ["output.txt", again.output]]);
    const check = compareReplay(tmp, replay(tmp));
    if (check.length) return { ok: false, reason: `the rewritten case does not replay byte for byte: ${check.join("; ")}` };
    const dirty = scan(tmp, originals);
    if (dirty) return { ok: false, reason: dirty };
    const target = path.join(outDir, name);
    rmSync(target, { recursive: true, force: true });
    renameSync(tmp, target);
    return { ok: true };
  } finally {
    if (existsSync(tmp)) rmSync(tmp, { recursive: true, force: true });
  }
}

function main(argv) {
  const at = argv.indexOf("--out");
  const out = at >= 0 ? argv[at + 1] : null;
  const dirs = argv.filter((a, i) => i !== at && i !== at + 1);
  if (!out || !dirs.length) {
    console.error("usage: node scripts/sanitize-capture.mjs --out <corpus dir> <case dir>...");
    return 2;
  }
  let rejected = 0;
  for (const dir of dirs) {
    const r = admit(path.resolve(dir), path.resolve(out));
    if (r.ok) console.log(`admitted ${path.basename(dir)}`);
    else { rejected += 1; console.log(`rejected ${path.basename(dir)}: ${r.reason}`); }
  }
  return rejected ? 1 : 0;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === path.resolve(process.argv[1])) process.exitCode = main(process.argv.slice(2));
