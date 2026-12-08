//! The game registry: every game the bar can dress up as, in one list. A game is a folder under
//! src/games/ with a manifest, game.toml, and its skin file, <name>.toml, whose [skin.<name>]
//! entries are the game's skins. The registry finds the folders itself, so adding a game changes
//! nothing outside its folder. The rest of the code reaches a game only through this list. Its
//! order (the folders' names, sorted) is the order `skin next` cycles through.
//!
//! A manifest (game.toml):
//!   name          the game's name, also its theme name
//!   description   a one-line blurb for the theme and skin lists
//!   default       true for the game drawn when nothing is chosen (one game: the built-in default
//!                 game, which ships inside the bar and has no [assets])
//!   default_skin  the skin drawn when the game is chosen without a skin
//!   [vars]        the game's style: the variables its skins read
//!   [lines]       line sets of its own, eleven characters each
//!   [assets]      the npm package of the game's assets: package, version (pinned), integrity
//! A manifest's [legacy] table (the names of releases before 3.0.0) is not read.
//!
//! A skin the manifest names as its default is a skin of the game even while its file is missing;
//! the bar then draws the default game with a warning.
//!
//! The package root is the host's current directory: the games are read from
//! `<root>/src/games/`.

use std::rc::Rc;

use crate::host::Host;
use crate::js::{Obj, Value, utf16_cmp};
use crate::skin::toml_doc::parse_toml;

/// One skin of a game: its name, the skin file and the entry in it (None for a default skin the
/// game names but does not ship).
#[derive(Clone, Debug, PartialEq)]
pub struct SkinRef {
    pub name: String,
    pub file: Option<String>,
    pub entry: Option<String>,
}

/// The npm package a game's assets come from, as its manifest writes it.
#[derive(Clone, Debug)]
pub struct GameAssets {
    pub package: Value,
    pub version: Value,
    pub integrity: Value,
}

/// A game of the registry.
#[derive(Clone, Debug)]
pub struct Game {
    /// The game's name (`String(m.name)`).
    pub name: String,
    /// Whether the manifest's name is a string at all.
    pub named: bool,
    pub description: String,
    pub default: bool,
    pub dir: String,
    pub manifest: String,
    /// `default_skin`, as the manifest writes it.
    pub default_skin: Value,
    /// The game's style: its [vars] and its own line sets, as the manifest writes them.
    pub vars: Obj,
    pub lines: Obj,
    pub assets: Option<GameAssets>,
    /// The skin file's entries in file order, or the default skin the manifest names.
    pub skins: Vec<SkinRef>,
}

