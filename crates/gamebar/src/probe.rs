//! The probe tick and the probe daemon: a fixed frame over the real IPC, for measuring what a
//! native tick against a resident daemon costs before the real tick is built.
//!
//! `claude-game-bar probe-tick` reads the session payload from stdin, hands it to the daemon and
//! prints the daemon's frame. With no daemon it prints its own frame and starts one detached
//! (throttled by a claim file); with a daemon that does not answer by the deadline it prints its
//! own frame and starts nothing. Either way it exits before its deadline.
//!
//! `claude-game-bar probe-daemon` holds the endpoint, answers every tick with the fixed frame and
//! runs the reaper. It has no idle exit; it runs at below-normal priority.
//!
//! Settings from the environment: `GAMEBAR_RUNTIME_DIR` (the runtime directory),
//! `GAMEBAR_INSTALL_ID` (the install id; by default derived from the binary's folder),
//! `GAMEBAR_INERT=1` (no reaping, no detached starts), `GAMEBAR_MSYS_REAP=0` (no reaping),
//! `GAMEBAR_MSYS_REAP_AGE` (the reaper's stale age in ms), `GAMEBAR_REAP_TICK` (ms between
//! reaper runs).

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::{ipc, reap, spawn};

/// How long the tick gives the daemon, from the tick's own start.
pub const DEADLINE: Duration = Duration::from_millis(300);

/// One detached start per this window, for all ticks together.
pub const START_THROTTLE: Duration = Duration::from_secs(15);

/// How often the daemon runs the reaper by default.
pub const REAP_EVERY: Duration = Duration::from_secs(15);

/// How long the daemon gives one client to send its payload and take the frame.
const CLIENT_DEADLINE: Duration = Duration::from_secs(2);

/// The most payload the tick reads from stdin.
const MAX_PAYLOAD: u64 = ipc::MAX_MESSAGE as u64;

/// The first line of a frame the daemon answered.
pub const LIVE_HEADER: &str = "gamebar-probe live";

/// The first line of a frame the tick drew on its own.
pub const LOCAL_HEADER: &str = "gamebar-probe local";

/// The fixed frame: a header line, then four rows of coloured cells about the size of a real
/// HUD frame (a few kilobytes).
pub fn frame(live: bool) -> String {
    let mut s = String::with_capacity(5000);
    s.push_str(if live { LIVE_HEADER } else { LOCAL_HEADER });
    s.push('\n');
    for row in 0..4u32 {
        for col in 0..60u32 {
            let c = 16 + (row * 60 + col) % 216;
            s.push_str(&format!("\x1b[38;5;{c}m\u{2588}"));
        }
        s.push_str("\x1b[0m\n");
    }
    s
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// `GAMEBAR_INERT=1`: no reaping and no detached starts.
pub fn inert() -> bool {
    std::env::var("GAMEBAR_INERT").as_deref() == Ok("1")
}

/// The runtime directory: `GAMEBAR_RUNTIME_DIR` when set; on Windows the temp directory; else
/// `$XDG_RUNTIME_DIR/gamebar` when that is an absolute path that is missing or owned by this
/// user, else `/tmp/gamebar-<euid>` (the rule 3.x uses).
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env_nonempty("GAMEBAR_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        std::env::temp_dir()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid cannot fail.
        let euid = unsafe { libc::geteuid() };
        if let Some(xdg) = env_nonempty("XDG_RUNTIME_DIR") {
            let xdg = PathBuf::from(xdg);
            if xdg.is_absolute() {
                match std::fs::metadata(&xdg) {
                    Ok(m) if m.uid() == euid => return xdg.join("gamebar"),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return xdg.join("gamebar"),
                    _ => {}
                }
            }
        }
        PathBuf::from(format!("/tmp/gamebar-{euid}"))
    }
}

/// The install id: `GAMEBAR_INSTALL_ID` when set, else the first 10 hex digits of SHA-256 over
/// the binary's folder.
pub fn install_id() -> String {
    if let Some(id) = env_nonempty("GAMEBAR_INSTALL_ID") {
        return id;
    }
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let digest = Sha256::digest(dir.to_string_lossy().as_bytes());
    digest[..5].iter().map(|b| format!("{b:02x}")).collect()
}

/// The file the daemon writes its pid into, next to its endpoint.
pub fn pid_file(runtime_dir: &Path, install_id: &str) -> PathBuf {
    runtime_dir.join(format!(
        "{}.pid",
        ipc::endpoint_name(install_id, runtime_dir)
    ))
}

