//! The thread that downloads and updates skins, so that nothing else waits for the network or for the
//! lock of the skins folder.
//!
//! It works off its tasks one by one, and in between looks for updates now and then
//! ([`crate::skins::update`]). What the user asked for in the chat ([`super::command`]) it says when
//! it is done.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use gamebar_core::skin_manifest::version_of;
use semver::Version;

use super::Out;
use super::command::{Again, Choice, clean, pin, select, with_names};
use super::lines::BarLine;
use crate::settings::{self, Settings, SettingsFile};
use crate::skins::download::Server;
use crate::skins::folder::{Downloaded, downloaded, downloaded_as, is_own};
use crate::skins::source::{Offer, Source, newer, newest};
use crate::skins::store::{Confirmed, How, Outcome, Over, Store, known_offers, turn};
use crate::skins::update::{self, Wish};

/// How often it asks whether the daily look is due.
const LOOK: Duration = Duration::from_secs(10 * 60);

/// What follows once a skin is there.
pub enum Then {
    /// It becomes the skin of every session, unless another one was chosen by then. `own` is the skin
    /// that the session's `GAMEBAR_SKIN` names.
    Use { choice: Choice, own: Option<String> },
    /// It is pinned, unless its pin `was` changed by then.
    Pin { choice: Choice, was: Option<String> },
}

impl Then {
    fn is_wanted(&self) -> bool {
        match self {
            Then::Use { choice, .. } | Then::Pin { choice, .. } => choice.is_last(),
        }
    }
}

/// What the user asked for. Each says in the end what came of it.
pub enum Errand {
    /// Asks a source for its skins and adds it.
    Add(Source),
    Get {
        source: Option<Source>,
        name: String,
        version: Option<Version>,
        is_confirmed: bool,
        /// What to write to agree to a large package.
        command: String,
        then: Then,
    },
    /// Updates one skin, or all that may be.
    Update {
        name: Option<String>,
        is_confirmed: bool,
    },
}

pub enum Task {
    /// The user's directory is known; nothing looks for updates before this one.
    Start(PathBuf),
    /// A skin that is asked for is missing.
    Fetch(String),
    Asked(PathBuf, Errand),
}

/// The way to the thread. Without a server there is none, and nothing is done.
#[derive(Clone)]
pub struct Keeper(Option<Sender<Task>>);

struct Work {
    store: Store,
    settings: SettingsFile,
    /// The packages that wait for the user's word.
    waiting: BTreeMap<(Source, String), Confirmed>,
    again: Again,
    out: Out,
    clock: fn() -> f64,
}

impl Keeper {
    pub fn start(server: Option<Server>, clock: fn() -> f64, again: Again, out: Out) -> Keeper {
        let Some(server) = server else {
            return Keeper(None);
        };
        let (tasks, to_do) = channel();
        let open = move |dir: PathBuf| Work {
            store: Store::new(dir.clone(), server.clone(), false),
            settings: SettingsFile::new(dir),
            waiting: BTreeMap::new(),
            again: again.clone(),
            out: out.clone(),
            clock,
        };
        let started = std::thread::Builder::new()
            .name("gamebar-skins".into())
            .spawn(move || run(open, &to_do));
        Keeper(started.is_ok().then_some(tasks))
    }

    pub fn send(&self, task: Task) {
        if let Some(tasks) = &self.0 {
            // A thread that is gone does nothing more, and the bar draws on.
            let _ = tasks.send(task);
        }
    }

    /// Has `errand` done for the user directory `dir`; false when nothing is downloaded here.
    pub fn ask(&self, dir: &Path, errand: Errand) -> bool {
        self.send(Task::Asked(dir.into(), errand));
        self.0.is_some()
    }
}

