//! The elements that show how much: `bar` in eighths of a cell and `meter` in whole glyphs. Both
//! light a piece of the way from `min` to `max`, from `low` to `high` or up to a `value`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use mlua::{Function, Value};

use super::element::{Context, Kind, Prop, Source};
use super::layout::Rect;
use crate::cells::{Cells, Gradient, Ink, Link, Rgba, printable};
use crate::glyph_sets::GlyphSets;
use crate::metrics::value::Kind as ValueKind;
use crate::text::vlen;

/// From which value on which colour, in ascending order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thresholds(Vec<(f64, Rgba)>);

impl Thresholds {
    pub fn read(prop: &Prop) -> Result<Thresholds, String> {
        let what = "a table of colours by the value they start at";
        let mut all = Vec::new();
        for (key, color) in prop.entries(what)? {
            let from = super::element::number(key).ok_or_else(|| prop.is_not(what))?;
            all.push((from, color.color()?));
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Thresholds(all))
    }

    pub fn at(&self, n: f64) -> Option<Rgba> {
        let reached = self.0.iter().rev().find(|(from, _)| n >= *from);
        reached.map(|(_, color)| *color)
    }
}

/// How many points of a skin's own scale are taken; between them it is a straight line.
pub const SAMPLES: usize = 1024;

/// A skin's own scale.
#[derive(Clone, Debug, PartialEq)]
pub struct Samples(Vec<f64>);

impl Samples {
    /// None unless there are as many as there should be.
    pub fn new(points: Vec<f64>) -> Option<Samples> {
        let points: Vec<_> = points.into_iter().map(|p| p.clamp(0.0, 1.0)).collect();
        (points.len() == SAMPLES).then_some(Samples(points))
    }

    fn at(&self, x: f64) -> f64 {
        let along = x * (SAMPLES - 1) as f64;
        let i = (along as usize).min(SAMPLES - 2);
        self.0[i] + (self.0[i + 1] - self.0[i]) * (along - i as f64)
    }
}

/// How the way from `min` to `max` is divided.
#[derive(Clone, Debug, Default)]
pub enum Curve {
    #[default]
    Linear,
    Log,
    /// The skin's own; None until its samples are taken.
    Own(Option<Rc<Samples>>),
}

impl Curve {
    /// Where `x` lies between `min` and `max`, from 0 to 1. The logarithm is computed here and not
    /// by the platform, so that every machine draws the same.
    pub fn at(&self, x: f64, min: f64, max: f64) -> f64 {
        if min >= max {
            return 0.0;
        }
        let x = x.clamp(min, max);
        let straight = (x - min) / (max - min);
        match self {
            Curve::Linear | Curve::Own(None) => straight,
            Curve::Log if min <= 0.0 => 0.0,
            Curve::Log => (libm::log(x / min) / libm::log(max / min)).clamp(0.0, 1.0),
            Curve::Own(Some(samples)) => samples.at(straight),
        }
    }
}

/// The scales of one skin.
#[derive(Clone, Default)]
pub struct Scales {
    /// The addresses of the library's functions `linear` and `log`, which are never called.
    linear: usize,
    log: usize,
    own: HashMap<usize, (Function, Option<Rc<Samples>>)>,
}

fn address(function: &Function) -> usize {
    function.to_pointer() as usize
}

impl Scales {
    pub fn new(linear: &Function, log: &Function) -> Scales {
        Scales {
            linear: address(linear),
            log: address(log),
            own: HashMap::new(),
        }
    }

    pub fn curve(&mut self, scale: &Function) -> Curve {
        match address(scale) {
            at if at == self.linear => Curve::Linear,
            at if at == self.log => Curve::Log,
            at => {
                let own = self.own.entry(at).or_insert_with(|| (scale.clone(), None));
                Curve::Own(own.1.clone())
            }
        }
    }

    pub fn has_new(&self) -> bool {
        self.own.values().any(|(_, samples)| samples.is_none())
    }

    pub fn set(&mut self, scale: &Function, samples: Rc<Samples>) {
        self.own
            .insert(address(scale), (scale.clone(), Some(samples)));
    }

