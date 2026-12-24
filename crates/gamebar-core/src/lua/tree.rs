//! The elements that are on a surface, as the bar last saw them.
//!
//! A skin changes an element by writing into its table, which tells nobody. So after scripts have
//! run the bar walks the trees and compares each table with what it read of it before. The walk
//! only reads tables, past their metatables: it never runs any of the skin's code.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use mlua::{Function, Table, Value};

use super::element::{Change, Context, Kind, Measured, Prop, Spec, Tables, number, type_name};
use super::layout::{self, Laid, Placed, Rect, What};
use super::level::{Curve, Samples, Scales};
use super::list::{Scrolled, State};
use super::metrics::Place;
use super::scheduler::Dependency;
use crate::metrics::catalogue::Metric;
use crate::metrics::history::History;

/// How deep elements may nest, and how many of them one skin may show.
pub const DEPTH: usize = 32;
pub const ELEMENTS: usize = 2000;
/// The most bytes of text in their properties. A layout reads all of it, more than once.
pub const TEXT: usize = 256 * 1024;
/// The most characters of an element's name in a message.
const NAME: usize = 40;

/// An element's identity: the address of its table, which cannot be used again while the node
/// holds the table.
pub type Id = usize;

fn id_of(table: &Table) -> Id {
    table.to_pointer() as Id
}

/// What messages call an element whose properties are not read yet.
struct Name<'a>(&'a Table, Kind);

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.raw_get("name") {
            Ok(Value::String(name)) => f.write_str(&name.to_string_lossy()),
            _ => f.write_str(self.1.name()),
        }
    }
}

/// The metatables of the elements, by address.
pub type Kinds = Rc<HashMap<usize, Kind>>;

/// One numbered entry of an element.
#[derive(Clone, Debug)]
pub enum Child {
    Element(Id),
    Function(Slot),
}

/// A function in a cell, with what it last returned.
#[derive(Clone, Debug)]
pub struct Slot {
    pub function: Function,
    /// The width and height of the cell it was called with; None while it was not.
    pub size: Option<(usize, usize)>,
    /// What it returned; None when that was nothing.
    root: Option<(Value, Id)>,
}

impl Slot {
    /// The element it returned.
    pub fn root(&self) -> Option<Id> {
        self.root.as_ref().map(|(_, id)| *id)
    }
}

impl Child {
    /// The element it shows.
    fn root(&self) -> Option<Id> {
        match self {
            Child::Element(id) => Some(*id),
            Child::Function(slot) => slot.root(),
        }
    }

    fn slot(&self) -> Option<&Slot> {
        match self {
            Child::Function(slot) => Some(slot),
            Child::Element(_) => None,
        }
    }
}

impl PartialEq for Child {
    fn eq(&self, other: &Child) -> bool {
        match (self, other) {
            (Child::Element(a), Child::Element(b)) => a == b,
            (Child::Function(a), Child::Function(b)) => {
                a.function.to_pointer() == b.function.to_pointer()
            }
            _ => false,
        }
    }
}

