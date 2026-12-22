//! The element `list`: a window over a longer series of items.
//!
//! The items are the element's children, or the bar builds them: it calls `item` for each entry of
//! a list metric that is near the window, once for as long as the entry's key exists. Every item
//! takes at least one row, so a window of so many rows shows at most so many items, and no more of
//! them need to be built on either side of the one the window hangs on.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::rc::Rc;

use mlua::{Function, Value};

use super::element::{Align, Context, Prop, Source, number};
use super::metrics::Place as ItemPlace;
use super::scheduler::Dependency;
use crate::cells::View;
use crate::layout::Place;
use crate::metrics::catalogue::{Metric, fields};
use crate::metrics::value::{Item, Kind, MetricValue, Values};

/// What stands for the number of items in the sign for more of them.
const COUNT: &str = "{count}";

/// The item that is kept in view.
#[derive(Clone, Debug)]
enum Focus {
    /// From 0.
    Number(usize),
    Last,
    /// The first one whose field has this value.
    Field {
        name: String,
        equals: Equals,
    },
}

#[derive(Clone, Debug)]
enum Equals {
    Text(String),
    Number(f64),
}

impl Equals {
    fn is(&self, value: &MetricValue) -> bool {
        match self {
            Equals::Text(text) => value.as_text() == Some(text),
            Equals::Number(n) => value.amount() == Some(*n),
        }
    }
}

/// How far one click scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Item,
    /// As many whole items as fit.
    Page,
    Rows(usize),
}

/// The properties of a `list` that are its own.
#[derive(Clone, Debug)]
pub struct List {
    values: Option<Source>,
    item: Option<Function>,
    focus: Focus,
    align: Align,
    /// The signs for more items above and below, as the texts around their number.
    more: [Option<Vec<String>>; 2],
    step: Step,
    /// The seconds after which it returns to its focus.
    returns: Option<f64>,
}

impl Default for List {
    fn default() -> List {
        List {
            values: None,
            item: None,
            focus: Focus::Number(0),
            align: Align::Start,
            more: [None, None],
            step: Step::Item,
            returns: None,
        }
    }
}

fn sign(prop: &Prop) -> Result<Vec<String>, String> {
    let text = prop.text("a text")?;
    let parts: Vec<String> = text.split(COUNT).map(str::to_owned).collect();
    if parts.iter().any(|part| part.contains(['{', '}'])) {
        return Err(format!("{text:?} may hold {COUNT} and no other braces"));
    }
    Ok(parts)
}

impl Focus {
    fn read(prop: &Prop) -> Result<Focus, String> {
        let what = "a number from 1, first, last or { field = ..., equals = ... }";
        match prop {
            Prop::Table(_) => {
                let (Some(name), Some(equals)) = (prop.entry("field"), prop.entry("equals")) else {
                    return Err(prop.is_not(what));
                };
                let equals = match equals {
                    Prop::One(Value::String(_)) => Equals::Text(equals.text("a text")?),
                    _ => Equals::Number(equals.number("a text or a number")?),
                };
                let name = name.text("the name of a field")?;
                Ok(Focus::Field { name, equals })
            }
            Prop::One(Value::String(_)) => match prop.text(what)?.as_str() {
                "first" => Ok(Focus::Number(0)),
                "last" => Ok(Focus::Last),
                _ => Err(prop.is_not(what)),
            },
            Prop::One(value) => {
                let n = number(value).filter(|n| *n >= 1.0 && n.fract() == 0.0);
                n.map(|n| Focus::Number(n as usize - 1))
                    .ok_or_else(|| prop.is_not(what))
            }
        }
    }

    /// Its number among `count` items, more than none; `find` finds the one with a field.
    fn number(&self, count: usize, find: impl Fn(&str, &Equals) -> Option<usize>) -> usize {
        match self {
            Focus::Number(n) => (*n).min(count - 1),
            Focus::Last => count - 1,
            Focus::Field { name, equals } => find(name, equals).unwrap_or(0),
        }
    }
}

