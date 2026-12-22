//! How the layers of one cell mix.
//!
//! The topmost glyph other than a space is the one shown, in its colour; its background is what
//! lay at or below it when it was drawn. So a later space, or a later fill, leaves an earlier
//! glyph as it is. A colour that is partly transparent mixes with the known colour beneath, and
//! over an unknown one it counts as transparent; a glyph in a transparent colour is not there.

use super::{Cell, Cells, Glyph, Ink, Rgb, Rgba, is_unsafe};
use crate::text::{glyphs, rides};

/// Stands for a character that must not reach the terminal.
const REPLACED: &str = "\u{fffd}";

impl Rgba {
    /// This colour laid over `beneath`; None when what results is not known.
    fn over(self, beneath: Option<Rgb>) -> Option<Rgb> {
        let Rgba([top @ .., alpha]) = self;
        if alpha == 255 {
            return Some(top);
        }
        let mix = |t: u8, b: u8| {
            let (t, b, a) = (u32::from(t), u32::from(b), u32::from(alpha));
            ((t * a + b * (255 - a) + 127) / 255) as u8
        };
        beneath.map(|b| [0, 1, 2].map(|i| mix(top[i], b[i])))
    }
}

impl Cell {
    fn lay(&mut self, color: Rgba) {
        self.ground = color.over(self.ground);
    }
}

impl Cells {
    /// The colour a glyph drawn next at `x`, `y` would lie on; None when it is not known.
    pub fn ground(&self, x: usize, y: usize) -> Option<Rgb> {
        self.cells[self.index(x, y)?].ground
    }

    /// Lays `color` over the cells of the rectangle at `x`, `y`.
    pub fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Rgba) {
        for y in y..self.height.min(y.saturating_add(height)) {
            for x in x..self.width.min(x.saturating_add(width)) {
                if let Some(i) = self.index(x, y) {
                    self.cells[i].lay(color);
                }
            }
        }
    }

    /// Writes one line of `text` from `x`, `y` to the right and returns the columns it takes. A
    /// character that could steer the terminal is replaced; a wide glyph that only half fits is
    /// left out.
    pub fn draw(&mut self, x: usize, y: usize, text: &str, ink: &Ink) -> usize {
        let safe;
        let text = if text.contains(is_unsafe) {
            safe = text.replace(is_unsafe, REPLACED);
            &safe
        } else {
            text
        };
        let mut at = x;
        for (glyph, width) in glyphs(text) {
            // With nothing to ride on here it would join the cell before.
            let glyph = if glyph.starts_with(rides) {
                REPLACED
            } else {
                glyph
            };
            self.draw_glyph(at, y, glyph, width, ink);
            at += width;
        }
        at - x
    }

    fn draw_glyph(&mut self, x: usize, y: usize, glyph: &str, width: usize, ink: &Ink) {
        for x in x..x + width {
            if let Some(i) = self.index(x, y) {
                self.cells[i].lay(ink.background);
            }
        }
        let Some(i) = self.index(x, y) else {
            return;
        };
        let background = self.cells[i].ground;
        let color = ink.color.map(|c| c.over(background));
        let fits = x + width <= self.width;
        if glyph.trim().is_empty() || color == Some(None) || !fits {
            if self.cells[i].glyph == Glyph::None {
                self.cells[i].link.clone_from(&ink.link);
            }
            return;
        }
        for i in i..i + width {
            self.erase(i);
            self.cells[i].link.clone_from(&ink.link);
            self.cells[i].glyph = Glyph::Rest;
        }
        self.cells[i].glyph = Glyph::Drawn {
            text: glyph.into(),
            is_wide: width > 1,
            color: color.flatten(),
            background,
        };
    }

    /// Takes the glyph of cell `i` away whole, with the other cell of a wide one.
    fn erase(&mut self, i: usize) {
        let other = match self.cells[i].glyph {
            Glyph::Drawn { is_wide: true, .. } => Some(i + 1),
            Glyph::Rest => Some(i - 1),
            _ => None,
        };
        for i in [Some(i), other].into_iter().flatten() {
            self.cells[i].glyph = Glyph::None;
            self.cells[i].link = None;
        }
    }
}
