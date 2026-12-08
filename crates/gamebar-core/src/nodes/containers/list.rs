//! The `list` container: children one after another, horizontally or vertically.
//!
//! The fit calls three functions on a container, each given the children's sizes for this render
//! (None when a child is gone, dropped or collapsed with nothing to show):
//!   measure(r, ctx)          the container's own size
//!   rooms(r, room, ctx)      the room each child has to itself in each dimension; None where
//!                            children share it (the main axis of a list)
//!   place(r, w, h, ctx)      each child's size when the container is drawn at w x h, plus what
//!                            the draw needs to arrange them

use super::share::{Claim, share, sum};
use crate::js::{Obj, Value};
use crate::layout::fit::Placed;
use crate::nodes::paint::blank;
use crate::nodes::{Room, Size, SizeCtx, jmax_all, num, text};
use crate::text::vlen;

/// The children that have a size this render.
pub fn visible(r: usize, ctx: &mut dyn SizeCtx) -> Vec<usize> {
    let kids = ctx.node(r).kids.clone();
    kids.into_iter()
        .filter(|&k| ctx.size(k).is_some())
        .collect()
}

/// `p.gap` plus the separator's width across.
pub fn gap_of(p: &Obj) -> f64 {
    num(p, "gap")
        + if text(p, "direction") == "vertical" {
            0.0
        } else {
            sep_width(p)
        }
}

/// `vlen(p.separator || "")`
fn sep_width(p: &Obj) -> f64 {
    let s = p.at("separator");
    if s.truthy() {
        vlen(&s.to_js_string()) as f64
    } else {
        0.0
    }
}

pub fn measure_list(r: usize, ctx: &mut dyn SizeCtx, p: &Obj) -> Size {
    let vis = visible(r, ctx);
    if vis.is_empty() {
        return Size::ZERO;
    }
    let s: Vec<Size> = vis
        .iter()
        .map(|&k| ctx.size(k).unwrap_or(Size::ZERO))
        .collect();
    let g = (vis.len() as f64 - 1.0) * gap_of(p);
    if text(p, "direction") == "vertical" {
        return Size::new(
            jmax_all(s.iter().map(|x| x.min)),
            jmax_all(s.iter().map(|x| x.nat)),
            jmax_all(s.iter().map(|x| x.max)),
            sum(s.iter().map(|x| x.rows)) + g,
            sum(s.iter().map(|x| x.min_rows)) + g,
        );
    }
    Size::new(
        sum(s.iter().map(|x| x.min)) + g,
        sum(s.iter().map(|x| x.nat)) + g,
        sum(s.iter().map(|x| x.max)) + g,
        jmax_all(s.iter().map(|x| x.rows)),
        jmax_all(s.iter().map(|x| x.min_rows)),
    )
}

/// The end a list loses children from: as written, else the open end, away from its alignment.
pub fn list_cut_end(p: &Obj) -> String {
    match p.at("cut") {
        Value::Undefined | Value::Null => {
            if text(p, "align") == "end" {
                "start".into()
            } else {
                "end".into()
            }
        }
        v => v.to_js_string(),
    }
}

/// A list that stretches its children across stretches itself across its row too, so the boxes
/// beside an anchor's centre are as tall as the bar.
pub fn list_stretches(p: &Obj) -> bool {
    text(p, "cross") == "stretch" && text(p, "direction") != "vertical"
}

pub fn list_rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx, p: &Obj) -> Vec<(usize, Room)> {
    let vertical = text(p, "direction") == "vertical";
    visible(r, ctx)
        .into_iter()
        .map(|k| {
            (
                k,
                if vertical {
                    Room { w: room.w, h: None }
                } else {
                    Room { w: None, h: room.h }
                },
            )
        })
        .collect()
}

pub fn place_list(
    r: usize,
    w: f64,
    h: f64,
    ctx: &mut dyn SizeCtx,
    p: &Obj,
) -> Vec<(usize, f64, f64)> {
    let vis = visible(r, ctx);
    let s: Vec<Size> = vis
        .iter()
        .map(|&k| ctx.size(k).unwrap_or(Size::ZERO))
        .collect();
    let g = (vis.len() as f64 - 1.0).max(0.0) * gap_of(p);
    let vertical = text(p, "direction") == "vertical";
    let stretch = text(p, "cross") == "stretch";
    let across = |x: &Size, room: f64| {
        if stretch {
            room
        } else {
            crate::nodes::jmax(
                crate::nodes::jmin(x.nat, room),
                crate::nodes::jmin(x.min, room),
            )
        }
    };
    let across_rows = |x: &Size, room: f64| {
        if stretch {
            room
        } else {
            crate::nodes::jmax(
                crate::nodes::jmin(x.rows, room),
                crate::nodes::jmin(x.min_rows, room),
            )
        }
    };
    let grows: Vec<f64> = vis.iter().map(|&k| num(&ctx.node(k).p, "grow")).collect();
    if vertical {
        let claims: Vec<Claim> = s
            .iter()
            .enumerate()
            .map(|(i, x)| Claim {
                min: x.min_rows,
                nat: x.rows,
                max: x.rows,
                grow: grows[i],
                step: 1.0,
            })
            .collect();
        let hs = share(&claims, h - g);
        return vis
            .iter()
            .enumerate()
            .map(|(i, &k)| (k, across(&s[i], w), hs[i]))
            .collect();
    }
    let claims: Vec<Claim> = s
        .iter()
        .enumerate()
        .map(|(i, x)| Claim {
            min: x.min,
            nat: x.nat,
            max: x.max,
            grow: grows[i],
            step: x.step,
        })
        .collect();
    let ws = share(&claims, w - g);
    vis.iter()
        .enumerate()
        .map(|(i, &k)| (k, ws[i], across_rows(&s[i], h)))
        .collect()
}

