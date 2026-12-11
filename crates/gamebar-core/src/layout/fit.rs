//! The fit: a resolved tree, the bar's width and its row budget become a placed tree, every node
//! at the size it is drawn.
//!
//! 1. Measure, bottom-up. Every node reports { min, nat, max, rows, min_rows } (and `step` for a
//!    leaf that changes size in steps): a leaf from its kind, a container from its children and
//!    its decoration. A node with nothing to show is applied first by its `empty` setting:
//!    "collapse" measures nothing, "blank" keeps a leaf at its minimum size and a container's
//!    decoration (a box's frame and title) around children that collapse as they would.
//! 2. Degrade where something does not fit. Every node has a room in each dimension it has to
//!    itself: a side of a mirrored anchor its half of the width, a child of a horizontal list the
//!    list's rows, a child of a vertical list its width. A node whose minimum exceeds its room
//!    overflows. The deepest node with overflow under it is relieved first, looking only inside its
//!    own subtree:
//!      1. shrink: implicit, every node may be drawn anywhere between its minimum and natural size;
//!      2. simplify decoration: a box's padding, then its border, then its title row;
//!      3. drop optional nodes (those with a priority), the lowest priority first, and among equal
//!         priorities the one nearest its list's cut end;
//!      4. switch inner switches to their next case.
//!
//!    An action is kept only when it lessens the overflow it was taken for. A mirrored anchor first
//!    lets each side give what it can inside its own half; only then does its centre shrink, and
//!    then degrade, to make room for the sides. When nothing inside a node helps, its parent is
//!    tried, and a switch moves to its next case whose condition holds (5). When no case is left,
//!    the last one is drawn cut (6).
//! 3. Place, top-down: each container shares the size it was given among its children.
//!
//! The fit keeps its state on the resolved nodes, which live for one render: `dropped`, `deco` (a
//! box's decoration level), `case_idx` (a switch's case) and `centre_gives` (an anchor's centre).
//! It reports what it finds wrong in the skin in the resolver's form: a switch condition that reads
//! a name nothing defines.
//!
//! No node may be placed larger than MAX_PLACED_COLUMNS wide, MAX_PLACED_ROWS tall or
//! MAX_PLACED_CELLS in all, and the nodes of one fit may not cover more than MAX_TOTAL_CELLS
//! together. A mirrored anchor's side column, a grid's cells and a child placed wider than its
//! parent can double a size at every level, so a tree within the depth limit could be placed 2^47
//! columns wide and its lines would never finish drawing; and the draw holds every node's area at
//! once along a path (a layer keeps a cell for each of its positions while its children draw), so
//! nodes that each pass could still take gigabytes together. 3.x drew the same sizes and failed the
//! render with "Invalid string length" when a line outgrew V8's longest string; an oversized fit
//! places nothing and the draw fails the render with that message.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::nodes::containers::{
    self, anchor, boxes::Decoration, grid::GridPlace, list::visible, switch::active_case,
};
use crate::nodes::{
    FitEnv, Holds, KindId, Room, Size, SizeCtx, jmax, jmin, jmin_all, opt, visuals,
};
use crate::skin::expr::{Expr, evaluate, truthy};
use crate::skin::resolve::{Mode, RNode, Report, Tree};

/// Relief steps per render: a safety net, never reached by a sane skin.
const LIMIT: usize = 400;
const MAX_PLACED_COLUMNS: f64 = 65536.0;
const MAX_PLACED_ROWS: f64 = 1024.0;
const MAX_PLACED_CELLS: f64 = 1048576.0;
const MAX_TOTAL_CELLS: f64 = 4194304.0;
pub const OVERSIZED: &str = "Invalid string length";

fn oversized(w: f64, h: f64, total: f64) -> bool {
    w > MAX_PLACED_COLUMNS
        || h > MAX_PLACED_ROWS
        || w * h > MAX_PLACED_CELLS
        || total > MAX_TOTAL_CELLS
}

