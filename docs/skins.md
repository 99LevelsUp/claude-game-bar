# Writing a skin

A skin is a folder with a manifest and a script. The script builds a tree of elements for the room it
is given; the bar lays the tree out, draws it and keeps its values fresh.

## The first one

Make the folder `~/.claude/claude-game-bar/skins/<name>/`; the name has small letters, digits and
hyphens. `manifest.toml` says what the skin is:

```toml
name = "gauges"
version = "1.0.0"
description = "Two gauges and the folder."
contract = 1

[vars.title]
type = "string"
description = "The title of the box."
default = "USAGE"
```

and `skin.luau` draws it:

```luau
local by_use = { [0] = "green", [70] = "orange", [90] = "red" }

local function gauge(name, metric)
	return row {
		grow = 1,
		spacing = 1,
		text { value = name, color = "gray" },
		bar { value = metric, colors = by_use, grow = 1, min_ch_width = 4 },
		text { value = metric },
	}
end

local function both()
	return row {
		grow = 1,
		spacing = 2,
		gauge("context", metrics.context.used),
		gauge("5h", metrics.limits.per5h),
	}
end

local function framed()
	return row {
		box { header = vars.title, border = "rounded", grow = 1, both() },
		text { value = metrics.project.folder, priority = 1 },
	}
end

function surfaces.under(room)
	return if room.ch_height >= 3 then framed() else both()
end
```

`/game-bar skin use gauges` draws it. Every session that shows it takes over what you save within
about a second. `/game-bar skin debug` says where each element is, what there was no room for, how long
the functions took and what is wrong.

`/game-bar skin dev <skin>` makes a copy of a downloaded skin to go on from; yours is drawn instead of
the download from then on. `skins/minimal/` in this repository is a small complete skin, and
`skins/test/` uses everything there is at least once, and after `/game-bar skin set test graphs true`
it runs made-up numbers through graphs of each style instead. `skins/doom/` is a large one, with a picture that
changes, from DOOM (1993), id Software, and panels that give way to it. `skins/minecraft/` has a chat that
is made of what changes in the metrics, and a slot that moves to what just happened.

## Elements

