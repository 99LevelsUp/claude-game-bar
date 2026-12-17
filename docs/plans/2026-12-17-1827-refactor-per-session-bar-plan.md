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
- **For one release the 3.x statusLine forwarder asks for an install.** Governs R24. (session-settled: user-approved — chosen over drawing a bar or nothing: the `tick` it ran is gone.)
- **The per-session cost is measured before the daemon is removed.** Governs R23. (session-settled: user-approved — chosen over measuring only with area A: a bad result is cheaper to act on while the daemon still exists.)

### Requirements

**Process lifecycle**

- R1. Each session's bar is one process that the game-bar mod starts as its child; the two speak only over the child's stdin and stdout.
- R2. The process exits when the mod closes its stdin: the mod does so, and starts a new process, when the session ends or changes its id (`/clear`, `/resume`), and a reload, update or unload ends it too; no process and no per-session runtime file outlives it.
- R3. The process opens no endpoint, starts no process that outlives it, and has no idle exit, version handover or supervision.
- R4. Processes of different versions run side by side without coordinating; each session runs the version its mod loaded.
- R5. Until the first frame arrives the mod draws an empty bar, and a cold start of about one second with empty values is accepted.

**What the process reads**

- R6. The process measures metrics, git and system values itself, and runs git off the render path so a slow git never stalls a frame.
- R7. Session values that Claude Code holds (context, rate limits, cost, model) come from the mod, read from `$.session`.
- R8. The process receives, from the mod's `classic.<Event>` hooks and other mod events, everything the 11 hook events of 3.x feed today: SessionStart, PreToolUse, PostToolUse, PostToolUseFailure, PermissionDenied, Stop, SubagentStart, SubagentStop, TaskCreated, TaskCompleted and SessionEnd.
- R9. The bar uses no command hooks; what the mod's events do not carry, the bar does without.

**Restart**

- R10. A restart drops all in-memory state: counters, the mugshot's health series, conversation progress and widget state start over, and nothing per session is written to disk to survive it.
- R11. After a restart the process reads again what Claude Code still holds, and shows nothing it cannot rebuild from it.

