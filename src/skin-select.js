// Which skin a session draws, read on every render. In order:
//   1. the session's own GAMEBAR_SKIN (forwarded per session by the client, like GAMEBAR_THEME);
//   2. the saved choice, skin.json in the user directory (`claude-game-bar skin <name>`);
//   3. the theme (GAMEBAR_THEME, then the saved theme file) picks the game, and that game's default
//      skin is drawn;
//   4. the default game's default skin (src/games/index.js).
// A preset setting (GAMEBAR_PRESET) keeps choosing the size:
// when the session has no GAMEBAR_SKIN, the preset's file name picks the skin of that size of the
// chosen game, whether the game came from the saved choice or the theme, if the game reads presets
// (its manifest says which sizes it has). A file name such a game does not know is a preset the
// user wrote: those no longer draw, so the chosen skin is drawn with a warning naming the file.
//
// The user directory is ~/.claude/claude-game-bar/ (GAMEBAR_USER_DIR overrides it):
//   skin.json            the saved choice, { "skin": "<name>" }
//   skins/<name>/        a skin of the user's own: <name>.toml and its own assets
// A user skin never takes the name of a bundled skin; the bundled one is found first, `skin list`
// names the folder it hides, and a session drawing that name gets a warning.
//
// A skin: { name, file, game, size, user }. `file` is null for a skin a bundled game names whose file
// it does not ship yet; `game` is the registry entry, null for a user skin; `size` the preset name
// whose skin it is, or null. selectSkin adds `source` ("session", "saved", "preset" when a preset
// changed the saved skin's size, "legacy" for steps 3 and 4) and the `warnings` of the selection, in
// the form the warning line takes (src/kit/skin/warnings.js).

import { existsSync, readFileSync, readdirSync, writeFileSync, mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { GAMES, findGame, defaultGame, bundledSkins, bundledSkin, legacySkin } from "./games/index.js";
import { chosenTheme } from "./theme.js";
import { envGet } from "./platform/env.js";
import { userDir } from "./platform/runtime.js";
import { makeWarning } from "./kit/skin/warnings.js";
import { observe, stateFile } from "./platform/record.js";

export { userDir };
export const savedSkinFile = (env = process.env) => path.join(userDir(env), "skin.json");
const userSkinsDir = (env) => path.join(userDir(env), "skins");

// A skin name is one plain word of a file name, never a path.
const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/;
const validName = (name) => typeof name === "string" && NAME.test(name);

export function savedSkin(env = process.env) {
  stateFile(savedSkinFile(env));
  try {
    const s = JSON.parse(readFileSync(savedSkinFile(env), "utf8")).skin;
    return validName(s) ? s : null;
  } catch { return null; }
}

export function saveSkin(name, env = process.env) {
  const file = savedSkinFile(env);
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify({ skin: name }) + "\n");
}

export function clearSkin(env = process.env) {
  rmSync(savedSkinFile(env), { force: true });
}

const sizeOf = (game, name) => Object.keys(game.presetSkins).find((k) => game.presetSkins[k] === name) ?? null;
const bundled = (s) => ({ name: s.name, file: s.file, entry: s.entry ?? null, game: s.game, size: sizeOf(s.game, s.name), user: false });

