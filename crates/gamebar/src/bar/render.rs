//! What a drawn frame is made of: the frame's text, the surfaces of the skin it draws, and the
//! environment that sets the size it draws at.

use std::collections::HashMap;

use gamebar_core::games::Registry;
use gamebar_core::host::Host;
use gamebar_core::js::parse_int;
use gamebar_core::select::select_placements;
use gamebar_core::skin::load::SkinCache;

/// A surface the session's skin draws on and the node it draws there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementInfo {
    /// The surface's key (`under_prompt_mod`, `under_prompt_command`, `above_prompt`, `pane`,
    /// `underlay`).
    pub surface: String,
    pub node: String,
    pub path: String,
    pub max_fps: Option<u32>,
}

/// A drawn frame, with the size it was drawn for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnFrame {
    /// The lines, each ending in a newline.
    pub frame: String,
    pub columns: u32,
    pub rows: u32,
    /// The surfaces of the skin drawn; None when no skin can be drawn, or nothing was (`rows` 0).
    pub placements: Option<Vec<PlacementInfo>>,
}

/// The surfaces of the skin a session draws; None when no skin can be drawn.
pub type Surfaces = Option<Vec<PlacementInfo>>;

/// The surfaces of the skin the session of `host` draws, resolved as its render resolves it:
/// the selected skin, or the default skin when the selected one cannot be drawn, with the
/// placements table merged over drawing the whole tree under the prompt.
pub fn placements(host: &mut dyn Host) -> Surfaces {
    let reg = Registry::load(host).ok()?;
    let placed = select_placements(host, &reg, &mut SkinCache::new()).ok()??;
    Some(
        placed
            .placements
            .all()
            .iter()
            .map(|p| PlacementInfo {
                surface: p.surface.key().to_owned(),
                node: p.node.clone(),
                path: p.path.clone(),
                max_fps: p.max_fps,
            })
            .collect(),
    )
}

/// The frame's text: every line followed by a newline.
pub fn frame_text(lines: &[String]) -> String {
    let mut text = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// `env` with the surface's size set: the render's width is `COLUMNS` minus `GAMEBAR_INDENT`,
/// so `COLUMNS` is the surface's columns and the indent 0; its row budget is the surface's rows,
/// or the session's own `GAMEBAR_MAX_ROWS` when that is lower (the render reads no older name).
pub fn sized_env(
    env: &HashMap<String, String>,
    columns: u32,
    rows: u32,
) -> HashMap<String, String> {
    let own = env
        .get("GAMEBAR_MAX_ROWS")
        .map(|v| parse_int(v))
        .filter(|n| *n > 0.0 && *n < f64::from(rows));
    let budget = own.map_or(rows, |n| n as u32);
    let mut env = env.clone();
    env.insert("COLUMNS".to_owned(), columns.to_string());
    env.insert("GAMEBAR_INDENT".to_owned(), "0".to_owned());
    env.insert("GAMEBAR_MAX_ROWS".to_owned(), budget.to_string());
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_size_is_set_over_the_sessions_own_settings() {
        let sized = sized_env(
            &env(&[("COLUMNS", "200"), ("GAMEBAR_INDENT", "4"), ("LINES", "9")]),
            80,
            5,
        );
        assert_eq!(sized["COLUMNS"], "80");
        assert_eq!(sized["GAMEBAR_INDENT"], "0");
        assert_eq!(sized["GAMEBAR_MAX_ROWS"], "5");
        assert_eq!(sized["LINES"], "9");
        // A lower budget of the session's own is kept; a higher one, or none, is not.
        let budget =
            |pairs: &[(&str, &str)]| sized_env(&env(pairs), 80, 5)["GAMEBAR_MAX_ROWS"].clone();
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "3")]), "3");
        assert_eq!(budget(&[("DOOMBAR_MAX_ROWS", "2")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "9")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "0")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "x")]), "5");
    }
}
