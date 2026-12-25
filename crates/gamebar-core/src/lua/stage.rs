//! The skin that a session shows, and what happens when it fails.
//!
//! A surface that fails shows its error in a row, and the other ones draw on. When the skin cannot
//! load, or none of the surfaces in use has anything to draw, the minimal skin takes its place
//! until that is over; when that one fails too, the bar writes the error itself. A script that
//! filled its memory starts anew with its variables, but not twice within [`AGAIN`] seconds.

use std::collections::BTreeSet;
use std::rc::Rc;

use super::error::MESSAGES;
use super::{Change, Clock, Frame, Package, Script, ScriptError, Surface, Vars};
use crate::cells::{Cells, printable};
use crate::metrics::registry::{Owner, Registry};
use crate::metrics::value::Values;
use crate::text::JoinedEmoji;

/// The seconds between two tries of what failed.
pub(super) const AGAIN: f64 = 10.0;
/// So many times a session's bar may hang before its skin is no longer started.
const HANGS: u32 = 2;
/// Where the demands of the minimal skin start; those of the chosen one start at 0.
const MINIMAL: Owner = 16;

/// A skin and what its scripts start with.
#[derive(Clone)]
pub struct Skin {
    pub name: String,
    pub package: Rc<dyn Package>,
    pub vars: Vars,
}

/// A skin that runs, or that waits to be started again.
struct Player {
    skin: Skin,
    clock: Rc<dyn Clock>,
    /// The state that last ran. When its memory is full it only draws what it last had.
    script: Option<Script>,
    /// Why it could not be loaded.
    error: Option<ScriptError>,
    start_at: Option<f64>,
    /// When it was last started because its memory was full.
    was_full_at: Option<f64>,
    /// The errors of states that are gone.
    past: Vec<ScriptError>,
}

impl Player {
    fn new(skin: Skin, clock: Rc<dyn Clock>) -> Player {
        Player {
            skin,
            clock,
            script: None,
            error: None,
            start_at: Some(f64::NEG_INFINITY),
            was_full_at: None,
            past: Vec::new(),
        }
    }

    /// Starts the scripts, with what a state before knew.
    fn start(&mut self, now: f64) {
        self.start_at = None;
        if let Some(old) = self.script.as_ref().filter(|s| s.is_full()) {
            self.was_full_at = Some(now);
            self.past.extend(old.errors());
        }
        let package = self.skin.package.clone();
        let started = match &self.script {
            Some(old) => old.start_again(package),
            None => Script::load(package, self.skin.vars.clone(), self.clock.clone()),
        };
        self.error = match started {
            Ok(script) => {
                self.script = Some(script);
                None
            }
            Err(e) => {
                // It may only have been too slow; anything else would fail in the same way.
                self.start_at = e.is_passing().then_some(now + AGAIN);
                Some(e)
            }
        };
    }

    /// Goes on for one frame. `values` are the last ones there were.
    fn frame(&mut self, frame: &Frame, values: Option<&Rc<Values>>) {
        let is_due = |at: Option<f64>| at.is_some_and(|at| at <= frame.now);
        let is_start = is_due(self.start_at);
        if is_start {
            self.start(frame.now);
        }
        if self.error.is_some() {
            return;
        }
        let Some(script) = &self.script else {
            return;
        };
        let values = match &frame.values {
            // They may have come while it waited.
            None if is_start => values.cloned(),
            new => new.clone(),
        };
        // A click can have filled it since the last frame.
        if !script.is_full() {
            script.frame(&Frame { values, ..*frame });
        }
        if !script.is_full() || self.start_at.is_some() {
            return;
        }
        let again = self.was_full_at.map_or(frame.now, |at| at + AGAIN);
        self.start_at = Some(again);
        if is_due(self.start_at) {
            self.start(frame.now);
            if let Some(script) = self.script.as_ref().filter(|_| self.error.is_none()) {
                // It took on the last values.
                script.frame(&Frame {
                    values: None,
                    ..*frame
                });
                if script.is_full() {
                    self.start_at = Some(frame.now + AGAIN);
                }
            }
        }
    }

    /// Why the skin has nothing to draw.
    fn failure(&self) -> Option<String> {
        let failed = || self.script.as_ref()?.failure();
        let why = self.error.clone().or_else(failed)?;
        Some(format!("{}: {why}", self.skin.name))
    }

