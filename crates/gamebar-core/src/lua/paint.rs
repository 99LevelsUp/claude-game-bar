//! Drawing the laid out elements into cells.

use std::rc::Rc;

use super::decor;
use super::element::{Context, Kind};
use super::layout::{Placed, What};
use super::tree::{Id, Tree};
use crate::cells::{Cells, Ink, Rgba};
use crate::raster::tile::{Job, Tile};

/// The text colour of the element `id`: its own, or that of the nearest element around it.
fn color(tree: &Tree, id: Id) -> Option<Rgba> {
    tree.up(Some(id)).find_map(|(_, node)| node.spec.color)
}

/// The tile that each of `placed` shows, with the number of the element; None for what is no image
/// or has none to show.
pub fn shows(tree: &Tree, placed: &[Placed], context: &Context) -> Vec<Option<(u64, Job)>> {
    let job = |p: &Placed| {
        let What::Element(id) = p.what else {
            return None;
        };
        let node = tree.node(id).filter(|node| node.kind.is_picture())?;
        let room = (p.rect.width, p.rect.height);
        let job = node.spec.picture.job(node.kind, room, context);
        let job = job.unwrap_or_else(|why| {
            context.images.tell(&format!("{}: {why}", tree.path(id)));
            None
        });
        Some((node.number, job?))
    };
    placed.iter().map(job).collect()
}

/// Draws what was placed, in its order, with the `tiles` that belong to it. What it draws of a text
/// ends inside its rectangle.
pub fn paint(
    tree: &Tree,
    placed: &[Placed],
    tiles: &[Option<Rc<Tile>>],
    time: f64,
    context: &Context,
    cells: &mut Cells,
) {
    for (p, tile) in placed.iter().zip(tiles) {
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
                let has_background = spec.background.is_some();
                spec.graph.draw(
                    *rect,
                    &spec.level,
                    own,
                    spec.spacing,
                    has_background,
                    context,
                    cells,
                );
            }
            Kind::Image | Kind::Sprite => {
                if let Some(tile) = tile {
                    let (at, room) = ([rect.x, rect.y], [rect.width, rect.height]);
                    cells.draw_tile(at, room, tile, own.1);
                }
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
