//! What a session's bar shows: its skin, with everything the scripts need kept between two frames.
//!
//! A refresh collects the metrics that the skin uses and hands them to it; a frame in between only
//! goes on with what moves, and reads nothing. The lines are drawn again only when something in them
//! changed.
//!
//! A session draws the first skin there is of the one that `GAMEBAR_SKIN` names, the one in the
//! user's settings and the minimal one, which is a part of the program. Once a second it looks
//! whether that is still so: another session may have replaced the folder of a downloaded skin, a
//! skin that was missing may be there now, and the files of the user's own skin may have changed.
//! Then the skin starts anew, with its variables.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar_core::cells::Cells;
use gamebar_core::dirs::user_dir;
use gamebar_core::glyph_sets::{GlyphSets, terminal};
use gamebar_core::host::{FsError, Host, env_get};
use gamebar_core::lua::{Change, ENTRY, Frame, Package, Skin, Stage, Surface, Vars};
use gamebar_core::metrics::value::Values;
use gamebar_core::raster::pick::Picker;
use gamebar_core::render_timing::Took;
use gamebar_core::skin_manifest::is_name;
use gamebar_core::text::JoinedEmoji;

use super::RenderInput;
use super::render::rows_to_draw;
use super::window::Settable;
use crate::settings::SettingsFile;
use crate::skin_package::SkinPackage;
use crate::skins::folder::{Marker, SkinFolder, is_own};
use crate::skins::{self, store};
use crate::thread_clock::ThreadClock;
use crate::vars_store::VarsStore;
use crate::vars_sync::VarsSync;

/// The name of the skin that is a part of the program.
pub const MINIMAL: &str = "minimal";
/// The time between two looks at the settings and at the skin's files.
const LOOK: Duration = Duration::from_secs(1);
/// A frame that is ready this long after its time is late: the next one could be due by then.
const LATE: Duration = super::MIN_GAP;

struct Embedded;

impl Package for Embedded {
    fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, FsError> {
        match path {
            ENTRY => Ok(include_bytes!("../../../../skins/minimal/skin.luau").into()),
            _ => Err(FsError::NotFound),
        }
    }
}

fn minimal() -> Skin {
    Skin {
        name: MINIMAL.into(),
        package: Rc::new(Embedded),
        vars: Vars::default(),
    }
}

/// The names that are asked for, the first one first.
type Names = [Option<String>; 2];

/// The size and the look that the lines were drawn for.
type Room = (usize, usize, JoinedEmoji);

/// The skin that was chosen.
struct Chosen {
    settable: Arc<Settable>,
    path: PathBuf,
    package: Rc<SkinPackage>,
    /// Where it is from; None for the user's own.
    marker: Option<Marker>,
}

impl Chosen {
    /// Whether something else is there now. Notes that a downloaded skin is used.
    fn is_outdated(&self, user_dir: &Path) -> bool {
        let Some(marker) = &self.marker else {
            return self.package.has_changed();
        };
        // Another source can have the same version. An own skin stands before it from the moment it
        // is there.
        Marker::read(&self.path).as_ref() != Some(marker)
            || !store::note_use(&self.path)
            || is_own(user_dir, &self.settable.name)
    }
}

/// What there is of the names that are asked for.
#[derive(Default)]
struct Found {
    skin: Option<SkinFolder>,
    /// What is wrong with those before it.
    wrong: Vec<String>,
    /// The first of those that could be downloaded.
    missing: Option<String>,
}

/// The skin of a session that draws.
struct Playing {
    stage: Stage,
    /// The frames' clock starts here.
    start: Instant,
    user_dir: PathBuf,
    settings: SettingsFile,
    looked_at: Instant,
    names: Names,
    /// The first of them that there is; None for the minimal skin.
    chosen: Option<Chosen>,
    /// What was wrong with those before it.
    wrong: Vec<String>,
    /// When one of them was last said to be missing.
    missed_at: Option<Instant>,
    /// Keeps the variables of the chosen skin.
    vars: Option<VarsSync>,
    room: Room,
    glyphs: GlyphSets,
    picker: Picker,
    drawn_for: Option<Room>,
    lines: Vec<String>,
    /// How long the scripts with their layouts took, putting the cells together, and writing them.
    took: [Took; 3],
    /// How much of the frame that is drawn now is done.
    spent: Duration,
    /// How often the skin that is shown had built a surface by the last frame.
    builds: usize,
    /// How long whole frames took: those for which a surface was built, and the others.
    frames: [Took; 2],
    /// How many frames were late.
    late: usize,
}

