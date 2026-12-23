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
- a child that names the binary of the version the mod wants (`restart`) hands over to it; a
  handed-over binary that names yet another is not followed, and a notice says so.

It forwards the session's events to the child as `event` lines named like Claude Code's hook
events: `SessionStart` when a child starts; `PreToolUse`, then `PostToolUse` or
`PostToolUseFailure`, `TaskCreated` and `TaskCompleted` from `tool.call`; `SubagentStart` from
`agent.spawn`; `SubagentStop`, `Stop` or `StopFailure` from `turn.complete`. The effort comes from
the main loop's `turn.step`. The events are made from the mod's own events and never from classic
hooks, which an organization's required plugin can keep from a user's mod. Each event is sent
without waiting, and a hook calls `next` once and returns its answer untouched, so a call never
waits on the bar.

The mod registers one command, `/game-bar`. It sends what was typed after it to the child as a
`command` line and shows the child's `reply`; when none comes within 3 s, or no child runs, it says
so. A `result` line, which tells later what came of a download, is shown as a toast. The answers hold
texts of downloaded skins, so they are shown to the person and never sent to the model.

The mod starts the binary its `bridgePath` option names: an absolute path, read from the current
settings every time it starts a child, in `pluginConfigs` under the key `game-bar`,
`game-bar@inline` or `game-bar@<marketplace>`, as `options.bridgePath`. There is no install command
yet, so set it by hand to a binary built from this repository (see the README, *Running from a
checkout*). The mod's notices still name `claude-game-bar install` as the remedy for a missing or
failing binary.

## Files

- `.claude-plugin/plugin.json`: the manifest, with the `bridgePath` option.
- `hooks/index.ts`: the shim.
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

`engines["claude-code"]` is `>=2.1.348`, the version the mod was validated and tested on. The
lowest version it really runs on is still to be confirmed in a live session.
