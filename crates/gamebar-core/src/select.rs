//! Which skin a session draws, read on every render. In order:
//!   1. the session's own GAMEBAR_SKIN;
//!   2. the saved choice, skin.json in the user directory (`claude-game-bar skin <name>`);
//!   3. the theme (GAMEBAR_THEME, then the saved theme file) picks the game, and that game's
//!      default skin is drawn;
//!   4. the default game's default skin.
//!
//! Names and settings from before 3.0.0 (old skin names, preset sizes) are not read: an old name
//! is an unknown skin.
//!
//! The user directory is ~/.claude/claude-game-bar/ (GAMEBAR_USER_DIR overrides it):
//!   skin.json            the saved choice, { "skin": "<name>" }
//!   skins/<name>/        a skin of the user's own: <name>.toml and its own assets
//! A user skin never takes the name of a bundled skin; the bundled one is found first, `skin list`
//! names the folder it hides, and a session drawing that name gets a warning.

use std::rc::Rc;

use crate::dirs::user_dir;
use crate::games::{BundledSkin, Game, Registry};
use crate::host::{FsError, Host, env_get, observe};
use crate::js::{Value, json_parse, json_stringify, utf16_cmp};
use crate::skin::load::{Entry, SkinCache};
use crate::skin::placements::Placements;
use crate::skin::warnings::make_warning;
use crate::skin_assets::entry_of;
use crate::theme::chosen_theme;
use crate::warning::Warning;

/// A skin: its name, its file (None for a skin a bundled game names whose file it does not ship
/// yet), the entry it draws, its game (None for a user skin) and whether it is the user's.
#[derive(Clone, Debug)]
pub struct Skin {
    pub name: String,
    pub file: Option<String>,
    pub entry: Option<String>,
    pub game: Option<Rc<Game>>,
    pub user: bool,
}

/// The skin a session draws, how it was chosen ("session", "saved" or "legacy" for the theme and
/// the default), and the warnings of the selection.
#[derive(Clone, Debug)]
pub struct Selected {
    pub skin: Skin,
    pub source: &'static str,
    pub warnings: Vec<Warning>,
}

pub fn saved_skin_file(host: &mut dyn Host) -> String {
    let dir = user_dir(host);
    host.paths().join(&[&dir, "skin.json"])
}

fn user_skins_dir(host: &mut dyn Host) -> String {
    let dir = user_dir(host);
    host.paths().join(&[&dir, "skins"])
}

/// A skin name is one plain word of a file name, never a path: `^[A-Za-z0-9][A-Za-z0-9_.-]*$`.
pub fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric())
        && c.all(|x| x.is_ascii_alphanumeric() || matches!(x, '_' | '.' | '-'))
}

/// The saved skin's name, or None.
pub fn saved_skin(host: &mut dyn Host) -> Option<String> {
    let file = saved_skin_file(host);
    let text = host.read_text(&file).ok()?;
    let v = json_parse(&text).ok()?;
    match v.get("skin") {
        Value::Str(s) if valid_name(s) => Some(s.clone()),
        _ => None,
    }
}

pub fn save_skin(host: &mut dyn Host, name: &str) -> Result<(), FsError> {
    let file = saved_skin_file(host);
    let dir = host.paths().dirname(&file);
    host.mkdir_all(&dir)?;
    let text = json_stringify(&crate::obj! { "skin" => name }, "").unwrap_or_default() + "\n";
    host.write(&file, text.as_bytes())
}

pub fn clear_skin(host: &mut dyn Host) -> Result<(), FsError> {
    let file = saved_skin_file(host);
    match host.remove(&file) {
        Err(FsError::NotFound) => Ok(()),
        other => other,
    }
}

fn bundled(b: BundledSkin) -> Skin {
    Skin {
        name: b.skin.name,
        file: b.skin.file,
        entry: b.skin.entry,
        game: Some(b.game),
        user: false,
    }
}

/// The user's skin `name`, when its folder holds `<name>.toml`.
fn user_skin(host: &mut dyn Host, name: &str) -> Option<Skin> {
    let dir = user_skins_dir(host);
    let file = host.paths().join(&[&dir, name, &format!("{name}.toml")]);
    host.exists(&file).then(|| Skin {
        name: name.to_string(),
        file: Some(file),
        entry: None,
        game: None,
        user: true,
    })
}

