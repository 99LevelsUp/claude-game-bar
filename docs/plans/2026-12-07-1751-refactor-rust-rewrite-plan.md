---
title: claude-game-bar 4.0 Rust Rewrite - Plan
type: refactor
date: 2026-12-07
topic: rust-rewrite
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
deepened: 2026-12-07
---

# claude-game-bar 4.0 Rust Rewrite - Plan

## Goal Capsule

- **Objective:** On Windows Terminal and Linux, the game bar draws exactly what 3.x draws, starts none of its own Node.js or bash processes at run time, installs without Node.js, and no longer goes offline after a quiet spell. Git Bash failures inside Claude Code's own statusLine wrapper stay outside its control; the reaper keeps mitigating them. A continuously animated HUD pane becomes possible where a terminal split works.
- **Means:** one rewrite of the whole project in Rust, released as 4.0, planned as one plan and delivered as many small branches (KTD1).
- **Product authority:** the owner's decisions recorded in Key Decisions win over everything else; the KTDs win on mechanism within them; units override neither. The second contributor reviews the drop ledger (R33) before cutover.
- **Execution profile:** fourteen pull requests on the protected master branch, grouped in Implementation Units; 3.x keeps shipping patch releases from master until the cutover PR (R34).
- **Stop conditions:** stop and return to the owner when the measurement gate fails as R12 describes, when any of the three scripts cannot become data (R17 then pulls Luau into 4.0), when endpoint protection blocks a behaviour R13 checks, or when the shadow run (R14) shows a difference nobody can explain.
- **Who finishes:** an implementing agent builds and reviews each PR; the owner performs the one-time release setup listed in Open Questions and approves each signed release (R30).
- **Open blockers:** none for planning.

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
- **As few programming languages as possible: Rust, plus Luau for skin scripts only if data cannot express them.** Tooling, tests, measurement, release helpers and CI logic are Rust (an `xtask` crate for helpers); CI workflow files hold one-line commands only. Two permanent exceptions: the bootstrap installers, PowerShell on Windows and POSIX sh on Linux, because a fresh machine has nothing else and a browser-downloaded unsigned exe carries the Mark of the Web that Smart App Control blocks; and the npm root package's command shim in JavaScript, because npm exposes a command only from the directly installed package while the binary sits in a platform package. JavaScript that must run inside 3.x (the recorder, harvest, sanitiser, width export and the one-release forwarders) leaves with 3.x. Data formats (TOML, JSON, YAML, Markdown) do not count. Governs R25, R26, R34. (session-settled: user-directed — the owner set the language rule on 07.12.2026; both exceptions user-approved on 07.12.2026 over dropping the installer scripts and over dropping the npm channel or its command)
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
- R7. Tick and daemon exchange versions on connect; a daemon that is not the install's current version answers once and exits so the current one starts, and every binary runs from a version-named folder that no install or update ever overwrites. Those folders are created owner-only (an owner-only access list on Windows, mode 0700 on Linux), and their owner and the absence of write access for others are checked before any version switch or daemon start; a failed check stops the switch or the start, never a frame or a hook.
- R8. Hooks run the binary directly, without a shell, for the same 11 events 3.x registers; each appends one journal line, runs only the session jobs R10 assigns to the hook, and exits 0 even on internal failure.
- R9. On Windows the reaper of stale Git Bash statusLine wrappers keeps running, now inside the daemon, and `GAMEBAR_MSYS_REAP=0` still disables it.
- R10. Every job the 3.x hook does (telling two installs apart, sweeping dead session files, SessionEnd cleanup, git and MSYS snapshots) has a 4.0 owner or a drop-ledger entry (R33).

**Measurement gate and shadow run**

- R11. Before the tick is built, a measurement under Git Bash on Windows, and on the Pi, compares the 3.x client with a native tick against a resident daemon: p95 tick wall time, live MSYS process count and fork errors, over a soak of several hours with at least three concurrent sessions, with thresholds written down before measuring.
- R12. The gate passes with zero fork errors and zero frozen bars during the soak with the reaper on; the process count is recorded but does not decide. The result is read as a no-regression check against the 3.x arm of the same soak, not as proof that Claude Code's Git Bash flood is gone. Fork errors that persist with the reaper go back to the owner instead of switching the tick to bash.
- R13. The same measurement verifies that a daemon started detached by the tick survives Claude Code ending the tick's process tree without holding the tick's output open, and that Windows endpoint protection on a managed Windows 11 Enterprise machine allows the binary to run from a version-named folder under the user directory, start detached, and have the settings switched to a newer folder while ticks and hooks keep running (R26). Behaviour the platform blocks is designed around, never bypassed.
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
- R26. `npm i -g claude-game-bar` keeps working and delivers the platform binary for win-x64, linux-x64 or linux-arm64, after which nothing Claude Code runs (statusLine, hooks, daemon) starts Node; only the npm command shim does, when a user types `claude-game-bar` from an npm install. `install` wires the tick and hooks to a version-named folder outside the npm package, and a newer version reaches the settings only by one atomic switch to a new folder (R29), so an npm upgrade never replaces a file a tick or hook is running.
- R27. `install` runs the binary once before rewiring settings; if that run fails it keeps the previous wiring, prints one actionable line, and in every case keeps the `.bak` copy of the settings file.
- R28. For one release, the 3.x client and hook paths stay as forwarders to the binary, so a 3.x settings file keeps working until `install` rewires it; moving an npm install to 4.0 takes an explicit `@latest`. A binary reached through a forwarder rewires the settings once through R27's path, so no settings file still names a forwarder when the next major deletes them.
- R29. A standalone install updates itself in the background: the daemon checks for a release, downloads and verifies it into a new version-named folder, self-checks it, and only then switches the settings to it in one atomic write; a failed check never switches, and the tick and hook targets are never missing, because a missing hook binary blocks every Claude Code tool.
- R30. Release binaries and install scripts come only from a release job in a protected environment that needs the owner's approval for each run and runs only for tags the owner created; a fresh install trusts the release that job published, and the updater and npm promotion accept only that job's detached signature, which is separate from Authenticode.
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
  - **Steps:** download into a new version-named folder, verify the signature, self-check, then switch the settings to it atomically; a failed step leaves the settings on the current folder; the next tick's version handshake restarts the daemon on the new version.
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
- AE6. **Covers R29.** Given an update whose new binary fails its self-check, then the settings still name the previous version's folder, and tools in every running Claude Code session keep working throughout.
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
- A missing or broken PreToolUse hook target blocks every tool in Claude Code; this is why R26 and R29 never replace a running binary.
- Windows Terminal can split a pane and move focus back from its CLI but has no pane id; tmux targets exact panes.
- Assumptions R13 verifies: detached daemon survival on Windows, and endpoint protection tolerating self-copy, detached start and self-replacement.

### Sources / Research

