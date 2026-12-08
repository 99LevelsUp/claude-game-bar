//! The `bar` visual: a percentage as a filled bar, partly filled cells drawn with finer characters,
//! and the percentage beside it, cut into its middle, or nowhere. It shrinks in cells.

use super::Leaf;
use super::common::{icon_param, label_of, label_width};
use crate::ansi::{BOLD, TEXT, pyround};
use crate::js::{Obj, Value, math_round, num_to_string, pad_start};
use crate::nodes::paint::{bg_esc, block, fg_esc, paint_rgb, rgb_of, track_rgb};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{Size, jmax, jmin, text};
use crate::skin::resolve::RNode;

const EIGHTHS: &str = " ▏▎▍▌▋▊▉";
const BOLD_OFF: &str = "\x1b[22m";

pub fn params() -> Schema {
    vec![
        ("icon", icon_param()),
        ("label", param("text", Value::str("right"), "Where the percentage is drawn: right of the bar, in its middle, or not at all").allowed(&["right", "middle", "none"])),
        ("invert", param("boolean", Value::Bool(false), "Draw what is left (100 minus the value) instead of what is used")),
        ("fill_glyph", param("text", Value::str("█"), "Character of a filled cell")),
        ("partials", param("text", Value::str(EIGHTHS), "Characters of a partly filled cell, emptiest first; empty for whole cells only")),
        ("empty_glyph", param("text", Value::str(" "), "Character of an empty cell")),
        ("empty_color", param("color", Value::str("none"), "Colour of the empty cells; none keeps the filled part's colour").keywords(&["none"])),
        ("track", param("color", Value::str("blend"), "Background of the bar: blend (between the surface and the terminal), none, or a colour").keywords(&["blend", "none"])),
        ("direction", param("text", Value::str("horizontal"), "The bar's direction; vertical is not available in this version").allowed(&["horizontal"])),
    ]
}

fn percent_width(p: &Obj) -> f64 {
    if text(p, "label") == "right" {
        5.0
    } else {
        0.0
    }
}

pub fn size(r: &RNode) -> Size {
    let fixed = label_width(&r.p) + percent_width(&r.p);
    Size::new(fixed + 4.0, fixed + 14.0, f64::INFINITY, 1.0, 1.0)
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Lit,
    Empty,
    Mid,
}

/// The percentage a meter or bar draws: the stand-in's, else the value (or what is left of it).
pub fn drawn_pct(r: &RNode, value: &Value, invert: bool) -> f64 {
    let Value::Num(v) = value else { return 0.0 };
    match r.stand_in {
        Some("full") => 100.0,
        Some(_) => 0.0,
        None if invert => 100.0 - v,
        None => *v,
    }
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let r = l.r;
    let lbl = label_of(p);
    let pct_w = percent_width(p);
    let cells = jmax(0.0, l.width - label_width(p) - pct_w);
    let has = matches!(l.value, Value::Num(_));
    let pct = drawn_pct(r, l.value, p.at("invert").truthy());
    let spec = if l.color.is_nullish() {
        Value::str("threshold")
    } else {
        l.color.clone()
    };
    let c = paint_rgb(&spec, pct).unwrap_or(TEXT);
    let partials: Vec<String> = text(p, "partials").chars().map(String::from).collect();
    let steps = jmax(1.0, partials.len() as f64);
    let units = jmax(0.0, pyround((pct / 100.0) * cells * steps));
    let full = jmin(cells, (units / steps).floor());
    let rem = if full < cells { units % steps } else { 0.0 };
    let mut glyphs: Vec<(String, State)> = Vec::new();
    let mut i = 0.0;
    while i < full {
        glyphs.push((text(p, "fill_glyph").to_string(), State::Lit));
        i += 1.0;
    }
    if rem != 0.0 && !rem.is_nan() {
        let g = partials
            .get(rem as usize)
            .cloned()
            .unwrap_or_else(|| "undefined".into());
        glyphs.push((g, State::Lit));
    }
    while (glyphs.len() as f64) < cells {
        glyphs.push((text(p, "empty_glyph").to_string(), State::Empty));
    }
    if text(p, "label") == "middle" && has {
        let mid: Vec<String> = format!(" {} ", num_to_string(pyround(pct)))
            .chars()
            .map(String::from)
            .collect();
        if mid.len() as f64 <= cells {
            let at = ((cells - mid.len() as f64) / 2.0).floor() as usize;
            for (i, ch) in mid.into_iter().enumerate() {
                let slot = at + i;
                if slot < glyphs.len() {
                    glyphs[slot] = (ch, State::Mid);
                } else {
                    glyphs.resize(slot, ("undefined".into(), State::Empty));
                    glyphs.push((ch, State::Mid));
                }
            }
        }
    }
    let track = match text(p, "track") {
        "none" => None,
        "blend" => Some(track_rgb(l.surface)),
        _ => rgb_of(p.at("track")),
    };
    let empty_rgb = if text(p, "empty_color") == "none" {
        None
    } else {
        rgb_of(p.at("empty_color"))
    };
    let mut s = lbl + &track.map(bg_esc).unwrap_or_default() + &fg_esc(c);
    let mut state = State::Lit;
    for (ch, kind) in &glyphs {
        if *kind != state {
            if state == State::Mid {
                s += BOLD_OFF;
            }
            match kind {
                State::Lit => s += &fg_esc(c),
                State::Mid => {
                    s += BOLD;
                    s += &fg_esc(c);
                }
                State::Empty => {
                    if let Some(e) = empty_rgb {
                        s += &fg_esc(e);
                    }
                }
            }
            state = *kind;
        }
        s += ch;
    }
    if state == State::Mid {
        s += BOLD_OFF;
    }
    if track.is_some() {
        s += &bg_esc(l.surface);
    }
    if pct_w != 0.0 {
        let tail = if has {
            pad_start(&num_to_string(math_round(pct)), 3, " ") + "%"
        } else {
            "    ".to_string()
        };
        s += &format!("{} {tail}", fg_esc(c));
    }
    block(vec![s + "\x1b[39m"], l.width, l.height)
}
