//! The containers: anchor, list, box, grid, layers and switch, and what the fit and the draw call
//! on them.

pub mod anchor;
pub mod boxes;
pub mod grid;
pub mod layers;
pub mod list;
pub mod params;
pub mod share;
pub mod switch;

use crate::js::{Obj, Value};
use crate::layout::fit::{Extra, Placed};
use crate::nodes::paint::Rgb;
use crate::nodes::{KindId, Room, Size, SizeCtx};
use crate::skin::resolve::Tree;

/// Draws a child's lines on a surface (the container's when None).
pub type DrawKid<'a> = dyn FnMut(&Placed, Option<Rgb>) -> Result<Vec<String>, String> + 'a;

/// What a container draws with.
pub struct Dc<'a> {
    pub tree: &'a Tree,
    /// The parameters it is drawn with: the skin's, with a script's laid over them.
    pub params: &'a Obj,
    /// Its colour as drawn (a script may have recoloured it or an ancestor).
    pub color: &'a Value,
    /// The escape that sets its surface again.
    pub restore: String,
    pub surface: Rgb,
    /// `surface.join(";")`
    pub surface_key: String,
    /// The separator's colour escape.
    pub sep: String,
    /// The game's own line sets.
    pub lines: &'a Obj,
    /// What the node's script returned this render, if anything.
    pub script: Option<&'a Value>,
    /// A child's lines, drawn on `on` (the container's surface when None).
    pub draw_kid: &'a mut DrawKid<'a>,
}

pub fn measure(id: KindId, r: usize, ctx: &mut dyn SizeCtx) -> Size {
    match id {
        KindId::Anchor => anchor::measure(r, ctx),
        KindId::List => list::measure(r, ctx),
        KindId::Box => boxes::measure(r, ctx),
        KindId::Grid => grid::measure(r, ctx),
        KindId::Layers => layers::measure(r, ctx),
        KindId::Switch => switch::measure(r, ctx),
        _ => Size::ZERO,
    }
}

/// The size with everything it can give up given up, for a kind that has its own (a box at its
/// plainest); None for the others, which are floored by their measure.
pub fn floor(id: KindId, r: usize, ctx: &mut dyn SizeCtx) -> Option<Size> {
    match id {
        KindId::Box => Some(boxes::floor(r, ctx)),
        _ => None,
    }
}

pub fn rooms(id: KindId, r: usize, room: Room, ctx: &mut dyn SizeCtx) -> Vec<(usize, Room)> {
    match id {
        KindId::Anchor => anchor::rooms(r, room, ctx),
        KindId::List => {
            let p = ctx.node(r).p.clone();
            list::list_rooms(r, room, ctx, &p)
        }
        KindId::Box => boxes::rooms(r, room, ctx),
        KindId::Grid => grid::rooms(r, room, ctx),
        KindId::Layers => layers::rooms(r, room, ctx),
        KindId::Switch => switch::rooms(r, room, ctx),
        _ => Vec::new(),
    }
}

pub fn place(
    id: KindId,
    r: usize,
    w: f64,
    h: f64,
    ctx: &mut dyn SizeCtx,
) -> (Vec<(usize, f64, f64)>, Extra) {
    match id {
        KindId::Anchor => anchor::place(r, w, h, ctx),
        KindId::List => {
            let p = ctx.node(r).p.clone();
            (list::place_list(r, w, h, ctx, &p), Extra::None)
        }
        KindId::Box => boxes::place(r, w, h, ctx),
        KindId::Grid => grid::place(r, w, h, ctx),
        KindId::Layers => layers::place(r, w, h, ctx),
        KindId::Switch => switch::place(r, w, h, ctx),
        _ => (Vec::new(), Extra::None),
    }
}

pub fn draw(id: KindId, pl: &Placed, dc: &mut Dc) -> Result<Vec<String>, String> {
    match id {
        KindId::Anchor => anchor::draw(pl, dc),
        KindId::List => {
            let (w, h) = (pl.w, pl.h);
            let params = dc.params;
            let sep = dc.sep.clone();
            let restore = dc.restore.clone();
            let draw_kid = &mut *dc.draw_kid;
            let mut kid = |k: &Placed| draw_kid(k, None);
            list::draw_list(pl, params, w, h, &sep, &restore, &mut kid)
        }
        KindId::Box => boxes::draw(pl, dc),
        KindId::Grid => grid::draw(pl, dc),
        KindId::Layers => layers::draw(pl, dc),
        KindId::Switch => switch::draw(pl, dc),
        _ => Ok(Vec::new()),
    }
}
