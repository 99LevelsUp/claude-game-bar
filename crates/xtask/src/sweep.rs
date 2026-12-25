//! A skin at every size: where it fails, and what there is no room for. It writes nothing, and what
//! it finds is no failure: which of it matters, whoever makes the skin decides.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::process::ExitCode;

use crate::frames::{Skin, show};

const USAGE: &str = "usage: cargo xtask sweep <the folder of a skin>
  draws it from 58x1 to 200x5 and says what fails, is dropped or is cut";

const WIDTHS: RangeInclusive<usize> = 58..=200;
const HEIGHTS: RangeInclusive<usize> = 1..=5;

/// `widths`, which are in order, as ranges.
fn ranges(widths: &[usize]) -> String {
    let mut all: Vec<(usize, usize)> = Vec::new();
    for &width in widths {
        match all.last_mut() {
            Some((_, last)) if *last + 1 == width => *last = width,
            _ => all.push((width, width)),
        }
    }
    let text = |(first, last): &(usize, usize)| match first == last {
        true => format!("{first}"),
        false => format!("{first}-{last}"),
    };
    all.iter().map(text).collect::<Vec<_>>().join(", ")
}

/// What is wrong at a size, from the lines about its layout.
fn wrong(rects: &str) -> impl Iterator<Item = String> {
    rects.lines().filter_map(|line| {
        if line.ends_with(", dropped") {
            return Some(line.trim().to_owned());
        }
        // From the end, for a name can hold anything. Without its place, so that the same cut at many
        // sizes is told of once.
        let mut place = line.trim();
        while let Some((before, by)) = place.rsplit_once(", shrunk from ") {
            let is_it = |(n, unit): (&str, &str)| n.parse::<usize>().is_ok() && !unit.contains(' ');
            if !by.split_once(' ').is_some_and(is_it) {
                break;
            }
            place = before;
        }
        if place == line.trim() {
            return None;
        }
        let name = place.rsplitn(3, ' ').nth(2)?;
        Some(format!("{name}, cut"))
    })
}

