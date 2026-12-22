//! What the element `text` shows: pieces of one text, each with its own value and look, and how
//! they are fitted into its cells.
//!
//! In more than one row the text wraps at spaces. What still does not fit is cut where `ellipsis`
//! says, or moves by itself (`scroll`): one row to its end and back, several from the first line
//! to the last and again from the start.

use std::borrow::Cow;
use std::ops::Range;

use mlua::{Function, Value};

use super::element::{Align, Context, Prop, Source};
use super::layout::Rect;
use crate::cells::{Cells, Ink, Link, Rgba, printable};
use crate::metrics::catalogue::Metric;
use crate::metrics::format::{Parts, format_value, part_widths, parts, type_width};
use crate::metrics::value::{Kind, MetricValue};
use crate::text::{Ellipsis, glyphs, vlen};

/// A part of a skin's own way to write a value.
#[derive(Clone, Debug, PartialEq)]
enum Token {
    Literal(String),
    Value,
    Unit,
    Max,
}

fn tokens(format: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = format;
    while let Some(at) = rest.find(['{', '}']) {
        let (before, from) = rest.split_at(at);
        if !before.is_empty() {
            out.push(Token::Literal(before.into()));
        }
        let known = [
            ("{value}", Token::Value),
            ("{unit}", Token::Unit),
            ("{max}", Token::Max),
        ];
        let found = known.into_iter().find(|(name, _)| from.starts_with(name));
        let Some((name, token)) = found else {
            return Err(format!(
                "{format:?} may hold {{value}}, {{unit}} and {{max}} and no other braces"
            ));
        };
        out.push(token);
        rest = &from[name.len()..];
    }
    if !rest.is_empty() {
        out.push(Token::Literal(rest.into()));
    }
    Ok(out)
}

/// One piece of the text.
#[derive(Clone, Debug, Default)]
struct Piece {
    value: Option<Source>,
    /// What is shown while the metric is absent.
    fallback: Option<Source>,
    format: Option<Vec<Token>>,
    /// From which value on which colour, in ascending order.
    colors: Vec<(f64, Rgba)>,
    map: Vec<(String, String)>,
    has_trend: bool,
    color: Option<Rgba>,
    link: Option<Link>,
    on_click: Option<Function>,
}

/// What a piece shows now.
enum Shown<'a> {
    Value(Cow<'a, MetricValue>),
    /// A number of no type.
    Number(f64),
}

impl Shown<'_> {
    fn number(&self) -> Option<f64> {
        match self {
            Shown::Number(n) => Some(*n),
            Shown::Value(v) => match **v {
                MetricValue::Ratio { done, total } if total > 0.0 => Some(done / total * 100.0),
                ref v => v.as_num(),
            },
        }
    }

    fn parts(&self, is_compact: bool) -> Parts {
        match self {
            Shown::Value(v) => parts(v, is_compact),
            Shown::Number(n) => Parts {
                value: n.to_string(),
                ..Parts::default()
            },
        }
    }
}

/// A number as a value of the type `kind`; None for a type that is not one number.
fn of_kind(kind: Kind, n: f64) -> Option<MetricValue> {
    Some(match kind {
        Kind::Percent => MetricValue::Percent(n),
        Kind::Count => MetricValue::Count(n),
        Kind::Money => MetricValue::Money(n),
        Kind::Duration => MetricValue::Duration(n),
        Kind::Time => MetricValue::Time(n),
        _ => return None,
    })
}

const RISING: &str = "▲";
const FALLING: &str = "▼";

