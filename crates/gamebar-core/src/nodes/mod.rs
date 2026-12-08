//! The node kinds of the skin format: the containers, the chrome leaves and the metric visuals. A
//! skin names a node's kind and the descriptor says everything about it. Games and skins only
//! choose from this set.
//!
//! A container holds "children" (in order), "places" (named) or "cases" (alternatives, one drawn at
//! a time; the loader turns its `children` into cases, and the fit chooses one). A leaf accepts the
//! semantic types it can draw and reports its size from its parameters and its value's type.
//!
//! Optional abilities, for what only some kinds do; the engine names no kind, it asks for these:
//!   fills                the node takes the whole width by itself (the anchor)
//!   floor                its size with everything it can give up given up (a box at its
//!                        plainest); without it, the measure
//!   deco_levels          the decoration levels the fit may step it down through (a box)
//!   cut_end              the end its children are cut from when they do not fit
//!   column               whether its children stand one above another
//!   centre               the children it keeps centred (the anchor)
//!   centre_may_give      whether its centre may then give up room as well (a mirrored anchor)
//!   stretches_across     whether it stretches across a row its container offers (a list across)
//!   pixels               a leaf drawn as a picture, under every glyph layer of a layers node
//!   surface              the background its children are drawn on (a box's fill)
//!   libraries            the conversation libraries the script pass runs for it (the chat)
//!
//! Kinds the format specifies but 3.0.0 does not build are known by name, so a skin that uses one
//! is told the kind is not available in this version, not that it is unknown.

pub mod cells;
pub mod containers;
pub mod lines;
pub mod paint;
pub mod schema;
pub mod visuals;

use std::sync::LazyLock;

use crate::host::Host;
use crate::js::{Obj, Value};
use crate::skin::resolve::RNode;
use schema::{RESERVED_KINDS, SHARED, Schema, merge};

/// Which kind a node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindId {
    Anchor,
    List,
    Box,
    Grid,
    Layers,
    Switch,
    Label,
    Text,
    Number,
    Bar,
    Meter,
    State,
    Sparkline,
    Columns,
    Scroll,
    Chat,
    Sprite,
}

/// What a container holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// A leaf holds nothing.
    Nothing,
    Children,
    Places,
    Cases,
}

impl std::fmt::Debug for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Kind({})", self.name)
    }
}

/// A node kind's descriptor.
pub struct Kind {
    pub id: KindId,
    pub name: &'static str,
    pub container: bool,
    pub holds: Holds,
    /// The semantic types a leaf can draw; None for a container.
    pub accepts: Option<&'static [&'static str]>,
    /// The kind's own parameters.
    pub params: Schema,
    /// The shared settings with the kind's own parameters laid over them (`{ ...SHARED,
    /// ...desc.params }`), in that order.
    pub schema: Schema,
    pub fills: bool,
    pub pixels: bool,
}

fn kind(
    id: KindId,
    name: &'static str,
    holds: Holds,
    accepts: Option<&'static [&'static str]>,
    params: Schema,
) -> Kind {
    Kind {
        id,
        name,
        container: holds != Holds::Nothing,
        holds,
        accepts,
        schema: merge(&SHARED, &params),
        params,
        fills: id == KindId::Anchor,
        pixels: id == KindId::Sprite,
    }
}

