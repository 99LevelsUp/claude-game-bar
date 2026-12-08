//! The `switch` container: alternatives by a selection criterion. It draws one case, the first
//! whose condition holds and whose node fits; the fit chooses it and keeps the choice in
//! `case_idx`. Its size is the chosen case's.

use super::Dc;
use crate::layout::fit::{Extra, Placed};
use crate::nodes::paint::{blank, count};
use crate::nodes::{Room, Size, SizeCtx};
use crate::skin::resolve::RNode;

/// The case a switch draws, or None when it has none.
pub fn active_case(r: &RNode) -> Option<usize> {
    if r.cases.is_empty() {
        return None;
    }
    Some(r.cases[r.case_idx.min(r.cases.len() - 1)].r)
}

pub fn measure(r: usize, ctx: &mut dyn SizeCtx) -> Size {
    match active_case(ctx.node(r)) {
        Some(a) => ctx.size(a).unwrap_or(Size::ZERO),
        None => Size::ZERO,
    }
}

pub fn rooms(r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    match active_case(ctx.node(r)) {
        Some(a) if ctx.size(a).is_some() => vec![(a, room)],
        _ => Vec::new(),
    }
}

pub fn place(r: usize, w: f64, h: f64, ctx: &mut dyn SizeCtx) -> (Vec<(usize, f64, f64)>, Extra) {
    let kids = match active_case(ctx.node(r)) {
        Some(a) if ctx.size(a).is_some() => vec![(a, w, h)],
        _ => Vec::new(),
    };
    (kids, Extra::None)
}

pub fn draw(pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    match pl.kids.first() {
        None => Ok((0..count(pl.h)).map(|_| blank(pl.w)).collect()),
        Some(k) => (dc.draw_kid)(k, None),
    }
}