/// What a container's draw needs besides its children's sizes. A box's decoration is the large
/// variant; one is kept per placed container for one render, so it stays inline.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Extra {
    None,
    Anchor { widths: Vec<f64>, heights: Vec<f64> },
    Box(Decoration),
    Grid(GridPlace),
}

/// A placed node: the resolved node (by index), its size and its placed children.
#[derive(Clone, Debug)]
pub struct Placed {
    pub r: usize,
    pub w: f64,
    pub h: f64,
    pub kids: Vec<Placed>,
    pub extra: Extra,
}

/// The fit's result.
#[derive(Clone, Debug)]
pub struct Fit {
    /// The resolved tree, with the fit's state on it.
    pub tree: Tree,
    /// The placed root, or None when nothing of the skin has a size.
    pub placed: Option<Placed>,
    /// The root's width; `rows` its height.
    pub width: f64,
    pub rows: f64,
    /// True when even the last alternative does not fit, so the bar is drawn cut.
    pub clipped: bool,
    /// True when the root takes the whole width by itself (an anchor); otherwise the draw centres
    /// it.
    pub fills: bool,
    /// True when a node would be placed past the placed-size caps; the draw then fails.
    pub oversized: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dim {
    W,
    H,
}

enum Action {
    Deco { b: usize, level: f64 },
    Drop(Vec<usize>),
    Case { s: usize, next: usize },
    CentreGives(usize),
}

struct Steps {
    deco: Vec<Action>,
    drops: Vec<Action>,
    inner: Vec<Action>,
}

struct State<'a, 'e> {
    t: Tree,
    env: &'a mut FitEnv<'e>,
    root_room: Room,
    reported: HashSet<String>,
    report: &'a mut dyn FnMut(Report),
    oversized: bool,
    placed_cells: f64,
}

struct Normal<'s, 'a, 'e>(&'s mut State<'a, 'e>);
struct Floor<'s, 'a, 'e>(&'s mut State<'a, 'e>);

impl SizeCtx for Normal<'_, '_, '_> {
    fn size(&mut self, k: usize) -> Option<Size> {
        self.0.size(k)
    }
    fn node(&self, k: usize) -> &RNode {
        &self.0.t.nodes[k]
    }
}

impl SizeCtx for Floor<'_, '_, '_> {
    fn size(&mut self, k: usize) -> Option<Size> {
        self.0.floor(k, false)
    }
    fn node(&self, k: usize) -> &RNode {
        &self.0.t.nodes[k]
    }
}

fn one_of(r: &RNode) -> bool {
    r.kind.holds == Holds::Cases
}

fn has_priority(r: &RNode) -> bool {
    !r.p.at("priority").is_nullish()
}

impl State<'_, '_> {
    fn n(&self, r: usize) -> &RNode {
        &self.t.nodes[r]
    }

    fn n_mut(&mut self, r: usize) -> &mut RNode {
        &mut self.t.nodes[r]
    }

    /// Every child of a node, active or not.
    fn all_kids(&self, r: usize) -> Vec<usize> {
        let n = self.n(r);
        n.kids
            .iter()
            .copied()
            .chain(n.places.iter().map(|(_, k)| *k))
            .chain(n.cases.iter().map(|c| c.r))
            .collect()
    }

    /// The children that take part in this render's layout: a switch's active case only.
    fn active_kids(&self, r: usize) -> Vec<usize> {
        let n = self.n(r);
        if one_of(n) {
            active_case(n).into_iter().collect()
        } else {
            n.kids
                .iter()
                .copied()
                .chain(n.places.iter().map(|(_, k)| *k))
                .collect()
        }
    }

    /// A node with nothing to show collapses, unless it keeps its place (blank): a leaf at its
    /// minimum size, a container with its decoration around children that collapse as they would.
    fn set_modes(&mut self, r: usize) {
        let n = self.n(r);
        let fill = n.p.at("empty").as_str().unwrap_or("");
        let keeps = n.empty && (fill == "blank" || fill == "zero" || fill == "full");
        let mode = if !n.empty {
            Mode::Normal
        } else if keeps {
            Mode::Blank
        } else {
            Mode::Gone
        };
        self.n_mut(r).mode = mode;
        for k in self.all_kids(r) {
            self.set_modes(k);
        }
    }

