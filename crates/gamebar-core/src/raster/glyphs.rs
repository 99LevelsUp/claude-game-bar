//! The glyph steps, from half blocks to octants, and each step's glyphs with their masks.
//!
//! Every glyph is described by the polygons it fills inside a unit cell (x right, y down, 0..1),
//! so the same shapes give the 8x8 masks the conversion searches and, at any finer resolution,
//! the render-back used to score a converted image. Glyph classes form a ladder of steps; each
//! step includes every step below it, so a terminal that draws one step draws all lower ones too:
//!
//! - `half`      the four half blocks
//! - `quadrant`  quadrant blocks (2x2)
//! - `sextant`   Symbols for Legacy Computing sextants (2x3)
//! - `wedge`     smooth-mosaic diagonals and centre triangles (U+1FB3C..U+1FB6F)
//! - `octant`    Unicode 16 octants (2x4) and the eighth blocks four octant patterns reuse
//!
//! Space and the full block are allowed at every step. Six octant patterns would reuse
//! characters from U+1CEA0..U+1CEAB or U+1FBE6/7, which few terminals or fonts draw; they are
//! left out, and the search covers those cells with other glyphs. U+1FB9A/B are left out of the
//! wedges because Windows Terminal's built-in glyphs stop at U+1FB94.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::ansi::{sgr_bg, sgr_fg};

/// The glyph steps, poorest first.
pub const STEPS: [&str; 5] = ["half", "quadrant", "sextant", "wedge", "octant"];

/// Sub-pixels per cell side in a mask.
pub const GRID: usize = 8;

/// The index of `step` in [`STEPS`], or -1.
pub fn step_index(step: &str) -> i64 {
    STEPS
        .iter()
        .position(|s| *s == step)
        .map_or(-1, |i| i as i64)
}

/// A point of the unit cell.
pub type Point = [f64; 2];

