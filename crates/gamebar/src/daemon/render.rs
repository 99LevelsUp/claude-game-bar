//! The render thread: the one thread that draws sessions.
//!
//! The skin scripts' host keeps its programs behind `Rc` and is not `Send`, the script pass keeps
//! per-thread state, and renders write shared state files, so every render runs here, in turn, as
//! 3.x's daemon renders its sessions one after another. The connection threads only read requests
//! and write answers; each hands its request over and waits for the answer.
//!
//! A render runs inside `catch_unwind`: a render that panics answers an error, and the session's
//! kept state and the script host, which the panic may have left half changed, are dropped and
//! made again. The thread lives on.
//!
//! The skin scripts' time comes from a pass that a new render starts once 3.x's pass period
//! (500 ms) has gone by since the last one began, so the scripts of every session rendered within
//! one period share one pass budget, as all of 3.x's sessions share the budget of one loop pass.
//!
//! A stream's render draws at the whole second of the daemon's clock, so its unchanged inputs draw
//! the same bytes all second long; the placements of the session's skin are read again only for a
//! frame that differs from the last one the stream sent. The thread also keeps which sessions open
//! streams hold, so eviction passes them by.
//!
//! A request carries its client's deadline. A request still queued when its deadline passes (its
//! client has been answered with a timeout) is not rendered; the thread moves on to the next.
//!
//! The Git Bash count is taken for the whole process, at most once per `GAMEBAR_MSYS_TTL`. A
//! session's journal gets it before the session's render whenever it differs from the count last
//! written there, and again when the line written last no longer stands where it ended: the hook
//! starts a session's journal again when the session is resumed or compacted, and the journal may
//! have grown past that point again before the next render. A count
//! counts as written only once its append succeeded.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use gamebar_core::dirs::{sid_key, state_paths};
use gamebar_core::games::Registry;
use gamebar_core::host::Host;
use gamebar_core::js::{Obj, Value, json_parse, json_stringify};
use gamebar_core::render::{RenderOptions, Scripts, WarningStore};
use gamebar_core::select::select_placements;
use gamebar_core::skin::load::SkinCache;

use super::protocol::{Answer, PlacementInfo, RenderRequest, Status, StreamFrame};
use super::sessions::Sessions;
use super::shared::{Config, Installer, Stopper};
use crate::host::{LiveHost, ScriptHost};
use crate::reap;

/// 3.x's loop period: one script pass per period.
pub const PASS_PERIOD: Duration = Duration::from_millis(500);

/// How often the thread looks at the stop flag while no request comes.
const IDLE_WAKE: Duration = Duration::from_millis(250);

/// How often idle sessions are evicted.
const EVICT_EVERY: Duration = Duration::from_secs(1);

/// What a connection thread hands over. A render carries the deadline its client waits until.
pub(super) enum Job {
    Render(RenderRequest, Sender<Answer>, Instant),
    Status(Sender<Answer>),
    /// A stream's render; its thread waits for the outcome as long as the stream lives.
    Stream(StreamJob, Sender<StreamOutcome>),
    /// A stream opened on the session with this key.
    Hold(String),
    /// A stream on the session with this key closed.
    Release(String),
}

/// One render of a stream.
pub(super) struct StreamJob {
    /// The session's payload and environment, its size already set in the environment.
    pub request: RenderRequest,
    pub columns: u32,
    pub rows: u32,
    /// The last frame the stream sent, if any.
    pub last: Option<Arc<StreamFrame>>,
}

/// What a stream's render gives.
#[derive(Debug)]
pub(super) enum StreamOutcome {
    /// The same bytes at the same size as the last frame sent.
    Unchanged,
    Frame(StreamFrame),
    Error(String),
}

/// The answer to a render whose client stopped waiting before its turn came.
const EXPIRED: &str = "the request expired before its render";

/// The render thread's state.
pub(super) struct Renderer {
    config: Arc<Config>,
    scripts: ScriptHost,
    pass_started: Option<Instant>,
    /// When each warning under a bar first appeared: one store for the process, as 3.x keeps it.
    warnings: Obj,
    sessions: Sessions,
    next_evict: Instant,
    bash: BashCount,
    /// Counts the live Git Bash shells.
    count_bash: fn() -> Option<usize>,
    installer: Option<Installer>,
}

