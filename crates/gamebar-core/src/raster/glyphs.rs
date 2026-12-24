//! The glyphs that fill a part of their cell, in the sets that terminals draw or do not draw.
//!
//! Every glyph is described by the polygons it fills inside a unit cell (x right, y down, 0..1):
//!
//! - `half`      the four half blocks
//! - `quadrant`  quadrant blocks (2x2)
//! - `sextant`   Symbols for Legacy Computing sextants (2x3)
//! - `wedge`     smooth-mosaic diagonals and centre triangles (U+1FB3C..U+1FB6F)
//! - `octant`    Unicode 16 octants (2x4) and the eighth blocks four octant patterns reuse
//!
//! Six octant patterns would reuse characters from U+1CEA0..U+1CEAB or U+1FBE6/7, which few
//! terminals or fonts draw; they are left out. U+1FB9A/B are left out of the wedges because Windows
//! Terminal's built-in glyphs stop at U+1FB94.

use super::shapes::Shape;

/// The parts of a cell on each side.
const SIDE: usize = 8;

/// A point of the unit cell.
type Point = [f64; 2];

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

/// A bit for each of the 8 x 8 parts of a cell whose centre lies in one of `polys`.
fn mask_of<P: AsRef<[Point]>>(polys: &[P]) -> u64 {
    let center = |n: usize| (n as f64 + 0.5) / SIDE as f64;
    let is_in = |i: &usize| {
        let (x, y) = (center(i % SIDE), center(i / SIDE));
        polys.iter().any(|poly| inside_poly(poly.as_ref(), x, y))
    };
    (0..SIDE * SIDE)
        .filter(is_in)
        .fold(0, |mask, i| mask | 1 << i)
}

/// The glyphs of the set `name`; none for one without shapes, and for `eighths`.
pub fn glyphs(name: &str) -> Vec<Shape> {
    let grid = |(cp, bits), rows| (cp, mask_of(&grid_polys(bits, rows)));
    let all: Vec<(u32, u64)> = match name {
        "half" => HALF.into_iter().map(|glyph| grid(glyph, 2)).collect(),
        "quadrant" => QUADRANT.into_iter().map(|glyph| grid(glyph, 2)).collect(),
        "sextant" => {
            // Without the left and the right half block.
            let all = (1..63).filter(|bits| ![21, 42].contains(bits));
            all.map(|bits| grid((sextant_code_point(bits), bits), 3))
                .collect()
        }
        "wedge" => WEDGES.map(|(cp, polys)| (cp, mask_of(polys))).into(),
        "octant" => {
            let own = (0..256).filter(|bits| octant_reused(*bits).is_none());
            let own = (0x1cd00..).zip(own);
            let reused = OCTANT_EIGHTH_BLOCKS.into_iter();
            let reused = reused.filter_map(|bits| Some((octant_reused(bits)??, bits)));
            own.chain(reused).map(|glyph| grid(glyph, 4)).collect()
        }
        _ => Vec::new(),
    };
    let shape = |(cp, mask)| Some((char::from_u32(cp)?, mask));
    let all = all.into_iter().filter_map(shape);
    all.map(|(glyph, mask)| Shape { glyph, mask }).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use sha1::{Digest, Sha1};

    use super::*;

    fn mask(set: &str, cp: u32) -> u64 {
        let found = glyphs(set).into_iter().find(|s| s.glyph as u32 == cp);
        found.expect("it is in the set").mask
    }

    fn is_on(mask: u64, x: usize, y: usize) -> bool {
        mask >> (y * SIDE + x) & 1 == 1
    }

    #[test]
    fn sextants_follow_their_bit_pattern() {
        let sextants = glyphs("sextant");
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
            let mask = mask("sextant", code);
            for i in 0..6 {
                let (r0, r1) = rows[i / 2];
                let c0 = (i % 2) * 4;
                for y in r0..r1 {
                    for x in c0..c0 + 4 {
                        let on = bits & (1 << i) != 0;
                        assert_eq!(is_on(mask, x, y), on, "pattern {bits} at {x},{y}");
                    }
                }
            }
        }
        assert!(!sextants.iter().any(|s| "▌▐".contains(s.glyph)));
    }

    #[test]
    fn octants_leave_out_the_rare_characters() {
        let all = glyphs("octant").into_iter().map(|s| s.glyph as u32);
        let (own, mut reused): (Vec<u32>, Vec<u32>) =
            all.partition(|cp| (0x1cd00..=0x1cde5).contains(cp));
        let distinct: HashSet<_> = own.iter().collect();
        assert_eq!((own.len(), distinct.len()), (230, 230));
        reused.sort();
        assert_eq!(reused, [0x2582, 0x2586, 0x1fb82, 0x1fb85]);
        let first = mask("octant", 0x1cd00);
        assert!(is_on(first, 0, 2) && !is_on(first, 0, 0) && first.count_ones() == 8);
    }

    #[test]
    fn wedges_come_from_their_polygons() {
        assert_eq!(glyphs("wedge").len(), 52);
        let corner = mask("wedge", 0x1fb3c);
        let on = |x, y| is_on(corner, x, y);
        assert!(on(0, 7) && on(0, 6) && !on(0, 4) && !on(5, 7) && !on(7, 0));
        let left = mask("wedge", 0x1fb6c);
        assert!(is_on(left, 0, 3) && !is_on(left, 7, 3));
    }

    /// Digests that were recorded from the implementation of 3.x: a blank, the full block and the
    /// glyphs of all sets up to this one, each pattern once, as the glyph and its 64 bits.
    #[test]
    fn the_tables_are_those_of_3x() {
        let mut lines = vec![(' ', 0), ('█', !0)];
        for (set, digest) in [
            ("half", "ed972633effe062676bd6c05d5a3446778a4205e"),
            ("quadrant", "4204b3332db28a25aabf6a23cd8e197c2b8f78ee"),
            ("sextant", "e835ec829452d3f34048c03f8b4f05ae55d35626"),
            ("wedge", "8b2b11569c36441d0faa20de663f8dd09a5e85e9"),
            ("octant", "fd0e5d1cafc185eb3b6f6f5879be0c4c75f6daaa"),
        ] {
            for Shape { glyph, mask } in glyphs(set) {
                if !lines.iter().any(|(_, known)| *known == mask) {
                    lines.push((glyph, mask));
                }
            }
            let bits = |mask: u64| (0..64).map(move |i| char::from(b'0' + (mask >> i & 1) as u8));
            let text = lines.iter().map(|(glyph, mask)| {
                let line = std::iter::once(*glyph).chain(bits(*mask));
                line.collect::<String>()
            });
            let text = Vec::from_iter(text).join("\n");
            let is = crate::text::hex(&Sha1::digest(text.as_bytes()));
            assert_eq!(is, digest, "{set}");
        }
    }
}
