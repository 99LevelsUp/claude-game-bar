---
title: "feat: images, the full composer, then the DOOM and Minecraft skins"
date: 2026-12-24
type: feat
status: draft
artifact_contract: ce-unified-plan/v1
execution: code
origin: docs/spec/4.0-spec.md
---

# Images, the full composer, then the DOOM and Minecraft skins

## Goal

Draw images as coloured glyphs under the prompt, and on top of that the two game skins. The owner
asked for the skins as soon as M1 is built, so what they need from M2 comes first and the rest of M2
after them.

## Order

| PR | What | Requirements |
|---|---|---|
| G1 | the full composer, `image`, `sprite`, conversion in the background | EL-50, EL-51, EL-54 (full), RAS-1 to RAS-4, PERF-4 (raster) |
| D1 | what today's headroom says on recorded sessions, then its new form | MET-7 |
| D2 | the DOOM skin | SKIN-15 |
| X1 | the chat source | EL-41 |
| X2 | the Minecraft skin | SKIN-16 |
| S1 | the settings window with its tab Glyphs, before 4.0.0 (owner, 26.12.2026) | EL-60, EL-62 |
| G2 | `canvas`, `marks`, the fast surfaces, clicks, fonts, replay | EL-52, EL-53, EL-61, SURF-12, SURF-13, RAS-5, PERF-7, DEV-11 |

Each PR starts from the one before. D1 changes what a metric means, so its analysis goes to the owner
before the skin is drawn with it. This plan details G1 and D2; the others get their own section when they start. D2 does not wait
for the owner's answer on D1: the skin shows the health level, however that is worked out.

## G1: how it works

Two things happen to an image, and they are kept apart. **Conversion** reads, decodes and scales a
file. It takes long and depends only on the file and the size, so it runs in a thread (RAS-3).
**Composing** mixes what the layers of a frame give a cell and picks its glyph (EL-54). It depends on
everything drawn in the frame, so it is part of the frame, bounded by the surface's cells and cached
by their content. U1 measures it before anything is built on this split.

**D-1. Layers mix fully.** A cell has its ground, as now, and at most one of a glyph and a picture:
8 x 8 parts, each a colour with alpha, over the ground.

- An image or a shape in a known colour (blocks, quadrants, sextants, octants, wedges, eighths) laid
  on a cell with a shape or a picture makes a picture. Parts mix by source-over and keep their alpha;
  the ground comes in only when the glyph is picked, so several faint layers of a picture add up as
  source-over says, over a known and an unknown ground.
- A cell without a picture keeps the rule it has: a faint colour over an unknown ground is not there.
- Any other glyph, and a shape in the terminal's own text colour, counts as a letter. A letter over a
  picture turns the picture into its mean colour, which becomes the ground; the ground is unknown
  when less than half of the cell is covered.
- A picture over a letter: where the picture covers at least half of a cell, the letter goes, a wide
  one whole and with its link; else the letter stays, and the ground takes the picture's mean colour
  with its mean alpha. A wide letter shows the ground, the colour and the link of its first cell, so
  what faintly covers only its second half is not seen.
- A cell that only one image covers refers to its tile. It gets parts of its own when something is
  mixed into them.
- A `fill` now mixes with all that lies beneath it: an opaque one hides glyphs and pictures, a
  partly transparent one tints them. Until now a glyph shone through any later fill. With that, a
  glyph's background is always the ground of its cell and needs no field of its own.

**D-2. Picking the glyph.** For each cell with a picture, when the lines are written:

- With the ground known, or every part opaque, all 64 colours are known. The darkest and the lightest
  part of the channel that varies most split the cell, each part going to the nearer of the two; the
  six shapes nearest to that split, in either orientation, are scored by the summed squared colour
  error, each side in its mean colour. This is the search of today's converter, which scores five, but
  for the orientation. It finds the best of six, not of all, which keeps outlines clean.
- Over an unknown ground a part with alpha of at least 128 is opaque and any other is clear. When
  some are clear, the glyph itself is the opaque side and its background the terminal's. The outline
  comes first: of the shapes, in their own orientation only, those with the fewest parts that are
  painted and should be clear, or the other way round, stay, and of them the one whose opaque parts
  have the smallest colour error is drawn. Painting the whole cell, as a space on a background, and
  leaving it blank are counted by the same rule; blank wins a tie. (A price per misplaced part was
  tried first: with a low one, strong colours cut holes in an outline.)
- A space on a background is always there, whatever sets are confirmed. So a terminal with none of
  the shapes draws one colour per cell.