/// The process's Git Bash count and when it was taken.
#[derive(Default)]
struct BashCount {
    taken: Option<Instant>,
    n: Option<usize>,
}

impl BashCount {
    /// The count at `now`: the kept one while it is younger than `ttl`, else the one `take` gives.
    fn at(&mut self, now: Instant, ttl: Duration, take: fn() -> Option<usize>) -> Option<usize> {
        if self
            .taken
            .is_none_or(|t| now.saturating_duration_since(t) >= ttl)
        {
            self.taken = Some(now);
            self.n = take();
        }
        self.n
    }
}

impl Renderer {
    pub(super) fn new(config: Arc<Config>) -> Renderer {
        let installer = match (&config.user_dir, config.inert) {
            (Some(dir), false) => Some(Installer::new(dir)),
            _ => None,
        };
        Renderer {
            scripts: ScriptHost::new(),
            pass_started: None,
            warnings: Obj::new(),
            sessions: Sessions::new(config.unrendered_ttl),
            next_evict: Instant::now(),
            bash: BashCount::default(),
            count_bash: reap::msys_count,
            installer,
            config,
        }
    }

    /// Serves jobs until the daemon stops or every sender is gone.
    pub(super) fn run(mut self, jobs: Receiver<Job>, stopper: &Stopper) {
        while !stopper.stopping() {
            let job = match jobs.recv_timeout(IDLE_WAKE) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let _ = catch_unwind(AssertUnwindSafe(|| self.serve(job, Instant::now())));
        }
    }

    /// Evicts idle sessions when that is due, then answers `job`.
    fn serve(&mut self, job: Option<Job>, now: Instant) {
        if now >= self.next_evict {
            self.sessions.evict(now);
            self.next_evict = now + EVICT_EVERY;
        }
        match job {
            Some(Job::Render(_, reply, deadline)) if now >= deadline => {
                let _ = reply.send(Answer::Error(EXPIRED.to_owned()));
            }
            Some(Job::Render(request, reply, _)) => {
                let _ = reply.send(self.render(request));
            }
            Some(Job::Status(reply)) => {
                let _ = reply.send(self.status());
            }
            Some(Job::Stream(job, reply)) => {
                let _ = reply.send(self.stream(job));
            }
            Some(Job::Hold(key)) => self.sessions.hold(&key),
            Some(Job::Release(key)) => self.sessions.release(&key, now),
            None => {}
        }
    }

    fn status(&self) -> Answer {
        Answer::Status(Status {
            pid: std::process::id(),
            version: crate::VERSION.to_owned(),
            sessions: self.sessions.len(),
            reaper: self.config.reap_enabled,
        })
    }

    /// A one-shot render, at the clock's time to the millisecond.
    fn render(&mut self, request: RenderRequest) -> Answer {
        let now_s = (self.config.clock)();
        match self.draw(request, now_s, |_| false).0 {
            Ok(frame) => Answer::Frame(frame),
            Err(e) => Answer::Error(e),
        }
    }

    /// A stream's render, at the clock's whole second, so that every render within one second of
    /// unchanged inputs draws the same bytes. The skin's placements are read only for a frame that
    /// differs from the last one sent.
    fn stream(&mut self, job: StreamJob) -> StreamOutcome {
        let StreamJob {
            request,
            columns,
            rows,
            last,
        } = job;
        let now_s = (self.config.clock)().floor();
        let differs = |frame: &str| {
            last.as_ref()
                .is_none_or(|l| l.frame != frame || l.columns != columns || l.rows != rows)
        };
        match self.draw(request, now_s, differs) {
            (Ok(frame), Some(placements)) => StreamOutcome::Frame(StreamFrame {
                frame,
                columns,
                rows,
                placements,
            }),
            (Ok(_), None) => StreamOutcome::Unchanged,
            (Err(e), _) => StreamOutcome::Error(e),
        }
    }

