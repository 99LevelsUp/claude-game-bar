//! What an element's properties mean: which there are, what a change of one touches, and their
//! values read once into Rust types.

use std::rc::Rc;

use mlua::{Function, Value};

use super::metrics::Handle;
use crate::cells::{Link, Rgba, printable};
use crate::metrics::catalogue::Metric;
use crate::metrics::format::{format_value, type_width};
use crate::metrics::value::Values;
use crate::text::{JoinedEmoji, vlen};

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
    ("color", Change::Look),
    ("grow", Change::Size),
    ("link", Change::Look),
    ("max_ch_height", Change::Size),
    ("max_ch_width", Change::Size),
    ("min_ch_height", Change::Size),
    ("min_ch_width", Change::Size),
    ("on_click", Change::Look),
    ("priority", Change::Size),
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
            Kind::Grid => &[],
            Kind::Text => &[("value", Change::Size)],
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
    /// The natural and the smallest size of an element that needs `natural` and at least `min`.
    fn apply(self, natural: usize, min: usize) -> (usize, usize) {
        if let Some(fixed) = self.fixed {
            return (fixed, fixed);
        }
        let least = self.min.unwrap_or(0);
        let most = self.max.unwrap_or(usize::MAX).max(least);
        let min = self.min.unwrap_or(min).min(most);
        (natural.clamp(min, most), min)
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

    /// The size of an element without children.
    pub fn measure_own(&self, context: &Context) -> Measured {
        let bounded = self.metrics().next().and_then(|m| type_width(m.kind));
        let text = self.text(context);
        let (natural, min) = match bounded {
            _ if text.is_empty() => (0, 0),
            Some(width) => (width.natural, width.min),
            None => (vlen(&text), 1),
        };
        self.measure(Measured {
            ch_width: natural,
            min_ch_width: min,
            max_ch_width: natural,
            ch_height: usize::from(natural > 0),
            min_ch_height: usize::from(natural > 0),
        })
    }

    /// The size of an element whose content has the size `content`.
    pub fn measure(&self, content: Measured) -> Measured {
        let (ch_width, min_ch_width) = self.width.apply(content.ch_width, content.min_ch_width);
        let (ch_height, min_ch_height) =
            self.height.apply(content.ch_height, content.min_ch_height);
        let max = self.width.fixed.or(self.width.max);
        Measured {
            ch_width,
            min_ch_width,
            max_ch_width: max.unwrap_or(content.max_ch_width).max(ch_width),
            ch_height,
            min_ch_height,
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