impl List {
    /// Takes in one property; those of all elements are not among them.
    pub fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "values" => {
                let what = "a list metric";
                let source = prop.source().map_err(|_| prop.is_not(what))?;
                match &source {
                    Source::Metric(m) if m.kind == Kind::Items => {}
                    Source::Metric(m) => return Err(format!("{} is not {what}", m.key)),
                    _ => return Err(prop.is_not(what)),
                }
                self.values = Some(source);
            }
            "item" => self.item = Some(prop.function()?),
            "focus" => self.focus = Focus::read(prop)?,
            "focus_align" => {
                self.align = prop.align()?;
                if self.align == Align::Stretch {
                    return Err(prop.is_not("one of start, center, end"));
                }
            }
            "more_above" => self.more[0] = Some(sign(prop)?),
            "more_below" => self.more[1] = Some(sign(prop)?),
            "scroll_step" => {
                let what = "\"item\", \"page\" or a number of rows from 1";
                self.step = match prop {
                    Prop::One(Value::String(_)) => match prop.text(what)?.as_str() {
                        "item" => Step::Item,
                        "page" => Step::Page,
                        _ => return Err(prop.is_not(what)),
                    },
                    _ => match prop.cells().map_err(|_| prop.is_not(what))? {
                        0 => return Err(prop.is_not(what)),
                        rows => Step::Rows(rows),
                    },
                };
            }
            "focus_return" => {
                let what = "a number of seconds up to 3600";
                let seconds = prop.number(what)?;
                if !(0.0..=3600.0).contains(&seconds) {
                    return Err(prop.is_not(what));
                }
                self.returns = Some(seconds);
            }
            _ => return Err("there is no such property".into()),
        }
        Ok(())
    }

    /// Whether the properties go together.
    pub fn check(&self) -> Result<(), String> {
        if self.values.is_some() != self.item.is_some() {
            return Err("values and item go together".into());
        }
        if let Focus::Field { name, .. } = &self.focus {
            let Some((metric, _)) = self.bound() else {
                return Err("focus: only a list with values has fields".into());
            };
            if !fields(metric.key).iter().any(|(field, _)| field == name) {
                return Err(format!(
                    "focus: the items of {} have no field {name:?}",
                    metric.key
                ));
            }
        }
        Ok(())
    }

    /// The metric its items are of and the function that builds them; None for a list of children.
    pub fn bound(&self) -> Option<(&'static Metric, &Function)> {
        self.values.as_ref()?.metric().zip(self.item.as_ref())
    }

    pub fn source(&self) -> Option<&Source> {
        self.values.as_ref()
    }

    /// The seconds after a click at which it is back at its focus.
    pub fn returns(&self) -> Option<f64> {
        self.returns
    }

    /// The sign for `count` more items above or below.
    pub fn sign(&self, below: usize, count: usize) -> Option<String> {
        let parts = self.more[below].as_ref().filter(|_| count > 0)?;
        Some(parts.join(&count.to_string()))
    }
}

/// Where a click has scrolled a list to.
#[derive(Clone, Debug)]
pub struct Scrolled {
    key: Option<Rc<str>>,
    /// The item's number, for when the key is gone.
    number: usize,
    align: Align,
    /// The rows from there on to the top of the window.
    offset: i64,
    /// Which of its neighbours stands for an item without an element.
    is_back: bool,
    /// When that was.
    pub since: f64,
}

/// The items near the window, which are the element's children.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    /// Which of the series each child is.
    numbers: Vec<usize>,
    /// Their keys; none for a list of children.
    keys: Vec<Rc<str>>,
    /// The child the window hangs on, where in the window that is, and the rows from there on.
    anchor: usize,
    align: Align,
    offset: i64,
    /// How many items there are before and after the children.
    outside: [usize; 2],
}

impl Default for Near {
    fn default() -> Near {
        Near {
            numbers: Vec::new(),
            keys: Vec::new(),
            anchor: 0,
            align: Align::Start,
            offset: 0,
            outside: [0, 0],
        }
    }
}

impl Near {
    /// The rows of all items when the children take `heights` and every other one takes one.
    pub fn rows(&self, heights: impl Iterator<Item = usize>) -> usize {
        heights.sum::<usize>() + self.outside[0] + self.outside[1]
    }
}

