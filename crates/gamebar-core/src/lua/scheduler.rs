//! When a skin's functions run.
//!
//! A surface function runs when its surface appears or changes size, when something it depends on
//! changes structure, and when the script asks. Between two runs the bar keeps the tree fresh by
//! itself: new values reach the elements that show them, and coroutines change the elements they
//! hold.

use std::collections::BTreeSet;
use std::rc::Rc;

use mlua::{Lua, Table, Value};

use super::element::{Change, Context, Measured, number};
use super::layout::{Laid, Placed, Rect, What};
use super::level::{SAMPLES, Samples};
use super::list::Mark;
use super::paint::{paint, shows};
use super::stage::AGAIN;
use super::tree::{Id, Missing, Tree};
use super::{Entry, ErrorKind, Script, ScriptError};
use crate::cells::{Cells, View};
use crate::glyph_sets::GlyphSets;
use crate::metrics::catalogue::Metric;
use crate::metrics::registry::{Owner, Registry};
use crate::metrics::value::{MetricValue, Values};
use crate::text::{JoinedEmoji, vlen};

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

    fn error(self, message: String) -> ScriptError {
        ScriptError::new(ErrorKind::Runtime, &format!("{}: {message}", self.name()))
    }

    /// Who demands its metrics, counted from the script's own demands.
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

/// A metric that a surface's tree was built from, or a field that an item of a list was.
#[derive(Clone, Debug)]
pub(super) struct Dependency {
    pub key: &'static str,
    /// What its value was; None when it was absent.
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
    pub fn read(key: &'static str, value: Option<&MetricValue>) -> Dependency {
        Dependency {
            key,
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

    /// Whether a refresh that brings `value` changes what was built.
    pub fn follow(&mut self, value: Option<&MetricValue>) -> bool {
        let is = value.map(shape);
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
            self.0.push(Dependency::read(metric.key, value));
        }
    }
}

/// One surface as it was last built.
pub(super) struct Built {
    pub surface: Surface,
    pub size: (usize, usize),
    /// What the function returned.
    root: Option<(Value, Id)>,
    reads: Vec<Dependency>,
    shows: Vec<Dependency>,
    /// What changed since the change was last taken.
    change: Change,
    error: Option<ScriptError>,
    /// Why a coroutine of it could not go on in this frame.
    late: Option<ScriptError>,
    /// When it failed; None while it has a tree or needs none.
    failed_at: Option<f64>,
    must_build: bool,
    /// Where its elements are; None until it is laid out again.
    pub placed: Option<Vec<Placed>>,
    /// What had no room then.
    pub lost: Vec<What>,
    /// Whether items were built while it was laid out, so that it has to be once more.
    is_unsettled: bool,
    /// How far its moving texts have moved, and when the next one moves on.
    moved: Vec<usize>,
    moves_at: Option<f64>,
}

impl Built {
    fn note(&mut self, change: Change) {
        self.change = self.change.max(change);
        if change == Change::Size {
            self.placed = None;
        }
    }

    /// Leaves the surface without a tree.
    fn fail(&mut self, error: ScriptError) {
        self.root = None;
        self.shows.clear();
        self.note(Change::Size);
        self.error = Some(error);
    }

    /// Whether it has nothing to draw because of an error.
    fn has_failed(&self) -> bool {
        self.root.is_none() && self.error.is_some()
    }

    /// When it may be built: what failed waits some time.
    fn builds_at(&self) -> Option<f64> {
        let at = self.failed_at.map_or(f64::NEG_INFINITY, |at| at + AGAIN);
        self.must_build.then_some(at)
    }

