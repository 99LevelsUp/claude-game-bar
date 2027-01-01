//! A skin drawn from fixed metrics by a fixed clock, so that the same skin always gives the same.

use std::path::Path;
use std::rc::Rc;

use gamebar::skin_package::SkinPackage;
use gamebar::skins::folder;
use gamebar_core::cells::{Cells, Run, printable};
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{Frame, Package, Script, ScriptError, StepClock, Surface, Vars};
use gamebar_core::metrics::catalogue::CATALOGUE;
use gamebar_core::metrics::value::MetricValue::{
    Count, Counts, Duration, Enum, Items, Money, Percent, Ratio, Series, Time,
};
use gamebar_core::metrics::value::{Item, MetricValue, Values};
use gamebar_core::raster::pick::Picker;
use gamebar_core::skin_manifest::Manifest;
use gamebar_core::text::JoinedEmoji;

/// How many refreshes there are, a second apart. The histories and trends need more than one.
const REFRESHES: u32 = 4;
/// The tools of the seconds before them, for a skin that shows what a busy minute looked like.
const BUSY: [f64; 60] = [
    0., 1., 1., 2., 1., 0., 0., 1., 3., 4., 6., 4., 2., 1., 0., 0., 0., 1., 2., 2., 4., 8., 9., 6.,
    3., 2., 1., 1., 0., 1., 2., 4., 3., 2., 1., 0., 0., 1., 1., 3., 5., 8., 5., 4., 2., 2., 1., 0.,
    0., 1., 2., 4., 6., 8., 4., 3., 1., 1., 2., 3.,
];

/// What a skin says, as it may be printed.
fn clean(text: &str) -> String {
    printable(text, JoinedEmoji::Together).into_owned()
}

/// What a skin shows under the prompt.
#[derive(Debug, Default, PartialEq)]
pub struct Shown {
    /// Each element's column, row, width and height, and what there was no room for.
    pub rects: String,
    /// The same of each refresh, one after another.
    pub all_rects: String,
    /// The lines as they go to the terminal.
    pub cells: String,
    /// The same as runs of cells.
    pub runs: Vec<Vec<Run>>,
    pub error: Option<String>,
    /// What failed in any refresh.
    pub all_errors: Vec<String>,
}

impl Shown {
    fn failed(error: String) -> Shown {
        let error = clean(&error);
        Shown {
            error: Some(error.clone()),
            all_errors: vec![error],
            ..Shown::default()
        }
    }
}

/// The skin in a folder that has its name, or its name and version.
pub struct Skin {
    pub name: String,
    pub package: Rc<dyn Package>,
    pub manifest: Manifest,
}

impl Skin {
    pub fn open(dir: &Path) -> Result<Skin, String> {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let name = name.split('@').next().unwrap_or_default();
        let failed = |why| format!("{}: {why}", dir.display());
        let folder = folder::load(name, dir.into(), None).map_err(failed)?;
        Ok(Skin {
            name: name.into(),
            package: Rc::new(SkinPackage::new(dir.into(), false)),
            manifest: folder.manifest,
        })
    }

    pub fn load(&self) -> Result<Script, ScriptError> {
        let vars = Vars {
            params: self.manifest.params(),
            ..Vars::default()
        };
        // So many steps for each call, on every computer.
        let clock = StepClock::new(std::time::Duration::from_nanos(200));
        Script::load(self.package.clone(), vars, Rc::new(clock))
    }
}

pub fn items(field: &'static str, all: &[(&str, &str)]) -> MetricValue {
    let item = |(key, text): &(&str, &str)| Item {
        key: (*key).into(),
        fields: vec![(field, MetricValue::text(*text))],
    };
    Items(all.iter().map(item).collect())
}

fn agent(key: &str, label: &str, seconds: f64) -> Item {
    Item {
        key: key.into(),
        fields: vec![
            ("label", MetricValue::text(label)),
            ("elapsed", Duration(seconds)),
        ],
    }
}

pub fn task(key: &str, status: &str, title: &str) -> Item {
    Item {
        key: key.into(),
        fields: vec![
            ("status", Enum(status.into())),
            ("title", MetricValue::text(title)),
        ],
    }
}