- Each set brings its own shapes. A pattern that Unicode gives to a character of another set belongs
  to that set. The eighths join the shapes.
- Ties go to the first in the order of the table. Masks are 64-bit numbers.
- Results are kept by a 128-bit hash of the parts, the ground and the sets, in two generations of
  4096, the cells of the largest tile, about 260 KB.

**D-3. Converting.** A tile is the image fitted to its cells: 8 x 8 colours with alpha per cell, 256
bytes. Colours are scaled weighted by alpha, by area when the image shrinks and between neighbours
when it does not. The grid is the one of today: a cell is twice as high as wide, no more columns than
pixels, the width rounded up to a whole cell.

- The header is parsed in one place, for the layout and for the decoder: `IHDR` is the first chunk
  and the only one. A side has at most 4096 pixels, an image at most 2 million, a file at most 4 MiB;
  all are checked before anything is unpacked. The file is unpacked line by line, and each line is
  added to the parts it belongs to, so decoding holds the file, two lines and the tile.
- A tile has at most 4096 cells (1 MiB). A larger one is fitted into that; the documentation says so.

**D-4. Who asks, and when.** No element subscribes to anything. Each time a surface is painted, the
images it shows say which tile they need: path, canvas, cells. That list replaces the one before. One
tile is converted at a time for a skin. The next one is drawn by lot among those that are missing, so
an image that changes its size with every frame does not keep the others waiting. The list needs no
limit of its own: a surface has at most 2000 elements.

- So what nobody shows any more is not converted, two elements with the same tile share it, and what
  waits is never more than what is on the screen. A tile that was finished too late goes into the
  cache and is drawn only by an element that asks for exactly that tile.
- An element holds the tile it drew last and draws it until the one it needs is there, cut to its
  cell and centred when the size is another one. Before its first it draws nothing.
- Tiles nobody holds go, longest unused first, when all tiles together have more than 1 MiB, as soon
  as a surface is painted without them or is gone.
- What a surface wants takes at most 4 MiB, in the order of its elements. What is beyond that is not
  converted; that is told once. The tiles that elements draw in place of the ones they want take at
  most another 4 MiB, so what was drawn before never holds up what is wanted.
- `Package` gets three calls: `head(path, most)`, the first bytes of a file; `start(job)`, which
  answers at once or not yet; and `finished()`. By default a job is done at once: tests, golden
  frames and the program's own skin. The skin on disk has a thread, started with its first job. It
  gets the package's folder and the job, opens the file under the rules of `read`, and wakes the bar.
  There is one for the process, and a skin that starts anew goes on with it.
- Each job has a number that no other one in the process has. An answer to a number that the scripts
  did not ask for, because they were started anew, is dropped.
- `head` and `start` note the file with the watcher, as `read` does, so a changed file of an own skin
  starts it anew. Files that a script writes are not watched. `write` drops the tiles and the size of
  that file, an answer that is on its way too, and has the images measured again. What another
  session writes there is seen when the skin starts anew; the documentation says so.
- A tile that cannot be made is an error of the skin: told once, listed in `debug`, not tried again
  until the skin starts anew or writes that file. As many failures are known as all surfaces can show
  at one time. The element stays empty.

**D-5. The elements.**

- `image{ src = "images/a.png" }`.
- `sprite{ frames = { idle = "images/a.png", hurt = "images/b.png" }, frame = "hurt" }`, or a list and
  a number from 1. Names and numbers together are refused, as are more than 256 frames. `frame` can be
  bound like any other property. A frame that is not there draws nothing and is told once.
- `sprite{ src = "images/all.png", columns = 4, rows = 2, frame = 3 }`: the frames are equal parts of
  one file, counted from the left and from the top.
- Frames are drawn on a common canvas, as wide and as high as the largest of those that can be read,
  each in the middle of the bottom edge. The canvas is never made; its empty parts are only counted.
- The sizes are read with the element, once per file, as `read` and `require` do. PERF-4 names what a
  frame must not wait for, and a skin's own files are not in it; the frame that first sees 42 files
  is measured in U1.
- The natural width is one cell per pixel, or what the height asks for when `ch_height` or
  `max_ch_height` is given; the natural height follows from the width. Both can shrink to one cell
  and do not grow.
- An image is fitted and centred in the whole cell of its element. What a list's window shows of it is a
  cut of that, not another fit.
- All common properties work as everywhere. A link holds where the image covers.

## G1: units

