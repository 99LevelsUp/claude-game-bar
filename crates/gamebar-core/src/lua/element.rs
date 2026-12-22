//! What an element's properties mean: which there are, what a change of one touches, and their
//! values read once into Rust types.

use std::rc::Rc;

use mlua::{Function, Value};

use super::metrics::Handle;
use crate::cells::{Link, Rgba, printable};
use crate::layout::{Claim, Track, Wish};
use crate::metrics::catalogue::Metric;
use crate::metrics::format::{format_value, type_width};
use crate::metrics::value::Values;
use crate::text::{Ellipsis, JoinedEmoji, vlen};

/// The elements a skin builds with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Grid,
    Text,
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
    ("on_click", Change::Look),
    ("priority", Change::Size),
    ("row", Change::Size),
    ("row_span", Change::Size),
    ("valign", Change::Size),
];

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Grid, Kind::Text];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Grid => "grid",
            Kind::Text => "text",
        }
    }

    fn own(self) -> &'static [Property] {
        match self {
            Kind::Grid => &[
                ("column_defs", Change::Size),
                ("dividers", Change::Size),
                ("row_defs", Change::Size),
                ("spacing", Change::Size),
            ],
            Kind::Text => &[("ellipsis", Change::Look), ("value", Change::Size)],
        }
    }

    pub fn has_children(self) -> bool {
        self == Kind::Grid
    }

    /// The property `name` and what a change of it touches.
    pub fn property(self, name: &str) -> Option<Property> {
        let mut all = COMMON.iter().chain(self.own());
        all.find(|(n, _)| *n == name).copied()
    }
}

/// A property's value as it was when the bar last looked. What a table holds is copied, so that a
/// change inside it shows; everything else is compared by identity, which for a string is the
/// same as by text.
#[derive(Clone, Debug)]
pub enum Prop {
    One(Value),
    Table(Vec<(Value, Prop)>),
}

