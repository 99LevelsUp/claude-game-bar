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
- A text element refuses escape codes, so each run of one colour is an element of its own, and every tree, that of a `Client` too, is declared to have at most 100,000 characters. By a rough estimate that is some 1,100 runs. A flat drawing should fit into it and a detailed picture should not; neither was tried.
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

**Description:** A script makes a canvas of a size it chooses and draws into it in its own units, not in cells. The canvas keeps what was drawn as an ordered list of limited length: shapes with their numbers, images from `load`, and later an area of pixels or a 3D view as one more kind of entry. An element in the tree shows the canvas or a part of it, and the bar turns the list into the same 8 x 8 parts for each cell that an image has, for each place at its own size. The same instrument can so stand small under the prompt and large in the pane, any angle of a line is possible, and the glyphs are chosen as late as today. Because the shapes are kept, the bar can move a needle (idea 3) and tell what was pressed (idea 6). Shapes with a level or upright edge may snap to the grid of the glyphs, so that they stay sharp.

**Axis:** Making pictures

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "The canvas is fixed in form in M2 so that M3 only adds drawing methods." And "one element cannot sit in two surfaces", so something other than the element has to be shared. In `crates/gamebar-core/src/cells/compose.rs` `draw_tile` takes any tile, not only one from a file.

**Rationale:** The form that is fixed now decides whether the minimap and 3D are additions or a second start. The choice between a list that is kept and parts that are painted once is the most costly one in this document: once a line is painted, no number of it is left to move and nothing says that it was the needle. A list serves both uses, for a painted area can be an entry of it, but not the other way round.

**Downsides:** Single line glyphs exist for a few slopes only; every other line is made of dots and looks coarser. In a `Raster` the finest sets are missing, so the same canvas looks rougher there. The bar paints outside the time that scripts are allowed, so the size of a canvas, the length of its list and the painting need limits of their own; an image has at most 4,096 cells today, and a pane of 100 x 50 has more. Free drawing belongs to M3 in the specification, which is owner decision D-A.

**Complexity:** High

### 2. Gauge, clock and marks share one scale

**Description:** A scale turns a value into a place: along a straight line or along an arc from one angle to another, with a least and a greatest value and bands of colour. `marks` puts marks on a straight scale. A gauge is an arc with a needle. A clock is a full circle with two or three needles, and its scale starts again at the end: from second 59 the needle goes on to 0 and not back. The author states the scale and what to show on it and draws nothing.

**Axis:** Making pictures

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "The bar shall offer marks placed on an axis by position." The gauge and the clocks are the owner's wish of 27.12.2026. Argument: all three differ only in the form of the axis and in what stands on it, so one rule for ticks, bands and values outside the range serves them all.

**Rationale:** Instruments are what most authors would draw a canvas for. As elements they take the values of metrics directly, move without a script and can be tested once for all skins. A clock reads the local time with its seconds itself, for the metric of the time has only hours and minutes; tests set that time.

**Downsides:** Under the prompt a dial has some 20 x 20 dots, enough for a needle and a few ticks, not for numbers around it. The elements need arcs and slanted lines inside the bar whatever is decided about drawing by scripts.

**Complexity:** Medium

### 3. The skin names a movement, and the bar carries it out

**Description:** A number inside a drawing gets a goal, a time and a curve, or it follows a metric with some inertia, as a needle does. The bar works out the steps from the clock. The script says it once and does not run for each frame. Every movement also says how it looks at rest, as a rule its goal. That picture is drawn when motion is not wanted or not possible.

**Axis:** Movement

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "A frame whose metrics changed but whose structure did not runs no Luau." Prior art: Roblox's TweenService, where a script names the goal and the time and the engine moves the value; animation groups in World of Warcraft work the same way.

**Rationale:** Today a script moves things with `animate`, whose coroutine may wait between its steps and has 5 ms of processor time for each. For smooth motion it would have to run at every frame. All scripts of a skin share one thread, so any slow call elsewhere makes the needle jump. A movement that the bar carries out does not depend on that. `animate` stays for motion that no goal and curve describes. A picture at rest also gives tests, slow machines and reduced motion one common answer.

**Downsides:** Movement of whole elements would lay the surface out again for each frame, so this is limited to numbers inside a drawing. It needs the kept shapes of idea 1. Under the prompt the bar draws at most ten times a second, and at that rate steady motion was seen to jerk. A wish for less motion is declared as a flag of a `Client`; whether the settings of Claude Code, which the mod reads already, hold it too has to be checked. A new goal in the middle of a movement and the time while a surface is hidden need a rule.

