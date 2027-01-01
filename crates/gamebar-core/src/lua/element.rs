//! What an element's properties mean: which there are, what a change of one touches, and their
//! values read once into Rust types.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ops::RangeInclusive;
use std::rc::Rc;

use mlua::{Function, Value};

use super::graph::Graph;
use super::images::Images;
use super::level::Level;
use super::list::List;
use super::metrics::{Field, FieldHandle, Handle};
use super::picture::Picture;
use super::text::Text;
use crate::cells::{Gradient, Link, Rgba, printable};
use crate::glyph_sets::GlyphSets;
use crate::layout::{Claim, LineStyle, Track, Wish};
use crate::metrics::catalogue::Metric;
use crate::metrics::format::{format_value, type_width};
use crate::metrics::history::{Histories, History};
use crate::metrics::value::{Kind as ValueKind, MetricValue, Values};
use crate::text::{Ellipsis, JoinedEmoji, vlen};

/// The elements a skin builds with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Grid,
    Text,
    Bar,
    Meter,
    Graph,
    List,
    Image,
    Sprite,
}

/// What a change means for the surface it is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    #[default]
    None,
    /// The cells keep their places and are drawn again.
    Look,
    /// The surface is laid out again.
    Size,
}

type Property = (&'static str, Change);

/// The properties every element has.
const COMMON: &[Property] = &[
    ("align", Change::Size),
    ("background", Change::Look),
    ("cell_border", Change::Look),
    ("cell_color", Change::Look),
    ("cell_fill", Change::Look),
    ("ch_height", Change::Size),
    ("ch_width", Change::Size),
    ("col", Change::Size),
    ("col_span", Change::Size),
    ("color", Change::Look),
    ("grow", Change::Size),
    ("link", Change::Look),
    ("max_ch_height", Change::Size),
    ("max_ch_width", Change::Size),
    ("min_ch_height", Change::Size),
    ("min_ch_width", Change::Size),
    ("name", Change::None),
    ("on_click", Change::Look),
    ("priority", Change::Size),
    ("row", Change::Size),
    ("row_span", Change::Size),
    ("valign", Change::Size),
];

/// The properties of every element that shows a value in a range.
const LEVEL: &[Property] = &[
    ("colors", Change::Look),
    ("direction", Change::Size),
    ("fallback", Change::Size),
    ("high", Change::Size),
    ("low", Change::Size),
    ("max", Change::Size),
    ("min", Change::Size),
    ("scale", Change::Look),
    ("value", Change::Size),
];

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Grid,
        Kind::Text,
        Kind::Bar,
        Kind::Meter,
        Kind::Graph,
        Kind::List,
        Kind::Image,
        Kind::Sprite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Grid => "grid",
            Kind::Text => "text",
            Kind::Bar => "bar",
            Kind::Meter => "meter",
            Kind::Graph => "graph",
            Kind::List => "list",
            Kind::Image => "image",
            Kind::Sprite => "sprite",
        }
    }

    fn own(self) -> &'static [Property] {
        match self {
            Kind::Grid => &[
                ("border", Change::Size),
                ("border_color", Change::Look),
                ("column_defs", Change::Size),
                ("dividers", Change::Size),
                ("fill", Change::Look),
                ("footer", Change::Size),
                ("footer_align", Change::Size),
                ("header", Change::Size),
                ("header_align", Change::Size),
                ("padding", Change::Size),
                ("row_defs", Change::Size),
                ("spacing", Change::Size),
            ],
            Kind::Graph => &[
                ("bar_ch_width", Change::Size),
                ("base", Change::Look),
                ("colors", Change::Look),
                ("fallback", Change::Look),
                ("max", Change::Look),
                ("min", Change::Look),
                ("mode", Change::Size),
                ("scale", Change::Look),
                ("spacing", Change::Size),
                ("style", Change::Size),
                ("values", Change::Size),
            ],
            Kind::List => &[
                ("focus", Change::Size),
                ("focus_align", Change::Size),
                ("focus_return", Change::Look),
                ("item", Change::Size),
                ("more_above", Change::Size),
                ("more_below", Change::Size),
                ("scroll_step", Change::Size),
                ("values", Change::Size),
            ],
            Kind::Image => &[("src", Change::Size)],
            // All frames have the same size.
            Kind::Sprite => &[
                ("columns", Change::Size),
                ("frame", Change::Look),
                ("frames", Change::Size),
                ("rows", Change::Size),
                ("src", Change::Size),
            ],
            Kind::Bar => &[("track", Change::Look)],
            Kind::Meter => &[
                ("count", Change::Size),
                ("glyphs", Change::Size),
                ("spacing", Change::Size),
            ],
            Kind::Text => &[
                ("colors", Change::Look),
                ("ellipsis", Change::Look),
                ("fallback", Change::Size),
                ("format", Change::Size),
                ("icon", Change::Size),
                ("map", Change::Size),
                ("scroll", Change::Look),
                ("scroll_pause", Change::Look),
                ("scroll_speed", Change::Look),
                ("spans", Change::Size),
                ("trend", Change::Size),
                ("value", Change::Size),
            ],
        }
    }

    /// What a bar and a meter have in common.
    fn is_level(self) -> bool {
        matches!(self, Kind::Bar | Kind::Meter)
    }

    /// Whether it draws an image.
    pub fn is_picture(self) -> bool {
        matches!(self, Kind::Image | Kind::Sprite)
    }

    pub fn has_children(self) -> bool {
        matches!(self, Kind::Grid | Kind::List)
    }

    fn properties(self) -> impl Iterator<Item = Property> {
        let level = if self.is_level() { LEVEL } else { &[] };
        COMMON.iter().chain(self.own()).chain(level).copied()
    }

    /// The property `name` and what a change of it touches.
    pub fn property(self, name: &str) -> Option<Property> {
        self.properties().find(|(n, _)| *n == name)
    }
}