/// Every kind: the containers, then the leaves.
pub static KINDS: LazyLock<Vec<Kind>> = LazyLock::new(|| {
    use containers::params as cp;
    use visuals as v;
    vec![
        kind(
            KindId::Anchor,
            "anchor",
            Holds::Places,
            None,
            cp::anchor_params(),
        ),
        kind(
            KindId::List,
            "list",
            Holds::Children,
            None,
            cp::list_params(),
        ),
        kind(KindId::Box, "box", Holds::Children, None, cp::box_params()),
        kind(
            KindId::Grid,
            "grid",
            Holds::Children,
            None,
            cp::grid_params(),
        ),
        kind(
            KindId::Layers,
            "layers",
            Holds::Children,
            None,
            cp::layers_params(),
        ),
        kind(
            KindId::Switch,
            "switch",
            Holds::Cases,
            None,
            cp::switch_params(),
        ),
        kind(
            KindId::Label,
            "label",
            Holds::Nothing,
            Some(&[]),
            v::label::params(),
        ),
        kind(
            KindId::Text,
            "text",
            Holds::Nothing,
            Some(&v::text::ACCEPTS),
            v::text::params(),
        ),
        kind(
            KindId::Number,
            "number",
            Holds::Nothing,
            Some(&v::number::ACCEPTS),
            v::number::params(),
        ),
        kind(
            KindId::Bar,
            "bar",
            Holds::Nothing,
            Some(&["percent"]),
            v::bar::params(),
        ),
        kind(
            KindId::Meter,
            "meter",
            Holds::Nothing,
            Some(&["percent"]),
            v::meter::params(),
        ),
        kind(
            KindId::State,
            "state",
            Holds::Nothing,
            Some(&v::state::ACCEPTS),
            v::state::params(),
        ),
        kind(
            KindId::Sparkline,
            "sparkline",
            Holds::Nothing,
            Some(&["series"]),
            v::sparkline::params(),
        ),
        kind(
            KindId::Columns,
            "columns",
            Holds::Nothing,
            Some(&["channels", "series"]),
            v::columns::params(),
        ),
        kind(
            KindId::Scroll,
            "scroll",
            Holds::Nothing,
            Some(&["items"]),
            v::scroll::params(),
        ),
        kind(
            KindId::Chat,
            "chat",
            Holds::Nothing,
            Some(&["conversation"]),
            v::chat::params(),
        ),
        kind(
            KindId::Sprite,
            "sprite",
            Holds::Nothing,
            Some(&v::common::ANY_TYPE),
            v::sprite::params(),
        ),
    ]
});

/// The descriptor of a node kind, or None.
pub fn kind_of(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name == name)
}

/// The descriptor of a kind by id.
pub fn kind_by_id(id: KindId) -> &'static Kind {
    KINDS
        .iter()
        .find(|k| k.id == id)
        .expect("every kind is listed")
}

pub fn is_reserved_kind(name: &str) -> bool {
    RESERVED_KINDS.contains(&name)
}

impl Kind {
    /// The background its children are drawn on, or None (a box's fill).
    pub fn surface(&self, p: &Obj) -> Option<Value> {
        if self.id != KindId::Box {
            return None;
        }
        let fill = p.at("fill");
        if fill.truthy() && fill.as_str() != Some("none") {
            Some(fill.clone())
        } else {
            None
        }
    }

    /// The decoration levels the fit may step the node through (a box).
    pub fn deco_levels(&self, p: &Obj) -> Option<Vec<f64>> {
        (self.id == KindId::Box).then(|| containers::boxes::deco_levels(p))
    }

    /// The end its children are cut from when they do not fit.
    pub fn cut_end(&self, p: &Obj) -> Option<String> {
        match self.id {
            KindId::List | KindId::Box => Some(containers::list::list_cut_end(p)),
            KindId::Grid => Some(p.at("cut").as_str().unwrap_or("end").to_string()),
            _ => None,
        }
    }

    /// Whether its children stand one above another.
    pub fn column(&self, p: &Obj) -> bool {
        match self.id {
            KindId::List => p.at("direction").as_str() == Some("vertical"),
            KindId::Box => true,
            _ => false,
        }
    }

    /// Whether it stretches across a row its container offers.
    pub fn stretches_across(&self, p: &Obj) -> bool {
        match self.id {
            KindId::List | KindId::Box => containers::list::list_stretches(p),
            _ => false,
        }
    }

    /// Whether a mirrored anchor's centre may give up room.
    pub fn centre_may_give(&self, p: &Obj) -> bool {
        self.id == KindId::Anchor && p.at("balance").as_str() != Some("free")
    }

    /// The conversation libraries the script pass runs for a node of this kind (the chat).
    pub fn libraries(&self, p: &Obj) -> Option<Value> {
        (self.id == KindId::Chat).then(|| p.at("libraries").clone())
    }
}

