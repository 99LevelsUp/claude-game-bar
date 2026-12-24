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

/// What the reaction is for some seconds: the expression and the health.
type Reaction = (Option<&'static str>, f64, u32);

/// The faces that are new at each quarter of a second while `reactions` follow one another, each
/// with that quarter.
fn faces(reactions: &[Reaction]) -> Vec<(u32, String)> {
    let faces = (0..TRIES).find_map(|_| try_faces(reactions));
    faces.expect("the scripts have the time they need")
}

/// None when a script ran out of time.
fn try_faces(reactions: &[Reaction]) -> Option<Vec<(u32, String)>> {
    let skin = doom();
    let package = Rc::new(Noting {
        inner: skin.package.clone(),
        faces: RefCell::default(),
    });
    let skin = Skin {
        package: package.clone(),
        ..skin
    };
    let script = match skin.load() {
        Err(e) if e.kind == ErrorKind::Budget => return None,
        script => script.unwrap(),
    };
    let mut faces = Vec::new();
    let mut quarter = 0;
    for (flash, health, seconds) in reactions {
        let mut values = Values::default();
        if let Some(flash) = flash {
            values.insert("reaction.flash", MetricValue::Enum((*flash).into()));
        }
        values.insert("reaction.health", MetricValue::Count(*health));
        let values = Rc::new(values);
        for _ in 0..4 * seconds {
            script.frame(&Frame {
                now: f64::from(quarter) / 4.0,
                values: Some(values.clone()),
                surfaces: &[(Surface::Under, 80, 5)],
                glyphs: GlyphSets::default(),
                joined: JoinedEmoji::default(),
            });
            if let Some(e) = script.error(Surface::Under) {
                assert_eq!(e.kind, ErrorKind::Budget, "{}", e.message);
                return None;
            }
            script.draw(Surface::Under, &mut Cells::new(80, 5));
            assert_eq!(script.take_notices(), Vec::<String>::new());
            let new = package.faces.take().into_iter();
            faces.extend(new.map(|face| (quarter, face)));
            quarter += 1;
        }
    }
    Some(faces)
}

/// The one face that is drawn while the reaction is this one.
fn face(flash: &'static str, health: f64) -> String {
    let mut faces = faces(&[(Some(flash), health, 3)]);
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
        (Some("ouch"), 1.0, 1),
        (None, 1.0, 1),
        (Some("kill"), 2.0, 1),
        (Some("ouch"), 2.0, 1),
        (Some("dead"), 4.0, 1),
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
    // A face that was drawn before is not converted again, so with another health each time.
    let calm: Vec<Reaction> = (0..5).map(|health| (None, f64::from(health), 2)).collect();
    let faces = faces(&calm);
    let glance = |(_, face): &(u32, String)| face.chars().last().unwrap();
    let mut last: Vec<char> = Vec::new();
    for health in 0..5 {
        let of = |(_, face): &&(u32, String)| face.starts_with(&format!("STFST{health}"));
        last.push(faces.iter().filter(of).map(glance).next_back().unwrap());
    }
    assert!(last.windows(2).all(|two| two[0] != two[1]), "{faces:?}");
    let all: BTreeSet<char> = last.into_iter().collect();
    assert_eq!(all, BTreeSet::from(['0', '1', '2']), "{faces:?}");
}

/// The lines after each of `steps`, in a room of 80 times 5 cells; None when a script ran out of
/// time.
fn lines_after(steps: &[Values], glyphs: GlyphSets) -> Option<Vec<String>> {
    let script = match doom().load() {
        Err(e) if e.kind == ErrorKind::Budget => return None,
        script => script.unwrap(),
    };
    let mut now = 0.0;
    let mut lines = Vec::new();
    for values in steps {
        let values = Rc::new(values.clone());
        // Another surface is built only when the values stay for some refreshes.
        for _ in 0..4 {
            now += 1.0;
            script.frame(&Frame {
                now,
                values: Some(values.clone()),
                surfaces: &[(Surface::Under, 80, 5)],
                glyphs,
                joined: JoinedEmoji::default(),
            });
            if let Some(e) = script.error(Surface::Under) {
                assert_eq!(e.kind, ErrorKind::Budget, "{}", e.message);
                return None;
            }
        }
        let mut cells = Cells::new(80, 5);
        script.draw(Surface::Under, &mut cells);
        lines.push(strip_ansi(&cells.lines().join("\n")));
    }
    Some(lines)
}

#[test]
fn a_count_that_comes_later_is_whole() {
    let none = Values::default();
    let some = Values::from_iter([
        ("agents.running", MetricValue::Count(12.0)),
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
        ("git.changed", MetricValue::Count(65.0)),
        ("git.ahead", MetricValue::Count(43.0)),
        ("git.behind", MetricValue::Count(21.0)),
    ]);
    let steps = [none, some];
    let without_emoji = GlyphSets::named("half,eighths").unwrap();
    for glyphs in [GlyphSets::default(), without_emoji] {
        let lines = (0..TRIES).find_map(|_| lines_after(&steps, glyphs));
        let lines = lines.expect("the scripts have the time they need");
        for text in ["12/34", "56", "+789", "-987", "~65", "↑43", "↓21"] {
            assert!(!lines[0].contains(text), "{text}: {}", lines[0]);
            assert!(lines[1].contains(text), "{text}: {}", lines[1]);
        }
    }
}

#[test]
fn the_face_is_whole_and_in_the_middle_wherever_there_is_room() {
    let skin = doom();
    let sizes = (58..100).chain(130..140).chain([160, 200, 240]);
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
