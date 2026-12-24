# Architecture

How claude-game-bar turns a Claude Code session into a game HUD. This is the map for contributors;
the user-facing behaviour is in the [README](../README.md), the skin format and the workflow are in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## The idea in one paragraph

The bar has one general part, the **platform**, and **games** that are only data. The platform reads
the session, turns it into raw metric values and a game-neutral reaction, and draws a **skin**: a
tree of shared nodes (containers and metric visuals) described in TOML. A game brings a manifest,
one skin file of named skins and its assets (images, script data forms, conversation libraries). One game, the one-row `default` game, ships inside the bar and is drawn when nothing
is chosen. Nothing in the platform names a game; it finds games through the registry.

Each session's bar is one process, `claude-game-bar bar`, held by the Claude Code mod. There is no
shared daemon and no statusLine command.

```mermaid
flowchart LR
  CC[Claude Code] -- status line asks, session, usage, events --> mod[mod<br/>mod/hooks/index.ts]
  mod -- JSON lines on stdin --> bar[bar process<br/>crates/gamebar/src/bar/]
  bar -- frames on stdout --> mod
  mod -- frame text --> CC
  bar --> core[render core<br/>crates/gamebar-core/]
  core --> metrics[metrics and reaction<br/>metrics/]
  core --> skin[skin: load, resolve, fit, draw<br/>skin/, layout/, nodes/]
  core --> scripts[script pass and data engine<br/>skin/scripts.rs, script/]
  games[games: manifests and skins<br/>games/] --> core
  bar --> rates[(shared rate file<br/>runtime directory)]
  packages[game assets<br/>packages/] --> core
```

## Repository layout

```
crates/gamebar-core/  the render core: metrics, reaction, games registry, skin selection, skin
                      loader, variables and expressions, nodes, fit and draw, image raster, chat
                      library, script data engine, replay of recorded cases
crates/gamebar/       the claude-game-bar binary: the bar process (bar/), the live host (host/),
                      the skins and their sources (skins/), the shared rate file's writer
                      (rates_writer.rs), the file lock, the runtime directory, install
                      records (install/, identity.rs)
crates/xtask/         developer tooling: `cargo xtask measure`, `golden`, `sweep` and `skins`
skins/                the skins of this repository: minimal (compiled into the binary) and test
golden/               what those two show at some sizes
skin-lib/             what every Luau skin finds: the standard library (stdlib.luau, compiled into
                      the binary) and the types for editors and the analyzer (types.d.luau)
mod/                  the Claude Code mod, plugin game-bar (see mod/README.md)
games/<game>/         the bundled games, as data:
  game.toml           the manifest
  <game>.toml         the game's skins, as named entries of one file
  default/            the built-in one-row game drawn when nothing is chosen
packages/<game>/      the game's assets: images, scripts and their data forms, conversations
                      (see packages/README.md)
corpus/               recorded render cases the Rust tests replay byte for byte
assets/images/        the pictures the README shows
docs/                 this file, plans, ideation, measurements, the old backlog's ID map
```

## The session process

`claude-game-bar bar` (`crates/gamebar/src/bar/`) is one session's whole bar, the child the Claude
Code mod holds. The mod and the process speak one JSON object per line on the process's stdin and
stdout (`crates/gamebar/src/bar/lines.rs`, whose header comment shows every line): the mod sends
`hello` with the protocol version and how often a render of this session hung, the status line's `site` (columns and rows), the `session`, its
`usage`, the settings it sees (`env`, `effort`, `outputStyle`), `event` lines and a `command` line for
what the user wrote after `/game-bar`; the process sends `hello`, `frame` (the text and the size it
was drawn for), `keepalive`, `notice`, `warning`, `error`, `restart`, `chosen` (another skin is drawn
now), `reply` (the answer to a command) and `result` (what came of it later). A line of a type a side does not know is
ignored; a change an older peer would misread takes a new protocol version. A process whose first
line is not `hello`, or whose `hello` names another protocol version, draws no frames: the mod shows one
notice until it reloads, unless the process hands over to another binary.