    /// Lets go of those that none of `levels` has.
    pub fn keep_those_of<'a>(&mut self, levels: impl Iterator<Item = &'a Level>) {
        if !self.own.is_empty() {
            let used: HashSet<_> = levels
                .filter_map(|l| l.scale.as_ref())
                .map(address)
                .collect();
            self.own.retain(|at, _| used.contains(at));
        }
    }
}

/// From which end a value counts, and so along which axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Direction {
    #[default]
    Left,
    Right,
    Up,
    Down,
}

/// The glyphs of a meter.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Glyphs {
    full: String,
    /// None for a meter that rounds to whole ones.
    half: Option<String>,
    empty: String,
}

impl Glyphs {
    fn read(prop: &Prop) -> Result<Glyphs, String> {
        let what = "a table with the texts full, half and empty";
        let mut glyphs = Glyphs::default();
        for (key, text) in prop.entries(what)? {
            let name = match key {
                Value::String(name) => name.to_string_lossy(),
                _ => return Err(prop.is_not(what)),
            };
            let text = text.text("a text")?;
            match name.as_str() {
                "full" => glyphs.full = text,
                "half" => glyphs.half = Some(text),
                "empty" => glyphs.empty = text,
                _ => return Err(prop.is_not(what)),
            }
        }
        Ok(glyphs)
    }
}

impl Default for Glyphs {
    fn default() -> Glyphs {
        Glyphs {
            full: "■".into(),
            half: None,
            empty: "□".into(),
        }
    }
}

/// The properties of an element that shows numbers in a range.
#[derive(Clone, Debug)]
pub struct Level {
    min: Option<Source>,
    max: Option<Source>,
    value: Option<Source>,
    low: Option<Source>,
    high: Option<Source>,
    pub fallback: Option<f64>,
    direction: Direction,
    pub scale: Option<Function>,
    /// What `scale` stands for.
    pub curve: Curve,
    pub colors: Thresholds,
    /// Colours along the whole way from `min` to `max`.
    pub gradient: Option<Gradient>,
    track: Option<Rgba>,
    glyphs: Glyphs,
    count: usize,
}

impl Default for Level {
    fn default() -> Level {
        Level {
            min: None,
            max: None,
            value: None,
            low: None,
            high: None,
            fallback: None,
            direction: Direction::default(),
            scale: None,
            curve: Curve::default(),
            colors: Thresholds::default(),
            gradient: None,
            track: None,
            glyphs: Glyphs::default(),
            count: 10,
        }
    }
}

/// The lit piece of the way, each end from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    low: f64,
    high: f64,
    /// What its colour goes by.
    level: f64,
    /// Whether it is drawn even when it is shorter than anything that can be.
    is_mark: bool,
}

impl Segment {
    /// The piece in steps, of which the whole way has `steps`.
    fn steps(&self, steps: usize) -> (usize, usize) {
        let of = |end: f64| (end * steps as f64).round() as usize;
        // A scale of the skin may fall.
        let (low, high) = (of(self.low), of(self.high));
        (low.min(high), low.max(high))
    }
}

/// The part of `low..high` that lies in the cell `i` of `size` steps.
pub fn within((low, high): (usize, usize), i: usize, size: usize) -> (usize, usize) {
    let of = |end: usize| end.saturating_sub(i * size).min(size);
    (of(low), of(high))
}