pub struct Node {
    /// Keeps the table alive, and with it its address.
    _table: Table,
    pub kind: Kind,
    pub parent: Option<Id>,
    /// The properties as last read, in the table's order; None when they could not be.
    props: Option<Vec<(&'static str, Value, Prop)>>,
    pub spec: Spec,
    pub children: Vec<Child>,
    /// The bytes of text in its properties.
    text: usize,
    /// What a list knows of its items.
    pub list: Option<Box<State>>,
    /// Unlike that of any other element there was, also of those that are gone.
    pub number: u64,
    measured: Option<Measured>,
    /// The width a text with a metric was laid out in, and the rows it took there.
    laid: Option<(usize, usize)>,
    /// The walk that last came by.
    walk: u64,
}

#[derive(Default)]
pub struct Tree {
    kinds: Kinds,
    scales: Scales,
    nodes: HashMap<Id, Node>,
    /// Where the lists are that a click has moved from their focus.
    scrolled: HashMap<Id, Scrolled>,
    /// The last number of an element.
    numbers: u64,
    walk: u64,
    /// The elements this walk has seen.
    seen: usize,
    /// The bytes of text in them.
    text: usize,
    measures: usize,
    /// How many needs of elements the layouts asked for.
    work: usize,
    tables: Tables,
}

/// The items of a list that its function is to be called for.
pub struct Missing {
    pub list: Id,
    pub metric: &'static Metric,
    pub function: Function,
    pub items: Vec<Rc<Place>>,
}

/// What a look at the lists of a tree found.
#[derive(Default)]
pub struct Lists {
    pub missing: Vec<Missing>,
    pub is_changed: bool,
    /// What to tell of items that have the same key.
    pub doubled: Option<String>,
}

/// What a table holds now.
struct Entries {
    /// None when the properties are the ones last read.
    props: Option<Vec<(&'static str, Value, Prop)>>,
    children: Vec<Value>,
}

impl Tree {
    pub fn new(kinds: Kinds, scales: Scales) -> Tree {
        Tree {
            kinds,
            scales,
            ..Tree::default()
        }
    }

    pub fn node(&self, id: Id) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// How many elements were measured so far.
    pub fn measures(&self) -> usize {
        self.measures
    }

    /// How many needs of elements were worked out for layouts so far.
    pub fn work(&self) -> usize {
        self.work
    }

    /// Starts a walk: an element may be met once until the next one.
    pub fn start_walk(&mut self) {
        self.walk += 1;
        self.seen = 0;
        self.text = 0;
    }

    /// Lets go of every element that the walk has not met.
    pub fn end_walk(&mut self) {
        let walk = self.walk;
        self.nodes.retain(|_, node| node.walk == walk);
        self.scrolled.retain(|id, _| self.nodes.contains_key(id));
        let levels = self.nodes.values().map(|node| &node.spec.level);
        self.scales.keep_those_of(levels);
    }

    /// The scales in the tree under `root` that have no samples yet, each once.
    pub fn new_scales(&self, root: Id) -> Vec<Function> {
        if !self.scales.has_new() {
            return Vec::new();
        }
        let ids = self.under(root).into_iter();
        let levels = ids.filter_map(|id| Some(&self.nodes.get(&id)?.spec.level));
        let new = levels.filter(|l| matches!(l.curve, Curve::Own(None)));
        let mut scales: Vec<Function> = Vec::new();
        for scale in new.filter_map(|l| l.scale.as_ref()) {
            if !scales.iter().any(|s| s.to_pointer() == scale.to_pointer()) {
                scales.push(scale.clone());
            }
        }
        scales
    }

    pub fn set_samples(&mut self, scale: &Function, samples: Samples) {
        self.scales.set(scale, Rc::new(samples));
        for node in self.nodes.values_mut() {
            let level = &mut node.spec.level;
            if let Some(own) = &level.scale {
                level.curve = self.scales.curve(own);
            }
        }
    }

    /// Reads the tree under `root` and says what changed in it. Fails with a message that names
    /// the element at fault.
    pub fn compare(&mut self, root: &Value) -> Result<(Id, Change), String> {
        let result = self.visit(root, None, 0);
        self.tables = Tables::default();
        result
    }

    fn kind_of(&self, value: &Value) -> Option<(Table, Kind)> {
        let table = value.as_table()?;
        let kind = self.kinds.get(&id_of(&table.metatable()?))?;
        Some((table.clone(), *kind))
    }

