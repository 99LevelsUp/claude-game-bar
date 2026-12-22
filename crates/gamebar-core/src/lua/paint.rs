//! Drawing the laid out elements into cells.

use super::element::{Context, Dividers, Kind};
use super::layout::{Placed, What};
use super::tree::{Id, Tree};
use crate::cells::{Cells, Ink, Rgba, printable};
use crate::text::cut;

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
pub fn paint(tree: &Tree, placed: &[Placed], context: &Context, cells: &mut Cells) {
    for Placed { what, rect } in placed {
        let (What::Element(id) | What::Divider(id)) = *what else {
            continue;
        };
        let Some(node) = tree.node(id) else {
            continue;
        };
        let mut ink = Ink {
            color: color(tree, id),
            ..Ink::default()
        };
        if matches!(what, What::Divider(_)) {
            if let Some(Dividers::Text(text)) = &node.spec.dividers {
                let text = printable(text, context.joined);
                cells.draw(rect.x, rect.y, &text, &ink);
            }
            continue;
        }
        if let Some(background) = node.spec.background {
            cells.fill(rect.x, rect.y, rect.width, rect.height, background);
        }
        if node.kind == Kind::Text {
            ink.link.clone_from(&node.spec.link);
            let text = cut(&node.spec.text(context), rect.width, node.spec.ellipsis);
            cells.draw(rect.x, rect.y, &text, &ink);
        }
    }
}
