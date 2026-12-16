//! Where a skin's parts are drawn. A skin entry may carry a placements table that maps each surface
//! it uses to a node of its tree:
//!
//! ```toml
//! [skin.hud]
//! root = "hud"
//!
//! [skin.hud.placements]
//! under_prompt_command = "bar"                      # a node id of the tree
//! above_prompt = { node = "portrait", max_fps = 30 } # with a frame-rate cap
//! ```
//!
//! The five surfaces:
//!   under_prompt_mod      under the prompt, drawn by the mod (at most `maxRows`, never more than 5
//!                         rows, redrawn about 11 times a second, text only)
//!   under_prompt_command  under the prompt, printed by the statusLine command (rows uncut, once a
//!                         second)
//!   above_prompt          the band above the prompt
//!   pane                  the pane
//!   underlay              the underlay
//!
//! The rows under the prompt come from the mod or from the command, never from both, so a skin uses
//! at most one of the two under-prompt surfaces. The other three may carry `max_fps`, a whole number
//! from 1 to 60. A skin without the table, or with an empty one, draws its whole tree under the
//! prompt through the mod, as every skin did before placements.
//!
//! A table that does not hold (an unknown surface, a node the tree lacks, both under-prompt
//! surfaces, a cap above 60, or any other value of the wrong shape) skips the whole skin with one
//! warning per fault, and the session falls back to the default game's default skin as it does for
//! a file that does not parse. A skin drawn on the wrong surface is worse than the default skin.

use super::load::{Node, Warner};
use crate::js::Value;

/// The highest frame-rate cap a surface takes.
pub const MAX_FPS: u32 = 60;

/// A surface a skin's part can be drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    /// Under the prompt, drawn by the mod.
    UnderPromptMod,
    /// Under the prompt, printed by the statusLine command.
    UnderPromptCommand,
    /// The band above the prompt.
    AbovePrompt,
    /// The pane.
    Pane,
    /// The underlay.
    Underlay,
}

impl Surface {
    /// Every surface, in the order resolved placements are listed.
    pub const ALL: [Surface; 5] = [
        Surface::UnderPromptMod,
        Surface::UnderPromptCommand,
        Surface::AbovePrompt,
        Surface::Pane,
        Surface::Underlay,
    ];

    /// The surface's key in a placements table.
    pub fn key(self) -> &'static str {
        match self {
            Surface::UnderPromptMod => "under_prompt_mod",
            Surface::UnderPromptCommand => "under_prompt_command",
            Surface::AbovePrompt => "above_prompt",
            Surface::Pane => "pane",
            Surface::Underlay => "underlay",
        }
    }

    /// The surface a placements table's key names, if any.
    pub fn from_key(key: &str) -> Option<Surface> {
        Surface::ALL.into_iter().find(|s| s.key() == key)
    }

    /// Is it one of the two surfaces under the prompt?
    pub fn under_prompt(self) -> bool {
        matches!(self, Surface::UnderPromptMod | Surface::UnderPromptCommand)
    }

    /// Does it take a frame-rate cap? The surfaces beyond the rows under the prompt do.
    pub fn takes_cap(self) -> bool {
        !self.under_prompt()
    }
}

/// One surface a skin draws on and the node of its tree it draws there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub surface: Surface,
    /// The node's id, as the table names it.
    pub node: String,
    /// The node's path in the tree (`bar/tall/portrait`), unique where an id is placed twice: the
    /// first of its places, children before places before switch cases, is taken.
    pub path: String,
    /// The most frames a second the surface draws; None for no cap of the skin's own.
    pub max_fps: Option<u32>,
}

/// Where a skin's parts are drawn: one placement per surface it uses, in `Surface::ALL` order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placements {
    list: Vec<Placement>,
}

impl Placements {
    /// What a skin without a placements table draws: its whole tree under the prompt through the
    /// mod.
    pub fn whole_tree(root: &Node) -> Placements {
        Placements {
            list: vec![Placement {
                surface: Surface::UnderPromptMod,
                node: root.id.clone(),
                path: root.path.clone(),
                max_fps: None,
            }],
        }
    }

    /// Every placement, in `Surface::ALL` order.
    pub fn all(&self) -> &[Placement] {
        &self.list
    }

    /// The placement on `surface`, if the skin uses it.
    pub fn get(&self, surface: Surface) -> Option<&Placement> {
        self.list.iter().find(|p| p.surface == surface)
    }

    /// The placement under the prompt (through the mod or the command), if the skin draws there.
    pub fn under_prompt(&self) -> Option<&Placement> {
        self.list.iter().find(|p| p.surface.under_prompt())
    }

    /// Does the skin put its rows under the prompt on the statusLine command?
    pub fn uses_command(&self) -> bool {
        self.get(Surface::UnderPromptCommand).is_some()
    }
}

