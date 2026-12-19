# Contributing to claude-game-bar

The repository is [99LevelsUp/claude-game-bar](https://github.com/99LevelsUp/claude-game-bar), and
the binary is `claude-game-bar`. Settings from the environment are named `GAMEBAR_*`.

[docs/architecture.md](docs/architecture.md) explains how the bar is built: the mod, the session
process, the render core, the games and the asset store. Read it first; this file covers how to
change things.

## Ideas and bugs

Open proposals, ideas and bugs are [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
Labels give the area, `bug` or `enhancement`, and the state when it is not plain open work: `idea`
(not decided yet), `blocked` (waiting on something outside the project) or `needs-decision`
(waiting on the maintainer). A pull request that finishes an issue says `Fixes #<number>` in its
description, which closes the issue when it merges.

The plans and ideation documents in `docs/` cite the IDs of the backlog that came before the issues
(D-18, G-5, …); `docs/BACKLOG.md` maps each one to its issue.

## Changes go through a pull request

`master` is protected: it cannot be force-pushed or deleted, and it takes changes only through a
pull request whose required checks have passed. The required checks are the `Rust` workflow's
`lint` job and its three `test (…)` jobs (Windows x64, Linux x64 and Linux arm64). No review
approval is required. This holds for everyone, including the repository owner.

1. Branch from an up-to-date `master`: `git switch master && git pull && git switch -c <type>/<topic>`
   (`feat/`, `fix/`, `docs/`, `chore/`, `release/`).
2. Commit as often as you like and push the branch: `git push -u origin <branch>`.
3. Open a pull request: `gh pr create --fill` (or `--draft` while it is in progress; the checks
   run on every push either way).
4. When the checks are green, merge with a merge commit: `gh pr merge --merge --delete-branch`.
   Merge commits keep the branch's commit hashes, which commit messages and PR descriptions
   refer to.
5. Update your local `master`: `git switch master && git pull`.

## Building and testing

`rust-toolchain.toml` pins the Rust version with `rustfmt` and `clippy`; rustup installs it on the
first `cargo` command. Run what CI runs before you push:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The `Rust` workflow (`.github/workflows/rust.yml`) runs `fmt` and `clippy` once (`lint`), and the
tests on `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`,
each building the release binary and uploading it as a workflow artifact.

The mod has tests of its own, run locally by Claude Code (see [mod/README.md](mod/README.md)):

```bash
claude plugin validate mod
claude plugin test mod
```

`cargo xtask measure` starts a number of `claude-game-bar bar` processes fed by a fake mod and
reports what they cost in CPU and memory; `cargo xtask spawn-loop` counts failed starts of a binary
started over and over.

## The corpus

`corpus/` holds recorded render cases: each case is one render with everything it read from outside
(the settings, the clock, the payload, outside reads, the bar's state files before and after, and
the images a skin draws from the user directory) and the bytes it drew. `cargo test` replays every
case against the render core (`crates/gamebar-core/tests/corpus.rs`) and fails when one draws other
bytes. `corpus/widths.json` freezes the display width of every character the corpus draws.

The corpus is frozen data. No recorded file is edited to make a case pass, with one exception: when
the bundled games moved from `src/games/` to `games/` on 19.12.2026, the games path in the recorded
script state keys of 63 cases was rewritten, and nothing else changed. `corpus/divergences.md`
lists every case the core is excused from matching, and why (none at present); a change that makes
a case draw differently is a defect of the change, unless that file names it as an intentional
difference. Corpus files are binary in git.

## Adding a game

A game is data and assets. It brings no layout code: the bar is a tree of the platform's shared
nodes (containers and metric visuals, `crates/gamebar-core/src/nodes/`), and a game's skin file
composes that tree in TOML. A game that needs only the nodes the platform has changes nothing
outside its two folders. A new kind of node, such as a minimap, is ordinary platform work in
`crates/gamebar-core/src/nodes/`.

```
games/<game>/
  game.toml          the manifest
  <game>.toml        the game's skins, as named entries of one file
packages/<game>/     the npm package @claude-game-bar/<game> (see packages/README.md)
  package.json
  images/, scripts/, conversations/   its assets, in subfolders by kind
```

The registry (`crates/gamebar-core/src/games.rs`) finds the game folders under `games/` itself,
sorted by name. The rest of the code reaches a game only through it.

The manifest, `game.toml` (the comment at the top of `games.rs` lists every key):

- `name`, `description`: the game's name, which also selects it as a theme, and a one-line blurb.
- `default`: true for the one game drawn when nothing is chosen, the built-in `default` game.
  `default_skin`: the skin drawn when the game itself is chosen.
- `[vars]`: the game's style, variables its skins read (`panel = "#1c2036"`,
  `threshold = ["$good", "$warn", "$bad"]`); see [Variables and expressions](#variables-and-expressions).
- `[lines]`: line sets of its own, eleven characters each (see [Lines](#lines)).
- `[assets]`: `package` (`@claude-game-bar/<game>`), `version` and `integrity`, the one version of
  the assets package the bar installs. `0.0.0`, or an integrity that is not a sha512 one, pins
  nothing: the assets then come only from a checkout's `packages/<game>/`. A game without
  `[assets]` (the built-in default game) has no package at all. See [Asset packages](#asset-packages).

A `[legacy]` table is not read.

`crates/gamebar-core/tests/fixtures/games/fixture-game/` is a working example of a game that is a
folder and nothing else; `crates/gamebar-core/tests/games.rs` registers and draws it.

### Skins

A game's skin file holds its components and its named skins. The loader's header comment
(`crates/gamebar-core/src/skin/load.rs`) is the reference; the design behind it, with worked
examples, is `docs/ideation/2026-11-20-skin-component-system.md`.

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
- A user skin is a file of the same format in `skins/<name>/<name>.toml` in the user directory; it
  draws its entry named like the folder, else its first. With `game = "<game>"` it draws with that
  game's style.
- An entry builds at most 20000 nodes, every `switch` case included, and one render draws at most
  2000 of them (`MAX_BUILT`, `MAX_DRAWN` in `load.rs`); an entry past either cap is skipped with a
  warning.

**Every node** has these settings (`SHARED` in `crates/gamebar-core/src/nodes/schema.rs`):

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

**Containers** (`crates/gamebar-core/src/nodes/containers/`):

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

**Leaves** (`crates/gamebar-core/src/nodes/visuals/`): `label` (fixed text), and the visuals
`text`, `number`, `bar`, `meter`, `state`, `sparkline`, `columns`, `scroll`, `chat` and `sprite`
(frames). Each visual's schema lists its own parameters with their meaning, type and default, and
the value types it draws. The metrics a visual can bind are the catalogue in
`crates/gamebar-core/src/metrics/catalogue.rs`. A `text` or `number` of a formatted type
(`percent`, `count`, `money`, `duration`, `time`, `ratio`) takes its natural and minimum width from
the type's bounded formatter (`crates/gamebar-core/src/metrics/format.rs`), so a value never moves
the bar.

**Fitting.** When the bar does not fit the width or the row budget (the rows the status line gives
the bar, or `GAMEBAR_MAX_ROWS` when that is lower), every node first shrinks toward its minimum (in
a list, the children with `grow` first, so a bar narrows before the value beside it takes its short
form); then, at the smallest container that overflows: decoration goes, optional nodes are dropped
(lowest priority first, from the cut end), inner switches take their next case, and only then does
the enclosing switch move on. If even the last case does not fit, it is drawn cut at the edge.

Kinds and parameters the design specifies but the bar does not build (`each`, `marks`, `image`,
`rule`, `trend`, `trend_window`, `currency`, `joined`, the `block` line set) are reported as not
available.

A part of a skin that does not hold (an unknown key, kind, metric or parameter, a missing child, an
expression that does not parse) is skipped with one warning, and the rest is drawn. A skin that
cannot be loaded gives way to the default game's default skin, and the warning names the reason.

### Placements

A skin entry may say which surfaces its parts are drawn on. The core reads and checks the table
(`crates/gamebar-core/src/skin/placements.rs`), and each frame carries the placements of the
session's skin. The mod draws the whole frame under the prompt and uses no other surface yet, and
no bundled skin has a placements table.

```toml
[skin.hud]
root = "hud"

[skin.hud.placements]
under_prompt_mod = "bar"                           # a node id of this skin's tree
above_prompt = { node = "portrait", max_fps = 30 } # or a table with a frame-rate cap
```

The keys are `under_prompt_mod`, `under_prompt_command`, `above_prompt`, `pane` and `underlay`;
the header comment of `placements.rs` describes each surface.

- Each entry names a node of the skin's tree by its id: the root, an element placed under it, or an
  inline node's generated id (`parent.1`). An element placed in several places is taken at its
  first, children before places before switch cases.
- `above_prompt`, `pane` and `underlay` may carry `max_fps`, a whole number from 1 to 60. The two
  surfaces under the prompt take none, and a skin uses at most one of them.
- A skin without the table, or with an empty one, draws its whole tree under the prompt.
- A table that does not hold is not drawn in part: an unknown surface (`unknown-placement`), a node
  the tree lacks (`missing-node`), both surfaces under the prompt (`two-under-prompt`), a `max_fps`
  that is not a whole number from 1 to 60 or sits on a surface under the prompt (`bad-frame-cap`),
  or a placement of any other shape (`invalid-placement`) skips the whole skin with one warning per
  fault, and the session draws the default game's default skin. The file's other skins still load.

### Variables and expressions

Any parameter may be `"$name"`, `"text with ${name}"`, or an expression starting with `=`:

```toml
color = "= case when $context.hp > 80 then $bad when $context.hp > 50 then $warn else $good end"
title = "= case when $act.agents > 0 then 'AGENTS (' || $act.agents || ')' else 'AGENTS' end"
empty_when = "= not has($ratelimit.5h)"
```

The language (`crates/gamebar-core/src/skin/expr.rs`) has numbers, `'text'`, `true`, `false`,
`null`, `+ - * / %`, `||` (joins text), `= <> < <= > >=`, `in (...)`, `and`, `or`, `not`,
`case when ... then ... else ... end`, and the functions `has`, `coalesce`, `min`, `max`, `clamp`,
`round`, `floor`, `len`, `mix(colour, colour, 0-1)` and `format($x[, 'compact'])`. It computes a
value and nothing else, and is parsed by the bar, never run as code. A name nobody defines, or a
value of the wrong kind, keeps the parameter's default with a warning.

The variables (`crates/gamebar-core/src/skin/vars.rs`): the game's `[vars]`, then the skin entry's
`vars`, then a node's `vars` for its subtree. Every metric is a variable under its catalogue id, and
a dot reads a field (`$git.branch.text`). `$now` and `$tick` are the time.

### Lines

A box's `border` and a grid's `lines` name a line set of eleven characters, in this order: top-left
corner, horizontal line, top joint, top-right corner, vertical line, left joint, cross, right
joint, bottom-left corner, bottom joint, bottom-right corner. The bar has `light`, `heavy`,
`double`, `rounded` and `ascii`; a game adds its own in `[lines]`.

### Assets

An asset reference is `<game>:<path>`, a path inside that game's assets package
(`doom:images/mugshot/STFST01.png`). A plain path is the skin's own: inside a user skin's folder,
or for a bundled skin inside its game folder `games/<game>/`. A reference naming an npm package
(`@scope/...`) is refused with a warning; the bar installs only the packages game manifests pin.

A checkout finds a game's assets in its own `packages/<game>/`. Anywhere else the bar installs the
pinned version into the store, `<user dir>/assets/<game>@<version>/node_modules/@claude-game-bar/<game>/`
(`crates/gamebar/src/assets/`). It fetches the tarball from the npm registry over HTTPS (rustls
with bundled roots), checks that the whole file hashes to the pinned sha512 before decompressing
anything, refuses a tarball larger than 50 MiB, and unpacks only plain files and folders below
`package/` into a temporary folder of the store, which it renames into place under the store's
`install.lock`. A failed install leaves a `<game>@<version>.retry` marker that holds the next
attempt back for 10 minutes, and a version no skin drawn within 30 days used is removed. With
`GAMEBAR_INERT=1` the store fetches nothing and writes nothing.

A `sprite` draws every frame of its `frames` folder on one canvas, the size of the folder's largest
frame, so frames of different sizes keep one scale and never jump; it is as wide as that canvas
drawn at its `rows`.

### Skin scripts

This interface is internal and may change between releases. Its reference is the header comment of
`crates/gamebar-core/src/skin/scripts.rs`.

Any node can name a `script`: the bar runs it before the node is drawn, and what it returns changes
how the node looks this render. A `sprite` needs one to pick its frame; DOOM's mugshot
(`packages/doom/scripts/mugshot.js`) and Minecraft's hotbar highlight
(`packages/minecraft/scripts/hotbar-highlight.js`) are working examples.

The bar runs no script VM. A skin names a script's `.js` file, and the bar runs that script's data
form: a TOML file next to it with the same name and `.toml` in place of `.js` (`mugshot.toml` next to
`mugshot.js`; see [Script data forms](#script-data-forms)). Layout scripts in Luau are the next
planned step (issues #174, #175, #177).

`input`:

| Field | What it is |
|---|---|
| `value` | the node's metric value, raw as the catalogue gives it; `null` without a metric or while the session does not report it |
| `standIn` | `null` while `value` is the metric's own; `"zero"` or `"full"` while the node draws a stand-in for an absent metric (its `empty`) |
| `metric` | the metric id, or `null` |
| `params` | the node's parameters for this render, defaults filled in and expressions evaluated |
| `reaction` | the session's game-neutral reaction (`crates/gamebar-core/src/metrics/reaction.rs`): `expr` and `exprAge` (what just happened and how many seconds ago), `flash` (the reaction showing now: `"dead"`, `"god"`, an expression or `null`), `hp` (0 healthy to 4), `god`, `dead` |
| `now` | the time in seconds; `tick` the render tick |
| `width`, `rows` | the columns and rows the fit gave the node |
| `children` | a container's drawn children, in order: `[{ id, metric, value, standIn, width }]`, `id` the element id the skin gives each |
| `state` | what the script returned as `state` the last time it ran for this node in this session (a node placed in several places has a state in each); `{}` the first time, and again after the skin or the script changes |

The result (anything else is ignored):

| Field | What it does |
|---|---|
| `frame` | the frame a `sprite` draws: a file name in its `frames` folder, `.png` added when it has no extension |
| `selected` | the cells a `grid` selects: one index among `children`, or a list of indices or child ids; any number, or none |
| `params` | parameters drawn instead of the skin's this render (characters, colours, icons). A value the node's kind does not accept keeps the skin's. A `color` or `background` on a container reaches its children as the skin's would. A script never changes a node's size: a node drawn wider is cut to its columns |
| `state` | kept for the next run; it is the only thing that survives |

Where a script comes from follows the asset rules above: `<game>:<path>` from that game's assets, a
plain path from the skin's own folder. A path that leads out of that folder, or an absolute one, is
refused with a warning and never run.

Budgets and failures:

- Each call has 20 ms, and all scripts of one render pass share 200 ms (`CALL_BUDGET_MS`,
  `PASS_BUDGET_MS`). When a pass has no time left, the nodes keep their script's last output (up
  to 5 s old, else their defaults) for that render, with no warning and nothing turned off.
- A script that fails, has no data form, or whose data form does not parse draws its node's
  default (a sprite's `default_frame`, else a blank of its width), shows a warning, and is not run
  again until its data form or its skin changes.
- A script that runs past its budget is turned off for a cooldown: 2 s, doubling each time it runs
  late again in a row, up to 10 minutes. A call that returns in time resets the cooldown to 2 s. The
  first time in a row its node keeps the script's last output (up to 5 s old) and no warning shows;
  from the second time in a row it draws its default and a warning says so.

### Conversation libraries

A `chat` node plays conversations about the session; it costs no tokens. The platform's metrics
library (`crates/gamebar-core/src/chat.rs`) always plays. A skin adds libraries in the chat's
`libraries` parameter; each is a script, found like any other, whose data form has
`kind = "conversations"` (below). Same budgets and failure rules; a library that fails is left out
of the chat with a warning. `packages/minecraft/conversations/minecraft.toml` is a working example.

The facts a library reads are every fact the chat can say (model, effort, context, rate limits,
branch, tasks, CPU and more), as strings and numbers, unknown when the session does not report
them; a value the bar formats (the cost, the resets, the clock, the task ratio, the savings) is the
same string the bar shows (`"$1.83"`, `"2h13m"`, `"14:23"`, `"2/5"`). `family` lists the Claude
model family by display name, one model per tier, which the bar learns from the models it sees
(`crates/gamebar-core/src/metrics/models.rs`) and keeps in `models.json` in the user directory. The
header comment of `chat.rs` lists the line forms and the platform library's keys.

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
it in its place; a new key plays after the rest. Every key in `drop` is left out at the end.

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

The data engine is `crates/gamebar-core/src/script/`, and its script host (`script/batch.rs`)
answers the render's script batch with the budgets and failure rules above.
`crates/gamebar-core/tests/script_data.rs` checks every bundled data form against the expected
outputs in `crates/gamebar-core/tests/fixtures/scripts/expected.json`, and
`crates/gamebar-core/tests/corpus_data.rs` replays every corpus case that runs scripts with the data
engine answering its script batch.

The engine refuses a data form over 256 KiB, and a conversation library with more than 500
conversations, 2,000 lines (a conditional line and the line it guards count as two) or 64 `[let]`
values, as it refuses one that does not parse. A library call fails when a `[let]` value or a line
builds a text over 1 KiB, and stops after the expression during which it ran past its 20 ms budget,
which the bar reports as a timeout. The budget is measured on the script host's clock; the engine
reads no clock of its own.

A data form's `kind` names one of three programs. Text in a frame may name an input field in
braces (`{reaction.hp}`; `undefined` and `null` print as words).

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

The hash is a 32-bit mix: multiply by `0x9e3779b1`, `x ^ x >>> 15`, multiply by `0x85ebca77`,
`x ^ x >>> 13` (`hash` in `crates/gamebar-core/src/script/data.rs`).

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

## Asset packages

Each game's assets are their own npm package, `@claude-game-bar/<game>`, published from
`packages/<game>/`. The binary ships no game assets: outside a checkout it fetches the version its
game manifests pin, in the background, the first time a skin needs it.

`.github/workflows/publish-assets.yml` runs on every push to `master` that touches an asset package.
It publishes each package whose version is not on npm yet, with trusted publishing and provenance,
from the GitHub environment `npm-assets`, whose deployment rule allows only `master`. A version
already on npm, the placeholder `0.0.0` and a package npm does not know yet are skipped with a
notice.

To change a game's assets:

1. In one pull request, change the files, bump `version` in `packages/<game>/package.json`, and
   set the same `version` in `games/<game>/game.toml` (`[assets]`). A version is never `0.0.0`,
   which means "not published".
2. Merge it. The workflow publishes the new version.
3. In a second pull request, set `integrity` in `game.toml` to what
   `npm view @claude-game-bar/<game>@<version> dist.integrity` prints. Until then `game.toml` pins
   the new version with the old version's integrity. A checkout is not affected: it uses its own
   `packages/<game>/` folder. A bar outside a checkout would refuse the fetched tarball, whose
   hash is not the pinned one, and draw the game without its assets.

### One-time bootstrap (owner)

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

## What comes next

Layout scripts in Luau (issues #174, #175, #177), then installation and distribution of the binary
and the mod. The 4.0 release process is defined with the distribution work (see
[RELEASING.md](RELEASING.md)).
