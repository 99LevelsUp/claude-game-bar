//! How the layers of one cell mix.
//!
//! A cell has a ground and over it at most one thing: a letter or a picture. Shapes (blocks,
//! quadrants and the like) in a known colour are pictures; every other glyph, and a shape in the
//! terminal's own colour, counts as a letter.
//!
//! - A colour laid over a cell mixes with all that is there. An opaque one hides it.
//! - A picture over a picture mixes part by part. The parts keep their opacity until the glyph is
//!   picked, so faint layers add up over any ground.
//! - A letter is always shown whole. A picture beneath it becomes its mean colour. A shape over a
//!   letter takes its place, and so does an image that covers at least half of the cell; one that
//!   covers less only tints the ground.
//! - Where there is no picture, a colour that is partly transparent counts as transparent over a
//!   ground that is not known; a glyph in a transparent colour is not there.

use std::rc::Rc;

use super::{Cell, Cells, Ink, Link, Parts, REPLACED, Rgb, Rgba, Shown, printable};
use crate::raster::pick::{PARTS, Picture};
use crate::raster::shapes::shape;
use crate::raster::tile::Tile;
use crate::text::{glyphs, rides};

/// The parts that are at least half of a cell.
const HALF: usize = PARTS / 2;

impl Rgba {
    /// This colour laid over `beneath`; None when what results is not known.
    pub(crate) fn over(self, beneath: Option<Rgb>) -> Option<Rgb> {
        if self.is_opaque() {
            let Rgba([top @ .., _]) = self;
            return Some(top);
        }
        let Rgba([mixed @ .., _]) = self.mixed(Rgba::opaque(beneath?));
        Some(mixed)
    }

    /// This colour laid over one that may be transparent too.
    fn mixed(self, Rgba(beneath): Rgba) -> Rgba {
        let (top, beneath) = (self.0.map(u32::from), beneath.map(u32::from));
        let above = top[3] * 255;
        let below = beneath[3] * (255 - top[3]);
        let all = above + below;
        if all == 0 {
            return Rgba::TRANSPARENT;
        }
        let [r, g, b] = [0, 1, 2].map(|i| (top[i] * above + beneath[i] * below + all / 2) / all);
        Rgba([r, g, b, (all + 127) / 255].map(|v| v as u8))
    }

    fn is_opaque(self) -> bool {
        self.0[3] == 255
    }

    fn is_clear(self) -> bool {
        self.0[3] == 0
    }

    /// Whether it counts as there when nobody knows what lies beneath.
    pub(crate) fn is_there(self) -> bool {
        self.0[3] >= 128
    }
}

/// The mean of `colors`, each counted by its opacity.
fn mean(colors: &[Rgba]) -> Rgba {
    let mut sum = [0; 4];
    for Rgba(color) in colors {
        let color = color.map(u32::from);
        for (sum, c) in sum.iter_mut().zip(&color[..3]) {
            *sum += c * color[3];
        }
        sum[3] += color[3];
    }
    let [r, g, b, alpha] = sum;
    if alpha == 0 {
        return Rgba::TRANSPARENT;
    }
    let count = colors.len() as u32;
    let [r, g, b] = [r, g, b].map(|c| (c + alpha / 2) / alpha);
    Rgba([r, g, b, (alpha + count / 2) / count].map(|v| v as u8))
}

fn covers_half(picture: &Picture) -> bool {
    picture.iter().filter(|part| part.is_there()).count() >= HALF
}

impl Parts {
    pub(super) fn get(&self) -> &Picture {
        match self {
            Parts::Tile(tile, [x, y]) => &tile[[usize::from(*x), usize::from(*y)]],
            Parts::Own(parts) => parts,
        }
    }
}

impl Cell {
    /// The parts that a picture takes here; None where there is none.
    fn mask(&self) -> Option<u64> {
        match &self.shown {
            Shown::Picture(_) => Some(!0),
            Shown::Glyph {
                text,
                color: Some(_),
                ..
            } => shape(text),
            _ => None,
        }
    }

