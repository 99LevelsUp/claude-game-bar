//! The glyph sets that the bar may draw.
//!
//! No program can ask a terminal which glyphs its font has. The bar counts on every set until the
//! user switches off for a terminal those that look wrong there, each by itself, for one of them
//! says nothing about another. `GAMEBAR_GLYPHS` names them for one session.

use crate::host::{Host, env_get};

/// The sets there are: first those that nearly every terminal draws, half blocks, blocks in eighths
/// of a cell, the lines of box drawing, braille and emoji; then those that the bar's own pictures
/// are made of too, the blocks of 4, 6 and 8 parts and the slanted shapes; and last those that only
/// skins draw, but for `sixteenth`, which a graph of octants uses.
/// `docs/skins.md` says which characters each one has.
const SETS: [&str; 29] = [
    "half",
    "eighths",
    "box",
    "braille",
    "emoji",
    "quadrant",
    "sextant",
    "octant",
    "wedge",
    "line",
    "diagonal",
    "slant",
    "triangle",
    "circle",
    "shade",
    "separated",
    "sixteenth",
    "large",
    "powerline",
    "shape",
    "shape_extended",
    "arrow",
    "arrow_long",
    "arrow_heavy",
    "symbol",
    "dingbat",
    "technical",
    "enclosed",
    "number",
];
/// The most letters of a terminal's name.
const LONGEST: usize = 40;

/// Some of the glyph sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphSets(u32);

impl Default for GlyphSets {
    /// Those of a terminal that the user said nothing about: every one.
    fn default() -> GlyphSets {
        GlyphSets::all()
    }
}

impl GlyphSets {
    /// Every set there is.
    pub fn all() -> GlyphSets {
        GlyphSets((1 << SETS.len()) - 1)
    }

    /// The sets that the session itself names; None when it names none.
    pub fn own<H: Host + ?Sized>(host: &H) -> Option<GlyphSets> {
        GlyphSets::named(&env_get(host, "GLYPHS")?)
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
    fn bit(name: &str) -> u32 {
        let at = SETS.iter().position(|set| *set == name);
        at.map_or(0, |at| 1 << at)
    }

    /// These sets and those of `other`.
    pub fn with(self, other: GlyphSets) -> GlyphSets {
        GlyphSets(self.0 | other.0)
    }

    /// These sets less those of `other`; None when no set is left.
    pub fn without(self, other: GlyphSets) -> Option<GlyphSets> {
        Some(GlyphSets(self.0 & !other.0)).filter(|left| left.0 != 0)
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

/// A name for the session's terminal, by which what the user says of it is kept: small letters,
/// digits, `.`, `_` and `-`. Over SSH mostly only its type is known, and then all of a type are one.
pub fn terminal<H: Host + ?Sized>(host: &H) -> String {
    let var = |name: &str| host.env(name).filter(|value| !value.is_empty());
    let is = |name: &str, what: &str| var(name).map(|_| what.to_owned());
    // Within tmux that draws, whatever is around it. An editor may have been started from another
    // terminal, whose variables it hands on; its own name is right.
    let name = is("TMUX", "tmux")
        .or_else(|| var("TERM_PROGRAM"))
        .or_else(|| is("WT_SESSION", "windows-terminal"))
        .or_else(|| is("VTE_VERSION", "vte"))
        .or_else(|| var("TERM"))
        .unwrap_or_else(|| "unknown".into());
    let is_remote = var("SSH_CONNECTION").or(var("SSH_TTY")).is_some();
    let name = format!("{}{name}", if is_remote { "ssh-" } else { "" });
    let plain = |c: char| match c.to_ascii_lowercase() {
        c @ ('a'..='z' | '0'..='9' | '.' | '_' | '-') => c,
        _ => '-',
    };
    name.chars().take(LONGEST).map(plain).collect()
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
        assert_eq!(named(""), SETS);
        assert_eq!(named("huge"), SETS);
        assert_eq!(named("braille"), ["braille"]);
        assert_eq!(named(" Octant,half  huge,"), ["half", "octant"]);
        let mut host = MemHost::new();
        assert_eq!(GlyphSets::own(&host), None);
        host.set_env("GAMEBAR_GLYPHS", "octant");
        assert!(GlyphSets::own(&host).unwrap().names().eq(["octant"]));
    }

    #[test]
    fn sets_are_added_and_taken_away_down_to_the_last() {
        let of = |list: &str| GlyphSets::named(list).unwrap();
        assert_eq!(of("half").with(of("octant half")), of("half octant"));
        assert_eq!(
            of("half octant").without(of("half box")),
            Some(of("octant"))
        );
        assert_eq!(of("half").without(of("half")), None);
        assert_eq!(GlyphSets::all().names().count(), SETS.len());
    }

    #[test]
    fn a_terminal_has_one_name_in_every_session() {
        let long = "x".repeat(100);
        for (env, want) in [
            (&[][..], "unknown"),
            (&[("TERM", "xterm-256color")], "xterm-256color"),
            (
                &[("TERM", "xterm-kitty"), ("TERM_PROGRAM", "")],
                "xterm-kitty",
            ),
            (&[("WT_SESSION", "0a-1b")], "windows-terminal"),
            (
                &[("WT_SESSION", "0a-1b"), ("TERM_PROGRAM", "vscode")],
                "vscode",
            ),
            (&[("TERM_PROGRAM", "Apple_Terminal")], "apple_terminal"),
            (&[("TERM_PROGRAM", "a = \"b\"\n[c]")], "a----b---c-"),
            (&[("TERM_PROGRAM", &long)], &long[..LONGEST]),
            (&[("VTE_VERSION", "7600"), ("TERM", "xterm")], "vte"),
            (&[("TMUX", "/tmp/t,1,0"), ("TERM_PROGRAM", "tmux")], "tmux"),
            (&[("SSH_CONNECTION", "1 2"), ("TERM", "xterm")], "ssh-xterm"),
            (&[("SSH_TTY", "/dev/pts/0"), ("TERM", "xterm")], "ssh-xterm"),
        ] {
            let mut host = MemHost::new();
            for (name, value) in env {
                host.set_env(name, value);
            }
            assert_eq!(terminal(&host), want, "{env:?}");
        }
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
