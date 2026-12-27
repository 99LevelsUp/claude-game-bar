---
date: 2026-12-27
topic: drawing-and-fast-surfaces
focus: what a skin can draw itself, movement at 30 to 60 frames a second on surfaces beyond the status line, and clicks
mode: repo-grounded
---

# Ideation: Drawing, fast surfaces and clicks

## Grounding Context

**Codebase Context.** The input is [the brief](../briefs/2026-12-27-drawing-and-fast-surfaces-brief.md); its settled decisions hold here too. Paths under `crates/`, `mod/` and `docs/skins.md` are those of `master` at 4.0.0-beta.3.

- A cell holds a ground and nothing, a glyph or a part of a picture. A picture is 8 x 8 coloured parts for each cell, and one glyph with two colours is picked only when the frame is written. Today only PNG files make pictures.
- The core already keeps its surfaces apart. The process around it, the lines to the mod and the mod itself know one surface.
- All scripts of a skin share one Luau state on one thread. A surface function has 20 ms and all scripts of a frame 30 ms.
- The type declarations of Claude Code's mod interface (read in version 2.1.345, while 2.1.358 is installed) name an element `Client`: a module of the plugin that is drawn on the drawing thread, has its own clock and hears the pointer in cells. The brief of the morning did not know it. Nothing about it was tried.
- Redraws are declared as "ten a second at most, thirty in the terminal for a shown pane, expanded band and prompt hint". Not measured.
- A text element refuses escape codes, so each run of one colour is an element of its own, and a tree may have 100,000 characters. By a rough estimate that is some 1,100 runs. A flat drawing fits into it, a detailed picture does not.
- The owner wants two more elements: a gauge like a voltmeter, and clocks, both meant for the cockpit of an aeroplane (27.12.2026).
- All glyph sets are on until the user switches one off (owner, 27.12.2026). A `Raster` still takes only some of them.
- A dial of five rows and ten columns has about 20 x 20 dots in the finest set. It can be read, but it is coarse; in the pane it has room.

## Topic Axes

- Making pictures: what the author draws with and in which unit
- Movement: who moves things, at what rate, what happens when time runs out
- Places: how one skin fills several surfaces with different abilities
- Touch: how a press finds its element and what stands in where nothing can be pressed
- Lasting: how contract, fonts, tests and replay keep old skins and old bars working

## Ranked Ideas

The two differences that separate these ideas most are whom they serve first and whether they rest on something in Claude Code that nobody has tried. The positions are a judgment, and the table is illustrative.

| | Rests on what is there | Rests on what must be measured first |
|---|---|---|
| **The author sees it** | 1 canvas, 2 dials, 3 movement | 6 touch |
| **It holds the rest up** | 7 growth of the contract | 4 measuring round, 5 surfaces on request |

### 1. A canvas is an object with its own coordinates, and places are windows onto it

**Description:** A script makes a canvas of a size it chooses and draws into it in its own units, not in cells. An element in the tree shows the canvas or a part of it. The same instrument can so stand small under the prompt and large in the pane, a minimap is a part that moves, and a 3D view is one more thing that draws into it. The canvas ends as the same 8 x 8 parts for each cell that an image has, so any angle of a line is possible, and the glyphs are chosen for each surface as late as today. Shapes with a level or upright edge may snap to the grid of the glyphs, so that they stay sharp.

**Axis:** Making pictures

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "The canvas is fixed in form in M2 so that M3 only adds drawing methods." And "one element cannot sit in two surfaces", so something other than the element has to be shared. In `crates/gamebar-core/src/cells/compose.rs` `draw_tile` takes any tile, not only one from a file.

**Rationale:** The form that is fixed now decides whether the minimap and 3D are additions or a second start. An object with views carries both; an element that is drawn into carries neither.

**Downsides:** Single line glyphs exist for a few slopes only; every other line is made of dots and looks coarser. In a `Raster` the finest sets are missing, so the same canvas looks rougher there. Free drawing belongs to M3 in the specification, which is owner decision D-A.

**Complexity:** High

### 2. Gauge, clock and marks share one scale

**Description:** A scale turns a value into a place: along a straight line or along an arc from one angle to another, with a least and a greatest value and bands of colour. `marks` puts marks on a straight scale. A gauge is an arc with a needle. A clock is a full circle with two or three needles. The author states the scale and what to show on it and draws nothing.

**Axis:** Making pictures

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "The bar shall offer marks placed on an axis by position." The gauge and the clocks are the owner's wish of 27.12.2026. Argument: all three differ only in the form of the axis and in what stands on it, so one rule for ticks, bands and values outside the range serves them all.

