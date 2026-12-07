---
title: claude-game-bar 4.0 Rust Rewrite - Plan
type: refactor
date: 2026-12-07
topic: rust-rewrite
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# claude-game-bar 4.0 Rust Rewrite - Plan

## Goal Capsule

- **Objective:** On Windows Terminal and Linux, the game bar draws exactly what 3.x draws, starts none of its own Node.js or bash processes at run time, installs without Node.js, and no longer goes offline after a quiet spell. Git Bash failures inside Claude Code's own statusLine wrapper stay outside its control; the reaper keeps mitigating them. A continuously animated HUD pane becomes possible where a terminal split works.
- **Means:** one rewrite of the whole project in Rust, released as 4.0, planned as one plan and delivered as many small branches.
- **Product authority:** the owner's decisions recorded in Key Decisions. The second contributor reviews the drop ledger (R33) before cutover.
- **Open blockers:** none for planning. The measurement gate (R11-R13) can send one decision back to the owner (R12).

---

## Product Contract

### Summary

4.0 replaces the Node.js render daemon, the bash statusLine client, the Node hooks and the npm-driven asset installer with one Rust binary that runs in tick, hook and daemon modes. The release ships when the Rust bar matches 3.x byte for byte in statusline mode and installs without Node. The split-pane HUD and automatic updates join 4.0 if they are ready in time, otherwise a 4.x release.

### Problem Frame