**Complexity:** Medium

### 4. One round of measuring chooses the carriers before anything is designed

**Description:** A throwaway mod answers seven questions on the installed version of Claude Code. Do pane and band really redraw thirty times a second? How many frames a second does a `Client` show when it gets the bar's cells as text, and at what size does it meet its limit of 100,000 characters? Does a `Client` that lies over a `Raster` let the drawing show through and still hear the pointer? Do the 1024 pairs of colours hold for one `Raster` or for the whole screen? Which clicks arrive outside fullscreen, and how many presses reach the bar only after the mod has handed over a newer frame? (What the terminal showed at that moment can only be watched, not read.) Which signal tells that Claude Code, or the connection over SSH, cannot keep up? How many rows does a band really get, and what does folding it do? What does all of it cost on Windows and on the Raspberry Pi, and over SSH also in bytes a second and in the delay of typing? The answers decide what carries a surface: text, a `Raster`, or a `Client`.

**Axis:** Places

**Basis:** Quoted from the declarations of the mod interface: "A redraw: ten a second at most, thirty in the terminal for a shown pane, expanded band and prompt hint". The brief demands that every claim about Claude Code is observed on the current version first.

**Rationale:** If thirty redraws a second hold for a tree of real size, flat instruments can be drawn as text, with emoji and the finest glyphs, and pressed as buttons or through a `Client`. If a `Client` reaches sixty, a `Raster` would perhaps be needed only for drawings with too many changes of colour. That is a guess until drawings of real size were tried. That turns the hardest part of the work around, so it should be known first. It also answers what becomes of the emoji of both game skins, which a `Raster` refuses.

**Downsides:** It gives the user nothing yet, and it does not replace the measurement of whole frames with real skins that the specification asks for (PERF-7). A result holds for one version of Claude Code. Flat and detailed frames of real size have to be tried in both ways, as a redrawn tree and through a `Client`.

**Complexity:** Low

### 5. The mod asks for a surface, and each surface pays for its own time

**Description:** The bar tells the mod for which surfaces the skin has a function. When the user has switched one on (D-D), it is opened, the bar learns its size and calls the function; if that returns nothing, the surface is closed again. That is not quite SCR-2, by which such a surface is never requested, so it is to be tried whether the size can be known before opening. While a surface is shown, the mod asks the bar for frames of that size, and it stops asking when the surface closes. Each surface has its own clock and its own share of the time. The aim is that a slow machine gets fewer frames instead of an error or a prompt that lags. How the bar notices that it is time for fewer is left open until idea 4 has shown which signals there are. A frame that is out of date is dropped and not queued; the five rows under the prompt are always drawn first. A surface that comes back goes on where it was.

**Axis:** Places

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "Each surface refreshes bindings, scrolls, lays out, composes and draws on its own clock without waiting for another surface." Quoted from `crates/gamebar/src/bar/lines.rs`: "A line of a type this side does not know is ignored, so a later version can add types".

**Rationale:** Nothing is computed for a surface that is closed, so a bar with five rows should cost what it costs today; that is a target to measure against. The line for the five rows stays as it is, so an older mod with a newer bar, and the other way round, go on showing them and have no further surfaces. Fewer frames are the mildest thing that a slow Raspberry Pi can be given.

**Downsides:** All surfaces share one script state on one thread. A script call that is too long still holds up every surface that needs the script, and the hard limits have to stay. The mod cannot ask for a surface that the skin does not have, so the bar has to say first what there is. A slow connection over SSH may stay unseen: the declarations say that a drawing is answered when Claude Code has taken it, not when the terminal has shown it. If no signal is found, there remain a limit for the bytes sent each second, a lower rate over SSH and a choice for the user; frames in which nothing changed are not sent in any case. Drawing at another rate than the skin asked for changes SURF-12 and is part of owner decision D-E. An underlay behind a dialog may go on being drawn. Who opens a surface is owner decision D-D.

**Complexity:** High

### 6. A press names what it hit and the frame it was made on, and every action has a name

**Description:** While an element draws its cells it leaves its mark in them, down to a single span of text or a shape on a canvas. A press comes back with its surface, its cell and the number of the frame that the mod showed last. With the marks of that frame the bar finds the element and its action. Where a surface is made of buttons, which report no cell, the button itself carries the name of its element; both ways end in the same rule for which link or function wins. Whether a press still counts when a newer frame was shown while it was on its way is owner decision D-E. A press of another skin or of a skin that was loaded again is dropped, as today's rule says. From the elements that can be pressed the bar also makes a list of named actions for the keyboard and for places where no press arrives. A link is shown there as its address and is not opened, because only a real click may open one (SURF-13).