    /// Sizes are cached per node until the node or something under it changes.
    fn invalidate(&mut self, r: usize) {
        let mut x = Some(r);
        while let Some(i) = x {
            self.t.nodes[i].m = None;
            x = self.t.nodes[i].parent;
        }
    }

    fn leaf_size(&mut self, r: usize) -> Size {
        let State { t, env, .. } = self;
        visuals::size(&t.nodes[r], env)
    }

    /// Applies the shared size settings and the blank mode to a measured size.
    fn settle(&self, r: usize, s: Size) -> Size {
        let n = self.n(r);
        let p = &n.p;
        let Size {
            mut min,
            mut nat,
            mut max,
            rows: mut rw,
            mut min_rows,
            step,
        } = s;
        if let Some(width) = opt(p, "width") {
            nat = width;
            if p.at("min_width").is_nullish() {
                min = jmin(min, nat);
            }
        }
        // On a leaf min_width is its minimum; on a container, whose minimum comes from its
        // children, it is a floor (a box never narrower than its title, say).
        if let Some(mw) = opt(p, "min_width") {
            min = if n.kind.container { jmax(min, mw) } else { mw };
        }
        if let Some(mx) = opt(p, "max_width") {
            max = mx;
        }
        if let Some(rows) = opt(p, "rows") {
            rw = rows;
            if p.at("min_rows").is_nullish() {
                min_rows = jmin(min_rows, rw);
            }
        }
        if let Some(mr) = opt(p, "min_rows") {
            min_rows = mr;
        }
        if nat < min {
            nat = min;
        }
        if max < nat {
            max = nat;
        }
        if rw < min_rows {
            rw = min_rows;
        }
        if n.mode == Mode::Blank {
            nat = min;
            rw = min_rows;
        }
        Size {
            min,
            nat,
            max,
            rows: rw,
            min_rows,
            step: if step == 0.0 || step.is_nan() {
                1.0
            } else {
                step
            },
        }
    }

    fn size(&mut self, r: usize) -> Option<Size> {
        let n = self.n(r);
        if n.dropped || n.mode == Mode::Gone {
            return None;
        }
        if let Some(m) = n.m {
            return m;
        }
        let s = if n.kind.container {
            let id = n.kind.id;
            let measured = containers::measure(id, r, &mut Normal(self));
            let mut any = false;
            for k in self.active_kids(r) {
                if self.size(k).is_some() {
                    any = true;
                    break;
                }
            }
            if !any && self.n(r).mode != Mode::Blank {
                None
            } else {
                Some(self.settle(r, measured))
            }
        } else {
            let l = self.leaf_size(r);
            Some(self.settle(r, l))
        };
        self.n_mut(r).m = Some(s);
        s
    }