**Rationale:** Instruments are what most authors would draw a canvas for. As elements they take the values of metrics directly, move without a script and can be tested once for all skins.

**Downsides:** Under the prompt a dial has some 20 x 20 dots, enough for a needle and a few ticks, not for numbers around it. The elements need arcs and slanted lines inside the bar whatever is decided about drawing by scripts.

**Complexity:** Medium

### 3. The skin names a movement, and the bar carries it out

**Description:** A number inside a drawing gets a goal, a time and a curve, or it follows a metric with some inertia, as a needle does. The bar works out the steps from the clock. The script says it once and does not run for each frame. Every movement also says how it looks at rest, as a rule its goal. That picture is drawn when motion is not wanted or not possible.

**Axis:** Movement

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "A frame whose metrics changed but whose structure did not runs no Luau." Prior art: Roblox's TweenService, where a script names the goal and the time and the engine moves the value; animation groups in World of Warcraft work the same way.

**Rationale:** At 60 frames a second a frame lasts 16 ms, while a surface function alone may take 20 ms. Smooth motion is therefore safe only when no script stands in its way. A picture at rest also gives tests, slow machines and reduced motion one common answer.

**Downsides:** Movement of whole elements would lay the surface out again for each frame, so this is limited to numbers inside a drawing. The mod learns that motion is not wanted only within a `Client`, so that signal needs a way to the bar.

**Complexity:** Medium

### 4. One round of measuring chooses the carriers before anything is designed

**Description:** A throwaway mod answers five questions on the installed version of Claude Code. Do pane and band really redraw thirty times a second? Does a `Client` that lies over a `Raster` let the drawing show through and still hear the pointer? Do the 1024 pairs of colours hold for one `Raster` or for the whole screen? Which clicks arrive outside fullscreen? What does all of it cost on Windows and on the Raspberry Pi over SSH? The answers decide what carries a surface: text, a `Raster`, or a `Client`.

**Axis:** Places

**Basis:** Quoted from the declarations of the mod interface: "A redraw: ten a second at most, thirty in the terminal for a shown pane, expanded band and prompt hint". The brief demands that every claim about Claude Code is observed on the current version first.

**Rationale:** If thirty redraws a second hold, flat instruments can be drawn as text, with emoji and the finest glyphs, and pressed as buttons or through a `Client`. A `Raster` would then be needed only for more than thirty frames and for rich pictures. That turns the hardest part of the work around, so it should be known first.

**Downsides:** It gives the user nothing yet. A result holds for one version of Claude Code. A text surface has the limit of 100,000 characters, which a detailed picture exceeds.

**Complexity:** Low

### 5. The mod asks for a surface, and each surface pays for its own time

**Description:** The bar tells the mod which surfaces the skin has. When one is really shown, the mod asks the bar for frames of that size, and it stops asking when the surface closes. Each surface has its own clock and its own share of the time. When its frames are late, its rate halves, and it rises again when there is room; the five rows under the prompt are always drawn first. A surface that comes back goes on where it was.

**Axis:** Places

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "Each surface refreshes bindings, scrolls, lays out, composes and draws on its own clock without waiting for another surface." Quoted from `crates/gamebar/src/bar/lines.rs`: "A line of a type this side does not know is ignored, so a later version can add types".

**Rationale:** Nothing is computed that nobody sees, so a bar with five rows costs what it costs today. An older mod and a newer bar, and the other way round, go on working. A slow Raspberry Pi gets fewer frames instead of an error.

**Downsides:** All surfaces share one script state on one thread. A script call that is too long still holds up every surface that needs the script, and the hard limits have to stay. The mod cannot ask for a surface that the skin does not have, so the bar has to say first what there is. Who opens a pane is owner decision D-D.

**Complexity:** High

### 6. A press names what it hit and the frame it was made on, and every action has a name

**Description:** While an element draws its cells it leaves its mark in them, down to a single span of text or a needle. A press comes back with its cell and the number of the frame that the user saw. The bar keeps the marks of the last few frames and finds the element, even when the drawing has moved on meanwhile. From the elements that can be pressed the bar also makes a list of named actions for the keyboard and for places where no press arrives.

**Axis:** Touch

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "A click carries the frame it was made on; a click on an older frame than the one shown, or of another skin, is ignored." And "Clicking is never the only way to information". Argument: at 30 to 60 frames a second the shown frame is nearly always newer than the one the finger answered, so the first rule would drop many presses.

