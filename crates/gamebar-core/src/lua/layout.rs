//! Where the elements of a tree go.
//!
//! Widths are settled first, then heights. Along each axis what is short of room shrinks to its
//! minimum, then optional elements are dropped, the lowest priority first and only those whose
//! absence makes the need smaller, and what still does not fit is cut. A function in a cell is only
//! given its place here: it is called once the size of its cell is known.

use std::rc::Rc;

use super::decor::Frame;
use super::element::{Align, Context, Kind, Measured, Spec};
use super::list::{Mark, Window};
use super::tree::{Child, Id, Node, Tree};
use crate::cells::{View, printable};
use crate::layout::{Axis, Cell, Claim, Flow, Item, MOST_TRACKS, Place, Track, Wish, flow};
use crate::text::{Ellipsis, cut, vlen};

/// How many elements one layout may ask for their needs before it stops looking for some to drop.
const WORK: usize = 200_000;

/// A rectangle of cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// What lies in a rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Element(Id),
    /// The function that is the child `number` of `grid`.
    Function {
        grid: Id,
        number: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub what: What,
    pub rect: Rect,
    /// The window of the list around it that cuts it.
    pub view: Option<View>,
    /// Where the tracks of a grid are.
    pub frame: Option<Rc<Frame>>,
    /// Where the items of a list are.
    pub window: Option<Rc<Window>>,
    /// The width it would have with enough room, and the height at the width it has.
    pub needs: (usize, usize),
}

/// What came of a layout.
#[derive(Default)]
pub struct Laid {
    /// Everything that has a place, in the order it is drawn.
    pub placed: Vec<Placed>,
    /// What there is no room for, without what is in it.
    pub lost: Vec<What>,
    /// How many needs of elements that took.
    pub work: usize,
}

struct Grid {
    tracks: [Vec<Track>; 2],
    cells: Vec<Cell>,
    /// The places of the tracks on the surface.
    places: [Vec<Place>; 2],
}

/// One element or function of the tree; they are numbered in the order they are drawn.
struct Part<'a> {
    /// None for a function.
    node: Option<&'a Node>,
    spec: &'a Spec,
    what: What,
    parent: Option<usize>,
    children: Vec<usize>,
    /// The first part after its last descendant.
    end: usize,
    grid: Option<Grid>,
    window: Option<Window>,
    /// The axis along which it may grow.
    grows_along: Option<usize>,
    is_dropped: bool,
    claims: [Option<Claim>; 2],
    place: [Place; 2],
}

struct Pass<'a> {
    context: &'a Context,
    parts: Vec<Part<'a>>,
    work: usize,
}

/// Lays the tree under `root` out in the cell `rect`.
pub fn lay(tree: &Tree, root: Id, rect: Rect, context: &Context) -> Result<Laid, String> {
    let blank = Spec::default();
    let mut pass = Pass::new(tree, root, context, &blank)?;
    let cell = [(rect.x, rect.width), (rect.y, rect.height)];
    loop {
        let mut has_dropped = false;
        for (axis, (at, size)) in cell.into_iter().enumerate() {
            has_dropped = false;
            // Without the dropped ones the others may have more room.
            while pass.place(0, axis, Place { at, size }) && !pass.parts[0].is_dropped {
                has_dropped = true;
            }
        }
        if !has_dropped {
            break;
        }
        // They leave their columns too, and in other widths the heights are others.
        for part in &mut pass.parts {
            part.claims[1] = None;
        }
    }
    Ok(pass.laid())
}

/// The room the tree under `root` needs.
pub fn measure(tree: &Tree, root: Id, context: &Context) -> Result<Measured, String> {
    let blank = Spec::default();
    let mut pass = Pass::new(tree, root, context, &blank)?;
    pass.work = WORK;
    let width = pass.claim(0, 0);
    pass.settle(
        0,
        0,
        Place {
            at: 0,
            size: width.nat,
        },
    );
    let height = pass.claim(0, 1);
    Ok(Measured {
        ch_width: width.nat,
        min_ch_width: width.min,
        max_ch_width: width.max,
        ch_height: height.nat,
        min_ch_height: height.min,
    })
}