const LEFT: [&str; 9] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];
const LOWER: [&str; 9] = ["", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

/// What marks a place in a cell: thin, thick and without the glyph set `box`.
type Needles = [&'static str; 3];

fn needle(needles: Needles, is_thick: bool, glyphs: GlyphSets) -> &'static str {
    needles[if glyphs.has("box") {
        usize::from(is_thick)
    } else {
        2
    }]
}

const ACROSS: Needles = ["─", "━", "-"];

/// Draws the eighths `from..to` of a cell, of which `partial` has the glyphs from its start on.
fn draw_eighths(
    (x, y): (usize, usize),
    (from, to): (usize, usize),
    (partial, needles): ([&str; 9], Needles),
    ink: &Ink,
    glyphs: GlyphSets,
    cells: &mut Cells,
) {
    let glyph = match (from, to) {
        _ if from == to => return,
        (0, to) => partial[to],
        // Only a left or lower part of a cell can be drawn: here it is the empty one.
        (from, 8) if cells.draw_around(x, y, partial[from], ink) => return,
        (from, 8) if from <= 4 => partial[8],
        (_, 8) => return,
        _ => needle(needles, to - from > 2, glyphs),
    };
    cells.draw(x, y, glyph, ink);
}

/// Draws the eighths `from..to` of a cell, counted from its bottom.
pub fn draw_upright(
    at: (usize, usize),
    part: (usize, usize),
    ink: &Ink,
    glyphs: GlyphSets,
    cells: &mut Cells,
) {
    draw_eighths(at, part, (LOWER, ACROSS), ink, glyphs, cells);
}

impl Level {
    /// Takes in one property; those of all elements are not among them.
    pub fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "min" => self.min = Some(prop.quantity()?),
            "max" => self.max = Some(prop.quantity()?),
            "value" => self.value = Some(prop.quantity()?),
            "low" => self.low = Some(prop.quantity()?),
            "high" => self.high = Some(prop.quantity()?),
            "fallback" => self.fallback = Some(prop.number("a number")?),
            "direction" => {
                let what = "one of left, right, up, down";
                self.direction = match prop.text(what)?.as_str() {
                    "left" => Direction::Left,
                    "right" => Direction::Right,
                    "up" => Direction::Up,
                    "down" => Direction::Down,
                    _ => return Err(prop.is_not(what)),
                };
            }
            "scale" => self.scale = Some(prop.function()?),
            "colors" => self.colors = Thresholds::read(prop)?,
            "track" => self.track = Some(prop.color()?),
            "glyphs" => self.glyphs = Glyphs::read(prop)?,
            "count" => self.count = prop.tracks()?,
            _ => return Err("there is no such property".into()),
        }
        Ok(())
    }

    /// Whether the properties go together.
    pub fn check(&self, kind: Kind) -> Result<(), String> {
        if self.value.is_some() && (self.low.is_some() || self.high.is_some()) {
            return Err("value: it has a value, or low and high, not both".into());
        }
        let shown = [&self.value, &self.low, &self.high].into_iter().flatten();
        for source in shown {
            if let Some(m) = source.metric()
                && self.max.is_none()
                && !matches!(m.kind, ValueKind::Percent | ValueKind::Ratio)
            {
                return Err(format!("max: {} has no end of its own, so say one", m.key));
            }
        }
        let fixed = |source: &Option<Source>, default| match source {
            None => default,
            Some(Source::Number(n)) => Some(*n),
            Some(_) => None,
        };
        let (min, max) = (
            fixed(&self.min, Some(0.0)),
            // A graph ends where its numbers do.
            fixed(&self.max, (kind != Kind::Graph).then_some(100.0)),
        );
        if matches!(self.curve, Curve::Log) && min.is_some_and(|min| min <= 0.0) {
            return Err("min: the scale log needs one above 0".into());
        }
        if min.zip(max).is_some_and(|(min, max)| min >= max) {
            return Err("max: it is not above min".into());
        }
        Ok(())
    }

    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        let sources = [&self.min, &self.max, &self.value, &self.low, &self.high];
        sources.into_iter().flatten()
    }

    /// Its two ends, `natural` where the skin gives none; None while a metric that is one is
    /// absent.
    pub fn range(&self, context: &Context, natural: (f64, f64)) -> Option<(f64, f64)> {
        let min = end(self.min.as_ref(), natural.0, context)?;
        Some((min, end(self.max.as_ref(), natural.1, context)?))
    }

    fn segment(&self, context: &Context) -> Option<Segment> {
        let (min, max) = self.range(context, (0.0, 100.0))?;
        let (low, high, level) = if let Some(value) = &self.value {
            let value = value.number(context).or(self.fallback)?;
            match self.direction {
                Direction::Left | Direction::Up => (min, value, value),
                Direction::Right | Direction::Down => (value, max, value),
            }
        } else if self.low.is_some() || self.high.is_some() {
            let low = end(self.low.as_ref(), min, context).or(self.fallback)?;
            let high = end(self.high.as_ref(), max, context).or(self.fallback)?;
            (low, high, if self.high.is_some() { high } else { low })
        } else {
            return None;
        };
        let at = |x| self.curve.at(x, min, max);
        Some(Segment {
            low: at(low.min(high)),
            high: at(high.max(low)),
            level,
            is_mark: self.value.is_none(),
        })
    }

    fn is_vertical(&self) -> bool {
        matches!(self.direction, Direction::Up | Direction::Down)
    }

    fn glyph_width(&self, context: &Context) -> usize {
        let Glyphs { full, half, empty } = &self.glyphs;
        let all = [Some(full), half.as_ref(), Some(empty)];
        let widths = all.into_iter().flatten();
        widths
            .map(|g| vlen(&printable(g, context.joined)))
            .max()
            .unwrap_or(0)
    }

    /// Its natural and its least size along `axis`; 0 when there is nothing to show.
    pub fn size(
        &self,
        kind: Kind,
        axis: usize,
        spacing: [usize; 2],
        context: &Context,
    ) -> (usize, usize) {
        if self.segment(context).is_none() {
            return (0, 0);
        }
        let is_along = (axis == 1) == self.is_vertical();
        match (kind, is_along) {
            (Kind::Meter, true) => {
                let one = if axis == 0 {
                    self.glyph_width(context)
                } else {
                    1
                };
                let least = self.count * one;
                (least + (self.count - 1) * spacing[axis], least)
            }
            (Kind::Meter, false) if axis == 0 => {
                let width = self.glyph_width(context);
                (width, width)
            }
            (_, true) => ([10, 4][axis], 1),
            (_, false) => (1, 1),
        }
    }

    /// Draws it into the cells `rect`. `color` and `link` are those of the element, `spacing` the
    /// room between the glyphs of a meter.
    pub fn draw(
        &self,
        kind: Kind,
        rect: Rect,
        (color, link): (Option<Rgba>, Option<&Link>),
        spacing: [usize; 2],
        context: &Context,
        cells: &mut Cells,
    ) {
        let Some(segment) = self.segment(context) else {
            return;
        };
        let ink = |i: usize, count: usize| {
            let along = self.gradient.as_ref().map(|g| g.at(i, count));
            Ink {
                color: self.colors.at(segment.level).or(along).or(color),
                link: link.cloned(),
                ..Ink::default()
            }
        };
        if kind == Kind::Meter {
            self.draw_meter(rect, segment, ink, spacing, context, cells);
        } else {
            self.draw_bar(rect, segment, ink, context.glyphs, cells);
        }
    }

    fn draw_bar(
        &self,
        rect: Rect,
        segment: Segment,
        ink: impl Fn(usize, usize) -> Ink,
        glyphs: GlyphSets,
        cells: &mut Cells,
    ) {
        if let Some(track) = self.track {
            cells.fill(rect.x, rect.y, rect.width, rect.height, track);
        }
        let is_vertical = self.is_vertical();
        let (length, across, partial, needles) = if is_vertical {
            (rect.height, rect.width, LOWER, ACROSS)
        } else {
            (rect.width, rect.height, LEFT, ["│", "┃", "|"])
        };
        if length == 0 {
            return;
        }
        let grain = glyphs.grain();
        let ends = segment.steps(length * 8 / grain);
        let ends = (ends.0 * grain, ends.1 * grain);
        let mark = (segment.is_mark && ends.0 == ends.1).then(|| (ends.0 / 8).min(length - 1));
        let bottom = rect.y + rect.height;
        let shown = cells.visible(rect.y..bottom);
        let (along, across) = if is_vertical {
            (bottom - shown.end..bottom - shown.start, 0..across)
        } else {
            (0..length, shown.start - rect.y..shown.end - rect.y)
        };
        for i in along {
            let part = within(ends, i, 8);
            let ink = ink(i, length);
            for j in across.clone() {
                let (x, y) = if is_vertical {
                    (rect.x + j, rect.y + length - 1 - i)
                } else {
                    (rect.x + i, rect.y + j)
                };
                if mark == Some(i) {
                    cells.draw(x, y, needle(needles, false, glyphs), &ink);
                } else {
                    draw_eighths((x, y), part, (partial, needles), &ink, glyphs, cells);
                }
            }
        }
    }

    fn draw_meter(
        &self,
        rect: Rect,
        segment: Segment,
        ink: impl Fn(usize, usize) -> Ink,
        spacing: [usize; 2],
        context: &Context,
        cells: &mut Cells,
    ) {
        let is_vertical = self.is_vertical();
        let width = self.glyph_width(context);
        let (length, one, spacing) = if is_vertical {
            (rect.height, 1, spacing[1])
        } else {
            (rect.width, width, spacing[0])
        };
        if width == 0 || width > rect.width || rect.height == 0 {
            return;
        }
        // The empty room goes before any glyph does.
        let left = length.saturating_sub(self.count * one);
        let gap = left.checked_div(self.count - 1).unwrap_or(0).min(spacing);
        let steps = 1 + usize::from(self.glyphs.half.is_some());
        let ends = segment.steps(self.count * steps);
        let mark =
            (segment.is_mark && ends.0 == ends.1).then(|| (ends.0 / steps).min(self.count - 1));
        for i in 0..self.count {
            let at = i * (one + gap);
            if at + one > length {
                break;
            }
            let (from, to) = within(ends, i, steps);
            let glyph = match to - from {
                _ if mark == Some(i) => &self.glyphs.full,
                0 => &self.glyphs.empty,
                lit if lit < steps => self.glyphs.half.as_ref().unwrap_or(&self.glyphs.full),
                _ => &self.glyphs.full,
            };
            let (x, y) = if is_vertical {
                (rect.x, rect.y + length - 1 - at)
            } else {
                (rect.x + at, rect.y)
            };
            cells.draw(x, y, glyph, &ink(i, self.count));
        }
    }
}