**Axis:** Touch

**Basis:** Quoted from `docs/spec/4.0-spec.md`: "A click carries the frame it was made on; a click on an older frame than the one shown, or of another skin, is ignored." And "Clicking is never the only way to information". Argument: a press needs some time from Claude Code through the mod to the bar. The more frames are shown, the more often a newer one appears in that time, and the first rule then drops the press although the user aimed well. How often that happens is one of the questions of idea 4.

**Rationale:** One way from the cell to the action serves every surface, whatever carries it. The named actions give every author the way without a click that the specification asks for.

**Downsides:** No event names the frame that the user saw; over SSH the last one shown by the mod may be newer. What can be pressed should therefore be a steady area, such as the whole gauge, and not the moving needle. A `Raster` hears no press and a `Button` reports no place, so if a `Client` cannot lie over a `Raster`, a surface drawn as a `Raster` has no clicks and only the named actions stay. A named action needs a label, which `on_click` does not have.

**Complexity:** Medium

### 7. What is new lives where older bars never look, and publishing checks it

**Description:** A skin that uses the canvas only in its functions for the band, the pane and the underlay still draws on a bar of 4.0, because that bar never calls them. A check before publishing runs the skin as an older bar would, at several sizes, with few glyph sets and with metrics missing, and says what breaks. It finds what those runs reach and no more. For the time after that, each surface is told what it can do: whether it can be pressed, how fast it is, which glyphs it takes.

**Axis:** Lasting

**Basis:** Quoted from `docs/skins.md`: "The same holds for the surfaces `above`, `pane` and `underlay`: a skin may have their functions, and this version does not call them." An unknown global reads as nil, so a script can ask `if canvas then`.

**Rationale:** Skins are updated within a day and bars only with their plugin, so a new skin always meets older bars. Without this rule the first skin with a canvas would leave everybody who has not updated on its last older version.

**Downsides:** It protects nothing under the prompt, which every older bar draws; a skin that uses something new there has to ask `if canvas then` and draw something plainer otherwise, or name a higher contract. The trick works for one step only, until the first bar that calls these functions. It fails when a new element is called at the top of the file, in a helper that the five rows use too, or when a new property is used under the prompt; the check looks for these three and can miss one in a branch that it does not reach. A higher contract is the sure way. After that step a skin needs the abilities it is told or a higher contract.

**Complexity:** Medium

## Prepared for the owner

These are recommendations. None of them is decided.