/// One glyph: its character, the polygons it fills and its 8x8 mask (1 = foreground).
#[derive(Clone, Debug)]
pub struct Glyph {
    pub ch: String,
    pub cp: u32,
    pub polys: Vec<Vec<Point>>,
    pub step: &'static str,
    pub mask: [u8; GRID * GRID],
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// A 2-column grid layout with `rows` equal rows; bit = row * 2 + column.
fn grid_polys(bits: u32, rows: u32) -> Vec<Vec<Point>> {
    let mut polys = Vec::new();
    for i in 0..rows * 2 {
        if bits & (1 << i) == 0 {
            continue;
        }
        let (r, c) = ((i / 2) as f64, (i % 2) as f64);
        let rows = rows as f64;
        polys.push(rect(c / 2.0, r / rows, (c + 1.0) / 2.0, (r + 1.0) / rows));
    }
    polys
}

const HALF: [(u32, u32); 4] = [
    (0x2580, 0b0011),
    (0x2584, 0b1100),
    (0x258c, 0b0101),
    (0x2590, 0b1010),
];
const QUADRANT: [(u32, u32); 10] = [
    (0x2596, 0b0100),
    (0x2597, 0b1000),
    (0x2598, 0b0001),
    (0x2599, 0b1101),
    (0x259a, 0b1001),
    (0x259b, 0b0111),
    (0x259c, 0b1011),
    (0x259d, 0b0010),
    (0x259e, 0b0110),
    (0x259f, 0b1110),
];

/// Sextant code points follow the 6-bit pattern, skipping the two patterns that are half blocks.
fn sextant_code_point(bits: u32) -> u32 {
    0x1fb00 + bits - 1 - u32::from(bits > 21) - u32::from(bits > 42)
}

/// Octant patterns encoded by other characters. Those mapped to None are left out of the search.
const OCTANT_REUSED: [(u32, Option<u32>); 26] = [
    (0x00, None),
    (0x01, None),
    (0x02, None),
    (0x03, Some(0x1fb82)),
    (0x05, Some(0x2598)),
    (0x0a, Some(0x259d)),
    (0x0f, Some(0x2580)),
    (0x14, None),
    (0x28, None),
    (0x3f, Some(0x1fb85)),
    (0x40, None),
    (0x50, Some(0x2596)),
    (0x55, Some(0x258c)),
    (0x5a, Some(0x259e)),
    (0x5f, Some(0x259b)),
    (0x80, None),
    (0xa0, Some(0x2597)),
    (0xa5, Some(0x259a)),
    (0xaa, Some(0x2590)),
    (0xaf, Some(0x259c)),
    (0xc0, Some(0x2582)),
    (0xf0, Some(0x2584)),
    (0xf5, Some(0x2599)),
    (0xfa, Some(0x259f)),
    (0xfc, Some(0x2586)),
    (0xff, Some(0x2588)),
];
/// Patterns 0x00 and 0xff are space and the full block; None in the table above means "no
/// glyph of its own". These four reuse eighth blocks and join the octant step.
const OCTANT_EIGHTH_BLOCKS: [u32; 4] = [0x03, 0x3f, 0xc0, 0xfc];

fn octant_reused(bits: u32) -> Option<Option<u32>> {
    OCTANT_REUSED
        .iter()
        .find(|(b, _)| *b == bits)
        .map(|(_, cp)| *cp)
}

const T: f64 = 1.0 / 3.0;
const TT: f64 = 2.0 / 3.0;

const TRI_UPPER: [Point; 3] = [[0.0, 0.0], [1.0, 0.0], [0.5, 0.5]];
const TRI_RIGHT: [Point; 3] = [[1.0, 0.0], [1.0, 1.0], [0.5, 0.5]];
const TRI_LOWER: [Point; 3] = [[0.0, 1.0], [1.0, 1.0], [0.5, 0.5]];
const TRI_LEFT: [Point; 3] = [[0.0, 0.0], [0.0, 1.0], [0.5, 0.5]];

/// Smooth mosaics: each glyph fills the side of a line between cell points that holds its named
/// corner. Vertices sit on x in {0, 1/2, 1} and y in {0, 1/3, 2/3, 1}.
const WEDGES: [(u32, &[&[Point]]); 52] = [
    (0x1fb3c, &[&[[0.5, 1.0], [0.0, 1.0], [0.0, TT]]]),
    (0x1fb3d, &[&[[1.0, 1.0], [0.0, 1.0], [0.0, TT]]]),
    (0x1fb3e, &[&[[0.5, 1.0], [0.0, 1.0], [0.0, T]]]),
    (0x1fb3f, &[&[[1.0, 1.0], [0.0, 1.0], [0.0, T]]]),
    (0x1fb40, &[&[[0.0, 0.0], [0.5, 1.0], [0.0, 1.0]]]),
    (
        0x1fb41,
        &[&[[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, T]]],
    ),
    (0x1fb42, &[&[[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, T]]]),
    (
        0x1fb43,
        &[&[[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, TT]]],
    ),
    (0x1fb44, &[&[[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, TT]]]),
    (
        0x1fb45,
        &[&[[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb46, &[&[[1.0, T], [1.0, 1.0], [0.0, 1.0], [0.0, TT]]]),
    (0x1fb47, &[&[[1.0, TT], [1.0, 1.0], [0.5, 1.0]]]),
    (0x1fb48, &[&[[1.0, TT], [1.0, 1.0], [0.0, 1.0]]]),
    (0x1fb49, &[&[[1.0, T], [1.0, 1.0], [0.5, 1.0]]]),
    (0x1fb4a, &[&[[1.0, T], [1.0, 1.0], [0.0, 1.0]]]),
    (0x1fb4b, &[&[[1.0, 0.0], [1.0, 1.0], [0.5, 1.0]]]),
    (
        0x1fb4c,
        &[&[[0.0, 0.0], [0.5, 0.0], [1.0, T], [1.0, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb4d, &[&[[0.0, 0.0], [1.0, T], [1.0, 1.0], [0.0, 1.0]]]),
    (
        0x1fb4e,
        &[&[[0.0, 0.0], [0.5, 0.0], [1.0, TT], [1.0, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb4f, &[&[[0.0, 0.0], [1.0, TT], [1.0, 1.0], [0.0, 1.0]]]),
    (
        0x1fb50,
        &[&[[0.0, 0.0], [0.5, 0.0], [1.0, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb51, &[&[[1.0, TT], [1.0, 1.0], [0.0, 1.0], [0.0, T]]]),
    (
        0x1fb52,
        &[&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0], [0.0, TT]]],
    ),
    (0x1fb53, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, TT]]]),
    (
        0x1fb54,
        &[&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0], [0.0, T]]],
    ),
    (0x1fb55, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, T]]]),
    (
        0x1fb56,
        &[&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0]]],
    ),
    (0x1fb57, &[&[[0.0, 0.0], [0.5, 0.0], [0.0, T]]]),
    (0x1fb58, &[&[[0.0, 0.0], [1.0, 0.0], [0.0, T]]]),
    (0x1fb59, &[&[[0.0, 0.0], [0.5, 0.0], [0.0, TT]]]),
    (0x1fb5a, &[&[[0.0, 0.0], [1.0, 0.0], [0.0, TT]]]),
    (0x1fb5b, &[&[[0.0, 0.0], [0.5, 0.0], [0.0, 1.0]]]),
    (0x1fb5c, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, T], [0.0, TT]]]),
    (
        0x1fb5d,
        &[&[[0.0, 0.0], [1.0, 0.0], [1.0, TT], [0.5, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb5e, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, TT], [0.0, 1.0]]]),
    (
        0x1fb5f,
        &[&[[0.0, 0.0], [1.0, 0.0], [1.0, T], [0.5, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb60, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, T], [0.0, 1.0]]]),
    (
        0x1fb61,
        &[&[[0.0, 0.0], [1.0, 0.0], [0.5, 1.0], [0.0, 1.0]]],
    ),
    (0x1fb62, &[&[[0.5, 0.0], [1.0, 0.0], [1.0, T]]]),
    (0x1fb63, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, T]]]),
    (0x1fb64, &[&[[0.5, 0.0], [1.0, 0.0], [1.0, TT]]]),
    (0x1fb65, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, TT]]]),
    (0x1fb66, &[&[[0.5, 0.0], [1.0, 0.0], [1.0, 1.0]]]),
    (0x1fb67, &[&[[0.0, 0.0], [1.0, 0.0], [1.0, TT], [0.0, T]]]),
    (0x1fb68, &[&TRI_UPPER, &TRI_RIGHT, &TRI_LOWER]),
    (0x1fb69, &[&TRI_LEFT, &TRI_LOWER, &TRI_RIGHT]),
    (0x1fb6a, &[&TRI_UPPER, &TRI_LEFT, &TRI_LOWER]),
    (0x1fb6b, &[&TRI_LEFT, &TRI_UPPER, &TRI_RIGHT]),
    (0x1fb6c, &[&TRI_LEFT]),
    (0x1fb6d, &[&TRI_UPPER]),
    (0x1fb6e, &[&TRI_RIGHT]),
    (0x1fb6f, &[&TRI_LOWER]),
];

