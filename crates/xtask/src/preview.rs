//! The previews of the skins of this repository: what the settings window shows beside their names.

use std::process::ExitCode;

use gamebar_core::glyph_sets::GlyphSets;

use crate::frames::{Shown, Skin, show_busy};
use crate::golden::{SKINS, repository};

/// The columns and lines of a preview.
pub const SIZE: (usize, usize) = (48, 3);
/// The glyph sets that the usual terminals draw today: whoever looks at a preview did not choose
/// theirs yet. Sextants and wedges are of one Unicode block, and terminals add them together.
/// Octants are newer and missing in many fonts.
const SETS: &str = "half,eighths,shade,box,braille,quadrant,sextant,wedge,emoji";

const USAGE: &str = "usage: cargo xtask preview [<glyph set>,…]
  prints the previews of the skins, drawn with the common glyph sets or with those named";

/// The glyph sets a preview is drawn with.
fn common() -> GlyphSets {
    GlyphSets::named(SETS).expect("they are sets")
}

/// The preview of `skin`, drawn with `sets`.
pub fn preview(skin: &Skin, sets: GlyphSets) -> Result<Shown, String> {
    let shown = show_busy(skin, SIZE, sets);
    match &shown.error {
        Some(why) => Err(format!("the preview of {}: {why}", skin.name)),
        None => Ok(shown),
    }
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let sets = match argv {
        [] => common(),
        [names] => GlyphSets::named(names).ok_or(USAGE)?,
        _ => return Err(USAGE.into()),
    };
    for name in SKINS {
        let skin = Skin::open(&repository().join("skins").join(name))?;
        println!("{name}\n{}\x1b[0m", preview(&skin, sets)?.cells);
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use gamebar_core::text::{strip_ansi, vlen};

    use super::*;

    #[test]
    fn every_skin_has_a_preview_of_common_glyphs() {
        for name in SKINS {
            let skin = Skin::open(&repository().join("skins").join(name)).unwrap();
            let cells = preview(&skin, common()).unwrap().cells;
            let text = strip_ansi(&cells).to_string();
            assert!(text.contains(|c: char| !c.is_whitespace()), "{name}");
            assert_eq!(text.lines().count(), SIZE.1, "{name}");
            assert!(text.lines().all(|line| vlen(line) == SIZE.0), "{name}");
            let is_rare = |c| matches!(c, '\u{1cc00}'..='\u{1ceff}' | '\u{1fb70}'..='\u{1fbff}');
            assert!(!text.contains(is_rare), "{name}: {text}");
        }
    }
}