    /// The colour a letter drawn next would lie on; None when it is not known.
    fn beneath_a_letter(&self) -> Option<Rgb> {
        let Shown::Picture(parts) = &self.shown else {
            return self.ground;
        };
        let parts = parts.get();
        if self.ground.is_some() {
            return mean(parts).over(self.ground);
        }
        let there = parts.iter().filter(|part| part.is_there());
        let there: Vec<Rgba> = there
            .map(|Rgba([r, g, b, _])| Rgba::opaque([*r, *g, *b]))
            .collect();
        let Rgba([r, g, b, _]) = mean(&there);
        (there.len() >= HALF).then_some([r, g, b])
    }

    /// Mixes `of` each part over the picture or the shape that is there.
    fn mix(&mut self, of: impl Fn(usize) -> Rgba) {
        let mut parts = match std::mem::take(&mut self.shown) {
            Shown::Picture(Parts::Own(parts)) => parts,
            Shown::Picture(parts) => Box::new(*parts.get()),
            Shown::Glyph { text, color, .. } => {
                let mask = shape(&text).unwrap_or(0);
                let color = color.map_or(Rgba::TRANSPARENT, Rgba::opaque);
                Box::new(masked(mask, color))
            }
            _ => Box::new([Rgba::TRANSPARENT; PARTS]),
        };
        for (i, part) in parts.iter_mut().enumerate() {
            *part = of(i).mixed(*part);
        }
        self.shown = Shown::Picture(Parts::Own(parts));
    }

    /// Links the cell as what was drawn last is, unless that is small and has no link.
    fn relink(&mut self, link: Option<&Link>, covers_half: bool) {
        if link.is_some() || covers_half {
            self.link = link.cloned();
        }
    }
}

/// `color` in the parts `mask`.
fn masked(mask: u64, color: Rgba) -> Picture {
    std::array::from_fn(|i| match mask >> i & 1 {
        1 => color,
        _ => Rgba::TRANSPARENT,
    })
}

