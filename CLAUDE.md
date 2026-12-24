# claude-game-bar

A bar for the Claude Code CLI that draws the session as a game HUD (DOOM, Minecraft) under the prompt.

## Language

All written artifacts in this project must be in **English only**: code, comments, documentation, commit messages, ideation docs, README.

Spoken communication with the user is in Czech.

## Project Overview

A platform plus game data, written in Rust, with a thin TypeScript Claude Code mod in front of it. The platform reads the Claude Code session (usage, rate limits, model, project, agents, tasks, system), turns it into raw metric values and a game-neutral reaction, and draws a skin. A skin is an entry point into a TOML tree of shared nodes (containers and metric visuals); a game is only a folder of data: a manifest, one skin file of named skins, and assets published as their own npm package. Nothing in the platform knows about a particular game; games are reached only through the registry. The skin engine's design is `docs/ideation/2026-11-20-skin-component-system.md`.

Each session's bar is one process, `claude-game-bar bar`, the child of the Claude Code mod in `mod/`. The mod and the process speak JSON lines over the process's stdin and stdout; there is no shared daemon and no statusLine command. The version is 4.0, in development; claude-game-bar 3.x (Node.js and bash) is discontinued and is not in this repository.

Layout:
- `crates/gamebar-core/`: the render core. Metrics and the reaction (`metrics/`), the game registry (`games.rs`), skin selection (`select.rs`), the skin loader, variables and expression language (`skin/`), containers and visuals (`nodes/`), fit and draw (`layout/`), the image raster (`raster/`), the platform's chat library (`chat.rs`) and the data engine for skin scripts (`script/`). It does no I/O of its own: every read and write goes through a `Host`, so recorded inputs replay exactly.
- `crates/gamebar/`: the `claude-game-bar` binary. Modes: `--version`, `bar` (one session's whole bar, `bar/`) and `retire-3x`. Also the live host (`host/`), the asset store that fetches pinned asset packages from the npm registry (`assets/`), the file lock, the runtime directory and the install records (`install/`, `identity.rs`).
- `crates/xtask/`: developer tooling (`cargo xtask measure`, `cargo xtask spawn-loop`).
- `mod/`: the Claude Code mod, plugin `game-bar`. It starts the binary for each session, forwards the session's data and events to it and draws the frames it returns.
- `games/<game>/`: the bundled games, `game.toml` (the manifest) and `<game>.toml` (its skins as named entries):
  - `default/`: the built-in one-row game, drawn when nothing is chosen;
  - `doom/`: skins `doom` (tall, balanced, compact and line in one tree), `doom-minimal`, `doom-compact` and `doom-line`;
  - `minecraft/`: skin `minecraft`.
- `packages/<game>/`: the game's assets (images, scripts and their TOML data forms, conversation libraries), the source of the npm package `@claude-game-bar/<game>`, pinned by version and integrity in the game's manifest.
- `corpus/`: recorded render cases that the Rust tests replay byte for byte. It is frozen data: no recorded file is edited to make a case pass (`corpus/divergences.md`).

`docs/architecture.md` describes how the bar is built; `CONTRIBUTING.md` describes the pull-request workflow, adding a game and the skin format. Open proposals and bugs are GitHub Issues (`docs/BACKLOG.md` only maps the old backlog IDs).

The DOOM game's mapping: usage headroom is the mugshot's health, the 5h and 7d rate limits and the context window are bars, and the reaction is the face. The Minecraft game's mapping: the 5h rate limit is the hearts, context is hunger, the 7d rate limit is the XP bar, and the rest is a 9-slot hotbar.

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