fn inside_poly(poly: &[Point], x: f64, y: f64) -> bool {
    let mut inside = false;
    let mut j = poly.len().wrapping_sub(1);
    for (i, &[xi, yi]) in poly.iter().enumerate() {
        let [xj, yj] = poly[j];
        if (yi > y) != (yj > y) && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Whether a point of the unit cell (0..1 each way) lies inside the glyph's shape.
pub fn covers(glyph: &Glyph, x: f64, y: f64) -> bool {
    glyph.polys.iter().any(|p| inside_poly(p, x, y))
}

/// The shape on the 8x8 grid of sub-pixels, sampled at sub-pixel centres: 1 = foreground.
fn mask_of(polys: &[Vec<Point>]) -> [u8; GRID * GRID] {
    let n = GRID as f64;
    let mut m = [0u8; GRID * GRID];
    for y in 0..GRID {
        for x in 0..GRID {
            let (px, py) = ((x as f64 + 0.5) / n, (y as f64 + 0.5) / n);
            m[y * GRID + x] = u8::from(polys.iter().any(|p| inside_poly(p, px, py)));
        }
    }
    m
}

fn make(cp: u32, polys: Vec<Vec<Point>>, step: &'static str) -> Glyph {
    let mask = mask_of(&polys);
    Glyph {
        ch: char::from_u32(cp).map(String::from).unwrap_or_default(),
        cp,
        polys,
        step,
        mask,
    }
}

struct Table {
    space: Glyph,
    full: Glyph,
    /// The classes in [`STEPS`] order.
    classes: [Vec<Glyph>; 5],
}

fn build() -> Table {
    let half = HALF
        .iter()
        .map(|&(cp, bits)| make(cp, grid_polys(bits, 2), "half"))
        .collect();
    let quadrant = QUADRANT
        .iter()
        .map(|&(cp, bits)| make(cp, grid_polys(bits, 2), "quadrant"))
        .collect();
    let mut sextant = Vec::new();
    for bits in 1..63 {
        if bits == 21 || bits == 42 {
            continue; // the left and right half blocks
        }
        sextant.push(make(
            sextant_code_point(bits),
            grid_polys(bits, 3),
            "sextant",
        ));
    }
    let wedge = WEDGES
        .iter()
        .map(|(cp, polys)| make(*cp, polys.iter().map(|p| p.to_vec()).collect(), "wedge"))
        .collect();
    let mut octant = Vec::new();
    let mut index = 0;
    for bits in 0..256 {
        if octant_reused(bits).is_some() {
            continue;
        }
        octant.push(make(0x1cd00 + index, grid_polys(bits, 4), "octant"));
        index += 1;
    }
    for bits in OCTANT_EIGHTH_BLOCKS {
        let cp = octant_reused(bits).flatten().unwrap_or_default();
        octant.push(make(cp, grid_polys(bits, 4), "octant"));
    }
    Table {
        space: make(0x20, Vec::new(), "half"),
        full: make(0x2588, vec![rect(0.0, 0.0, 1.0, 1.0)], "half"),
        classes: [half, quadrant, sextant, wedge, octant],
    }
}

/// The tables are built on first use, so a process that only reads cached faces never pays for
/// them.
fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(build)
}

/// Shapes of the octant patterns the search leaves out; chafa may still print them, and scoring
/// its output needs their shape.
const LEFT_OUT_OCTANTS: [(u32, u32); 6] = [
    (0x01, 0x1cea8),
    (0x02, 0x1ceab),
    (0x40, 0x1cea3),
    (0x80, 0x1cea0),
    (0x14, 0x1fbe6),
    (0x28, 0x1fbe7),
];

/// Any glyph this table knows by its character, the left-out octant characters included; None
/// for a character it does not know. A character two glyphs share is the later one's.
pub fn glyph_by_char(ch: &str) -> Option<&'static Glyph> {
    static LEFT_OUT: OnceLock<Vec<Glyph>> = OnceLock::new();
    static BY_CHAR: OnceLock<HashMap<String, &'static Glyph>> = OnceLock::new();
    let by_char = BY_CHAR.get_or_init(|| {
        let left_out = LEFT_OUT.get_or_init(|| {
            LEFT_OUT_OCTANTS
                .iter()
                .map(|&(bits, cp)| make(cp, grid_polys(bits, 4), "octant"))
                .collect()
        });
        let t = table();
        let all = [&t.space, &t.full]
            .into_iter()
            .chain(t.classes.iter().flatten())
            .chain(left_out.iter());
        all.map(|g| (g.ch.clone(), g)).collect()
    });
    by_char.get(ch).copied()
}

