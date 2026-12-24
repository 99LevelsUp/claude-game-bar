# claude-game-bar

A bar for the Claude Code CLI that draws the session under the prompt through skins written in Luau. The DOOM and Minecraft HUDs come back as skins after 4.0.0.

## Language

All written artifacts in this project must be in **English only**: code, comments, documentation, commit messages, ideation docs, README.

Spoken communication with the user is in Czech.

## Project Overview

A platform written in Rust, with a thin TypeScript Claude Code mod in front of it. The platform reads the Claude Code session (usage, rate limits, model, project, git, agents, tasks, system), turns it into typed metric values and a reaction, and draws a skin: a sandboxed Luau script that builds a tree of elements. Nothing in the platform knows about a particular skin. Languages are Rust and Luau only, with two exceptions: the mod and the install scripts.

Each session's bar is one process, `claude-game-bar bar`, the child of the Claude Code mod in `mod/`. The mod and the process speak JSON lines over the process's stdin and stdout; there is no shared daemon and no statusLine command. The version is 4.0, in development; claude-game-bar 3.x (Node.js and bash) is discontinued and is not in this repository.

Layout:
- `crates/gamebar-core/`: the render core. Metrics and the reaction (`metrics/`), scripts, their elements and their schedule (`lua/`), the division of a grid (`layout/`), cells and colours (`cells/`), skin manifests, images as glyphs (`raster/`). It does no I/O of its own: every read and write goes through a `Host`.
- `crates/gamebar/`: the `claude-game-bar` binary. Modes: `--version`, `install`, `uninstall` (`cli/`) and `bar` (one session's whole bar, `bar/`). Also the live host (`host/`), the skins and their sources (`skins/`), the settings, the files of the skins' variables, the shared rate file's writer (`rates_writer.rs`), the file lock, the runtime directory, and versions with their signatures (`install/`, `identity.rs`).
- `crates/xtask/`: developer tooling (`cargo xtask measure`, `golden`, `sweep`, `skins`, `release`).
- `mod/`: the Claude Code mod, plugin `game-bar`. It starts the binary for each session, forwards the session's data and events to it and draws the frames it returns.
- `skins/`: `minimal` (compiled into the binary) and `test` (uses every element, property and metric; whoever adds one adds it there). `golden/` is what the two show.
- `skin-lib/`: the skins' standard library and the types for editors.
- `installers/`: the templates of the install scripts.
- `corpus/`: recorded sessions that the tests of the metrics replay. It is frozen data: no recorded file is edited to make a case pass.

`docs/architecture.md` describes how the bar is built; `docs/skins.md` how to write a skin; `CONTRIBUTING.md` describes the pull-request workflow. Open proposals and bugs are GitHub Issues (`docs/BACKLOG.md` only maps the old backlog IDs).

The bar started as a DOOM HUD; `docs/ideation/2026-06-06-doom-statusbar-ideation.md` is that original ideation.

## Auto-learned Rules

<!-- claude-evolve:managed-start -->

<!-- claude-evolve:rule id=r_mqta7jwe_wfeg score=5.2 created=2026-06-25 source=observation complexity=simple -->
- When investigating an unknown JSON schema for a live tool (statusLine, hooks, etc.), grep the codebase first to find all current field references, then fetch the official docs URL, then read any cached tool-result files — in that order — before writing any diagnostic helper script.
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mqtcaklb_ii66 score=5.4 created=2026-06-25 source=observation complexity=simple -->
- When committing a feature that replaces a calculation model, include the new test file in the same atomic commit alongside the changed source files
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mqtcmu5u_puei score=5 created=2026-06-25 source=observation complexity=simple -->
- When updating a persistent memory file about a model or algorithm (e.g. health model), also update the MEMORY.md index entry in the same session so the index stays in sync
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mqtcmu62_as6s score=5 created=2026-06-25 source=anti_pattern complexity=simple -->
- Do not Read the same file twice in the same turn without an intervening mutation — deduplicate reads before editing
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mw96591p_zul3 score=5.9 created=2026-11-09 source=observation complexity=simple -->
- After writing a new ideation doc, register it in docs/BACKLOG.md with a section that links to the source doc, and cross-reference related existing backlog items (e.g. G-8 -> D-5) in the same session, then commit both files together.
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mwbrxmgz_nu1v score=5.1 created=2026-11-11 source=observation complexity=simple -->
- When diagnosing a hung process, first list the relevant processes (PID, parent, start time, CPU), then dump their stacks with py-spy and read the library source at the frames that block, before writing any analysis.
<!-- /claude-evolve:rule -->

<!-- claude-evolve:rule id=r_mwbrxmio_yz5v score=5.1 created=2026-11-11 source=observation complexity=simple -->
- After an investigation that finds an open (unfixed) problem, record it in every vault location that tracks that area: a dated analysis draft, RESTORE.md, and STATE.md with an updated 'updated:' date. Mark the problem as 'neopraveno'.
<!-- /claude-evolve:rule -->

<!-- claude-evolve:managed-end -->