    fn visit(
        &mut self,
        value: &Value,
        parent: Option<Id>,
        depth: usize,
    ) -> Result<(Id, Change), String> {
        let Some((table, kind)) = self.kind_of(value) else {
            return Err(format!("a {} is not an element", type_name(value)));
        };
        let name = Name(&table, kind);
        let id = id_of(&table);
        if depth == DEPTH {
            return Err(format!("{name}: elements nest deeper than {DEPTH}"));
        }
        self.seen += 1;
        if self.seen > ELEMENTS {
            return Err(format!("{name}: there are more than {ELEMENTS} elements"));
        }
        let walk = self.walk;
        self.numbers += 1;
        let node = self.nodes.entry(id).or_insert_with(|| Node {
            number: self.numbers,
            _table: table.clone(),
            kind,
            parent,
            props: None,
            spec: Spec::default(),
            children: Vec::new(),
            text: 0,
            list: (kind == Kind::List).then(Box::default),
            measured: None,
            laid: None,
            walk: 0,
        });
        if node.walk == walk {
            return Err(format!("{name}: the same element is placed twice"));
        }
        node.walk = walk;
        node.parent = parent;
        let entries = read(kind, &table, node.props.as_deref(), &mut self.tables)
            .map_err(|e| format!("{name}: {e}"))?;
        let mut change = match node.props {
            Some(_) => Change::None,
            None => Change::Size,
        };
        if let Some(props) = entries.props {
            let old = node.props.take().unwrap_or_default();
            let named = props.iter().map(|(name, _, prop)| (*name, prop));
            // On a failure nothing is kept, so that the next walk reads it all again.
            let mut spec = Spec::read(kind, named).map_err(|e| format!("{name}: {e}"))?;
            if let Some(scale) = &spec.level.scale {
                spec.level.curve = self.scales.curve(scale);
            }
            spec.level.check(kind).map_err(|e| format!("{name}: {e}"))?;
            node.spec = spec;
            node.text = props.iter().map(|(_, _, prop)| prop.text_size()).sum();
            change = change.max(changed(kind, &old, &props));
            node.props = Some(props);
        }
        self.text += node.text;
        if self.text > TEXT {
            return Err(format!("{name}: there are more than {TEXT} bytes of text"));
        }
        let mut given = entries.children;
        if kind == Kind::List {
            if node.spec.list.bound().is_some() {
                if !given.is_empty() {
                    return Err(format!("{name}: it has values or children, not both"));
                }
                given = node.list.iter().flat_map(|list| list.elements()).collect();
            } else if let Some(i) = given.iter().position(Value::is_function) {
                return Err(format!(
                    "{name}[{}]: only a grid has functions in it",
                    i + 1
                ));
            }
        }
        let old = node.children.iter().filter_map(Child::slot);
        let mut slots: Vec<Slot> = old.cloned().collect();
        let mut children = Vec::with_capacity(given.len());
        for (i, child) in given.into_iter().enumerate() {
            children.push(match child {
                Value::Function(function) => {
                    self.seen += 1;
                    if self.seen > ELEMENTS {
                        return Err(format!("{name}: there are more than {ELEMENTS} elements"));
                    }
                    let is_it = |s: &Slot| s.function.to_pointer() == function.to_pointer();
                    let known = slots.iter().position(is_it);
                    let slot = known.map(|at| slots.remove(at)).unwrap_or(Slot {
                        function,
                        size: None,
                        root: None,
                    });
                    if let Some((root, _)) = &slot.root {
                        let (_, below) = self
                            .visit(root, Some(id), depth + 1)
                            .map_err(|e| format!("{name}[{}] {e}", i + 1))?;
                        change = change.max(below);
                    }
                    Child::Function(slot)
                }
                child => {
                    let (child, below) = self
                        .visit(&child, Some(id), depth + 1)
                        .map_err(|e| format!("{name}[{}] {e}", i + 1))?;
                    change = change.max(below);
                    Child::Element(child)
                }
            });
        }
        let node = self.nodes.get_mut(&id).expect("just visited");
        if node.children != children {
            node.children = children;
            change = Change::Size;
        }
        if change == Change::Size {
            node.measured = None;
        }
        Ok((id, change))
    }

