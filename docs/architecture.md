# Architecture

How claude-game-bar turns a Claude Code session into a game HUD. This is the map for contributors;
the user-facing behaviour is in the [README](../README.md), how to write a skin in
[skins.md](skins.md), the workflow in [CONTRIBUTING.md](../CONTRIBUTING.md).

## The idea in one paragraph

The bar has one general part, the **platform**, and **skins**. The platform reads the session, turns it
into typed metric values and a reaction to what just happened, and draws a skin: a Luau script in a
sandbox that builds a tree of elements for the room it is given. The platform keeps the tree's values
fresh, lays it out and draws it, mostly without running the script again. One plain skin, `minimal`, is
compiled into the binary; the others are folders that a source offers or the user writes. Nothing in the
platform names a particular skin.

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
  core --> lua[scripts, elements, layout<br/>lua/, layout/]
  core --> cells[cells and colours<br/>cells/]
  skins[skins<br/>user directory] --> bar
  bar --> rates[(shared files<br/>runtime directory)]
  sources[skin sources<br/>GitHub releases] -- packages --> skins
```

## Repository layout

```
crates/gamebar-core/  the render core: metrics and reaction (metrics/), scripts, their elements and
                      their schedule (lua/), the division of a grid (layout/), cells and colours
                      (cells/), skin manifests, images scaled to cells and their glyphs
                      (raster/), replay of recorded cases
crates/gamebar/       the claude-game-bar binary: the bar process (bar/), install and uninstall
                      (cli/), the live host (host/), the skins and their sources (skins/), the
                      settings, the files of the skins' variables, the shared rate file's writer
                      (rates_writer.rs), the file lock, the runtime directory, versions and their
                      signatures (install/, identity.rs)
crates/xtask/         developer tooling: `cargo xtask measure`, `golden`, `sweep`, `skins` and
                      `release`; the skins that only `measure` draws (measure/)
skins/                the skins of this repository: minimal (compiled into the binary) and test
golden/               what those two show at some sizes
skin-lib/             what every Luau skin finds: the standard library (stdlib.luau, compiled into
                      the binary) and the types for editors and the analyzer (types.d.luau)
