//! The `anchor` container: nine places around a centre. It always takes the whole width its
//! parent gives it.
//!
//! Columns: the centre column is as wide as its widest place. Under balance = "mirror" both side
//! columns are equally wide, (W - centre) / 2, the odd column going to the right, so the centre is
//! exactly in the middle. Under "free" each side takes what it needs. The centre keeps its natural
//! width until the sides have given all they can; only then (`centre_gives`, set by the fit) does it
//! shrink to make room for them.
//! Rows: each row of places is as tall as its tallest place.

use super::Dc;
use super::list::line_at;
use super::share::{Claim, share, sum};
use crate::layout::fit::{Extra, Placed};
use crate::nodes::paint::{blank, block, count};
use crate::nodes::{Room, Size, SizeCtx, jmax, jmax_all, jmin, text};

pub const COLUMNS: [[&str; 3]; 3] = [
    ["top_left", "left", "bottom_left"],
    ["top", "center", "bottom"],
    ["top_right", "right", "bottom_right"],
];
pub const TRACKS: [[&str; 3]; 3] = [
    ["top_left", "top", "top_right"],
    ["left", "center", "right"],
    ["bottom_left", "bottom", "bottom_right"],
];

fn column_of(place: &str) -> usize {
    COLUMNS.iter().position(|c| c.contains(&place)).unwrap_or(0)
}

fn place_node(ctx: &dyn SizeCtx, r: usize, place: &str) -> Option<usize> {
    ctx.node(r)
        .places
        .iter()
        .find(|(n, _)| n == place)
        .map(|(_, k)| *k)
}

fn size_of(r: usize, place: &str, ctx: &mut dyn SizeCtx) -> Option<Size> {
    let k = place_node(ctx, r, place)?;
    ctx.size(k)
}

#[derive(Clone, Copy)]
struct Col {
    min: f64,
    nat: f64,
}
#[derive(Clone, Copy)]
struct Track {
    rows: f64,
    min_rows: f64,
}

/// The three columns' and three tracks' sizes from their places.
fn tracks(r: usize, ctx: &mut dyn SizeCtx) -> ([Col; 3], [Track; 3]) {
    let mut cols = [Col { min: 0.0, nat: 0.0 }; 3];
    for (i, places) in COLUMNS.iter().enumerate() {
        let s: Vec<Size> = places.iter().filter_map(|pl| size_of(r, pl, ctx)).collect();
        if !s.is_empty() {
            cols[i] = Col {
                min: jmax_all(s.iter().map(|x| x.min)),
                nat: jmax_all(s.iter().map(|x| x.nat)),
            };
        }
    }
    let mut rows = [Track {
        rows: 0.0,
        min_rows: 0.0,
    }; 3];
    for (i, places) in TRACKS.iter().enumerate() {
        let s: Vec<Size> = places.iter().filter_map(|pl| size_of(r, pl, ctx)).collect();
        if !s.is_empty() {
            rows[i] = Track {
                rows: jmax_all(s.iter().map(|x| x.rows)),
                min_rows: jmax_all(s.iter().map(|x| x.min_rows)),
            };
        }
    }
    (cols, rows)
}

/// The widths of the three columns at width `w`.
pub fn column_widths(r: usize, w: f64, ctx: &mut dyn SizeCtx) -> Vec<f64> {
    let ([l, c, rt], _) = tracks(r, ctx);
    let node = ctx.node(r);
    if text(&node.p, "balance") == "free" {
        let claims: Vec<Claim> = [l, c, rt]
            .iter()
            .map(|x| Claim {
                min: x.min,
                nat: x.nat,
                max: f64::INFINITY,
                grow: 0.0,
                step: 0.0,
            })
            .collect();
        return share(&claims, w);
    }
    let mut cw = jmin(c.nat, w);
    if node.centre_gives {
        cw = jmax(c.min, jmin(cw, w - 2.0 * jmax(l.min, rt.min)));
    }
    cw = jmax(0.0, jmin(cw, w));
    let left = ((w - cw) / 2.0).floor();
    vec![jmax(0.0, left), cw, jmax(0.0, w - cw - left)]
}

fn track_heights(r: usize, h: f64, ctx: &mut dyn SizeCtx) -> Vec<f64> {
    let (_, rows) = tracks(r, ctx);
    let claims: Vec<Claim> = rows
        .iter()
        .map(|x| Claim {
            min: x.min_rows,
            nat: x.rows,
            max: x.rows,
            grow: 0.0,
            step: 0.0,
        })
        .collect();
    share(&claims, h)
}

