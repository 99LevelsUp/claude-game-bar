//! The glyph sets that the bar may draw.
//!
//! No program can ask a terminal which glyphs its font has. The bar counts on those that every
//! terminal it is made for draws; `GAMEBAR_GLYPHS` names the sets there really are instead, each
//! by itself, for one of them says nothing about another.

use crate::host::{Host, env_get};

/// The sets there are, those that are counted on first: half blocks, blocks in eighths of a cell,
/// the lines of box drawing, braille and emoji; then the blocks of 4, 6 and 8 parts and the slanted
/// shapes of the symbols for legacy computing.
const SETS: [&str; 9] = [
    "half", "eighths", "box", "braille", "emoji", "quadrant", "sextant", "octant", "wedge",
];
const BASELINE: usize = 5;

/// Some of the glyph sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphSets(u16);

impl Default for GlyphSets {
    /// The sets that every terminal is taken to have.
    fn default() -> GlyphSets {
        GlyphSets((1 << BASELINE) - 1)
    }
}

impl GlyphSets {
    /// The sets of the session's terminal.
    pub fn of<H: Host + ?Sized>(host: &H) -> GlyphSets {
        let named = env_get(host, "GLYPHS").unwrap_or_default();
        GlyphSets::named(&named).unwrap_or_default()
    }

    /// The sets that `list` names, with commas or spaces between them; None when it names none.
    pub fn named(list: &str) -> Option<GlyphSets> {
        let names = list.split(|c: char| c == ',' || c.is_whitespace());
        let bits = names.map(|name| GlyphSets::bit(&name.to_lowercase()));
        Some(bits.fold(0, |all, bit| all | bit))
            .filter(|bits| *bits != 0)
            .map(GlyphSets)
    }

    /// The bit of the set `name`; 0 when there is no such set.
    fn bit(name: &str) -> u16 {
        let at = SETS.iter().position(|set| *set == name);
        at.map_or(0, |at| 1 << at)
    }

    pub fn has(self, name: &str) -> bool {
        self.0 & GlyphSets::bit(name) != 0
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        SETS.into_iter().filter(move |name| self.has(name))
    }

    /// The eighths of a cell that the finest step of a bar takes.
    pub fn grain(self) -> usize {
        match (self.has("eighths"), self.has("half")) {
            (true, _) => 1,
            (_, true) => 4,
            _ => 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::testhost::MemHost;

    fn named(list: &str) -> Vec<&'static str> {
        let sets = GlyphSets::named(list).unwrap_or_default();
        sets.names().collect()
    }

    #[test]
    fn only_the_named_sets_are_there() {
        let baseline = ["half", "eighths", "box", "braille", "emoji"];
        assert_eq!(named(""), baseline);
        assert_eq!(named("huge"), baseline);
        assert_eq!(named("braille"), ["braille"]);
        assert_eq!(named(" Octant,half  huge,"), ["half", "octant"]);
        let mut host = MemHost::new();
        assert_eq!(GlyphSets::of(&host), GlyphSets::default());
        host.set_env("GAMEBAR_GLYPHS", "octant");
        assert!(GlyphSets::of(&host).names().eq(["octant"]));
    }

    #[test]
    fn the_types_know_every_set() {
        // The lines end as git checked the file out.
        let types = include_str!("../../../skin-lib/types.d.luau").replace('\r', "");
        let (_, rest) = types.split_once("\tglyphs: {\n").unwrap();
        let (sets, _) = rest.split_once("\t}").unwrap();
        let want = SETS.map(|set| format!("\t\t{set}: boolean?,\n"));
        assert_eq!(sets, want.concat());
    }
}
