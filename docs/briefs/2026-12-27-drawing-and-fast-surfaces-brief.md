# Brief: drawing, fast surfaces and clicks

Date: 27.12.2026. Input for ideation, then for the plan section G2 of
[the M2 plan](../plans/2026-12-24-0340-feat-m2-images-and-game-skins-plan.md). Requirements are those of
[the specification](../spec/4.0-spec.md); where this brief and the specification differ, the
specification holds until the owner decides otherwise.

## Goal

A skin author can draw what no element offers today, let it move smoothly, and let the user click it.
Today a skin is limited to texts, bars, graphs, lists and images under the prompt, in at most five rows
and at most ten frames a second, and nothing of it can be clicked.

It is the last part of M2, and what M3 (3D, minimap) and M3.1 (the WC3 skin) stand on.

## What belongs to it

| Requirement | What it asks for | State |
|---|---|---|
| EL-52 | `canvas`: an object of its own, into which `load` draws an image; its form is fixed now, so that M3 only adds drawing methods | not built |
| EL-53 | `marks`: marks placed on an axis by position | not built in Luau |
| SURF-12 | the band above the prompt, the pane and the underlay, each on its own clock at 30 to 60 frames a second, as the skin asks | not built; a skin may already have the functions `above`, `pane` and `underlay`, which nothing calls |
| SURF-13 | clicks on `link` and `on_click` wherever Claude Code delivers them | not built; both properties are in the contract |
| RAS-5 | only characters of width 1 from the Basic Multilingual Plane in the mod's `Raster` element | not built |
| PERF-7 | the cost of a whole frame at each fast surface's rate | not measured |
| EL-61 | installing a font for a glyph set that the terminal lacks, an emoji font first | not built |
| DEV-11 | replay of a recorded trace of a skin to the same frames | not built; `replay.rs` plays back recorded metrics of 3.x for a test and is something else |

Not part of it: 3D (RAS-7), the minimap (RAS-6, RAS-8), the WC3 skin, a skin editor, actions into Claude
Code on a click, new metrics. The settings window (EL-60, EL-62) is done.

## Decided by the owner, not open to ideation

- The bar stays under the prompt. Ideally each visual element can also stand where it suits it best, on
  any surface that a mod offers (16.12.2026).
- One script per skin and one function per surface. `link` and `on_click` exist on every element, and a
  click is never the only way to an information.
- Rust and Luau, with the TypeScript mod as a thin layer that only draws and passes on.
- The bar never asks Claude Code for a shorter refresh interval.
- The contract fixes the meaning of the tree and the rectangle of each element; the drawing inside may
  get better.
- No automatic detection of what a terminal draws. Every glyph set is on, and the user switches off in
  the settings window those that look wrong (27.12.2026).
- Two more elements are wanted: a gauge like a voltmeter, and clocks, for the cockpit of an aeroplane
  (27.12.2026).
- Smooth animation is the long-term goal.
- Nothing of this reaches `master` before 4.0.0 is released.

## What is known of the ground

"Observed" was seen running, "declared" is read from the type declarations of the mod interface and was
not tried. Prototype: Claude Code 2.1.348, Windows Terminal, 133 x 56, fullscreen. Declarations: 2.1.345.
The installed version is 2.1.358 now, so what a design rests on has to be checked again.

| Surface | Draws | Rows | Speed | Clicks |
|---|---|---|---|---|
| status line under the prompt | text with colours and links; refuses `Raster` and `Button` (observed) | at most 5 (observed) | about 11 a second (observed) | none for `on_click`; a link is one the terminal opens itself (declared) |
| band above the prompt | `Raster`, `Button`, text (observed) | up to half the window (declared) | 28 blits a second when 30 are asked, 51 when 60 are (observed) | not measured |
| pane | the same (observed) | the pane's own | the same (observed) | `Button` works: the settings window was used that way on 27.12.2026 (observed, fullscreen) |
| underlay | `Raster`, text; refuses `Button` (observed) | the whole window, only fullscreen, only where the interface left blanks (declared) | the same (observed) | never (declared) |
| beside the prompt | nothing was seen, and no error (observed) | unknown | unknown | refuses `Button` (observed) |

- **`Raster`** has no children, no `hover` and no `onPress` (declared). It takes characters of width 1
  from the Basic Multilingual Plane and refuses the whole drawing for one other character. It paints
  1024 pairs of colours at once and the rest as the nearest of them (declared).
- **Glyph sets in a `Raster`.** By their code points these fit: `half`, `eighths`, `box`, `braille`,
  `quadrant`, `diagonal`, and parts of `triangle` and `shade`; `powerline` lies in the private area and
  has to be tried. `emoji`, `sextant`, `octant`, `wedge`, `line`, `slant`, `circle`, `separated`,
  `sixteenth` and `large` do not. So the finest pictures of today are possible under the prompt only, and
  the icons of both game skins are emoji.
