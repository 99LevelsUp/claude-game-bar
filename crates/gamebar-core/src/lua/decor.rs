//! What a grid draws around its cells: the frame, the lines or the text between them, the lines
//! around highlighted cells, and the colours beneath.
//!
//! The layout says where the tracks are ([`Frame`]); what is drawn there is read from the elements
//! when they are drawn, so a new colour needs no new layout.

use std::ops::Range;

use super::element::{Align, Border, Context, Dividers, Source, Spec};
use super::layout::{Rect, What};
use super::tree::Tree;
use crate::cells::{Cells, Gradient, Ink, Rgba, printable};
use crate::glyph_sets::GlyphSets;
use crate::layout::{Arms, LineStyle, Place, joint};
use crate::text::{Ellipsis, cut, vlen};

/// Where a cell begins or ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edge {
    at: usize,
    /// Whether a line takes the cells at `at`.
    has_line: bool,
}

impl Edge {
    fn end(self) -> usize {
        self.at + usize::from(self.has_line)
    }
}

/// The living tracks of a grid on the surface, and its children in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    tracks: [Vec<Place>; 2],
    /// One more than there are tracks.
    edges: [Vec<Edge>; 2],
    children: Vec<(What, [Range<usize>; 2])>,
}

impl Frame {
    /// The frame of a grid with the properties `spec` on `rect`. `tracks` are the places of all its
    /// tracks on the surface, `children` say in which of them each child is.
    pub fn new(
        spec: &Spec,
        rect: Rect,
        tracks: &[Vec<Place>; 2],
        children: impl Iterator<Item = (What, [Range<usize>; 2])>,
    ) -> Frame {
        let has_border = spec.border.is_some();
        let has_lines = matches!(spec.dividers, Some(Dividers::Line(_)));
        let along = |axis: usize| {
            let (start, size) = [(rect.x, rect.width), (rect.y, rect.height)][axis];
            let there = tracks[axis].iter().filter(|t| t.size > 0).copied();
            let mut there: Vec<Place> = there.collect();
            let mut edges = vec![Edge {
                at: start,
                has_line: has_border,
            }];
            if there.is_empty() {
                // The border of an empty grid is one around nothing.
                there.push(Place {
                    at: edges[0].end(),
                    size: 0,
                });
            }
            edges.extend(there.windows(2).map(|pair| Edge {
                at: pair[0].at + pair[0].size + spec.spacing[axis] / 2,
                has_line: has_lines,
            }));
            let has_end = has_border && size > 1;
            edges.push(Edge {
                at: start + size - usize::from(has_end),
                has_line: has_end,
            });
            (there, edges)
        };
        let ((columns, x), (rows, y)) = (along(0), along(1));
        // The numbers of the tracks when only the living ones count.
        let numbers = tracks.each_ref().map(|tracks| {
            let mut numbers = vec![0];
            for track in tracks {
                numbers.push(numbers[numbers.len() - 1] + usize::from(track.size > 0));
            }
            numbers
        });
        let living =
            |axis: usize, range: Range<usize>| numbers[axis][range.start]..numbers[axis][range.end];
        let children = children.map(|(what, [c, r])| (what, [living(0, c), living(1, r)]));
        Frame {
            tracks: [columns, rows],
            edges: [x, y],
            children: children
                .filter(|(_, ranges)| ranges.iter().all(|r| !r.is_empty()))
                .collect(),
        }
    }

    /// The room that belongs to the tracks `range`: up to the lines around them, or to the edge of
    /// the grid.
    fn room(&self, axis: usize, range: &Range<usize>) -> Range<usize> {
        let (tracks, edges) = (&self.tracks[axis], &self.edges[axis]);
        let (first, last) = (edges[range.start], edges[range.end]);
        let start = if first.has_line || range.start == 0 {
            first.end()
        } else {
            tracks[range.start].at
        };
        let end = if last.has_line || range.end == tracks.len() {
            last.at
        } else {
            tracks[range.end - 1].at + tracks[range.end - 1].size
        };
        start..end.max(start)
    }