| Unit | What | Proof |
|---|---|---|
| U0 | what the test and the minimal skin draw now, for a sweep of widths, as text from the commit before | compared byte for byte after each unit that touches cells; a difference is explained or a bug |
| U1 | shapes by set as 64-bit masks; the pick (D-2); a benchmark on both machines; a sheet of the mugshots at 3, 5 and 16 rows with the baseline and with all sets | against the same targets and the same shapes the error of all mugshots, summed over the three heights, is not above that of today's converter for any set of shapes, and at no height more than a thousandth above; partly clear cells keep their outline; every single set and none; ties; opposite shapes; nothing is drawn from a set that is not confirmed |
| U2 | layers (D-1) and the cache | a table of layers in both orders: image, shape, letter, wide letter by halves, opaque and faint fill, links; faint layers against source-over worked out by hand; windows; the size of a cell without a picture |
| U3 | header, decoder and scaling (D-3) | every kind of colour and every filter, with transparency, against known pixels; conflicting and cut headers, sizes past each limit, a file that unpacks to more than it says; an edge pixel keeps its colour; fits worked out by hand for odd and extreme proportions, never larger than the pixels; the most memory held |
| U4 | asking, keeping and the thread (D-4) | a package whose answers the test gives, late and in another order; a size that changes with every frame; an image that never settles beside one that does; two elements with one tile; a script that starts anew while a job runs; a written file with another size; getting out of the limit again; a file behind a link, also one that became a link after `head` |
| U5 | `image` and `sprite` (D-5), types, documents with the limit of two colours per cell, both elements in the test skin | layout by width, by height and in a cell; a list's window shows the same cut as the whole image; common canvas |
| U6 | the old converter, its disk cache and its test host go; the measurements of DEV-9 for 60 s on both machines | processor, private memory with its peak, late frames, for the test skin and for a surface full of changing images |

After U1: when picking takes more than 2 ms for 16 rows of a new mugshot on the Raspberry Pi, or
reading 42 headers more than 20 ms on Windows, that part moves into the thread before U2 starts.
Measured with all sets: 1.1 ms on the Raspberry Pi and 0.9 to 1.2 ms on Windows for a new mugshot of
24 x 16 cells, 0.13 ms and 0.07 ms when it is known; 42 headers take 0.1 ms and 4 ms. Both stay.

## D2: the DOOM skin

A downloaded skin in `skins/doom/`: `skin.luau`, `manifest.toml` and the 42 pictures of the 3.x skin.
Nothing of it is in the binary, and the bar learns nothing about DOOM.

- **The face** stands exactly in the middle and is never cut; the panels beside it give way. Its
  picture is `dead` or `god` without a health; `ouch`, `kill`, `evl`, `tl` and `tr` with the health
  level; for any other expression the calm face that looks ahead; and without an expression one of
  three glances, a new one every two seconds. An `animate` looks at the two metrics four times a
  second, for an expression lasts 1.5 s and a surface is built anew only after two refreshes.
- **The panels** are those of 3.x: MODEL and USAGE left of the face, PROJECT and ACTIVITY right of it;
  from 134 columns on also PROJECT to the far left and TASKS, AGENTS and SYSTEM to the right. SAVE is
  left out, for 4.0 has no metric for it. They fill the width. Titles only from five rows on.
- **Below three rows** there is one line without the face.
- **Order of giving way**: SYSTEM, AGENTS, TASKS, PROJECT, MODEL. USAGE and ACTIVITY stay.

| Unit | What | Proof |
|---|---|---|
| V1 | the skin | the types; every size from 58 x 1 to 200 x 5 without an error; the places as golden files at five sizes; the owner looks at the frames |
| V2 | the face | for each expression with each health the very file that is converted; at every size from three rows on nothing of the face is cut or dropped |
| V3 | the documents and the check of the types in the CI | the check runs over the skin |
| V4 | the cost | the measurement of DEV-9 with this skin on both machines |

**Before the merge** the owner decides about the pictures: they are from DOOM (1993), id Software, and
a merge publishes the skin with them. 3.x did so with a credit in its README. The credit goes into the
description of the skin and into `docs/skins.md`; whether that is enough is not a technical question.

## X1 and X2: the chat and the Minecraft skin

One pull request, for a chat without a skin that shows it can not be looked at. A downloaded skin in
`skins/minecraft/`: `skin.luau`, `chat.luau` and `manifest.toml`. It needs no picture; the marks are
emoji and signs that every supported terminal draws.

