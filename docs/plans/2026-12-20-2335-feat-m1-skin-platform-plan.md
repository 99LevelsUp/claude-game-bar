---
title: claude-game-bar 4.0.0 (M1) skin platform - Plan
type: feat
date: 2026-12-20
origin: docs/spec/4.0-spec.md
artifact_contract: ce-unified-plan/v1
product_contract_source: legacy-requirements
execution: code
---

# claude-game-bar 4.0.0 (M1) skin platform - Plan

**Target code base:** branch `feat/remove-3x` at `326a1af` (PR #184, the tree after 3.x was removed). Every code path below is relative to that tree. The functional specification `docs/spec/4.0-spec.md` is the origin; its requirement IDs are this plan's requirement IDs.

---

## Goal Capsule

- **Objective:** The owner installs 4.0.0 on Windows and on the Pi from the plugin marketplace; every terminal session draws a Luau skin under the prompt; skins come from added sources and update on their own; a new skin can be written against the binding contract with live redraw and readable errors (spec §6, M1).
- **Means:** Delete the TOML engine early (the bar draws a plain line meanwhile), build the Luau runtime, the element catalogue and a cell composer, then switch the bar to an embedded Luau minimal skin; skins, the skin command and the install chain follow (KTD2).
- **Authority:** The spec (`docs/spec/4.0-spec.md`, Appendix A) wins on product behaviour; this plan's KTDs win on mechanism within it; a unit overrides neither. A conflict found during work goes to the owner, never resolved silently.
- **Stop conditions:** Stop and ask the owner when a gate (U5, U6, U7) gives a result that its fallback does not cover, when a settled decision proves unworkable, or when the default of an Open Question below proves unworkable.
- **Execution profile:** Six pull requests, in order (Implementation Units). Each merges only on the owner's "mergni". No version bump inside these PRs. After PR6 the owner's release PR raises Cargo, the lockfile, the plugin manifest, the mod constant and the marketplace pin from 4.0.0-alpha.0 to 4.0.0; the owner then tags `v4.0.0`.
- **Who finishes:** The implementing agent builds, tests and opens each PR; the owner runs the visual measurements (U5), approves each merge and creates the release tag.

---

## Product Contract

### Summary

M1 turns the current Rust bar, which still draws TOML skins through a statusLine-shaped pipeline, into the skin platform the spec describes: a hard-sandboxed Luau runtime, the M1 element catalogue drawn through a cell composer, a metric registry with the renamed catalogue, skins from GitHub sources with a `/game-bar skin` command, and a signed install through the plugin marketplace. It ships the minimal skin (compiled in) and the test skin, and no game skin.

### Problem Frame

The spec fixed what 4.0 does (19.–20.12.2026). A gap analysis of every M1 requirement against `326a1af` found three things that shape the work: most of the runtime does not exist yet (no Luau, no cell model, no skin sources, no install chain); several pieces the spec drops are still in the tree (`retire-3x`, settings-file wiring, the 3.x env list, the npm asset store); and the current renderer draws ANSI strings with JavaScript-parity arithmetic, so the new elements cannot be grafted onto it.

### Requirements

The requirements are the M1 requirements of `docs/spec/4.0-spec.md` §6, cited by their spec IDs; this plan does not restate them. The M1 set:

- **Installation:** INST-1 to INST-10.
- **Surfaces:** SURF-1 to SURF-11, SURF-14; SURF-13 when U5 shows clicks are delivered.
- **Metrics:** MET-1 to MET-6, MET-8 to MET-41.
- **Skins:** SKIN-1 to SKIN-14.
- **Scripts:** SCR-1 to SCR-17.
- **Elements:** EL-1 to EL-3, EL-10 to EL-13, EL-20, EL-21, EL-25 to EL-28, EL-30, EL-40, EL-54 (simple), EL-60 (override).
- **Configuration, data, performance, safety, development:** CFG-1 to CFG-6, DATA-1 to DATA-8, PERF-1 to PERF-6 and PERF-8 (PERF-4's raster clause is M2), SAFE-1 to SAFE-9, DEV-1 to DEV-10.

### Key Decisions

The product decisions are the owner's, recorded in the spec's Appendix A (decisions 1–36 and D1–D6); they govern the requirements above and are not repeated here.

### Scope Boundaries

- M2 and later: SURF-12, EL-41, EL-50 to EL-53, EL-54 (full), EL-60 test card, EL-61, RAS-1 to RAS-8, PERF-7, DEV-11, MET-7, SKIN-15 to SKIN-17. Existing raster code (`crates/gamebar-core/src/raster/`) keeps its behaviour for M2; M1 changes only the glyph step ladder (U3 removes its persistence, U21 replaces its selection), the imports U8 and U9 replace, and the location of its test images (U3).
- O-4 and O-5 are not M1. O-6 (a CLI for skin development) is not built: the skin command is the only skin interface (SKIN-10).
- No game skin in M1. The TOML DOOM and Minecraft skins stop drawing on `master` at PR2 (U25); they return as Luau skins in M2.1 and M2.2. 3.x users are not affected: 3.x does not run from `master`.

#### Deferred to Follow-Up Work

- When U5 shows that Claude Code does not deliver clicks on the status line, SURF-13 moves to M2 together with the click handling of EL-1 (`on_click` is accepted by the catalogue but never invoked) and EL-40 (scrolling by click); U31 is then dropped from PR5.

#### Considered and not built

- A compatibility adapter that lets TOML skins run on the Luau runtime: no TOML skin survives M1 (spec §8), so it would be built only to be deleted.
- A separate watchdog process for a Luau call stuck inside a native builtin: SURF-8's stuck flag already makes the mod restart such a process (KTD6). Evidence that would change this: U7 measures builtins that run longer than 5 s on inputs the sandbox allows.

### Sources

- Spec: `docs/spec/4.0-spec.md` (requirements, §4 authoring model, §5 catalogue, §6 milestones, §7 open items, Appendix A).
- Superseded plans, what they still contribute is listed in Appendix A: `docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`; the Luau layout plan and the per-session bar plan on branch `docs/ideation-per-session-luau` (`docs/plans/2026-12-17-1305-feat-luau-layout-scripts-plan.md`, `docs/plans/2026-12-17-1827-refactor-per-session-bar-plan.md`).
- Mod prototype (machine-local, best effort; a missing copy is not a blocker and the spec governs any disagreement): `D:/Smeti/Dev/Claude/cgb-proto/.context/compound-engineering/ce-prototype/2026-12-16-cc-mod-surfaces/decisions.md`.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Base and order.** Work starts on the tree of PR #184; PR #184 merges before PR1. Each PR leaves `master` building, tested and drawing: a TOML skin after PR1, U25's plain line after PR2 and PR3, a Luau skin from PR4.
- KTD2. **Delete first, then build, then switch (owner decision Q3, 21.12.2026).** U25 opens PR2 by deleting the TOML engine, `games/` and the layout corpus; until PR4 the bar draws a plain one-line Rust output of the collected values. Metrics then move to typed values directly (U8) and `js.rs` goes when its last user has left (U9). The Luau runtime, elements and composer land in PR2 and PR3; PR4 switches the bar to the Luau minimal skin. Rationale: PR1's removals already break most of the layout corpus (62 of 100 cases draw DOOM), `master` is not released before PR6, and an adapter would be written only to be deleted; metric correctness is guarded by the value corpus, not by a picture.
- KTD3. **One drawing target: a cell buffer.** Every element draws into a per-surface buffer of cells (glyph, foreground RGBA, optional background RGBA, link); ANSI is produced only by one emitter at the end. The simple composer (EL-54 M1 rules) and blank-cell output (SURF-14) live in the buffer. Rationale: RGBA (EL-2), overlap (EL-13) and the bar's colour swap (EL-26) all need per-cell state the string renderer lacks (`crates/gamebar-core/src/nodes/paint.rs:4-13`).
- KTD4. **An element is a plain table; the bar compares after Luau runs (owner decision Q4, 21.12.2026).** Constructors return an ordinary table holding the element's properties and children. Its shared, locked metatable carries only `__index` for `measured` (a key never stored, so the lookup always reaches it) and a `__newindex` that refuses writing `measured`; everything else is the table itself, so every builtin the sandbox keeps, `pairs` and the compiler's fast paths work unchanged and skins compile at full optimisation. The skin environment has no `rawset` (KTD5, owner decision Q8), so the only way to store `measured` passes the refusing `__newindex`. Once per frame, after all of that frame's Luau entries (rebuilds, resumes, `on_click`, `item` builders) and before layout, the bar walks the live trees of the surfaces they could touch and compares them with its typed snapshot; the differences are the writes SCR-7 and SCR-11 react to, and a changed subtree drops its cached `measured` up to the root (SCR-9). A frame in which no Luau ran costs no walk. The comparison's rules: the snapshot holds a strong reference to every attached element table, so an identity cannot be reused while it is compared; children are compared as the ordered list of child identities, properties by value (nested tables by value, within the depth limit); an element table that appears twice in the attached trees, or a cycle of elements, fails the surface with a message naming the element (a visited set on the walk; owner decision Q6); a raw `measured` key fails the surface. Reading `measured` inside a Luau entry first compares that element's subtree (or computes it fresh for an element not attached to a tree), so a value read after a write in the same entry is never stale. The comparison and decoding time counts towards the frame's 30 ms script total (KTD6). Function children (SCR-8) run during layout, after that comparison: after each function child returns, before the next one runs, the bar walks the attached trees and the elements earlier function children returned, and any change outside the element this function returned fails the surface with a message naming the function's cell (owner decision Q9); the returned element is then recorded as a new subtree. These walks run only on frames that lay out, once per function child called, and count towards the 30 ms total. The bar holds only attached elements, so detached elements and their cycles are freed by the ordinary collector. The `vars` table (SCR-10) is a plain table compared the same way, per top-level key. U7 measures the walk on the Pi: if the once-per-frame comparison of a 500-element tree with 20 changed properties takes more than 1 ms, the element model falls back to userdata (Q4 option B) before PR3 starts.
- KTD5. **Sandbox by removal, then lock.** The bar creates the Luau state, removes `loadstring`, `getfenv`, `setfenv`, `newproxy` and the filesystem `require` that mlua installs (`mlua-0.12.3/src/luau/mod.rs`, `configure_luau`), limits `collectgarbage` to `"count"`, removes `print` and the `os` library (Luau's `print` writes to the process's stdout, which is the protocol channel to the mod; time comes from `metrics.system.clock`), removes `rawset` (the one way to store the read-only `measured` key past the element's `__newindex`; owner decision Q8), seeds `math.random` with a fixed seed per state so equal inputs give equal frames (SCR-1), installs its own package-confined `require`, then calls `sandbox(true)`. Every chunk the bar loads (the entry script, `require`, a live reload) is loaded in text mode, so precompiled bytecode is refused. The hostile-skin test asserts each removed global is `nil` and that nothing a script does reaches stdout.
- KTD6. **Script budgets (O-2).** CPU deadline per call, enforced by Luau's interrupt against the processor time of the thread (owner's decision 25.12.2026, #195; first built against a monotonic clock), with 300 ms per frame and 2 s for loading on the clock as a backstop: 200 ms for loading the skin's chunks, 20 ms for a surface function or function child, 5 ms for one coroutine resume, 20 ms for an `on_click`, 50 ms for sampling a scale at build. Memory cap 32 MiB per skin state, garbage collected after a memory error. Because the interrupt fires only on Luau calls and loop back-edges, every call's elapsed time is also checked when it returns, and an overrun counts as a budget failure even when it ended on its own (a long native builtin or a slow host function). Totals per frame: at most 256 live coroutines per skin state and 30 ms of script time across every script entry of one frame (surface functions, function children, `item` builders, scale sampling, resumes, `on_click`); each call gets the smaller of its own deadline and what remains of the frame's 30 ms, and past either total the surface that started the work fails (SCR-14). A call stuck inside a native builtin past the deadline is left to SURF-8: the render thread is marked stuck and the mod restarts the process. The mod counts such stuck restarts per session and passes the count in its `hello`; a bar started after a stuck restart draws the minimal skin with the host cell's `!` and an error line naming the skin, until the user selects a skin again or the skin's files change. U7 confirms these values on the Pi; a value off by more than a factor of two goes back to the owner.
- KTD7. **Portable scales.** `linear` and `log` in the standard library are recognisable descriptors that Rust evaluates with the `libm` crate (SCR-1); their readable Luau body is kept as documentation and as the fallback for a copied scale. A user scale is sampled through Luau under KTD6.
- KTD8. **Typed metric values.** A new `MetricValue` (number, text, enum, duration, time, money, percent, ratio, items with keys, series, counts) with the semantic type from the catalogue replaces `js::Value` in the metrics layer and the `Host` trait. No adapter: the TOML renderer is gone before U8 (KTD2).
- KTD9. **Demand-driven registry.** A metric registry knows each metric's source, default frequency, hard bounds and type. Reading `metrics.x.value` or binding `metrics.x` registers demand; a producer runs only while there is demand and a source. Each value carries its measurement time and failure count; it becomes absent after three times its frequency or two failures in a row (MET-1).
- KTD10. **Leases are files plus a non-blocking lock.** One file per source and key in the runtime directory holds the value and its measurement time; readers never lock; a stale value is re-measured by whoever takes `FileLock` with wait 0, off the render thread, written atomically. Reuses `crates/gamebar/src/lock.rs` and the atomic write in `crates/gamebar/src/assets/lock.rs`.
- KTD11. **Shared rate writes on a writer thread.** The render publishes its readings; a writer thread merges them into the rate file under the lock and keeps a pending write with its change time until it lands (DATA-4, DATA-6). The frame never waits.
- KTD12. **Skin package format.** A release asset `<name>-<version>.tar.gz` with one root folder `package/`, so the hardened unpacker (`crates/gamebar/src/assets/unpack.rs`) keeps its entry rules unchanged. `skins.json` schema version 1: per skin `name`, `version`, `contract`, `sha256`; the asset name is always `<name>-<version>.tar.gz`, built only after name and version pass their SAFE-8 checks. The unpacker accepts only regular files and folders (its current acceptance of tar "continuous" entries is removed) and skips only extended headers. The marker is `skin-marker.json` (source, package, version, sha256) written by the bar after verification. The hashes remembered at first install live in one record at the skins folder's root (`skins/.hashes.json`, beside the store lock), keyed by source, name and version; cleaning, `use` from another source and repair never remove an entry.
- KTD13. **Slash command round trip.** The mod registers `/game-bar` and answers `command.run` itself: it sends `{type:"command", id, args}` to the bar and awaits `{type:"reply", id, text}` for at most 3 s, then answers with the reply or a "bar did not answer" line. The bar's reader thread answers at once; downloads, unpacking and size counts run on a worker thread, so `add`, `update` and `use` of a missing skin reply "downloading …" and report the result, or the SKIN-12 confirmation, later as a toast. Toasts use the mod's warning path (once per text), never the `notice` line, which replaces the frame. Every skin-supplied string in a reply or toast passes the cell sanitiser (U11) and is cut to one line. Session events stay fire-and-forget (SAFE-6). See Open Question Q2.
- KTD14. **Confirmation by repeating the command.** A package whose verified archive crosses the SKIN-12 threshold is measured completely in a bounded streaming pass that counts decompressed bytes and entries without writing them; the bar then reports name, size and file count with the exact command to confirm (`/game-bar skin update <skin> confirm`, or `use … confirm`). The confirmation is bound to the package's sha256 and those totals; only that command installs it, and unpacking stops if it passes the confirmed totals.
- KTD15. **Verified bytes run (INST-7).** The release signs, with Ed25519, a manifest of version, target and SHA-256. Placement copies into a staging folder, verifies, renames into the owner-only version folder and marks the binary read-only. Verification happens where the trust starts (owner decision Q5, 21.12.2026): the install script checks its pinned SHA-256 before the first run, `install` checks the signed manifest before placement (a guard against wrong or damaged placement), and the mod, which comes from the signed plugin marketplace, verifies the binary's SHA-256 and the manifest's Ed25519 signature with `crypto.subtle` right before every start and handover; a failure latches one notice and starts nothing. If U6 shows that `crypto.subtle` lacks Ed25519, the mod checks only the SHA-256 against the manifest that `install` verified (owner decision Q7). The binary still hashes itself at start, but only as a guard against accidental damage (a half-written file): a missing or mismatched manifest sends one notice and no frames. Malicious code under the user's own account is outside the threat model (spec INST-7). The mod starts an unverified binary only when its development option names that binary's path explicitly (never by path classification); it then marks it as a development build in the host cell. A binary counts as installed only when its canonical path lies inside the install directory's version folders, checked before the signature. A failed handover keeps the running binary, or restarts the previous version only after verifying it again (INST-6). The owner's public key is compiled in.
- KTD16. **Pins for collection (INST-10).** Each running bar holds an exclusive OS lock on `pins/<pid>.lock` in its version folder; the daily collector skips a folder whose pin locks cannot all be taken. Last use is the newest pin file's time, written once at start, never on the frame path.
- KTD17. **`vars` change times in the same file.** `skin-data/<skin>/vars.luau` is one hand-editable literal `{ values = { … }, changed = { … } }`, replaced atomically, so a value and its change time always move together (DATA-7 lists only this file). A removed key stays in `changed` as a deletion with its time for 30 days, so a process holding an older edit cannot bring it back. A value whose change time did not move while the value did (a hand edit) counts as changed at the file's modification time.
- KTD18. **Golden frames are two files per size.** `<skin>/<w>x<h>.rects` (every element's column, row, `ch_width`, `ch_height`, as DEV-10 prints them) is compared exactly in CI; `<skin>/<w>x<h>.cells` (glyph, colours) is compared outside CI and accepted by the owner through `cargo xtask golden accept` (D2).
- KTD19. **Spec wins on small differences.** Where the code and the spec differ in detail (the money ladder of MET-2, MET-5 dropping only the reset time, `activity.errors` defaulting to 0, the `single` line-set name), the code follows the spec; the units align it without asking.

### High-Level Technical Design

The frame path after PR4. Luau runs only when structure changes; most frames refresh bindings in Rust.

```mermaid
flowchart TB
  MOD[mod: StatusLine, events, /game-bar] -->|JSON lines| BAR[bar process]
  BAR --> REG[metric registry: demand, age, leases]
  REG -->|presence or enum change| SCHED[rebuild scheduler]
  SCHED -->|surfaces.under| LUA[Luau state: sandbox, budgets, vars, coroutines]
  LUA -->|plain-table tree| TREE[element tree with bindings]
  REG -->|values each frame| TREE
  TREE --> LAYOUT[grid solver: widths then heights, safety net]
  LAYOUT --> CELLS[cell buffer + simple composer]
  CELLS --> EMIT[ANSI emitter, blank cells]
  EMIT -->|frame| MOD
```

The order of the PRs follows the dependency chain the gap analysis forced:

```mermaid
flowchart TB
  P184[PR #184 merged] --> PR1[PR1 clean base]
  PR1 --> PR2[PR2 gates and foundations]
  PR2 --> PR3[PR3 Luau runtime and elements]
  PR3 --> PR4[PR4 render switch and deletion]
  PR4 --> PR5[PR5 skins and the skin command]
  PR5 --> PR6[PR6 install and release]
```

### Assumptions

- The O-1 measurement (U5) is run by the owner in the mod prototype; until it reports, the composer emits a blank cell as a space with the default background, which the prototype capsule already observed passing the underlay through.
- `claude plugin test` can run headless in CI (O-7); if U6 shows it cannot, DEV-5 is met by running the mod tests on a self-hosted runner, and that becomes an owner question.
- Below-normal priority, the per-session process model, version handover and the protocol stay as built; the units listed under "Kept as built" must not regress them.

### Open Questions

Owner decisions. Each has a recommended default; work proceeds on the default until the owner answers.

- Q1. **SAFE-9 and `install` — decided 21.12.2026.** SAFE-9 holds without exception: `install` and `uninstall` start `claude` only as a real executable, directly, with fixed arguments; where only `claude.cmd` exists they print the commands to paste. The spec's INST-2 is amended (U35).
- Q2. **SAFE-6 and the skin command — decided 21.12.2026.** SAFE-6 binds session events; a `/game-bar` command the user typed waits at most 3 s for the bar's reply, longer work reports as a toast (KTD13). The spec's SAFE-6 is amended.
- Q3. **Does `master` draw TOML skins between PR1 and PR4 — decided 21.12.2026.** No: the owner chose to drop the metric adapter; U25 deletes the TOML engine at the start of PR2 and `master` draws a plain line until PR4 (KTD2).
- Q4. **How an element is represented — decided 21.12.2026.** The owner chose plain tables compared after each Luau run (KTD4), over proxy tables with replaced builtins (two review rounds found ways around them) and over userdata, which stays the fallback if U7's Pi measurement fails.
- Q5. **What INST-7 defends against — decided 21.12.2026.** Tampered downloads and other users; the launching side (`install`, the mod) verifies right before start; the binary's self-check guards only against damage; malicious code under the user's own account is out of scope. The spec's INST-7 is amended to say so (KTD15).
- Q6. **One element under two parents.** Decided by the owner (21.12.2026): A. An element table placed twice in the attached trees, or a cycle of elements, fails the surface with a message naming the element (KTD4). The rule can be relaxed later without breaking a skin. Rejected: laying out each occurrence separately (ambiguous `measured` and `on_click`, irreversible after 4.0.0), and drawing only the first occurrence with a warning (silent loss).
- Q7. **The mod's verifier if `crypto.subtle` lacks Ed25519 (U6).** Decided by the owner (21.12.2026): if U6 shows that Ed25519 is missing, the mod checks only the binary's SHA-256 against the manifest in the version folder, whose signature `install` verified before placement (KTD15, spec INST-7). Within the Q5 threat model this is equivalent: a tampered download fails at `install`, other users cannot write the owner-only version folders, and code that can rewrite both under the user's account is out of scope. Rejected: a hand-written TypeScript Ed25519 verifier in the mod (cryptography in the minimal-language shim). Still open: if the mod cannot read the binary's bytes at all, neither check works, and that gate result goes to the owner as a new question.
- Q8. **`rawset` and the read-only `measured` (KTD4).** Decided by the owner (21.12.2026): A. The skin environment has no `rawset`, so a write to `measured` always reaches the element's `__newindex` and is an error, as SCR-7 says; elements stay plain tables. Rejected: amending SCR-7 to tolerate a raw write removed within one entry, and the userdata fallback.
- Q9. **A function child changing other elements during layout (KTD4, SCR-8).** Decided by the owner (21.12.2026): A. After each function child returns, the bar compares the attached trees and the earlier returned elements; a change outside the element that function returned fails the surface with a message. Rejected: applying such changes in the next frame (a function that changes a sibling on every layout would re-trigger layout at full frame rate, silently).
- Spec amendments from this plan, confirmed by the owner 21.12.2026 and applied: DATA-7's skins-folder row gains the first-install hashes (KTD12); SCR-15 gains the stuck-restart fallback to the minimal skin (KTD6); INST-2 (Q1), SAFE-6 (Q2), INST-7 (Q5, Q7); SAFE-2 and the skin-author notes drop `rawset` (Q8); SCR-8 lets a function child change only the element it returns (Q9).

---

## Implementation Units

**Units that delete or change a shared interface (U1, U2, U3, U25, U8, U9).** Their file lists name what is deleted, what replaces it and the known test migrations with a semantic choice; they are a known minimum, not a complete inventory of callers. Such a unit closes only when, after the physical deletion, `cargo check --workspace --all-targets`, `cargo test --workspace` and the mod's tests pass, and a `git grep` for every deleted module, item, environment name and file name finds no use outside the exceptions the unit names; every caller those checks report is migrated or deleted in the same unit, never left to a later one. Removed environment names and file names fail only at test run time, and signature changes break callers the importer search does not show, so the compiler alone is not the inventory.

### Unit Index

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | Shared link check; delete `retire-3x` | `crates/gamebar/src/fsx.rs`, `retire.rs` | — |
| U2 | Drop the settings-file wiring | `crates/gamebar/src/install/record.rs`, `bar/mod.rs` | U1 |
| U3 | Remove dropped settings, files and npm assets | `host/mod.rs`, `mod/hooks/index.ts`, `metrics/` | U2 |
| U4 | Frame-path fixes: stuck flag, rate writer | `bar/lines.rs`, `bar/mod.rs`, `host/mod.rs` | U3 |
| U5 | Gate: O-1 surface measurements | prototype, `docs/measurements/m1-gates.md` | — |
| U6 | Gate: O-8, O-7 and the slash command | prototype, `docs/measurements/m1-gates.md` | — |
| U7 | Gate: Luau spike and budgets | spike crate, `docs/measurements/m1-gates.md` | — |
| U25 | Delete the TOML engine (opens PR2) | `crates/gamebar-core/src/` (many), `games/`, `bar/plain.rs` | U4 |
| U8 | Typed metric values | `crates/gamebar-core/src/metrics/value.rs`, `host.rs` | U25 |
| U9 | Metric registry and catalogue | `metrics/registry.rs`, `metrics/catalogue.rs` | U8 |
| U10 | Leases and on-demand sources | `crates/gamebar/src/lease.rs`, `bar/git.rs`, `bar/gh.rs` | U9 |
| U11 | Cell buffer, RGBA and simple composer | `crates/gamebar-core/src/cells/` | U5 |
| U12 | Luau state, sandbox and budgets | `crates/gamebar-core/src/lua/` | U7 |
| U13 | Element model, bindings and rebuilds | `lua/element.rs`, `lua/scheduler.rs` | U12, U9 |
| U14 | Grid solver and safety net | `crates/gamebar-core/src/layout2/` | U13, U11 |
| U15 | Grid decoration and highlighted cells | `layout2/decor.rs`, `layout2/lines.rs` | U14 |
| U16 | `text` | `crates/gamebar-core/src/elements/text.rs` | U14 |
| U17 | Value model, `bar`, `meter` | `elements/value.rs`, `bar.rs`, `meter.rs` | U14 |
| U18 | `graph` and `history` | `elements/graph.rs`, `metrics/history.rs` | U17 |
| U19 | `list` | `elements/list.rs` | U16 |
| U20 | `vars` | `lua/vars.rs`, `lua/literal.rs` | U12 |
| U21 | Standard library, types, glyph sets | `skin-lib/stdlib.luau`, `skin-lib/types.d.luau` | U15–U19 |
| U22 | Errors, fallback and host cell | `lua/errors.rs`, `cells/host_cell.rs` | U13 |
| U23 | `settings.toml` | `crates/gamebar/src/settings.rs` | PR3 |
| U24 | Minimal skin and the Luau render | `skins/minimal/`, `bar/render.rs` | U21, U22, U23 |
| U26 | Skins folder, manifest, contract | `crates/gamebar/src/skins/folder.rs` | PR4 |
| U27 | Sources, downloads, size threshold | `skins/source.rs`, `skins/download.rs` | U26 |
| U28 | Updates and pins | `skins/update.rs` | U27 |
| U29 | The `/game-bar skin` command and debug | `mod/hooks/index.ts`, `bar/command.rs` | U26, U27, U28 |
| U30 | Skin development workflow | `skins/dev.rs` | U29 |
| U31 | Clicks (conditional on U5) | `mod/hooks/index.ts`, `bar/click.rs` | U29 |
| U32 | Test skin, publishing, golden frames, sweep | `skins/test/`, `.github/workflows/skins.yml`, `crates/xtask/` | U29 |
| U33 | Verified version folders and collection | `install/verify.rs`, `install/folders.rs` | PR5 |
| U34 | Release workflow and marketplace | `.github/workflows/release.yml`, `installers/`, `.claude-plugin/marketplace.json` | U33 |
| U35 | `install` and `uninstall` | `crates/gamebar/src/cli/` | U34, U6, Q1 |
| U36 | Following the plugin's version | `bar/version.rs`, `install/fetch_bin.rs` | U35 |
| U37 | Release readiness | CI, docs, measurements | U36 |

### Kept as built

These M1 requirements are built today and are kept; the named unit must not regress them, and its tests run their existing coverage.

| Requirements | Guarded by |
|---|---|
| SURF-1, SURF-2, SURF-3, SURF-4, SURF-5, SURF-7, SURF-9, SURF-11 | U24 (the render switch keeps the process model and protocol; `crates/gamebar/tests/bar.rs`) |
| SURF-6 | U24 (animations and scroll mark the frame dirty; pacing stays) |
| SAFE-1, SAFE-4, SAFE-5, SAFE-6, SAFE-7 | U24, U27, U36 (new paths stay inert-aware and contained) |
| PERF-1, PERF-2, PERF-3 | U34 (release builds the same targets), U37 (README) |
| CFG-4, CFG-5 | U3 (the list changes, the mechanism stays) |
| DATA-1, DATA-2 | U4, U24 |
| DEV-1, DEV-7 | every unit (new black-box tests use the sandbox of `crates/gamebar/tests/bar.rs`) |
| INST-6 | U33 (the lookup moves to verified folders) |
| MET-3, MET-4, MET-6 | U9 (the fold and rate pool move under the registry; MET-5's reset-time rule is aligned to the spec in U9, KTD19) |

### PR1: Clean base

Waits on: PR #184 (merge order only).

U1–U4 remove what the spec drops but the 3.x removal kept, and fix the frame-path defects the gap analysis found. Nothing here changes the TOML renderer's drawing logic; U3 removes the theme and the npm-pinned images, so TOML skins draw without images from PR1.

### U1. Shared link check; delete `retire-3x`

**Goal:** Remove the `retire-3x` mode (Appendix A decision 1) without losing the link check that SAFE-2 and INST-7 reuse.

**Requirements:** spec Appendix A decision 1; prepares SAFE-2, SCR-17, INST-7.

**Dependencies:** none.

**Files:**
- Create: `crates/gamebar/src/fsx.rs` (link and junction check, real-path containment)
- Delete: `crates/gamebar/src/retire.rs`, `crates/gamebar/tests/retire.rs`
- Modify: `crates/gamebar/src/lib.rs`, `crates/gamebar/src/main.rs`, `crates/gamebar/tests/version.rs`
- Test: `crates/gamebar/src/fsx.rs` (unit tests)

**Approach:**
1. Move `is_link` (`retire.rs`, reparse-point and symlink detection) and the `symlink_metadata` check of `install/private_dir.rs` into `fsx.rs`; add `resolve_inside(root, relative)` that canonicalises at access time and refuses any link on the path.
2. Delete the mode, its tests and its lock file name; the binary keeps `--version` and `bar`.

**Test scenarios:**
- A path through a symlink (Unix) or junction (Windows) is refused by `resolve_inside`.
- `a/../../x`, an absolute path and a drive-letter path are refused; `a/b.luau` inside the root resolves.
- `claude-game-bar retire-3x` exits with the unknown-mode code (`tests/version.rs`).

**Verification:** No reference to `retire` remains under `crates/` except the unknown-mode regression test in `tests/version.rs`; the workspace tests pass.

### U2. Drop the settings-file wiring

**Goal:** The binary reads no Claude Code settings file (CFG-6).

**Requirements:** CFG-6.

**Dependencies:** U1.

**Files:**
- Modify: `crates/gamebar/src/install/record.rs` (delete `Wiring`, `switch`, `settle`, `reconcile`, `commands_in_settings`, `folders_named`, `collect`), `crates/gamebar/src/bar/mod.rs` (the reconcile thread), `crates/gamebar/src/install/folders.rs` (`touch_stamp`, `STAMP_*`; U33 replaces collection), `crates/gamebar/src/install/mod.rs` (the re-exports of the deleted items)
- Modify tests: `crates/gamebar/tests/record.rs`, `crates/gamebar/tests/bar.rs` (pending-record cases)

**Approach:** Keep the install identity and the owner-only folder code (`identity.rs`, `install/private_dir.rs`, `install/lock.rs`); remove every read of `statusLine` and `hooks`.

**Test scenarios:**
- A `bar` start in a sandbox whose `CLAUDE_CONFIG_DIR` holds a settings file with a `statusLine` naming the install never opens that file (a test host that fails on any read under `CLAUDE_CONFIG_DIR`).

**Verification:** A search under `crates/gamebar/src` finds no `settings.json`, no deleted wiring item and no read of a `statusLine` or `hooks` key; the comments of `bar/payload.rs` and `bar/mod.rs` that describe the statusLine-shaped payload stay, as they describe the payload's shape, not a settings file.

### U3. Remove dropped settings, files and npm assets

**Goal:** Only the settings of CFG-2 reach the bar, and the bar writes only the files DATA-7 allows.

**Requirements:** CFG-2, CFG-4, DATA-7 (partly), DEV-8, SAFE-7 (npm fetch), Appendix A decisions 2 and 6.

**Dependencies:** U2.

**Files:**
- Modify: `crates/gamebar/src/host/mod.rs` (`FORWARDED_ENV` to the CFG-2 table, adding `SSH_CONNECTION`, `SSH_TTY`), `mod/hooks/index.ts` (`envLine`), `crates/gamebar/tests/mod_contract.rs` (list equality)
- Delete: `crates/gamebar-core/src/theme.rs` (and its declaration in `lib.rs`), `crates/gamebar-core/src/metrics/savings.rs` (and its declaration and collection in `metrics/mod.rs`), `.github/workflows/publish-assets.yml`, `crates/xtask/src/spawn_loop.rs` (and its dispatch in `xtask/src/main.rs`), the `[legacy]` tables in `games/*/game.toml`
- Modify: `crates/gamebar-core/tests/metrics_corpus.rs` and the affected `corpus/*/case.json` expectations (the savings reads and files are gone); retire the layout parity test `crates/gamebar-core/tests/corpus.rs` for the cases whose output the removals change, as Q3 anticipates
- Move: `packages/doom/images/mugshot/` to `crates/gamebar-core/tests/fixtures/mugshot/`, with the raster test helpers in `raster/asset_raster.rs`, `raster/glyph_render.rs` and `raster/png.rs` pointed at it; the rest of `packages/` stays until U25, because the TOML script tests read it
- Modify: `crates/gamebar-core/src/metrics/ratelimits.rs` (drop the 3.x seed reads), `crates/gamebar-core/src/metrics/system.rs` (CPU sample in process memory), `crates/gamebar-core/src/raster/glyph_level.rs` (drop `confirmed_steps`, `save_confirmed_step`, `clear_confirmed_steps`; `terminal_step` loses its saved-step branch and keeps the rest), `crates/gamebar-core/src/dirs.rs` (`GAMEBAR_STATE` override), `crates/gamebar-core/src/select.rs` (theme step), `crates/gamebar/src/assets/` and `crates/gamebar/src/bar/installer.rs` (npm registry fetch and pins)
- Modify: `crates/gamebar/tests/bar.rs` (drop the `gamebar_cpu.json` tolerance), `crates/gamebar-core/tests/games.rs` (drop the theme tests and its `theme` import)
- Modify tests that set `GAMEBAR_STATE` (the test host in `metrics/tasks.rs`, `a_shell_count_is_a_journal_line_the_fold_reads` in `bar/mod.rs`, `fold_journal` in `tests/bar.rs`): each uses an isolated runtime directory and derives its checkpoint and journal through `state_paths`
- Modify tests that forward `GAMEBAR_THEME` (the env-line decode test in `bar/lines.rs`, `mod/tests/start.test.ts`): each uses a kept nullable CFG-2 setting and asserts that `GAMEBAR_THEME` is not forwarded
- Modify: `crates/gamebar/tests/assets.rs` (drop the npm pin, integrity and registry cases with their `Pin`, `pin_of_manifest` and `integrity_of` imports; keep the lock, unpack, retry and HTTP fixture cases for U27)

**Approach:** The TOML skins lose their npm-pinned images on `master` (accepted, Scope Boundaries); they still draw text. The asset store's lock, unpack and retry code stays for U27.

**Test scenarios:**
- The forwarded list equals the CFG-2 table on both sides (`mod_contract.rs`).
- After a scripted session, the runtime directory holds only the rate file and its lock (no `gamebar_cpu.json`).
- A rate file seeded only by an older 3.x file is ignored; a 4.0 rate file still merges.
- Two renders a second apart give a CPU percentage from the in-memory sample.

**Verification:** No request goes to the npm registry; the workspace tests pass.

### U4. Frame-path fixes: stuck flag, rate writer

**Goal:** A hung render is restarted, and no frame waits on the shared lock.

**Requirements:** SURF-8, DATA-4, DATA-5, DATA-6, PERF-4 (lock clause).

**Dependencies:** U3.

**Files:**
- Modify: `crates/gamebar/src/bar/lines.rs` (keepalive `stuck_ms`), `crates/gamebar/src/bar/mod.rs` (render-start timestamp shared with the keepalive thread), `mod/hooks/index.ts` (treat a keepalive with `stuck_ms > 5000` as silence; latch a protocol notice when the binary's first line is not `hello`, keeping the handover exception: SURF-11)
- Create: `crates/gamebar/src/rates_writer.rs` (KTD11)
- Modify: `crates/gamebar/src/host/mod.rs` (`update_shared` hands the reading to the writer), `crates/gamebar-core/src/metrics/ratelimits.rs` (unknown fields kept at every level)
- Test: `crates/gamebar/tests/bar.rs`, `crates/gamebar/tests/shared_rates.rs`, `mod/tests/`

**Test scenarios:**
- A render blocked for 6 s sends keepalives with `stuck_ms` above 5000, and the mod's supervisor restarts the process.
- With the lock held by another process for 2 s, frames keep arriving at their normal pace, and the reading lands after the lock frees, with its original change time.
- A rate file with an unknown field inside `pool` and inside a window record keeps both after a merge.
- Ten processes merging at once lose no reading (existing test, kept green).
- A binary whose first line is a `notice` or a `frame` gets one latched protocol notice; a valid `hello` after it does not draw frames.

**Verification:** The render thread never calls `FileLock::acquire`.

### PR2: Gates and foundations

Waits on: PR1 (merge order only).

A separate PR because the owner reviews each PR and one PR for all of M1 is too large to review well. The gates come first in this PR because U11 and U12 depend on their results.

### U5. Gate: O-1 surface measurements

**Goal:** Know what Claude Code counts as a blank cell, whether clicks reach the mod, whether the terminal background is revealed, and whether a surface knows its position.

**Requirements:** O-1; gates SURF-13, SURF-14, EL-2, EL-54.

**Dependencies:** none.

**Files:**
- Modify: the mod prototype at `D:/Smeti/Dev/Claude/cgb-proto` (machine-local)
- Create: `docs/measurements/m1-gates.md` (results, in this PR)

**Approach:** Add probes to the prototype: rows of cells as plain spaces, spaces with a set background, and empty cells over the fullscreen underlay; a `Button` on each surface; a read of `$.theme`. The owner runs the visual check and records what he sees.

**Execution note:** Owner-run. Fallbacks if no answer arrives: blank = a space with the default background; no clicks in M1 (SURF-13 to M2); unknown background on every surface.

**Test expectation:** none -- a measurement; its output is the results file.

**Verification:** `docs/measurements/m1-gates.md` answers each O-1 question or names the fallback taken.

### U6. Gate: O-8, O-7 and the slash command

**Goal:** Know whether `install` can set the plugin option without the user, whether the mod's tests run headless, and that `/game-bar` round-trips through the bar.

**Requirements:** O-7, O-8; gates INST-2, CFG-1, DEV-5, SKIN-10.

**Dependencies:** none.

**Files:**
- Modify: the mod prototype; Create: section in `docs/measurements/m1-gates.md`

**Approach:**
1. In a sandboxed `CLAUDE_CONFIG_DIR`, run `claude plugin` commands to install a local marketplace plugin and set its option non-interactively.
2. Run `claude plugin test` without a terminal.
3. Register `/game-bar` with `$.command.register`, answer `command.run` after an awaited round trip to a child process, and confirm `args` and the reply text arrive.
4. In the mod, read a 10 MiB file outside the plugin folder as bytes, hash it with `crypto.subtle.digest("SHA-256", …)` and verify an Ed25519 signature with `crypto.subtle.verify`; record the time (KTD15). If Ed25519 is missing, PR6 takes the SHA-256-only check decided in Q7; if the bytes cannot be read, the gate result goes to the owner as a new question before PR6 (the plugin carries no binary, INST-2).

**Execution note:** Fallbacks: O-8 fails, so the mod looks for the binary at the fixed default `<user dir>/installs/current` when no option is set; O-7 fails, so DEV-5 goes to the owner as a question (Assumptions).

**Test expectation:** none -- a measurement.

**Verification:** Each question answered in the results file with the command output.

### U7. Gate: Luau spike and budgets

**Goal:** Confirm that mlua with Luau builds and runs on the three targets, measure call costs and confirm KTD6's values, and measure whether the interrupt fires inside native builtins.

**Requirements:** O-2, SCR-1, SAFE-3.

**Dependencies:** none.

**Files:**
- Create: a throwaway spike crate outside the workspace (not merged); results in `docs/measurements/m1-gates.md`

**Approach:** Build on Windows x64, Linux x64 and the Pi; time an empty call, a 200-element tree build and a coroutine resume; time KTD4's once-per-frame comparison of a 500-element tree after 50 resumes changed 20 properties, against the 1 ms gate (a miss switches to userdata elements, Q4), and a `measured` read of the 500-element root after a write inside one resume (SCR-7 requires it to see the write; the read's subtree comparison counts against the calling entry's own deadline); run `string.rep`, a backtracking pattern, `table.sort` with a Luau comparator and a slow host function under a 20 ms interrupt, and record how far past the deadline each returns; list the builtins and host functions the interrupt cannot stop.

**Test expectation:** none -- a measurement.

**Verification:** The results file gives the timings per target and either confirms KTD6 or names the changed values for the owner.

### U25. Delete the TOML engine

**Goal:** The TOML skin engine, its games and its layout corpus are gone; until U24, `master` draws a plain one-line Rust output of the collected values (owner decision Q3).

**Requirements:** DEV-4, DEV-8.

**Dependencies:** U4.

**Files:**
- Delete: `crates/gamebar-core/src/{games.rs,skin_assets.rs,assets.rs,chat.rs,warning.rs,render.rs,select.rs}`, `skin/`, `script/`, `layout/`, `nodes/`; `games/`; `corpus/*/output.txt`, `corpus/divergences.md`; tests `corpus.rs`, `corpus_data.rs`, `ledger.rs`, `load.rs`, `expr.rs`, `vars.rs` (TOML), `fit.rs`, `draw.rs`, `containers.rs`, `visuals.rs`, `placements.rs`, `scripts.rs`, `script_data.rs`, `games.rs`, `chat.rs`, `equalizer.rs`, `render_scroll.rs`, `share.rs`, `common/`, the renderer-dependent cases of `crates/gamebar/tests/host.rs`, and any other test `cargo check --workspace --all-targets` shows importing a deleted module; `docs/4.0-drop-ledger.md`; `mod/tests/placement.test.ts`; the rest of `packages/`
- Create: `crates/gamebar/src/bar/plain.rs` (the temporary one-line output: model, context, 5-hour and 7-day limits as text, cut to the width; deleted in U24)
- Modify: `crates/gamebar/src/bar/render.rs` (draws through `plain.rs`; placements and `PlacementInfo` removed), `crates/gamebar/src/bar/lines.rs` (frame without `placements`), `mod/tests/fake.ts` (its fake frame), `crates/gamebar/src/bar/mod.rs` (the `render_session`, `Scripts`, `ScriptState` and `WarningStore` dispatch), `crates/gamebar/src/host/mod.rs` (the script runner), `crates/gamebar-core/src/lib.rs` (the deleted module declarations), `crates/gamebar/src/bar/overlay.rs` (replaced by plain session state), `crates/gamebar/tests/bar.rs` (frames asserted by shape, not by skin)
- Verification: `cargo check --workspace --all-targets` passes at the end of the unit; `js.rs` stays, still used by the metrics, `replay.rs`, `dirs.rs`, `text.rs` and the width test until U8 and U9
- Keep: `crates/gamebar-core/src/replay.rs`, `text.rs` (width), `corpus/*/case.json`, `corpus/widths.json`, `raster/` (M2)

**Test scenarios:**
- A session payload gives one line with the model and the context share at 80 columns, and a shorter line at 40.
- The lifecycle, handover and staleness tests in `crates/gamebar/tests/bar.rs` pass with the plain output.
- The metric corpus test still passes (it reads values, not frames).

**Verification:** `cargo tree` and `rg` find no TOML skin loader; the workspace tests pass on the three targets.

### U8. Typed metric values

**Goal:** Metrics and the host use a typed value instead of `js::Value`.

**Requirements:** DEV-4 (first step), MET-2.

**Dependencies:** U25.

**Files:**
- Create: `crates/gamebar-core/src/metrics/value.rs` (KTD8)
- Modify: `crates/gamebar-core/src/metrics/*.rs`, `crates/gamebar-core/src/host.rs`, `crates/gamebar/src/host/mod.rs`, `crates/gamebar-core/src/raster/test_host.rs`, `crates/gamebar-core/src/replay.rs` (`CaseHost`), `crates/gamebar-core/src/dirs.rs` and the payload parsing in `crates/gamebar/src/bar/mod.rs` (every implementation and caller of the `Host` trait); `cargo check --workspace --all-targets` passes at the end of the unit
- Modify: `crates/gamebar/src/bar/plain.rs` (reads the typed values)
- Modify tests that call the changed `Host` and metric signatures: `crates/gamebar/tests/host.rs` (`live` arguments and results), `crates/gamebar/tests/shared_rates.rs` (`sync_rate_limits`), `crates/gamebar/tests/bar.rs` (`tasks::load_state` and the `json_stringify` of its result), and the metric modules' own tests; U9 keeps only the uses of JavaScript helpers that do not touch a changed signature
- Test: `crates/gamebar-core/tests/metrics_corpus.rs` (values recorded before U8, compared after)

**Approach:** Convert producers file by file to `MetricValue` directly; no adapter, as nothing draws the old values any more (U25). Align the money ladder to MET-2 (KTD19).

**Test scenarios:**
- Every metric corpus case gives the same values as before the migration: the values `collect_values` returns are recorded once before U8 and compared, not only the host reads and state files the current test compares.
- Money formats `$12.34`, `$123`, `$12k`, `$99k` per MET-2.
- A metric of type items keeps item keys through a round trip.

**Verification:** No file under `metrics/` imports `crate::js`.

### U9. Metric registry and catalogue

**Goal:** The catalogue of MET-12 to MET-41 and MET-8 exists under its contract names and types, measured on demand, absent by the MET-1 rule.

**Requirements:** MET-1, MET-2, MET-8, MET-9, MET-12 to MET-41 (names, types, keys), MET-3 to MET-6 (kept), SAFE-8 (event history and task list bounds).

**Dependencies:** U8.

**Files:**
- Create: `crates/gamebar-core/src/metrics/registry.rs` (KTD9; demand from bindings, `.value` reads and handle reads while their tree lives; the `metrics.x.every` setter within the metric's hard bounds)
- Modify: `crates/gamebar-core/src/metrics/catalogue.rs` (D1 names and types), `session.rs` (`session.id` raw, `project.folder` without link, drop `model.mode`, `session.title`), `activity.rs` (`activity.tools` rate source, `agents.list` and `tasks.list` with `key`, `activity.errors` 0), `reaction.rs` (three metrics), `ratelimits.rs` (MET-5 drops only a too-far reset time)
- Modify: `corpus/*/case.json` (metric names per D1, skin-independent demand), `crates/gamebar-core/tests/metrics_corpus.rs`
- Delete, once the last producer has left them: `crates/gamebar-core/src/{js.rs,path.rs}` and the `ryu-js` dependency
- Modify: `crates/gamebar-core/src/raster/*.rs`, `replay.rs`, `text.rs`, `dirs.rs`, `ansi.rs`, `crates/gamebar/src/identity.rs`, `crates/gamebar/src/install/folders.rs`, the rest of `crates/gamebar/src/bar/mod.rs`, and the tests `crates/gamebar/tests/bar.rs`, `host.rs`, `shared_rates.rs`, `crates/gamebar-core/tests/width.rs` (their uses of the JavaScript helpers move to `serde_json` and plain Rust); `Paths` and `Platform` move from `path.rs` to a kept module, with their imports in `host.rs`, `metrics/testhost.rs`, `raster/test_host.rs`, `replay.rs` and `crates/gamebar/src/host/mod.rs` updated; `crates/gamebar-core/src/lib.rs` drops `pub mod js` and `pub mod path`; after the files are physically deleted, the unit's checks pass (see the note above the Unit Index)
- Test: `crates/gamebar-core/tests/registry.rs`, `metrics_corpus.rs`

**Test scenarios:**
- A metric nobody demands is never measured (a counting test source).
- A value older than three times its frequency reads as absent; two failures in a row read as absent; one success brings it back.
- `reaction.flash` is `god` for 3 s after an advisor consult, then the expression while younger than 1.5 s (MET-8).
- `agents.list` items keep their `key` across a label change; `tasks.list` empties 10 s after nothing is open.
- `project.folder` is a plain name; `session.id` is the raw id.
- One rate window known gives the headroom the current estimator gives: exact values recorded before U8 for the 5-hour window missing, the 7-day window missing, a trusted and an untrusted ratio, and exhaustion (MET-6).
- `metrics.system.cpu.every = 0.5` below the hard bound is clamped to it; within one process, two demands of `system.cpu` asking 2 s and 10 s get one measurement every 2 s, and when the 2 s demand ends the next measurement waits 10 s (MET-9; CPU stays per process, MET-11). The cross-session case belongs to U10.
- The event history and task list stay within their count and age bounds under 10 000 events.
- Every metric corpus case gives its recorded values under the D1 names; the width table test still passes after the JS-parity framing is gone.

**Verification:** The registry lists exactly the catalogue's names; no file imports `js`; `cargo tree` shows no `ryu-js`.

### U10. Leases and on-demand sources

**Goal:** Costly shared measurements run once per machine, worktree or branch, off the frame path, only on demand.

**Requirements:** MET-10, MET-11, MET-31, MET-32, MET-39, MET-41, PERF-4, SAFE-8 (git, gh), SAFE-9 (gh).

**Dependencies:** U9.

**Files:**
- Create: `crates/gamebar/src/lease.rs` (KTD10; each measurement file carries the shortest frequency a live session asked for; files nobody read for a day are removed in the background), `crates/gamebar/src/bar/gh.rs`
- Modify: `crates/gamebar/src/bar/git.rs` (demand trigger, `git diff --shortstat`, counts instead of the porcelain text), `crates/gamebar/src/bar/mod.rs` (Git Bash count through the lease, journal detour removed), `crates/gamebar/src/procs.rs`
- Test: `crates/gamebar/tests/lease.rs`, `crates/gamebar/tests/bar.rs`

**Test scenarios:**
- Two processes demanding `git.branch` for one worktree run git once per frequency window; the loser draws the last value.
- A lease holder killed mid-measurement does not block the next measurer.
- `git.added` and `git.removed` come from `--shortstat` on a repo with staged and unstaged changes.
- `git.pr` runs `gh` only while demanded; without `gh` on the path the metric is absent and nothing fails.
- A `gh` that hangs is killed at 1 s with its process tree.
- `system.gitbash` is measured once per 4 s per machine across three processes.
- Two sessions demanding `git.branch` for one worktree, one with `every = 4` and one with `every = 10`, share a measurement every 4 s; after the 4 s session ends, the lease file's frequency becomes 10 s (MET-9, MET-11).
- A measurement file for a branch nobody has read for a day is removed; one read an hour ago stays.

**Verification:** No git, gh or process snapshot runs when no skin binds or reads those metrics.

### U11. Cell buffer, RGBA and simple composer

**Goal:** Elements draw into cells, and the frame text comes from one emitter that sends blank cells as U5 found.

**Requirements:** EL-2, EL-13 (buffer side), EL-54 (simple), SURF-14.

**Dependencies:** U5 (blank-cell form; the fallback applies if it has not reported).

**Files:**
- Create: `crates/gamebar-core/src/cells/mod.rs` (buffer, `Rgba`, colour parser for `#rrggbb`, `#rrggbbaa`, names, `transparent`; the glyph setter replaces C0 and C1 control characters, ESC included, in every glyph it accepts, and the link setter refuses anything but `https:`/`http:` without control characters or spaces: SAFE-8 skin output and links, for every element), `cells/compose.rs` (EL-54 M1 rules), `cells/emit.rs` (ANSI, OSC 8, blank cells)
- Reuse: `crates/gamebar-core/src/ansi.rs` (SGR), `crates/gamebar-core/src/text.rs` (`vlen`, OSC 8 helpers)
- Test: `crates/gamebar-core/tests/cells.rs`

**Test scenarios:**
- Two glyphs in one cell: the later one wins; a space on top keeps the glyph beneath.
- A 50 % background over a known bottom colour mixes; over an unknown one it counts as transparent.
- A cell with no glyph and no opaque background over an unknown bottom is emitted in the blank form.
- A wide glyph occupies two cells and is never split by the emitter.
- A link survives as one OSC 8 span across consecutive cells.
- A glyph containing `\x1b]52;c;…\x07` is written with every control character replaced; a `link = "file:///x"` on any element is refused.

**Verification:** The emitter's output for a fixed buffer is byte-stable across the three CI targets; no control character from any skin or metric string reaches the emitter.

### PR3: Luau runtime and elements

Waits on: PR2 (needed before this group can start: U12 uses U7's confirmed budgets and U13 binds to U9's registry).

A separate PR for review size, as PR2. Everything here is library code; the bar does not call it until PR4.

### U12. Luau state, sandbox and budgets

**Goal:** A skin's scripts run in one hard-sandboxed Luau state with CPU and memory budgets.

**Requirements:** SCR-1, SCR-2 (state, `require`), SCR-17, SAFE-2, SAFE-3, SAFE-8 (scripts row).

**Dependencies:** U7.

**Files:**
- Modify: `crates/gamebar-core/Cargo.toml` (mlua with Luau, vendored; `libm`)
- Create: `crates/gamebar-core/src/lua/mod.rs` (state creation, KTD5), `lua/require.rs` (package-confined, real-path check through a host function backed by `crates/gamebar/src/fsx.rs`), `lua/budget.rs` (KTD6 interrupt and memory limit), `lua/resource.rs` (SCR-17 `read`)
- Create: `crates/gamebar-core/tests/fixtures/hostile/` and `crates/gamebar-core/tests/sandbox.rs`

**Approach:** Chunk names are package-relative paths, so errors carry file and line (SCR-14). The core stays free of I/O: file access goes through the `Host` trait, implemented in `crates/gamebar`.

**Execution note:** Write the hostile-skin tests first; each must fail against a state built with `Lua::new()` alone.

**Test scenarios:**
- `loadstring`, `getfenv`, `setfenv`, `newproxy`, `print`, `os` and `rawset` are `nil`; `load` of source text is refused; `collectgarbage("collect")` is refused.
- A skin whose entry file or a required module is precompiled bytecode is refused at load.
- A skin that writes a JSON `restart` line by any means it has does not change the process's stdout; the mod sees only the bar's own lines.
- Two fresh states running the same fixture with `math.random` give the same frames.
- `require("lib/x")` loads `lib/x.luau` of the package; `require("../other")` and a symlinked module pointing outside are refused.
- `read("img/face.png")` returns the bytes; a junction on the path is refused.
- `while true do end` in a surface function stops at the deadline and the call reports a budget failure.
- A call that returns on its own after 60 ms (a slow host function in a test build) counts as a budget failure.
- A table bomb stops at the memory cap; the state collects garbage and the next call runs.
- After `sandbox(true)`, `string.rep = nil` and `math.pi = 1` fail; a new global a skin writes lands in its own environment and is not visible in another skin's state.

**Verification:** The same fixture skin gives the same result table on all three CI targets.

### U13. Element model, bindings and rebuilds

**Goal:** Surface functions return trees of plain-table elements; bindings refresh without Luau; surfaces rebuild only on SCR-6 triggers; coroutines animate.

**Requirements:** SCR-2 (surfaces, simulated second surface), SCR-3, SCR-4, SCR-5, SCR-6, SCR-7, SCR-9, SCR-11, EL-1 (shared properties, `measured`), SAFE-2 (tree bounds).

**Dependencies:** U12, U9.

**Files:**
- Create: `crates/gamebar-core/src/lua/element.rs` (KTD4 constructors and `measured`, decoder to a typed tree, the comparison walk, depth and count limits), `lua/metrics.rs` (the `metrics` table: `.value` read with demand, bare handle as binding), `lua/scheduler.rs` (SCR-6 triggers, presence confirmed after one refresh, `refresh()`), `lua/animate.rs` (`animate`, `wait`, resume under the 5 ms budget)
- Test: `crates/gamebar-core/tests/element.rs`, `tests/scheduler.rs`

**Test scenarios:**
- `text { value = metrics.context.used }` refreshes each frame with no Luau call (a call counter stays at 0).
- A surface reading `metrics.git.pr.value` rebuilds when `git.pr` appears and holds for one refresh, not on a one-frame flicker.
- An enum read through `.value` rebuilds on change; a percent read through `.value` does not.
- `el.measured` is computed once, cached, and recomputed after a child's `value` changes; `el.measured = 1` raises.
- A coroutine writing `el.color` redraws without layout; writing `el.ch_width` lays out again; replacing `children` rebuilds that subtree.
- A rebuild of the simulated second surface leaves the first surface's tree and coroutines alone.
- `type(el)` is `"table"`; `pairs(el)` and `#el` see the element's own properties and children; `table.insert(el, child)` and `table.move` into an element in a coroutine are both seen as changes after the resume.
- Every known way to store `measured` fails: `el.measured = 1` errors at once; `rawset` is `nil`; `setmetatable(el, nil)` errors on the locked metatable and `getmetatable(el)` returns only its lock value; `table.insert` and `table.move` write only integer keys. A raw `measured` key that still reached the tree (a defence the walk keeps) fails the surface at the next comparison.
- Inside one resume: read `el.measured`, change a child's `value`, read `el.measured` again: the second read reflects the change.
- The same element table placed under two parents, and a child list that contains its own ancestor, each fail the surface; a child list edited in place (`el[2] = other`) is seen as a children change.
- An element detached, collected, and a new element created in its place is seen as a new child, not as the old one.
- 50 resumes in one frame cause one comparison walk (a walk counter).
- A frame with no Luau entry does not walk any tree (a walk counter stays at 0).
- 1 000 rebuilds of a tree whose elements capture themselves in `on_click` closures keep the state's memory flat after a full collection.
- A skin starting 300 coroutines, or whose resumes, `item` builders and scale samplings together pass 30 ms in one frame while each stays under its own deadline, fails its surface and the frame still draws (KTD6).
- A tree deeper than the limit fails the surface, not the process.

**Verification:** The surface function argument holds only `ch_width`, `ch_height` and the glyph sets.

### U14. Grid solver and safety net

**Goal:** One `grid` container lays out tracks, cells, spans and flow; the safety net keeps any tree inside its surface.

**Requirements:** EL-3, EL-10, SCR-8, SCR-16.

**Dependencies:** U13, U11.

**Files:**
- Create: `crates/gamebar-core/src/layout2/grid.rs` (tracks `auto`, fixed, `*`/`N*`, remainder from the left and top), `layout2/fit.rs` (widths then heights; shrink, drop by `priority`, cut, per axis), `layout2/measure.rs`
- Reuse: share-along-an-axis logic of `crates/gamebar-core/src/nodes/containers/share.rs` (without the JS-parity idioms)
- Test: `crates/gamebar-core/tests/grid.rs`, `tests/safety_net.rs`

**Test scenarios:**
- Columns `auto, *, 2*, 10` over 60 cells give deterministic widths with the remainder on the left.
- A child with `col_span = 2` and a child without a cell flows after the previous one.
- A function child in a `*` cell is called with the cell's size and again only when that size changes; in an `auto` cell it fails the surface.
- A function child that writes `sibling.color` through its closure fails the surface with a message naming the function's cell; one that builds and changes only the element it returns draws (owner decision Q9). With two function children, one that changes the element the other returned fails the surface, whichever runs first.
- Width overflow drops the lowest-priority child that reduces it, then settles widths again before heights.
- A dropped child takes its divider with it; a cut text ends with its `ellipsis`.
- Height overflow on a 5-row surface drops by priority in the height pass only.

**Verification:** DEV-10-style rectangles for a fixed tree are stable across runs.

### U15. Grid decoration and highlighted cells

**Goal:** Grids draw borders, headers, footers, dividers, padding, spacing and fills; highlighted cells join the shared lines.

**Requirements:** EL-11, EL-12, EL-13.

**Dependencies:** U14.

**Files:**
- Create: `crates/gamebar-core/src/layout2/decor.rs`, `layout2/lines.rs` (line sets `single`, `double`, `heavy`, `rounded`, `ascii`, 8-glyph custom frames, joint and substitution table)
- Reuse: `crates/gamebar-core/src/nodes/lines.rs` (`joint_char`), the arm logic of `nodes/containers/grid.rs`
- Test: `crates/gamebar-core/tests/decor.rs`

**Test scenarios:**
- A single border with a header and a right-aligned footer, with padding 1, at 20×5.
- Line dividers join the border with `┬`, `┴`, `├`, `┤`, `┼`; text dividers sit in the content row and never join.
- A heavy highlighted cell next to a double one: heavy wins; a heavy/double joint uses the substitution table.
- Two children in one cell overlap, the later on top.
- A gradient fill over three cells.

**Verification:** Each line style's joint table is covered by a table-driven test.

### U16. `text`

**Goal:** One `text` element with spans, typed values, format templates, colours, maps, trend, icon, wrapping, ellipsis and scrolling.

**Requirements:** EL-1 (`link`), EL-20, EL-21, MET-2 (written by type), SAFE-8 (skin output, links).

**Dependencies:** U14.

**Files:**
- Create: `crates/gamebar-core/src/elements/text.rs` (skin strings and links go through the cell sanitiser of U11)
- Reuse: `crates/gamebar-core/src/metrics/format.rs`, `text.rs` (`head_cols`, `slice_cols`, marquee), the wrap of `nodes/visuals/chat.rs` (without indent, by cells)
- Test: `crates/gamebar-core/tests/text.rs`

**Test scenarios:**
- Spans with three colours wrap as one text across rows.
- `ellipsis` none, left, middle, right on one row; multi-row right and left.
- `scroll = true` moves at `scroll_speed` cells per second and pauses `scroll_pause` seconds at the ends; on several rows the wrapped lines roll up.
- An absent value draws nothing; `fallback` draws its value.
- `format = "{value}/{max}"`; `map` turns an enum into an icon; `trend` shows an arrow after a change.
- A string with `\x1b[31m` and a C1 character is drawn with both replaced; `link = "file:///x"` and a link with a space are refused.
- A wide emoji at a cut boundary is never split.

**Verification:** No ANSI escape from skin text reaches the emitter.

### U17. Value model, `bar`, `meter`

**Goal:** `bar` and `meter` share one value model and draw at full precision.

**Requirements:** EL-25, EL-26, EL-27.

**Dependencies:** U14.

**Files:**
- Create: `crates/gamebar-core/src/elements/value.rs` (KTD7 scale sampling, 1024 points), `elements/bar.rs`, `elements/meter.rs`
- Reuse: eighths and track of `nodes/visuals/bar.rs`, `nodes/visuals/meter.rs`
- Test: `crates/gamebar-core/tests/bars.rs`

**Test scenarios:**
- A horizontal bar 10 cells wide at 37 % uses a partial eighth; a vertical bar uses `▁`…`█`.
- `low` and `high` both inside one cell give the needle glyph at the nearest position.
- The right edge over a known background uses the swapped partial; over an unknown background it falls back to whole cells.
- `scale = log` with `min = 0` fails the surface with a clear message; `min = 1` maps 10 of 1..100 to the middle.
- `value` outside `min..max` is clamped; an absent value with `fallback` draws the fallback.
- A meter with `count = 5`, half glyphs and `spacing = 1` at 3.5 of 5.

**Verification:** `linear` and `log` give identical samples on all three targets.

### U18. `graph` and `history`

**Goal:** One `graph` element plots values, list metrics or a history transform.

**Requirements:** EL-28, EL-30, SAFE-2 (span limit).

**Dependencies:** U17.

**Files:**
- Create: `crates/gamebar-core/src/elements/graph.rs`, `crates/gamebar-core/src/metrics/history.rs` (ring buffer at 1 s keyed by metric and aggregate, longest live span, gaps as no sample, dropped after one refresh without demand)
- Reuse: the braille, octant and block tables of `nodes/visuals/sparkline.rs`, the channel averaging of `nodes/visuals/columns.rs`
- Test: `crates/gamebar-core/tests/graph.rs`

**Test scenarios:**
- `mode = "line"`, braille, 3 rows: 12 dots of resolution.
- `mode = "bars"`, block, `bar_ch_width = 2`, `spacing = 1`, one colour per sample.
- Braille colours a cell by the higher of its two samples.
- Two trees asking `history(metrics.system.cpu, 60)` and `(…, 300)` share one buffer of 300 s.
- A gap in the source shows as no sample, not as zero.
- A span over the limit fails the surface.

**Verification:** `activity.tools` with `history` reproduces the shape of the old `act.geiger` from a recorded event sequence.

### U19. `list`

**Goal:** A scrolling window over keyed items, built only near the window, with focus and indicators.

**Requirements:** EL-40, SCR-6 (item count trigger).

**Dependencies:** U16.

**Files:**
- Create: `crates/gamebar-core/src/elements/list.rs`
- Reuse: `scroll_window` of `crates/gamebar-core/src/text.rs`
- Test: `crates/gamebar-core/tests/list.rs`

**Test scenarios:**
- `item` is called once per new key; a changed field refreshes without a call; a removed key frees its item.
- `focus = "last"` keeps the newest item in view as items arrive; `focus = { field = "status", equals = "in_progress" }` follows the open task.
- `more_above = "↑{count}"` shows in the top border line inside a bordered grid.
- `scroll_step = "page"` never cuts an item; `focus_return = 5` snaps back after 5 s.
- Duplicate keys give one notice and keep the first item.

**Verification:** A list of 10 000 items builds only the items in and near the window.

### U20. `vars`

**Goal:** One `vars` table per skin with typed parameters, free state and merged saves.

**Requirements:** SCR-10, SAFE-8 (`vars` row), DATA-3 (author rule).

**Dependencies:** U12.

**Files:**
- Create: `crates/gamebar-core/src/lua/vars.rs` (plain table compared per top-level key once per frame after the Luau entries, KTD4; size and depth accounting), `lua/literal.rs` (literal-only parser and writer, KTD17), `crates/gamebar/src/vars_store.rs` (per-skin lock, re-read, per-key merge by change time, atomic replace)
- Test: `crates/gamebar-core/tests/lua_vars.rs`, `crates/gamebar/tests/vars_store.rs`

**Test scenarios:**
- Read order: stored, then manifest default, then `nil`.
- A string written to a declared number parameter is not stored, one notice shows, the old value stays.
- A function or a cycle in free state is skipped with a notice; a 33rd nesting level is skipped.
- Two processes changing different keys both survive a save; the same key keeps the newer change.
- A key deleted by one process stays deleted when another process saves an older edit of it, even after the deleting process saved twice.
- A save interrupted between write and rename leaves the previous file whole; a hand-edited value is kept over an older change from another process.
- `pairs(vars)` lists stored and default keys; `table.insert(vars.list, x)` on a nested list is saved like a direct assignment.
- A `vars.luau` containing `os.exit()` or a function call is refused, left untouched, and the skin runs with defaults.
- The lock held for over 50 ms makes the save wait for the next one, not block.

**Verification:** The parser never calls into Luau (no `Lua` in `literal.rs`).

### U21. Standard library, types, glyph sets

**Goal:** Authors get the presets, `styled`, `responsive`, scales, transforms and type definitions; surface functions get their glyph sets.

**Requirements:** SCR-12, SCR-13, SCR-3 (glyph sets), EL-60 (override).

**Dependencies:** U15, U16, U17, U18, U19.

**Files:**
- Create: `skin-lib/stdlib.luau` (`row`, `column`, `anchor`, `box`, `stack`, `sparkline`, `columns`, `styled`, `responsive`, `linear`, `log`, `history`), `skin-lib/types.d.luau`, embedded with `include_str!`
- Modify: `crates/gamebar-core/src/raster/glyph_level.rs` (a set list from `GAMEBAR_GLYPHS`, baseline half blocks, eighths, box drawing, braille, emoji; terminal heuristics removed)
- Modify: `.github/workflows/rust.yml` (download the Luau analyzer and check `skin-lib/` and the skins against the types)
- Test: `crates/gamebar-core/tests/stdlib.rs`

**Test scenarios:**
- `anchor { left = a, center = b, right = c }` keeps `b` centred at 61 and 120 columns.
- An error inside `box` names `box` in the message.
- `responsive { [0] = n, [80] = s }` picks `s` at 80 and `n` at 79.
- `styled(text, { color = "red" })` returns a component whose explicit `color` overrides the default.
- `GAMEBAR_GLYPHS=braille` limits the sets the surface function receives.

**Verification:** The analyzer accepts `stdlib.luau` and a sample skin with no type errors.

### U22. Errors, fallback and host cell

**Goal:** A failing surface, coroutine or click is contained, shown on its surface, and retried at most every 10 s; a failing skin falls back.

**Requirements:** SCR-14, SCR-15, SAFE-4 (kept).

**Dependencies:** U13.

**Files:**
- Create: `crates/gamebar-core/src/lua/errors.rs` (per-surface error state, 10 s throttle, memory error resets the state but keeps `vars`), `crates/gamebar-core/src/cells/host_cell.rs` (red `!`)
- Modify: `mod/hooks/index.ts` (count stuck restarts per session and send the count in the first line to the bar), `crates/gamebar/src/bar/lines.rs` (the field)
- Test: `crates/gamebar-core/tests/errors.rs`

**Test scenarios:**
- A surface function that throws shows `skin.luau:12: …` on its surface; the simulated second surface draws on.
- A failed surface is retried at its next trigger, at most once per 10 s.
- A coroutine error stops that coroutine and shows on the surface that started it.
- A memory error rebuilds every surface from the start with `vars` kept.
- Every used surface failing sends the session to the minimal skin with `!`; the minimal skin failing gives the Rust one-line error.
- A `hello` reporting a stuck restart starts the session on the minimal skin with `!` and an error line naming the stuck skin; selecting the skin again or changing its files lifts it (KTD6).

**Verification:** No Luau error string reaches the frame without sanitising (U16's rule).

### PR4: The render switch

Waits on: PR3 (needed before this group can start: the switch renders through PR3's runtime).

A separate PR for review size: the bar starts drawing through the Luau runtime here, replacing U25's temporary plain output.

### U23. `settings.toml`

**Goal:** One `settings.toml` in the user directory holds the bar's own settings.

**Requirements:** CFG-3, DATA-7 (row).

**Dependencies:** PR3.

**Files:**
- Create: `crates/gamebar/src/settings.rs` (OS lock, re-read, single-entry change, atomic replace, change watch by modification time)
- Test: `crates/gamebar/tests/settings.rs`

**Test scenarios:**
- Two processes changing different entries both survive.
- A malformed file is left untouched, one warning shows, defaults apply.
- A change made by one process is seen by another at its next check.

**Verification:** Nothing else writes the chosen skin.

### U24. Minimal skin and the Luau render

**Goal:** The bar draws every session with a Luau skin; the minimal skin is compiled in.

**Requirements:** SKIN-11, SKIN-9, SCR-2 (only `surfaces.under` called), SCR-15, SURF-5, SURF-6, SURF-7, PERF-8, DEV-10 (rectangles reused by tests); keeps the requirements under "Kept as built".

**Dependencies:** U21, U22, U23.

**Files:**
- Create: `skins/minimal/skin.luau`, `skins/minimal/manifest.toml` (embedded with `include_str!`)
- Delete: `crates/gamebar/src/bar/plain.rs` (U25's temporary output)
- Modify: `crates/gamebar/src/bar/render.rs` (load the skin once, rebuild per U13, render through U14 and U11; placements removed; `sized_env` replaced by typed surface-size preparation that keeps the clamp to a smaller valid `GAMEBAR_MAX_ROWS` and its tests), `crates/gamebar/src/bar/mod.rs`, `crates/gamebar/src/bar/lines.rs` (frame without `placements`), `crates/gamebar/src/bar/payload.rs` (metrics fed from mod data directly)
- Test: `crates/gamebar/tests/bar.rs`, `crates/gamebar/tests/minimal_skin.rs`

**Test scenarios:**
- The minimal skin reads at 58×1, 80×3 and 200×5 with the metrics SKIN-11 lists.
- A first run with no network and no skins folder draws the minimal skin.
- `GAMEBAR_SKIN=missing` gives one warning and the minimal skin.
- An unchanged second frame reads no skin file and runs no Luau (a counting host, PERF-8).
- A text scroll marks the frame dirty at its pace; the pacing floor of 100 ms holds.

**Verification:** The existing lifecycle, handover and staleness tests in `crates/gamebar/tests/bar.rs` pass unchanged.

### PR5: Skins and the skin command

Waits on: PR4 (needed before this group can start: skins load into the Luau render).

A separate PR for review size.

### U26. Skins folder, manifest, contract

**Goal:** Skins load from one folder; own folders shadow downloads; one broken skin never affects another.

**Requirements:** SKIN-1, SKIN-2, SKIN-3, SKIN-4, SKIN-9 (own skins), SAFE-8 (names and versions).

**Dependencies:** PR4.

**Files:**
- Create: `crates/gamebar/src/skins/folder.rs` (scan `<name>/` and `<name>@<version>/`, marker, strict name and version checks before any path join), `crates/gamebar-core/src/skin_manifest.rs` (name, version, description, contract, declared vars), `crates/gamebar-core/src/contract.rs` (the contract version)
- Test: `crates/gamebar/tests/skins_folder.rs`

**Test scenarios:**
- `doom/` and `doom@1.0.0/` both present: `doom/` draws.
- An `@` folder without a valid marker is never written or removed.
- A manifest naming contract 2 on a contract-1 bar is refused with a message and the session falls back; a source offering versions for contract 1 and 2 resolves the newest runnable one.
- One unreadable manifest gives one warning; the other skins list and load.
- `GAMEBAR_SKIN=../x` and `Doom` are refused before any path is built.

**Verification:** The scenarios above pass; SKIN-3's rectangle-exact check joins in U32, when the golden rectangles exist.

### U27. Sources, downloads, size threshold

**Goal:** Skins download from added GitHub sources, verified, bounded and never on the frame path.

**Requirements:** SKIN-5, SKIN-6, SKIN-12, DATA-8, SAFE-7, SAFE-8 (skin package, source index, unpacked size).

**Dependencies:** U26.

**Files:**
- Create: `crates/gamebar/src/skins/source.rs` (sources list in `settings.toml`, `skins.json` schema v1, at most 1 MiB and 1 000 entries, KTD12), `skins/download.rs` (release asset URL, sha256, remembered first hash, 10-minute retry marker)
- Modify: `crates/gamebar/src/assets/fetch.rs` (HTTPS on every redirect, at most 5), `assets/unpack.rs` (byte and file counting with a limit), `assets/store.rs` → `skins/store.rs` (daily clean of marked folders under the store lock)
- Test: `crates/gamebar/tests/skins_download.rs` (local HTTPS fake from `crates/gamebar/tests/assets.rs`)

**Test scenarios:**
- A package matching the index sha256 installs with a marker; a mismatch is refused and nothing is written.
- A refetch of a recorded version checks the remembered hash; an index changed to a new hash for the same version is refused with a warning naming source and version, also after the version's folder was cleaned and is downloaded again.
- A redirect to `http:` is refused; a sixth redirect is refused.
- A `skins.json` of 1 001 entries changes nothing.
- An archive with a marker file inside is refused; an archive whose name or version differs from its index entry is refused.
- An archive of 300 MiB is measured completely without being written and reports its full size and file count; a confirmation bound to another hash or smaller totals does not install it.
- An archive holding a tar "continuous" entry, a link or a device is refused whole.
- A failed download is not retried for 10 minutes; the frame never waits for a download.
- Inert mode sends no request.

**Verification:** No code path contacts a host other than the added sources' release hosts.

### U28. Updates and pins

**Goal:** Skins update at most once a day per machine from their marker's source, unless pinned or switched off.

**Requirements:** SKIN-7, MET-11 (update lease).

**Dependencies:** U27.

**Files:**
- Create: `crates/gamebar/src/skins/update.rs` (daily check under a lease, last-check time in the user directory, pins and the auto switch in `settings.toml`)
- Test: `crates/gamebar/tests/skins_update.rs`

**Test scenarios:**
- Three processes started the same day check once.
- A pinned skin is not updated; after `unpin` it is.
- Another source offering a higher version of the same name does not take the skin over.
- An update over the threshold is not installed; the mod shows one toast for that version and never again for it, and the frame stays visible.

**Verification:** With `update auto off`, no source is contacted on a schedule.

### U29. The `/game-bar skin` command and debug

**Goal:** Every skin action is a `/game-bar skin` subcommand answered by the bar.

**Requirements:** SKIN-10, DEV-10, PERF-6, SKIN-12 (confirmation flow), SURF-10 (notices).

**Dependencies:** U26, U27, U28.

**Files:**
- Modify: `mod/hooks/index.ts` (KTD13 registration and round trip), `crates/gamebar/src/bar/lines.rs` (`command`, `reply`)
- Create: `crates/gamebar/src/bar/command.rs` (`list`, `use`, `next`, `add`, `remove`, `update`, `pin`, `unpin`, `set`, `params`, `forget`, `dev`, `debug`), `crates/gamebar-core/src/render_timing.rs` (script, layout, compose, draw times)
- Test: `crates/gamebar/tests/command.rs`, `mod/tests/command.test.ts`

**Test scenarios:**
- `list` shows each skin with its source and marks own skins as in development.
- `use doom` with two sources offering `doom` asks for `use <source>/doom`.
- `set doom refresh_hint 5` stores a declared number; `set doom refresh_hint x` is refused with the old value kept.
- `debug` prints each element's position and size, what the safety net dropped, the time of each surface call and its budget share, the last errors, and only names and sizes of undeclared `vars` keys.
- An unknown skin name is refused with the known names.
- A bar that does not answer within 3 s gives "the bar did not answer".
- `add` against a fake source that takes 10 s replies within 3 s, reports the result later as a toast, and frames keep their pace meanwhile; the current frame stays visible.

**Verification:** The CLI has no skin subcommand (`main.rs` modes: `--version`, `bar`, `install`, `uninstall`, `measure` entry through xtask).

### U30. Skin development workflow

**Goal:** Own folders are development folders with live redraw; `dev` copies a downloaded skin to start one.

**Requirements:** SKIN-14, SAFE-2 (developer-mode writes).

**Dependencies:** U29.

**Files:**
- Create: `crates/gamebar/src/skins/dev.rs` (modification-time watch of the selected own skin, reload after saving pending `vars`, `dev <skin>` copy refusing links and an existing target)
- Modify: `crates/gamebar-core/src/lua/resource.rs` (write inside an own folder only)
- Test: `crates/gamebar/tests/skins_dev.rs`

**Test scenarios:**
- Saving `skin.luau` of the selected own skin redraws it within one check interval, in two sessions.
- A syntax error shows as an error line, never a crash; fixing it redraws.
- A downloaded skin's write is refused; an own skin's write inside its folder works; a write through a link out of it is refused.
- `dev doom` copies `doom@1.2.0/` to `doom/` without the marker and selects it; a second `dev doom` is refused.

**Verification:** The bar never deletes or renames an unmarked folder (a test sweeps every command path).

### U31. Clicks (conditional on U5)

**Goal:** Links open and `on_click` runs where Claude Code delivers clicks.

**Requirements:** SURF-13, EL-1 (`on_click`), EL-40 (scroll by click).

**Dependencies:** U29; built only if U5 shows clicks are delivered on the status line.

**Files:**
- Modify: `mod/hooks/index.ts` (click events with the frame sequence), `crates/gamebar/src/bar/lines.rs` (`click`)
- Create: `crates/gamebar/src/bar/click.rs` (hit test: topmost element with `on_click` or `link`, span before text, child before parent)
- Test: `crates/gamebar/tests/click.rs`

**Test scenarios:**
- A click on an older frame or another skin's frame is ignored.
- `on_click` wins over `link` on the same element; a span's link wins over its text's.
- An `on_click` that throws shows on its surface (SCR-14).
- A skin cannot trigger its own link.

**Verification:** Where clicks are not delivered, the frame is identical with and without handlers.

### U32. Test skin, publishing, golden frames, sweep

**Goal:** The test skin covers every element, property and metric; skins publish from the bar repository; golden frames and the sweep guard the contract.

**Requirements:** SKIN-13, SKIN-8, DEV-2, DEV-3, SKIN-3 (rectangle tests).

**Dependencies:** U29.

**Files:**
- Create: `skins/test/skin.luau`, `skins/test/manifest.toml`, `.github/workflows/skins.yml` (on a merged PR that raises a skin's manifest version: pack, release, update `skins.json`), `crates/xtask/src/golden.rs`, `crates/xtask/src/sweep.rs`, `golden/` (KTD18)
- Test: `crates/gamebar/tests/golden_rects.rs` (rectangles in CI)

**Test scenarios:**
- Rectangles of the test and minimal skins at 58×3 and 80, 120, 160, 200×5 match `golden/` exactly.
- A coverage test fails when an element, property or catalogue metric is missing from the test skin.
- The sweep renders 58–200 × 1–5, reports drops and cuts, writes nothing and exits 0.
- The publish workflow on a version bump produces an archive whose sha256 matches its `skins.json` entry.

**Verification:** SKIN-3's rectangles of the minimal skin match `golden/` exactly in CI; the owner accepts the cell goldens with `cargo xtask golden accept`.

### PR6: Install and release

Waits on: PR5 (needed before this group can start: `install` adds the bar's repository as a skin source, U27).

A separate PR because its release workflow and signing key need the owner's protected-environment approval, which no other PR needs.

### U33. Verified version folders and collection

**Goal:** A binary runs only after its signature is verified, and old versions are collected.

**Requirements:** INST-7, INST-10, INST-6 (lookup adapted), SAFE-8 (binaries).

**Dependencies:** PR5.

**Files:**
- Create: `crates/gamebar/src/install/verify.rs` (KTD15, Ed25519, compiled-in public key), `install/pins.rs` (KTD16)
- Modify: `crates/gamebar/src/install/folders.rs` (staged placement, never overwrite, collection under the install lock at most once a day), `crates/gamebar/src/bar/version.rs` (verified folders only), `crates/gamebar/src/bar/lines.rs` and `mod/hooks/index.ts` (the development-build mark in `hello` and the host cell; the mod's verification before start and handover, KTD15)
- Test: `crates/gamebar/tests/verify.rs`, `tests/collect.rs`

**Test scenarios:**
- A modified binary, an unknown key, another target's signature and a version mismatch are each refused and nothing switches.
- A binary changed after placement is not started by the mod, which shows one notice; the same binary started by hand refuses with one notice.
- The mod refuses a binary whose manifest is signed by another key or for another target, and starts the old version on a failed handover. Under the Q7 fallback (no Ed25519 in `crypto.subtle`), the mod refuses a binary whose SHA-256 or target differs from its manifest, and the wrong-key case is covered by `install`'s refusal before placement.
- A binary copied into a version folder without its manifest refuses to start; the same binary run from `target/` draws, marked as a development build, only when the mod's development option names it; a `target/` path reached through a link into a version folder is not treated as installed.
- A lower version than the highest recorded is accepted only when it is the exact version the mod asks for.
- A folder unused for 31 days with no pin is removed; one with a live pin is kept; collection runs once a day.

**Verification:** The frame path writes nothing for pins or last use.

### U34. Release workflow and marketplace

**Goal:** Only the owner's protected tags produce signed binaries and the plugin version users install.

**Requirements:** INST-3, INST-4, INST-1 (marketplace), PERF-1 (release targets).

**Dependencies:** U33.

**Files:**
- Create: `.github/workflows/release.yml` (owner-created protected `v*` tags, protected environment with approval before signing, three targets; after hashing the signed binaries it generates `install.ps1` and `install.sh` from the reviewed templates in `installers/` with each target's SHA-256 and publishes them with the release), `installers/install.ps1.tmpl`, `installers/install.sh.tmpl` (per-target SHA-256 placeholders filled by the release job, refusal of unsupported platforms; created here so the dry run can generate them, their end-to-end tests are U35's), `.claude-plugin/marketplace.json` (pinned to the tag)
- Modify: `.github/workflows/rust.yml` (a check that the marketplace pins a tag; tag, Cargo, plugin and mod versions equal)
- Test: `crates/gamebar/tests/mod_contract.rs` (marketplace pin)

**Test scenarios:**
- A marketplace entry pointing at a branch fails the check.
- A tag `v4.0.1` with Cargo at 4.0.0 fails the release job before signing.

**Verification:** A dry run on a test tag in a fork produces three signed binaries and pauses for approval.

### U35. `install` and `uninstall`

**Goal:** The documented install steps lead to a drawn bar; `uninstall` removes what the bar manages and keeps what the user made.

**Requirements:** INST-1, INST-2, INST-9, CFG-1, SURF-10 (remedy texts), SKIN-5 (bar repository added as a source).

**Dependencies:** U34, U6 (O-8 result or its fallback).

**Files:**
- Create: `crates/gamebar/src/cli/claude.rs` (finds a real `claude` executable on `PATH`, never a `.cmd`, `.bat` or shell script; runs it directly with fixed arguments; otherwise returns the commands to print, Q1), `crates/gamebar/src/cli/install.rs`, `cli/uninstall.rs` (order: disable the plugin so no mod starts a bar, wait for running bars to end within Claude Code's child grace, then remove files; a file still held on Windows is reported, not forced)
- Modify: `crates/gamebar/src/main.rs`, `mod/hooks/index.ts` (notice texts, default location if O-8 failed), `mod/.claude-plugin/plugin.json` (description)
- Test: `crates/gamebar/tests/install.rs` (sandboxed `CLAUDE_CONFIG_DIR` with a fake `claude`)

**Test scenarios:**
- `install` adds the marketplace, installs the plugin, sets the option and adds the bar's source, printing one line for the source.
- With only a fake `claude.cmd` on `PATH`, `install` and `uninstall` start no process (a process-spawn counter stays at 0) and print the exact `/plugin` commands; with a fake `claude.exe` they run it with the fixed arguments.
- An unsupported architecture stops with one line; a hash mismatch in the script never runs the binary.
- `uninstall` removes binaries, `@` skins, caches and usage records, keeps own skins, `skin-data/` and `settings.toml`, and prints what stayed.
- `uninstall` with two running sessions and a mod restart timer pending leaves no bar process running and none started afterwards.
- An install script generated for a release refuses a binary whose hash differs from the one it carries.
- The plugin alone, without the binary, shows one line with the install command.

**Verification:** Neither Node nor npm is touched by the install path.

### U36. Following the plugin's version

**Goal:** After a plugin update, the next bar process runs the new version once it is downloaded and verified.

**Requirements:** INST-5, SAFE-7 (binary download), SAFE-1.

**Dependencies:** U35.

**Files:**
- Create: `crates/gamebar/src/install/fetch_bin.rs` (download of exactly the version in `hello`, from the owner's release, in the background, inert-aware)
- Modify: `crates/gamebar/src/bar/version.rs`
- Test: `crates/gamebar/tests/bar.rs` (handover after download)

**Test scenarios:**
- A `hello` asking for a missing version starts a background download; the session draws meanwhile and hands over when the verified folder appears.
- The bar never fetches a version on a schedule.
- Inert mode downloads nothing.

**Verification:** No updater code exists beyond this plugin-driven fetch.

### U37. Release readiness

**Goal:** Everything M1 asks to be measured, tested in CI or documented is done before the owner tags 4.0.0.

**Requirements:** DEV-5, DEV-6, DEV-9, DATA-3, PERF-5, INST-8, PERF-2; O-3.

**Dependencies:** U36.

**Files:**
- Modify: `.github/workflows/rust.yml` (mod tests job if U6 allows), `crates/xtask/src/measure_bar.rs` (`--skin`), `README.md`, `CONTRIBUTING.md` (skin authoring, `/game-bar skin`), `docs/architecture.md`, `CLAUDE.md`, `docs/spec/4.0-spec.md` (M1 status lines; open items O-1, O-2, O-3, O-7, O-8 closed with their results)
- Create: `crates/gamebar/tests/no_secrets.rs`

**Test scenarios:**
- After a scripted session whose prompt and tool inputs carry marker strings, no file the bar wrote contains them.
- The mod tests run in CI with the fake child.

**Verification:** `cargo xtask measure --skin test` results on Windows and the Pi are recorded, with frame durations and missed deadlines measured separately for ordinary animated frames (bindings, scrolling, coroutines) and for rebuilds at the status line's rate (PERF-6) and the PERF-5 limits proposed to the owner; the owner confirms INST-8's floor in a live session; the spec's status lines and open items are updated; the version-equality check passes on the owner's release PR.

---

## Verification Contract

| Gate | Command or check | When |
|---|---|---|
| Format | `cargo fmt --all --check` | every PR |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | every PR |
| Tests | `cargo test --workspace` with `GAMEBAR_INERT=1` and the sandbox variables of `crates/gamebar/tests/bar.rs` | every PR, three targets in CI |
| Mod | `claude plugin validate mod`, `claude plugin test mod`, `tsc -p mod` | PRs touching `mod/` |
| Luau types | the Luau analyzer over `skin-lib/` and `skins/` | from U21 |
| Golden rectangles | `crates/gamebar/tests/golden_rects.rs` | from U32 |
| Golden cells, sweep | `cargo xtask golden check`, `cargo xtask sweep` | before each PR merge from PR5, outside CI |
| Measurement | `cargo xtask measure --skin test` | U37 |
| Hygiene | no leftover bar processes or `gamebar-*` temp folders after a test run | every local run |

---

## Definition of Done

- Every M1 requirement of the spec is met or, for the click handling of SURF-13, EL-1 and EL-40, moved to M2 by U5's result, with the owner told.
- Each unit's test scenarios exist and pass; each PR's CI is green on the three targets.
- The spec's status lines for the M1 requirements read "Built" or name what remains, and the spec's open items O-1, O-2, O-3, O-7 and O-8 are closed with their results.
- No dead or experimental code from abandoned attempts remains in the diff.
- The owner has accepted the cell goldens and confirmed the version floor; the release workflow's dry run passed.

---

## Appendix

### A. Supersession of earlier plans

| Earlier plan item | Status for M1 |
|---|---|
| Rust rewrite plan U1, U4, U6–U8 (metrics), U10 (identity, lock), U12 (mod shim), U24 | Done; contributes as kept code |
| Rust rewrite plan U14 (asset store) | Done; lock, unpack and retry reused by U27, npm parts removed in U3 |
| Rust rewrite plan U15, U17 | Not built; re-scoped as U33–U35 |
| Rust rewrite plan U2, U3, U9, U11, U13, U16, U18, U19, U21–U23, U25 | Superseded by the spec (§8) |
| Luau layout plan R1–R4, R13, R14, R19, R28–R30, R34–R36 | Contribute (U12, U13, U20, U22, U24, U32, U37) |
| Luau layout plan R5–R12, R15–R18, R27, R31–R33 | Superseded by the spec's authoring model and catalogue |
| Luau layout plan R20–R26, R37 | M2 |
| Per-session bar plan U1–U9 | Done |
| Per-session bar plan U10 (retire 3.x wiring) | Superseded; `retire-3x` deleted in U1 |

### B. Gap analysis

The requirement-by-requirement gap analysis behind this plan (verdicts and file evidence for every M1 requirement against `326a1af`) was made on 20.12.2026; its corrections to the spec's status lines are in the spec itself.