/// An item that `item` was called for.
struct Built {
    place: Rc<ItemPlace>,
    /// What it returned; nil when there is nothing to show for the item.
    value: Value,
    /// The fields it read while it ran.
    reads: Vec<Dependency>,
    is_stale: bool,
}

/// What a list knows of its items.
#[derive(Default)]
pub struct State {
    function: Option<Function>,
    /// The values the series was last read from.
    values: Option<Rc<Values>>,
    /// Where in the metric each item is; one whose key was there before is left out.
    order: Vec<usize>,
    /// The number of the item in `order`.
    index: HashMap<Rc<str>, usize>,
    built: HashMap<Rc<str>, Built>,
    pub near: Near,
    /// Where the items were last laid out.
    pub window: Option<Rc<Window>>,
}

/// What a look at the series found.
#[derive(Default)]
pub struct Found {
    /// The items to call the function for before the children are known.
    pub missing: Vec<Rc<ItemPlace>>,
    /// Whether the children, or where the window hangs, are others than before.
    pub is_changed: bool,
    /// A key that a second item has.
    pub doubled: Option<String>,
}

fn series<'a>(values: &'a Values, metric: &Metric) -> &'a [Item] {
    let value = values.get(metric.key);
    value.and_then(MetricValue::as_items).unwrap_or_default()
}

/// The numbers up to `count` of the items that are there: `before` and `after` of them around the
/// item `at`, more on one side when the other has too few, and which of them stands for `at`.
fn around(
    count: usize,
    at: usize,
    [before, after]: [usize; 2],
    is_back: bool,
    is_there: impl Fn(usize) -> bool,
) -> (Vec<usize>, usize) {
    let front = |n: usize| (0..at).rev().filter(|i| is_there(*i)).take(n);
    let back = |n: usize| (at..count).filter(|i| is_there(*i)).take(n);
    let after = after + 1;
    let (few, less) = (before - front(before).count(), after - back(after).count());
    let mut all: Vec<usize> = front(before + less).collect();
    all.reverse();
    let mut anchor = all.len();
    all.extend(back(after + few));
    if anchor == all.len() || (is_back && all[anchor] != at) {
        anchor = anchor.saturating_sub(1);
    }
    (all, anchor)
}

impl State {
    /// Looks at the series again. The window is at most `height` rows high.
    pub fn follow(
        &mut self,
        list: &List,
        children: usize,
        scrolled: Option<&Scrolled>,
        context: &Context,
        height: usize,
    ) -> Found {
        let mut found = Found::default();
        let (align, offset, is_back) = match scrolled {
            Some(s) => (s.align, s.offset, s.is_back),
            None => (list.align, 0, false),
        };
        let Some((metric, function)) = list.bound() else {
            let anchor = match scrolled {
                _ if children == 0 => 0,
                Some(s) => s.number.min(children - 1),
                None => list.focus.number(children, |_, _| None),
            };
            found.is_changed = self.set_near(Near {
                numbers: (0..children).collect(),
                anchor,
                align,
                offset,
                ..Near::default()
            });
            return found;
        };
        let is_it = |f: &Function| f.to_pointer() == function.to_pointer();
        if !self.function.as_ref().is_some_and(is_it) {
            *self = State {
                function: Some(function.clone()),
                ..State::default()
            };
        }
        let items = series(&context.values, metric);
        let is_known = |v: &Rc<Values>| Rc::ptr_eq(v, &context.values);
        if !self.values.as_ref().is_some_and(is_known) {
            found.doubled = self.take(items, metric);
            self.values = Some(context.values.clone());
        }
        let count = self.order.len();
        if count == 0 {
            found.is_changed = self.set_near(Near::default());
            return found;
        }

        let item = |n: usize| &items[self.order[n]];
        let at = match scrolled {
            Some(s) => {
                let of_key = s.key.as_ref().and_then(|key| self.index.get(key));
                of_key.copied().unwrap_or(s.number).min(count - 1)
            }
            None => list.focus.number(count, |name, equals| {
                let has = |n: &usize| item(*n).get(name).is_some_and(|v| equals.is(v));
                (0..count).find(has)
            }),
        };
        let past = offset.unsigned_abs() as usize;
        let room = match align {
            Align::End => [height, 0],
            Align::Center => [height, height],
            _ if offset < 0 => [past, height],
            _ => [0, height + past],
        };
        let is_empty = |b: &Built| !b.is_stale && b.value.is_nil();
        let is_there = |n: usize| !self.built.get(&*item(n).key).is_some_and(is_empty);
        let (numbers, anchor) = around(count, at, room, is_back, is_there);
        let is_missing = |n: &&usize| self.built.get(&*item(**n).key).is_none_or(|b| b.is_stale);
        found.missing = numbers
            .iter()
            .filter(is_missing)
            .map(|&n| Rc::new(ItemPlace::new(&item(n).key, self.order[n])))
            .collect();
        if !found.missing.is_empty() {
            return found;
        }

        let empty = self.built.iter().filter(|(_, b)| is_empty(b));
        let empty: Vec<usize> = empty.map(|(key, _)| self.index[key]).collect();
        let outside =
            |range: Range<usize>| range.len() - empty.iter().filter(|n| range.contains(n)).count();
        let first = numbers.first().copied().unwrap_or(count);
        let last = numbers.last().map_or(count, |n| n + 1);
        let near = Near {
            keys: numbers.iter().map(|&n| self.key(items, n)).collect(),
            anchor,
            align,
            offset,
            outside: [outside(0..first), outside(last..count)],
            numbers,
        };
        found.is_changed = self.set_near(near);
        found
    }

