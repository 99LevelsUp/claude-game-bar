//! Cells as terminal text: colours as truecolor SGR, links as OSC 8.
//!
//! A cell without a glyph over a colour that is not known goes out as a space on the terminal's own
//! background, through which Claude Code shows what lies beneath. Each line starts and ends with
//! the terminal's own colours and no link.

use std::fmt::Write;

use super::{Cell, Cells, Link, Rgb, Shown};
use crate::ansi::RESET;
use crate::raster::pick::Picker;

/// Neighbouring cells of one line that look the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    /// None for the terminal's own text colour.
    pub color: Option<Rgb>,
    /// None for what lies beneath.
    pub background: Option<Rgb>,
}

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

/// The colour for `code`, 38 for the text and 48 for the background, or the terminal's own.
fn sgr(out: &mut String, code: u8, color: Option<Rgb>) {
    let _ = match color {
        Some([r, g, b]) => write!(out, "\x1b[{code};2;{r};{g};{b}m"),
        None => write!(out, "\x1b[{}m", code + 1),
    };
}

impl Cells {
    /// The lines of the frame, each as wide as the surface. `picker` finds the glyphs of images.
    pub fn lines_with(&self, picker: &mut Picker) -> Vec<String> {
        (0..self.height).map(|y| self.line(y, picker)).collect()
    }

    /// The lines with the glyphs that every terminal has.
    pub fn lines(&self) -> Vec<String> {
        self.lines_with(&mut Picker::default())
    }

    /// The lines of the frame as runs of cells, without their links.
    pub fn runs_with(&self, picker: &mut Picker) -> Vec<Vec<Run>> {
        let line = |cells: &[Cell]| {
            let mut runs: Vec<Run> = Vec::new();
            for cell in cells {
                let (text, color, background) = match &cell.shown {
                    Shown::Rest => continue,
                    Shown::Picture(parts) => {
                        let picked = picker.pick(parts.get(), cell.ground);
                        (picked.glyph.into(), picked.color, picked.background)
                    }
                    Shown::Glyph { text, color, .. } => (text.to_string(), *color, cell.ground),
                    Shown::Nothing => (" ".into(), None, cell.ground),
                };
                match runs.last_mut() {
                    // The colour of a space is not seen.
                    Some(run)
                        if run.background == background && (text == " " || run.color == color) =>
                    {
                        run.text.push_str(&text);
                    }
                    _ => runs.push(Run {
                        text,
                        color,
                        background,
                    }),
                }
            }
            runs
        };
        self.cells.chunks(self.width.max(1)).map(line).collect()
    }

    fn line(&self, y: usize, picker: &mut Picker) -> String {
        let mut out = String::with_capacity(self.width * 2);
        let mut pen = Pen::default();
        for cell in &self.cells[y * self.width..(y + 1) * self.width] {
            if cell.shown == Shown::Rest {
                continue;
            }
            pen.set_link(&mut out, cell.link.as_ref());
            match &cell.shown {
                Shown::Picture(parts) => {
                    let picked = picker.pick(parts.get(), cell.ground);
                    pen.set_background(&mut out, picked.background);
                    if picked.glyph != ' ' {
                        pen.set_color(&mut out, picked.color);
                    }
                    out.push(picked.glyph);
                }
                Shown::Glyph { text, color, .. } => {
                    pen.set_background(&mut out, cell.ground);
                    pen.set_color(&mut out, *color);
                    out.push_str(text);
                }
                Shown::Nothing | Shown::Rest => {
                    pen.set_background(&mut out, cell.ground);
                    out.push(' ');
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
