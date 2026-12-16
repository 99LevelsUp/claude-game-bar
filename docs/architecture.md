# Architecture

How claude-game-bar turns a Claude Code session into a game HUD. This is the map for contributors;
the user-facing behaviour is in the [README](../README.md), the skin format, the script interface
and the release steps are in [CONTRIBUTING.md](../CONTRIBUTING.md).

## The idea in one paragraph

The bar has one general part, the **platform**, and **games** that are only data. The platform reads
the session, turns it into raw metric values and a game-neutral reaction, and draws a **skin**: a
tree of shared nodes (containers and metric visuals) described in TOML. A game brings a manifest,
one skin file of named skins and an npm package of assets (images, scripts, conversation
libraries). One game, the one-row `default` game, ships inside the bar and is drawn when nothing
is chosen. Nothing in the platform names a game; it finds games
through the registry, and `test/games/general-part.test.mjs` fails when a game's name appears in
`src/` outside `src/games/` or in `bin/`.

```mermaid
flowchart LR
  CC[Claude Code] -- session JSON every 1 s --> client[bash client<br/>src/gamebar-client.sh]
  CC -- lifecycle events --> hook[hooks<br/>src/hook.js]
  client -- payload --> daemon[render daemon<br/>src/daemon.js]
  daemon -- frame --> client
  hook -- journal, git snapshot --> state[(runtime directory)]
  state --> daemon
  hook -- start / restart --> daemon
  daemon --> render[render<br/>src/render.js]
  render --> metrics[metrics and reaction<br/>src/metrics/]
  render --> skin[skin: load, resolve, fit, draw<br/>src/kit/layout/]
  skin --> nodes[containers and visuals<br/>src/kit/nodes/]
  skin --> scripts[script pass and worker<br/>src/kit/skin/scripts.js, src/platform/scripts/]
  skin --> assets[asset store<br/>src/platform/assets.js]
  games[games: manifests and skins<br/>src/games/] --> skin
  packages[asset packages<br/>@claude-game-bar/&lt;game&gt;] --> assets
```

## Repository layout

```
bin/cli.js            the claude-game-bar command: install, uninstall, skin, test-card
src/                  the platform, and the game data that ships with it
  statusline.js       the one-shot statusLine command (no daemon, no scripts)
  gamebar-client.sh   the bash client the statusLine runs where bash 5 or Git Bash exists
  daemon.js           the render daemon, one per installation
  hook.js             the hook entry: event journal, git snapshot, daemon supervision, sweeps
  render-core.js      the render the one-shot command and the daemon share
  render.js           renderSession: the render with the skin's scripts, for the daemon
  skin-select.js      which skin a session draws
  skin-assets.js      the assets a skin needs, for install and `skin <name>`
  theme.js            the older theme choice, kept for setups from before skins
  package-root.js     the package root every path and the install hash come from
  platform/           runtime directory, env settings, journal, frame file, daemon supervision,
                      sweep, reaper, git and MSYS snapshots, the asset store, the script worker
  metrics/            the metric catalogue, raw metric values, the bounded formatters (format.js),
                      the game-neutral reaction
  kit/                drawing: layout/ (skin loader, variables, expressions, resolve, fit, draw),
                      nodes/ (containers and visuals), skin/ (script pass, warning line), the chat
                      library, the ANSI escapes, the glyph raster
  install/            settings, the statusLine command, daemons, the old package, the emoji font
  games/              the registry (index.js) and one data folder per game:
    <game>/game.toml  the manifest
    <game>/<game>.toml  the game's skins, as named entries of one file
    default/          the built-in one-row game drawn when nothing is chosen
packages/<game>/      the npm package @claude-game-bar/<game>: images, scripts, conversations
                      (not part of the main package; see packages/README.md)
test/                 one runner (scripts/run-tests.mjs) for every *.test.mjs; e2e on its own
scripts/              development tools: the test runner, face comparison, cost measurements
tools/                user-facing helpers shipped with the package (fix-msys.cmd)
docs/                 this file, plans, ideation, the old backlog's ID map
```

