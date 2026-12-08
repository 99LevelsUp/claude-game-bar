//! Line sets: eleven characters, in this order: top-left corner, horizontal line, top joint,
//! top-right corner, vertical line, left joint, cross, right joint, bottom-left corner, bottom
//! joint, bottom-right corner. A box uses the corners and the lines; a grid also the joints and the
//! cross.
//!
//! A joint is drawn from the arms that are really there: two arms make a corner or a line, three a
//! joint and four the cross, so a joint next to a selected cell can leave out the arms that belong
//! to plain cells.

use crate::js::{Obj, Value};

pub const LINE_SETS: [(&str, &str); 5] = [
    ("light", "┌─┬┐│├┼┤└┴┘"),
    ("heavy", "┏━┳┓┃┣╋┫┗┻┛"),
    ("double", "╔═╦╗║╠╬╣╚╩╝"),
    ("rounded", "╭─┬╮│├┼┤╰┴╯"),
    ("ascii", "+-++|++++++"),
];

/// Named sets 3.0.0 does not draw.
pub const RESERVED_SETS: [&str; 1] = ["block"];

fn chars(s: &str) -> Vec<String> {
    s.chars().map(String::from).collect()
}

/// The eleven characters of a line set by name (the bundled sets, then the game's own), or of an
/// eleven-character custom set; None for "none" or a name nobody has.
pub fn line_set(name: &Value, game_lines: &Obj) -> Option<Vec<String>> {
    if !name.truthy() || name.as_str() == Some("none") {
        return None;
    }
    let name_s = name.to_js_string();
    if let Some((_, set)) = LINE_SETS.iter().find(|(n, _)| *n == name_s) {
        return Some(chars(set));
    }
    if let Some(v) = game_lines.get(&name_s) {
        return Some(chars(&v.to_js_string()));
    }
    if name_s.chars().count() == 11 {
        return Some(chars(&name_s));
    }
    None
}

/// The arms of a joint.
#[derive(Clone, Copy, Debug, Default)]
pub struct Arms {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
}

/// The set's character for a joint with the arms that are there.
pub fn joint_char(set: &[String], a: Arms) -> String {
    let key = (if a.up { 8 } else { 0 })
        | (if a.down { 4 } else { 0 })
        | (if a.left { 2 } else { 0 })
        | (if a.right { 1 } else { 0 });
    let idx = match key {
        0b0101 => 0,
        0b0011 => 1,
        0b0111 => 2,
        0b0110 => 3,
        0b1100 => 4,
        0b1101 => 5,
        0b1111 => 6,
        0b1110 => 7,
        0b1001 => 8,
        0b1011 => 9,
        0b1010 => 10,
        0b0001 | 0b0010 => 1,
        0b1000 | 0b0100 => 4,
        _ => return " ".into(),
    };
    set.get(idx).cloned().unwrap_or_else(|| "undefined".into())
}
