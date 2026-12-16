# Contributing to claude-game-bar

The repository is [99LevelsUp/claude-game-bar](https://github.com/99LevelsUp/claude-game-bar), and
the npm package and its command are both `claude-game-bar`. Settings from the environment are named
`GAMEBAR_*`; the code reads them through `src/platform/env.js`, which falls back to the `DOOMBAR_*`
names of releases before 1.0.0.

[docs/architecture.md](docs/architecture.md) explains how the bar is built: the platform and the
games, one tick from the client through the daemon to the drawn skin, hooks, scripts and assets.
Read it first; this file covers how to change things.

## Ideas and bugs

Open proposals, ideas and bugs are [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
Labels give the area (`daemon`, `render`, `skins`, `chat`, `wc3`, `install`, `housekeeping`,
`performance`, `mugshot`, `legacy`), `bug` or `enhancement`, and the state when it is not plain
open work: `idea` (not decided yet), `blocked` (waiting on something outside the project) or
`needs-decision` (waiting on the maintainer). A pull request that finishes an issue says
`Fixes #<number>` in its description, which closes the issue when it merges.

The plans and ideation documents in `docs/` cite the IDs of the backlog that came before the issues
(D-18, G-5, …); `docs/BACKLOG.md` maps each one to its issue.

## Changes go through a pull request

`master` is protected: it cannot be force-pushed or deleted, and it takes changes only through a
pull request whose `test` and `e2e` checks (the `Test` workflow on Linux) have passed. No review
approval is required. This holds for everyone, including the repository owner. The same workflow
also runs the suite on Windows (`test-windows`) and the script host on every supported Node on
both systems; the merge waits for them only once they are made required checks.

1. Branch from an up-to-date `master`: `git switch master && git pull && git switch -c <type>/<topic>`
   (`feat/`, `fix/`, `docs/`, `chore/`, `release/`).
2. Commit as often as you like and push the branch: `git push -u origin <branch>`.
3. Open a pull request: `gh pr create --fill` (or `--draft` while it is in progress; the checks
   run on every push either way).
4. When `test` and `e2e` are green, merge with a merge commit: `gh pr merge --merge --delete-branch`.
   Merge commits keep the branch's commit hashes, which commit messages and PR descriptions
   refer to.
5. Update your local `master`: `git switch master && git pull`.

Run the tests locally before pushing: `npm test`, and `npm run test:e2e` on its own (it starts
real daemons and must not run alongside anything else).

## The conformance corpus

The bar is being rewritten in Rust as 4.0, which must draw exactly what 3.x draws. `corpus/` holds
the proof's inputs: each case is one 3.x render recorded with everything it read from outside (the
settings it read, the clock, the payload, outside reads as the values the render derives from them,
the bar's state files before and after, the face cache among them, and the images a skin draws from
the user directory) and the bytes it drew. Images of the bar's own package are not copied into a
case: a replay reads them from the checkout. Corpus files are binary in git.

- `node scripts/harvest-corpus.mjs` rewrites the corpus from the bundled skins, sandboxed, on a fixed
  machine (the checkout's file times and sizes included), so two harvests write the same bytes.
  Run it again when a change alters what 3.x draws, and commit the new cases with the change.
- `GAMEBAR_CAPTURE=<dir>` makes a session's bar record every render it draws for that session as a
  case in `<dir>` (capped at 256 MiB). It is the session's own setting: the client forwards it to
  the render daemon like the other session settings, so a daemon records only the sessions that set
  it. Use an absolute path; the daemon resolves a relative one against its own working directory.
  Unset, it costs one lookup per render and changes nothing.
- `node scripts/sanitize-capture.mjs --out corpus <case dir>...` admits a recorded case only when it replays to its own bytes,
  replaces paths, names, ids, task titles and subagent descriptions, and rejects the case when
  anything still identifies the machine or its user, or still holds a value it replaced. Every case
  passes it before it enters `corpus/`.
- `node scripts/export-widths.mjs` freezes the display width of every character the corpus draws
  (`corpus/widths.json`).

## Adding a game

A game is data, scripts and assets. It brings no layout code: the bar is a tree of the platform's
shared nodes (containers and metric visuals, `src/kit/nodes/`), and a game's skin file composes that
tree in TOML. A game that needs only the nodes the platform has changes nothing outside its two
folders. A new kind of node, such as a minimap, is ordinary platform work in `src/kit/nodes/`.

```
src/games/<game>/
  game.toml          the manifest
  <game>.toml        the game's skins, as named entries of one file
packages/<game>/     the npm package @claude-game-bar/<game> (see packages/README.md)
  package.json
  images/, scripts/, conversations/   its assets, in subfolders by kind
```

The registry, `src/games/index.js`, finds the game folders itself (sorted by name, the order
`skin next` cycles through). The rest of the code reaches a game only through it;
`test/games/general-part.test.mjs` fails when a game's name appears anywhere else in `src/` or
`bin/`.

The manifest, `game.toml` (the comment at the top of `src/games/index.js` lists every key):

- `name`, `description`: the game's name, which `skin <name>` also accepts, and the blurb in the
  skin list.
- `default`: true for the one game drawn when nothing is chosen, the built-in `default` game.
  `default_skin`: the skin drawn when the game itself is chosen.
- `[vars]`: the game's style, variables its skins read (`panel = "#1c2036"`,
  `threshold = ["$good", "$warn", "$bad"]`); see [Variables and expressions](#variables-and-expressions).
- `[lines]`: line sets of its own, eleven characters each (see [Lines](#lines)).
- `[legacy]`: what a release before 3.0.0 saved. `aliases` are older theme names that still
  choose the game; `reads_presets` says whether the file name of `GAMEBAR_PRESET` picks the size;
  `presets` maps a preset file name (without `.toml`) to the skin name of that size; `skins` maps
  old skin names to the entries they draw now (`"doom-full" = "doom"`).
- `[assets]`: `package` (`@claude-game-bar/<game>`), `version` and `integrity`, the one version of
  the assets package the bar installs. `0.0.0` and an empty integrity pin nothing: the assets then
  come only from a checkout's `packages/<game>/`. A game without `[assets]` (the built-in default
  game) has no package at all. See [Asset packages](#asset-packages).

`test/games/fixture-game/` is a working example of a game that is a folder and nothing else;
`test/games/registry.test.mjs` registers and draws it.

### Skins

A game's skin file holds its components and its named skins. The loader's header comment
(`src/kit/layout/load.js`) is the reference; the design behind it, with worked examples, is
`docs/ideation/2026-11-20-skin-component-system.md`.

```toml
version = 2                 # the format; a file without it is not loaded
game = "doom"

[skin.doom]                 # a skin a user picks: its root, and optionally its own vars
root = "bar"

[element.bar]               # a component, by id
kind = "switch"
children = ["tall", "line"]

[element.context]
kind = "list"
gap = 1
children = [                # a child is an id, an inline node, or { ref = "id", vars = { ... } }
  { kind = "label", text = "🧠" },
  { kind = "bar", metric = "context.hp", label = "none", grow = 1 },
  { kind = "number", metric = "context.hp", color = "$threshold" },
]
```

- A child is an element id, an inline node (it gets the id `parent.1`, `parent.2`), or a reference
  with variables of its own for its subtree. An element placed in several places (shared by switch
  cases) is drawn in each, with its own script state.
- `{ kind = "repeat", template = "slot", items = [{ id = "slot-cost", metric = "cost.total" }, ...] }`
  in a list of children copies the template once per item, its `{placeholders}` filled from the
  item and its id taken from the item's `id`.
- A user skin is a file of the same format in `skins/<name>/<name>.toml`; it draws its entry named
  like the folder, else its first. With `game = "<game>"` it draws with that game's style.

**Every node** has these settings (`SHARED` in `src/kit/nodes/schema.js`):

| Setting | Meaning |
|---|---|
| `kind` | the container, chrome leaf or visual it is |
| `width`, `min_width`, `max_width` | natural, fewest and most columns; a visual's own come from its value's type, a container's from its children (`min_width` on a container is a floor) |
| `rows`, `min_rows` | the rows it wants and the fewest it can live with. Sizes (these, the widths, and a kind's `gap`, `padding`, `columns`, `count`) stop at 1000 columns and 200 rows (`MAX_COLUMNS`, `MAX_ROWS`); a larger value is reported and its default used |
| `grow` | a weight: how much of a parent's spare room it takes (0 = none) |
| `priority` | an integer marks it optional: dropped when room runs out, the lowest first. Without one it is essential: never dropped on its own |
| `empty` | what it does with nothing to show: `collapse` (no room), `blank` (a leaf keeps its minimum size, a container its frame and title), `zero` / `full` (draws as if the value were 0 % / 100 %) |
| `empty_when` | an expression: while true, the node has nothing to show |
| `align` | where its content sits in the width it was given |
| `color`, `background` | inherited from the parent when not set |
| `script` | a script run each render (below) |
| `place` | where it sits inside `layers` |

**Containers** (`src/kit/nodes/containers/`):

- `anchor`: nine places (`top_left` ... `bottom_right`) around a `center`. It takes the whole width.
  With `balance = "mirror"` (the default) both sides are equally wide, so the centre starts exactly
  at `⌊(W − centre) / 2⌋`, and each side degrades inside its own half; `gravity = "in"` pulls the
  content toward the centre, `"out"` to the edges.
- `list`: children in a `direction` (`horizontal` or `vertical`), with `align` (`start`, `center`,
  `end`, `between`), `cross` (`start`, `center`, `end`, `stretch`), `gap`, `separator` and `cut`
  (the end that loses children first; by default the end away from `align`).
- `box`: a list with a `title`, a `fill`, a `border` (a line set) and `padding`. It gives up its
  decoration in this order: padding, border, title row.
- `grid`: equal cells, `columns` a row, with `lines`, `selected_lines`, `line_color`,
  `selected_color`, `fill` and `cell_align`. All cells shrink together, and a joint is drawn from
  the arms that are there, so any number of cells can be selected by its script.
- `layers`: children drawn over each other; a glyph keeps the background of what is under it.
- `switch`: `cases = [{ when = "= ...", node = ... }, ...]` (a case without `when` is the else),
  or `children` for cases without conditions. It draws the first case whose condition holds and
  whose node fits; the conditions may read `$width` and `$rows`, the room it was given: an
  anchor's side, a grid's cell, a box's inside. A side its container does not bound (the width of
  a child of a list across, the height of one of a list down) is the container's room.

**Leaves** (`src/kit/nodes/visuals/`): `label` (fixed text), and the visuals `text`, `number`,
`bar`, `meter`, `state`, `sparkline`, `columns`, `scroll`, `chat` and `sprite` (frames). Each
descriptor lists its own parameters with their meaning, type and default, and the value types it
draws. A `text` or `number` of a formatted type (`percent`, `count`, `money`, `duration`, `time`,
`ratio`) takes its natural and minimum width from the type's bounded formatter
(`src/metrics/format.js`), so a value never moves the bar.

**Fitting.** When the bar does not fit the terminal's width or its row budget (`GAMEBAR_MAX_ROWS`,
else a third of the terminal's rows), every node first shrinks toward its minimum (in a list, the
children with `grow` first, so a bar narrows before the value beside it takes its short form); then, at the
smallest container that overflows: decoration goes, optional nodes are dropped (lowest priority
first, from the cut end), inner switches take their next case, and only then does the enclosing
switch move on. If even the last case does not fit, it is drawn cut at the edge.

Kinds and parameters the design specifies but this release does not build (`each`, `marks`,
`image`, `rule`, a computed `value`, `type`, `trend`, `trend_window`, `currency`, `joined`, a
skin's `before` script, a sprite's `draw`, the `block` line set) are reported as not available in
this version.

A part of a skin that does not hold (an unknown key, kind, metric or parameter, a missing child, an
expression that does not parse) is skipped with one warning, shown as a dim line under the bar for
60 seconds, and the rest is drawn. A skin that throws while it is drawn gives way to the default
game's default skin, and the warning names the error (`render-failed`, `src/render-core.js`).

### Placements

From 4.0 a skin entry may say which surfaces its parts are drawn on. The Rust core reads the table
(`crates/gamebar-core/src/skin/placements.rs`); 3.x does not, and warns in its bar about the
unknown setting, so the bundled skins under `src/games/` get placements only once 4.0 reads them
from its own game folders.

```toml
[skin.hud]
root = "hud"

[skin.hud.placements]
under_prompt_command = "bar"                       # a node id of this skin's tree
above_prompt = { node = "portrait", max_fps = 30 } # or a table with a frame-rate cap
```

| Key | Surface |
|---|---|
| `under_prompt_mod` | under the prompt, drawn by the mod: at most `maxRows` rows and never more than 5, redrawn about 11 times a second, text only |
| `under_prompt_command` | under the prompt, printed by the statusLine command: rows uncut, once a second |
| `above_prompt` | the band above the prompt |
| `pane` | the pane |
| `underlay` | the underlay |

- Each entry names a node of the skin's tree by its id: the root, an element placed under it, or an
  inline node's generated id (`parent.1`). An element placed in several places is taken at its
  first, children before places before switch cases.
- `above_prompt`, `pane` and `underlay` may carry `max_fps`, a whole number from 1 to 60. The two
  surfaces under the prompt take none.
- **The rows under the prompt come from the mod or from the command, never both.** A skin uses
  `under_prompt_mod` or `under_prompt_command`, not the two together: once the mod adds a row to
  the command's output, the whole answer must fit `maxRows`, which shrinks while a task list shows.
  A skin that needs more than 5 rows under the prompt puts them on the command; one that wants the
  faster redraw keeps to 5 rows through the mod. A skin may also draw nothing under the prompt.
- A skin without the table, or with an empty one, draws its whole tree under the prompt through
  the mod, as every skin did before.
- A table that does not hold is not drawn in part: an unknown surface (`unknown-placement`), a node
  the tree lacks (`missing-node`), both surfaces under the prompt (`two-under-prompt`), a `max_fps`
  that is not a whole number from 1 to 60 or sits on a surface under the prompt (`bad-frame-cap`),
  or a placement of any other shape
  (`invalid-placement`) skips the whole skin with one warning per fault, and the session draws the
  default game's default skin, as for a skin file that does not parse. The file's other skins
  still load.

### Variables and expressions

Any parameter may be `"$name"`, `"text with ${name}"`, or an expression starting with `=`:

```toml
color = "= case when $context.hp > 80 then $bad when $context.hp > 50 then $warn else $good end"
title = "= case when $act.agents > 0 then 'AGENTS (' || $act.agents || ')' else 'AGENTS' end"
empty_when = "= not has($ratelimit.5h)"
```

The language (`src/kit/layout/expr.js`) has numbers, `'text'`, `true`, `false`, `null`, `+ - * / %`,
`||` (joins text), `= <> < <= > >=`, `in (...)`, `and`, `or`, `not`, `case when ... then ... else
... end`, and the functions `has`, `coalesce`, `min`, `max`, `clamp`, `round`, `floor`, `len`,
`mix(colour, colour, 0-1)` and `format($x[, 'compact'])`. It is parsed by the bar, never run as
JavaScript. A name nobody defines, or a value of the wrong kind, keeps the parameter's default with a
warning.

The variables (`src/kit/layout/vars.js`): the game's `[vars]`, then the skin entry's `vars`, then a
node's `vars` for its subtree. Every metric is a variable under its catalogue id, and a dot reads a
field (`$git.branch.text`). `$now` and `$tick` are the time.

### Lines

A box's `border` and a grid's `lines` name a line set of eleven characters, in this order: top-left
corner, horizontal line, top joint, top-right corner, vertical line, left joint, cross, right
joint, bottom-left corner, bottom joint, bottom-right corner. The bar has `light`, `heavy`,
`double`, `rounded` and `ascii`; a game adds its own in `[lines]`.

### Assets

An asset reference is `<game>:<path>`, a path inside that game's assets package
(`doom:images/mugshot/STFST01.png`). A plain path is the skin's own: inside a user skin's folder,
or for a bundled skin inside its game folder `src/games/<game>/`. A reference naming an npm package
(`@scope/...`) is refused with a warning; the bar installs only the packages game manifests pin.

A checkout finds a game's assets in its own `packages/<game>/`. Anywhere else the bar installs the
pinned version into the store, `<user dir>/assets/<game>@<version>/node_modules/@claude-game-bar/<game>/`,
under the store's `install.lock`; a failed install leaves a `<game>@<version>.retry` marker that
holds the next attempt back for 10 minutes, and a version no skin drawn within 30 days used is
removed (`src/platform/assets.js`). 3.x installs by running `npm install --ignore-scripts` in a
detached Node process and compares the integrity npm recorded with the pin. The 4.0 binary
(`crates/gamebar/src/assets/`) needs no Node or npm: it fetches the tarball from the npm registry
over HTTPS (rustls with bundled roots), checks that the whole file hashes to the pinned sha512
before decompressing anything, and unpacks only plain files and folders below `package/` into a
temporary folder of the store, which it renames into place. The 4.0 binary refuses an asset package
whose tarball is larger than 50 MiB. Both keep the same store, lock, retry
marker and usage records, so they share one store. With `GAMEBAR_INERT=1` the 4.0 store fetches
nothing and writes nothing.

A `sprite` draws every frame of its `frames` folder on one canvas, the size of the folder's largest
frame (`frameCanvas` in `src/kit/raster/asset-raster.js`), so frames of different sizes keep one
scale and never jump; it is as wide as that canvas drawn at its `rows`.

### Skin scripts

This interface is internal and may change between releases. Its reference is the header comment of
`src/kit/skin/scripts.js`, with the host's rules in `src/platform/scripts/host.js`.

Any node can name a `script`: the bar runs it before the node is drawn, and what it returns changes
how the node looks this render. A `sprite` needs one to pick its frame; DOOM's
mugshot (`packages/doom/scripts/mugshot.js`) and Minecraft's hotbar highlight
(`packages/minecraft/scripts/hotbar-highlight.js`) are working examples.

The Rust 4.0 bar runs no JavaScript: it reads each script's data form, a TOML file next to it by
name (`mugshot.toml` next to `mugshot.js`; see *Script data forms* below). Skins keep naming the
`.js` file, and 3.x keeps running it, so a bundled script changes in both files at once.

A script is a plain JavaScript file, a classic script rather than a module (no `import` or
`export`), that defines a global function `render(input)`. It runs in a context of its own with the
language's built-ins only: no timers, no `require`, no `eval`, no WebAssembly, no `console`. It
returns its result directly; a returned promise counts as an error. Input and output travel as
JSON, so a value JSON cannot hold (an age of `Infinity`) arrives as `null`.

`input`:

| Field | What it is |
|---|---|
| `value` | the node's metric value, raw as the catalogue gives it; `null` without a metric or while the session does not report it |
| `standIn` | `null` while `value` is the metric's own; `"zero"` or `"full"` while the node draws a stand-in for an absent metric (its `empty`) |
| `metric` | the metric id, or `null` |
| `params` | the node's parameters for this render, defaults filled in and expressions evaluated |
| `reaction` | the session's game-neutral reaction (`src/metrics/reaction.js`): `expr` and `exprAge` (what just happened and how many seconds ago), `flash` (the reaction showing now: `"dead"`, `"god"`, an expression or `null`), `hp` (0 healthy to 4), `god`, `dead` |
| `now` | the time in seconds; `tick` the render tick |
| `width`, `rows` | the columns and rows the fit gave the node |
| `children` | a container's drawn children, in order: `[{ id, metric, value, standIn, width }]`, `id` the element id the skin gives each |
| `state` | what the script returned as `state` the last time it ran for this node in this session (a node placed in several places has a state in each); `{}` the first time, and again after the skin or the script changes |

The result (anything else is ignored):

| Field | What it does |
|---|---|
| `frame` | the frame a `sprite` draws: a file name in its `frames` folder, `.png` added when it has no extension |
| `selected` | the cells a `grid` selects: one index among `children`, or a list of indices or child ids; any number, or none |
| `params` | parameters drawn instead of the skin's this render (characters, colours, icons). A value the node's kind does not accept keeps the skin's. A `color` or `background` on a container reaches its children as the skin's would: a child that sets no `color` of its own takes it, at any depth, and the background is the surface they are drawn on. A script never changes a node's size: a node drawn wider is cut to its columns |
| `state` | kept for the next run; it is the only thing that survives, since the input is a copy |

Where a script comes from follows the asset rules above: `<game>:<path>` from that game's assets, a
plain path from the skin's own folder. A path that leads out of that folder, or an absolute one, is
refused with a warning and never run.

Budgets and failures:

- Each call has 20 ms, enforced by the script's own timeout. All scripts of one render pass of the
  daemon share 200 ms across every session it draws; when a session finds none left, its nodes
  keep their script's last output (up to 5 s old, else their defaults) for that render, with no
  warning and nothing turned off.
- A script that throws, cannot be loaded or returns a promise draws its node's default (a
  sprite's `default_frame`, else a blank of its width), shows a warning under the bar, and is
  not run again until its file or its skin changes.
- A script that runs past its budget is stopped and turned off for a cooldown: 2 s, doubling each
  time it runs late again in a row, up to 10 minutes. A call that returns in time resets the
  cooldown to 2 s; a change of its file or skin ends it at once. The first time in a row is most
  likely the machine stalling, so its node keeps the script's last output (up to 5 s old) and no
  warning shows; from the second time in a row it draws its default and the warning line says so.
- All scripts share one worker thread with a 64 MB heap.

Scripts run only in the render daemon. The one-shot status line (no bash 5, or no daemon) runs
none: a sprite shows its `default_frame` there, and a chat plays the platform's metrics library
only.

Scripts are trusted code, like any program the user installs: the bar runs them from the user's own
skin folders and from the game packages it installed, and never downloads code from anywhere else.
The script context keeps timers, `require` and `eval` out of reach, but it is not a security
boundary.

### Conversation libraries

A `chat` node plays conversations about the session; it costs no tokens. The platform's metrics
library (`src/kit/chat/metrics-library.js`) always plays, the one-shot status line included. A skin
adds libraries in the chat's `libraries` parameter; each is a script, found like any other, that
defines `conversations(facts)` instead of `render`. Same budgets and failure rules; a library that
fails is left out of the chat with a warning. `packages/minecraft/conversations/minecraft.js` is
a working example; 4.0 reads its data form, `minecraft.toml` next to it (*Script data forms*
below).

`facts` holds every fact the chat can say (model, effort, context, rate limits, branch, tasks, CPU
and more), as strings and numbers, `null` when unknown; a value the bar formats (the cost, the
resets, the clock, the task ratio, the savings) is the same string the bar shows (`"$1.83"`,
`"2h13m"`, `"14:23"`, `"2/5"`, `"8.3k 63%"`); the list is `facts()` in the metrics
library. `family` lists the Claude model family by display name, one model per tier, so a library
can cast other players from it without keeping its own list of models. The bar learns it
(`src/metrics/models.js`, the metric `model.family`): it starts from a seed list and takes in every
running or advisor model it sees, a newer version replacing its tier's model and a new tier joining
at the end; what it learned is kept in `models.json` in the user directory. The function returns:

```js
{ cast: { a: "Ada", b: "Ben" }, conversations: { "<key>": [line, ...], ... } }
```

A line is one of:

- `[role, "text"]`: a message, drawn `<name> text`. Role `"me"` is the running model; another role
  is a name of the cast, or the role itself when the cast does not name it.
- `[role, ["text", "backup", ...]]`: the first text whose placeholders are all known.
- `"text"`: a plain line in the chat's system colour.
- `[{ text, role }, ...]`: parts in their own colours, role `"text"`, `"me"`, `"system"` or
  `"accent"`.

Text may name any fact or cast role in braces (`{ctx}`, `{me}`, `{a}`); a line with a fact that is
not known is left out.

The sources merge in order: the metrics library, the skin's libraries in the order it lists them,
then the chat's own `conversations` parameter. A later conversation with an existing key replaces
it in its place; a new key plays after the rest. Every key in `drop` is left out at the end. The
metrics library's keys are listed at the top of its file.

A skin's own conversations are text, one line per line: `role: text` is a message, any other line
a plain line. Quote a key that has a dot:

```toml
[element.chat]
kind = "chat"
drop = ["cost.ask", "cost.answer"]

[element.chat.conversations]
"ctx.low" = """
a: {me}, your context is at {ctx}%
me: time to wrap up
"""
greeting = "a: hi {me}!"
```

### Script data forms

The Rust 4.0 bar has no script VM. It runs a script or conversation library from its data form: a
TOML file next to the JavaScript file, with the same name and `.toml` in place of `.js`. The data
engine is `crates/gamebar-core/src/script/`, and its script host (`script/batch.rs`) answers the
render's script batch as 3.x's does: a script without a data form, or whose data form does not
parse, fails with a warning under the bar and stays off until its data form or its skin changes; a
call that takes longer than its 20 ms budget is a timeout with 3.x's cooldown (2 s, doubling in a
row up to 10 min). `crates/gamebar-core/tests/script_data.rs` checks every bundled data form against
its JavaScript, with expected outputs produced by running the JavaScript with Node through JSON, as
the script worker runs it (`crates/gamebar-core/tests/fixtures/scripts/expected.json`), and
`crates/gamebar-core/tests/corpus_data.rs` replays every corpus case that runs scripts with the data
engine in place of the recorded results. `test/games/script-data-fixture.test.mjs` (part of
`npm test`) replays every input of that fixture through the JavaScript, so a change to the
JavaScript alone fails it. After a change to either file, write the expectations again from the
JavaScript and make the data form match them:

```bash
node test/games/script-data-fixture.test.mjs --update
```

The engine refuses a data form over 256 KiB, and a conversation library with more than 500
conversations, 2,000 lines (a conditional line and the line it guards count as two) or 64 `[let]`
values, as it refuses one that does not parse. The bundled forms are far below these limits. A
library call fails when a `[let]` value or a line builds a text over 1 KiB (a fact passed on as it
is, such as a long `$effort`, is said however long, and a condition is only tested), and stops
after the expression during which it ran past its 20 ms budget, which the bar reports as a
timeout. The budget is measured on the script host's clock, the one every call is timed with; the
engine reads no clock of its own.

A data form's `kind` names one of three programs. Text in a frame may name an input field in
braces, printed as JavaScript prints it (`{reaction.hp}`; `undefined` and `null` print as words).

`kind = "frame"` returns `{ frame }` for a `sprite` (`packages/doom/scripts/mugshot.toml`):

```toml
kind = "frame"
key = "reaction.flash"        # the input field that picks a frame
other = "STFST{reaction.hp}1" # a key that is set but has no frame; also no `now` to idle by

[frames]                      # the key's value -> its frame
dead = "STFDEAD0"
ouch = "STFOUCH{reaction.hp}"

[idle]                        # the key unset: {pick} is hash(floor(now / every)) % choices
every = 2
choices = 3
frame = "STFST{reaction.hp}{pick}"
```

`kind = "select"` returns `{ selected, state: { cell, id, movedAt } }` for a `grid`, or `{}` while
it draws no child (`packages/minecraft/scripts/hotbar-highlight.toml`). A recent reaction selects
the child of the id it maps to; otherwise the hash of the clock picks one. `movedAt` stays the
stored state's own while the same child stays selected:

```toml
kind = "select"

[react]               # while `age` is a number under `hold`, the reaction's child by its id
key = "reaction.expr"
age = "reaction.exprAge"
hold = 6
ids = { ouch = "slot-errors", kill = "slot-added", evl = "slot-tasks" }

[idle]                # else hash(floor(now / every)) % the number of children
every = 7
```

The hash is the 32-bit mix both 3.x scripts use (`Math.imul` by `0x9e3779b1`, `x ^ x >>> 15`,
`Math.imul` by `0x85ebca77`, `x ^ x >>> 13`).

`kind = "conversations"` returns `{ cast, conversations }` for a chat
(`packages/minecraft/conversations/minecraft.toml`). The cast is the `family` fact's names, or
`fallback` while it has none, without the running model, given to `roles` in order. Each
`[[conversation]]` plays under its `key` while its `when` holds (no `when`: always), in file order.
`when`, the values of `[let]` and a message text that starts with `=` are written in the skin
expression language (*Variables and expressions*): `$fact` reads a fact or a `[let]` value, and
`has($fact)` is true while the fact is known.

```toml
kind = "conversations"

[cast]
roles = ["a", "b", "c"]
fallback = ["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"]

[let]
night = "has($hour) and ($hour >= 21 or $hour < 6)"

[[conversation]]
key = "clock.answer"
when = "$clock"
lines = [
  ["b", "= case when $night then 'it''s {clock}, i should sleep' else 'it''s {clock}' end"],
  { when = "$night", line = ["a", "skip the night pls"] },
]
```

A line is any line form of a library (above), or `{ when = "...", line = ... }`, said only while
its condition holds. A plain line that an expression computes as null is left out. Placeholders such
as `{clock}` stay in the text: the chat fills them in.

## Releasing

A release is published by pushing a `vX.Y.Z` tag: `.github/workflows/publish.yml` runs the tests
and publishes to npm with trusted publishing (no token). The tag must point at a commit that is
already on `master`, so the version bump goes through a pull request first:

1. `git switch master && git pull && git switch -c release/X.Y.Z`
2. Move the `[Unreleased]` entries in `CHANGELOG.md` under `## [X.Y.Z] - YYYY-MM-DD`, add the
   compare link at the bottom, and commit it on its own: `docs: changelog for X.Y.Z`.
3. `npm version <patch|minor|major> --no-git-tag-version` (runs `npm test` first), then commit
   `package.json` and `package-lock.json` with the message `X.Y.Z`.
4. Push the branch, open a pull request, and merge it once the checks are green.
5. Tag the merged commit and push only the tag:

   ```sh
   git switch master && git pull
   git tag -a vX.Y.Z -m X.Y.Z
   git push origin vX.Y.Z
   ```

6. Check the outcome: `gh run watch` on the `Publish to npm` run, then
   `npm view claude-game-bar version --prefer-online`.

If the publish run fails (for example a test that only fails in CI), nothing reaches npm. Fix it
through a pull request, then move the tag to the fixed commit on `master`:
`git push origin :refs/tags/vX.Y.Z`, `git tag -fa vX.Y.Z -m X.Y.Z <commit>`, `git push origin vX.Y.Z`.

### Asset packages

Each game's assets are their own npm package, `@claude-game-bar/<game>`, published from
`packages/<game>/`. The main package ships no game assets (`test/install/package-files.test.mjs`
checks that): an installed bar fetches the version its game manifests pin, in the background, the
first time a skin needs it.

`.github/workflows/publish-assets.yml` runs on every push to `master` that touches an asset package.
It publishes each package whose version is not on npm yet, with trusted publishing and provenance,
from the GitHub environment `npm-assets`, whose deployment rule allows only `master`. A version
already on npm, the placeholder `0.0.0` and a package npm does not know yet are skipped with a
notice.

To change a game's assets:

1. In one pull request, change the files, bump `version` in `packages/<game>/package.json`, and
   set the same `version` in `src/games/<game>/game.toml` (`[assets]`). The package-files test
   fails while the two differ. A version is never `0.0.0`, which means "not published".
2. Merge it. The workflow publishes the new version.
3. In a second pull request, set `integrity` in `game.toml` to what
   `npm view @claude-game-bar/<game>@<version> dist.integrity` prints. Until then `game.toml` pins
   the new version with the old version's integrity. A checkout is not affected: it uses its own
   `packages/<game>/` folder. A bar installed from a release cut in that state would fail to
   install the game's assets (the installed package's "integrity is not the pinned one",
   `src/platform/assets.js`) and draw the game without them, so no 3.x release may be cut between
   the two pull requests.
4. Release the bar as usual. Users get the new assets with that release, never earlier.

#### One-time bootstrap (owner)

Trusted publishing can be set up only for a package that exists, so each new package name starts by
hand:

1. Create the npm organisation `claude-game-bar` (once).
2. Set the package's first version (not `0.0.0`) in its `package.json` and manifest, then publish
   it from its folder: `cd packages/<game> && npm publish --access public`.
3. On npm, add a trusted publisher to the package: this repository, workflow `publish-assets.yml`,
   environment `npm-assets`. In the repository settings, create the `npm-assets` environment with a
   deployment rule that allows only `master`.
4. In the package's settings on npm, require two-factor authentication and disallow tokens.
5. Pin the published version and its integrity in the manifest, as in step 3 above.

Status: `@claude-game-bar/doom` and `@claude-game-bar/minecraft` were published by hand at 1.0.0
(steps 1 and 2). Both have a trusted publisher for `publish-assets.yml` (step 3): minecraft since
1.0.1 (18.11.2026), doom since 1.1.0 (09.12.2026), which the workflow published with provenance
and the manifests pin (step 5).