The mod (`mod/hooks/index.ts`) holds one such child per session. It starts it at the first status
line ask on a terminal, as `<binary> bar`, and
draws the newest frame as the status line's text. When the session's id changes (`/clear`, a
resume), it ends the old child's input and starts a new child that is sent the new id first; the
id is compared on the mod's 1 s tick, so no single event is relied on. A child that sends no line
for 5 s is closed and started again with a 1 to 30 s backoff; without a line the mod draws the last
frame faint after 5 s and a notice after 30 s. After a `restart` line the version the mod wants
starts; when that leads to the same binary again, it is not followed, and a notice says so until the
mod reloads. When the wanted version cannot take over, the one before it goes on, and the mod no longer
names a version to it.

Which binary it starts, the mod finds out at every start (`mod/hooks/install.ts`). The install
directory holds one owner-only folder per version, `bin/<version>-<hash>/`, with the binary and its
manifest `release.json`: the version, the target, the binary's SHA-256 and the owner's Ed25519
signature over the three (`crates/gamebar/src/install/verify.rs`). The signature is checked before a
version is placed and before a running process hands over to one. The mod cannot check a signature,
so it compares the binary with its manifest right before it starts it. A folder that no process ran
from for 30 days is removed, at most once a day; the current version stays.

- From the mod's data the process composes the payload the render reads
  (`crates/gamebar/src/bar/payload.rs`, whose header lists each field and its source). A field the
  mod has no source for is left out, never set to null or zero.
- A keepalive goes out once a second from a thread of its own, whatever the render is doing. It
  says for how long the render in progress has been running (`stuck_ms`); above 5 s the mod counts
  the process as silent and restarts it.
- One render thread with an 8 MiB stack makes every core call. It draws on each
  change and at each whole second, at most ten times a second, and sends a frame only when its
  bytes or its size differ from the last one sent. Until skins return it
  draws one line of plain text (`crates/gamebar/src/bar/plain.rs`), cut to the status line's
  columns, and nothing in a status line without rows.
- Renders go through an overlay host (`crates/gamebar/src/bar/overlay.rs`): every file the core
  names for the session (checkpoint, journal, advisor cache, CPU sample) lives in memory for the life of the process, so a session leaves none on disk and starts empty
  after a restart. Every other path goes to the live host.
- The account's shared rate file is written by a thread of its own
  (`crates/gamebar/src/rates_writer.rs`), which alone takes the file's lock, so no frame waits for
  it. A render hands over its readings and draws them at once; what cannot be written is tried
  again every second until it lands, with the time each reading changed at. At most 64 updates
  wait, the oldest going first, and a process that ends tries once more.
- The mod forwards the session's events as `event` lines named like Claude Code's hook events,
  made from its own events, not from classic hooks, which an organization's required plugin can
  keep from a user's mod. `tool.call` gives PreToolUse, then PostToolUse or PostToolUseFailure (a
  refused permission is a failed call too: it cannot be told apart), TaskCreated and
  TaskCompleted; `agent.spawn` gives SubagentStart, a subagent's `turn.complete` SubagentStop, the
  main loop's Stop or, on an error, StopFailure; each child gets SessionStart at its start. The
  effort comes from the main loop's `turn.step`, the output style from the settings. Each event
  becomes a line of the session's journal, cut down to what the fold reads
  (`crates/gamebar/src/bar/events.rs`), and the render folds the journal into the session's state:
  the last reaction, tool activity, running subagents, tasks and errors.
- What sessions can measure for each other is measured on a thread of its own
  (`crates/gamebar/src/bar/shared.rs`), and only while something drawn demands it: git per worktree
  (the branch, the commits ahead and behind, the changed files, the lines added and removed), the
  pull request of the branch through the user's `gh`, and on Windows the live Git Bash shells. Each
  measurement has one file in the runtime directory (`crates/gamebar/src/lease.rs`): the session
  that finds it due and gets its lock measures, the others read the file, and a held lock is never
  waited for. Git is measured every 30 s, and sooner after a turn's end or a write tool, but at most
  once per `GAMEBAR_GIT_TTL` (default 4 s); the shells once per `GAMEBAR_MSYS_TTL` (default 4 s).
- A command has one second and 1 MiB of output (`crates/gamebar/src/tool.rs`), and however it ends,
  every process it started ends with it. After one that failed or ran out of time the last value
  stays; it goes after a second failure in a row or three times its frequency. Git is run without
  the file-system monitor a repository's configuration may name.
