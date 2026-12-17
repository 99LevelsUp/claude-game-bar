---
title: Luau Layout Scripts and Raster Service - Plan
type: feat
date: 2026-12-17
topic: luau-layout-scripts
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Luau Layout Scripts and Raster Service - Plan

## Goal Capsule

- **Objective:** The DOOM bar reads well at every terminal size it meets, from the Pi's small display (58 columns, 3 rows) to terminals 200 columns wide, and a skin can show live images, because each skin decides its own layout every frame.
- **Means:** Skins become Luau scripts built from widgets, run by mlua on current upstream Luau, with a keyed raster service that never blocks a frame. TOML skins and the fit engine's degrade ladder go away.
- **Product authority:** The owner. Decisions dated 17.12.2026. This plan covers area A of the 4.0 per-session scripted bar (issues #174, #175, #177). Area B (#173 per-session process, #176 shared state) is not active scope here.
- **Open blockers:** None.

---

## Product Contract

### Summary

A skin is a short Luau root script that places widgets on the surfaces the host offers. Each widget is a Luau script with its own `init`, `loop` and `finalize`, size, update rate and state, and it returns a tree of host visuals. The script sets the sizes it cares about, and the host shares out the rest and measures content on request. The host rasterizes image files and script-drawn pixel buffers into glyph cells, cached by a key the script gives. DOOM, Minecraft and the default game are rewritten as scripts, and golden frames judged by the owner replace 3.x layout parity.

### Problem Frame

DOOM's bar changes badly when the terminal is resized. The boxes with metrics shrink, lose decoration, drop out and switch cases in a fixed order (`crates/gamebar-core/src/layout/fit.rs:14-24`), and no skin can say which part matters at which size. The owner has no particular fix in mind, but the result has to look deliberate at every width, and now also at every height: the Pi's built-in display gives 58×13 cells, where DOOM needs a 3-row form.

The next skin, WC3, needs moving images: portraits, later a 3D render (#75) and a minimap. The raster today converts one image file synchronously and keeps nothing in memory (`crates/gamebar-core/src/raster/asset_raster.rs:12-15`). A skin cannot draw its own pixels, and a slow conversion would stall the frame.

The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`) deferred Luau to 4.x and expressed the three JavaScript programs as data (R17, R18, KTD10). That bet held for the programs we had, but it left layout as fixed TOML trees, which cannot fix the problem above.

### Key Decisions

- **Luau on mlua with current upstream Luau.** Governs R1, R2. (session-settled: user-approved — chosen over ruau and over our own Rust port of Luau: ruau 0.4.0 runs a numeric `for` with a builtin call in its limit wrongly and silently, and a port means about 52k lines of C++; chosen over Lua 5.5 for Luau's built-in sandbox, the `buffer` type and typed contract definitions.)
- **Widgets, not one immediate-mode tree per frame.** Governs R6-R11. (session-settled: user-directed — chosen over a root script that returns the whole tree every frame: per-widget update rate, state and failure isolation, at the cost of a larger contract.)
- **Hybrid sizing.** Governs R15-R17. (session-settled: user-approved — chosen over host-only fit and over absolute sizes from the script: a script cannot know content widths without `measure()`, and the host alone cannot know what matters.)
- **No automatic degrade; the script decides breakpoints.** Governs R17.
- **Every skin rewritten as a script; TOML skins removed.** Governs R27-R29. (session-settled: user-approved — chosen over keeping TOML skins as a host function for scripts: one layout path instead of two.)
- **Authors are the project only, for now.** The contract is versioned without a compatibility promise until it is made public. Governs R5, R13. (session-settled: user-directed — chosen over designing for third-party authors in 4.0.)
- **Options declared by the skin.** Governs R18. (session-settled: user-approved — chosen over free-form user settings passed through unchecked.)
- **Raster from files and from script pixel buffers in 4.0.** Governs R19-R23. (session-settled: user-approved — chosen over files only: WC3 needs pixels the skin computes, and later sources plug in the same way.)
- **Golden frames replace 3.x layout parity.** Governs R30. (session-settled: user-directed — chosen over keeping byte parity with 3.x for layout: quality now matters more than sameness, and the snapshots are removed in a later cleanup.)
- **The last resort is Rust, never a script**, so a broken Luau runtime still leaves a readable bar. Governs R26.

### Requirements

**Script engine and sandbox**

- R1. Skins run as Luau on mlua over current upstream Luau, built natively for every shipped platform, arm64 Linux included.
- R2. The sandbox removes `loadstring`, `require`, `getfenv`, `setfenv` and `newproxy`; a script reaches the host only through the contract's functions.
- R3. Every call into a script runs under a deadline enforced by interrupt, and a call past it is stopped and counts as a failure.
- R4. Each script runs under a memory cap; after a memory error the host collects garbage and counts the call as a failure.
- R5. The sandbox protects the bar from mistakes and runaway loops, not from a hostile author.

**Skin and widget contract**

- R6. A skin is a root script plus widgets that live in its game's package; the host loads a widget by name from that package.
- R7. The root script and every widget have the same shape: `init` once, `loop` repeatedly, `finalize` optionally at the end.
- R8. Each frame the root script receives the surfaces with their sizes and optional usable-cell masks, the metrics, the time and the skin's options, and returns which widgets go where on which surface.
- R9. A widget receives its box size, the metrics, the options and its own state, and returns a tree of host visuals.
- R10. A widget declares how often its `loop` runs; between runs the host draws the widget's last tree.
- R11. A widget's state survives while the widget is hidden and is dropped when the skin changes or the bar restarts.
- R12. The visual vocabulary starts from today's container and metric node kinds plus a raster image, and a new kind never breaks an existing script.
- R13. A skin names the contract version it was written for, and the host refuses a version it does not know.
- R14. Surface sizes come with every call; no row or column limit is hard-coded in a skin or the host.

**Sizing**

- R15. A script may set the size of any element; elements without one share the remaining space as the host distributes it.
- R16. The host offers `measure()`, which returns the natural size of a visual before the script places it.
- R17. The host never shrinks, drops or swaps an element on its own; content that does not fit is cut at its box and may carry a marker.

**Options**

- R18. A skin declares its options with a type and a default; the host checks the user's values against them, passes the result to `init` and `loop`, and uses the default with a warning for a bad value.

**Raster service**

- R19. A script can ask the host to turn an image file or a pixel buffer it drew into glyph cells at a given height, glyph step and background.
- R20. Every request carries a key from the script, and the same key returns the cached result; for a file the host adds the file's identity, so a changed file is never served from an old entry.
- R21. A request never blocks `loop`: it returns at once with a handle and a freshness flag, and until conversion finishes the widget draws the last good result or a placeholder.
- R22. A later pixel source, such as the 3D renderer (#75) or a minimap, plugs in as a new source without changing the handle and freshness contract.
- R23. Cells sent to a Raster surface are width-1 characters of the Basic Multilingual Plane only.

**Failures**

- R24. A widget that fails draws a red `!` in its box, and the rest of the bar draws on.
- R25. A root script that fails sends the session to the default game's skin.
- R26. When the default skin also fails or Luau cannot start, Rust draws a one-line error.

**Games**

- R27. DOOM, Minecraft and the default game are rewritten as scripts, DOOM first.
- R28. DOOM is designed for 58×3 and for 5 rows at 80, 120, 160 and 200 or more columns, so it responds to rows as well as columns.
- R29. The mugshot, hotbar-highlight and conversation data forms move to Luau, and the TOML skin loader, the fit degrade ladder and the data-form engine are removed.

**Verification**

- R30. Golden frames of DOOM at the sizes of R28 render from fixed metrics, live in the repo outside CI, and are accepted by the owner.
- R31. The cost of `loop` is measured on the Pi at the surfaces' frame rates; a skin over budget lowers its widgets' rates, and the contract stays as it is.
- R32. A recorded trace replays a skin to the same frames, because the trace keeps what each `loop` call got from the raster service: key, content identity and freshness.

### Key Flows

- F1. One frame
  - **Trigger:** A metric update, a surface resize or the frame clock.
  - **Steps:** The host gathers surfaces, metrics and options and calls the root `loop` (R8). For each placed widget whose rate is due it calls the widget's `loop` (R9, R10), otherwise it reuses the last tree. It sizes elements the scripts left open (R15) and resolves raster handles to the cells ready now (R21). It draws each surface, with a red `!` for a failed widget (R24).
  - **Outcome:** Every surface shows the skin's current layout, and no script call or raster conversion held the frame past its deadline (R3, R21).

```mermaid
flowchart TB
  A[Frame trigger] --> B[Root loop: surfaces, metrics, options]
  B --> C[Widget placements per surface]
  C --> D{Widget due?}
  D -->|yes| E[Widget loop returns a visual tree]
  D -->|no| F[Reuse last tree]
  E --> G[Host sizes open elements, measure on request]
  F --> G
  G --> H[Raster handles resolved: fresh or last good]
  H --> I[Draw surfaces]
  E -->|error, deadline, memory| J[Red ! in the widget's box]
  J --> I
```

### Acceptance Examples

- AE1. Covers R21. Given a widget asks for a key not yet cached, when its `loop` runs, then it gets a handle marked not fresh and draws a placeholder, and a later frame gets the same handle marked fresh.
- AE2. Covers R20. Given a file was converted under a key, when the file changes on disk and the widget asks with the same key, then the host converts it again.
- AE3. Covers R24, R25. Given a widget throws, when the frame draws, then its box shows a red `!` and the other widgets draw; given the root script throws, then the session draws the default game's skin.
- AE4. Covers R17. Given a label wider than the box the script gave it, when the frame draws, then the label is cut at the box and nothing else moves or disappears.
- AE5. Covers R18. Given a user sets an option to a value its declared type rejects, when the skin starts, then the skin gets the default and the bar shows a warning.
- AE6. Covers R11. Given a widget the root script hides at 58 columns, when the terminal widens to 120 and the widget shows again, then it continues with its earlier state; after a skin change it starts from `init`.
- AE7. Covers R10. Given a widget with a rate of 2 per second on a surface drawn 30 times a second, when a second passes, then its `loop` ran at most twice and the other frames drew its last tree.

### Scope Boundaries

- One bar process per session (#173) and the shared-state file (#176) are area B. This contract must also run in today's shared daemon.
- The 3D renderer (#75) and the minimap are later raster sources; 4.0 only keeps the API ready for them (R22).
- Sharing widgets between games is deferred.
- Public skin authoring, a compatibility promise and protection against hostile skins are deferred.
- #178 (the fit engine and TOML skins as host functions) is superseded by this plan and will be closed.
- Byte parity with 3.x for layout is dropped; what the corpus still checks is a planning question.

<!-- ce-section: work-relationships -->
### How This Work Fits Together

This plan covers area A: the script contract, the raster service and their test bench. The breakdown below is the current understanding, not a committed roadmap.

- Area B, one bar process per session (#173) and the structured shared-state file with a lock (#176): can proceed independently of this plan, and its brainstorm follows next.
- The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`): this plan replaces its R17, R18 and KTD10 (scripts as data, Luau later) and the TOML skin format; its R38 (DOOM within 5 rows) is carried by R28.
- WC3 skin: depends on this plan, chiefly on R19-R22.
- 3D portraits (#75) and the minimap: depend on R22.

### Dependencies / Assumptions

- mlua 0.12.3 with the `luau` feature builds upstream Luau through `luau0-src`. A spike measured about 155 µs per `loop` call on Windows and 111 µs on the Pi, with a cold start of 1.3-3 ms.
- The glyph converter already takes decoded pixels (`raster::glyph_render::convert_image`, `crates/gamebar-core/src/raster/glyph_render.rs:81`); pixel buffers from scripts need a new path into it, not a new converter.
- Recorded and replayed renders (the trace, R45 of the 4.0 plan) rely on the raster reading its disk cache every time, so any memory cache added for R20 must not change what a replay sees (R32).
- The mod's surfaces set the limits: under the prompt at most 5 rows at about 11 frames a second, text only; the band, pane and underlay take Raster at 30-60 frames a second.

### Outstanding Questions

**Deferred to Planning**

- Deadline and memory values per call, and whether the 3.x cooldown (2 s doubling to 10 min) carries over after a failure.
- Which of today's node kinds survive (R12); `Switch` and the fit-driven parts may have no role once scripts decide.
- What events, beyond metrics and time, `loop` receives.
- The placeholder's look and how long a last good result may stand in.
- What the usable-cell mask looks like and which surfaces send one.
- Golden-frame sizes for Minecraft and the default game.
- What remains of the 3.x corpus once layout parity is gone.

### Sources / Research

- Ideation: `docs/ideation/2026-12-17-per-session-scripted-bar-ideation.html`
- Issues: #173, #174, #175, #176, #177, #178, #75
- Script interface today: `crates/gamebar-core/src/script/mod.rs:76-93`, `crates/gamebar-core/src/skin/scripts.rs`
- Fit and degrade order: `crates/gamebar-core/src/layout/fit.rs:1-25`
- Raster and cache key: `crates/gamebar-core/src/raster/asset_raster.rs`, `crates/gamebar-core/src/raster/glyphs.rs:25`
- Placements and surfaces: `crates/gamebar-core/src/skin/placements.rs`
- Data forms to port: `packages/doom/scripts/mugshot.toml`, `packages/minecraft/scripts/hotbar-highlight.toml`, `packages/minecraft/conversations/minecraft.toml`