/// The glyphs a step adds over the one below it, in table order (for the test card); None for
/// an unknown step.
pub fn class_glyphs(step: &str) -> Option<&'static [Glyph]> {
    let i = step_index(step);
    (i >= 0).then(|| table().classes[i as usize].as_slice())
}

/// Every glyph usable at `step`: space, the full block and all classes up to the step, each 8x8
/// mask once (the first glyph in ladder order keeps it). None for an unknown step.
pub fn glyphs_for(step: &str) -> Option<&'static [&'static Glyph]> {
    static FOR_STEP: [OnceLock<Vec<&'static Glyph>>; 5] = [const { OnceLock::new() }; 5];
    let top = usize::try_from(step_index(step)).ok()?;
    let list = FOR_STEP[top].get_or_init(|| {
        let t = table();
        let mut seen = HashSet::new();
        [&t.space, &t.full]
            .into_iter()
            .chain(t.classes[..=top].iter().flatten())
            .filter(|g| seen.insert(g.mask))
            .collect()
    });
    Some(list.as_slice())
}

/// The test card's colours: one colour on another, so a glyph the terminal or font cannot draw
/// stands out as a box, a question mark or a gap.
const CARD_FG: [f64; 3] = [255.0, 176.0, 0.0];
const CARD_BG: [f64; 3] = [24.0, 32.0, 72.0];

/// The test card: for each step, a label and the glyphs it adds, `per_row` to a row (26 in 3.x).
/// The steps a terminal draws correctly, read from the top, are the steps it can be given. A
/// `per_row` of 0, which never ends in 3.x, counts as 1.
pub fn test_card_lines(per_row: usize) -> Vec<String> {
    let per_row = per_row.max(1);
    let paint = sgr_fg(CARD_FG) + &sgr_bg(CARD_BG);
    let mut lines = Vec::new();
    for (i, step) in STEPS.iter().enumerate() {
        let glyphs = &table().classes[i];
        lines.push(format!("{}. {step} ({} glyphs)", i + 1, glyphs.len()));
        for chunk in glyphs.chunks(per_row) {
            let row: Vec<&str> = chunk.iter().map(|g| g.ch.as_str()).collect();
            lines.push(format!("   {paint} {} \x1b[0m", row.join(" ")));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ones(g: &Glyph) -> u32 {
        g.mask.iter().map(|&b| u32::from(b)).sum()
    }

    #[test]
    fn sextants_follow_their_bit_pattern() {
        let sextants = class_glyphs("sextant").unwrap();
        assert_eq!(sextants.len(), 60);
        let want = [
            (1, 0x1fb00),
            (20, 0x1fb13),
            (22, 0x1fb14),
            (41, 0x1fb27),
            (43, 0x1fb28),
            (62, 0x1fb3b),
        ];
        let rows = [(0, 3), (3, 5), (5, 8)];
        for (bits, code) in want {
            let g = sextants.iter().find(|s| s.cp == code).expect("sextant");
            for i in 0..6 {
                let (r0, r1) = rows[i / 2];
                let c0 = (i % 2) * 4;
                let on = u8::from(bits & (1 << i) != 0);
                for y in r0..r1 {
                    for x in c0..c0 + 4 {
                        assert_eq!(g.mask[y * GRID + x], on, "pattern {bits} at {x},{y}");
                    }
                }
            }
        }
        assert!(!sextants.iter().any(|s| s.cp == 0x258c || s.cp == 0x2590));
    }

    #[test]
    fn octants_leave_out_the_rare_characters() {
        let octants = class_glyphs("octant").unwrap();
        let proper: Vec<u32> = octants
            .iter()
            .map(|g| g.cp)
            .filter(|n| (0x1cd00..=0x1cde5).contains(n))
            .collect();
        let distinct: HashSet<_> = proper.iter().collect();
        assert_eq!((proper.len(), distinct.len()), (230, 230));
        let mut eighths: Vec<u32> = octants
            .iter()
            .map(|g| g.cp)
            .filter(|n| !(0x1cd00..=0x1cde5).contains(n))
            .collect();
        eighths.sort();
        assert_eq!(eighths, vec![0x2582, 0x2586, 0x1fb82, 0x1fb85]);
        let excluded = [0x1cea0, 0x1cea3, 0x1cea8, 0x1ceab, 0x1fbe6, 0x1fbe7];
        for s in STEPS {
            assert!(
                !glyphs_for(s)
                    .unwrap()
                    .iter()
                    .any(|g| excluded.contains(&g.cp))
            );
        }
        let first = octants.iter().find(|g| g.cp == 0x1cd00).unwrap();
        assert!(first.mask[2 * GRID] == 1 && first.mask[0] == 0 && ones(first) == 8);
    }

    #[test]
    fn each_step_includes_the_one_below() {
        for i in 1..STEPS.len() {
            let cps =
                |s: &str| -> Vec<u32> { glyphs_for(s).unwrap().iter().map(|g| g.cp).collect() };
            let (lower, upper) = (cps(STEPS[i - 1]), cps(STEPS[i]));
            assert!(lower.iter().all(|c| upper.contains(c)), "{}", STEPS[i]);
        }
        for s in STEPS {
            let list = glyphs_for(s).unwrap();
            let keys: HashSet<_> = list.iter().map(|g| g.mask).collect();
            assert_eq!(keys.len(), list.len(), "{s}");
            assert!(
                list.iter()
                    .filter(|g| g.ch != " " && g.ch != "█")
                    .all(|g| ones(g) > 0 && ones(g) < (GRID * GRID) as u32)
            );
        }
        let half: String = glyphs_for("half")
            .unwrap()
            .iter()
            .map(|g| g.ch.as_str())
            .collect();
        assert_eq!(half, " █▀▄▌▐");
        assert!(glyphs_for("huge").is_none() && class_glyphs("huge").is_none());
    }

    #[test]
    fn wedges_come_from_their_polygons() {
        let w = class_glyphs("wedge").unwrap();
        assert_eq!(w.len(), 52);
        let g = w.iter().find(|x| x.cp == 0x1fb3c).unwrap();
        let on = |x: usize, y: usize| g.mask[y * GRID + x] == 1;
        assert!(on(0, 7) && on(0, 6) && !on(0, 4) && !on(5, 7) && !on(7, 0));
        let tri = w.iter().find(|x| x.cp == 0x1fb6c).unwrap();
        assert!(tri.mask[3 * GRID] == 1 && tri.mask[3 * GRID + 7] == 0);
    }

    #[test]
    fn glyphs_are_found_by_character() {
        assert_eq!(glyph_by_char("▀").map(|g| g.cp), Some(0x2580));
        assert_eq!(glyph_by_char("\u{1cea8}").map(|g| g.step), Some("octant"));
        assert!(glyph_by_char("x").is_none());
    }

    fn sha1_hex(text: &str) -> String {
        use sha1::{Digest, Sha1};
        Sha1::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Digests 3.x's own tables give (`glyphsFor(step)` as `ch + mask.join("")` lines, and
    /// `testCardLines()` joined by newlines), computed with Node from src/kit/raster/glyphs.js.
    #[test]
    fn the_tables_and_the_test_card_are_3xs() {
        let want = [
            ("half", "ed972633effe062676bd6c05d5a3446778a4205e"),
            ("quadrant", "4204b3332db28a25aabf6a23cd8e197c2b8f78ee"),
            ("sextant", "e835ec829452d3f34048c03f8b4f05ae55d35626"),
            ("wedge", "8b2b11569c36441d0faa20de663f8dd09a5e85e9"),
            ("octant", "fd0e5d1cafc185eb3b6f6f5879be0c4c75f6daaa"),
        ];
        for (step, digest) in want {
            let lines: Vec<String> = glyphs_for(step)
                .unwrap()
                .iter()
                .map(|g| g.ch.clone() + &g.mask.iter().map(|b| b.to_string()).collect::<String>())
                .collect();
            assert_eq!(sha1_hex(&lines.join("\n")), digest, "{step}");
        }
        assert_eq!(
            sha1_hex(&test_card_lines(26).join("\n")),
            "7c028277c7d103ad1671fee8ad7c34c8ae3a2e95"
        );
    }
}