## One tick

Claude Code runs the `statusLine` command about once a second and pipes the session JSON into it.

1. **The client** (`src/gamebar-client.sh`) uses bash builtins only and starts no process. It
   writes the session's payload for the daemon and prints the frame the daemon last rendered for
   this session, greyed with `OFFLINE` when the frame is past its deadline. A session the daemon
   has not drawn yet gets the daemon's **blank frame** instead: the skin drawn empty and grey.
2. **The daemon** (`src/daemon.js`) renders every active session of its installation, renews each
   frame's deadline about twice a second, keeps the blank frame (`gamebar_daemon_<hash>.start`)
   drawn for the session it saw last (every metric at its type's empty value, no scripts, a silent
   chat: `blank` in `src/render-core.js`), runs at below-normal priority and exits after
   `GAMEBAR_DAEMON_IDLE_MS` with no active session, or when its own source files change; in that
   case, while a session still uses the bar, it starts its successor from the new source itself.
3. **The render** (`src/render-core.js`, with scripts through `src/render.js`):
   1. picks the session's skin (`src/skin-select.js`): the session's `GAMEBAR_SKIN`, the saved
      choice, the older theme, or the default game's default skin;
   2. builds the metric values (`src/metrics/`) from the payload, the hook's journal and git
      snapshot, and system metrics from Node built-ins, with the rate limits pooled across the
      sessions of one Claude account (`src/metrics/ratelimits.js`, the account from
      `src/platform/account.js`); and the game-neutral **reaction**
      (`src/metrics/reaction.js`): what just happened, how long ago, how hurt the player is;
   3. loads the skin's entry (`src/kit/layout/load.js`), skipping and reporting any part that does
      not hold, and resolves it for this render (`src/kit/layout/resolve.js`): every expression
      evaluated against the game's variables and the metric values, colours inherited, and what has
      nothing to show marked;
   4. fits it (`src/kit/layout/fit.js`) to the terminal's width and to a third of its rows: every
      node shrinks toward its minimum; then, at the smallest container that overflows, decoration
      goes, optional nodes drop by priority, inner switches move on, and only then the enclosing
      switch takes its next case (the tall DOOM bar, then the balanced, compact and line bars);
   5. runs the scripts (`src/kit/skin/scripts.js`) of the nodes that stay, all of a session's in
      one batch;
   6. draws (`src/kit/layout/draw.js`) each node by its kind at the size the fit gave it, and adds
      the warning line under the bar when something needs the user's attention.

Where no suitable bash exists (macOS with its own bash 3.2, Windows without Git Bash) the
`statusLine` is the **one-shot** renderer `node src/statusline.js`: the same render without the
daemon and without scripts, so a sprite shows its default frame and a chat plays only the
platform's conversations.

### The client per platform

- **Windows with Git Bash**: the installer writes
  `GAMEBAR_ROOT_HASH=<install hash>; f="<package>/src/gamebar-client.sh"; if [ -r "$f" ]; then . "$f"; else echo 'gamebar: offline'; fi`,
  which sources the client into the bash Claude Code already starts for each tick. The daemon is a
  single instance through the named pipe `\\.\pipe\gamebar-<install hash>`.
- **Linux and macOS with bash 5**: Claude Code runs the statusLine through `/bin/sh` (dash on
  Debian), so the installer writes
  `b='<bash>'; f='<package>/src/gamebar-client.sh'; if [ -r "$f" ] && [ -x "$b" ]; then unset BASH_ENV; exec "$b" --norc --noprofile "$f" <install hash>; else echo 'gamebar: offline'; fi`.
  A tick costs about as much as starting bash: 3 ms on a GitHub Actions Linux runner, against 40 ms
  there for the one-shot renderer (about 250 ms on a Raspberry Pi 5). The daemon is a single
  instance through the socket file `gamebar_daemon_<install hash>.sock` in the runtime directory; a
  socket left by a daemon that was killed is taken over by the next one.
