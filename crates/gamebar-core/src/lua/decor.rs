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

    /// Whether a child goes on over each edge, in each track of the other axis: `edge * tracks +
    /// track`.
    fn covered(&self, axis: usize) -> Vec<bool> {
        let tracks = self.tracks[1 - axis].len();
        // How many more children are over an edge than over the one before.
        let mut more = vec![0i32; self.edges[axis].len() * tracks];
        for (_, ranges) in &self.children {
            let (first, end) = (ranges[axis].start + 1, ranges[axis].end);
            if first < end {
                for track in ranges[1 - axis].clone() {
                    more[first * tracks + track] += 1;
                    more[end * tracks + track] -= 1;
                }
            }
        }
        for i in tracks..more.len() {
            more[i] += more[i - tracks];
        }
        more.into_iter().map(|count| count > 0).collect()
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

/// The pieces of line along the edges of one axis, by edge and track.
struct Pieces {
    pens: Vec<Option<Pen>>,
    tracks: usize,
}

impl Pieces {
    fn at(&self, edge: usize, track: usize) -> Option<Pen> {
        self.pens[edge * self.tracks + track]
    }
}

fn pieces(
    tree: &Tree,
    spec: &Spec,
    frame: &Frame,
    axis: usize,
    color: Option<Rgba>,
    glyphs: GlyphSets,
) -> Pieces {
    let edges = &frame.edges[axis];
    let tracks = frame.tracks[1 - axis].len();
    let border = spec.border.as_ref().map(|border| match border {
        Border::Line(style) => Some(*style),
        Border::Own(_) => None,
    });
    let divider = match spec.dividers {
        Some(Dividers::Line(style)) => Some(Some(style)),
        _ => None,
    };
    let covered = frame.covered(axis);
    let mut pens = Vec::with_capacity(edges.len() * tracks);
    for (number, edge) in edges.iter().enumerate() {
        let is_outer = number == 0 || number + 1 == edges.len();
        let style = if is_outer { border } else { divider };
        for track in 0..tracks {
            let is_there = edge.has_line && !covered[number * tracks + track];
            pens.push(style.filter(|_| is_there).map(|style| Pen {
                style,
                color: spec.border_color.or(color),
                is_highlight: false,
            }));
        }
    }
    for (what, ranges) in &frame.children {
        let Some(child) = tree.shown_in(*what) else {
            continue;
        };
        if child.cell_border.is_none() && child.cell_color.is_none() {
            continue;
        }
        for edge in [ranges[axis].start, ranges[axis].end] {
            for track in ranges[1 - axis].clone() {
                let Some(old) = &mut pens[edge * tracks + track] else {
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
        for pen in pens.iter_mut().flatten() {
            pen.style = pen.style.map(|_| LineStyle::Ascii);
        }
    }
    Pieces { pens, tracks }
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
    let mut put = |x: usize, y: usize, text: &str, color| {
        let is_free = |(columns, line, _): &(Range<usize>, usize, String)| {
            *line != y || !columns.contains(&x)
        };
        if titles.iter().all(is_free) {
            cells.draw(x, y, text, &ink(color));
        }
    };

    let border = spec.border.as_ref();
    let vertical = pieces(tree, spec, frame, 0, color, context.glyphs);
    let horizontal = pieces(tree, spec, frame, 1, color, context.glyphs);
    for (edge, at) in x.iter().enumerate() {
        for track in 0..counts[1] - 1 {
            let Some(pen) = vertical.at(edge, track) else {
                continue;
            };
            let line = pen.style.map(|s| s.vertical().to_string());
            let glyph = line.as_deref().or(own(border, third(edge, counts[0]), 1));
            for y in y[track].end().max(shown.start)..y[track + 1].at.min(shown.end) {
                put(at.at, y, glyph.unwrap_or_default(), pen.color);
            }
        }
    }
    let is_shown = |edge: &Edge| shown.contains(&edge.at);
    for (edge, at) in y.iter().enumerate().filter(|(_, e)| is_shown(e)) {
        for track in 0..counts[0] - 1 {
            let Some(pen) = horizontal.at(edge, track) else {
                continue;
            };
            let line = pen.style.map(|s| s.horizontal().to_string());
            let glyph = line.as_deref().or(own(border, 1, third(edge, counts[1])));
            for x in x[track].end()..x[track + 1].at {
                put(x, at.at, glyph.unwrap_or_default(), pen.color);
            }
        }
    }
    for (i, column) in x.iter().enumerate().filter(|(_, e)| e.has_line) {
        let rows = y.iter().enumerate();
        for (j, row) in rows.filter(|(_, e)| e.has_line && is_shown(e)) {
            let before = |n: usize| n.checked_sub(1);
            let after = |n: usize, count: usize| (n + 1 < count).then_some(n);
            let up = before(j).and_then(|track| vertical.at(i, track));
            let down = after(j, counts[1]).and_then(|track| vertical.at(i, track));
            let left = before(i).and_then(|track| horizontal.at(j, track));
            let right = after(i, counts[0]).and_then(|track| horizontal.at(j, track));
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
            put(column.at, row.at, glyph, top.color);
        }
    }

    for (x, y, text) in &titles {
        cells.draw(x.start, *y, text, &ink(color));
    }
    if let Some(Dividers::Text(text)) = &spec.dividers {
        let text = printable(text, context.joined);
        let end = frame.room(0, &(0..counts[0] - 1)).end;
        let covered = frame.covered(0);
        for (edge, at) in x.iter().enumerate().take(counts[0] - 1).skip(1) {
            for (row, track) in frame.tracks[1].iter().enumerate() {
                if track.size > 0 && !covered[edge * frame.tracks[1].len() + row] {
                    let text = cut(&text, end.saturating_sub(at.at), Ellipsis::None);
                    cells.draw(at.at, track.at, &text, &ink(color));
                }
            }
        }
    }
}