    /// Notes which metrics the tree shows, and says whether there is a new one.
    fn follow_shown(&mut self, tree: &Tree, context: &Context) -> bool {
        let Some((_, root)) = &self.root else {
            return false;
        };
        let shown = tree.metrics(*root);
        self.shows.retain(|d| shown.contains(d.key));
        let count = self.shows.len();
        for key in shown {
            if !self.shows.iter().any(|d| d.key == key) {
                self.shows.push(Dependency::shown(key, &context.values));
            }
        }
        self.shows.len() > count
    }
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
    pub glyphs: GlyphSets,
    /// How joined emoji are drawn, by which texts are measured.
    pub joined: JoinedEmoji,
}

impl Script {
    /// Runs what is due in this frame and takes in what it changed.
    pub fn frame(&self, frame: &Frame) {
        if self.is_full() {
            return;
        }
        self.run_frame(frame);
        for b in self.built.borrow_mut().iter_mut() {
            if !b.has_failed() {
                b.failed_at = None;
            } else if b.failed_at.is_none() {
                b.failed_at = Some(frame.now);
                // No trigger may come to a skin that shows no metric, and a busy machine is over.
                b.must_build |= b.error.as_ref().is_some_and(ScriptError::is_passing);
            }
        }
    }

    fn run_frame(&self, frame: &Frame) {
        self.budget.begin_frame();
        let is_refresh = frame.values.is_some();
        if let Some(values) = &frame.values {
            self.shared
                .context
                .borrow_mut()
                .take(values.clone(), frame.now);
        }
        let start = self.times.get().map_or(frame.now, |(start, _)| start);
        self.times.set(Some((start, frame.now)));
        self.follow_surfaces(frame);
        self.take_images();
        self.find_triggers(is_refresh);
        let due: Vec<_> = {
            let built = self.built.borrow();
            built
                .iter()
                .filter(|b| b.builds_at().is_some_and(|at| at <= frame.now))
                .map(|b| (b.surface, b.size))
                .collect()
        };
        for (surface, size) in due {
            self.build(surface, size);
            if self.is_full() {
                return;
            }
        }
        self.resume(frame.now);
        if self.is_full() {
            return;
        }
        // What `enter` ran since the last frame, a click for one, changed elements as well.
        let is_touched = self.shared.is_touched.get();
        if is_touched {
            self.compare();
        }
        let has_returned = self.shared.tree.borrow_mut().return_lists(frame.now);
        let is_due = self.shared.are_lists_due.replace(false);
        if is_touched || is_refresh || has_returned || is_due {
            self.follow_lists();
        }
        if is_refresh {
            self.follow_values();
        }
        if self.shared.context.borrow().images.take_resized() {
            for b in self.built.borrow_mut().iter_mut() {
                b.note(Change::Size);
            }
        }
        self.lay_out();
        if is_refresh {
            self.keep_histories();
        }
        self.sample_scales();
        self.move_texts();
    }