/// The number at one end, `default` where the skin gives none; None while its metric is absent.
fn end(source: Option<&Source>, default: f64, context: &Context) -> Option<f64> {
    source.map_or(Some(default), |source| source.number(context))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_machine_computes_the_same_scales() {
        let sum = |curve: Curve, min: f64, max: f64| {
            let all = (0..SAMPLES).map(|i| min + (max - min) * i as f64 / 1023.0);
            // FNV-1a over the bits of the results.
            all.map(|x| curve.at(x, min, max).to_bits())
                .fold(0xcbf2_9ce4_8422_2325_u64, |sum, bits| {
                    (sum ^ bits).wrapping_mul(0x100_0000_01b3)
                })
        };
        assert_eq!(
            [
                sum(Curve::Linear, 0.0, 100.0),
                sum(Curve::Log, 1.0, 100.0),
                sum(Curve::Log, 0.3, 7e5),
            ],
            [
                18317640759880504601,
                19374605086144820,
                12084995410309612706
            ]
        );
    }

    #[test]
    fn a_scale_starts_and_ends_with_its_range() {
        let half = Samples::new((0..SAMPLES).map(|i| i as f64 / 2046.0).collect()).unwrap();
        for (curve, end) in [
            (Curve::Linear, 1.0),
            (Curve::Log, 1.0),
            (Curve::Own(Some(Rc::new(half))), 0.5),
        ] {
            assert_eq!(curve.at(-5.0, 1.0, 100.0), 0.0);
            assert_eq!(curve.at(1.0, 1.0, 100.0), 0.0);
            assert_eq!(curve.at(100.0, 1.0, 100.0), end);
            assert_eq!(curve.at(1e9, 1.0, 100.0), end);
        }
        assert!((Curve::Log.at(10.0, 1.0, 100.0) - 0.5).abs() < 1e-12);
        assert_eq!(Curve::Log.at(5.0, 0.0, 10.0), 0.0);
        assert_eq!(Curve::Linear.at(5.0, 5.0, 5.0), 0.0);
        assert_eq!(Samples::new(vec![0.0; 3]), None);
    }
}
