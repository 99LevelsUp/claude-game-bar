//! What a session's bar shows: its skin, with everything the scripts need kept between two frames.
//!
//! A refresh collects the metrics that the skin uses and hands them to it; a frame in between only
//! goes on with what moves, and reads nothing. The lines are drawn again only when something in them
//! changed.
//!
//! A session draws the first skin there is of the one that `GAMEBAR_SKIN` names, the one in the
//! user's settings and the minimal one, which is a part of the program.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar_core::cells::Cells;
use gamebar_core::dirs::user_dir;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::host::{FsError, Host, env_get};
use gamebar_core::lua::{Change, ENTRY, Frame, Package, Skin, Stage, Surface, Vars};
use gamebar_core::metrics::value::Values;
use gamebar_core::text::JoinedEmoji;

use super::RenderInput;
use super::render::rows_to_draw;
use crate::settings::SettingsFile;
use crate::skin_package::SkinPackage;
use crate::skins::{self, folder::SkinFolder};
use crate::vars_store::VarsStore;
use crate::vars_sync::VarsSync;

/// The name of the skin that is a part of the program.
pub const MINIMAL: &str = "minimal";
/// The time between two looks at the settings.
const LOOK: Duration = Duration::from_secs(1);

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
    chosen: Option<String>,
    /// Keeps the variables of the chosen skin.
    vars: Option<VarsSync>,
    room: Room,
    glyphs: GlyphSets,
    drawn_for: Option<Room>,
    lines: Vec<String>,
}

/// The skin that a session shows, once it has drawn.
pub struct Show {
    wake: Arc<dyn Fn() + Send + Sync>,
    playing: Option<Playing>,
    /// Whether there is no room to draw in.
    is_hidden: bool,
    is_unsettled: bool,
    is_chosen_anew: bool,
    warnings: Vec<String>,
}

/// The first of `names` that there is; None for the minimal skin.
fn find(user_dir: &Path, names: &Names, warnings: &mut Vec<String>) -> Option<SkinFolder> {
    for name in names.iter().flatten() {
        if name == MINIMAL {
            return None;
        }
        match skins::folder::find(user_dir, name) {
            Ok(skin) => return Some(skin),
            Err(why) => warnings.push(why),
        }
    }
    None
}

impl Show {
    /// `wake` is called, from any thread, when there is something to do before [`Show::next_wake`].
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Show {
        Show {
            wake,
            playing: None,
            is_hidden: false,
            is_unsettled: false,
            is_chosen_anew: false,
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
        playing.glyphs = GlyphSets::of(host);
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
        self.keep_vars();
    }

    fn finish_frame(&mut self) -> Vec<String> {
        self.keep_vars();
        let Some(playing) = &mut self.playing else {
            return Vec::new();
        };
        let notices = playing.stage.take_notices();
        self.warnings.extend(notices);
        playing.draw();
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

    /// Takes the skin that is asked for, when that is another one than before.
    fn choose(&mut self, host: &mut dyn Host, hangs: u32) {
        let is_first = self.playing.is_none();
        let playing = self.playing.get_or_insert_with(|| {
            let user_dir = PathBuf::from(user_dir(host));
            Playing {
                stage: Stage::new(None, minimal(), 0),
                start: Instant::now(),
                settings: SettingsFile::new(user_dir.clone()),
                user_dir,
                looked_at: Instant::now(),
                names: Names::default(),
                chosen: None,
                vars: None,
                room: Room::default(),
                glyphs: GlyphSets::default(),
                drawn_for: None,
                lines: Vec::new(),
            }
        });
        if is_first || playing.looked_at.elapsed() >= LOOK {
            playing.looked_at = Instant::now();
            self.warnings.extend(playing.settings.look());
        }
        let own = env_get(host, "SKIN").filter(|name| !name.is_empty());
        let names = [own, playing.settings.settings().skin.clone()];
        if !is_first && names == playing.names {
            return;
        }
        let found = find(&playing.user_dir, &names, &mut self.warnings);
        playing.names = names;
        let name = found.as_ref().map(|skin| skin.manifest.name.clone());
        if !is_first && name == playing.chosen {
            return;
        }
        playing.chosen = name;
        self.warnings.extend(playing.end());
        let chosen = found.map(|skin| {
            let params = skin.manifest.params();
            let name = skin.manifest.name;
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
            Skin {
                name,
                package: Rc::new(SkinPackage::new(skin.path)),
                vars: Vars {
                    params,
                    stored,
                    ..Vars::default()
                },
            }
        });
        if is_first {
            playing.stage = Stage::new(chosen, minimal(), hangs);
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

    /// Whether another skin was chosen since this was last asked.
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
    fn frame(&mut self, values: Option<Rc<Values>>) {
        let (width, height, joined) = self.room;
        self.stage.frame(&Frame {
            now: self.start.elapsed().as_secs_f64(),
            values,
            surfaces: &[(Surface::Under, width, height)],
            glyphs: self.glyphs,
            joined,
        });
    }

    fn draw(&mut self) {
        let is_same = self.stage.take_change(Surface::Under) == Change::None;
        if is_same && self.drawn_for == Some(self.room) {
            return;
        }
        let (width, height, joined) = self.room;
        let mut cells = Cells::new(width, height).with_joined_emoji(joined);
        self.stage.draw(Surface::Under, &mut cells);
        self.lines = cells.lines();
        self.drawn_for = Some(self.room);
    }

    /// Saves the variables of the chosen skin for the last time.
    fn end(&mut self) -> Option<String> {
        let mut vars = self.vars.take()?;
        let now = self.start.elapsed().as_secs_f64();
        vars.finish(self.stage.chosen()?, now)
    }
}
