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

use std::collections::HashMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use gamebar_core::dirs::{sid_key, state_paths};
use gamebar_core::js::{Obj, Value, json_parse, json_stringify};
use gamebar_core::render::{RenderOptions, Scripts, WarningStore};

use super::protocol::{Answer, RenderRequest, Status};
use super::sessions::Sessions;
use super::shared::{Config, Installer, Stopper};
use crate::host::{FORWARDED_ENV, LiveHost, ScriptHost};
use crate::{assets, reap};

/// 3.x's loop period: one script pass per period.
pub const PASS_PERIOD: Duration = Duration::from_millis(500);

/// How often the thread looks at the stop flag and evicts idle sessions while no request comes.
const IDLE_WAKE: Duration = Duration::from_millis(250);

/// What a connection thread hands over.
pub(super) enum Job {
    Render(RenderRequest, Sender<Answer>),
    Status(Sender<Answer>),
}

/// The render thread's state.
pub(super) struct Renderer {
    config: Arc<Config>,
    scripts: ScriptHost,
    pass_started: Option<Instant>,
    /// When each warning under a bar first appeared: one store for the process, as 3.x keeps it.
    warnings: Obj,
    sessions: Sessions,
    installer: Option<Installer>,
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
            // A panic outside the render's own guard (reading the payload, writing the bash
            // count) costs this job its answer (its reply is dropped), never the thread.
            let _ = catch_unwind(AssertUnwindSafe(|| self.serve(job)));
        }
    }

    /// Evicts idle sessions, then answers `job`.
    fn serve(&mut self, job: Option<Job>) {
        self.sessions.evict(Instant::now());
        match job {
            Some(Job::Render(request, reply)) => {
                let _ = reply.send(self.render(request));
            }
            Some(Job::Status(reply)) => {
                let _ = reply.send(self.status());
            }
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

    fn render(&mut self, request: RenderRequest) -> Answer {
        let data = match json_parse(&request.payload) {
            Ok(v @ Value::Obj(_)) => v,
            _ => return Answer::Error("the payload is not a JSON object".to_owned()),
        };
        let sid = data.get("session_id").clone();
        let key = sid_key(&sid);
        let env: HashMap<String, String> = request
            .env
            .into_iter()
            .filter(|(k, _)| FORWARDED_ENV.contains(&k.as_str()))
            .collect();
        let now = Instant::now();
        if self
            .pass_started
            .is_none_or(|t| now.duration_since(t) >= PASS_PERIOD)
        {
            self.scripts.start_pass();
            self.pass_started = Some(now);
        }
        let now_s = assets::now_ms() as f64 / 1000.0;
        let config = &self.config;
        let session = self.sessions.render(&key, now);
        if session
            .counted_at
            .is_none_or(|t| now.duration_since(t) >= config.msys_ttl)
        {
            session.counted_at = Some(now);
            // Only a changed count is written, so an idle session's journal does not grow.
            if let Some(n) = reap::msys_count()
                && session.count != Some(n)
            {
                session.count = Some(n);
                count_into_journal(config, &env, &sid, n, now_s);
            }
        }
        let scripts = &mut self.scripts;
        let warnings = &mut self.warnings;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut host = LiveHost::new(&config.package_root, Arc::clone(&config.base_env), env)
                .with_scripts(scripts);
            let lines = (config.render)(
                &mut host,
                RenderOptions {
                    data,
                    now: now_s,
                    blank: false,
                    session: None,
                    warning_store: WarningStore::Memory(warnings),
                    scripts: Scripts::Kept(&mut session.scripts),
                },
            );
            (lines, host.take_installs())
        }));
        match outcome {
            Ok((lines, installs)) => {
                if let Some(installer) = &self.installer {
                    installs.iter().for_each(|i| installer.request(i));
                }
                match lines {
                    Ok(lines) => Answer::Frame(lines.iter().map(|l| format!("{l}\n")).collect()),
                    Err(e) => Answer::Error(e),
                }
            }
            Err(_) => {
                self.sessions.remove(&key);
                self.scripts = ScriptHost::new();
                self.pass_started = None;
                Answer::Error("the render failed".to_owned())
            }
        }
    }

    /// The sessions kept, for tests that look inside a renderer.
    #[cfg(test)]
    fn sessions(&self) -> &Sessions {
        &self.sessions
    }
}

/// Appends `n`, the number of live Git Bash shells, to the session's journal as 3.x's hook does,
/// where the render folds it into `sys.zombies`. (Off Windows there is no count to append.)
fn count_into_journal(
    config: &Config,
    env: &HashMap<String, String>,
    sid: &Value,
    n: usize,
    now_s: f64,
) {
    let mut host = LiveHost::new(
        &config.package_root,
        Arc::clone(&config.base_env),
        env.clone(),
    );
    let journal = state_paths(&mut host, sid).journal;
    let line = gamebar_core::obj! {
        "name" => "msys",
        "ev" => gamebar_core::obj! { "msys" => gamebar_core::obj! { "n" => n as f64 } },
        "ts" => now_s,
    };
    let Some(mut text) = json_stringify(&line, "") else {
        return;
    };
    text.push('\n');
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&journal)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::UserId;

    /// A render that panics for a session named `boom` and draws one line otherwise.
    fn fragile(
        _host: &mut LiveHost<'_>,
        options: RenderOptions<'_>,
    ) -> Result<Vec<String>, String> {
        if options.data.get("session_id").as_str() == Some("boom") {
            panic!("a render defect");
        }
        if let Scripts::Kept(state) = options.scripts {
            state.set("seen", Value::Num(1.0));
        }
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
        config.render = fragile;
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
    fn a_panicking_render_answers_an_error_and_drops_the_session() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = renderer(tmp.path());
        assert_eq!(r.render(request("ok")), Answer::Frame("line\n".to_owned()));
        assert!(r.sessions().contains("ok"));
        assert_eq!(
            r.render(request("boom")),
            Answer::Error("the render failed".to_owned())
        );
        assert!(!r.sessions().contains("boom"));
        assert_eq!(r.render(request("ok")), Answer::Frame("line\n".to_owned()));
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
}
