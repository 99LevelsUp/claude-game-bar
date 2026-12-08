//! Themes: which game the HUD dresses up as. A chosen skin (`crate::select`) wins over the theme;
//! while none is chosen, the theme picks the game whose default skin is drawn.
//!
//! The choice lives in a tiny JSON file the status line reads on every render, so a switch shows up
//! on the next refresh, with no restart and no settings.json edit. The themes are the games in the
//! registry, in its order. The default game is the default theme. Names from before 1.0.0 (an old
//! theme file, a game's older theme names) are not read.

use crate::games::Registry;
use crate::host::{FsError, Host, env_get};
use crate::js::{Value, json_parse, json_stringify};

/// Each theme with its one-line blurb, in registry order.
pub fn themes(reg: &Registry) -> Vec<(String, String)> {
    reg.games
        .iter()
        .map(|g| (g.name.clone(), g.description.clone()))
        .collect()
}

/// The canonical theme name for `name`, or None when there is no such theme.
pub fn resolve_theme(reg: &Registry, name: &Value) -> Option<String> {
    let n = name.as_str()?;
    reg.find_game(n).map(|g| g.name.clone())
}

/// The saved choice: GAMEBAR_THEME_FILE when set, else ~/.claude/gamebar-theme.json.
pub fn theme_file(host: &dyn Host) -> String {
    match env_get(host, "THEME_FILE") {
        Some(f) if !f.is_empty() => f,
        _ => {
            let home = host.home_dir();
            host.paths().join(&[&home, ".claude", "gamebar-theme.json"])
        }
    }
}

/// The theme the saved file names, as it names it; undefined when it cannot be read or parsed.
fn saved_theme(host: &mut dyn Host) -> Value {
    let file = theme_file(host);
    match host.read_text(&file).ok().map(|t| json_parse(&t)) {
        Some(Ok(v)) => v.get("theme").clone(),
        _ => Value::Undefined,
    }
}

/// The theme the user chose ($GAMEBAR_THEME, then the saved file), or None when none is: the
/// default game is then the theme only by default.
pub fn chosen_theme(host: &mut dyn Host, reg: &Registry) -> Option<String> {
    let t = match env_get(host, "THEME") {
        Some(t) if !t.is_empty() => Value::Str(t),
        _ => saved_theme(host),
    };
    resolve_theme(reg, &t)
}

/// The current theme: $GAMEBAR_THEME wins (handy for a one-off), then the saved file, then the
/// default game. Anything unknown or unreadable falls back to the default, so a bad file can never
/// blank the HUD.
pub fn current_theme(host: &mut dyn Host, reg: &Registry) -> Option<String> {
    chosen_theme(host, reg).or_else(|| reg.default_game().map(|g| g.name.clone()))
}

/// Forgets the saved choice, so the default game is the theme again.
pub fn clear_theme(host: &mut dyn Host) -> Result<(), FsError> {
    let file = theme_file(host);
    match host.remove(&file) {
        Err(FsError::NotFound) => Ok(()),
        other => other,
    }
}

/// Saves `theme`. The default theme is no file at all.
pub fn save_theme(host: &mut dyn Host, reg: &Registry, theme: &str) -> Result<(), FsError> {
    if reg.default_game().is_some_and(|g| g.name == theme) {
        return clear_theme(host);
    }
    let file = theme_file(host);
    let dir = host.paths().dirname(&file);
    host.mkdir_all(&dir)?;
    let text = json_stringify(&crate::obj! { "theme" => theme }, "").unwrap_or_default() + "\n";
    host.write(&file, text.as_bytes())
}

/// The theme after `theme` in registry order, wrapping; the first when `theme` is not one.
pub fn next_theme(reg: &Registry, theme: &str) -> Option<String> {
    let names = reg.game_names();
    if names.is_empty() {
        return None;
    }
    let i = names.iter().position(|n| n == theme).map_or(0, |i| i + 1);
    Some(names[i % names.len()].clone())
}
