//! The previews of the skins of this repository: what the settings window shows beside their names.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use gamebar::bar::show::MINIMAL;
use gamebar::skins::preview::{Preview, SIZE};
use gamebar_core::glyph_sets::GlyphSets;

use crate::frames::{Shown, Skin, show_busy};
use crate::golden::{SKINS, repository};

/// The glyph sets that the usual terminals draw today: whoever looks at a preview did not choose
/// theirs yet. Sextants and wedges are of one Unicode block, and terminals add them together.
/// Octants are newer and missing in many fonts.
const SETS: &str = "half,eighths,shade,box,braille,quadrant,sextant,wedge,emoji";

const USAGE: &str = "usage: cargo xtask preview [<glyph set>,… | write]
  prints the previews of the skins, drawn with the common glyph sets or with those named
  write  writes the one of the skin that is a part of the bar to where the bar takes it from";

/// The glyph sets a preview is drawn with.
fn common() -> GlyphSets {
    GlyphSets::named(SETS).expect("they are sets")
}

/// The preview of `skin`, drawn with `sets`.
fn preview(skin: &Skin, sets: GlyphSets) -> Result<Shown, String> {
    let shown = show_busy(skin, SIZE, sets);
    match &shown.error {
        Some(why) => Err(format!("the preview of {}: {why}", skin.name)),
        None => Ok(shown),
    }
}

/// The preview of `skin` as the file that lies beside its package.
pub fn file(skin: &Skin) -> Result<String, String> {
    let preview = Preview::new(preview(skin, common())?.runs).value();
    match Preview::of(&preview) {
        Some(_) => Ok(format!("{preview}\n")),
        None => Err(format!("the preview of {} is none for a bar", skin.name)),
    }
}

fn open(name: &str) -> Result<Skin, String> {
    Skin::open(&repository().join("skins").join(name))
}

/// The file of the preview that is a part of the bar.
fn built_in() -> PathBuf {
    repository().join("crates/gamebar/src/bar/minimal.preview.json")
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let sets = match argv {
        [] => common(),
        [write] if write == "write" => {
            let path = built_in();
            let failed = |e| format!("{}: {e}", path.display());
            fs::write(&path, file(&open(MINIMAL)?)?).map_err(failed)?;
            return Ok(ExitCode::SUCCESS);
        }
        [names] => GlyphSets::named(names).ok_or(USAGE)?,
        _ => return Err(USAGE.into()),
    };
    for name in SKINS {
        let skin = open(name)?;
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
            let skin = open(name).unwrap();
            let cells = preview(&skin, common()).unwrap().cells;
            let text = strip_ansi(&cells).to_string();
            assert!(text.contains(|c: char| !c.is_whitespace()), "{name}");
            assert_eq!(text.lines().count(), SIZE.1, "{name}");
            assert!(text.lines().all(|line| vlen(line) == SIZE.0), "{name}");
            let is_rare = |c| matches!(c, '\u{1cc00}'..='\u{1ceff}' | '\u{1fb70}'..='\u{1fbff}');
            assert!(!text.contains(is_rare), "{name}: {text}");
            let file = serde_json::from_str(&file(&skin).unwrap()).unwrap();
            let runs = Preview::of(&file).unwrap();
            let seen = text.trim_end().lines().count();
            assert_eq!(runs.lines().len(), seen, "{name}");
            for (line, runs) in text.lines().zip(runs.lines()) {
                let of_runs: String = runs.iter().map(|run| run.text.as_str()).collect();
                assert_eq!(line, of_runs, "{name}");
            }
        }
    }

    #[test]
    fn the_preview_in_the_bar_is_that_of_the_skin_in_it() {
        let there = fs::read_to_string(built_in()).unwrap();
        let drawn = file(&open(MINIMAL).unwrap()).unwrap();
        // Git may write another end of the line.
        let why = "run cargo xtask preview write";
        assert_eq!(there.trim_end(), drawn.trim_end(), "{why}");
    }
}
