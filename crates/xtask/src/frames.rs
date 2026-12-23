//! A skin drawn from fixed metrics by a fixed clock, so that the same skin always gives the same.

use std::path::Path;
use std::rc::Rc;

use gamebar::skin_package::SkinPackage;
use gamebar::skins::folder;
use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{ErrorKind, Frame, Package, Param, Script, Surface, Vars};
use gamebar_core::metrics::catalogue::CATALOGUE;
use gamebar_core::metrics::value::MetricValue::{
    Count, Counts, Duration, Enum, Items, Money, Percent, Ratio, Series, Time,
};
use gamebar_core::metrics::value::{Item, MetricValue, Values};
use gamebar_core::text::JoinedEmoji;

/// How many refreshes there are, a second apart. The histories and trends need more than one.
const REFRESHES: u32 = 4;
/// How often it is tried on a machine so busy that a script runs out of its time.
const TRIES: usize = 20;

/// What a skin shows under the prompt.
#[derive(Debug, PartialEq)]
pub struct Shown {
    /// Each element's column, row, width and height, and what there was no room for.
    pub rects: String,
    /// The lines as they go to the terminal.
    pub cells: String,
    pub error: Option<String>,
}

/// The skin in a folder that has its name.
pub struct Skin {
    pub name: String,
    pub package: Rc<dyn Package>,
    pub params: Vec<Param>,
}

impl Skin {
    pub fn open(dir: &Path) -> Result<Skin, String> {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let failed = |why| format!("{}: {why}", dir.display());
        let folder = folder::load(name, dir.into(), None).map_err(failed)?;
        Ok(Skin {
            name: name.into(),
            package: Rc::new(SkinPackage::new(dir.into(), false)),
            params: folder.manifest.params(),
        })
    }
}

fn items(field: &'static str, all: &[(&str, &str)]) -> MetricValue {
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

fn task(key: &str, status: &str, title: &str) -> Item {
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
    let mut shown = try_show(skin, width, height, without);
    for _ in 1..TRIES {
        match shown {
            Some(shown) => return shown,
            None => shown = try_show(skin, width, height, without),
        }
    }
    shown.unwrap_or_else(|| Shown {
        rects: String::new(),
        cells: String::new(),
        error: Some("the scripts ran out of time each time they were tried".into()),
    })
}

/// None when a script ran out of time, which another try may not do.
fn try_show(skin: &Skin, width: usize, height: usize, without: Option<&str>) -> Option<Shown> {
    let vars = Vars {
        params: skin.params.clone(),
        ..Vars::default()
    };
    let failed = |error: String| Shown {
        rects: String::new(),
        cells: String::new(),
        error: Some(error),
    };
    let script = match Script::load(skin.package.clone(), vars) {
        Ok(script) => script,
        Err(e) => return (e.kind != ErrorKind::Budget).then(|| failed(e.message)),
    };
    for n in 1..=REFRESHES {
        script.frame(&Frame {
            now: f64::from(n),
            values: Some(Rc::new(values(n, without))),
            surfaces: &[(Surface::Under, width, height)],
            glyphs: GlyphSets::default(),
            joined: JoinedEmoji::default(),
        });
        if let Some(e) = script.error(Surface::Under) {
            return (e.kind != ErrorKind::Budget).then(|| failed(e.message));
        }
    }
    let mut cells = Cells::new(width, height);
    script.draw(Surface::Under, &mut cells);
    let line = |line: String| line + "\n";
    Some(Shown {
        rects: script
            .layout(Surface::Under)
            .into_iter()
            .map(line)
            .collect(),
        cells: cells.lines().into_iter().map(line).collect(),
        error: None,
    })
}