/// A property's value as it was when the bar last looked. What a table holds is copied, so that a
/// change inside it shows; everything else is compared by identity, which for a string is the
/// same as by text.
#[derive(Clone, Debug)]
pub enum Prop {
    One(Value),
    Table(Rc<[(Value, Prop)]>),
}

/// The tables that properties hold, each gone through once however many share it. It is good for as
/// long as no script runs.
#[derive(Default)]
pub struct Tables(HashMap<*const c_void, Known>);

/// What a table holds.
struct Known {
    prop: Prop,
    /// The entries in it and in the tables in it.
    entries: usize,
    /// How many tables lie in each other.
    height: usize,
}

/// How deep the tables of one property may nest, and how many entries they may have together.
const NESTED: usize = 8;
const ENTRIES: usize = 4096;

/// What a share of the room may weigh.
const WEIGHTS: RangeInclusive<f64> = 0.001..=1000.0;

/// Whether two values that are not tables are the same.
fn is_same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Nil, Value::Nil) => true,
        (Value::Boolean(a), Value::Boolean(b)) => a == b,
        (Value::Integer(_) | Value::Number(_), Value::Integer(_) | Value::Number(_)) => {
            number(a) == number(b)
        }
        (Value::Vector(a), Value::Vector(b)) => a == b,
        _ => a.to_pointer() == b.to_pointer() && !a.to_pointer().is_null(),
    }
}

/// What Luau calls the type of `value`.
pub fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Integer(_) => "number",
        other => other.type_name(),
    }
}