    /// The tracks that show in the cells `cells`, with those beside a line at their ends.
    fn seen(&self, axis: usize, cells: &Range<usize>) -> Range<usize> {
        let edges = &self.edges[axis];
        let all = 0..edges.len() - 1;
        let start = all.clone().find(|&t| edges[t + 1].at >= cells.start);
        let end = all.rev().find(|&t| edges[t].at < cells.end);
        let start = start.unwrap_or(edges.len() - 1);
        start..end.map_or(0, |t| t + 1).max(start)
    }

    /// The edges on which no child goes on, of those around the tracks `seen`.
    fn free(&self, axis: usize, seen: &[Range<usize>; 2]) -> Grid<bool> {
        // How many more children are over an edge than over the one before.
        let mut more = Grid::new(axis, seen, 0i32);
        let edges = more.edges.clone();
        for (_, ranges) in &self.children {
            let first = (ranges[axis].start + 1).max(edges.start);
            let end = ranges[axis].end;
            if first < end.min(edges.end) {
                for track in more.tracks_in(&ranges[1 - axis]) {
                    *more.at_mut(first, track) += 1;
                    if edges.contains(&end) {
                        *more.at_mut(end, track) -= 1;
                    }
                }
            }
        }
        let tracks = more.tracks.len();
        for i in tracks..more.all.len() {
            more.all[i] += more.all[i - tracks];
        }
        Grid {
            all: more.all.into_iter().map(|count| count == 0).collect(),
            edges: more.edges,
            tracks: more.tracks,
        }
    }
}

/// Something for every edge of one axis in every track of the other, of those that are seen: a grid
/// can have a million of them and show a few.
struct Grid<T> {
    all: Vec<T>,
    edges: Range<usize>,
    tracks: Range<usize>,
}

impl<T: Copy> Grid<T> {
    fn new(axis: usize, seen: &[Range<usize>; 2], what: T) -> Grid<T> {
        let edges = seen[axis].start..seen[axis].end + 1;
        let tracks = seen[1 - axis].clone();
        Grid {
            all: vec![what; edges.len() * tracks.len()],
            edges,
            tracks,
        }
    }

    fn number(&self, edge: usize, track: usize) -> usize {
        (edge - self.edges.start) * self.tracks.len() + track - self.tracks.start
    }

    fn at_mut(&mut self, edge: usize, track: usize) -> &mut T {
        let number = self.number(edge, track);
        &mut self.all[number]
    }

    fn at(&self, edge: usize, track: usize) -> T {
        self.all[self.number(edge, track)]
    }

    fn tracks_in(&self, range: &Range<usize>) -> Range<usize> {
        range.start.max(self.tracks.start)..range.end.min(self.tracks.end)
    }
}

/// What a piece of line is drawn with.
#[derive(Clone, Copy, Debug)]
struct Pen {
    /// None for a piece of the skin's own frame.
    style: Option<LineStyle>,
    color: Option<Rgba>,
    is_highlight: bool,
}

impl Pen {
    /// Which of two that meet is drawn; the skin's own frame is as strong as a single line.
    fn rank(&self) -> (bool, LineStyle) {
        (self.is_highlight, self.style.unwrap_or(LineStyle::Single))
    }
}