/// The start claim file.
pub fn claim_file(runtime_dir: &Path, install_id: &str) -> PathBuf {
    runtime_dir.join(format!(
        "{}.claim",
        ipc::endpoint_name(install_id, runtime_dir)
    ))
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        crate::ipc::ensure_private_dir(dir)
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)
    }
}

/// What the tick did: the daemon's frame, or its own and why.
#[derive(Debug, PartialEq, Eq)]
pub enum TickOutcome {
    Live,
    /// No daemon listened; one was started when the claim allowed it.
    NoDaemon {
        started: bool,
    },
    /// A daemon was reached but did not answer in time, or refused or was refused.
    Unanswered,
}

/// The tick, minus the process around it: hands `payload` to the daemon and writes a frame to
/// `out` before `deadline`.
pub fn tick(
    payload: &[u8],
    dir: &Path,
    id: &str,
    deadline: Instant,
    out: &mut impl Write,
) -> io::Result<TickOutcome> {
    let answer = ipc::connect(id, dir, deadline).and_then(|mut conn| {
        conn.send(payload, deadline)?;
        conn.recv(deadline)
    });
    match answer {
        Ok(frame) => {
            out.write_all(&frame)?;
            out.flush()?;
            Ok(TickOutcome::Live)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            out.write_all(frame(false).as_bytes())?;
            out.flush()?;
            let started = !inert() && start_daemon(dir, id).unwrap_or(false);
            Ok(TickOutcome::NoDaemon { started })
        }
        Err(_) => {
            out.write_all(frame(false).as_bytes())?;
            out.flush()?;
            Ok(TickOutcome::Unanswered)
        }
    }
}

/// Starts the probe daemon detached when the start claim allows it.
fn start_daemon(dir: &Path, id: &str) -> io::Result<bool> {
    ensure_dir(dir)?;
    if !spawn::claim_start(&claim_file(dir, id), spawn::now_ms(), START_THROTTLE)? {
        return Ok(false);
    }
    let exe = std::env::current_exe()?;
    spawn::spawn_detached(&exe, &["probe-daemon"], dir)?;
    Ok(true)
}

/// `claude-game-bar probe-tick`.
pub fn run_tick() -> ExitCode {
    let deadline = Instant::now() + DEADLINE;
    let mut payload = Vec::new();
    let _ = io::stdin().take(MAX_PAYLOAD).read_to_end(&mut payload);
    let stdout = io::stdout();
    let mut out = stdout.lock();
    match tick(&payload, &runtime_dir(), &install_id(), deadline, &mut out) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// `claude-game-bar probe-daemon`.
pub fn run_daemon() -> ExitCode {
    let dir = runtime_dir();
    let id = install_id();
    if ensure_dir(&dir).is_err() {
        return ExitCode::FAILURE;
    }
    let mut server = match ipc::Server::bind(&id, &dir) {
        Ok(s) => s,
        // Another daemon serves this install already.
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => return ExitCode::SUCCESS,
        Err(_) => return ExitCode::FAILURE,
    };
    let _ = write_pid(&pid_file(&dir, &id));
    // Start-up at normal priority: on a busy machine a below-normal process can wait seconds for
    // its first time slice, and the endpoint and pid file should exist by then.
    let _ = spawn::lower_priority();
    let reaper = reap::Settings::from_env();
    let reap_every = std::env::var("GAMEBAR_REAP_TICK")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(REAP_EVERY, Duration::from_millis);
    let reply = frame(true).into_bytes();
    let mut last_reap: Option<Instant> = None;
    loop {
        if reaper.enabled && last_reap.is_none_or(|t| t.elapsed() >= reap_every) {
            reap::reap_stale(reaper);
            last_reap = Some(Instant::now());
        }
        match server.accept(Some(Duration::from_secs(1))) {
            Ok(Some(mut conn)) => {
                let reply = reply.clone();
                std::thread::spawn(move || {
                    let deadline = Instant::now() + CLIENT_DEADLINE;
                    if conn.recv(deadline).is_ok() {
                        let _ = conn.send(&reply, deadline);
                    }
                });
            }
            Ok(None) => {}
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn write_pid(file: &Path) -> io::Result<()> {
    let tmp = file.with_extension(format!("pid.{}.tmp", std::process::id()));
    std::fs::write(&tmp, std::process::id().to_string())?;
    std::fs::rename(&tmp, file)
}