/// The skin that a session shows, once it has drawn.
pub struct Show {
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Whether to mark the bar as drawn by a development build.
    pub is_development: bool,
    playing: Option<Playing>,
    /// Whether there is no room to draw in.
    is_hidden: bool,
    is_unsettled: bool,
    is_chosen_anew: bool,
    /// Whether to start the skin anew though nothing changed.
    is_again: bool,
    missing: Option<String>,
    /// Whether a skin draws that could use more glyphs.
    could_use_more: bool,
    warnings: Vec<String>,
}

fn find(user_dir: &Path, names: &Names) -> Found {
    let mut found = Found::default();
    for name in names.iter().flatten() {
        if name == MINIMAL {
            break;
        }
        match skins::folder::find(user_dir, name) {
            Ok(skin) => {
                found.skin = Some(skin);
                break;
            }
            Err(why) => found.wrong.push(why),
        }
        if found.missing.is_none() && is_name(name) && !is_own(user_dir, name) {
            found.missing = Some(name.clone());
        }
    }
    found
}

impl Show {
    /// `wake` is called, from any thread, when there is something to do before [`Show::next_wake`].
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Show {
        Show {
            wake,
            is_development: false,
            playing: None,
            is_hidden: false,
            is_unsettled: false,
            is_chosen_anew: false,
            is_again: false,
            missing: None,
            could_use_more: false,
            warnings: Vec::new(),
        }
    }

    /// The lines with the metrics as they are now.
    pub fn refresh(
        &mut self,
        host: &mut dyn Host,
        input: RenderInput,
    ) -> Result<Vec<String>, String> {
        self.is_hidden = false;
        let rows = rows_to_draw(host, input.rows);
        let room = (input.columns as usize, rows as usize, JoinedEmoji::of(host));
        self.choose(host, input.hangs);
        let Some(playing) = &mut self.playing else {
            return Ok(Vec::new());
        };
        playing.room = room;
        let terminal = terminal(host);
        let confirmed = playing.settings.settings().glyphs.get(&terminal).copied();
        playing.glyphs = GlyphSets::own(host).or(confirmed).unwrap_or_default();
        let mut data = input.data;
        let metrics = input.metrics;
        // The first reading changes its copy.
        let values = metrics.collect(host, &mut data.clone(), input.now)?;
        playing.frame(Some(Rc::new(values)));
        if playing.stage.demand(metrics) {
            // Scripts say what they use only when they run.
            let values = metrics.collect(host, &mut data, input.now)?;
            playing.frame(Some(Rc::new(values)));
            playing.stage.demand(metrics);
            // What a skin builds of values that it had not before, it builds at the next refresh.
            self.is_unsettled = true;
        }
        // With an error the minimal skin may draw in the place of the chosen one.
        self.could_use_more = playing.chosen.is_some() && !playing.stage.has_error();
        Ok(self.finish_frame())
    }

    /// The lines after what was due since the last frame; None before the first refresh.
    pub fn go_on(&mut self) -> Option<Vec<String>> {
        self.playing.as_mut()?.frame(None);
        Some(self.finish_frame())
    }

    /// There is no room to draw in: only the variables go on.
    pub fn hide(&mut self) {
        self.is_hidden = true;
        self.could_use_more = false;
        self.keep_vars();
    }

    fn finish_frame(&mut self) -> Vec<String> {
        self.keep_vars();
        let Some(playing) = &mut self.playing else {
            return Vec::new();
        };
        let notices = playing.stage.take_notices();
        self.warnings.extend(notices);
        playing.draw(self.is_development);
        playing.note_frame();
        playing.lines.clone()
    }