    fn set_near(&mut self, near: Near) -> bool {
        let is_new = self.near != near;
        self.near = near;
        is_new
    }

    fn key(&self, items: &[Item], number: usize) -> Rc<str> {
        let key = &*items[self.order[number]].key;
        let known = self.index.get_key_value(key);
        known.map_or_else(|| key.into(), |(key, _)| key.clone())
    }

    /// Takes in the items of a refresh. Returns a key that is there twice when the keys changed.
    fn take(&mut self, items: &[Item], metric: &Metric) -> Option<String> {
        let mut doubled = None;
        let old = self.values.as_ref().map(|v| series(v, metric));
        let is_same = old.is_some_and(|old| {
            old.len() == items.len() && old.iter().zip(items).all(|(a, b)| a.key == b.key)
        });
        if !is_same {
            self.order.clear();
            self.index.clear();
            for (at, item) in items.iter().enumerate() {
                match self.index.entry(item.key.as_str().into()) {
                    Entry::Vacant(new) => {
                        new.insert(self.order.len());
                        self.order.push(at);
                    }
                    Entry::Occupied(_) => doubled = Some(item.key.clone()),
                }
            }
            self.built.retain(|key, _| self.index.contains_key(key));
        }
        for (key, built) in &mut self.built {
            let at = self.order[self.index[key]];
            built.place.at.set(at);
            for read in &mut built.reads {
                built.is_stale |= read.follow(items[at].get(read.key));
            }
        }
        doubled
    }

    /// Keeps what the function returned for the item at `place`, and the fields it read.
    pub fn set(&mut self, place: Rc<ItemPlace>, value: Value, reads: Vec<Dependency>) {
        let built = Built {
            place: place.clone(),
            value,
            reads,
            is_stale: false,
        };
        self.built.insert(place.key.clone(), built);
    }

    /// The elements of the children.
    pub fn elements(&self) -> Vec<Value> {
        let built = self.near.keys.iter().filter_map(|key| self.built.get(key));
        // One that is built again may no longer have an element.
        let values = built.map(|b| &b.value).filter(|v| !v.is_nil());
        values.cloned().collect()
    }

    /// Where one click on the sign above or below brings the window.
    pub fn scroll(&self, list: &List, below: bool, now: f64) -> Option<Scrolled> {
        let window = self.window.as_ref()?;
        let number = |child: usize| self.near.numbers.get(child).copied();
        let first = number(window.first)?;
        let (number, align, offset) = match (list.step, below) {
            (Step::Rows(rows), true) => (first, Align::Start, (window.cut + rows) as i64),
            (Step::Rows(rows), false) => (first, Align::Start, window.cut as i64 - rows as i64),
            (Step::Page, true) => {
                let next = window.next.max(window.first + 1);
                (number(next).unwrap_or(first + 1), Align::Start, 0)
            }
            (Step::Item, true) => (first + 1, Align::Start, 0),
            (Step::Page, false) => (first.checked_sub(1)?, Align::End, 0),
            (Step::Item, false) => (first.checked_sub(1)?, Align::Start, 0),
        };
        let items = self.values.as_ref().zip(list.bound());
        let items = items.map(|(values, (metric, _))| series(values, metric));
        Some(Scrolled {
            key: items
                .filter(|_| number < self.order.len())
                .map(|items| self.key(items, number)),
            number,
            align,
            offset,
            is_back: !below,
            since: now,
        })
    }
}

