//! What the element `graph` shows: a series of numbers as bars, as an area or as a line.

use super::element::{Context, Prop, Source};
use super::layout::Rect;
use super::level::{Level, draw_upright, within};
use crate::cells::{Cells, Ink, Link, Rgba};
use crate::glyph_sets::GlyphSets;
use crate::metrics::value::{Kind, MetricValue};

/// Where the numbers come from.
#[derive(Clone, Debug)]
enum Series {
    /// Those written in the skin, the oldest first.
    Plain(Vec<f64>),
    /// Those of a metric that is a list, or of a history.
    Live(Source),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// A bar for each number.
    Bars,
    /// Filled from the bottom or from `base`.
    #[default]
    Area,
    /// Its upper edge alone.
    Line,
}

/// What a cell is divided into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    /// Eight steps up, one number across.
    Block,
    /// Four dots up and two across.
    Braille,
    Octant,
}

impl Style {
    /// The steps up in one cell.
    fn steps(self) -> usize {
        if self == Style::Block { 8 } else { 4 }
    }

    /// The numbers beside each other in one cell.
    fn across(self) -> usize {
        if self == Style::Block { 1 } else { 2 }
    }
}

/// The properties of a `graph` that are its own.
#[derive(Clone, Debug)]
pub struct Graph {
    values: Option<Series>,
    mode: Mode,
    style: Option<Style>,
    /// From which number bars and an area are filled; None for the bottom.
    base: Option<Source>,
    bar_width: usize,
}

impl Default for Graph {
    fn default() -> Graph {
        Graph {
            values: None,
            mode: Mode::default(),
            style: None,
            base: None,
            bar_width: 1,
        }
    }
}

/// The width of a history, which has no size of its own, and its least one.
const WIDTH: (usize, usize) = (15, 4);

/// The numbers as `count` ones: neighbours become their mean.
fn averaged(values: &[f64], count: usize) -> Vec<f64> {
    let n = values.len();
    let part = |i: usize| &values[i * n / count..(i + 1) * n / count];
    let mean = |part: &[f64]| part.iter().sum::<f64>() / part.len() as f64;
    (0..count).map(|i| mean(part(i))).collect()
}

/// The steps that the number at `top` fills in a line, from the one before it on, so that the line
/// holds together.
fn stroke(before: Option<usize>, top: usize) -> (usize, usize) {
    match before {
        Some(b) if b < top => (b, top),
        Some(b) if b > top => (top - 1, b - 1),
        _ => (top - 1, top),
    }
}

/// The steps of `steps` that a number fills from the base on, where both lie from 0 to 1. Unless
/// `is_least_shown`, a number that is the base itself fills none.
fn from_base(at: f64, base: f64, steps: usize, is_least_shown: bool) -> (usize, usize) {
    let of = |at: f64| (at * steps as f64).round() as usize;
    let (top, base_step) = (of(at), of(base));
    if top != base_step {
        return (top.min(base_step), top.max(base_step));
    }
    // What is only little is seen.
    let is_up = at > base || (at == base && is_least_shown);
    match base_step {
        _ if at == base && !is_least_shown => (base_step, base_step),
        step if (is_up && step < steps) || step == 0 => (step, step + 1),
        step => (step - 1, step),
    }
}

/// The dots of one column of a cell, counted from the bottom, as bits.
fn dots((from, to): (usize, usize), row: usize, bits: [u8; 4]) -> u8 {
    let (from, to) = within((from, to), row, 4);
    bits[from..to.max(from)].iter().sum()
}

/// The dots of a braille cell as Unicode numbers them, the left column and the right one from the
/// bottom.
const BRAILLE: [[u8; 4]; 2] = [[0x40, 0x04, 0x02, 0x01], [0x80, 0x20, 0x10, 0x08]];
/// The eighths of an octant cell, which are numbered by rows from the top.
const OCTANT: [[u8; 4]; 2] = [[0x40, 0x10, 0x04, 0x01], [0x80, 0x20, 0x08, 0x02]];

/// The octant patterns that Unicode has elsewhere, in their order. A single eighth in a corner is
/// drawn as a quarter here: it belongs to the set `sixteenth`, see [`CORNERS`].
const ELSEWHERE: [(u8, char); 26] = [
    (0, ' '),
    (1, '▘'),
    (2, '▝'),
    (3, '\u{1fb82}'),
    (5, '▘'),
    (10, '▝'),
    (15, '▀'),
    (20, '\u{1fbe6}'),
    (40, '\u{1fbe7}'),
    (63, '\u{1fb85}'),
    (64, '▖'),
    (80, '▖'),
    (85, '▌'),
    (90, '▞'),
    (95, '▛'),
    (128, '▗'),
    (160, '▗'),
    (165, '▚'),
    (170, '▐'),
    (175, '▜'),
    (192, '▂'),
    (240, '▄'),
    (245, '▙'),
    (250, '▟'),
    (252, '▆'),
    (255, '█'),
];

