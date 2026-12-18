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

/// The most output one command may give, as 3.x's `spawnSync` buffer; more fails the command.
const MAX_OUTPUT: u64 = 1024 * 1024;

/// One git command, killed with every process it started when it runs out of time or the probe
/// stops. Its output counts against the same time: a process it started that keeps the output
/// open does not hold the probe. Output over [`MAX_OUTPUT`] is not kept: the command fails.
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
    let tree = tree::start(&child);
    let (sent, output) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let read = out.take(MAX_OUTPUT + 1).read_to_end(&mut bytes);
            // Past the limit the reader stops and closes the pipe: the command's next write fails
            // and it ends, or the timeout ends it.
            let text = (read.is_ok() && bytes.len() as u64 <= MAX_OUTPUT)
                .then(|| String::from_utf8_lossy(&bytes).into_owned());
            let _ = sent.send(text);
        });
    }
    let end = Instant::now() + GIT_TIMEOUT;
    // The command's leader is not reaped before its tree is done with, so the tree's id is still
    // its own whenever it is ended.
    let exited = loop {
        if stop.load(Ordering::SeqCst) {
            end_child(&mut child, &tree);
            return Ran::Stopped;
        }
        match tree::has_exited(&mut child) {
            Ok(true) => break true,
            Ok(false) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Ok(false) => {
                end_child(&mut child, &tree);
                return Ran::TimedOut;
            }
            Err(_) => break false,
        }
    };
    let text = output.recv_timeout(end.saturating_duration_since(Instant::now()));
    if !exited || text.is_err() {
        end_child(&mut child, &tree);
        return if exited {
            Ran::TimedOut
        } else {
            Ran::Done(Value::Null)
        };
    }
    let status = child.wait();
    Ran::Done(match (status, text) {
        (Ok(s), Ok(Some(text))) if s.success() => Value::String(text.trim().to_owned()),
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

    pub fn start(child: &Child) -> Option<Tree> {
        libc::pid_t::try_from(child.id()).ok().map(Tree)
    }

    /// Whether the command has exited, leaving it unreaped: while it is, no other process or
    /// group can take its id, so [`end`] can only reach the command's own group.
    #[cfg(target_os = "linux")]
    pub fn has_exited(child: &mut Child) -> std::io::Result<bool> {
        let pid: libc::id_t = child.id();
        // SAFETY: zeroed is a valid siginfo_t, which waitid fills.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` lives on this stack for the call; WNOWAIT leaves the child waitable for
        // the `wait` that reaps it.
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &raw mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if r != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: waitid filled `info`; with WNOHANG and no exit it leaves si_pid zero.
        Ok(unsafe { info.si_pid() } != 0)
    }

    /// Whether the command has exited. Off Linux it is reaped here; its group id can then be
    /// taken again only once no process of the group is left, as for a group that has ended.
    #[cfg(not(target_os = "linux"))]
    pub fn has_exited(child: &mut Child) -> std::io::Result<bool> {
        Ok(child.try_wait()?.is_some())
    }

    /// Kills the group.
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
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    /// A job holding the command; closing it ends whatever of the command still runs.
    pub struct Tree(OwnedHandle);

    /// No console window flashes up for the command.
    pub fn prepare(cmd: &mut Command) {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    /// Puts the running command in a job that ends with it. A process it starts before this
    /// returns stays out of the job; a launcher starts its git only once it has loaded, after.
    /// The command is not started suspended to close that gap: a bar killed between the start and
    /// the resume would leave a suspended git for good, holding the bar's pipes, where a git left
    /// out of the job at worst finishes its command by itself. A job that cannot be made leaves
    /// the command to its own kill.
    pub fn start(child: &Child) -> Option<Tree> {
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

    /// Whether the command has exited.
    pub fn has_exited(child: &mut Child) -> std::io::Result<bool> {
        Ok(child.try_wait()?.is_some())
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