// The user's skins, and those a bundled skin's name hides (never drawn, the bundled one is found first).
function ownSkins(env) {
  let names;
  try {
    names = readdirSync(userSkinsDir(env), { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name).sort();
  } catch { return { drawn: [], hidden: [] }; }
  const taken = new Set(bundledSkins().map((s) => s.name));
  const skins = names.filter(validName).map((n) => userSkin(n, env)).filter(Boolean);
  return { drawn: skins.filter((s) => !taken.has(s.name)), hidden: skins.filter((s) => taken.has(s.name)) };
}

export const userSkins = (env = process.env) => ownSkins(env).drawn;
export const hiddenUserSkins = (env = process.env) => ownSkins(env).hidden;

function userSkin(name, env) {
  const file = path.join(userSkinsDir(env), name, `${name}.toml`);
  stateFile(file);
  return existsSync(file) ? { name, file, entry: null, game: null, size: null, user: true } : null;
}

// Every skin the user can choose: the bundled ones in registry order, then the user's.
export const listSkins = (env = process.env) => [...bundledSkins().map(bundled), ...userSkins(env)];

// The skin called `name`: a bundled skin, else a user skin, else the entry an old skin name now draws
// (a game's [legacy] skins, which keep the size the old name chose), else the default skin of the
// game (or old theme name) `name`. Null when there is none.
export function findSkin(name, env = process.env, depth = 0) {
  if (!validName(name) || depth > 4) return null;
  const b = bundledSkin(name);
  if (b) return bundled(b);
  const own = userSkin(name, env);
  if (own) return own;
  const old = legacySkin(name);
  if (old) {
    const s = findSkin(old.target, env, depth + 1);
    if (s) return s;
  }
  const game = findGame(name);
  return game ? findSkin(game.defaultSkin, env, depth + 1) : null;
}

// The skin after `name` in listSkins order, wrapping; the first skin when `name` is not listed.
export function nextSkin(name, env = process.env) {
  const names = listSkins(env).map((s) => s.name);
  return names[(names.indexOf(name) + 1) % names.length];
}

const warning = (cause, subject, message) => makeWarning({ key: `selection|${cause}|${subject}`, cause, subject, message });

// The size a preset setting names: its file name without `.toml` ("minimal" for .../minimal.toml).
const presetSize = (preset) => preset.split(/[\\/]/).pop().replace(/\.toml$/, "");

export function selectSkin(env = process.env) {
  const warnings = [];
  const preset = envGet("PRESET", env) || "";
  const pick = (skin, source) => {
    if (!skin.user && userSkin(skin.name, env)) {
      warnings.push(warning("hidden-skin", skin.name,
        `your skin ${skin.name} is not drawn: a bundled skin has its name (rename skins/${skin.name}/)`));
    }
    return { ...skin, source, warnings };
  };
  // `skin` at the size the preset setting names, when its game reads presets.
  const sized = (skin) => {
    const game = skin.game;
    if (!preset || !game || !game.readsPresets) return skin;
    const size = presetSize(preset);
    const other = Object.hasOwn(game.presetSkins, size) ? findSkin(game.presetSkins[size], env) : null;
    if (other) return other;
    warnings.push(warning("old-preset", preset,
      `the preset ${preset} no longer draws (rebuild it as a skin); drawing ${skin.name}`));
    return skin;
  };

  const asked = envGet("SKIN", env);
  if (asked) {
    const skin = findSkin(asked, env);
    if (skin) return pick(skin, "session");
    warnings.push(warning("unknown-skin", asked, `no skin is called ${asked} (GAMEBAR_SKIN)`));
  }
  const saved = savedSkin(env);
  if (saved) {
    const skin = findSkin(saved, env);
    if (skin) {
      const s = sized(skin);
      return pick(s, s === skin ? "saved" : "preset");
    }
    warnings.push(warning("unknown-skin", saved, `no skin is called ${saved} (the saved skin)`));
  }
  // The theme file is in Claude Code's folder, outside the bar's: a recorded render keeps the theme.
  const chosen = observe("theme", () => chosenTheme(env));
  let game = findGame(chosen) || defaultGame();
  // A preset an older `install` wrote, with no theme chosen: before 3.0.0 the default game was DOOM,
  // which read it, so it still picks the size of the first game that has one of that name, as
  // `install --preset` does (bin/cli.js).
  if (!chosen && preset && !game.readsPresets) {
    const sizedGame = GAMES.find((g) => g.readsPresets && Object.hasOwn(g.presetSkins, presetSize(preset)));
    if (sizedGame) game = sizedGame;
  }
  return pick(sized(findSkin(game.defaultSkin, env)), "legacy");
}