- **D-A, free drawing now or later.** The gauge and the clocks need arcs and slanted lines inside the bar in every case, so they do not decide this. The question is what a script may draw itself.
  - `load` alone: images on a canvas, shown in several places or in part. Least work. An author cannot draw an instrument that the bar does not have.
  - Lines, arcs, rectangles and filled shapes: an author draws an artificial horizon, which the brief names as the measure of a good result and which no element of idea 2 covers.
  - An area of pixels as well: everything can be drawn, but the script has to work it out, and the bar can move nothing in it. This is what the decision of 17.12.2026 (issue #175) wanted for 4.0; the specification moved it to M3 later.
  - Recommended: the second, with the kept list of idea 1, so that pixels, the minimap and 3D are further entries in M3.
- **D-B, one release or several.** Recommended: several, and the measuring round before all of them; it releases nothing. Its result may change the order after it, so only the measuring and the first release need a decision now.
  - First the canvas, gauge, clocks, marks and movements under the prompt, with a small cockpit skin that uses them, and the check before publishing. Known limits: a dial of some 20 x 20 dots without numbers, at most ten steps a second, which was seen to jerk in steady motion. Idea 7 does not protect older bars here. The cockpit skin therefore names a higher contract: it is new, so nobody loses a version of it. A published skin that adds a gauge keeps a plainer form for older bars, or leaves them on its last older version. This project's publishing keeps every version it published, so a bar that installs the skin for the first time finds one too; another source has to do the same.
  - Then the pane and the band with clicks. Only here do instruments move smoothly.
  - The underlay last.
  - The other order, the pane first, shows smooth instruments at once, but nothing appears before the least certain part is done.
- **D-C, fonts and replay.** The specification has both in M2, so waiting is a change of it.
  - Replay now: a developer records a run and gets the same frames again. A wrong or late frame of the bar can so be looked at again, but not a jerk that arose in Claude Code, the terminal or the connection. The least form is what DEV-11 says, the outcome of each script call and the pictures that were ready, and with it the values that came in and the time of each frame, for movements and clocks go by the time.
  - Replay after the first release: until then tests set the time and compare chosen frames. That shows whether a movement is right at given moments, but not what a slow script or a late picture did to it on somebody's machine.
  - Recommended for replay: after the first release and before the fast surfaces, where most movement will be.
  - Fonts now, as EL-61 says: installed for the user alone, from a pinned source and checked, with instructions only where the terminal is on another machine. A candidate for emoji is Noto Emoji, under the SIL Open Font License. Not known: whether Windows Terminal takes a font that is installed for one user, whether it uses it without a change of its settings, and which free font has the fine glyphs. It would take a small experiment.
  - Recommended for fonts: wait without a date. The settings window lets the user leave a set out; the elements of the bar then draw something plainer, and a skin's own emoji only if its author thought of it. Both machines in use have emoji.
- **D-D, who opens a surface.** What to know: a band may take up to half the window; whether folding it helps is not measured. Over idle, Claude Code took 8 to 9 % of a core at 30 frames asked for and 15 to 17 % at 60 (Windows, never measured on the Raspberry Pi). Skins update by themselves, so a band could appear one morning without anybody asking for it.
  - Shown by the skin: nothing to do for the user, and the surprise above.
  - Switched on by the user: the bar says once that the skin has a band or a pane, a command or the settings window switches it on, and the bar remembers it for that skin.
  - Recommended: the second, for all three surfaces.
- **D-E, two rules that wait for the measuring.** They are not to be decided now; the owner only needs to know that they will come.
  - Presses: SURF-13 ignores a press on a frame that is no longer the newest. If many honest presses are lost that way, one could count when the element, its place and its action are the same in both frames. A press whose link or function has changed in between is dropped in every case.
  - Rate: SURF-12 draws each surface at the rate its skin asks for, from 30 to 60. If the Raspberry Pi or a connection over SSH cannot keep up, that rate becomes a wish that the bar may fall short of, and it has to be said how far.

## Left for the next step

The review raised questions that belong to the requirements, not to the choice between ideas: the coordinates of a canvas, its scaling and what clearing means; limits for its size, its list and the painting; what a movement does when its goal changes or its surface was hidden; how two versions of mod and bar agree on surfaces; what happens to a character that a `Raster` refuses and to colours beyond its palette; budgets of memory and time for fast surfaces, above all on the Raspberry Pi.

## Rejection Summary

| # | Idea | Reason Rejected |
|---|------|-----------------|
| 1 | Rank glyph sets as sharp and soft and choose the outline by it | It contradicts the rule that sets are no ladder, and the blurred graph that prompted it is not drawn by the picker; snapping of level edges went into idea 1 |
| 2 | A drawing must not lie: zero is empty, the greatest value distinct | True, but a rule and a repair of the graph, not a direction |
| 3 | Thirty-two inks for each canvas | It holds only without transparency, smoothing and images, and the scope of the limit is unknown; it is a question of idea 4 |
| 4 | An icon as a small canvas instead of a font | One or two cells give a handful of dots in the sets a `Raster` takes; what becomes of the emoji is a question of idea 4 |
| 5 | Real pixels through `Image` from shared memory | Refuted: not on Windows and not over SSH, so neither of the machines in use would show it |
| 6 | A strip of pictures by value, drawn ahead | Idea 3 draws a needle from its value, so nothing has to be drawn ahead; for a whole pane 64 pictures take about 44 MB, for a small dial under 1 MB, so it stays possible as a cache |
| 7 | The picture at rest as a contract of its own | Part of idea 3 |
| 8 | One generic `Client` as player and glass over a `Raster` | Undeclared whether it can lie over a `Raster`; it is a question of idea 4, not yet a design |
| 9 | A roll of changes that the mod plays alone | Any new value voids it, it puts motion into the thin mod, and by what was measured so far the cost lies in Claude Code; the bar's part is still to be measured |
| 10 | Each fast element has a small form that the user pulls out | It doubles the author's work, and the status line takes no button; so it is no rule for every skin |
| 11 | A sleeping surface wakes where it was | An implementation detail, part of idea 5 |
| 12 | A press turns a page that would turn by itself | A skin can do it with what is there, and pages hide information |
| 13 | Dragging the bar back in time | It needs a history of every value, while only shown ones are kept |
| 14 | A flight recorder that always runs | The specification allows a recording only on the developer's command, and the last minute alone does not replay without the state before it; what a recording on command would do is under D-C |