**Shared rate-limit file (#176)**

- R12. The account-wide rate-limit pool and the rate-health estimate are kept per account in the user's runtime directory; every frame reads them without the lock and draws their merge with the session's own readings, and only a write takes the one cross-process lock to read, merge and write.
- R13. The pool's merge rule stays as today: a window is matched by its reset time within 60 s, a later window wins, and within one window the reading that changed last wins (`crates/gamebar-core/src/metrics/ratelimits.rs:209-221`).
- R14. The stored data carries a format version, and a process keeps fields it does not know, so processes of different versions share it without loss.
- R15. A process that cannot take the lock within a short bound skips the write and draws the merge it read without the lock, so a held lock never stalls a frame.
- R16. The lock is held by the operating system and ends with the process that holds it, so a crashed process never blocks the others.
- R17. The model cache and the raster disk cache stay outside the lock with last writer wins, and the asset store keeps its own lock.
- R26. Rate health is updated in the same hold of the lock as the pool, from the merged readings, never from a session's own readings alone or without the lock.
- R27. 4.0's files have names 3.x does not write; the 3.x pool and rate-health files are read once, as a seed, when 4.0's do not exist yet.

**StatusLine and install**

- R18. 4.0 has no statusLine command on any platform: no `tick` mode, no Git Bash wrapper reaper and no MSYS count.
- R19. The bar needs mods: in print mode, on a host without mods, or where an organization's hook refuses the child, there is no bar and nothing fails.
- R20. Install writes no statusLine, removes the statusLine and the 11 command hooks that 3.x wrote while leaving other packages' hooks, and installs the bar only as a plugin.
- R24. For one release, the 3.x statusLine forwarder draws one line asking to run `claude-game-bar install` instead of a bar.
- R25. There is no standalone updater; the bar updates through Claude Code's plugin updates.
- R28. Install changes the 3.x wiring only once the plugin is installed and Claude Code meets the mod's lowest version; otherwise it leaves that wiring and prints one line saying why.
- R29. For one release, the 3.x hook commands stay as forwarders that do nothing and exit 0, so a settings file not yet rewired never blocks a tool.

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

<!-- ce-section: work-relationships -->
### How This Work Fits Together

This plan covers area B: the per-session process and the shared rate-limit file. The breakdown below is the current understanding, not a committed roadmap.

- Area A, Luau layout scripts and the raster service (#174, #175, #177): depends on this plan and lands with it or after it.
- The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`): this plan supersedes its Key Decision "The resident daemon stays", R6, R7, R9, R42 (the `tick`), the part of R44 that sends hook events over IPC, R8 (hooks that run the binary), R13 (the daemon survival check) and its place in R3's release gate, where R21 takes it, the `tick` target of R28's forwarder (now R24), R29 (the background updater), and KTD5 and KTD23 (the detached daemon start and the stream). Its units U11, U12, U13 and U24 need replanning.
- Merged and open work: the shared daemon (#166) and the stream (#170) are removed; the mod bridge (#171) becomes the session process; the TypeScript shim (#172) stays; the 5-row DOOM in TOML (#169) is replaced by area A.
- Still to decide: how much of the placements table (#168) area A keeps.

### Dependencies / Assumptions

- Claude Code ends a mod child's whole process tree 3-5 s after it closes the child's stdin; a reload, an update or an unload of the mod ends the child (`$.process.open`).
- `/clear` and `/resume` neither reload the mod nor end its child: the session goes on under a new id with no new `session.start`, and `session.end` reports the reason, so the mod restarts the child itself.
- `$.session.usage` gives context, rate limits and cost, as the mod prototype of 16.12.2026 showed.
- The operating-system file lock the install already uses (`crates/gamebar/src/install/lock.rs`) is available on every shipped platform. It is mandatory on Windows and advisory on Unix, which is enough because only bar processes touch these files.
- Only the 3.x JavaScript installer writes `settings.json` today; the Rust installer (`crates/gamebar/src/install/record.rs:238-248`) has no caller yet, so R20 is a requirement on the 4.0 installer.

### Outstanding Questions

**Deferred to Planning**

- Do the mod's `classic.<Event>` hooks fire for all 11 events of R8, tool calls inside subagents included? A mod prototype decides what R9 leaves out.
- What R11 rebuilds from `$.session` (for example tasks and subagents from the messages), and what stays empty until new events arrive.
- The lock bound of R15, and the layout: one file for pool and health, or two files under one lock.
- What happens to the account fallback file of rate health, and whether `GAMEBAR_RATELIMITS` survives.
- How per-session files are named so that the old and new process of one session, which overlap for up to 3-5 s on a reload, never delete each other's.
- How often each process runs git and samples the system.
- How a frame and an event share the child's pipes, and what the mod draws when the child dies on its own.

### Sources / Research

- Ideation: `docs/ideation/2026-12-17-per-session-scripted-bar-ideation.html` (ideas 1 and 5)
- Issues: #173, #176, #166, #169, #170, #171, #172
- Daemon: `crates/gamebar/src/daemon/mod.rs:1-28`, `crates/gamebar/src/daemon/render.rs:1-29`, `crates/gamebar/src/daemon/sessions.rs:1-34`
- Reaper and MSYS count: `crates/gamebar/src/reap/mod.rs:1-15`
- Rate-limit pool and rate health: `crates/gamebar-core/src/metrics/ratelimits.rs:153-221`, `:460-511`; account key `crates/gamebar-core/src/metrics/account.rs:1-12`
- Atomic write and locks: `crates/gamebar/src/assets/lock.rs:1-39`, `crates/gamebar/src/install/lock.rs:1-41`
- Hook events of 3.x: `src/install/settings.js:26-30`
- Git today comes from the hook journal: `crates/gamebar-core/src/metrics/session.rs:4-5`