    /// The size of the element `value` as it is at this moment, and what a comparison that this
    /// took found changed. It may be on no surface.
    pub fn measure_now(
        &mut self,
        value: &Value,
        context: &Context,
    ) -> Result<(Measured, Change), String> {
        let id = value.as_table().map(id_of);
        if let Some(id) = id.filter(|id| self.nodes.contains_key(id)) {
            let parent = self.nodes[&id].parent;
            self.start_walk();
            let result = self.visit(value, None, 0);
            // What was above it may have been moved below it since the last frame.
            let is_below = self.up(parent).any(|(_, node)| node.walk == self.walk);
            if let Some(node) = self.nodes.get_mut(&id).filter(|_| !is_below) {
                node.parent = parent;
            }
            let (_, change) = result?;
            if change == Change::Size {
                self.forget_above(parent);
            }
            return Ok((self.measure(id, context)?, change));
        }
        let mut alone = Tree::new(self.kinds.clone(), self.scales.clone());
        alone.start_walk();
        let (id, _) = alone.compare(value)?;
        let measured = alone.measure(id, context)?;
        self.measures += alone.measures;
        Ok((measured, Change::None))
    }

    /// Drops the sizes of all elements.
    pub fn forget_sizes(&mut self) {
        for node in self.nodes.values_mut() {
            node.measured = None;
        }
    }

    /// Drops the sizes of the elements above, which depend on the one that changed.
    fn forget_above(&mut self, mut parent: Option<Id>) {
        for _ in 0..DEPTH {
            let Some(node) = parent.and_then(|id| self.nodes.get_mut(&id)) else {
                return;
            };
            node.measured = None;
            parent = node.parent;
        }
    }

    pub fn measure(&mut self, id: Id, context: &Context) -> Result<Measured, String> {
        if let Some(measured) = self.nodes[&id].measured {
            return Ok(measured);
        }
        let measured = layout::measure(self, id, context)?;
        self.measures += 1;
        self.nodes.get_mut(&id).expect("measured").measured = Some(measured);
        Ok(measured)
    }

    /// Lays the tree under `root` out in the cell `rect`.
    pub fn lay(&mut self, root: Id, rect: Rect, context: &Context) -> Result<Laid, String> {
        let laid = layout::lay(self, root, rect, context)?;
        self.work += laid.work;
        // What a later value is compared with.
        for id in self.under(root) {
            if self.nodes[&id].spec.metrics().next().is_some() {
                self.measure(id, context)?;
                self.nodes.get_mut(&id).expect("under the root").laid = None;
            }
        }
        for p in &laid.placed {
            if let (What::Element(id), Some(window)) = (p.what, &p.window)
                && let Some(list) = self.nodes.get_mut(&id).and_then(|n| n.list.as_mut())
            {
                list.window = Some(window.clone());
            }
            if let What::Element(id) = p.what
                && let Some(node) = self.nodes.get_mut(&id)
                && node.spec.text.sources().any(|s| s.metric().is_some())
            {
                let width = p.rect.width;
                node.laid = Some((width, node.spec.text.rows(context, width)));
            }
        }
        Ok(laid)
    }

    /// Where the element is, from the root of its tree on: `grid[2] text`. Of a name it has the
    /// start: one is in the paths of all that is in it.
    pub fn path(&self, id: Id) -> String {
        let mut path = String::new();
        let mut below = None;
        for (id, node) in self.up(Some(id)) {
            let name = node.spec.name.as_deref().unwrap_or(node.kind.name());
            let end = name
                .char_indices()
                .nth(NAME)
                .map_or(name.len(), |(at, _)| at);
            let name = &name[..end];
            path = match below {
                None => name.into(),
                Some(_) => {
                    let is_it = |child: &Child| child.root() == below;
                    let at = node.children.iter().position(is_it).unwrap_or(0) + 1;
                    format!("{name}[{at}] {path}")
                }
            };
            below = Some(id);
        }
        path
    }

    /// The element `from` and those it is in, up to the root.
    pub fn up(&self, from: Option<Id>) -> impl Iterator<Item = (Id, &Node)> {
        let node = |id: Id| Some((id, self.nodes.get(&id)?));
        let all = std::iter::successors(from.and_then(node), move |(_, below)| {
            below.parent.and_then(node)
        });
        all.take(DEPTH)
    }

