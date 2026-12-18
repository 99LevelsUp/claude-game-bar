//! The session's git state, probed on a thread of its own.
//!
//! 3.x's hook probes git with three commands, each with a one-second timeout: the branch, the
//! commits ahead of and behind the upstream, and the working tree's status
//! (`src/platform/snapshots.js`). The process asks for a probe at the session's start, at the end
//! of each turn, after a write tool and whenever the session's directory changes; the end of a turn
//! and a write are skipped while the last probe of the same directory is younger than
//! `GAMEBAR_GIT_TTL` (4 s). The render thread never waits: a probe's result reaches it as the
//! `git` journal line 3.x's hook writes. A probe in which a command ran out of time gives no line,
//! so the branch drawn last stays instead of turning blank, and the next probe tries again. A
//! command still running when the process stops is killed.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long one git command may run.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(1);

/// 3.x's default for `GAMEBAR_GIT_TTL`.
pub const GIT_TTL: Duration = Duration::from_secs(4);

/// How git is started: the program, the arguments that go before each command's own, and
/// variables set for it.
#[derive(Clone, Debug)]
pub struct GitCommand {
    pub program: PathBuf,
    pub prefix: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl Default for GitCommand {
    fn default() -> GitCommand {
        GitCommand {
            program: PathBuf::from("git"),
            prefix: Vec::new(),
            env: Vec::new(),
        }
    }
}

/// How one command ended.
enum Ran {
    /// Its trimmed output, or null when it failed.
    Done(Value),
    TimedOut,
    Stopped,
}

/// The probe thread and what the render thread knows of it.
pub struct GitProbe {
    requests: Option<Sender<String>>,
    results: Receiver<Value>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    ttl: Duration,
    /// The directory of the last probe asked for, and when.
    last: Option<(String, Instant)>,
}

impl GitProbe {
    pub fn start(command: GitCommand, ttl: Duration) -> GitProbe {
        let (requests, inbox) = mpsc::channel::<String>();
        let (done, results) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("gamebar-git".into())
                .spawn(move || serve(&command, &inbox, &done, &stop))
                .ok()
        };
        GitProbe {
            requests: Some(requests),
            results,
            stop,
            thread,
            ttl,
            last: None,
        }
    }

    /// Asks for a probe of `cwd`. Unless `force`d, one asked for the same directory within the
    /// time to live is skipped; another directory is always probed.
    pub fn ask(&mut self, cwd: &str, force: bool, now: Instant) {
        let fresh = self
            .last
            .as_ref()
            .is_some_and(|(dir, at)| dir == cwd && now.saturating_duration_since(*at) < self.ttl);
        let moved = self.last.as_ref().is_none_or(|(dir, _)| dir != cwd);
        if fresh && !force && !moved {
            return;
        }
        if let Some(requests) = &self.requests
            && requests.send(cwd.to_owned()).is_ok()
        {
            self.last = Some((cwd.to_owned(), now));
        }
    }

    /// The directory of the last probe asked for.
    pub fn last_dir(&self) -> Option<&str> {
        self.last.as_ref().map(|(dir, _)| dir.as_str())
    }

    /// The probes finished since the last call: each `{cwd, br, lr, st}`.
    pub fn take(&self) -> Vec<Value> {
        self.results.try_iter().collect()
    }
}

impl Drop for GitProbe {
    /// Stops the thread and kills a command still running, then waits for the thread.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.requests = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Probes each directory asked for, the newest when several wait, until stopped.
fn serve(command: &GitCommand, inbox: &Receiver<String>, done: &Sender<Value>, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        let mut cwd = match inbox.recv_timeout(Duration::from_millis(100)) {
            Ok(cwd) => cwd,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Ok(newer) = inbox.try_recv() {
            cwd = newer;
        }
        match snapshot(command, &cwd, stop) {
            Ran::Done(snap) => {
                if done.send(snap).is_err() {
                    return;
                }
            }
            Ran::TimedOut => {}
            Ran::Stopped => return,
        }
    }
}

/// `{cwd, br, lr, st}` as 3.x's `gitSnapshot` takes it; the first command that did not finish
/// ends the probe.
fn snapshot(command: &GitCommand, cwd: &str, stop: &AtomicBool) -> Ran {
    let mut parts = Vec::with_capacity(3);
    for args in [
        &["branch", "--show-current"][..],
        &["rev-list", "--count", "--left-right", "@{u}...HEAD"][..],
        &["status", "--porcelain"][..],
    ] {
        match run(command, cwd, args, stop) {
            Ran::Done(v) => parts.push(v),
            other => return other,
        }
    }
    let [br, lr, st]: [Value; 3] = parts.try_into().unwrap_or_default();
    Ran::Done(json!({ "cwd": cwd, "br": br, "lr": lr, "st": st }))
}

/// One git command, killed when it runs out of time or the probe stops.
fn run(command: &GitCommand, cwd: &str, args: &[&str], stop: &AtomicBool) -> Ran {
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.prefix)
        .arg("-C")
        .arg(cwd)
        .args(args)
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up for the command.
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = cmd.spawn() else {
        return Ran::Done(Value::Null);
    };
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = out.read_to_string(&mut text);
            text
        })
    });
    let end = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        if stop.load(Ordering::SeqCst) {
            end_child(&mut child);
            return Ran::Stopped;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                end_child(&mut child);
                return Ran::TimedOut;
            }
            Err(_) => {
                end_child(&mut child);
                break None;
            }
        }
    };
    let text = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    Ran::Done(match status {
        Some(s) if s.success() => Value::String(text.trim().to_owned()),
        _ => Value::Null,
    })
}

fn end_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_of_the_same_directory_waits_out_its_time_to_live() {
        let mut p = GitProbe::start(GitCommand::default(), GIT_TTL);
        let t0 = Instant::now();
        p.ask("/a", false, t0);
        assert_eq!(p.last_dir(), Some("/a"));
        let asked = p.last.clone();
        p.ask("/a", false, t0 + GIT_TTL / 2);
        assert_eq!(p.last, asked, "too soon");
        p.ask("/a", true, t0 + GIT_TTL / 2);
        assert_ne!(p.last, asked, "forced");
        let asked = p.last.clone();
        p.ask("/b", false, t0 + GIT_TTL / 2);
        assert_ne!(p.last, asked, "another directory");
        assert_eq!(p.last_dir(), Some("/b"));
    }
}