/// A node's size for this render: its minimum, natural and maximum width, its natural and minimum
/// rows, and the step it changes width in (0 for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub min: f64,
    pub nat: f64,
    pub max: f64,
    pub rows: f64,
    pub min_rows: f64,
    pub step: f64,
}

impl Size {
    pub const ZERO: Size = Size {
        min: 0.0,
        nat: 0.0,
        max: 0.0,
        rows: 0.0,
        min_rows: 0.0,
        step: 0.0,
    };

    pub fn new(min: f64, nat: f64, max: f64, rows: f64, min_rows: f64) -> Size {
        Size {
            min,
            nat,
            max,
            rows,
            min_rows,
            step: 0.0,
        }
    }
}

/// The room a node has to itself in each dimension: None where it shares the room with its
/// siblings (the main axis of a list) or nothing bounds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub w: Option<f64>,
    pub h: Option<f64>,
}

/// What the containers measure their children with: each child's size for this render, or None
/// when the child is gone (dropped, or collapsed with nothing to show).
pub trait SizeCtx {
    fn size(&mut self, k: usize) -> Option<Size>;
    fn node(&self, k: usize) -> &RNode;
}

/// The asset store as the fit and the draw use it (`createAssetResolver` of
/// src/platform/assets.js): a skin's asset reference to a file, and a file that should have drawn
/// and did not reported by its reference.
pub trait AssetResolver {
    /// The file or folder `reference` names, or None.
    fn resolve(&mut self, host: &mut dyn Host, reference: &str) -> Option<String>;
    /// Reports an asset that did not draw: `cause` is "asset-unreadable" or "asset-not-found".
    fn report(&mut self, cause: &str, reference: &str);
}

/// What a leaf reads while it is measured: the assets (a sprite is sized by its frames) and the
/// richest glyph step the terminal draws.
pub struct FitEnv<'a> {
    pub host: &'a mut dyn Host,
    pub assets: Option<&'a mut dyn AssetResolver>,
    pub step: String,
}

/// The render context the visuals read while they draw.
pub struct RenderCtx<'a> {
    pub host: &'a mut dyn Host,
    pub assets: Option<&'a mut dyn AssetResolver>,
    /// The render counter (whole seconds).
    pub tick: f64,
    /// The richest glyph step the terminal draws.
    pub step: String,
    /// Seconds since the epoch.
    pub now: f64,
    /// The values are each type's empty value: a visual that tells something made up from them
    /// (the chat) draws nothing.
    pub blank: bool,
}

/// `Math.max(a, b)`: NaN when either is NaN, +0 over -0.
pub fn jmax(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a == 0.0 && (a.is_sign_negative() != b.is_sign_negative()) {
            0.0
        } else {
            a
        }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.min(a, b)`: NaN when either is NaN, -0 over +0.
pub fn jmin(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a == 0.0 && (a.is_sign_negative() != b.is_sign_negative()) {
            -0.0
        } else {
            a
        }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.max(...xs)`: -Infinity for none.
pub fn jmax_all(xs: impl IntoIterator<Item = f64>) -> f64 {
    xs.into_iter().fold(f64::NEG_INFINITY, jmax)
}

/// `Math.min(...xs)`: Infinity for none.
pub fn jmin_all(xs: impl IntoIterator<Item = f64>) -> f64 {
    xs.into_iter().fold(f64::INFINITY, jmin)
}

/// A parameter as a number (`p.x`, used where the schema makes it one).
pub fn num(p: &Obj, k: &str) -> f64 {
    p.at(k).to_number()
}

/// A parameter as text (`p.x`, a string by its schema), "" otherwise.
pub fn text<'a>(p: &'a Obj, k: &str) -> &'a str {
    p.at(k).as_str().unwrap_or("")
}

/// A parameter that may be unset: None for null and undefined.
pub fn opt(p: &Obj, k: &str) -> Option<f64> {
    let v = p.at(k);
    if v.is_nullish() {
        None
    } else {
        Some(v.to_number())
    }
}
