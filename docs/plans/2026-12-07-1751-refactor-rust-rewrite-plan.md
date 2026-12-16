---
title: claude-game-bar 4.0 Rust Rewrite - Plan
type: refactor
date: 2026-12-07
topic: rust-rewrite
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
deepened: 2026-12-07
updated: 2026-12-16
---

# claude-game-bar 4.0 Rust Rewrite - Plan

## Goal Capsule

- **Objective:** On Windows Terminal and Linux, the game bar draws under the prompt exactly what 3.x draws within the rows Claude Code grants there, starts none of its own Node.js or bash processes at run time, installs without Node.js, and no longer goes offline after a quiet spell. On Windows no Git Bash wrapper starts once a second for the bar where no settings file names the `tick`; every session whose settings name it, which `install` writes for a skin that puts its rows under the prompt on the statusLine command, still pays that start (R42, 16.12.2026). Continuously animated surfaces beyond the status line become possible.
- **Means:** one rewrite of the whole project in Rust, released as 4.0, planned as one plan and delivered as many small branches (KTD1); a thin Claude Code mod draws the bar from the Rust daemon in place of the statusLine command (KTD21). Superseded in part 16.12.2026: the statusLine command stays as a second render target for bars that need more than 5 rows under the prompt (R42), each skin declares where its parts go (R43), and the layers exchange live data in memory (R44).
- **Product authority:** the owner's decisions recorded in Key Decisions win over everything else; the KTDs win on mechanism within them; units override neither. The second contributor reviews the drop ledger (R33) before cutover.
- **Execution profile:** seventeen pull requests on the protected master branch (16.12.2026: PR16 and PR17 added), grouped in Implementation Units; 3.x keeps shipping patch releases from master until the cutover PR (R34).
- **Stop conditions:** stop and return to the owner when any of the three scripts cannot become data (R17 then pulls Luau into 4.0), when endpoint protection or an organization's policy blocks a behaviour R13 or R36 needs, when the mod API refuses something R36 or R37 rests on, or when the shadow run (R14) shows a difference nobody can explain.
- **Who finishes:** an implementing agent builds and reviews each PR; the owner performs the one-time release setup listed in Open Questions and approves each signed release (R30).
- **Open blockers:** none for planning. The owner's fallback decision for hosts without a mod (Open Questions) is needed before U15 starts. Decided 16.12.2026: the statusLine command stays as a render target (Key Decisions, R42); the plugin release gate, the unattended plugin install and version-folder collection are decided too (Open Questions).

---

## Product Contract

### Summary

4.0 replaces the Node.js render daemon, the bash statusLine client, the Node hooks and the npm-driven asset installer with one Rust binary that runs in daemon, hook and mod-bridge modes, and with a thin Claude Code mod that draws the bar under the prompt. The release ships when the Rust bar, drawn by the mod, matches 3.x byte for byte within the rows the status line grants, and installs without Node. The mod surfaces beyond the status line and automatic updates join 4.0 if they are ready in time, otherwise a 4.x release. (16.12.2026, later: a bar that needs more than 5 rows under the prompt draws them through the statusLine command instead, which 4.0 keeps as a render target, R42.)

### Problem Frame

