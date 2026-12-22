# Game assets

Each folder here holds the assets of one game. The bar finds them when it runs from a checkout of
this repository; it downloads nothing, and no new versions of the npm packages these folders were
published as (`@claude-game-bar/<game>`) are made.

The rest of a game is in `games/<game>/`: its manifest (`game.toml`) and its bundled skins.

## Structure

```
packages/<game>/
  package.json      the manifest of the npm package that was published from here
  images/           pictures the skins draw, such as the DOOM mugshot frames
  scripts/          skin scripts and their TOML data forms, which the bar runs, such as the
                    mugshot's frame choice or the hotbar highlight
  conversations/    conversation libraries for the chat element
```

A game has only the folders it needs. A skin names an asset by game and path inside the folder,
for example `doom:images/mugshot/STFST01.png`.

| Folder | What it holds |
|---|---|
| `doom/` | the mugshot frames (DOOM status-face sprites) and the script that picks a frame |
| `minecraft/` | the hotbar highlight script and the Minecraft chat's conversation library |
