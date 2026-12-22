//! Cells as terminal text: colours as truecolor SGR, links as OSC 8.
//!
//! A cell without a glyph over a colour that is not known goes out as a space on the terminal's own
//! background, through which Claude Code shows what lies beneath. Each line starts and ends with
//! the terminal's own colours and no link.

use std::fmt::Write;

use super::{Cells, Glyph, Link, Rgb};
use crate::ansi::RESET;

/// What the terminal was last told.
#[derive(Default)]
struct Pen<'c> {
    color: Option<Rgb>,
    background: Option<Rgb>,
    link: Option<&'c Link>,
}

impl<'c> Pen<'c> {
    fn set_link(&mut self, out: &mut String, link: Option<&'c Link>) {
        if self.link != link {
            let _ = write!(out, "\x1b]8;;{}\x1b\\", link.map_or("", Link::url));
            self.link = link;
        }
    }

    fn set_color(&mut self, out: &mut String, color: Option<Rgb>) {
        if self.color != color {
            sgr(out, 38, color);
            self.color = color;
        }
    }

    fn set_background(&mut self, out: &mut String, background: Option<Rgb>) {
        if self.background != background {
            sgr(out, 48, background);
            self.background = background;
        }
    }
}

/// The colour for `ground`, 38 for the text and 48 for the background, or the terminal's own.
fn sgr(out: &mut String, ground: u8, color: Option<Rgb>) {
    let _ = match color {
        Some([r, g, b]) => write!(out, "\x1b[{ground};2;{r};{g};{b}m"),
        None => write!(out, "\x1b[{}m", ground + 1),
    };
}

impl Cells {
    /// The lines of the frame, each as wide as the surface.
    pub fn lines(&self) -> Vec<String> {
        (0..self.height).map(|y| self.line(y)).collect()
    }

    fn line(&self, y: usize) -> String {
        let mut out = String::with_capacity(self.width * 2);
        let mut pen = Pen::default();
        for cell in &self.cells[y * self.width..(y + 1) * self.width] {
            match &cell.glyph {
                Glyph::Rest => {}
                Glyph::None => {
                    pen.set_link(&mut out, cell.link.as_ref());
                    pen.set_background(&mut out, cell.ground);
                    out.push(' ');
                }
                Glyph::Drawn {
                    text,
                    color,
                    background,
                    ..
                } => {
                    pen.set_link(&mut out, cell.link.as_ref());
                    pen.set_background(&mut out, *background);
                    pen.set_color(&mut out, *color);
                    out.push_str(text);
                }
            }
        }
        pen.set_link(&mut out, None);
        if pen.color.is_some() || pen.background.is_some() {
            out.push_str(RESET);
        }
        out
    }
}