/// How deep the tables of one property may nest, and how many entries they may have together.
const NESTED: usize = 8;
const ENTRIES: usize = 4096;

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
    pub fn read(value: Value) -> Result<Prop, String> {
        Prop::read_nested(value, 0, &mut 0)
    }

    fn read_nested(value: Value, depth: usize, entries: &mut usize) -> Result<Prop, String> {
        let Value::Table(table) = &value else {
            return Ok(Prop::One(value));
        };
        if depth == NESTED {
            return Err(format!("its tables nest deeper than {NESTED}"));
        }
        let mut copy = Vec::new();
        let mut failed = None;
        // The callback's error only ends the iteration.
        let _ = table.for_each::<Value, Value>(|key, value| {
            *entries += 1;
            let read = if *entries > ENTRIES {
                Err(format!("it has more than {ENTRIES} entries"))
            } else {
                Prop::read_nested(value, depth + 1, entries)
            };
            read.map(|value| copy.push((key, value))).map_err(|e| {
                failed = Some(e);
                mlua::Error::runtime("")
            })
        });
        failed.map_or(Ok(Prop::Table(copy)), Err)
    }

    /// Whether `value` is still what was read.
    pub fn is(&self, value: &Value) -> bool {
        match (self, value) {
            (Prop::One(old), new) => !new.is_table() && is_same(old, new),
            (Prop::Table(old), Value::Table(new)) => {
                let mut count = 0;
                let same = new.for_each::<Value, Value>(|key, value| {
                    let is_kept = old
                        .get(count)
                        .is_some_and(|(k, v)| is_same(k, &key) && v.is(&value));
                    count += 1;
                    if is_kept {
                        Ok(())
                    } else {
                        Err(mlua::Error::runtime(""))
                    }
                });
                same.is_ok() && count == old.len()
            }
            _ => false,
        }
    }

    /// Whether two readings are of the same value.
    pub fn equals(&self, other: &Prop) -> bool {
        match (self, other) {
            (Prop::One(a), Prop::One(b)) => is_same(a, b),
            (Prop::Table(a), Prop::Table(b)) => {
                let mut both = a.iter().zip(b);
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
                Some(n) => n.to_string(),
                None => format!("a {}", type_name(v)),
            },
            Prop::Table(_) => "a table".into(),
        }
    }

    fn is_not(&self, what: &str) -> String {
        format!("{} is not {what}", self.describe())
    }

    fn text(&self, what: &str) -> Result<String, String> {
        match self {
            Prop::One(Value::String(s)) => s.to_str().map(|s| s.to_string()).ok(),
            _ => None,
        }
        .ok_or_else(|| self.is_not(what))
    }

    fn number(&self, what: &str) -> Result<f64, String> {
        match self {
            Prop::One(v) => number(v).filter(|n| n.is_finite()),
            Prop::Table(_) => None,
        }
        .ok_or_else(|| self.is_not(what))
    }

    /// A number of cells.
    fn cells(&self) -> Result<usize, String> {
        const MOST: f64 = 10_000.0;
        let what = "a whole number of cells";
        let n = self.number(what)?;
        if n.fract() == 0.0 && (0.0..=MOST).contains(&n) {
            Ok(n as usize)
        } else {
            Err(self.is_not(what))
        }
    }

    fn color(&self) -> Result<Rgba, String> {
        let what = "a colour";
        Rgba::parse(&self.text(what)?).ok_or_else(|| self.is_not(what))
    }

    /// The position of a track, from 1, or a number of them.
    fn tracks(&self) -> Result<usize, String> {
        let n = self.cells()?;
        if (1..=TRACKS).contains(&n) {
            Ok(n)
        } else {
            Err(self.is_not(&format!("a number from 1 to {TRACKS}")))
        }
    }

    /// The entries of a list, in order.
    fn list(&self, what: &str) -> Result<Vec<&Prop>, String> {
        let Prop::Table(entries) = self else {
            return Err(self.is_not(what));
        };
        let mut list = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            let at = number(key).ok_or_else(|| self.is_not(what))?;
            list.push((at, value));
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(list.into_iter().map(|(_, value)| value).collect())
    }

    /// The entry `name` of a table.
    fn entry(&self, name: &str) -> Option<&Prop> {
        let Prop::Table(entries) = self else {
            return None;
        };
        let is_it = |key: &Value| matches!(key, Value::String(s) if s.to_string_lossy() == name);
        entries.iter().find(|(key, _)| is_it(key)).map(|(_, v)| v)
    }

    fn track(&self) -> Result<Track, String> {
        const WEIGHTS: std::ops::RangeInclusive<f64> = 0.001..=1000.0;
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
        let name = self.text(what)?;
        let style = LineStyle::ALL.into_iter().find(|s| s.name() == name);
        style.map(Dividers::Line).ok_or_else(|| self.is_not(what))
    }

    fn ellipsis(&self) -> Result<Ellipsis, String> {
        let what = "one of none, left, middle, right";
        match self.text(what)?.as_str() {
            "none" => Ok(Ellipsis::None),
            "left" => Ok(Ellipsis::Left),
            "middle" => Ok(Ellipsis::Middle),
            "right" => Ok(Ellipsis::Right),
            _ => Err(self.is_not(what)),
        }
    }

    fn align(&self) -> Result<Align, String> {
        let what = "one of start, center, end, stretch";
        match self.text(what)?.as_str() {
            "start" => Ok(Align::Start),
            "center" => Ok(Align::Center),
            "end" => Ok(Align::End),
            "stretch" => Ok(Align::Stretch),
            _ => Err(self.is_not(what)),
        }
    }

    fn function(&self) -> Result<Function, String> {
        match self {
            Prop::One(Value::Function(f)) => Ok(f.clone()),
            _ => Err(self.is_not("a function")),
        }
    }

    fn source(&self) -> Result<Source, String> {
        match self {
            Prop::One(Value::String(_)) => Ok(Source::Text(self.text("text")?.into())),
            Prop::One(Value::UserData(data)) => match data.borrow::<Handle>() {
                Ok(handle) => Ok(Source::Metric(handle.metric)),
                Err(_) => Err(self.is_not("a value")),
            },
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

/// The styles of a drawn line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    Single,
    Double,
    Heavy,
    Rounded,
    Ascii,
}

impl LineStyle {
    pub const ALL: [LineStyle; 5] = [
        LineStyle::Single,
        LineStyle::Double,
        LineStyle::Heavy,
        LineStyle::Rounded,
        LineStyle::Ascii,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LineStyle::Single => "single",
            LineStyle::Double => "double",
            LineStyle::Heavy => "heavy",
            LineStyle::Rounded => "rounded",
            LineStyle::Ascii => "ascii",
        }
    }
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
}

