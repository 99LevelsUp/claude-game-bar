# game-bar mod

The Claude Code mod that draws the bar under the prompt. Its plugin name is `game-bar`, because
Claude Code reserves plugin names that start with `claude-`; the repository and the binary stay
`claude-game-bar`. It is a thin shim: for each session it starts the bar's own binary as
`claude-game-bar bar`, forwards the session's data to it as JSON lines, and answers Claude Code's
status line with the newest frame that process renders, byte for byte. It renders nothing itself.
The line protocol is described in `docs/architecture.md`, under "The session process".

The mod keeps one child per session:

- it starts the child at the first status line ask on a terminal;
- when the session's id changes (`/clear`, a resume), it ends the old child's input and starts a
  new one, which is sent the new id first; the 1 s tick compares the id, so no one event is relied on;
- a child that sends no line for 5 s (it sends a keepalive every second), or whose keepalives say
  that a render has been running for more than 5 s, is closed and started again, with a backoff from
  1 to 30 s;
- a child whose first line is not `hello`, or that speaks another protocol, draws no frames: one
  notice shows until the mod reloads;
- a child that finds the version the mod wants installed (`restart`) ends, and the mod starts that
  version; when that leads to the same binary again, it is not followed, and a notice says so. When the wanted
  version is damaged or does not start, the one before it goes on and a toast says why.

It forwards the session's events to the child as `event` lines named like Claude Code's hook
events: `SessionStart` when a child starts; `PreToolUse`, then `PostToolUse` or
`PostToolUseFailure`, `TaskCreated` and `TaskCompleted` from `tool.call`; `SubagentStart` from
`agent.spawn`; `SubagentStop`, `Stop` or `StopFailure` from `turn.complete`. The effort comes from
the main loop's `turn.step`; until the first one the child works it out from what the settings say
(`savedEfforts`). The events are made from the mod's own events and never from classic
hooks, which an organization's required plugin can keep from a user's mod. Each event is sent
without waiting, and a hook calls `next` once and returns its answer untouched, so a call never
waits on the bar.

The settings window (`/game-bar settings`) is a pane. What is in it comes from the child in `window`
lines, at the start and whenever it changes, whoever changed it: tabs, notes and rows, each row with a
sample, whether it is on, and the command that switches it. The mod draws the last one and sends a
pressed row's command. A `reply` with `hasWindow` opens the pane; outside fullscreen, or when the pane
finds no room, the reply's text is shown.

The mod registers one command, `/game-bar`. It sends what was typed after it to the child as a
`command` line and shows the child's `reply`; when none comes within 3 s, or no child runs, it says
so. A `result` line, which tells later what came of a download, is shown as a toast. The answers hold
texts of downloaded skins, so they are shown to the person and never sent to the model.

Every time it starts a child, the mod looks for the binary anew. Its `installDir` option names the
install directory; there it takes the folder of its own version, else the current one that
`install.json` names, else the previous one. Before it starts the binary, it compares the binary's
SHA-256 and system with the `release.json` beside it, whose signature was checked when the version
was placed. A binary that differs is not started, and a notice names the reason.

The `developmentBinary` option names a binary that you built yourself (see the README, *Running from
a checkout*). It is started unchecked in place of the installed one, and the bar shows a `d` in its
last cell. Both options are absolute paths in `pluginConfigs`, under the key `game-bar`,
`game-bar@inline` or `game-bar@<marketplace>`, as `options.installDir` and
`options.developmentBinary`. They are read only from your own settings, the command line's and the
managed ones: a project's settings cannot name a program to start.

## Files

- `.claude-plugin/plugin.json`: the manifest, with the two options.
- `hooks/index.ts`: the shim.
- `hooks/install.ts`: which binary is started, and the check before it.
- `types/index.d.ts`: the values the shim keeps in `$.state`.
- `tests/*.test.ts`: run by `claude plugin test mod`, with a fake child (`tests/fake.ts`).

## Checks

```
claude plugin validate mod
claude plugin test mod
```

Type-check with `tsc -p mod` once Claude Code has laid its declarations in `mod/.claude-plugin/types/`
(it does when it loads the mod from a folder, for example with `claude --plugin-dir mod`).

## Version floor

`engines["claude-code"]` is `>=2.1.348`. CI runs the mod's tests on that version and on a recent one.
That it draws in a live session of that version is still to be confirmed.