impl<'a> Pass<'a> {
    fn new(
        tree: &'a Tree,
        root: Id,
        context: &'a Context,
        blank: &'a Spec,
    ) -> Result<Pass<'a>, String> {
        let mut pass = Pass {
            context,
            parts: Vec::new(),
            work: 0,
        };
        pass.add(tree, What::Element(root), None, None, blank)?;
        Ok(pass)
    }

    fn add(
        &mut self,
        tree: &'a Tree,
        what: What,
        parent: Option<usize>,
        grows_along: Option<usize>,
        blank: &'a Spec,
    ) -> Result<usize, String> {
        let node = match what {
            What::Element(id) => tree.node(id),
            _ => None,
        };
        let index = self.parts.len();
        self.parts.push(Part {
            node,
            spec: node.map_or(blank, |n| &n.spec),
            what,
            parent,
            children: Vec::new(),
            end: index + 1,
            grid: None,
            window: None,
            grows_along,
            is_dropped: false,
            claims: [None; 2],
            place: [Place::default(); 2],
        });
        let Some((node, What::Element(id))) = node.map(|n| (n, what)) else {
            return Ok(index);
        };
        if node.kind == Kind::List {
            let mut children = Vec::with_capacity(node.children.len());
            for child in &node.children {
                if let Child::Element(id) = child {
                    children.push(self.add(tree, What::Element(*id), Some(index), None, blank)?);
                }
            }
            self.parts[index].end = self.parts.len();
            self.parts[index].children = children;
        }
        if node.kind != Kind::Grid {
            return Ok(index);
        }
        let wishes: Vec<Wish> = node
            .children
            .iter()
            .map(|child| match child {
                Child::Element(id) => tree.node(*id).map(|n| n.spec.cell).unwrap_or_default(),
                Child::Function(_) => Wish::default(),
            })
            .collect();
        let (columns, rows) = (node.spec.columns.as_deref(), node.spec.rows.as_deref());
        let Some((flow, tracks, cells)) = flow(columns, rows, &wishes) else {
            return Err(format!(
                "{}: its children need more than {MOST_TRACKS} columns or rows",
                tree.path(id)
            ));
        };
        let along = usize::from(flow == Flow::Down);
        let mut children = Vec::with_capacity(cells.len());
        for (number, child) in node.children.iter().enumerate() {
            let what = match child {
                Child::Element(id) => What::Element(*id),
                Child::Function(_) => {
                    let is_auto = |axis: usize| {
                        let (start, span) = cells[number][axis];
                        tracks[axis][start..start + span].contains(&Track::Auto)
                    };
                    if is_auto(0) || is_auto(1) {
                        return Err(format!(
                            "{}: a function needs a cell whose column and row are not \"auto\"",
                            tree.cell_path(id, number)
                        ));
                    }
                    What::Function { grid: id, number }
                }
            };
            children.push(self.add(tree, what, Some(index), Some(along), blank)?);
        }
        let end = self.parts.len();
        let part = &mut self.parts[index];
        part.end = end;
        part.children = children;
        part.grid = Some(Grid {
            tracks,
            cells,
            places: Default::default(),
        });
        Ok(index)
    }

    /// The tracks of the grid `index` with what is in them.
    fn axis(&mut self, index: usize, axis: usize) -> Axis {
        let part = &mut self.parts[index];
        let children = std::mem::take(&mut part.children);
        let grid = part.grid.take().expect("only a grid has tracks");
        let gap = part.spec.gap(axis, self.context);
        let cells = children.iter().zip(&grid.cells);
        let items: Vec<Item> = cells
            .map(|(&child, cell)| Item {
                start: cell[axis].0,
                span: cell[axis].1,
                claim: (!self.parts[child].is_dropped).then(|| self.claim(child, axis)),
            })
            .collect();
        let solved = Axis::new(&grid.tracks[axis], gap, &items);
        let part = &mut self.parts[index];
        part.children = children;
        part.grid = Some(grid);
        solved
    }

    /// The room that the items of the list `index` need: that of the widest one, and that of all
    /// one below the other. It can do with less, for it shows only some of them.
    fn items(&mut self, index: usize, axis: usize) -> Claim {
        let children = std::mem::take(&mut self.parts[index].children);
        let claims: Vec<Claim> = children.iter().map(|&c| self.claim(c, axis)).collect();
        self.parts[index].children = children;
        let state = self.parts[index].node.and_then(|n| n.list.as_ref());
        let nat = if axis == 0 {
            claims.iter().map(|c| c.nat).max().unwrap_or(0)
        } else {
            let heights = claims.iter().map(|c| c.nat.max(1));
            state.map_or(0, |s| s.near.rows(heights))
        };
        Claim {
            min: nat.min(1),
            nat,
            max: claims.iter().map(|c| c.max).fold(nat, usize::max),
            grow: 0.0,
        }
    }

    /// Gives the items of the list `index` their places along `axis` in `place`.
    fn settle_items(&mut self, index: usize, axis: usize, place: Place) -> bool {
        let children = std::mem::take(&mut self.parts[index].children);
        let mut has_dropped = false;
        if axis == 0 {
            for &child in &children {
                has_dropped |= self.place(child, axis, place);
            }
        } else if let Some(state) = self.parts[index].node.and_then(|n| n.list.as_ref()) {
            let heights = children.iter().map(|&c| self.claim(c, axis).nat.max(1));
            let heights: Vec<usize> = heights.collect();
            let is_border = self.borders(index, place);
            let list = &self.parts[index].spec.list;
            let mut window = list.window(&state.near, &heights, place, is_border);
            window.marks = self.marks(index, &window, place, is_border);
            for (&child, cell) in children.iter().zip(&window.cells) {
                has_dropped |= match cell {
                    Some(cell) => self.place(child, axis, *cell),
                    None => self.settle(child, axis, Place { at: 0, size: 0 }),
                };
            }
            self.parts[index].window = Some(window);
        }
        self.parts[index].children = children;
        has_dropped
    }

    /// Whether the list `index`, whose rows are `place`, touches the border of the grid it is in,
    /// above and below.
    fn borders(&self, index: usize, place: Place) -> [bool; 2] {
        let parent = self.parts[index].parent.map(|i| &self.parts[i]);
        let Some(grid) = parent.filter(|p| p.spec.border.is_some()) else {
            return [false; 2];
        };
        let rows = grid.place[1];
        [
            place.at == rows.at + 1,
            place.at + place.size + 1 == rows.at + rows.size,
        ]
    }

    /// The signs for more items of the list `index`: in its own first and last row, or at the end
    /// of the border line it touches, away from a title there.
    fn marks(&self, index: usize, window: &Window, rows: Place, is_border: [bool; 2]) -> Vec<Mark> {
        let part = &self.parts[index];
        let columns = part.place[0];
        let grid = part.parent.map(|i| &self.parts[i]);
        let mark = |is_below: bool| {
            let i = usize::from(is_below);
            if !is_border[i] && !window.has_row[i] {
                return None;
            }
            let sign = part.spec.list.sign(i, window.hidden[i])?;
            let sign = printable(&sign, self.context.joined);
            let y = match (is_below, is_border[i]) {
                (false, false) => rows.at,
                (false, true) => rows.at - 1,
                (true, false) => rows.at + rows.size.checked_sub(1)?,
                (true, true) => rows.at + rows.size,
            };
            let (x, text) = if let Some(grid) = grid.filter(|_| is_border[i]) {
                // A corner and a piece of line stay beside it.
                let line = grid.place[0];
                let from = columns.at.max(line.at + 2);
                let to = (columns.at + columns.size).min((line.at + line.size).saturating_sub(2));
                let text = cut(&sign, to.saturating_sub(from), Ellipsis::Right);
                let title = [
                    (&grid.spec.header, grid.spec.header_align),
                    (&grid.spec.footer, grid.spec.footer_align),
                ][i];
                let x = match title {
                    (Some(_), Some(Align::End)) => from,
                    _ => to.saturating_sub(vlen(&text)).max(from),
                };
                (x, text)
            } else {
                (columns.at, cut(&sign, columns.size, Ellipsis::Right))
            };
            Some(Mark {
                x,
                y,
                text,
                is_below,
            })
        };
        [false, true].into_iter().filter_map(mark).collect()
    }

    /// The room the part needs along `axis`. Its height is that at the width it was given.
    fn claim(&mut self, index: usize, axis: usize) -> Claim {
        let part = &self.parts[index];
        if part.is_dropped {
            return Claim::default();
        }
        if let Some(claim) = part.claims[axis] {
            return claim;
        }
        self.work += 1 + part.children.len();
        let content = if part.grid.is_some() {
            let tracks = self.axis(index, axis);
            let tracks = Claim {
                min: tracks.min(),
                nat: tracks.nat(),
                max: tracks.max(),
                grow: 0.0,
            };
            self.parts[index].spec.framed(axis, tracks, self.context)
        } else if part.node.is_some_and(|n| n.kind == Kind::List) {
            self.items(index, axis)
        } else if let Some(node) = part.node {
            part.spec
                .content(node.kind, axis, part.place[0].size, self.context)
        } else {
            Claim::default()
        };
        let part = &mut self.parts[index];
        let grow = if part.grows_along == Some(axis) || part.parent.is_none() {
            part.spec.grow
        } else {
            0.0
        };
        let claim = part.spec.extent(axis).apply(Claim { grow, ..content });
        part.claims[axis] = Some(claim);
        claim
    }

    fn set_dropped(&mut self, index: usize, is_dropped: bool) {
        self.parts[index].is_dropped = is_dropped;
        let mut above = self.parts[index].parent;
        while let Some(i) = above {
            self.parts[i].claims = [None; 2];
            above = self.parts[i].parent;
        }
    }

    /// Drops optional parts of the tree under `top` until it fits `room`, and says whether it
    /// dropped any.
    fn fit(&mut self, top: usize, axis: usize, room: usize) -> bool {
        let mut need = self.claim(top, axis).min;
        if need <= room || self.work >= WORK {
            return false;
        }
        let mut optional = Vec::new();
        let mut next = top;
        while next < self.parts[top].end {
            let part = &self.parts[next];
            if part.is_dropped {
                next = part.end;
                continue;
            }
            optional.extend(part.spec.priority.map(|priority| (priority, next)));
            next += 1;
        }
        // Of equal ones the last goes first.
        optional.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut has_dropped = false;
        while need > room {
            let found = optional.iter().position(|&(_, index)| {
                if self.work >= WORK {
                    return false;
                }
                self.set_dropped(index, true);
                let without = self.claim(top, axis).min;
                let is_less = without < need;
                if is_less {
                    need = without;
                } else {
                    self.set_dropped(index, false);
                }
                is_less
            });
            let Some(found) = found else {
                break;
            };
            let (_, dropped) = optional[found];
            let end = self.parts[dropped].end;
            optional.retain(|(_, i)| !(dropped..end).contains(i));
            has_dropped = true;
        }
        has_dropped
    }

    /// Puts the part into `cell` along `axis`, and says whether anything was dropped for it.
    fn place(&mut self, index: usize, axis: usize, cell: Place) -> bool {
        let has_dropped = self.fit(index, axis, cell.size);
        if self.parts[index].is_dropped {
            return has_dropped;
        }
        let nat = self.claim(index, axis).nat;
        let spec = self.parts[index].spec;
        let align = [spec.align, spec.valign][axis].unwrap_or(Align::Stretch);
        let size = match align {
            Align::Stretch => cell.size.min(spec.extent(axis).limit()),
            _ => cell.size.min(nat),
        };
        let left = cell.size - size;
        let at = cell.at + align.offset(left);
        self.settle(index, axis, Place { at, size }) || has_dropped
    }

    /// Gives the part its place along `axis`, and its children theirs in it.
    fn settle(&mut self, index: usize, axis: usize, place: Place) -> bool {
        self.parts[index].place[axis] = place;
        if self.parts[index].node.is_some_and(|n| n.kind == Kind::List) {
            return self.settle_items(index, axis, place);
        }
        if self.parts[index].grid.is_none() {
            return false;
        }
        let tracks = self.axis(index, axis);
        let inset = self.parts[index].spec.inset(axis);
        let mut places = tracks.solve(place.size.saturating_sub(2 * inset));
        for track in &mut places {
            track.at += place.at + inset;
        }
        let children = std::mem::take(&mut self.parts[index].children);
        let mut has_dropped = false;
        for (number, &child) in children.iter().enumerate() {
            if self.parts[child].is_dropped {
                continue;
            }
            let grid = self.parts[index].grid.as_ref().expect("a grid");
            let (start, span) = grid.cells[number][axis];
            let cell = tracks.cell(&places, start, span);
            has_dropped |= self.place(child, axis, cell);
        }
        let part = &mut self.parts[index];
        part.children = children;
        if let Some(grid) = &mut part.grid {
            grid.places[axis] = places;
        }
        has_dropped
    }

    /// Whether the part `index`, which gets no place, would have one with more room.
    fn is_lost(&self, index: usize) -> bool {
        let part = &self.parts[index];
        let is_empty = part.claims.iter().flatten().any(|claim| claim.nat == 0);
        // A list does not show all of its items anyway.
        let parent = part.parent.and_then(|i| self.parts[i].node);
        part.is_dropped || !(is_empty || parent.is_some_and(|n| n.kind == Kind::List))
    }

    fn laid(&self) -> Laid {
        let mut out = Laid {
            work: self.work,
            ..Laid::default()
        };
        let mut next = 0;
        // The view that each part is drawn through; its parent comes before it.
        let mut views: Vec<Option<View>> = vec![None; self.parts.len()];
        while let Some(part) = self.parts.get(next) {
            let [x, y] = part.place;
            if part.is_dropped || x.size == 0 || y.size == 0 {
                if self.is_lost(next) {
                    out.lost.push(part.what);
                }
                next = part.end;
                continue;
            }
            if let Some(parent) = part.parent {
                let own = self.parts[parent]
                    .window
                    .as_ref()
                    .and_then(|w| w.view.clone());
                views[next] = View::nest(own, views[parent].as_ref());
            }
            let view = views[next].clone();
            next += 1;
            let rect = Rect {
                x: x.at,
                y: y.at,
                width: x.size,
                height: y.size,
            };
            let frame = part.grid.as_ref().map(|grid| {
                let children = part.children.iter().zip(&grid.cells);
                let children = children.filter(|(child, _)| !self.parts[**child].is_dropped);
                let children = children.map(|(child, cell)| {
                    let tracks = cell.map(|(start, span)| start..start + span);
                    (self.parts[*child].what, tracks)
                });
                Rc::new(Frame::new(part.spec, rect, &grid.places, children))
            });
            let needs = part.claims.map(|claim| claim.map_or(0, |c| c.nat));
            out.placed.push(Placed {
                what: part.what,
                rect,
                view,
                frame,
                window: part.window.clone().map(Rc::new),
                needs: needs.into(),
            });
        }
        out
    }
}
