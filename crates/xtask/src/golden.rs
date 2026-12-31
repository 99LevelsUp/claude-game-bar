//! Golden frames: what the skins of this repository show at some sizes.
//!
//! For each skin and size `golden/<skin>/` has two files. `<size>.rects` says where each element is
//! and what there was no room for. That is a part of the contract with the skins, so a test compares
//! it exactly, and it changes only together with the skin. `<size>.cells` has the lines as they go
//! to the terminal; a better drawing may change them, and the owner looks at them and accepts them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::frames::{Shown, Skin, show};

const USAGE: &str = "usage: cargo xtask golden check|show|accept|rects
  check   compares the frames with the golden ones
  show    prints the frames
  accept  makes the cells golden, once somebody looked at them
  rects   makes the places of the elements golden, after a change of the skins themselves";

pub const SKINS: [&str; 4] = ["minimal", "test", "doom", "minecraft"];
const SIZES: [(usize, usize); 5] = [(58, 3), (80, 5), (120, 5), (160, 5), (200, 5)];

/// The top of the repository.
pub fn repository() -> PathBuf {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    own.ancestors().nth(2).expect("it is in crates/").into()
}

struct Golden {
    /// The path of its files, without the extension.
    at: PathBuf,
    title: String,
    shown: Shown,
}

fn all() -> Result<Vec<Golden>, String> {
    let root = repository();
    let mut all = Vec::new();
    for name in SKINS {
        let skin = Skin::open(&root.join("skins").join(name))?;
        for (width, height) in SIZES {
            let size = format!("{width}x{height}");
            let shown = show(&skin, width, height, None);
            let title = format!("{name} {size}");
            if let Some(e) = &shown.error {
                return Err(format!("{title}: {e}"));
            }
            all.push(Golden {
                at: root.join("golden").join(name).join(size),
                title,
                shown,
            });
        }
    }
    Ok(all)
}