impl Cells {
    /// Lays `color` over the cells of the rectangle at `x`, `y`.
    pub fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Rgba) {
        for y in self.visible(y..y.saturating_add(height)) {
            for x in x..self.width.min(x.saturating_add(width)) {
                if let Some(i) = self.index(x, y) {
                    self.lay(i, color);
                }
            }
        }
    }

    fn lay(&mut self, i: usize, color: Rgba) {
        if color.is_opaque() {
            self.erase(i);
        }
        let cell = &mut self.cells[i];
        match &mut cell.shown {
            // The ground shows through the parts, so it is not tinted once more.
            Shown::Picture(_) if color.is_clear() => return,
            Shown::Picture(_) => return cell.mix(|_| color),
            Shown::Glyph { color: ink, .. } if ink.is_some() => *ink = color.over(*ink),
            _ => {}
        }
        cell.ground = color.over(cell.ground);
    }

    /// Writes one line of `text` from `x`, `y` to the right and returns the columns it takes. A
    /// character that could steer the terminal is replaced; a wide glyph that only half fits is
    /// left out.
    pub fn draw(&mut self, x: usize, y: usize, text: &str, ink: &Ink) -> usize {
        let mut drawn = 0;
        for (glyph, width) in glyphs(&printable(text, self.joined)) {
            // With nothing to ride on here it would join the cell before.
            let (glyph, width) = if glyph.starts_with(rides) {
                (REPLACED, 1)
            } else {
                (glyph, width)
            };
            self.draw_glyph(x.saturating_add(drawn), y, glyph, width, ink);
            drawn += width;
        }
        drawn
    }

    fn draw_glyph(&mut self, x: usize, y: usize, glyph: &str, width: usize, ink: &Ink) {
        let end = x.saturating_add(width);
        for x in x..end {
            if let Some(i) = self.index(x, y) {
                self.lay(i, ink.background);
            }
        }
        let Some(i) = self.index(x, y) else {
            return;
        };
        let is_blank = glyph.trim().is_empty() || end > self.width;
        if !is_blank
            && let (Some(color), Some(mask)) = (ink.color, shape(glyph))
            && let Some(beneath) = self.cells[i].mask()
            && !(color.is_opaque() && beneath & !mask == 0)
        {
            self.paint(i, mask, color, ink.link.as_ref());
            return;
        }
        let ground = self.cells[i].beneath_a_letter();
        let color = ink.color.map(|c| c.over(ground));
        if is_blank || color == Some(None) || ink.color.is_some_and(Rgba::is_clear) {
            if self.cells[i].shown == Shown::Nothing {
                self.cells[i].link.clone_from(&ink.link);
            }
            return;
        }
        for i in i..i + width {
            let ground = self.cells[i].beneath_a_letter();
            self.erase(i);
            self.cells[i] = Cell {
                ground,
                shown: Shown::Rest,
                link: ink.link.clone(),
            };
        }
        self.cells[i].shown = Shown::Glyph {
            text: glyph.into(),
            is_wide: width > 1,
            color: color.flatten(),
        };
    }

    /// Mixes `color` into the parts `mask` of the picture of cell `i`.
    fn paint(&mut self, i: usize, mask: u64, color: Rgba, link: Option<&Link>) {
        if color.is_clear() {
            return;
        }
        let painted = masked(mask, color);
        let cell = &mut self.cells[i];
        cell.mix(|i| painted[i]);
        cell.relink(link, mask.count_ones() as usize >= HALF);
    }

    /// Draws the cell at `x`, `y` in the colour of `ink` but for the shape `text`. False when that
    /// cannot be drawn: over a ground that is not known no glyph has its opposite.
    pub fn draw_around(&mut self, x: usize, y: usize, text: &str, ink: &Ink) -> bool {
        let Some(i) = self.index(x, y) else {
            return true;
        };
        let (Some(color), Some(mask)) = (ink.color, shape(text)) else {
            return false;
        };
        if self.cells[i].mask().is_some() {
            self.paint(i, !mask, color, ink.link.as_ref());
            return true;
        }
        let Some(ground) = self.cells[i].ground else {
            return false;
        };
        let ink = Ink {
            color: Some(Rgba::opaque(ground)),
            background: Rgba::opaque(color.over(Some(ground)).unwrap_or(ground)),
            link: ink.link.clone(),
        };
        self.draw(x, y, text, &ink);
        true
    }

    /// Draws `tile` in the middle of the rectangle at `x`, `y`, cut where it is larger.
    pub fn draw_tile(
        &mut self,
        [x, y]: [usize; 2],
        [width, height]: [usize; 2],
        tile: &Rc<Tile>,
        link: Option<&Link>,
    ) {
        let (columns, rows) = tile.size();
        // What is left out before the first cell, or the room before the image.
        let start = |room: usize, size: usize| {
            let cut = size.saturating_sub(room) / 2;
            (cut, room.saturating_sub(size) / 2, size.min(room))
        };
        let ((left, before, columns), (top, above, rows)) =
            (start(width, columns), start(height, rows));
        let (x, y) = (x + before, y + above);
        for at in self.visible(y..y + rows) {
            let of = |column| [left + column, top + at - y];
            // A wide letter goes whole, before its first cell is mixed with the image.
            for column in 0..columns {
                if let Some(i) = self.index(x + column, at)
                    && self.has_letter(i)
                    && covers_half(&tile[of(column)])
                {
                    self.erase(i);
                }
            }
            for column in 0..columns {
                if let Some(i) = self.index(x + column, at) {
                    self.lay_tile(i, tile, of(column), link);
                }
            }
        }
    }

    fn has_letter(&self, i: usize) -> bool {
        match self.cells[i].shown {
            Shown::Nothing => false,
            Shown::Rest => true,
            _ => self.cells[i].mask().is_none(),
        }
    }

    /// Lays the cell `at` of `tile` over cell `i`, which has no letter that the tile hides.
    fn lay_tile(&mut self, i: usize, tile: &Rc<Tile>, at: [usize; 2], link: Option<&Link>) {
        let picture = &tile[at];
        if picture.iter().all(|part| part.is_clear()) {
            return;
        }
        if self.has_letter(i) {
            let cell = &mut self.cells[i];
            cell.ground = mean(picture).over(cell.ground);
            return;
        }
        if picture.iter().all(|part| part.is_opaque()) {
            self.erase(i);
        }
        let cell = &mut self.cells[i];
        if cell.shown == Shown::Nothing {
            cell.shown = Shown::Picture(Parts::Tile(tile.clone(), at.map(|v| v as u16)));
        } else {
            cell.mix(|i| picture[i]);
        }
        cell.relink(link, covers_half(picture));
    }

    /// Takes what cell `i` shows away whole, with the other cell of a wide glyph.
    pub(super) fn erase(&mut self, i: usize) {
        let other = match self.cells[i].shown {
            Shown::Glyph { is_wide: true, .. } => Some(i + 1),
            Shown::Rest => Some(i - 1),
            _ => None,
        };
        for i in [Some(i), other].into_iter().flatten() {
            self.cells[i].shown = Shown::Nothing;
            self.cells[i].link = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::View;
    use super::*;
    use crate::raster::pick::Picker;

    const RED: Rgba = Rgba::opaque([200, 0, 0]);
    const BLUE: Rgba = Rgba::opaque([0, 0, 200]);
    const CLEAR: Rgba = Rgba::TRANSPARENT;
    const FAINT: Rgba = Rgba([0, 200, 0, 51]);

    fn faint(Rgba([r, g, b, _]): Rgba, alpha: u8) -> Rgba {
        Rgba([r, g, b, alpha])
    }

    fn ink(color: Rgba) -> Ink {
        Ink {
            color: Some(color),
            ..Ink::default()
        }
    }

    fn linked(url: &str) -> Ink {
        Ink {
            link: Link::new(url),
            ..ink(RED)
        }
    }

    /// An image of one cell with `of` each column and row.
    fn tile(of: impl Fn(usize, usize) -> Rgba) -> Rc<Tile> {
        let cell = std::array::from_fn(|i| of(i % 8, i / 8));
        Rc::new(Tile::of(1, vec![cell]))
    }

    /// An image of one cell with `color` in its first `rows` of 8.
    fn upper(rows: usize, color: Rgba) -> Rc<Tile> {
        tile(|_, y| if y < rows { color } else { CLEAR })
    }

    fn put(cells: &mut Cells, x: usize, tile: &Rc<Tile>) {
        cells.draw_tile([x, 0], [1, 1], tile, None);
    }

    fn one(draw: impl FnOnce(&mut Cells)) -> Cells {
        let mut cells = Cells::new(1, 1);
        draw(&mut cells);
        cells
    }

    fn parts(cells: &Cells) -> Picture {
        match &cells.cells[0].shown {
            Shown::Picture(parts) => *parts.get(),
            other => panic!("{other:?}"),
        }
    }

    /// The glyph of the first cell with its colours.
    fn seen(cells: &Cells) -> (String, Option<Rgb>, Option<Rgb>) {
        match &cells.cells[0].shown {
            Shown::Picture(parts) => {
                let is = Picker::default().pick(parts.get(), cells.cells[0].ground);
                (is.glyph.into(), is.color, is.background)
            }
            Shown::Glyph { text, color, .. } => (text.to_string(), *color, cells.cells[0].ground),
            _ => (String::new(), None, cells.cells[0].ground),
        }
    }

    const RED_RGB: Option<Rgb> = Some([200, 0, 0]);
    const BLUE_RGB: Option<Rgb> = Some([0, 0, 200]);

    #[test]
    fn faint_layers_add_up_over_any_ground() {
        let half = faint(RED, 128);
        for ground in [None, Some(BLUE)] {
            let cells = one(|c| {
                if let Some(color) = ground {
                    c.fill(0, 0, 1, 1, color);
                }
                put(c, 0, &upper(8, half));
                put(c, 0, &upper(4, half));
            });
            // 128 and half of what is left, 64.
            let is = parts(&cells);
            assert_eq!((is[0], is[63]), (faint(RED, 192), half));
            assert_eq!(cells.cells[0].ground, ground.and(BLUE_RGB));
        }
        // Two colours by hand: a fifth of green over half of red.
        let is = parts(&one(|c| {
            put(c, 0, &upper(8, half));
            put(c, 0, &upper(8, FAINT));
        }));
        let alpha: f64 = 51.0 + 128.0 * 0.8;
        let [r, g] = [200.0 * 128.0 * 0.8 / alpha, 200.0 * 51.0 / alpha].map(|v| v.round() as u8);
        assert_eq!(is[0], Rgba([r, g, 0, alpha.round() as u8]));
    }

    #[test]
    fn a_cell_that_one_image_covers_refers_to_it() {
        let whole = upper(8, RED);
        let cells = one(|c| put(c, 0, &whole));
        assert_eq!(Rc::strong_count(&whole), 2);
        assert_eq!(seen(&cells), (" ".into(), None, RED_RGB));
        // What it hides is not kept.
        let cells = one(|c| {
            c.draw(0, 0, "▀", &ink(BLUE));
            put(c, 0, &upper(4, BLUE));
            put(c, 0, &whole);
        });
        assert_eq!(Rc::strong_count(&whole), 3);
        drop(cells);
        let none = one(|c| {
            c.draw(0, 0, "a", &ink(BLUE));
            put(c, 0, &upper(8, CLEAR));
        });
        assert_eq!(seen(&none), ("a".into(), BLUE_RGB, None));
        assert!(size_of::<Cell>() <= 48);
    }

    #[test]
    fn shapes_and_images_mix_in_both_orders() {
        let left = tile(|x, _| if x < 4 { RED } else { CLEAR });
        let corner = |is: &Picture| [is[0], is[7], is[56], is[63]];
        let over = one(|c| {
            c.draw(0, 0, "▀", &ink(BLUE));
            put(c, 0, &left);
        });
        assert_eq!(corner(&parts(&over)), [RED, BLUE, RED, CLEAR]);
        let under = one(|c| {
            put(c, 0, &left);
            c.draw(0, 0, "▀", &ink(BLUE));
        });
        assert_eq!(corner(&parts(&under)), [BLUE, BLUE, RED, CLEAR]);
        let shapes = one(|c| {
            c.draw(0, 0, "▌", &ink(RED));
            c.draw(0, 0, "▀", &ink(faint(BLUE, 128)));
        });
        let mixed = Rgba::opaque([100, 0, 100]);
        let half = faint(BLUE, 128);
        assert_eq!(corner(&parts(&shapes)), [mixed, half, RED, CLEAR]);
        let around = one(|c| {
            put(c, 0, &left);
            assert!(c.draw_around(0, 0, "▀", &ink(BLUE)));
        });
        assert_eq!(corner(&parts(&around)), [RED, CLEAR, BLUE, BLUE]);
        // One that hides the other stays the glyph it is.
        for (first, then) in [("▀", "▀"), ("▌", "█"), ("▂", "▄")] {
            let cells = one(|c| {
                c.draw(0, 0, first, &ink(RED));
                c.draw(0, 0, then, &ink(BLUE));
            });
            assert_eq!(seen(&cells), (then.into(), BLUE_RGB, None));
        }
        let faint_one = one(|c| {
            c.draw(0, 0, "▌", &ink(RED));
            c.draw(0, 0, "█", &ink(faint(BLUE, 128)));
        });
        assert_eq!(corner(&parts(&faint_one)), [mixed, half, mixed, half]);
        // A clear one is not there.
        let alone = one(|c| _ = c.draw(0, 0, "▌", &ink(RED)));
        let cells = one(|c| {
            c.draw(0, 0, "▌", &ink(RED));
            c.draw(0, 0, "▀", &ink(CLEAR));
        });
        assert_eq!(cells, alone);
    }

    #[test]
    fn the_glyph_of_a_picture_goes_out_in_its_two_colours() {
        let mut c = Cells::new(3, 1);
        c.fill(0, 0, 1, 1, BLUE);
        put(&mut c, 0, &upper(4, RED));
        put(&mut c, 1, &upper(4, RED));
        put(&mut c, 2, &upper(8, BLUE));
        assert_eq!(
            c.lines(),
            ["\x1b[48;2;0;0;200m\x1b[38;2;200;0;0m▀\x1b[49m▀\x1b[48;2;0;0;200m \x1b[0m"]
        );
    }

    #[test]
    fn a_letter_over_a_picture_stands_on_its_mean_colour() {
        let two = tile(|x, _| if x < 4 { RED } else { BLUE });
        let on = |tile: &Rc<Tile>, ground: Option<Rgba>, glyph: &str, ink: &Ink| {
            seen(&one(|c| {
                if let Some(color) = ground {
                    c.fill(0, 0, 1, 1, color);
                }
                put(c, 0, tile);
                c.draw(0, 0, glyph, ink);
            }))
        };
        let a = |ground| ("a".to_owned(), BLUE_RGB, ground);
        assert_eq!(on(&two, None, "a", &ink(BLUE)), a(Some([100, 0, 100])));
        assert_eq!(on(&upper(4, RED), None, "a", &ink(BLUE)), a(RED_RGB));
        assert_eq!(on(&upper(3, RED), None, "a", &ink(BLUE)), a(None));
        // Over a known ground what is clear has the colour of the ground.
        let known = on(&upper(2, RED), Some(BLUE), "a", &ink(BLUE));
        assert_eq!(known, a(Some([50, 0, 150])));
        // A shape in the terminal's own colour is a letter too.
        let own = on(&two, None, "▀", &Ink::default());
        assert_eq!(own, ("▀".into(), None, Some([100, 0, 100])));
        // A faint letter mixes with that colour, and without one the picture stays as it is.
        let mixed = on(&upper(8, RED), None, "a", &ink(faint(BLUE, 128)));
        assert_eq!(mixed, ("a".into(), Some([100, 0, 100]), RED_RGB));
        let sparse = upper(3, RED);
        let gone = one(|c| {
            put(c, 0, &sparse);
            c.draw(0, 0, "a", &ink(faint(BLUE, 128)));
            c.draw(0, 0, " ", &ink(BLUE));
        });
        assert_eq!(parts(&gone), sparse[[0, 0]]);
    }

    #[test]
    fn an_image_over_a_letter_takes_its_place_from_half_a_cell() {
        let over = |tile: &Rc<Tile>| {
            seen(&one(|c| {
                c.fill(0, 0, 1, 1, BLUE);
                c.draw(0, 0, "a", &Ink::default());
                put(c, 0, tile);
            }))
        };
        assert_eq!(over(&upper(4, RED)), ("▀".into(), RED_RGB, BLUE_RGB));
        // A quarter in red tints the ground by a quarter.
        let is = over(&upper(2, RED));
        assert_eq!(is, ("a".into(), None, Some([50, 0, 150])));
        let is = over(&upper(8, faint(RED, 127)));
        assert_eq!(is, ("a".into(), None, Some([100, 0, 100])));
    }

    #[test]
    fn a_wide_letter_goes_whole_or_stays_whole() {
        let link = linked("https://example.com");
        let with = |x: usize, tile: &Rc<Tile>| {
            let mut c = Cells::new(3, 1);
            c.fill(0, 0, 3, 1, BLUE);
            c.draw(0, 0, "漢", &link);
            put(&mut c, x, tile);
            c
        };
        for x in [0, 1] {
            let gone = with(x, &upper(4, RED));
            assert!(matches!(gone.cells[x].shown, Shown::Picture(_)));
            assert_eq!(gone.cells[1 - x].shown, Shown::Nothing);
            assert!(gone.cells.iter().all(|cell| cell.link.is_none()));
            let stays = with(x, &upper(2, RED));
            assert!(matches!(stays.cells[0].shown, Shown::Glyph { .. }));
            assert_eq!(stays.cells[1].shown, Shown::Rest);
            assert!(stays.cells[0].link.is_some() && stays.cells[1].link.is_some());
            assert_eq!(stays.cells[x].ground, Some([50, 0, 150]));
            assert_eq!(stays.cells[1 - x].ground, BLUE_RGB);
        }
        // One image over both its cells of which only one hides it: the other keeps its picture.
        for wide in [0, 1] {
            let cell = |is_whole: bool| -> Picture {
                std::array::from_fn(|i| match is_whole || i < 16 {
                    true => RED,
                    false => CLEAR,
                })
            };
            let both = Rc::new(Tile::of(2, vec![cell(wide == 0), cell(wide == 1)]));
            let mut c = Cells::new(2, 1);
            c.fill(0, 0, 2, 1, BLUE);
            c.draw(0, 0, "漢", &link);
            c.draw_tile([0, 0], [2, 1], &both, None);
            let Shown::Picture(small) = &c.cells[1 - wide].shown else {
                panic!("it is a picture");
            };
            assert_eq!(*small.get(), cell(false));
            assert_eq!(c.cells[1 - wide].ground, BLUE_RGB);
        }
        // Drawn over two images it stands on the first one's colour.
        let mut c = Cells::new(2, 1);
        put(&mut c, 0, &upper(8, RED));
        put(&mut c, 1, &upper(8, BLUE));
        c.draw(0, 0, "漢", &Ink::default());
        assert_eq!(c.lines(), ["\x1b[48;2;200;0;0m漢\x1b[0m"]);
    }

    #[test]
    fn a_colour_over_a_picture_hides_or_tints_it() {
        let hidden = one(|c| {
            c.draw_tile(
                [0, 0],
                [1, 1],
                &upper(4, RED),
                linked("https://a.b").link.as_ref(),
            );
            c.fill(0, 0, 1, 1, BLUE);
        });
        assert_eq!(seen(&hidden), (String::new(), None, BLUE_RGB));
        assert_eq!(hidden.cells[0].link, None);
        for ground in [None, Some(BLUE)] {
            let tinted = one(|c| {
                if let Some(color) = ground {
                    c.fill(0, 0, 1, 1, color);
                }
                put(c, 0, &upper(4, RED));
                c.fill(0, 0, 1, 1, FAINT);
                c.fill(0, 0, 1, 1, CLEAR);
            });
            let is = parts(&tinted);
            assert_eq!((is[0], is[63]), (Rgba::opaque([160, 40, 0]), FAINT));
            // The ground is seen through the tint, not tinted itself.
            assert_eq!(tinted.cells[0].ground, ground.and(BLUE_RGB));
        }
        // A shape is tinted in its colour.
        let shape = one(|c| {
            c.draw(0, 0, "▀", &ink(RED));
            c.fill(0, 0, 1, 1, FAINT);
        });
        assert_eq!(seen(&shape), ("▀".into(), Some([160, 40, 0]), None));
    }

    #[test]
    fn a_link_holds_where_the_image_covers() {
        let of = |cells: &Cells| cells.cells[0].link.as_ref().map(|l| l.url().to_owned());
        let a = linked("https://a.b");
        let b = linked("https://c.d");
        let draw = |rows: usize, link: &Ink| {
            of(&one(|c| {
                c.draw(0, 0, "▀", &a);
                c.draw_tile([0, 0], [1, 1], &upper(rows, BLUE), link.link.as_ref());
            }))
        };
        let own = || Some("https://a.b".to_owned());
        assert_eq!(draw(0, &b), own());
        assert_eq!(draw(1, &b), Some("https://c.d".into()));
        assert_eq!(draw(3, &ink(RED)), own());
        assert_eq!(draw(4, &ink(RED)), None);
        let over_an_image = one(|c| {
            put(c, 0, &upper(8, BLUE));
            c.draw(0, 0, "▀", &a);
        });
        assert_eq!(of(&over_an_image), own());
        for (glyph, link) in [("▂", own()), ("▀", None)] {
            let cells = one(|c| {
                c.draw_tile([0, 0], [1, 1], &upper(8, BLUE), a.link.as_ref());
                c.draw(0, 0, glyph, &ink(RED));
            });
            assert_eq!(of(&cells), link, "{glyph}");
        }
    }

    #[test]
    fn an_image_of_another_size_is_cut_in_the_middle_and_seen_through_a_window() {
        // Each cell has a colour of its own.
        let cell = |i: u8| [Rgba::opaque([i, 0, 0]); PARTS];
        let tile = Rc::new(Tile::of(4, (0..12).map(cell).collect()));
        let drawn = |at, size, view: Option<View>| {
            let mut c = Cells::new(6, 3);
            c.look_through(view.as_ref());
            c.draw_tile(at, size, &tile, None);
            let of = |cell: &Cell| match &cell.shown {
                Shown::Picture(parts) => i32::from(parts.get()[0].0[0]),
                _ => -1,
            };
            let all: Vec<i32> = c.cells.iter().map(of).collect();
            all.chunks(6).map(<[i32]>::to_vec).collect::<Vec<_>>()
        };
        let no = [-1; 6];
        assert_eq!(
            drawn([1, 1], [2, 1], None),
            [no, [-1, 5, 6, -1, -1, -1], no]
        );
        let wide = drawn([0, 0], [6, 3], None);
        assert_eq!(wide[0], [-1, 0, 1, 2, 3, -1]);
        assert_eq!(wide[2], [-1, 8, 9, 10, 11, -1]);
        // Past the edges of the surface it is left out.
        assert_eq!(
            drawn([4, 2], [4, 3], None),
            [no, no, [-1, -1, -1, -1, 0, 1]]
        );
        let view = View { up: 1, rows: 0..1 };
        let seen = drawn([0, 0], [4, 3], Some(view));
        assert_eq!(seen, [[4, 5, 6, 7, -1, -1], no, no]);
        let mut none = Cells::new(0, 0);
        none.draw_tile([0, 0], [0, 0], &tile, None);
    }
}