Most of 3.x's process machinery exists because Node starts too slowly for a 1 s statusLine tick: a bash client sourced into Claude Code's shell, a render daemon kept alive by hooks, a frame-file protocol with slots, deadlines and grey copies, and an idle exit that leaves the bar offline after a quiet spell (#85). Every hook event starts Node, including PreToolUse on every tool call (#27).

On Windows, Claude Code runs the statusLine through Git Bash. Wrappers accumulate, and fork errors (`add_item errno 1`) have frozen every bar at once for hours (23.11.2026). A reaper of stale Git Bash wrappers keeps this in check, but the stack stays fragile.

The stack also limits reach. Another statusline author passed on the project because it needs Node.js, Git Bash and a background daemon. Nothing outside the statusLine exists to draw on, so the smooth "Warcraft 3 bar" animation the owner wants is impossible: a statusLine frame appears only when Claude Code reruns the command, once a second.

### Key Decisions

- **Rust, not C++.** Rust wins on one build for all targets, dependencies, memory safety in host code that parses untrusted input, and test tooling for the corpus; C++ wins only on direct Luau embedding and an ImGui overlay, neither central to 4.0. (session-settled: user-approved — chosen over C++: the comparison in the ideation was shown and the owner kept Rust)
- **One unified rewrite.** One analysis and one plan cover everything; delivery is many small branches. Governs R34, R35. (session-settled: user-directed — chosen over an incremental strangler: the owner wants one plan, not a sequence of separately decided steps)
- **Targets are Windows Terminal and Linux terminals only.** Binaries for win-x64, linux-x64 and linux-arm64 (the owner's Raspberry Pi 5). Governs R1, R26, R33. (session-settled: user-approved — chosen over keeping macOS: the bar runs on the owner's Windows box and the Pi, and a third platform adds a build target and CI job nobody uses)
- **The resident daemon stays.** Several sessions run at once and share the rate-limit pool, git and system metrics, which are measured once. Governs R6, R7, R9. (session-settled: user-directed — chosen over a daemon-less single-process render: shared metrics must not be measured per session)
- **No bash and no pwsh in the tick.** The statusLine command is the bare binary path plus a mode. Governs R4, R5. (session-settled: user-directed — chosen over a bash client and over routing through pwsh: pwsh adds a second runtime start on top of the shell Claude Code already picks)
- **refreshInterval stays at 1 s.** Smoothness comes from a surface outside the statusLine, never from a faster tick. Governs R5. (session-settled: user-directed — chosen over lowering the interval: refused repeatedly)
- **Display mode is a setting, default `statusline`.** `split` opens the HUD only where a split really works. Governs R19-R21. (session-settled: user-directed — chosen over an always-on or never-on pane: the simple bar stays the first experience)
- **Release gate is parity plus the Node-free installer.** The HUD pane and automatic updates ride along when ready and never hold the release. Governs R3, R24, R29. (session-settled: user-approved — chosen over making the HUD mandatory for 4.0 and over parity-only: the MSYS fix should not wait on the uncertain part)
- **Animation as data first, Luau later.** If the existing scripts (two skin scripts and the Minecraft conversation library) convert to data, 4.0 ships with no script VM and Luau arrives in 4.x behind the script interface. Governs R17, R18. (session-settled: user-approved — chosen over Luau in 4.0: keeps the language choice off the 4.0 critical path; Luau remains the leading candidate)
- **Pre-3.x compatibility is dropped with no migration and no detection.** Governs R32. (session-settled: user-directed — chosen over a one-time migration by `install` and over warnings in `doctor`/`install` or the bar: 4.0 is a major release and carries none of it)
- **Install fully without Node, next to npm.** Governs R25, R26. (session-settled: user-directed — chosen over npm only and over npm plus bare release binaries: answers the outside objection that the bar needs Node)
- **Standalone installs update automatically in the background.** Governs R29-R31. (session-settled: user-directed — chosen over an `update` command with a notice in the bar and over a command with no version check)
- **If the measurement shows the native tick adds to the MSYS flood, keep the native tick.** The reaper carries the load; only fork errors that persist with the reaper go back to the owner. Governs R12. (session-settled: user-approved — chosen over a bash-builtins client on Windows and over stopping the rewrite)
- **The first HUD shows only the session in its own tab.** Party frames for every session come later. Governs R22, R23. (session-settled: user-approved — chosen over party frames and over a free-floating observer of all sessions)
- **On Windows, 4.0 promises only what it changes.** The bar's own processes, the idle exit and hook supervision go; the Git Bash wrapper Claude Code starts per tick stays, so a freeze-free workday is not a 4.0 claim. Governs R12. (session-settled: user-approved — chosen over promising a freeze-free Windows workday: the rewrite does not touch the wrapper behind the 23.11.2026 freeze)
- **Only the owner can release a binary that installs itself.** Governs R30. (session-settled: user-approved — chosen over signing whatever a pushed tag triggers: automatic updates turn every signed release into code running on every standalone install)
- **The display-mode setting ships with the HUD.** A 4.0 without the HUD has no display-mode setting rather than a `split` value that does nothing. Governs R19. (session-settled: user-approved — chosen over shipping `split` as a no-op until the HUD lands)
- **The HUD reads state from the daemon.** The ideation's published per-session state stream, meant for surfaces without a daemon, is dropped because the daemon stays. Governs R22, R33.

### Requirements

**Parity and release gate**

- R1. In statusline mode, 4.0 renders every 3.x game and skin byte-identically to 3.x for every conformance-corpus case on win-x64, linux-x64 and linux-arm64; each intentional divergence carries a recorded reason.
- R2. The conformance corpus is harvested from 3.x before any port: each case holds session JSON, forwarded env, journal, `now`, skin and width, everything the 3.x render reads from outside, and script state before and after the tick; real-session fixtures are sanitised before they enter the repo.
- R3. 4.0 is released when R1, R4, R12, R13, R14 and R25 hold; the HUD pane (R24) and automatic updates (R29) do not hold the release.
- R4. No run-time path in 4.0 starts node, npm, bash or pwsh: not the tick, not a hook, not the daemon, not asset fetching, except the one-release 3.x forwarders (R28).

**Tick, daemon and hooks**

- R5. The statusLine command `install` writes is the absolute binary path plus a mode, with no spaces and no quotes, so it runs unchanged under Git Bash, PowerShell and `/bin/sh`; `install` never lowers `refreshInterval`. When the path contains a space, `install` writes its 8.3 short form, and where no short form exists it keeps the previous wiring as R27 does.
- R6. One resident daemon per install serves all sessions and measures shared metrics once; when no daemon answers, the tick renders its own frame, starts a detached daemon and still finishes within its deadline. There is no idle exit and no supervision from hooks. The daemon's endpoint, the journals and the runtime state are reachable only by the operating-system user running the install, and the tick and the HUD check that the daemon runs as that user before sending a payload or using its answer.
- R7. Tick and daemon exchange versions on connect; a daemon of another version answers once and exits so the matching one starts, and the daemon runs from a version-named copy outside the install location so an install can be replaced while it runs. That copy is written and started only inside a runtime directory that passes 3.x's private-directory check (a real directory owned by the user, mode 0700, not a link), and the tick checks its hash against its own binary before starting it.
- R8. Hooks run the binary directly, without a shell, for the same 11 events 3.x registers; each appends one journal line and exits 0 even on internal failure.
- R9. On Windows the reaper of stale Git Bash statusLine wrappers keeps running, now inside the daemon, and `GAMEBAR_MSYS_REAP=0` still disables it.
- R10. Every job the 3.x hook does (telling two installs apart, sweeping dead session files, SessionEnd cleanup, git and MSYS snapshots) has a 4.0 owner or a drop-ledger entry (R33).

**Measurement gate and shadow run**

- R11. Before the tick is built, a measurement under Git Bash on Windows, and on the Pi, compares the 3.x client with a native tick against a resident daemon: p95 tick wall time, live MSYS process count and fork errors, over a soak of several hours with at least three concurrent sessions, with thresholds written down before measuring.
- R12. The gate passes with zero fork errors and zero frozen bars during the soak with the reaper on; the process count is recorded but does not decide. The result is read as a no-regression check against the 3.x arm of the same soak, not as proof that Claude Code's Git Bash flood is gone. Fork errors that persist with the reaper go back to the owner instead of switching the tick to bash.
- R13. The same measurement verifies that a daemon started detached by the tick survives Claude Code ending the tick's process tree without holding the tick's output open, and that Windows endpoint protection on a managed Windows 11 Enterprise machine allows the binary to copy itself into the runtime directory, start detached and replace itself, including swapping the launcher copy (R26) while ticks and hooks execute it. Behaviour the platform blocks is designed around, never bypassed.
- R14. Before cutover, a 3.x capture mode, off by default and switched on only on the owner's Windows box and the Pi, records for every rendered frame the payload, `now` and the live reads R2 lists; the Rust renderer replays those records from a read-only snapshot in its own `GAMEBAR_RUNTIME_DIR` that never touches the live runtime directory (#124); cutover needs zero unexplained byte differences.

**Games, skins and scripts**

- R15. Games stay data: `game.toml` and the skin TOML keep their format apart from the dropped pre-3.x content (R32), and assets stay separate packages pinned by version and sha512 integrity.
- R16. The binary fetches a pinned asset package from the npm registry over HTTPS and verifies its sha512 itself.
- R17. All three JavaScript programs the 3.x script pass runs (`mugshot.js`, `hotbar-highlight.js` and the Minecraft conversation library `conversations/minecraft.js`) are first expressed as data with hash and state primitives that keep their output bit-exact; if all three convert, 4.0 ships no script VM, and if any does not, Luau enters 4.0 behind the script interface (R18).
- R18. Any skin scripting sits behind one narrow interface (input in, parameters and state out) with a per-call time budget, so the engine can be swapped without touching games.

**Display mode and HUD pane**

- R19. A display-mode setting with the values `statusline` (default) and `split` exists, with a CLI command next to `skin`; it ships together with the HUD pane (R24).
- R20. In `statusline` mode nothing ever splits the terminal.
- R21. In `split` mode the SessionStart hook opens a HUD pane only where a split works (tmux first, then Windows Terminal, otherwise none) and returns focus to Claude Code.
- R22. The HUD pane animates continuously between the 1 Hz samples, draws only the session in its own tab or tmux window with that session's skin, and reads its state from the daemon.
- R23. While a HUD draws a session, that session's statusLine shows its game's one-row skin (DOOM: `doom-line`), or the built-in one-row default game when its game has none, and every other session keeps its full skin; when the HUD stops reporting for any reason, the next tick draws the full skin again.
- R24. The HUD ships in 4.0 only if a throwaway pane prototype first passes a pre-written threshold on Windows Terminal and tmux (split at SessionStart, focus returned, a tab switch during start-up, `closeOnExit`, a pane closed by hand); otherwise it ships in 4.x.

**Installation and updates**

- R25. On Windows (PowerShell) and Linux (sh), an install script with no Node dependency downloads the platform binary from the GitHub release, verifies it (R30) and runs `claude-game-bar install`.
- R26. `npm i -g claude-game-bar` keeps working and delivers the platform binary for win-x64, linux-x64 or linux-arm64, after which nothing runs Node. `install` wires the tick and hooks to a launcher copy of the binary outside the npm package, refreshed only by atomic swap (R29), so an npm upgrade never replaces a file a tick or hook is running.
- R27. `install` runs the binary once before rewiring settings; if that run fails it keeps the previous wiring, prints one actionable line, and in every case keeps the `.bak` copy of the settings file.
- R28. For one release, the 3.x client and hook paths stay as forwarders to the binary, so a 3.x settings file keeps working until `install` rewires it; moving an npm install to 4.0 takes an explicit `@latest`. A binary reached through a forwarder rewires the settings once through R27's path, so no settings file still names a forwarder when the next major deletes them.
- R29. A standalone install updates itself in the background: the daemon checks for a release, downloads and verifies it, swaps it in atomically and rolls back if the new binary fails a self-check; the tick and hook targets are never missing during the swap, because a missing hook binary blocks every Claude Code tool.
- R30. Release binaries are signed only in a protected release environment that needs the owner's approval for each run and accepts only protected `v*` tags; the install script and the updater accept only that detached signature, which is separate from Authenticode.
- R31. Automatic updates can be turned off with a setting; npm installs and repository checkouts never update themselves.

**Dropped compatibility**

- R32. 4.0 neither reads nor detects nor mentions pre-3.x compatibility: `DOOMBAR_*` names, `MUGSHOT_STATE` and `mugshot_` files, the `claude-doom-statusbar` takeover and `--keep-old`, the doombar shim, 2.x skin names and `[legacy]` aliases, `--preset`, and the `theme` command alias.
- R33. A drop ledger lists everything 3.x does that 4.0 does not carry, each with its reason, and the second contributor reviews it before cutover.

**Delivery**

- R34. The rewrite lands as small pull requests on the protected master branch: Rust grows next to Node, 3.x keeps receiving patch releases until cutover, and the 4.0 release removes the Node code together with the tests of the plumbing it deletes.
- R35. Three branches that change no behaviour open the work, before any port branch: the corpus (R2), the measurement (R11-R13) and the drop ledger (R33); the pane prototype (R24) runs alongside the port and only has to pass before the first HUD branch.

```mermaid
flowchart TB
  SL[statusLine tick, 1 Hz] -->|payload| D[resident daemon]
  HK[hooks, exec form] -->|journal line| J[(per-session journal)]
  J --> D
  D -->|frame| SL
  D -->|state| HUD[HUD pane, continuous]
  D -->|Windows only| R[reaper]
  D -->|standalone only| U[updater]
```

The daemon is the one source of truth: the statusLine and the HUD are both renderers over its state, and hooks only append to the journal it folds.

### Key Flows

- F1. A statusLine tick
  - **Trigger:** Claude Code reruns the statusLine command.
  - **Steps:** the tick hands the payload to the daemon and prints the frame it returns; if no daemon answers, the tick renders the frame itself, prints it and starts a daemon; if the daemon is another version, it answers once and exits and the next tick starts the matching one.
  - **Covered by:** R5, R6, R7
- F2. A session starts in `split` mode
  - **Trigger:** the SessionStart hook in a terminal with tmux or Windows Terminal.
  - **Steps:** the hook appends its journal line, probes the terminal, splits a pane and returns focus; the HUD reports for its session and that session's tick switches to the line skin.
  - **Outcome:** without a split path, or when the HUD goes silent, the session keeps or regains its full statusLine skin.
  - **Covered by:** R21, R22, R23
- F3. A background update of a standalone install
  - **Trigger:** the daemon finds a newer signed release.
  - **Steps:** download, verify the signature, swap the binary atomically, self-check, roll back on failure; the next tick's version handshake restarts the daemon on the new version.
  - **Covered by:** R7, R29, R30, R31
- F4. A 3.x user moves to 4.0
  - **Trigger:** `npm i -g claude-game-bar@latest`, or the install script.
  - **Steps:** the forwarders keep the old wiring drawing; `install` test-runs the binary, then rewires the statusLine and hooks to it.
  - **Covered by:** R26, R27, R28

### Acceptance Examples

- AE1. **Covers R6.** Given no daemon is running, when a tick arrives, then the bar shows a full frame on that tick and a daemon is serving the next one.
- AE2. **Covers R7.** Given a 4.0.0 daemon is running and the install is now 4.0.1, when the next tick connects, then that tick still gets a frame and the following tick is served by a 4.0.1 daemon.
- AE3. **Covers R23.** Given a HUD pane draws session A and session B runs in another tab, then A's statusLine shows the line skin and B's shows its full skin; when A's pane is closed by hand, A's next tick shows the full skin.
- AE4. **Covers R20, R21.** Given `split` mode in GNOME Terminal without tmux, when a session starts, then no pane opens and the full statusLine skin draws; given `statusline` mode inside tmux, no pane opens either.
- AE5. **Covers R27.** Given the binary cannot run on this machine, when the user runs `install`, then the settings file is unchanged and one line says what failed.
- AE6. **Covers R29.** Given an update whose new binary fails its self-check, then the previous binary is back in place, and tools in every running Claude Code session keep working throughout.
- AE7. **Covers R32.** Given `DOOMBAR_SKIN=doom-full` in the user's settings and no `GAMEBAR_SKIN`, then 4.0 draws the default skin and says nothing about the old name.
- AE8. **Covers R12.** Given the soak shows more live MSYS processes than 3.x but zero fork errors and zero frozen bars, then the gate passes; given fork errors with the reaper on, the owner decides before the tick work continues.

### Success Criteria

- #85 (bar offline after inactivity) and #27 (a Node start per tool call) can no longer occur and are closed by the release.
- A Windows workday with several sessions shows no frozen bar caused by the bar's own processes, and the shadow run (R14) shows no unexplained difference.
- `ce-plan` can sequence the branches from R35 onward without inventing behaviour.

### Scope Boundaries

**Deferred for later**

- Party frames for every running session, and a HUD that follows or pins sessions other than its own.
- A native always-on-top overlay window (Windows only) and Sixel graphics in the pane.
- Luau, unless R17's data conversion fails.
- Package-manager channels (winget, cargo, apt) and Authenticode signing of the Windows binary, unless endpoint protection (R13) makes signing necessary.
- A `doctor` command for wiring, workspace trust and per-tick cost.
- Skin preview with hot reload (next to #49) and an event-driven game layer with handler scripts.

**Outside this work**

- macOS in any form, including the macOS run of `oneshot-cost.yml`.
- Any migration, warning or detection for pre-3.x names (R32).
- Lowering `refreshInterval` or animating inside the statusLine faster than its 1 Hz rerun.

### Dependencies / Assumptions

- Claude Code runs the statusLine through Git Bash on Windows when Git Bash is installed, otherwise through PowerShell, and has no exec form for it; hooks have an exec form with no shell (code.claude.com/docs/en/statusline, hooks docs, rechecked 07.12.2026).
- A missing or broken PreToolUse hook target blocks every tool in Claude Code; this is why R29 forbids a gap during the swap.
- Windows Terminal can split a pane and move focus back from its CLI but has no pane id; tmux targets exact panes.
- Assumptions R13 verifies: detached daemon survival on Windows, and endpoint protection tolerating self-copy, detached start and self-replacement.

### Outstanding Questions

**Deferred to Planning**

- The numeric thresholds for R11 and R24, written before each measurement.
- The signing and verification mechanism for R30, and where the install script is hosted.
- How per-platform npm packages are published next to the existing OIDC flows, and how version-named daemon copies are cleaned up.
- The animation-as-data shape for R17, the HUD frame rate, and the Luau embedding route if R17 fails.
- Whether the emoji-font installer and LLMLingua forwarding survive; each lands in R33's ledger either way.
- Which 3.x `GAMEBAR_*` settings survive: those tied to deleted plumbing (frame window, payload wait, daemon idle, npm path) go to the ledger.

### Sources / Research

- `docs/ideation/2026-12-07-rust-rewrite-ideation.html`: ranked ideas 1-7, the Rust vs C++ comparison and the rejection summary this plan builds on.
- `src/install/settings.js`: the 11 hook events in exec form and the `.bak` copy; `src/hook.js`: the per-event hook jobs; `src/daemon.js`: the 10-minute idle exit behind #85.
- `src/platform/env.js` and `src/games/doom/game.toml`: the `DOOMBAR_*` fallback and the 2.x `[legacy]` aliases R32 removes (#45).
- `src/platform/assets.js`: today's detached Node plus `npm install --ignore-scripts` asset path that R16 replaces.
- `test/snapshots/`: 43 ANSI snapshots plus `index.json`, the seed of the corpus (R2).
- `CONTRIBUTING.md`: the skin script interface "is internal and may change between releases", which frees R17 and R18.
- Issues #27, #45, #85 (open) and #124 (closed: a scratch render corrupted the shared rate-limit pool).