impl Piece {
    fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "value" => self.value = Some(prop.source()?),
            "fallback" => {
                let source = prop.source()?;
                if matches!(source, Source::Metric(_)) {
                    return Err("it is a text or a number, not a metric".into());
                }
                self.fallback = Some(source);
            }
            "format" => self.format = Some(tokens(&prop.text("a text")?)?),
            "colors" => {
                let what = "a table of colours by the value they start at";
                for (key, color) in prop.entries(what)? {
                    let from = super::element::number(key).ok_or_else(|| prop.is_not(what))?;
                    self.colors.push((from, color.color()?));
                }
                self.colors.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            "map" => {
                let what = "a table of texts by the value they stand for";
                for (key, text) in prop.entries(what)? {
                    let Value::String(key) = key else {
                        return Err(prop.is_not(what));
                    };
                    self.map.push((key.to_string_lossy(), text.text("a text")?));
                }
            }
            "trend" => self.has_trend = prop.bool()?,
            "color" => self.color = Some(prop.color()?),
            "link" => self.link = Some(prop.link()?),
            "on_click" => self.on_click = Some(prop.function()?),
            _ => return Err("there is no such property".into()),
        }
        Ok(())
    }

    fn metric(&self) -> Option<&'static Metric> {
        match self.value {
            Some(Source::Metric(m)) => Some(m),
            _ => None,
        }
    }

    fn shown<'a>(&self, context: &'a Context) -> Option<Shown<'a>> {
        let metric = match self.value.as_ref()? {
            Source::Metric(metric) => metric,
            plain => return Some(plain_value(plain, None)),
        };
        if let Some(value) = context.values.get(metric.key) {
            return Some(Shown::Value(Cow::Borrowed(value)));
        }
        let fallback = self.fallback.as_ref()?;
        Some(plain_value(fallback, Some(metric.kind)))
    }

    /// Its text as it may be drawn; None when there is nothing to show.
    fn written(&self, shown: &Shown, context: &Context, is_compact: bool) -> Option<String> {
        let mapped = match shown {
            Shown::Value(v) => v.as_text().and_then(|text| {
                let entry = self.map.iter().find(|(from, _)| from == text);
                entry.map(|(_, to)| to.clone())
            }),
            Shown::Number(_) => None,
        };
        let mut text = match (&self.format, shown) {
            (Some(tokens), _) => {
                let mut parts = shown.parts(is_compact);
                parts.value = mapped.unwrap_or(parts.value);
                let part = |token: &Token| match token {
                    Token::Literal(text) => text.clone(),
                    Token::Value => parts.value.clone(),
                    Token::Unit => parts.unit.to_string(),
                    Token::Max => parts.max.clone(),
                };
                tokens.iter().map(part).collect()
            }
            (None, Shown::Value(v)) => mapped.unwrap_or_else(|| format_value(v, is_compact)),
            (None, Shown::Number(n)) => n.to_string(),
        };
        if text.is_empty() {
            return None;
        }
        if self.shows_trend(shown) {
            let trend = self.metric().and_then(|m| context.trends.get(m.key));
            text.push_str(match trend {
                Some(true) => RISING,
                Some(false) => FALLING,
                // It keeps its room, so that nothing moves when it comes.
                None => " ",
            });
        }
        Some(printable(&text, context.joined).into_owned())
    }

    fn shows_trend(&self, shown: &Shown) -> bool {
        self.has_trend && self.metric().is_some() && shown.number().is_some()
    }

    /// Its natural width and its least one. That of a value of a formatted type hangs on the type
    /// alone.
    fn width(&self, context: &Context) -> (usize, usize) {
        let Some(shown) = self.shown(context) else {
            return (0, 0);
        };
        let Some(text) = self.written(&shown, context, false) else {
            return (0, 0);
        };
        let kind = match &shown {
            Shown::Value(v) => v.kind(),
            Shown::Number(_) => Kind::Text,
        };
        let trend = usize::from(self.shows_trend(&shown));
        let bounded = match &self.format {
            None => type_width(kind).map(|w| (w.natural, w.min)),
            Some(tokens) => [false, true]
                .map(|is_compact| {
                    let widths = part_widths(kind, is_compact)?;
                    let of = |token: &Token| match token {
                        Token::Literal(text) => vlen(&printable(text, context.joined)),
                        Token::Value => widths[0],
                        Token::Unit => widths[1],
                        Token::Max => widths[2],
                    };
                    Some(tokens.iter().map(of).sum::<usize>())
                })
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .map(|w| (w[0], w[1])),
        };
        match bounded {
            Some((natural, min)) => (natural + trend, min + trend),
            None => (vlen(&text), 1),
        }
    }

    fn color(&self, shown: &Shown) -> Option<Rgba> {
        let n = shown.number();
        let reached = self
            .colors
            .iter()
            .rev()
            .find(|(from, _)| n.is_some_and(|n| n >= *from));
        reached.map(|(_, color)| *color).or(self.color)
    }

    fn link(&self, shown: &Shown) -> Option<Link> {
        let own = || match shown {
            Shown::Value(v) => match &**v {
                MetricValue::Text { url: Some(url), .. } => Link::new(url),
                _ => None,
            },
            Shown::Number(_) => None,
        };
        self.link.clone().or_else(own)
    }
}