/// The children the anchor keeps centred: its centre column's places.
pub fn centre(r: usize, ctx: &dyn SizeCtx) -> Vec<usize> {
    COLUMNS[1]
        .iter()
        .filter_map(|pl| place_node(ctx, r, pl))
        .collect()
}

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let ([l, c, rt], rows) = tracks(r, ctx);
    let mirror = text(&ctx.node(r).p, "balance") != "free";
    // Mirrored, each side gets half of what the centre leaves, the odd column going to the right:
    // the left needs twice its width, the right one column less than twice its own.
    let sides = |a: f64, b: f64| jmax(jmax(2.0 * a, 2.0 * b - 1.0), 0.0);
    let min = if mirror {
        c.min + sides(l.min, rt.min)
    } else {
        l.min + c.min + rt.min
    };
    let nat = if mirror {
        c.nat + sides(l.nat, rt.nat)
    } else {
        l.nat + c.nat + rt.nat
    };
    let places: Vec<usize> = ctx.node(r).places.iter().map(|(_, k)| *k).collect();
    if !places.iter().any(|&k| ctx.size(k).is_some()) {
        return Size::ZERO;
    }
    Size::new(
        min,
        nat,
        f64::INFINITY,
        sum(rows.iter().map(|x| x.rows)),
        sum(rows.iter().map(|x| x.min_rows)),
    )
}

pub fn rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    let widths: Vec<Option<f64>> = match room.w {
        None => vec![None, None, None],
        Some(w) => column_widths(r, w, ctx).into_iter().map(Some).collect(),
    };
    let (_, rows) = tracks(r, ctx);
    let mut out = Vec::new();
    for (t, places) in TRACKS.iter().enumerate() {
        let others = sum(rows
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != t)
            .map(|(_, x)| x.min_rows));
        let h = room.h.map(|h| h - others);
        for pl in places {
            if let Some(k) = place_node(ctx, r, pl)
                && ctx.size(k).is_some()
            {
                out.push((
                    k,
                    Room {
                        w: widths[column_of(pl)],
                        h,
                    },
                ));
            }
        }
    }
    out
}

pub fn place(r: usize, w: f64, h: f64, ctx: &mut dyn SizeCtx) -> (Vec<(usize, f64, f64)>, Extra) {
    let widths = column_widths(r, w, ctx);
    let heights = track_heights(r, h, ctx);
    let mut kids = Vec::new();
    for (t, places) in TRACKS.iter().enumerate() {
        for pl in places {
            let Some(k) = place_node(ctx, r, pl) else {
                continue;
            };
            let Some(s) = ctx.size(k) else { continue };
            let ci = column_of(pl);
            let (cw, th) = (widths[ci], heights[t]);
            let kn = ctx.node(k);
            let grow = kn.p.at("grow").to_number();
            let kw = if grow > 0.0 {
                jmax(s.min, jmin(cw, s.max))
            } else {
                jmax(jmin(s.nat, cw), jmin(s.min, cw))
            };
            let stretch = kn.kind.stretches_across(&kn.p);
            let kh = if stretch {
                th
            } else {
                jmax(jmin(s.rows, th), jmin(s.min_rows, th))
            };
            kids.push((k, kw, kh));
        }
    }
    (kids, Extra::Anchor { widths, heights })
}

pub fn draw(pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    let Extra::Anchor { widths, heights } = &pl.extra else {
        return Err("an anchor was placed without its columns".into());
    };
    let r = &dc.tree.nodes[pl.r];
    let p = dc.params;
    let out = p.at("gravity").as_str().unwrap_or("in") == "out" && p.at("gravity").truthy();
    // Where content sits in its place: toward the centre (in) or the edges (out).
    let h_align = |ci: usize, name: &str| -> String {
        if let Some(s) = p.at("place_align").get(name).as_str() {
            return s.to_string();
        }
        if ci == 1 {
            return "center".into();
        }
        if (ci == 0) != out { "end" } else { "start" }.into()
    };
    let v_align = |t: usize| -> &'static str {
        if t == 1 {
            "center"
        } else if (t == 0) != out {
            "end"
        } else {
            "start"
        }
    };
    let mut cells: Vec<(String, &Placed, Vec<String>)> = Vec::new();
    for k in &pl.kids {
        let name = r
            .places
            .iter()
            .find(|(_, idx)| *idx == k.r)
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "undefined".into());
        let lines = (dc.draw_kid)(k, None)?;
        // A later place of the same name replaces an earlier one, as `cells[name] = ...` does.
        cells.retain(|(n, _, _)| *n != name);
        cells.push((name, k, lines));
    }
    let mut lines = Vec::new();
    for (t, places) in TRACKS.iter().enumerate() {
        let th = heights[t];
        for yi in 0..count(th) {
            let y = yi as f64;
            let mut s = String::new();
            for (ci, name) in places.iter().enumerate() {
                let cw = widths[ci];
                let Some((_, k, klines)) = cells.iter().find(|(n, _, _)| n == name) else {
                    s += &blank(cw);
                    continue;
                };
                let va = v_align(t);
                let ha = h_align(ci, name);
                let top = match va {
                    "end" => th - k.h,
                    "center" => ((th - k.h) / 2.0).floor(),
                    _ => 0.0,
                };
                let left = match ha.as_str() {
                    "end" => cw - k.w,
                    "center" => ((cw - k.w) / 2.0).floor(),
                    _ => 0.0,
                };
                let body = if y >= top && y < top + k.h {
                    line_at(klines, y - top)
                } else {
                    blank(k.w)
                };
                s += &blank(left);
                s += &body;
                s += &blank(cw - k.w - left);
            }
            lines.push(s);
        }
    }
    Ok(block(lines, pl.w, pl.h))
}