    fn next_wake(&self) -> Option<f64> {
        let script = self.script.as_ref().filter(|_| self.error.is_none());
        let wake = script.and_then(|script| match script.is_full() {
            true => self.start_at.is_none().then_some(f64::NEG_INFINITY),
            false => script.next_wake(),
        });
        wake.into_iter().chain(self.start_at).reduce(f64::min)
    }
}

/// What a session shows.
pub struct Stage {
    /// None when the minimal skin itself was chosen, or the chosen one hung.
    chosen: Option<Player>,
    minimal: Skin,
    clock: Rc<dyn Clock>,
    /// The minimal skin while it draws.
    stand_in: Option<Player>,
    /// Why the chosen skin does not draw.
    failure: Option<String>,
    /// Why the minimal skin does not either.
    last_failure: Option<String>,
    /// What to say of the chosen skin that hung.
    hung: Option<String>,
    values: Option<Rc<Values>>,
    /// The surfaces that changed otherwise than by the scripts that draw them.
    changed: BTreeSet<Surface>,
    /// The skins whose demands are over, as the first owner of each.
    gone: BTreeSet<Owner>,
    told: Vec<String>,
    notices: Vec<String>,
}

/// `text` as one clean line.
fn clean(text: &str) -> String {
    printable(text, JoinedEmoji::Together).into_owned()
}

impl Stage {
    /// A stage for `chosen`, or for `minimal` alone. `hangs` says how often the session's bar was
    /// ended because it hung.
    pub fn new(chosen: Option<Skin>, minimal: Skin, hangs: u32, clock: Rc<dyn Clock>) -> Stage {
        let mut stage = Stage {
            chosen: None,
            minimal,
            clock,
            stand_in: None,
            failure: None,
            last_failure: None,
            hung: None,
            values: None,
            changed: Surface::ALL.into(),
            gone: BTreeSet::new(),
            told: Vec::new(),
            notices: Vec::new(),
        };
        match chosen {
            Some(skin) if hangs >= HANGS => {
                let hung = clean(&format!(
                    "{}: the bar hung, so it is off; choose it again to try it",
                    skin.name
                ));
                stage.tell(&hung);
                stage.hung = Some(hung);
            }
            chosen => stage.chosen = chosen.map(|skin| Player::new(skin, stage.clock.clone())),
        }
        stage
    }

    /// Shows `chosen` from now on, or the minimal skin alone, whatever happened to either before.
    pub fn choose(&mut self, chosen: Option<Skin>) {
        self.chosen = chosen.map(|skin| Player::new(skin, self.clock.clone()));
        self.stand_in = None;
        self.hung = None;
        self.failure = None;
        self.last_failure = None;
        self.changed = Surface::ALL.into();
        self.gone.extend([0, MINIMAL]);
        self.told.clear();
        self.notices.clear();
    }

    fn tell(&mut self, notice: &str) {
        let notice = clean(notice);
        if self.told.len() < MESSAGES && !self.told.contains(&notice) {
            self.told.push(notice.clone());
            self.notices.push(notice);
        }
    }

    /// Runs what is due in this frame.
    pub fn frame(&mut self, frame: &Frame) {
        if frame.values.is_some() {
            self.values.clone_from(&frame.values);
        }
        let look = |stage: &Stage| {
            let is_minimal = stage.stand_in.is_some();
            (is_minimal, stage.last_failure.clone(), stage.has_error())
        };
        let before = look(self);
        self.failure = self.chosen.as_mut().and_then(|player| {
            player.frame(frame, self.values.as_ref());
            player.failure()
        });
        if self.failure.is_some() || self.chosen.is_none() {
            let (minimal, clock) = (&self.minimal, &self.clock);
            let player = self
                .stand_in
                .get_or_insert_with(|| Player::new(minimal.clone(), clock.clone()));
            player.frame(frame, self.values.as_ref());
            self.last_failure = player.failure();
        } else if self.stand_in.take().is_some() {
            self.last_failure = None;
            self.gone.insert(MINIMAL);
        }
        if look(self) != before {
            self.changed = Surface::ALL.into();
        }
        self.tell_errors();
    }

