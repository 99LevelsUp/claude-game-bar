//! Which glyph, in which two colours, comes closest to the picture of one cell.
//!
//! A cell can show two colours, one where its glyph is and one around it. No terminal does more.
//!
//! Where all colours are known, the two parts that differ most split the cell, each part going to
//! the nearer of them. The six shapes nearest to that split are scored by the error of the
//! colours, each side in its mean colour. Keeping to shapes of the cell's own split draws cleaner
//! outlines than scoring every shape, which chases colours with stray diagonals.
//!
//! Where parts are clear and nobody knows what lies beneath, only the glyph has a colour: around it
//! is the terminal's background, which cannot be written as the colour of a glyph. The outline comes
//! first there: colours decide only between shapes that fit the opaque parts equally well.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::shapes::Shapes;
use super::tile::MAX_CELLS;
use crate::cells::{Rgb, Rgba};
use crate::glyph_sets::GlyphSets;

/// The parts of a cell on each side.
pub const SIDE: usize = 8;
/// The parts of a cell, row by row.
pub const PARTS: usize = SIDE * SIDE;
/// The colours of a cell's parts.
pub type Picture = [Rgba; PARTS];

/// How many shapes are scored.
const SHORTLIST: usize = 6;
/// The most cells of one generation that are remembered: those of the largest tile, or a picture
/// that stands still would be picked anew in every frame.
const REMEMBERED: usize = MAX_CELLS;

/// What a cell shows. A colour is None where the terminal's own is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub glyph: char,
    pub color: Option<Rgb>,
    pub background: Option<Rgb>,
}

impl Picked {
    /// One colour all over.
    fn plain(background: Option<Rgb>) -> Picked {
        Picked {
            glyph: ' ',
            color: None,
            background,
        }
    }
}

/// The colours of some parts, added up.
#[derive(Clone, Copy, Default)]
struct Sum {
    count: i64,
    rgb: [i64; 3],
    squares: i64,
}

impl Sum {
    fn of(colors: &[Rgb; PARTS], mask: u64) -> Sum {
        let mut sum = Sum::default();
        let mut rest = mask;
        while rest != 0 {
            let color = colors[rest.trailing_zeros() as usize].map(i64::from);
            for (all, c) in sum.rgb.iter_mut().zip(color) {
                *all += c;
                sum.squares += c * c;
            }
            sum.count += 1;
            rest &= rest - 1;
        }
        sum
    }

    fn without(self, part: Sum) -> Sum {
        Sum {
            count: self.count - part.count,
            rgb: [0, 1, 2].map(|i| self.rgb[i] - part.rgb[i]),
            squares: self.squares - part.squares,
        }
    }

    fn mean(self) -> Option<Rgb> {
        let mean = |all: i64| ((all + self.count / 2) / self.count) as u8;
        (self.count > 0).then(|| self.rgb.map(mean))
    }

    /// The squared distances of the colours from their mean.
    fn error(self) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let of_mean: i64 = self.rgb.iter().map(|c| c * c).sum();
        self.squares as f64 - of_mean as f64 / self.count as f64
    }
}

/// The smallest of what `all` gives with its place, at most six, by size and then by place.
fn smallest(all: impl Iterator<Item = u32>) -> impl Iterator<Item = usize> {
    let mut best = [(u32::MAX, usize::MAX); SHORTLIST];
    for new in all.zip(0..) {
        if new < best[SHORTLIST - 1] {
            let at = best.partition_point(|old| *old < new);
            best[at..].rotate_right(1);
            best[at] = new;
        }
    }
    best.into_iter()
        .map(|(_, at)| at)
        .take_while(|at| *at != usize::MAX)
}

fn distance(a: Rgb, b: Rgb) -> i32 {
    let square = |i: usize| (i32::from(a[i]) - i32::from(b[i])).pow(2);
    square(0) + square(1) + square(2)
}