/// The number that `value` is; mlua tells whole ones from the others.
pub fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(n) => Some(*n as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

impl Prop {
    pub fn read(value: Value, tables: &mut Tables) -> Result<Prop, String> {
        Prop::read_nested(value, 0, &mut 0, tables).map(|(prop, _)| prop)
    }

    /// The property, and how many tables lie in each other in it.
    fn read_nested(
        value: Value,
        depth: usize,
        entries: &mut usize,
        tables: &mut Tables,
    ) -> Result<(Prop, usize), String> {
        let Value::Table(table) = &value else {
            return Ok((Prop::One(value), 0));
        };
        let too_deep = || Err(format!("its tables nest deeper than {NESTED}"));
        let too_many = || Err(format!("it has more than {ENTRIES} entries"));
        let id = table.to_pointer();
        if let Some(known) = tables.0.get(&id) {
            *entries += known.entries;
            return match known {
                _ if depth + known.height > NESTED => too_deep(),
                _ if *entries > ENTRIES => too_many(),
                known => Ok((known.prop.clone(), known.height)),
            };
        }
        if depth == NESTED {
            return too_deep();
        }
        let before = *entries;
        let mut copy = Vec::new();
        let mut height = 1;
        let mut failed = None;
        // The callback's error only ends the iteration.
        let _ = table.for_each::<Value, Value>(|key, value| {
            *entries += 1;
            let read = if *entries > ENTRIES {
                too_many()
            } else {
                Prop::read_nested(value, depth + 1, entries, tables)
            };
            read.map(|(value, inner)| {
                height = height.max(1 + inner);
                copy.push((key, value));
            })
            .map_err(|e| {
                failed = Some(e);
                mlua::Error::StackError
            })
        });
        if let Some(why) = failed {
            return Err(why);
        }
        let prop = Prop::Table(copy.into());
        let known = Known {
            prop: prop.clone(),
            entries: *entries - before,
            height,
        };
        tables.0.insert(id, known);
        Ok((prop, height))
    }

    /// The bytes of the strings in it.
    pub fn text_size(&self) -> usize {
        match self {
            Prop::One(Value::String(text)) => text.as_bytes().len(),
            Prop::One(_) => 0,
            Prop::Table(entries) => {
                let size = |(key, prop): &(Value, Prop)| match key {
                    Value::String(key) => key.as_bytes().len() + prop.text_size(),
                    _ => prop.text_size(),
                };
                entries.iter().map(size).sum()
            }
        }
    }

    /// Whether two readings are of the same value.
    pub fn equals(&self, other: &Prop) -> bool {
        match (self, other) {
            (Prop::One(a), Prop::One(b)) => is_same(a, b),
            (Prop::Table(a), Prop::Table(b)) if Rc::ptr_eq(a, b) => true,
            (Prop::Table(a), Prop::Table(b)) => {
                let mut both = a.iter().zip(b.iter());
                a.len() == b.len() && both.all(|(a, b)| is_same(&a.0, &b.0) && a.1.equals(&b.1))
            }
            _ => false,
        }
    }

    fn describe(&self) -> String {
        match self {
            Prop::One(Value::String(s)) => format!("{:?}", s.to_string_lossy()),
            Prop::One(Value::Boolean(b)) => b.to_string(),
            Prop::One(v) => match number(v) {
                Some(n) if n.abs() >= 1e15 => format!("{n:e}"),
                Some(n) => n.to_string(),
                None => format!("a {}", type_name(v)),
            },
            Prop::Table(_) => "a table".into(),
        }
    }

    pub fn is_not(&self, what: &str) -> String {
        format!("{} is not {what}", self.describe())
    }

    pub fn text(&self, what: &str) -> Result<String, String> {
        match self {
            Prop::One(Value::String(s)) => s.to_str().map(|s| s.to_string()).ok(),
            _ => None,
        }
        .ok_or_else(|| self.is_not(what))
    }

    pub fn number(&self, what: &str) -> Result<f64, String> {
        match self {
            Prop::One(v) => number(v).filter(|n| n.is_finite()),
            Prop::Table(_) => None,
        }
        .ok_or_else(|| self.is_not(what))
    }

    /// A number of cells.
    pub fn cells(&self) -> Result<usize, String> {
        const MOST: f64 = 10_000.0;
        let what = "a whole number of cells up to 10000";
        let n = self.number(what)?;
        if n.fract() == 0.0 && (0.0..=MOST).contains(&n) {
            Ok(n as usize)
        } else {
            Err(self.is_not(what))
        }
    }

    /// A number in `range`, which `what` describes.
    pub fn number_in(&self, what: &str, range: RangeInclusive<f64>) -> Result<f64, String> {
        let n = self.number(what)?;
        if range.contains(&n) {
            Ok(n)
        } else {
            Err(self.is_not(what))
        }
    }

    pub fn bool(&self) -> Result<bool, String> {
        match self {
            Prop::One(Value::Boolean(b)) => Ok(*b),
            _ => Err(self.is_not("true or false")),
        }
    }

    pub fn link(&self) -> Result<Link, String> {
        let what = "an https: or http: address";
        Link::new(&self.text(what)?).ok_or_else(|| self.is_not(what))
    }

    pub fn color(&self) -> Result<Rgba, String> {
        let what = "a colour";
        Rgba::parse(&self.text(what)?).ok_or_else(|| self.is_not(what))
    }

    /// A position from 1, or a number of things, as large as a grid may have tracks.
    pub fn tracks(&self) -> Result<usize, String> {
        let n = self.cells()?;
        if (1..=TRACKS).contains(&n) {
            Ok(n)
        } else {
            Err(self.is_not(&format!("a number from 1 to {TRACKS}")))
        }
    }

    /// What a table holds.
    pub fn entries(&self, what: &str) -> Result<&[(Value, Prop)], String> {
        match self {
            Prop::Table(entries) => Ok(entries),
            Prop::One(_) => Err(self.is_not(what)),
        }
    }

    /// The entries of a list, in order.
    pub fn list(&self, what: &str) -> Result<Vec<&Prop>, String> {
        let entries = self.entries(what)?;
        let mut list = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            let at = number(key).ok_or_else(|| self.is_not(what))?;
            list.push((at, value));
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(list.into_iter().map(|(_, value)| value).collect())
    }

    /// A number, or a metric whose values are numbers.
    pub fn quantity(&self) -> Result<Source, String> {
        match self.source() {
            Ok(Source::Number(n)) => Ok(Source::Number(n)),
            Ok(Source::History(h)) => Ok(Source::History(h)),
            Ok(Source::Metric(m)) if m.kind.is_amount() => Ok(Source::Metric(m)),
            Ok(Source::Field(f)) if f.kind.is_amount() => Ok(Source::Field(f)),
            Ok(Source::Metric(m)) => Err(format!("{} is not a number", m.key)),
            Ok(Source::Field(f)) => Err(format!("{} is not a number", f.name)),
            _ => Err(self.is_not("a number or a metric that is one")),
        }
    }

    /// The entry `name` of a table.
    pub fn entry(&self, name: &str) -> Option<&Prop> {
        let Prop::Table(entries) = self else {
            return None;
        };
        let is_it = |key: &Value| matches!(key, Value::String(s) if s.to_string_lossy() == name);
        entries.iter().find(|(key, _)| is_it(key)).map(|(_, v)| v)
    }

    fn track(&self) -> Result<Track, String> {
        let what = "\"auto\", a number of cells or a share like \"2*\"";
        if number_of(self).is_some() {
            return Ok(Track::Fixed(self.cells()?));
        }
        let text = self.text(what)?;
        if text == "auto" {
            return Ok(Track::Auto);
        }
        let weight = match text.strip_suffix('*') {
            Some("") => Some(1.0),
            Some(n) if n.bytes().all(|b| b.is_ascii_digit() || b == b'.') => n.parse().ok(),
            _ => None,
        };
        let weight = weight.filter(|w| WEIGHTS.contains(w));
        weight.map(Track::Star).ok_or_else(|| self.is_not(what))
    }

    fn track_defs(&self) -> Result<Vec<Track>, String> {
        let list = self.list("a list of tracks")?;
        if list.len() > TRACKS {
            return Err(format!("there are more than {TRACKS} tracks"));
        }
        list.into_iter().map(Prop::track).collect()
    }

    /// One number for both axes, or a table with one for each.
    fn spacing(&self) -> Result<[usize; 2], String> {
        if let Prop::One(_) = self {
            return Ok([self.cells()?; 2]);
        }
        let of = |name| self.entry(name).map_or(Ok(0), Prop::cells);
        Ok([of("ch_width")?, of("ch_height")?])
    }

    fn dividers(&self) -> Result<Dividers, String> {
        let what = "a line style or a table with a text";
        if let Some(text) = self.entry("text") {
            return Ok(Dividers::Text(text.text("text")?));
        }
        self.line_style(what).map(Dividers::Line)
    }

    fn line_style(&self, what: &str) -> Result<LineStyle, String> {
        let name = self.text(what)?;
        let style = LineStyle::ALL.into_iter().find(|s| s.name() == name);
        style.ok_or_else(|| self.is_not(what))
    }

    fn border(&self) -> Result<Border, String> {
        let what = "a line style or a table of 8 characters one cell wide";
        let Prop::Table(_) = self else {
            return self.line_style(what).map(Border::Line);
        };
        let glyphs = self.list(what)?.into_iter().map(|p| p.text(what));
        let glyphs: [String; 8] = glyphs
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .map_err(|_| self.is_not(what))?;
        let is_drawn = |g: &String| {
            let mut all = crate::text::glyphs(g);
            let is_one = all.next().is_some_and(|(_, width)| width == 1) && all.next().is_none();
            is_one && printable(g, JoinedEmoji::Together) == *g
        };
        if glyphs.iter().all(is_drawn) {
            Ok(Border::Own(glyphs))
        } else {
            Err(self.is_not(what))
        }
    }

    /// A colour, or a list of those that pass into one another.
    fn gradient(&self) -> Result<Gradient, String> {
        let what = "a colour or a list of colours";
        let colors = match self {
            Prop::One(_) => vec![self.color()?],
            Prop::Table(_) => {
                let list = self.list(what)?.into_iter().map(Prop::color);
                list.collect::<Result<_, _>>()?
            }
        };
        Gradient::new(colors).ok_or_else(|| self.is_not(what))
    }

    pub fn ellipsis(&self) -> Result<Ellipsis, String> {
        let what = "one of none, left, middle, right";
        match self.text(what)?.as_str() {
            "none" => Ok(Ellipsis::None),
            "left" => Ok(Ellipsis::Left),
            "middle" => Ok(Ellipsis::Middle),
            "right" => Ok(Ellipsis::Right),
            _ => Err(self.is_not(what)),
        }
    }

    pub fn align(&self) -> Result<Align, String> {
        let what = "one of start, center, end, stretch";
        match self.text(what)?.as_str() {
            "start" => Ok(Align::Start),
            "center" => Ok(Align::Center),
            "end" => Ok(Align::End),
            "stretch" => Ok(Align::Stretch),
            _ => Err(self.is_not(what)),
        }
    }

    pub fn function(&self) -> Result<Function, String> {
        match self {
            Prop::One(Value::Function(f)) => Ok(f.clone()),
            _ => Err(self.is_not("a function")),
        }
    }

    pub fn source(&self) -> Result<Source, String> {
        match self {
            Prop::One(Value::String(_)) => Ok(Source::Text(self.text("text")?.into())),
            Prop::One(Value::UserData(data)) => {
                if let Ok(handle) = data.borrow::<Handle>() {
                    return Ok(Source::Metric(handle.metric));
                }
                if let Ok(handle) = data.borrow::<FieldHandle>() {
                    return Ok(Source::Field(handle.field.clone()));
                }
                let history = data.borrow::<History>().map(|h| Source::History(*h));
                history.map_err(|_| self.is_not("a value"))
            }
            _ => Ok(Source::Number(self.number("text, a number or a metric")?)),
        }
    }
}

fn number_of(prop: &Prop) -> Option<f64> {
    match prop {
        Prop::One(value) => number(value),
        Prop::Table(_) => None,
    }
}

/// How many tracks a grid may have along one axis, not counting those its children add.
const TRACKS: usize = 1000;

/// The frame around a grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Border {
    Line(LineStyle),
    /// Eight characters in the order they are read: the top left corner, the top, the top right
    /// corner, the left side, the right side, and the three below.
    Own([String; 8]),
}