/// `typeof v === "object" ? { ...v } : {}` of a manifest table, as 3.x read [vars] and [lines]:
/// its own properties as an object (a list's indexes for a list), {} for anything else. Unlike
/// [`crate::metrics::ops::spread`], a string gives {}, not its characters, because 3.x spread only
/// objects here.
fn spread(v: &Value) -> Obj {
    match v {
        Value::Obj(o) => o.clone(),
        Value::Arr(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        _ => Obj::new(),
    }
}

/// The skin entries ([skin.<name>]) of a game's skin file in the 3.0.0 format, in file order, or
/// None when the file is not one.
pub fn skin_entries(host: &mut dyn Host, file: &str) -> Option<Vec<String>> {
    let text = host.read_text(file).ok()?;
    let data = parse_toml(&text).ok()?;
    if !data.get("version").strict_eq(&Value::Num(2.0)) {
        return None;
    }
    match data.get("skin") {
        Value::Obj(o) => Some(o.keys().into_iter().cloned().collect()),
        // A list is an object too: its indexes are its keys.
        Value::Arr(a) => Some((0..a.len()).map(|i| i.to_string()).collect()),
        _ => None,
    }
}

/// Reads the game in `dir`. Err when its manifest cannot be read or parsed (the registry then
/// cannot be built, as 3.x's failed to load).
pub fn read_game(host: &mut dyn Host, dir: &str) -> Result<Game, String> {
    let manifest = host.paths().join(&[dir, "game.toml"]);
    let text = host.read_text(&manifest).map_err(|e| e.to_string())?;
    let m = parse_toml(&text)?;
    let name_v = m.get("name");
    let named = matches!(name_v, Value::Str(_));
    let name = name_v.to_js_string();
    // A game keeps all its skins in one file, <name>.toml, as entries.
    let skin_file = if named {
        let f = host.paths().join(&[dir, &format!("{name}.toml")]);
        host.exists(&f).then_some(f)
    } else {
        None
    };
    let entries = skin_file.as_ref().and_then(|f| skin_entries(host, f));
    let default_skin = m.get("default_skin").clone();
    let skins = match entries {
        Some(e) if !e.is_empty() => e
            .into_iter()
            .map(|n| SkinRef {
                name: n.clone(),
                file: skin_file.clone(),
                entry: Some(n),
            })
            .collect(),
        // No skin file (or no entry in it): the default skin the manifest names, without a file.
        _ => match &default_skin {
            Value::Str(s) if !s.is_empty() => vec![SkinRef {
                name: s.clone(),
                file: None,
                entry: None,
            }],
            _ => Vec::new(),
        },
    };
    let description = match m.get("description") {
        v if v.truthy() => v.to_js_string(),
        _ => String::new(),
    };
    let assets = m.get("assets");
    Ok(Game {
        name,
        named,
        description,
        default: matches!(m.get("default"), Value::Bool(true)),
        dir: dir.to_string(),
        manifest,
        default_skin,
        vars: spread(m.get("vars")),
        lines: spread(m.get("lines")),
        assets: assets.truthy().then(|| GameAssets {
            package: assets.get("package").clone(),
            version: assets.get("version").clone(),
            integrity: assets.get("integrity").clone(),
        }),
        skins,
    })
}

/// A skin of a bundled game, with its game.
#[derive(Clone, Debug)]
pub struct BundledSkin {
    pub skin: SkinRef,
    pub game: Rc<Game>,
}

/// The registry: every bundled game, in its folder's name order.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub games: Vec<Rc<Game>>,
}

impl Registry {
    /// The bundled games: the folders of `<root>/src/games/` that hold a game.toml, sorted by
    /// name.
    pub fn load(host: &mut dyn Host) -> Result<Registry, String> {
        let root = host.paths().cwd.clone();
        let dir = host.paths().join(&[&root, "src", "games"]);
        let entries = host.read_dir(&dir).map_err(|e| e.to_string())?;
        let mut names: Vec<String> = Vec::new();
        for e in entries {
            if !e.is_dir {
                continue;
            }
            let manifest = host.paths().join(&[&dir, &e.name, "game.toml"]);
            if host.exists(&manifest) {
                names.push(e.name);
            }
        }
        names.sort_by(|a, b| utf16_cmp(a, b));
        let mut games = Vec::new();
        for n in names {
            let path = host.paths().join(&[&dir, &n]);
            games.push(Rc::new(read_game(host, &path)?));
        }
        Ok(Registry { games })
    }

    /// The game called `name`, or None.
    pub fn find_game(&self, name: &str) -> Option<Rc<Game>> {
        self.games
            .iter()
            .find(|g| g.named && g.name == name)
            .cloned()
    }

    /// The game drawn when nothing is chosen.
    pub fn default_game(&self) -> Option<Rc<Game>> {
        self.games
            .iter()
            .find(|g| g.default)
            .or_else(|| self.games.first())
            .cloned()
    }

    /// Every game name the registry knows.
    pub fn game_names(&self) -> Vec<String> {
        self.games.iter().map(|g| g.name.clone()).collect()
    }

    /// Every bundled skin, game by game in registry order. A name two games give is the first
    /// game's.
    pub fn bundled_skins(&self) -> Vec<BundledSkin> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for g in &self.games {
            for s in &g.skins {
                if seen.insert(s.name.clone()) {
                    out.push(BundledSkin {
                        skin: s.clone(),
                        game: g.clone(),
                    });
                }
            }
        }
        out
    }

    /// The bundled skin called `name`, or None. Stops at the first game that has it.
    pub fn bundled_skin(&self, name: &str) -> Option<BundledSkin> {
        for g in &self.games {
            if let Some(s) = g.skins.iter().find(|s| s.name == name) {
                return Some(BundledSkin {
                    skin: s.clone(),
                    game: g.clone(),
                });
            }
        }
        None
    }
}
