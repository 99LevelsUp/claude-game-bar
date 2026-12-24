//! Tests of `skins/doom`: which face it shows, and that the face is always there.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::host::FsError;
use gamebar_core::lua::{ErrorKind, Frame, Package, Surface};
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::raster::tile::{Job, Tile, convert};
use gamebar_core::text::{JoinedEmoji, strip_ansi};

use crate::frames::{Skin, TRIES, show};
use crate::golden::repository;

fn doom() -> Skin {
    Skin::open(&repository().join("skins/doom")).unwrap()
}

/// The skin's package, which notes the images that are converted, each once.
struct Noting {
    inner: Rc<dyn Package>,
    faces: RefCell<Vec<String>>,
}

impl Package for Noting {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.inner.read(path, most)
    }

    fn start(&self, _: u64, job: &Job) -> Option<Result<Tile, String>> {
        let tile = convert(&self.read(&job.path, 1 << 20).unwrap(), job).unwrap();
        let name = job.path.strip_prefix("mugshot/").unwrap();
        let name = name.strip_suffix(".png").unwrap();
        self.faces.borrow_mut().push(name.into());
        Some(Ok(tile))
    }
}

/// Draws `skin` in 80 times 5 cells four times a second, with each of `steps` for some seconds, and
/// calls `each` with the quarter of a second and the lines. None when a script ran out of time.
fn play(
    skin: &Skin,
    glyphs: GlyphSets,
    steps: &[(Values, u32)],
    mut each: impl FnMut(u32, Vec<String>),
) -> Option<()> {
    let script = match skin.load() {
        Err(e) if e.kind == ErrorKind::Budget => return None,
        script => script.unwrap(),
    };
    let quarters = steps.iter().flat_map(|(values, seconds)| {
        let values = Rc::new(values.clone());
        (0..4 * seconds).map(move |_| values.clone())
    });
    for (quarter, values) in (0..).zip(quarters) {
        script.frame(&Frame {
            now: f64::from(quarter) / 4.0,
            values: Some(values),
            surfaces: &[(Surface::Under, 80, 5)],
            glyphs,
            joined: JoinedEmoji::default(),
        });
        if let Some(e) = script.error(Surface::Under) {
            assert_eq!(e.kind, ErrorKind::Budget, "{}", e.message);
            return None;
        }
        let mut cells = Cells::new(80, 5);
        script.draw(Surface::Under, &mut cells);
        assert_eq!(script.take_notices(), Vec::<String>::new());
        each(quarter, cells.lines());
    }
    Some(())
}

/// What the first try gives in which no script ran out of time.
fn tried<T>(attempt: impl Fn() -> Option<T>) -> T {
    let done = (0..TRIES).find_map(|_| attempt());
    done.expect("the scripts have the time they need")
}

fn reaction(flash: Option<&str>, health: f64) -> Values {
    let flash = flash.map(|flash| ("reaction.flash", MetricValue::Enum(flash.into())));
    let health = ("reaction.health", MetricValue::Count(health));
    flash.into_iter().chain([health]).collect()
}

/// The faces that are new at each quarter of a second, each with that quarter.
fn faces(steps: &[(Values, u32)]) -> Vec<(u32, String)> {
    tried(|| {
        let skin = doom();
        let package = Rc::new(Noting {
            inner: skin.package.clone(),
            faces: RefCell::default(),
        });
        let skin = Skin {
            package: package.clone(),
            ..skin
        };
        let mut faces = Vec::new();
        play(&skin, GlyphSets::default(), steps, |quarter, _| {
            let new = package.faces.take().into_iter();
            faces.extend(new.map(|face| (quarter, face)));
        })?;
        Some(faces)
    })
}

/// The one face that is drawn while the reaction is this one.
fn face(flash: &str, health: f64) -> String {
    let mut faces = faces(&[(reaction(Some(flash), health), 3)]);
    assert_eq!(faces.len(), 1, "{flash} {health}: {faces:?}");
    faces.remove(0).1
}

#[test]
fn the_face_is_that_of_the_expression_and_the_health() {
    for health in 0..=4 {
        let of = |flash| face(flash, f64::from(health));
        assert_eq!(of("ouch"), format!("STFOUCH{health}"));
        assert_eq!(of("kill"), format!("STFKILL{health}"));
        assert_eq!(of("evl"), format!("STFEVL{health}"));
        assert_eq!(of("tl"), format!("STFTL{health}0"));
        assert_eq!(of("tr"), format!("STFTR{health}0"));
        assert_eq!(of("other"), format!("STFST{health}1"));
        assert_eq!(of("dead"), "STFDEAD0");
        assert_eq!(of("god"), "STFGOD0");
    }
}