/// The pieces of line along the edges of one axis, around the tracks `seen`.
fn pieces(
    tree: &Tree,
    spec: &Spec,
    frame: &Frame,
    axis: usize,
    seen: &[Range<usize>; 2],
    color: Option<Rgba>,
    glyphs: GlyphSets,
) -> Grid<Option<Pen>> {
    let edges = &frame.edges[axis];
    let border = spec.border.as_ref().map(|border| match border {
        Border::Line(style) => Some(*style),
        Border::Own(_) => None,
    });
    let divider = match spec.dividers {
        Some(Dividers::Line(style)) => Some(Some(style)),
        _ => None,
    };
    let free = frame.free(axis, seen);
    let mut pens = Grid::new(axis, seen, None);
    for number in pens.edges.clone() {
        let is_outer = number == 0 || number + 1 == edges.len();
        let style = if is_outer { border } else { divider };
        for track in pens.tracks.clone() {
            let is_there = edges[number].has_line && free.at(number, track);
            *pens.at_mut(number, track) = style.filter(|_| is_there).map(|style| Pen {
                style,
                color: spec.border_color.or(color),
                is_highlight: false,
            });
        }
    }
    for (what, ranges) in &frame.children {
        let Some(child) = tree.shown_in(*what) else {
            continue;
        };
        if child.cell_border.is_none() && child.cell_color.is_none() {
            continue;
        }
        let both = [ranges[axis].start, ranges[axis].end];
        let edges = pens.edges.clone();
        for edge in both.into_iter().filter(|e| edges.contains(e)) {
            for track in pens.tracks_in(&ranges[1 - axis]) {
                let Some(old) = pens.at_mut(edge, track) else {
                    continue;
                };
                let new = Pen {
                    style: child.cell_border.or(old.style),
                    color: child.cell_color.or(old.color),
                    is_highlight: true,
                };
                if new.rank() >= old.rank() {
                    *old = new;
                }
            }
        }
    }
    if !glyphs.has("box") {
        for pen in pens.all.iter_mut().flatten() {
            pen.style = pen.style.map(|_| LineStyle::Ascii);
        }
    }
    pens
}

/// The character of the skin's own frame at one of its nine places: from the top left to the bottom
/// right, `x` and `y` each 0, 1 or 2.
fn own(border: Option<&Border>, x: usize, y: usize) -> Option<&str> {
    let Some(Border::Own(glyphs)) = border else {
        return None;
    };
    let number = [[0, 1, 2], [3, usize::MAX, 4], [5, 6, 7]][y][x];
    glyphs.get(number).map(String::as_str)
}

/// Where of `count` edges the edge `number` is: the first, one between, or the last.
fn third(number: usize, count: usize) -> usize {
    match number {
        0 => 0,
        n if n + 1 == count => 2,
        _ => 1,
    }
}

/// The text in a line of the border, with a space on both sides, and where it starts.
fn title(source: Option<&Source>, align: Align, rect: Rect, context: &Context) -> (usize, String) {
    let text = source.map(|s| s.text(context)).unwrap_or_default();
    // A corner and a piece of line stay on both sides.
    let room = rect.width.saturating_sub(4);
    if text.is_empty() || room < 3 {
        return (rect.x, String::new());
    }
    let text = format!(" {} ", cut(&text, room - 2, Ellipsis::Right));
    let before = align.offset(room - vlen(&text));
    (rect.x + 2 + before, text)
}

fn fill(cells: &mut Cells, x: Range<usize>, y: Range<usize>, gradient: &Gradient) {
    let width = x.len();
    for (i, x) in x.enumerate() {
        cells.fill(x, y.start, 1, y.len(), gradient.at(i, width));
    }
}

