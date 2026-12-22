//! The measurements sessions share, taken on a thread of their own: git per worktree, the pull
//! request per repository and branch, the Git Bash count per machine.
//!
//! The render thread says what its surfaces demand ([`Wants`]) and never waits: a reading reaches
//! it as a [`News`]. The thread looks at a measurement when it is due by the demanded frequency,
//! and takes the reading another session made or makes one ([`crate::lease`]). Git is also due
//! after the end of a turn or a write tool ([`SharedSources::changed`]), once its window
//! (`GAMEBAR_GIT_TTL`, 4 s) since the last measurement is over. A measurement that failed once is
//! tried again after its window, so one slow start does not leave a value missing for long.
//!
//! What nothing demands is not measured, and dropping the [`SharedSources`] ends a command that
//! still runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use sha2::{Digest, Sha256};

use gamebar_core::json::{num, text};
use gamebar_core::metrics::catalogue::Source;
use gamebar_core::metrics::registry::holds;
use gamebar_core::text::hex;

use super::{gh, git};
use crate::lease::{self, Measured, Reading, Taken};
use crate::tool::ToolCommand;

/// The least time between two questions about one pull request.
const PR_WINDOW: f64 = 10.0;
/// When a measurement another session was making is looked at again.
const BUSY_RETRY: f64 = 0.25;
/// The longest sleep, so a clock that was set is noticed.
const LONGEST: f64 = 30.0;
/// How often files nobody reads are looked for.
const SWEEP: f64 = 24.0 * 3600.0;

/// How the sources are measured.
#[derive(Clone)]
pub struct Tools {
    pub git: ToolCommand,
    /// None: pull requests are not asked for.
    pub gh: Option<ToolCommand>,
    /// Counts the live Git Bash shells; None where they are not counted.
    pub count_bash: Option<fn() -> Option<usize>>,
    /// `GAMEBAR_GIT_TTL` and `GAMEBAR_MSYS_TTL`: the least time between two measurements.
    pub git_ttl: Duration,
    pub msys_ttl: Duration,
    /// Seconds since the epoch.
    pub clock: fn() -> f64,
}

/// What a session's surfaces demand: for each source the seconds between two readings, None when
/// nothing demands it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wants {
    /// The runtime directory; None when it may not be used.
    pub dir: Option<PathBuf>,
    pub cwd: String,
    /// The host, owner and name of the session's remote.
    pub repo: Option<(String, String, String)>,
    pub git: Option<f64>,
    pub pr: Option<f64>,
    pub bash: Option<f64>,
}

/// A reading of `source`, for a session in `cwd`; its `every` is how often this session has it
/// measured.
#[derive(Debug)]
pub struct News {
    pub source: Source,
    pub cwd: String,
    pub reading: Reading,
}

enum Ask {
    Wants(Wants),
    /// The working tree may have changed, at this time.
    Changed(f64),
}

/// The measuring thread, as the render thread holds it.
pub struct SharedSources {
    asks: Option<Sender<Ask>>,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    clock: fn() -> f64,
    wants: Wants,
}

impl SharedSources {
    pub fn start(tools: Tools) -> SharedSources {
        let (asks, inbox) = mpsc::channel();
        let (sent, news) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let clock = tools.clock;
        let mut worker = Worker {
            tools,
            news: sent,
            stop: Arc::clone(&stop),
            wants: Wants::default(),
            changed: 0.0,
            bash: Slot::default(),
            git: Slot::default(),
            pr: Slot::default(),
            swept: None,
        };
        let thread = std::thread::Builder::new()
            .name("gamebar-shared".into())
            .spawn(move || worker.run(&inbox))
            .ok();
        SharedSources {
            asks: Some(asks),
            news,
            stop,
            thread,
            clock,
            wants: Wants::default(),
        }
    }

    /// Says what is demanded from now on.
    pub fn want(&mut self, wants: Wants) {
        if self.wants != wants {
            self.wants = wants.clone();
            self.ask(Ask::Wants(wants));
        }
    }