**Rationale:** Without it, quick surfaces and clicks exclude each other. With it an author writes `on_click` and does not think of the surface.

**Downsides:** It changes a rule of the specification, so the owner has to agree. A `Raster` hears no press and a `Button` reports no place, so finding the cell depends on the second question of idea 4. A named action needs a label, which `on_click` does not have.

**Complexity:** Medium

### 7. What is new lives where older bars never look, and publishing checks it

**Description:** A skin that uses the canvas only in its functions for the band, the pane and the underlay still draws on a bar of 4.0, because that bar never calls them. A check before publishing runs the skin as an older bar would and says what would break. For the time after that, each surface is told what it can do: whether it can be pressed, how fast it is, which glyphs it takes.

**Axis:** Lasting

**Basis:** Quoted from `docs/skins.md`: "The same holds for the surfaces `above`, `pane` and `underlay`: a skin may have their functions, and this version does not call them." An unknown global reads as nil, so a script can ask `if canvas then`.

**Rationale:** Skins are updated within a day and bars only with their plugin, so a new skin always meets older bars. Without this rule the first skin with a canvas would leave everybody who has not updated on its last older version.

**Downsides:** The trick works for one step only, until the first bar that calls these functions. It fails when a new element is called at the top of the file, in a helper that the five rows use too, or when a new property is used under the prompt; the check has to find these three. After that step a skin needs the abilities it is told or a higher contract.

**Complexity:** Medium

## Prepared for the owner

These are recommendations. None of them is decided.

- **D-A, free drawing now or later.** Recommended: a small part now, that is lines, arcs, rectangles and filled shapes on the canvas, with images by `load`. The gauge and the clocks need arcs and slanted lines in the bar anyway, and the form of the canvas is proved only by something that draws into it. Single pixels, the minimap and 3D stay in M3. The other way is `load` alone: less work, but then the canvas does nothing that `image` does not do already.
- **D-B, one release or several.** Recommended: several. First the canvas, the gauge, the clocks and movements under the prompt, which need nothing new from Claude Code. Then the band and the pane with clicks. The underlay last. One large release would hold the instruments back until the least certain part is done.
- **D-C, fonts and replay.** Recommended: both wait. The settings window lets the user leave a set out, and fonts installed for one user often do not load in Windows Terminal. Replay from a recording on the developer's command is worth building once there are movements to test. Both are in M2 in the specification, so waiting is a change of it.
- **D-D, who opens a surface.** Recommended: the band shows when the skin has one, because it takes little room and Claude Code lets the user fold it. A pane opens only by the user's command, which the bar then remembers. The underlay is off until the user switches it on. All three get a switch in the settings window.

## Rejection Summary

| # | Idea | Reason Rejected |
|---|------|-----------------|
| 1 | Rank glyph sets as sharp and soft and choose the outline by it | It contradicts the rule that sets are no ladder, and the blurred graph that prompted it is not drawn by the picker; snapping of level edges went into idea 1 |
| 2 | A drawing must not lie: zero is empty, the greatest value distinct | True, but a rule and a repair of the graph, not a direction |
| 3 | Thirty-two inks for each canvas | It holds only without transparency, smoothing and images, and the scope of the limit is unknown; it is a question of idea 4 |
| 4 | An icon as a small canvas instead of a font | One or two cells give a handful of dots in the sets a `Raster` takes |
| 5 | Real pixels through `Image` from shared memory | Refuted: not on Windows and not over SSH, so neither of the machines in use would show it |
| 6 | A strip of pictures by value, drawn ahead | 64 full pictures of a pane take about 44 MB against a budget of about 8; sprites cover the small case |
| 7 | The picture at rest as a contract of its own | Part of idea 3 |
| 8 | One generic `Client` as player and glass over a `Raster` | Undeclared whether it can lie over a `Raster`; it is a question of idea 4, not yet a design |
| 9 | A roll of changes that the mod plays alone | Any new value voids it, it puts motion into the thin mod, and the cost lies in Claude Code, not in the bar |
| 10 | Each fast element has a small form that the user pulls out | It doubles the author's work, and the status line takes no button; weighed under D-D |
| 11 | A sleeping surface wakes where it was | An implementation detail, part of idea 5 |
| 12 | A press turns a page that would turn by itself | A skin can do it with what is there, and pages hide information |
| 13 | Dragging the bar back in time | It needs a history of every value, while only shown ones are kept |
| 14 | A flight recorder that always runs | The specification allows a recording only on the developer's command, and the last minute alone does not replay without the state before it; the smaller form is under D-C |