Most of 3.x's process machinery exists because Node starts too slowly for a 1 s statusLine tick: a bash client sourced into Claude Code's shell, a render daemon kept alive by hooks, a frame-file protocol with slots, deadlines and grey copies, and an idle exit that leaves the bar offline after a quiet spell (#85). Every hook event starts Node, including PreToolUse on every tool call (#27).

On Windows, Claude Code runs the statusLine through Git Bash. Wrappers accumulate, and fork errors (`add_item errno 1`) have frozen every bar at once for hours (23.11.2026). A reaper of stale Git Bash wrappers keeps this in check, but the stack stays fragile.

The stack also limits reach. Another statusline author passed on the project because it needs Node.js, Git Bash and a background daemon. When this plan was written, nothing outside the statusLine command existed to draw on, so the smooth "Warcraft 3 bar" animation the owner wants was impossible: a statusLine frame appears only when Claude Code reruns the command, once a second. Claude Code's mod API (#154) has since opened surfaces a plugin draws on directly.

### Key Decisions

- **Rust, not C++.** Rust wins on one build for all targets, dependencies, memory safety in host code that parses untrusted input, and test tooling for the corpus; C++ wins only on direct Luau embedding and an ImGui overlay, neither central to 4.0. (session-settled: user-approved — chosen over C++: the comparison in the ideation was shown and the owner kept Rust)
- **As few programming languages as possible: Rust, plus Luau for skin scripts only if data cannot express them.** Tooling, tests, measurement, release helpers and CI logic are Rust (an `xtask` crate for helpers); CI workflow files hold one-line commands only. Three permanent exceptions: the bootstrap installers, PowerShell on Windows and POSIX sh on Linux, because a fresh machine has nothing else and a browser-downloaded unsigned exe carries the Mark of the Web that Smart App Control blocks; the npm root package's command shim in JavaScript, because npm exposes a command only from the directly installed package while the binary sits in a platform package; and the Claude Code mod in TypeScript, as a thin shim that mounts the drawing, pumps frames and forwards session data, because the mod API is TypeScript only, while all rendering stays in Rust. JavaScript that must run inside 3.x (the recorder, harvest, sanitiser, width export and the one-release forwarders) leaves with 3.x. Data formats (TOML, JSON, YAML, Markdown) do not count. Governs R25, R26, R34, R36. (session-settled: user-directed — the owner set the language rule on 07.12.2026; the installer and npm exceptions user-approved on 07.12.2026 over dropping the installer scripts and over dropping the npm channel or its command)
- **TypeScript is allowed for the mod shim only.** The owner, 16.12.2026 (translated): "I have nothing against TypeScript as a third language; if it is a condition of rendering, we have no other choice." The shim renders nothing; a rendering need found in TypeScript goes to Rust. Governs R36. (session-settled: user-directed — chosen over keeping the language rule without a third exception, which would rule out the mod: the mod API is TypeScript only)
- **One unified rewrite.** One analysis and one plan cover everything; delivery is many small branches. Governs R34, R35. (session-settled: user-directed — chosen over an incremental strangler: the owner wants one plan, not a sequence of separately decided steps)
- **Targets are Windows Terminal and Linux terminals only.** Binaries for win-x64, linux-x64 and linux-arm64 (the owner's Raspberry Pi 5). Governs R1, R26, R33. (session-settled: user-approved — chosen over keeping macOS: the bar runs on the owner's Windows box and the Pi, and a third platform adds a build target and CI job nobody uses)
- **The resident daemon stays.** Several sessions run at once and share the rate-limit pool, git and system metrics, which are measured once. Governs R6, R7, R9. (session-settled: user-directed — chosen over a daemon-less single-process render: shared metrics must not be measured per session)
- **A Claude Code mod replaces the statusLine command (option A on #154).** In 4.0 the mod draws the bar under the prompt through the StatusLine render site, fed by the Rust daemon; the owner accepted the 5-row limit there, with the reservation that a WC3-style HUD needs design work across the band above the prompt and the status line. Anything taller than 5 rows goes to the band above the prompt, the pane or the underlay: the statusLine command's output escapes the 5-row cut only as the site's whole, unchanged answer, so command rows and mod rows cannot share the rows under the prompt beyond 5 (prototype, owner-verified 16.12.2026). Governs R1, R3, R5, R6, R22-R24, R36-R41. (session-settled: user-approved — chosen over option B, keeping the statusLine command at 6 rows and 1 fps with the mod as an optional extra: the mod removes the per-second shell tick and redraws up to about 11 times a second, at the cost of the 5-row limit; the tradeoffs were shown with the prototype's results and the owner chose A on 16.12.2026) Superseded in part 16.12.2026 by the owner's later decision "The statusLine command stays as a render target" below: the mod is required and draws every bar's surfaces beyond the status line, and the statusLine command stays as the render target for bars that need more than 5 rows under the prompt.
- **No bash and no pwsh in the tick.** Superseded 16.12.2026 by the mod decision above: 4.0 writes no statusLine command, and the mod starts the bridge child by argv with no shell (KTD21). The intent stands: no shell and no second runtime between Claude Code and the binary. Former text: the statusLine command is the bare binary path plus a mode (session-settled: user-directed — chosen over a bash client and over routing through pwsh: pwsh adds a second runtime start on top of the shell Claude Code already picks). Restored 16.12.2026 for the statusLine path by the decision "The statusLine command stays as a render target" below: where `install` writes a statusLine command, it is again the bare binary path plus a mode, `tick` (R5, R42).
- **refreshInterval stays at 1 s.** Smoothness comes from a surface outside the statusLine command, never from a faster tick. With the mod, 4.0 neither writes nor needs a statusLine command, so it never touches `refreshInterval`; superseded in part 16.12.2026 by the statusLine render target below: where a skin puts its rows under the prompt on the statusLine command (R42), `install` writes `refreshInterval` 1 together with that command, as 3.x does by default, and removes both together; the StatusLine render site's own redraws (up to about 11 a second) are not a statusLine tick. Governs R5. (session-settled: user-directed — chosen over lowering the interval: refused repeatedly)
- **Display mode is a setting, default `statusline`.** Superseded 16.12.2026 by the mod decision above: there is no `statusline`/`split` setting and no terminal split; surfaces beyond the status line are mod surfaces (R22-R24). Former text: `split` opened the HUD only where a split really works, governing R19-R21 (session-settled: user-directed — chosen over an always-on or never-on pane: the simple bar stays the first experience). That intent carries over: the bar under the prompt stays the first experience.
- **Release gate is parity plus the Node-free installer.** The mod surfaces beyond the status line (formerly the HUD pane) and automatic updates ride along when ready and never hold the release. Superseded in part 16.12.2026 by the mod decision above: parity "in statusline mode" became parity under the mod within the rows the StatusLine grants (R1, R37). Later the same day R3 added the statusLine path (R42) and the placements it rests on (R43) to the gate, reading the owner's "stays in 4.0" as a supported 4.0 path; the in-memory work (R44) and the trace mode (R45) do not hold the release. Governs R3, R24, R29. (session-settled: user-approved — chosen over making the HUD mandatory for 4.0 and over parity-only: the MSYS fix should not wait on the uncertain part)
- **Animation as data first, Luau later.** If the existing scripts (two skin scripts and the Minecraft conversation library) convert to data, 4.0 ships with no script VM and Luau arrives in 4.x behind the script interface. Governs R17, R18. (session-settled: user-approved — chosen over Luau in 4.0: keeps the language choice off the 4.0 critical path; Luau remains the leading candidate) The conversion is done (PR5); the owner reaffirmed on 16.12.2026 that Luau stays planned for 4.x, which the WC3-style animation will need. The mod's Raster surfaces now give that animation somewhere to run at 30-60 frames a second (PR12); the Luau library is not chosen.
- **Pre-3.x compatibility is dropped with no migration and no detection.** Governs R32. (session-settled: user-directed — chosen over a one-time migration by `install` and over warnings in `doctor`/`install` or the bar: 4.0 is a major release and carries none of it)
- **Install fully without Node, next to npm.** Governs R25, R26. (session-settled: user-directed — chosen over npm only and over npm plus bare release binaries: answers the outside objection that the bar needs Node)
- **Standalone installs update automatically in the background.** Governs R29-R31. (session-settled: user-directed — chosen over an `update` command with a notice in the bar and over a command with no version check)
- **If the measurement shows the native tick adds to the MSYS flood, keep the native tick.** Superseded 16.12.2026 by the mod decision above: 4.0 has no per-second statusLine tick, so the per-tick Windows cost this decision weighed no longer arises. The gate ran first (11.12.2026; the owner accepted the Windows result on 15.12.2026, `docs/measurements/2026-12-measurement-gate.md`) and stands as a record. Former text: the reaper carries the load; only fork errors that persist with the reaper go back to the owner, governing R12 (session-settled: user-approved — chosen over a bash-builtins client on Windows and over stopping the rewrite). Restored 16.12.2026 for the statusLine path (R42): a bar that uses it runs the native tick once a second again, and the accepted soak, which measured exactly that tick against a resident daemon, covers it.
- **The first HUD shows only the session in its own tab.** Party frames for every session come later. A mod draws only the session it runs in, so the mod surfaces keep this. Governs R22, R23. (session-settled: user-approved — chosen over party frames and over a free-floating observer of all sessions)
- **On Windows, 4.0 promises only what it changes.** The bar's own processes, the idle exit and hook supervision go. Superseded in part 16.12.2026 by the mod decision above: with no statusLine command, Claude Code no longer starts a Git Bash wrapper for the bar each second, so 4.0 now changes that too. Superseded in part 16.12.2026 by the statusLine render target below: a bar whose skin puts its rows under the prompt on the statusLine command still has Claude Code start a Git Bash wrapper each second on Windows, in every session whose settings name the `tick`, with the reaper keeping it in check as in 3.x; only sessions whose settings name no `tick` are free of it. Git Bash started by other tools' shell-form hooks stays outside the bar's control, so a freeze-free workday is still not a 4.0 claim. Former text: the Git Bash wrapper Claude Code starts per tick stays, governing R12 (session-settled: user-approved — chosen over promising a freeze-free Windows workday: the rewrite does not touch the wrapper behind the 23.11.2026 freeze).
- **Only the owner can release a binary that installs itself.** Governs R30. (session-settled: user-approved — chosen over signing whatever a pushed tag triggers: automatic updates turn every signed release into code running on every standalone install)
- **The display-mode setting ships with the HUD.** Superseded 16.12.2026 by the mod decision above, together with the display-mode setting itself. Former text: a 4.0 without the HUD has no display-mode setting rather than a `split` value that does nothing, governing R19 (session-settled: user-approved — chosen over shipping `split` as a no-op until the HUD lands).
- **The HUD reads state from the daemon.** The mod surfaces, the status line among them, read state from the daemon through the bridge (KTD21). The ideation's published per-session state stream, meant for surfaces without a daemon, is dropped because the daemon stays. Governs R22, R33, R36.
- **The statusLine command stays as a render target.** The owner, 16.12.2026 (translated): "I agree, only with mods. But I would not abandon the statusline; I would keep it as a backup for game bars that are fine with one-second refreshes but need more than 5 rows under the prompt." 4.0 requires a Claude Code with mods, and `install` installs the mod for every bar. The statusLine command stays in 4.0 as a supported render target, not only a fallback: a skin that needs more than 5 rows under the prompt at the 1 s refresh draws them through `claude-game-bar tick`, passed through uncut, and can still use the mod's band above the prompt, the pane and the underlay, while the mod's StatusLine hook passes the command's output through unchanged (`next(e)`). One combination is impossible (prototype): mod rows and command rows sharing the rows under the prompt beyond `maxRows`. On Windows every session whose settings name the `tick` still pays Claude Code's per-second Git Bash start, even one whose skin the mod draws alone; where no settings file names it, none does. An older Claude Code without mods is not supported and stays on 3.x. This answers the fallback question as its option (2) in a stronger form (Open Questions). Governs R5, R28, R41, R42. (session-settled: user-directed — chosen over requiring a mod for every bar and dropping the statusLine command: some bars need more than 5 rows under the prompt and are fine at one refresh a second)
- **Each skin declares placements for its parts.** The owner, 16.12.2026 (translated): "A new format for defining bars will be needed: something below, something above, something statusline, something mod. We want to cover all the options." A skin names which placements its parts use, from five: under the prompt through the mod (the StatusLine site, up to `maxRows`, about 11 redraws a second, text only); under the prompt through the statusLine command (uncut rows, 1 Hz); above the prompt (the AbovePrompt band, Raster, 30-60 frames a second); the pane; the underlay. The rows under the prompt are either mod rows (5 at most) or command rows (uncut), never both beyond 5. This settles the layout of the 5-row reservation in principle; the concrete WC3-style layout is designed with that skin. Governs R15, R24, R43. (session-settled: user-directed — chosen over one fixed layout for the 5-row reservation: every placement the host offers stays open to a skin)
- **The plugin install may ask for input.** The owner, 16.12.2026 (translated): "OK. Let it ask." `install` adds the marketplace first; when `claude plugin install` still asks for input, `install` wires the binary and the hooks, keeps the statusLine command, prints the one `claude plugin install` line for the user, and finishes the mod wiring on the next `install`. This narrowly relaxes R27's all-or-nothing install for that one case. Governs R27, R40. (session-settled: user-approved — chosen over stopping `install` whenever the plugin install asks for input, which would leave a fresh machine without the mod)
- **Only the owner releases the plugin.** The marketplace entry pins the plugin to the owner-created release tag, never to master, so a mod change reaches users only with a release the owner makes, as the binaries do; the marketplace file is created in U17 so the release-candidate checks can use it. CODEOWNERS entries and a required code-owner review for `mod/` were considered and not built. Governs R30, R40. (session-settled: user-approved — chosen over serving the plugin from master between releases: the shim is code that installs itself and starts programs in every terminal session)
- **No time-based collection of version folders.** The owner, 16.12.2026 (translated): "Fine. Until now I saw heaps of small files in some temp folders. That approach can really hammer the hard disk." There are no last-used stamps and no 30-day deletion: a version folder is removed only by `install` or `uninstall`, or by the collect that keeps the folders the install record names and those a recorded settings file still runs (KTD3). Governs R7, R29. (session-settled: user-directed — chosen over last-used stamps refreshed by every hook run and a 30-day collection: a file-system touch on the hottest path, and a collection bug that deletes a hook target blocks every tool)
- **Layers talk in memory, not through files.** The owner, 16.12.2026 (translated): "If a daemon runs that keeps the measured values in memory, next to it run the games that read from the daemon and keep their own set of values (per session), and next to that runs a thin TS client that draws what the session code gives it, then it is probably fine. If the layers could communicate without files on disk, that would be best." The daemon keeps measured values in memory; each session's game state lives in the daemon's session state; hooks hand their events to the daemon over the owner-only IPC instead of appending journal files; the bridge and the shim get frames in memory. Files remain only where persistence is the point: the install record, the settings, the asset cache, and the few files KTD26 lists. A daemon restart persists no measured values; the owner, 16.12.2026 (translated): "The cost suits me. A restarted daemon reads the values again. A short outage can appear, but the values soon catch up." Governs R8, R44. (session-settled: user-directed — chosen over 3.x's state and journal files in the runtime directory: many small files written every second wear the disk, most visibly on Windows, and a short gap in the bar after a daemon restart is accepted)
- **Bundled DOOM goes through the mod, at 5 rows, with no statusLine command.** The owner, 16.12.2026 (translated): "Let's try the 5-row variant without bash, and we'll see how it does." DOOM's default skin draws under the prompt through the mod (its 5-row variant, R38), so a DOOM user's settings name no `tick` and pay no per-second Git Bash start on Windows. The 6-row bar is not offered through the statusLine command in 4.0; whether it comes back as an option is decided after the 5-row variant has been used. Governs R38, R43. (session-settled: user-directed — chosen over keeping DOOM's 6-row bar on the statusLine command at 1 Hz: the mod path drops the per-second shell start and animates up to about 11 times a second)
- **A trace mode for debugging.** The owner, 16.12.2026 (translated): "For debugging and tuning I would like a variant that lets me watch what is read and how it is interpreted: some parameter I switch the tracing on with, then switch it off again, and clear the results." And: "The trace may also be recorded to disk, so I can analyse it afterwards, or send it off for analysis." Governs R45. (session-settled: user-directed — chosen over reading the bar's state files by hand, which the in-memory direction removes)

### Requirements

**Parity and release gate**

- R1. 4.0 renders every 3.x game and skin byte-identically to 3.x for every conformance-corpus case, at the case's width and row budget, on win-x64, linux-x64 and linux-arm64; each intentional divergence carries a recorded reason. The corpus covers row budgets 1 to 5, the rows the mod's status line can grant (R37). Superseded 16.12.2026 by the mod decision: the former "in statusline mode" (parity of the statusLine command's output, which escapes any row cut); parity is now at the width and row budget the StatusLine site grants. (16.12.2026, later: a skin on the statusLine path (R42) draws uncut at 3.x's own row budget, `GAMEBAR_MAX_ROWS` or else a third of `LINES`, as 3.x's statusline mode did, so on that path parity is again parity of the command's output, at budgets above 5 included.)
- R2. The conformance corpus is harvested from 3.x before any port: each case holds session JSON, forwarded env, journal, `now`, skin and width, everything the 3.x render reads from outside, and script state before and after the tick; real-session fixtures are sanitised before they enter the repo.
- R3. 4.0 is released when R1, R4, R13, R14, R25, R36-R39, R42 and R43 hold (16.12.2026, later: R42 and R43 joined, because the statusLine path is a supported 4.0 render target and rests on the placements; R44 and R45 do not hold the release); the mod surfaces beyond the status line (R24) and automatic updates (R29) do not hold the release. (16.12.2026: R12 left the release gate because the gate it states has run and the tick it measured is gone.)
- R4. No run-time path in 4.0 starts node, npm, bash or pwsh: not the mod's bridge, not a hook, not the daemon, not asset fetching, except the one-release 3.x forwarders (R28). The mod's TypeScript runs inside Claude Code's own engine, which provides no Node, so it starts none.

**Daemon, bridge and hooks**

- R5. Superseded 16.12.2026 by the mod decision (Key Decisions): 4.0 writes no statusLine command; `install` wires the mod (R40) and removes a statusLine command that it or 3.x wrote, and never writes `refreshInterval`. Former text: the statusLine command was the absolute binary path plus a mode, with no spaces and no quotes, written in its 8.3 short form when the path holds a space, and the previous wiring was kept where no short form exists. Superseded in part 16.12.2026 by the statusLine render target (Key Decisions, R42): `install` writes a statusLine command when the chosen skin puts its rows under the prompt on it (R43), and then as the former text says, the absolute binary path plus `tick`, in its 8.3 short form when the path holds a space, with `refreshInterval` 1 as 3.x writes it; otherwise it wires the mod alone as above.
- R6. One resident daemon per install serves all sessions and measures shared metrics once; when no daemon answers, the bridge (R36) starts a detached daemon and, if none answers within a bound, draws a frame of its own so the status line is never left blank. There is no idle exit and no supervision from hooks. The daemon's endpoint, the journals and the runtime state are reachable only by the operating-system user running the install, and the bridge checks that the daemon runs as that user before sending session data or using its answer.
- R7. The bridge and the daemon exchange versions on connect; a daemon that is not the install's current version answers once and exits so the current one starts, and every binary runs from a version-named folder that no install or update ever overwrites. Those folders are created owner-only (an owner-only access list on Windows, mode 0700 on Linux), and their owner and the absence of write access for others are checked before any version switch or daemon start; a failed check stops the switch or the start, never a frame or a hook.
- R8. Hooks run the binary directly, without a shell, for the same 11 events 3.x registers; each appends one journal line, runs only the session jobs R10 assigns to the hook, and exits 0 even on internal failure. (16.12.2026, later: under R44 a hook hands its event to the daemon over the owner-only IPC and appends the journal line only when no daemon answers, U13, U24.)
- R9. On Windows the reaper of stale Git Bash statusLine wrappers keeps running, now inside the daemon, and `GAMEBAR_MSYS_REAP=0` still disables it.
- R10. Every job the 3.x hook does (telling two installs apart, sweeping dead session files, SessionEnd cleanup, git and MSYS snapshots) has a 4.0 owner or a drop-ledger entry (R33).

**Measurement gate and shadow run**

- R11. Before the tick is built, a measurement under Git Bash on Windows, and on the Pi, compares the 3.x client with a native tick against a resident daemon: p95 tick wall time, live MSYS process count and fork errors, over a soak of several hours with at least three concurrent sessions, with thresholds written down before measuring. Done: the soak ran on 11.12.2026 and the owner accepted the Windows result on 15.12.2026 (`docs/measurements/2026-12-measurement-gate.md`). Superseded 16.12.2026 as a gate by the mod decision: 4.0 has no per-second statusLine tick, so the per-tick Windows cost it measured no longer arises and it gates no later work. (16.12.2026, later: the statusLine path (R42) brings the native tick back for the bars that use it; the accepted soak measured that tick and stands as its evidence.)
- R12. The gate passes with zero fork errors and zero frozen bars during the soak with the reaper on; the process count is recorded but does not decide. The result is read as a no-regression check against the 3.x arm of the same soak, not as proof that Claude Code's Git Bash flood is gone. Fork errors that persist with the reaper go back to the owner instead of switching the tick to bash. Superseded 16.12.2026 together with R11; the recorded result stands.
- R13. Before cutover, checks on Windows and the Pi verify that a daemon started detached by the bridge survives Claude Code ending the bridge child (a reload, an update, an unload, the session's end) without holding the bridge's output open, and that Windows endpoint protection on a managed Windows 11 Enterprise machine allows the binary to run from a version-named folder under the user directory, start detached, and have the settings switched to a newer folder while bridges and hooks keep running (R26). Behaviour the platform or an organization's policy blocks is designed around, never bypassed. (PR2 already checked the spawn loop and Defender, 11.12.2026.)
- R14. Before cutover, a 3.x capture mode, off by default and switched on only on the owner's Windows box and the Pi, records for every rendered frame the payload, `now` and the live reads R2 lists; the Rust renderer replays those records from a read-only snapshot in its own `GAMEBAR_RUNTIME_DIR` that never touches the live runtime directory (#124); cutover needs zero unexplained byte differences. In the same period the 4.0 mod runs beside the 3.x command in a mode that draws nothing and records the payload it composes (KTD22), so each composed payload is compared with the 3.x payload of the same moment.

**Games, skins and scripts**

- R15. Games stay data: `game.toml` and the skin TOML keep their format apart from the dropped pre-3.x content (R32), and assets stay separate packages pinned by version and sha512 integrity. (16.12.2026: superseded in part by R43: the skin TOML gains placements; a skin without them keeps its 3.x meaning.)
- R16. The binary fetches a pinned asset package from the npm registry over HTTPS and verifies its sha512 itself.
- R17. All three JavaScript programs the 3.x script pass runs (`mugshot.js`, `hotbar-highlight.js` and the Minecraft conversation library `conversations/minecraft.js`) are first expressed as data with hash and state primitives that keep their output bit-exact; if all three convert, 4.0 ships no script VM, and if any does not, Luau enters 4.0 behind the script interface (R18).
- R18. Any skin scripting sits behind one narrow interface (input in, parameters and state out) with a per-call time budget, so the engine can be swapped without touching games.

**Surfaces beyond the status line**

- R19. Superseded 16.12.2026 by the mod decision: there is no display-mode setting. Former text: a setting with the values `statusline` (default) and `split`, with a CLI command next to `skin`, shipped together with the HUD pane.
- R20. Nothing in 4.0 splits the terminal. (16.12.2026: formerly limited to `statusline` mode; with no `split` mode it holds always.)
- R21. Superseded 16.12.2026 by the mod decision: no hook opens a pane. Former text: in `split` mode the SessionStart hook opened a HUD pane only where a split works (tmux first, then Windows Terminal) and returned focus to Claude Code.
- R22. The mod surfaces beyond the status line (the band above the prompt, the pane, the underlay) may animate continuously between samples, draw only the session the mod runs in with that session's skin, and read their state from the daemon.
- R23. While a mod surface beyond the status line draws a session's full skin, that session's status line shows its game's one-row skin (DOOM: `doom-line`), or the built-in one-row default game when its game has none, and every other session keeps its full skin; when that surface closes for any reason, the next frame draws the full skin again.
- R24. The mod surfaces beyond the status line ship in 4.0 only if their layout for the 5-row reservation (what goes in the band above the prompt and what in the status line) is settled with the owner and they pass a pre-written threshold on Windows Terminal and the Pi; otherwise they ship in 4.x. (16.12.2026: replaces the throwaway terminal-split prototype, which the mod prototype superseded. Later the same day the owner settled the layout in principle as placements, R43; each skin's concrete layout, the WC3-style one first, is designed with that skin.)

**Installation and updates**

- R25. On Windows (PowerShell) and Linux (sh), an install script with no Node dependency downloads the platform binary from the GitHub release, verifies it (R30) and runs `claude-game-bar install`.
- R26. `npm i -g claude-game-bar` keeps working and delivers the platform binary for win-x64, linux-x64 or linux-arm64, after which nothing Claude Code runs (the mod's bridge, the `tick` where a skin uses it, hooks, daemon) starts Node; only the npm command shim does, when a user types `claude-game-bar` from an npm install. `install` wires the mod's bridge, the hooks and any `tick` command (R42) to a version-named folder outside the npm package, and a newer version reaches the settings only by one atomic switch to a new folder (R29), so an npm upgrade never replaces a file a tick or hook is running.
- R27. `install` runs the binary once before rewiring settings; if that run fails it keeps the previous wiring, prints one actionable line, and in every case keeps the `.bak` copy of the settings file. (16.12.2026, owner-approved, one narrow exception: when `claude plugin install` asks for input, `install` wires the binary and the hooks, keeps the statusLine command, prints the one `claude plugin install` line, and finishes the mod wiring on its next run, U15.)
- R28. For one release, the 3.x client and hook paths stay as forwarders to the binary, so a 3.x settings file keeps working until `install` rewires it; moving an npm install to 4.0 takes an explicit `@latest`. A binary reached through a forwarder rewires the settings once through R27's path, so no settings file still names a forwarder when the next major deletes them. What the 3.x statusLine forwarder draws during that release follows the owner's fallback decision (Open Questions). Decided 16.12.2026: it runs the 4.0 `tick` (R42, KTD20), so a 3.x settings file keeps drawing the bar until `install` rewires it.
- R29. A standalone install updates itself in the background: the daemon checks for a release, downloads and verifies it into a new version-named folder, self-checks it, and only then switches the settings to it in one atomic write; a failed check never switches, and the bridge and hook targets are never missing, because a missing hook binary blocks every Claude Code tool.
- R30. Release binaries and install scripts come only from a release job in a protected environment that needs the owner's approval for each run and runs only for tags the owner created; a fresh install trusts the release that job published, and the updater and npm promotion accept only that job's detached signature, which is separate from Authenticode. (16.12.2026, owner-approved: the plugin's TypeScript shim is code that installs itself and starts programs in every terminal session, so it falls under the same owner-only rule: the marketplace entry pins it to the owner-created release tag, never to master, KTD14, U17.)
- R31. Automatic updates can be turned off with a setting; npm installs and repository checkouts never update themselves.

**Dropped compatibility**

- R32. 4.0 neither reads nor detects nor mentions pre-3.x compatibility: `DOOMBAR_*` names, `MUGSHOT_STATE` and `mugshot_` files, the `claude-doom-statusbar` takeover and `--keep-old`, the doombar shim, 2.x skin names and `[legacy]` aliases, `--preset`, and the `theme` command alias.
- R33. A drop ledger lists everything 3.x does that 4.0 does not carry, each with its reason, and the second contributor reviews it before cutover.

**Delivery**

- R34. The rewrite lands as small pull requests on the protected master branch: Rust grows next to Node, 3.x keeps receiving patch releases until cutover, and the 4.0 release removes the Node code together with the tests of the plumbing it deletes.
- R35. Three branches that change no behaviour open the work, before any port branch: the corpus (R2), the measurement (R11-R13) and the drop ledger (R33); the pane prototype (R24) runs alongside the port and only has to pass before the first HUD branch. (16.12.2026: the mod prototype took the pane prototype's place, PR3.)

**Mod client**

- R36. In a terminal session, a Claude Code mod draws the bar under the prompt in the StatusLine render site, from frames the resident daemon renders and a bridge child of the Rust binary relays; the mod's TypeScript renders nothing.
- R37. Every frame the mod draws is the core's render at the columns and the `maxRows` the StatusLine grants, so R1's parity at row budgets up to 5 is parity under the mod, and nothing the bar draws is cut by the site, a warning included.
- R38. Every bundled skin keeps its essential parts within 5 rows: DOOM gains a 5-row variant whose mugshot spans all 5 rows, and Minecraft is checked at 5 rows.
- R39. Every payload field the 3.x render reads has a 4.0 source under the mod (a mod session call, the hook journal or the daemon's git snapshot) or a drop-ledger entry (R33); a metric without a source is left out, never shown stale or zeroed. (16.12.2026, later: the hook journal's events reach the daemon over IPC, R44; on the statusLine path the `tick` brings Claude Code's own payload, whose fields meet the composed payload as U12 settles.)
- R40. The mod is a Claude Code plugin installed from the project's own marketplace (`/plugin install`, or `claude plugin install` from a shell) and loaded with `--plugin-dir` during development; `install` wires it to the install's current version folder, so a version switch stays one settings write.
- R41. The mod states the lowest Claude Code version it runs on; where no mod can run, the bar follows the owner's fallback decision (Open Questions). Decided 16.12.2026: 4.0 needs a Claude Code with mods; an older one is not supported and stays on 3.x. A settings file that names the `tick` (R42) would still draw that skin's rows under the prompt there, which 4.0 does not promise.

**Render targets, placements and live data (16.12.2026)**

- R42. The statusLine command stays a 4.0 render target. When the chosen skin puts its rows under the prompt on it (R43), `install` writes `claude-game-bar tick` as the absolute binary path plus the mode (8.3 short form when the path holds a space) with `refreshInterval` 1, and the tick, a one-shot client of the daemon's `render` kind, prints those rows uncut at 3.x's row budget; the mod's StatusLine hook then passes that output through unchanged (`next(e)`) and adds no row there, and the mod draws the skin's other placements. On Windows Claude Code starts that command through Git Bash once a second in every session whose settings name it, including a session whose own skin the mod draws alone, so those sessions keep that cost and the reaper its work (R9); where no settings file names the `tick`, neither remains. A tick for a session whose skin does not use this path prints nothing, and the mod draws that session's rows.
- R43. Each skin declares which placements its parts use, from five: under the prompt through the mod (the StatusLine site, at most `maxRows` and never more than 5 rows, about 11 redraws a second, text only), under the prompt through the statusLine command (uncut rows, 1 Hz, R42), above the prompt (the AbovePrompt band, Raster, 30-60 frames a second), the pane, and the underlay. A skin uses at most one of the two under-prompt placements. A skin that declares none keeps its 3.x meaning: its whole tree under the prompt through the mod. The Raster placements ship as R24 says.
- R44. Live data moves between the layers in memory: the daemon keeps measured values and each session's game state in memory, hooks hand it their events over the owner-only IPC and append a journal line only when no daemon answers, and the bridge and the shim receive frames over their streams. Files on disk remain only where persistence is the point (KTD26). A daemon restart persists no measured values: the daemon measures them again, and a short gap in the bar is accepted.
- R45. A trace mode, off by default and costing nothing while off, shows what the daemon reads and how it interprets it: `claude-game-bar trace on [--file]|off|show|export|clear` switches it on and off, shows it, exports it and clears it; while on, the daemon records per session, with timestamps, every input it reads and what it made of each. By default the records stay in a bounded buffer in the daemon's memory; `trace on --file` also records them to disk as JSON lines in an owner-only folder, size-capped with rotation, so they can be analysed afterwards or sent away; `trace export` writes one file ready to send; `trace clear` deletes the buffer and the files. Redaction happens before a record is kept, so no secret, token or environment value outside the forwarded set, no prompt text and no private path reaches memory, a file or an export.

```mermaid
flowchart TB
  MOD[Claude Code mod, TypeScript shim] -->|session data, size| BR[bridge child, Rust]
  BR -->|frames| MOD
  MOD --> SLS[StatusLine site, under the prompt]
  MOD -.->|when ready| SURF[band, pane, underlay]
  BR -->|held-open stream| D[resident daemon]
  HK[hooks, exec form] -->|event over owner-only IPC| D
  HK -.->|no daemon: journal line| J[(per-session journal, fallback)]
  J -.-> D
  CMD[statusLine command, tick mode] -->|one-shot render| D
  CMD -->|uncut rows, passed through| SLS
  D -->|Windows only| R[reaper]
  D -->|standalone only| U[updater]
```

The daemon is the one source of truth: the status line and every other mod surface are renderers over its state, reached through the bridge, and hooks only append to the journal it folds. (16.12.2026, later: a skin on the statusLine path reaches it through the `tick` too, and hooks hand it their events over the owner-only IPC, the journal staying only as their fallback, R42, R44.)

### Key Flows

- F1. A frame under the mod (16.12.2026: replaces the statusLine tick)
  - **Trigger:** the mod loads in a terminal session, or the session's data, size or second changes.
  - **Steps:** the shim starts the bridge child once per load and forwards session data and the StatusLine's columns and `maxRows`; the bridge holds a stream open to the daemon, which renders and pushes a frame whenever its bytes change; the shim stores the frame and the StatusLine redraws it. If no daemon answers, the bridge starts one and draws its own frame until it answers; if the daemon is another version, it closes the stream and exits, and the bridge reconnects to the current one.
  - **Covered by:** R6, R7, R36, R37
- F2. A session starts in `split` mode. Superseded 16.12.2026 by the mod decision: no hook splits the terminal (R21).
- F3. A background update of a standalone install
  - **Trigger:** the daemon finds a newer signed release.
  - **Steps:** download into a new version-named folder, verify the signature, self-check, then switch the settings to it atomically; a failed step leaves the settings on the current folder; the mod reloads with the new bridge, whose version handshake restarts the daemon on the new version. (16.12.2026: aligned with KTD24, which the applied review settled: each running bridge ends, by the plugin's reload or by the switch itself (U15 step 4), the shim starts the next one from the new folder, and its version handshake restarts the daemon on the new version; the next `tick`, where one is wired, runs from the new folder.)
  - **Covered by:** R7, R29, R30, R31
- F4. A 3.x user moves to 4.0
  - **Trigger:** `npm i -g claude-game-bar@latest`, or the install script.
  - **Steps:** the forwarders keep the old wiring working as the owner's fallback decision says; `install` test-runs the binary, installs the mod, then removes the statusLine command and rewires the hooks to the binary. (16.12.2026, decided: the statusLine forwarder draws through the 4.0 `tick` (R28); `install` points the statusLine command at the `tick` instead of removing it when the chosen skin uses the statusLine path (R42); when the plugin install asks for input, the mod wiring finishes on a later `install`, R27.)
  - **Covered by:** R26, R27, R28, R40
- F5. The mod reloads or updates
  - **Trigger:** a plugin update, `/reload-plugins`, a saved file under `--plugin-dir`, or `/clear`.
  - **Steps:** the reload ends the bridge child; the status line keeps its last frame (16.12.2026: aligned with U12, which the applied review settled: a new load starts with empty state and answers an empty Box until its bridge's first frame lands; a skin on the statusLine path keeps drawing through the command throughout); the new load, which hears no `session.start`, starts a bridge at its first StatusLine ask, and the bridge reattaches to the running daemon. `/clear` ends the session with no new start event, so the bridge outlives it and only the session's data resets.
  - **Covered by:** R6, R13, R36

### Acceptance Examples

- AE1. **Covers R6.** Given no daemon is running, when the mod loads, then the status line shows a full frame and a daemon is serving the frames after it.
- AE2. **Covers R7.** Given a 4.0.0 daemon is running and the install is now 4.0.1, when a bridge connects, then the status line still gets a frame and the frames after it come from a 4.0.1 daemon.
- AE3. **Covers R23.** Given a mod surface beyond the status line draws session A's full skin and session B runs in another tab, then A's status line shows the line skin and B's shows its full skin; when A's surface is closed, A's next frame shows the full skin.
- AE4. Superseded 16.12.2026 with R21: no display mode and no split. Former text: `split` mode without tmux and `statusline` mode inside tmux both opened no pane.
- AE5. **Covers R27.** Given the binary cannot run on this machine, when the user runs `install`, then the settings file is unchanged and one line says what failed.
- AE6. **Covers R29.** Given an update whose new binary fails its self-check, then the settings still name the previous version's folder, and tools in every running Claude Code session keep working throughout.
- AE7. **Covers R32.** Given `DOOMBAR_SKIN=doom-full` in the user's settings and no `GAMEBAR_SKIN`, then 4.0 draws the default skin and says nothing about the old name.
- AE8. **Covers R12.** Given the soak shows more live MSYS processes than 3.x but zero fork errors and zero frozen bars, then the gate passes; given fork errors with the reaper on, the owner decides before the tick work continues. (Superseded 16.12.2026 with R12; kept as the rule the recorded soak was read by.)
- AE9. **Covers R37, R38.** Given a status line granting `maxRows` 5 at 120 columns, then DOOM draws its 5-row variant with a 5-row mugshot and no row is cut; given `maxRows` 3 while a task list shows, then DOOM draws its 3-row compact variant, and given `maxRows` 0, nothing is drawn and nothing fails.
- AE10. **Covers R42, R43.** Given a skin whose 6 rows under the prompt use the statusLine command and whose band shows a part, then the status line shows all 6 rows uncut, the mod adds no row there, and the band draws its part. (16.12.2026, new.)
- AE11. **Covers R45.** Given tracing on with a file and one render, then the file holds JSON lines naming the session's payload fields, forwarded env, reads, metric values, reaction, skin, placements and frame, and holds no secret from the payload or the env; given `trace clear`, the buffer and the files are gone. (16.12.2026, new.)

### Success Criteria

- #85 (bar offline after inactivity) and #27 (a Node start per tool call) can no longer occur and are closed by the release.
- A Windows workday with several sessions shows no frozen bar caused by the bar's own processes, and the shadow run (R14) shows no unexplained difference.
- On the owner's Windows box and the Pi the bar draws under the prompt through the mod with no statusLine command wired, and #154 closes with the release. (16.12.2026: for a skin the mod draws alone; a skin on the statusLine path draws through the `tick`, R42.)
- `ce-plan` can sequence the branches from R35 onward without inventing behaviour.

### Scope Boundaries

**Deferred for later**

- Party frames for every running session, and a HUD that follows or pins sessions other than its own.
- A native always-on-top overlay window (Windows only) and Sixel graphics in the pane.
- Luau, unless R17's data conversion fails; with it, skin animation faster than once a second on the mod's Raster surfaces.
- A centre-screen toast for game events (the owner's idea of a "WASTED" toast for a possible GTA game), not committed.
- Package-manager channels (winget, cargo, apt) and Authenticode signing of the Windows binary, unless endpoint protection (R13) makes signing necessary.
- A `doctor` command for wiring, workspace trust and per-tick cost.
- Skin preview with hot reload (next to #49) and an event-driven game layer with handler scripts.

**Considered and not built (the owner's decisions of 16.12.2026)**

- Last-used stamps in version folders and a 30-day collection of folders (KTD3).
- CODEOWNERS entries for `mod/**` and `.claude-plugin/**` and a required code-owner review on master (KTD14).
- Owner-only raw capture directories for the shadow run, with capture failing closed when they cannot be made (U2).
- The review's proposed rewrite of U16's promotion order; KTD13 already decides that only the verified staged copy is promoted, so only U16's one sentence was aligned with it.

**Outside this work**

- macOS in any form, including the macOS run of `oneshot-cost.yml`.
- Any migration, warning or detection for pre-3.x names (R32).
- Lowering `refreshInterval`. (16.12.2026: the former "or animating inside the statusLine faster than its 1 Hz rerun" is superseded by the mod decision: the StatusLine render site redraws up to about 11 times a second with no statusLine command; 4.0 still advances skin animation once a second, KTD23.)

### Dependencies / Assumptions

- Claude Code runs the statusLine through Git Bash on Windows when Git Bash is installed, otherwise through PowerShell, and has no exec form for it; hooks have an exec form with no shell (code.claude.com/docs/en/statusline, hooks docs, rechecked 07.12.2026).
- A missing or broken PreToolUse hook target blocks every tool in Claude Code; this is why R26 and R29 never replace a running binary.
- Windows Terminal can split a pane and move focus back from its CLI but has no pane id; tmux targets exact panes. (16.12.2026: no longer relied on, since R21 is superseded.)
- Assumptions R13 verifies: detached daemon survival on Windows, and endpoint protection tolerating self-copy, detached start and self-replacement.
- The mod API (types of Claude Code 2.1.345; the prototype ran on 2.1.348), as the prototype confirmed it on 16.12.2026:
  - The StatusLine render site is asked whether or not the settings name a statusLine command, on the terminal surface only. It takes Box, Text and Link or rewritten text with SGR and OSC 8, and refuses a Raster. A hook's answer is cut at `maxRows`: five at most, fewer where the screen is short or, in fullscreen, while a task list or a notice needs rows, and none where no row is spare. It redraws about 11 times a second at most.
  - The statusLine command's output escapes that cut only when it is the site's whole answer, unchanged. Once a hook wraps it or adds rows to it (a Box holding `await next(e)` beside or under its own rows), the whole answer must fit `maxRows`: a 7-row column beside the 6-row 3.x bar showed only the column, 1 row plus the 6-row bar drew nothing, and a 4-row command output plus 1 mod row showed both, the mod row moving at the redraw rate (owner-verified 16.12.2026). A slow bar of 6-7 rows plus faster mod rows in the same site is therefore impossible.
  - The band above the prompt, the pane and the underlay take a Raster repainted by `$.ui.blit`; the underlay exists only in the fullscreen layout, which is the default, and paints only blank cells. Raster cells are width-1 characters of the Basic Multilingual Plane only.
  - `$.process.open` starts a child held open on both pipes by argv; a reload, an update or an unload ends it, and an organization's hook on `process.spawn` can refuse it. A mod cannot open a named pipe itself.
  - A plugin's options live in the settings file under `pluginConfigs[<plugin>].options`; `engines["claude-code"]` in `plugin.json` is honoured from 2.1.323.
  - Every one of the 11 hook events the bar uses is also a mod event, `classic.<Event>`, with the same input a command hook reads.
- Unverified: the bench ran only on Windows Terminal at 133x56 in the fullscreen layout. The Pi, the main-screen layout (tmux's default) and `BesidePrompt`, which drew nothing with no error recorded, are unmeasured.

### Sources / Research

- `docs/ideation/2026-12-07-rust-rewrite-ideation.html`: ranked ideas 1-7, the Rust vs C++ comparison and the rejection summary this plan builds on.
- `src/install/settings.js`: the 11 hook events in exec form and the `.bak` copy; `src/hook.js`: the per-event hook jobs; `src/daemon.js`: the 10-minute idle exit behind #85.
- `src/platform/env.js` and `src/games/doom/game.toml`: the `DOOMBAR_*` fallback and the 2.x `[legacy]` aliases R32 removes (#45).
- `src/platform/assets.js`: today's detached Node plus `npm install --ignore-scripts` asset path that R16 replaces.
- `test/snapshots/`: 43 ANSI snapshots plus `index.json`, the seed of the corpus (R2).
- `CONTRIBUTING.md`: the skin script interface "is internal and may change between releases", which frees R17 and R18.
- Issues #27, #45, #85 (open) and #124 (closed: a scratch render corrupted the shared rate-limit pool).
- Issue #154: the owner's decisions of 16.12.2026 (a mod is the direction, TypeScript for the shim, option A) and the prototype's results table; #155: the measurement gate's Windows soak and the owner's acceptance.
- `docs/measurements/2026-12-measurement-gate.md`: the soak results, the platform checks and the owner's decision of 15.12.2026.
- `crates/gamebar/src/daemon/protocol.rs` and `crates/gamebar/src/daemon/mod.rs`: the daemon protocol (`kind` reserved for a held-open stream, one request per connection, a 2 s client deadline, 64 connections at most, retire after answering), which KTD23 extends; `src/render-core.js` `rowsOf`: the 3.x row budget (`GAMEBAR_MAX_ROWS`, else a third of `LINES`) that R37 drives.
- Prototype source (machine-local, best effort while that checkout exists): `D:/Smeti/Dev/Claude/cgb-proto/.context/compound-engineering/ce-prototype/2026-12-16-cc-mod-surfaces/`. Its `decisions.md` holds the facts, the owner's run, the bench, the decision and the later finding on mixing the command's output with mod rows; the states that matter here are the StatusLine with the 6-row DOOM frame cut at 5 rows, the mixed answers (a 7-row column beside the 6-row bar, 1 row plus the bar, 4 rows plus 1), `/gbp fit` with the mugshot shrunk to 3 rows, the motion test at 10, 30 and 60 fps, and the bench in `01-surfaces/results/2026-12-16T11-42-10-266Z.json`. A missing prototype is not a blocker, and where it disagrees with this plan, the plan's requirements govern.

---

## Planning Contract

Product Contract preservation: restructured, no scope change. R7, R8, R13, R26, R29, F3 and AE6 now describe the version-named folders and the settings switch (KTD3) instead of a launcher copy swapped in place, with the same intent; R7's "a daemon of another version" became "a daemon that is not the install's current version" (KTD2), and its hash check against the install record became an owner-only folder check, because a record stored beside the binaries cannot detect tampering; R30 now says a fresh install trusts the owner-gated release itself, because stock Windows and Debian cannot verify a minisign signature before the binary exists, which keeps the owner's "only the owner can release" decision intact; the answered Outstanding Questions were removed and are owned by the KTDs below.

Product Contract preservation, 16.12.2026: scope changed by the owner's decision on #154 (option A, a Claude Code mod in place of the statusLine command), recorded in Key Decisions with the superseded decisions marked there. R5, R19 and R21 are superseded whole and keep their IDs with a summary; R11 and R12 are done and superseded as gates; R1 (parity at a width and row budget; its "in statusline mode" marked superseded), R3 (the release gate), R4, R6, R7, R13, R14, R20, R22-R24, R26, R28, R29 and R35 were rewritten in place for the mod with the same intent; R36-R41 are new. F1 now describes a frame under the mod, F3 and F4 name the bridge and the mod, F2 and AE4 are superseded, F5 and AE9 are new, and AE1-AE3 and AE8 were adjusted. KTD1-KTD5, KTD7, KTD11, KTD17 and KTD20 carry dated notes where the tick became the bridge, KTD6 was rewritten for the bridge, and KTD21-KTD24 are new.

Product Contract preservation, later on 16.12.2026 (the owner's decisions on the statusLine render target, placements, the unattended plugin install, the plugin release gate, version-folder collection, layers in memory with nothing persisted across a restart, and a trace mode): scope changed by the owner, recorded in Key Decisions. R42-R45 and AE10-AE11 are new. R5, R11, R28 and R41 carry dated notes that bring the statusLine path back as decided; R1 notes the uncut command output at 3.x's row budget; R3 adds R42 and R43 to the release gate; R8 notes hooks over IPC with the journal as their fallback; R15 and R24 note placements; R26 names the `tick`; R27 records the owner-approved exception; R30 puts the plugin under the owner-only release rule; R39 notes that hook events reach the daemon over IPC and that the `tick` brings Claude Code's own payload; R41 says an older Claude Code is not supported. The "Release gate" Key Decision notes R3's addition. The Summary, the first diagram and the sentence under it, and the Success Criteria name the statusLine path. Pre-review leftovers aligned where these decisions or the applied review settle them, each with a dated note and the former words kept: F3 (a switch reaches a session when its bridge ends, reloaded or not, KTD24), F4 (the statusLine forwarder draws through the `tick`, and the install may finish on a later run), F5 (a new load answers an empty Box until its first frame, U12, instead of keeping the last frame). Scope Boundaries gain a list of what was considered and not built. KTD1-KTD3, KTD6, KTD7, KTD11, KTD14, KTD17, KTD18, KTD20 and KTD23 carry dated notes; KTD25-KTD27 are new.

### Key Technical Decisions

- KTD1. **One Cargo workspace at the repository root with two crates.** `crates/gamebar-core` is pure: given a snapshot of every external read it returns the frame bytes and the state writes, with no I/O of its own. `crates/gamebar` is the one binary with the `hook`, `daemon`, `mod-bridge` and CLI modes and owns all I/O (16.12.2026: the `tick` and `hud` modes gave way to `mod-bridge`, KTD21; later the same day `tick` returned as a one-shot client of the daemon's `render` kind for the statusLine path, R42, and the CLI gained `trace`, R45). A pure core is what lets the corpus (R2) and the shadow run (R14) replay 3.x inputs exactly. Node code stays in `src/` until the cutover PR.
- KTD2. **Each install has its own directory and record; the wired settings are the ground truth.** An install lives in `<user dir>/installs/<install-id>/`, holding `install.json` and the `bin/` version folders. The install root is the installer's target (standalone), the package root (npm, as 3.x) or the repository root (checkout); the install id is its hash as 10 lowercase hex characters, the shape of 3.x's `rootHash`, so an update keeps one id and a binary derives the id from its own folder path without a lookup. The record holds the channel, the current version, the settings file(s) `install` wrote and the exact commands it wrote there; it is a cache the daemon reconciles at start against the command the settings actually name. A switch marks the record pending, writes the settings, then marks the record current, and one lock file in the install directory serialises every writer (`install`, the updater, npm promotion), following 3.x's `claimRestart` claim pattern. Only the current version serves: a non-current daemon retires; a non-current bridge hands its session to the current daemon, starting the current version's daemon named in the record when none answers, and renders read-only only when that fails; a non-current hook still appends (R7; 16.12.2026: it delivers its event as any hook does, KTD26). Sessions that keep their startup wiring after a switch therefore never leave the machine without a daemon or, on Windows, without the reaper. The endpoint is named `gamebar-` and 16 hex digits, a shape no 3.x name takes (a 3.x pipe has a 10-digit hash, a 3.x socket starts with `gamebar_daemon_`), so a 4.0 client never reaches a 3.x Node daemon. (16.12.2026: "tick" became "bridge", and the wiring the record holds is the mod's bridge option and the hook commands, KTD24. Later the same day: it also holds the `tick` statusLine command where a skin uses it, R42.) One record per user directory was rejected because a checkout, an npm install and a standalone install on one machine would overwrite each other's record and could delete each other's hook target.
- KTD3. **Versions live in folders that are never overwritten; a version change is one settings write.** A version folder is named `<version>-<short hash of the binary>`, so a rebuilt checkout gets a new folder instead of colliding with the old one; the mod's bridge option (KTD24) and the hooks name that path (16.12.2026, later: and the `tick` command where one is wired, R42). Folders are created owner-only and checked before use (R7). Moving to a new version follows KTD2's write order and writes the settings only when they still hold the wiring the record says this install wrote; otherwise the switch stands down silently because another install owns the wiring. Superseded 16.12.2026 by the owner's decision on collection (Key Decisions): there are no last-used stamps and no 30-day rule; a folder is deleted only by `install`, `uninstall` or the collect after a switch, and only when the record does not name it (current, previous, pending, or named by its recorded commands) and no recorded settings file runs it now; a folder Windows will not delete because a process runs from it stays until a later collect; collection never looks outside its own install directory. Former text: every bridge start, every few minutes of a running bridge, and every hook run refresh a last-used stamp in their own version folder; a folder is deleted only when it is neither current nor previous and its stamp is older than 30 days, so a long-lived session whose hooks still name an old folder keeps it, and garbage collection never looks outside its own install directory. Windows offers no gap-free way to replace an exe that is running or starts on every hook event, which is why the running binary is never replaced (R26, R29).
- KTD4. **Owner-only local IPC.** Windows: a named pipe created with first-instance, reject-remote and an owner-only access list built from individual rights; the client (the bridge, or a tool) opens it with identification-level impersonation and checks that the server process runs as its own user. Linux: a Unix socket in the private runtime directory, probed with a connect before a stale file is removed, with a peer-credential uid check on both ends. The pipe name derives from the install id plus the runtime directory, so a redirected test or replay never reaches the live daemon (R6).
- KTD5. **Detached start without inherited handles.** The bridge starts the daemon through a short-lived intermediate that starts the daemon and exits at once, so the daemon has no live parent in the bridge's process tree when Claude Code ends that tree (`$.process.close` ends the child's tree with it; 16.12.2026). On Windows the intermediate starts the daemon through the native process API with handle inheritance off, a detached new process group and breakaway from the parent's job; where the job forbids breakaway, that is recorded as an R13 platform block and designed around, never retried inside the job. On Linux the intermediate starts it through `setsid` with stdin, stdout and stderr set to null. An inherited stdout would keep Claude Code waiting for the tick forever; under the mod it would keep the bridge's pipe open after the bridge ends, so the shim would never see it go (16.12.2026). Starts are throttled by a claim file as 3.x's `claimRestart` does, and the daemon lowers itself to below-normal priority as 3.x does (R6, R13).
- KTD6. **The bridge renders on its own only while no daemon serves it.** With no daemon it starts one (for a non-current bridge, the current version's daemon, per KTD2) and, when none answers within a bound of about a second, renders read-only, without state writes, until a daemon answers, so it never races the daemon's writes. The read-only render is the scripts-as-data output, which differs from 3.x's one-shot render (idle face, no conversation library): that difference is recorded as an intentional divergence in the corpus (R1, R6). (16.12.2026: replaces the tick's two self-render cases; the tick's full-write render with no daemon went with the tick, because a long-lived bridge can wait for the daemon it started while the status line keeps its last frame.) (Later on 16.12.2026: a new load does not keep a frame; it answers an empty Box until its first frame, U12. The restored `tick` (R42) follows this rule within its own deadline: with no daemon it starts one and renders read-only.)
- KTD7. **State files keep their 3.x names and JSON shapes.** The checkpoint, rate-limit pool, rate-health, savings, advisor cache, CPU sample, `models.json`, face cache, warning store and asset usage file stay as 3.x writes them, so a corpus case compares state after the tick byte for byte. The files 4.0 adds are the install record and its lock (KTD2), the version folders' last-used stamps (KTD3), the start claim file (KTD5) and the drawn marker in 3.x's payload form (KTD17); none of them is part of a 3.x render (16.12.2026: the HUD heartbeat is gone, because the stream tells the daemon which mod surfaces are open, KTD23), so the corpus does not cover them and their units' black-box tests do. Binary serialisation buys nothing here and would make every state comparison a translation. (Later on 16.12.2026: the last-used stamps are dropped with the 30-day rule, KTD3; and under the in-memory direction (KTD26) the live daemon keeps these states in memory under the same names and shapes, so the corpus still compares them byte for byte through the replay host, and only the files KTD26 lists stay on disk.)
- KTD8. **The corpus is harvested by instrumenting 3.x, not derived from the snapshots.** A recorder in 3.x wraps `renderSessionWith` and logs the env keys the render actually reads (the forwarded set plus the `GAMEBAR_*` names `envGet` resolves, never the whole environment), `now` with its `tick`, the UTC offset in effect at `now`, the platform, the payload, every external read and every state file before and after. Reads of files outside the bar's own runtime and user directories (the transcript tail, `.claude.json`) are recorded as the values the render derives from them, never as raw bytes. The same recorder is the capture mode R14 needs, and every case, harvested or captured, passes one fail-closed sanitiser before it enters `corpus/` (U2). The core uses the recorded offset and platform instead of the host's, so a case harvested on a CET Windows box matches on UTC Linux runners. Harvest from `v3.1.0` or later. The 43 snapshot files stay as a draw-layer check: five of them were drawn at tick 0 and do not match production bytes.
- KTD9. **Byte parity comes from porting 3.x's own primitives, not from Rust equivalents.** Port the custom width table (`vlen`), JavaScript `toFixed` and banker's rounding, the 32-bit wrapping hashes and UTF-16 slicing where 3.x slices; parse TOML with key order preserved. Golden files are raw bytes marked binary in git; snapshot libraries that normalise line endings are not used (R1).
- KTD10. **Scripts become data in the skin format, behind one trait.** Frame tables keyed by reaction, a `hash(bucket)` primitive and per-node state cover `mugshot.js` and `hotbar-highlight.js`; the conversation library becomes keyed line lists with `when` predicates in the existing expression grammar. The engine sits behind a `SkinScript` trait whose only 4.0 implementation reads data; a Luau implementation is added only if R17's conversion fails. The platform's own chat metrics library is ported as Rust code (R17, R18).
- KTD11. **The reaper and process checks use native APIs.** Process enumeration with command lines, counting and termination go through native Windows calls, never `powershell.exe`, `tasklist` or `taskkill`, which R4 covers as well. The new selector matches 3.x's patterns during the forwarder release and, only under the owner's fallback option (2) (Open Questions), Git Bash wrappers whose command line names the 4.0 binary in tick mode (R4, R9). (16.12.2026: with the mod no 4.0 tick is wired, so the reaper's own work is the 3.x forwarder release and any statusLine path the owner's fallback decision keeps.) Decided 16.12.2026: the owner kept the statusLine path (R42), so the condition above holds wherever a skin on that path is wired, and the reaper selects those tick wrappers.
- KTD12. **Static musl builds on Linux, MSVC on Windows.** Targets are `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` built on a native arm64 runner. musl sidesteps the glibc difference between Raspberry Pi OS releases; HTTPS uses rustls with bundled roots; the system allocator stays because the Pi 5 kernel uses 16K pages. A Luau fallback (KTD10) reopens this, since it needs a C++ toolchain per target.
- KTD13. **npm upgrades are promoted, not self-updated, and only when signed.** An npm install's daemon notices a newer binary inside the installed package. It copies the binary and its detached signature into a staging folder inside its owner-only install directory, verifies the staged copy with its own embedded keys under KTD14's version and target rule, and only then renames the staged copy into a new version folder, self-checks it and switches (KTD3); nothing is verified in the package folder and copied afterwards. Platform packages are pinned to exact versions. Promotion downloads nothing, so R31's "npm installs never update themselves" holds; without it, `npm i -g` would change nothing because the settings name a user-dir folder. Trusting whatever sits in the npm package folder was rejected: any global package's install script could then plant a binary on every tool call's path.
- KTD14. **Signing is minisign in an owner-gated release job, and signatures bind version and target.** The release job runs in an environment that requires the owner's approval, only for tags created by the owner under a repository ruleset that restricts tag creation on all tags; every other workflow gets read-only access to repository contents, and releases are immutable. The signature's trusted comment names the version and the target; the updater and npm promotion accept only their own target and a version strictly higher than the highest one recorded, and they name the version folder from that signed version only. The binary embeds the current and the next public key; the next key's secret is kept offline, never in GitHub, and a binary never accepts keys older than its own pair. Install scripts are generated per release with that release's SHA-256 sums pinned inside them and are published only by the same job, at version-pinned URLs, because stock Windows and Debian have no minisign to verify with; a fresh install therefore trusts the owner-gated release itself (R25, R30). (16.12.2026, owner-approved: the plugin falls under the same rule. `.claude-plugin/marketplace.json` is created in U17, its entry pinned to the owner-created plugin tag of the release, never to master, and a U17 test fails when the pinned ref is not the owner's tag for the release version; CODEOWNERS entries and a required code-owner review were considered and not built.)
- KTD19. **One version source.** From cutover the Cargo version, the root `package.json` version, the `version` in `mod/.claude-plugin/plugin.json` and the release tag are the same value, asserted in CI; before cutover the Rust crates carry a 4.0 pre-release version and release workflows run only for `v4.*` tags, so a 3.x patch tag never builds or publishes Rust artifacts.
- KTD20. **The forwarder contract is defined before the forwarders exist.** While no install record exists for its package root, a forwarder execs the in-package binary with an explicit forwarder argument to run the one-time install path (R28); that install finds the settings file(s) to rewire from where the 3.x statusLine and hook entries live. Once the record exists, a forwarder execs the record's current version-folder binary in hook or tick mode, so sessions still wired to 3.x paths keep drawing and recording, and the in-package exe is never kept busy and the next `npm i -g` can replace it. (16.12.2026: "tick mode" for the statusLine forwarder depends on the owner's fallback decision, Open Questions; with the recommended option the forwarder prints one line that names the install step and renders nothing. The one-time install path never runs `claude plugin install` from inside a statusLine command or a hook, U15.) Decided 16.12.2026: the owner kept the statusLine path (R42), so the statusLine forwarder execs the record's current binary in `tick` mode as first written, and a 3.x settings file keeps drawing the bar during the forwarder release.
- KTD15. **Redirected directories always, one inert switch by default.** Every black-box test, the corpus runner and the replay redirect the runtime, user and Claude config directories, as `test/_sandbox-env.mjs` does for 3.x. `GAMEBAR_INERT=1` turns off reaping, updates, promotion, detached starts, settings writes and network access; the corpus runner and the replay always set it, and a black-box test sets it unless it exercises one of those behaviours. Together they close the #124 class of accidents (R14).
- KTD16. **Settings are rewritten in place, in order.** Read, change only the keys this install owns, keep key order, write a temp file next to the real target (following a symlink to it) and rename it over; keep the first `.bak` as the pre-install copy (R27).
- KTD17. **Two installs side by side stay distinguishable, across 3.x and 4.0.** The bridge refreshes, at most once a second while it draws, a marker in 3.x's payload form, `gamebar_payload_<install-id>_<sidKey>.json`, holding the payload it composed (KTD22), which 3.x hooks already recognise (16.12.2026: formerly every tick); hooks of any other install, 3.x or 4.0, step aside when they find a fresh marker that is not theirs. The `gamebar-<16 hex>` endpoint name (owner's decision; it replaced an earlier `gamebar4-` prefix) is used only for the endpoint and for files 3.x must not see. A marker under the endpoint's name was rejected because a 3.x checkout next to a 4.0 install would never step aside and every event would land in the journal twice (R10, R28). (Later on 16.12.2026: the restored `tick` refreshes the marker as 3.x's tick did; the marker stays a file under KTD26 because 3.x hooks read it, and since 3.x judges it fresh for 10 minutes (`src/platform/runtime.js`), the bridge's once-a-second refresh above is superseded in part 16.12.2026 by U24, which lowers it to about once a minute.)
- KTD18. **Tests move with the code, into Rust.** Black-box cases are ported into Rust integration tests under `crates/gamebar/tests/`, whose harness takes the engine command as a parameter, so until cutover the same Rust test checks `node src/hook.js` and `claude-game-bar hook`; at cutover the Node engine drops out of the harness and no JavaScript test survives. In-process JavaScript tests become Rust unit tests with the same cases; tests of deleted plumbing retire with it (R34). The mod shim's tests are TypeScript, run by `claude plugin test` (KTD21). (16.12.2026, later: with hooks delivering over IPC (KTD26), the dual-engine tests run the hook with no daemon, where both engines append the same journal line; the IPC path is tested on the Rust engine alone.)
- KTD21. **The mod client is a TypeScript shim plus a Rust bridge child.** The plugin's hooks module mounts the StatusLine render site and starts `<version folder>/claude-game-bar mod-bridge` with `$.process.open` by argv, with no shell, whenever the current load has no live child: at the first StatusLine ask of a load, and again with backoff when the child dies. `session.start` starts no bridge, so a session that never draws a status line starts no bridge and no daemon (16.12.2026). The two speak one JSON object per line on the child's stdio. The shim forwards the site's `columns` and `maxRows`, session data from `$.session.*` and `session.measure`, the session's end and which mod surfaces are open; it keeps the newest frame in `$.state`, so the site redraws exactly when a frame lands. Each frame carries the columns and `maxRows` it was rendered for, and the bridge sends a keepalive line every second, so the shim never draws a frame too big for the site or a stale one as live (U12). The bridge owns the rest: the daemon connection with KTD4's checks, KTD2's version rule and KTD5's start, the payload (KTD22) and the drawn marker (KTD17). A child sits between because a mod cannot open the named pipe itself. The first line each way names a protocol version; a bridge outside the shim's range gets one notice line in the status line instead of a frame, because the plugin and the binary update through different channels (KTD24). Governs R36, R37. (session-settled: user-approved — inherited from the Key Decision on #154, option A: chosen over keeping the statusLine command at 6 rows and 1 fps with the mod as an optional extra)
- KTD22. **The bridge composes the statusLine payload, so the core's input does not change.** It builds the JSON shape Claude Code hands a statusLine command from mod calls: the context window, the 5h and 7d windows with their reset times and the cost from `$.session.usage()`; the session id, cwd and transcript path from `$.session.id()`, `cwd()` and `info()`; the model from `$.session.model()`; the repository from `$.session.repo()`'s remote URL; the session's duration from `usage().startedAt`. The shim reads two more from pass-through hooks that change nothing: effort from the `effort` field of the tool events' input (`classic.PostToolUse`), and the output style from `prompt.compose`. The duration, the model (`/model`'s wording against 3.x's `display_name`), the repository (host, owner and name parsed from the remote URL, since `repo().name` is null for most repositories) and these two are checked against the statusLine payload in U12 before they count as sources. No mod source was found for lines added and removed, the session name, the pull request, or the thinking and fast-mode flags; those metrics are left out under the mod and listed in the drop ledger unless U12 finds a source (R39). Keeping the 3.x payload shape keeps the corpus (R1), the shadow run (R14) and the daemon's `render` kind valid unchanged. Governs R14, R37, R39. (16.12.2026, later: on the statusLine path the `tick` brings Claude Code's own payload while the bridge still streams the composed one, so the daemon gets two payloads for one session; which feeds the render, how often it renders, and which of the two refreshes the drawn marker is settled in U12.)
- KTD23. **The daemon gains a held-open stream kind.** A `{"v":1,"kind":"stream"}` request opens a stream; today that kind is a tested error, and `kind` was reserved for it. The bridge sends the session's payload, its env (the forwarded set) and which mod surfaces are open, then updates as they change. The env maps the site's size onto names the daemon already forwards: `COLUMNS` and `GAMEBAR_INDENT` are set so the core's width equals the site's `columns`, which already exclude the setting's padding (3.x subtracts `GAMEBAR_INDENT`, default 4, from `COLUMNS`); `GAMEBAR_MAX_ROWS` is `maxRows`, or the lower of the two when the user set it. At `maxRows` 0 the bridge asks for no render and the shim answers an empty Box, because `rowsOf` reads 0 as unset. The daemon renders on each update and at each whole second and pushes a frame only when its bytes differ, at most 10 a second, under the site's cap of about 11. Frames keep 3.x's whole-second `tick`, so a frame drawn at time t is byte-identical to the 3.x frame for the same inputs at floor(t) (R37). The stream changes five things the merged daemon assumes:
  - a stream connection is exempt from the 2 s whole-connection deadline, while each message keeps one;
  - streams count against the 64-connection cap, which grows or keeps room for one-shot requests;
  - on retirement the daemon answers the message in hand, closes every stream and exits, and the bridge reconnects to the current version;
  - a session with an open stream is never evicted by `GAMEBAR_UNRENDERED_TTL`; its TTL starts when the stream closes;
  - a stream connection reads and writes at the same time, and a read applies its deadline only after a message's length prefix has arrived, so no update is cut by a timeout (the merged connection reads and writes through one owner, and a receive whose deadline expires mid-message loses the bytes it read).
  The one-shot `render` kind stays for tools, tests and any statusLine path (16.12.2026, later: the `tick`, R42). Governs R6, R7, R37.
- KTD24. **The plugin carries no binary; the settings name it.** The plugin (manifest, hooks module, marketplace entry) lives in this repository, which is its marketplace, and holds TypeScript only, because the binary's owner-only, signature-checked version folders (KTD3, KTD13, KTD14) cannot live in a plugin copy Claude Code manages. `install` writes the bridge's absolute version-folder path into `pluginConfigs[<plugin>].options` in the settings file it already owns, under KTD16's rules, and the record keeps it as it keeps commands (KTD2). A version switch rewrites that value. The shim reads the bridge path from the current settings (`$.settings`, its `pluginConfigs` entry) each time it starts a bridge, never once from the load-time `options`, so a switch reaches a running session when its bridge ends, whether or not the changed option reloads the plugin; where the option does reload the module, the new load starts the new bridge at its first StatusLine ask (KTD21). U12 verifies whether a changed option reloads an installed plugin, and not only a `--plugin-dir` one, before the shim relies on it (16.12.2026). Governs R26, R40.
- KTD25. **Placements are a table in the skin entry, resolved by the daemon and honoured by the shim.** A skin entry gains an optional placements table that maps each placement it uses (under the prompt through the mod, under the prompt through the command, above the prompt, the pane, the underlay; the key names are settled in U23) to a node of its tree and, for the Raster placements, a frame-rate cap. The loader (`crates/gamebar-core/src/skin/load.rs`) rejects, through 3.x's warning path, a skin that names both under-prompt placements: the prototype drew 4 command rows plus 1 mod row, but `maxRows` shrinks while a task list shows, and a mixed answer is then cut whole. A skin with no table keeps its 3.x meaning, its whole tree under the prompt through the mod, so every 3.x skin, user skin and corpus case loads unchanged. 3.x reads `src/games/*` until cutover and warns in its bar on an unknown key (U9, U22), so placement keys enter bundled skins only when U18 moves the game data to `games/`; which bundled skin takes which placement is designed with that skin, the WC3-style layout first. The daemon resolves each session's skin and placements and renders each placement's node at its surface's size: `maxRows` for the mod, 3.x's row budget for the `tick`. The bridge reports the placements to the shim; the shim answers the StatusLine with `next(e)` unchanged when the session's under-prompt placement is the command, and, until the bridge has reported, whenever the current settings name this install's `tick`. `install` and `claude-game-bar skin` write the `tick` command when the chosen skin uses it and remove it when it does not; a skin chosen another way (`GAMEBAR_SKIN` in a project's env) draws through the command only where that settings file has it, and the `tick` prints nothing for a session whose skin does not use it. Governs R42, R43. (16.12.2026, new.)
- KTD26. **The daemon's live host keeps state in memory; files stay only where persistence is the point.** The core already reads and writes every file through its `Host` trait (`crates/gamebar-core/src/host.rs`: `read`, `write`, `remove`, `rename`, `stat`, `read_dir`, `mkdir_all`), and the daemon's `LiveHost` (`crates/gamebar/src/host/`) answers those calls with `std::fs`. The daemon's live host instead backs the state and journal paths with an in-memory store keyed by the same paths, so the core, its file names and JSON shapes (KTD7) and the corpus stay unchanged; the corpus runner and the shadow-run replay keep reading and writing files through the replay host (`CaseHost` in `crates/gamebar-core/src/replay.rs`), which is separate, so parity with 3.x is untouched. Hooks hand their events to the daemon over KTD4's owner-only IPC in a new `event` kind and append the journal line only when no daemon answers within the hook's bound; the daemon folds such a file when it next serves that session, then removes it. The bridge and the shim already get frames over their streams (KTD21, KTD23), and the 3.x frame file is gone. Files that stay on disk: the settings; the install record and its lock (KTD2); the version folders (KTD3); the asset store and its usage file (U14); the user's choices (`skin.json`, the theme) and the terminal's confirmed glyph steps (`raster/glyph_level.rs`); the start claim file (KTD5); the daemon's pid note (`ipc/`) and its held note (`daemon/shared.rs`); the drawn marker, which 3.x hooks read (KTD17); the hooks' fallback journal; and a trace file only when the owner asks for one (KTD27). The core's other writes move to memory: the task checkpoint, the rate-limit pool and rate health, the model cache, the advisor cache, the CPU sample, the god-flash cache, the face and raster caches, the warning store and the savings baseline; U24 confirms this list against every `host.write` and `write_atomic` site in the core. A daemon restart, which every version switch causes, persists no measured value (Key Decisions): what the daemon measures itself (rate limits, git, system, the context from the payload) returns with the next payload or sample, and a short gap in the bar is accepted. Values accumulated from hook events since a session began (tool and agent counts, task counts, the activity history, the reaction state) would restart from zero unless something keeps them; U24 lists each with how it recovers: re-read from Claude Code's transcript where the core can derive it, a small snapshot only where neither the transcript nor a reset will do, or accepted as reset. Governs R8, R44. (16.12.2026, new.)
- KTD27. **Tracing is a daemon switch driven by a command, kept in memory unless a file is asked for.** `claude-game-bar trace on [--file]|off|show|export|clear` sends a `trace` request over KTD4's owner-only IPC to the install's running daemon. A command was chosen over a settings variable: a setting reaches a session only through its forwarded env, so switching it would wait for a session restart and could not clear anything, while the command acts on the running daemon at once; a daemon restart turns tracing off, so it is never left on by accident. While on, the live host (KTD26) records each read the core makes through the `Host` trait, and the daemon records each payload, the forwarded env, each hook event, and what the core made of them: the metric values, the reaction, the skin and placements chosen and the frame, each with its session and a timestamp. Records go to a ring buffer in daemon memory with a fixed byte bound, oldest dropped first, with a count of the dropped ones. `trace on --file` also appends each record as one JSON line (session, time, kind, the read or input, its interpretation) to `installs/<install-id>/trace/` in the user directory, chosen over the runtime directory because it is already owner-only and checked (R7) on Windows too, where the runtime directory is the shared temp folder, and because it survives the temp clean-ups and reboots that would lose a trace meant for later analysis; the file rotates at a size cap and keeps a fixed number of rotated files. `trace export <file>` writes the buffer or the trace files as one JSON lines file with a header line (binary version, platform, start and end time), ready to send. `trace clear` empties the buffer and deletes the trace files; `trace off` stops recording, closes the file and frees the buffer. Off is the default and costs one atomic read per render and per hook event. Because a trace may be sent to someone else, redaction happens before a record is kept, so memory, files and exports hold the same redacted records: env only from the forwarded set (KTD8), with sensitive names among them redacted; any value that looks like a token or a key, wherever it appears, replaced by a marker; the transcript and `.claude.json` only as the values derived from them; prompt text never (from `prompt.compose` only the output style's name); hook events only in the slim journal fields; paths under the bar's own directories written relative to a placeholder (`<runtime>`, `<user>`, `<assets>`), and the home path, the user and computer names, the session's cwd, the transcript path, and repository and branch names replaced by stable per-trace placeholders, because no metric needs their text to explain a value. Governs R45. (16.12.2026, new.)

### High-Level Technical Design

Components and data flow. The daemon owns all shared state; the bridge is its client on behalf of the mod; hooks only append. (16.12.2026, later: hooks hand the daemon their events and append only when it does not answer; the `tick` is its one-shot client on the statusLine path, KTD25, KTD26.)

```mermaid
flowchart TB
  subgraph core[gamebar-core: pure]
    LOAD[games and skins] --> LAYOUT[layout, nodes, text]
    MET[metrics and reaction] --> LAYOUT
    FOLD[journal fold] --> MET
    SCR[SkinScript: data] --> LAYOUT
    LAYOUT --> BYTES[frame bytes + state writes]
  end
  subgraph cc[Claude Code]
    SHIM[mod shim, TypeScript] --> SITE[StatusLine site]
  end
  subgraph bin[claude-game-bar binary]
    BRIDGE[mod-bridge mode] -->|stream over owner-only IPC| DAE[daemon mode]
    HOOK[hook mode] -->|event over owner-only IPC| DAE
    HOOK -.->|no daemon: append| J[(fallback journal)]
    J -.-> DAE
    TICK[tick mode] -->|one-shot render| DAE
    DAE --> core
    BRIDGE -.no daemon yet.-> core
    DAE --> REAP[reaper, Windows]
    DAE --> UPD[updater / npm promotion]
    CLI[CLI: install, uninstall, skin, trace, test-card] --> REC[(install.json)]
    UPD --> REC
  end
  SHIM <-->|line JSON on stdio| BRIDGE
  SITE -.->|statusLine command, 1 Hz| TICK
```

A frame under the mod, including the bridge's self-render (KTD6), the stream (KTD23) and the version rule (KTD2).

```mermaid
sequenceDiagram
  participant S as mod shim
  participant B as bridge
  participant D as daemon
  S->>B: start by argv, hello with versions
  S->>B: session data, columns, maxRows
  B->>D: connect, check owner, open stream with version + payload
  alt current daemon serves
    D-->>B: frame whenever its bytes change
  else daemon is not the current version
    D-->>B: answer in hand, close stream, exit
    B->>D: reconnect to the current version
  else no daemon
    B->>D: start detached (throttled)
    B->>B: render read-only until it answers
  end
  B-->>S: frame line
  S->>S: store frame, StatusLine redraws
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
  %% 16.12.2026: formerly "no live session ran it within the TTL"; no stamps and no time rule (KTD3)
  Previous --> Retired: neither the record nor a settings file names it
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
  MODREC[4.0 mod beside 3.x, recording only] -->|composed payload| PCMP{mapped fields equal?}
  CAP -->|3.x payload, same moment| PCMP
  PCMP -->|no| DIV
```

PR dependency graph (see Implementation Units for the groups).

```mermaid
flowchart TB
  PR1[PR1 opening] --> PR2[PR2 measurement gate]
  PR1 --> PR4[PR4 render core]
  PR3[PR3 mod prototype, done]
  PR4 --> PR5[PR5 scripts as data]
  PR5 --> PR13[PR13 asset pins]
  PR4 --> PR7[PR7 asset store]
  PR2 --> PR6[PR6 daemon, mod client, in-memory state, hooks]
  PR5 --> PR6
  PR7 --> PR6
  PR3 --> PR6
  PR4 --> PR15[PR15 skins within five rows]
  PR15 --> PR6
  PR6 --> PR8[PR8 CLI, install, plugin]
  PR8 --> PR9[PR9 distribution]
  PR14[PR14 drop ledger] --> PR10
  PR13 --> PR10
  PR15 --> PR10
  PR9 --> PR10[PR10 cutover]
  PR9 --> PR11[PR11 auto-update]
  PR8 --> PR12[PR12 mod surfaces]
  PR4 --> PR16[PR16 placements]
  PR16 --> PR6
  PR16 --> PR8
  PR16 --> PR12
  PR8 --> PR17[PR17 trace mode]
  PR6 --> PR17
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
    src/  (main, identity, probe, bridge/, tick, hook, sweep, replay, host/, daemon/, ipc/, spawn/, reap/, assets/, install/, cli/, update/, trace)
    tests/  (black-box mode tests)
  xtask/  (measure, generate-installers: developer and release helpers in Rust)
.claude-plugin/marketplace.json  (the repository as the mod's marketplace, added at cutover; 16.12.2026: added in U17)
mod/  (the Claude Code plugin: .claude-plugin/plugin.json, hooks/hooks.json, the TypeScript hooks module, *.test.ts)
corpus/  (harvested cases, raw byte goldens, divergences.md)
npm/  (per-platform package manifests)
scripts/  (harvest-corpus.mjs, sanitize-capture.mjs, export-widths.mjs: 3.x-side, removed at cutover)
installers/  (install.ps1.tmpl, install.sh.tmpl)
docs/4.0-drop-ledger.md
docs/measurements/  (gate, prototype and shadow-run results)
```

### Risks & Dependencies

| Risk | Mitigation |
|---|---|
| Claude Code re-reads hook paths after a settings switch and asks every session to review the change | U4 measures it before KTD3 is built on; if changed hooks prompt, updates and npm promotion rewrite only the plugin's bridge option (KTD24) and hooks stay on the folder the last explicit `install` wrote, and the owner hears about it |
| The corpus leaks private data into the public repository | KTD8 records only read keys and derived values; U2's fail-closed sanitiser runs on every case before it enters `corpus/` |
| Endpoint protection or Smart App Control blocks unsigned binaries from the user directory | U4 checks it; a block stops the work (Goal Capsule) and pulls Authenticode signing through SignPath Foundation into scope |
| Daemon killed with the terminal's systemd unit on Linux | A running bridge starts a new one (R6); documented, no workaround built |
| A corpus case cannot match because 3.x behaviour depends on JavaScript number formatting | KTD9 ports the primitive; a residual case is recorded as an intentional divergence with its reason (R1) |
| npm trusted publishing needs each new package published once and every release approved with 2FA | Owner one-time setup and per-release approval, listed in Open Questions |
| Luau needed after all | KTD10's trait keeps it local to one unit; KTD12 is revisited for the C++ toolchain |
| The mod API is new and changes between Claude Code releases | The prototype exercised the StatusLine, `$.process.open`, `$.clock`, `$.state` and `$.session`. KTD22, KTD24 and U12 also use calls it did not exercise: `classic.PostToolUse`, `prompt.compose`, `session.measure` (seen 0 times), `session.end` with a reason, `$.ui.toast` and `$.settings`; each needs a U12 `claude plugin test` case and a live check on the floor version before the shim relies on it. `claude plugin test` runs in CI against the pinned types; hooks that touch newer props carry a `.catch` that draws without them; the shim's `engines["claude-code"]` range is widened only after a test on that version |
| An older Claude Code without mods, or one below the shim's floor, draws no bar | The floor is the lowest version the shim is tested on (the prototype ran 2.1.348; `engines` is honoured from 2.1.323), never a guess; what such a host gets follows the owner's fallback decision (Open Questions); decided 16.12.2026: such a host is not supported and stays on 3.x; a settings file that names the `tick` would still draw rows there, which 4.0 does not promise (R41, R42) |
| A reload or update of the mod ends the bridge child, and Claude Code ends the child's process tree with it (`$.process.close`) | The bridge starts the daemon through a short-lived intermediate that exits at once, so the daemon has no live parent in that tree (KTD5); U12 checks the daemon's survival across `/reload-plugins` and a session end first, with U4's probe daemon started from a held child, before the bridge is built, and a job that forbids breakaway is an R13 platform block; the new load answers an empty Box until its first frame, and a bridge that stays silent turns the last frame faint, then a notice line (U12); the next load starts a bridge that reattaches; hooks stay exec-form, so no journal line is lost in the gap (U13) |
| The status line grants 5 rows at most, fewer on a short screen or while a task list shows, none at all at times; and the statusLine command's taller output cannot be combined with mod rows there (a wrapped answer is cut whole) | Skins degrade by row budget as 3.x does (R37); DOOM gets a 5-row variant (U22); the corpus covers budgets 1-5; anything taller than 5 rows goes to the band above the prompt, the pane or the underlay, which is the design work of the owner's WC3-style reservation (PR12); a skin that needs more rows under the prompt at 1 Hz uses the statusLine path instead (R42, 16.12.2026) |
| `BesidePrompt` drew nothing in the prototype, with no error recorded | 4.0 does not use it; before PR12 relies on it, a run with `claude --debug` finds the refused tree |
| An organization's hook on `process.spawn` refuses the bridge on a managed machine | Designed around, never bypassed (R13): the shim shows one notice line naming the refusal and draws nothing else; the owner hears about it before cutover |
| Render cost under the stream: one DOOM render takes 23-33 ms and the daemon renders all sessions on one thread | KTD23 renders on change and on whole seconds and coalesces updates, never ten renders a second per session; U12 measures three sessions on Windows and the Pi |
| The prototype measured only Windows Terminal in the fullscreen layout | U12 repeats the bench on the Pi and in the main-screen layout (tmux's default) before PR8 merges |
| A skin on the statusLine path brings back Claude Code's per-second Git Bash start on Windows, in every session of the settings file that names the `tick` | Only skins that need more than 5 rows under the prompt use it (R42, R43), and `install` and `skin` remove the command when the chosen skin does not; the reaper keeps running (R9), and the accepted soak measured exactly this tick (R11) |
| A daemon restart, which every version switch causes, loses the in-memory values | Measured values return with the next payload or sample, and the owner accepted the short gap; values built from hook events since a session began reset unless U24 finds a transcript source or keeps a small snapshot, so after an update a task or agent count may restart from zero; U24 lists each value and its recovery |
| U11's `GAMEBAR_UNRENDERED_TTL` eviction now discards a session's in-memory state, and events for a session that never renders would pile up | Events for a session with no render are held per session under a byte bound and evicted with the same TTL; an evicted session's hook-built values restart as after a daemon restart (U24) |
| A hook finds no daemon | It appends the journal line as 3.x does and the next daemon folds it once (KTD26), so no event is lost; a hook never starts a daemon (R6) |
| Without last-used stamps, the collect after a switch, or `uninstall` on Linux, can delete a folder whose hooks a long-running session still names, and every tool in that session is then blocked | Tied to U4 step 4's open check of how a running session treats a changed hook command (U15 step 8); until it is known the risk stands, and the owner hears the result |
| A trace left on fills memory or disk, or a trace sent away leaks private data | A fixed byte bound in memory, a size cap with rotation on disk, a daemon restart turns tracing off, and redaction runs before a record is kept (KTD27) |

### System-Wide Impact

- **User settings files:** 4.0 writes `settings.json` (or `--project` / `--local`) on install, on every update and on every npm promotion; KTD3 and KTD16 bound those writes. Under the mod the wiring is the plugin's `pluginConfigs` option and the hooks, and the statusLine command goes (KTD24, R5); 16.12.2026, later: unless the chosen skin uses the statusLine path, which keeps the `tick` command with `refreshInterval` 1 (R42).
- **Claude Code plugins:** the user's Claude Code gains one installed plugin and this repository's marketplace; its TypeScript runs inside every terminal session's engine at the cost the prototype measured (KTD21).
- **User directory:** gains one owner-only `installs/<install-id>/` directory per install (record, lock, version folders) next to the existing skins, assets and `skin.json`.
- **Runtime directory:** keeps 3.x's state file names and the start claim file (KTD5, KTD7); the payload file name survives only as the drawn marker (KTD17); the frame file and the 3.x daemon heartbeat go; no HUD heartbeat is added (KTD7). (16.12.2026, later: under KTD26 most state files move into the daemon's memory; the runtime directory keeps the start claim, the drawn marker, the daemon's pid note and the hooks' fallback journal.)
- **npm scope `@claude-game-bar`:** gains three platform packages beside the game asset packages.
- **CI and release:** new Rust jobs on three targets, a protected signing environment and a tag ruleset; `oneshot-cost.yml`'s macOS leg and the script-host Node matrix retire.

### Documentation Plan

The cutover PR rewrites `README.md` (install paths, the plugin install line, settings, runtime files), `docs/architecture.md`, the Assets, Skin scripts and Conversation libraries sections of `CONTRIBUTING.md`, and `RELEASING.md`; `CHANGELOG.md` gets `### Changed (breaking)`, `### Removed` (mirroring R32 and the ledger) and `### Upgrading`. Earlier PRs that change a documented platform concept update `CONTRIBUTING.md` and `CHANGELOG.md` in the same commit, per the repository rule. (16.12.2026: PR16 documents placements in the skin format section of `CONTRIBUTING.md`, U24 the runtime files that leave the disk, and PR17 the `trace` command in `README.md`.)

---

## Implementation Units

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | Workspace, toolchain and CI | `Cargo.toml`, `crates/*`, `.github/workflows/rust.yml` | none |
| U2 | 3.x recorder: corpus harvest and capture mode | `src/platform/record.js`, `scripts/harvest-corpus.mjs`, `corpus/` | none |
| U3 | Drop ledger | `docs/4.0-drop-ledger.md` | none |
| U4 | Measurement gate with native IPC and spawn | `crates/gamebar/src/{ipc,spawn,reap}/`, `crates/xtask/` (measure), `docs/measurements/` | U1 |
| U5 | Throwaway prototype (done as the mod prototype) | the prototype capsule (Sources) | none |
| U6 | Core foundations: settings, dirs, games, skins, expressions | `crates/gamebar-core/src/{settings,dirs,games,skin,expr}` | U1, U2 |
| U7 | Metrics, reaction, journal fold, state files | `crates/gamebar-core/src/{metrics,reaction,journal,state}` | U6 |
| U8 | Drawing and the corpus runner | `crates/gamebar-core/src/{layout,nodes,text,raster}`, `crates/gamebar-core/tests/corpus.rs` | U7 |
| U9 | Scripts as data | `crates/gamebar-core/src/script/`, `packages/*/` | U8 |
| U10 | Install record, identity and lock | `crates/gamebar/src/install/record.rs`, `crates/gamebar/src/identity.rs` | U4 |
| U11 | Daemon mode | `crates/gamebar/src/daemon/` (reuses U4's `reap/`) | U9, U10, U14 |
| U12 | Mod client: shim, bridge, daemon stream and tick | `mod/`, `crates/gamebar/src/bridge/`, `crates/gamebar/src/tick.rs`, `crates/gamebar/src/daemon/protocol.rs` | U11, U5, U22, U23 |
| U13 | Hook mode | `crates/gamebar/src/hook.rs` | U10, U11, U24 |
| U14 | Asset store library without npm | `crates/gamebar/src/assets/` | U6 |
| U15 | CLI, install, uninstall, plugin wiring, forwarder contract | `crates/gamebar/src/{cli,install}/` | U12, U13, U23 |
| U16 | Platform npm packages and promotion | `npm/`, `.github/workflows/{publish-platform,publish}.yml`, `crates/gamebar/src/install/promote.rs` | U15, U17 |
| U17 | Standalone installers, signed releases and plugin releases | `installers/`, `.github/workflows/release.yml`, `crates/gamebar/src/update/verify.rs` | U15 |
| U18 | Shadow run and cutover | `crates/gamebar/src/replay.rs`, `package.json`, docs, CI, removal of `src/`, `bin/`, retired tests | U3, U16, U17, U21, U22 |
| U19 | Background auto-update | `crates/gamebar/src/update/` | U17 |
| U20 | Mod surfaces beyond the status line | `mod/`, `crates/gamebar/src/bridge/raster.rs` | U12, U15, U23 |
| U21 | Asset package pins | `src/games/doom/game.toml`, `src/games/minecraft/game.toml` | U9 |
| U22 | Skins within five rows | `src/games/doom/doom.toml`, `src/games/minecraft/minecraft.toml`, `corpus/` | U8 |
| U23 | Bar definition format with placements | `crates/gamebar-core/src/skin/{load,placements}.rs`, `CONTRIBUTING.md` | U8 |
| U24 | In-memory state and hook events over IPC | `crates/gamebar/src/host/`, `crates/gamebar/src/daemon/`, `crates/gamebar/src/ipc/event.rs` (for hook mode) | U11 |
| U25 | Trace mode | `crates/gamebar/src/trace.rs`, `crates/gamebar/src/cli/trace.rs`, `crates/gamebar/src/daemon/protocol.rs` | U15, U24 |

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

**Approach:** list R32's items; the bash client, payload and frame files, slot/deadline/grey protocol, the 3.x heartbeat, idle exit and hook supervision (the start claim file survives, KTD5); the one-shot statusline and its scripts-off render (KTD6); the script worker and its Node matrix; the published per-session stream; the macOS leg of `oneshot-cost.yml`; `tools/fix-msys.cmd`; the `GAMEBAR_*` settings tied to deleted plumbing (frame window, payload wait, daemon idle, npm path, collect interval); the tests that retire; a decision line each for the emoji-font installer and LLMLingua forwarding; the 4.0 owner of every 3.x hook job (R10). Added by the mod decision (16.12.2026): the statusLine command and its wiring, unless the owner's fallback decision keeps a command path; the 6-row skins under the prompt, which give way to 5-row variants (R38); the payload fields with no source under the mod (KTD22, R39); a warning line that moves to a toast when it does not fit (U12). Decided 16.12.2026: the statusLine command stays (R42), so its wiring is no ledger line, and the 6-row skins give way to 5-row variants only under the mod, staying drawable on the statusLine path. Added by the in-memory direction (16.12.2026): the 3.x state files that move into the daemon's memory (KTD26), each with how its value recovers after a daemon restart (U24), and the per-event journal append, which stays only as the hooks' fallback.

**Test expectation:** none -- documentation; the second contributor's review of its final state is the gate.

**Verification:** the second contributor has approved the ledger's final state before PR10 merges.

### PR2: Measurement gate

Waits on: PR1 (needed before this group can start: it measures the binaries U1's CI builds).

Merged; the soak ran on 11.12.2026 and the owner accepted the Windows result on 15.12.2026. Under the mod (16.12.2026) the per-second statusLine tick this gate measured goes away: no shell starts once a second for the bar, so its per-tick Windows cost no longer applies, and the gate no longer blocks PR6 (R11, R12). U4's IPC, spawn and reap modules stay in use, and two of its platform checks are still open: the detached daemon's survival, now of the bridge child's ending (R13, checked in U12), and how a running session reacts to a changed hook command (step 4). Later on 16.12.2026 the owner kept the statusLine path (R42): a skin that uses it runs the native tick again, and this gate's accepted result is its evidence.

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

### PR3: Prototype

Waits on: nothing; it is throwaway work whose only product is a result.

Done 16.12.2026 as the mod prototype, which superseded the terminal-split pane prototype: the mod decision removed the split (R21), and the prototype answered the question the pane prototype stood for, what can draw continuously beside the bar. No code merges from it; its capsule is the Prototype source in Sources.

### U5. Throwaway prototype

**Goal:** settle, before any client code is written, which surface can carry the bar and its animation. Superseded 16.12.2026: the original goal, a split HUD pane on Windows Terminal and tmux (split at SessionStart, focus returned, a tab switch during start-up, `closeOnExit`, a pane closed by hand), was never run, because the mod decision dropped the split.

**Requirements:** R24, R36, R37.

**Dependencies:** none.

**Files:** none in the repository; the capsule (Sources) holds the Rust bridge, the TypeScript shim and the results file.

**Approach:** done. The prototype mounted the StatusLine site, the band above the prompt, the pane, the underlay and `BesidePrompt`, fed by a Rust bridge rendering the real skins in a sandbox, and benched each Raster surface at 10, 30 and 60 frames a second on Windows Terminal; the facts it established are under Dependencies / Assumptions.

**Test expectation:** none -- throwaway prototype; its results are the deliverable.

**Verification:** the owner chose option A on #154 from its results (16.12.2026).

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
3. Merging publishes the bumped packages through `publish-assets.yml`; U21 pins their integrity afterwards. Between this PR and PR13 no 3.x patch that touches game assets ships, because an installed 3.x bar fetches assets only by pin (Open Questions); a 3.x patch that touches no game assets, such as U22's skin data, is not held.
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

### PR16: Bar definition format with placements

Waits on: PR4 (merge order only: the skin loader is merged). PR6's U12, PR8 and PR12 wait on it, because the bridge and the `tick`, `install` and the surfaces read placements. It is its own PR because it changes the skin format, a documented platform concept. (16.12.2026, new.)

### U23. Bar definition format with placements

**Goal:** each skin declares where its parts go: under the prompt through the mod or through the statusLine command, above the prompt, the pane and the underlay. (16.12.2026, new.)

**Requirements:** R15, R42, R43, KTD25.

**Dependencies:** U8.

**Files:**
- `crates/gamebar-core/src/skin/{load,placements}.rs`, `crates/gamebar-core/src/select.rs` (the chosen skin's placements), `crates/gamebar-core/tests/placements.rs`
- `CONTRIBUTING.md` (the skin format: placements), `CHANGELOG.md`

**Approach:**
1. Add the placements table to the skin entry (KTD25): one entry per placement used, naming a node of the skin's tree; the band, the pane and the underlay may carry a frame-rate cap. The key names and table syntax are settled here.
2. Validate at load: an unknown placement, a node the tree lacks, both under-prompt placements in one skin, or a frame-rate cap above 60 is a skin warning through 3.x's warning path, and the skin falls back as for a parse error.
3. A skin without the table resolves to one placement, under the prompt through the mod, covering its whole tree, so every existing skin and every corpus case is unchanged.
4. Expose the resolved placements to the daemon: U12's bridge reports them and its `tick` reads them, U15's `install` and `skin` wire the `tick` from them, and U20 mounts its surfaces from them. Each placement renders at its surface's size: `maxRows` for the mod, 3.x's row budget for the `tick`, the Raster size for the others.
5. Bundled skins gain placement keys only when U18 moves the game data out of `src/games/*`, because 3.x warns in its bar on an unknown key until cutover; which bundled skin takes which placement is designed with that skin, except DOOM, whose default draws under the prompt through the mod at 5 rows (decided 16.12.2026, Key Decisions).
6. The surface controls stay open (Open Questions): placements say which surfaces a skin opens and cap their frame rate in the skin data; a user's per-session open and close, a persisted off switch, a user's frame-rate cap and the notice when a surface cannot open are decided with R23's scope before PR12.

**Test scenarios:**
- A skin with no placements resolves to the mod's under-prompt placement over its whole tree, and every corpus case still matches.
- A skin placing its 6-row tree on the statusLine command and a part in the band resolves to those two placements.
- A skin naming both under-prompt placements is rejected with a warning and falls back to the default skin.
- A placement naming a node the tree lacks, or an unknown placement name, is rejected the same way.
- A frame-rate cap above 60 is rejected.
- 3.x loads every bundled skin file without a warning (no placement keys before cutover).

**Verification:** the loader tests and the corpus pass on all three targets, and `CONTRIBUTING.md` documents the five placements and the rule for the rows under the prompt.

### PR6: Daemon, mod client and hooks

Waits on: PR2 (needed before this group can start: the gate result decides whether the tick is built; met 15.12.2026), PR3 (met: the prototype's results shaped U12), PR5, PR7 and PR15 (merge order only; PR15 supplies the DOOM 5-row variant U12's AE9 scenario checks). U10 and U11 are merged; U12's stream kind changes the merged daemon (KTD23), and U12 may land as several branches (stream, bridge, shim). (16.12.2026, later: it also waits on PR16, merge order only, because the bridge and the `tick` read placements; U24 joins this group and lands before U13, so hooks are built on the IPC delivery with the journal as their fallback, never first as journal-only hooks.)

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
- A folder two versions back whose last-used stamp a still-running session refreshed today survives garbage collection; one unused for over 30 days is deleted. (Superseded 16.12.2026 by the owner's decision on collection: this merged test changes with U15 step 8.)
- A crash after the settings write and before the record update is reconciled at the next daemon start, with the settings' version becoming current.
- `install` and npm promotion running at the same moment produce one consistent record and one settings write.
- A version folder writable by another user fails the check: no switch and no daemon start, but the bridge still draws and the hook still appends.
- A record that does not parse leaves the binary working with no owned settings.

**Verification:** bridge, daemon and hook all derive the same endpoint name from the same install directory.

### U11. Daemon mode

**Goal:** one resident process per install that serves every session's frames and owns all shared state.

**Requirements:** R6, R7, R9, R10, R16, KTD2, KTD4, KTD5, KTD7, KTD11, KTD15.

**Dependencies:** U9, U10, U14.

**Files:**
- `crates/gamebar/src/daemon/{mod,sessions,render,shared}.rs` (runs U4's `reap/` module unchanged)
- `crates/gamebar/tests/daemon.rs`; cases ported from `test/platform/{daemon,msys-event}.test.mjs`

**Approach:**
1. Serve the endpoint from U4; refuse peers of another user; answer a non-current version once and exit (KTD2).
2. Keep per-session render state in memory; evict a session with no render request within `GAMEBAR_UNRENDERED_TTL`; exit when the endpoint or runtime directory disappears.
3. Count Git Bash processes and, on Windows, run the reaper with the new selector (KTD11), respecting `GAMEBAR_MSYS_REAP=0`.
4. Call U14's asset store when a skin needs a package that is missing; until it arrives, frames carry 3.x's warning line.
5. Run at below-normal priority; do nothing that starts a process or touches the network when `GAMEBAR_INERT=1`.

**Patterns to follow:** `src/daemon.js` `runPass` and `sessionEnv`; `src/platform/sweep.js` `staleStateFiles`; `src/platform/reap.js`.

**Test scenarios:**
- Two sessions with different forwarded env get frames rendered with their own env.
- A session that stops sending render requests is evicted after the TTL and its memory freed.
- A daemon whose version is no longer current answers one render request and exits.
- The reaper selects a stale Git Bash wrapper running a 3.x forwarder and leaves a fresh one and unrelated bash processes alone; under the owner's fallback option (2) it also selects one running the 4.0 tick (decided 16.12.2026: the owner kept the statusLine path, R42, so it does).
- A fresh user directory draws the DOOM skin with its faces after one fetch.
- With `GAMEBAR_MSYS_REAP=0` nothing is reaped.
- With `GAMEBAR_INERT=1` the daemon renders but never reaps, updates or writes settings.

**Verification:** the ported daemon cases pass and a manual soak on the owner's box shows no idle exit (#85).

### U12. Mod client: shim, bridge and daemon stream

**Goal:** draw the bar under the prompt through a Claude Code mod, from the daemon's frames, within the rows the status line grants. (16.12.2026: replaces the tick mode, whose goal was a frame every statusLine tick within its deadline.)

**Requirements:** R4, R6, R7, R13, R36, R37, R39, R41, R42, R43, KTD2, KTD4, KTD5, KTD6, KTD17, KTD21, KTD22, KTD23, KTD25.

**Dependencies:** U11, U5, U22 (only for the AE9 scenario, which needs the DOOM 5-row variant), U23 (16.12.2026: for the placements of step 8 and the `tick`).

**Files:**
- `mod/.claude-plugin/plugin.json` (name, `engines["claude-code"]`, the `userConfig` field for the bridge path), `mod/hooks/hooks.json`, `mod/hooks/index.ts` (the shim), `mod/tests/*.test.ts`
- `crates/gamebar/src/bridge/{mod,lines,payload}.rs` (the `mod-bridge` mode), `crates/gamebar/src/tick.rs` (the `tick` mode, 16.12.2026), `crates/gamebar/src/daemon/{protocol,mod,sessions}.rs` (the stream kind), `crates/gamebar/tests/bridge.rs`; black-box cases from `test/smoke.test.mjs` and `test/games/render-session.test.mjs` ported to run through the stream (KTD18)
- `docs/measurements/2026-12-mod-client.md` (thresholds first, results after)

**Approach:**
1. The shim registers a `ui.render` hook on `StatusLine` that answers the newest frame from `$.state` as rewritten text, so SGR and OSC 8 pass through; it never wraps the statusLine command's output (`next(e)`) in its answer, because a wrapped answer is cut at `maxRows` as a whole. It starts a bridge at the first StatusLine ask of a load and again with backoff after one dies, never at `session.start` (KTD21); each time, it reads the bridge path from the current settings (`$.settings`, its `pluginConfigs` entry), never once from the load-time `options`, so a version switch reaches a running session by ending the bridge, whether or not an option change reloads the plugin (KTD24). It runs a read loop that stores each frame. It forwards `columns` and `maxRows` when the site's props change, `$.session.usage()` on `session.measure` and on a slow timer, and `$.session.id()` again after `session.end` with reason `clear`, which brings no new `session.start`. With no path configured, or a child the host refused, it draws one notice line. Its answer also follows each frame's size and the bridge's liveness:
   - each frame carries the columns and `maxRows` it was rendered for; the shim draws the stored frame only when both are no larger than the site's current values, and otherwise answers an empty Box until a frame that fits lands, so a resize never draws a frame the site cuts or wraps;
   - until the first frame of a load lands, the shim answers an empty Box;
   - when no line (a frame or the bridge's once-a-second keepalive) has arrived for 5 s, it draws the last frame faint (SGR 2), so a stale metric never looks live (R39); after 30 s it draws the single notice line instead, until a line arrives.
2. The bridge exchanges versions with the shim, composes the payload (KTD22), opens the stream (KTD23), relays frames tagged with the columns and `maxRows` they were rendered for, sends the shim a keepalive line every second, renders read-only while no daemon answers (KTD6), refreshes the drawn marker (KTD17) and its folder's last-used stamp (KTD3; superseded 16.12.2026 by the owner's decision on collection: no stamp is written), and exits when its stdin closes.
3. The daemon gains the stream kind with the five changes KTD23 lists; `render` stays as it is.
4. 3.x draws its warning line under the bar, outside the row budget, so the bar never changes size with it. Under the mod a warning stays in the frame when the bar leaves it a row within `maxRows`; otherwise the bar keeps its rows and the warning is raised as a keyed bar toast (`$.ui.toast` with `place: "bar"` and one key per warning), once per distinct warning per bridge load, with a long timeout, and removed when the warning clears. Such a warning is no longer continuously visible, as 3.x's warning line is; this is recorded as an intentional divergence of the mod path (R37).
5. Before PR8 merges, the measurement document records, against thresholds written first: the bench of the prototype repeated on the Pi and in the main-screen layout; the render cost with three sessions streaming; and R13's survival checks for the daemon across `/reload-plugins`, a plugin update, an unload and the session's end, the first of which run before the bridge is built (Execution note).
6. `engines["claude-code"]` names the lowest version the shim passes `claude plugin test` and a live check on, never a guess (R41).
7. Hosts where the mod draws no bar follow the owner's fallback decision (Open Questions): the desktop app's local session loads the mod but raises no StatusLine, so it draws no bar; `claude -p` raises no StatusLine; VS Code and a Claude Code below the floor run no mod. The recommended option adds nothing to this unit; the other adds a `tick` mode as a one-shot client of the daemon's `render` kind, with the 1 s statusLine tick and its per-tick cost on Windows. Decided 16.12.2026: the owner kept the statusLine command as a render target (R42), so this unit adds the `tick` mode: a one-shot client of the `render` kind that sends the payload Claude Code hands it with the forwarded env, prints the skin's under-prompt rows uncut at 3.x's row budget, starts a daemon and renders read-only within its deadline when none answers (KTD6), refreshes the drawn marker (KTD17), and prints nothing for a session whose skin does not use the statusLine path (KTD25). When a session on that path also runs a bridge, the daemon gets two payloads for it, Claude Code's own from the `tick` and the composed one from the bridge (KTD22); this unit settles which feeds the render, how often the session renders, and which of the two refreshes the drawn marker, with a test.
8. Placements (16.12.2026, U23, KTD25): the bridge reports the session skin's placements with its frames; when the under-prompt placement is the statusLine command, the shim answers the StatusLine with `next(e)` unchanged and adds no row, and until the bridge has reported, it does so whenever the current settings name this install's `tick`. It never mixes its own rows with the command's output (Dependencies / Assumptions).

**Execution note:** two live checks come first, before the bridge is built, because KTD5 and KTD24 rest on them:
- the daemon's survival (R13): U4's probe daemon, started through KTD5's intermediate from a child held by `$.process.open`, keeps running across `/reload-plugins` and a session end; a job that forbids breakaway is recorded as an R13 platform block;
- whether a changed `pluginConfigs` option reloads an installed plugin, and not only a `--plugin-dir` one, before the shim relies on it; the shim's re-read of the path (step 1) holds either way, and U15's fallback rests on it.

Then start the stream from the corpus: replay corpus cases through a stream at their width and row budget and compare bytes before writing the shim.

**Test scenarios:**
- Covers AE1. With no daemon, loading the mod draws a full frame within about a second, and a daemon then serves the stream.
- Covers AE2. With a daemon of the previous version running, the stream gets a frame, that daemon exits, and the bridge reconnects to the current version.
- Covers AE9. At `maxRows` 5, 3 and 0 the frame has at most that many rows, and DOOM picks its 5-row variant, its compact variant and nothing.
- A corpus case replayed through the stream at its width, row budget and `now` yields the corpus bytes.
- The daemon pushes no frame when the bytes did not change and never more than 10 a second for one session.
- A stream connection outlives the 2 s client deadline; a one-shot `render` connection does not.
- A session with an open stream is never evicted; once the stream closes, it is evicted after the TTL.
- An update sent while a frame is being pushed arrives intact, and so does the frame.
- Ending the bridge child and its process tree leaves the daemon running, and the next bridge reattaches; a bridge whose stdin closes exits within a second.
- After a reload that raises no `session.start`, the first StatusLine ask starts a bridge, and `session.start` alone starts none; a bridge that dies is restarted with backoff, never more than once a second.
- After the plugin's option in the settings changes and the bridge is ended, the next bridge starts from the new path, whether or not the plugin reloaded.
- After the site's props shrink, no StatusLine answer exceeds the new columns or `maxRows`: the shim answers an empty Box until a frame tagged for a size that fits lands.
- Before the first frame of a load lands, the site gets an empty Box.
- With no line from the bridge for 5 s, the shim draws the last frame faint (SGR 2); the next line restores it.
- With no line from the bridge for 30 s, the shim draws the notice line instead of the frame.
- The shim answers the newest frame's bytes unchanged, apart from the size-tag and staleness rules above (a `claude plugin test` case).
- At `maxRows` 0 no render is asked for and the site gets an empty Box; with a user's `GAMEBAR_MAX_ROWS` of 3 and `maxRows` 5, the frame has at most 3 rows; the core's width equals the site's `columns`.
- A bridge speaking a protocol version the shim does not know draws one notice line and no frame (a `claude plugin test` case).
- The payload composed from a recorded mod session matches the 3.x payload of the same moment in every field KTD22 maps, and leaves the unmapped ones out.
- A warning that fits under the bar stays in the frame; one that does not goes to a toast while the bar keeps its rows.
- A warning that does not fit raises one keyed bar toast per distinct warning per bridge load, however many frames carry it, and the toast is removed when the warning clears.
- The bridge never starts node, npm, bash or a PowerShell (asserted by a test with those removed from `PATH`).
- Covers AE10. A skin whose 6 rows under the prompt use the statusLine command draws all 6 through `tick` uncut, and the shim answers `next(e)` unchanged and adds no row (16.12.2026).
- With the settings naming this install's `tick`, the shim passes the command's output through before the bridge's first report; once the bridge reports the mod placement for the session, the shim answers its own frame.
- A session on the statusLine path that also runs a bridge renders from one payload as this unit settles it, never twice per update, and has one marker writer.
- A `tick` for a session whose skin does not use the statusLine path prints nothing; one with no daemon running starts one and prints a read-only frame within its deadline.
- The `tick` never starts node, npm, bash or a PowerShell (the same `PATH` test).

**Verification:** on Windows Terminal and the Pi, a session with the mod loaded and no statusLine command wired draws the bar under the prompt, `claude plugin validate mod` and `claude plugin test mod` pass, `/reload-plugins` and a plugin update in a live session restart the bridge with no action from the user, and the measurement document shows the bench, the render cost and the survival checks against their thresholds. (16.12.2026: a skin on the statusLine path draws through the `tick` with the mod loaded.)

### U24. In-memory state and hook events over IPC

**Goal:** the layers exchange live data in memory: the daemon keeps measured values and each session's state in memory, hooks hand it their events over the owner-only IPC, and files stay only where persistence is the point. (16.12.2026, new.)

**Requirements:** R6, R8, R44, KTD4, KTD7, KTD17, KTD26.

**Dependencies:** U11.

**Files:**
- `crates/gamebar/src/host/{mod,memory}.rs` (the daemon's live host backing state and journal paths with memory), `crates/gamebar/src/daemon/{protocol,sessions,mod}.rs` (the `event` kind, folding a fallback journal), `crates/gamebar/src/ipc/event.rs` (the client hook mode calls, with its bound and fallback, U13)
- `crates/gamebar/tests/memory.rs`; `docs/4.0-drop-ledger.md` (the state files that leave the disk); `CONTRIBUTING.md`, `CHANGELOG.md`

**Approach:**
1. Rationale: on Windows the owner has watched heaps of small files pile up in temp folders, and 3.x writes a journal line per hook event, which is every tool call, and state files on every render, so the disk takes writes every second for every session. The daemon already holds each session's render state (U11), so those files carry nothing it does not already have.
2. Class every write site in the core (`host.write` and `write_atomic` in `crates/gamebar-core/src`) and in the daemon itself (the bash count it appends to session journals, which moves to memory with them, and the held note `write_held` in `daemon/shared.rs`, which stays because it tells another process the endpoint is held) as kept on disk or held in memory, against KTD26's lists; the live host answers state and journal paths from its in-memory store and every other path from disk as before.
3. The daemon gains an `event` request kind carrying the slim fields of a journal line, folded into the session's state in memory. The hook's client sends it within a short bound and, when no current daemon answers, appends the line to the session's journal file as 3.x does; the daemon folds such a file once, when it next serves that session, then removes it. A hook never starts a daemon (R6).
4. A restart persists no measured value (Key Decisions). Values the daemon measures (rate limits, git, system, the context from the payload) return with the next payload or sample. The values accumulated from hook events since a session began, and how each recovers:
   - the reaction state (the face's reaction and its timer) and the hotbar's selected cell: accepted as reset; they follow the next events, which the owner's "the values soon catch up" plainly covers;
   - the CPU sample, the god-flash and warning first-seen times, the model cache and the face and raster caches: accepted as reset; the next render measures or rebuilds them;
   - task counts and agent (subagent) counts: for this unit to settle; first choice, re-read from the task and agent tool calls in Claude Code's transcript when the core can derive them there, else a small snapshot;
   - tool counts and the activity history: for this unit to settle; re-read from the transcript where the core can derive them, else accepted as reset with the owner told;
   - the account's rate-health accumulator (`rate_health_value` in `metrics/ratelimits.rs`), which folds the rate-limit readings of many payloads: for this unit to settle; a reset restarts the health estimate from the next reading, and the unit decides whether that falls under "the values soon catch up" or needs a small snapshot;
   - the session's savings baseline (`metrics/savings.rs`): for this unit to settle; the transcript does not hold it, so either a small snapshot or savings counted from the restart on.
   A snapshot, where one is chosen, is one small owner-only file per install written at the daemon's retirement and read at its next start, and joins KTD26's list.
5. The drawn marker stays a file because 3.x hooks read it (KTD17); the bridge refreshes it about once a minute, inside 3.x's 10-minute freshness window.
6. The replay host and the corpus runner are not touched: they keep reading and writing files, so parity with 3.x stays a byte comparison.

**Execution note:** start from the write-site classing of step 2 and the list of step 4, written into the measurement document's notes before the live host changes.

**Test scenarios:**
- A hook event sent while a daemon runs reaches the session's state, and no journal file is written.
- A session's state survives a render cycle with no state file written (the redirected runtime directory is listed before and after).
- With no daemon, a hook event lands in the journal file, and the next daemon folds it exactly once and removes the file.
- A hook whose daemon does not answer within its bound appends the journal line and exits 0 without blocking longer than the bound.
- A daemon restart (a retirement for a new version) writes no measured value; the rate-limit and system metrics return with the next payload and sample; each value step 4 accepts as reset starts again; each value with a transcript source or a snapshot comes back from it.
- During a ten-minute session with hooks and renders, the daemon writes only files KTD26 lists (asserted against the list).
- A corpus case replayed through the replay host still compares its state files byte for byte.
- Events for a session that never renders stay under their byte bound and are dropped with the session at the TTL.

**Verification:** an hour of work on the owner's Windows box leaves no file in the runtime directory beyond KTD26's list, and after a version switch the bar's values come back as step 4 says.

### U13. Hook mode

**Goal:** record session events from exec-form hooks without starting anything heavy.

**Requirements:** R8, R10, R44, KTD17, KTD18, KTD26.

**Dependencies:** U10, U11, U24 (16.12.2026: the IPC delivery).

**Files:** `crates/gamebar/src/hook.rs`, `crates/gamebar/src/sweep.rs`, `crates/gamebar/tests/hook.rs`; black-box cases from `test/platform/{journal,hook-tasks,hook-step-aside,git-event,session-end,session-files,journal-sweep}.test.mjs`.

**Approach:**
1. Append one slim journal line as 3.x does. (16.12.2026, later: hand the event to the daemon through U24's client and append the slim line as 3.x does only when no daemon answers, KTD26.)
2. SessionStart truncates the journal and runs the sweep of dead session files, as 3.x's hook does; SessionEnd runs the session cleanup synchronously. (16.12.2026, later: with a daemon running, SessionStart resets and SessionEnd cleans the session's in-memory state through the `event` kind, the git snapshot of step 3 travels as an event too, and the files named here exist only on the fallback path, KTD26.)
3. The throttled git snapshot stays in the hook because only the hook has the session's cwd; the MSYS count moves to the daemon.
4. A hook of an install that does not draw the session steps aside, including when the drawing install is 3.x (KTD17).
5. Mod events (16.12.2026): all 11 events are also mod events, `classic.<Event>`, with the input a command hook reads, so the shim could forward them to the bridge and no process would start per event. 4.0 keeps exec-form hooks for all 11, and the shim writes no journal line:
   - a reload or update of the mod ends the bridge, and events in that gap would be lost, while exec-form hooks record every event;
   - the hooks already run with no shell, and all but SessionEnd run asynchronously, so they block no tool;
   - wiring both would land every event twice, unless one side stepped aside as KTD17 does for two installs.
   The per-tool events (PreToolUse, PostToolUse, PostToolUseFailure, PermissionDenied) and Stop are the candidates to move into the mod in 4.x, once the reload gap is measured, with the exec-form hook for each moved event unwired in the same release. SessionStart (journal reset and sweep), SessionEnd (synchronous cleanup) and the task and subagent events (counts a lost event would leave wrong) stay exec-form.

**Test scenarios:**
- A PreToolUse event appends one line with the same slim fields as 3.x. (16.12.2026: with no daemon running, the fallback path both engines share, KTD18; with a daemon, U24's tests apply.)
- A malformed stdin still exits 0 and appends nothing.
- SessionStart empties the journal; SessionEnd removes the session's files but keeps its savings total. (16.12.2026: on the fallback path; with a daemon, the same resets apply to its in-memory state, and the savings total follows U24 step 4.)
- A git snapshot is appended at most once per throttle window.
- A hook of an install that does not draw the session appends nothing.
- With 3.x and 4.0 both wired to one session, each event lands in the journal exactly once. (16.12.2026: or, for 4.0 with a daemon, in its session state, exactly once.)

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

### PR8: CLI, install and plugin

Waits on: PR6 (merge order only). The owner's fallback decision (Open Questions) must be made before U15 starts, because it decides whether `install` still writes a statusLine command. Decided 16.12.2026: `install` writes the `tick` command when the chosen skin uses the statusLine path (R42). PR8 also waits on PR16 (merge order only), whose placements tell `install` whether a skin needs that command.

### U15. CLI, install, uninstall, plugin wiring, forwarder contract

**Goal:** the `claude-game-bar` command with 3.x's subcommands minus the dropped ones, installing the mod and wiring Claude Code to version folders.

**Requirements:** R5, R8, R26, R27, R28, R32, R40, R41, R42, R43, KTD2, KTD3, KTD16, KTD20, KTD24, KTD25.

**Dependencies:** U12, U13, U23 (16.12.2026: the placements).

**Files:**
- `crates/gamebar/src/cli/{mod,args,skin,test_card}.rs`, `crates/gamebar/src/install/{mod,settings,shortpath,forwarder,plugin}.rs`, `crates/gamebar/src/install/folders.rs` and `crates/gamebar/tests/record.rs` (step 8, 16.12.2026)
- `crates/gamebar/tests/cli.rs` (with a fixture forwarder); black-box cases from `test/install/{installer,test-card}.test.mjs`, `test/games/{skin-select,theme}.test.mjs`

**Approach:**
1. `install` copies the running binary into its install directory's version folder (KTD2, KTD3) and test-runs it.
2. It then installs the mod, before touching the settings: through Claude Code's own command, `claude plugin install <mod> --marketplace <owner>/<repo>` at the user scope, once, and only when it is not installed yet. Whether that command runs without a prompt is verified in this unit. When it fails (no `claude` on the path, a prompt, a refusal), `install` keeps the previous wiring, the statusLine command included, prints one line, and stops, as R27 does. A checkout install adds the checkout as a folder marketplace instead, so the plugin is read from the working copy and `/reload-plugins` picks up an edit; `--plugin-dir` (or `CLAUDE_CODE_PLUGIN_DIRS` in the user settings' `env`) stays the way to try a shim change in one session. Decided 16.12.2026 (the owner approved the recommendation; R27's narrow exception): `install` first runs `claude plugin marketplace add <owner>/<repo>`, so the marketplace question never comes; when `claude plugin install` still asks for input, `install` wires the binary and the hooks, keeps the statusLine command the settings name (a 3.x command keeps drawing through its forwarder, KTD20), prints the one `claude plugin install` line for the user to run, and finishes the mod wiring (the bridge option, and the removal of a statusLine command the chosen skin does not use) on the next `install` that finds the plugin installed. No `claude` on the path, or a refusal, still stops `install` whole as above.
3. Only with the mod installed (16.12.2026: or in step 2's partial install, which writes the hooks and leaves the bridge option for the next run), and under the lock and write order of KTD2, it writes the bridge path into the plugin's options (KTD24) and 11 exec-form hooks, removes a statusLine command that it or 3.x wrote, records what it wrote, and keeps the first `.bak` (R27). Hook commands keep the 8.3 short form where a path with a space needs it. (16.12.2026, later: when the chosen skin puts its rows under the prompt on the statusLine command, it writes the `tick` command with `refreshInterval` 1 in place of removing it, R42, KTD25; `claude-game-bar skin` rewires the command the same way when the choice changes.)
4. Verify on a live session how a running session reacts to a changed hook command (U4 step 4, still open); whether a changed `pluginConfigs` option reloads an installed plugin is verified in U12, before the shim relies on it. If an option change does not reload, the switch also ends the bridge, and the shim, which reads the path from the current settings at each bridge start (U12), restarts it from the new path.
5. The forwarder argument runs the same install path once, locating the settings file(s) from the 3.x entries (KTD20). It never runs `claude plugin install` from inside a hook or a statusLine command. Settings keys that would let Claude Code install the plugin at the next session start (`extraKnownMarketplaces`, `enabledPlugins`) appear in none of the sources read for this plan, so they are to be verified in this unit before the forwarder uses them; until then, and wherever they do not install the plugin, the forwarder leaves the 3.x wiring in place and its notice names `claude-game-bar install`.
6. `uninstall` stops the daemon, removes its wiring and its record where the record says it owns them, uninstalls the mod it installed, deletes the version folders whose last-used stamp is older than 30 days (KTD3), and prints the path of any folder it kept because a session may still run it. Superseded 16.12.2026 by the owner's decision on collection (KTD3): `uninstall` deletes every version folder of its install that no other install's settings run, keeps a folder Windows refuses to delete because a process still runs from it, and prints that folder's path.
7. Arguments keep 3.x's forms (`--x=value`, `-h`) minus `--preset`, `--keep-old` and `theme` (R32); `--version` is new.
8. Follow-up to the merged U10 code (16.12.2026, the owner's decision on collection): remove `touch_stamp`, `STAMP_FILE` and `RETIRE_AFTER` from `crates/gamebar/src/install/folders.rs`, so `collect_garbage` removes, after a switch made by `install`, the updater or npm promotion, every folder that neither its keep set (the record's folders) nor a recorded settings file names, whatever its age, and keeps a folder whose deletion fails for a later collect. Whether that is safe after an automatic switch rests on step 4's open check: if a running session keeps the hook commands it started with, the collect runs only from `install` and `uninstall`, which a user starts, and the owner hears about it.

**Test scenarios:**
- Covers AE5. A binary that cannot run leaves the settings file unchanged and prints one line.
- A failed plugin install (no `claude` on the path) leaves the settings file unchanged, the statusLine command included, and prints one line.
- A hook path with a space is written as its 8.3 form; with no short name on a first install, `install` fails with one line and writes nothing.
- `install` never writes `refreshInterval`. (Superseded in part 16.12.2026 by R42: it writes it, as 1, only together with the `tick` command, removes it with the command, and never lowers it.)
- A chosen skin that puts its rows under the prompt on the statusLine command gets the `tick` command with `refreshInterval` 1, in its 8.3 form when the path holds a space; choosing a skin without it through `skin` removes both.
- A plugin install that asks for input leaves the binary and the hooks wired, the statusLine command in place and one `claude plugin install` line printed; the next `install` with the plugin installed writes the bridge option and removes a statusLine command the chosen skin does not use.
- `install` runs `claude plugin marketplace add` before `claude plugin install`.
- The collect after a switch removes a folder that neither the record nor a recorded settings file names, however new, and keeps one a recorded settings file runs, however old; no mode writes a last-used stamp.
- On Windows, a folder whose exe is running survives the collect and goes at a later one.
- Running `install` twice leaves one plugin option, one hook per event and one installed plugin.
- `install` removes the statusLine command 3.x wrote and leaves another tool's statusLine command where it is.
- A version switch rewrites only the plugin option and the hook commands this install owns.
- A fixture forwarder wired in `settings.local.json` makes the binary rewire that file, and only that file, once, without starting `claude`.
- `uninstall` after `install` restores the user's other hooks and keys in their original order and leaves another install's directory alone.
- `theme` and `--preset` are rejected as unknown arguments.

**Verification:** a fresh machine wired by `install` draws the bar under the prompt in the next terminal session, and `uninstall` leaves no process, wiring, plugin or record of that install behind and no folder except those it printed as kept.

### PR9: Distribution

Waits on: PR8 (merge order only). Owner gates before merge: the platform packages' one-time bootstrap publish and trusted-publisher setup, the signing keys, the protected environment and the tag ruleset (Open Questions). Its only change to existing release wiring narrows `publish.yml`'s tag filter to `v3.*.*`, so a v4 tag never publishes the root package from master; it leaves the root `package.json` and `npm test` untouched, and its new workflows run only for `v4.*` tags (KTD19), so master stays releasable as 3.x.

### U17. Standalone installers, signed releases and plugin releases

**Goal:** a Node-free install on Windows and Linux from a signed, owner-approved GitHub release, with the mod released from the same tag.

**Requirements:** R25, R30, R40, KTD14, KTD19, KTD24.

**Dependencies:** U15.

**Files:**
- `installers/{install.ps1.tmpl,install.sh.tmpl}` (kept minimal: detect platform, download, check the pinned SHA-256, run `install`), `crates/xtask/` `generate-installers` command that fills the templates with the release's sums
- `.github/workflows/release.yml` (build matrix, minisign signing in the protected environment, immutable release, generated installers with pinned SHA-256, the plugin's version tag)
- `crates/gamebar/src/update/verify.rs` (signature, target and version verification with the embedded current and next keys)
- `mod/.claude-plugin/plugin.json` (`version`), `RELEASING.md`
- `.claude-plugin/marketplace.json` (16.12.2026: created here instead of at cutover)

**Approach:** the release job runs only for owner-created `v4.*` tags and pauses for the owner's approval before signing; it alone publishes the binaries, signatures and installers, and the documented install command names a version-pinned installer URL; installers detect the platform, download, check the pinned SHA-256 and run `claude-game-bar install`. The plugin ships separately from the binary: it is the TypeScript in `mod/`, served from this repository's marketplace, and carries no binary (KTD24). Its `version` in `plugin.json` equals the release version (KTD19, asserted in CI). The plugin's `<mod>--v<version>` tag, which Claude Code's install and update read when they choose a version within an `engines` range, is created by the owner with the `v4.*` tag, under the same ruleset; no workflow creates tags (KTD14). The marketplace file lands only at cutover (U18), and its entry pins the plugin to that owner-created tag where the marketplace format takes a ref, which this unit verifies. Where it cannot, every `mod/` change on master reaches installed plugins at their next update outside the owner-gated release, a tension with R30 recorded in Open Questions. Decided 16.12.2026 (R30, KTD14): this unit creates `.claude-plugin/marketplace.json`, superseding the cutover landing above, with its entry pinned to the owner-created plugin tag of the release candidate, never to master, so the release-candidate clean-machine checks install the pinned plugin; where the marketplace format takes no ref, the owner hears about it before PR9 merges. The per-platform binary ships only as today: signed release assets for the installers, and the npm platform packages (U16).

**Test scenarios:**
- CI fails when the `plugin.json` version differs from the `v4.*` tag; the release job creates no tag.
- A binary with a valid signature from the current key verifies; one signed by the next key verifies too.
- A modified binary, an unknown key, a signature for another target, or a signed version not higher than the recorded one fails verification.
- The installer refuses a download whose SHA-256 differs from its pinned value.
- The installer on an unsupported architecture stops with one line.
- A tag outside `v4.*` produces no release and no installer.
- A marketplace entry whose pinned ref is not the owner's plugin tag for the release version fails the check, and so does an entry that names a branch (16.12.2026).

**Verification:** a release candidate from a protected v4 pre-release tag installs on a clean Windows VM and a clean Pi without Node, the plugin coming from the pinned marketplace entry (16.12.2026).

### U16. Platform npm packages and promotion

**Goal:** the three platform packages are built and published for v4 tags, and an npm install promotes a newer signed binary.

**Requirements:** R4, R26, R31, KTD13, KTD19.

**Dependencies:** U15, U17.

**Files:**
- `npm/{win32-x64,linux-x64,linux-arm64}/package.json` (`os`, `cpu`, `libc` where relevant; each package carries the binary and its detached signature)
- `.github/workflows/publish-platform.yml` (runs only for `v4.*` tags, after `release.yml` signs)
- `.github/workflows/publish.yml` (tag filter narrowed to `v3.*.*`)
- `crates/gamebar/src/install/promote.rs`, `crates/gamebar/tests/promote.rs`

**Approach:** `publish.yml` keeps publishing 3.x patches but stops matching v4 tags, so the root package is never published from master by a v4 tag before cutover. The daemon of an npm install copies the packaged binary and its signature into owner-only staging, verifies the staged copy with its own keys, and promotes only those bytes through KTD3's switch (KTD13). (16.12.2026: aligned with KTD13, which already decides this order, for consistency only; former text: "verifies the packaged signature with its own keys before copying or running the packaged binary, then promotes it".) The root manifest change that makes `npm i -g` pull these packages lands at cutover (U18).

**Test scenarios:**
- A newer, validly signed packaged binary is promoted and the next bridge the mod starts runs it.
- An unsigned or altered binary in the package folder is never run or switched to.
- A binary replaced in the package folder after it was staged has no effect: only the verified staged copy is promoted.
- A packaged binary whose signed version is not higher than the current one is ignored.
- A `v4.*` tag does not trigger `publish.yml`; a `v3.*.*` tag still does.

**Verification:** a dry-run of the platform workflow produces three packages, each holding a binary whose signature verifies.

### PR10: Shadow run and cutover

Waits on: PR13, PR14 and PR15 (merge order only; PR14's ledger must be approved in its final state) and PR9 (needed before this group can start: the shadow run replays U2's captures from the owner's machines against binaries built and signed by PR9's release workflow). It stays a separate PR because its replay needs that real-world capture period to have run.

### U18. Shadow run and cutover

**Goal:** prove the Rust bar on real captured sessions, then remove Node and release 4.0.

**Requirements:** R3, R14, R26, R28, R33, R34, R36, R37, R39, KTD15, KTD18, KTD19, KTD20, KTD22.

**Dependencies:** U3, U16, U17, U21, U22.

**Files:**
- `crates/gamebar/src/replay.rs`, `docs/measurements/shadow-run.md`
- `src/gamebar-client.sh`, `src/hook.js` (become one-release forwarders per KTD20)
- `.claude-plugin/marketplace.json` (this repository as the mod's marketplace, its one entry the `mod/` folder pinned to the owner-created plugin tag, U17) (16.12.2026: created in U17; cutover moves its pin to the 4.0 plugin tag)
- `package.json` (optionalDependencies pinned to exact versions, root `os`/`cpu` refusing other platforms, a small `bin` shim that only starts the CLI a user types), `.github/workflows/publish-platform.yml` (root publish job), `test/install/package-files.test.mjs` (becomes a check of the published package set)
- removal of the rest of `src/` (the game data moves to `games/`), `bin/cli.js`, every Node test file (ported cases already live in Rust), and every `scripts/*.mjs`; the only JavaScript left is the npm command shim, plus the hook forwarder for its one release
- `README.md`, `docs/architecture.md`, `CONTRIBUTING.md`, `CHANGELOG.md`, `RELEASING.md`, `.github/workflows/test.yml`, `.github/workflows/oneshot-cost.yml`

**Approach:**
1. Capture mode is switched on only in the owner's bars that are wired to a checkout (on Windows the repository's own project settings, on the Pi the global settings pointing at its clone), and only after those checkouts carry PR13's pins, so every capture names asset versions that carry the data forms. A bar running the npm 3.x install is not captured, so no 3.x release is needed. The replay rejects a capture naming an asset version without data forms.
2. Replay the sanitised captures with the inert switch and redirected runtime, user and config dirs; every difference is fixed or recorded.
3. Because the 4.0 output is a mod, the shadow run compares two things (16.12.2026), each difference fixed or recorded:
   - the render: each capture replayed at its own width and row budget yields 3.x's bytes (R1); the corpus already covers row budgets 1-5 (R37);
   - the input: during the capture period the 4.0 mod runs beside the 3.x command in a mode that draws nothing and records the payload it composes; each composed payload matches the 3.x payload of the same moment in every field KTD22 maps and leaves the others out (R14, R39).
   That the shim answers the frame the bridge relayed unchanged is a U12 `claude plugin test` case, not part of the shadow run.
4. Turn the 3.x client and hook paths into forwarders (R28), the statusLine forwarder as the owner's fallback decision says (decided 16.12.2026: it runs the 4.0 `tick`); switch the root manifest to the platform packages, and add the root publish as the last job of `publish-platform.yml`, running only after its three platform packages for the same tag are on npm (`publish.yml` stays for `v3.*.*` patches until 3.x is retired); remove what the ledger retires; move game data to `games/` (from here bundled skins may carry placement keys, U23); switch CI to the Rust jobs alone.
5. Align the Cargo version, the root `package.json` version, the plugin's version and the tag (KTD19), then release 4.0 through the release PR flow in `RELEASING.md`.

**Test scenarios:**
- Replaying a capture never touches the live runtime directory, user directory or settings (asserted by file timestamps before and after).
- A 3.x settings file still draws through the forwarders and is rewired on first use.
- After the rewire, a hook event sent through the 3.x forwarder lands in the journal once and leaves the in-package exe unopened.
- The root package is not published until all three platform packages for its tag are on npm.
- On a supported platform the installed root package finds its platform binary.
- Installing on macOS fails at npm's platform check and leaves an existing 3.x install untouched.
- CI fails when the Cargo version, the `package.json` version and the tag differ.
- A capture with a difference produces a report naming the case and the first differing byte.
- A composed payload that differs from its 3.x payload in a mapped field produces a report naming the field; an unmapped field never counts as a difference.
- The recording mod draws nothing: with it loaded beside the 3.x command, the status line shows the 3.x output unchanged.

**Verification:** the shadow-run document shows zero unexplained differences in the render and the input; #27, #85 and #154 close with the release.

### PR11: Background auto-update

Waits on: PR9 (merge order only). It rides along and never holds the release (R3).

### U19. Background auto-update

**Goal:** standalone installs move to new signed releases on their own, never leaving Claude Code without a working binary.

**Requirements:** R29, R30, R31, R40, KTD3, KTD14, KTD15, KTD21, KTD24.

**Dependencies:** U17.

**Files:** `crates/gamebar/src/update/{mod,check,apply,gc}.rs`, `crates/gamebar/tests/update.rs`.

**Approach:** the daemon of a standalone install checks the latest release at most daily with backoff when offline, downloads into a staging folder inside the owner-only install directory, verifies that staged copy's signature, target and higher version (KTD14), names the version folder from the signed version, self-checks and switches (KTD2, KTD3); `GAMEBAR_AUTO_UPDATE=0` turns it off; old folders retire per KTD3.

The plugin has its own update path (16.12.2026): Claude Code updates it from the marketplace (`claude plugin update`, or its own update of installed plugins), choosing the newest `<mod>--v<version>` tag whose `engines` range fits; this updater never edits the plugin. The binary and the plugin therefore move apart for a while, which KTD21's version exchange covers: a shim keeps drawing with any bridge whose protocol version is in its range, and shows its notice line otherwise. A protocol change keeps the previous version in range for at least one release, so neither side has to update first.

**Test scenarios:**
- Covers AE6. A new version that fails its self-check leaves the settings on the current folder and every running session working.
- A settings file whose plugin option or hooks another install has rewritten is not switched.
- After a switch, the mod reloads and its new bridge runs from the new folder while the old bridge's daemon retires (KTD2). (16.12.2026: aligned with KTD24, which the applied review settled: each running bridge ends, by the plugin's reload or by the switch, U15 step 4, the next bridge runs from the new folder and the old version's daemon retires; the next `tick`, where one is wired, runs from the new folder.)
- A shim one protocol version ahead of the bridge still draws; one outside the bridge's range shows its notice line and no frame.
- With `GAMEBAR_AUTO_UPDATE=0`, no check is made.
- An npm or checkout install never checks for releases.
- A release offering a lower or equal signed version, or a binary signed for another target, is refused.
- A folder still run by a live session survives garbage collection; an unused one older than the previous version is deleted. (Superseded 16.12.2026 by the owner's decision on collection: after a switch the current and previous folders and every folder a recorded settings file runs survive; any other folder is deleted whatever its age; a session that outlived two switches is the risk U15 step 8 checks.)

**Verification:** a staged release moves a standalone test install from N to N+1 while sessions draw, with no missed hook.

### PR12: Mod surfaces beyond the status line

Waits on: PR8 (merge order only), and the owner's layout decision for the 5-row reservation (R24) before this group can start (decided in principle 16.12.2026 as placements, PR16, which this group also waits on; the surface controls and R23's scope remain to decide before it starts). PR3's prototype has run. It rides along and never holds the release (R3). (16.12.2026: formerly "Display mode and HUD pane", a terminal split waiting on the pane prototype; superseded by the mod decision.)

### U20. Mod surfaces beyond the status line

**Goal:** continuously animated surfaces beyond the status line for the session the mod runs in: the band above the prompt, the pane and the underlay. (16.12.2026: replaces a HUD pane in a terminal split.)

**Requirements:** R20, R22, R23, R24, R43, KTD21, KTD23, KTD25. (R19 and R21 are superseded.)

**Dependencies:** U12, U15, U23 (16.12.2026).

**Files:**
- `mod/hooks/` (mounting `AbovePrompt`, `Pane` and `Underlay`, `$.ui.blit`), `crates/gamebar/src/bridge/raster.rs` (frames as Raster cells), the daemon's stream (which surfaces are open)
- `docs/measurements/2026-12-mod-surfaces.md` (the threshold first); `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`

**Approach:**
1. Settle with the owner, before code, what each surface carries: the owner's reservation is that a WC3-style HUD needs design across the band above the prompt and the status line. Rows beyond 5 can only live on these surfaces, never in the StatusLine site, whether drawn by the mod or by a statusLine command the mod wraps (Dependencies / Assumptions). Recorded candidates: the band (granted 17 rows and 128 body columns at 133x56), the pane (docked beside the transcript in fullscreen from 110 columns) and the underlay (fullscreen only, blank cells only). (16.12.2026: the layout is decided in principle as placements, U23; the surfaces a session mounts follow its skin's placements, and each skin's concrete layout, the WC3-style one first, is designed with that skin.)
2. These surfaces take a Raster repainted by `$.ui.blit`, with three limits:
   - cells are width-1 characters of the Basic Multilingual Plane, so frames for them are rendered at the quadrant glyph step and emoji icons need a substitute (15 per DOOM frame, 4 for `doom-line`, 19 for Minecraft);
   - a full DOOM render takes 23-33 ms, so animation blits precomputed or partial frames and never renders the whole skin per frame;
   - `$.clock.every` peaks at about 51 ticks a second.
3. Costs over idle, measured on Windows Terminal: claude.exe about +1 % of a core at 10 frames a second, +8-9 % at 30 and +15-17 % at 60, with Windows Terminal adding +1-2 %, +4-7 % and +9-15 %; the bridge itself about 0.35 %. As the owner saw it, 60 is smooth, 30 stutters slightly in the band but not in the pane or the underlay, and 10 jerks for steady motion but may suit a face animated from frames. The frame rate is chosen per surface against a threshold written first, and repeated on the Pi.
4. While a surface draws a session's full skin, the stream tells the daemon so, and that session's status line draws the one-row skin (R23); closing the surface tells it again.
5. Animation beyond what data scripts draw waits for Luau in 4.x (Key Decisions); `BesidePrompt` is not used until a `claude --debug` run explains why it drew nothing.

**Test scenarios:**
- Covers AE3. With a band drawing session A's full skin, A's status line draws the one-row skin and B's the full skin; with the band closed, A's next frame draws the full skin.
- A Minecraft session drawn by a surface shows the built-in one-row default game in its status line.
- A Raster frame holds no character outside the Basic Multilingual Plane and no width-2 cell; an emoji icon is replaced, never sent.
- A blit after a window resize that the host denies leads to a full redraw, not a frozen surface.
- A gauge moving from 40 % to 60 % between two samples passes through intermediate values on the surface.

**Verification:** on Windows Terminal and the Pi, each surface meets its pre-written threshold for frame rate and CPU, and the owner accepts the layout.

### PR15: Skins within five rows

Waits on: PR4 (merge order only: its corpus runner checks the new variants). It must merge before PR10, whose shadow run captures the new variant. It is its own PR because it changes 3.x's output at budgets of 5 rows or fewer and so brings a corpus harvest with it.

### U22. Skins within five rows

**Goal:** every bundled skin keeps its essential parts within the 5 rows the status line grants. (16.12.2026, new.)

**Requirements:** R1, R37, R38.

**Dependencies:** U8.

**Files:** `src/games/doom/doom.toml`, `src/games/minecraft/minecraft.toml`, `test/snapshots/` (new snapshots for the new variant), `corpus/` (harvested again for the affected cases), `CHANGELOG.md`.

**Approach:**
1. DOOM: add a 5-row variant to the skin's switch, between the 6-row tall and balanced bars and the 3-row compact bar, whose mugshot spans all 5 rows. Use only keys 3.x already knows, because 3.x reads `src/games/*` until cutover and warns on an unknown key in its bar.
2. Minecraft: check it at budgets 1-5. Its chat is 6 rows tall (`rows = 6`), so the check decides whether the chat shrinks cleanly at 5 or needs a variant; any fix is skin data.
3. This changes 3.x's own output wherever its row budget is 5 (`GAMEBAR_MAX_ROWS`, or a terminal of 15-17 lines): it ships in a 3.x patch, and the corpus is harvested again for the affected cases before PR10, as the plan review's note requires. The patch touches no game assets, so the window between PR5 and PR13, which holds only a 3.x patch that touches game assets (U9), does not hold it. The same harvest adds row budgets 1-5 for every bundled skin (R1).

**Test scenarios:**
- Covers AE9. At a budget of 5, DOOM draws the 5-row variant with a 5-row mugshot centred; at 6 it still draws the tall bar; at 3 the compact bar.
- At budgets 1-5 and widths 40-250, Minecraft draws hearts, hunger, the XP bar and the hotbar whole.
- 3.x and the Rust core draw the new variant byte-identically (corpus).
- 3.x loads the changed skin files without a warning.

**Verification:** the corpus test is green at budgets 1-5 for both games on all three targets, and the owner accepts the DOOM 5-row bar on screen.

### PR17: Trace mode

Waits on: PR8 (merge order only: the CLI) and PR6 (U24's live host). It rides along and never holds the release (R3). (16.12.2026, new.)

### U25. Trace mode

**Goal:** the owner switches on a trace of what the daemon reads and how it interprets it, watches it in memory or records it to disk, exports it to send away, clears it and switches it off. (16.12.2026, new.)

**Requirements:** R45, KTD4, KTD8, KTD26, KTD27.

**Dependencies:** U15, U24.

**Files:**
- `crates/gamebar/src/trace.rs` (the ring buffer, the JSON lines writer with rotation, the redaction), `crates/gamebar/src/host/` (recording reads while on), `crates/gamebar/src/daemon/protocol.rs` (the `trace` kind), `crates/gamebar/src/cli/trace.rs`
- `crates/gamebar/tests/trace.rs`; `README.md` (the `trace` command), `CHANGELOG.md`

**Approach:**
1. `claude-game-bar trace on [--file]|off|show|export <file>|clear` sends one `trace` request to the install's daemon over the owner-only IPC; with no daemon running it says so in one line and starts none.
2. While on, the live host records each `Host` read (the path or live read name, and the value or its derived form) and the daemon records each payload, the forwarded env, each hook event, and the render's interpretation: the metric values, the reaction, the skin and placements, and the frame; each record carries the session key and a timestamp.
3. Records go to one ring buffer with a fixed byte bound, oldest dropped first, with the count of dropped records kept; `off` stops recording and frees the buffer; a daemon restart starts with tracing off.
4. With `--file`, each record is also appended as one JSON line (`session`, `time`, `kind`, the read or input, its interpretation) to `installs/<install-id>/trace/trace.jsonl` in the user directory (KTD27 says why there); at the size cap the file rotates, and a fixed number of rotated files is kept, so the folder has a hard ceiling.
5. `show` prints the buffer, optionally one session's records (`--session <id>`); `export <file>` writes the buffer, or with `--file` the trace files, as one JSON lines file with a header line, ready to attach to a bug report; `clear` empties the buffer and deletes the trace files.
6. Redaction runs before a record is kept, as KTD27 lists it: env only from the forwarded set, with sensitive names redacted; token- or key-shaped values replaced wherever they appear; derived values only for the transcript and `.claude.json`; no prompt text; slim fields only for hook events; private paths and names as placeholders.
7. Off costs one atomic read per render and per hook event and allocates nothing.

**Test scenarios:**
- Covers AE11. With tracing on, one render: `show` lists the payload fields, the forwarded env, the host reads, the metric values, the reaction, the skin and placements and the frame for that session, each with a timestamp.
- With tracing on with a file, the events land in `trace.jsonl` as JSON lines, one event per line, each with its session, time, read and interpretation.
- At the size cap the file rotates, and the number of trace files never exceeds the kept count.
- `clear` empties the buffer and removes the trace files.
- A secret in the payload or the env (a token-shaped value, an env name outside the forwarded set) appears in neither the buffer, the file nor an export.
- The session's cwd, the transcript path and the repository and branch names appear only as placeholders in the file and the export; no prompt text appears.
- With tracing off, a render and a hook event record nothing, and no file is written in any redirected directory.
- Records beyond the byte bound drop the oldest first, the buffer never exceeds the bound, and `show` reports the dropped count.
- `export` writes one owner-only file whose first line is the header and whose other lines parse as the same JSON lines.

**Verification:** on the owner's box, a few minutes of tracing with a file shows reads and interpretation per session, an export opens in a JSON lines tool, `clear` and `off` leave no trace file and no buffer, and a run with tracing off shows the render cost it had before.

---

## Verification Contract

| Gate | Command or check | Applies to |
|---|---|---|
| Rust format and lint | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` | every PR from PR1 |
| Rust tests | `cargo test --workspace` on windows, linux x64 musl, linux arm64 musl | every PR from PR1 |
| Corpus parity | `cargo test -p gamebar-core --test corpus` (inert, all three targets) | script-free cases from PR4, all cases from PR5, row budgets 1-5 from PR15 |
| 3.x suite | `npm test` and `npm run test:e2e` | every PR until PR10 |
| Dual-engine black-box tests | the Rust black-box tests run once per engine (`node src/hook.js` and the binary); hooks run with no daemon there, so both append the journal line (KTD18, 16.12.2026) | PR6 onward until PR10 |
| Mod checks | `claude plugin validate mod` and `claude plugin test mod` | every PR that touches `mod/`, from PR6 |
| Measurement gate | `docs/measurements/2026-12-measurement-gate.md` shows the result the owner accepted (met 15.12.2026; superseded as a gate 16.12.2026, R11) | before PR6 starts |
| Mod client measurement | `docs/measurements/2026-12-mod-client.md` meets its pre-written thresholds on Windows Terminal and the Pi (U12) | before PR8 merges |
| Mod surfaces | `docs/measurements/2026-12-mod-surfaces.md` meets its pre-written thresholds and the owner accepted the layout (R24) | before PR12 merges (replaces the pane prototype gate) |
| Shadow run | `docs/measurements/shadow-run.md` shows zero unexplained differences | PR10 |
| Ledger review | second contributor's approval of the ledger's final state | before PR10 merges |
| Release | release PR flow in `RELEASING.md`, owner approval of the signing environment | PR10 |

---

## Definition of Done

- R3 holds (16.12.2026: R42 and R43 included): corpus parity on all three targets at row budgets 1-5 included, no run-time node, npm, bash or PowerShell, the platform checks of R13 passed or were designed around, the bar draws under the prompt through the mod within the rows granted with every payload field sourced or ledgered, the shadow run is clean, and the Node-free installer works on Windows and Linux.
- No statusLine command is wired by a 4.0 install, unless the owner's fallback decision keeps one. (Decided 16.12.2026: a 4.0 install wires the `tick` command only for a chosen skin that uses the statusLine path, R42.)
- U24's list says, for each value built from hook events, how it recovers after a daemon restart, and the daemon writes no file outside KTD26's list (16.12.2026).
- Every corpus divergence carries a recorded reason; no golden file was edited to make a test pass.
- The drop ledger is approved and the cutover removed everything it lists.
- `README.md`, `docs/architecture.md`, `CONTRIBUTING.md`, `CHANGELOG.md` and `RELEASING.md` describe 4.0.
- No abandoned experiment, probe code beyond U4's kept modules, or disabled test remains in the diff.
- Each unit's verification line holds; U19 and U20 hold or are moved to 4.x without blocking the release (16.12.2026: and U25).

---

## Open Questions

**Owner gates (merge gates, not planning blockers)**

- Publish the three platform packages once by hand and configure trusted publishing for each before PR9 merges; approve each staged release with 2FA on npmjs.com.
- With each `v4.*` tag, also create the plugin's `<mod>--v<version>` tag by hand under the same ruleset (U17).
- Create the minisign key pairs: store the current secret key in a protected environment that requires the owner's approval, keep the next secret key offline, add a repository ruleset that lets only the owner create tags, and set every workflow except the release job to read-only repository contents before PR9 merges.
- If U4 shows Smart App Control or Defender blocking the unsigned binary, apply to SignPath Foundation for Authenticode signing before PR9 merges.

**Owner decisions from the mod decision (16.12.2026; the fallback decided, the layout decided in principle, the surface controls and R23's scope still open)**

- Decided 16.12.2026 (user-directed): the fallback for hosts with no mod is option (2) below in a stronger form, chosen over the recommendation (1), requiring a mod for every bar and dropping the statusLine command (Key Decisions: "The statusLine command stays as a render target"; R42). 4.0 requires a Claude Code with mods; the statusLine command stays a supported render target, not only a fallback, for skins that need more than 5 rows under the prompt at the 1 s refresh, its output passed through uncut, combined with the mod's band, pane and underlay; mod rows and command rows never share the rows under the prompt beyond `maxRows`. The question as it stood: fallback for hosts with no mod (needed before U15 starts). Where the mod draws no bar, the options are below. The desktop app's local session loads the mod but raises no StatusLine, so it draws no bar; `claude -p` raises no StatusLine; VS Code and a Claude Code below the shim's floor run no mod.
  - (1) require a Claude Code with mods: 4.0 wires no statusLine command, and an older Claude Code stays on 3.x (`npm i -g claude-game-bar@3`); the 3.x statusLine forwarder prints one line naming the install step;
  - (2) keep a statusLine command path: 4.0 also writes `claude-game-bar tick`, a one-shot client of the daemon's `render` kind.
  - A combination is narrower than it looks. A wired command and the mod cannot share the rows under the prompt beyond 5: the command's output escapes the 5-row cut only as the site's whole, unchanged answer, and once the mod wraps it or adds a row, everything must fit `maxRows` (owner-verified 16.12.2026; a 6-row bar plus one mod row drew nothing). So under (2), where the mod loads it must either hide the command's output and draw its own frame, the command still running every second for nothing, or pass it through unchanged and add nothing.
  - Superseded 16.12.2026 by the owner's decision above. Recommendation: (1). The settings file is shared by every host, so a statusLine command wired for the hosts without a mod would also run once a second in every terminal session that has the mod, bringing back the Git Bash wrapper on Windows, its per-tick cost and the reaper's main job, the very things option A removes, while the finding above leaves it nothing to add there. The StatusLine site is raised on the terminal surface only, and `claude -p` draws no status line, so the one case (2) serves is an older Claude Code in a terminal, which 3.x already serves. The daemon's `render` kind stays, so a tick can come back in 4.x without a protocol change. Whether the desktop app or VS Code draws a statusLine command at all is not verified; if one does, it is the only other case (2) would serve.
  - Superseded 16.12.2026 by the owner's decision above, made before the bench; U12 still runs the bench before PR8 merges. When the owner decides (plan review, 16.12.2026): after U12's bench on the Pi and in the main-screen layout (tmux's default), and after a check whether VS Code and the desktop app draw a statusLine command. A host or layout found with no working StatusLine site counts as a case option (2) serves. U12's bench is due only before PR8 merges, while this decision is needed before U15 starts, so the bench has to run before U15 starts for the decision to rest on it.
  - Superseded 16.12.2026 by the owner's decision above: the statusLine forwarder runs the 4.0 `tick`, so R28 holds for the status line. The cost of (1): during the forwarder release R28's "a 3.x settings file keeps working" no longer holds for the status line, which shows the forwarder's one line instead of the bar until `install` has run and the session has been restarted (or the mod loaded); hooks keep recording throughout.
- Decided in principle 16.12.2026 (user-directed): the layout of the 5-row reservation is a placement-based format (Key Decisions, R43, U23); the concrete WC3-style layout is designed with that skin. The surface controls and R23's scope below stay open under the format work. The question as it stood: the layout of the 5-row reservation, the control of the surfaces, and R23 (needed before PR12 starts): what a WC3-style HUD puts in the band above the prompt and what in the status line (R24). U20 brings the candidates and their costs.
  - The plan review (16.12.2026) found that the plan does not say how a user controls the surfaces, though R23 and AE3 rest on a surface being opened and closed and 60 frames a second cost claude.exe about +15-17 % of a core: the command or option that opens and closes each surface per session; a persisted off switch; a frame-rate cap; and the notice shown when a surface cannot open (a terminal narrower than the pane's 110 columns, no fullscreen layout for the underlay), with the status line keeping the full skin then. (Still open 16.12.2026, under U23: placements say which surfaces a skin opens and cap their frame rate in the skin data, but not a user's per-session open and close, a persisted off switch, a user's frame-rate cap or the notice.)
  - Proposal: R23 and AE3 (the one-row status line while a surface draws the full skin) apply only when the chosen layout puts the session's full skin on a surface beyond the status line; otherwise the recorded layout states what the status line draws. R23 and AE3 stay as written until the owner decides. (Still open 16.12.2026; under placements the status line draws what the skin's under-prompt placement names, which may answer it.)
  - Recommendation: decide the layout, the controls and R23's scope together, before PR12. The answer sets U20's steps 1 and 4 and its test scenarios, and, if the proposal is accepted, R23, AE3 and U20 step 4 are reworded to depend on the layout. (16.12.2026: the layout part is decided in principle; the controls and R23's scope are still to decide before PR12.)

**Deferred to implementation**

- The p95 tick threshold and the prototype's pass threshold, written down in U4 and U5 before measuring. (16.12.2026: U4's ran; U5's was never needed. The mod client's thresholds are written in U12 and the surfaces' in U20.)
- The exact data syntax for scripts and conversation lines, settled while U9 converts the three programs.
- The frame rate of each mod surface beyond the status line, settled in U20 against the prototype's results.
- The placement key names and table syntax, settled in U23 (16.12.2026).
- For task, agent and tool counts, the activity history and the savings baseline, whether each is re-read from the transcript, kept in a small snapshot or accepted as reset after a daemon restart, settled in U24 (16.12.2026; the values the owner's "the values soon catch up" plainly covers are already accepted as reset there).
- The trace's memory bound, file size cap and number of rotated files, settled in U25 (16.12.2026).
- Sources for the payload fields KTD22 lists as missing (lines added and removed, the session name, the pull request, the thinking and fast-mode flags), searched again in U12; each one still missing gets a ledger line.
- Whether the emoji-font installer and LLMLingua forwarding survive, decided line by line in U3's ledger.

**From the plan review (open, 07.12.2026)**

Owner decision:
- 3.x patch window. Between PR5 (skins read scripts as data) and PR13 (asset pins carrying the data forms) a 3.x patch that touches game assets cannot ship, because an installed 3.x bar fetches assets only by pin. Recommendation: accept this short window as an exception to R34 and merge PR13 right after PR5. If unchanged: a 3.x asset fix found in that window waits for PR13.

Proposed fixes (one reviewer only, not applied):
- U11: retire a daemon only when the daemon itself is no longer the current version, not when any newer install exists.
- U12/U18: measure the p95 tick again with the finished tick before cutover, not only U4's prototype numbers. (Superseded 16.12.2026: no tick; U12 measures the mod client instead.)
- U20: the next tick checks the HUD heartbeat's process is alive before trusting it, so R23's recovery does not wait on a stale heartbeat. (Superseded 16.12.2026: no heartbeat; the stream says which surfaces are open, KTD23.)

Notes:
- The signing environment's deployment rule should allow only `v4.*` tags.
- The install id needs a per-user salt, and an empty step-aside marker must count as absent.
- A 3.x render change after harvest means the corpus is harvested again before PR10.
- The capture size cap means "every frame" in U2 holds only until the cap.
- Residual risk: rustls with the platform verifier may still fail on networks that inspect TLS with a private root; U14 and U19 report it as a fetch failure, not as corruption.
- Tension with R30 (16.12.2026): now an owner decision, "The plugin's release gate and where the marketplace file first lands", under the mod plan review below. Decided 16.12.2026 (R30, KTD14, U17).
- Not checked (16.12.2026): whether a marketplace plugin could carry the per-platform binary (a plugin saved from a chat may not hold a `bin/` folder). KTD24 does not need it, because the binary stays in the install's own version folders.

**From the mod plan review (16.12.2026; all three owner decisions made the same day)**

Owner decisions:
- Decided 16.12.2026 (user-approved, as recommended, without CODEOWNERS and the code-owner review): the marketplace entry pins the plugin to the owner-created release tag, never to master, so a mod change reaches users only with a release the owner makes, as the binaries do; `.claude-plugin/marketplace.json` is created in U17 so the release-candidate clean-machine checks can use it, and a U17 test fails when the pinned ref is not the owner's tag for the release version; R30 records that the shim is code that installs itself and falls under the owner-only release rule (R30, KTD14, U17). CODEOWNERS entries and the code-owner review were considered and not built (Scope Boundaries). The question as it stood: the plugin's release gate and where the marketplace file first lands (needed before U15's clean-machine check; this extends the tension with R30 recorded in the Notes above). The plugin is TypeScript served from this repository, not a signed binary from the owner-gated release job. U17 pins the marketplace entry to an owner-created tag; the review found that this is not a gate, and that the file comes too late:
  - the marketplace file lands only in U18, yet U15's and U17's clean-machine checks install the plugin from it, so before cutover only a checkout's folder marketplace works;
  - a merged change to `mod/` or to the marketplace pin reaches installed plugins at their next update without the owner's release, and the shim starts programs by argv in every terminal session;
  - Claude Code's install and update pick the newest version that fits `engines`, looking up to five `<name>--v<version>` tags back, so a tag the owner creates does not by itself decide what an install gets.
  - Recommendation:
    - `.claude-plugin/marketplace.json` is created in U17, its entry pinned by commit SHA to the owner-created plugin tag of the release candidate;
    - CODEOWNERS entries name the owner for `mod/**` and `.claude-plugin/**` (not chosen 16.12.2026);
    - the KTD14 ruleset requires code-owner review on master, with no bypass (not chosen 16.12.2026);
    - a U17 test fails when the marketplace entry's SHA is not the commit of the owner's plugin tag for the release version;
    - R30 records that the shim is self-installing code under the same owner-only rule.
  - Superseded 16.12.2026 by the decision above. If the owner agrees, R30 and KTD14 change as above, the marketplace file moves from U18 to U17, and U15's and U17's clean-machine checks install the pinned release candidate. If not, U15 and U17 verify through a folder marketplace only, the clean-machine check moves to U18, and the owner accepts that a merged `mod/` change reaches installed plugins without a release. R30 and KTD14 stay as written until the owner decides.
- Decided 16.12.2026 (user-approved): the owner, translated: "OK. Let it ask." The recommendation below applies in U15 steps 2 and 3 and their test scenarios, and R27 records its narrow exception. The question as it stood: `install` when `claude plugin install` cannot run unattended (needed before U15 starts). U15 step 2 stops `install` whenever the plugin install asks for input, but the install flow can ask whether to add the marketplace, which scope to use, and, for a plugin with `userConfig` options such as the bridge path, to set them. A fresh machine would then never get the mod, which blocks the Node-free installer (R25, a release gate under R3) and F4.
  - Recommendation:
    - `install` first runs `claude plugin marketplace add <owner>/<repo>`, so the marketplace question never comes;
    - if `claude plugin install` still asks for input, `install` wires the binary and the hooks, keeps the statusLine command, prints the one `claude plugin install` line for the user to run, and completes the mod wiring (the bridge option and the statusLine command's removal) on the next `install` that finds the plugin installed.
  - Superseded 16.12.2026 by the decision above. This relaxes R27 (an all-or-nothing install) for this one case, so the owner must approve it. If approved, U15 steps 2 and 3 and their test scenarios follow it. If not, a prompt still stops `install`, and U15 has to show on a clean machine that the plugin install runs unattended before PR8 merges.
- Decided 16.12.2026 (user-directed): the owner, translated: "Fine. Until now I saw heaps of small files in some temp folders. That approach can really hammer the hard disk." No last-used stamps and no 30-day deletion; folders go only by `install`, `uninstall` or the record-and-settings collect; KTD3, KTD7, U10's test, U12 step 2, U15 steps 6 and 8, U19 and the version lifecycle diagram follow, and the stamps and the 30-day rule are listed as considered and not built (Scope Boundaries). The owner's wider direction, that layers talk in memory, is a Key Decision of its own (KTD26, U24). The question as it stood: automatic garbage collection of version folders (needed before a hook or a bridge refreshes a stamp). KTD3 has every hook run, which is every tool call, every bridge start and every few minutes of a running bridge refresh a last-used stamp, so that a 30-day collection never deletes a folder a live session still names. That puts a file-system touch on the hottest path, and a collection bug that deletes a hook target blocks every tool. The merged U10 code (`crates/gamebar/src/install/`) has the pieces, but nothing outside the install module and `crates/gamebar/tests/record.rs` calls them yet, so no hook, bridge or daemon refreshes a stamp or collects:
  - `touch_stamp` writes the stamp only when it is missing or older than 6 hours, so a run normally costs one `stat` and no write;
  - `collect` keeps every folder the record names (current, previous, pending and the folders its recorded commands name) and every folder a recorded settings file runs right now, and removes the rest once unused for 30 days, judged by the stamp or, without one, by the folder's own time.
  - Recommendation:
    - no last-used stamps on the hook path;
    - version folders are removed only by `install`, by `uninstall`, or by a collect that keeps record folders and folders that settings still run, as merged;
    - last-used stamps and the 30-day collection go to the deferred list (Scope Boundaries) as considered and not built.
  - Superseded 16.12.2026 by the decision above. Nothing is cut until the owner decides. If the recommendation is accepted, KTD3, KTD7, U10's collection test, U12 step 2, U15 step 6, U19 and the version lifecycle diagram drop the stamps and the 30-day rule, and `touch_stamp` leaves `folders.rs`. If not, KTD3 stands as written.

Proposed by review, declined 16.12.2026 (the owner chose the simpler variant without them; listed in Scope Boundaries as considered and not built):
- U2: owner-only raw capture directories and files, with capture failing closed when that cannot be established.
- KTD13/U16: the proposed rewrite of U16's promotion order. KTD13 already decides that only the verified staged copy is promoted, so U16's one Approach sentence was aligned with KTD13 for consistency, and no mechanism was added.
