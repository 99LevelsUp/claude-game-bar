//! When a skin's functions run.
//!
//! A surface function runs when its surface appears or changes size, when something it depends on
//! changes structure, and when the script asks. Between two runs the bar keeps the tree fresh by
//! itself: new values reach the elements that show them, and coroutines change the elements they
//! hold.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

use mlua::Value;

use super::element::{Change, Measured, number};
use super::tree::Id;
use super::{Entry, ErrorKind, Script, ScriptError};
use crate::metrics::catalogue::Metric;
use crate::metrics::registry::{Owner, Registry};
use crate::metrics::value::{MetricValue, Values};

/// A place where a skin can draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Surface {
    Under,
    Above,
    Pane,
    Underlay,
}

impl Surface {
    pub const ALL: [Surface; 4] = [
        Surface::Under,
        Surface::Above,
        Surface::Pane,
        Surface::Underlay,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Surface::Under => "under",
            Surface::Above => "above",
            Surface::Pane => "pane",
            Surface::Underlay => "underlay",
        }
    }

    /// Who demands its metrics. The script's own demands are of owner 0.
    fn owner(self) -> Owner {
        self as Owner + 1
    }
}

/// The part of a metric's value that a decision may hang on.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// A number: how large it is decides nothing.
    Any,
    Text(String),
    Items(usize),
}

/// A metric that a surface's tree was built from.
#[derive(Clone, Debug)]
struct Dependency {
    key: &'static str,
    /// What the metric was; None when it was absent.
    was: Option<Shape>,
    /// Whether it was already absent instead of present, or the other way round, at the last
    /// refresh.
    has_flipped: bool,
}

fn shape(value: &MetricValue) -> Shape {
    match value {
        MetricValue::Text { text, .. } | MetricValue::Enum(text) => Shape::Text(text.clone()),
        MetricValue::Items(items) => Shape::Items(items.len()),
        _ => Shape::Any,
    }
}

impl Dependency {
    fn read(metric: &'static Metric, value: Option<&MetricValue>) -> Dependency {
        Dependency {
            key: metric.key,
            was: value.map(shape),
            has_flipped: false,
        }
    }

    /// A metric that is only shown: its value reaches the element by itself.
    fn shown(key: &'static str, values: &Values) -> Dependency {
        Dependency {
            key,
            was: values.get(key).map(|_| Shape::Any),
            has_flipped: false,
        }
    }

    /// Whether the refresh to `values` changes what was built.
    fn follow(&mut self, values: &Values) -> bool {
        let is = values.get(self.key).map(shape);
        match (&self.was, is) {
            (Some(was), Some(is)) => {
                self.has_flipped = false;
                *was != Shape::Any && *was != is
            }
            (None, None) => {
                self.has_flipped = false;
                false
            }
            // It must hold for one refresh, so that a flicker rebuilds nothing.
            _ => std::mem::replace(&mut self.has_flipped, true),
        }
    }
}

/// The metrics that a surface function read.
#[derive(Default)]
pub(super) struct Reads(Vec<Dependency>);

impl Reads {
    pub fn note(&mut self, metric: &'static Metric, value: Option<&MetricValue>) {
        if !self.0.iter().any(|d| d.key == metric.key) {
            self.0.push(Dependency::read(metric, value));
        }
    }
}

/// One surface as it was last built.
pub(super) struct Built {
    surface: Surface,
    size: (usize, usize),
    /// What the function returned.
    root: Option<(Value, Id)>,
    reads: Vec<Dependency>,
    shows: Vec<Dependency>,
    /// What changed since the change was last taken.
    change: Change,
    error: Option<ScriptError>,
    must_build: bool,
}

/// What a frame brings.
pub struct Frame<'a> {
    /// Seconds of a clock that does not go back.
    pub now: f64,
    /// The metrics' values when they were read anew; None for a frame between two refreshes.
    pub values: Option<Rc<Values>>,
    /// The surfaces there are, and their width and height in cells.
    pub surfaces: &'a [(Surface, usize, usize)],
    /// The glyph sets that may be drawn.
    pub glyphs: &'a [&'a str],
}