/// The parts that are nearer to the one than to the other of the two that differ most; None when
/// all have one colour.
fn split(colors: &[Rgb; PARTS]) -> Option<u64> {
    let ends = |channel: usize| {
        let of = |i: &usize| colors[*i][channel];
        let low = (0..PARTS).min_by_key(of).unwrap_or_default();
        let high = (0..PARTS).max_by_key(of).unwrap_or_default();
        (of(&high) - of(&low), low, high)
    };
    // The first of the channels that vary most.
    let (range, low, high) = [2, 1, 0].map(ends).into_iter().max_by_key(|e| e.0)?;
    let is_high = |i: &usize| {
        let color = colors[*i];
        distance(color, colors[low]) > distance(color, colors[high])
    };
    let mask = (0..PARTS).filter(is_high).fold(0, |mask, i| mask | 1 << i);
    (range > 0).then_some(mask)
}

fn pick_known(colors: &[Rgb; PARTS], shapes: &Shapes) -> Picked {
    let all = Sum::of(colors, !0);
    let mut best = (all.error(), Picked::plain(all.mean()));
    let Some(split) = split(colors) else {
        return best.1;
    };
    let either = shapes.either();
    let far = either.iter().map(|shape| {
        let apart = (shape.mask ^ split).count_ones();
        apart.min(PARTS as u32 - apart)
    });
    for at in smallest(far) {
        let shape = &either[at];
        let inside = Sum::of(colors, shape.mask);
        let around = all.without(inside);
        let error = inside.error() + around.error();
        if error < best.0 {
            let picked = Picked {
                glyph: shape.glyph,
                color: inside.mean(),
                background: around.mean(),
            };
            best = (error, picked);
        }
    }
    best.1
}

/// The shape that leaves the fewest parts wrongly painted or bare, and of those the one whose parts
/// differ least from their mean.
fn pick_outline(colors: &[Rgb; PARTS], opaque: u64, shapes: &Shapes) -> Picked {
    let misplaced = |mask: u64| (mask ^ opaque).count_ones();
    let masks = shapes.all().iter().map(|shape| shape.mask);
    let fewest = masks.chain([0, !0]).map(misplaced).min();
    let is_nearest = |mask: u64| Some(misplaced(mask)) == fewest;
    if is_nearest(0) {
        return Picked::plain(None);
    }
    let mut best = (f64::INFINITY, Picked::plain(None));
    if is_nearest(!0) {
        let all = Sum::of(colors, opaque);
        best = (all.error(), Picked::plain(all.mean()));
    }
    for shape in shapes.all().iter().filter(|shape| is_nearest(shape.mask)) {
        let painted = Sum::of(colors, shape.mask & opaque);
        if painted.count > 0 && painted.error() < best.0 {
            let picked = Picked {
                glyph: shape.glyph,
                color: painted.mean(),
                background: None,
            };
            best = (painted.error(), picked);
        }
    }
    best.1
}

/// What comes closest to `picture` over `ground`, None when that is not known.
fn pick(picture: &Picture, ground: Option<Rgb>, shapes: &Shapes) -> Picked {
    let mut opaque = 0;
    let mut colors = [Rgb::default(); PARTS];
    for (i, part) in picture.iter().enumerate() {
        let Rgba([r, g, b, _]) = *part;
        match part.over(ground) {
            Some(color) => colors[i] = color,
            None if part.is_there() => colors[i] = [r, g, b],
            None => continue,
        }
        opaque |= 1 << i;
    }
    match opaque {
        u64::MAX => pick_known(&colors, shapes),
        _ => pick_outline(&colors, opaque, shapes),
    }
}

/// Two hashes, so that two cells are not taken for one.
type Key = [u64; 2];

fn key(picture: &Picture, ground: Option<Rgb>) -> Key {
    let mut bytes = [0; PARTS * 4 + 4];
    for (to, Rgba(from)) in bytes.as_chunks_mut().0.iter_mut().zip(picture) {
        *to = *from;
    }
    if let Some([r, g, b]) = ground {
        bytes[PARTS * 4..].copy_from_slice(&[r, g, b, 1]);
    }
    [0u8, 1].map(|seed| {
        let mut hasher = DefaultHasher::new();
        (seed, &bytes[..]).hash(&mut hasher);
        hasher.finish()
    })
}

