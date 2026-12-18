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
//! command still running when the process stops is killed, with every process it started. Unlike
//! 3.x, the probe sets `GIT_OPTIONAL_LOCKS=0`, so its status never takes the index lock.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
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
        if fresh && !force {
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

/// Probes each directory asked for, the newest when several wait, until stopped. It sleeps until a
/// request comes: dropping the probe closes the requests, which wakes it to end.
fn serve(command: &GitCommand, inbox: &Receiver<String>, done: &Sender<Value>, stop: &AtomicBool) {
    while let Ok(mut cwd) = inbox.recv() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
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

/// One git command, killed with every process it started when it runs out of time or the probe
/// stops. Its output counts against the same time: a process it started that keeps the output
/// open does not hold the probe.
fn run(command: &GitCommand, cwd: &str, args: &[&str], stop: &AtomicBool) -> Ran {
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.prefix)
        .arg("-C")
        .arg(cwd)
        .args(args)
        // A background status must not take the index lock the user's own git needs.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    tree::prepare(&mut cmd);
    let Ok(mut child) = cmd.spawn() else {
        return Ran::Done(Value::Null);
    };
    let tree = tree::contain(&child);
    let (sent, text) = mpsc::channel();
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = out.read_to_string(&mut text);
            let _ = sent.send(text);
        });
    }
    let end = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        if stop.load(Ordering::SeqCst) {
            end_child(&mut child, &tree);
            return Ran::Stopped;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                end_child(&mut child, &tree);
                return Ran::TimedOut;
            }
            Err(_) => {
                end_child(&mut child, &tree);
                break None;
            }
        }
    };
    let Ok(text) = text.recv_timeout(end.saturating_duration_since(Instant::now())) else {
        tree::end(&tree);
        return Ran::TimedOut;
    };
    Ran::Done(match status {
        Some(s) if s.success() => Value::String(text.trim().to_owned()),
        _ => Value::Null,
    })
}

fn end_child(child: &mut Child, tree: &Option<tree::Tree>) {
    tree::end(tree);
    let _ = child.kill();
    let _ = child.wait();
}

/// A git command and the processes it starts, ended together: the `git` on a Windows PATH is often
/// a launcher that runs the real git as its child, which killing the launcher leaves running.
#[cfg(unix)]
mod tree {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    /// The command's process group.
    pub struct Tree(libc::pid_t);

    /// Starts the command in a process group of its own.
    pub fn prepare(cmd: &mut Command) {
        cmd.process_group(0);
    }

    pub fn contain(child: &Child) -> Option<Tree> {
        libc::pid_t::try_from(child.id()).ok().map(Tree)
    }

    /// Kills the group. Called only while its leader is not yet reaped, so the group id is still
    /// the command's own.
    pub fn end(tree: &Option<Tree>) {
        if let Some(Tree(pgid)) = tree {
            // SAFETY: kill takes no pointers; a negative pid names the process group.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
    }
}

#[cfg(windows)]
mod tree {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };

    /// A job holding the command; closing it ends whatever of the command still runs.
    pub struct Tree(OwnedHandle);

    pub fn prepare(cmd: &mut Command) {
        // CREATE_NO_WINDOW: no console window flashes up for the command.
        cmd.creation_flags(0x0800_0000);
    }

    /// Puts the command in a job that ends with it. A process the command starts before this
    /// returns is not in the job; a launcher starts its git after it has loaded, well after.
    pub fn contain(child: &Child) -> Option<Tree> {
        // SAFETY: plain Win32 calls; the job handle is owned at once, and the limit structure
        // lives on this stack for the call that reads it.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let tree = Tree(OwnedHandle::from_raw_handle(job));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
                return None;
            }
            Some(tree)
        }
    }

    pub fn end(tree: &Option<Tree>) {
        if let Some(Tree(job)) = tree {
            // SAFETY: the handle is a job this module made and still owns.
            unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
        }
    }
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