    /// The size with everything that can give given: optional nodes dropped, boxes at their
    /// plainest, anchors' centres shrunk, each switch at its smallest case. A case whose floor does
    /// not fit cannot fit, so it is skipped without being degraded.
    fn floor(&mut self, r: usize, top: bool) -> Option<Size> {
        let n = self.n(r);
        if n.mode == Mode::Gone {
            return None;
        }
        if !top && has_priority(n) {
            return None;
        }
        let cached = if top { n.ft } else { n.f };
        if let Some(c) = cached {
            return c;
        }
        let s = if !n.kind.container {
            let l = self.leaf_size(r);
            Some(self.settle(r, l))
        } else if one_of(n) {
            let room = self.when_room(r);
            let cases: Vec<(Option<Rc<Expr>>, usize)> =
                n.cases.iter().map(|c| (c.when.clone(), c.r)).collect();
            // Every condition is read first, then the floors of the cases that hold.
            let held: Vec<usize> = cases
                .into_iter()
                .filter(|(when, c)| self.holds(when.as_deref(), *c, room))
                .map(|(_, c)| c)
                .collect();
            let mut fs = Vec::new();
            for c in held {
                if let Some(f) = self.floor(c, false) {
                    fs.push(f);
                }
            }
            if fs.is_empty() {
                None
            } else {
                Some(self.settle(
                    r,
                    Size {
                        min: jmin_all(fs.iter().map(|x| x.min)),
                        nat: jmin_all(fs.iter().map(|x| x.nat)),
                        max: f64::INFINITY,
                        rows: jmin_all(fs.iter().map(|x| x.rows)),
                        min_rows: jmin_all(fs.iter().map(|x| x.min_rows)),
                        step: 0.0,
                    },
                ))
            }
        } else {
            let id = n.kind.id;
            let m = match containers::floor(id, r, &mut Floor(self)) {
                Some(m) => m,
                None => containers::measure(id, r, &mut Floor(self)),
            };
            let mut any = false;
            for k in self.active_kids(r) {
                if self.floor(k, false).is_some() {
                    any = true;
                    break;
                }
            }
            if !any {
                any = !self.n(r).cases.is_empty();
            }
            if !any && self.n(r).mode != Mode::Blank {
                None
            } else {
                Some(self.settle(r, m))
            }
        };
        let node = self.n_mut(r);
        if top {
            node.ft = Some(s);
        } else {
            node.f = Some(s);
        }
        s
    }

    fn floor_fits(&mut self, r: usize, room: Room) -> bool {
        match self.floor(r, true) {
            None => false,
            Some(f) => room.w.is_none_or(|w| f.min <= w) && room.h.is_none_or(|h| f.min_rows <= h),
        }
    }

    /// The room a switch's conditions read: its own, recorded by `place_conditions`, else the
    /// root's.
    fn when_room(&self, s: usize) -> Room {
        self.n(s).when_room.unwrap_or(self.root_room)
    }

    /// A case's condition, evaluated with the room the switch was given. A name it reads that
    /// nothing defines (a typo) makes it false, and is reported once, as a parameter's would be.
    fn holds(&mut self, when: Option<&Expr>, c: usize, room: Room) -> bool {
        let Some(when) = when else { return true };
        let sw = self.n(c).parent.expect("a case has its switch");
        let scope = self.n(sw).scope.with_room(room.w, room.h);
        let (value, unknown) = evaluate(when, &scope);
        for name in unknown {
            let (id, path) = (self.n(sw).id.clone(), self.n(sw).path.clone());
            let key = format!("{path}|{name}");
            if !self.reported.insert(key) {
                continue;
            }
            let rep = Report {
                cause: "unknown-name".into(),
                element: id,
                path,
                subject: format!("when:{name}"),
                message: format!(
                    "a case's condition reads \"${name}\", which nothing defines; the case is passed over"
                ),
            };
            (self.report)(rep);
        }
        truthy(&value)
    }

    fn cases_of(&self, s: usize) -> Vec<(Option<Rc<Expr>>, usize)> {
        self.n(s)
            .cases
            .iter()
            .map(|c| (c.when.clone(), c.r))
            .collect()
    }

    /// The case a switch starts with: the first whose condition holds (read with `when`'s room)
    /// and whose floor fits `room`.
    fn first_case(&mut self, s: usize, when: Room, room: Room) -> usize {
        let cases = self.cases_of(s);
        let ok: Vec<bool> = cases
            .iter()
            .map(|(w, c)| self.holds(w.as_deref(), *c, when))
            .collect();
        for (i, (_, c)) in cases.iter().enumerate() {
            if ok[i] && self.floor_fits(*c, room) {
                return i;
            }
        }
        match ok.iter().rposition(|x| *x) {
            Some(last) => last,
            None => cases.len() - 1,
        }
    }

    fn choose_cases(&mut self, r: usize, room: Room) {
        if one_of(self.n(r)) && !self.n(r).cases.is_empty() {
            let idx = self.first_case(r, room, room);
            self.n_mut(r).case_idx = idx;
        }
        for k in self.all_kids(r) {
            self.choose_cases(k, room);
        }
    }

