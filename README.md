# claude-game-bar

A bar for the [Claude Code](https://docs.claude.com/en/docs/claude-code) CLI that reads your session and draws it under the prompt as a game HUD. It shows usage and rate limits, the model, the project, running agents, tasks and the machine, and it reacts to what just happened: an error, a write, a finished task. Each game is its own look on the same data.

## Status

Version 4.0 is in development and has no release yet. There is no install command; the bar runs from a checkout of this repository (see [Running from a checkout](#running-from-a-checkout)).

claude-game-bar 3.x, the Node.js and bash status line, is discontinued. Its last release, 3.1.1, remains on npm.

## Games

There are three games: the built-in **default** game, **DOOM** and **Minecraft**. Each game comes as one or more **skins**.

| Game | Skins |
|---|---|
| default | `default` |
| DOOM | `doom`, `doom-minimal`, `doom-compact`, `doom-line` |
| Minecraft | `minecraft` |

### The default game

Until you choose a game, the bar draws one row with the basics: the model and its effort, the context, the 5h and 7d limits with their resets, the folder and a column per CPU core. It ships inside the bar and needs no assets.

### DOOM

<p align="center">
  <img src="assets/images/hud.png" alt="The doom skin: MODEL, USAGE, PROJECT, the DOOM mugshot, ACTIVITY, AGENTS, TASKS and SYSTEM boxes">
</p>

The Doomguy HUD: a mugshot whose face tracks your health, boxes for usage, model, project and system, and live lists of running agents and tasks. The mugshot's health follows your usage headroom (the 5h and 7d rate-limit room, with context as a fallback), and its face reacts to errors, writes and finished work. The face in the picture is the DOOM (1993) status-face sprite; the development version ships without its images and draws the skin without the face.

`doom` holds the tall, balanced, compact and one-row bars in one tree and draws the largest that fits; `doom-minimal` and `doom-compact` start at the balanced and the compact bar, and `doom-line` is always one row.

**Credit:** the status-face sprites are from **DOOM** (1993), id Software.

### Minecraft

<p align="center">
  <img src="assets/images/minecraft.png" alt="The minecraft skin: a Minecraft-style chat on the left, hearts and hunger, the XP bar with its level, and a 9-slot hotbar of session stats">
</p>

The in-game survival screen. The same session data, mapped to Minecraft:

| | DOOM | Minecraft |
|---|---|---|
| 5h rate limit | bar | hearts |
| context window | bar | hunger |
| 7d rate limit | bar | the XP bar; the level is its percent |
| everything else | boxes around the Doomguy mugshot | a 9-slot hotbar of session stats |

The selected hotbar slot jumps to what just happened and wanders on its own when idle. On the left is a chat in Minecraft's format, whose conversations are written ahead and picked by what the session's metrics say, so it costs no tokens.

**Credit:** the Minecraft skin is a fan-made look. This project isn't affiliated with Mojang.

## Requirements

- Claude Code with mod support, version 2.1.348 or newer (the mod's `engines["claude-code"]`).
- Windows x64, or Linux x64 or arm64.
- A terminal with truecolor and a colour emoji font.
- To build: the Rust toolchain that `rust-toolchain.toml` pins (rustup installs it).

## Running from a checkout

1. Build the binary:

   ```bash
   cargo build --release --bin claude-game-bar
   ```

   It lands in `target/release/claude-game-bar` (`claude-game-bar.exe` on Windows). The binary finds the games in the checkout's `games/` folder from there.

2. Load the mod from the checkout:

   ```bash
   claude --plugin-dir mod
   ```

3. Point the mod at the binary: set the plugin's `bridgePath` option to the binary's absolute path. The mod reads it from the settings' `pluginConfigs`, under the key `game-bar`, `game-bar@inline` or `game-bar@<marketplace>`, as `options.bridgePath`:

   ```json
   {
     "pluginConfigs": {
       "game-bar": { "options": { "bridgePath": "<absolute path to claude-game-bar>" } }
     }
   }
   ```

   The mod reads the path again every time it starts the bar, so a new build takes effect at the next start. [mod/README.md](mod/README.md) describes the mod.

## Choosing a skin

The bar draws, in this order:

1. the skin `GAMEBAR_SKIN` names, in the environment Claude Code runs with;
2. the skin saved in `~/.claude/claude-game-bar/skin.json`, as `{ "skin": "<name>" }`;
3. the default game.

Your own skins live in `~/.claude/claude-game-bar/skins/<name>/<name>.toml`, with any images of their own beside them; a copy of a game's skin file in `games/<game>/` is the easiest start. A name a bundled skin already has is taken by the bundled one. `GAMEBAR_USER_DIR` moves `~/.claude/claude-game-bar/`. [CONTRIBUTING.md](CONTRIBUTING.md#skins) describes the skin format.

When something in a skin does not hold, or an asset is missing, the bar skips that part, draws the rest and shows a warning.

## Emoji that shift the row

Some emoji are several joined into one picture: a family (👨‍👩‍👧), a profession (👩‍🚀), the rainbow flag (🏳️‍🌈). The bar draws them joined and counts two columns for each. A terminal or font that does not join them shows the single emoji side by side, and everything after them in that row moves to the right.

To see what your terminal does, print these two lines in it, outside Claude Code:

```
👨‍👩‍👧|
12|
```

The first line should show one picture, and the two bars should stand under each other. Terminals and fonts may know the family and not every other one, so try any emoji that shifts your row the same way. When the bars do not line up, tell the bar to draw such emoji apart, in the `env` of `~/.claude/settings.json`, and start Claude Code again:

```json
{ "env": { "GAMEBAR_JOINED_EMOJI": "0" } }
```

The family is then drawn as 👨👩👧 and takes the six columns the bar counts for it. A newer terminal or emoji font may join them, and the setting can go again. Joined emoji newer than Emoji 15.0 are always drawn apart, because few terminals know them.

## How it works

The Claude Code mod starts one `claude-game-bar bar` process per session and talks to it in JSON lines over the process's stdin and stdout: the mod sends the status line's size, the session, its usage, the settings it sees and the session's events; the process draws the session and sends back frames, which the mod draws under the prompt. There is no shared daemon and no statusLine command. [docs/architecture.md](docs/architecture.md) describes the parts.

## Contributing

Ideas and bugs go to [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues). [CONTRIBUTING.md](CONTRIBUTING.md) covers the pull-request workflow, the checks, adding a game and the skin format; [docs/architecture.md](docs/architecture.md) explains how the bar is built.

## Credits

Each game's credit is in its section above: [DOOM](#doom) and [Minecraft](#minecraft).

- The mugshot's glyph conversion follows the approach of **[chafa](https://hpjansson.org/chafa/)** (Hans Petter Jansson).
- Prior art that shaped what this HUD shows: **[claude-hud](https://github.com/jarrodwatts/claude-hud)** and **[ccstatusline](https://github.com/sirmalloc/ccstatusline)**.

## License

[MIT](LICENSE).
