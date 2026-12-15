//! Drawing a placed tree into the bar's lines.
//!
//! Every node is drawn by its kind at the size the fit gave it: `height` lines of exactly `width`
//! columns (`crate::nodes::paint` has the contract). A node whose background differs from the
//! surface it is drawn on is wrapped in that background. Scripts have already run: `scripts` holds
//! what each node's script returned for this render, keyed by placement path; `params` from a
//! script are drawn instead of the skin's (they never change a size), `selected` reaches a grid and
//! `frame` a sprite.
//!
//! The bar: a root that fills (an anchor) takes the terminal's width; any other root is centred in
//! it. A bar the fit could not fit is cut at the terminal's width instead, its colours reset and an
//! open hyperlink closed.

use std::borrow::Cow;

use super::fit::{Fit, OVERSIZED, Placed};
use crate::ansi::{RESET, TERM_RGB};
use crate::js::{Obj, UNDEFINED, Value};
use crate::nodes::RenderCtx;
use crate::nodes::containers::{self, Dc};
use crate::nodes::paint::{
    Rgb, bg_esc, blank, block, fg_esc, plain_or_text, surface_key, surface_rgb,
};
use crate::nodes::schema::{check_value, is_structural, lookup};
use crate::nodes::visuals::{self, Leaf};
use crate::skin::resolve::{Mode, RNode, Tree};
use crate::text::{char_width, vlen};

const CLOSE_LINK: &str = "\x1b]8;;\x1b\\";

/// An SGR sequence, or an OSC 8 hyperlink sequence with its address (empty when it closes a link),
/// at `i`: its end and the address.
fn escape_at(c: &[char], i: usize) -> Option<(usize, Option<String>)> {
    if c.get(i) != Some(&'\x1b') {
        return None;
    }
    if c.get(i + 1) == Some(&'[') {
        let mut j = i + 2;
        while j < c.len() && (c[j].is_ascii_digit() || c[j] == ';') {
            j += 1;
        }
        return (c.get(j) == Some(&'m')).then_some((j + 1, None));
    }
    if c.get(i + 1) == Some(&']') && c.get(i + 2) == Some(&'8') && c.get(i + 3) == Some(&';') {
        let mut j = i + 4;
        while j < c.len() && !matches!(c[j], ';' | '\x07' | '\x1b') {
            j += 1;
        }
        if c.get(j) != Some(&';') {
            return None;
        }
        let url_start = j + 1;
        let mut k = url_start;
        while k < c.len() && !matches!(c[k], '\x07' | '\x1b') {
            k += 1;
        }
        let url: String = c[url_start..k].iter().collect();
        if c.get(k) == Some(&'\x07') {
            return Some((k + 1, Some(url)));
        }
        if c.get(k) == Some(&'\x1b') && c.get(k + 1) == Some(&'\\') {
            return Some((k + 2, Some(url)));
        }
    }
    None
}

/// `line` cut to `width` columns: escapes kept, a wide glyph that would cross the edge left out,
/// an open link closed. A line that fits is returned as it is.
pub fn cut_line(line: &str, width: f64) -> String {
    if vlen(line) as f64 <= width {
        return line.to_string();
    }
    let c: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut col = 0.0;
    let mut i = 0;
    let mut link_open = false;
    while i < c.len() {
        if let Some((end, url)) = escape_at(&c, i) {
            out.extend(&c[i..end]);
            if let Some(u) = url {
                link_open = !u.is_empty();
            }
            i = end;
            continue;
        }
        let ch = c[i];
        let cw = char_width(ch) as f64;
        if col + cw > width {
            break;
        }
        out.push(ch);
        col += cw;
        i += 1;
    }
    out + &blank(width - col) + if link_open { CLOSE_LINK } else { "" }
}

/// The bar's own cut: the line cut, its colours reset.
pub fn clip_line(line: &str, width: f64) -> String {
    if vlen(line) as f64 <= width {
        line.to_string()
    } else {
        cut_line(line, width) + RESET
    }
}

/// Exactly `h` lines of exactly `w` columns.
fn normalize(lines: Vec<String>, w: f64, h: f64) -> Vec<String> {
    block(lines, w, h)
        .into_iter()
        .map(|l| {
            let n = vlen(&l) as f64;
            if n == w {
                l
            } else if n < w {
                l + &blank(w - n)
            } else {
                cut_line(&l, w)
            }
        })
        .collect()
}

/// The parameters a node is drawn with: the skin's, with a script's `params` laid over them where
/// they are valid.
fn draw_params<'r>(r: &'r RNode, script: Option<&Value>) -> Cow<'r, Obj> {
    let mut p = Cow::Borrowed(&r.p);
    let Some(Value::Obj(own)) = script.map(|s| s.get("params")) else {
        return p;
    };
    for (k, v) in own.entries() {
        let Some(s) = lookup(&r.kind.schema, k) else {
            continue;
        };
        if is_structural(s.ty) {
            continue;
        }
        if let Some(c) = check_value(s, v) {
            p.to_mut().set(k.clone(), c);
        }
    }
    p
}

/// Structural equality of two values, standing in for the identity the JavaScript compared colours
/// by: two colours that print the same draw the same.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Arr(x), Value::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Obj(x), Value::Obj(y)) => {
            x.len() == y.len()
                && x.entries()
                    .iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a.strict_eq(b),
    }
}