mod/                  the Claude Code mod, plugin game-bar (see mod/README.md)
installers/           the templates of the install scripts
corpus/               recorded sessions that the tests of the metrics replay
assets/images/        pictures of the DOOM and Minecraft bars of 3.x
docs/                 this file, plans, ideation, measurements, the old backlog's ID map
```

## The session process

`claude-game-bar bar` (`crates/gamebar/src/bar/`) is one session's whole bar, the child the Claude
Code mod holds. The mod and the process speak one JSON object per line on the process's stdin and
stdout (`crates/gamebar/src/bar/lines.rs`, whose header comment shows every line): the mod sends
`hello` with the protocol version and how often a render of this session hung, the status line's `site` (columns and rows), the `session`, its
`usage`, the settings it sees (`env`, `effort`, `savedEfforts`, `outputStyle`), `event` lines and a `command` line for
what the user wrote after `/game-bar`; the process sends `hello`, `frame` (the text and the size it
was drawn for), `keepalive`, `notice`, `warning`, `error`, `restart`, `chosen` (another skin is drawn
now), `reply` (the answer to a command), `result` (what came of it later) and `window` (what the settings
window shows). A line of a type a side does not know is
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
mod reloads. When the wanted version fails to take over twice, the one before it goes on, a toast says
why, and the mod no longer names a version to it.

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
  bytes or its size differ from the last one sent. In a status line without rows it draws
  nothing.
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
  effort comes from the main loop's `turn.step` and before the first one from the settings
  (`crates/gamebar/src/bar/effort.rs`), the output style from the settings. Each event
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
- What the settings window shows is made by `crates/gamebar/src/bar/window.rs`; the mod only draws it:
  lines with a switch, lines of which one is chosen, with a preview and what else can be done, lines
  with a field, and lines to read. A new tab is another entry there and
  another command. The tab `Settings` is made of the manifest of the skin that the session draws and of the
  file with its variables; a skin draws nothing in the window itself.
- The tab `Skins` (`crates/gamebar/src/bar/skins_tab.rs`) is made of what is on the disk, and read
  again only when the settings or the files of the skins folder change. When the window is opened,
  a thread of its own asks each source for its index and for the previews of its newest versions that
  are not there: again after an hour, or after ten minutes when a preview could not be had. These are
  in `skins/.previews.json`. No package is downloaded for the list.
- `/game-bar …` is answered by a thread of its own (`crates/gamebar/src/bar/command.rs`), which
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

The render core (`crates/gamebar-core/`) does no I/O of its own: every read and write goes through a
`Host`. The bar process gives it the live host behind the overlay; the tests of the metrics give it a
recorded case (`crates/gamebar-core/src/replay.rs`).

There are two kinds of frame (`crates/gamebar/src/bar/show.rs`). A **refresh**, at each whole second and
on each change:

1. looks, once a second, which skin the session shows: the one that `GAMEBAR_SKIN` names, the one in
   `settings.toml`, or `minimal`; one that is missing or changed is taken up here;
2. collects the metrics that the skin uses (`metrics/registry.rs`) from the payload, the session's
   journal, the machine and the shared files. What nobody uses is not measured. The account's rate limits
   are pooled across its sessions (`metrics/ratelimits.rs`), and the reaction (`metrics/reaction.rs`) says
   what just happened;
3. hands them to the skin's schedule (`lua/scheduler.rs`): new values go straight into the elements that
   show them, coroutines that are due go on, and a surface function runs only when something it depends on
   came, went or changed its structure;
4. compares the tree with what it was (`lua/tree.rs`), lays it out again when a size changed
   (`lua/layout.rs`) and draws it into cells when anything did (`lua/paint.rs`, `cells/`);
5. lets the skin's variables meet their file (`crates/gamebar/src/vars_sync.rs`).

A frame **in between**, when a coroutine, a scrolling text or a graph is due, does only steps 3 to 5 and
reads nothing. The bar draws at most ten times a second.

## Scripts

A skin is one Luau state (`lua/mod.rs`). It has a chosen part of Luau's library, the bar's own
(`skin-lib/stdlib.luau`), and the tables `metrics`, `vars` and `surfaces`; nothing in it reaches the
network, a process or a file outside the skin's folder. Every call has a time limit (`lua/budget.rs`), all
calls of a frame share one, and the state has a memory cap. A limit counts the processor's time; on
the clock a frame and loading have ten times as much (`lua/clock.rs`). The core gets both clocks from outside: the bar's are
in `thread_clock.rs`. In `cargo xtask golden` and in the tests that are not about time they count a
script's steps instead, so that the result does not depend on the computer.

- **Elements are plain tables** (`lua/element.rs`). A script changes one by writing into it, which tells
  nobody, so the bar compares the live tree once after scripts ran. The comparison reads raw tables and
  runs none of the skin's code.
- **Layout** (`lua/layout.rs`, `layout/`) settles widths, then heights. What is short of room shrinks to
  its least size, then elements with a priority are dropped, the lowest first, then the rest is cut.
- **Failure is contained** (`lua/stage.rs`): a surface that fails shows its error in a row, and the others
  draw on. When nothing of the skin can be drawn, `minimal` stands in, and when that fails too, the bar
  writes the error itself. The mod ends a process whose render does not return; the second time in a
  session, the skin is not started again.
- **Images** (`lua/images.rs`, `lua/picture.rs`) are scaled off the frame. Each time a surface is
  painted, it says which tiles it lacks, and that list replaces the one before. One tile at a time is
  made by the process's image thread (`crates/gamebar/src/skin_images.rs`), and until it is there the
  element draws the last one it had. Only the first bytes of a file, for its size, are read in the frame.
- **Variables** (`lua/vars.rs`, `crates/gamebar/src/vars_store.rs`): `vars` is read once a second and
  compared with its file as the session last saw it. What both changed is the file's. The file is one table
  literal, read by a parser of its own and never run.
- `/game-bar skin debug` tells where the elements are, how long everything took and what is wrong
  (`lua/report.rs`).

## Skins on disk

`crates/gamebar/src/skins/` finds the user's skins and installs those that a source offers. A source
is a GitHub repository with a release tagged `skins`: an index `skins.json` and a package for each
version of each skin (`source.rs`). An install downloads the package over HTTPS, checks the whole
file against its SHA-256 before anything is unpacked, measures it, takes only plain files and
folders, and renames the result into the skins folder under the store's lock (`store.rs`). A version
must be the same package at every later download as at the first. A failed download is held back for
10 minutes, and a package over 200 MiB or 10 000 files needs its user's word.

## Glyphs

An image is scaled to a tile of 8 x 8 parts for each cell (`crates/gamebar-core/src/raster/tile.rs`).
What a cell shows is mixed part by part (`cells/`), and only when the lines are written the glyph and
the two colours that come closest are picked (`raster/pick.rs`).

The bar counts on every glyph set (`crates/gamebar-core/src/glyph_sets.rs`) until the user switches
off those that the terminal draws wrong. Pictures are made of `half`, `eighths`, `quadrant`,
`sextant`, `octant` and `wedge`; the later ones are there for skins to ask for, listed in
`docs/skins.md`. In pictures they would bring next to nothing: measured over the mugshots of the
tests, lines, sixteenths, triangles and circles together take less than 1 % off the error, while the
six sets take 11 % (16 rows) to 28 % (3 rows) off that of `half` and `eighths`.

The choice is made in `/game-bar settings`. The sets that are switched off are kept in
`[glyphs_off]` of `settings.toml` by the terminal's name (`glyph_sets::terminal`), so a set that a
later version adds is on. `GAMEBAR_GLYPHS` goes before it in one session. The first session that
draws a skin in a terminal without a choice says once where to switch sets off; an empty file
`.told-glyphs-<terminal>` remembers that. A surface function finds the sets in `glyphs`, and an
element that would need a missing one is drawn with a plainer one.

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
- **User directory:** `~/.claude/claude-game-bar/` (`GAMEBAR_USER_DIR` moves it): the settings
  (`settings.toml`), the skins (`skins/`, with the store's own files, whose names start with a dot), what
  skins keep (`skin-data/<skin>/vars.luau`), the learned model family (`models.json`) and the installed
  versions (`installs/`).
- Nothing that is said in a session, no input or output of a tool and no content of a file is written
  into any of them; `crates/gamebar/tests/no_secrets.rs` checks it. What a skin puts into its variables
  is up to its author.

`claude-game-bar install` places the binary, has Claude Code install the plugin and adds the bar's
repository as a source of skins (`crates/gamebar/src/cli/`). `claude-game-bar uninstall` takes the plugin
out, has every bar end and removes what the bar made for itself.

## Where the design came from

- `docs/plans/`: the plans of the larger changes, newest last; each starts with its status.
- `docs/ideation/`: the explorations behind them; `2026-06-06-doom-statusbar-ideation.md` is the
  original idea of the bar. Those about games and TOML skins describe versions before 4.0.
- Open proposals and bugs: [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
  `docs/BACKLOG.md` maps the IDs of the old backlog (D-18, G-5, …) to issues.