    /// The same of a cell of a grid: `grid[2]`.
    pub fn cell_path(&self, grid: Id, number: usize) -> String {
        format!("{}[{}]", self.path(grid), number + 1)
    }

    /// What `what` is.
    pub fn name_of(&self, what: What) -> String {
        match what {
            What::Element(id) => self.path(id),
            What::Function { grid, number } => self.cell_path(grid, number),
        }
    }

    /// What `placed` is, where, and how large.
    pub fn place(&self, placed: &Placed) -> String {
        let Rect {
            x,
            y,
            width,
            height,
        } = placed.rect;
        format!("{} {x},{y} {width}x{height}", self.name_of(placed.what))
    }

    pub fn slot(&self, grid: Id, number: usize) -> Option<&Slot> {
        self.nodes.get(&grid)?.children.get(number)?.slot()
    }

    /// The properties of what is shown in a cell: a child, or what the function there returned.
    pub fn shown_in(&self, what: What) -> Option<&Spec> {
        let id = match what {
            What::Element(id) => id,
            What::Function { grid, number } => self.slot(grid, number)?.root()?,
        };
        self.nodes.get(&id).map(|node| &node.spec)
    }

    fn set_slot(&mut self, grid: Id, number: usize, slot: Slot) {
        let node = self.nodes.get_mut(&grid);
        if let Some(child) = node.and_then(|n| n.children.get_mut(number)) {
            *child = Child::Function(slot);
        }
    }

    /// Lets go of what the function last returned: it may change that, for it is no longer shown.
    pub fn empty_slot(&mut self, grid: Id, number: usize) {
        let Some(mut slot) = self.slot(grid, number).cloned() else {
            return;
        };
        for id in slot.root().map(|root| self.under(root)).unwrap_or_default() {
            self.nodes.remove(&id);
        }
        (slot.root, slot.size) = (None, None);
        self.set_slot(grid, number, slot);
    }

    /// Looks at the lists of the tree under `root`, whose windows are at most `height` rows high.
    pub fn follow_lists(&mut self, root: Id, context: &Context, height: usize) -> Lists {
        let mut found = Lists::default();
        for id in self.under(root) {
            let Some(node) = self.nodes.get_mut(&id) else {
                continue;
            };
            let Some(state) = &mut node.list else {
                continue;
            };
            let list = &node.spec.list;
            let scrolled = self.scrolled.get(&id);
            let new = state.follow(list, node.children.len(), scrolled, context, height);
            if let Some((metric, function)) = list.bound() {
                if !new.missing.is_empty() {
                    found.missing.push(Missing {
                        list: id,
                        metric,
                        function: function.clone(),
                        items: new.missing,
                    });
                }
                let told = |key| format!("two items of {} have the key {key:?}", metric.key);
                if let Some(told) = new.doubled.map(told) {
                    found.doubled = Some(format!("{}: {told}", self.path(id)));
                }
            }
            if new.is_changed {
                found.is_changed = true;
                self.forget_above(Some(id));
            }
        }
        found
    }

    /// Keeps what the function of the list `id` returned for the item at `place`.
    pub fn set_item(&mut self, id: Id, place: Rc<Place>, value: Value, reads: Vec<Dependency>) {
        if let Some(list) = self.nodes.get_mut(&id).and_then(|n| n.list.as_mut()) {
            list.set(place, value, reads);
        }
    }

    /// Scrolls the list `id` by one step at the time `now`.
    pub fn scroll(&mut self, id: Id, is_below: bool, now: f64) {
        let Some(node) = self.nodes.get(&id) else {
            return;
        };
        let state = node.list.as_ref();
        if let Some(to) = state.and_then(|s| s.scroll(&node.spec.list, is_below, now)) {
            self.scrolled.insert(id, to);
        }
    }

