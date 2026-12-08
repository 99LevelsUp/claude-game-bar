//! The `box` container: a list that draws its own title, fill and border.
//!
//! What the decoration costs, and the order it is given up in:
//!   level 0  as written
//!   level 1  padding 0
//!   level 2  a border becomes a fill in the border's colour
//!   level 3  no title row
//! A level that changes nothing for this box is skipped (`deco_levels`).

use super::Dc;
use super::list::{draw_list, list_rooms, measure_list, place_list};
use crate::ansi::BOLD;
use crate::js::{Obj, Value};
use crate::layout::fit::{Extra, Placed};
use crate::nodes::lines::line_set;
use crate::nodes::paint::{Rgb, bg_esc, blank, fg_esc, fit_text, plain_or_text, repeat, rgb_of};
use crate::nodes::{Room, Size, SizeCtx, jmax, num};
use crate::text::vlen;

const BOLD_OFF: &str = "\x1b[22m";
const RESET_FG: &str = "\x1b[39m";

fn bordered(b: &Value) -> bool {
    b.truthy() && b.as_str() != Some("none")
}

/// The box's look at a decoration level.
#[derive(Clone, Debug)]
pub struct Decoration {
    pub padding: f64,
    pub border: Value,
    pub fill: Value,
    pub title: Value,
    pub framed: bool,
    pub cols: f64,
    pub rows: f64,
    pub title_width: f64,
}

/// The box's look at decoration `level`.
pub fn decoration(p: &Obj, level: f64) -> Decoration {
    let padding = if level >= 1.0 { 0.0 } else { num(p, "padding") };
    let border = if level >= 2.0 || !bordered(p.at("border")) {
        Value::str("none")
    } else {
        p.at("border").clone()
    };
    let fill = if level >= 2.0 && bordered(p.at("border")) {
        // `p.border_color || p.fill`
        if p.at("border_color").truthy() {
            p.at("border_color").clone()
        } else {
            p.at("fill").clone()
        }
    } else {
        p.at("fill").clone()
    };
    let title = if level >= 3.0 {
        Value::str("")
    } else {
        p.at("title").clone()
    };
    let framed = border.as_str() != Some("none");
    let title_width = if title.truthy() {
        vlen(&title.to_js_string()) as f64 + if framed { 4.0 } else { 2.0 * padding }
    } else {
        0.0
    };
    Decoration {
        cols: 2.0 * padding + if framed { 2.0 } else { 0.0 },
        rows: if framed {
            2.0
        } else if title.truthy() {
            1.0
        } else {
            0.0
        },
        padding,
        border,
        fill,
        title,
        framed,
        title_width,
    }
}

/// The decoration levels that change something for this box, from as written to the plainest.
pub fn deco_levels(p: &Obj) -> Vec<f64> {
    let mut levels = vec![0.0];
    if num(p, "padding") > 0.0 {
        levels.push(1.0);
    }
    if bordered(p.at("border")) {
        levels.push(2.0);
    }
    if p.at("title").truthy() {
        levels.push(3.0);
    }
    levels
}

fn inner(room: Room, d: &Decoration) -> Room {
    Room {
        w: room.w.map(|w| w - d.cols),
        h: room.h.map(|h| h - d.rows),
    }
}

pub fn measure_box(r: usize, ctx: &mut dyn SizeCtx, level: f64) -> Size {
    let p = ctx.node(r).p.clone();
    let d = decoration(&p, level);
    let c = measure_list(r, ctx, &p);
    Size::new(
        jmax(c.min + d.cols, d.title_width),
        jmax(c.nat + d.cols, d.title_width),
        jmax(c.max + d.cols, d.title_width),
        c.rows + d.rows,
        c.min_rows + d.rows,
    )
}

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let level = ctx.node(r).deco;
    measure_box(r, ctx, level)
}

pub fn floor(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let levels = deco_levels(&ctx.node(r).p);
    let top = crate::nodes::jmax_all(levels);
    measure_box(r, ctx, top)
}

pub fn rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    let node = ctx.node(r);
    let p = node.p.clone();
    let d = decoration(&p, node.deco);
    list_rooms(r, inner(room, &d), ctx, &p)
}