/// A value that is written in the skin, a number as one of the type `kind`.
fn plain_value(source: &Source, kind: Option<Kind>) -> Shown<'static> {
    match source {
        Source::Number(n) => match kind.and_then(|kind| of_kind(kind, *n)) {
            Some(value) => Shown::Value(Cow::Owned(value)),
            None => Shown::Number(*n),
        },
        Source::Text(text) => Shown::Value(Cow::Owned(MetricValue::text(&**text))),
        Source::Metric(_) => Shown::Value(Cow::Owned(MetricValue::text(""))),
    }
}

/// The properties of a `text` that are its own.
#[derive(Clone, Debug)]
pub struct Text {
    /// The properties of the element itself; not shown when there are `spans`.
    one: Piece,
    spans: Option<Vec<Piece>>,
    icon: Option<String>,
    ellipsis: Ellipsis,
    is_scrolling: bool,
    /// Cells per second.
    speed: f64,
    /// Seconds at both ends.
    pause: f64,
}

impl Default for Text {
    fn default() -> Text {
        Text {
            one: Piece::default(),
            spans: None,
            icon: None,
            ellipsis: Ellipsis::default(),
            is_scrolling: false,
            speed: 4.0,
            pause: 2.0,
        }
    }
}

/// A piece as it is drawn.
struct Run {
    text: String,
    color: Option<Rgba>,
    link: Option<Link>,
}

#[derive(Clone, Copy)]
struct Glyph<'r> {
    text: &'r str,
    width: usize,
    /// None for what the bar itself adds.
    run: Option<usize>,
}

fn width_of(glyphs: &[Glyph]) -> usize {
    glyphs.iter().map(|g| g.width).sum()
}

/// The lines of `glyphs` in `width` cells, none of them wider than that: broken at spaces, which
/// the break swallows, and a word that is too long wherever it has to be.
fn wrap(glyphs: &[Glyph], width: usize) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut start, mut taken) = (0, 0);
    // Where the last word ended, and where the next one starts.
    let mut gap: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < glyphs.len() {
        let glyph = glyphs[i];
        if glyph.text == " " {
            let end = (i..glyphs.len()).find(|&j| glyphs[j].text != " ");
            let end = end.unwrap_or(glyphs.len());
            gap = (i > start).then_some((i, end)).or(gap);
            taken += end - i;
            i = end;
            continue;
        }
        if taken + glyph.width > width && i > start {
            let (end, next) = gap.take().unwrap_or((i, i));
            lines.push(start..end);
            start = next;
            taken = width_of(&glyphs[start..i]);
            continue;
        }
        taken += glyph.width;
        i += 1;
    }
    if start < glyphs.len() {
        lines.push(start..glyphs.len());
    }
    lines
}

const MORE: Glyph = Glyph {
    text: "…",
    width: 1,
    run: None,
};

/// As many of `glyphs` from the front as fit `width`.
fn head<'r>(glyphs: &[Glyph<'r>], width: usize) -> Vec<Glyph<'r>> {
    let mut left = width;
    let fits = |g: &&Glyph| {
        let is_in = g.width <= left;
        left -= if is_in { g.width } else { 0 };
        is_in
    };
    glyphs.iter().take_while(fits).copied().collect()
}

fn tail<'r>(glyphs: &[Glyph<'r>], width: usize) -> Vec<Glyph<'r>> {
    let mut back = glyphs.to_vec();
    back.reverse();
    let mut back = head(&back, width);
    back.reverse();
    back
}

/// `glyphs` in one line of at most `width` cells. The sign that something is missing looks like
/// the glyph beside it.
fn cut<'r>(glyphs: &[Glyph<'r>], width: usize, ellipsis: Ellipsis) -> Vec<Glyph<'r>> {
    if width_of(glyphs) <= width {
        return glyphs.to_vec();
    }
    if width == 0 {
        return Vec::new();
    }
    let more = |beside: Option<&Glyph>| Glyph {
        run: beside.or(glyphs.first()).and_then(|g| g.run),
        ..MORE
    };
    let room = width - 1;
    match ellipsis {
        Ellipsis::None => head(glyphs, width),
        Ellipsis::Right => {
            let mut line = head(glyphs, room);
            line.push(more(line.last()));
            line
        }
        Ellipsis::Left => {
            let mut line = tail(glyphs, room);
            line.insert(0, more(line.first()));
            line
        }
        Ellipsis::Middle => {
            let mut line = head(glyphs, room.div_ceil(2));
            line.push(more(line.last()));
            line.extend(tail(glyphs, room / 2));
            line
        }
    }
}