    fn follow_surfaces(&self, frame: &Frame) {
        let has_new_glyphs = {
            let mut context = self.shared.context.borrow_mut();
            let old = (context.glyphs, context.joined);
            (context.glyphs, context.joined) = (frame.glyphs, frame.joined);
            old != (frame.glyphs, frame.joined)
        };
        if has_new_glyphs {
            self.shared.tree.borrow_mut().forget_sizes();
        }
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
                    b.must_build |= b.size != size || has_new_glyphs;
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
                    late: None,
                    failed_at: None,
                    must_build: true,
                    placed: None,
                    lost: Vec::new(),
                    is_unsettled: false,
                    moved: Vec::new(),
                    moves_at: None,
                }),
            }
        }
    }

    fn take_images(&self) {
        let images = self.shared.context.borrow().images.clone();
        let mut built = self.built.borrow_mut();
        images.keep_surfaces(|surface| built.iter().any(|b| b.surface == surface));
        let ready = images.collect();
        for b in built.iter_mut().filter(|b| ready.contains(&b.surface)) {
            b.note(Change::Look);
        }
    }

    fn find_triggers(&self, is_refresh: bool) {
        let asked = self.shared.asked.take();
        let context = self.shared.context.borrow();
        for b in self.built.borrow_mut().iter_mut() {
            b.must_build |= asked.contains(&b.surface);
            if is_refresh {
                for d in b.reads.iter_mut().chain(&mut b.shows) {
                    b.must_build |= d.follow(context.values.get(d.key));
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

    /// What a function is told of the room that it draws.
    fn room(&self, lua: &Lua, (width, height): (usize, usize)) -> mlua::Result<Table> {
        let room = lua.create_table_from([("ch_width", width), ("ch_height", height)])?;
        let sets = self.shared.context.borrow().glyphs;
        let sets = sets.names().map(|set| (set, true));
        room.raw_set("glyphs", lua.create_table_from(sets)?)?;
        Ok(room)
    }

    /// Calls the function of `surface`. A failed one leaves the surface without a tree.
    fn build(&self, surface: Surface, size: (usize, usize)) {
        self.shared.reads.take();
        let result = match self.surface(surface.name()) {
            None => Ok(Value::Nil),
            Some(function) => self.enter_as(Some(surface), Entry::Surface, |lua| {
                function.call::<Value>(self.room(lua, size)?)
            }),
        };
        let reads = self.shared.reads.take().0;
        self.shared.is_touched.set(true);
        self.shared.is_demand_new.set(true);
        self.with_built(surface, |b| {
            b.must_build = false;
            b.failed_at = None;
            if let Some((_, old)) = &b.root {
                // The function may have returned elements that it holds: those in their cells are
                // built again with the rest of the surface.
                self.shared.tree.borrow_mut().empty_slots(*old);
            }
            b.reads = reads;
            b.shows.clear();
            b.note(Change::Size);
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
        for b in self.built.borrow_mut().iter_mut() {
            if b.late.take().is_some() {
                b.note(Change::Look);
            }
        }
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
                    self.fail(owner, &e, |b| &mut b.late);
                    continue;
                }
                Err(e) => Some(e),
            };
            self.shared.live.set(self.shared.live.get() - 1);
            if let Some(e) = error {
                self.fail(owner, &e, |b| &mut b.error);
            }
            if self.is_full() {
                return;
            }
        }
    }

    /// Notes `error` in the `field` of the surface it belongs to; one of the skin's files is of
    /// every surface.
    fn fail(
        &self,
        owner: Option<Surface>,
        error: &ScriptError,
        field: impl Fn(&mut Built) -> &mut Option<ScriptError>,
    ) {
        for b in self.built.borrow_mut().iter_mut() {
            if owner.is_none_or(|o| o == b.surface) {
                *field(b) = Some(error.clone());
                b.note(Change::Look);
            }
        }
    }

    /// Reads the trees that scripts may have changed: all of them, for a closure can hold an
    /// element of any surface.
    fn compare(&self) {
        self.budget.charged(|| self.compare_all());
    }

    fn compare_all(&self) {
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
                    b.note(change);
                    if change != Change::None && shows_others(b, &tree, &context) {
                        self.shared.is_demand_new.set(true);
                    }
                }
                Err(message) => b.fail(b.surface.error(message)),
            }
        }
        tree.end_walk();
    }

    /// The surfaces that have a tree, with its root.
    fn roots(&self) -> Vec<(Surface, Id)> {
        let built = self.built.borrow();
        let roots = built
            .iter()
            .filter_map(|b| Some((b.surface, b.root.as_ref()?.1)));
        roots.collect()
    }

    /// Brings the lists of all surfaces up to date.
    fn follow_lists(&self) {
        for (surface, root) in self.roots() {
            if let Err(e) = self.follow_lists_of(surface, root) {
                self.with_built(surface, |b| b.fail(e));
            }
        }
    }

    /// Brings the lists of the tree under `root` up to date and builds the items they lack. An
    /// item may hold a list itself.
    fn follow_lists_of(&self, surface: Surface, root: Id) -> Result<(), ScriptError> {
        loop {
            let mut height = 0;
            self.with_built(surface, |b| height = b.size.1);
            let found = {
                let context = self.shared.context.borrow();
                self.shared
                    .tree
                    .borrow_mut()
                    .follow_lists(root, &context, height)
            };
            if let Some(message) = found.doubled {
                self.fail(Some(surface), &surface.error(message), |b| &mut b.error);
            }
            if found.missing.is_empty() && !found.is_changed {
                return Ok(());
            }
            self.with_built(surface, |b| {
                b.note(Change::Size);
                b.is_unsettled = true;
            });
            for missing in &found.missing {
                self.build_items(surface, missing)?;
            }
            self.compare();
            let mut failed = None;
            self.with_built(surface, |b| {
                failed = b.error.clone().filter(|_| b.root.is_none());
            });
            if let Some(e) = failed {
                return Err(e);
            }
        }
    }

    fn build_items(&self, surface: Surface, missing: &Missing) -> Result<(), ScriptError> {
        let shared = &self.shared;
        for place in &missing.items {
            *shared.item.borrow_mut() = Some((place.clone(), Vec::new()));
            shared.reads.take();
            let result = self.enter_as(Some(surface), Entry::Part, |lua| {
                let item = super::metrics::item(lua, shared, missing.metric, place)?;
                missing.function.call::<Value>(item)
            });
            self.add_reads(surface);
            let fields = shared.item.take().map(|(_, reads)| reads);
            let mut tree = shared.tree.borrow_mut();
            tree.set_item(
                missing.list,
                place.clone(),
                result?,
                fields.unwrap_or_default(),
            );
        }
        Ok(())
    }

    /// Makes `surface` depend on the metrics that a function in it has just read.
    fn add_reads(&self, surface: Surface) {
        let reads = self.shared.reads.take().0;
        self.with_built(surface, |b| {
            for read in reads {
                if !b.reads.iter().any(|d| d.key == read.key) {
                    b.reads.push(read);
                    self.shared.is_demand_new.set(true);
                }
            }
        });
    }

    fn follow_values(&self) {
        let mut tree = self.shared.tree.borrow_mut();
        let context = self.shared.context.borrow();
        for b in self.built.borrow_mut().iter_mut() {
            if let Some((_, id)) = &b.root {
                let change = tree.follow_values(*id, &context);
                b.note(change);
            }
        }
    }

    /// Lets go of the histories that no surface shows after a refresh.
    fn keep_histories(&self) {
        let tree = self.shared.tree.borrow();
        let built = self.built.borrow();
        let roots = built.iter().filter_map(|b| Some(b.root.as_ref()?.1));
        let asked: Vec<_> = roots.flat_map(|root| tree.histories(root)).collect();
        let mut context = self.shared.context.borrow_mut();
        let values = context.values.clone();
        let histories = Rc::make_mut(&mut context.histories);
        // What a surface showed that failed it shows again when it is over.
        if built.iter().any(|b| b.error.is_some()) {
            asked.iter().for_each(|h| histories.ask(h, &values));
        } else {
            histories.keep(&asked, &values);
        }
    }

    /// The seconds kept of the metric `key`, one number for each way to put them together.
    pub fn kept(&self, key: &str) -> Vec<usize> {
        self.shared.context.borrow().histories.spans(key).collect()
    }

    /// Takes the samples of the scales that are new on the surfaces.
    fn sample_scales(&self) {
        for (surface, root) in self.roots() {
            let new = self.shared.tree.borrow().new_scales(root);
            for scale in new {
                let points = self.enter_as(Some(surface), Entry::Scale, |_| {
                    self.sample.call::<Vec<f64>>((&scale, SAMPLES))
                });
                match points.map(Samples::new) {
                    Ok(Some(samples)) => {
                        self.shared.tree.borrow_mut().set_samples(&scale, samples);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.with_built(surface, |b| b.fail(e));
                        break;
                    }
                }
            }
        }
    }

    /// The seconds since the first frame. The texts move by them, so one that is built again goes on
    /// where it was.
    fn time(&self) -> f64 {
        self.times.get().map_or(0.0, |(start, now)| now - start)
    }

    fn move_texts(&self) {
        let (tree, context) = (self.shared.tree.borrow(), self.shared.context.borrow());
        let time = self.time();
        for b in self.built.borrow_mut().iter_mut() {
            let mut moved = Vec::new();
            let mut next: Option<f64> = None;
            for p in b.placed.iter().flatten() {
                let What::Element(id) = p.what else {
                    continue;
                };
                let text = tree.node(id).map(|node| &node.spec.text);
                if let Some(m) = text.and_then(|t| t.moved(&context, p.rect, time)) {
                    moved.push(m.by);
                    next = Some(next.map_or(m.next, |n| n.min(m.next)));
                }
            }
            b.moves_at = next
                .zip(self.times.get())
                .map(|(next, (_, now))| now + next);
            if b.moved != moved {
                b.moved = moved;
                b.note(Change::Look);
            }
        }
    }

    /// Lays out the surfaces whose layout is no longer right.
    fn lay_out(&self) {
        // A function in a cell may return a list, whose items then change the layout.
        const MOST: usize = 8;
        for _ in 0..MOST {
            let mut due = Vec::new();
            for b in self.built.borrow_mut().iter_mut() {
                let is_due = std::mem::take(&mut b.is_unsettled) || b.placed.is_none();
                if let Some((_, root)) = b.root.as_ref().filter(|_| is_due) {
                    due.push((b.surface, b.size, *root));
                }
            }
            if due.is_empty() {
                return;
            }
            self.lay_out_all(due);
        }
    }

    fn lay_out_all(&self, due: Vec<(Surface, (usize, usize), Id)>) {
        for (surface, (width, height), root) in due {
            let rect = Rect {
                width,
                height,
                ..Rect::default()
            };
            let start = self.budget.clock().now();
            let mut laid = Laid::default();
            let result = self.lay(surface, root, rect, &mut laid);
            let took = self.budget.clock().now().saturating_sub(start);
            self.timing.borrow_mut().layout.note(took);
            self.with_built(surface, |b| match result {
                Ok(()) => {
                    b.placed = Some(laid.placed);
                    b.lost = laid.lost;
                    let tree = self.shared.tree.borrow();
                    if shows_others(b, &tree, &self.shared.context.borrow()) {
                        self.shared.is_demand_new.set(true);
                    }
                }
                Err(e) => b.fail(e),
            });
        }
    }

    /// Puts the tree under `root` into `rect`, and what the functions in its cells return into
    /// those.
    fn lay(
        &self,
        surface: Surface,
        root: Id,
        rect: Rect,
        out: &mut Laid,
    ) -> Result<(), ScriptError> {
        let laid = {
            let context = self.shared.context.borrow();
            let mut tree = self.shared.tree.borrow_mut();
            tree.lay(root, rect, &context)
        };
        let laid = laid.map_err(|e| surface.error(e))?;
        out.lost.extend(laid.lost);
        for p in laid.placed {
            let What::Function { grid, number } = p.what else {
                out.placed.push(p);
                continue;
            };
            let size = (p.rect.width, p.rect.height);
            if let Some(root) = self.fill_cell(surface, grid, number, size)? {
                self.follow_lists_of(surface, root)?;
                let start = out.placed.len();
                self.lay(surface, root, p.rect, out)?;
                for below in &mut out.placed[start..] {
                    below.view = View::nest(below.view.take(), p.view.as_ref());
                }
            }
        }
        Ok(())
    }

    /// The element that the function in a cell of the size `size` returns. After the surface was
    /// built it is called once, and again only when that size is another one.
    fn fill_cell(
        &self,
        surface: Surface,
        grid: Id,
        number: usize,
        size: (usize, usize),
    ) -> Result<Option<Id>, ScriptError> {
        let shared = &self.shared;
        let slot = shared.tree.borrow().slot(grid, number).cloned();
        let Some(slot) = slot else {
            return Ok(None);
        };
        if slot.size == Some(size) {
            return Ok(slot.root());
        }
        shared.tree.borrow_mut().empty_slot(grid, number);
        shared.reads.take();
        let result = self.enter_as(Some(surface), Entry::Part, |lua| {
            slot.function.call::<Value>(self.room(lua, size)?)
        });
        self.add_reads(surface);
        let returned = result?;
        self.budget
            .charged(|| self.take_returned(surface, grid, number, returned, size))
    }

    /// Puts what a cell's function returned into the cell. The function may have reached any element
    /// there is, but may change only the one it returns.
    fn take_returned(
        &self,
        surface: Surface,
        grid: Id,
        number: usize,
        returned: Value,
        size: (usize, usize),
    ) -> Result<Option<Id>, ScriptError> {
        let shared = &self.shared;
        self.walks.set(self.walks.get() + 1);
        let mut tree = shared.tree.borrow_mut();
        let mut others = shared.missed.take();
        tree.start_walk();
        for b in self.built.borrow_mut().iter_mut() {
            let Some((root, _)) = &b.root else {
                continue;
            };
            let (_, change) = tree.compare(root).map_err(|e| surface.error(e))?;
            b.note(change);
            others = others.max(change);
        }
        if others != Change::None {
            let cell = tree.cell_path(grid, number);
            return Err(surface.error(format!(
                "{cell}: the function changed an element other than the one it returned"
            )));
        }
        let filled = tree.fill_slot(grid, number, returned, size);
        tree.end_walk();
        shared.is_touched.set(false);
        filled.map_err(|e| surface.error(e))
    }

    /// Draws `surface` as it was last laid out.
    pub fn draw(&self, surface: Surface, cells: &mut Cells) {
        let built = self.built.borrow();
        let placed = built.iter().find(|b| b.surface == surface);
        let placed = placed.and_then(|b| b.placed.as_deref()).unwrap_or_default();
        let context = self.shared.context.borrow();
        let tree = self.shared.tree.borrow();
        let shows = shows(&tree, placed, &context);
        let tiles = context.images.show(surface, &shows);
        paint(&tree, placed, &tiles, self.time(), &context, cells);
    }

    /// Scrolls the list whose sign for more items is at `x`, `y` of `surface`; false when there is
    /// none.
    pub fn scroll(&self, surface: Surface, x: usize, y: usize) -> bool {
        let mut clicked = None;
        self.with_built(surface, |b| {
            clicked = b.placed.iter().flatten().rev().find_map(|p| {
                let (What::Element(id), Some(window)) = (p.what, &p.window) else {
                    return None;
                };
                let is_at = |mark: &&Mark| {
                    let row = p.view.as_ref().map_or(Some(mark.y), |v| v.seen(mark.y));
                    row == Some(y) && (mark.x..mark.x + vlen(&mark.text)).contains(&x)
                };
                window
                    .marks
                    .iter()
                    .find(is_at)
                    .map(|mark| (id, mark.is_below))
            });
        });
        let Some((id, is_below)) = clicked else {
            return false;
        };
        let now = self.times.get().map_or(0.0, |(_, now)| now);
        self.shared.tree.borrow_mut().scroll(id, is_below, now);
        self.shared.are_lists_due.set(true);
        true
    }

    /// The places on `surface`, one line for each: what it is, where, and how large.
    pub fn places(&self, surface: Surface) -> Option<String> {
        let built = self.built.borrow();
        let b = built.iter().find(|b| b.surface == surface)?;
        let tree = self.shared.tree.borrow();
        let lines = b.placed.as_ref()?.iter();
        Some(lines.map(|p| tree.place(p) + "\n").collect())
    }

    /// What changed on `surface` since this was last asked.
    pub fn take_change(&self, surface: Surface) -> Change {
        let mut change = Change::None;
        self.with_built(surface, |b| change = std::mem::take(&mut b.change));
        change
    }

    /// Whether any surface has an error.
    pub fn has_error(&self) -> bool {
        let built = self.built.borrow();
        built.iter().any(|b| b.error.is_some() || b.late.is_some())
    }

    /// Why `surface` could not be built, or a coroutine of it stopped.
    pub fn error(&self, surface: Surface) -> Option<ScriptError> {
        let built = self.built.borrow();
        let b = built.iter().find(|b| b.surface == surface)?;
        b.error.as_ref().or(b.late.as_ref()).cloned()
    }

    /// The errors of all surfaces.
    pub fn errors(&self) -> Vec<ScriptError> {
        let all = Surface::ALL.into_iter();
        all.filter_map(|surface| self.error(surface)).collect()
    }

    /// Why none of the surfaces that the skin uses has anything to draw; None when one has, or when
    /// it uses none.
    pub(super) fn failure(&self) -> Option<ScriptError> {
        let built = self.built.borrow();
        // One whose memory is full will not be laid out any more.
        let is_drawn = |b: &Built| b.root.is_some() && (b.placed.is_some() || !self.is_full());
        if built.iter().any(is_drawn) {
            return None;
        }
        built.iter().find_map(|b| b.error.clone())
    }

    /// When the next coroutine goes on, a text moves, a list returns to its focus or a surface is
    /// built again, which is at once when a script asked for it; None when nothing will.
    pub fn next_wake(&self) -> Option<f64> {
        let all = self.shared.animations.borrow();
        let built = self.built.borrow();
        let moves = built.iter().filter_map(|b| b.moves_at);
        let tree = self.shared.tree.borrow();
        let wakes = all.iter().map(|a| a.wake).chain(moves);
        let builds = built.iter().filter_map(Built::builds_at);
        let asked = self.shared.asked.borrow();
        let is_asked = |b: &&Built| asked.contains(&b.surface) && b.builds_at().is_none();
        let asked = built.iter().filter(is_asked).map(|_| f64::NEG_INFINITY);
        let is_resized = self.shared.context.borrow().images.is_resized();
        let resized = is_resized.then_some(f64::NEG_INFINITY);
        let wakes = wakes.chain(builds).chain(asked).chain(resized);
        wakes.chain(tree.returns()).reduce(f64::min)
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
        let measured = self.shared.tree.borrow_mut().measure(root, &context);
        measured.ok()
    }

    /// The tree of `surface` as indented lines.
    pub fn outline(&self, surface: Surface) -> Option<String> {
        let root = self.root(surface)?;
        let context = self.shared.context.borrow();
        Some(self.shared.tree.borrow().outline(root, &context))
    }

    /// Demands of `registry` what the skin uses, when that changed.
    pub fn demand(&self, registry: &mut Registry) {
        self.demand_as(0, registry);
    }

    /// Ends what [`Script::demand_as`] demanded as `first`.
    pub(super) fn release_as(first: Owner, registry: &mut Registry) {
        for owner in 0..=Surface::ALL.len() as Owner {
            registry.release(first + owner);
        }
    }

    /// The same as the owner `first` and those right after it. Returns whether these are other
    /// metrics than before.
    pub(super) fn demand_as(&self, first: Owner, registry: &mut Registry) -> bool {
        if !self.shared.is_demand_new.replace(false) {
            return false;
        }
        let every = self.shared.every.borrow();
        let mut all = BTreeSet::new();
        let mut of = |owner: Owner, keys: BTreeSet<&'static str>| {
            registry.release(first + owner);
            for key in keys {
                registry.demand(first + owner, key, every.get(key).copied());
                all.insert(key);
            }
        };
        of(0, self.shared.used.borrow().clone());
        let built = self.built.borrow();
        for surface in Surface::ALL {
            let b = built.iter().find(|b| b.surface == surface);
            let keys = b.into_iter().flat_map(|b| b.reads.iter().chain(&b.shows));
            of(surface.owner(), keys.map(|d| d.key).collect());
        }
        self.demanded.replace(all.clone()) != all
    }
}

/// Notes which metrics the tree of `b` shows now. Returns whether they are others than before.
fn shows_others(b: &mut Built, tree: &Tree, context: &Context) -> bool {
    let keys = |b: &Built| b.shows.iter().map(|d| d.key).collect::<BTreeSet<_>>();
    let before = keys(b);
    let mut known = std::mem::take(&mut b.shows);
    b.follow_shown(tree, context);
    let now = keys(b);
    // What is known of a metric that is still shown stays.
    known.retain(|d| now.contains(d.key));
    b.shows.retain(|d| !before.contains(d.key));
    b.shows.append(&mut known);
    now != before
}