/// What lies between the cells of a grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dividers {
    /// A line between the columns and between the rows.
    Line(LineStyle),
    /// A text between the columns.
    Text(String),
}

/// Where a child sits in the room it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

impl Align {
    /// Where the child starts when `left` cells are left over.
    pub fn offset(self, left: usize) -> usize {
        match self {
            Align::Start | Align::Stretch => 0,
            Align::Center => left / 2,
            Align::End => left,
        }
    }
}

/// What an element says about its size along one axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extent {
    pub fixed: Option<usize>,
    pub min: Option<usize>,
    pub max: Option<usize>,
}

impl Extent {
    /// What an element needs whose content needs `content`.
    pub fn apply(self, content: Claim) -> Claim {
        if let Some(fixed) = self.fixed {
            return Claim {
                min: fixed,
                nat: fixed,
                max: fixed,
                grow: 0.0,
            };
        }
        let least = self.min.unwrap_or(0);
        let most = self.max.unwrap_or(usize::MAX).max(least);
        let min = self.min.unwrap_or(content.min).min(most);
        let nat = content.nat.clamp(min, most);
        let max = match self.max {
            Some(_) => most,
            None if content.grow > 0.0 => usize::MAX,
            None => content.max.max(nat),
        };
        Claim {
            min,
            nat,
            max,
            grow: content.grow,
        }
    }