/// How `now` differs from what is in `file`, by its first line that does; None when it does not.
fn difference(file: &Path, now: &str) -> Option<String> {
    let Ok(golden) = fs::read_to_string(file) else {
        return Some("nothing is golden yet".into());
    };
    if golden == now {
        return None;
    }
    let mut was = golden.split_inclusive('\n');
    let mut is = now.split_inclusive('\n');
    let (n, (was, is)) = (1..)
        .map(|n| (n, (was.next(), is.next())))
        .find(|(_, (was, is))| was != is)?;
    let text = |line: Option<&str>| line.map(|l| l.trim_end_matches(['\r', '\n']).to_owned());
    let (was, is) = (text(was), text(is));
    if was == is {
        return Some(format!("line {n}: only how it ends"));
    }
    let [was, is] = [was, is].map(|line| line.unwrap_or("nothing".into()));
    Some(format!("line {n}\n  was {was}\x1b[0m\n  is  {is}\x1b[0m"))
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    let failed = |e| format!("{}: {e}", file.display());
    fs::create_dir_all(file.parent().expect("it is in a folder")).map_err(failed)?;
    fs::write(file, text).map_err(failed)
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let what = match argv {
        [what] => what.as_str(),
        _ => return Err(USAGE.into()),
    };
    let mut is_same = true;
    for golden in all()? {
        let (rects, cells) = (
            golden.at.with_extension("rects"),
            golden.at.with_extension("cells"),
        );
        match what {
            "check" => {
                for (file, now) in [(&rects, &golden.shown.rects), (&cells, &golden.shown.cells)] {
                    if let Some(how) = difference(file, now) {
                        is_same = false;
                        println!("{}: {how}", file.display());
                    }
                }
            }
            "show" => println!("{}\n{}\x1b[0m", golden.title, golden.shown.cells),
            "accept" => write(&cells, &golden.shown.cells)?,
            "rects" => write(&rects, &golden.shown.rects)?,
            _ => return Err(USAGE.into()),
        }
    }
    Ok(match is_same {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;

    use gamebar_core::host::FsError;
    use gamebar_core::lua::{ENTRY, Package};
    use gamebar_core::metrics::catalogue::CATALOGUE;

    use super::*;

    const TYPES: &str = include_str!("../../../skin-lib/types.d.luau");

    fn test_skin() -> Skin {
        Skin::open(&repository().join("skins/test")).unwrap()
    }

    #[test]
    fn every_element_is_where_it_was() {
        for golden in all().unwrap() {
            let how = difference(&golden.at.with_extension("rects"), &golden.shown.rects);
            assert_eq!(how, None, "{}", golden.title);
        }
    }

    #[test]
    fn a_difference_is_told_of_by_its_line() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.rects");
        let of = |was: &str, is: &str| {
            fs::write(&file, was).unwrap();
            difference(&file, is)
        };
        assert_eq!(of("a\nb\n", "a\nb\n"), None);
        let how = of("a\nb\n", "a\nc\n").unwrap();
        assert!(how.starts_with("line 2\n  was b"), "{how}");
        let how = of("a\n", "a\nb\n").unwrap();
        assert!(how.starts_with("line 2\n  was nothing"), "{how}");
        for (was, is) in [("a\nb", "a\nb\n"), ("a\nb\r\n", "a\nb\n")] {
            assert_eq!(of(was, is).unwrap(), "line 2: only how it ends");
        }
    }

    #[test]
    fn the_test_skin_shows_every_metric() {
        let skin = test_skin();
        let full = show(&skin, 200, 5, None);
        assert_eq!(full.error, None);
        for metric in CATALOGUE {
            let without = show(&skin, 200, 5, Some(metric.key));
            assert_eq!(without.error, None, "without {}", metric.key);
            assert!(without.cells != full.cells, "{} is not shown", metric.key);
        }
    }

    /// The test skin, whose elements call `write` with the name of each property they get. The names
    /// are kept in `noted`, and nothing is written.
    struct Noting {
        inner: Rc<dyn Package>,
        noted: RefCell<BTreeSet<String>>,
    }

    /// What `anchor` takes, which has no type of its own.
    const ANCHOR: &str = "anchor";

    /// Each function that makes an element, with the type of what it takes.
    fn elements() -> Vec<(&'static str, &'static str)> {
        let one = |line: &'static str| {
            let (name, rest) = line.strip_prefix("declare function ")?.split_once("(p: ")?;
            if name == ANCHOR {
                return Some((name, ANCHOR));
            }
            let (kind, _) = rest.split_once("): ")?;
            (rest == format!("{kind}): {kind} & Element")).then_some((name, kind))
        };
        TYPES.lines().filter_map(one).collect()
    }

    /// Stands before the script, on its first line.
    fn note() -> String {
        let start = "local function noted(name, kind, build) return function(p) \
            pcall(write, 'call/' .. name, '') \
            for key in p do if type(key) == 'string' then pcall(write, kind .. '/' .. key, '') end end \
            for _, span in p.spans or {} do for key in span do pcall(write, 'Span/' .. key, '') end end \
            return build(p) end end ";
        let one = |(name, kind)| format!("local {name} = noted('{name}', '{kind}', {name}) ");
        start.to_owned() + &elements().into_iter().map(one).collect::<String>()
    }

    impl Package for Noting {
        fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
            let mut bytes = self.inner.read(path, most)?;
            if path == ENTRY {
                bytes.splice(0..0, note().into_bytes());
            }
            Ok(bytes)
        }

        fn write(&self, path: &str, _: &[u8]) -> Result<(), FsError> {
            self.noted.borrow_mut().insert(path.into());
            Ok(())
        }
    }

    /// The names of the properties in each `export type` of an element.
    fn properties() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
        let kinds = elements().into_iter().map(|(_, kind)| kind);
        let of = |kind| {
            if kind == ANCHOR {
                return (kind, ["left", "center", "right"].into());
            }
            let start = TYPES.find(&format!("export type {kind} = {{")).unwrap();
            let names = TYPES[start..]
                .lines()
                .skip(1)
                .take_while(|l| !l.starts_with('}'));
            let names = names.filter_map(|l| l.trim().split_once(':').map(|(name, _)| name));
            let is_name = |n: &&str| n.chars().all(|c| c.is_ascii_lowercase() || c == '_');
            (kind, names.filter(is_name).collect())
        };
        kinds.chain(["Span"]).map(of).collect()
    }

    #[test]
    fn the_test_skin_uses_every_element_and_property() {
        let skin = test_skin();
        let noting = Rc::new(Noting {
            inner: skin.package.clone(),
            noted: RefCell::default(),
        });
        let skin = Skin {
            package: noting.clone(),
            ..skin
        };
        for (width, height) in SIZES {
            assert_eq!(show(&skin, width, height, None).error, None);
        }
        let noted = noting.noted.borrow();
        let all = properties();
        assert!(all.values().all(|names| names.len() > 2), "{all:?}");
        assert!(elements().len() > 10, "{:?}", elements());
        let called = |name: &str| noted.contains(&format!("call/{name}"));
        let names = elements().into_iter().map(|(name, _)| name);
        let mut missing: Vec<String> = names.filter(|n| !called(n)).map(str::to_owned).collect();
        let elements = || {
            all.iter()
                .filter(|(kind, _)| !["Span", ANCHOR].contains(*kind))
        };
        for (kind, names) in &all {
            for name in names {
                // One that every element has need not be tried with each of them.
                let is_common =
                    !["Span", ANCHOR].contains(kind) && elements().all(|(_, n)| n.contains(name));
                let is_noted = |kind: &str| noted.contains(&format!("{kind}/{name}"));
                if !is_noted(kind) && !(is_common && elements().any(|(kind, _)| is_noted(kind))) {
                    missing.push(format!("{kind}.{name}"));
                }
            }
        }
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn the_test_skin_uses_every_function_of_the_library() {
        let script = skin_text();
        let names = TYPES.lines().filter_map(|l| {
            let name = l.strip_prefix("declare function ")?;
            name.split(['(', '<']).next()
        });
        let names: Vec<_> = names.collect();
        assert!(names.len() > 20, "{names:?}");
        let is_part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let words: BTreeSet<_> = script.split(|c| !is_part(c)).collect();
        // Only a skin in development writes.
        let missing = names
            .iter()
            .filter(|n| **n != "write" && !words.contains(*n));
        assert_eq!(missing.collect::<Vec<_>>(), Vec::<&&str>::new());
    }

    /// The script without its comments.
    fn skin_text() -> String {
        let bytes = test_skin().package.read(ENTRY, 1 << 20).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let code = text
            .lines()
            .map(|l| l.split("--").next().unwrap_or_default());
        code.collect::<Vec<_>>().join("\n")
    }
}
