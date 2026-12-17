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

- **Objective:** The game bars read well at every terminal size they meet, from the 3 rows DOOM gets on the Pi's small display (58 columns) to terminals 200 columns wide, and a skin can show live images.
- **Means:** Skins become Luau scripts built from widgets, run by mlua on current upstream Luau, and decide their own layout every frame. A keyed raster service never blocks a frame. TOML skins and the fit engine's degrade ladder go away.
- **Product authority:** The owner. Decisions dated 17.12.2026. This plan covers area A of the 4.0 per-session scripted bar (issues #174, #175, #177). Area B (#173 per-session process, #176 shared state) is not active scope here, but this plan runs on #173.
- **Open blockers:** None.

---

## Product Contract

### Summary

A skin is a short Luau root script that places widgets on the surfaces the host offers. Each widget is a Luau script with its own `init`, `loop` and `finalize`, size, update rate and state, and it returns a tree of host visuals. Widgets may overlap in a z order and take any shape their drawn cells give them. The script sets the sizes it cares about, and the host shares out the rest and measures content on request. The host rasterizes image files and script-drawn pixel buffers into glyph cells, cached by a key the script gives. DOOM, Minecraft and the default game are rewritten as scripts, and golden frames judged by the owner replace 3.x layout parity.

### Problem Frame

DOOM's bar changes badly when the terminal is resized. The boxes with metrics shrink, lose decoration, drop out and switch cases in a fixed order (`crates/gamebar-core/src/layout/fit.rs:14-24`), and no skin can say which part matters at which size. The owner has no particular fix in mind, but the result has to look deliberate at every width, and now also at every height: the Pi's built-in display gives 58×13 cells, where DOOM needs a 3-row form.

The next skin, WC3, needs moving images: portraits, later a 3D render (#75) and a minimap with icons drawn over it. The raster today converts one image file synchronously and keeps nothing in memory (`crates/gamebar-core/src/raster/asset_raster.rs:12-15`). A skin cannot draw its own pixels, and a slow conversion would stall the frame.

The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`) deferred Luau to 4.x and expressed the three JavaScript programs as data (R17, R18, KTD10). That bet held for the programs we had, but it left layout as fixed TOML trees, which cannot fix the problem above.

### Key Decisions

- **Luau on mlua with current upstream Luau.** Governs R1, R2. (session-settled: user-approved — chosen over ruau and over our own Rust port of Luau: ruau 0.4.0 runs a numeric `for` with a builtin call in its limit wrongly and silently, and a port means about 52k lines of C++; chosen over Lua 5.5 for Luau's built-in sandbox, the `buffer` type and typed contract definitions.)
- **Widgets, not one immediate-mode tree per frame.** Governs R6-R11. (session-settled: user-directed — chosen over a root script that returns the whole tree every frame: per-widget update rate, state and failure isolation, at the cost of a larger contract.)
- **Widgets overlap in a z order and take any shape.** Governs R15. (session-settled: user-directed — chosen over widgets that never overlap: WC3 needs frames over portraits and icons over a minimap, and widgets may be round or a frame with a hole.)
- **Hybrid sizing.** Governs R16-R18. (session-settled: user-approved — chosen over host-only fit and over absolute sizes from the script: a script cannot know content widths without `measure()`, and the host alone cannot know what matters.)
- **No automatic degrade; the script decides breakpoints, and a cut is always marked.** Governs R18. (session-settled: user-approved — chosen over an optional marker and over a host rule that hides numbers that do not fit: a number cut mid-value reads as a different number.)
- **Every skin rewritten as a script; TOML skins removed.** Governs R31-R33. (session-settled: user-approved — chosen over keeping TOML skins as a host function for scripts: one layout path instead of two.)
- **The named 3.x variants are dropped.** Governs R31. (session-settled: user-directed — chosen over one DOOM skin with a density option and over separate scripts per variant: one DOOM that fits its size.)
- **Authors are the project only, for now.** The contract is versioned without a compatibility promise until it is made public. Governs R5, R13. (session-settled: user-directed — chosen over designing for third-party authors in 4.0.)
- **Options declared by the skin.** Governs R19. (session-settled: user-approved — chosen over free-form user settings passed through unchecked.)
- **Raster from files and from script pixel buffers in 4.0.** Governs R20-R26. (session-settled: user-approved — chosen over files only: WC3 needs pixels the skin computes, and later sources plug in the same way.)
- **One cell belongs to the host.** Governs R30. (session-settled: user-approved — chosen over passing warnings to the script and over log-only warnings: a skin could hide them.)
- **Golden frames replace 3.x layout parity, with a reporting sweep beside them.** Governs R34, R35. (session-settled: user-directed — chosen over keeping byte parity with 3.x for layout: quality now matters more than sameness, and the snapshots are removed in a later cleanup.)
- **The last resort is Rust, never a script**, so a broken Luau runtime still leaves a readable bar. Governs R29.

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
- R8. The root script receives the surfaces with their sizes and optional usable-cell masks, the metrics, the time and the skin's options, and returns placements; each placement names a widget, an id, arguments, a surface, a box and a z order.
- R9. A widget instance receives its box size, its placement's arguments, the metrics, the options and its own state, and returns a tree of host visuals.
- R10. A widget declares how often its `loop` runs, and between runs the host keeps its drawn cells; a change of its box size runs `loop` at once, outside that rate.
- R11. State belongs to a placement id: it survives while the placement is hidden, is dropped when the skin changes or the bar restarts, and the same widget under two ids runs as two instances.
- R12. The visual vocabulary starts from today's container and metric node kinds plus a raster image, and a new kind never breaks an existing script.
- R13. A skin names the contract version it was written for, and the host refuses a version it does not know.
- R14. Surface sizes come with every call; no row or column limit is hard-coded in a skin or the host.

**Composition**

- R15. Placements may overlap: the host composes them in z order, and a cell a widget leaves undrawn shows the layer beneath, so a widget can be round or a frame with a hole.

**Sizing**

- R16. A script may set the size of any element; elements without one share the remaining space as the host distributes it.
- R17. The host offers `measure()`, which returns the natural size of a visual before the script places it.
- R18. The host never shrinks, drops or swaps an element on its own; content that does not fit is cut at its box, and every cut ends with a `…` marker.

**Options**

- R19. A skin declares its options with a type and a default; the host checks the user's values against them, passes the result to `init` and `loop`, and uses the default with a warning (R30) for a bad value.

**Raster service**

- R20. A script can ask the host to turn an image file or a pixel buffer it drew into glyph cells at a given height, glyph step and background.
- R21. A result is identified by the script's key together with the conversion parameters, and the same identity returns the cached result; for a file the host adds the file's identity, and for a pixel buffer the script gives a new key when its pixels change.
- R22. A request never blocks `loop`: it returns at once with a handle and a freshness flag, and until conversion finishes the widget draws the last good result or a placeholder.
- R23. Pending conversions and cached results are bounded; a newer request for the same key supersedes an older one still waiting, and overload never removes the last good result a widget is drawing.
- R24. A static image with an overlay that changes often, such as a minimap with moving icons, does not convert the static part again for each frame.
- R25. A later pixel source, such as the 3D renderer (#75), plugs in as a new source without changing the handle and freshness contract.
- R26. Cells sent to a Raster surface are width-1 characters of the Basic Multilingual Plane only.

**Failures**

- R27. A widget that fails draws a red `!` in its box, and the rest of the bar draws on.
- R28. A root script that fails sends the session to the default game's skin.
- R29. When the default skin also fails or Luau cannot start, Rust draws a one-line error.
- R30. The host owns the last cell of the last row under the prompt: a rejected option, a skin fallback or a host error shows there as a red `!` for a limited time, drawn over the script's output.

**Games**

- R31. DOOM, Minecraft and the default game are rewritten as scripts, DOOM first; the 3.x variants `doom-minimal`, `doom-compact` and `doom-line` are dropped, and their names select `doom`.
- R32. Each of the three games is designed for 58×3 and for 5 rows at 80, 120, 160 and 200 or more columns, and the default game reads at any size because it stands in for every failed skin (R28).
- R33. The mugshot, hotbar-highlight and conversation data forms move to Luau, and the TOML skin loader, the fit degrade ladder and the data-form engine are removed.

**Verification**

- R34. Golden frames of each game at the sizes of R32 render from fixed metrics, live in the repo outside CI, and are accepted by the owner.
- R35. A sweep outside CI renders each game from fixed metrics at every width from 58 to 200 and every height from 1 to 5 rows, and reports each failed widget and each cut; it stores nothing and fails nothing.
- R36. The cost of a whole frame, script calls plus the host's composing and drawing, is measured on the Pi at each surface's frame rate; a skin over budget lowers its widgets' rates, and the contract stays as it is.
- R37. A recorded trace replays a skin to the same frames: it keeps each script call's outcome and the raster cells each frame drew, and replay applies them instead of timing calls or converting again.

### Key Flows

- F1. One frame
  - **Trigger:** A metric update or a surface resize runs the root `loop`; each surface's own clock runs that surface's frames.
  - **Steps:** The root `loop` returns placements (R8), which stand until the root runs again. On a surface's frame the host runs only the widgets on that surface whose rate is due or whose box changed (R10). It sizes elements the scripts left open (R16), resolves raster handles to the cells ready now (R22), composes the placements in z order (R15) and redraws only that surface. A failed widget shows a red `!` (R27), and host warnings take the host's cell (R30).
  - **Outcome:** Every surface shows the skin's current layout at its own rate, and no script call or raster conversion held a frame past its deadline (R3, R22).

```mermaid
flowchart TB
  A[Metric update or resize] --> B[Root loop returns placements]
  B --> P[Placements stand until the next root run]
  C[Surface clock tick] --> D{Widget on this surface due, or box changed?}
  P --> D
  D -->|yes| E[Widget loop returns a visual tree]
  D -->|no| F[Keep the widget's drawn cells]
  E --> G[Host sizes open elements, measure on request]
  F --> H
  G --> H[Raster handles resolved: fresh or last good]
  H --> I[Compose in z order, redraw this surface]
  E -->|error, deadline, memory| J[Red ! in the widget's box]
  J --> I
```

### Acceptance Examples

- AE1. Covers R22. Given a widget asks for a key not yet cached, when its `loop` runs, then it gets a handle marked not fresh and draws a placeholder, and a later frame gets the same handle marked fresh.
- AE2. Covers R21. Given a file was converted under a key, when the file changes on disk and the widget asks with the same key, then the host converts it again.
- AE3. Covers R27, R28. Given a widget throws, when the frame draws, then its box shows a red `!` and the other widgets draw; given the root script throws, then the session draws the default game's skin and the host's cell shows a red `!`.
- AE4. Covers R18. Given a number wider than the box the script gave it, when the frame draws, then it is cut at the box and ends with `…`, and nothing else moves or disappears.
- AE5. Covers R19, R30. Given a user sets an option to a value its declared type rejects, when the skin starts, then the skin gets the default and the host's cell shows a red `!`.
- AE6. Covers R11. Given a placement the root script hides at 58 columns, when the terminal widens to 120 and the placement shows again, then it continues with its earlier state; after a skin change it starts from `init`.
- AE7. Covers R10. Given a widget with a rate of 2 per second on a surface drawn 30 times a second, when a second passes with no resize, then its `loop` ran at most twice and the other frames kept its drawn cells.
- AE8. Covers R10. Given the same widget, when the terminal narrows and its box shrinks, then its `loop` runs in that frame, whatever its rate.
- AE9. Covers R8, R11. Given one bar widget placed twice with ids `5h` and `7d` and different metric arguments, when both draw, then each shows its own metric and keeps its own state.
- AE10. Covers R15. Given a frame widget at z 2 that draws only its border over a portrait at z 1, when the surface draws, then the portrait shows through the hole.
- AE11. Covers R24. Given a minimap whose base image never changes and whose icons move every frame, when frames draw, then the base image is converted once.

### Scope Boundaries

- This plan runs in one bar process per session (#173); it is not built to run in today's shared daemon. The shared-state file (#176) is area B.
- The 3D renderer (#75) is a later raster source; 4.0 only keeps the API ready for it (R25).
- Sharing widgets between games is deferred.
- Public skin authoring, a compatibility promise and protection against hostile skins are deferred.
- #178 (the fit engine and TOML skins as host functions) is superseded by this plan and will be closed.
- Byte parity with 3.x for layout is dropped; what the corpus still checks is a planning question.

<!-- ce-section: work-relationships -->
### How This Work Fits Together

This plan covers area A: the script contract, the raster service and their test bench. The breakdown below is the current understanding, not a committed roadmap.

- Area B, one bar process per session (#173): this plan depends on it and lands with it or after it. Its brainstorm follows next.
- Area B, the structured shared-state file with a lock (#176): can proceed independently of this plan.
- The 4.0 plan (`docs/plans/2026-12-07-1751-refactor-rust-rewrite-plan.md`): this plan replaces its R17, R18 and KTD10 (scripts as data, Luau later), the TOML skin format, the named variants and R23's switch to a one-row skin on the status line, since the root script now sees every surface; its R38 (every bundled skin within 5 rows) is carried by R32.
- WC3 skin: depends on this plan, chiefly on R15 and R20-R24.
- 3D portraits (#75): depend on R25.

### Dependencies / Assumptions

- mlua 0.12.3 with the `luau` feature builds upstream Luau through `luau0-src`. A spike measured about 155 µs per `loop` call on Windows and 111 µs on the Pi, with a cold start of 1.3-3 ms.
- The glyph converter already takes decoded pixels (`raster::glyph_render::convert_image`, `crates/gamebar-core/src/raster/glyph_render.rs:81`); pixel buffers from scripts need a new path into it, not a new converter.
- The 4.0 plan measured a full DOOM render at 23-33 ms, which is why frames redraw per surface and per changed widget (F1, R36).
- The mod's surfaces set the limits: under the prompt at most 5 rows at about 11 frames a second, text only; the band, pane and underlay take Raster at 30-60 frames a second.

### Outstanding Questions

**Deferred to Planning**

- Deadline and memory values per call; whether a failed widget or root is retried after a cooldown, and whether the session returns to its chosen skin (3.x: 2 s doubling to 10 min).
- How long builtins that run natively, such as the string pattern functions, may run, since the interrupt does not fire inside them.
- The transparency rule for a raster glyph cell whose one colour is transparent, where the lower layer's colour fills that half (R15).
- How R24 composes an overlay over a cached base: icons as glyph widgets in a higher z, pixels composed before conversion, or both.
- The cap on a request's glyph step per surface, so octant cells never reach a Raster surface (R26).
- Which of today's node kinds survive (R12); `Switch` and the fit-driven parts may have no role once scripts decide.
- What events, beyond metrics and time, `loop` receives.
- The placeholder's look, how long a last good result may stand in, and the limits of R23.
- What the usable-cell mask looks like and which surfaces send one.
- How long the host's warning stays and where a reader finds its detail (R30).
- What remains of the 3.x corpus once layout parity is gone.

### Sources / Research

- Ideation: `docs/ideation/2026-12-17-per-session-scripted-bar-ideation.html`
- Issues: #173, #174, #175, #176, #177, #178, #75
- Script interface today: `crates/gamebar-core/src/script/mod.rs:76-93`, `crates/gamebar-core/src/skin/scripts.rs`
- Fit and degrade order: `crates/gamebar-core/src/layout/fit.rs:1-25`
- Raster and cache key: `crates/gamebar-core/src/raster/asset_raster.rs`, `crates/gamebar-core/src/raster/glyphs.rs:25`
- Placements and surfaces: `crates/gamebar-core/src/skin/placements.rs`
- Skins today: `src/games/doom/doom.toml`, `src/games/minecraft/minecraft.toml`, `src/games/default/`
- Data forms to port: `packages/doom/scripts/mugshot.toml`, `packages/minecraft/scripts/hotbar-highlight.toml`, `packages/minecraft/conversations/minecraft.toml`