- `/game-bar skin …` is answered by a thread of its own (`crates/gamebar/src/bar/command.rs`), which
  changes the settings, a skin's variables and its data. What needs the network it hands to the
  thread that downloads and updates skins (`crates/gamebar/src/bar/keeper.rs`), answers at once that
  it is under way, and the result comes later. So a slow source holds up neither the answer, for
  which the mod waits 3 s, nor the frames. Only `skin debug` is answered by the render thread, which
  alone has the skin. The skins that each source had when it was last asked are in
  `skins/.offers.json`, so listing them asks nobody.
- The mod's `hello` names the plugin's version (`crates/gamebar/src/bar/version.rs`). A process of
  another version looks for that version among its install's owner-only version folders and, when
  it is there, answers `restart` with its binary and ends. When it is not, the process draws anyway
  with a warning that it is behind, downloads exactly that version (`install/fetch_bin.rs`) and hands
  over once it is verified and placed; it looks again about once a minute as well. Nothing ever looks
  for a newer version than the mod's.
- The process lowers its own priority once its `hello` is out, so the bar yields to the work the
  machine is for. It never reads Claude Code's `settings.json`.
- The runtime directory is made before the first render that uses it, owner-only. One that is not
  a private directory of this user is hidden from every render, with a warning: the bar then draws
  without the shared rate limits and writes nothing there.
- When stdin closes or stdout breaks, the render in progress finishes, so no write is left half
  done, and the process exits; a render still running 0.8 seconds later is left to the process's
  end.

## One render

The render core (`crates/gamebar-core/`) does no I/O of its own: every read and write goes through
a `Host`. The bar process gives it the live host behind the overlay; the tests give it a recorded
case (`crates/gamebar-core/src/replay.rs`), so a recorded render replays exactly. One render
(`render_session` in `crates/gamebar-core/src/render.rs`):

1. picks the session's skin (`select.rs`): the session's `GAMEBAR_SKIN`, the choice saved in
   `skin.json` in the user directory, or the default game's default skin;
2. builds the metric values (`metrics/`) from the payload, the session's journal and the live reads
   of the machine, with the rate limits pooled across the sessions of one Claude account
   (`metrics/ratelimits.rs`, the account from `metrics/account.rs`), and the game-neutral
   **reaction** (`metrics/reaction.rs`): what just happened, how long ago, how hurt the player is;
3. loads the skin's entry (`skin/load.rs`), skipping and reporting any part that does not hold, and
   resolves it for this render (`skin/resolve.rs`): every expression evaluated against the game's
   variables and the metric values, colours inherited, and what has nothing to show marked;
4. fits it (`layout/fit.rs`) to the width and the row budget: every node shrinks toward its
   minimum; then, at the smallest container that overflows, decoration goes, optional nodes drop by
   priority, inner switches move on, and only then the enclosing switch takes its next case (the
   tall DOOM bar, then the balanced, compact and line bars);
5. runs the scripts (`skin/scripts.rs`) of the nodes that stay, all of the session's in one batch;
6. draws (`layout/draw.rs`) each node by its kind at the size the fit gave it, and adds the warning
   line under the bar when something needs the user's attention. A skin that cannot be loaded
   gives way to the default game's default skin, with a warning.

## Skins and nodes

A game's skin file is a tree of nodes, each a table with a `kind`, and named skins that are entry
points into it (`[skin.doom]`, `[skin.doom-line]`). The design, with its reasons and worked
examples, is `docs/ideation/2026-11-20-skin-component-system.md`; the format is in CONTRIBUTING.md,
*Skins*.

- **Containers** lay children out: `anchor` (nine places around a centre that stays exactly in the
  middle), `list`, `box` (a list with a title, fill and border), `grid` (equal cells, lines drawn
  from the arms that are there, any number of selected cells), `layers` and `switch` (alternatives
  by condition and by room).
- **Leaves**: `label`, and the visuals `text`, `number`, `bar`, `meter`, `state`, `sparkline`,
  `columns`, `scroll`, `chat` and `sprite`, each binding a metric from the catalogue
  (`metrics/catalogue.rs`).