/// The node's colour and background as it is drawn this render: a script's valid `color` and
/// `background` replace the ones the node resolved before the scripts ran. `inherited` is the
/// colour a script gave an ancestor (null when none did): a node that sets no colour of its own
/// takes it, as it would have taken the ancestor's colour from the skin.
fn recoloured(
    r: &RNode,
    script: Option<&Value>,
    params: &Obj,
    inherited: &Value,
) -> (Value, Value) {
    let mut color = r.color.clone();
    let mut background = r.background.clone();
    if !inherited.is_nullish() && r.p.at("color").is_nullish() && !same(inherited, &r.color) {
        color = inherited.clone();
    }
    let Some(Value::Obj(own)) = script.map(|s| s.get("params")) else {
        return (color, background);
    };
    if own.has("color") && !params.at("color").is_nullish() {
        color = params.at("color").clone();
    }
    if own.has("background") && !params.at("background").is_nullish() {
        background = params.at("background").clone();
    }
    (color, background)
}

struct Env<'a, 'c> {
    tree: &'a Tree,
    values: &'a Obj,
    ctx: &'a mut RenderCtx<'c>,
    scripts: &'a Obj,
    lines: &'a Obj,
    /// The colour a script gave an ancestor, or null.
    inherit: Value,
}

fn draw_node(placed: &Placed, parent_surface: Rgb, env: &mut Env) -> Result<Vec<String>, String> {
    let r = &env.tree.nodes[placed.r];
    let script = env.scripts.get(&r.path);
    let params = draw_params(r, script);
    let (color, background) = recoloured(r, script, &params, &env.inherit);
    // The colour this node's children inherit when it is not the one the tree resolved: a script
    // recoloured this node or an ancestor.
    let carry = if same(&color, &r.color) {
        Value::Null
    } else {
        color.clone()
    };
    let surface = if background.truthy() && background.as_str() != Some("none") {
        surface_rgb(&background, parent_surface)
    } else {
        parent_surface
    };
    let restore = bg_esc(surface);
    let lines = if r.kind.container {
        let tree = env.tree;
        let lines_set = env.lines;
        let mut kid_env = Env {
            tree,
            values: env.values,
            ctx: &mut *env.ctx,
            scripts: env.scripts,
            lines: lines_set,
            inherit: carry,
        };
        let mut draw_kid =
            |k: &Placed, on: Option<Rgb>| draw_node(k, on.unwrap_or(surface), &mut kid_env);
        let mut dc = Dc {
            tree,
            params: &params,
            color: &color,
            restore: restore.clone(),
            surface,
            surface_key: surface_key(surface),
            sep: fg_esc(plain_or_text(&color)),
            lines: lines_set,
            script,
            draw_kid: &mut draw_kid,
        };
        containers::draw(r.kind.id, placed, &mut dc)?
    } else {
        let value = if r.mode == Mode::Blank {
            &UNDEFINED
        } else {
            &r.value
        };
        let empty = Value::Obj(Obj::new());
        visuals::draw(Leaf {
            r,
            color: &color,
            value,
            params: &params,
            width: placed.w,
            height: placed.h,
            surface,
            ctx: &mut *env.ctx,
            script: script.unwrap_or(&empty),
            values: env.values,
            ty: r.ty,
        })?
    };
    let mut lines = normalize(lines, placed.w, placed.h);
    if surface != parent_surface && surface_key(surface) != surface_key(parent_surface) {
        let back = bg_esc(parent_surface);
        lines = lines
            .into_iter()
            .map(|l| format!("{restore}{l}{back}"))
            .collect();
    }
    Ok(lines)
}

/// Plain spaces at the end of a line are the terminal's background, so they are left out: a line
/// padded to the terminal's edge could be cut by Claude Code, which counts some glyphs wider than
/// the terminal draws them, and would end in its ellipsis.
fn trim_end(l: &str) -> &str {
    l.trim_end_matches(' ')
}

/// The bar's lines for `fit` in a terminal `width` columns wide. `values` are the session's metric
/// values, `ctx` the render context the visuals read, `scripts` each node's script output by
/// placement path, `lines` the game's own line sets. Err when a node cannot be drawn (the caller
/// falls back to the default skin, as 3.x does when a draw throws).
pub fn draw_fit(
    fit: &Fit,
    width: f64,
    values: &Obj,
    ctx: &mut RenderCtx,
    scripts: &Obj,
    lines: &Obj,
) -> Result<Vec<String>, String> {
    if fit.oversized {
        return Err(OVERSIZED.into());
    }
    let Some(placed) = &fit.placed else {
        return Ok(Vec::new());
    };
    let mut env = Env {
        tree: &fit.tree,
        values,
        ctx,
        scripts,
        lines,
        inherit: Value::Null,
    };
    let out = draw_node(placed, TERM_RGB, &mut env)?;
    if fit.width > width {
        return Ok(out
            .iter()
            .map(|l| clip_line(&format!("{RESET}{l}{RESET}"), width))
            .collect());
    }
    let outer = if fit.fills {
        String::new()
    } else {
        blank(((width - fit.width) / 2.0).floor())
    };
    Ok(out
        .iter()
        .map(|l| format!("{RESET}{outer}{}{RESET}", trim_end(l)))
        .collect())
}
