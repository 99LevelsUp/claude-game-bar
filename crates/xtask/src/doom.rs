//! Tests of `skins/doom`: which face it shows, and that the face is always there.

use std::cell::RefCell;
use std::rc::Rc;

use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::host::FsError;
use gamebar_core::lua::{ErrorKind, Frame, Package, Surface};
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::raster::tile::{Job, Tile, convert};
use gamebar_core::text::JoinedEmoji;

use crate::frames::{Skin, TRIES, show};
use crate::golden::repository;

fn doom() -> Skin {
    Skin::open(&repository().join("skins/doom")).unwrap()
}

/// The skin's package, which notes the images that are converted.
struct Noting {
    inner: Rc<dyn Package>,
    faces: RefCell<Vec<String>>,
}

impl Package for Noting {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.inner.read(path, most)
    }

    fn start(&self, _: u64, job: &Job) -> Option<Result<Tile, String>> {
        self.faces.borrow_mut().push(job.path.clone());
        let file = self.read(&job.path, 1 << 20).unwrap();
        Some(convert(&file, job))
    }
}

/// The faces that are drawn within `seconds`, each once, while the reaction is this one.
fn faces(flash: Option<&str>, health: Option<f64>, seconds: u32) -> Vec<String> {
    let faces = (0..TRIES).find_map(|_| try_faces(flash, health, seconds));
    faces.expect("the scripts have the time they need")
}

/// None when a script ran out of time.
fn try_faces(flash: Option<&str>, health: Option<f64>, seconds: u32) -> Option<Vec<String>> {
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
    let mut values = Values::default();
    if let Some(flash) = flash {
        values.insert("reaction.flash", MetricValue::Enum(flash.into()));
    }
    if let Some(health) = health {
        values.insert("reaction.health", MetricValue::Count(health));
    }
    let values = Rc::new(values);
    for quarter in 0..=4 * seconds {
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
    }
    let mut faces = package.faces.borrow().clone();
    faces.sort();
    faces.dedup();
    Some(faces)
}

/// The face that is drawn when the reaction is this one from the start.
fn face(flash: &str, health: f64) -> String {
    let faces = faces(Some(flash), Some(health), 3);
    assert_eq!(faces.len(), 1, "{flash} {health}: {faces:?}");
    let name = faces[0].strip_prefix("mugshot/").unwrap();
    name.strip_suffix(".png").unwrap().to_owned()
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
fn a_calm_face_glances_around() {
    let all = |health: u32| (0..3).map(move |glance| format!("mugshot/STFST{health}{glance}.png"));
    assert_eq!(faces(None, Some(3.0), 30), all(3).collect::<Vec<_>>());
    // Before anything is known the marine is healthy.
    assert_eq!(faces(None, None, 30), all(0).collect::<Vec<_>>());
}

#[test]
fn the_face_is_whole_wherever_there_is_room_for_one() {
    let skin = doom();
    for width in (58..100).chain((100..=200).step_by(9)) {
        for height in 1..=5 {
            let shown = show(&skin, width, height, None);
            assert_eq!(shown.error, None, "{width}x{height}");
            let line = shown.rects.lines().find_map(|l| l.split_once(" face "));
            assert_eq!(line.is_some(), height > 2, "{width}x{height}");
            // After its place and size stands what there was no room for.
            let is_whole = line.is_none_or(|(_, at)| at.split(' ').count() == 2);
            assert!(is_whole, "{width}x{height}: {line:?}");
        }
    }
}
