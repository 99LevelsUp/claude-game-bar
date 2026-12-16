# claude-game-bar

A status bar for the [Claude Code](https://docs.claude.com/en/docs/claude-code) CLI that reads your session and draws it as a game HUD. It shows usage and rate limits, the model, the project, running agents, tasks and the machine, and it reacts to what just happened: an error, a write, a finished task. Each game is its own look on the same data. You pick one and can switch at any time.

## Games

There are three games: the built-in **default** game, **DOOM** and **Minecraft**. Each game comes as one or more **skins**, and you can compose your own skin from the same parts, mixing games if you like. See [Skins](#skins) to switch between them.

### The default game

Until you choose a game, the bar draws one row with the basics: 🤖 the model and its effort moon, the thinking, speed and output-style icons, 🧠 the context bar and percentage, 🕔 the 5h limit and its reset, 📅 the 7d limit and its reset, 📁 the folder, and a column per CPU core. It ships inside the bar, so it needs no download and works offline from the first run. As the terminal narrows, the CPU columns go first, then the folder, then the 5h group.

### DOOM

<p align="center">
  <img src="assets/images/hud.png" alt="The doom skin: MODEL, USAGE, PROJECT, the DOOM mugshot, ACTIVITY, AGENTS, TASKS and SYSTEM boxes">
</p>

The Doomguy HUD: a mugshot whose face tracks your health, boxes for usage, model, project and system, and live lists of running agents and tasks. The mugshot is the real DOOM (1993) status-face sprite, rasterised into the terminal at runtime. It is not ASCII art of it.

The HUD is a row of boxes with the mugshot exactly in the middle of the terminal. The `doom` skin draws every box on a wide terminal; as it narrows, SAVE goes from the left of the mugshot and SYSTEM, TASKS and AGENTS from the right, each side inside its own half. When even the essential boxes do not fit, it draws the balanced bar (MODEL and USAGE left of the mugshot, PROJECT and ACTIVITY right of it), then the same four boxes, shorter, around a five-row mugshot, then the three-row compact bar with a smaller mugshot, then `doom-line`, one row. In a short terminal it starts lower in the same order: with five rows it is the five-row bar. `doom-minimal` and `doom-compact` start at the balanced and the compact bar, and `doom-line` is always the one row. With every box:

- **mugshot**: the Doomguy face. Its HP (how bloodied it looks) follows your *usage headroom*: `min(5h, 7d) rate-limit room`, with context as a fallback. It glances around when idle, winces on errors, snarls on writes, grins on a clean finish, dies when you're tapped out, and flashes invulnerable just after an advisor consult.
- **MODEL**: model name and reasoning effort (a waxing-moon to sun icon: 🌒 low, 🌓 medium, 🌔 high, 🌕 xhigh, 🌞 max), then one row of icons: thinking (💡 on, 👄 off), fast mode (🏃 on, 🚶 off) and the output style (👷 default, 💁 explanatory, 🙋 learning, 🎨 a style of your own), and the configured `/advisor` model.
- **USAGE**: context window (HP bar), the 5h and 7d rate-limit bars (with reset countdowns), RAM, session cost.
- **SAVE**: tokens saved by context tools such as lean-ctx and LLMLingua, and the share of the original they were, when they report it.
- **PROJECT**: session name, cwd, git branch, a merged work line (changed files, ahead/behind), lines added and removed, PR state. The cwd, branch and PR are **clickable** (OSC 8 hyperlinks): Ctrl/Cmd-click to open the folder, the branch on the host, or the pull request (see [Clickable links](#clickable-links)). Long names are clipped to 24 characters so the box can't blow up.
- **ACTIVITY**: a tool-activity "geiger" sparkline (duty cycle over the last 30 s), running-agent count, task progress, error count.
- **AGENTS**: a live list of running subagents (type or description, and a ticking runtime), always visible. Long lists scroll within the box height, with ↑/↓ markers counting the rows hidden off-screen.
- **TASKS**: the session's todo list. Settled items (✅ done, ❌ removed) are on top, open items (⏩ in progress, 🎯 pending) below. It scrolls like AGENTS, anchored on the boundary between open and settled items.
- **SYSTEM**: a per-core CPU equalizer (one threshold-coloured column per core) with the aggregate CPU % right-aligned beside it, disk, session length, wall clock.

Anything the session can't supply is hidden automatically, so the same skin degrades cleanly. Where the bar runs without its render daemon (see [How it works](#how-it-works)), the mugshot shows its idle face and does not react.

**Credit:** the status-face sprites are from **DOOM** (1993), id Software.

### Minecraft

<p align="center">
  <img src="assets/images/minecraft.png" alt="The minecraft skin: a Minecraft-style chat on the left, hearts and hunger, the XP bar with its level, and a 9-slot hotbar of session stats">
</p>

The in-game survival screen instead of the boxes. The same session data, mapped to Minecraft:

| | DOOM | Minecraft |
|---|---|---|
| 5h rate limit | 🕔 bar | ♥ hearts left ("You died!" when they run out) |
| context window | 🧠 HP bar | 🍖 hunger (🦴 when eaten) |
| 7d rate limit | 📅 bar | the XP bar; the level is its percent |
| everything else | boxes around the Doomguy mugshot | a 9-slot hotbar: context size, cost, changed files, lines added, agents, tasks, errors, CPU, clock |

The selected hotbar slot jumps to what just happened (💥 on an error, 🧱 on a write, 🏆 when a task finishes) and wanders on its own when idle. Hearts flash on errors, turn gold while invulnerable, and "You died!" appears when you're out of usage.

On the left is a chat in Minecraft's format. Its conversations are written ahead and picked by what the session's metrics say, so it costs no tokens. The model you're running is always one of the speakers. Between the banter they talk about everything the status bar knows about your session: its name, the project and branch, changes, PR, effort and modes, context and usage with reset times, cost, agents and what they're doing, tasks, errors, token savings and the machine. Lines whose facts aren't known are skipped, and some only show when they fit, like a warning when context is nearly full. Answers to questions come quickly, other messages after a varied pause.

The questions and answers about the metrics are the platform's own and play in any chat. The Minecraft skin adds its game's library on top: the same talk in a Minecraft server's words, with players joining and leaving. That library is a script, so where the bar runs without its render daemon the chat plays the platform's conversations only.

The colour of your model's name in the chat follows Claude Code's reasoning effort, so `/effort` changes it: low is red, medium orange, high green, xhigh aqua and max a rainbow.

The HUD sits exactly in the middle of the terminal and the chat gets the left half beside it; as the terminal narrows the chat goes first, then the hotbar's slots from the right, every slot always as wide as the others. In five rows the XP bar moves between the hearts and the hunger, so the hotbar still fits (from 52 columns); in a terminal too short for five rows the hotbar goes, and hearts, hunger and the XP bar stay.

To change what's in the hotbar or the chat, make your own skin from `src/games/minecraft/minecraft.toml` (see [Your own skin](#your-own-skin)). A chat can drop, replace or add conversations by key.

**Credit:** the Minecraft skin is a fan-made look. This project isn't affiliated with Mojang.

## Requirements

- **Node.js 18+**. One runtime dependency (`smol-toml`, a TOML parser); everything else is Node built-ins.
- A terminal with **truecolor**. The DOOM mugshot is converted to block glyphs inside the bar at any height, with no external tool. Terminals that draw the Unicode legacy-computing glyphs (sextants, wedges, octants) get a finer face, and the rest get half blocks (see [Glyph test card](#glyph-test-card)). Windows Terminal, WezTerm, kitty, Ghostty and foot all work.
- For the render daemon and its fast client: **Git Bash** on Windows, **bash 5 or newer** on Linux and macOS (every Linux distribution ships one; macOS ships 3.2, so a Mac needs Homebrew's `bash`). Without it the bar still works, with the slower one-shot renderer (see [How it works](#how-it-works)).
- A **colour emoji font**. Windows and macOS ship one. On Linux the installer checks for one and installs Noto Color Emoji for you if it is missing (see [Emoji font on Linux](#emoji-font-on-linux)).
- **npm and the npm registry** the first time a skin needs a game's assets (see [Game assets](#game-assets)).

## Install

```bash
npm i -g claude-game-bar
claude-game-bar install
```

That writes the `statusLine` and the lifecycle hooks into `~/.claude/settings.json` for you, merging into whatever's already there, with a one-level `.bak`, saves the skin you draw and installs the game assets it needs. Restart Claude Code and the HUD is live.

If you used the bar under its old package name, the same two commands move you over. See [Moving from the old package](#moving-from-claude-doom-statusbar).

```bash
claude-game-bar install --skin minecraft # the skin to draw (default: keep the current one, else the default game)
claude-game-bar install --project       # write ./.claude/settings.json instead of ~/.claude
claude-game-bar install --local         # write ./.claude/settings.local.json (overrides settings.json)
claude-game-bar install --refresh 5     # redraw every 5 s as well as on events (default 1; 0 = events only)
claude-game-bar install --no-fonts      # skip the emoji font check (Linux)
claude-game-bar install --keep-old      # keep the old package installed (see the moving section below)
claude-game-bar install --help          # list the install options
```

`npx claude-game-bar <command>` runs any of these without a global install.

The `statusLine` alone gives you the bar and the idle reactions. The hooks add the live reactions, the geiger, and the subagent list. The installer is idempotent and merge-safe: re-running it won't add anything twice, and an existing `statusLine` of your own is backed up to `settings.json.bak`.

A checkout wired with `install --local` over a global install has hooks in both settings files, and Claude Code runs both sets. In a session the checkout draws, the global hooks step aside, so each event is counted once and the checkout's hook code works with the checkout's daemon. The second set still costs one extra `node` start per event.

### Emoji font on Linux

The bar uses emoji (🧠 💾 🪓 🪶 …). A Linux desktop without a colour emoji font, such as Raspberry Pi OS or a minimal Debian or Ubuntu, shows boxes with hex codes in their place. So on Linux, `install` checks the fonts too:

- It asks fontconfig (`fc-list`) whether any installed font covers the emoji the bar draws, up to Emoji 13. If one does, it prints its name and does nothing else.
- If none does, it downloads **Noto Color Emoji** v2.051 (googlefonts/noto-emoji, SIL OFL 1.1, about 10 MB) and checks its SHA-256. It then installs it for your user only, with no `sudo`, into `$XDG_DATA_HOME/fonts` (by default `~/.local/share/fonts`) and runs `fc-cache`. **Restart your terminal** afterwards, because terminals load fonts only when they start.
- Over **SSH** it installs nothing. The terminal draws the glyphs on the machine you sit at, so the font belongs there.
- If the download fails, it tells you to run `sudo apt install fonts-noto-color-emoji` (or your distribution's equivalent).

Windows (Segoe UI Emoji) and macOS (Apple Color Emoji) are skipped. Turn the check off with `--no-fonts` or `GAMEBAR_NO_FONTS=1`. `uninstall` leaves the font in place, since other programs may use it. Delete `~/.local/share/fonts/NotoColorEmoji.ttf` yourself if you want it gone.

### Updating

```bash
npm i -g claude-game-bar@latest           # global install
npx claude-game-bar@latest install        # or run the latest on demand
```

An upgrade in the same place reaches the client and the render daemon without touching `settings.json`. Run `claude-game-bar install` again (with `--project` or `--local` if that is where you installed) when the changelog says a release adds a hook or changes the `statusLine` command.

### Windows: Git Bash and the 1-second tick

The refresh interval is **1 second on every platform, Windows included**. On Windows that costs something. This section explains what, and how it's paid. The answer is not a slower tick.

Claude Code's `statusLine` has no exec form. Its entire schema is `type`, `command`, `padding`, `refreshInterval`, so there is no `args` array and the command is always handed to a shell. On Windows that shell is **Git Bash whenever Git for Windows is installed**, and nothing in your settings redirects it. `CLAUDE_CODE_GIT_BASH_PATH`, `CLAUDE_CODE_USE_POWERSHELL_TOOL` and `defaultShell` were all measured with no effect on it; renders still came from `C:\Program Files\Git\bin\bash.exe`. (`defaultShell` governs only the `!` shell-mode prefix.)

Each render therefore costs **two** MSYS initialisations, because `Git\bin\bash.exe` is a stub that re-execs `Git\usr\bin\bash.exe`. Healthy, each pair takes about 0.15 s and nothing accumulates, so 1 Hz is sustainable. The danger is not the rate but a single **hung** init, which poisons Git Bash's shared MSYS section:

```
bash.exe: *** fatal error - add_item ("\??\C:\Program Files\Git", "/", ...) failed, errno 1
```

From then on the failure sustains itself. A healthy `bash -c` returns in about 0.3 s; a poisoned one hangs about 15 s before dying with `0xC0000005`. At 1 Hz a new wrapper starts long before the last one dies, so the population never reaches zero, the section never gets an instant with no holder, and it cannot heal on its own. Git Bash then looks broken machine-wide, `bash --version` included, on an intact install.

**The reaper is what makes 1 Hz safe.** It kills hung wrappers so the section gets its empty instant and heals. Measured on Win11 26200: a Git Bash spawn went from 15 233 ms and `0xC0000005` to **277 ms and exit 0** the moment the accumulated wrappers were killed.

It only ever targets a `bash.exe` whose command line runs `statusline.js` or the bar's client (`gamebar-client.sh`, or `doombar-client.sh` of an older installation) and which has outlived `GAMEBAR_MSYS_REAP_AGE` (default 10 000 ms, against about 300 ms for a healthy render). Such a shell is already hung and its render is lost either way. Nothing else is ever touched.

It runs from two places, because neither alone covers a whole session:

- **From the hook**, on any Claude Code event, once live `bash.exe` processes reach `GAMEBAR_MSYS_REAP_MIN` (default 4). This covers active work and reports the count into the HUD.
- **From the render**, throttled to once per `GAMEBAR_REAP_TICK` (default 15 000 ms). This covers **idle** sessions: no events arrive when you're not working, and idle is exactly when the 1 Hz timer is the only thing spawning shells. The kick is detached and unref'd, so a render never waits on it (measured: 207 ms with the reaper armed).

Set `GAMEBAR_MSYS_REAP=0` to disable both. The `sys.zombies` metric shows the live `bash.exe` count, so a forming pile is visible before it bites.

If Git Bash is *already* poisoned and you'd rather rebase than wait for the reaper, close Claude Code and every Git Bash window, then run [`tools/fix-msys.cmd`](tools/fix-msys.cmd) (pure `cmd.exe`, since bash is what's broken). It refuses to run while any MSYS process is alive, because `rebaseall` can corrupt `msys-2.0.dll` if one is.

Two things worth knowing beyond this package:

- **Statusline commands are not the only shell-form spawner.** Any hook in your `settings.json` written as a `"command"` string rather than `"command"` plus `"args"` also launches through Git Bash, and a single `Read` can fire three of them. This package's hooks are all exec form; third-party ones frequently aren't. If a flood persists, that's where to look.
- **Removing Git Bash removes the problem entirely.** Per Claude Code's docs, statusline commands run "through Git Bash when Git Bash is installed, or through PowerShell when Git Bash is absent". Making Git Bash absent is the only way to get a 1 Hz tick free of MSYS, at the cost of the Bash tool.

### Clickable links

The cwd, branch and PR are emitted as OSC 8 hyperlinks. They render in any terminal but only click in ones Claude Code detects as hyperlink-capable (iTerm2, kitty, WezTerm, …). `install` sets `FORCE_HYPERLINK=1` in the `env` block of the settings it writes. **Windows Terminal isn't auto-detected**, so you may also need to launch Claude Code with it:

```powershell
$env:FORCE_HYPERLINK = "1"; claude
```

## Skins

A skin is the whole look of the bar: which parts it shows, how they are laid out, their characters, colours and icons, and the game assets they draw with. The bundled skins are `default`, `doom`, `doom-minimal`, `doom-compact`, `doom-line` and `minecraft`. Switch at any time. The status bar changes on its next refresh, with no restart.

### Switching skins

```bash
claude-game-bar skin minecraft    # a skin's name, or a game's name for its default skin
claude-game-bar skin next         # cycle to the next one
claude-game-bar skin              # list them and show the current one (also: skin list)
```

From inside Claude Code, put `!` in front to run it without leaving the chat: `! claude-game-bar skin next`. In a clone of this repo, `npm run skin minecraft` does the same with the local code. `theme` is the older name of the command and still works.

The choice is saved in `~/.claude/claude-game-bar/skin.json`. `GAMEBAR_SKIN` overrides it: set it in a shell, or in the `env` block of a project's settings to give that project its own skin. `install --skin <name>` writes it into the settings it installs into, and `install --project` and `--local` always do. `skin <name>` tells you when such a setting overrides the choice you just made.

The skin names of releases before 3.0.0 still work wherever they are saved, and keep the size they chose: `doom-full` and `doom-standard` draw `doom`, `doom-minimal` and `doom-compact` start at the balanced and the compact DOOM bar and never draw a taller one, and `minecraft-compact` draws `minecraft`. A saved theme still picks its game, and the `GAMEBAR_PRESET` an older `install` wrote still picks the DOOM size (`minimal.toml` draws `doom-minimal`, and so on). A preset file you wrote yourself no longer draws; the bar draws the chosen game's skin instead and says so in a warning. With no choice saved at all, the bar draws the default game.

### Your own skin

Your own skins live in `~/.claude/claude-game-bar/skins/<name>/`, each in its own folder as `<name>.toml`, with any images or scripts of its own beside it. An update replaces the bundled skins and never touches yours. A name a bundled skin already has is taken by the bundled one: `skin list` names such a folder as not drawn, and a session that draws that name says so in a warning. Rename the folder to use it.

The easiest start is a copy of a game's skin file (`src/games/<game>/<game>.toml` in the package). It draws its entry named like its folder, else its first:

```bash
mkdir -p ~/.claude/claude-game-bar/skins/mine
cp "$(npm root -g)/claude-game-bar/src/games/doom/doom.toml" ~/.claude/claude-game-bar/skins/mine/mine.toml
claude-game-bar skin mine
```

A skin file holds a tree of components and named skins that are entry points into it. Containers lay their children out: an `anchor` places them around a centre that stays exactly in the middle, a `list` puts them one after another, a `box` is a list with a title and a background, a `grid` has equal cells with lines between them, `layers` draws them over each other, and a `switch` picks the first of its alternatives that fits. Visuals each draw one metric from the catalogue in `src/metrics/catalogue.js`: `text`, `number`, `bar`, `meter` (hearts and the like), `state` (an icon per value), `sparkline`, `columns`, `scroll`, `chat` and `sprite` (image frames, such as the mugshot); a `label` draws fixed text. [CONTRIBUTING.md](CONTRIBUTING.md#skins) describes the format; the descriptors in `src/kit/nodes/` list every parameter with its meaning and allowed values.

```toml
version = 2
game = "doom"

[skin.mine]
root = "bar"

[element.bar]
kind = "anchor"
left = { kind = "list", align = "end", gap = 1, children = [
  { kind = "label", text = "🧠" },
  { kind = "bar", metric = "context.hp", label = "none", width = 12 },
  { kind = "number", metric = "context.hp", color = "$threshold" },
] }
center = "mugshot"

[element.mugshot]
kind = "sprite"
frames = "doom:images/mugshot"
script = "doom:scripts/mugshot.js"
default_frame = "doom:images/mugshot/STFST01.png"
rows = 6
```

A value is sized by its type, never by the value itself, so the bar does not jump when a number gets a digit: a percentage is four columns (`100%`, or `100` when space is short), a duration five (`4h59m`, or `5h`, rounded), money six (`$12.34`, or `$12`).

Any parameter can be a variable (`"$panel"`, from the game's `[vars]`) or an expression starting with `=`: `color = "= case when $context.hp > 80 then $bad else $good end"`. Every metric is a variable under its catalogue id. Expressions are read by the bar itself, never run as code.

A part with nothing to show (a metric the session does not report, an empty list) takes no room, unless its `empty` keeps it: `"blank"` keeps its place (a box keeps its title), `"zero"` and `"full"` draw it as if the value were 0 % or 100 % (the Minecraft hearts are full in a session without a 5-hour limit).

A sprite draws every frame on one canvas, the size of its folder's largest frame, so a face that turns aside keeps its size and place. A skin may use the assets of any game: `doom:images/mugshot` is the DOOM game's mugshot frames, wherever the bar keeps them. A plain path is a file in your skin's own folder.

Parts can run scripts that change how they look on each render, such as the mugshot's face or Minecraft's highlighted hotbar slot. **Scripts are trusted code**, like any program you install: the bar runs them from your own skin folders and from the game packages it installed, and never downloads code from anywhere else. Put only scripts you trust into your skins. [CONTRIBUTING.md](CONTRIBUTING.md#skin-scripts) describes what a script gets and returns, its time budget, and what happens when it fails.

When something in a skin does not hold (an unknown part, metric or parameter, an expression that does not parse, often after an update), or a script fails, or an asset is missing, the bar skips that part, draws the rest, and shows one dim line under the bar for a minute: `gamebar: <the first problem> (+N more)`. A skin file in the format before 3.0.0 is not drawn at all: the bar draws the default game and the warning says so; rebuild it from a copy of a game's skin file.

### Narrow and short terminals

As the terminal narrows, every part first shrinks toward its minimum width. When that is not enough, boxes give up their padding, borders and title rows, then the parts a skin marks with a `priority` go, the lowest first and each side of a centre on its own; a part with no priority stays. When even that does not fit, a `switch` moves to its next alternative: the DOOM bar goes from the tall bar to the balanced, the five-row, the compact and the one-row bar. Widening the terminal brings the tall bar back. Each refresh re-reads the terminal width (`COLUMNS`), so it follows live resizes. The bar takes the width less 4 columns, the room Claude Code gives the status line (it draws it 2 columns in and cuts a line that reaches its last 2 columns with `…`); `GAMEBAR_INDENT` sets that number if your Claude Code keeps a different margin.

The height counts too. The bar takes at most a third of the terminal's rows (`LINES`, which Claude Code sets), so it leaves room for the conversation and the prompt. Boxes give up their title rows and their optional rows to fit, and an alternative that cannot fit the rows is passed over: in a terminal of 15 to 17 rows the DOOM bar is the five-row bar with a smaller mugshot, in one of 9 to 14 rows the compact bar with a smaller one still, and in one of 8 rows or fewer the one-row bar without the mugshot. Minecraft keeps its whole HUD in five rows, and hearts, hunger and the XP bar below that. Set `GAMEBAR_MAX_ROWS` to a number of rows to choose the limit yourself, for example `GAMEBAR_MAX_ROWS=7` for the tall DOOM bar in any terminal tall enough to show it. The warning line under the bar does not count. The last alternative is drawn even when it is still too tall or too wide (then cut at the terminal's edge).

### Game assets

The game images, scripts and conversation libraries are not part of the `claude-game-bar` package. Each game's assets are an npm package of their own, `@claude-game-bar/<game>`, and the bar installs the version its release pins the first time a skin you use needs it. The install runs in the background with npm's package scripts disabled, into `~/.claude/claude-game-bar/assets/`; until it is done the affected parts draw a plain default (the mugshot a blank) and the warning line names the package. A failed install is retried after 10 minutes. `install` and `skin <name>` install what the chosen skin needs right away.

`claude-game-bar install` also removes asset packages that no skin drawn within the last 30 days, and not your saved skin, needs. A clone of this repository uses its own `packages/<game>/` folders and installs nothing.

### Glyph test card

The DOOM mugshot is drawn with block glyphs, from plain half blocks up to Unicode 16 octants. Not every terminal or font draws the richer ones. To see which ones yours draws, run:

```bash
claude-game-bar test-card
```

It prints each glyph step in turn, then the mugshot drawn at every step. A step whose glyphs show as boxes, question marks or gaps is one this terminal cannot draw. The closing lines name the kind of terminal and the step the bar picked for it, and ask which step looks right:

```
This terminal (vte) gets the "wedge" step.
Which step looks right here? (half, quadrant, sextant, wedge, octant, auto) [wedge] octant
Saved in ~/.claude/claude-game-bar/glyphs.json: vte terminals draw "octant" from the next frame on.
```

Press Enter to keep the step, type a step name to keep that one for every session in a terminal of this kind, or `auto` to go back to the bar's own pick. The answer holds until you answer again; `uninstall` forgets it.

The steps, from plainest to richest: `half`, `quadrant`, `sextant`, `wedge`, `octant`. The bar picks one from the terminal type:

| Terminal | Step |
|---|---|
| tmux or screen (`TMUX` set, or `TERM` starting with `tmux` or `screen`) | `half` |
| Windows Terminal (`WT_SESSION`), kitty, Ghostty | `octant` |
| VS Code, WezTerm, VTE-based terminals (GNOME Terminal, Tilix, …) | `wedge` |
| anything else | `half` |

A step confirmed on the test card replaces the pick for its kind of terminal. Set `GAMEBAR_GLYPHS` to one of the step names to override both for every terminal, for example `GAMEBAR_GLYPHS=sextant` when the font lacks octants. A `sprite`'s `glyphs` parameter caps the step for its own images; the mugshot uses the lower of the two.

## How it works

The bar is a general **platform** plus **games** that are only data. The platform reads your session, turns it into values such as context use, rate limits, cost, agents and tasks, and draws the **skin** you chose: a tree of shared parts (boxes, bars, lists, a chat, sprites) described in a TOML file. A game brings its skin file and an npm package of assets (images, scripts, conversation libraries). Hooks record what happens in the session (tool runs, errors, subagents, tasks), and that drives the reactions: the mugshot's face, the hearts, the highlighted hotbar slot.

The `statusLine` command is a tiny bash client wherever bash 5 (or Git Bash on Windows) exists. It starts no process: it hands the session to the bar's **render daemon**, one per installation, and prints the frame the daemon has ready. The hooks start the daemon and restart it when it dies or is outdated; it stops on its own after `GAMEBAR_DAEMON_IDLE_MS` (default 10 minutes) with no active session. Elsewhere the `statusLine` is the slower one-shot renderer, which draws the same skin without its scripts, so the mugshot keeps its idle face.

[docs/architecture.md](docs/architecture.md) describes the parts and how a tick flows through them.

### Where the files live

On Windows, in the temp directory (`%TEMP%`), which belongs to one user. On Linux and macOS `/tmp` is shared by every user, so the bar keeps all its files (session state, the daemon's files, the face cache) in a private directory: `$XDG_RUNTIME_DIR/gamebar` (usually `/run/user/<uid>/gamebar`), on macOS `$TMPDIR/gamebar`, otherwise `/tmp/gamebar-<uid>`. The hooks create it with mode 0700. If it is not a real directory of this user (another user created it, or it is a link), nothing is read from or written to it and the bar shows `gamebar: offline`. `GAMEBAR_RUNTIME_DIR` overrides the place on every platform. The runtime directory is cleared at logout, so a session resumed after a logout starts its HUD state afresh.

A session's files live there keyed by its id (or next to `GAMEBAR_STATE` when that is set). `SessionEnd` deletes them when the session ends, keeping only its savings total for a later resume. `SessionStart` sweeps what sessions that ended without it left behind: a session that never showed a bar (a headless `claude -p` run) after `GAMEBAR_UNRENDERED_TTL` (default 1 hour), any other after `GAMEBAR_JOURNAL_TTL` (default 7 days, `off` to disable). Shared state and a live session's files are never touched.

Your own settings, skins and the installed game assets are in `~/.claude/claude-game-bar/` (`GAMEBAR_USER_DIR` overrides it).

### OFFLINE: when the bar is not live

The daemon gives every frame a validity window (`GAMEBAR_FRAME_WINDOW`, default 3 s) and renews it about twice a second. The client never shows stale values as if they were live:

- **Greyed bar ending in `OFFLINE`**: the last frame is past its deadline. The layout is the last one rendered with every colour turned grey, so the values are old. A daemon that died or hangs looks like this within seconds. If only one session greys, its render failed and the other sessions are still served. A build that keeps every core busy also greys it: the daemon runs at below-normal priority on purpose, so it yields the CPU to Claude Code and to the build (measured: 20 s without a frame while 12 cores were saturated), and the bar turns live again when the load drops. The hooks do not restart a daemon while the machine is that busy, so the bar spends nothing on recovering in the middle of a build.
- **A grey bar with every value at zero**: a new session's first second, before the daemon has rendered its first frame. It is the skin drawn empty, so the bar takes its shape at once; a moment later the session's own values come in colour.
- **A plain `gamebar: offline` line**: there is no usable frame at all. A new session shows it when no daemon has run yet; the session's `SessionStart` hook then starts one as soon as the client has written the session's first payload. It also shows when the package was removed from under the command.

### Troubleshooting the daemon

- **Heartbeat**: `gamebar_daemon_<install hash>.json` in the runtime directory (`%TEMP%` on Windows, see [Where the files live](#where-the-files-live) elsewhere) holds the daemon's pid, start time, version, window and last renewal (on Linux also `startTicks`, its start time from `/proc`). The `<install hash>` is the one after `GAMEBAR_ROOT_HASH=` in your statusLine command, or its last word on Linux and macOS. Per-session files sit next to it as `gamebar_payload_<hash>_<session>.json` and `gamebar_frame_<hash>_<session>.json`, the blank frame a new session shows first as `gamebar_daemon_<hash>.start`, and on Linux and macOS the daemon's socket as `gamebar_daemon_<hash>.sock`.
- **A plain `gamebar: offline` that never goes away** on Linux or macOS: check that the bash in the statusLine command still exists and is version 5 (`"<bash>" --version`), and that the runtime directory is a directory you own with mode `drwx------` (`ls -ld "$XDG_RUNTIME_DIR/gamebar"` or `/tmp/gamebar-$(id -u)`). If another user created `/tmp/gamebar-<your uid>`, remove it or set `GAMEBAR_RUNTIME_DIR`.
- **Restart**: run any tool in Claude Code. Every hook checks the daemon and starts a missing one, at most once per throttle window. A hung or outdated daemon is replaced after it has stayed suspect for the grace period. To force a fresh start, end the `node … src/daemon.js` process and the next tool call starts a new one. On Linux, where `KillUserProcesses=yes` (not the Debian default), a daemon started from an ssh session ends when that session logs out; the next tool call starts a new one.
- **Knobs** go in the `env` block of `settings.json`. The hooks and the daemon they start inherit them.
  - `GAMEBAR_FRAME_WINDOW` (seconds, default 3): how long a frame stays valid before it greys. It is forwarded per session.
  - `GAMEBAR_COLLECT_MS` (ms, default 1000): minimum interval between CPU samples.
  - `GAMEBAR_DAEMON_IDLE_MS` (ms, default 600000): how long the daemon runs without an active session.
  - `GAMEBAR_DAEMON_THROTTLE_MS` (ms, default 15000): at most one start or restart per window. A heartbeat older than the frame window plus this is suspect.
  - `GAMEBAR_DAEMON_GRACE_MS` (ms, default 20000): how long a suspect daemon gets to recover before it is replaced.
  - `GAMEBAR_BUSY_IDLE_PCT` (percent, default 10): below this much idle CPU the machine counts as busy, and the hooks leave a daemon with an old heartbeat alone, because it is starved rather than hung. They deal with it once the machine has room again.
  - `GAMEBAR_PAYLOAD_WAIT_MS` (ms, default 10000): how long the `SessionStart` hook waits for the session's first payload before it decides this installation's client is not in use there and starts nothing.

  The daemon reads its own settings when it starts, so a change takes effect once it is restarted.

## Moving from claude-doom-statusbar

`claude-game-bar` is the next version of `claude-doom-statusbar`, under a name that belongs to no single game. The bar looks and works the same. The last release of the old package, 0.16.0, shows an extra row under the bar saying the bar has moved and how to switch. The row stays until you move.

To move, run:

```bash
npm i -g claude-game-bar && claude-game-bar install
```

`install` takes over the old installation in the settings file it writes:

- the `statusLine` and the hooks point at the new package, with exactly one set of hooks;
- the `DOOMBAR_*` settings in the `env` block are renamed to `GAMEBAR_*`, and the preset setting the old installer wrote gives way to the skin of the same size, so your `--preset` choice stays;
- your saved theme is kept: `~/.claude/doombar-theme.json` becomes `~/.claude/gamebar-theme.json` (for an install into `~/.claude/settings.json`; elsewhere the old file is still read);
- the global `claude-doom-statusbar` package is removed. `install` stops its render daemon first, then runs `npm uninstall -g claude-doom-statusbar`. If npm cannot remove it, for example because the global prefix needs `sudo`, the install still succeeds and prints the command to run yourself;
- once the old package is removed, so is what it left behind: its learned state (the shared rate limits, the rate-health estimate and the savings totals) moves to the new file names, its other files in the temp or runtime directory are deleted, along with the old runtime directory when that leaves it empty, and `~/.claude/doombar-theme.json` goes. A settings backup from before the takeover stays in `settings.json.bak-claude-doom-statusbar`.

`install` cannot see a repository you wired with `claude-doom-statusbar install --project` or `--local`. Once the old package is removed, run `claude-game-bar install --project` (or `--local`) in each of those repositories again.

The old package is removed only by an install into `~/.claude/settings.json`, the settings its global install was wired into. `install --project` and `install --local` never remove it, because the old package may still be in use elsewhere.

To keep the old package installed, run `claude-game-bar install --keep-old`. The output then prints the command that removes it later. With `--keep-old` the old theme file stays where it is, and the bar still reads it.

The old names keep working for a few more releases, so a setup you have not moved yet keeps its bar:

- `DOOMBAR_*` environment variables, and `MUGSHOT_STATE`, are read when the `GAMEBAR_*` name is not set;
- `~/.claude/doombar-theme.json` is read while `~/.claude/gamebar-theme.json` is missing, and the saved theme picks the game when no skin is saved;
- a preset path the old installer wrote picks the skin of the same size by its file name, wherever it points, and `install --preset full|standard|minimal` still sets the size that way (prefer `--skin doom` and the like);
- `src/doombar-client.sh` still runs the client, so a `statusLine` that names it, such as one a repository checkout wrote before the move, keeps working;
- the stale-file sweep and `uninstall` clean up files with the old names, including the old runtime directory `doombar`.

The release that removes them will say so in the changelog as a breaking change.

**From a clone of the repository:** the repository is now `99LevelsUp/claude-game-bar`. Point your clone at it with `git remote set-url origin https://github.com/99LevelsUp/claude-game-bar.git`, pull, and run `node bin/cli.js install` from the checkout (with `--local` or `--project` if that is how you wired it).

## Uninstall

```bash
claude-game-bar uninstall            # add --project or --local for those settings files
npm uninstall -g claude-game-bar
```

`uninstall` removes the `statusLine`, the hooks, and the `GAMEBAR_SKIN`, `GAMEBAR_PRESET` and `FORCE_HYPERLINK` entries, and keeps everything else in the settings file. For `~/.claude/settings.json` it also forgets the saved skin and theme. Your own skins and the installed game assets stay in `~/.claude/claude-game-bar/`; delete that folder yourself if you want them gone. It stops this installation's render daemon and removes its files. It stops a pid only after the process list confirms it is node running this package's `src/daemon.js`, started when the heartbeat says (on Linux: the start time in `/proc` matches exactly). A heartbeat that names any other process is reported and left alone. On Linux and macOS it looks in every runtime directory of yours, because the shell you run it from may see another `XDG_RUNTIME_DIR` than Claude Code did, and removes the directory once it is empty. It cleans up files left under the old names too. A session still running keeps writing its payload until Claude Code restarts, so the hooks may start the daemon again until then.

The emoji font stays installed (see [Emoji font on Linux](#emoji-font-on-linux)).

## Contributing

Ideas and bugs go to [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues). [CONTRIBUTING.md](CONTRIBUTING.md) covers the pull-request workflow, adding a game, the skin format, skin scripts, conversation libraries and releases; [docs/architecture.md](docs/architecture.md) explains how the bar is built.

## Credits

Each game's credit is in its section above: [DOOM](#doom) and [Minecraft](#minecraft).

- Emoji on Linux by **[Noto Color Emoji](https://github.com/googlefonts/noto-emoji)** (Google, SIL OFL 1.1), downloaded at install time when missing.
- The mugshot's glyph conversion follows the approach of **[chafa](https://hpjansson.org/chafa/)** (Hans Petter Jansson), which drew it in earlier versions.
- Prior art that shaped what this HUD shows: **[claude-hud](https://github.com/jarrodwatts/claude-hud)** and **[ccstatusline](https://github.com/sirmalloc/ccstatusline)**.

## License

[MIT](LICENSE).