impl Script {
    /// Runs what is due in this frame and takes in what it changed.
    pub fn frame(&self, frame: &Frame) {
        self.budget.begin_frame();
        let is_refresh = frame.values.is_some();
        if let Some(values) = &frame.values {
            self.shared.context.borrow_mut().values = values.clone();
        }
        self.follow_surfaces(frame);
        self.find_triggers(is_refresh);
        let due: Vec<_> = {
            let built = self.built.borrow();
            built
                .iter()
                .filter(|b| b.must_build)
                .map(|b| (b.surface, b.size))
                .collect()
        };
        for (surface, size) in due {
            self.build(surface, size, frame.glyphs);
        }
        self.resume(frame.now);
        // What `enter` ran since the last frame, a click for one, changed elements as well.
        if self.shared.is_touched.get() {
            self.compare();
        }
        if is_refresh {
            self.follow_values();
        }
    }

    fn follow_surfaces(&self, frame: &Frame) {
        let mut built = self.built.borrow_mut();
        let count = built.len();
        built.retain(|b| frame.surfaces.iter().any(|(s, ..)| *s == b.surface));
        if built.len() != count {
            self.shared.is_touched.set(true);
            self.shared.is_demand_new.set(true);
        }
        for (surface, width, height) in frame.surfaces {
            let size = (*width, *height);
            match built.iter_mut().find(|b| b.surface == *surface) {
                Some(b) => {
                    b.must_build |= b.size != size;
                    b.size = size;
                }
                None => built.push(Built {
                    surface: *surface,
                    size,
                    root: None,
                    reads: Vec::new(),
                    shows: Vec::new(),
                    change: Change::None,
                    error: None,
                    must_build: true,
                }),
            }
        }
    }

    fn find_triggers(&self, is_refresh: bool) {
        let asked = self.shared.asked.take();
        let context = self.shared.context.borrow();
        for b in self.built.borrow_mut().iter_mut() {
            b.must_build |= asked.contains(&b.surface);
            if is_refresh {
                for d in b.reads.iter_mut().chain(&mut b.shows) {
                    b.must_build |= d.follow(&context.values);
                }
            }
        }
    }

    fn with_built(&self, surface: Surface, change: impl FnOnce(&mut Built)) {
        let mut built = self.built.borrow_mut();
        if let Some(b) = built.iter_mut().find(|b| b.surface == surface) {
            change(b);
        }
    }

    /// Calls the function of `surface`. A failed one leaves the surface without a tree.
    fn build(&self, surface: Surface, (width, height): (usize, usize), glyphs: &[&str]) {
        self.shared.reads.take();
        let result = match self.surface(surface.name()) {
            None => Ok(Value::Nil),
            Some(function) => self.enter_as(Some(surface), Entry::Surface, |lua| {
                let about = lua.create_table()?;
                about.raw_set("ch_width", width)?;
                about.raw_set("ch_height", height)?;
                let sets = glyphs.iter().map(|set| (*set, true));
                about.raw_set("glyphs", lua.create_table_from(sets)?)?;
                function.call::<Value>(about)
            }),
        };
        let reads = self.shared.reads.take().0;
        self.shared.is_touched.set(true);
        self.shared.is_demand_new.set(true);
        self.with_built(surface, |b| {
            b.must_build = false;
            b.reads = reads;
            b.shows.clear();
            b.change = Change::Size;
            (b.root, b.error) = match result {
                Ok(Value::Nil) => (None, None),
                Ok(root) => (Some((root, 0)), None),
                Err(e) => (None, Some(e)),
            };
        });
    }

    /// Goes on with every coroutine whose time has come.
    fn resume(&self, now: f64) {
        let due: Vec<_> = {
            let mut all = self.shared.animations.borrow_mut();
            all.extract_if(.., |a| a.wake <= now).collect()
        };
        for mut animation in due {
            let owner = animation.owner;
            let calls = self.budget.calls();
            let result = self.enter_as(owner, Entry::Resume, |_| {
                animation.thread.resume::<Value>(())
            });
            let error = match result {
                Ok(slept) if animation.thread.is_resumable() => {
                    let seconds = number(&slept).unwrap_or(0.0);
                    // Steady as long as the frames keep up with it.
                    animation.wake = (animation.wake + seconds).max(now);
                    if animation.wake == now && seconds > 0.0 {
                        animation.wake = now + seconds;
                    }
                    self.shared.animations.borrow_mut().push(animation);
                    continue;
                }
                Ok(_) => None,
                // The frame's time was over before it could start: it goes on in the next one.
                // One that did run and slept too late is stopped, though it could go on.
                Err(e) if e.kind == ErrorKind::Budget && self.budget.calls() == calls => {
                    self.shared.animations.borrow_mut().push(animation);
                    self.fail(owner, e);
                    continue;
                }
                Err(e) => Some(e),
            };
            self.shared.live.set(self.shared.live.get() - 1);
            if let Some(e) = error {
                self.fail(owner, e);
            }
        }
    }

