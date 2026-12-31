//! The previews of the skins of this repository: what the settings window shows beside their names.

use std::process::ExitCode;

use gamebar_core::glyph_sets::GlyphSets;

use crate::frames::{Shown, Skin, show_with};
use crate::golden::{SKINS, repository};

/// The columns and lines of a preview.
pub const SIZE: (usize, usize) = (36, 3);
/// The glyph sets that nearly every terminal draws in one colour: whoever looks at a preview did not
/// choose theirs yet.
const SETS: &str = "half,eighths,shade,box,braille,quadrant";

const USAGE: &str = "usage: cargo xtask preview
  prints the previews of the skins";

/// The preview of `skin`.
pub fn preview(skin: &Skin) -> Result<Shown, String> {
    let sets = GlyphSets::named(SETS).expect("they are sets");
    let shown = show_with(skin, SIZE.0, SIZE.1, None, sets);
    match &shown.error {
        Some(why) => Err(format!("the preview of {}: {why}", skin.name)),
        None => Ok(shown),
    }
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    if !argv.is_empty() {
        return Err(USAGE.into());
    }
    for name in SKINS {
        let skin = Skin::open(&repository().join("skins").join(name))?;
        println!("{name}\n{}\x1b[0m", preview(&skin)?.cells);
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
            let cells = preview(&skin).unwrap().cells;
            let text = strip_ansi(&cells).to_string();
            assert!(text.contains(|c: char| !c.is_whitespace()), "{name}");
            assert_eq!(text.lines().count(), SIZE.1, "{name}");
            assert!(text.lines().all(|line| vlen(line) == SIZE.0), "{name}");
            // Those of the finer sets are all beyond the plane that every font starts with.
            assert!(
                text.chars()
                    .all(|c| c < '\u{1f000}' && !('\u{1cc00}'..='\u{1ceff}').contains(&c)),
                "{name}: {text}"
            );
        }
    }
}