/// The single eighths in the corners as they are.
const CORNERS: [(u8, char); 4] = [
    (1, '\u{1cea8}'),
    (2, '\u{1ceab}'),
    (64, '\u{1cea3}'),
    (128, '\u{1cea0}'),
];

fn octant(pattern: u8, has_corners: bool) -> char {
    if has_corners && let Some((_, corner)) = CORNERS.iter().find(|(p, _)| *p == pattern) {
        return *corner;
    }
    match ELSEWHERE.binary_search_by_key(&pattern, |(p, _)| *p) {
        Ok(at) => ELSEWHERE[at].1,
        // The others follow one another without them.
        Err(before) => char::from_u32(0x1cd00 + u32::from(pattern) - before as u32).unwrap_or(' '),
    }
}

fn braille(pattern: u8) -> char {
    char::from_u32(0x2800 + u32::from(pattern)).unwrap_or(' ')
}

impl Graph {
    /// Takes in one property; those of all elements and of all levels are not among them.
    pub fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "values" => self.values = Some(Graph::series(prop)?),
            "mode" => {
                let what = "one of bars, area, line";
                self.mode = match prop.text(what)?.as_str() {
                    "bars" => Mode::Bars,
                    "area" => Mode::Area,
                    "line" => Mode::Line,
                    _ => return Err(prop.is_not(what)),
                };
            }
            "style" => {
                let what = "one of block, braille, octant";
                self.style = Some(match prop.text(what)?.as_str() {
                    "block" => Style::Block,
                    "braille" => Style::Braille,
                    "octant" => Style::Octant,
                    _ => return Err(prop.is_not(what)),
                });
            }
            "base" => self.base = Some(prop.quantity()?),
            "bar_ch_width" => self.bar_width = prop.tracks()?,
            _ => return Err("there is no such property".into()),
        }
        Ok(())
    }

    fn series(prop: &Prop) -> Result<Series, String> {
        let what = "a list of numbers, a metric that is one or a history";
        if let Prop::Table(_) = prop {
            let numbers = prop.list(what)?.into_iter();
            let numbers = numbers.map(|n| n.number("a number"));
            return Ok(Series::Plain(numbers.collect::<Result<_, _>>()?));
        }
        match prop.source() {
            Ok(Source::History(h)) => Ok(Series::Live(Source::History(h))),
            Ok(Source::Metric(m)) if matches!(m.kind, Kind::Series | Kind::Counts) => {
                Ok(Series::Live(Source::Metric(m)))
            }
            Ok(Source::Metric(m)) => Err(format!("{} is not a list of numbers", m.key)),
            _ => Err(prop.is_not(what)),
        }
    }

    /// Whether the properties go together.
    pub fn check(&self) -> Result<(), String> {
        if self.mode == Mode::Line && self.style == Some(Style::Block) {
            return Err("style: a line has the style braille or octant".into());
        }
        if self.mode == Mode::Line && self.base.is_some() {
            return Err("base: a line is not filled".into());
        }
        Ok(())
    }

    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        let values = self.values.iter().filter_map(|values| match values {
            Series::Live(source) => Some(source),
            Series::Plain(_) => None,
        });
        values.chain(&self.base)
    }

    /// How it is drawn with the glyphs there are.
    fn look(&self, glyphs: GlyphSets) -> (Mode, Style) {
        let style = self.style.unwrap_or(match self.mode {
            Mode::Bars => Style::Block,
            _ => Style::Braille,
        });
        match (self.mode, style) {
            (mode, Style::Octant) if glyphs.has("octant") => (mode, Style::Octant),
            (mode, Style::Braille | Style::Octant) if glyphs.has("braille") => {
                (mode, Style::Braille)
            }
            // Blocks draw no line.
            (Mode::Line, _) => (Mode::Area, Style::Block),
            (mode, _) => (mode, Style::Block),
        }
    }

    /// The numbers of a list; empty for a history, and for a metric that is absent.
    fn list(&self, context: &Context) -> Vec<f64> {
        match &self.values {
            Some(Series::Plain(numbers)) => numbers.clone(),
            Some(Series::Live(Source::Metric(m))) => match context.values.get(m.key) {
                Some(MetricValue::Series(numbers)) => numbers.clone(),
                Some(MetricValue::Counts(counts)) => counts.iter().map(|(_, n)| *n).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Its natural and its least size along `axis`; 0 when there is nothing to show.
    pub fn size(&self, axis: usize, spacing: [usize; 2], context: &Context) -> (usize, usize) {
        let is_bars = self.mode == Mode::Bars;
        let width = if let Some(Series::Live(Source::History(_))) = &self.values {
            (WIDTH.0.max(self.bar_width), WIDTH.1)
        } else {
            match self.list(context).len() {
                0 => (0, 0),
                n if is_bars => (
                    n * (self.bar_width + spacing[0]) - spacing[0],
                    self.bar_width,
                ),
                n => (n.div_ceil(self.look(context.glyphs).1.across()), 1),
            }
        };
        if axis == 0 {
            width
        } else {
            (width.0.min(1), width.0.min(1))
        }
    }

    /// The numbers to show where there is room for `room` of them; None for the room before the
    /// first one, and for a gap that `fallback` does not fill.
    fn samples(&self, room: usize, fallback: Option<f64>, context: &Context) -> Vec<Option<f64>> {
        if let Some(Series::Live(Source::History(h))) = &self.values {
            let columns = context.histories.columns(h, room).into_iter();
            return columns.map(|n| n.or(fallback)).collect();
        }
        let list = self.list(context);
        if list.is_empty() && self.mode != Mode::Bars {
            return vec![fallback; room];
        }
        let over = list.len().saturating_sub(room);
        if self.mode != Mode::Bars {
            // The newest ones, at the right.
            let before = std::iter::repeat_n(None, room.saturating_sub(list.len()));
            return before
                .chain(list[over..].iter().map(|n| Some(*n)))
                .collect();
        }
        let shown = if over > 0 {
            averaged(&list, room)
        } else {
            list
        };
        shown.into_iter().map(Some).collect()
    }

    /// The range of the numbers when the skin gives none: that of their type, or up to the largest.
    fn natural(&self, samples: &[Option<f64>]) -> (f64, f64) {
        match &self.values {
            Some(Series::Live(Source::Metric(m))) if m.kind == Kind::Series => (0.0, 1.0),
            Some(Series::Live(Source::History(h))) if h.kind() == Kind::Percent => (0.0, 100.0),
            _ => samples
                .iter()
                .flatten()
                .fold((0.0, 0.0), |(min, max), n| (n.min(min), n.max(max))),
        }
    }

    /// Draws it into the cells `rect`. `color` and `link` are those of the element, `spacing` the
    /// room between bars. Over a background of its own the least number is that alone.
    pub fn draw(
        &self,
        rect: Rect,
        level: &Level,
        (color, link, has_background): (Option<Rgba>, Option<&Link>, bool),
        spacing: [usize; 2],
        context: &Context,
        cells: &mut Cells,
    ) {
        let (mode, style) = self.look(context.glyphs);
        let is_bars = mode == Mode::Bars;
        let bar = self.bar_width + spacing[0];
        let room = if is_bars {
            (rect.width + spacing[0]) / bar
        } else {
            rect.width * style.across()
        };
        if room == 0 || rect.height == 0 {
            return;
        }
        let samples = self.samples(room, level.fallback, context);
        let base = self.base.as_ref().map(|base| base.number(context));
        if base == Some(None) {
            return;
        }
        let base = base.flatten();
        let (min, max) = self.natural(&samples);
        let natural = base.map_or((min, max), |base| (min.min(base), max.max(base)));
        let Some(range) = level.range(context, natural) else {
            return;
        };
        let bottom = rect.y + rect.height;
        let shown = cells.visible(rect.y..bottom);
        let steps = rect.height * style.steps();
        let grain = match style {
            Style::Block => context.glyphs.grain(),
            _ => 1,
        };
        let has_corners = context.glyphs.has("sixteenth");
        let base_at = base.map(|base| level.curve.at(base, range.0, range.1));
        let mut before = None;
        let filled: Vec<Option<(usize, usize)>> = samples
            .iter()
            .map(|sample| {
                let at = sample.map(|n| level.curve.at(n, range.0, range.1));
                // On nothing even the least number is drawn, or there would be no graph to see.
                let least = |at: f64| usize::from(at > 0.0 || !has_background);
                let top = |at: f64| match mode {
                    Mode::Line => 1 + (at * (steps - 1) as f64).round() as usize,
                    _ => ((at * (steps / grain) as f64).round() as usize).max(least(at)) * grain,
                };
                if let Some((at, base)) = at.zip(base_at) {
                    let (from, to) = from_base(at, base, steps / grain, !has_background);
                    return Some((from * grain, to * grain));
                }
                let before = std::mem::replace(&mut before, at.map(top));
                at.map(top).map(|top| match mode {
                    Mode::Line => stroke(before, top),
                    _ => (0, top),
                })
            })
            .collect();

        // The numbers in the left and in the right half of each column of cells.
        let columns: Vec<(usize, [usize; 2])> = if is_bars {
            let of = |i: usize| (0..self.bar_width).map(move |j| (i * bar + j, [i, i]));
            (0..samples.len()).flat_map(of).collect()
        } else {
            let across = style.across();
            let of = |x: usize| (x, [x * across, x * across + across - 1]);
            (0..rect.width).map(of).collect()
        };
        for (x, both) in columns {
            let both_samples = both.iter().filter_map(|i| samples[*i]);
            // The one that fills more.
            let most = both_samples.reduce(|a, b| {
                let of = |n: f64| base.map_or(n, |base| (n - base).abs());
                if of(b) > of(a) { b } else { a }
            });
            let Some(most) = most else {
                continue;
            };
            let ink = Ink {
                color: level.colors.at(most).or(color),
                link: link.cloned(),
                ..Ink::default()
            };
            for row in bottom - shown.end..bottom - shown.start {
                let pattern = |bits: [[u8; 4]; 2]| -> u8 {
                    let halves = both.iter().zip(bits);
                    let of = |(i, bits): (&usize, _)| filled[*i].map_or(0, |f| dots(f, row, bits));
                    halves.map(of).sum()
                };
                let glyph = match style {
                    Style::Block => {
                        let part = filled[both[0]].map_or((0, 0), |f| within(f, row, 8));
                        let at = (rect.x + x, bottom - 1 - row);
                        draw_upright(at, part, &ink, context.glyphs, cells);
                        continue;
                    }
                    Style::Braille => match pattern(BRAILLE) {
                        0 => String::new(),
                        pattern => braille(pattern).into(),
                    },
                    Style::Octant => match pattern(OCTANT) {
                        0 => String::new(),
                        pattern => octant(pattern, has_corners).into(),
                    },
                };
                if !glyph.is_empty() {
                    cells.draw(rect.x + x, bottom - 1 - row, &glyph, &ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_of_octants_has_a_glyph_one_cell_wide() {
        // Filled from the bottom, the left half to the row and the right one to the column.
        let filled = [
            " ▗▗\u{1cd96}▐",
            "▖▂\u{1cdcb}\u{1cdd3}\u{1cdd5}",
            "▖\u{1cdbb}▄\u{1cde1}▟",
            "\u{1cd48}\u{1cdbf}\u{1cdde}▆\u{1cde5}",
            "▌\u{1cdc0}▙\u{1cde4}█",
        ];
        for (left, line) in filled.iter().enumerate() {
            for (right, want) in line.chars().enumerate() {
                let pattern = dots((0, left), 0, OCTANT[0]) + dots((0, right), 0, OCTANT[1]);
                assert_eq!(octant(pattern, false), want, "{left} {right}");
            }
        }
        let ends = (octant(4, false), octant(254, false));
        assert_eq!(ends, ('\u{1cd00}', '\u{1cde5}'));
        for (pattern, has_corners) in (0..=255).flat_map(|p| [(p, false), (p, true)]) {
            let glyph = octant(pattern, has_corners).to_string();
            assert_eq!(crate::text::vlen(&glyph), 1, "{pattern}");
        }
    }

    #[test]
    fn one_eighth_is_lower_than_two_where_the_terminal_draws_it() {
        let one_and_two = |has_corners| [64, 80, 128, 160].map(|p| octant(p, has_corners));
        assert_eq!(one_and_two(true), ['\u{1cea3}', '▖', '\u{1cea0}', '▗']);
        assert_eq!(one_and_two(false), ['▖', '▖', '▗', '▗']);
    }

    #[test]
    fn a_line_holds_together() {
        assert_eq!(stroke(None, 3), (2, 3));
        assert_eq!(stroke(Some(3), 3), (2, 3));
        assert_eq!(stroke(Some(3), 7), (3, 7));
        assert_eq!(stroke(Some(7), 3), (2, 6));
    }

    #[test]
    fn a_number_fills_from_the_base_to_either_side() {
        let of = |at: f64| from_base(at, 0.5, 12, false);
        assert_eq!([of(1.0), of(0.0)], [(6, 12), (0, 6)]);
        // What is only little is seen, and the base itself where nothing else would be.
        assert_eq!([of(0.51), of(0.49), of(0.5)], [(6, 7), (5, 6), (6, 6)]);
        assert_eq!(from_base(0.5, 0.5, 12, true), (6, 7));
        // At an end there is one side.
        assert_eq!(from_base(1.0, 1.0, 12, true), (11, 12));
        assert_eq!(from_base(0.0, 0.0, 12, true), (0, 1));
        assert_eq!(from_base(0.999, 1.0, 12, false), (11, 12));
    }

    #[test]
    fn neighbours_become_their_mean() {
        assert_eq!(averaged(&[1.0, 3.0, 5.0, 7.0], 2), [2.0, 6.0]);
        assert_eq!(averaged(&[1.0, 2.0, 3.0], 2), [1.0, 2.5]);
        assert_eq!(averaged(&[1.0, 2.0], 2), [1.0, 2.0]);
    }
}
