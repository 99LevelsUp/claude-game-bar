//! How a grid divides its room.
//!
//! One axis at a time: [`flow`] gives every child its cell, [`axis`] gives every track its size.
//! Nothing here knows what an element is.

mod axis;
mod flow;
mod lines;

pub use axis::{Axis, Claim, Item, Place, Track};
pub use flow::{Cell, Flow, MOST_TRACKS, Wish, flow};
pub use lines::{Arms, LineStyle, joint};