Every element is written `name { ... }`: named keys are properties, numbered entries are children.
`skin-lib/types.d.luau` lists every element, property, metric and function with its meaning. Give it to
[luau-lsp](https://github.com/JohnnyMorganz/luau-lsp) as a definitions file, and your editor completes
and checks what you write.

| Element | Shows |
|---|---|
| `grid` | the container: columns and rows, a border, lines between the cells, a header and a footer |
| `row`, `column`, `box`, `stack`, `anchor` | grids for the usual cases: beside, below, framed, over each other, and with the centre exactly in the middle |
| `text` | a value or `spans`, with colours, thresholds, an icon; too long, it wraps, scrolls or is cut |
| `bar`, `meter` | how much, in eighths of a cell or in whole glyphs |
| `graph`, `sparkline`, `columns` | a series |
| `list` | a window over many items |
| `image`, `sprite` | a picture, or one frame of several |

`row`, `box` and the others are plain Luau in `skin-lib/stdlib.luau`. A component of your own is a
function that returns an element, like `gauge` above. `styled(text, { color = "gray" })` is `text` with
other defaults, and `responsive { [0] = narrow, [100] = wide }` picks a function by the width.

**Room.** A width or height is a number of cells: `ch_width`, `min_ch_width`, `max_ch_width`, and the
same for the height. `grow` takes a share of what is left. When there is not enough, elements shrink to
their least size, then those with a `priority` are left out, the lowest first, and the rest is cut.
`measured` says how large an element is. A function in a grid's cell is called with the size of the cell,
where that does not depend on what is in it.

**Colours** are `#rrggbb`, `#rrggbbaa`, a CSS name or `transparent`. The bar does not know the terminal's
background, so on it a partly transparent colour is as good as none. A cell of a terminal has two
colours at most, one of the glyph and one behind it, whatever lies on top of what.

## Glyphs

No program can ask a terminal which characters its font has, so every set counts as there until the
user switches it off in `/game-bar settings`. The room of a surface function has the answer:
`room.glyphs.circle` is true where circles may be drawn. Always have something plainer for the others.
The elements and the images do that by themselves with `half`, `eighths`, `box`, `braille`, `quadrant`,
`sextant`, `octant`, `wedge` and `emoji`, and a graph of octants with `sixteenth` too.

| Set | Characters |
|---|---|
| `half`, `eighths` | `▀▄▌▐`, `▁`–`█` and `▉`–`▏` |
| `shade` | `░▒▓` and half cells of shade, U+1FB8C–U+1FB90 |
| `box` | the lines of box drawing with the round corners, U+2500–U+2570 |
| `braille` | U+2800–U+28FF |
| `quadrant` | blocks of 4 parts |
| `sextant`, `octant` | blocks of 6 and 8 parts |
| `wedge` | cells cut by a slanted edge, U+1FB3C–U+1FB6F |
| `triangle` | `◢◣◤◥`, and U+1FB9A and U+1FB9B |
| `diagonal` | `╱╲╳` |
| `line` | thin lines at each eighth of a cell and corners of them, U+1FB70–U+1FB7F |
| `slant` | shorter and longer slanted lines, U+1FBA0–U+1FBAE and U+1FBD0–U+1FBDF |
| `circle` | halves and quarters of a disc, U+1FBE8–U+1FBEF |
| `separated` | blocks of 4 and 6 parts with gaps, U+1CC21–U+1CC2F and U+1CE51–U+1CE8F |
| `sixteenth` | a sixteenth of a cell, and longer pieces at its edges, U+1CE90–U+1CEAF; a graph of octants draws a single dot with it, and without it as two |
| `large` | pieces of letters that are several cells high, U+1CE1A–U+1CE50 |
| `powerline` | pointed, round and slanted ends, U+E0B0–U+E0BF |
| `shape` | squares, circles, diamonds and other shapes such as `■◐◆⬢`, U+25A0–U+25FF without those of `triangle`, and U+2B12–U+2B2F |
| `shape_extended` | rarer ones: small and outlined shapes, crosses and stars, U+1F780–U+1F7D4 |
| `arrow` | `←↑→↓` and the others of U+2190–U+21FF |
| `arrow_long` | long, curved and double ones such as `⟶⤳⥁`, U+27F0–U+27FF and U+2900–U+297F |
| `arrow_heavy` | triangle-headed and wide ones such as `⭢⮕`, the arrows of U+2B00–U+2BB8 and U+1F800–U+1F8B1 |
| `number` | raised and lowered digits, fractions and Roman numerals such as `⁴₁⅛Ⅳ`, U+2070–U+209C and U+2150–U+218B |
| `enclosed` | numbers and letters in circles, filled ones too, and in brackets such as `①❶Ⓐ⑴`, U+2460–U+24FF and U+2776–U+2793 |
| `symbol` | stars, weather, chess, cards, dice, notes and signs such as `★☁♚♠⚅♪⚙`, U+2600–U+26FF |
| `dingbat` | ticks, crosses, stars and ornate arrows such as `✔✘✦➤`, U+2700–U+27BF without the numbers of `enclosed` |
| `technical` | keys and the signs of a player such as `⌘⏎⏵⏸⏻`, U+2300–U+23FF |
| `emoji` | emoji, the coloured pictures |

The bar counts two columns for those of them that are emoji by themselves, such as `⚡✅⏩⬛`, and one
for the others. Coloured circles and squares such as `🟠🟩` are emoji.

Nearly every terminal draws `half`, `eighths`, `box`, `braille` and `emoji`. Images are made of `half`,
`eighths`, `quadrant`, `sextant`, `octant` and `wedge` alone.

## Images

```luau
local face = sprite {
	frames = { calm = "calm.png", hurt = "hurt.png" },
	frame = "calm",
	max_ch_height = 5,
}

animate(function()
	while true do
		face.frame = if (metrics.context.used.value or 0) > 80 then "hurt" else "calm"
		wait(1)
	end
end)

function surfaces.under()
	return row { spacing = 1, face, text { value = metrics.context.used } }
end
```

`image { src = "logo.png" }` shows a PNG file of the skin. `sprite` shows one `frame` of its `frames`,
which are files by number or by name, or of the equal parts of one file: `src` with `columns` and `rows`,
counted from 1 along the rows. `frame` can also be a metric that gives the name or the number.

- An image keeps its proportions. It is as wide as it has pixels, or as its height allows, and shrinks
  when there is less room; it never grows. Give it a `ch_height` or a `max_ch_height`.
- The frames of a sprite all take the room of the largest, and smaller ones stand in the middle of its
  bottom edge. So the elements beside it do not move when the frame changes.
- A cell has two colours at most, so small pictures with clear shapes and few colours look best. Where
  a picture is transparent, what lies under it shows.
- An image is made into cells beside the drawing, which takes a moment the first time. Until then its
  place is empty, and a sprite shows the frame before. Keep the element outside the surface function, or
  it starts empty each time the function runs.
- A PNG file has 8 bits a channel and is not interlaced. It has at most 4 MiB, 4096 pixels a side and 2
  million in all, a sprite at most 256 frames, and an element draws at most 4096 cells.
- The images of one surface have 4 MiB together, at 256 bytes for each cell, in the order of the
  elements. One that has no room there keeps the picture that it had, for which there are another 4 MiB,
  or its place stays empty.
- What cannot be drawn leaves its place empty. The user is told once, and `/game-bar skin debug` lists it.

## Values

`value = metrics.context.used` shows the metric, and the bar keeps it fresh without running your script.
`metrics.context.used.value` is what it is now, for a decision; it is `nil` while there is none.
A metric is measured only while something uses it.

A surface function runs again when its surface changes size, when a value it uses comes or goes and
stays so for two refreshes, when a text that it read with `.value` changes, and after `refresh()`. It
does not run for every new number, so
do not compute texts from numbers: `format`, `colors`, `map`, `trend` and `history(metric, seconds)` do
that in the element.

## Time

```luau
local pulse = text { value = "●" }

animate(function()
	while true do
		pulse.color = "red"
		wait(0.5)
		pulse.color = "gray"
		wait(0.5)
	end
end)

function surfaces.under()
	return row { pulse, text { value = metrics.model.name } }
end
```

Keep what moves in a variable outside the surface function, and change its properties; that is cheaper
than a new tree. The bar draws at most ten times a second. Start an `animate` outside the surface
function, or every run starts another one.

## What a skin keeps

`vars` is one table for the skin's settings and its own data. The settings are those that the manifest
declares, each with a type (`string`, `number`, `boolean` or `table`), a description and, if you like, a
default; the user sees them with `/game-bar skin params` and changes them with `/game-bar skin set`, or in
the tab **Settings** of `/game-bar settings`: a boolean is a switch there, anything else a field. That
tab has the first 50 settings, and a value of over 200 characters, or one with
characters that a line cannot show, is changed by command only. The
description stands beside it, so make it one short sentence. Any other key is yours. Write into the table like into any other:

```luau
local most = text { format = "at most {value} %" }

animate(function()
	while true do
		vars.most = math.max(vars.most or 0, metrics.context.used.value or 0)
		most.value = vars.most
		wait(10)
	end
end)

function surfaces.under()
	return row { spacing = 1, text { value = metrics.context.used }, most }
end
```

- It is saved within a second and shared by every session of the skin, which has it a second later. A
  skin that writes all the time is saved every ten seconds.
- When two sessions change the same variable, the one that is saved first stands. So a counter that
  every session raises does not add up.
- It holds texts, finite numbers, booleans and tables of them, together at most 1 MiB and 10 000 entries.
  What cannot be saved stays in the script, and the user is told.
- The file `skin-data/<skin>/vars.luau` in the user directory can be edited by hand.
- **Never keep what comes from the conversation** there, such as the titles of tasks and agents.

## Files, limits and errors

`require("looks")` loads `looks.luau` of the skin, and `read("note.txt")` gives the content of any of its
files. A path never leads out of the folder. `write(path, bytes)` works only in a skin of the user's own.
A file that the skin's scripts wrote no longer starts the skin anew when it changes: every session
writes it. To load one that you changed by hand, choose another skin and then this one again.

There is no network, no process and no other file, and no `loadstring`, `getfenv`, `setfenv` or
`rawset`. Loading may take 200 ms, a surface function 20 ms, a coroutine 5 ms between two `wait`s, all
scripts of one frame 30 ms, and the skin 32 MiB of memory. What counts is the time the processor works
for the skin, not the time it waits for a busy computer. On the clock a frame may take 300 ms and
loading 2 s.

What fails shows its error with file and line in a row on its surface and a red `!` in the last cell. When
nothing of the skin can be drawn, the minimal skin stands in until it can.

Links and `on_click` are part of the contract, but the bar under the prompt cannot be clicked: Claude
Code delivers no clicks there. The same holds for the surfaces `above`, `pane` and `underlay`: a skin may
have their functions, and this version does not call them.

## Publishing

A repository on GitHub is a source when it has a release tagged `skins` with a package for each version
of each skin and the index `skins.json`:

```bash
cargo xtask skins <the index as it is, or a new file> <folder>
```

Run in a checkout of this repository, it packs every skin of `skins/` whose version the index does not
have yet, and draws its preview, which the settings window shows before anybody downloads the skin: what the
skin makes of 48 columns and 3 lines with made-up data and the glyphs that common terminals have.
Empty lines at the end are left out. `cargo xtask preview` prints the previews.
`.github/workflows/skins.yml` shows how the release is made of that. A version that was
published never changes: a bar that has seen it refuses another package under the same version. A user
adds the source with `/game-bar skin add <owner>/<repository>`.

`contract` is the version of these rules that the skin was written for. A bar draws the skins of every
contract it knows.