    /// The size it must not be made larger than.
    pub fn limit(self) -> usize {
        self.fixed.or(self.max).unwrap_or(usize::MAX)
    }
}

/// A value to show.
#[derive(Clone, Debug)]
pub enum Source {
    Text(Rc<str>),
    Number(f64),
    Metric(&'static Metric),
    /// A field of an item in a list.
    Field(Field),
    History(History),
}

/// What an element is shown with, besides its own properties.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub values: Rc<Values>,
    /// Whether a number rose when it last changed; it is not here before it did.
    pub trends: Rc<HashMap<&'static str, bool>>,
    pub histories: Rc<Histories>,
    pub joined: JoinedEmoji,
    pub glyphs: GlyphSets,
    pub images: Rc<Images>,
}

impl Context {
    /// Takes in the values of a refresh at `now`, and which way each number changed.
    pub fn take(&mut self, values: Rc<Values>, now: f64) {
        Rc::make_mut(&mut self.histories).take(now, &values);
        for (key, value) in values.iter() {
            let old = self.values.get(key).and_then(MetricValue::amount);
            if let (Some(old), Some(new)) = (old, value.amount())
                && old != new
            {
                Rc::make_mut(&mut self.trends).insert(key, new > old);
            }
        }
        self.values = values;
    }
}