fn run(open: impl Fn(PathBuf) -> Work, tasks: &Receiver<Task>) {
    let mut work: Option<Work> = None;
    let mut is_started = false;
    loop {
        match tasks.recv_timeout(LOOK) {
            Ok(Task::Start(dir)) => {
                work.get_or_insert_with(|| open(dir));
                is_started = true;
            }
            Ok(Task::Fetch(name)) => {
                if let Some(work) = &mut work {
                    work.fetch(&name);
                }
                continue;
            }
            Ok(Task::Asked(dir, errand)) => {
                // A session that draws nothing can be asked too.
                let work = work.get_or_insert_with(|| open(dir));
                let lines = work.errand(errand).unwrap_or_else(|why| vec![why]);
                work.out.say(&BarLine::Result(&clean(&lines)));
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(work) = work.as_mut().filter(|_| is_started) {
            work.look();
        }
    }
}

impl Work {
    fn now(&self) -> i64 {
        ((self.clock)() * 1000.0) as i64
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

    /// Notes that `offer` waits for the user's word, and returns what to say of it.
    fn ask(&mut self, offer: &Offer, large: Confirmed, command: &str) -> String {
        let source = offer.source.as_str();
        let ask = update::ask(&offer.folder(), source, large.size, command);
        let key = (offer.source.clone(), offer.folder());
        self.waiting.insert(key, large);
        ask
    }

    /// Installs `offer`. The error is why it is not there, or what to write to agree to its size.
    fn install(&mut self, offer: &Offer, how: &How, command: &str) -> Result<(), String> {
        match self.store.install(offer, self.now(), how) {
            Outcome::Installed | Outcome::Present => Ok(()),
            Outcome::Large(large) => Err(self.ask(offer, large, command)),
            Outcome::Busy => Err("another session is installing a skin; try it again".into()),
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
        let version = settings.pins.get(name).and_then(|v| version_of(v));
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
                let ask = self.ask(&offer, large, &command);
                self.warn(&ask);
            }
            Outcome::Failed(why) => self.warn(&why),
            _ => {}
        }
    }

    /// How a package that the user asked for is installed: what they agreed to counts only for the
    /// very package that they were asked about.
    fn how(&self, offer: &Offer, is_confirmed: bool) -> How<'static> {
        let key = (offer.source.clone(), offer.folder());
        let asked = || {
            let here = self.waiting.get(&key).cloned();
            here.or_else(|| update::asked_of(self.store.user_dir(), offer))
        };
        How {
            is_asked: true,
            confirmed: is_confirmed.then(asked).flatten(),
            ..How::default()
        }
    }

    fn errand(&mut self, errand: Errand) -> Result<Vec<String>, String> {
        let dir = self.store.user_dir().to_owned();
        let settings = settings::read(&dir)?;
        match errand {
            Errand::Add(source) => {
                let offers = self.store.offers_of_any(&source, self.now(), true);
                offers.map_err(|why| format!("{why}; it is not added"))?;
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
                is_confirmed,
                command,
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
                let is_wanted = || then.is_wanted();
                let how = How {
                    over: match &then {
                        Then::Use { .. } => Over::Any,
                        Then::Pin { was, .. } => Over::Pinned(was.clone()),
                    },
                    wanted: Some(&is_wanted),
                    ..self.how(&offer, is_confirmed)
                };
                self.install(&offer, &how, &command)?;
                let _turn = turn(&dir)?;
                if !then.is_wanted() {
                    let folder = offer.folder();
                    return Err(format!(
                        "{folder} is there, but you asked for something else meanwhile"
                    ));
                }
                match then {
                    Then::Use { own, .. } => {
                        let said = select(&dir, &name, own.as_deref())?;
                        (self.again)();
                        Ok(vec![said])
                    }
                    Then::Pin { .. } => {
                        let there = downloaded_as(&dir, &name).map(|d| d.version);
                        if there.as_ref() != Some(&offer.version) {
                            return Err(format!("{name} was replaced meanwhile; it is not pinned"));
                        }
                        Ok(vec![pin(&dir, &name, &offer.version)?])
                    }
                }
            }
            Errand::Update { name, is_confirmed } => {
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
                        let done = self.update(&skin, &settings, is_confirmed, &mut asked);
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
        is_confirmed: bool,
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
            ..self.how(offer, is_confirmed)
        };
        self.install(offer, &how, &update::confirm_command(name))?;
        Ok(format!(
            "{name} is {} now, after {}",
            offer.version, skin.version
        ))
    }
}