    /// Draws the session of `request` at `now_s`: its frame's text, and the placements of the
    /// skin it draws when `placements_for` says the frame needs them.
    fn draw(
        &mut self,
        request: RenderRequest,
        now_s: f64,
        placements_for: impl FnOnce(&str) -> bool,
    ) -> (Result<String, String>, Option<Placed>) {
        let data = match json_parse(&request.payload) {
            Ok(v @ Value::Obj(_)) => v,
            _ => return (Err("the payload is not a JSON object".to_owned()), None),
        };
        let sid = data.get("session_id").clone();
        let key = sid_key(&sid);
        let now = Instant::now();
        if self
            .pass_started
            .is_none_or(|t| now.duration_since(t) >= PASS_PERIOD)
        {
            self.scripts.start_pass();
            self.pass_started = Some(now);
        }
        let config = &self.config;
        let count = self.bash.at(now, config.msys_ttl, self.count_bash);
        let session = self.sessions.render(&key, now);
        let scripts = &mut self.scripts;
        let warnings = &mut self.warnings;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut host = LiveHost::new(
                &config.package_root,
                Arc::clone(&config.base_env),
                request.env,
            )
            .with_scripts(scripts);
            if let Some(n) = count {
                let journal = state_paths(&mut host, &sid).journal;
                let written = session.count == Some(n)
                    && line_stands(&journal, session.journal_len, &session.journal_line);
                if !written && let Ok((len, line)) = count_into_journal(&journal, n, now_s) {
                    session.count = Some(n);
                    session.journal_len = len;
                    session.journal_line = line;
                }
            }
            let frame = (config.render)(
                &mut host,
                RenderOptions {
                    data,
                    now: now_s,
                    blank: false,
                    session: None,
                    warning_store: WarningStore::Memory(warnings),
                    scripts: Scripts::Kept(&mut session.scripts),
                },
            )
            .map(|lines| frame_text(&lines));
            let placed = match &frame {
                Ok(text) if placements_for(text) => Some(placements(&mut host)),
                _ => None,
            };
            (frame, placed, host.take_installs())
        }));
        match outcome {
            Ok((frame, placed, installs)) => {
                if let Some(installer) = &self.installer {
                    installs.iter().for_each(|i| installer.request(i));
                }
                (frame, placed)
            }
            Err(_) => {
                self.sessions.remove(&key);
                self.scripts = ScriptHost::new();
                self.pass_started = None;
                (Err("the render failed".to_owned()), None)
            }
        }
    }

    /// The sessions kept, for tests that look inside a renderer.
    #[cfg(test)]
    fn sessions(&self) -> &Sessions {
        &self.sessions
    }
}

/// The surfaces of the skin a session draws; None when no skin can be drawn.
pub(crate) type Placed = Option<Vec<PlacementInfo>>;

/// The surfaces of the skin the session of `host` draws, resolved as its render resolves it:
/// the selected skin, or the default skin when the selected one cannot be drawn, with the
/// placements table merged over drawing the whole tree under the prompt.
pub(crate) fn placements(host: &mut dyn Host) -> Placed {
    let reg = Registry::load(host).ok()?;
    let placed = select_placements(host, &reg, &mut SkinCache::new()).ok()??;
    Some(
        placed
            .placements
            .all()
            .iter()
            .map(|p| PlacementInfo {
                surface: p.surface.key().to_owned(),
                node: p.node.clone(),
                path: p.path.clone(),
                max_fps: p.max_fps,
            })
            .collect(),
    )
}