    fn has_when(&self, r: usize) -> bool {
        let n = self.n(r);
        one_of(n) && n.cases.iter().any(|c| c.when.is_some())
    }

    fn any_when(&self, r: usize) -> bool {
        self.has_when(r) || self.all_kids(r).into_iter().any(|k| self.any_when(k))
    }

    fn rooms(&mut self, r: usize, room: Room) -> Vec<(usize, Room)> {
        let id = self.n(r).kind.id;
        containers::rooms(id, r, room, &mut Normal(self))
    }

    /// A switch with conditions reads them in the room it was given: walking down from the root,
    /// each child's room is the one its container gives it, and a side its container does not
    /// bound keeps the container's. Those switches choose their case again with their conditions
    /// read there; the floors they are measured by are unchanged, so a switch without conditions
    /// starts where it did. A switch nested in one that changes case is placed by the case it now
    /// draws.
    fn place_conditions(&mut self, r: usize, room: Room) {
        if self.has_when(r) {
            self.n_mut(r).when_room = Some(room);
            let idx = self.first_case(r, room, self.root_room);
            if idx != self.n(r).case_idx {
                self.n_mut(r).case_idx = idx;
                self.invalidate(r);
            }
        }
        if !self.n(r).kind.container {
            return;
        }
        if one_of(self.n(r)) {
            for c in self.n(r).cases.iter().map(|c| c.r).collect::<Vec<_>>() {
                self.place_conditions(c, room);
            }
            return;
        }
        for (k, kr) in self.rooms(r, room) {
            self.place_conditions(
                k,
                Room {
                    w: kr.w.or(room.w),
                    h: kr.h.or(room.h),
                },
            );
        }
    }

    fn unfloor(&mut self, r: usize) {
        self.n_mut(r).f = None;
        self.n_mut(r).ft = None;
        for k in self.all_kids(r) {
            self.unfloor(k);
        }
    }

    /// The overflow under a node in its room, in one dimension: its own, plus its children's in
    /// the rooms they have to themselves.
    fn excess(&mut self, r: usize, room: Room, dim: Dim) -> f64 {
        let Some(s) = self.size(r) else { return 0.0 };
        let lim = if dim == Dim::W { room.w } else { room.h };
        let mut e = match lim {
            None => 0.0,
            Some(l) => jmax(0.0, (if dim == Dim::W { s.min } else { s.min_rows }) - l),
        };
        if self.n(r).kind.container {
            for (k, kr) in self.rooms(r, room) {
                e += self.excess(k, kr, dim);
            }
        }
        e
    }

    /// The nodes with overflow under them, each with its room, deepest first.
    fn troubled(
        &mut self,
        r: usize,
        room: Room,
        depth: usize,
        out: &mut Vec<(usize, Room, usize)>,
    ) -> usize {
        let Some(s) = self.size(r) else { return 0 };
        let mut own = 0;
        if room.w.is_some_and(|w| s.min > w) {
            own += 1;
        }
        if room.h.is_some_and(|h| s.min_rows > h) {
            own += 1;
        }
        let mut under = 0;
        if self.n(r).kind.container {
            for (k, kr) in self.rooms(r, room) {
                under += self.troubled(k, kr, depth + 1, out);
            }
        }
        if own + under > 0 {
            out.push((r, room, depth));
        }
        own + under
    }

    /// How far a node is from its list's cut end: 0 for the child that goes first.
    fn cut_distance(&mut self, k: usize) -> f64 {
        let Some(parent) = self.n(k).parent else {
            return 0.0;
        };
        let pn = self.n(parent);
        let Some(cut) = pn.kind.cut_end(&pn.p) else {
            return 0.0;
        };
        let vis = visible(parent, &mut Normal(self));
        let Some(i) = vis.iter().position(|&x| x == k) else {
            return 0.0;
        };
        if cut == "end" {
            (vis.len() - 1 - i) as f64
        } else {
            i as f64
        }
    }