/// What an element is shown with, besides its own properties.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub values: Rc<Values>,
    pub joined: JoinedEmoji,
}

impl Source {
    /// The value as text; None when it is absent.
    fn written(&self, context: &Context) -> Option<String> {
        match self {
            Source::Text(text) => Some(text.to_string()),
            Source::Number(n) => Some(n.to_string()),
            Source::Metric(m) => context.values.get(m.key).map(|v| format_value(v, false)),
        }
    }
}

/// An element's properties, read.
#[derive(Clone, Debug, Default)]
pub struct Spec {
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
    pub value: Option<Source>,
    pub ellipsis: Ellipsis,
    /// The cell of its grid it asks for.
    pub cell: Wish,
    pub columns: Option<Vec<Track>>,
    pub rows: Option<Vec<Track>>,
    /// The empty room between columns and between rows.
    pub spacing: [usize; 2],
    pub dividers: Option<Dividers>,
}

impl Spec {
    /// Reads the properties, whose names are already known to be ones of the element.
    pub fn read(props: &[(&'static str, Prop)]) -> Result<Spec, String> {
        let mut spec = Spec::default();
        for (name, prop) in props {
            spec.set(name, prop).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(spec)
    }

    fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "ch_width" => self.width.fixed = Some(prop.cells()?),
            "min_ch_width" => self.width.min = Some(prop.cells()?),
            "max_ch_width" => self.width.max = Some(prop.cells()?),
            "ch_height" => self.height.fixed = Some(prop.cells()?),
            "min_ch_height" => self.height.min = Some(prop.cells()?),
            "max_ch_height" => self.height.max = Some(prop.cells()?),
            "grow" => {
                let grow = prop.number("a number")?;
                if grow < 0.0 {
                    return Err(prop.is_not("a number of 0 or more"));
                }
                self.grow = grow;
            }
            "priority" => self.priority = Some(prop.number("a number")?),
            "align" => self.align = Some(prop.align()?),
            "valign" => self.valign = Some(prop.align()?),
            "color" => self.color = Some(prop.color()?),
            "background" => self.background = Some(prop.color()?),
            "link" => {
                let what = "an https: or http: address";
                let link = Link::new(&prop.text(what)?);
                self.link = Some(link.ok_or_else(|| prop.is_not(what))?);
            }
            "on_click" => self.on_click = Some(prop.function()?),
            "value" => self.value = Some(prop.source()?),
            "ellipsis" => self.ellipsis = prop.ellipsis()?,
            "col" => self.cell.col = Some(prop.tracks()? - 1),
            "row" => self.cell.row = Some(prop.tracks()? - 1),
            "col_span" => self.cell.col_span = prop.tracks()?,
            "row_span" => self.cell.row_span = prop.tracks()?,
            "column_defs" => self.columns = Some(prop.track_defs()?),
            "row_defs" => self.rows = Some(prop.track_defs()?),
            "spacing" => self.spacing = prop.spacing()?,
            "dividers" => self.dividers = Some(prop.dividers()?),
            _ => return Err("no such property".into()),
        }
        Ok(())
    }

    /// The metrics it shows.
    pub fn metrics(&self) -> impl Iterator<Item = &'static Metric> {
        self.value.iter().filter_map(|source| match source {
            Source::Metric(m) => Some(*m),
            _ => None,
        })
    }

    /// The text it shows, as it may be drawn.
    pub fn text(&self, context: &Context) -> String {
        let text = self.value.as_ref().and_then(|v| v.written(context));
        printable(&text.unwrap_or_default(), context.joined).into_owned()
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

    /// What the content of an element without children needs along `axis`.
    pub fn content(&self, axis: usize, context: &Context) -> Claim {
        let text = self.text(context);
        let bounded = self.metrics().next().and_then(|m| type_width(m.kind));
        let (nat, min) = match bounded {
            _ if text.is_empty() => (0, 0),
            _ if axis == 1 => (1, 1),
            Some(width) => (width.natural, width.min),
            None => (vlen(&text), 1),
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