/// The frame's text: every line followed by a newline.
pub(crate) fn frame_text(lines: &[String]) -> String {
    let mut text = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// Appends `n`, the number of live Git Bash shells, to the session's `journal` as 3.x's hook does,
/// where the render folds it into `sys.zombies`, and returns the journal's length after the
/// write with the line written. (Off Windows there is no count to append.)
fn count_into_journal(journal: &str, n: usize, now_s: f64) -> io::Result<(u64, String)> {
    let line = gamebar_core::obj! {
        "name" => "msys",
        "ev" => gamebar_core::obj! { "msys" => gamebar_core::obj! { "n" => n as f64 } },
        "ts" => now_s,
    };
    let mut text = json_stringify(&line, "")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the line has no JSON form"))?;
    text.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(journal)?;
    file.write_all(text.as_bytes())?;
    Ok((file.metadata()?.len(), text))
}

/// Whether `journal` still holds `line` ending at `end`.
fn line_stands(journal: &str, end: u64, line: &str) -> bool {
    let Some(start) = end.checked_sub(line.len() as u64) else {
        return false;
    };
    let mut found = vec![0; line.len()];
    std::fs::File::open(journal).is_ok_and(|mut file| {
        file.seek(SeekFrom::Start(start)).is_ok()
            && file.read_exact(&mut found).is_ok()
            && found == line.as_bytes()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::UserId;
    use std::cell::Cell;
    use std::collections::HashMap;

    fn one_line(
        _host: &mut LiveHost<'_>,
        _options: RenderOptions<'_>,
    ) -> Result<Vec<String>, String> {
        Ok(vec!["line".to_owned()])
    }

    fn renderer_with(dir: &std::path::Path, inert: &str) -> Renderer {
        let vars: HashMap<String, String> = [
            ("GAMEBAR_RUNTIME_DIR", dir.join("rt")),
            ("GAMEBAR_USER_DIR", dir.join("user")),
            (crate::env::HOME_KEY, dir.join("home")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_string_lossy().into_owned()))
        .chain([("GAMEBAR_INERT".to_owned(), inert.to_owned())])
        .collect();
        let mut config = Config::from_vars(vars, UserId(vec![1]));
        config.render = one_line;
        Renderer::new(Arc::new(config))
    }

    fn renderer(dir: &std::path::Path) -> Renderer {
        renderer_with(dir, "1")
    }

    #[test]
    fn only_a_daemon_that_is_not_inert_fetches_assets() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(renderer_with(tmp.path(), "1").installer.is_none());
        assert!(renderer_with(tmp.path(), "0").installer.is_some());
    }

    fn request(sid: &str) -> RenderRequest {
        RenderRequest {
            payload: format!(r#"{{"session_id":"{sid}"}}"#),
            ..RenderRequest::default()
        }
    }

    #[test]
    fn a_payload_that_is_not_an_object_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        let bad = RenderRequest {
            payload: "[1]".to_owned(),
            ..RenderRequest::default()
        };
        assert!(matches!(r.render(bad), Answer::Error(_)));
        assert!(r.sessions().is_empty());
    }

    thread_local! {
        static TAKEN: Cell<usize> = const { Cell::new(0) };
        static SHELLS: Cell<usize> = const { Cell::new(0) };
    }

    /// A bash count that says how often it was taken.
    fn counted() -> Option<usize> {
        TAKEN.set(TAKEN.get() + 1);
        Some(SHELLS.get())
    }

    #[test]
    fn one_bash_count_serves_every_session_and_each_journal_gets_each_change_once() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        r.count_bash = counted;
        let journal = |sid: &str| tmp.path().join(format!("{sid}.json.jsonl"));
        let render = |r: &mut Renderer, sid: &str| {
            let state = tmp.path().join(format!("{sid}.json"));
            let mut req = request(sid);
            req.env = [(
                "GAMEBAR_STATE".to_owned(),
                state.to_string_lossy().into_owned(),
            )]
            .into();
            assert_eq!(r.render(req), Answer::Frame("line\n".to_owned()));
        };
        let counts = |sid: &str| -> Vec<f64> {
            std::fs::read_to_string(journal(sid))
                .unwrap_or_default()
                .lines()
                .map(|l| {
                    let line = json_parse(l).unwrap();
                    line.get("ev").get("msys").get("n").as_num().unwrap()
                })
                .collect()
        };

        // Within one time to live, one count serves every session, and each journal gets it once.
        Arc::get_mut(&mut r.config).unwrap().msys_ttl = Duration::from_secs(3600);
        SHELLS.set(3);
        for sid in ["a", "b", "a", "b"] {
            render(&mut r, sid);
        }
        assert_eq!(TAKEN.get(), 1);
        assert_eq!(counts("a"), [3.0]);
        assert_eq!(counts("b"), [3.0]);

        // A count taken again goes into a journal only when it changed.
        Arc::get_mut(&mut r.config).unwrap().msys_ttl = Duration::ZERO;
        render(&mut r, "a");
        SHELLS.set(4);
        render(&mut r, "a");
        assert_eq!(TAKEN.get(), 3);
        assert_eq!(counts("a"), [3.0, 4.0]);
        assert_eq!(counts("b"), [3.0]);
    }

    /// The `n` of every `msys` line in `journal`, other lines left out.
    fn msys_counts(journal: &std::path::Path) -> Vec<f64> {
        std::fs::read_to_string(journal)
            .unwrap_or_default()
            .lines()
            .map(|l| json_parse(l).unwrap())
            .filter(|line| line.get("name").as_str() == Some("msys"))
            .map(|line| line.get("ev").get("msys").get("n").as_num().unwrap())
            .collect()
    }

    #[test]
    fn a_journal_started_again_gets_the_same_count_again() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        r.count_bash = counted;
        Arc::get_mut(&mut r.config).unwrap().msys_ttl = Duration::from_secs(3600);
        SHELLS.set(5);
        let state = tmp.path().join("s.json");
        let journal = tmp.path().join("s.json.jsonl");
        let render = |r: &mut Renderer| {
            let mut req = request("s");
            req.env = [(
                "GAMEBAR_STATE".to_owned(),
                state.to_string_lossy().into_owned(),
            )]
            .into();
            assert_eq!(r.render(req), Answer::Frame("line\n".to_owned()));
        };

        render(&mut r);
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);

        // A resume truncates the journal and the hook appends its own first line, shorter than
        // the count's: the unchanged count goes in again.
        std::fs::write(&journal, "{\"name\":\"SessionStart\"}\n").unwrap();
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);

        // A journal started again and grown past where the count ended before the next render
        // gets it again too.
        let long = "{\"name\":\"SessionStart\",\"pad\":\"".to_owned() + &"x".repeat(400) + "\"}\n";
        std::fs::write(&journal, long).unwrap();
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);

        // A journal swept away gets it again as well.
        std::fs::remove_file(&journal).unwrap();
        render(&mut r);
        assert_eq!(msys_counts(&journal), [5.0]);
        assert_eq!(TAKEN.get(), 1);
    }

    #[test]
    fn a_count_that_could_not_be_written_is_written_later() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        r.count_bash = counted;
        Arc::get_mut(&mut r.config).unwrap().msys_ttl = Duration::from_secs(3600);
        SHELLS.set(2);
        let state = tmp.path().join("s.json");
        let journal = tmp.path().join("s.json.jsonl");
        let mut req = request("s");
        req.env = [(
            "GAMEBAR_STATE".to_owned(),
            state.to_string_lossy().into_owned(),
        )]
        .into();
        // A folder stands where the journal goes, so the append fails.
        std::fs::create_dir(&journal).unwrap();
        r.render(req.clone());
        // An empty journal is not shorter than one never written: only a count never written
        // goes in here.
        std::fs::remove_dir(&journal).unwrap();
        std::fs::write(&journal, "").unwrap();
        r.render(req);
        assert_eq!(msys_counts(&journal), [2.0]);
    }

    /// A render that counts its calls.
    fn counting(
        _host: &mut LiveHost<'_>,
        _options: RenderOptions<'_>,
    ) -> Result<Vec<String>, String> {
        RENDERS.set(RENDERS.get() + 1);
        Ok(vec!["line".to_owned()])
    }

    thread_local! {
        static RENDERS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn a_render_whose_client_stopped_waiting_is_not_drawn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        Arc::get_mut(&mut r.config).unwrap().render = counting;
        let now = Instant::now();

        let (reply, answer) = std::sync::mpsc::channel();
        r.serve(Some(Job::Render(request("late"), reply, now)), now);
        assert_eq!(answer.recv().unwrap(), Answer::Error(EXPIRED.to_owned()));
        assert_eq!(RENDERS.get(), 0);
        assert!(r.sessions().is_empty());

        let (reply, answer) = std::sync::mpsc::channel();
        let deadline = now + Duration::from_secs(2);
        r.serve(Some(Job::Render(request("next"), reply, deadline)), now);
        assert_eq!(answer.recv().unwrap(), Answer::Frame("line\n".to_owned()));
        assert_eq!(RENDERS.get(), 1);
    }
}
