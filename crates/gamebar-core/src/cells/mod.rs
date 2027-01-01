//! The cells of one surface: what the elements draw into, and the one place their text becomes
//! terminal output.
//!
//! Elements draw bottom to top, a parent before its children: [`Cells::fill`] lays a colour,
//! [`Cells::draw`] writes text and [`Cells::draw_tile`] an image over it ([`compose`] says how the
//! layers of one cell mix), and [`Cells::lines_with`] turns the result into lines ([`emit`]).
//!
//! Nothing drawn can carry a terminal command: a control character in a text is replaced as it is
//! written, and a [`Link`] exists only for an address without one.

mod color;
mod compose;
mod emit;
mod host_cell;

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use crate::raster::pick::Picture;
use crate::raster::tile::Tile;
use crate::text::{JOINER, JoinedEmoji, chain_len, joined_len};

pub use color::{Gradient, Rgb, Rgba};
pub use emit::Run;

/// The address of a hyperlink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link(Rc<str>);

impl Link {
    /// The link to `url`; None unless it is an `https:` or `http:` address with a host and without
    /// control characters and spaces.
    pub fn new(url: &str) -> Option<Link> {
        let (scheme, rest) = url.split_once("://")?;
        let is_web = ["https", "http"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s));
        let is_plain = !url.chars().any(|c| is_unsafe(c) || c.is_whitespace());
        let site = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = site.rsplit('@').next().unwrap_or_default();
        let has_host = !host.is_empty() && !host.starts_with(':');
        (is_web && is_plain && has_host).then(|| Link(url.into()))
    }

    pub fn url(&self) -> &str {
        &self.0
    }
}

/// How a text is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// None for the terminal's own text colour.
    pub color: Option<Rgba>,
    pub background: Rgba,
    pub link: Option<Link>,
}

impl Default for Ink {
    fn default() -> Ink {
        Ink {
            color: None,
            background: Rgba::TRANSPARENT,
            link: None,
        }
    }
}

/// The colours of the parts of a cell, each with its opacity.
#[derive(Clone, Debug, PartialEq)]
enum Parts {
    /// A cell of an image, by its column and row, that nothing is mixed with.
    Tile(Rc<Tile>, [u16; 2]),
    Own(Box<Picture>),
}

/// What a cell shows over its ground.
#[derive(Clone, Debug, Default, PartialEq)]
enum Shown {
    #[default]
    Nothing,
    Glyph {
        text: Box<str>,
        is_wide: bool,
        /// None for the terminal's own text colour.
        color: Option<Rgb>,
    },
    /// The second cell of the wide glyph to its left.
    Rest,
    Picture(Parts),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Cell {
    /// The colour beneath what is shown; None while it is not known.
    ground: Option<Rgb>,
    shown: Shown,
    link: Option<Link>,
}

/// A window that shows some rows of what is drawn into it, moved up by others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub up: usize,
    /// The rows of the surface it is on.
    pub rows: Range<usize>,
}

impl View {
    /// The row of the surface where what is drawn in the row `y` shows.
    pub fn seen(&self, y: usize) -> Option<usize> {
        y.checked_sub(self.up).filter(|y| self.rows.contains(y))
    }

    /// This window in what is drawn into `outer`.
    pub fn inside(self, outer: &View) -> View {
        let start = self.rows.start.saturating_sub(outer.up);
        let end = self.rows.end.saturating_sub(outer.up);
        let start = start.max(outer.rows.start);
        View {
            up: self.up + outer.up,
            rows: start..end.min(outer.rows.end).max(start),
        }
    }

    /// What shows of something with the window `own`, in what is drawn into `outer`.
    pub fn nest(own: Option<View>, outer: Option<&View>) -> Option<View> {
        match (own, outer) {
            (Some(own), Some(outer)) => Some(own.inside(outer)),
            (own, outer) => own.or_else(|| outer.cloned()),
        }
    }
}

/// The cells of a surface, `width` by `height`. What is drawn outside them is left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Cells {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    joined: JoinedEmoji,
    view: Option<View>,
}

impl Cells {
    /// Cells with nothing in them, over a colour that is not known.
    pub fn new(width: usize, height: usize) -> Cells {
        Cells {
            width,
            height,
            cells: vec![Cell::default(); width * height],
            joined: JoinedEmoji::default(),
            view: None,
        }
    }

    /// The cells with the joined emoji of their texts drawn as `joined` says.
    pub fn with_joined_emoji(self, joined: JoinedEmoji) -> Cells {
        Cells { joined, ..self }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Draws through `view` from now on; without one straight onto the surface.
    pub fn look_through(&mut self, view: Option<&View>) {
        self.view = view.cloned();
    }

    /// Those of the rows `rows` that what is drawn there can show in.
    pub fn visible(&self, rows: Range<usize>) -> Range<usize> {
        let (up, seen) = match &self.view {
            Some(view) => (view.up, view.rows.start..view.rows.end.min(self.height)),
            None => (0, 0..self.height),
        };
        let at = |y: usize| (y + up).clamp(rows.start, rows.end);
        at(seen.start)..at(seen.end.max(seen.start))
    }

    /// The cell where what is drawn at `x`, `y` shows.
    fn index(&self, x: usize, y: usize) -> Option<usize> {
        let y = match &self.view {
            Some(view) => view.seen(y)?,
            None => y,
        };
        (x < self.width && y < self.height).then(|| y * self.width + x)
    }
}

/// Stands for a character that must not reach the terminal.
const REPLACED: &str = "\u{fffd}";

/// A character that could steer the terminal: a control character (C0, DEL and C1), or one that
/// breaks the line or turns the direction of the text around it.
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}')
}

/// `text` as it may be drawn: every character that could steer the terminal replaced, and no joiner
/// left but in the emoji that `joined` lets be one. Only this result has the columns that
/// [`crate::text::vlen`] counts for it, so a text is measured after this, not before.
pub fn printable(text: &str, joined: JoinedEmoji) -> Cow<'_, str> {
    if !text.contains(|c| is_unsafe(c) || c == JOINER) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let whole = match joined {
            JoinedEmoji::Together => joined_len(rest),
            JoinedEmoji::Apart => None,
        };
        let (chain, after) = rest.split_at(whole.unwrap_or_else(|| chain_len(rest)));
        if whole.is_some() {
            out.push_str(chain);
        } else {
            for c in chain.chars().filter(|c| *c != JOINER) {
                if is_unsafe(c) {
                    out.push_str(REPLACED);
                } else {
                    out.push(c);
                }
            }
        }
        rest = after;
    }
    out.into()
}
