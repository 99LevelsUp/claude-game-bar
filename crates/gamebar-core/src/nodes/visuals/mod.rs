//! The chrome leaves and the metric visuals.

pub mod bar;
pub mod chat;
pub mod columns;
pub mod common;
pub mod label;
pub mod meter;
pub mod number;
pub mod scroll;
pub mod sparkline;
pub mod sprite;
pub mod state;
pub mod text;

use crate::js::{Obj, Value};
use crate::nodes::paint::Rgb;
use crate::nodes::{FitEnv, KindId, RenderCtx, Size};
use crate::skin::resolve::RNode;

/// What a leaf draws with.
pub struct Leaf<'a, 'c> {
    pub r: &'a RNode,
    /// The node's colour as drawn (a script may have recoloured it or an ancestor).
    pub color: &'a Value,
    /// The value, undefined when the node keeps its place blank.
    pub value: &'a Value,
    /// The parameters it is drawn with: the skin's, with a script's laid over them.
    pub params: &'a Obj,
    pub width: f64,
    pub height: f64,
    pub surface: Rgb,
    pub ctx: &'a mut RenderCtx<'c>,
    /// What the node's script returned this render (`{}` when nothing).
    pub script: &'a Value,
    /// The session's metric values.
    pub values: &'a Obj,
    /// The semantic type of the bound metric.
    pub ty: Option<&'static str>,
}

/// A leaf's size from its parameters and its value's type.
pub fn size(r: &RNode, env: &mut FitEnv) -> Size {
    match r.kind.id {
        KindId::Label => label::size(r),
        KindId::Text => text::size(r),
        KindId::Number => number::size(r),
        KindId::Bar => bar::size(r),
        KindId::Meter => meter::size(r),
        KindId::State => state::size(r),
        KindId::Sparkline => sparkline::size(r),
        KindId::Columns => columns::size(r),
        KindId::Scroll => scroll::size(r),
        KindId::Chat => chat::size(),
        KindId::Sprite => sprite::size(r, env),
        _ => Size::new(0.0, 0.0, 0.0, 1.0, 1.0),
    }
}

/// A leaf's `height` lines of exactly `width` columns.
pub fn draw(leaf: Leaf) -> Result<Vec<String>, String> {
    Ok(match leaf.r.kind.id {
        KindId::Label => label::draw(leaf),
        KindId::Text => text::draw(leaf),
        KindId::Number => number::draw(leaf),
        KindId::Bar => bar::draw(leaf),
        KindId::Meter => meter::draw(leaf),
        KindId::State => state::draw(leaf),
        KindId::Sparkline => sparkline::draw(leaf),
        KindId::Columns => columns::draw(leaf),
        KindId::Scroll => scroll::draw(leaf),
        KindId::Chat => chat::draw(leaf),
        KindId::Sprite => sprite::draw(leaf),
        _ => Vec::new(),
    })
}