/// The user's skins, and those a bundled skin's name hides (never drawn, the bundled one is found
/// first).
fn own_skins(host: &mut dyn Host, reg: &Registry) -> (Vec<Skin>, Vec<Skin>) {
    let dir = user_skins_dir(host);
    let Ok(entries) = host.read_dir(&dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut names: Vec<String> = entries
        .into_iter()
        .filter(|e| e.is_dir)
        .map(|e| e.name)
        .collect();
    names.sort_by(|a, b| utf16_cmp(a, b));
    let taken: Vec<String> = reg
        .bundled_skins()
        .into_iter()
        .map(|s| s.skin.name)
        .collect();
    let skins: Vec<Skin> = names
        .iter()
        .filter(|n| valid_name(n))
        .filter_map(|n| user_skin(host, n))
        .collect();
    skins.into_iter().partition(|s| !taken.contains(&s.name))
}

pub fn user_skins(host: &mut dyn Host, reg: &Registry) -> Vec<Skin> {
    own_skins(host, reg).0
}

pub fn hidden_user_skins(host: &mut dyn Host, reg: &Registry) -> Vec<Skin> {
    own_skins(host, reg).1
}

/// Every skin the user can choose: the bundled ones in registry order, then the user's.
pub fn list_skins(host: &mut dyn Host, reg: &Registry) -> Vec<Skin> {
    let mut out: Vec<Skin> = reg.bundled_skins().into_iter().map(bundled).collect();
    out.extend(user_skins(host, reg));
    out
}

/// The skin called `name`: a bundled skin, else a user skin, else the default skin of the game
/// `name`. None when there is none.
pub fn find_skin(host: &mut dyn Host, reg: &Registry, name: &str) -> Option<Skin> {
    find_skin_at(host, reg, &Value::str(name), 0)
}

fn find_skin_at(host: &mut dyn Host, reg: &Registry, name: &Value, depth: usize) -> Option<Skin> {
    let Value::Str(name) = name else { return None };
    if !valid_name(name) || depth > 4 {
        return None;
    }
    if let Some(b) = reg.bundled_skin(name) {
        return Some(bundled(b));
    }
    if let Some(own) = user_skin(host, name) {
        return Some(own);
    }
    let game = reg.find_game(name)?;
    find_skin_at(host, reg, &game.default_skin, depth + 1)
}

/// The default game's default skin, or None.
pub fn default_skin(host: &mut dyn Host, reg: &Registry) -> Option<Skin> {
    let game = reg.default_game()?;
    let name = game.default_skin.as_str()?.to_string();
    find_skin(host, reg, &name)
}

/// The skin that draws for a selected skin, and its entry (`drawn_skin`).
pub struct DrawnSkin {
    /// The selected skin, or the default game's default skin when the selected one has no entry
    /// that can be drawn; None when there is no default skin.
    pub skin: Option<Skin>,
    /// The entry `skin` draws; None when it has none either.
    pub entry: Option<Rc<Entry>>,
    /// The selected skin gave way to the default skin.
    pub fell_back: bool,
}

/// The skin `selected` draws as. A skin with no entry that can be drawn (its file does not load,
/// or its placements table does not hold) gives way to the default game's default skin. The render
/// and `placements_of` both resolve through here, so the surfaces agree with the frame.
pub fn drawn_skin(
    host: &mut dyn Host,
    reg: &Registry,
    cache: &mut SkinCache,
    selected: &Skin,
) -> DrawnSkin {
    if let Some(entry) = entry_of(host, cache, selected) {
        return DrawnSkin {
            skin: Some(selected.clone()),
            entry: Some(entry),
            fell_back: false,
        };
    }
    let skin = default_skin(host, reg);
    let entry = skin.as_ref().and_then(|s| entry_of(host, cache, s));
    DrawnSkin {
        skin,
        entry,
        fell_back: true,
    }
}

/// The skin a session draws and the surfaces its parts are drawn on.
#[derive(Clone, Debug)]
pub struct PlacedSkin {
    /// The skin drawn: the selected one, or the default skin when the selected one has no entry
    /// that can be drawn.
    pub skin: Skin,
    pub placements: Placements,
}

/// Where the parts of `selected` are drawn: those of the skin it draws as (`drawn_skin`). A skin
/// that fails while it is drawn (`render-failed`) is not known here and keeps its own placements.
/// None when neither it nor the default skin can be drawn.
pub fn placements_of(
    host: &mut dyn Host,
    reg: &Registry,
    cache: &mut SkinCache,
    selected: &Skin,
) -> Option<PlacedSkin> {
    let drawn = drawn_skin(host, reg, cache, selected);
    let (Some(skin), Some(entry)) = (drawn.skin, drawn.entry) else {
        return None;
    };
    Some(PlacedSkin {
        skin,
        placements: entry.placements.clone(),
    })
}

/// Where the parts of the skin this session draws go: `select_skin`, then `placements_of`. Err as
/// `select_skin` errs; None when nothing can be drawn.
pub fn select_placements(
    host: &mut dyn Host,
    reg: &Registry,
    cache: &mut SkinCache,
) -> Result<Option<PlacedSkin>, String> {
    let selected = select_skin(host, reg)?;
    Ok(placements_of(host, reg, cache, &selected.skin))
}

/// The skin after `name` in `list_skins` order, wrapping; the first skin when `name` is not
/// listed.
pub fn next_skin(host: &mut dyn Host, reg: &Registry, name: &str) -> Option<String> {
    let names: Vec<String> = list_skins(host, reg).into_iter().map(|s| s.name).collect();
    if names.is_empty() {
        return None;
    }
    let i = names.iter().position(|n| n == name).map_or(0, |i| i + 1);
    Some(names[i % names.len()].clone())
}

fn warning(cause: &str, subject: &str, message: String) -> Warning {
    make_warning(
        format!("selection|{cause}|{subject}"),
        cause,
        Some(subject),
        message,
    )
}

/// The skin this render draws. Err when nothing can be selected at all (no default skin to fall
/// back to), or when a replayed read of the theme failed.
pub fn select_skin(host: &mut dyn Host, reg: &Registry) -> Result<Selected, String> {
    let mut warnings = Vec::new();
    let pick =
        |host: &mut dyn Host, skin: Skin, source: &'static str, mut warnings: Vec<Warning>| {
            if !skin.user && user_skin(host, &skin.name).is_some() {
                warnings.push(warning(
                    "hidden-skin",
                    &skin.name,
                    format!(
                        "your skin {} is not drawn: a bundled skin has its name (rename skins/{}/)",
                        skin.name, skin.name
                    ),
                ));
            }
            Selected {
                skin,
                source,
                warnings,
            }
        };

    if let Some(asked) = env_get(host, "SKIN").filter(|s| !s.is_empty()) {
        if let Some(skin) = find_skin(host, reg, &asked) {
            return Ok(pick(host, skin, "session", warnings));
        }
        warnings.push(warning(
            "unknown-skin",
            &asked,
            format!("no skin is called {asked} (GAMEBAR_SKIN)"),
        ));
    }
    if let Some(saved) = saved_skin(host) {
        if let Some(skin) = find_skin(host, reg, &saved) {
            return Ok(pick(host, skin, "saved", warnings));
        }
        warnings.push(warning(
            "unknown-skin",
            &saved,
            format!("no skin is called {saved} (the saved skin)"),
        ));
    }
    // The theme file is in Claude Code's folder, outside the bar's: a recorded render keeps the
    // theme.
    let chosen = observe(host, "theme", |h| Ok(Value::from(chosen_theme(h, reg))))?;
    let game = chosen
        .as_str()
        .and_then(|c| reg.find_game(c))
        .or_else(|| reg.default_game())
        .ok_or("Cannot read properties of undefined (reading 'defaultSkin')")?;
    let skin = find_skin_at(host, reg, &game.default_skin, 0)
        .ok_or("Cannot read properties of null (reading 'user')")?;
    Ok(pick(host, skin, "legacy", warnings))
}