/// The value of the metric `key` at the refresh `n`; None for one that is not known here.
fn value(key: &str, n: f64) -> Option<MetricValue> {
    Some(match key {
        "model.name" => MetricValue::text("Opus 5.5"),
        "model.effort" => Enum("high".into()),
        "model.style" => MetricValue::text("Concise"),
        "model.permission" => Enum("plan".into()),
        "model.advisor" => MetricValue::text("Fable 5"),
        "model.family" => items(
            "name",
            &[
                ("opus", "Opus 5.5"),
                ("sonnet", "Sonnet 5"),
                ("haiku", "Haiku 5"),
            ],
        ),
        "context.size" => MetricValue::text("1M"),
        "context.used" => Percent(40.0 + n),
        "limits.per5h" => Percent(72.0),
        "limits.per7d" => Percent(31.0),
        "limits.reset5h" => Duration(8000.0),
        "limits.reset7d" => Duration(200_000.0),
        "limits.headroom" => Percent(64.0 - n),
        "session.cost" => Money(12.34),
        "session.id" => MetricValue::text("0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9"),
        "session.duration" => Duration(5025.0),
        "project.folder" => MetricValue::text("project"),
        "git.branch" => MetricValue::text("feat/a-name-that-is-long"),
        "git.changed" => Count(12.0),
        "git.ahead" => Count(3.0),
        "git.behind" => Count(1.0),
        "git.work" => Counts(vec![("changed", 12.0), ("ahead", 3.0), ("behind", 1.0)]),
        "git.added" => Count(345.0),
        "git.removed" => Count(67.0),
        "git.pr" => Enum("open".into()),
        "activity.tools" => Count(2.0),
        "activity.errors" => Count(1.0),
        "agents.running" => Count(2.0),
        "agents.list" => Items(vec![
            agent("1", "reviewer", 75.0),
            agent("2", "searcher", 9.0),
        ]),
        "tasks.progress" => Ratio {
            done: 2.0,
            total: 6.0,
        },
        "tasks.list" => Items(vec![
            task("1", "completed", "read the code"),
            task("2", "completed", "write the test"),
            task("3", "in_progress", "change the renderer"),
            task("4", "pending", "run the checks"),
            task("5", "pending", "update the documents"),
            task("6", "pending", "ask for a review"),
        ]),
        "system.memory" => Percent(48.0),
        "system.disk" => Percent(83.0),
        "system.cpu" => Percent(20.0 * n),
        "system.cores" => Series(vec![0.1, 0.9, 0.5, 0.3, 0.7, 1.0]),
        "system.clock" => Time(13.0 * 3600.0 + 37.0 * 60.0),
        "system.gitbash" => Count(4.0),
        "reaction.expression" => Enum("neutral".into()),
        "reaction.flash" => Enum("ouch".into()),
        "reaction.health" => Count(3.0),
        _ => return None,
    })
}

/// Every metric of the catalogue at the refresh `n`, except `without`.
fn values(n: u32, without: Option<&str>) -> Values {
    let known = CATALOGUE.iter().filter(|m| Some(m.key) != without);
    let known = known.map(|m| {
        let value = value(m.key, f64::from(n));
        (
            m.key,
            value.unwrap_or_else(|| panic!("{} has no value here", m.key)),
        )
    });
    known.collect()
}

/// What `skin` shows in a room of `width` times `height` cells, without the metric `without`.
pub fn show(skin: &Skin, width: usize, height: usize, without: Option<&str>) -> Shown {
    show_after(&[], skin, (width, height), without, GlyphSets::default())
}

/// What `skin` shows in a room of `size` after a busy minute, with the glyph sets `glyphs` alone.
pub fn show_busy(skin: &Skin, size: (usize, usize), glyphs: GlyphSets) -> Shown {
    show_after(&BUSY, skin, size, None, glyphs)
}

/// What `skin` shows after so many tools in each second of `before`.
fn show_after(
    before: &[f64],
    skin: &Skin,
    (width, height): (usize, usize),
    without: Option<&str>,
    glyphs: GlyphSets,
) -> Shown {
    let script = match skin.load() {
        Ok(script) => script,
        Err(e) => return Shown::failed(e.message),
    };
    let line = |line: String| line + "\n";
    let mut rects = String::new();
    let mut all_rects = String::new();
    let mut all_errors = Vec::new();
    let mut cells = Cells::new(width, height);
    let calm = (1..=REFRESHES).map(|n| (n, None));
    let all = before.iter().map(|tools| (1, Some(*tools))).chain(calm);
    for (now, (n, tools)) in (1..).zip(all) {
        let mut values = values(n, without);
        if let Some(tools) = tools {
            values.insert("activity.tools", Count(tools));
        }
        script.frame(&Frame {
            now: f64::from(now),
            values: Some(Rc::new(values)),
            surfaces: &[(Surface::Under, width, height)],
            glyphs,
            joined: JoinedEmoji::default(),
        });
        let lines = script.layout(Surface::Under).into_iter();
        rects = lines.map(|l| line(clean(&l))).collect();
        all_rects += &rects;
        if let Some(e) = script.error(Surface::Under) {
            let error = clean(&e.message);
            if !all_errors.contains(&error) {
                all_errors.push(error);
            }
        }
        // An image that cannot be drawn is found when it is.
        cells = Cells::new(width, height);
        script.draw(Surface::Under, &mut cells);
        all_errors.extend(script.take_notices().iter().map(|notice| clean(notice)));
    }
    if let Some(error) = all_errors.first() {
        return Shown {
            error: Some(error.clone()),
            all_rects,
            all_errors,
            ..Shown::default()
        };
    }
    let mut picker = Picker::default();
    picker.use_sets(glyphs);
    Shown {
        rects,
        all_rects,
        runs: cells.runs_with(&mut picker),
        cells: cells
            .lines_with(&mut picker)
            .into_iter()
            .map(line)
            .collect(),
        error: None,
        all_errors,
    }
}