/// The `width` cells from the cell `from` on; half a glyph is a space.
fn window<'r>(glyphs: &[Glyph<'r>], from: usize, width: usize) -> Vec<Glyph<'r>> {
    let mut at = 0;
    let mut line = Vec::new();
    for glyph in glyphs {
        let (start, end) = (at, at + glyph.width);
        at = end;
        if start >= from && end <= from + width {
            line.push(*glyph);
        } else {
            let seen = end.min(from + width).saturating_sub(start.max(from));
            line.extend(std::iter::repeat_n(
                Glyph {
                    text: " ",
                    width: 1,
                    ..*glyph
                },
                seen,
            ));
        }
    }
    line
}

/// How far a text has moved, and in how many seconds it moves on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    pub by: usize,
    pub next: f64,
}

/// Where something is that moves by `span` steps, one each `step` seconds, `time` after its start.
fn moved(span: usize, step: f64, pause: f64, returns: bool, time: f64) -> Moved {
    let sweep = span as f64 * step;
    let cycle = if returns {
        2.0 * (pause + sweep)
    } else {
        2.0 * pause + sweep
    };
    let t = time.rem_euclid(cycle);
    // Rounding must not hold it back at the very moment it moves.
    let steps = |t: f64| (t / step + 1e-6) as usize;
    let until = |t: f64, done: usize| ((done + 1) as f64 * step - t).max(0.001);
    if t < pause {
        return Moved {
            by: 0,
            next: pause - t + step,
        };
    }
    let going = t - pause;
    if steps(going) < span {
        let by = steps(going);
        return Moved {
            by,
            next: until(going, by),
        };
    }
    let there = going - sweep;
    if there < pause || !returns {
        let next = (pause - there).max(0.001) + if returns { step } else { 0.0 };
        return Moved { by: span, next };
    }
    let back = there - pause;
    let done = steps(back).min(span);
    Moved {
        by: span - done,
        next: until(back, done),
    }
}