/// Draws what the grid with the properties `spec` has around and beneath its children. `color` is
/// that of its texts.
pub fn draw(
    tree: &Tree,
    spec: &Spec,
    frame: &Frame,
    rect: Rect,
    color: Option<Rgba>,
    context: &Context,
    cells: &mut Cells,
) {
    let [x, y] = &frame.edges;
    let counts = [x.len(), y.len()];
    let ink = |color| Ink {
        color,
        ..Ink::default()
    };
    if let Some(gradient) = &spec.fill {
        let all = |axis: usize| frame.room(axis, &(0..counts[axis] - 1));
        fill(cells, all(0), all(1), gradient);
    }
    for (what, [columns, rows]) in &frame.children {
        if let Some(gradient) = tree.shown_in(*what).and_then(|s| s.cell_fill.as_ref()) {
            fill(cells, frame.room(0, columns), frame.room(1, rows), gradient);
        }
    }

    // A space does not cover what is beneath it, so the lines leave the titles their room.
    let mut titles = Vec::new();
    if spec.border.is_some() {
        let bottom = (rect.y + rect.height).saturating_sub(1);
        for (source, align, y) in [
            (spec.header.as_ref(), spec.header_align, rect.y),
            (
                spec.footer.as_ref().filter(|_| bottom > rect.y),
                spec.footer_align,
                bottom,
            ),
        ] {
            let (x, text) = title(source, align.unwrap_or(Align::Start), rect, context);
            titles.push((x..x + vlen(&text), y, text));
        }
    }
    let shown = cells.visible(rect.y..rect.y + rect.height);
    let width = cells.width();
    let seen = [frame.seen(0, &(0..width)), frame.seen(1, &shown)];
    let mut put = |x: usize, y: usize, text: &str, color| {
        let is_free = |(columns, line, _): &(Range<usize>, usize, String)| {
            *line != y || !columns.contains(&x)
        };
        if titles.iter().all(is_free) {
            cells.draw(x, y, text, &ink(color));
        }
    };

    let border = spec.border.as_ref();
    let vertical = pieces(tree, spec, frame, 0, &seen, color, context.glyphs);
    let horizontal = pieces(tree, spec, frame, 1, &seen, color, context.glyphs);
    for edge in vertical.edges.clone() {
        for track in vertical.tracks.clone() {
            let Some(pen) = vertical.at(edge, track) else {
                continue;
            };
            let line = pen.style.map(|s| s.vertical().to_string());
            let glyph = line.as_deref().or(own(border, third(edge, counts[0]), 1));
            for y in y[track].end().max(shown.start)..y[track + 1].at.min(shown.end) {
                put(x[edge].at, y, glyph.unwrap_or_default(), pen.color);
            }
        }
    }
    let is_shown = |edge: &usize| shown.contains(&y[*edge].at);
    for edge in horizontal.edges.clone().filter(is_shown) {
        for track in horizontal.tracks.clone() {
            let Some(pen) = horizontal.at(edge, track) else {
                continue;
            };
            let line = pen.style.map(|s| s.horizontal().to_string());
            let glyph = line.as_deref().or(own(border, 1, third(edge, counts[1])));
            for x in x[track].end()..x[track + 1].at.min(width) {
                put(x, y[edge].at, glyph.unwrap_or_default(), pen.color);
            }
        }
    }
    for i in vertical.edges.clone().filter(|i| x[*i].has_line) {
        let rows = horizontal.edges.clone();
        for j in rows.filter(|j| y[*j].has_line && is_shown(j)) {
            let of = |pens: &Grid<Option<Pen>>, edge: usize, track: Option<usize>| {
                let track = track.filter(|t| pens.tracks.contains(t))?;
                pens.at(edge, track)
            };
            let up = of(&vertical, i, j.checked_sub(1));
            let down = of(&vertical, i, Some(j));
            let left = of(&horizontal, j, i.checked_sub(1));
            let right = of(&horizontal, j, Some(i));
            let there = [up, down, left, right].into_iter().flatten();
            let Some(top) = there.max_by_key(Pen::rank) else {
                continue;
            };
            // The skin's own frame is no line that another could join.
            let style = |pen: Option<Pen>| pen.and_then(|p| p.style);
            let line = joint(Arms {
                up: style(up),
                down: style(down),
                left: style(left),
                right: style(right),
            })
            .to_string();
            let own = own(border, third(i, counts[0]), third(j, counts[1]));
            let is_own = !top.is_highlight || top.style.is_none();
            let glyph = own.filter(|_| is_own).unwrap_or(&line);
            put(x[i].at, y[j].at, glyph, top.color);
        }
    }

    for (x, y, text) in &titles {
        cells.draw(x.start, *y, text, &ink(color));
    }
    if let Some(Dividers::Text(text)) = &spec.dividers {
        let text = printable(text, context.joined);
        let text = cut(&text, width, Ellipsis::None);
        let end = frame.room(0, &(0..counts[0] - 1)).end;
        let free = frame.free(0, &seen);
        let is_inner = |edge: &usize| (1..counts[0] - 1).contains(edge);
        for edge in free.edges.clone().filter(is_inner) {
            for row in free.tracks.clone().filter(|row| free.at(edge, *row)) {
                let (at, track) = (x[edge].at, frame.tracks[1][row]);
                if track.size > 0 {
                    let text = cut(&text, end.saturating_sub(at), Ellipsis::None);
                    cells.draw(at, track.at, &text, &ink(color));
                }
            }
        }
    }
}
