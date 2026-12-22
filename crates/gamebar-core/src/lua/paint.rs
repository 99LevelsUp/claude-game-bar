//! Drawing the laid out elements into cells.

use super::decor;
use super::element::{Context, Kind};
use super::layout::{Placed, What};
use super::tree::{Id, Tree};
use crate::cells::{Cells, Ink, Rgba};

/// The text colour of the element `id`: its own, or that of the nearest element around it.
fn color(tree: &Tree, id: Id) -> Option<Rgba> {
    let mut next = Some(id);
    while let Some(node) = next.and_then(|id| tree.node(id)) {
        if node.spec.color.is_some() {
            return node.spec.color;
        }
        next = node.parent;
    }
    None
}

/// Draws what was placed, in its order. What it draws of a text ends inside its rectangle.
pub fn paint(tree: &Tree, placed: &[Placed], time: f64, context: &Context, cells: &mut Cells) {
    for p in placed {
        let Placed { rect, frame, .. } = p;
        cells.look_through(p.view.as_ref());
        let What::Element(id) = p.what else {
            continue;
        };
        let Some(node) = tree.node(id) else {
            continue;
        };
        let color = color(tree, id);
        if let Some(background) = node.spec.background {
            cells.fill(rect.x, rect.y, rect.width, rect.height, background);
        }
        if let Some(frame) = frame {
            decor::draw(tree, &node.spec, frame, *rect, color, context, cells);
        }
        let (spec, own) = (&node.spec, (color, node.spec.link.as_ref()));
        match node.kind {
            Kind::Grid | Kind::List => {}
            Kind::Text => spec.text.draw(*rect, own, spec.align, time, context, cells),
            Kind::Graph => {
                spec.graph
                    .draw(*rect, &spec.level, own, spec.spacing, context, cells);
            }
            Kind::Bar | Kind::Meter => {
                spec.level
                    .draw(node.kind, *rect, own, spec.spacing, context, cells);
            }
        }
        for mark in p.window.iter().flat_map(|window| &window.marks) {
            let ink = Ink {
                color,
                ..Ink::default()
            };
            cells.draw(mark.x, mark.y, &mark.text, &ink);
        }
    }
    cells.look_through(None);
}
