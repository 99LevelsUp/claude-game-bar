//! Tests of `skins/doom`: which face it shows, and that the face is always there.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::host::FsError;
use gamebar_core::lua::Package;
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::raster::tile::{Job, Tile, convert};
use gamebar_core::text::strip_ansi;

use crate::frames::{Skin, show};
use crate::golden::repository;
use crate::play::play;

const SIZE: (usize, usize) = (80, 5);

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

fn reaction(flash: Option<&str>, health: f64) -> Values {
    let flash = flash.map(|flash| ("reaction.flash", MetricValue::Enum(flash.into())));
    let health = ("reaction.health", MetricValue::Count(health));
    flash.into_iter().chain([health]).collect()
}

/// The faces that are new at each quarter of a second, each with that quarter.
fn faces(steps: &[(Values, u32)]) -> Vec<(u32, String)> {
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
    play(&skin, SIZE, GlyphSets::default(), steps, |quarter, _| {
        let new = package.faces.take().into_iter();
        faces.extend(new.map(|face| (quarter, face)));
    });
    faces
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
    let mut looks = BTreeSet::new();
    let mut last = None;
    let mut changes = Vec::new();
    let steps = [(reaction(None, 2.0), 12)];
    let glyphs = GlyphSets::default();
    play(&doom(), SIZE, glyphs, &steps, |quarter, lines| {
        if last.as_ref().is_some_and(|last| *last != lines) {
            changes.push(quarter);
        }
        looks.insert(lines.clone());
        last = Some(lines);
    });
    assert_eq!((changes.len(), looks.len()), (5, 3), "{changes:?}");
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
        let mut lines = Vec::new();
        play(&doom(), SIZE, glyphs, &steps, |_, now| {
            lines.push(strip_ansi(&now.join("\n")));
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
fn the_model_is_told_with_its_effort_as_a_picture_or_a_word() {
    let model = Values::from_iter([
        ("model.name", MetricValue::text("Opus 5.6")),
        ("model.effort", MetricValue::Enum("medium".into())),
        ("model.permission", MetricValue::Enum("auto".into())),
    ]);
    let words = GlyphSets::named("half,eighths").unwrap();
    for (glyphs, wanted) in [
        (GlyphSets::default(), ["🤖 Opus 5.6 🌓", "⏩ auto"]),
        (words, ["Opus 5.6 medium", "auto"]),
    ] {
        let mut last = String::new();
        play(
            &doom(),
            (110, 5),
            glyphs,
            &[(model.clone(), 1)],
            |_, now| {
                last = strip_ansi(&now.join("\n"));
            },
        );
        for text in wanted {
            assert!(last.contains(text), "{text}: {last}");
        }
    }
    // In a narrow terminal the robot goes, not a part of the name.
    let name = [("model.name", MetricValue::text("Sonnet 5.5"))];
    let model: Values = model.into_iter().chain(name).collect();
    let widths = [
        (80, false),
        (103, false),
        (104, true),
        (134, false),
        (150, true),
    ];
    for (width, has_robot) in widths {
        let mut last = String::new();
        let steps = [(model.clone(), 1)];
        play(
            &doom(),
            (width, 5),
            GlyphSets::default(),
            &steps,
            |_, now| {
                last = strip_ansi(&now.join("\n"));
            },
        );
        assert!(last.contains("Sonnet 5.5 🌓"), "{width}: {last}");
        assert_eq!(last.contains("🤖"), has_robot, "{width}: {last}");
    }
}

/// The last frame of these steps, without its colours.
fn last_frame(width: usize, steps: &[(Values, u32)]) -> String {
    let mut last = String::new();
    play(
        &doom(),
        (width, 5),
        GlyphSets::default(),
        steps,
        |_, now| {
            last = strip_ansi(&now.join("\n"));
        },
    );
    last
}

#[test]
fn a_panel_with_nothing_in_it_is_left_out() {
    let session = |agents: f64, tasks: f64| {
        Values::from_iter([
            ("agents.running", MetricValue::Count(agents)),
            (
                "tasks.progress",
                MetricValue::Ratio {
                    done: 0.0,
                    total: tasks,
                },
            ),
        ])
    };
    let titles = |steps: &[(Values, u32)]| {
        let frame = last_frame(220, steps);
        let titles = frame.lines().next().unwrap().split_whitespace();
        // Between them is the top of the face.
        let titles = titles.filter(|word| word.is_ascii());
        titles.collect::<Vec<_>>().join(" ")
    };
    let all = "MODEL USAGE PROJECT ACTIVITY TASKS AGENTS SYSTEM";
    let idle = "MODEL USAGE PROJECT ACTIVITY SYSTEM";
    assert_eq!(titles(&[(session(0.0, 0.0), 2)]), idle);
    // It comes and goes with a number, for which alone the surface is not built again.
    let work = (session(1.0, 3.0), 2);
    assert_eq!(titles(&[(session(0.0, 0.0), 2), work.clone()]), all);
    assert_eq!(titles(&[work, (session(0.0, 0.0), 2)]), idle);
}

#[test]
fn every_processor_has_its_column() {
    let of = |count: usize| {
        let cores = MetricValue::Series(vec![1.0; count]);
        (Values::from_iter([("system.cores", cores)]), 2)
    };
    for (count, width) in [(4, 160), (12, 160), (32, 220), (64, 280)] {
        // Also when there were fewer before.
        let frame = last_frame(width, &[of(2), of(count)]);
        let line = frame.lines().find(|l| l.contains("🔥")).unwrap();
        assert_eq!(line.matches('█').count(), count, "{line}");
    }
}

#[test]
fn the_graph_of_tools_is_as_many_dots_high_as_tools_ran() {
    let tools = [1, 2, 3, 4, 5, 6, 8, 12, 16, 40];
    let ran = |n: i32| Values::from_iter([("activity.tools", MetricValue::Count(n.into()))]);
    let steps = tools.iter().flat_map(|n| [(ran(*n), 1), (ran(0), 3)]);
    let steps: Vec<_> = steps.collect();
    // Braille, whose dots can be counted.
    let glyphs = GlyphSets::named("half,eighths,braille").unwrap();
    for (rows, wanted) in [
        (3, vec![1, 2, 2, 3, 3, 3, 4, 4, 4, 4]),
        (5, vec![1, 2, 3, 4, 4, 5, 6, 7, 8, 8]),
    ] {
        let mut last = Vec::new();
        play(&doom(), (220, rows), glyphs, &steps, |_, now| last = now);
        let lines: Vec<Vec<char>> = last
            .iter()
            .map(|l| strip_ansi(l).chars().collect())
            .collect();
        let height = |x: usize, half: u32| -> u32 {
            let cells = lines.iter().filter_map(|l| l.get(x));
            let dots = cells.filter(|c| ('\u{2800}'..='\u{28ff}').contains(*c));
            dots.map(|c| (*c as u32 & half).count_ones()).sum()
        };
        let heights = (0..220).flat_map(|x| [height(x, 0x47), height(x, 0xb8)]);
        let heights: Vec<_> = heights.filter(|h| *h > 0).collect();
        assert_eq!(heights, wanted, "{rows}: {last:#?}");
    }

    // It asks for octants: one dot and two dots, each beside an empty place.
    let glyphs = GlyphSets::named("half,eighths,octant,sixteenth").unwrap();
    let mut last = Vec::new();
    play(&doom(), (220, 5), glyphs, &steps[..4], |_, now| last = now);
    let lines: Vec<Vec<char>> = last
        .iter()
        .map(|l| strip_ansi(l).chars().collect())
        .collect();
    let at = |l: &Vec<char>| l.windows(3).position(|w| w == ['r', 'u', 'n']);
    let x = lines.iter().find_map(at).unwrap();
    let shown = lines.iter().flat_map(|l| l.iter().skip(x));
    let shown = shown.filter_map(|c| match c {
        '\u{1cea3}' | '\u{1cea0}' => Some(1),
        '▖' | '▗' => Some(2),
        _ => None,
    });
    assert_eq!(shown.collect::<Vec<_>>(), [1, 2], "{last:#?}");
}

#[test]
fn an_unknown_use_leaves_its_bar_empty() {
    let mut last = Vec::new();
    let steps = [(Values::default(), 2)];
    play(&doom(), (120, 5), GlyphSets::default(), &steps, |_, now| {
        last = now;
    });
    let line = last.iter().find(|l| l.contains("🧠")).unwrap();
    let (_, gauge) = line.split_once("🧠").unwrap();
    // The bar is only its track, `#343a58`, and then comes the panel again.
    let (_, track) = gauge.split_once("48;2;52;58;88m").expect("a track");
    let (track, rest) = track.split_once('\u{1b}').unwrap();
    assert!(track.len() > 2 && track.chars().all(|c| c == ' '), "{line}");
    assert!(
        strip_ansi(&format!("\u{1b}{rest}"))
            .trim_start()
            .starts_with('-'),
        "{line}"
    );
    // So does the skin in a single line, without a bar.
    for rows in [1, 2] {
        play(
            &doom(),
            (120, rows),
            GlyphSets::default(),
            &steps,
            |_, now| {
                last = now;
            },
        );
        let line = strip_ansi(&last.join(" "));
        let (_, used) = line.split_once("🧠").unwrap();
        assert!(used.trim_start().starts_with('-'), "{rows}: {line}");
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