    fn keep_vars(&mut self) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        if let (Some(vars), Some(script)) = (&mut playing.vars, playing.stage.chosen()) {
            let now = playing.start.elapsed().as_secs_f64();
            self.warnings.extend(vars.step(script, now));
        }
    }

    /// Takes the skin that is asked for, when that is another one than before or it changed.
    fn choose(&mut self, host: &mut dyn Host, hangs: u32) {
        let is_first = self.playing.is_none();
        let playing = self.playing.get_or_insert_with(|| {
            let user_dir = PathBuf::from(user_dir(host));
            Playing {
                stage: Stage::new(None, minimal(), 0, Rc::new(ThreadClock::new())),
                start: Instant::now(),
                settings: SettingsFile::new(user_dir.clone()),
                user_dir,
                looked_at: Instant::now(),
                names: Names::default(),
                chosen: None,
                wrong: Vec::new(),
                missed_at: None,
                vars: None,
                room: Room::default(),
                glyphs: GlyphSets::default(),
                picker: Picker::default(),
                drawn_for: None,
                lines: Vec::new(),
                took: Default::default(),
                spent: Duration::ZERO,
                builds: 0,
                frames: Default::default(),
                late: 0,
            }
        });
        let is_again = std::mem::take(&mut self.is_again);
        let is_look = is_first || is_again || playing.looked_at.elapsed() >= LOOK;
        if is_look {
            playing.looked_at = Instant::now();
            self.warnings.extend(playing.settings.look());
        }
        let own = env_get(host, "SKIN").filter(|name| !name.is_empty());
        let names = [own, playing.settings.settings().skin.clone()];
        let is_same = names == playing.names && !is_again;
        let is_outdated = is_look && playing.is_outdated();
        if !is_first && is_same && !is_outdated && !(is_look && !playing.wrong.is_empty()) {
            return;
        }
        let found = find(&playing.user_dir, &names);
        playing.names = names;
        let is_new = |why: &&String| !playing.wrong.contains(why);
        self.warnings
            .extend(found.wrong.iter().filter(is_new).cloned());
        playing.wrong = found.wrong;
        let was_missed = |at: Instant| at.elapsed() < store::RETRY;
        if let Some(name) = found.missing
            && !(is_same && playing.missed_at.is_some_and(was_missed))
        {
            playing.missed_at = Some(Instant::now());
            self.missing = Some(name);
        }
        let path = found.skin.as_ref().map(|skin| &skin.path);
        let is_there = path == playing.chosen.as_ref().map(|c| &c.path);
        if !is_first && is_there && !is_again && !is_outdated {
            return;
        }
        self.warnings.extend(playing.end());
        playing.chosen = None;
        playing.took = Default::default();
        playing.builds = 0;
        playing.frames = Default::default();
        playing.late = 0;
        let chosen = found.skin.map(|skin| {
            let params = skin.manifest.params();
            let settable = Arc::new(Settable {
                name: skin.manifest.name,
                version: skin.manifest.version,
                vars: skin.manifest.vars,
            });
            let name = settable.name.clone();
            let dir = skins::data_folder(&playing.user_dir, &name);
            let (store, stored, warning) = VarsStore::open(dir);
            self.warnings.extend(warning);
            let wake = Arc::clone(&self.wake);
            match VarsSync::start(store, move || wake()) {
                Ok(vars) => playing.vars = Some(vars),
                Err(e) => self
                    .warnings
                    .push(format!("the variables of {name} are not saved: {e}")),
            }
            if skin.marker.is_some() {
                // Before anything removes the skins that nobody used for long.
                store::note_use(&skin.path);
            }
            let package = SkinPackage::new(skin.path.clone(), skin.marker.is_none());
            let package = Rc::new(package.with_loader(Arc::clone(&self.wake)));
            playing.chosen = Some(Chosen {
                settable,
                path: skin.path,
                package: package.clone(),
                marker: skin.marker,
            });
            Skin {
                name,
                package,
                vars: Vars {
                    params,
                    stored,
                    ..Vars::default()
                },
            }
        });
        if is_first {
            playing.stage = Stage::new(chosen, minimal(), hangs, Rc::new(ThreadClock::new()));
        } else {
            playing.stage.choose(chosen);
            self.is_chosen_anew = true;
        }
    }

    /// When to go on, at once for a time that has passed; None while nothing moves.
    pub fn next_wake(&self) -> Option<Instant> {
        let playing = self.playing.as_ref()?;
        let moves = playing.stage.next_wake().filter(|_| !self.is_hidden);
        let vars = playing.vars.as_ref().and_then(VarsSync::next_wake);
        // Without its scripts there is nothing to save.
        let vars = vars.filter(|_| playing.stage.chosen().is_some());
        let at = moves.into_iter().chain(vars).reduce(f64::min)?;
        // One that is too far away to be told is as good as none.
        let wait = Duration::try_from_secs_f64(at.max(0.0)).ok()?;
        playing.start.checked_add(wait)
    }

    /// Whether the skin uses other metrics since the last refresh, so that the next one should not
    /// wait.
    pub fn take_unsettled(&mut self) -> bool {
        std::mem::take(&mut self.is_unsettled)
    }

    /// Starts the skin anew at the next refresh, whatever happened to it before.
    pub fn choose_again(&mut self) {
        self.is_again = true;
    }

    /// What there is to tell whoever makes the skin, in lines that hold the skin's own text.
    pub fn report(&self) -> Vec<String> {
        let Some(playing) = &self.playing else {
            return vec!["nothing was drawn yet".into()];
        };
        let mut out = playing.stage.report();
        out.push("a frame".into());
        let parts = ["the scripts and layouts", "the cells", "their text"];
        let parts = parts.iter().zip(&playing.took);
        out.extend(parts.map(|(part, took)| format!("  {part} took {took}")));
        let [built, other] = playing.frames;
        out.push(format!("  all of it took {built} when a surface was built"));
        out.push(format!("  all of it took {other} when none was"));
        out.push(format!(
            "  {} frames were ready more than {} ms after their time",
            playing.late,
            LATE.as_millis()
        ));
        out.extend(playing.wrong.iter().cloned());
        out
    }

    /// A frame that was due at `due` is ready now.
    pub fn note_ready(&mut self, due: Instant) {
        if let Some(playing) = &mut self.playing
            && due.elapsed() > LATE
        {
            playing.late += 1;
        }
    }

    /// What can be set in the skin that was chosen; None for the minimal one. Also while the chosen
    /// one fails and the minimal one draws in its place: a setting may be what it fails by.
    pub fn settable(&self) -> Option<&Arc<Settable>> {
        let chosen = self.playing.as_ref()?.chosen.as_ref()?;
        Some(&chosen.settable)
    }

    /// The user's directory, once the session has drawn.
    pub fn user_dir(&self) -> Option<&Path> {
        self.playing.as_ref().map(|p| p.user_dir.as_path())
    }

    /// A skin that is asked for and is not there, now and then for as long as it is not.
    pub fn take_missing(&mut self) -> Option<String> {
        self.missing.take()
    }

    /// Whether a skin draws that could use more glyphs.
    pub fn could_use_more(&self) -> bool {
        self.could_use_more
    }

    /// Whether another skin was chosen since this was last asked, or the same one anew.
    pub fn take_chosen_anew(&mut self) -> bool {
        std::mem::take(&mut self.is_chosen_anew)
    }

    /// What the user should know.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Forgets the skin and all it holds: a render of it ended in the middle.
    pub fn drop_skin(&mut self) {
        self.playing = None;
    }

    /// Saves the variables before the process ends.
    pub fn end(&mut self) {
        if let Some(mut playing) = self.playing.take() {
            playing.end();
        }
    }
}

