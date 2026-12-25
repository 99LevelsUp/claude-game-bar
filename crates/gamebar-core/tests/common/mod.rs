//! A skin in memory, driven frame by frame.

// Every test file uses another part of it.
#![allow(dead_code)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gamebar_core::cells::Cells;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::host::FsError;
use gamebar_core::lua::{Change, Clock, Frame, Package, Script, StepClock, Surface, Vars};
use gamebar_core::metrics::value::{MetricValue, Values};
use gamebar_core::text::{JoinedEmoji, strip_ansi};

pub struct OneFile(pub String);

/// The clock of the tests that are not about time: a script has so many steps, on every computer.
pub fn clock() -> Rc<StepClock> {
    Rc::new(StepClock::new(Duration::from_nanos(200)))
}

impl Package for OneFile {
    fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, FsError> {
        match path {
            "skin.luau" => Ok(self.0.clone().into_bytes()),
            _ => Err(FsError::NotFound),
        }
    }
}

/// Real time, of which the processor worked for nobody: only the longest limits hold.
struct RealTime(Instant);

impl Clock for RealTime {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn worked(&self) -> Duration {
        Duration::ZERO
    }
}

pub struct Skin {
    pub script: Script,
    pub now: Cell<f64>,
    pub glyphs: Cell<GlyphSets>,
}

pub fn values(list: &[(&'static str, MetricValue)]) -> Option<Rc<Values>> {
    Some(Rc::new(list.iter().cloned().collect()))
}

impl Skin {
    pub fn new(source: &str) -> Skin {
        Skin::with_vars(source, Vars::default())
    }

    pub fn with_vars(source: &str, vars: Vars) -> Skin {
        Skin::with_clock(source, vars, clock())
    }

    /// A skin that is stopped when it takes long in fact, whatever it does.
    pub fn in_real_time(source: &str) -> Skin {
        Skin::with_clock(source, Vars::default(), Rc::new(RealTime(Instant::now())))
    }

    fn with_clock(source: &str, vars: Vars, clock: Rc<dyn Clock>) -> Skin {
        let script = Script::load(Rc::new(OneFile(source.to_owned())), vars, clock);
        Skin {
            script: script.unwrap_or_else(|e| panic!("{e}")),
            now: Cell::new(0.0),
            glyphs: Cell::default(),
        }
    }

    /// A skin whose function under the prompt returns `tree`.
    pub fn showing(tree: &str) -> Skin {
        Skin::new(&format!("surfaces.under = function(s) return {tree} end"))
    }

    pub fn frame_on(&self, surfaces: &[(Surface, usize, usize)], values: Option<Rc<Values>>) {
        self.now.set(self.now.get() + 1.0);
        self.script.frame(&Frame {
            now: self.now.get(),
            values,
            surfaces,
            glyphs: self.glyphs.get(),
            joined: JoinedEmoji::default(),
        });
    }

    /// A frame a second after the last one, on the surface under the prompt alone.
    pub fn frame(&self, values: Option<Rc<Values>>) -> Change {
        self.frame_on(&[(Surface::Under, 80, 5)], values);
        self.script.take_change(Surface::Under)
    }

    pub fn refresh(&self, list: &[(&'static str, MetricValue)]) -> Change {
        self.frame(values(list))
    }

    pub fn outline(&self) -> String {
        self.script.outline(Surface::Under).unwrap_or_default()
    }

    /// The text on the first cells of the surface, without the spaces at the end of its lines.
    pub fn drawn(&self, width: usize, height: usize) -> String {
        let lines = self.ansi(width, height);
        let plain = lines.iter().map(|l| strip_ansi(l));
        plain.map(|l| format!("{}\n", l.trim_end())).collect()
    }

    /// The first cells of the surface as they go to the terminal.
    pub fn ansi(&self, width: usize, height: usize) -> Vec<String> {
        let mut cells = Cells::new(width, height);
        self.script.draw(Surface::Under, &mut cells);
        cells.lines()
    }

    pub fn error(&self) -> String {
        let error = self.script.error(Surface::Under);
        error.map(|e| e.message).unwrap_or_default()
    }
}