- `docs/ideation/2026-12-07-rust-rewrite-ideation.html`: ranked ideas 1-7, the Rust vs C++ comparison and the rejection summary this plan builds on.
- `src/install/settings.js`: the 11 hook events in exec form and the `.bak` copy; `src/hook.js`: the per-event hook jobs; `src/daemon.js`: the 10-minute idle exit behind #85.
- `src/platform/env.js` and `src/games/doom/game.toml`: the `DOOMBAR_*` fallback and the 2.x `[legacy]` aliases R32 removes (#45).
- `src/platform/assets.js`: today's detached Node plus `npm install --ignore-scripts` asset path that R16 replaces.
- `test/snapshots/`: 43 ANSI snapshots plus `index.json`, the seed of the corpus (R2).
- `CONTRIBUTING.md`: the skin script interface "is internal and may change between releases", which frees R17 and R18.
- Issues #27, #45, #85 (open) and #124 (closed: a scratch render corrupted the shared rate-limit pool).

---

## Planning Contract

Product Contract preservation: restructured, no scope change. R7, R8, R13, R26, R29, F3 and AE6 now describe the version-named folders and the settings switch (KTD3) instead of a launcher copy swapped in place, with the same intent; R7's "a daemon of another version" became "a daemon that is not the install's current version" (KTD2), and its hash check against the install record became an owner-only folder check, because a record stored beside the binaries cannot detect tampering; R30 now says a fresh install trusts the owner-gated release itself, because stock Windows and Debian cannot verify a minisign signature before the binary exists, which keeps the owner's "only the owner can release" decision intact; the answered Outstanding Questions were removed and are owned by the KTDs below.

### Key Technical Decisions

- KTD1. **One Cargo workspace at the repository root with two crates.** `crates/gamebar-core` is pure: given a snapshot of every external read it returns the frame bytes and the state writes, with no I/O of its own. `crates/gamebar` is the one binary with the `tick`, `hook`, `daemon`, `hud` and CLI modes and owns all I/O. A pure core is what lets the corpus (R2) and the shadow run (R14) replay 3.x inputs exactly. Node code stays in `src/` until the cutover PR.
- KTD2. **Each install has its own directory and record; the wired settings are the ground truth.** An install lives in `<user dir>/installs/<install-id>/`, holding `install.json` and the `bin/` version folders. The install root is the installer's target (standalone), the package root (npm, as 3.x) or the repository root (checkout); the install id is its hash as 10 lowercase hex characters, the shape of 3.x's `rootHash`, so an update keeps one id and a binary derives the id from its own folder path without a lookup. The record holds the channel, the current version, the settings file(s) `install` wrote and the exact commands it wrote there; it is a cache the daemon reconciles at start against the command the settings actually name. A switch marks the record pending, writes the settings, then marks the record current, and one lock file in the install directory serialises every writer (`install`, the updater, npm promotion), following 3.x's `claimRestart` claim pattern. Only the current version serves: a non-current daemon retires; a non-current tick hands its payload to the current daemon, starting the current version's daemon named in the record when none answers, and renders read-only only when that fails; a non-current hook still appends (R7). Sessions that keep their startup commands after a switch therefore never leave the machine without a daemon or, on Windows, without the reaper. The endpoint is named `gamebar-` and 16 hex digits, a shape no 3.x name takes (a 3.x pipe has a 10-digit hash, a 3.x socket starts with `gamebar_daemon_`), so a 4.0 tick never reaches a 3.x Node daemon. One record per user directory was rejected because a checkout, an npm install and a standalone install on one machine would overwrite each other's record and could delete each other's hook target.
- KTD3. **Versions live in folders that are never overwritten; a version change is one settings write.** A version folder is named `<version>-<short hash of the binary>`, so a rebuilt checkout gets a new folder instead of colliding with the old one; the statusLine and hooks name that path. Folders are created owner-only and checked before use (R7). Moving to a new version follows KTD2's write order and writes the settings only when they still hold the commands the record says this install wrote; otherwise the switch stands down silently because another install owns the wiring. Every tick and hook run refreshes a last-used stamp in its own version folder; a folder is deleted only when it is neither current nor previous and its stamp is older than 30 days, so a long-lived session whose hooks still name an old folder keeps it, and garbage collection never looks outside its own install directory. Windows offers no gap-free way to replace an exe that starts every second, which is why the running binary is never replaced (R26, R29).
- KTD4. **Owner-only local IPC.** Windows: a named pipe created with first-instance, reject-remote and an owner-only access list built from individual rights; the tick opens it with identification-level impersonation and checks that the server process runs as its own user. Linux: a Unix socket in the private runtime directory, probed with a connect before a stale file is removed, with a peer-credential uid check on both ends. The pipe name derives from the install id plus the runtime directory, so a redirected test or replay never reaches the live daemon (R6).
- KTD5. **Detached start without inherited handles.** On Windows the daemon starts through the native process API with handle inheritance off, a detached new process group and breakaway from the parent's job (retried without breakaway when the job forbids it); on Linux through `setsid` with stdin, stdout and stderr set to null. An inherited stdout would keep Claude Code waiting for the tick forever. Starts are throttled by a claim file as 3.x's `claimRestart` does, and the daemon lowers itself to below-normal priority as 3.x does (R6, R13).
- KTD6. **The tick renders on its own in two cases.** With no daemon it renders with full state writes and starts one (for a non-current tick, the current version's daemon, per KTD2); with a daemon that accepted but missed the deadline it renders read-only and starts nothing, so it never races the daemon's writes. Both render the scripts-as-data output, which differs from 3.x's one-shot render (idle face, no conversation library): that difference is recorded as an intentional divergence in the corpus (R1, R6).
- KTD7. **State files keep their 3.x names and JSON shapes.** The checkpoint, rate-limit pool, rate-health, savings, advisor cache, CPU sample, `models.json`, face cache, warning store and asset usage file stay as 3.x writes them, so a corpus case compares state after the tick byte for byte. The files 4.0 adds are the install record and its lock (KTD2), the version folders' last-used stamps (KTD3), the start claim file (KTD5), the drawn marker in 3.x's payload form (KTD17) and the HUD heartbeat (U20); none of them is part of a 3.x render, so the corpus does not cover them and their units' black-box tests do. Binary serialisation buys nothing here and would make every state comparison a translation.
- KTD8. **The corpus is harvested by instrumenting 3.x, not derived from the snapshots.** A recorder in 3.x wraps `renderSessionWith` and logs the env keys the render actually reads (the forwarded set plus the `GAMEBAR_*` names `envGet` resolves, never the whole environment), `now` with its `tick`, the UTC offset in effect at `now`, the platform, the payload, every external read and every state file before and after. Reads of files outside the bar's own runtime and user directories (the transcript tail, `.claude.json`) are recorded as the values the render derives from them, never as raw bytes. The same recorder is the capture mode R14 needs, and every case, harvested or captured, passes one fail-closed sanitiser before it enters `corpus/` (U2). The core uses the recorded offset and platform instead of the host's, so a case harvested on a CET Windows box matches on UTC Linux runners. Harvest from `v3.1.0` or later. The 43 snapshot files stay as a draw-layer check: five of them were drawn at tick 0 and do not match production bytes.
- KTD9. **Byte parity comes from porting 3.x's own primitives, not from Rust equivalents.** Port the custom width table (`vlen`), JavaScript `toFixed` and banker's rounding, the 32-bit wrapping hashes and UTF-16 slicing where 3.x slices; parse TOML with key order preserved. Golden files are raw bytes marked binary in git; snapshot libraries that normalise line endings are not used (R1).
- KTD10. **Scripts become data in the skin format, behind one trait.** Frame tables keyed by reaction, a `hash(bucket)` primitive and per-node state cover `mugshot.js` and `hotbar-highlight.js`; the conversation library becomes keyed line lists with `when` predicates in the existing expression grammar. The engine sits behind a `SkinScript` trait whose only 4.0 implementation reads data; a Luau implementation is added only if R17's conversion fails. The platform's own chat metrics library is ported as Rust code (R17, R18).
- KTD11. **The reaper and process checks use native APIs.** Process enumeration with command lines, counting and termination go through native Windows calls, never `powershell.exe`, `tasklist` or `taskkill`, which R4 covers as well. The new selector matches Git Bash wrappers whose command line names the 4.0 binary in tick mode, plus 3.x's patterns during the forwarder release (R4, R9).
- KTD12. **Static musl builds on Linux, MSVC on Windows.** Targets are `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` built on a native arm64 runner. musl sidesteps the glibc difference between Raspberry Pi OS releases; HTTPS uses rustls with bundled roots; the system allocator stays because the Pi 5 kernel uses 16K pages. A Luau fallback (KTD10) reopens this, since it needs a C++ toolchain per target.
- KTD13. **npm upgrades are promoted, not self-updated, and only when signed.** An npm install's daemon notices a newer binary inside the installed package. It copies the binary and its detached signature into a staging folder inside its owner-only install directory, verifies the staged copy with its own embedded keys under KTD14's version and target rule, and only then renames the staged copy into a new version folder, self-checks it and switches (KTD3); nothing is verified in the package folder and copied afterwards. Platform packages are pinned to exact versions. Promotion downloads nothing, so R31's "npm installs never update themselves" holds; without it, `npm i -g` would change nothing because the settings name a user-dir folder. Trusting whatever sits in the npm package folder was rejected: any global package's install script could then plant a binary on every tool call's path.
- KTD14. **Signing is minisign in an owner-gated release job, and signatures bind version and target.** The release job runs in an environment that requires the owner's approval, only for tags created by the owner under a repository ruleset that restricts tag creation on all tags; every other workflow gets read-only access to repository contents, and releases are immutable. The signature's trusted comment names the version and the target; the updater and npm promotion accept only their own target and a version strictly higher than the highest one recorded, and they name the version folder from that signed version only. The binary embeds the current and the next public key; the next key's secret is kept offline, never in GitHub, and a binary never accepts keys older than its own pair. Install scripts are generated per release with that release's SHA-256 sums pinned inside them and are published only by the same job, at version-pinned URLs, because stock Windows and Debian have no minisign to verify with; a fresh install therefore trusts the owner-gated release itself (R25, R30).
- KTD19. **One version source.** From cutover the Cargo version, the root `package.json` version and the release tag are the same value, asserted in CI; before cutover the Rust crates carry a 4.0 pre-release version and release workflows run only for `v4.*` tags, so a 3.x patch tag never builds or publishes Rust artifacts.
- KTD20. **The forwarder contract is defined before the forwarders exist.** While no install record exists for its package root, a forwarder execs the in-package binary with an explicit forwarder argument to run the one-time install path (R28); that install finds the settings file(s) to rewire from where the 3.x statusLine and hook entries live. Once the record exists, a forwarder execs the record's current version-folder binary in hook or tick mode, so sessions still wired to 3.x paths keep drawing and recording, and the in-package exe is never kept busy and the next `npm i -g` can replace it.
- KTD15. **Redirected directories always, one inert switch by default.** Every black-box test, the corpus runner and the replay redirect the runtime, user and Claude config directories, as `test/_sandbox-env.mjs` does for 3.x. `GAMEBAR_INERT=1` turns off reaping, updates, promotion, detached starts, settings writes and network access; the corpus runner and the replay always set it, and a black-box test sets it unless it exercises one of those behaviours. Together they close the #124 class of accidents (R14).
- KTD16. **Settings are rewritten in place, in order.** Read, change only the keys this install owns, keep key order, write a temp file next to the real target (following a symlink to it) and rename it over; keep the first `.bak` as the pre-install copy (R27).
- KTD17. **Two installs side by side stay distinguishable, across 3.x and 4.0.** Every tick refreshes a marker in 3.x's payload form, `gamebar_payload_<install-id>_<sidKey>.json`, which 3.x hooks already recognise; hooks of any other install, 3.x or 4.0, step aside when they find a fresh marker that is not theirs. The `gamebar-<16 hex>` endpoint name (owner's decision; it replaced an earlier `gamebar4-` prefix) is used only for the endpoint and for files 3.x must not see. A marker under the endpoint's name was rejected because a 3.x checkout next to a 4.0 install would never step aside and every event would land in the journal twice (R10, R28).
- KTD18. **Tests move with the code, into Rust.** Black-box cases are ported into Rust integration tests under `crates/gamebar/tests/`, whose harness takes the engine command as a parameter, so until cutover the same Rust test checks `node src/hook.js` and `claude-game-bar hook`; at cutover the Node engine drops out of the harness and no JavaScript test survives. In-process JavaScript tests become Rust unit tests with the same cases; tests of deleted plumbing retire with it (R34).

### High-Level Technical Design

Components and data flow. The daemon owns all shared state; the tick and the HUD are clients; hooks only append.

```mermaid
flowchart TB
  subgraph core[gamebar-core: pure]
    LOAD[games and skins] --> LAYOUT[layout, nodes, text]
    MET[metrics and reaction] --> LAYOUT
    FOLD[journal fold] --> MET
    SCR[SkinScript: data] --> LAYOUT
    LAYOUT --> BYTES[frame bytes + state writes]
  end
  subgraph bin[claude-game-bar binary]
    TICK[tick mode] -->|payload over owner-only IPC| DAE[daemon mode]
    HOOK[hook mode] -->|append| J[(journal)]
    J --> DAE
    DAE --> core
    TICK -.no daemon or late.-> core
    HUD[hud mode] -->|subscribe| DAE
    DAE --> REAP[reaper, Windows]
    DAE --> UPD[updater / npm promotion]
    CLI[CLI: install, uninstall, skin, test-card] --> REC[(install.json)]
    UPD --> REC
  end
```

One tick, including the two self-render paths (KTD6) and the version rule (KTD2).

```mermaid
sequenceDiagram
  participant CC as Claude Code (shell)
  participant T as tick
  participant D as daemon
  CC->>T: start, payload on stdin
  T->>D: connect, check owner, send version + payload
  alt current daemon answers in time
    D-->>T: frame
  else daemon is not the current version
    D-->>T: frame, then daemon exits
  else no daemon
    T->>T: render with state writes
    T->>D: start detached (throttled)
  else daemon accepted but late
    T->>T: render read-only
  end
  T-->>CC: frame bytes, exit before deadline
```

Version lifecycle for updates and npm promotion (KTD3, KTD13).

```mermaid
stateDiagram-v2
  [*] --> Downloaded: updater fetch / npm promotion copy
  Downloaded --> Verified: signature, target and higher version
  Verified --> SelfChecked: binary runs its own check
  SelfChecked --> Current: record pending, settings write, record current
  Downloaded --> Discarded: any check fails
  Verified --> Discarded
  SelfChecked --> Discarded: wiring owned by another install
  Current --> Previous: a newer version becomes current
  Previous --> Retired: no live session ran it within the TTL
  Retired --> [*]: folder deleted
```

Corpus and shadow-run data flow (KTD8, KTD15).

```mermaid
flowchart TB
  R3X[3.x recorder in renderSessionWith] -->|harvest| CORP[(corpus/ cases)]
  R3X -->|capture mode on owner machines| CAP[(captures)]
  CAP --> SAN[sanitiser] --> CORP
  CORP --> RUN[Rust corpus runner, inert] --> CMP{bytes and state equal?}
  CAP --> REPLAY[replay, inert, redirected dirs] --> CMP
  CMP -->|no| DIV[divergence: fix or record reason]
```

PR dependency graph (see Implementation Units for the groups).

```mermaid
flowchart TB
  PR1[PR1 opening] --> PR2[PR2 measurement gate]
  PR1 --> PR4[PR4 render core]
  PR3[PR3 pane prototype]
  PR4 --> PR5[PR5 scripts as data]
  PR5 --> PR13[PR13 asset pins]
  PR4 --> PR7[PR7 asset store]
  PR2 --> PR6[PR6 daemon, tick, hooks]
  PR5 --> PR6
  PR7 --> PR6
  PR6 --> PR8[PR8 CLI and install]
  PR8 --> PR9[PR9 distribution]
  PR14[PR14 drop ledger] --> PR10
  PR13 --> PR10
  PR9 --> PR10[PR10 cutover]
  PR9 --> PR11[PR11 auto-update]
  PR8 --> PR12[PR12 HUD]
  PR3 --> PR12
```

### Output Structure

```text
Cargo.toml
rust-toolchain.toml
crates/
  gamebar-core/
    src/  (settings, dirs, games, theme, select, skin/, expr, layout/, nodes/, text, ansi, raster/, metrics/, reaction, journal, state, script/)
    tests/  (corpus.rs, ledger.rs, width.rs, scripts.rs)
  gamebar/
    src/  (main, identity, probe, tick, hook, sweep, split, replay, daemon/, hud/, ipc/, spawn/, reap/, assets/, install/, cli/, update/)
    tests/  (black-box mode tests)
corpus/  (harvested cases, raw byte goldens, divergences.md)
npm/  (per-platform package manifests)
  xtask/  (measure, generate-installers: developer and release helpers in Rust)
scripts/  (harvest-corpus.mjs, sanitize-capture.mjs, export-widths.mjs: 3.x-side, removed at cutover)
installers/  (install.ps1.tmpl, install.sh.tmpl)
docs/4.0-drop-ledger.md
docs/measurements/  (gate, prototype and shadow-run results)
```

### Risks & Dependencies

| Risk | Mitigation |
|---|---|
| Claude Code re-reads hook paths after a settings switch and asks every session to review the change | U4 measures it before KTD3 is built on; if changed hooks prompt, updates and npm promotion rewrite only the statusLine and hooks stay on the folder the last explicit `install` wrote, and the owner hears about it |
| The corpus leaks private data into the public repository | KTD8 records only read keys and derived values; U2's fail-closed sanitiser runs on every case before it enters `corpus/` |
| Endpoint protection or Smart App Control blocks unsigned binaries from the user directory | U4 checks it; a block stops the work (Goal Capsule) and pulls Authenticode signing through SignPath Foundation into scope |
| Daemon killed with the terminal's systemd unit on Linux | The next tick starts a new one (R6); documented, no workaround built |
| A corpus case cannot match because 3.x behaviour depends on JavaScript number formatting | KTD9 ports the primitive; a residual case is recorded as an intentional divergence with its reason (R1) |
| npm trusted publishing needs each new package published once and every release approved with 2FA | Owner one-time setup and per-release approval, listed in Open Questions |
| Luau needed after all | KTD10's trait keeps it local to one unit; KTD12 is revisited for the C++ toolchain |

### System-Wide Impact

- **User settings files:** 4.0 writes `settings.json` (or `--project` / `--local`) on install, on every update and on every npm promotion; KTD3 and KTD16 bound those writes.
- **User directory:** gains one owner-only `installs/<install-id>/` directory per install (record, lock, version folders) next to the existing skins, assets and `skin.json`.
- **Runtime directory:** keeps 3.x's state file names and the start claim file (KTD5, KTD7); the payload file name survives only as the drawn marker (KTD17); the frame file and the 3.x daemon heartbeat go; the HUD heartbeat is new (U20).
- **npm scope `@claude-game-bar`:** gains three platform packages beside the game asset packages.
- **CI and release:** new Rust jobs on three targets, a protected signing environment and a tag ruleset; `oneshot-cost.yml`'s macOS leg and the script-host Node matrix retire.

### Documentation Plan

The cutover PR rewrites `README.md` (install paths, settings, runtime files), `docs/architecture.md`, the Assets, Skin scripts and Conversation libraries sections of `CONTRIBUTING.md`, and `RELEASING.md`; `CHANGELOG.md` gets `### Changed (breaking)`, `### Removed` (mirroring R32 and the ledger) and `### Upgrading`. Earlier PRs that change a documented platform concept update `CONTRIBUTING.md` and `CHANGELOG.md` in the same commit, per the repository rule.

---

## Implementation Units

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | Workspace, toolchain and CI | `Cargo.toml`, `crates/*`, `.github/workflows/rust.yml` | none |
| U2 | 3.x recorder: corpus harvest and capture mode | `src/platform/record.js`, `scripts/harvest-corpus.mjs`, `corpus/` | none |
| U3 | Drop ledger | `docs/4.0-drop-ledger.md` | none |
| U4 | Measurement gate with native IPC and spawn | `crates/gamebar/src/{ipc,spawn,reap}/`, `crates/xtask/` (measure), `docs/measurements/` | U1 |
| U5 | Throwaway pane prototype | `lab/hud-pane/`, `docs/measurements/hud-pane-prototype.md` | none |
| U6 | Core foundations: settings, dirs, games, skins, expressions | `crates/gamebar-core/src/{settings,dirs,games,skin,expr}` | U1, U2 |
| U7 | Metrics, reaction, journal fold, state files | `crates/gamebar-core/src/{metrics,reaction,journal,state}` | U6 |
| U8 | Drawing and the corpus runner | `crates/gamebar-core/src/{layout,nodes,text,raster}`, `crates/gamebar-core/tests/corpus.rs` | U7 |
| U9 | Scripts as data | `crates/gamebar-core/src/script/`, `packages/*/` | U8 |
| U10 | Install record, identity and lock | `crates/gamebar/src/install/record.rs`, `crates/gamebar/src/identity.rs` | U4 |
| U11 | Daemon mode | `crates/gamebar/src/daemon/` (reuses U4's `reap/`) | U9, U10, U14 |
| U12 | Tick mode | `crates/gamebar/src/tick.rs` | U11 |
| U13 | Hook mode | `crates/gamebar/src/hook.rs` | U10, U11 |
| U14 | Asset store library without npm | `crates/gamebar/src/assets/` | U6 |
| U15 | CLI, install, uninstall, forwarder contract | `crates/gamebar/src/{cli,install}/` | U12, U13 |
| U16 | Platform npm packages and promotion | `npm/`, `.github/workflows/{publish-platform,publish}.yml`, `crates/gamebar/src/install/promote.rs` | U15, U17 |
| U17 | Standalone installers and signed releases | `scripts/installers/`, `.github/workflows/release.yml`, `crates/gamebar/src/update/verify.rs` | U15 |
| U18 | Shadow run and cutover | `crates/gamebar/src/replay.rs`, `package.json`, docs, CI, removal of `src/`, `bin/`, retired tests | U3, U16, U17, U21 |
| U19 | Background auto-update | `crates/gamebar/src/update/` | U17 |
| U20 | Display mode and HUD pane | `crates/gamebar/src/hud/`, `crates/gamebar/src/split.rs` | U12, U13, U15, U5 |
| U21 | Asset package pins | `src/games/doom/game.toml`, `src/games/minecraft/game.toml` | U9 |

Every group below is a separate PR because R34 (the owner's delivery rule) requires small pull requests on the protected master branch; the per-group sentence names what else, if anything, keeps it apart.

### PR1: Opening branches that change no behaviour

Waits on: nothing.

### U1. Workspace, toolchain and CI

**Goal:** an empty but building Rust workspace on all three targets, so every later unit lands into CI from its first commit.

**Requirements:** R1 (targets), R34, KTD1, KTD12.

**Dependencies:** none.

**Files:**
- `Cargo.toml`, `rust-toolchain.toml`, `crates/gamebar-core/Cargo.toml`, `crates/gamebar-core/src/lib.rs`, `crates/gamebar/Cargo.toml`, `crates/gamebar/src/main.rs`
- `.github/workflows/rust.yml` (fmt, clippy, test on windows-latest, ubuntu x86_64 musl, ubuntu arm64 musl)
- `.gitattributes` (`corpus/** -text`), `.gitignore` (`target/`)

**Approach:**
1. Pin a stable toolchain; set `preserve_order` features where the core will parse TOML and JSON.
2. The binary answers `--version` and nothing else yet.
3. CI uploads the three binaries as workflow artifacts so U4 can measure them.

**Test expectation:** none beyond CI building and running `--version` on each target -- scaffolding only.

**Verification:** the Rust workflow is green on a PR next to the unchanged Node workflow.

### U2. 3.x recorder: corpus harvest and capture mode

**Goal:** record every input and state change of a 3.x render, both to harvest the conformance corpus and to capture real sessions for the shadow run.

**Requirements:** R2, R14, KTD7, KTD8, KTD15.

**Dependencies:** none.

**Files:**
- `src/platform/record.js` (new), `src/render-core.js` (wrap `renderSessionWith`), the read sites in `src/metrics/{system,savings,ratelimits,session,models}.js`, `src/kit/raster/asset-raster.js`, `src/kit/skin/warnings.js`, `src/platform/assets.js`
- `scripts/harvest-corpus.mjs`, `scripts/sanitize-capture.mjs`, `scripts/export-widths.mjs`
- `corpus/` (harvested cases), `test/platform/record.test.mjs`

**Approach:**
1. Off unless `GAMEBAR_CAPTURE=<dir>` is set; when on, each render writes one case directory holding exactly what KTD8 lists (read env keys, `now`, `tick`, UTC offset, platform, payload, external reads or their derived values, state files before and after), then the output bytes.
2. The harvester drives `renderSessionWith` over the bundled skins, the snapshot widths and reactions, generated payloads and folded journals; base the branch on `v3.1.0` or later.
3. Each case is tagged when its skin runs a script or a conversation library, so the corpus gate can stage those cases (U8, U9).
4. Every case, harvested or captured, passes `sanitize-capture.mjs` before it enters `corpus/`: it replaces paths, project and branch names and session ids, and fails closed, rejecting the case, when any value still matches the host's user name, computer name, domain or home path or looks like a token. A capture is bounded by a size cap.
5. `export-widths.mjs` freezes `vlen` for every glyph the skins draw, as the width corpus KTD9 needs.

**Execution note:** characterization first: a harvested case must reproduce the 3.x output when fed back into 3.x before it enters the corpus.

**Patterns to follow:** `test/_sandbox-env.mjs` for redirected dirs; `writeAtomic` in `src/platform/runtime.js`.

**Test scenarios:**
- With capture off, a render writes nothing extra and its output is byte-identical to before.
- With capture on, a render of the DOOM skin at width 100 produces a case whose replay through 3.x yields the same bytes and the same state files.
- A case records `tick` equal to `floor(now)`, not 0.
- The sanitiser removes a home path, a branch name and a session id from a capture.
- A harvested case and a captured case both pass through the sanitiser; one still holding the host's user name is rejected.
- A case for a session with an advisor transcript records the derived advisor model and timestamp and none of the transcript text.
- An environment variable the render never reads (for example `COMPUTERNAME` or a token) never appears in a case.
- A capture over its size cap stops writing and leaves earlier cases intact.

**Verification:** the corpus holds at least every snapshot case plus generated and journal-folded cases, and every case replays byte-for-byte through 3.x.

### PR14: Drop ledger

Waits on: nothing. It opens with PR1 as R35 requires but is its own PR because its gate, the second contributor's review, must not hold the critical path; it merges as a first version, later units append to it, and the review that counts is of its final state before PR10.

### U3. Drop ledger

**Goal:** one reviewed list of everything 3.x does that 4.0 does not carry, with a reason per line.

**Requirements:** R10, R32, R33.

**Dependencies:** none.

**Files:** `docs/4.0-drop-ledger.md`.

**Approach:** list R32's items; the bash client, payload and frame files, slot/deadline/grey protocol, the 3.x heartbeat, idle exit and hook supervision (the start claim file survives, KTD5); the one-shot statusline and its scripts-off render (KTD6); the script worker and its Node matrix; the published per-session stream; the macOS leg of `oneshot-cost.yml`; `tools/fix-msys.cmd`; the `GAMEBAR_*` settings tied to deleted plumbing (frame window, payload wait, daemon idle, npm path, collect interval); the tests that retire; a decision line each for the emoji-font installer and LLMLingua forwarding; the 4.0 owner of every 3.x hook job (R10).

**Test expectation:** none -- documentation; the second contributor's review of its final state is the gate.

**Verification:** the second contributor has approved the ledger's final state before PR10 merges.

### PR2: Measurement gate

Waits on: PR1 (needed before this group can start: it measures the binaries U1's CI builds).

### U4. Measurement gate with native IPC and spawn

**Goal:** decide, before the tick is built, that a native tick against a resident daemon is acceptable on Windows and the Pi, and verify the platform behaviours the design rests on.

**Requirements:** R11, R12, R13, KTD3, KTD4, KTD5, KTD11.

**Dependencies:** U1.

**Files:**
- `crates/gamebar/src/ipc/{mod,windows,unix}.rs`, `crates/gamebar/src/spawn/{mod,windows,unix}.rs`, `crates/gamebar/src/reap/{mod,windows}.rs` (native process enumeration, count and termination with the new selector, KTD11), `crates/gamebar/src/probe.rs` (probe tick and probe daemon that echo a fixed frame over the real IPC; the probe daemon runs the reaper)
- `crates/xtask/` with its `measure` command (the soak driver, in Rust; `scripts/measure-client.mjs` is the 3.x reference it mirrors)
- `docs/measurements/2026-12-measurement-gate.md` (thresholds committed first, results after)
- `crates/gamebar/tests/ipc.rs`

**Approach:**
1. Commit the thresholds for p95 tick time and the pass rule of R12 before the first soak.
2. Run the 3.x arm and the native arm in alternating windows of equal length on the same Windows machine, never at the same time, with the same session count (at least three) and the reaper on in both; then on the Pi. Fork errors come from one machine-wide MSYS section, so concurrent arms could not be told apart. Record p95, MSYS count and fork errors per window.
3. Verify R13: the detached daemon survives Claude Code ending the tick's tree without holding its stdout; a spawn loop every 10 ms during a settings switch never fails; the binary runs from a user-dir version folder under Defender (and Smart App Control where available).
4. Verify how a running Claude Code session reacts to a changed hook command and to a changed statusLine command in the settings: re-read silently, re-read with a review prompt, or keep the old one.
5. The IPC, spawn and reap modules built here are the ones U11 and U12 use.

**Execution note:** the thresholds commit precedes any measurement commit.

**Patterns to follow:** `lab/daemon-spike/RESULTS.md` for dated results and owner decisions; `scripts/measure-client.mjs`.

**Test scenarios:**
- A second daemon creating the same pipe fails because the first holds the first instance.
- A client running as another user cannot open the pipe (Windows) or connect to the socket (Linux).
- The tick refuses a server whose process runs as another user.
- A daemon that accepts but never replies leaves the tick exiting before its deadline.
- A detached daemon started by a tick that is then killed keeps running, and the tick's caller sees end of output immediately.
- The reaper selects a stale Git Bash wrapper running the probe tick and leaves a fresh one and unrelated bash processes alone.

**Verification:** the results document states pass or fail against the pre-written thresholds; on fail, work stops per the Goal Capsule.

### PR3: Pane prototype

Waits on: nothing; it is throwaway work whose only product is a result document.

### U5. Throwaway pane prototype

**Goal:** settle whether a split HUD pane works on Windows Terminal and tmux before any HUD code is written.

**Requirements:** R24, R21.

**Dependencies:** none.

**Files:** `lab/hud-pane/` (gitignored prototype), `docs/measurements/hud-pane-prototype.md`.

**Approach:** write the pass threshold first; then split at SessionStart, return focus, switch tabs during start-up, test `closeOnExit` and a pane closed by hand, on Windows Terminal and in tmux (including tmux over SSH on the Pi).

**Test expectation:** none -- throwaway prototype; the result document is the deliverable.

**Verification:** the document records pass or fail against the pre-written threshold; a fail moves the HUD to 4.x.

### PR4: Render core

Waits on: PR1 (merge order only; its corpus runner reads U2's cases).

### U6. Core foundations: settings, dirs, games, skins, expressions

**Goal:** load everything a render needs, exactly as 3.x interprets it.

**Requirements:** R1, R15, R32, KTD1, KTD9.

**Dependencies:** U1, U2.

**Files:**
- `crates/gamebar-core/src/{settings,dirs,games,theme,select}.rs`, `crates/gamebar-core/src/skin/{load,vars,expr,resolve}.rs`
- tests ported from `test/layout/{load,expr,vars}.test.mjs`, `test/games/{registry,registry-v2,skin-select,theme}.test.mjs`

**Approach:**
1. Settings read only `GAMEBAR_*` names (R32); the ledger names the dropped ones.
2. Bundled games embed `src/games/*/` at build time until U18 moves the data.
3. The runtime-directory check ports `existingPrivateDir`; the stricter owner-only check for install directories, which also runs on Windows, belongs to U10 (R7).
4. Skin TOML keeps insertion order; a parse error keeps 3.x's warning key, its `does not parse: ` prefix, the fallback to the default skin and the warning-line layout, while the parser's own message after the prefix is recorded as an intentional divergence (R1).

**Patterns to follow:** `src/kit/layout/load.js`, `src/kit/layout/expr.js`, `src/games/index.js`.

**Test scenarios:**
- The registry lists the bundled skins in 3.x order.
- A user skin directory overrides a bundled skin of the same name.
- An expression over metric variables evaluates to the same value as 3.x for each case in `test/layout/expr.test.mjs`.
- A broken skin file yields a warning with 3.x's key and `does not parse: ` prefix and falls back to the default skin.
- A `DOOMBAR_SKIN` variable is ignored (Covers AE7).

**Verification:** the ported cases pass; the corpus runner (U8) can load every case's skin.

### U7. Metrics, reaction, journal fold, state files

**Goal:** turn a session's payload, journal and external reads into metric values and a reaction, and produce the same state writes as 3.x.

**Requirements:** R1, R2, KTD7.

**Dependencies:** U6.

**Files:**
- `crates/gamebar-core/src/{metrics,reaction,journal,state}/`
- tests ported from `test/metrics/*.test.mjs` and the fold cases of `test/platform/journal.test.mjs`

**Approach:**
1. All reads arrive in one injected snapshot; all writes leave as a list of file contents (KTD1).
2. The fold reads only journal bytes past the stored offset and resets when the journal shrinks (a SessionStart truncation).
3. File names keep 3.x's hashes (`sidKey`, account key, session key).

**Patterns to follow:** `src/metrics/index.js` `collectValues`, `src/metrics/tasks.js` `loadState`.

**Test scenarios:**
- A journal with task create, update and complete events folds into the same task counts as 3.x.
- A journal truncated below the stored offset folds from the start.
- A payload without rate-limit windows leaves the pooled values from the shared pool file in place.
- Two sessions of one account update the shared pool so that both see the newer reading.
- Each ported metrics test case yields the same formatted string.

**Verification:** every script-free corpus case's state-after files match byte for byte.

### U8. Drawing and the corpus runner

**Goal:** draw frames byte-identical to 3.x and prove it on the whole corpus.

**Requirements:** R1, KTD8, KTD9.

**Dependencies:** U7.

**Files:**
- `crates/gamebar-core/src/{layout,nodes,text,ansi}/`, `crates/gamebar-core/src/raster/` (PNG decode, glyph levels, face cache)
- `crates/gamebar-core/tests/{corpus,ledger,width}.rs`
- tests ported from `test/layout/{fit,draw}`, `test/nodes/*`, `test/kit/*`

**Approach:**
1. Port `vlen`, `toFixed`, banker's rounding and the wrapping hash in `chat.js` first, each against the width corpus and targeted cases.
2. The corpus runner feeds each case's inputs to the core with `GAMEBAR_INERT=1` and compares bytes and state; a divergence needs an entry in `corpus/divergences.md` with its reason. Until U9 lands, the runner skips the cases U2 tagged as running a script or a conversation library and reports how many it skipped.
3. The ledger signatures from `test/ledger/*.json` run as a second oracle for the fit engine.

**Execution note:** start from a failing corpus run and port until it is green; do not edit a golden.

**Patterns to follow:** `test/ledger/expected-changes.md` for divergence records.

**Test scenarios:**
- Every glyph in the width corpus measures the same width as `vlen`.
- `toFixed(2.675, 2)`-style binary-tie cases format as JavaScript does.
- A marquee at tick N shows the same offset as 3.x.
- Every ledger signature for widths 40-250 and row budgets 1-8 matches.
- Every corpus case without a script tag matches on all three CI targets.
- A case harvested on a Windows box in CET with a clock element matches on the UTC Linux runners.

**Verification:** the corpus test (script-free cases, with the skipped count reported) and the ledger test are green on Windows, Linux x64 and Linux arm64.

### PR5: Scripts as data

Waits on: PR4 (merge order only).

### U9. Scripts as data

**Goal:** draw everything the three 3.x scripts draw with no script VM.

**Requirements:** R17, R18, KTD10.

**Dependencies:** U8.

**Files:**
- `crates/gamebar-core/src/script/{mod,data,chat}.rs` (the `SkinScript` trait, the data engine, the ported chat metrics library)
- `packages/doom/`, `packages/minecraft/` (data forms next to the unchanged JS files, bumped package versions)
- `crates/gamebar-core/tests/scripts.rs`; `CONTRIBUTING.md` (Skin scripts, Conversation libraries); `CHANGELOG.md`

**Approach:**
1. Express each program as data and run its 3.x cases against both; the hash primitive must be bit-exact with `Math.imul` and logical shifts.
2. Ship the data forms inside new asset package versions that still contain the JS files; the core loader reads the data forms from the packages, and nothing is added to `src/games/*`, because 3.x's skin loader warns on every unknown key and would show that warning in its bar.
3. Merging publishes the bumped packages through `publish-assets.yml`; U21 pins their integrity afterwards. No 3.x patch tag is cut between this PR and PR13.
4. If any program cannot convert, stop and report: R17 then adds a Luau unit, and KTD12 is revisited.

**Test scenarios:**
- The mugshot picks the same idle frame as `mugshot.js` for every 2-second bucket over a day.
- A dead, god, ouch, kill, evil and turn reaction pick the same frame as 3.x.
- The hotbar keeps its selected cell across ticks from stored state and switches on the reactions `hotbar-highlight.js` maps.
- An empty hotbar returns no selection.
- The Minecraft conversation library yields the same keyed lines as `minecraft.js` for day and night, known and unknown facts, and a three-member family cast.
- A script entry exceeding its time budget is skipped with the same warning as 3.x.

**Verification:** the corpus runner no longer skips script-tagged cases, and every one of them matches with the data engine and no VM linked.

### PR13: Asset package pins

Waits on: PR5 (needed before this group can start: the integrity value exists only after `publish-assets.yml` has published PR5's package versions). It is a separate PR because the pin can only be written after that publication, per the repository's two-step asset flow in `CONTRIBUTING.md`.

### U21. Asset package pins

**Goal:** pin the game manifests to the asset package versions that carry the data forms.

**Requirements:** R15, R17.

**Dependencies:** U9.

**Files:** `src/games/doom/game.toml`, `src/games/minecraft/game.toml`.

**Approach:** set the new version and its published sha512 integrity in each manifest; 3.x keeps working because the packages still contain the JS scripts.

**Test expectation:** none beyond the existing 3.x suite and the corpus staying green -- a pin change only.

**Verification:** a fresh 3.x install and the Rust corpus runner both fetch and use the new package versions.

### PR6: Daemon, tick and hooks

Waits on: PR2 (needed before this group can start: the gate result decides whether the tick is built), PR5 and PR7 (merge order only).

### U10. Install record, identity and lock

**Goal:** one place per install that says which install this is, which version is current and which settings it owns, with every writer serialised.

**Requirements:** R6, R7, KTD2, KTD3.

**Dependencies:** U4.

**Files:** `crates/gamebar/src/install/{record,lock,folders}.rs`, `crates/gamebar/src/identity.rs`, `crates/gamebar/tests/record.rs`.

**Approach:**
1. The install id comes from the binary's own folder path (KTD2); the record, the lock and the version folders live under `installs/<install-id>/`, created owner-only (R7).
2. Writers take the lock, mark the record pending, write the settings, then mark it current; the daemon reconciles a pending record at start against the command the settings name.
3. Readers tolerate a missing or partial record by treating the running binary as current and owning nothing.

**Test scenarios:**
- The install id stays the same across two versions of one install.
- A checkout, an npm install and a standalone install of the same version on one machine get different ids, endpoints and folders.
- Garbage collection or uninstall of one install never touches another install's folders.
- A folder two versions back whose last-used stamp a still-running session refreshed today survives garbage collection; one unused for over 30 days is deleted.
- A crash after the settings write and before the record update is reconciled at the next daemon start, with the settings' version becoming current.
- `install` and npm promotion running at the same moment produce one consistent record and one settings write.
- A version folder writable by another user fails the check: no switch and no daemon start, but the tick still draws and the hook still appends.
- A record that does not parse leaves the binary working with no owned settings.

**Verification:** tick, daemon and hook all derive the same endpoint name from the same install directory.

### U11. Daemon mode

**Goal:** one resident process per install that serves every session's frames and owns all shared state.

**Requirements:** R6, R7, R9, R10, R16, KTD2, KTD4, KTD5, KTD7, KTD11, KTD15.

**Dependencies:** U9, U10, U14.

**Files:**
- `crates/gamebar/src/daemon/{mod,sessions,render,shared}.rs` (runs U4's `reap/` module unchanged)
- `crates/gamebar/tests/daemon.rs`; cases ported from `test/platform/{daemon,msys-event}.test.mjs`

**Approach:**
1. Serve the endpoint from U4; refuse peers of another user; answer a non-current version once and exit (KTD2).
2. Keep per-session render state in memory; evict a session not ticked within `GAMEBAR_UNRENDERED_TTL`; exit when the endpoint or runtime directory disappears.
3. Count Git Bash processes and, on Windows, run the reaper with the new selector (KTD11), respecting `GAMEBAR_MSYS_REAP=0`.
4. Call U14's asset store when a skin needs a package that is missing; until it arrives, frames carry 3.x's warning line.
5. Run at below-normal priority; do nothing that starts a process or touches the network when `GAMEBAR_INERT=1`.

**Patterns to follow:** `src/daemon.js` `runPass` and `sessionEnv`; `src/platform/sweep.js` `staleStateFiles`; `src/platform/reap.js`.

**Test scenarios:**
- Two sessions with different forwarded env get frames rendered with their own env.
- A session that stops ticking is evicted after the TTL and its memory freed.
- A daemon whose version is no longer current answers one tick and exits.
- The reaper selects a stale Git Bash wrapper running the 4.0 tick or a 3.x forwarder and leaves a fresh one and unrelated bash processes alone.
- A fresh user directory draws the DOOM skin with its faces after one fetch.
- With `GAMEBAR_MSYS_REAP=0` nothing is reaped.
- With `GAMEBAR_INERT=1` the daemon renders but never reaps, updates or writes settings.

**Verification:** the ported daemon cases pass and a manual soak on the owner's box shows no idle exit (#85).

### U12. Tick mode

**Goal:** print a frame every tick within the deadline, with or without a daemon.

**Requirements:** R4, R5, R6, R7, KTD2, KTD5, KTD6, KTD17.

**Dependencies:** U11.

**Files:** `crates/gamebar/src/tick.rs`, `crates/gamebar/tests/tick.rs`; black-box cases from `test/smoke.test.mjs` and `test/games/render-session.test.mjs` ported into the Rust black-box harness and run against both engines (KTD18).

**Approach:** read stdin, connect within a fixed budget, take the daemon's frame or self-render (KTD6), write the per-session drawn marker (KTD17), start a daemon when none exists (throttled), and exit through a watchdog if anything overruns.

**Test scenarios:**
- Covers AE1. With no daemon, the first tick prints a full frame and the next tick is served by a daemon.
- Covers AE2. With a daemon of the previous version running, the tick still prints a frame and the following tick is served by the current version.
- A daemon that accepts and stalls leaves the tick printing a read-only self-render before its deadline, with no state file changed.
- A session still wired to the previous version after a switch keeps drawing, changes no state file and starts no daemon.
- Ten ticks arriving at once with no daemon start exactly one daemon.
- The tick never starts node, npm, bash or a PowerShell (asserted by a test with those removed from `PATH`).

**Verification:** black-box tick tests pass against the binary on all three targets.

### U13. Hook mode

**Goal:** record session events from exec-form hooks without starting anything heavy.

**Requirements:** R8, R10, KTD17, KTD18.

**Dependencies:** U10, U11.

**Files:** `crates/gamebar/src/hook.rs`, `crates/gamebar/src/sweep.rs`, `crates/gamebar/tests/hook.rs`; black-box cases from `test/platform/{journal,hook-tasks,hook-step-aside,git-event,session-end,session-files,journal-sweep}.test.mjs`.

**Approach:**
1. Append one slim journal line as 3.x does.
2. SessionStart truncates the journal and runs the sweep of dead session files, as 3.x's hook does; SessionEnd runs the session cleanup synchronously.
3. The throttled git snapshot stays in the hook because only the hook has the session's cwd; the MSYS count moves to the daemon.
4. A hook of an install that does not draw the session steps aside, including when the drawing install is 3.x (KTD17).

**Test scenarios:**
- A PreToolUse event appends one line with the same slim fields as 3.x.
- A malformed stdin still exits 0 and appends nothing.
- SessionStart empties the journal; SessionEnd removes the session's files but keeps its savings total.
- A git snapshot is appended at most once per throttle window.
- A hook of an install that does not draw the session appends nothing.
- With 3.x and 4.0 both wired to one session, each event lands in the journal exactly once.

**Verification:** the ported hook tests pass against both engines.

### PR7: Asset store

Waits on: PR4 (merge order only).

### U14. Asset store library without npm

**Goal:** a library that fetches and verifies pinned game asset packages with no node or npm; the daemon (U11) is its only caller.

**Requirements:** R4, R16, KTD12, KTD15.

**Dependencies:** U6.

**Files:** `crates/gamebar/src/assets/{mod,fetch,store,unpack}.rs`, `crates/gamebar/tests/assets.rs` (local HTTP fixture); `CONTRIBUTING.md` (Assets); `CHANGELOG.md`.

**Approach:**
1. The pins are compiled into the binary from the game manifests, including after U18 moves the game data. For a checkout install, a game's assets come first from `<install root>/packages/<game>/`, as 3.x's checkout rule does, and a `0.0.0` pin means the checkout only; the pinned fetch is the fallback.
2. The tarball comes from the npm registry over HTTPS; the whole downloaded file must hash to the pinned sha512 before anything is decompressed.
3. It is unpacked into a temporary folder that rejects absolute paths, `..` segments, links, hard links and device entries, then renamed into the 3.x store layout under a lock.
4. Usage records and the 30-day cleanup follow 3.x.

**Patterns to follow:** `src/platform/assets.js` (lock, retry and usage timings).

**Test scenarios:**
- A tarball whose sha512 matches is stored under `<game>@<version>`.
- A tarball with a wrong sha512 is discarded and retried after the retry interval.
- A stale lock older than ten minutes is taken over.
- A package unused for 30 days is removed.
- A tarball with a `../` entry or a link entry writes nothing outside its temporary folder and is discarded.
- A checkout install with a `0.0.0` pin draws from its `packages/` folder and fetches nothing.
- With `GAMEBAR_INERT=1` nothing is fetched.

**Verification:** the library stores a pinned package from the local fixture registry; the end-to-end check runs in U11.

### PR8: CLI and install

Waits on: PR6 (merge order only).

### U15. CLI, install, uninstall, forwarder contract

**Goal:** the `claude-game-bar` command with 3.x's subcommands minus the dropped ones, wiring Claude Code to version folders.

**Requirements:** R5, R8, R26, R27, R28, R32, KTD2, KTD3, KTD16, KTD20.

**Dependencies:** U12, U13.

**Files:**
- `crates/gamebar/src/cli/{mod,args,skin,test_card}.rs`, `crates/gamebar/src/install/{mod,settings,shortpath,forwarder}.rs`
- `crates/gamebar/tests/cli.rs` (with a fixture forwarder); black-box cases from `test/install/{installer,test-card}.test.mjs`, `test/games/{skin-select,theme}.test.mjs`

**Approach:**
1. `install` copies the running binary into its install directory's version folder (KTD2, KTD3), test-runs it, writes the statusLine command (absolute path plus mode, 8.3 short form when the path has a space) and 11 exec-form hooks under the lock and write order of KTD2, records what it wrote, and keeps the first `.bak` (R27).
2. The forwarder argument runs the same install path once, locating the settings file(s) from the 3.x entries (KTD20).
3. `uninstall` stops the daemon, removes its wiring and its record where the record says it owns them, deletes the version folders whose last-used stamp is older than 30 days (KTD3), and prints the path of any folder it kept because a session may still run it.
4. Arguments keep 3.x's forms (`--x=value`, `-h`) minus `--preset`, `--keep-old` and `theme` (R32); `--version` is new.

**Test scenarios:**
- Covers AE5. A binary that cannot run leaves the settings file unchanged and prints one line.
- A path with a space is written as its 8.3 form; with no short name on a first install, `install` fails with one line and writes nothing.
- `install` never writes or lowers `refreshInterval` beyond 3.x's `--refresh` behaviour.
- Running `install` twice leaves one statusLine and one hook per event.
- A fixture forwarder wired in `settings.local.json` makes the binary rewire that file, and only that file, once.
- `uninstall` after `install` restores the user's other hooks and keys in their original order and leaves another install's directory alone.
- `theme` and `--preset` are rejected as unknown arguments.

**Verification:** a fresh machine wired by `install` draws on the next tick, and `uninstall` leaves no process, wiring or record of that install behind and no folder except those it printed as kept.

### PR9: Distribution

Waits on: PR8 (merge order only). Owner gates before merge: the platform packages' one-time bootstrap publish and trusted-publisher setup, the signing keys, the protected environment and the tag ruleset (Open Questions). Its only change to existing release wiring narrows `publish.yml`'s tag filter to `v3.*.*`, so a v4 tag never publishes the root package from master; it leaves the root `package.json` and `npm test` untouched, and its new workflows run only for `v4.*` tags (KTD19), so master stays releasable as 3.x.

### U17. Standalone installers and signed releases

**Goal:** a Node-free install on Windows and Linux from a signed, owner-approved GitHub release.

**Requirements:** R25, R30, KTD14, KTD19.

**Dependencies:** U15.

**Files:**
- `installers/{install.ps1.tmpl,install.sh.tmpl}` (kept minimal: detect platform, download, check the pinned SHA-256, run `install`), `crates/xtask/` `generate-installers` command that fills the templates with the release's sums
- `.github/workflows/release.yml` (build matrix, minisign signing in the protected environment, immutable release, generated installers with pinned SHA-256)
- `crates/gamebar/src/update/verify.rs` (signature, target and version verification with the embedded current and next keys)
- `RELEASING.md`

**Approach:** the release job runs only for owner-created `v4.*` tags and pauses for the owner's approval before signing; it alone publishes the binaries, signatures and installers, and the documented install command names a version-pinned installer URL; installers detect the platform, download, check the pinned SHA-256 and run `claude-game-bar install`.

**Test scenarios:**
- A binary with a valid signature from the current key verifies; one signed by the next key verifies too.
- A modified binary, an unknown key, a signature for another target, or a signed version not higher than the recorded one fails verification.
- The installer refuses a download whose SHA-256 differs from its pinned value.
- The installer on an unsupported architecture stops with one line.
- A tag outside `v4.*` produces no release and no installer.

**Verification:** a release candidate from a protected v4 pre-release tag installs on a clean Windows VM and a clean Pi without Node.

### U16. Platform npm packages and promotion

**Goal:** the three platform packages are built and published for v4 tags, and an npm install promotes a newer signed binary.

**Requirements:** R4, R26, R31, KTD13, KTD19.

**Dependencies:** U15, U17.

**Files:**
- `npm/{win32-x64,linux-x64,linux-arm64}/package.json` (`os`, `cpu`, `libc` where relevant; each package carries the binary and its detached signature)
- `.github/workflows/publish-platform.yml` (runs only for `v4.*` tags, after `release.yml` signs)
- `.github/workflows/publish.yml` (tag filter narrowed to `v3.*.*`)
- `crates/gamebar/src/install/promote.rs`, `crates/gamebar/tests/promote.rs`

**Approach:** `publish.yml` keeps publishing 3.x patches but stops matching v4 tags, so the root package is never published from master by a v4 tag before cutover. The daemon of an npm install verifies the packaged signature with its own keys before copying or running the packaged binary, then promotes it through KTD3's switch (KTD13). The root manifest change that makes `npm i -g` pull these packages lands at cutover (U18).

**Test scenarios:**
- A newer, validly signed packaged binary is promoted and the following tick runs it.
- An unsigned or altered binary in the package folder is never run or switched to.
- A binary replaced in the package folder after it was staged has no effect: only the verified staged copy is promoted.
- A packaged binary whose signed version is not higher than the current one is ignored.
- A `v4.*` tag does not trigger `publish.yml`; a `v3.*.*` tag still does.

**Verification:** a dry-run of the platform workflow produces three packages, each holding a binary whose signature verifies.

### PR10: Shadow run and cutover

Waits on: PR13 and PR14 (merge order only; PR14's ledger must be approved in its final state) and PR9 (needed before this group can start: the shadow run replays U2's captures from the owner's machines against binaries built and signed by PR9's release workflow). It stays a separate PR because its replay needs that real-world capture period to have run.

### U18. Shadow run and cutover

**Goal:** prove the Rust bar on real captured sessions, then remove Node and release 4.0.

**Requirements:** R3, R14, R26, R28, R33, R34, KTD15, KTD18, KTD19, KTD20.

**Dependencies:** U3, U16, U17, U21.

**Files:**
- `crates/gamebar/src/replay.rs`, `docs/measurements/shadow-run.md`
- `src/gamebar-client.sh`, `src/hook.js` (become one-release forwarders per KTD20)
- `package.json` (optionalDependencies pinned to exact versions, root `os`/`cpu` refusing other platforms, a small `bin` shim that only starts the CLI a user types), `.github/workflows/publish-platform.yml` (root publish job), `test/install/package-files.test.mjs` (becomes a check of the published package set)
- removal of the rest of `src/` (the game data moves to `games/`), `bin/cli.js`, every Node test file (ported cases already live in Rust), and every `scripts/*.mjs`; the only JavaScript left is the npm command shim, plus the hook forwarder for its one release
- `README.md`, `docs/architecture.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `RELEASING.md`, `.github/workflows/test.yml`, `.github/workflows/oneshot-cost.yml`

**Approach:**
1. Capture mode is switched on only in the owner's bars that are wired to a checkout (on Windows the repository's own project settings, on the Pi the global settings pointing at its clone), and only after those checkouts carry PR13's pins, so every capture names asset versions that carry the data forms. A bar running the npm 3.x install is not captured, so no 3.x release is needed. The replay rejects a capture naming an asset version without data forms.
2. Replay the sanitised captures with the inert switch and redirected runtime, user and config dirs; every difference is fixed or recorded.
3. Turn the 3.x client and hook paths into forwarders (R28); switch the root manifest to the platform packages, and add the root publish as the last job of `publish-platform.yml`, running only after its three platform packages for the same tag are on npm (`publish.yml` stays for `v3.*.*` patches until 3.x is retired); remove what the ledger retires; move game data to `games/`; switch CI to the Rust jobs alone.
4. Align the Cargo version, the root `package.json` version and the tag (KTD19), then release 4.0 through the release PR flow in `RELEASING.md`.

**Test scenarios:**
- Replaying a capture never touches the live runtime directory, user directory or settings (asserted by file timestamps before and after).
- A 3.x settings file still draws through the forwarders and is rewired on first use.
- After the rewire, a hook event sent through the 3.x forwarder lands in the journal once and leaves the in-package exe unopened.
- The root package is not published until all three platform packages for its tag are on npm.
- On a supported platform the installed root package finds its platform binary.
- Installing on macOS fails at npm's platform check and leaves an existing 3.x install untouched.
- CI fails when the Cargo version, the `package.json` version and the tag differ.
- A capture with a difference produces a report naming the case and the first differing byte.

**Verification:** the shadow-run document shows zero unexplained differences; #27 and #85 close with the release.

### PR11: Background auto-update

Waits on: PR9 (merge order only). It rides along and never holds the release (R3).

### U19. Background auto-update

**Goal:** standalone installs move to new signed releases on their own, never leaving Claude Code without a working binary.

**Requirements:** R29, R30, R31, KTD3, KTD14, KTD15.

**Dependencies:** U17.

**Files:** `crates/gamebar/src/update/{mod,check,apply,gc}.rs`, `crates/gamebar/tests/update.rs`.

**Approach:** the daemon of a standalone install checks the latest release at most daily with backoff when offline, downloads into a staging folder inside the owner-only install directory, verifies that staged copy's signature, target and higher version (KTD14), names the version folder from the signed version, self-checks and switches (KTD2, KTD3); `GAMEBAR_AUTO_UPDATE=0` turns it off; old folders retire per KTD3.

**Test scenarios:**
- Covers AE6. A new version that fails its self-check leaves the settings on the current folder and every running session working.
- A settings file whose statusLine another install has rewritten is not switched.
- With `GAMEBAR_AUTO_UPDATE=0`, no check is made.
- An npm or checkout install never checks for releases.
- A release offering a lower or equal signed version, or a binary signed for another target, is refused.
- A folder still run by a live session survives garbage collection; an unused one older than the previous version is deleted.

**Verification:** a staged release moves a standalone test install from N to N+1 while sessions tick, with no missed hook.

### PR12: Display mode and HUD pane

Waits on: PR8 (merge order only) and PR3 (needed before this group can start: the prototype must have passed, R24). It rides along and never holds the release (R3).

### U20. Display mode and HUD pane

**Goal:** a continuously animated HUD pane for the session in the same tab, where a split works.

**Requirements:** R19, R20, R21, R22, R23, R24.

**Dependencies:** U12, U13, U15, U5.

**Files:**
- `crates/gamebar/src/hud/{mod,render,tween}.rs`, `crates/gamebar/src/split.rs`, `crates/gamebar/src/cli/display.rs`
- `crates/gamebar/tests/hud.rs`; `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`

**Approach:**
1. The display-mode setting and its CLI command arrive here (R19).
2. On SessionStart with source `startup` in `split` mode, the hook probes tmux then Windows Terminal and splits, returning focus; resume, clear and compact never open a second pane.
3. The HUD binds to its tab (`TMUX_PANE` or `WT_SESSION`), subscribes to the daemon's state for the session drawn there, interpolates gauges between samples, and reports a heartbeat; it exits at SessionEnd or when the daemon says it is not current.
4. The heartbeat is a runtime file that the core's read snapshot includes, so the daemon's render and a self-rendering tick agree; the tick shows the game's one-row skin while it is fresh (R23).

**Test scenarios:**
- Covers AE3. With a fresh heartbeat for session A, A's tick draws the one-row skin and B's draws the full skin; with the heartbeat gone, A's next tick draws the full skin.
- Covers AE4. In GNOME Terminal without tmux no pane opens; in `statusline` mode inside tmux no pane opens.
- A Minecraft session drawn by the HUD shows the built-in one-row default game.
- Resume and /clear in the same tab do not open a second pane.
- A gauge moving from 40 % to 60 % between two samples passes through intermediate values on the HUD.

**Verification:** the prototype's checklist passes against the real implementation on Windows Terminal and tmux.

---

## Verification Contract

| Gate | Command or check | Applies to |
|---|---|---|
| Rust format and lint | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` | every PR from PR1 |
| Rust tests | `cargo test --workspace` on windows, linux x64 musl, linux arm64 musl | every PR from PR1 |
| Corpus parity | `cargo test -p gamebar-core --test corpus` (inert, all three targets) | script-free cases from PR4, all cases from PR5 |
| 3.x suite | `npm test` and `npm run test:e2e` | every PR until PR10 |
| Dual-engine black-box tests | the Rust black-box tests run once per engine (`node src/hook.js` and the binary) | PR6 onward until PR10 |
| Measurement gate | `docs/measurements/2026-12-measurement-gate.md` shows pass | before PR6 starts |
| Pane prototype | `docs/measurements/hud-pane-prototype.md` shows pass | before PR12 starts |
| Shadow run | `docs/measurements/shadow-run.md` shows zero unexplained differences | PR10 |
| Ledger review | second contributor's approval of the ledger's final state | before PR10 merges |
| Release | release PR flow in `RELEASING.md`, owner approval of the signing environment | PR10 |

---

## Definition of Done

- R3 holds: corpus parity on all three targets, no run-time node, npm, bash or PowerShell, the measurement gate passed, the platform checks of R13 passed or were designed around, the shadow run is clean, and the Node-free installer works on Windows and Linux.
- Every corpus divergence carries a recorded reason; no golden file was edited to make a test pass.
- The drop ledger is approved and the cutover removed everything it lists.
- `README.md`, `docs/architecture.md`, `CONTRIBUTING.md`, `CHANGELOG.md` and `RELEASING.md` describe 4.0.
- No abandoned experiment, probe code beyond U4's kept modules, or disabled test remains in the diff.
- Each unit's verification line holds; U19 and U20 hold or are moved to 4.x without blocking the release.

---

## Open Questions

**Owner gates (merge gates, not planning blockers)**

- Publish the three platform packages once by hand and configure trusted publishing for each before PR9 merges; approve each staged release with 2FA on npmjs.com.
- Create the minisign key pairs: store the current secret key in a protected environment that requires the owner's approval, keep the next secret key offline, add a repository ruleset that lets only the owner create tags, and set every workflow except the release job to read-only repository contents before PR9 merges.
- If U4 shows Smart App Control or Defender blocking the unsigned binary, apply to SignPath Foundation for Authenticode signing before PR9 merges.

**Deferred to implementation**

- The p95 tick threshold and the prototype's pass threshold, written down in U4 and U5 before measuring.
- The exact data syntax for scripts and conversation lines, settled while U9 converts the three programs.
- The HUD frame rate, settled in U20 against the prototype's results.
- Whether the emoji-font installer and LLMLingua forwarding survive, decided line by line in U3's ledger.

**From the plan review (open, 07.12.2026)**

Owner decision:
- 3.x patch window. Between PR5 (skins read scripts as data) and PR13 (asset pins carrying the data forms) a 3.x patch that touches game assets cannot ship, because an installed 3.x bar fetches assets only by pin. Recommendation: accept this short window as an exception to R34 and merge PR13 right after PR5. If unchanged: a 3.x asset fix found in that window waits for PR13.

Proposed fixes (one reviewer only, not applied):
- U11: retire a daemon only when the daemon itself is no longer the current version, not when any newer install exists.
- U12/U18: measure the p95 tick again with the finished tick before cutover, not only U4's prototype numbers.
- U20: the next tick checks the HUD heartbeat's process is alive before trusting it, so R23's recovery does not wait on a stale heartbeat.

Notes:
- The signing environment's deployment rule should allow only `v4.*` tags.
- The install id needs a per-user salt, and an empty step-aside marker must count as absent.
- A 3.x render change after harvest means the corpus is harvested again before PR10.
- The capture size cap means "every frame" in U2 holds only until the cap.
- Residual risk: rustls with the platform verifier may still fail on networks that inspect TLS with a private root; U14 and U19 report it as a fetch failure, not as corruption.