#[test]
fn the_face_follows_what_happens() {
    let faces = faces(&[
        (reaction(Some("ouch"), 1.0), 1),
        (reaction(None, 1.0), 1),
        (reaction(Some("kill"), 2.0), 1),
        (reaction(Some("ouch"), 2.0), 1),
        (reaction(Some("dead"), 4.0), 1),
    ]);
    let when = |name: &str| {
        let of = faces.iter().find(|(_, face)| face == name);
        of.unwrap_or_else(|| panic!("no {name} in {faces:?}")).0
    };
    for (name, second) in [
        ("STFOUCH1", 0),
        ("STFST11", 1),
        ("STFKILL2", 2),
        ("STFOUCH2", 3),
        ("STFDEAD0", 4),
    ] {
        // It looks four times a second.
        let quarter = when(name);
        assert!(
            (4 * second..=4 * second + 1).contains(&quarter),
            "{faces:?}"
        );
    }
    assert_eq!(faces.len(), 5, "{faces:?}");
}

#[test]
fn a_calm_face_looks_elsewhere_every_two_seconds() {
    let (changes, looks) = tried(|| {
        let mut looks = BTreeSet::new();
        let mut last = None;
        let mut changes = Vec::new();
        let steps = [(reaction(None, 2.0), 12)];
        play(&doom(), GlyphSets::default(), &steps, |quarter, lines| {
            if last.as_ref().is_some_and(|last| *last != lines) {
                changes.push(quarter);
            }
            looks.insert(lines.clone());
            last = Some(lines);
        })?;
        Some((changes, looks.len()))
    });
    assert_eq!((changes.len(), looks), (5, 3), "{changes:?}");
    for (quarter, second) in changes.iter().zip([2, 4, 6, 8, 10]) {
        assert!(
            (4 * second..=4 * second + 1).contains(quarter),
            "{changes:?}"
        );
    }
}

#[test]
fn a_count_that_comes_later_is_whole() {
    let none = Values::default();
    let some = Values::from_iter([
        ("agents.running", MetricValue::Count(7.0)),
        (
            "tasks.progress",
            MetricValue::Ratio {
                done: 12.0,
                total: 34.0,
            },
        ),
        ("activity.errors", MetricValue::Count(56.0)),
        ("git.added", MetricValue::Count(789.0)),
        ("git.removed", MetricValue::Count(987.0)),
        ("git.changed", MetricValue::Count(1234.0)),
        ("git.ahead", MetricValue::Count(43.0)),
        ("git.behind", MetricValue::Count(21.0)),
    ]);
    let steps = [(none, 4), (some, 4)];
    let words = GlyphSets::named("half,eighths").unwrap();
    for (glyphs, marks) in [
        (GlyphSets::default(), ["👹", "🎯", "💢"]),
        (words, ["ag", "tk", "err"]),
    ] {
        let lines = tried(|| {
            let mut all = Vec::new();
            play(&doom(), glyphs, &steps, |_, lines| {
                all.push(strip_ansi(&lines.join("\n")));
            })?;
            Some(all)
        });
        let (before, after) = (&lines[15], &lines[31]);
        for (mark, count) in marks.into_iter().zip(["7 ", "12/34 ", "56 "]) {
            assert!(before.contains(&format!("{mark} - ")), "{mark}: {before}");
            assert!(
                after.contains(&format!("{mark} {count}")),
                "{mark}: {after}"
            );
        }
        for text in ["+789", "-987", "~1.2k", "↑43", "↓21"] {
            assert!(after.contains(text), "{text}: {after}");
        }
    }
}

#[test]
fn the_face_is_whole_and_in_the_middle_wherever_there_is_room() {
    let skin = doom();
    let sizes = (58..100).chain(130..140).chain((100..=240).step_by(10));
    for (width, height) in sizes.flat_map(|w| [1, 2, 3, 4, 5, 9].map(|h| (w, h))) {
        let shown = show(&skin, width, height, None);
        assert_eq!(shown.error, None, "{width}x{height}");
        let line = shown.rects.lines().find_map(|l| l.split_once(" face "));
        assert_eq!(line.is_some(), height > 2, "{width}x{height}");
        let Some((_, at)) = line else {
            continue;
        };
        // After its place and size would stand what there was no room for.
        let numbers = at.split([' ', ',', 'x']).map(str::parse::<usize>);
        let numbers: Result<Vec<_>, _> = numbers.collect();
        let Ok([x, _, columns, rows]) = numbers.as_deref() else {
            panic!("{width}x{height}: {at}");
        };
        assert!(*columns > 3 && *rows > 2, "{width}x{height}: {at}");
        let (before, after) = (*x, width - x - columns);
        assert!(before.abs_diff(after) <= 1, "{width}x{height}: {at}");
    }
}
