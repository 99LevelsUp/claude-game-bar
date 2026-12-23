//! The thread that downloads and updates skins, so that nothing else waits for the network or for the
//! lock of the skins folder.
//!
//! It works off its tasks one by one, and in between looks for updates now and then
//! ([`crate::skins::update`]).

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use semver::Version;

use super::Out;
use super::lines::BarLine;
use crate::settings::{Settings, SettingsFile};
use crate::skins::download::Server;
use crate::skins::store::{How, Outcome, Store};
use crate::skins::update::{self, Wish};

/// How often it asks whether the daily look is due.
const LOOK: Duration = Duration::from_secs(10 * 60);

pub enum Task {
    /// The user's directory is known; nothing happens before this one.
    Start(PathBuf),
    /// A skin that is asked for is missing.
    Fetch(String),
}

/// The way to the thread. Without a server there is none, and nothing is done.
pub struct Keeper(Option<Sender<Task>>);

struct Work {
    store: Store,
    settings: SettingsFile,
    out: Out,
    clock: fn() -> f64,
}

impl Keeper {
    pub fn start(server: Option<Server>, clock: fn() -> f64, out: Out) -> Keeper {
        let Some(server) = server else {
            return Keeper(None);
        };
        let (tasks, to_do) = channel();
        let run = move || run(server, clock, out, &to_do);
        let started = std::thread::Builder::new()
            .name("gamebar-skins".into())
            .spawn(run);
        Keeper(started.is_ok().then_some(tasks))
    }

    pub fn send(&self, task: Task) {
        if let Some(tasks) = &self.0 {
            // A thread that is gone does nothing more, and the bar draws on.
            let _ = tasks.send(task);
        }
    }
}

fn run(server: Server, clock: fn() -> f64, out: Out, tasks: &Receiver<Task>) {
    let mut work: Option<Work> = None;
    loop {
        match tasks.recv_timeout(LOOK) {
            Ok(Task::Start(user_dir)) => {
                work = Some(Work {
                    store: Store::new(user_dir.clone(), server.clone(), false),
                    settings: SettingsFile::new(user_dir),
                    out: out.clone(),
                    clock,
                });
            }
            Ok(Task::Fetch(name)) => {
                if let Some(work) = &mut work {
                    work.fetch(&name);
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(work) = &mut work {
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

    /// Downloads a skin that is missing. The session finds it by itself then.
    fn fetch(&mut self, name: &str) {
        let settings = self.settings();
        if settings.sources.is_empty() {
            return;
        }
        let version = settings.pins.get(name).and_then(|v| Version::parse(v).ok());
        let wish = Wish {
            name,
            source: None,
            version: version.as_ref(),
        };
        let now = self.now();
        let offer = match update::find_offer(&self.store, &settings.sources, wish, now, false) {
            Ok(offer) => offer,
            Err(why) => return self.warn(&why),
        };
        match self.store.install(&offer, now, &How::default()) {
            Outcome::Large(large) => {
                let command = format!("/game-bar skin use {name} confirm");
                self.warn(&update::ask(&offer, large.size, &command));
            }
            Outcome::Failed(why) => self.warn(&why),
            _ => {}
        }
    }
}