/// The sign for more items as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub x: usize,
    pub y: usize,
    pub text: String,
    pub is_below: bool,
}

/// Where the children of a list are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// The rows of each child; None for one that is not in the window.
    pub cells: Vec<Option<Place>>,
    /// What cuts the children that are only partly in it.
    pub view: Option<View>,
    /// How many items above and below are not shown whole.
    pub hidden: [usize; 2],
    /// Whether the signs for them have a row of the list.
    pub has_row: [bool; 2],
    pub marks: Vec<Mark>,
    /// The first child in the window, the rows of it that are not, and the first one after it that
    /// is not in the window whole.
    first: usize,
    cut: usize,
    next: usize,
}

impl List {
    /// The window on children that need `heights`, in the rows `room`. A sign for more items takes
    /// a row of them unless there `is_border`, above or below, that it can be drawn on.
    pub fn window(
        &self,
        near: &Near,
        heights: &[usize],
        room: Place,
        is_border: [bool; 2],
    ) -> Window {
        let mut rows = room.size;
        let is_over = near.rows(heights.iter().copied()) > rows;
        // The signs keep their rows as long as anything is hidden, so that nothing jumps.
        let has_row = [0, 1].map(|i| {
            let has = is_over && self.more[i].is_some() && !is_border[i] && rows > 1;
            rows -= usize::from(has);
            has
        });
        let mut window = Window {
            cells: vec![None; heights.len()],
            hidden: near.outside,
            has_row,
            ..Window::default()
        };
        if heights.is_empty() || rows == 0 {
            window.hidden[1] += heights.len();
            return window;
        }
        let from = room.at + usize::from(has_row[0]);

        // By items, one that is higher than the window is made to fit it.
        let is_whole = !matches!(self.step, Step::Rows(_));
        let most = if is_whole { rows } else { usize::MAX };
        let mut end = 0;
        let spans: Vec<Range<usize>> = heights
            .iter()
            .map(|height| {
                let start = end;
                end += height.min(&most);
                start..end
            })
            .collect();
        let last = spans.len() - 1;
        let anchor = near.anchor.min(last);
        let size = spans[anchor].len();
        let top = if is_whole {
            // The first item of those up to `to` that all fit `room`.
            let back = |to: usize, room: usize| {
                let fits = |from: &usize| spans[to].end - spans[*from].start <= room;
                (0..=to).find(fits).unwrap_or(to)
            };
            let top = match near.align {
                Align::End => back(anchor, rows),
                Align::Center => back(anchor, (rows - size) / 2 + size),
                _ => anchor,
            };
            spans[top.min(back(last, rows))].start
        } else {
            let over = size as i64 - rows as i64;
            let top = spans[anchor].start as i64
                + near.offset
                + match near.align {
                    Align::End => over,
                    Align::Center => over / 2,
                    _ => 0,
                };
            top.clamp(0, end.saturating_sub(rows) as i64) as usize
        };
        let bottom = top + rows;
        let is_in = |s: &Range<usize>| s.start >= top && s.end <= bottom;
        let is_seen = |s: &Range<usize>| s.end > top && s.start < bottom;
        let is_shown = |s: &Range<usize>| if is_whole { is_in(s) } else { is_seen(s) };
        window.first = spans.iter().position(is_shown).unwrap_or(anchor);
        window.cut = top.saturating_sub(spans[window.first].start);
        window.next = spans
            .iter()
            .position(|s| s.end > bottom)
            .unwrap_or(last + 1);
        window.hidden[0] += spans.iter().filter(|s| s.start < top).count();
        window.hidden[1] += spans.iter().filter(|s| s.end > bottom).count();
        let start = spans[window.first].start;
        for (cell, span) in window.cells.iter_mut().zip(&spans) {
            *cell = is_shown(span).then(|| Place {
                at: from + span.start - start,
                size: span.len(),
            });
        }
        if !is_whole && (window.cut > 0 || window.next <= last) {
            window.view = Some(View {
                up: window.cut,
                rows: from..from + rows,
            });
        }
        window
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(anchor: usize, align: Align, offset: i64) -> Near {
        Near {
            anchor,
            align,
            offset,
            ..Near::default()
        }
    }

    /// The first row and the height of each child in a window of `rows` rows, as it is seen.
    fn seen(step: Step, near: &Near, heights: &[usize], rows: usize) -> Vec<(usize, usize)> {
        let list = List {
            step,
            ..List::default()
        };
        let room = Place { at: 0, size: rows };
        let window = list.window(near, heights, room, [false; 2]);
        let view = window.view.unwrap_or(View {
            up: 0,
            rows: 0..rows,
        });
        let cells = window.cells.into_iter().flatten();
        let rows = cells.map(|c| (c.at..c.at + c.size).filter_map(|y| view.seen(y)));
        rows.map(|mut r| (r.next().unwrap_or(99), r.count() + 1))
            .collect()
    }

    #[test]
    fn whole_items_fill_the_window_from_its_anchor() {
        let of = |anchor, align| seen(Step::Item, &near(anchor, align, 0), &[1, 2, 1, 3, 1], 4);
        assert_eq!(of(0, Align::Start), [(0, 1), (1, 2), (3, 1)]);
        assert_eq!(of(1, Align::Start), [(0, 2), (2, 1)]);
        assert_eq!(of(2, Align::End), [(0, 1), (1, 2), (3, 1)]);
        assert_eq!(of(3, Align::End), [(0, 1), (1, 3)]);
        assert_eq!(of(2, Align::Center), [(0, 1), (1, 3)]);
        // Nothing is left empty at the end that an item before fits into.
        assert_eq!(of(4, Align::Start), [(0, 3), (3, 1)]);
        assert_eq!(of(4, Align::Center), [(0, 3), (3, 1)]);
        // One that is too high is made to fit.
        assert_eq!(
            seen(Step::Page, &near(1, Align::Start, 0), &[1, 9], 4),
            [(0, 4)]
        );
    }

    #[test]
    fn rows_cut_the_items_at_both_ends() {
        let of = |anchor, align, offset| {
            seen(Step::Rows(1), &near(anchor, align, offset), &[3, 1, 4], 4)
        };
        assert_eq!(of(0, Align::Start, 0), [(0, 3), (3, 1)]);
        assert_eq!(of(0, Align::Start, 1), [(0, 2), (2, 1), (3, 1)]);
        assert_eq!(of(1, Align::Start, -1), [(0, 1), (1, 1), (2, 2)]);
        assert_eq!(of(1, Align::Center, 0), [(0, 1), (1, 1), (2, 2)]);
        assert_eq!(of(0, Align::Start, 99), [(0, 4)]);
        assert_eq!(of(2, Align::Start, -99), [(0, 3), (3, 1)]);
    }

    #[test]
    fn the_items_around_one_make_up_for_missing_ones() {
        let all = |at, room| around(10, at, room, false, |_| true);
        assert_eq!(all(4, [0, 2]), (vec![4, 5, 6], 0));
        assert_eq!(all(4, [2, 0]), (vec![2, 3, 4], 2));
        assert_eq!(all(9, [0, 2]), (vec![7, 8, 9], 2));
        assert_eq!(all(0, [2, 0]), (vec![0, 1, 2], 0));
        let odd = |at, is_back| around(10, at, [1, 1], is_back, |n| n % 2 == 1);
        assert_eq!(odd(4, false), (vec![3, 5, 7], 1));
        assert_eq!(odd(4, true), (vec![3, 5, 7], 0));
        assert_eq!(odd(0, true), (vec![1, 3, 5], 0));
        assert_eq!(around(4, 3, [1, 1], false, |n| n == 1), (vec![1], 0));
        assert_eq!(around(4, 3, [1, 1], false, |_| false), (vec![], 0));
    }
}
