//! The asset store as skins use it: the games whose assets a skin uses and the store folders of
//! those games. Installing them (the `install` and `skin` commands) belongs to the asset store and
//! is not here.
//!
//! A skin is an entry of its game's skin file: its tree holds every alternative (switch cases,
//! inline nodes, references), so walking it finds every asset a narrower terminal may need.

use crate::games::{Game, Registry};
use crate::host::Host;
use crate::js::Value;
use crate::nodes::schema::lookup;
use crate::select::{Skin, find_skin};
use crate::skin::load::{Entry, Node, ParamDef, SkinCache};
use std::rc::Rc;

/// What a reference names: a game's asset, an npm package, or a path in the skin's own folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetRef {
    Game { game: String, path: String },
    Package { name: String },
    Own { path: String },
}

/// `parseAssetRef` of the asset store: what a reference names.
pub fn parse_asset_ref(reference: &str) -> AssetRef {
    if reference
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("npm:"))
    {
        let name = reference[4..].split(':').next().unwrap_or("").to_string();
        return AssetRef::Package { name };
    }
    if reference.starts_with('@') {
        let name = reference.split(':').next().unwrap_or("").to_string();
        return AssetRef::Package { name };
    }
    // `^([A-Za-z0-9][A-Za-z0-9_-]+):(.*)$`, the rest on one line.
    if let Some(colon) = reference.find(':') {
        let game = &reference[..colon];
        let rest = &reference[colon + 1..];
        let ok_game = game.len() >= 2
            && game.as_bytes()[0].is_ascii_alphanumeric()
            && game
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if ok_game && !rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return AssetRef::Game {
                game: game.to_string(),
                path: rest.to_string(),
            };
        }
    }
    AssetRef::Own {
        path: reference.to_string(),
    }
}

fn take(names: &mut Vec<String>, r: &Value) {
    let Value::Str(s) = r else { return };
    if s.is_empty() {
        return;
    }
    let name = match parse_asset_ref(s) {
        AssetRef::Game { game, .. } => game,
        AssetRef::Package { name } if name.starts_with('@') => name,
        AssetRef::Package { name } => format!("npm:{name}"),
        AssetRef::Own { .. } => return,
    };
    if !names.contains(&name) {
        names.push(name);
    }
}

fn walk(node: &Node, names: &mut Vec<String>) {
    for (k, def) in &node.params {
        let ParamDef::Lit(lit) = def else { continue };
        let ty = if k == "script" {
            Some("asset")
        } else {
            lookup(&node.kind.params, k).map(|s| s.ty)
        };
        if ty == Some("asset") {
            take(names, lit);
        }
        if k == "libraries"
            && let Value::Arr(a) = lit
        {
            for x in a {
                take(names, x);
            }
        }
    }
    for k in &node.children {
        walk(k, names);
    }
    for (_, k) in &node.places {
        walk(k, names);
    }
    for c in &node.cases {
        walk(&c.node, names);
    }
}

/// The games a skin entry's assets come from: every asset parameter of every node of its tree
/// (frames, scripts, conversation libraries), switch cases included. Names that are not games stay
/// in the list, so a lookup can say so.
pub fn entry_games(entry: &Entry) -> Vec<String> {
    let mut names = Vec::new();
    walk(&entry.root, &mut names);
    names
}

/// The skin entry a selected skin draws: its entry of the file, else the entry named like the
/// skin, else the file's first entry; None when the file holds no entry (it does not load, or it is
/// in the format before 3.0.0).
pub fn entry_of(host: &mut dyn Host, cache: &mut SkinCache, skin: &Skin) -> Option<Rc<Entry>> {
    let file = skin.file.as_ref()?;
    let f = cache.load(host, file);
    if f.entries.is_empty() {
        return None;
    }
    let name = [skin.entry.as_deref(), Some(skin.name.as_str())]
        .into_iter()
        .flatten()
        .find(|n| !n.is_empty() && f.entry(n).is_some());
    match name {
        Some(n) => f.entry(n).cloned(),
        None => Some(f.entries[0].1.clone()),
    }
}

/// The asset store's pin of a game (`pinOf` of src/platform/assets.js): the name of the store
/// folder of the package the game's manifest pins (`<game>@<version>`), or None.
pub trait AssetPins {
    fn pin_key(&self, game: &Game) -> Option<String>;
}

/// The store folders (`<game>@<version>`) the skin called `name` uses, sorted.
pub fn skin_packages(
    host: &mut dyn Host,
    reg: &Registry,
    cache: &mut SkinCache,
    pins: &dyn AssetPins,
    name: &str,
) -> Vec<String> {
    let Some(skin) = find_skin(host, reg, name) else {
        return Vec::new();
    };
    let Some(entry) = entry_of(host, cache, &skin) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = Vec::new();
    for g in entry_games(&entry) {
        if let Some(game) = reg.find_game(&g)
            && let Some(k) = pins.pin_key(&game)
            && !keys.contains(&k)
        {
            keys.push(k);
        }
    }
    keys.sort_by(|a, b| crate::games::js_str_cmp(a, b));
    keys
}