impl Source {
    /// The metric it follows.
    pub fn metric(&self) -> Option<&'static Metric> {
        match self {
            Source::Metric(m) => Some(m),
            Source::Field(f) => Some(f.metric),
            Source::History(h) => Some(h.metric),
            Source::Text(_) | Source::Number(_) => None,
        }
    }

    /// The type of its values; None for one that is written in the skin.
    pub fn kind(&self) -> Option<ValueKind> {
        match self {
            Source::Metric(m) => Some(m.kind),
            Source::Field(f) => Some(f.kind),
            Source::History(h) => Some(h.kind()),
            Source::Text(_) | Source::Number(_) => None,
        }
    }

    /// What the metric it follows gives now, None when that is absent.
    pub fn live<'a>(&self, context: &'a Context) -> Option<Cow<'a, MetricValue>> {
        match self {
            Source::Metric(m) => context.values.get(m.key).map(Cow::Borrowed),
            Source::Field(f) => f.value(&context.values).map(Cow::Borrowed),
            Source::History(h) => {
                let n = context.histories.whole(h)?;
                MetricValue::of(h.kind(), n).map(Cow::Owned)
            }
            Source::Text(_) | Source::Number(_) => None,
        }
    }

    pub fn number(&self, context: &Context) -> Option<f64> {
        match self {
            Source::Number(n) => Some(*n),
            _ => self.live(context)?.amount(),
        }
    }

    /// The value as it may be drawn; empty when it is absent.
    pub fn text(&self, context: &Context) -> String {
        let text = self.written(context).unwrap_or_default();
        printable(&text, context.joined).into_owned()
    }

    /// Its natural and its least width.
    fn width(&self, context: &Context) -> (usize, usize) {
        let bounded = self.kind().and_then(type_width);
        match (vlen(&self.text(context)), bounded) {
            (0, _) => (0, 0),
            (_, Some(width)) => (width.natural, width.min),
            (width, None) => (width, 1),
        }
    }

    /// The value as text; None when it is absent.
    fn written(&self, context: &Context) -> Option<String> {
        match self {
            Source::Text(text) => Some(text.to_string()),
            Source::Number(n) => Some(n.to_string()),
            _ => self.live(context).map(|v| format_value(&v, false)),
        }
    }
}

/// An element's properties, read.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// What messages call it, instead of its kind.
    pub name: Option<String>,
    pub width: Extent,
    pub height: Extent,
    pub grow: f64,
    pub priority: Option<f64>,
    pub align: Option<Align>,
    pub valign: Option<Align>,
    pub color: Option<Rgba>,
    pub background: Option<Rgba>,
    pub link: Option<Link>,
    pub on_click: Option<Function>,
    pub text: Text,
    pub level: Level,
    pub graph: Graph,
    pub list: List,
    pub picture: Picture,
    /// The cell of its grid it asks for.
    pub cell: Wish,
    pub columns: Option<Vec<Track>>,
    pub rows: Option<Vec<Track>>,
    /// The empty room between columns and between rows.
    pub spacing: [usize; 2],
    pub dividers: Option<Dividers>,
    pub border: Option<Border>,
    pub border_color: Option<Rgba>,
    pub header: Option<Source>,
    pub header_align: Option<Align>,
    pub footer: Option<Source>,
    pub footer_align: Option<Align>,
    /// What lies beneath the cells, inside the border.
    pub fill: Option<Gradient>,
    /// The empty room between the border and the cells.
    pub padding: [usize; 2],
    /// The line around its own cell in the grid it is in, and what lies beneath that cell.
    pub cell_border: Option<LineStyle>,
    pub cell_color: Option<Rgba>,
    pub cell_fill: Option<Gradient>,
}