- **The chat source is a module of the skin** (EL-41, answers O-4). It looks at the metrics once a
  second, finds what changed since the last look and says it as a line of the game. So the mod sends
  nothing new, and the bar learns nothing of a game. What it needs is there: the model, failed tools,
  agents, tasks, the Git state, the pull request, the context and the 5-hour limit. What it cannot tell
  is what the user or the model writes; the bar does not read that, and should not.
- While nothing happens the players talk about the session in lines written beforehand, those of 3.x
  in short. No model is asked.
- A line has the number of the moment at which it was said, so it is a text and not a binding.
- What was so when the bar started is no news. A line must be true also when the cause is another one
  than the usual, for example another branch that was checked out.
- **The screen**: hearts are what is left of the 5-hour limit, hunger from the right end what is left
  of the context, the level bar the 7-day limit. Below is a hotbar of nine slots with a frame. The
  surface under the prompt has five rows at most, so a slot is one row, with its mark beside its
  value and not above it as in 3.x.
- **The slot in the hand** is that of what just happened, until six seconds after the expression is gone;
  otherwise another one every seven seconds.
- **Order of giving way**: wide slots with whole values, the chat, then the slots from the right; the
  frame of the hotbar below five rows, the hotbar below three. Hearts, hunger and the level stay down to
  two rows; one row has the numbers, and those say what is used.
- What is not known is not shown as nothing used: there are no hearts and no hunger, and the level is "-".
- News of Git and of the pull request are told only while the branch stays the same.

| Unit | What | Proof |
|---|---|---|
| W1 | the chat | each event gives its line, and none when it was so from the start; a session in which nothing happens for as long as all conversations take |
| W2 | the screen | hearts and hunger at four values; the slot in the hand after each event and over a minute; every size without an error; golden files at five sizes; the owner looks at the frames |
| W3 | documents, types in the CI, the cost on both machines | as V3 and V4 |

Before the merge the owner decides about the name: Minecraft is a trademark of Microsoft. The skin has no
picture and no sound of the game, and its description says that it is no product of theirs.

## Limits (closes the limits of RAS-4)

One job at a time, waiting only what is on the screen, 1 MiB of tiles that nobody draws, for each
surface 4 MiB of those it wants and 4 MiB of those drawn in place of them, 4096 cells per tile, 256
frames, 4 MiB and 2 million pixels per file, 2 x 4096 picked cells, the sizes of 4096 files.

The first design had one limit for all surfaces and places in a list. Reviews of the code found four
ways in which one image could keep another waiting for ever; the limits above are the design after
that.

## Risks

- Terminals draw blocks with small gaps or other proportions. The test card (G2) is the real answer;
  the baseline is what every supported terminal draws.
- With halves and eighths alone a face at five rows is coarse. The sheet of U1 shows it to the owner,
  who then decides whether the test card has to come before the DOOM skin.
- Memory: one session of the test skin takes 3.2 MiB on the Raspberry Pi already. The limit there,
  3 MiB in the specification and 4 MiB as proposed after measuring, is the owner's open decision (O-3).
- Between the check of a path and the opening of the file another program of the same user could put a
  link there. That is so for every file a skin reads, and such a program could read the file itself.

## Review

Two rounds of an external review, 23 and 18 findings. The first changed the design of D-1 and D-4, the
second is worked in above. Not taken: a safe opening by handles against programs of the same user
(see Risks); picking glyphs in the thread (it depends on everything drawn in the frame; U1 measures);
reading headers in the thread (as `read`; U1 measures).

## S1: the settings window

- **The bar owns the content.** A `window` line says what the window shows: the tabs, and the notes and
  rows of the open one; a row has a sample, a state and the command that changes it. The bar sends it
  at the start and whenever it changes, by a press, a command, another session or a hand edit, so an
  open window is never behind for long. The mod draws the last one, and a press only sends the row's
  command. (The content first came with each reply; three review rounds found ways in which an open
  window stayed old, so this was turned round.)
- **Opening.** The pane is opened inside the hook of the command, so that it counts as asked for.
  Outside fullscreen, or when it is not placed, the reply's text is shown instead.
- **Which sets count:** `GAMEBAR_GLYPHS`, else `[glyphs]` in `settings.toml` for this terminal, else
  the baseline. Sessions see a change at their next look at the settings, within about a second.
- **The terminal's key:** tmux, else `TERM_PROGRAM`, else Windows Terminal, else VTE, else `TERM`,
  with `ssh-` before it over SSH. Identifiers and paths in these variables are never used.
- **Checks:** precedence, the key, the command in a served session, the redraw of a running session,
  the notice once per terminal; in the mod the window, a press, text outside fullscreen; each
  sample consists of glyphs of its own set. The owner looks at it in a live session.
