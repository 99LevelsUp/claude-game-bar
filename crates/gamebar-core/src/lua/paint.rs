//! Drawing the laid out elements into cells.

use super::decor;
use super::element::{Context, Kind};
use super::layout::{Placed, What};
use super::tree::{Id, Tree};
use crate::cells::{Cells, Ink, Rgba};
use crate::raster::tile::Job;

/// The text colour of the element `id`: its own, or that of the nearest element around it.
fn color(tree: &Tree, id: Id) -> Option<Rgba> {
    tree.up(Some(id)).find_map(|(_, node)| node.spec.color)
}

/// The tile that each of `placed` draws; None for what is no image or has none to draw.
pub fn jobs(tree: &Tree, placed: &[Placed], context: &Context) -> Vec<Option<Job>> {
    let job = |p: &Placed| {
        let What::Element(id) = p.what else {
            return None;
        };
        let node = tree.node(id).filter(|node| node.kind.is_picture())?;
        let room = (p.rect.width, p.rect.height);
        let job = node.spec.picture.job(node.kind, room, context);
        job.unwrap_or_else(|why| {
            context.images.tell(&format!("{}: {why}", tree.path(id)));
            None
        })
    };
    placed.iter().map(job).collect()
}

/// Draws what was placed, in its order, with the `jobs` that belong to it. What it draws of a text
/// ends inside its rectangle.
pub fn paint(
    tree: &Tree,
    placed: &[Placed],
    jobs: &[Option<Job>],
    time: f64,
    context: &Context,
    cells: &mut Cells,
) {
    for (p, job) in placed.iter().zip(jobs) {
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
            Kind::Image | Kind::Sprite => {
                let job = job.as_ref();
                let mut drawn = node.tile.borrow_mut();
                if let Some(tile) = job.and_then(|job| context.images.tile(job)) {
                    *drawn = Some(tile);
                } else if job.is_none_or(|job| context.images.has_failed(job)) {
                    *drawn = None;
                }
                if let Some(tile) = &*drawn {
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
