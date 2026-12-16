# game-bar mod

The Claude Code mod that draws the bar under the prompt. Its plugin name is `game-bar`, because
Claude Code reserves plugin names that start with `claude-`; the repository, the binary and the npm
package stay `claude-game-bar`. It is a thin shim: it starts the bar's own
binary as `claude-game-bar mod-bridge`, forwards the session's data to it as JSON lines, and answers
Claude Code's status line with the newest frame the binary renders, byte for byte. It renders
nothing itself. The line protocol is described in `docs/architecture.md`, under "The mod bridge".

`claude-game-bar install` wires it: it installs the plugin from this repository's marketplace and
writes the binary's path into the plugin's `bridgePath` option (`pluginConfigs` in the settings
file it owns, under the key `game-bar`, `game-bar@inline` or `game-bar@<marketplace>`). The mod reads that path from the current settings every time it starts a bridge.

## Files

- `.claude-plugin/plugin.json`: the manifest, with the `bridgePath` option.
- `hooks/index.ts`: the shim.
- `types/index.d.ts`: the values the shim keeps in `$.state`.
- `tests/*.test.ts`: run by `claude plugin test mod`, with a fake bridge child (`tests/fake.ts`).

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
