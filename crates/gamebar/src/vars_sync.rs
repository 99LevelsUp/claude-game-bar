//! The rhythm in which a session and the file of its skin's variables meet.
//!
//! Once a second the script's table is read and a thread of its own looks at the file, so no frame
//! waits for the file or its lock. There is one exchange at a time: the next one starts from what
//! the last one found. A session has [`SAVES`] saves in reserve and gains one every [`GAIN`]
//! seconds, so a click is saved within a second and a script that writes all the time waits.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use gamebar_core::lua::{Changes, Script, Stored};

use crate::vars_store::{Answer, VarsStore};

/// The seconds between two looks.
const EVERY: f64 = 1.0;
/// Reading and filling the table takes at most one part in so many of the time.
const SHARE: f64 = 100.0;
/// How many saves there are at once.
const SAVES: f64 = 10.0;
/// The seconds until there is one more.
const GAIN: f64 = 10.0;
/// How long the last save is tried.
const LAST: Duration = Duration::from_millis(250);
/// The time between two tries of it.
const PAUSE: Duration = Duration::from_millis(10);

struct Job {
    base: Arc<Stored>,
    changes: Changes,
    can_write: bool,
}

/// Keeps the variables of a script and those in the file together. A script that takes over from
/// another one, with its variables, goes on here as well.
pub struct VarsSync {
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
    is_waiting: bool,
    /// Whether the thread is gone.
    is_over: bool,
    /// When to look again.
    next: f64,
    /// When all saves are there again.
    full_at: f64,
}

impl VarsSync {
    /// Starts the thread, which calls `wake` whenever there is something for [`VarsSync::step`].
    pub fn start(mut store: VarsStore, wake: impl Fn() + Send + 'static) -> io::Result<VarsSync> {
        let (jobs, to_do) = channel::<Job>();
        let (done, answers) = channel();
        let run = move || {
            for job in to_do {
                let answer = store.exchange(&job.base, &job.changes, job.can_write);
                if done.send(answer).is_err() {
                    break;
                }
                wake();
            }
        };
        std::thread::Builder::new()
            .name("gamebar-vars".into())
            .spawn(run)?;
        Ok(VarsSync {
            jobs,
            answers,
            is_waiting: false,
            is_over: false,
            next: f64::NEG_INFINITY,
            full_at: f64::NEG_INFINITY,
        })
    }

    /// Does what is due at `now`, without waiting. Returns what the user should know.
    pub fn step(&mut self, script: &Script, now: f64) -> Option<String> {
        let start = Instant::now();
        let mut warning = None;
        if self.is_waiting {
            match self.answers.try_recv() {
                Ok(answer) => warning = self.take(script, answer, now),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(self.stop()),
            }
        }
        if now >= self.next && !self.is_over {
            self.next = now + EVERY;
            let can_write = self.full_at <= now + (SAVES - 1.0) * GAIN;
            if !self.send(script, can_write) {
                warning = Some(self.stop());
            }
        }
        let took = start.elapsed().as_secs_f64();
        self.next = self.next.max(now + SHARE * took);
        warning
    }

    /// When there is something to do again; None while the thread works, which calls then.
    pub fn next_wake(&self) -> Option<f64> {
        (!self.is_waiting && !self.is_over).then_some(self.next)
    }

    /// Saves what the script has now, before the process ends or another script takes over. Waits
    /// no longer than [`LAST`].
    pub fn finish(&mut self, script: &Script, now: f64) -> Option<String> {
        let until = Instant::now() + LAST;
        let mut warning = None;
        let mut is_sent = false;
        loop {
            if self.is_waiting {
                let left = until.saturating_duration_since(Instant::now());
                let Ok(answer) = self.answers.recv_timeout(left) else {
                    return warning;
                };
                let is_done = is_sent && answer.is_done;
                warning = self.take(script, answer, now).or(warning);
                if is_done {
                    return warning;
                }
            }
            if is_sent {
                std::thread::sleep(PAUSE);
            }
            if self.is_over || Instant::now() >= until || !self.send(script, true) {
                return warning;
            }
            is_sent = true;
        }
    }

    fn send(&mut self, script: &Script, can_write: bool) -> bool {
        let (base, changes) = script.read_vars();
        let job = Job {
            base,
            changes,
            can_write,
        };
        self.is_waiting = self.jobs.send(job).is_ok();
        self.is_waiting
    }

    fn take(&mut self, script: &Script, answer: Answer, now: f64) -> Option<String> {
        self.is_waiting = false;
        if answer.has_written {
            self.full_at = self.full_at.max(now) + GAIN;
        }
        script.take_vars(answer.file, &answer.merged.left_out);
        answer.warning
    }

    fn stop(&mut self) -> String {
        self.is_waiting = false;
        self.is_over = true;
        "the skin's variables are no longer saved".into()
    }
}