    /// Tells of every error there is, and of what is wrong with the variables.
    fn tell_errors(&mut self) {
        let mut all: Vec<String> = Vec::new();
        for player in self.chosen.iter_mut().chain(&mut self.stand_in) {
            let past = std::mem::take(&mut player.past);
            let script = player.script.as_ref();
            let errors = past
                .into_iter()
                .chain(script.into_iter().flat_map(Script::errors));
            let notices = script.into_iter().flat_map(Script::take_notices);
            let texts = errors.map(|e| e.message).chain(notices);
            all.extend(texts.map(|text| format!("{}: {text}", player.skin.name)));
        }
        all.extend(self.failure.clone());
        all.extend(self.last_failure.clone());
        for text in all {
            self.tell(&text);
        }
    }

    /// The scripts that draw now.
    pub fn showing(&self) -> Option<&Script> {
        let player = self.stand_in.as_ref().or(self.chosen.as_ref())?;
        player.script.as_ref()
    }

    /// The scripts of the chosen skin, whose variables are kept, whatever draws now.
    pub fn chosen(&self) -> Option<&Script> {
        self.chosen.as_ref()?.script.as_ref()
    }

    /// Whether an error is active.
    pub fn has_error(&self) -> bool {
        let players = self.chosen.iter().chain(&self.stand_in);
        let mut scripts = players.filter_map(|p| p.script.as_ref());
        self.hung.is_some()
            || self.failure.is_some()
            || self.last_failure.is_some()
            || scripts.any(Script::has_error)
    }

    /// Draws `surface`, and what is wrong with it. The one under the prompt gets no higher than what
    /// is in it.
    pub fn draw(&self, surface: Surface, cells: &mut Cells) {
        if let Some(last) = &self.last_failure {
            cells.write_error(0, self.failure.as_ref().unwrap_or(last));
        } else if let Some(script) = self.showing() {
            script.draw(surface, cells);
            if let Some(e) = script.error(surface) {
                cells.add_error(&e.message);
            }
        }
        // The minimal skin has all of a single row.
        if let Some(hung) = self.hung.as_ref().filter(|_| cells.height() > 1)
            && surface == Surface::Under
        {
            cells.add_error(hung);
        }
        if surface == Surface::Under {
            let has_error = self.has_error();
            cells.leave_out_free_rows(usize::from(has_error));
            if has_error {
                cells.mark_error();
            }
        }
    }

    /// What changed on `surface` since this was last asked.
    pub fn take_change(&mut self, surface: Surface) -> Change {
        let players = self.chosen.iter().chain(&self.stand_in);
        let changes = players.filter_map(|p| Some(p.script.as_ref()?.take_change(surface)));
        let change = changes.max().unwrap_or(Change::None);
        if self.changed.remove(&surface) {
            Change::Size
        } else {
            change
        }
    }

    /// What there is to tell whoever makes the skin, in lines that hold the skin's own text.
    pub fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        for player in self.chosen.iter().chain(&self.stand_in) {
            out.push(format!("the skin {}", player.skin.name));
            out.extend(player.error.as_ref().map(|e| format!("  error: {e}")));
            let script = player.script.as_ref();
            out.extend(script.into_iter().flat_map(Script::report));
        }
        if !self.told.is_empty() {
            out.push("messages since it was chosen".into());
            out.extend(self.told.iter().map(|text| format!("  {text}")));
        }
        out
    }

    /// What the user should know, each text once and on one line.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// When there is something to do without anything new.
    pub fn next_wake(&self) -> Option<f64> {
        let players = self.chosen.iter().chain(&self.stand_in);
        players.filter_map(Player::next_wake).reduce(f64::min)
    }

    /// Demands of `registry` what the skins use. Returns whether these are other metrics
    /// than before.
    pub fn demand(&mut self, registry: &mut Registry) -> bool {
        for first in std::mem::take(&mut self.gone) {
            Script::release_as(first, registry);
        }
        let mut is_new = false;
        for (player, first) in [(&self.chosen, 0), (&self.stand_in, MINIMAL)] {
            if let Some(script) = player.as_ref().and_then(|p| p.script.as_ref()) {
                is_new |= script.demand_as(first, registry);
            }
        }
        is_new
    }
}