impl Playing {
    fn is_outdated(&self) -> bool {
        let chosen = self.chosen.as_ref();
        chosen.is_some_and(|c| c.is_outdated(&self.user_dir))
    }

    fn frame(&mut self, values: Option<Rc<Values>>) {
        let (width, height, joined) = self.room;
        let start = Instant::now();
        self.stage.frame(&Frame {
            now: self.start.elapsed().as_secs_f64(),
            values,
            surfaces: &[(Surface::Under, width, height)],
            glyphs: self.glyphs,
            joined,
        });
        self.note(0, start);
    }

    /// The `part`th part of a frame, begun at `start`, is done.
    fn note(&mut self, part: usize, start: Instant) {
        let time = start.elapsed();
        self.took[part].note(time);
        self.spent += time;
    }

    /// The frame is done.
    fn note_frame(&mut self) {
        let builds = self.stage.showing().map_or(0, |script| script.builds());
        let kind = usize::from(builds == self.builds);
        self.builds = builds;
        self.frames[kind].note(std::mem::take(&mut self.spent));
    }

    fn draw(&mut self, is_development: bool) {
        let is_same = self.stage.take_change(Surface::Under) == Change::None;
        if is_same && self.drawn_for == Some(self.room) {
            return;
        }
        let (width, height, joined) = self.room;
        let start = Instant::now();
        let mut cells = Cells::new(width, height).with_joined_emoji(joined);
        self.stage.draw(Surface::Under, &mut cells);
        if is_development && !self.stage.has_error() {
            cells.mark_development();
        }
        self.note(1, start);
        let start = Instant::now();
        self.picker.use_sets(self.glyphs);
        self.lines = cells.lines_with(&mut self.picker);
        self.note(2, start);
        self.drawn_for = Some(self.room);
    }

    /// Saves the variables of the chosen skin for the last time.
    fn end(&mut self) -> Option<String> {
        let mut vars = self.vars.take()?;
        let now = self.start.elapsed().as_secs_f64();
        vars.finish(self.stage.chosen()?, now)
    }
}