/// The first node of `root`'s tree with the id `id`, children before places before switch cases.
/// Iterative: a tree may be MAX_DEPTH deep and the building already spends the stack.
fn find<'n>(root: &'n Node, id: &str) -> Option<&'n Node> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.id == id {
            return Some(n);
        }
        stack.extend(n.cases.iter().rev().map(|c| &c.node));
        stack.extend(n.places.iter().rev().map(|(_, k)| k));
        stack.extend(n.children.iter().rev());
    }
    None
}

/// A placements table's cap for `surface`, or the reason it does not hold.
fn read_cap(surface: Surface, cap: &Value) -> Result<u32, String> {
    if !surface.takes_cap() {
        return Err(format!(
            "\"{}\" takes no frame-rate cap: the rows under the prompt redraw at the host's pace",
            surface.key()
        ));
    }
    match cap {
        Value::Num(n) if *n > f64::from(MAX_FPS) => Err(format!(
            "caps \"{}\" at {} frames a second, above {MAX_FPS}",
            surface.key(),
            cap.to_js_string()
        )),
        Value::Num(n) if n.fract() == 0.0 && *n >= 1.0 => Ok(*n as u32),
        _ => Err(format!(
            "caps \"{}\" at {}; max_fps must be a whole number from 1 to {MAX_FPS}",
            surface.key(),
            cap.to_js_string()
        )),
    }
}

/// One fault of a placements table, reported as one warning.
struct Fault {
    cause: &'static str,
    /// The table key the fault is about; empty for a fault of the whole table.
    key: String,
    text: String,
}

impl Fault {
    fn at(cause: &'static str, key: &str, text: String) -> Fault {
        Fault {
            cause,
            key: key.to_string(),
            text,
        }
    }
}

/// One entry of a placements table: a node id, or `{ node = "<id>", max_fps = <n> }`.
fn read_one(key: &str, surface: Surface, v: &Value, root: &Node) -> Result<Placement, Fault> {
    let invalid = |text: String| Fault::at("invalid-placement", key, text);
    let (node, cap) = match v {
        Value::Str(_) => (v, None),
        Value::Obj(o) => {
            if let Some(k) = o
                .keys()
                .into_iter()
                .find(|k| *k != "node" && *k != "max_fps")
            {
                return Err(invalid(format!(
                    "placement \"{key}\" has unknown setting \"{k}\""
                )));
            }
            (o.at("node"), o.has("max_fps").then(|| o.at("max_fps")))
        }
        _ => {
            return Err(invalid(format!(
                "placement \"{key}\" must be a node id or a table with a node"
            )));
        }
    };
    let Some(id) = node.as_str() else {
        return Err(invalid(format!("placement \"{key}\" names no node")));
    };
    let max_fps = cap
        .map(|cap| read_cap(surface, cap).map_err(|t| Fault::at("bad-frame-cap", key, t)))
        .transpose()?;
    let Some(n) = find(root, id) else {
        return Err(Fault::at(
            "missing-node",
            key,
            format!("placement \"{key}\" names node \"{id}\", which the skin's tree lacks"),
        ));
    };
    Ok(Placement {
        surface,
        node: id.to_string(),
        path: n.path.clone(),
        max_fps,
    })
}

/// Skin `name`'s placements table `spec` read against its built tree. None when it does not hold:
/// each fault is one warning, and the skin is skipped.
pub(crate) fn read_placements(
    name: &str,
    spec: &Value,
    root: &Node,
    w: &mut Warner,
) -> Option<Placements> {
    let Value::Obj(table) = spec else {
        w.add(
            "invalid-placement",
            None,
            Some(&format!("skin.{name}.placements")),
            &format!("skin \"{name}\": placements must be a table of surfaces; skipped"),
        );
        return None;
    };
    let mut list = Vec::new();
    let mut faults: Vec<Fault> = Vec::new();
    for (key, v) in table.entries() {
        let Some(surface) = Surface::from_key(key) else {
            faults.push(Fault::at(
                "unknown-placement",
                key,
                format!("names unknown placement \"{key}\""),
            ));
            continue;
        };
        match read_one(key, surface, v, root) {
            Ok(p) => list.push(p),
            Err(f) => faults.push(f),
        }
    }
    if Surface::ALL
        .iter()
        .filter(|s| s.under_prompt() && table.has(s.key()))
        .count()
        > 1
    {
        faults.push(Fault {
            cause: "two-under-prompt",
            key: String::new(),
            text: format!(
                "places rows under the prompt both through the mod and through the command; \
                 use \"{}\" or \"{}\"",
                Surface::UnderPromptMod.key(),
                Surface::UnderPromptCommand.key()
            ),
        });
    }
    if !faults.is_empty() {
        for Fault { cause, key, text } in faults {
            let subject = if key.is_empty() {
                format!("skin.{name}.placements")
            } else {
                format!("skin.{name}.placements.{key}")
            };
            w.add(
                cause,
                None,
                Some(&subject),
                &format!("skin \"{name}\": {text}; skipped"),
            );
        }
        return None;
    }
    if list.is_empty() {
        return Some(Placements::whole_tree(root));
    }
    list.sort_by_key(|p| Surface::ALL.iter().position(|s| *s == p.surface));
    Some(Placements { list })
}