/// Where `n` items of `inner` length sit in `outer`: the room before them and between them.
fn spread(outer: f64, inner: f64, n: usize, align: &str) -> (f64, Vec<f64>) {
    let room = (outer - inner).max(0.0);
    if align == "between" && n > 1 {
        let each = (room / (n as f64 - 1.0)).floor();
        let extra = room - each * (n as f64 - 1.0);
        return (
            0.0,
            (0..n - 1)
                .map(|i| each + if (i as f64) < extra { 1.0 } else { 0.0 })
                .collect(),
        );
    }
    let lead = match align {
        "end" => room,
        "center" => (room / 2.0).floor(),
        _ => 0.0,
    };
    (lead, vec![0.0; n.saturating_sub(1)])
}

fn offset(outer: f64, inner: f64, how: &str) -> f64 {
    match how {
        "end" => outer - inner,
        "center" => ((outer - inner) / 2.0).floor(),
        _ => 0.0,
    }
}

/// A line of a child's drawing, or `undefined` as JavaScript would concatenate it.
pub fn line_at(lines: &[String], i: f64) -> String {
    if i >= 0.0 && (i as usize) < lines.len() && i.fract() == 0.0 {
        lines[i as usize].clone()
    } else {
        "undefined".into()
    }
}

/// Draws a placed list (a box draws its content with it too): `draw_kid` gives a child's lines,
/// `sep` the separator's colour escape and `restore` the escape that sets the surface again after
/// it.
pub fn draw_list(
    pl: &Placed,
    p: &Obj,
    w: f64,
    h: f64,
    sep_esc: &str,
    restore: &str,
    draw_kid: &mut dyn FnMut(&Placed) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    let mut kids: Vec<(&Placed, Vec<String>)> = Vec::new();
    for k in &pl.kids {
        let lines = draw_kid(k)?;
        kids.push((k, lines));
    }
    if kids.is_empty() {
        return Ok((0..crate::nodes::paint::count(h))
            .map(|_| blank(w))
            .collect());
    }
    let gap = num(p, "gap");
    let align = text(p, "align");
    let cross = text(p, "cross");
    if text(p, "direction") == "vertical" {
        let used = kids.iter().map(|(k, _)| k.h).sum::<f64>() + (kids.len() as f64 - 1.0) * gap;
        let (lead, gaps) = spread(h, used, kids.len(), align);
        let mut out: Vec<String> = (0..crate::nodes::paint::count(lead))
            .map(|_| blank(w))
            .collect();
        let n = kids.len();
        for (i, (k, lines)) in kids.iter().enumerate() {
            let left = offset(w, k.w, cross);
            for l in lines {
                out.push(blank(left) + l + &blank(w - k.w - left));
            }
            if i < n - 1 {
                let mut g = 0.0;
                while g < gap + gaps[i] {
                    out.push(blank(w));
                    g += 1.0;
                }
            }
        }
        while (out.len() as f64) < h {
            out.push(blank(w));
        }
        out.truncate(crate::nodes::paint::count(h));
        return Ok(out);
    }
    let separator = p.at("separator");
    let sep_w = sep_width(p);
    let used =
        kids.iter().map(|(k, _)| k.w).sum::<f64>() + (kids.len() as f64 - 1.0) * (gap + sep_w);
    let (lead, gaps) = spread(w, used, kids.len(), align);
    let before = (gap / 2.0).floor();
    let sep = |i: usize| {
        let mid = if sep_w != 0.0 {
            format!("{sep_esc}{}{restore}", separator.to_js_string())
        } else {
            String::new()
        };
        blank(before + (gaps[i] / 2.0).floor())
            + &mid
            + &blank(gap - before + gaps[i] - (gaps[i] / 2.0).floor())
    };
    let n = kids.len();
    let mut out = Vec::new();
    for yi in 0..crate::nodes::paint::count(h) {
        let y = yi as f64;
        let mut s = blank(lead);
        for (i, (k, lines)) in kids.iter().enumerate() {
            let top = offset(h, k.h, cross);
            if y >= top && y < top + k.h {
                s += &line_at(lines, y - top);
            } else {
                s += &blank(k.w);
            }
            if i < n - 1 {
                s += &sep(i);
            }
        }
        out.push(s + &blank(w - lead - used));
    }
    Ok(out)
}

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let p = ctx.node(r).p.clone();
    measure_list(r, ctx, &p)
}