impl Spec {
    /// Reads the properties, whose names are already known to be ones of the element.
    pub fn read<'a>(
        kind: Kind,
        props: impl Iterator<Item = (&'static str, &'a Prop)>,
    ) -> Result<Spec, String> {
        let mut spec = Spec::default();
        for (name, prop) in props {
            spec.set(kind, name, prop)
                .map_err(|e| format!("{name}: {e}"))?;
        }
        spec.text.check()?;
        spec.graph.check()?;
        spec.list.check()?;
        spec.picture.check(kind)?;
        Ok(spec)
    }

    fn set(&mut self, kind: Kind, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "name" => self.name = Some(prop.text("a text")?),
            "ch_width" => self.width.fixed = Some(prop.cells()?),
            "min_ch_width" => self.width.min = Some(prop.cells()?),
            "max_ch_width" => self.width.max = Some(prop.cells()?),
            "ch_height" => self.height.fixed = Some(prop.cells()?),
            "min_ch_height" => self.height.min = Some(prop.cells()?),
            "max_ch_height" => self.height.max = Some(prop.cells()?),
            "grow" => {
                let what = "0 or a number from 0.001 to 1000";
                self.grow = prop.number(what)?;
                if self.grow != 0.0 && !WEIGHTS.contains(&self.grow) {
                    return Err(prop.is_not(what));
                }
            }
            "priority" => self.priority = Some(prop.number("a number")?),
            "align" => self.align = Some(prop.align()?),
            "valign" => self.valign = Some(prop.align()?),
            "color" if kind.is_level() && matches!(prop, Prop::Table(_)) => {
                self.level.gradient = Some(prop.gradient()?);
            }
            "color" => self.color = Some(prop.color()?),
            "background" => self.background = Some(prop.color()?),
            "link" => self.link = Some(prop.link()?),
            "on_click" => self.on_click = Some(prop.function()?),
            "col" => self.cell.col = Some(prop.tracks()? - 1),
            "row" => self.cell.row = Some(prop.tracks()? - 1),
            "col_span" => self.cell.col_span = prop.tracks()?,
            "row_span" => self.cell.row_span = prop.tracks()?,
            "column_defs" => self.columns = Some(prop.track_defs()?),
            "row_defs" => self.rows = Some(prop.track_defs()?),
            "spacing" => self.spacing = prop.spacing()?,
            "dividers" => self.dividers = Some(prop.dividers()?),
            "border" => self.border = Some(prop.border()?),
            "border_color" => self.border_color = Some(prop.color()?),
            "header" => self.header = Some(prop.source()?),
            "header_align" => self.header_align = Some(prop.align()?),
            "footer" => self.footer = Some(prop.source()?),
            "footer_align" => self.footer_align = Some(prop.align()?),
            "fill" => self.fill = Some(prop.gradient()?),
            "padding" => self.padding = prop.spacing()?,
            "cell_border" => self.cell_border = Some(prop.line_style("a line style")?),
            "cell_color" => self.cell_color = Some(prop.color()?),
            "cell_fill" => self.cell_fill = Some(prop.gradient()?),
            "colors" | "fallback" | "max" | "min" | "scale" if kind == Kind::Graph => {
                self.level.set(name, prop)?;
            }
            _ if kind == Kind::Graph => self.graph.set(name, prop)?,
            _ if kind == Kind::List => self.list.set(name, prop)?,
            _ if kind.is_level() => self.level.set(name, prop)?,
            _ if kind.is_picture() => self.picture.set(name, prop)?,
            _ => self.text.set(name, prop)?,
        }
        Ok(())
    }

    /// The values it shows.
    fn sources(&self) -> impl Iterator<Item = &Source> {
        let titles = [&self.header, &self.footer].into_iter().flatten();
        self.text
            .sources()
            .chain(self.level.sources())
            .chain(self.graph.sources())
            .chain(self.list.source())
            .chain(self.picture.source())
            .chain(titles)
    }

    /// The metrics it shows.
    pub fn metrics(&self) -> impl Iterator<Item = &'static Metric> {
        self.sources().filter_map(Source::metric)
    }

    pub fn histories(&self) -> impl Iterator<Item = History> {
        self.sources().filter_map(|source| match source {
            Source::History(h) => Some(*h),
            _ => None,
        })
    }

    /// Its size along `axis`: 0 for the width, 1 for the height.
    pub fn extent(&self, axis: usize) -> Extent {
        [self.width, self.height][axis]
    }

    /// The room between two tracks of a grid along `axis`.
    pub fn gap(&self, axis: usize, context: &Context) -> usize {
        let divider = match &self.dividers {
            Some(Dividers::Line(_)) => 1,
            Some(Dividers::Text(text)) if axis == 0 => vlen(&printable(text, context.joined)),
            _ => 0,
        };
        divider + self.spacing[axis]
    }

    /// The room between the edge of a grid and its cells, on each side.
    pub fn inset(&self, axis: usize) -> usize {
        usize::from(self.border.is_some()) + self.padding[axis]
    }

    /// What a grid needs around `tracks` along `axis`.
    pub fn framed(&self, axis: usize, tracks: Claim, context: &Context) -> Claim {
        if self.border.is_none() && tracks.nat == 0 {
            return tracks;
        }
        let title = [&self.header, &self.footer]
            .into_iter()
            .flatten()
            .filter(|_| axis == 0 && self.border.is_some())
            .map(|source| source.width(context).0)
            .max()
            .filter(|width| *width > 0);
        // A corner, a piece of line and a space on both sides.
        let title = title.map_or(0, |width| width + 6);
        let around = 2 * self.inset(axis);
        let nat = (tracks.nat + around).max(title);
        Claim {
            min: tracks.min + around,
            nat,
            max: tracks.max.saturating_add(around).max(nat),
            grow: tracks.grow,
        }
    }

    /// What the content of an element without children needs along `axis`, its height in `width`
    /// cells.
    pub fn content(&self, kind: Kind, axis: usize, width: usize, context: &Context) -> Claim {
        if kind.is_picture() {
            let most = self.height.limit();
            return self.picture.claim(axis, width, most, &context.images);
        }
        let (nat, min) = match self.text.width(context) {
            _ if kind.is_level() => self.level.size(kind, axis, self.spacing, context),
            _ if kind == Kind::Graph => self.graph.size(axis, self.spacing, context),
            (0, _) => (0, 0),
            _ if axis == 1 => (self.text.rows(context, width), 1),
            width => width,
        };
        Claim {
            min,
            nat,
            max: nat,
            grow: 0.0,
        }
    }
}