impl Text {
    /// Takes in one property; those of all elements are not among them.
    pub fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "spans" => {
                let what = "a list of tables";
                let mut spans = Vec::new();
                for (i, span) in prop.list(what)?.into_iter().enumerate() {
                    let mut piece = Piece::default();
                    for (key, prop) in span.entries("a table with a value")? {
                        let name = match key {
                            Value::String(name) => name.to_string_lossy(),
                            _ => return Err(format!("[{}] is not a table with a value", i + 1)),
                        };
                        let set = piece.set(&name, prop);
                        set.map_err(|e| format!("[{}] {name}: {e}", i + 1))?;
                    }
                    spans.push(piece);
                }
                self.spans = Some(spans);
            }
            "icon" => self.icon = Some(prop.text("a text")?),
            "ellipsis" => self.ellipsis = prop.ellipsis()?,
            "scroll" => self.is_scrolling = prop.bool()?,
            "scroll_speed" => {
                let what = "a number from 0.1 to 100";
                let speed = prop.number(what)?;
                if !(0.1..=100.0).contains(&speed) {
                    return Err(prop.is_not(what));
                }
                self.speed = speed;
            }
            "scroll_pause" => {
                let what = "a number of seconds up to 3600";
                let pause = prop.number(what)?;
                if !(0.0..=3600.0).contains(&pause) {
                    return Err(prop.is_not(what));
                }
                self.pause = pause;
            }
            _ => return self.one.set(name, prop),
        }
        Ok(())
    }

    /// Whether the properties go together.
    pub fn check(&self) -> Result<(), String> {
        if self.spans.is_some() && self.one.value.is_some() {
            return Err("spans: a text has a value or spans, not both".into());
        }
        Ok(())
    }

    fn pieces(&self) -> &[Piece] {
        match &self.spans {
            Some(spans) => spans,
            None => std::slice::from_ref(&self.one),
        }
    }

    pub fn metrics(&self) -> impl Iterator<Item = &'static Metric> {
        self.pieces().iter().filter_map(Piece::metric)
    }

    fn runs(&self, context: &Context, is_compact: bool) -> Vec<Run> {
        let run = |piece: &Piece| {
            let shown = piece.shown(context)?;
            Some(Run {
                text: piece.written(&shown, context, is_compact)?,
                color: piece.color(&shown),
                link: piece.link(&shown),
            })
        };
        self.pieces().iter().filter_map(run).collect()
    }

    /// The whole text without the icon.
    pub fn plain(&self, context: &Context) -> String {
        self.runs(context, false)
            .into_iter()
            .map(|r| r.text)
            .collect()
    }

    /// The icon as it may be drawn, and the room it takes with the space after it.
    fn icon(&self, context: &Context) -> (Cow<'_, str>, usize) {
        let icon = printable(self.icon.as_deref().unwrap_or_default(), context.joined);
        let width = vlen(&icon);
        (icon, if width > 0 { width + 1 } else { 0 })
    }

    /// Its natural and its least width; 0 when there is nothing to show.
    pub fn width(&self, context: &Context) -> (usize, usize) {
        let widths = self.pieces().iter().map(|p| p.width(context));
        let (natural, min) = widths.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        if natural == 0 {
            return (0, 0);
        }
        let icon = self.icon(context).1;
        (natural + icon, min + icon)
    }

    /// The pieces for `width` cells: with the short forms of the values where only those fit.
    fn fitting(&self, context: &Context, width: usize) -> Vec<Run> {
        let runs = self.runs(context, false);
        let total = |runs: &[Run]| runs.iter().map(|r| vlen(&r.text)).sum::<usize>();
        if total(&runs) > width {
            let short = self.runs(context, true);
            if total(&short) <= width {
                return short;
            }
        }
        runs
    }

    /// How many rows it takes in `width` cells.
    pub fn rows(&self, context: &Context, width: usize) -> usize {
        let width = width.saturating_sub(self.icon(context).1);
        let runs = self.fitting(context, width);
        let glyphs = glyphs_of(&runs, width);
        // One too narrow for a single glyph still has its row.
        wrap(&glyphs, width)
            .len()
            .max(usize::from(!runs.is_empty()))
    }

    /// How far it has moved in the cells `rect`, `time` seconds after the start; None for one that
    /// does not move.
    pub fn moved(&self, context: &Context, rect: Rect, time: f64) -> Option<Moved> {
        if !self.is_scrolling {
            return None;
        }
        let width = rect.width.saturating_sub(self.icon(context).1);
        let runs = self.fitting(context, width);
        self.moved_in(&glyphs_of(&runs, width), width, rect.height, time)
    }

    fn moved_in(&self, glyphs: &[Glyph], width: usize, height: usize, time: f64) -> Option<Moved> {
        if width == 0 || height == 0 || !self.is_scrolling {
            return None;
        }
        let step = 1.0 / self.speed;
        let (over, step, returns) = if height == 1 {
            (width_of(glyphs).saturating_sub(width), step, true)
        } else {
            // A row in the time that its cells would take.
            let rows = wrap(glyphs, width).len();
            (rows.saturating_sub(height), step * width as f64, false)
        };
        (over > 0).then(|| moved(over, step, self.pause, returns, time))
    }

    /// Draws it into the cells `rect`. `color` and `link` are those of the element.
    pub fn draw(
        &self,
        rect: Rect,
        (color, link): (Option<Rgba>, Option<&Link>),
        align: Option<Align>,
        time: f64,
        context: &Context,
        cells: &mut Cells,
    ) {
        let (icon, before) = self.icon(context);
        let width = rect.width.saturating_sub(before);
        let runs = self.fitting(context, width);
        if runs.is_empty() || rect.height == 0 {
            return;
        }
        let glyphs = glyphs_of(&runs, width);
        let ink = |run: Option<&Run>| Ink {
            color: run.and_then(|r| r.color).or(color),
            link: run.and_then(|r| r.link.clone()).or_else(|| link.cloned()),
            ..Ink::default()
        };
        if vlen(&icon) <= rect.width {
            cells.draw(rect.x, rect.y, &icon, &ink(None));
        }
        for (row, line) in self
            .lines(&glyphs, width, rect.height, time)
            .iter()
            .enumerate()
        {
            let left = width.saturating_sub(width_of(line));
            let mut x = rect.x
                + before
                + match align {
                    Some(Align::Center) => left / 2,
                    Some(Align::End) => left,
                    _ => 0,
                };
            for same in line.chunk_by(|a, b| a.run == b.run) {
                let text: String = same.iter().map(|g| g.text).collect();
                let run = same[0].run.and_then(|i| runs.get(i));
                x += cells.draw(x, rect.y + row, &text, &ink(run));
            }
        }
    }

    fn lines<'r>(
        &self,
        glyphs: &[Glyph<'r>],
        width: usize,
        height: usize,
        time: f64,
    ) -> Vec<Vec<Glyph<'r>>> {
        let by = self.moved_in(glyphs, width, height, time).map(|m| m.by);
        if height == 1 {
            return vec![match by {
                Some(by) => window(glyphs, by, width),
                None => cut(glyphs, width, self.ellipsis),
            }];
        }
        let wrapped = wrap(glyphs, width);
        let over = wrapped.len().saturating_sub(height);
        let is_end = self.ellipsis == Ellipsis::Left;
        let from = by.unwrap_or(if is_end { over } else { 0 });
        let shown = wrapped.iter().skip(from).take(height);
        let mut lines: Vec<_> = shown.map(|r| glyphs[r.clone()].to_vec()).collect();
        if over > 0 && by.is_none() {
            // With what is missing in it the line is too long, and cut where that is.
            if is_end {
                lines[0] = cut(&glyphs[..wrapped[from].end], width, Ellipsis::Left);
            } else if self.ellipsis != Ellipsis::None {
                lines[height - 1] =
                    cut(&glyphs[wrapped[height - 1].start..], width, Ellipsis::Right);
            }
        }
        lines
    }
}

