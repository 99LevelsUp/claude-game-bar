//! The `layers` container: children drawn over each other, each placed in the area by its
//! `place`. It is as large as its largest child.

use super::Dc;
use super::grid::place_align;
use super::list::visible;
use crate::layout::fit::{Extra, Placed};
use crate::nodes::cells::{overlay, parse_cells, serialize_cells};
use crate::nodes::paint::count;
use crate::nodes::{Room, Size, SizeCtx, jmax, jmax_all, jmin};

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    let vis = visible(r, ctx);
    let s: Vec<Size> = vis
        .iter()
        .map(|&k| ctx.size(k).unwrap_or(Size::ZERO))
        .collect();
    if s.is_empty() {
        return Size::ZERO;
    }
    Size::new(
        jmax_all(s.iter().map(|x| x.min)),
        jmax_all(s.iter().map(|x| x.nat)),
        jmax_all(s.iter().map(|x| x.max)),
        jmax_all(s.iter().map(|x| x.rows)),
        jmax_all(s.iter().map(|x| x.min_rows)),
    )
}

pub fn rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    visible(r, ctx).into_iter().map(|k| (k, room)).collect()
}

pub fn place(r: usize, w: f64, h: f64, ctx: &mut dyn SizeCtx) -> (Vec<(usize, f64, f64)>, Extra) {
    let vis = visible(r, ctx);
    let kids = vis
        .into_iter()
        .map(|k| {
            let s = ctx.size(k).unwrap_or(Size::ZERO);
            (
                k,
                jmax(jmin(s.nat, w), jmin(s.min, w)),
                jmax(jmin(s.rows, h), jmin(s.min_rows, h)),
            )
        })
        .collect();
    (kids, Extra::None)
}

/// Pictures below, glyphs above: pictures (sprites) are laid first, in their order, then every
/// other layer in its order. A glyph keeps the background of what is under it.
pub fn draw(pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    let (w, h) = (pl.w, pl.h);
    let key = dc.surface_key.clone();
    let mut area: Vec<_> = (0..count(h))
        .map(|_| parse_cells(&" ".repeat(count(w)), Some(&key)))
        .collect();
    let pixels = |k: &&Placed| dc.tree.nodes[k.r].kind.pixels;
    let mut order: Vec<&Placed> = pl.kids.iter().filter(pixels).collect();
    order.extend(pl.kids.iter().filter(|k| !pixels(k)));
    for k in order {
        let lines = (dc.draw_kid)(k, None)?;
        let place = dc.tree.nodes[k.r].p.at("place");
        let place = if place.truthy() {
            place.to_js_string()
        } else {
            "center".into()
        };
        let (ha, va) = place_align(&place);
        let x = match ha {
            "end" => w - k.w,
            "center" => ((w - k.w) / 2.0).floor(),
            _ => 0.0,
        };
        let y0 = match va {
            "end" => h - k.h,
            "center" => ((h - k.h) / 2.0).floor(),
            _ => 0.0,
        };
        for (j, l) in lines.iter().enumerate() {
            let row = y0 + j as f64;
            if row >= 0.0 && (row as usize) < area.len() && row.fract() == 0.0 {
                let upper = parse_cells(l, Some(&key));
                overlay(&mut area[row as usize], &upper, x);
            }
        }
    }
    Ok(area
        .iter()
        .map(|cells| serialize_cells(cells, &dc.restore))
        .collect())
}