- The one-shot command keeps working where the client is used, so sessions opened before an upgrade
  keep their bar until Claude Code restarts them. Upgrading the package in place updates the client
  without touching `settings.json`.

The runtime directory, the daemon's heartbeat and the per-session files are described in the
README under [Where the files live](../README.md#where-the-files-live) and
[Troubleshooting the daemon](../README.md#troubleshooting-the-daemon).

## Hooks

`src/hook.js` is an append-only event recorder, wired to Claude Code's lifecycle hooks (all in exec
form). It appends each event to the session's journal, and the render folds the journal into the
session state (`src/platform/journal.js`): the last expression with its decay, tool-run intervals
for the activity geiger, the running subagents, the tasks, the error count. Neither side waits for
the other. The hook also:

- takes the git snapshot, so the render path never starts a child process;
- supervises the daemon: starts a missing one, replaces one that stayed hung or outdated past the
  grace period, at most once per throttle window, and leaves a daemon alone while the machine is
  too busy to tell starved from hung (`src/platform/supervise.js`);
- deletes a session's files at `SessionEnd`, and at `SessionStart` sweeps what sessions that ended
  without it left behind (`src/platform/sweep.js`);
- on Windows, reaps hung Git Bash statusLine wrappers (`src/platform/reap.js`; see the README's
  Windows section for why).

When two installations are wired (a global install and a checkout with `install --local`), the
hooks of the installation that does not draw the session step aside, so each event is counted once.
The git snapshot, the bash count and the daemon supervision run only for a session whose client
has written its payload: a headless run (`claude -p`) fires the hooks like any session but never
draws a bar, so it only gets its journal lines.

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
  (`src/metrics/catalogue.js`).

Every node answers one size contract: its minimum, natural and largest width and its rows. A visual
takes its width from its value's type, through the bounded formatters (`src/metrics/format.js`),
never from the current value, so a value never moves the bar. Each kind is a descriptor in
`src/kit/nodes/` that lists its parameters (meaning, type, default, allowed values) and how it
measures and draws. A new kind, such as a minimap, is platform work there, and every game can use
it. The fit, the loader and the containers name no kind: what only some kinds do (a box's
decoration levels, the end a list is cut from, an anchor's centre, a switch's cases, a sprite drawn
under glyph layers) they ask of the descriptor through optional hooks, listed in
`src/kit/nodes/define.js`, so a new kind needs no change to the engine. Any parameter may be an expression over the game's variables and the metric values
(`src/kit/layout/expr.js`), parsed by the bar and never run as JavaScript.

Bundled skins live in `src/games/<game>/<game>.toml`; a user's own skins in
`~/.claude/claude-game-bar/skins/<name>/<name>.toml`. A skin may use the assets of any game. Skin
names of releases before 3.0.0 select the entries the games' `[legacy] skins` map them to,
keeping the size they chose (`doom-minimal` starts at the balanced bar).

## Scripts

Any node can name a script that changes how it looks each render (the mugshot's frame, the
hotbar's selected slots); a `chat` can name conversation libraries. A node's script state is kept
by its placement path, so an element shared by two switch cases has a state in each. Scripts run only in the daemon,
in one worker thread (`src/platform/scripts/`) with a 64 MB heap: each call has 20 ms, a render pass
has 200 ms for all sessions, a script that throws is off until its file changes and one that runs
late is off for a growing cooldown. A script never changes a node's size. Scripts are trusted
code from the user's skin folders and the installed game packages; the context keeps timers,
`require` and `eval` out of reach but is not a security boundary. The interface is in
CONTRIBUTING.md, *Skin scripts*.

## Game assets

A skin names an asset as `<game>:<path>`. The asset store (`src/platform/assets.js`) resolves it:

1. in a checkout of the repository, from `packages/<game>/`;
2. otherwise from `~/.claude/claude-game-bar/assets/<game>@<version>/`, the one version of
   `@claude-game-bar/<game>` that the game's manifest pins by version and integrity.

A missing pinned package is installed in the background (`npm install --ignore-scripts` with
constant arguments, under a lock, checked against the pinned integrity before it is used); until
then the node draws its default and the warning line names the package. `install` removes
packages no skin used for 30 days. The packages are published from `master` by
`.github/workflows/publish-assets.yml`.

## Glyphs

Images are converted to block glyphs inside the bar (`src/kit/raster/`): a PNG decoder, a
shape-matching renderer and a cache (in memory, and on disk for the one-shot command). The glyph
step (half, quadrant, sextant, wedge, octant) comes from the terminal's identity
(`src/kit/raster/glyph-level.js`), capped per image by the sprite's `glyphs` parameter.
`claude-game-bar test-card` shows which steps a terminal really draws, and the step the user
confirms there is kept in the user directory for that class of terminal and wins over the guess.

## The 4.0 daemon's protocol

Nothing below ships yet: it is the Rust daemon of 4.0 (`crates/gamebar/src/daemon/`), which takes
the place of `src/daemon.js` at the cutover. It listens on an owner-only endpoint of its install
(a named pipe on Windows, a Unix socket in the private runtime directory elsewhere,
`crates/gamebar/src/ipc/`). Every message, either way, is one JSON object behind a 4-byte
little-endian length, and names the protocol version, `{"v": 1, ...}`. The request's `kind` says
what is asked (`crates/gamebar/src/daemon/protocol.rs` has every field):

- `render`: one frame of a session from its statusLine payload and forwarded settings, answered
  with `{"v": 1, "frame": "<lines>"}` or `{"v": 1, "error": "<why>"}`. The client has 2 seconds
  for the whole exchange.
- `status`: the daemon's pid, version, session count and whether its reaper runs.
- `stream`: a connection held open for one session, with the size of the surface it draws on
  (`"columns"`, `"rows"`). The client sends `update` messages (a new payload, settings, size) and
  the daemon sends `frame` messages, each tagged with the columns and rows it was drawn for and with
  the placements of the session's skin, or `error` messages. The daemon draws on each update and at
  each whole second, at that whole second, at most ten times a second, and sends a frame only when
  its bytes or its size differ from the last one sent. A stream has no deadline as a whole; each
  message must arrive within 2 seconds of its length, and the daemon reads updates on a thread of
  their own while it writes a frame. A session with an open stream is never evicted; its time to
  live starts when the stream closes. At most 32 streams are open, so one-shot requests keep room
  under the 64-connection cap, and a daemon that retires closes every stream.

### The mod bridge

`claude-game-bar mod-bridge` (`crates/gamebar/src/bridge/`) is the child process a Claude Code
mod's shim holds to draw the bar under the prompt. The shim and the bridge speak one JSON object
per line on the bridge's stdin and stdout, each with a `type`. The first line each way is `hello`
with the protocol version, now 1; a type a side does not know is ignored, and a change an older
peer would misread takes a new version. `crates/gamebar/src/bridge/lines.rs` has every field.

The shim sends:

```json
{"type": "hello", "protocol": 1, "version": "0.1.0"}
{"type": "site", "columns": 116, "maxRows": 5}
{"type": "session", "id": "<id>", "cwd": "/w/p", "transcriptPath": "/t.jsonl", "model": "Opus 5.5",
 "repo": {"root": "/w/p", "remote": "git@example.com:owner/p.git", "internal": false, "name": null}}
{"type": "usage", "usage": {"startedAt": 1793494568000,
 "context": {"tokens": 614000, "window": 1000000, "percent": 61},
 "rateLimits": [{"kind": "five_hour", "percentUsed": 47, "resetsAt": "2026-11-01T04:39:40Z"}],
 "cost": {"usd": 3.27}}}
{"type": "env", "env": {"GAMEBAR_SKIN": "doom", "GAMEBAR_THEME": null}}
{"type": "effort", "level": "high"}
{"type": "outputStyle", "name": "default"}
```

- `site` is the StatusLine site's width and the rows an answer may take.
- `session` carries `$.session.id()`, `cwd()`, `model()`, `info().transcriptPath` and `repo()`.
  Each field is optional, and one that is present replaces the one held.
- `usage` is `$.session.usage()` as the mod gets it.
- `env` holds the forwarded settings the mod sees; null unsets one. They go over the bridge's own.
- `effort` and `outputStyle` come from the tool events' input and from `prompt.compose`.

The bridge sends:

```json
{"type": "hello", "protocol": 1, "version": "4.0.0"}
{"type": "frame", "text": "<lines>", "columns": 116, "rows": 5,
 "placements": [{"surface": "under_prompt_mod", "node": "hud", "path": "hud", "maxFps": null}],
 "source": "daemon"}
{"type": "keepalive"}
{"type": "notice", "text": "..."}
{"type": "warning", "text": "..."}
{"type": "error", "text": "..."}
```

- A frame carries the size it was drawn for and the placements of the session's skin. Its
  `source` is `daemon`, or `local` for the bridge's own render.
- A keepalive goes out every second.
- A `notice` says the bar cannot be drawn. A shim of another protocol version gets one, and no
  frame after it.
- A `warning` is something the user should know, sent once per text.
- An `error` is a render that failed or a line that could not be read.

From these lines the bridge composes the statusLine payload Claude Code hands a statusLine command
(`bridge/payload.rs` maps each field), so the render reads the same input either way. A field with
no source under the mod is left out, never zeroed: the lines added and removed, the session name,
the pull request, and the thinking and fast-mode flags. The bridge opens the daemon's `stream` with
that payload, the forwarded settings, the cwd and the site's size, relays every frame, and sends an
update when any of them changes. The session's duration changes the payload at most once a
second.

When no daemon listens, the bridge starts one and draws the session itself until a daemon serves
it. That render is read-only: no state file, journal, shared reading or asset record is written,
and the skin's scripts are off. When the stream closes, the bridge connects again, for example
after a daemon retires because its install moved to another version. A bridge whose version folder
is no longer current starts the current version's daemon. Starts share the install's claim file,
one per 15 seconds.

The daemon is started through a short-lived intermediate (`claude-game-bar mod-bridge-start`).
The intermediate starts the daemon detached and exits at once, so the daemon is outside the
process tree Claude Code kills when it ends the bridge.

- On Windows the daemon breaks away from the bridge's job where the job allows it. The
  intermediate also leaves the daemon a handle to itself, which the daemon holds for life. The
  intermediate's process id therefore cannot be reused while the daemon runs, and the daemon's
  parent id never comes to name a process in the bridge's tree.
- On Unix the daemon starts in a session of its own and is reparented when the intermediate exits.

While it draws, the bridge keeps the session's marker fresh, the
`gamebar_payload_<install id>_<session key>.json` file 3.x's hooks read to tell which install draws
a session. It writes the marker when it first draws the session, when the session changes in more
than its duration (at most once a second), and at least once a minute. It writes no other file.
It exits as soon as its stdin closes, and it starts nothing but its own binary.

## Where the design came from

- `docs/plans/`: the plans of the larger changes, newest last; each starts with its status.
  `2026-11-16-1247-feat-game-as-skin-plan.md` made games data;
  `2026-11-20-1940-feat-skin-component-system-plan.md` is the skin engine of 3.0.0.
- `docs/ideation/`: the explorations behind them; `2026-06-06-doom-statusbar-ideation.md` is the
  original idea of the bar, `2026-11-20-skin-component-system.md` the design of the skin engine.
- `docs/4.0-drop-ledger.md`: what 3.x does that the Rust rewrite, 4.0, does not carry, and why.
- Open proposals and bugs: [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues).
  `docs/BACKLOG.md` maps the IDs of the old backlog (D-18, G-5, …) to issues.