Every node answers one size contract: its minimum, natural and largest width and its rows. A visual
takes its width from its value's type, through the bounded formatters (`metrics/format.rs`), never
from the current value, so a value never moves the bar. Each kind declares its parameters
(meaning, type, default, allowed values) in a schema (`nodes/schema.rs` and the kind's own module
under `nodes/`). A new kind, such as a minimap, is platform work there, and every game can use it.
Any parameter may be an expression over the game's variables and the metric values
(`skin/expr.rs`), parsed by the bar and never run as code.

Bundled skins live in `games/<game>/<game>.toml`; a user's own skins in
`~/.claude/claude-game-bar/skins/<name>/<name>.toml`. A skin may use the assets of any game.

## Scripts

Any node can name a script that changes how it looks each render (the mugshot's frame, the
hotbar's selected slot); a `chat` can name conversation libraries. A node's script state is kept by
its placement path, so an element shared by two switch cases has a state in each. The bar runs no
script VM: each script has a TOML data form next to it, which the data engine
(`crates/gamebar-core/src/script/`) runs. Each call has 20 ms and a render pass 200 ms; a script
that fails is off until its data form or its skin changes, and one that runs late is off for a
growing cooldown. A script never changes a node's size. The interface is in CONTRIBUTING.md,
*Skin scripts*. Layout scripts in Luau are the next planned step (issues #174, #175, #177).

## Game assets

A skin names an asset as `<game>:<path>`, a file in `packages/<game>/` of the checkout the bar runs
from. Without a checkout there are no assets, and each node that needs one draws its default. The
bar downloads nothing.

`crates/gamebar/src/skins/` finds the user's skins and installs those that a source offers. A source
is a GitHub repository with a release tagged `skins`: an index `skins.json` and a package for each
version of each skin (`source.rs`). An install downloads the package over HTTPS, checks the whole
file against its SHA-256 before anything is unpacked, measures it, takes only plain files and
folders, and renames the result into the skins folder under the store's lock (`store.rs`). A version
must be the same package at every later download as at the first. A failed download is held back for
10 minutes, and a package over 200 MiB or 10 000 files needs its user's word.

## Glyphs

Images are converted to block glyphs inside the bar (`crates/gamebar-core/src/raster/`): a PNG
decoder, a shape-matching renderer and a per-image cache.

The bar counts on the glyph sets `half`, `eighths`, `box`, `braille` and `emoji`
(`crates/gamebar-core/src/glyph_sets.rs`). `GAMEBAR_GLYPHS` replaces that list with the sets the
terminal really draws, for example `half,eighths,box,braille,emoji,octant`; the others are
`quadrant`, `sextant`, `octant` and `wedge`. A surface function finds them in `glyphs`, and an
element that would need a missing set is drawn with a plainer one.

## Text width

`crates/gamebar-core/src/text.rs` counts the columns of a text by its own table. Joined emoji
(`text/joined.rs`) count as one glyph of two columns when Unicode's list has them up to Emoji 15.0;
`cells::printable` takes the joiners out of all others, and out of every one when the session sets
`GAMEBAR_JOINED_EMOJI=0`. A text is therefore measured after `printable`, never before. The list
itself is a test fixture, and the tests hold the rules to it exactly.

## Files

- **Runtime directory:** `GAMEBAR_RUNTIME_DIR` when set; on Windows the temp directory; on Linux
  `$XDG_RUNTIME_DIR/gamebar`, else `/tmp/gamebar-<uid>`. It holds what sessions share, such as the
  account's rate file, `claude-game-bar-ratelimits-<key>.json`, and its lock. A session's own
  files are not on disk.
- **User directory:** `~/.claude/claude-game-bar/` (`GAMEBAR_USER_DIR` moves it): the saved skin
  choice (`skin.json`), the user's own skins (`skins/`), the learned
  model family (`models.json`) and the install records (`installs/`).

## Where the design came from

- `docs/plans/`: the plans of the larger changes, newest last; each starts with its status.
- `docs/ideation/`: the explorations behind them; `2026-06-06-doom-statusbar-ideation.md` is the
  original idea of the bar, `2026-11-20-skin-component-system.md` the design of the skin engine.
- Open proposals and bugs: [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
  `docs/BACKLOG.md` maps the IDs of the old backlog (D-18, G-5, …) to issues.
