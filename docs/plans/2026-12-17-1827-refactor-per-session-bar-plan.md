---
title: Per-Session Bar Process and Shared Rate-Limit File - Plan
type: refactor
date: 2026-12-17
topic: per-session-bar
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Per-Session Bar Process and Shared Rate-Limit File - Plan

## Goal Capsule

- **Objective:** Every Claude Code session that runs with mods shows its game bar from a program whose whole life is that session's, so nothing outlives a session and no install, update or failure leaves a bar stuck on a process of another version. Sessions of one account still show the same, freshest rate limits.
- **Means:** The mod's child process becomes the whole bar. The shared daemon and the statusLine path are removed. The rate-limit pool and the rate-health estimate are kept in versioned files under a cross-process lock.
- **Product authority:** The owner. Decisions dated 17.12.2026. This plan covers area B of the 4.0 per-session scripted bar (issues #173, #176). Area A (#174, #175, #177, Luau layout scripts and the raster service) is not active scope here and runs on this plan.
- **Open blockers:** None.
- **Execution profile:** three pull requests: shared rate-limit data (PR B1), the session process and the mod (PR B2), then removal of the shared daemon and retirement of the 3.x wiring (PR B3). PR B3 merges only after the owner has judged the cost measurement of R23.
- **Stop conditions:** stop and report to the owner when the mod prototype in U7 shows that the mod's events miss something the bar shows today (R9 decides what is dropped, the owner confirms it); when the R23 measurement looks too costly; or when evidence shows a session-settled decision cannot work.
- **Who finishes:** the implementing agent builds, tests and opens each pull request; the owner runs the measurement on the Pi and on Windows, reviews and merges ("mergni").

---

## Product Contract

### Summary

The bar of each session is one process, started by the game-bar mod as its child, that speaks to the mod over stdin and stdout and ends with it. It measures metrics, git and system values itself and gets tool, turn, subagent and task events from the mod. The account-wide rate-limit pool and rate-health estimate are kept in versioned files by read-merge-write under one lock. The statusLine command, the shared daemon and everything that existed only for them are removed in 4.0 on every platform.

### Problem Frame

The 4.0 plan kept one resident daemon per install because several sessions share the rate-limit pool, git and system metrics, which it wanted measured once (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`, Key Decision "The resident daemon stays", R6, R7, R9). Building it showed what that costs. The daemon needs an endpoint identity, retirement when another version is installed, a start throttle with a claim file, an intermediate starter so it survives the mod child that started it, a sessions table with eviction and connection caps, a stream protocol, and one render thread shared by every session because the script host is not `Send` (`crates/gamebar/src/daemon/mod.rs:1-28`, `crates/gamebar/src/daemon/render.rs:1-6`). On Windows it also reaps stale Git Bash statusLine wrappers and counts MSYS processes for every journal (`crates/gamebar/src/reap/mod.rs:1-15`).

The saving on the other side is small. The Rust binary is lean, and what the sessions truly share is a few values: the rate-limit pool and the rate-health estimate. Those are already files that every render merges into (`crates/gamebar-core/src/metrics/ratelimits.rs:153-200`, `:460-511`). They are written atomically but without a cross-process lock, so two processes writing at once can drop each other's reading. With one process per session that race stops being rare.

### Key Decisions

- **One bar process per session instead of the shared daemon.** Governs R1-R5. (session-settled: user-directed — chosen over the resident daemon settled on 07.12.2026: the binary is lean, and keeping a shared daemon alive across versions and failures costs more than measuring a few shared metrics per session.)
- **The statusLine path ends in 4.0 on Linux and Windows.** Governs R18-R20, R24, R28. (session-settled: user-approved — chosen over keeping statusLine on Linux, or on both with the Git Bash risk on Windows: the mod draws the bar under the prompt, and only the statusLine path needed the `tick`, the wrapper reaper and the MSYS count.)
- **Per-session state resets on every restart.** Governs R10, R11. (session-settled: user-directed — chosen over a per-session file that survives a reload: only what Claude Code still holds is read again.)
- **One cross-process lock, for the rate-limit pool and rate health only.** Governs R12-R17, R26, R27. (session-settled: user-approved — chosen over a database server and over locking every shared cache: only these values lose data in a race; a lost cache write only costs a conversion.)
- **The process is reachable only by its own mod.** It has no endpoint, and events arrive over its stdin. Governs R3, R8.
- **No command hooks.** Governs R9, R20, R29. (session-settled: user-directed — chosen over keeping a command hook as a fallback where a mod event falls short: command hooks served the statusLine path, and the mod has its own events.)
- **Updates come through Claude Code's plugin updates; the standalone updater goes.** Governs R25. (session-settled: user-approved — chosen over moving the 4.0 plan's background updater into another process: install is plugin-only, and the daemon that ran it is gone.)
- **3.x leftovers clean themselves up.** Governs R24, R29. (session-settled: user-directed — chosen over keeping no-op hook forwarders indefinitely and over a fixed one-release window: the forwarder that runs anyway removes the wiring it belongs to.)
- **A binary behind its plugin still draws, and catches up on its own.** Governs R32. (session-settled: user-directed — chosen over drawing only a notice: plugin and binary ship together, so a gap is rare, and a partial bar is better than none.)
- **The binary's version follows the mod's.** Governs R4, R25, R31. (session-settled: user-approved — chosen over a plugin that carries the binaries and over moving the binary only through install: a plugin update then also moves the binary, and older sessions finish on their own version.)
- **The mod ends a silent child and starts a new one.** Governs R3. (session-settled: user-approved — chosen over no supervision at all: a hung child would leave a lost bar and could hold the shared lock.)
- **The per-session cost is measured before the daemon is removed.** Governs R23. (session-settled: user-approved — chosen over measuring only with area A: a bad result is cheaper to act on while the daemon still exists.)

### Requirements

**Process lifecycle**

- R1. Each session's bar is one process that the game-bar mod starts as its child; the two speak only over the child's stdin and stdout.
- R2. The process exits when the mod closes its stdin: the mod does so, and starts a new process, when the session ends or changes its id (`/clear`, `/resume`), and a reload, update or unload ends it too; no process and no per-session runtime file outlives it.
- R3. The process opens no endpoint, starts no process that outlives it, and has no idle exit or version handover; its only supervision is the mod ending a child that sent no line for 5 s and starting a new one.
- R4. Processes of different versions run side by side without coordinating; each session runs the version its mod loaded.
- R30. The process writes no per-session file; per-session state lives only in its memory.
- R31. The mod starts the binary whose version equals the plugin's; a version not installed yet is installed by the binary under the install lock before the mod starts it.
- R32. When the wanted version cannot be installed yet, the bar still draws what the installed binary can, with a one-line notice that it is behind, and switches to the wanted version as soon as it becomes available.
- R5. Until the first frame arrives the mod draws an empty bar, and a cold start of about one second with empty values is accepted.

**What the process reads**

- R6. The process measures metrics, git and system values itself, and runs git off the render path so a slow git never stalls a frame.
- R7. Session values that Claude Code holds (context, rate limits, cost, model) come from the mod, read from `$.session`.
- R8. The process receives, from the mod's own events (`tool.call`, `agent.spawn`, `turn.complete`, `session.start`), everything the 11 hook events of 3.x feed today: SessionStart, PreToolUse, PostToolUse, PostToolUseFailure, PermissionDenied, Stop, SubagentStart, SubagentStop, TaskCreated, TaskCompleted and SessionEnd. Not the `classic.<Event>` hooks: an organization's required security plugin can pass them by every user mod (measured 18.12.2026: none of 12 reached a probe mod, while `tool.call` did, subagent calls included).
- R9. The bar uses no command hooks and no `classic.<Event>` hooks; what the mod's own events do not carry, the bar does without. Measured 18.12.2026: PermissionDenied is not told apart from a failed tool call and folds as PostToolUseFailure; the output style is read from the settings, so a style chosen for one session alone is not seen; the live permission mode (`model.permission`) has no source, so the mod starts from the settings' `permissions.defaultMode` and takes the mode each `agent.spawn` names, the newer winning; a shift+tab switch shows at the next spawn (owner's decision, 18.12.2026).

**Restart**

- R10. A restart drops all in-memory state: counters, the mugshot's health series, conversation progress and widget state start over, and nothing per session is written to disk to survive it.
- R11. After a restart the process reads again what Claude Code still holds, and shows nothing it cannot rebuild from it.

**Shared rate-limit file (#176)**

- R12. The account-wide rate-limit pool and the rate-health estimate are kept per account in the user's runtime directory; every frame reads them without the lock and draws their merge with the session's own readings, and only a write takes the one cross-process lock to read, merge and write.
- R13. The pool's merge rule stays as today: a window is matched by its reset time within 60 s, a later window wins, and within one window the reading that changed last wins (`crates/gamebar-core/src/metrics/ratelimits.rs:209-221`).
- R14. The stored data carries a format version, and a process keeps fields it does not know, so processes of different versions share it without loss.
- R15. A process that cannot take the lock within a short bound skips the write and draws the merge it read without the lock, so a held lock never stalls a frame.
- R16. The lock is held by the operating system and ends with the process that holds it, so a crashed process never blocks the others.
- R17. The model cache, the raster disk cache and the CPU sample cache stay outside the lock with last writer wins, and the asset store keeps its own lock.
- R26. Rate health is updated in the same hold of the lock as the pool, from the merged readings, never from a session's own readings alone or without the lock.
- R27. 4.0's files have names 3.x does not write; the 3.x pool and rate-health files are read once, as a seed, when 4.0's do not exist yet.

**StatusLine and install**

- R18. 4.0 has no statusLine command on any platform: no `tick` mode and no Git Bash wrapper reaper. The Git Bash count stays as a metric the bar measures (owner decision 2026-12-18); which metrics a session measures at all is for its game to say, a follow-up issue.
- R19. The bar needs mods: in print mode, on a host without mods, or where an organization's hook refuses the child, there is no bar and nothing fails.
- R20. Install writes no statusLine, removes the statusLine and the 11 command hooks that 3.x wrote while leaving other packages' hooks, and installs the bar only as a plugin.
- R24. The 3.x statusLine forwarder removes the 3.x wiring itself, by R20's and R28's rules, when Claude Code supports mods and the plugin is enabled; otherwise it draws one line naming the remedy: update Claude Code and run `claude-game-bar install`, or stay on claude-game-bar 3.
- R25. There is no standalone updater; the bar updates through Claude Code's plugin updates.
- R28. Install changes the 3.x wiring only once the plugin is installed and Claude Code meets the mod's lowest version; otherwise it leaves that wiring and prints one line saying why.
- R29. The 3.x hook commands stay as forwarders that do nothing and exit 0, so a settings file not yet rewired never blocks a tool; removing them in a later release is a separate decision.

**Verification**

- R21. A test ends the mods of several sessions and finds no bar process and no per-session runtime file left.
- R22. A test lets several processes merge into the pool at once and finds no reading lost and the rate-health sums equal to one sequential pass.
- R23. Before the shared daemon and the stream are removed, the CPU and memory of several concurrent per-session processes (the mod bridge drawing today's skin) are measured on the Pi and on Windows and judged by the owner; area A's whole-frame measurement refines that number.

### Key Flows

- F1. One session's bar
  - **Trigger:** A session starts, the mod loads again after a reload or update, or the session's id changes on `/clear` or `/resume`.
  - **Actors:** Claude Code, the game-bar mod, the bar process, other sessions' bar processes through the shared file.
  - **Steps:** The mod starts the process and draws an empty bar. The process reads the session values from the mod, measures the rest and sends frames. Mod events arrive on stdin as they happen. Each frame reads the account's shared data without the lock and draws it merged with the session's own readings. When its own readings change, the process takes the lock, merges, updates rate health, writes and releases it. When the mod closes stdin, the process exits.
  - **Outcome:** The bar lives exactly as long as the mod's load. The next load starts from zero, apart from the shared rate-limit data.
  - **Covered by:** R1-R3, R5-R8, R10-R16, R26

```mermaid
flowchart TB
  A[Mod loads or the session id changes] --> B[Mod starts the bar process and draws an empty bar]
  B --> C[Process reads session values and measures git and system]
  C --> R[Read the account data without the lock and merge it with own readings]
  R --> D[Frames to the mod]
  E[Mod events on stdin] --> C
  R --> F{Own readings changed?}
  F -->|yes| G[Lock, merge, update rate health, write, unlock]
  G --> D
  F -->|no| D
  D --> H{Mod closed stdin?}
  H -->|no| C
  H -->|yes| I[Process exits; state is gone]
```

### Acceptance Examples

- AE1. Covers R2, R10, R11. Given a session whose bar has counted tools and built a health series, when the user runs `/clear`, then the old process exits, a new one starts, the counters and the series start from zero, and context, rate limits and model show again from what Claude Code holds.
- AE2. Covers R4, R14. Given one session on version N and another on N+1 that adds a field to the stored data, when both write, then N keeps the new field and N+1 reads N's readings.
- AE3. Covers R15. Given another process holds the lock past the bound, when a frame is due, then it draws the merge it read without the lock and skips the write, and the reading reaches the shared data at a later write.
- AE4. Covers R16. Given a process killed while it holds the lock, when another process wants to write, then it takes the lock at once.
- AE5. Covers R13. Given the pool holds 80 % for a 5-hour window and a session whose earlier reading the pool already holds later reads 10 % for the same reset time after a manual usage reset, when it merges, then the pool keeps 10 %.
- AE6. Covers R20, R28. Given a 3.x install whose settings carry the bar's statusLine and hooks, when 4.0 installs, then the settings carry neither, other packages' hooks stay, and the bar runs as a plugin; on a Claude Code without mods the 3.x wiring stays and install prints one line saying why.
- AE7. Covers R19. Given `claude -p`, when the session runs, then no bar process starts and nothing reports an error.
- AE8. Covers R2, R21. Given three sessions with bars, when all three end, then within the time Claude Code takes to end a child's tree no bar process remains.
- AE9. Covers R12. Given session A is idle while session B's rate limits move, when A draws its next frame, then A shows B's newer readings.

### Scope Boundaries

- Layout scripts, widgets and the raster service are area A (`docs/plans/2026-12-17-1305-feat-luau-layout-scripts-plan.md`).
- A bar that survives a reload, `/clear` or update is not wanted; per-session state is not written to disk.
- A party view showing other sessions is not part of 4.0.
- Locking the model cache and the raster disk cache is not wanted (per R17).
- A bar without mods, including print mode, is dropped, not replaced.
- The Git Bash fork failures of Claude Code's own Bash tool on Windows are outside this plan; this plan only removes the bar's share of shell starts.

#### Deferred to Follow-Up Work

- Downloading and verifying a missing binary version: the 4.0 plan's distribution work (KTD13, KTD14 there), now driven from the session process (KTD10) instead of the daemon.
- The `install` command itself, which the 4.0 plan's U15 builds; it calls U10's retirement rule and writes the install directory option of KTD10.
- Removing the 3.x no-op hook forwarders in a later release (R29).

<!-- ce-section: work-relationships -->
### How This Work Fits Together

This plan covers area B: the per-session process and the shared rate-limit file. The breakdown below is the current understanding, not a committed roadmap.

- Area A, Luau layout scripts and the raster service (#174, #175, #177): depends on this plan and lands with it or after it.
- The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`): this plan supersedes its Key Decision "The resident daemon stays", R6, R7, R9, R42 (the `tick`), the part of R44 that sends hook events over IPC, R8 (hooks that run the binary), R13 (the daemon survival check) and its place in R3's release gate, where R21 takes it, the `tick` target of R28's forwarder (now R24), R29 (the background updater), and KTD5 and KTD23 (the detached daemon start and the stream). Its units U11, U12, U13 and U24 are replaced by this plan's units, and its U15 (install) calls U10.
- Merged and open work: the shared daemon (#166) and the stream (#170) are removed; the mod bridge (#171) becomes the session process (U4); the TypeScript shim (#172) is extended (U7); the 5-row DOOM in TOML (#169) is replaced by area A.
- Still to decide: how much of the placements table (#168) area A keeps.

### Dependencies / Assumptions

- Claude Code ends a mod child's whole process tree 3-5 s after it closes the child's stdin; a reload, an update or an unload of the mod ends the child (`$.process.open`).
- `/clear` and `/resume` neither reload the mod nor end its child: the session goes on under a new id with no new `session.start`, and `session.end` reports the reason, so the mod restarts the child itself.
- `$.session.usage` gives context, rate limits and cost, as the mod prototype of 16.12.2026 showed.
- The operating-system file lock the install already uses (`crates/gamebar/src/install/lock.rs`) is available on every shipped platform. It is mandatory on Windows and advisory on Unix, which is enough because only bar processes touch these files.
- Only the 3.x JavaScript installer writes `settings.json` today; the Rust installer (`crates/gamebar/src/install/record.rs:238-248`) has no caller yet, so R20 is a requirement on the 4.0 installer.

### Outstanding Questions

**Deferred to Implementation**

- Partly resolved 18.12.2026: the mod's `classic.<Event>` hooks did not fire at all in a session with an organization's required security plugin (`cc-plugin-sec-default`), which passes them by every user mod; `tool.call` did, two of 18 calls inside a subagent with their `agentId`, and so did `session.start` and `command.run`. The same plugin was reported to pass by another plugin's `prompt.compose` and `session.append` hooks too, A second probe run (18.12.2026, outside auto mode) measured the rest: `agent.spawn` (with its `agentId`), `turn.complete` (with `agentId` and `reason`), `turn.step` (with the main loop's `effort`), `session.end` (`clear`, `prompt_input_exit`) and `session.load` reach the mod; `prompt.compose` never did; a refused permission comes back from `tool.call`'s `next` as `isError`, not `deny`. Owner's decisions 18.12.2026: a refused permission is folded as PostToolUseFailure (PermissionDenied cannot be told apart, R9); the output style comes from the settings' `outputStyle`, read with the usage.

The other planning questions are answered in the Planning Contract: what a restart rebuilds (U5), the file layout and the 3.x files (KTD6), per-session files (R30), git sampling (KTD5) and a child that dies or hangs (KTD9).

### Sources / Research

- Ideation: `docs/ideation/2026-12-17-per-session-scripted-bar-ideation.html` (ideas 1 and 5)
- Issues: #173, #176, #166, #169, #170, #171, #172
- Daemon: `crates/gamebar/src/daemon/mod.rs:1-28`, `crates/gamebar/src/daemon/render.rs:1-29`, `crates/gamebar/src/daemon/sessions.rs:1-34`
- Reaper and MSYS count: `crates/gamebar/src/reap/mod.rs:1-15`
- Rate-limit pool and rate health: `crates/gamebar-core/src/metrics/ratelimits.rs:153-221`, `:460-511`; account key `crates/gamebar-core/src/metrics/account.rs:1-12`
- Atomic write and locks: `crates/gamebar/src/assets/lock.rs:1-39`, `crates/gamebar/src/install/lock.rs:1-41`
- Hook events of 3.x: `src/install/settings.js:26-30`
- Git today comes from the hook journal: `crates/gamebar-core/src/metrics/session.rs:4-5`
- Mod bridge and shim to build on: PR #171 (`crates/gamebar/src/bridge/`, `crates/gamebar/tests/bridge.rs`) and PR #172 (`mod/hooks/index.ts`, `mod/tests/`)

---

## Planning Contract

### Product Contract preservation

Changed during planning by owner decisions of 17.12.2026: R3 (the mod ends a silent child), R24 (the forwarder cleans up the 3.x wiring itself) and R29 (no fixed one-release window). Added: R30 (no per-session files, a clarification of R2 and R10 forced by the core's own per-session writes) R31 (the binary's version follows the mod's) and R32 (a binary behind its plugin still draws and catches up). Clarified: R17 names the CPU sample cache. No other R, F or AE changed.

### Key Technical Decisions

- KTD1. **The session process grows from the mod bridge of PR #171, as the mode `bar`.** The bridge's stdio line protocol, greeting, session composition and keepalive stay; its daemon link, intermediate start and endpoint code go. The shim's argv changes with it. Governs R1-R3.
- KTD2. **One render thread with the daemon's 8 MiB stack owns the script host and every core call; a reader thread feeds it lines.** The main thread's default stack (1 MiB on MSVC) is too small for a skin's recursive tree (`crates/gamebar/src/daemon/mod.rs:57-59`). Pacing copies the daemon stream: render on input or at each whole second, at most once per 100 ms, send only when bytes or size differ (`crates/gamebar/src/daemon/stream.rs:42-43`, `:261-312`). This loop is where area A's widgets will run.
- KTD3. **Per-session state lives in an overlay host.** It wraps `LiveHost`, keeps every file `session_paths` names (checkpoint, journal, advisor, savings, git, msys; `crates/gamebar-core/src/dirs.rs:87-103`) in memory and passes shared files through, so the core stays unchanged. The bridge's `ReadOnly` wrapper is the pattern (`crates/gamebar/src/bridge/local.rs:24-83`). The overlay forwards the shared-file update method of KTD7 to `LiveHost` explicitly, so the locked implementation is never replaced by the trait's unlocked default. Governs R10, R22, R30.
- KTD4. **Events travel as `event` lines in 3.x's slim shape, made from the mod's own events.** `tool.call` sends PreToolUse (`tool_name`, `tool_input`, `agent_id` from `agentId`) before `next`, and after it PostToolUseFailure on a `deny` or `isError`, else PostToolUse; a TaskCreate that succeeded also sends TaskCreated, a TaskUpdate to `completed` TaskCompleted. `agent.spawn` sends SubagentStart with the `agentId` its `next` gives; `turn.complete` sends SubagentStop when it carries an `agentId`, else StopFailure on `reason` `error`, nothing on `aborted` and Stop otherwise; each child gets SessionStart at its start, since `session.start` fires before any child; the main loop's `turn.step` gives the effort. The process folds each line through the core's journal fold. A send never awaits, and events with no child to receive them are dropped (R10). Governs R8, R9. (session-settled: user-approved 18.12.2026 — chosen over `classic.<Event>` hooks, which an organization's required security plugin passes by every user mod.)
- KTD5. **Git is probed on a background thread of the process** with 3.x's three commands, a 1 s timeout each, the same triggers (session start, Stop, write tools, cwd change) and the 4 s throttle (`src/platform/snapshots.js:10-51`). The result is folded as a `git` event. Children still running when the process exits are killed. Governs R6.
- KTD6. **One shared file per account holds pool and health:** `claude-game-bar-ratelimits-<key>.json` in the runtime directory, as `{v: 1, pool, health}` plus any field a newer version added, and a sibling lock file that is never deleted. The name stays outside the `gamebar_*` pattern that 3.x's sweep deletes. A file with a higher `v` is read but never written. When the file is missing, the first locked writer seeds it once from 3.x's `gamebar_ratelimits_<key>.json` and `gamebar_ratehealth_<key>.json`, falling back to the global health file. `GAMEBAR_RATELIMITS` keeps overriding the path. Governs R12, R14, R26, R27.
- KTD7. **The lock enters through one new object-safe `Host` method that updates a shared file through a closure.** Its default reads, calls and writes, so `MemHost`, the replay host and the corpus keep today's behaviour. `LiveHost` takes the file lock with a short bound, re-reads, calls, writes and unlocks; on a timeout it skips the write and still returns the merge of the unlocked read. The core computes the pool merge and the health update in that one closure, health right after the merge. Each frame reads the file without the lock. Governs R12, R15, R16, R22, R26.
- KTD8. **`InstallLock` becomes a general `FileLock` over a path**, keeping `File::try_lock`, 10 ms polling and a wait bound (`crates/gamebar/src/install/lock.rs`). Install keeps using it under its own file name. Governs R16.
- KTD9. **The mod restarts and watches its child.** It restarts on whichever comes first: `session.end` with reason `clear` or `resume`, or a new id from `session.load` (a resume or a fork binds one). Restarts are deduplicated by session id and never happen on compact. A `session.end` with any other reason ends the child for good. A restart ends the old child's stdin with `$.process.end` and opens a new one. The child sends a keepalive once a second from its reader thread from the moment it starts, independent of rendering or any lock wait. A child that sent no line for 5 s gets its tree closed and is started again with the existing 1-30 s backoff. Children start only on an interactive terminal surface, which keeps AE7. Governs R2, R3. (session-settled: user-approved — chosen over no supervision: a hung child would leave a lost bar and could hold the shared lock.)
- KTD10. **Versions are pinned through version folders.** The plugin option names the install directory instead of a binary path, and the mod looks up the folder for its own version in the install record. When that folder is missing, the mod starts the record's current binary with its wanted version in `hello`. That binary promotes the version only through the 4.0 plan's KTD13 flow, which this plan keeps:
  1. Copy the package binary and its detached signature into a staging folder inside the owner-only install directory.
  2. Verify the staged copy with the binary's embedded keys under KTD14's version and target rule.
  3. Rename it into the folder named for the signed version, record it, and answer `restart` with the path.

  Until that verification exists, and whenever it fails, no version is promoted. The installed binary then draws anyway when its protocol is in range, with a notice that it is behind, and checks again about once a minute; when the wanted version appears, it answers `restart` with that path (R32). With no protocol in range, it answers the `notice` alone. Downloading a missing version stays with the 4.0 plan's distribution work. Governs R4, R25, R31. (session-settled: user-approved — chosen over a plugin that carries binaries and over install-only updates: one update path, and older sessions finish on their own version.)
- KTD11. **The 3.x wiring is retired by the Rust binary.** A new mode `retire-3x` reads the statusLine payload from stdin and checks two things: Claude Code's `version` in the payload meets the mod's floor, and the settings enable the plugin. Only then does it remove the bar's 3.x statusLine and hooks, matched by 3.x's ownership marks (`src/install/settings.js:36-45`), from the user, project and local settings files that hold them. It does this under the install lock and keeps a `.bak`. Otherwise it prints R24's line. The 3.x shell forwarders exec this mode; `src/hook.js` becomes a Node no-op. Both ship under the approved npm-shim exception. Governs R20, R24, R28, R29. (session-settled: user-directed — chosen over permanent no-op hooks and a one-release window: the forwarder that runs anyway removes its own wiring.)
- KTD12. **The cost is measured by a `bar` arm of `cargo xtask measure`.** It starts N session processes fed by a fake shim over the line protocol and samples CPU and memory. The owner runs it on the Pi and on Windows. Removal of the daemon (PR B3) waits on the owner's judgment. Governs R23.
- KTD15. **The `bar` process creates and checks its private runtime directory itself.** `ensure_runtime_dir`, `ensure_private_dir` and the Windows owner-only helpers move out of `crates/gamebar/src/ipc/` into a module that survives the daemon's removal (`crates/gamebar/src/ipc/mod.rs:85-94`, `crates/gamebar/src/ipc/unix.rs:67-87`; `crates/gamebar/src/install/private_dir.rs` imports the Windows ones). A process start calls it before its first account-file read or lock. If the check fails, the process draws without the shared file and writes nothing there. Governs R12, R16.
- KTD16. **The `bar` process starts the asset installs its renders ask for.** The daemon's `Installer` (`crates/gamebar/src/daemon/shared.rs:245-286`) moves to the process. Each render drains `take_installs()` into it on a background thread, under the asset store's own lock (R17).

### High-Level Technical Design

Components after this plan:

```mermaid
flowchart TB
  CC[Claude Code] -- classic events, tool.call, session.load --> MOD[game-bar mod, TypeScript]
  MOD -- stdin: hello, site, session, usage, event --> RD[reader thread]
  RD --> RT[render thread, 8 MiB: core + overlay host]
  RT -- stdout: frame, keepalive, notice, restart --> MOD
  RT --> GIT[git probe thread]
  RT -- unlocked read each frame --> SF[(account file: v, pool, health)]
  RT -- FileLock, read-merge-write --> SF
  MOD -- ui.render StatusLine --> CC
```

The child's life as the mod sees it:

```mermaid
stateDiagram-v2
  [*] --> Starting: session.start on a terminal surface
  Starting --> Waiting: hello sent, empty bar drawn
  Waiting --> Drawing: first frame
  Drawing --> Drawing: frames and keepalives
  Drawing --> Restarting: new session id, or session end by clear or resume
  Waiting --> Restarting: restart line, new session id, or session end by clear or resume
  Drawing --> Killed: no line for 5 s
  Killed --> Starting: after backoff
  Restarting --> Starting: old stdin ended
  Drawing --> [*]: reload, update, unload, or session end for another reason
```

One shared write:

```mermaid
sequenceDiagram
  participant P as bar process
  participant L as lock file
  participant F as account file
  P->>F: read without lock, merge with own readings, draw
  alt own readings changed
    P->>L: try lock, short bound
    alt lock taken
      P->>F: re-read, merge pool, update health, write
      P->>L: unlock
    else timed out
      Note over P: skip write, keep drawing the unlocked merge
    end
  end
```

The line protocol keeps PR #171's version 1 framing, one JSON object per line. It adds `event{name, ev, ts}` from the mod, `want` on `hello`, and `restart{path}` from the process; old peers ignore unknown types.

### Open Questions

**Gates on merging**

- PR B3 merges only after the owner has judged the U8 measurement. (Done 2026-12-18: results on #181; the owner approved B3.)

**Deferred to implementation**

- The lock bound of R15 (tens of milliseconds expected) and the watchdog's exact silence limit around 5 s.
- Whether `claude plugin test` runs headless in GitHub Actions, so the mod's tests can join CI.
- Whether the session process keeps `lower_priority` (U9). (Decided 2026-12-18, owner: yes, the session process lowers its own priority.)
- How the savings value behaves when its log offset starts from zero after a restart.
- Which fields the install record gains for KTD10: a version-to-folder map, the npm package root as a promotion source, and which version folders count as in use now that settings name none.

### Risks

| Risk | Mitigation |
|---|---|
| An organization's required plugin passes `classic.<Event>` hooks by every user mod (measured 18.12.2026), and possibly some of the mod's own events | KTD4 takes events from the mod's own events; `tool.call` and `session.start` reached the probe, the rest is measured by a second probe run before U7's event code; restarts never depend on one event, the 1 s tick compares the session id |
| The per-session cost is too high on the Pi | KTD12 measures before any shared code is deleted; git and system sampling rates are the first levers |
| Windows keeps a running exe locked | Version folders are never overwritten (KTD10); a new version gets a new folder |
| A forwarder rewrites a settings file wrongly | The install lock, the `.bak` copy, 3.x's ownership marks, and an untouched file when it does not parse (KTD11) |
| The corpus pins 3.x's rate-limit files byte for byte | A recorded divergence in `corpus/divergences.md` (U2) |

### System-Wide Impact

On Windows, Claude Code stops starting a Git Bash wrapper every second for the bar, which was its share of the MSYS fork failures. Each session now runs its own git and system sampling. The runtime directory gains one file and one lock file per account and loses the per-session files. User, project and local `settings.json` files lose the bar's 3.x entries.

---

## Implementation Units

### PR B1: Shared rate-limit data under one lock

Waits on: nothing.

### U1. A general file lock

**Goal:** `InstallLock` becomes `FileLock` over any path, so the rate data and install share one OS-held lock primitive.

**Requirements:** R16

**Dependencies:** none

**Files:**
- Modify: `crates/gamebar/src/install/lock.rs` (or move it to `crates/gamebar/src/lock.rs` and re-export)
- Modify: `crates/gamebar/src/install/record.rs`, `crates/gamebar/src/install/folders.rs`
- Test: `crates/gamebar/tests/lock.rs`

**Approach:** keep `File::try_lock`, the 10 ms retry and the `TimedOut` error; take the lock file path as an argument; create the file `0o600` on Unix and never delete it (KTD8).

**Patterns to follow:** `crates/gamebar/src/install/lock.rs`.

**Test scenarios:**
- A second acquire on a held path times out after its bound with `TimedOut`.
- An acquire after the holder drops succeeds at once.
- Covers AE4. A child process that holds the lock is killed, then an acquire in the parent succeeds at once.
- The lock file still exists after release.

**Verification:** install record tests still pass on the new lock.

### U2. Shared rate data in the core: one file, one update

**Goal:** the pool and rate health move to one versioned file per account, updated in one closure and read without the lock every frame.

**Requirements:** R12, R13, R14, R15, R26, R27; AE2, AE5, AE9

**Dependencies:** none

**Files:**
- Modify: `crates/gamebar-core/src/host.rs` (new update method with a default)
- Modify: `crates/gamebar-core/src/metrics/ratelimits.rs`, `crates/gamebar-core/src/metrics/mod.rs`, `crates/gamebar-core/src/dirs.rs`
- Modify: `crates/gamebar-core/src/metrics/testhost.rs`
- Modify: `corpus/divergences.md`
- Test: `crates/gamebar-core/src/metrics/ratelimits_tests.rs`, `crates/gamebar-core/tests/metrics_corpus.rs`

**Approach:**
1. Add the `Host` update method of KTD7 with a plain default.
2. Give the account file the `{v, pool, health}` shape of KTD6, keeping unknown fields and refusing to write a higher `v`.
3. Join `sync_rate_limits` and `rate_health_value` into one closure: merge the pool, then update health from the merged readings (`crates/gamebar-core/src/metrics/mod.rs:78-128`).
4. Seed a missing file from the 3.x files inside the closure.
5. Record the file-name and format change as a corpus divergence.

**Execution note:** start with failing tests for the idle-session read and the kept unknown field.

**Patterns to follow:** `stamp_readings`, `merge_rate_limits` and `keep_unread` in `crates/gamebar-core/src/metrics/ratelimits.rs`.

**Test scenarios:**
- Covers AE9. Session A has not changed its readings while the file holds session B's newer 5-hour reading; A's next values show B's reading and nothing is written.
- Covers AE2. A file with an unknown top-level field and an unknown pool field is merged and written; both fields survive.
- A file with `v: 2` is read for drawing and never written.
- Covers AE5. A session the pool already knows drops from 80 % to 10 % in the same window; the merged pool holds 10 %.
- A session the pool does not know reads 10 % below the pool's 80 % in the same window; the pool keeps 80 %.
- The health sums after one update equal the sums 3.x computes from the same merged readings.
- With no account file and 3.x's two files present, the first update seeds from them; a second update does not read them again.
- With neither file, health seeds from the global 3.x health file as today.

**Verification:** the core and corpus suites pass with the divergence entry in place.

### U3. The locked update in the live host

**Goal:** `LiveHost` implements the update under `FileLock`, so concurrent processes lose no reading.

**Requirements:** R12, R15, R16, R22; AE3, AE4

**Dependencies:** U1, U2

**Files:**
- Modify: `crates/gamebar/src/host/mod.rs`
- Test: `crates/gamebar/tests/shared_rates.rs`

**Approach:** lock next to the account file with a short bound; on a timeout skip the write and return the closure's merge of the unlocked read (KTD7). The tests spawn their own test binary as worker processes.

**Test scenarios:**
- Several processes each merge a different session's readings at once; the file ends with every reading, and the health sums equal one sequential pass (R22).
- Covers AE3. Another process holds the lock past the bound; the update returns the unlocked merge and writes nothing.
- Covers AE4. A worker killed while holding the lock does not block the next update.

**Verification:** the test passes on all three CI targets.

### PR B2: The session process and the mod

Waits on: PR B1, merge order only. A separate PR because the owner reviews and approves each one, and B1 with B2 would not fit one careful sitting.

### U4. The session process: mode `bar`

**Goal:** the binary runs as the session's whole bar: it reads the mod's lines, renders on its own thread and exits when stdin closes, with no per-session file.

**Requirements:** R1, R2, R3, R5, R10, R12, R21, R22, R30; AE8

**Dependencies:** U3

**Files:**
- Create: `crates/gamebar/src/bar/` (`mod.rs`, `lines.rs`, `payload.rs`, `render.rs`, `overlay.rs`), carried over from PR #171's `crates/gamebar/src/bridge/`
- Modify: `crates/gamebar/src/main.rs`
- Move: `frame_text`, `placements`, `sized_env` and the asset `Installer` out of `crates/gamebar/src/daemon/` into `bar/` (KTD16)
- Move: `ensure_runtime_dir`, `ensure_private_dir` and the Windows owner-only helpers out of `crates/gamebar/src/ipc/` into `crates/gamebar/src/runtime_dir.rs`, updating `crates/gamebar/src/install/private_dir.rs` (KTD15)
- Test: `crates/gamebar/tests/bar.rs`, `crates/gamebar/tests/fixtures/mod-session.json`

**Approach:**
1. Start from PR #171's bridge. Drop the daemon link, `start.rs` and the 3.x marker.
2. Render on one thread with `THREAD_STACK` and pace as KTD2 says.
3. Wrap `LiveHost` in the overlay host of KTD3, forwarding the shared-file update.
4. Create and check the runtime directory at start (KTD15), and drain asset installs after each render (KTD16).
5. Send keepalives from the reader thread from the first moment (KTD9).
6. On stdin end, let the render thread finish a write in progress before the process exits, so no `<file>.<pid>.tmp` is left behind.

**Patterns to follow:** `crates/gamebar/src/daemon/render.rs` `draw`, `crates/gamebar/src/daemon/stream.rs` `Pump::run`, and the sandbox in PR #171's `tests/bridge.rs`.

**Test scenarios:**
- After `hello` and `session`, the first frame arrives; an unchanged second sends no new frame.
- A site change re-renders at once with the new columns and rows.
- Covers AE8. Three processes have their stdin closed; within a second none runs, and the runtime directory holds no per-session file and no `.tmp`.
- A whole session of renders leaves no checkpoint, advisor, savings, git or msys file on disk (R30).
- The tall DOOM skin renders without a stack overflow.
- A panic inside the core draws the next frame normally.
- With the runtime directory missing at start, it is created owner-only and the account file and its lock appear there.
- A runtime directory owned by another user, or open to group or others, is refused: frames still draw and nothing is written into it.
- A render that asks for a missing pinned asset package starts one install, and later frames draw the assets once it lands.
- Two `bar` processes merge different readings at once through the overlay host; the account file ends with both.
- A render thread blocked for longer than 5 s still lets keepalives through.

**Verification:** `bar.rs` passes on all three CI targets; no process or `gamebar-*` directory survives the tests.

### U5. Events, git and the restart rebuild

**Goal:** the process folds the mod's events into its in-memory state and probes git itself, so activity, squad, tasks and git show as they did with hooks.

**Requirements:** R6, R7, R8, R11; AE1

**Dependencies:** U4

**Files:**
- Create: `crates/gamebar/src/bar/events.rs`, `crates/gamebar/src/bar/git.rs`
- Modify: `crates/gamebar/src/bar/lines.rs`
- Test: `crates/gamebar/tests/bar.rs`, `crates/gamebar/tests/fixtures/events/`

**Approach:**
- Decode `event` lines and fold them with `fold_event` (KTD4).
- Run the git probe of KTD5 on its own thread and hand its result to the render thread.
- After a restart, rebuild only what the core reads from disk: Claude Code's task files and subagent meta files (`crates/gamebar-core/src/metrics/tasks.rs:12-155`, `crates/gamebar-core/src/metrics/subagents.rs`).

**Test scenarios:**
- A PreToolUse then PostToolUse pair opens and closes a span, and the activity value shows it.
- SubagentStart with an agent type adds a squad member; SubagentStop finishes it.
- TaskCreated and TaskCompleted change the task count.
- PostToolUseFailure, PermissionDenied and StopFailure each raise the error count.
- In a git repository the branch shows after the first probe. A git that sleeps longer than its timeout leaves frames on time and the old branch shown.
- A probe still running at stdin end leaves no git process behind.
- Covers AE1. A process restarted in a session with tasks on disk shows those tasks and zero tool counters.

**Verification:** the fold produces the same activity values for a recorded 3.x journal replayed as event lines.

### U6. Version pinning and handover

**Goal:** each session runs the binary of its plugin's version, and a plugin update moves the binary too.

**Requirements:** R4, R25, R31, R32

**Dependencies:** U4; the 4.0 plan's signing and verification work (KTD13, KTD14 there) for promotion itself

**Files:**
- Create: `crates/gamebar/src/bar/version.rs`
- Modify: `crates/gamebar/src/install/record.rs`, `crates/gamebar/src/install/folders.rs`
- Test: `crates/gamebar/tests/bar_version.rs`

**Approach:** implement KTD10. Lookup and handover (`restart` to an installed folder) land now. Promotion stages, verifies and renames by the 4.0 plan's KTD13 flow; until that plan's verification code exists, promotion is disabled and a missing version always answers the `notice`.

**Test scenarios:**
- `hello` wants the binary's own version: frames follow.
- It wants another installed version: the process answers `restart` with that folder's binary and exits.
- It wants a version that is not installed and no verification is available: no folder is created, frames follow from the installed binary with a notice that it is behind.
- The wanted version appears while the behind binary is drawing: within the next check the process answers `restart` with its path.
- The installed binary's protocol is out of range: only the `notice` is answered and no frame is drawn.
- With verification available, a correctly signed package binary for the wanted version and this target is staged, verified, renamed into its folder, recorded and answered.
- An unsigned or wrongly signed binary, or one signed for another target, is not promoted and the `notice` is answered.
- A promotion killed in the middle of copying leaves no version folder, and the next start promotes cleanly.
- Two processes promote the same version at once: one folder results.

**Verification:** an existing version folder is never overwritten, and only a verified binary ever enters one.

### U7. The mod: events, restart, watchdog and version

**Goal:** the mod forwards events, restarts its child on a new session id, replaces a silent child, starts the right version and drops the statusLine path.

**Requirements:** R2, R3, R5, R8, R9, R19, R31; AE1, AE7

**Dependencies:** U4, U5, U6

**Files:**
- Modify: `mod/hooks/index.ts`, `mod/types/index.d.ts`, `mod/.claude-plugin/plugin.json` (carried over from PR #172)
- Test: `mod/tests/events.test.ts`, `mod/tests/restart.test.ts`, `mod/tests/watchdog.test.ts`, `mod/tests/version.test.ts`, `mod/tests/fake.ts`

**Approach:**
1. Forward events by KTD4.
2. Restart and watch the child by KTD9, with restarts deduplicated by session id.
3. Start by version by KTD10, and follow a `restart` line.
4. Remove `namesTick`, the `command` placement and the matching state type.

**Execution note:** the throwaway check ran on 18.12.2026 (a probe mod counting `classic.*` and `tool.call`): no classic event reached it, `tool.call` did, inside subagents too. The owner approved taking events from the mod's own events (KTD4). A second probe run counts `agent.spawn`, `turn.complete` (by agent and reason), `session.end`, `session.load`, `session.measure`, `prompt.compose`, the StatusLine render, and what `tool.call`'s `next` returns for a refused permission; the event code waits for it, the restart, watchdog and version parts do not. Record both runs on #173.

**Patterns to follow:** PR #172's `restart.test.ts`, `staleness.test.ts` and its fake child.

**Test scenarios:**
- Covers AE1. `session.load` with a new id ends the old child's stdin and starts a new child that gets the new `session` line.
- `session.end` with reason `clear` restarts the child once, even when `session.load` with the new id follows.
- `session.end` with another reason ends the child and starts none.
- A compaction (`session.compact`) restarts nothing.
- A child that sends nothing for 5 s is closed and started again after the backoff.
- A child that sends only keepalives for 10 s, while it waits on a lock, is not closed.
- A `tool.call` for an `Agent` call sends a PreToolUse `event` line with `tool_name` and `tool_input.subagent_type`; after `next`, a `deny` sends PermissionDenied, an `isError` PostToolUseFailure, else PostToolUse.
- An `agent.spawn` sends SubagentStart with the started `agentId`; its `turn.complete` sends SubagentStop; the main loop's `turn.complete` sends Stop, or StopFailure on `reason` `error`.
- A TaskCreate that succeeded sends TaskCreated; a TaskUpdate to `completed` sends TaskCompleted.
- A `tool.call` inside a subagent sends the agent id.
- The event hook returns before the child has read the line.
- Covers AE7. With no terminal surface, no child starts.
- A `restart` line from the child starts the named binary.

**Verification:** `claude plugin test mod` passes locally.

### U8. The measurement arm

**Goal:** the owner can measure N session processes on the Pi and on Windows before shared code is deleted.

**Requirements:** R23

**Dependencies:** U4, U5

**Files:**
- Modify: `crates/xtask/src/measure.rs`

**Approach:** add the `bar` arm of KTD12 beside the existing arms. It drives a fake shim per process (hello, session, usage, a steady trickle of events) and reports CPU and resident memory per process and in total.

**Test expectation:** none — a measurement tool; a local run with two processes that prints its table is the smoke check.

**Verification:** the owner's results are recorded on #173 before PR B3 merges.

### PR B3: Remove the shared daemon and retire the 3.x wiring

Waits on: PR B2 to merge first, merge order only. The owner's judgment of the U8 results gates this merge (Open Questions). A separate PR because the owner reviews and approves each one, and B2 with B3 would not fit one careful sitting.

### U9. Remove everything that existed only for sharing

**Goal:** the shared daemon, the endpoint, the reaper, the detached start and the probe modes leave the code.

**Requirements:** R3, R18

**Dependencies:** U4, U8

**Files:**
- Delete: `crates/gamebar/src/daemon/`, the endpoint code of `crates/gamebar/src/ipc/` (its runtime-directory and owner-only helpers moved in U4), `crates/gamebar/src/reap/`, `crates/gamebar/src/spawn/`, `crates/gamebar/src/probe.rs`
- Delete: `crates/gamebar/tests/daemon.rs`, `crates/gamebar/tests/stream.rs`, `crates/gamebar/tests/ipc.rs`, `crates/gamebar/tests/spawn_fds.rs`
- Modify: `crates/gamebar/src/main.rs`, `crates/gamebar/src/lib.rs`, `crates/gamebar/Cargo.toml`, `crates/xtask/src/measure.rs`
- Modify: `docs/architecture.md`, `CLAUDE.md`, `CONTRIBUTING.md`

**Approach:**
1. Move `install::reconcile` from the daemon's start to the start of a `bar` process, under the install lock, after the first keepalive has gone out.
2. Keep `lower_priority` and call it at the start of a `bar` process (owner decision 2026-12-18); the rest of `spawn/` goes.
3. Point the docs at the per-session process.

**Test scenarios:**
- `claude-game-bar daemon` exits 2 as an unknown mode.
- A `bar` process reconciles a pending install record at start.

**Verification:** the workspace builds and tests on all three targets with no dead code warnings.

### U10. Retire the 3.x wiring

**Goal:** a 3.x settings file that names the bar either cleans itself up or explains the remedy, and never blocks a tool.

**Requirements:** R20, R24, R28, R29; AE6

**Dependencies:** U1, U9

**Files:**
- Create: `crates/gamebar/src/retire.rs`
- Modify: `crates/gamebar/src/main.rs`
- Modify: `src/hook.js`, `src/gamebar-client.sh`, `src/doombar-client.sh`, `src/statusline.js`, `package.json`
- Test: `crates/gamebar/tests/retire.rs`, `test/forwarders.test.mjs`

**Approach:**
1. Port 3.x's ownership marks for hooks and statusLine.
2. Implement KTD11 over the user, project and local settings files.
3. Turn `src/hook.js` into a no-op that exits 0.
4. Make the three statusLine forwarders exec `retire-3x` with the payload on stdin, and print R24's line when the binary is missing.

Owner decision 2026-12-18: PR B3 builds the `retire-3x` mode with its tests (steps 1 and 2 and the hardening below). Steps 3 and 4, which turn the 3.x scripts into forwarders, move to the 4.0 cutover (the 4.0 plan's U25), which removes the rest of `src/` anyway: switching them now would stop every 3.x bar wired to a checkout of master, the end-to-end and render tests that drive those scripts, and 3.x patch releases from master.

**Test scenarios:**
- Covers AE6. User settings hold the bar's 3.x statusLine and 11 hooks plus another package's hook, the payload version meets the floor and the plugin is enabled. The bar's entries are removed, the other hook stays, and a `.bak` exists.
- The payload version is below the floor: the file is unchanged and the line names updating Claude Code or staying on claude-game-bar 3.
- The plugin is not enabled: the file is unchanged and the line names `claude-game-bar install`.
- The entries live in project or local settings: those files are cleaned the same way.
- A settings file that does not parse is left untouched and the line is printed.
- Two forwarders run at once: one rewrite happens and neither fails.
- `src/hook.js` exits 0 with no output for any input.

**Verification:** a forwarder run on a sandbox settings file never touches the real `~/.claude`.

---

## Verification Contract

| Check | Command or step | Applies to |
|---|---|---|
| Format and lint | `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` | every PR |
| Rust tests on three targets | `cargo test --workspace` (CI `rust.yml`: windows msvc, linux musl x64 and arm64) | every PR |
| Corpus | `crates/gamebar-core/tests/corpus.rs` and `metrics_corpus.rs` green with the U2 divergence recorded | B1 |
| JavaScript tests | `npm test` (CI `test.yml`) | B2, B3 |
| Mod tests | `claude plugin test mod`, run locally; CI only if it runs headless there (Open Questions) | B2 |
| Cost | `cargo xtask measure` with the `bar` arm, run by the owner on the Pi and on Windows | before B3 merges |
| Live check | the owner runs a session: first frame, `/clear`, `/reload-plugins`, a plugin update, a killed child; each restarts or recovers the bar as R2 and R3 say | B2 |
| Clean environment | after tests, no `claude-game-bar` process and no `gamebar-*` temporary directory remain | every PR |

---

## Definition of Done

- Every requirement R1-R32 is met and every acceptance example AE1-AE9 has a passing test or a recorded live check, with two named exceptions. The `install` command's parts of R20, R28 and AE6 are met through U10's retirement rule here and finished by the 4.0 plan's U15. Promotion of a missing binary version under R31 works once that plan's signing and verification land; until then the installed binary draws behind its plugin as R32 says.
- The owner has judged the U8 measurement before PR B3 merged.
- The U7 event check is recorded on #173, and anything R9 drops has the owner's confirmation.
- No per-session file is written by the process; the runtime directory holds only shared caches, the account file and its lock.
- `docs/architecture.md`, `CLAUDE.md` and `CONTRIBUTING.md` describe the per-session process; nothing describes the shared daemon or the statusLine path as current.
- Code from abandoned approaches is removed from the diff; PRs #169, #170, #171 and #172 are closed or superseded with a note pointing at this plan.
- Every test cleans up its processes and temporary directories.

---

## Deferred / Open Questions

These entries are review items left for the author; they do not block implementation.

### From 2026-12-17 review

- **Older plugins may want an older binary than the rule against downgrades allows** — KTD10 - Versions are pinned through version folders (P2, security, confidence 75)

  The 4.0 plan accepts only a version higher than the highest one recorded, to stop an old signed binary with a known flaw from coming back. An older plugin that legitimately wants its own older binary would then get no binary of its own.
  Change: decide whether a lower version may be promoted only when it is exactly the version the mod asks for and correctly signed.

- **A reading skipped under a held lock may never reach the shared file** — R15 - lock timeout / U2, U3 (P1, codex, confidence 75)

  A process writes only when its own readings change, so a session that timed out on the lock and then goes idle never retries, and other sessions never see its reading.
  Change: keep a pending flag after a skipped write and retry on the next frames until a locked write succeeds, keeping the reading's original change time; add a test of a timeout followed by release with no new input.

- **The forwarder could write through links or into the wrong project** — KTD11 - 3.x wiring retired by the Rust binary / U10 (P1, codex, confidence 75)

  The statusLine forwarder now rewrites user, project and local settings files on its own. Without trusted discovery of the config home and project root and without refusing linked settings or backup paths, a crafted path could redirect the write.
  Change: derive the settings paths from the user's config home and the payload's project root only, refuse links and reparse points for settings and backups, replace atomically, and add tests for linked files and misleading payload paths.
  Decided 2026-12-18 (owner): adopted in U10.

- **3.x's ownership marks can match another package's hook** — KTD11 / U10 (P2, codex, confidence 75)

  The marks accept any command ending in the 3.x hook script's path, so another package with the same script name would lose its hook when the forwarder cleans up.
  Change: remove an entry only when its path resolves to a claude-game-bar package root, keep ambiguous entries and report them, and add a fixture with another package's same-named script.
  Decided 2026-12-18 (owner): adopted in U10.

- **Older writers can still drop newer fields inside nested objects** — R14 - format version / U2 (P2, codex, confidence 75)

  The plan keeps unknown top-level and pool fields, but the health state and the per-session and per-window records are rebuilt from scratch, so an older process would erase fields a newer one added there.
  Change: merge known-field changes into the stored objects at every level, and add round-trip tests with unknown health, session-record and window fields.