    /// Shows `error` on the surface it belongs to; one of the skin's files is of every surface.
    fn fail(&self, owner: Option<Surface>, error: ScriptError) {
        for b in self.built.borrow_mut().iter_mut() {
            if owner.is_none_or(|o| o == b.surface) {
                b.error = Some(error.clone());
                b.change = b.change.max(Change::Look);
            }
        }
    }

    /// Reads the trees that scripts may have changed: all of them, for a closure can hold an
    /// element of any surface.
    fn compare(&self) {
        let start = Instant::now();
        self.walks.set(self.walks.get() + 1);
        self.shared.is_touched.set(false);
        let mut tree = self.shared.tree.borrow_mut();
        let context = self.shared.context.borrow();
        // Which surface it was on is not known: the element may since have moved.
        let missed = self.shared.missed.take();
        tree.start_walk();
        for b in self.built.borrow_mut().iter_mut() {
            let Some((root, id)) = &mut b.root else {
                continue;
            };
            match tree.compare(root) {
                Ok((now, change)) => {
                    let change = change.max(missed);
                    *id = now;
                    b.change = b.change.max(change);
                    if change == Change::None {
                        continue;
                    }
                    let shown = tree.metrics(now);
                    b.shows.retain(|d| shown.contains(d.key));
                    for key in shown {
                        if !b.shows.iter().any(|d| d.key == key) {
                            b.shows.push(Dependency::shown(key, &context.values));
                            self.shared.is_demand_new.set(true);
                        }
                    }
                }
                Err(message) => {
                    b.root = None;
                    b.shows.clear();
                    b.change = Change::Size;
                    b.error = Some(ScriptError {
                        kind: ErrorKind::Runtime,
                        message: format!("{}: {message}", b.surface.name()),
                    });
                }
            }
        }
        tree.end_walk();
        self.budget.charge(start.elapsed());
    }

    fn follow_values(&self) {
        let mut tree = self.shared.tree.borrow_mut();
        let context = self.shared.context.borrow();
        for b in self.built.borrow_mut().iter_mut() {
            if let Some((_, id)) = &b.root {
                b.change = b.change.max(tree.follow_values(*id, &context));
            }
        }
    }

    /// What changed on `surface` since this was last asked.
    pub fn take_change(&self, surface: Surface) -> Change {
        let mut change = Change::None;
        self.with_built(surface, |b| change = std::mem::take(&mut b.change));
        change
    }

    /// Why `surface` could not be built, or a coroutine of it stopped.
    pub fn error(&self, surface: Surface) -> Option<ScriptError> {
        let built = self.built.borrow();
        built.iter().find(|b| b.surface == surface)?.error.clone()
    }

    /// When the next coroutine goes on; None when none waits.
    pub fn next_wake(&self) -> Option<f64> {
        let all = self.shared.animations.borrow();
        all.iter().map(|a| a.wake).reduce(f64::min)
    }

    fn root(&self, surface: Surface) -> Option<Id> {
        let built = self.built.borrow();
        let b = built.iter().find(|b| b.surface == surface)?;
        b.root.as_ref().map(|(_, id)| *id)
    }

    /// The room the tree of `surface` needs.
    pub fn measured(&self, surface: Surface) -> Option<Measured> {
        let root = self.root(surface)?;
        let context = self.shared.context.borrow();
        Some(self.shared.tree.borrow_mut().measure(root, &context))
    }

    /// The tree of `surface` as indented lines.
    pub fn outline(&self, surface: Surface) -> Option<String> {
        let root = self.root(surface)?;
        let context = self.shared.context.borrow();
        Some(self.shared.tree.borrow().outline(root, &context))
    }

    /// Demands of `registry` what the skin uses, when that changed.
    pub fn demand(&self, registry: &mut Registry) {
        if !self.shared.is_demand_new.replace(false) {
            return;
        }
        let every = self.shared.every.borrow();
        let mut of = |owner: Owner, keys: BTreeSet<&'static str>| {
            registry.release(owner);
            for key in keys {
                registry.demand(owner, key, every.get(key).copied());
            }
        };
        of(0, self.shared.used.borrow().clone());
        let built = self.built.borrow();
        for surface in Surface::ALL {
            let b = built.iter().find(|b| b.surface == surface);
            let keys = b.into_iter().flat_map(|b| b.reads.iter().chain(&b.shows));
            of(surface.owner(), keys.map(|d| d.key).collect());
        }
    }
}