/// The glyphs of the pieces, without those that no line of `width` cells can hold.
fn glyphs_of(runs: &[Run], width: usize) -> Vec<Glyph<'_>> {
    let mut out = Vec::new();
    for (run, r) in runs.iter().enumerate() {
        let all = glyphs(&r.text).filter(|(_, w)| *w <= width);
        out.extend(all.map(|(text, width)| Glyph {
            text,
            width,
            run: Some(run),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Vec<Run> {
        vec![Run {
            text: text.into(),
            color: None,
            link: None,
        }]
    }

    #[test]
    fn words_are_kept_whole_where_they_can_be() {
        let of = |text: &str, width| {
            let runs = run(text);
            let glyphs = glyphs_of(&runs, width);
            let line = |r: &Range<usize>| glyphs[r.clone()].iter().map(|g| g.text).collect();
            wrap(&glyphs, width)
                .iter()
                .map(line)
                .collect::<Vec<String>>()
        };
        assert_eq!(of("one two three", 7), ["one two", "three"]);
        assert_eq!(of("one two three", 6), ["one", "two", "three"]);
        assert_eq!(of("one  two", 4), ["one", "two"]);
        assert_eq!(of("abcdefgh ij", 3), ["abc", "def", "gh", "ij"]);
        assert_eq!(of("a abcdefgh", 4), ["a", "abcd", "efgh"]);
        assert_eq!(of("漢字漢", 3), ["漢", "字", "漢"]);
        assert_eq!(of("a漢b", 1), ["a", "b"]);
        assert_eq!(of("", 3), [""; 0]);
        assert_eq!(of("ab ", 2), ["ab "]);
    }

    #[test]
    fn a_moving_text_waits_at_its_ends() {
        let at = |t, returns| moved(2, 0.5, 1.0, returns, t).by;
        let times = [0.0, 0.9, 1.0, 1.5, 2.0, 2.9, 3.0, 3.5, 4.0, 4.9, 5.5];
        assert_eq!(
            times.map(|t| at(t, true)),
            [0, 0, 0, 1, 2, 2, 2, 1, 0, 0, 1]
        );
        assert_eq!(
            times.map(|t| at(t, false)),
            [0, 0, 0, 1, 2, 2, 0, 0, 0, 1, 2]
        );
    }

    #[test]
    fn a_moving_text_says_when_it_moves_on() {
        for returns in [true, false] {
            let mut t = 0.0;
            for _ in 0..50 {
                let now = moved(3, 0.25, 0.7, returns, t);
                let before = moved(3, 0.25, 0.7, returns, t + now.next - 0.002);
                let after = moved(3, 0.25, 0.7, returns, t + now.next + 0.0005);
                assert_eq!(before.by, now.by, "{t}");
                assert_ne!(after.by, now.by, "{t}");
                t += now.next + 0.0005;
            }
        }
    }
}
