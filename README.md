# claude-game-bar

A bar for the [Claude Code](https://docs.claude.com/en/docs/claude-code) CLI that reads your session and draws it under the prompt. It shows usage and rate limits, the model, the project, git, running agents, tasks and the machine, and it reacts to what just happened: an error, a write, a finished task. What it looks like is up to its **skin**, a small [Luau](https://luau.org) script that you can take from others or write yourself.

## Status

Version 4.0 is in beta: 4.0.0-beta.5 is out to be tried, and 4.0.0 follows when it holds up. The install commands below install the beta.

The bar comes with one plain skin, `minimal`. The DOOM and Minecraft skins are packages of this repository, which is a source of skins from the start: `/game-bar skin use doom` or `/game-bar skin use minecraft` downloads one and draws it.

claude-game-bar 3.x, the Node.js and bash status line, is discontinued. Its last release, 3.1.1, remains on npm.

## Requirements

- Claude Code with mod support, version 2.1.348 or newer (the mod's `engines["claude-code"]`).
- Windows x64, or Linux x64 or arm64.
- A terminal with truecolor and a colour emoji font.

## Installing

If you use 3.x, remove it first with its own command, `claude-game-bar uninstall`, and then with `npm uninstall -g claude-game-bar`. Otherwise its hooks and status line stay in Claude Code's settings. Where you installed it into a project, run `claude-game-bar uninstall --project` or `--local` in that project as well, before `npm uninstall`.

On Windows, in PowerShell:

```powershell
irm https://github.com/99LevelsUp/claude-game-bar/releases/download/v4.0.0-beta.5/install.ps1 | iex
```

On Linux:

```bash
curl -fsSL https://github.com/99LevelsUp/claude-game-bar/releases/download/v4.0.0-beta.5/install.sh | sh
```

The script downloads the binary for your system, compares it with its SHA-256 and has it install itself for your user: into `~/.claude/claude-game-bar/`, with the plugin `game-bar` in Claude Code and this repository as a source of skins. When it cannot run `claude` itself, it prints the commands for you to run. The bar shows in the next session you start.

Claude Code warns that a hook of the plugin "may approve or rewrite every tool call". It says so of every plugin that sees tool calls. The bar sees them to show what the session does, and passes each on as it is: it approves, changes and blocks none.

A newer version comes with the plugin's update: the bar downloads the binary of exactly that version, checks the owner's signature and goes on with it in the same session. It never looks for a version that the plugin does not ask for.

To remove the bar, run the binary with `uninstall`; the installer printed the command with its path, which on Windows is one for PowerShell. Your own skins, what skins keep and the settings stay.

## Skins

The bar draws the first skin there is of these:

1. the one that `GAMEBAR_SKIN` names, in the environment Claude Code runs with;
2. the one chosen with `/game-bar skin use`;
3. `minimal`, which is a part of the binary.

In the chat of a session:

| Command | What it does |
|---|---|
| `/game-bar skin list` | the skins you have and those your sources offer |
| `/game-bar skin use <skin>` | draws that skin in every session that names none itself, and downloads it if needed; `<owner>/<repository>/<skin>` when two sources offer the name |
| `/game-bar skin next` | the next one of the skins you have |
| `/game-bar skin add <owner>/<repository>`, `remove …` | adds a GitHub repository as a source of skins, or removes it |
| `/game-bar skin update [<skin>]`, `update auto on\|off` | updates now, or says whether skins update by themselves once a day |
| `/game-bar skin pin <skin> [<version>]`, `unpin <skin>` | keeps a skin at a version, or lets it update again |
| `/game-bar skin params [<skin>]`, `set <skin> <variable> <value>` | shows what can be set in a skin, and sets it |
| `/game-bar skin delete <skin>` | deletes a downloaded skin from the disk; what you set in it stays |
| `/game-bar skin forget <skin>` | deletes what a skin keeps, your settings of it included |
| `/game-bar skin dev <skin>` | copies a downloaded skin to one of your own |
| `/game-bar skin debug` | what the skin drew where, how long it took and what is wrong |

**A skin is a program by its author.** It runs in a sandbox without the network, processes or files other than its own, but it sees everything the bar shows, and what it draws is under your prompt. Add only sources you trust.

To write a skin, see [docs/skins.md](docs/skins.md).

## Settings and finer pictures

`/game-bar settings` opens the settings window. Its tab **Skins** lists the skins you have and those that can be downloaded, with a small preview where there is one: press one to draw it in every session. A skin is downloaded only when you choose it. The skins of this repository are in the list even when it is no source of yours; downloading one adds it. `[x]` deletes a downloaded skin that is neither chosen nor drawn by this session; what you set in it stays.

The tab **Settings** is there when something can be set in the skin that is drawn: press a line to switch it on or off, or write into a field and press Enter. It holds for every session that draws the skin.

The tab **Glyphs** is the same for every skin. It shows a sample of each set of glyphs that a skin may draw. All of them are on; switch off those that look wrong in your terminal, such as empty boxes or question marks. `quadrant`, `sextant`, `octant` and `wedge` make pictures such as the face of the `doom` skin much sharper; the others, such as lines, circles, arrows and symbols, are for skins that ask for them. A choice counts for every session in that terminal, within a second or two.

The same by command. In fullscreen the window opens and shows the result; elsewhere the answer is text:

| Command | What it does |
|---|---|
| `/game-bar settings` | shows the skins; outside fullscreen as text |
| `/game-bar settings glyphs` | shows the sets; outside fullscreen as text |
| `/game-bar settings glyphs on\|off <set>...` | switches sets on or off, for example `off octant wedge` |
| `/game-bar settings glyphs reset` | forgets what you chose for this terminal |
| `/game-bar settings skin` | shows what can be set in the skin that is drawn; outside fullscreen as text |
| `/game-bar settings skin <variable> <value>` | sets it, for example `graphs true` in the skin `test` |

Over SSH the bar mostly knows a terminal only by its `TERM`, and within tmux only that it is tmux. A choice there counts for all such terminals alike.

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

## Settings from the environment

| Variable | Meaning |
|---|---|
| `GAMEBAR_SKIN` | the skin of this session |
| `GAMEBAR_MAX_ROWS` | the most rows the bar takes; the status line gives it at most 5 |
| `GAMEBAR_GLYPHS` | the glyph sets of this session, instead of those chosen in `/game-bar settings`: some of `half,eighths,shade,box,braille,quadrant,sextant,octant,wedge,triangle,diagonal,line,slant,circle,separated,sixteenth,large,powerline,shape,shape_extended,arrow,arrow_long,arrow_heavy,number,enclosed,symbol,dingbat,technical,emoji` |
| `GAMEBAR_JOINED_EMOJI` | `0` draws joined emoji apart, see above |

## Running from a checkout

1. Install Rust with rustup; `rust-toolchain.toml` pins the version. Then build the binary:

   ```bash
   cargo build --release --bin claude-game-bar
   ```

   It lands in `target/release/claude-game-bar` (`claude-game-bar.exe` on Windows).

2. Load the mod from the checkout:

   ```bash
   claude --plugin-dir mod
   ```

3. Point the mod at the binary: set the plugin's `developmentBinary` option to the binary's absolute path, in your own `settings.json`, under `pluginConfigs`:

   ```json
   {
     "pluginConfigs": {
       "game-bar": { "options": { "developmentBinary": "<absolute path to claude-game-bar>" } }
     }
   }
   ```

   A `d` in the bar's last cell says that a development build draws. The mod reads the path again every time it starts the bar, so a new build takes effect at the next start. Leave the option empty for a bar that the installer placed. [mod/README.md](mod/README.md) describes the mod.

## How it works

The Claude Code mod starts one `claude-game-bar bar` process per session and talks to it in JSON lines over the process's stdin and stdout: the mod sends the status line's size, the session, its usage, the settings it sees and the session's events; the process draws the session and sends back frames, which the mod draws under the prompt. There is no shared daemon and no statusLine command. [docs/architecture.md](docs/architecture.md) describes the parts.

No prompt, no answer of Claude's, no input or output of a tool and no content of a file is written to disk by the bar, but for the titles of tasks and the few words that say what an agent was started for. A skin sees what the metrics tell and may keep some of it in its variables.

## Contributing

Ideas and bugs go to [GitHub Issues](https://github.com/99LevelsUp/claude-game-bar/issues). [CONTRIBUTING.md](CONTRIBUTING.md) covers the pull-request workflow and the checks; [docs/architecture.md](docs/architecture.md) explains how the bar is built.

## Credits

- Prior art that shaped what the bar shows: **[claude-hud](https://github.com/jarrodwatts/claude-hud)** and **[ccstatusline](https://github.com/sirmalloc/ccstatusline)**.

## License

[MIT](LICENSE).