    /// Says that the working tree may have changed.
    pub fn changed(&self) {
        self.ask(Ask::Changed((self.clock)()));
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    /// The readings that came since the last call.
    pub fn take(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

impl Drop for SharedSources {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.asks = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// One source as this process sees it.
#[derive(Default)]
struct Slot {
    /// The measurement's name, "" for none.
    name: String,
    last: Option<Reading>,
    /// The directory of the session it was last told for.
    told: String,
    /// Not looked at before, since another session was measuring.
    retry_at: f64,
}

/// When a measurement runs.
#[derive(Clone, Copy)]
struct Pace {
    every: f64,
    /// The least time between two measurements.
    window: f64,
    /// When what it measures last changed.
    changed: f64,
}

impl Pace {
    fn new(every: f64, window: f64) -> Pace {
        Pace {
            every: every.max(window),
            window,
            changed: 0.0,
        }
    }

    /// When the measurement after `r` is due.
    fn next(&self, r: &Reading) -> f64 {
        if r.failures == 1 || self.changed > r.tried {
            r.tried + self.window
        } else {
            r.tried + self.every
        }
    }

    fn is_due(&self, r: &Reading, now: f64) -> bool {
        // One from well after now was made before the clock was set back.
        now >= self.next(r) || r.tried > now + 60.0
    }
}

struct Worker {
    tools: Tools,
    news: Sender<News>,
    stop: Arc<AtomicBool>,
    wants: Wants,
    changed: f64,
    bash: Slot,
    git: Slot,
    pr: Slot,
    /// The directory last swept, and when.
    swept: Option<(PathBuf, f64)>,
}

/// The process is ending.
struct Stopped;

impl Worker {
    fn run(&mut self, inbox: &Receiver<Ask>) {
        let mut next: Option<f64> = None;
        loop {
            let first = match next {
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => {
                    let wait = (at - (self.tools.clock)()).clamp(0.0, LONGEST);
                    inbox.recv_timeout(Duration::from_secs_f64(wait))
                }
            };
            if matches!(first, Err(RecvTimeoutError::Disconnected)) {
                return;
            }
            self.hear(first.into_iter().chain(inbox.try_iter()));
            match self.measure(inbox) {
                Ok(at) => next = at,
                Err(Stopped) => return,
            }
            self.sweep();
        }
    }

    /// Takes in what the render thread says; only the newest counts.
    fn hear(&mut self, asks: impl Iterator<Item = Ask>) {
        for ask in asks {
            match ask {
                Ask::Wants(w) => {
                    if w.cwd != self.wants.cwd {
                        // The render thread dropped what it had of the old folder, so even one it
                        // comes back to is told again.
                        self.git.told.clear();
                        self.pr.told.clear();
                    }
                    self.wants = w;
                }
                Ask::Changed(at) => self.changed = at,
            }
        }
    }

    /// Looks at every demanded source; when the next one is due, None when none is demanded.
    fn measure(&mut self, inbox: &Receiver<Ask>) -> Result<Option<f64>, Stopped> {
        let mut next = Vec::new();
        let tools = self.tools.clone();
        let stop = Arc::clone(&self.stop);
        let wants = self.wants.clone();
        if let (Some(every), Some(count)) = (wants.bash, tools.count_bash) {
            let pace = Pace::new(every, tools.msys_ttl.as_secs_f64());
            next.push(self.look(Source::GitBash, "gitbash", pace, || {
                count().map_or(Measured::Failed, |n| Measured::Value(num(n as f64)))
            })?);
        }
        // A pull request is found by its branch, which git knows.
        let pr = wants.pr.filter(|_| tools.gh.is_some());
        let every = [wants.git, pr].into_iter().flatten().reduce(f64::min);
        let (Some(every), false) = (every, wants.cwd.is_empty()) else {
            return Ok(next.into_iter().reduce(f64::min));
        };
        let root = git::root_of(Path::new(&wants.cwd));
        let pace = Pace {
            changed: self.changed,
            ..Pace::new(every, tools.git_ttl.as_secs_f64())
        };
        next.push(
            self.look(Source::Git, &format!("git-{}", key(&root)), pace, || {
                git::measure(&tools.git, &root, &stop)
            })?,
        );
        if let (Some(every), Some(gh)) = (pr, &tools.gh) {
            // While git ran the session may have left the folder, stopped asking or changed the
            // tree: then all is looked at anew.
            self.hear(inbox.try_iter());
            if self.wants != wants || self.changed != pace.changed {
                return Ok(Some(0.0));
            }
            let now = (tools.clock)();
            let git = self.git.last.as_ref();
            let git = git.filter(|r| holds(now, r.at, r.failures, pace.every));
            let branch = git.map_or("", |r| text(&r.value["branch"])).to_owned();
            let (name, site) = match &wants.repo {
                Some((site, owner, repo)) if !branch.is_empty() => {
                    let of = [site.as_str(), owner, repo, &branch].join("\n");
                    (format!("pr-{}", name_hash(&of)), site.as_str())
                }
                _ => (String::new(), ""),
            };
            let pace = Pace::new(every, PR_WINDOW);
            next.push(self.look(Source::PullRequest, &name, pace, || {
                gh::measure(gh, &root, site, &branch, &stop)
            })?);
        }
        Ok(next.into_iter().reduce(f64::min))
    }

    /// Takes the reading `name` of `source` when it is due and tells the render thread of a new
    /// one; when to look again.
    fn look(
        &mut self,
        source: Source,
        name: &str,
        pace: Pace,
        measure: impl FnOnce() -> Measured,
    ) -> Result<f64, Stopped> {
        let clock = self.tools.clock;
        let slot = match source {
            Source::GitBash => &mut self.bash,
            Source::Git => &mut self.git,
            _ => &mut self.pr,
        };
        let tell = |reading: &Reading| {
            let _ = self.news.send(News {
                source,
                cwd: self.wants.cwd.clone(),
                reading: Reading {
                    every: pace.every,
                    ..reading.clone()
                },
            });
        };
        if slot.name != name {
            // What was measured under the other name is not this one's.
            tell(&Reading {
                at: clock(),
                value: serde_json::Value::Null,
                tried: 0.0,
                failures: 0,
                every: pace.every,
            });
            *slot = Slot {
                name: name.to_owned(),
                told: self.wants.cwd.clone(),
                ..Slot::default()
            };
        }
        // Another folder of the same worktree: the reading holds there too.
        if slot.told != self.wants.cwd {
            slot.last.iter().for_each(tell);
            slot.told.clone_from(&self.wants.cwd);
        }
        if name.is_empty() {
            return Ok(f64::INFINITY);
        }
        let now = clock();
        let next = |slot: &Slot| {
            let due = slot.last.as_ref().map_or(0.0, |r| pace.next(r));
            due.max(slot.retry_at)
        };
        let is_due = |r: &Reading| pace.is_due(r, clock());
        if now < slot.retry_at || slot.last.as_ref().is_some_and(|r| !is_due(r)) {
            return Ok(next(slot));
        }
        let file = self.wants.dir.as_deref().map(|d| lease::file(d, name));
        let own = slot.last.as_ref();
        let taken = lease::take(file.as_deref(), own, pace.every, clock, is_due, measure);
        slot.retry_at = 0.0;
        let reading = match taken {
            Taken::Stopped => return Err(Stopped),
            Taken::Reading(r) => Some(r),
            Taken::Busy(r) => {
                slot.retry_at = clock() + BUSY_RETRY;
                r
            }
        };
        if let Some(r) = reading.filter(|r| slot.last.as_ref() != Some(r)) {
            tell(&r);
            slot.last = Some(r);
        }
        Ok(next(slot))
    }

    /// Removes the files nobody reads, once a day.
    fn sweep(&mut self) {
        let now = (self.tools.clock)();
        let Some(dir) = &self.wants.dir else {
            return;
        };
        let is_swept = |(d, at): &(PathBuf, f64)| d == dir && now - at < SWEEP;
        if !self.swept.as_ref().is_some_and(is_swept) {
            lease::sweep(dir);
            self.swept = Some((dir.clone(), now));
        }
    }
}

/// The name of a worktree's measurement: the same for every way to write its path.
fn key(root: &Path) -> String {
    let real = root.canonicalize();
    name_hash(&real.as_deref().unwrap_or(root).to_string_lossy())
}

fn name_hash(of: &str) -> String {
    hex(&Sha256::digest(of.as_bytes())[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(tried: f64, failures: u32) -> Reading {
        Reading {
            at: tried,
            value: serde_json::Value::Null,
            tried,
            failures,
            every: 30.0,
        }
    }

    #[test]
    fn a_change_and_a_first_failure_bring_the_next_measurement_forward() {
        let pace = Pace::new(30.0, 4.0);
        assert_eq!(pace.next(&reading(100.0, 0)), 130.0);
        assert_eq!(pace.next(&reading(100.0, 1)), 104.0);
        assert_eq!(pace.next(&reading(100.0, 2)), 130.0);
        let changed = Pace {
            changed: 101.0,
            ..pace
        };
        assert_eq!(changed.next(&reading(100.0, 0)), 104.0);
        assert_eq!(changed.next(&reading(102.0, 0)), 132.0);
        assert!(!pace.is_due(&reading(100.0, 0), 129.0));
        assert!(pace.is_due(&reading(100.0, 0), 130.0));
        assert!(pace.is_due(&reading(1000.0, 0), 130.0), "a clock set back");
        assert_eq!(Pace::new(4.0, 10.0).every, 10.0);
    }
}