/// Picks glyphs of the sets that may be drawn, and remembers what it picked last.
#[derive(Default)]
pub struct Picker {
    shapes: Shapes,
    /// What was asked for lately, and what was before that.
    recent: HashMap<Key, Picked>,
    older: HashMap<Key, Picked>,
}

impl Picker {
    /// Draws only with `sets` from now on.
    pub fn use_sets(&mut self, sets: GlyphSets) {
        if self.shapes.sets() != sets {
            self.shapes = Shapes::of(sets);
            self.recent.clear();
            self.older.clear();
        }
    }

    /// What comes closest to `picture` over `ground`, None when that is not known.
    pub fn pick(&mut self, picture: &Picture, ground: Option<Rgb>) -> Picked {
        let key = key(picture, ground);
        if let Some(picked) = self.recent.get(&key) {
            return *picked;
        }
        let old = self.older.get(&key).copied();
        let picked = old.unwrap_or_else(|| pick(picture, ground, &self.shapes));
        if self.recent.len() >= REMEMBERED {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(key, picked);
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::super::decode::header;
    use super::super::tile::{Job, convert, fit};
    use super::*;

    const RED: Rgba = Rgba([200, 0, 0, 255]);
    const BLUE: Rgba = Rgba([0, 0, 200, 255]);
    const CLEAR: Rgba = Rgba::TRANSPARENT;

    fn shapes(list: &str) -> Shapes {
        Shapes::of(GlyphSets::named(list).unwrap())
    }

    /// A picture of what `of` gives for each column and row.
    fn picture(of: impl Fn(usize, usize) -> Rgba) -> Picture {
        std::array::from_fn(|i| of(i % 8, i / 8))
    }

    fn picked(glyph: char, color: Option<Rgba>, background: Option<Rgba>) -> Picked {
        let rgb = |Rgba([r, g, b, _])| [r, g, b];
        Picked {
            glyph,
            color: color.map(rgb),
            background: background.map(rgb),
        }
    }

    #[test]
    fn two_known_colours_are_drawn_as_they_are() {
        let halves = picture(|_, y| if y < 4 { RED } else { BLUE });
        let eighth = picture(|x, _| if x < 3 { RED } else { BLUE });
        for ground in [None, Some([9, 9, 9])] {
            let is = pick(&halves, ground, &shapes("half"));
            assert_eq!(is, picked('▀', Some(RED), Some(BLUE)));
            let is = pick(&eighth, ground, &shapes("half eighths"));
            assert_eq!(is, picked('▍', Some(RED), Some(BLUE)));
            // With the colours swapped, the shape that is there does for its opposite.
            let is = pick(&eighth.map(swap), ground, &shapes("eighths"));
            assert_eq!(is, picked('▍', Some(BLUE), Some(RED)));
            let right = picture(|x, _| if x < 5 { RED } else { BLUE });
            let is = pick(&right, ground, &shapes("eighths"));
            assert_eq!(is, picked('▋', Some(RED), Some(BLUE)));
            let is = pick(&[RED; PARTS], ground, &shapes("half"));
            assert_eq!(is, picked(' ', None, Some(RED)));
        }
        // Of two that are equally close it is the first.
        let corner = picture(|x, y| if x < 4 && y < 4 { RED } else { BLUE });
        let is = pick(&corner, None, &shapes("half"));
        assert_eq!((is.glyph, is.background), ('▀', Some([0, 0, 200])));
    }

    fn swap(color: Rgba) -> Rgba {
        if color == RED { BLUE } else { RED }
    }

    #[test]
    fn what_is_clear_stays_clear_over_an_unknown_ground() {
        let upper = picture(|_, y| if y < 4 { RED } else { CLEAR });
        let lower = picture(|_, y| if y < 4 { CLEAR } else { RED });
        let is = pick(&upper, None, &shapes("half"));
        assert_eq!(is, picked('▀', Some(RED), None));
        let is = pick(&lower, None, &shapes("half"));
        assert_eq!(is, picked('▄', Some(RED), None));
        // There is no block for the upper quarter among the eighths, and no colour for the
        // terminal's background that a lower one could be drawn in.
        let quarter = picture(|_, y| if y < 2 { RED } else { CLEAR });
        let is = pick(&quarter, None, &shapes("eighths"));
        assert_eq!(is, picked(' ', None, None));
        // Half a block would be as far from it as nothing at all.
        let is = pick(&quarter, None, &shapes("half"));
        assert_eq!(is, picked(' ', None, None));
        // What is painted and should be clear has no part in the colour.
        let some = picture(|_, y| if y < 3 { RED } else { CLEAR });
        let is = pick(&some, None, &shapes("half"));
        assert_eq!(is, picked('▀', Some(RED), None));
        let most = picture(|_, y| if y < 6 { RED } else { CLEAR });
        let is = pick(&most, None, &shapes("eighths"));
        assert_eq!(is, picked(' ', None, Some(RED)));
        assert_eq!(
            pick(&[CLEAR; PARTS], None, &shapes("half")),
            Picked::plain(None)
        );
        // Over a known one it is just another colour.
        let is = pick(&quarter, Some([0, 0, 200]), &shapes("eighths"));
        assert_eq!(is, picked('▆', Some(BLUE), Some(RED)));
    }

    #[test]
    fn a_part_is_there_over_an_unknown_ground_from_half_its_opacity() {
        let faint = |alpha| [Rgba([200, 0, 0, alpha]); PARTS];
        let all = shapes("half");
        assert_eq!(pick(&faint(127), None, &all), Picked::plain(None));
        assert_eq!(pick(&faint(128), None, &all), picked(' ', None, Some(RED)));
        let mixed = pick(&faint(128), Some([0; 3]), &all);
        assert_eq!(mixed, Picked::plain(Some([100, 0, 0])));
    }

    #[test]
    fn an_outline_counts_more_than_colours() {
        // Half of the opaque side is of another colour, and a quadrant would fit one of them.
        let two = |x, y| match (x < 4, y < 4) {
            (false, _) => CLEAR,
            (true, true) => Rgba([255; 4]),
            (true, false) => Rgba([0, 0, 0, 255]),
        };
        let is = pick(&picture(two), None, &shapes("quadrant half"));
        assert_eq!((is.glyph, is.background), ('▌', None));
        assert_eq!(is.color, Some([128; 3]));
    }

    #[test]
    fn a_terminal_without_blocks_shows_one_colour_per_cell() {
        let none = shapes("box emoji");
        let halves = picture(|_, y| if y < 4 { RED } else { BLUE });
        assert_eq!(
            pick(&halves, None, &none),
            Picked::plain(Some([100, 0, 100]))
        );
        let of = |rows| picture(move |_, y| if y < rows { RED } else { CLEAR });
        assert_eq!(pick(&of(3), None, &none), Picked::plain(None));
        assert_eq!(pick(&of(5), None, &none), picked(' ', None, Some(RED)));
    }

    #[test]
    fn what_was_picked_is_remembered_for_the_same_cell_and_sets_only() {
        let mut picker = Picker::default();
        let left = picture(|x, y| if x < 4 && y < 4 { RED } else { CLEAR });
        let first = picker.pick(&left, Some([0, 0, 200]));
        assert_eq!(picker.recent.len(), 1);
        // What is remembered is given back, of this generation and of the one before.
        let marked = Picked::plain(Some([1, 2, 3]));
        *picker.recent.values_mut().next().unwrap() = marked;
        assert_eq!(picker.pick(&left, Some([0, 0, 200])), marked);
        picker.older = std::mem::take(&mut picker.recent);
        assert_eq!(picker.pick(&left, Some([0, 0, 200])), marked);
        assert_eq!(picker.recent.len(), 1);
        assert_ne!(picker.pick(&left, None), first);
        let black = picker.pick(&left, Some([0; 3]));
        assert_ne!(picker.pick(&left, None), black);
        for n in 0..3 * REMEMBERED {
            let [_, _, a, b] = (n as u32).to_be_bytes();
            picker.pick(&[Rgba([a, b, 0, 255]); PARTS], None);
        }
        assert!(picker.recent.len() + picker.older.len() <= 2 * REMEMBERED);
        // The largest tile there is stands still without any work.
        let tile = |n: usize| {
            let color = Rgba([n as u8, (n >> 8) as u8, 9, 255]);
            picture(|x, _| if x < 4 { color } else { BLUE })
        };
        let mut still = Picker::default();
        for _ in 0..2 {
            for n in 0..MAX_CELLS {
                still.pick(&tile(n), None);
            }
            assert_eq!((still.recent.len(), still.older.len()), (MAX_CELLS, 0));
        }
        picker.use_sets(GlyphSets::named("quadrant").unwrap());
        assert!(picker.recent.is_empty());
        let is = picker.pick(&left, Some([0, 0, 200]));
        assert_eq!(is, picked('▘', Some(RED), Some(BLUE)));
    }

    /// The cells of a mugshot at a height, as opaque colours over `ground`.
    fn cells(file: &[u8], rows: usize, ground: Rgb) -> Vec<[Rgb; PARTS]> {
        let image = header(file).unwrap();
        let canvas = (image.width, image.height);
        let job = Job {
            path: String::new(),
            sheet: None,
            canvas,
            cells: fit(canvas, (200, rows)),
        };
        let tile = convert(file, &job).unwrap();
        let (columns, rows) = tile.size();
        let all = (0..rows).flat_map(|y| (0..columns).map(move |x| [x, y]));
        all.map(|at| tile[at].map(|part| part.over(Some(ground)).unwrap()))
            .collect()
    }

    /// How far a cell is from its target.
    fn error(target: &[Rgb; PARTS], mask: u64, color: Option<Rgb>, ground: Option<Rgb>) -> i64 {
        let drawn = |i: usize| if mask >> i & 1 == 1 { color } else { ground };
        (0..PARTS)
            .map(|i| i64::from(distance(target[i], drawn(i).unwrap())))
            .sum()
    }

    /// The errors are those of the converter of 3.x for the same targets and shapes, summed over all
    /// mugshots, at each height.
    #[test]
    fn mugshots_come_out_no_worse_than_in_3x() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mugshot");
        let files = std::fs::read_dir(dir).unwrap();
        let files: Vec<Vec<u8>> = files
            .map(|f| std::fs::read(f.unwrap().path()).unwrap())
            .collect();
        assert_eq!(files.len(), 42);
        let ground = [24, 32, 72];
        for (sets, was) in [
            ("half", [104_103_890, 172_107_064, 277_725_211]),
            ("half quadrant", [92_013_720, 159_041_866, 268_692_229]),
            (
                "half quadrant sextant",
                [79_968_984, 129_459_284, 232_114_613],
            ),
            (
                "half quadrant sextant wedge",
                [73_688_647, 120_850_676, 218_023_321],
            ),
            (
                "half quadrant sextant wedge octant",
                [65_090_845, 110_781_620, 210_537_672],
            ),
        ] {
            let shapes = shapes(sets);
            let error_at = |rows| -> i64 {
                let targets = files.iter().flat_map(|file| cells(file, rows, ground));
                targets
                    .map(|target| {
                        let new = pick(&target.map(Rgba::opaque), None, &shapes);
                        let mask = shapes.all().iter().find(|s| s.glyph == new.glyph);
                        let mask = mask.map_or(0, |s| s.mask);
                        error(&target, mask, new.color, new.background)
                    })
                    .sum()
            };
            let is = [3, 5, 16].map(error_at);
            for (is, was) in is.into_iter().zip(was) {
                assert!(is <= was + was / 1000, "{sets}: {is}, was {was}");
            }
            let (is, was): (i64, i64) = (is.iter().sum(), was.iter().sum());
            assert!(is <= was, "{sets}: {is}, was {was}");
        }
    }
}