    fn next_case(&mut self, s: usize, room: Room) -> Option<usize> {
        let cases = self.cases_of(s);
        let when = self.when_room(s);
        for (i, (w, c)) in cases.iter().enumerate().skip(self.n(s).case_idx + 1) {
            if self.holds(w.as_deref(), *c, when) && self.floor_fits(*c, room) {
                return Some(i);
            }
        }
        None
    }

    /// The actions inside `top`'s subtree, in order: decoration, drops, inner switches.
    fn candidates(&mut self, top: usize, with_top: bool) -> Steps {
        let mut boxes = Vec::new();
        let mut optional = Vec::new();
        let mut switches = Vec::new();
        self.walk(
            top,
            true,
            with_top,
            &mut boxes,
            &mut optional,
            &mut switches,
        );
        // Each box's plainer levels, the plainest last: a level gives up everything the levels
        // before it give up (no title implies no padding), so a step that alone wins nothing is
        // passed over.
        let mut deco: Vec<(f64, Action)> = Vec::new();
        for b in boxes {
            let n = self.n(b);
            let levels = n.kind.deco_levels(&n.p).unwrap_or_default();
            for level in levels.into_iter().filter(|l| *l > n.deco) {
                deco.push((level, Action::Deco { b, level }));
            }
        }
        deco.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut keyed: Vec<(f64, f64, f64, usize)> = Vec::new();
        for o in optional {
            let prio = self.n(o).p.at("priority").to_number();
            let cut = self.cut_distance(o);
            let depth = self.n(o).depth as f64;
            keyed.push((prio, cut, depth, o));
        }
        keyed.sort_by(|a, b| {
            let d = (a.0 - b.0)
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal);
            if d != std::cmp::Ordering::Equal {
                return d;
            }
            let d = (a.1 - b.1)
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal);
            if d != std::cmp::Ordering::Equal {
                return d;
            }
            (b.2 - a.2)
                .partial_cmp(&0.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let optional: Vec<usize> = keyed.iter().map(|k| k.3).collect();
        // Priority by priority: each optional node alone, then nodes of that priority together, for
        // when only all of them win anything: siblings (the nine slots of a hotbar standing in the
        // way of a row, hearts and hunger side by side), then those under one column (the share in
        // each row of a box, every row as wide as the box).
        let mut prios: Vec<f64> = Vec::new();
        for &o in &optional {
            let p = self.n(o).p.at("priority").to_number();
            if !prios.iter().any(|x| *x == p || (x.is_nan() && p.is_nan())) {
                prios.push(p);
            }
        }
        let mut drops = Vec::new();
        for prio in prios {
            let level: Vec<usize> = optional
                .iter()
                .copied()
                .filter(|&o| self.n(o).p.at("priority").to_number() == prio)
                .collect();
            for &o in &level {
                drops.push(Action::Drop(vec![o]));
            }
            let mut seen = HashSet::new();
            for by_column in [false, true] {
                let mut order: Vec<String> = Vec::new();
                let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
                for &o in &level {
                    let key = if by_column {
                        self.column(o)
                    } else {
                        self.n(o)
                            .parent
                            .map(|p| self.n(p).path.clone())
                            .unwrap_or_default()
                    };
                    if !groups.contains_key(&key) {
                        order.push(key.clone());
                    }
                    groups.entry(key).or_default().push(o);
                }
                for key in order {
                    let g = &groups[&key];
                    let id = g
                        .iter()
                        .map(|&o| self.n(o).path.clone())
                        .collect::<Vec<_>>()
                        .join("|");
                    if g.len() > 1 && seen.insert(id) {
                        drops.push(Action::Drop(g.clone()));
                    }
                }
            }
        }
        let mut inner = Vec::new();
        for s in switches.into_iter().rev() {
            if let Some(next) = self.next_case(s, self.root_room) {
                inner.push(Action::Case { s, next });
            }
        }
        Steps {
            deco: deco.into_iter().map(|(_, a)| a).collect(),
            drops,
            inner,
        }
    }

    fn walk(
        &mut self,
        r: usize,
        is_top: bool,
        with_top: bool,
        boxes: &mut Vec<usize>,
        optional: &mut Vec<usize>,
        switches: &mut Vec<usize>,
    ) {
        if self.size(r).is_none() {
            return;
        }
        let n = self.n(r);
        // A box's own decoration is inside its subtree.
        if n.kind.id == KindId::Box {
            boxes.push(r);
        }
        if !is_top || with_top {
            if has_priority(n) && r != 0 {
                optional.push(r);
            }
            if one_of(n) {
                switches.push(r);
            }
        }
        for k in self.active_kids(r) {
            self.walk(k, false, with_top, boxes, optional, switches);
        }
    }

    /// The column a node stands in: its nearest ancestor whose children stand one above another.
    fn column(&self, o: usize) -> String {
        let mut a = self.n(o).parent;
        while let Some(i) = a {
            let n = self.n(i);
            if n.kind.column(&n.p) {
                return n.path.clone();
            }
            a = n.parent;
        }
        String::new()
    }

    fn apply(&mut self, a: &Action) {
        match a {
            Action::Deco { b, level } => {
                let prev = self.n(*b).deco;
                let n = self.n_mut(*b);
                n.deco_prev = prev;
                n.deco = *level;
                self.invalidate(*b);
            }
            Action::Drop(nodes) => {
                for &o in nodes {
                    self.n_mut(o).dropped = true;
                    self.invalidate(o);
                }
            }
            Action::Case { s, next } => {
                let prev = self.n(*s).case_idx;
                let n = self.n_mut(*s);
                n.case_prev = prev;
                n.case_idx = *next;
                self.invalidate(*s);
            }
            Action::CentreGives(r) => {
                self.n_mut(*r).centre_gives = true;
                self.invalidate(*r);
            }
        }
    }

    fn revert(&mut self, a: &Action) {
        match a {
            Action::Deco { b, .. } => {
                let prev = self.n(*b).deco_prev;
                self.n_mut(*b).deco = prev;
                self.invalidate(*b);
            }
            Action::Drop(nodes) => {
                for &o in nodes {
                    self.n_mut(o).dropped = false;
                    self.invalidate(o);
                }
            }
            Action::Case { s, .. } => {
                let prev = self.n(*s).case_prev;
                self.n_mut(*s).case_idx = prev;
                self.invalidate(*s);
            }
            Action::CentreGives(r) => {
                self.n_mut(*r).centre_gives = false;
                self.invalidate(*r);
            }
        }
    }

    /// Tries the actions in order; keeps the first that lessens the overflow of `r` in `dim`.
    fn try_actions(&mut self, actions: &[Action], r: usize, room: Room, dim: Dim) -> bool {
        let before = self.excess(r, room, dim);
        for a in actions {
            self.apply(a);
            if self.excess(r, room, dim) < before {
                return true;
            }
            self.revert(a);
        }
        false
    }

    /// The steps in order, one action at a time, the first that lessens the overflow kept:
    /// decoration, drops, inner switches.
    fn try_steps(&mut self, steps: &Steps, r: usize, room: Room, dim: Dim) -> bool {
        self.try_actions(&steps.deco, r, room, dim)
            || self.try_actions(&steps.drops, r, room, dim)
            || self.try_actions(&steps.inner, r, room, dim)
    }

    fn relieve(&mut self, r: usize, room: Room) -> bool {
        for dim in [Dim::H, Dim::W] {
            if self.excess(r, room, dim) == 0.0 {
                continue;
            }
            if self.n(r).kind.id == KindId::Anchor {
                let rooms = self.rooms(r, room);
                let centre = anchor::centre(r, &Normal(self));
                for (k, kr) in rooms {
                    if centre.contains(&k) || self.excess(k, kr, dim) == 0.0 {
                        continue;
                    }
                    let steps = self.candidates(k, true);
                    if self.try_steps(&steps, r, room, dim) {
                        return true;
                    }
                }
                let n = self.n(r);
                if dim == Dim::W
                    && n.kind.centre_may_give(&n.p)
                    && !n.centre_gives
                    && self.try_actions(&[Action::CentreGives(r)], r, room, dim)
                {
                    return true;
                }
                for k in centre {
                    let steps = self.candidates(k, true);
                    if self.try_steps(&steps, r, room, dim) {
                        return true;
                    }
                }
            } else {
                let steps = self.candidates(r, false);
                if self.try_steps(&steps, r, room, dim) {
                    return true;
                }
            }
        }
        if one_of(self.n(r))
            && let Some(next) = self.next_case(r, room)
        {
            self.n_mut(r).case_idx = next;
            self.invalidate(r);
            return true;
        }
        false
    }

    fn place(&mut self, r: usize, w: f64, h: f64) -> Placed {
        let mut out = Placed {
            r,
            w,
            h,
            kids: Vec::new(),
            extra: Extra::None,
        };
        self.placed_cells += w * h;
        if oversized(w, h, self.placed_cells) {
            self.oversized = true;
        }
        if self.oversized || !self.n(r).kind.container {
            return out;
        }
        let id = self.n(r).kind.id;
        let (kids, extra) = containers::place(id, r, w, h, &mut Normal(self));
        out.extra = extra;
        out.kids = kids
            .into_iter()
            .map(|(k, kw, kh)| self.place(k, kw, kh))
            .collect();
        out
    }

    fn fills(&self, r: usize) -> bool {
        let n = self.n(r);
        if one_of(n) {
            active_case(n).is_some_and(|a| self.fills(a))
        } else {
            n.kind.fills
        }
    }
}

/// Fits a resolved tree into `width` columns and `rows` rows (Infinity for no limit).
pub fn fit_tree(
    tree: Tree,
    width: f64,
    rows: f64,
    env: &mut FitEnv,
    report: &mut dyn FnMut(Report),
) -> Fit {
    let big_w = jmax(0.0, width);
    let big_r = jmax(0.0, rows);
    let mut st = State {
        t: tree,
        env,
        root_room: Room {
            w: Some(big_w),
            h: Some(big_r),
        },
        reported: HashSet::new(),
        report,
        oversized: false,
        placed_cells: 0.0,
    };
    let root = 0;
    st.set_modes(root);
    let root_room = st.root_room;
    st.choose_cases(root, root_room);
    if st.any_when(root) {
        st.place_conditions(root, root_room);
        // Floors read the conditions too: measure them again with the rooms just recorded.
        st.unfloor(root);
    }

    let mut clipped = false;
    let mut step = 0;
    loop {
        let mut list = Vec::new();
        st.troubled(root, root_room, 0, &mut list);
        if list.is_empty() {
            break;
        }
        list.sort_by_key(|t| std::cmp::Reverse(t.2));
        if step >= LIMIT {
            clipped = true;
            break;
        }
        let mut relieved = false;
        for (r, room, _) in list {
            if st.relieve(r, room) {
                relieved = true;
                break;
            }
        }
        if !relieved {
            clipped = true;
            break;
        }
        step += 1;
    }

    let Some(s) = st.size(root) else {
        return Fit {
            tree: st.t,
            placed: None,
            width: 0.0,
            rows: 0.0,
            clipped: false,
            fills: false,
            oversized: false,
        };
    };
    let does_fill = st.fills(root);
    let w = if does_fill {
        jmax(big_w, s.min)
    } else {
        jmax(s.min, jmin(s.nat, big_w))
    };
    let h = jmax(s.min_rows, jmin(s.rows, big_r));
    if w > big_w || h > big_r {
        clipped = true;
    }
    let placed = st.place(root, w, h);
    Fit {
        tree: st.t,
        placed: Some(placed),
        width: w,
        rows: h,
        clipped,
        fills: does_fill,
        oversized: st.oversized,
    }
}