fn sweep(skin: &Skin, sizes: RangeInclusive<usize>) -> BTreeMap<(usize, String), Vec<usize>> {
    let mut found = BTreeMap::<_, Vec<_>>::new();
    for height in HEIGHTS {
        for width in sizes.clone() {
            let shown = show(skin, width, height, None);
            let errors = shown.all_errors.iter().map(|e| format!("error: {e}"));
            for what in wrong(&shown.all_rects).chain(errors) {
                let widths = found.entry((height, what)).or_default();
                if widths.last() != Some(&width) {
                    widths.push(width);
                }
            }
        }
    }
    found
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let [dir] = argv else {
        return Err(USAGE.into());
    };
    let dir = Path::new(dir).canonicalize();
    let skin = Skin::open(&dir.map_err(|e| format!("{}: {e}", argv[0]))?)?;
    let found = sweep(&skin, WIDTHS);
    println!("{}: {} findings", skin.name, found.len());
    for ((height, what), widths) in &found {
        println!("{height} rows, {} columns: {what}", ranges(widths));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gamebar_core::host::FsError;
    use gamebar_core::lua::Package;
    use gamebar_core::skin_manifest::Manifest;

    use super::*;

    struct Text(&'static str);

    impl Package for Text {
        fn read(&self, _: &str, _: usize) -> Result<Vec<u8>, FsError> {
            Ok(self.0.into())
        }
    }

    fn skin(script: &'static str) -> Skin {
        let manifest = "name = 'narrow'\nversion = '1.0.0'\ndescription = ''\ncontract = 1";
        Skin {
            name: "narrow".into(),
            package: Rc::new(Text(script)),
            manifest: Manifest::parse(manifest).unwrap(),
        }
    }

    #[test]
    fn what_there_is_no_room_for_at_first_is_told_of_too() {
        let skin = skin(
            "surfaces.under = function()
                local t = text { value = string.rep('a', 60), min_ch_width = 60 }
                animate(function() wait(1) t.min_ch_width = 1 t.value = 'a' end)
                return t end",
        );
        let shown = show(&skin, 58, 1, None);
        assert_eq!(wrong(&shown.rects).count(), 0, "{shown:?}");
        let found = sweep(&skin, 58..=58);
        assert_eq!(found.len(), HEIGHTS.count(), "{found:?}");
    }

    #[test]
    fn what_fails_hides_nothing_else() {
        let skin = skin(
            "surfaces.under = function()
                animate(function() error('one') end)
                animate(function() wait(1) error('two') end)
                return text { value = string.rep('a', 60), min_ch_width = 60 } end",
        );
        let found = sweep(&skin, 58..=58);
        for part in ["one", "two", "text, cut"] {
            let is_it = |(height, what): &(usize, String)| *height == 1 && what.contains(part);
            assert!(found.keys().any(is_it), "{part}: {found:?}");
        }
        // Nor does a script that runs out of time, be it at once.
        for script in [
            "surfaces.under = function()
                animate(function() wait(1) while true do end end)
                return text { value = string.rep('a', 60), min_ch_width = 60 } end",
            "surfaces.under = function()
                animate(function() while true do end end)
                return text { value = string.rep('a', 60), min_ch_width = 60 } end",
        ] {
            let shown = show(&self::skin(script), 58, 1, None);
            assert!(wrong(&shown.all_rects).count() > 0, "{shown:?}");
            assert!(
                shown.all_errors[0].ends_with("ran past its 5 ms"),
                "{shown:?}"
            );
        }
    }

    #[test]
    fn what_fails_is_dropped_or_is_cut_is_told_of() {
        let skin = skin(
            "surfaces.under = function(room)
                if room.ch_height == 5 then error('five') end
                return row { text { value = string.rep('a', 60), min_ch_width = 60 },
                    text { value = 'bb', name = 'b\\27', min_ch_width = 2, priority = 1 } } end",
        );
        let found = sweep(&skin, 58..=64);
        let of = |height, part: &str| {
            let mut found = found
                .iter()
                .filter(|((h, what), _)| *h == height && what.contains(part));
            found.next().map(|(_, widths)| ranges(widths))
        };
        assert_eq!(of(1, ", dropped").as_deref(), Some("58-61"));
        assert_eq!(of(1, "text, cut").as_deref(), Some("58-59"));
        assert_eq!(of(5, "five").as_deref(), Some("58-64"));
        assert_eq!(ranges(&[1, 2, 3, 5, 7, 8]), "1-3, 5, 7-8");
        let is_clean = |(_, what): &(usize, String)| !what.contains(char::is_control);
        assert!(found.keys().all(is_clean), "{found:?}");
    }

    #[test]
    fn an_image_that_cannot_be_drawn_is_told_of() {
        let found = sweep(
            &skin("surfaces.under = function() return image { src = 'a.png' } end"),
            58..=58,
        );
        let is_it = |(_, what): &&(usize, String)| what.starts_with("error: a.png: ");
        assert_eq!(
            found.keys().filter(is_it).count(),
            HEIGHTS.count(),
            "{found:?}"
        );
    }

    #[test]
    fn a_name_that_reads_like_a_finding_is_none() {
        let lines = "  cpu, shrunk 0,0 58x1, shrunk from 60 columns, shrunk from 2 rows
  a b c, shrunk from it 0,0 5x1
  b, dropped 0,0 5x1";
        let found: Vec<_> = wrong(lines).collect();
        assert_eq!(found, ["cpu, shrunk, cut"]);
    }

    /// The blocks of `text` in the language `of`.
    fn blocks<'a>(text: &'a str, of: &str) -> Vec<&'a str> {
        let parts = text.split("```").skip(1).step_by(2);
        parts.filter_map(|p| p.strip_prefix(of)).collect()
    }

    #[test]
    fn the_examples_in_the_guide_draw() {
        let guide = include_str!("../../../docs/skins.md").replace("\r\n", "\n");
        let manifest = blocks(&guide, "toml\n");
        let scripts = blocks(&guide, "luau\n");
        assert_eq!((manifest.len(), scripts.len()), (1, 4));
        let shows = ["USAGE", "\x1b[48;2;", "●", "at most 4"];
        for (script, shown) in scripts.iter().zip(shows) {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("gauges");
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("manifest.toml"), manifest[0]).unwrap();
            std::fs::write(dir.join("skin.luau"), script).unwrap();
            for face in ["calm.png", "hurt.png"] {
                let from = crate::golden::repository().join("skins/test").join(face);
                std::fs::copy(from, dir.join(face)).unwrap();
            }
            let skin = Skin::open(&dir).unwrap();
            let [_, large] = [(58, 1), (120, 5)].map(|(width, height)| {
                let drawn = show(&skin, width, height, None);
                assert_eq!(drawn.all_errors, [""; 0], "{script}");
                drawn.cells
            });
            assert!(large.contains(shown), "{shown}: {large}");
        }
    }

    #[test]
    fn a_downloaded_folder_is_opened_by_the_name_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("doom@1.0.0");
        std::fs::create_dir(&dir).unwrap();
        let manifest = "name = 'doom'\nversion = '1.0.0'\ndescription = ''\ncontract = 1";
        std::fs::write(dir.join("manifest.toml"), manifest).unwrap();
        std::fs::write(dir.join("skin.luau"), "").unwrap();
        assert_eq!(Skin::open(&dir).unwrap().name, "doom");
    }
}