- **Cost in Claude Code** over idle: 1 % of a core at 10, 8 to 9 % at 30 and 15 to 17 % at 60 frames asked
  for (observed, Windows). Never measured on the Raspberry Pi.
- **How it looks:** 60 is smooth everywhere; at 30 the band stutters slightly, pane and underlay do not;
  at 10 steady motion jerks (observed).
- **Redraws without a `Raster`** are declared as ten a second at most, and thirty for a shown pane and
  an expanded band. Not measured.
- **`Client`**, an element found only after this brief was first written: a module of the plugin with
  its own clock that hears the pointer in cells. It is declared for the pane, the band, beside the
  prompt and, without pointer and keys, for the underlay. Its tree takes no `Raster` and no `Image`,
  and what it is given may have 100,000 characters. Not tried.
- A surface knows neither its place on the screen nor the terminal's background colour.
- **The bar's own limits:** 20 ms for a surface function, 5 ms for a resume, 30 ms for all scripts of a
  frame, 32 MiB for a skin. A frame at 60 a second lasts 16 ms, at 30 a second 33 ms. A session costs at
  most 2.9 % of a core and 7.1 MiB on Windows, 0.7 % and 3.2 MiB on the Raspberry Pi, under the prompt.
- **Published skins reach older bars.** A skin is updated within a day, a bar only with its plugin. What a
  new skin uses must not break a bar that does not know it.

## The problems that need ideas

1. **What a canvas is.** Which object a script holds, in which unit it draws (cells, parts of a cell or
   pixels), how it lies in the tree and is composed with the elements around it, what it costs when it
   changes each frame, and how the same drawing looks with fine glyphs under the prompt and with coarse
   ones in a `Raster`. Lines and arcs can be real line glyphs or converted pixels; the first are sharp and
   limited in direction, the second free and coarse. The form chosen now must carry 3D and the minimap.
2. **Clicks without a target.** SURF-13 wants the topmost element at the cell, but a `Raster` takes no
   press and a `Button` is no fast surface. How can a surface be both quick and clickable, or how does an
   author choose?
3. **Time for 30 to 60 frames.** Where motion comes from: a script called each frame, movements that the
   bar carries out itself, frames made ahead. What a slow script does to the other surfaces, and how the
   cost stays small while nothing moves or nobody looks.
4. **One skin on many surfaces.** What a skin does when a surface is absent (no fullscreen, a collapsed
   band, a closed pane, another plugin's rows), who opens a pane and when, and what the user can switch
   off. A bar that covers the conversation unasked is a nuisance.
5. **Pictures and icons in a `Raster`** without emoji and without the fine sets, and with 1024 pairs of
   colours.
6. **Growing the contract.** How a skin says what it needs and asks what the bar can do, so that a new
   skin still draws on an older bar; and how mod and process agree on frames for several surfaces without
   breaking today's protocol.
7. **Fonts.** Which font from which source under which licence, how it is checked and installed for the
   user alone, and how the terminal is brought to use it, for installing alone changes nothing that is
   drawn. Whether this is worth its cost now that the settings window lets the user leave out a set.
8. **Replay.** What it is needed for first: finding the cause of a fault that a user reports, tests of
   motion, or showing skins; and the smallest form that does it.

## Open decisions of the owner

Ideation may prepare them with options and a recommendation, and settles none of them.

- **D-A: free drawing now or later.** The specification puts only `load` into M2 and lines, shapes and
  pixels into M3. On 27.12.2026 the owner agreed to start this planning after a description that named free
  drawing of lines and shapes as part of it, and had just asked for line and arc glyphs. An earlier
  decision (17.12.2026, issue #175) wanted pixel buffers from scripts already in 4.0. Either drawing moves
  forward into this work, or this work brings the canvas with `load` alone.
- **D-B: which version carries it:** one release 4.1 with everything, or several smaller ones.
- **D-C: fonts and replay:** whether they stay in this work or wait.
- **D-D: surfaces switched on by a skin or by the user** (problem 4).

## What a good result looks like

- An author draws an instrument of their own, for example an artificial horizon or a needle gauge, in a
  few dozen lines of Luau, and it moves smoothly in the band or the pane.
- A bar that shows only its five rows under the prompt costs no more than today.
- The Raspberry Pi over SSH stays usable; a rate that it cannot hold falls instead of stalling the rest.
- Every claim about Claude Code that the design depends on was observed on the current version first.
- The two game skins keep working unchanged.

## Related

Issues #154 (mod surfaces, prototype results), #36 (line glyphs), #175 (raster service), #177 (test bench
with replay), #32 (pace of animation for each element), #196 (metrics read by a coroutine), #28 and #29
(WC3 parts), #75 (3D). Earlier ideation: `docs/ideation/2026-11-15-line-art-glyphs.md`.
Measurements: `docs/measurements/m1-gates.md` on `master`.
