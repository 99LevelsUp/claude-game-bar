//! The glyphs that are shapes: which parts of a cell each of them fills.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::glyphs::{Glyph, class_glyphs};
use crate::glyph_sets::GlyphSets;

/// The sets with shapes, in the order in which they are tried.
const SETS: [&str; 6] = ["half", "eighths", "quadrant", "sextant", "wedge", "octant"];
/// From the left and from below, one eighth more each.
const EIGHTHS: [&str; 2] = ["▏▎▍▌▋▊▉", "▁▂▃▄▅▆▇"];

/// A glyph, and a bit for each of the 8 x 8 parts of its cell that it fills, the first row lowest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub glyph: char,
    pub mask: u64,
}

/// The parts that `glyph` fills.
pub fn mask_of(glyph: &Glyph) -> u64 {
    let bits = glyph.mask.iter().enumerate();
    bits.fold(0, |mask, (i, bit)| mask | u64::from(*bit) << i)
}

fn eighths() -> Vec<Shape> {
    let [left, lower] = EIGHTHS.map(|glyphs| glyphs.chars().zip(1..));
    let left = left.map(|(glyph, n)| Shape {
        glyph,
        mask: 0x0101_0101_0101_0101 * ((1 << n) - 1),
    });
    let lower = lower.map(|(glyph, n)| Shape {
        glyph,
        mask: !0 << (64 - 8 * n),
    });
    left.chain(lower).collect()
}

/// The shapes of one set.
fn of_set(name: &str) -> Vec<Shape> {
    if name == "eighths" {
        return eighths();
    }
    let glyphs = class_glyphs(name).unwrap_or_default().iter();
    glyphs
        .filter_map(|glyph| {
            Some(Shape {
                glyph: char::from_u32(glyph.cp)?,
                mask: mask_of(glyph),
            })
        })
        .collect()
}

/// The parts that the glyph `text` fills; None for one that is no shape.
pub fn shape(text: &str) -> Option<u64> {
    static ALL: OnceLock<HashMap<char, u64>> = OnceLock::new();
    let mut chars = text.chars();
    let (Some(glyph), None) = (chars.next(), chars.next()) else {
        return None;
    };
    // Every other text is told from these at once.
    if glyph < '▀' {
        return None;
    }
    let all = ALL.get_or_init(|| {
        let shapes = SETS.into_iter().flat_map(of_set);
        let full = [('█', !0)];
        full.into_iter()
            .chain(shapes.map(|s| (s.glyph, s.mask)))
            .collect()
    });
    all.get(&glyph).copied()
}

/// The shapes that may be drawn.
pub struct Shapes {
    sets: GlyphSets,
    all: Vec<Shape>,
    /// Without those whose opposite comes before them.
    either: Vec<Shape>,
}

impl Default for Shapes {
    fn default() -> Shapes {
        Shapes::of(GlyphSets::default())
    }
}

impl Shapes {
    pub fn of(sets: GlyphSets) -> Shapes {
        let mut seen = HashSet::new();
        let all = SETS.into_iter().filter(|set| sets.has(set));
        let all: Vec<Shape> = all
            .flat_map(of_set)
            .filter(|shape| seen.insert(shape.mask))
            .collect();
        seen.clear();
        let mut either = all.clone();
        either.retain(|shape| seen.insert(shape.mask.min(!shape.mask)));
        Shapes { sets, all, either }
    }

    pub fn sets(&self) -> GlyphSets {
        self.sets
    }

    /// Each pattern once.
    pub fn all(&self) -> &[Shape] {
        &self.all
    }

    /// Each pattern once, and only one of two that are opposites.
    pub fn either(&self) -> &[Shape] {
        &self.either
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eighths_fill_what_they_say() {
        for (text, count, inside, outside) in [
            ("▏", 8, 0, 1),
            ("▉", 56, 6, 7),
            ("▁", 8, 63, 55),
            ("▇", 56, 8, 7),
            ("█", 64, 0, 64),
        ] {
            let mask = shape(text).unwrap();
            assert_eq!(mask.count_ones(), count, "{text}");
            assert_eq!(mask >> inside & 1, 1, "{text}");
            assert!(outside == 64 || mask >> outside & 1 == 0, "{text}");
        }
        // They are what the half blocks are said to be elsewhere.
        for shape in eighths() {
            let half = of_set("half").into_iter().find(|h| h.glyph == shape.glyph);
            assert!(half.is_none_or(|half| half == shape), "{shape:?}");
        }
    }

    #[test]
    fn letters_are_no_shapes() {
        for text in ["", " ", "a", "▀▀", "│", "⣿", "🖤", "▲", "░"] {
            assert_eq!(shape(text), None, "{text:?}");
        }
    }

    #[test]
    fn only_confirmed_sets_are_there_each_by_itself() {
        let count = |list: &str| Shapes::of(GlyphSets::named(list).unwrap()).all.len();
        assert_eq!(count("half"), 4);
        assert_eq!(count("eighths"), 14);
        // Two of the eighths are half blocks.
        assert_eq!(count("half eighths"), 16);
        assert_eq!(count("quadrant"), 10);
        assert_eq!(count("sextant"), 60);
        assert_eq!(count("box braille emoji"), 0);
        for set in SETS {
            for shape in Shapes::of(GlyphSets::named(set).unwrap()).all() {
                assert!(of_set(set).contains(shape), "{set}: {shape:?}");
            }
        }
    }

    #[test]
    fn of_two_opposites_one_is_enough_for_known_colours() {
        let halves = Shapes::of(GlyphSets::named("half").unwrap());
        let glyphs: String = halves.either().iter().map(|s| s.glyph).collect();
        assert_eq!(glyphs, "▀▌");
    }
}