    /// When the lists that were scrolled return to their focus.
    pub fn returns(&self) -> impl Iterator<Item = f64> {
        self.scrolled.iter().filter_map(|(id, scrolled)| {
            let after = self.nodes.get(id)?.spec.list.returns()?;
            Some(scrolled.since + after)
        })
    }

    /// Returns the lists to their focus whose time has come by `now`, and says whether there was
    /// one.
    pub fn return_lists(&mut self, now: f64) -> bool {
        let count = self.scrolled.len();
        self.scrolled.retain(|id, scrolled| {
            let after = self.nodes.get(id).and_then(|n| n.spec.list.returns());
            after.is_none_or(|after| scrolled.since + after > now)
        });
        self.scrolled.len() < count
    }

    /// Lets go of what the functions in the tree under `root` returned, those in cells and those
    /// of lists.
    pub fn empty_slots(&mut self, root: Id) {
        for grid in self.under(root) {
            if let Some(node) = self.nodes.get_mut(&grid) {
                node.list = node.list.take().map(|_| Box::default());
            }
            let count = self.nodes.get(&grid).map_or(0, |n| n.children.len());
            for number in 0..count {
                self.empty_slot(grid, number);
            }
        }
    }

    /// Takes in what the function returned for a cell of the size `size`. It is part of the walk
    /// that runs.
    pub fn fill_slot(
        &mut self,
        grid: Id,
        number: usize,
        value: Value,
        size: (usize, usize),
    ) -> Result<Option<Id>, String> {
        let Some(mut slot) = self.slot(grid, number).cloned() else {
            return Ok(None);
        };
        slot.size = Some(size);
        if !value.is_nil() {
            let depth = self.up(Some(grid)).count();
            let (root, _) = self
                .visit(&value, Some(grid), depth)
                .map_err(|e| format!("{} {e}", self.cell_path(grid, number)))?;
            slot.root = Some((value, root));
        }
        let root = slot.root();
        self.set_slot(grid, number, slot);
        self.forget_above(Some(grid));
        Ok(root)
    }

    /// Takes in new values: what they change in the tree under `root`.
    pub fn follow_values(&mut self, root: Id, context: &Context) -> Change {
        let mut change = Change::None;
        for id in self.under(root) {
            let node = &self.nodes[&id];
            if node.spec.metrics().next().is_none() {
                continue;
            }
            let (old, parent) = (node.measured, node.parent);
            // Another text of the same length may wrap into more rows, or fewer.
            let rows = |(width, rows)| node.spec.text.rows(context, width) != rows;
            let is_wrapped = node.laid.is_some_and(rows);
            let new = layout::measure(self, id, context).unwrap_or_default();
            change = change.max(Change::Look);
            if old != Some(new) || is_wrapped {
                change = Change::Size;
                self.nodes.get_mut(&id).expect("under the root").measured = Some(new);
                self.forget_above(parent);
            }
        }
        change
    }

    /// The elements of the tree under `root`, a parent before its children.
    pub fn under(&self, root: Id) -> Vec<Id> {
        let mut ids = vec![root];
        let mut next = 0;
        while let Some(node) = ids.get(next).and_then(|id| self.nodes.get(id)) {
            next += 1;
            ids.extend(node.children.iter().filter_map(Child::root));
        }
        ids
    }

    /// The metrics that the tree under `root` shows.
    pub fn metrics(&self, root: Id) -> HashSet<&'static str> {
        let ids = self.under(root).into_iter();
        let nodes = ids.filter_map(|id| self.nodes.get(&id));
        nodes
            .flat_map(|n| n.spec.metrics())
            .map(|m: &Metric| m.key)
            .collect()
    }

    /// The histories that the tree under `root` shows.
    pub fn histories(&self, root: Id) -> Vec<History> {
        let ids = self.under(root).into_iter();
        let nodes = ids.filter_map(|id| self.nodes.get(&id));
        nodes.flat_map(|n| n.spec.histories()).collect()
    }