/// The room an element needs, in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measured {
    pub ch_width: usize,
    pub min_ch_width: usize,
    pub max_ch_width: usize,
    pub ch_height: usize,
    pub min_ch_height: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::catalogue::{CATALOGUE, fields};

    const TYPES: &str = include_str!("../../../../skin-lib/types.d.luau");

    /// The lines of the file with types from the one that starts with `start` to the first one
    /// that is `end`.
    fn block(start: &str, end: &str) -> Vec<&'static str> {
        let lines = TYPES.lines().skip_while(|l| !l.starts_with(start)).skip(1);
        lines.take_while(|l| *l != end).collect()
    }

    #[test]
    fn the_types_have_every_property() {
        for kind in Kind::ALL {
            let name = kind.name();
            let title = name[..1].to_uppercase() + &name[1..];
            let lines = block(&format!("export type {title} = {{"), "}");
            let named = lines
                .iter()
                .filter_map(|l| l.strip_prefix('\t'))
                .filter(|l| l.starts_with(|c: char| c.is_ascii_lowercase()))
                .filter_map(|l| Some(l.split_once(':')?.0));
            let mut named: Vec<_> = named.collect();
            let mut want: Vec<_> = kind.properties().map(|(name, _)| name).collect();
            named.sort_unstable();
            want.sort_unstable();
            assert_eq!(named, want, "{name}");
        }
    }

    fn type_of(key: &str, kind: ValueKind) -> String {
        match kind {
            ValueKind::Text | ValueKind::Enum => "string".into(),
            ValueKind::Ratio => "Ratio".into(),
            ValueKind::Counts => "{ [string]: number }".into(),
            ValueKind::Series => "{ number }".into(),
            ValueKind::Items => {
                let field =
                    |(name, kind): &(&str, ValueKind)| format!("{name}: {}?", type_of("", *kind));
                let fields: Vec<_> = fields(key).iter().map(field).collect();
                format!("{{ {{ key: string, {} }} }}", fields.join(", "))
            }
            _ => "number".into(),
        }
    }

    #[test]
    fn the_types_have_every_metric() {
        let mut groups: Vec<(&str, String)> = Vec::new();
        for metric in CATALOGUE {
            let (group, name) = metric.key.split_once('.').unwrap();
            let line = format!(
                "\t\t--- {}\n\t\t{name}: Metric<{}>,\n",
                metric.name,
                type_of(metric.key, metric.kind)
            );
            match groups.iter_mut().find(|(g, _)| *g == group) {
                Some((_, lines)) => lines.push_str(&line),
                None => groups.push((group, line)),
            }
        }
        let groups = groups.iter();
        let want: String = groups
            .map(|(group, lines)| format!("\t{group}: {{\n{lines}\t}},\n"))
            .collect();
        let is = block("declare metrics: {", "}").join("\n") + "\n";
        assert_eq!(is, want, "the catalogue as types:\n{want}");
    }
}
