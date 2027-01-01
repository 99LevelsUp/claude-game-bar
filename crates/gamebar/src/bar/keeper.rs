//! The thread that downloads and updates skins, so that nothing else waits for the network or for the
//! lock of the skins folder.
//!
//! It works off its tasks one by one, and in between looks for updates now and then
//! ([`crate::skins::update`]). What the user asked for in the chat ([`super::command`]) it says when
//! it is done.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use gamebar_core::skin_manifest::version_of;
use semver::Version;

use super::Out;
use super::command::{Again, Choice, clean, pin, select, with_names};
use super::lines::BarLine;
use crate::settings::{self, Settings, SettingsFile};
use crate::skins::download::Server;
use crate::skins::folder::{Downloaded, downloaded, is_own};
use crate::skins::source::{Offer, Source, newer, newest, with_official};
use crate::skins::store::{BUSY, Basis, How, Outcome, Over, Store, known_offers, turn};
use crate::skins::update::{self, Wish};

/// How often it asks whether the daily look is due.
const LOOK: Duration = Duration::from_secs(10 * 60);

/// What is done with a skin that is there.
pub enum Then {
    /// It becomes the skin of every session. `own` is the skin that the session's `GAMEBAR_SKIN`
    /// names.
    Use {
        own: Option<String>,
    },
    Pin,
}

/// What the user asked for. Each says in the end what came of it.
pub enum Errand {
    /// Asks a source for its skins and adds it.
    Add {
        source: Source,
        choice: Choice,
        /// Whether it was a source already.
        was_there: bool,
    },
    /// Gets a skin, unless something else was decided by then: in this session, which `choice`
    /// tells, or in another one, which `basis` does.
    Get {
        source: Option<Source>,
        name: String,
        version: Option<Version>,
        /// The code of the large package that the user agreed to.
        agreed: Option<String>,
        /// What to write to agree to one, before its code.
        command: String,
        choice: Choice,
        basis: Box<Basis>,
        then: Then,
    },
    /// Updates one skin, or all that may be.
    Update {
        name: Option<String>,
        agreed: Option<String>,
    },
}

pub enum Task {
    /// The user's directory is known; nothing looks for updates before this one.
    Start(PathBuf),
    /// A skin that is asked for is missing.
    Fetch(String),
    Asked(PathBuf, Box<Errand>),
}

/// The way to the thread. Without a server there is none, and nothing is done.
#[derive(Clone)]
pub struct Keeper {
    tasks: Option<Sender<Task>>,
    /// The user directories whose list of skins somebody looks at.
    looks: Option<Sender<PathBuf>>,
}

struct Work {
    store: Store,
    settings: SettingsFile,
    again: Again,
    out: Out,
    clock: fn() -> f64,
}

impl Keeper {
    pub fn start(server: Option<Server>, clock: fn() -> f64, again: Again, out: Out) -> Keeper {
        let Some(server) = server else {
            return Keeper {
                tasks: None,
                looks: None,
            };
        };
        // The list has a thread of its own: a skin that is chosen meanwhile does not wait for the
        // previews of a slow server.
        let (looks, to_look) = channel();
        let theirs = server.clone();
        let looking = std::thread::Builder::new()
            .name("gamebar-previews".into())
            .spawn(move || look_at(&theirs, clock, &to_look));
        let (tasks, to_do) = channel();
        let open = move |dir: PathBuf| Work {
            store: Store::new(dir.clone(), server.clone(), false),
            settings: SettingsFile::new(dir),
            again: again.clone(),
            out: out.clone(),
            clock,
        };
        let started = std::thread::Builder::new()
            .name("gamebar-skins".into())
            .spawn(move || run(open, &to_do));
        Keeper {
            tasks: started.is_ok().then_some(tasks),
            looks: looking.is_ok().then_some(looks),
        }
    }

    pub fn send(&self, task: Task) {
        if let Some(tasks) = &self.tasks {
            // A thread that is gone does nothing more, and the bar draws on.
            let _ = tasks.send(task);
        }
    }

    /// Somebody looks at the list of the skins: the sources are asked what they have.
    pub fn look_at(&self, dir: &Path) {
        if let Some(looks) = &self.looks {
            let _ = looks.send(dir.into());
        }
    }

    /// Whether anything is downloaded here.
    pub fn is_there(&self) -> bool {
        self.tasks.is_some()
    }

