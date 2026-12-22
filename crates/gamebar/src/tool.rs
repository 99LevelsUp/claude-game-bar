//! The command-line tools the bar asks: started directly, never through a shell, with no input,
//! bounded in time and output, and ended with every process they started.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long one command may run.
pub const TIMEOUT: Duration = Duration::from_secs(1);

/// The most output one command may give (1 MiB); more fails the command.
const MAX_OUTPUT: u64 = 1024 * 1024;

/// How a tool is started: the program, the arguments that go before each command's own, and
/// variables set for it.
#[derive(Clone, Debug)]
pub struct ToolCommand {
    pub program: PathBuf,
    pub prefix: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// How one command ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ran {
    /// Its trimmed output, None when it failed.
    Done(Option<String>),
    TimedOut,
    Stopped,
}

impl ToolCommand {
    /// `git`, whose background commands must not take the index lock the user's own git needs.
    pub fn git() -> ToolCommand {
        ToolCommand::new("git", &[("GIT_OPTIONAL_LOCKS", "0")])
    }

    /// `gh`, which must ask nothing and print plain text.
    pub fn gh() -> ToolCommand {
        ToolCommand::new(
            "gh",
            &[
                ("GIT_OPTIONAL_LOCKS", "0"),
                ("GH_PROMPT_DISABLED", "1"),
                ("GH_NO_UPDATE_NOTIFIER", "1"),
                ("GH_FORCE_TTY", ""),
                ("CLICOLOR_FORCE", "0"),
                ("NO_COLOR", "1"),
            ],
        )
    }

    fn new(program: &str, env: &[(&str, &str)]) -> ToolCommand {
        ToolCommand {
            program: PathBuf::from(program),
            prefix: Vec::new(),
            env: env
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    /// Runs one command in `dir`, or in the process's own directory. It is killed with every
    /// process it started when it runs out of time or `stop` is set. Its output counts against the
    /// same time: a process it started that keeps the output open does not hold the caller. Output
    /// over [`MAX_OUTPUT`] is not kept: the command fails.
    pub fn run(&self, args: &[&str], dir: Option<&Path>, stop: &AtomicBool) -> Ran {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix)
            .args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        tree::prepare(&mut cmd);
        let Ok(mut child) = cmd.spawn() else {
            return Ran::Done(None);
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
        let end = Instant::now() + TIMEOUT;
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
                Ran::Done(None)
            };
        }
        let status = child.wait();
        Ran::Done(match (status, text) {
            (Ok(s), Ok(Some(text))) if s.success() => Some(text.trim().to_owned()),
            _ => None,
        })
    }
}

fn end_child(child: &mut Child, tree: &Option<tree::Tree>) {
    tree::end(tree);
    let _ = child.kill();
    let _ = child.wait();
}

/// A command and the processes it starts, ended together: the `git` on a Windows PATH is often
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