    /// The tree under `root` as indented lines.
    pub fn outline(&self, root: Id, context: &Context) -> String {
        let mut out = String::new();
        self.outline_into(&mut out, root, 0, context);
        out
    }

    fn outline_into(&self, out: &mut String, id: Id, depth: usize, context: &Context) {
        let Some(node) = self.nodes.get(&id) else {
            return;
        };
        out.push_str(&"  ".repeat(depth));
        out.push_str(node.kind.name());
        if node.kind == Kind::Text {
            out.push_str(&format!(" {:?}", node.spec.text.plain(context)));
        }
        out.push('\n');
        for child in &node.children {
            match child {
                Child::Element(id) => self.outline_into(out, *id, depth + 1, context),
                Child::Function(slot) => {
                    out.push_str(&"  ".repeat(depth + 1));
                    out.push_str("function\n");
                    if let Some(id) = slot.root() {
                        self.outline_into(out, id, depth + 2, context);
                    }
                }
            }
        }
    }
}

/// Reads the entries of `table`, comparing its properties with the `old` ones.
fn read(
    kind: Kind,
    table: &Table,
    old: Option<&[(&'static str, Value, Prop)]>,
    tables: &mut Tables,
) -> Result<Entries, String> {
    let mut children: Vec<(f64, Value)> = Vec::new();
    let mut found = Vec::new();
    let before = old.unwrap_or_default();
    let mut failed = None;
    let mut stop = |why: String| {
        failed = Some(why);
        Err(mlua::Error::runtime(""))
    };
    let _ = table.for_each::<Value, Value>(|key, value| {
        match &key {
            Value::String(name) => {
                let before = before.get(found.len());
                let before = before.filter(|(_, k, _)| k.to_pointer() == key.to_pointer());
                let name = match before {
                    Some((name, _, _)) => *name,
                    None => {
                        let name = name.to_string_lossy();
                        let Some((name, _)) = kind.property(&name) else {
                            return stop(format!("there is no property {name:?}"));
                        };
                        name
                    }
                };
                found.push((name, key, value));
            }
            Value::Integer(_) | Value::Number(_) => {
                let at = number(&key).unwrap_or_default();
                if !kind.has_children() {
                    return stop("it takes no children".into());
                }
                if at < 1.0 || at.fract() != 0.0 {
                    return stop(format!("{at} is not the position of a child"));
                }
                children.push((at, value));
            }
            _ => return stop(format!("a {} is not a property", type_name(&key))),
        }
        Ok(())
    });
    if let Some(why) = failed {
        return Err(why);
    }
    // Luau goes through a list in order, but not through one that was filled in another.
    if !children.is_sorted_by(|a, b| a.0 < b.0) {
        children.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let read = found.into_iter().map(|(name, key, value)| {
        let prop = Prop::read(value, tables).map_err(|e| format!("{name}: {e}"))?;
        Ok((name, key, prop))
    });
    let props = read.collect::<Result<Vec<_>, String>>()?;
    let is_same = old.is_some_and(|old| {
        let mut both = old.iter().zip(&props);
        old.len() == props.len() && both.all(|(a, b)| a.0 == b.0 && a.2.equals(&b.2))
    });
    Ok(Entries {
        props: (!is_same).then_some(props),
        children: children.into_iter().map(|(_, v)| v).collect(),
    })
}

/// What the difference between two readings of an element's properties touches.
fn changed(
    kind: Kind,
    old: &[(&'static str, Value, Prop)],
    new: &[(&'static str, Value, Prop)],
) -> Change {
    let differs = |a: &[(&'static str, Value, Prop)], b: &[(&'static str, Value, Prop)]| {
        let gone = a.iter().filter(|(name, _, prop)| {
            let other = b.iter().find(|(n, _, _)| n == name);
            !other.is_some_and(|(_, _, p)| prop.equals(p))
        });
        gone.filter_map(|(name, _, _)| kind.property(name))
            .map(|(_, change)| change)
            .max()
            .unwrap_or_default()
    };
    differs(old, new).max(differs(new, old))
}