    /// Has `errand` done for the user directory `dir`; false when nothing is downloaded here.
    pub fn ask(&self, dir: &Path, errand: Errand) -> bool {
        self.send(Task::Asked(dir.into(), Box::new(errand)));
        self.is_there()
    }
}

/// Asks the sources, as they are by then, for each look. One look does for all that waited.
fn look_at(server: &Server, clock: fn() -> f64, looks: &Receiver<PathBuf>) {
    while let Ok(dir) = looks.recv() {
        let dir = looks.try_iter().last().unwrap_or(dir);
        let mut settings = SettingsFile::new(dir.clone());
        // What is wrong with the file, the session says when it draws.
        settings.look();
        let sources = with_official(&settings.settings().sources);
        Store::new(dir, server.clone(), false).look_at(&sources, millis(clock));
    }
}

/// The time of `clock` in milliseconds.
fn millis(clock: fn() -> f64) -> i64 {
    (clock() * 1000.0) as i64
}

fn run(open: impl Fn(PathBuf) -> Work, tasks: &Receiver<Task>) {
    let mut work: Option<Work> = None;
    // When it looks next. Other tasks do not put that off.
    let mut next: Option<Instant> = None;
    loop {
        let wait = next.map_or(LOOK, |at| at.saturating_duration_since(Instant::now()));
        match tasks.recv_timeout(wait) {
            Ok(Task::Start(dir)) => {
                work.get_or_insert_with(|| open(dir));
                next = Some(Instant::now());
            }
            Ok(Task::Fetch(name)) => {
                if let Some(work) = &mut work {
                    work.fetch(&name);
                }
            }
            Ok(Task::Asked(dir, errand)) => {
                // A session that draws nothing can be asked too.
                let work = work.get_or_insert_with(|| open(dir));
                let lines = work.errand(*errand).unwrap_or_else(|why| vec![why]);
                work.out.say(&BarLine::Result(&clean(&lines)));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(work) = work.as_mut()
            && next.is_some_and(|at| at <= Instant::now())
        {
            work.look();
            next = Some(Instant::now() + LOOK);
        }
    }
}

impl Work {
    fn now(&self) -> i64 {
        millis(self.clock)
    }

    fn settings(&mut self) -> Settings {
        // What is wrong with the file, the session says when it draws.
        self.settings.look();
        self.settings.settings().clone()
    }

    fn warn(&self, text: &str) {
        self.out.say(&BarLine::Warning(&format!("gamebar: {text}")));
    }

    fn look(&mut self) {
        let settings = self.settings();
        for text in update::check(&self.store, &settings, self.now()) {
            self.warn(&text);
        }
    }

    /// Installs `offer`. The error is why it is not there, or what to write to agree to its size.
    fn install(&mut self, offer: &Offer, how: &How, command: &str) -> Result<(), String> {
        match self.store.install(offer, self.now(), how) {
            Outcome::Installed | Outcome::Present => Ok(()),
            Outcome::Large(large) => {
                let source = offer.source.as_str();
                Err(update::ask(&offer.folder(), source, &large, command))
            }
            Outcome::Busy => Err(BUSY.into()),
            Outcome::Changed(why) => Err(format!("{} is not installed: {why}", offer.folder())),
            Outcome::Held(why) | Outcome::Failed(why) => Err(why),
            Outcome::Inert => Err("nothing is downloaded here".into()),
        }
    }

    /// Downloads a skin that is missing. The session finds it by itself then.
    fn fetch(&mut self, name: &str) {
        let settings = self.settings();
        if settings.sources.is_empty() {
            return;
        }
        let pin = settings.pins.get(name);
        let version = pin.and_then(|v| version_of(v));
        if pin.is_some() && version.is_none() {
            let why = format!(
                "{name} is not downloaded: its pin is no version; /game-bar skin unpin {name}"
            );
            return self.warn(&why);
        }
        let wish = Wish {
            name,
            source: None,
            version: version.as_ref(),
        };
        let command = format!("/game-bar skin use {name} confirm");
        let now = self.now();
        let offer = match update::find_offer(&self.store, &settings.sources, wish, now, false) {
            Ok(offer) => offer,
            Err(why) => return self.warn(&why),
        };
        let how = How {
            over: Over::Nothing,
            ..How::default()
        };
        match self.store.install(&offer, self.now(), &how) {
            Outcome::Large(large) => {
                let source = offer.source.as_str();
                self.warn(&update::ask(&offer.folder(), source, &large, &command));
            }
            Outcome::Failed(why) => self.warn(&why),
            _ => {}
        }
    }

    fn errand(&mut self, errand: Errand) -> Result<Vec<String>, String> {
        let dir = self.store.user_dir().to_owned();
        let settings = settings::read(&dir)?;
        match errand {
            Errand::Add {
                source,
                choice,
                was_there,
            } => {
                let offers = self.store.offers_of_any(&source, self.now(), true);
                offers.map_err(|why| format!("{why}; it is not added"))?;
                let _turn = turn(&dir)?;
                let is_removed = was_there && !settings::read(&dir)?.sources.contains(&source);
                if is_removed || !choice.is_last() {
                    return Err(format!(
                        "{source} is not added: you asked for something else meanwhile"
                    ));
                }
                settings::add_source(&dir, &source)?;
                let skins = known_offers(&dir).remove(source.as_str());
                let skins = skins.unwrap_or_default().into_iter();
                let skins: Vec<String> = skins.map(|(name, v)| format!("{name} {v}")).collect();
                Ok(vec![match skins.is_empty() {
                    true => {
                        format!("{source} is a source now; it has no skin that this bar can draw")
                    }
                    false => format!("{source} is a source now; it has {}", skins.join(", ")),
                }])
            }
            Errand::Get {
                source,
                name,
                version,
                agreed,
                command,
                choice,
                basis,
                then,
            } => {
                let wish = Wish {
                    name: &name,
                    source: source.as_ref(),
                    version: version.as_ref(),
                };
                let now = self.now();
                let offer = update::find_offer(&self.store, &settings.sources, wish, now, true);
                let offer = offer.map_err(|why| {
                    let is_known = |s: &BTreeMap<String, Version>| s.contains_key(&name);
                    match known_offers(&dir).values().any(is_known) {
                        true => why,
                        false => with_names(&why, &dir, &settings),
                    }
                })?;
                let said = RefCell::new(String::new());
                let is_wanted = || choice.is_last();
                let commit = || {
                    *said.borrow_mut() = match &then {
                        Then::Use { own } => select(&dir, &name, own.as_deref())?,
                        Then::Pin => pin(&dir, &name, &offer.version)?,
                    };
                    Ok(())
                };
                let how = How {
                    over: Over::Asked(*basis),
                    wanted: Some(&is_wanted),
                    commit: Some(&commit),
                    is_asked: true,
                    agreed: agreed.as_deref(),
                };
                self.install(&offer, &how, &command)?;
                if matches!(then, Then::Use { .. }) {
                    (self.again)();
                }
                Ok(vec![said.take()])
            }
            Errand::Update { name, agreed } => {
                let mut said = Vec::new();
                let mut asked = BTreeMap::new();
                for skin in downloaded(&dir) {
                    let is_wanted = match &name {
                        Some(name) => skin.name == *name,
                        None => {
                            !settings.pins.contains_key(&skin.name) && !is_own(&dir, &skin.name)
                        }
                    };
                    if is_wanted {
                        let done = self.update(&skin, &settings, agreed.as_deref(), &mut asked);
                        said.push(done.unwrap_or_else(|why| why));
                    }
                }
                if said.is_empty() {
                    said.push("there is no skin to update".into());
                }
                Ok(said)
            }
        }
    }

    /// `asked` keeps what each source answered, so that it is asked once for all its skins.
    fn update(
        &mut self,
        skin: &Downloaded,
        settings: &Settings,
        agreed: Option<&str>,
        asked: &mut BTreeMap<Source, Result<Vec<Offer>, String>>,
    ) -> Result<String, String> {
        let (name, from) = (&skin.name, &skin.marker.source);
        let source = skin.source_in(&settings.sources);
        let source = source.ok_or(format!(
            "{name} is from {from}, which is no source of yours"
        ))?;
        let now = self.now();
        let offers = asked.entry(source.clone());
        let offers = offers.or_insert_with(|| self.store.offers(source, now, true));
        let offers = offers.as_ref().map_err(String::clone)?;
        let Some(offer) = newer(offers, name, &skin.version) else {
            newest(offers, name).map_err(|why| format!("{source}: {why}"))?;
            return Ok(format!("{name} {} is the newest version", skin.version));
        };
        let how = How {
            over: Over::This(skin.clone()),
            is_asked: true,
            agreed,
            ..How::default()
        };
        self.install(offer, &how, &update::confirm_command(name))?;
        Ok(format!(
            "{name} is {} now, after {}",
            offer.version, skin.version
        ))
    }
}