pub fn place(r: usize, w: f64, h: f64, ctx: &mut dyn SizeCtx) -> (Vec<(usize, f64, f64)>, Extra) {
    let node = ctx.node(r);
    let p = node.p.clone();
    let d = decoration(&p, node.deco);
    let kids = place_list(r, (w - d.cols).max(0.0), (h - d.rows).max(0.0), ctx, &p);
    (kids, Extra::Box(d))
}

pub fn draw(pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    let Extra::Box(d) = &pl.extra else {
        return Err("a box was placed without its decoration".into());
    };
    let (w, h) = (pl.w, pl.h);
    let p = dc.params;
    let fill: Option<Rgb> = if d.fill.truthy() && d.fill.as_str() != Some("none") {
        rgb_of(&d.fill)
    } else {
        None
    };
    let on = fill.map(bg_esc).unwrap_or_default();
    let off = if fill.is_some() {
        dc.restore.clone()
    } else {
        String::new()
    };
    let inner_w = (w - d.cols).max(0.0);
    let inner_h = (h - d.rows).max(0.0);
    // The content is drawn on the fill: a child that sets the same background then does not reset
    // it to the terminal's at its end, which left the box's right padding unfilled.
    let content = {
        let restore = match fill {
            Some(f) => bg_esc(f),
            None => dc.restore.clone(),
        };
        let draw_kid = &mut *dc.draw_kid;
        let mut kid = |k: &Placed| draw_kid(k, fill);
        draw_list(pl, p, inner_w, inner_h, &dc.sep, &restore, &mut kid)?
    };
    let side = blank(d.padding);
    let title_rgb = rgb_of(p.at("title_color")).unwrap_or_else(|| plain_or_text(dc.color));
    let title = d.title.to_js_string();
    let title_align = p.at("title_align").as_str().unwrap_or("");
    let mut lines = Vec::new();
    if d.framed {
        let set = line_set(&d.border, dc.lines)
            .or_else(|| line_set(&Value::str("light"), &Obj::new()))
            .unwrap_or_default();
        let ch = |i: usize| set.get(i).cloned().unwrap_or_else(|| "undefined".into());
        let ink = fg_esc(rgb_of(p.at("border_color")).unwrap_or_else(|| plain_or_text(dc.color)));
        let across = w - 2.0;
        let top = if d.title.truthy() {
            let t = format!(" {title} ");
            let room = (across - vlen(&t) as f64).max(0.0);
            let lead = match title_align {
                "start" => room.min(1.0),
                "end" => (room - 1.0).max(0.0),
                _ => (room / 2.0).floor(),
            };
            format!(
                "{ink}{}{}{BOLD}{}{t}{BOLD_OFF}{ink}{}{}",
                ch(0),
                repeat(&ch(1), lead)?,
                fg_esc(title_rgb),
                repeat(&ch(1), room - lead)?,
                ch(3)
            )
        } else {
            format!("{ink}{}{}{}", ch(0), repeat(&ch(1), across)?, ch(3))
        };
        lines.push(format!("{on}{top}{RESET_FG}{off}"));
        for l in &content {
            lines.push(format!(
                "{on}{ink}{}{RESET_FG}{side}{l}{side}{ink}{}{RESET_FG}{off}",
                ch(4),
                ch(4)
            ));
        }
        lines.push(format!(
            "{on}{ink}{}{}{}{RESET_FG}{off}",
            ch(8),
            repeat(&ch(1), across)?,
            ch(10)
        ));
    } else {
        if d.title.truthy() {
            lines.push(format!(
                "{on}{BOLD}{}{side}{}{side}{BOLD_OFF}{RESET_FG}{off}",
                fg_esc(title_rgb),
                fit_text(&title, inner_w, title_align, 0.0, "clip")
            ));
        }
        for l in &content {
            lines.push(format!("{on}{side}{l}{side}{off}"));
        }
    }
    while (lines.len() as f64) < h {
        lines.push(format!("{on}{}{off}", blank(w)));
    }
    lines.truncate(crate::nodes::paint::count(h));
    Ok(lines)
}
