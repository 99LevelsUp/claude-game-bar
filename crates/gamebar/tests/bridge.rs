//! `claude-game-bar mod-bridge`, driven as the mod's shim drives it: lines on its stdin, lines on
//! its stdout.
//!
//! Every bridge here runs in a temporary root with its own runtime, user and home directories and
//! an install id of its own, inert and with the reaper off, and allowed to start its daemon even
//! so; every daemon it starts inherits those settings. The bar's own settings of the environment
//! the tests run in are dropped, so no bridge reaches the live daemon. A sandbox stops the daemon
//! that answers on its endpoint when it drops, waiting for one whose start was claimed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use gamebar::bridge::lines::{PROTOCOL, ShimLine};
use gamebar::bridge::marker_file;
use gamebar::bridge::payload::{ModSession, compose};
use gamebar::bridge::start::START_WHEN_INERT;
use gamebar::daemon::{self, Answer, Request};
use gamebar::identity::{self, BIN_DIR};
use gamebar::install::{self, Record};
use gamebar::reap;

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A temporary root with a runtime, a user and a home directory, and an install id of its own.
struct Sandbox {
    root: tempfile::TempDir,
    id: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = tempfile::Builder::new()
            .prefix("gamebar-bridge-test-")
            .tempdir()
            .unwrap();
        let id = identity::install_id(Path::new(&format!(
            "bridge-test-{tag}-{}-{n}",
            std::process::id()
        )));
        let sb = Sandbox { root, id };
        for d in [sb.rt(), sb.user(), sb.home()] {
            std::fs::create_dir_all(&d).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(sb.rt(), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        sb
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn rt(&self) -> PathBuf {
        self.path().join("rt")
    }

    fn user(&self) -> PathBuf {
        self.path().join("user")
    }

    fn home(&self) -> PathBuf {
        self.path().join("home")
    }

    /// `exe` in `mode` with this sandbox's settings: its directories and install id, inert, the
    /// reaper off. The bar's own settings of the test's environment are dropped.
    fn command(&self, exe: &Path, mode: &str) -> Command {
        let mut cmd = Command::new(exe);
        cmd.arg(mode).current_dir(self.path());
        for (k, _) in std::env::vars_os() {
            let k = k.to_string_lossy();
            if ["GAMEBAR_", "DOOMBAR_", "CLAUDE_"]
                .iter()
                .any(|p| k.starts_with(p))
            {
                cmd.env_remove(k.as_ref());
            }
        }
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        cmd.envs([
            ("GAMEBAR_RUNTIME_DIR", s(self.rt())),
            ("GAMEBAR_USER_DIR", s(self.user())),
            ("HOME", s(self.home())),
            ("USERPROFILE", s(self.home())),
            ("GAMEBAR_INSTALL_ID", self.id.clone()),
            ("GAMEBAR_INERT", "1".into()),
            // Inert, yet its bridges start their daemon: this sandbox's endpoint is its own.
            (START_WHEN_INERT, "1".into()),
            ("GAMEBAR_MSYS_REAP", "0".into()),
            ("GAMEBAR_MSYS_REAP_AGE", "86400000".into()),
        ]);
        cmd
    }

    fn bridge(&self) -> Bridge {
        self.bridge_at(Path::new(BIN), |_| {})
    }

    fn bridge_at(&self, exe: &Path, adjust: impl FnOnce(&mut Command)) -> Bridge {
        let mut cmd = self.command(exe, "mod-bridge");
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        adjust(&mut cmd);
        Bridge::start(cmd)
    }

    /// The pid of the daemon answering on this sandbox's endpoint, if one answers.
    fn daemon_pid(&self) -> Option<u32> {
        match daemon::request(
            &self.id,
            &self.rt(),
            &Request::Status,
            Instant::now() + Duration::from_secs(2),
        ) {
            Ok(Answer::Status(s)) => Some(s.pid),
            _ => None,
        }
    }

    /// The marker of session `sid` as this sandbox's bridge writes it.
    fn marker(&self, sid: &str) -> PathBuf {
        marker_file(&self.rt(), &self.id, sid)
    }
}

impl Drop for Sandbox {
    /// Stops the daemon that answers on this sandbox's endpoint: one a bridge of this sandbox
    /// started, so no other process is ever stopped. A start that was claimed may still be on its
    /// way when a test ends early, so its daemon is waited for before the sandbox is removed.
    fn drop(&mut self) {
        if probe_claimed(self) {
            eventually(Duration::from_secs(10), || self.daemon_pid().is_some());
        }
        for _ in 0..3 {
            match self.daemon_pid() {
                Some(pid) => {
                    let _ = reap::terminate(pid);
                    eventually(Duration::from_secs(5), || !reap::is_alive(pid));
                }
                None => break,
            }
        }
    }
}

/// A line the bridge wrote, and when it arrived.
type Line = (Instant, Value);

/// A bridge process, with its stdin held and its stdout read line by line on a thread.
struct Bridge {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Line>,
}

impl Bridge {
    fn start(mut cmd: Command) -> Bridge {
        let mut child = spawn(&mut cmd);
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                let v: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("not a JSON line: {e}: {line}"));
                if tx.send((Instant::now(), v)).is_err() {
                    return;
                }
            }
        });
        Bridge {
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, v: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    /// Says hello, then the site, the session and its usage.
    fn greet(&mut self, sid: &str, columns: u32, rows: u32) {
        self.send(&json!({ "type": "hello", "protocol": PROTOCOL, "version": "test" }));
        self.send(&json!({ "type": "site", "columns": columns, "maxRows": rows }));
        self.send(&json!({
            "type": "session", "id": sid, "cwd": "/work/project", "model": "Opus 5.5",
        }));
        self.send(&json!({
            "type": "usage",
            "usage": {
                "startedAt": 0,
                "context": { "window": 1000000, "percent": 40 },
                "rateLimits": [{ "kind": "five_hour", "percentUsed": 30 }],
            },
        }));
    }

    /// The next line for which `pred` holds within `within`, the others dropped.
    fn line_where(&self, within: Duration, pred: impl Fn(&Value) -> bool) -> Option<Line> {
        let end = Instant::now() + within;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) if pred(&line.1) => return Some(line),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }

    /// The next frame drawn by the daemon, within `within`.
    fn daemon_frame(&self, within: Duration) -> Value {
        self.line_where(within, |v| v["type"] == "frame" && v["source"] == "daemon")
            .expect("no frame from the daemon")
            .1
    }

    /// Waits up to `within` for the process to exit.
    fn exits_within(&mut self, within: Duration) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            if self.child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts `cmd`. A binary another test thread has just copied may still be open for writing in a
/// child that thread is starting (Linux reports it as busy); it frees up at once.
fn spawn(cmd: &mut Command) -> Child {
    for _ in 0..50 {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(20));
            }
            started => return started.unwrap(),
        }
    }
    cmd.spawn().unwrap()
}

fn eventually(within: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    cond()
}

/// A frame line's text has at least one visible character.
fn drawn(frame: &Value) -> bool {
    frame["text"].as_str().is_some_and(|t| {
        t.lines()
            .any(|l| l.chars().any(|c| c.is_alphanumeric() || c as u32 > 0x2500))
    })
}

#[test]
fn with_no_daemon_a_full_frame_comes_at_once_and_a_daemon_then_serves() {
    let sb = Sandbox::new("first");
    assert_eq!(sb.daemon_pid(), None);
    let mut b = sb.bridge();
    let sent = Instant::now();
    b.greet("s", 100, 5);
    let (at, first) = b
        .line_where(Duration::from_secs(10), |v| v["type"] == "frame")
        .expect("no frame");
    assert!(drawn(&first), "{first}");
    assert_eq!(
        (first["columns"].as_u64(), first["rows"].as_u64()),
        (Some(100), Some(5))
    );
    let took = at - sent;
    assert!(
        took < Duration::from_millis(1500),
        "the first frame took {took:?}"
    );
    b.daemon_frame(Duration::from_secs(15));
    let pid = sb.daemon_pid().expect("no daemon answers");
    assert!(reap::is_alive(pid));
}

/// Copies `from` into `to`, folders and files.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Places a copy of the binary, with the games next to it, as version `folder` of the sandbox's
/// install; returns the install directory and the copy.
fn place(sb: &Sandbox, folder: &str) -> (PathBuf, PathBuf) {
    let dir = identity::install_dir(&sb.user(), &sb.id);
    let bin = dir.join(BIN_DIR).join(folder);
    for d in [
        sb.user().join(identity::INSTALLS_DIR),
        dir.clone(),
        dir.join(BIN_DIR),
        bin.clone(),
    ] {
        install::ensure_owner_only(&d).unwrap();
    }
    let exe = bin.join(Path::new(BIN).file_name().unwrap());
    std::fs::copy(BIN, &exe).unwrap();
    let games = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/games");
    copy_tree(&games, &bin.join("src").join("games"));
    (dir, exe)
}

fn set_current(dir: &Path, folder: &str) {
    Record {
        current: Some(folder.into()),
        ..Record::default()
    }
    .write(dir)
    .unwrap();
}

/// A daemon process the test started itself, stopped when dropped.
struct DaemonGuard(Child);

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_daemon_of_the_previous_version_retiring_hands_the_bridge_to_the_current_one() {
    let sb = Sandbox::new("retire");
    let (dir, old) = place(&sb, "v1");
    let (_, new) = place(&sb, "v2");
    set_current(&dir, "v1");
    let mut cmd = sb.command(&old, "daemon");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut old_daemon = DaemonGuard(spawn(&mut cmd));
    assert!(eventually(Duration::from_secs(15), || sb
        .daemon_pid()
        .is_some()));
    let old_pid = old_daemon.0.id();

    let mut b = sb.bridge_at(&new, |_| {});
    b.greet("s", 100, 5);
    b.daemon_frame(Duration::from_secs(15));
    assert_eq!(sb.daemon_pid(), Some(old_pid));

    // The install moves on: the old daemon retires after its next frame.
    set_current(&dir, "v2");
    b.send(&json!({ "type": "site", "columns": 90, "maxRows": 5 }));
    let end = Instant::now() + Duration::from_secs(15);
    while old_daemon.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the old daemon did not retire");
        std::thread::sleep(Duration::from_millis(50));
    }

    // The bridge reconnects to a daemon it started, and that daemon stays.
    b.send(&json!({ "type": "site", "columns": 80, "maxRows": 5 }));
    let (_, f) = b
        .line_where(Duration::from_secs(20), |v| {
            v["type"] == "frame" && v["source"] == "daemon" && v["columns"] == 80
        })
        .expect("no frame from a daemon after the retirement");
    assert!(drawn(&f), "{f}");
    let pid = sb.daemon_pid().expect("no daemon after the retirement");
    assert_ne!(pid, old_pid);
    std::thread::sleep(Duration::from_millis(2500));
    assert!(reap::is_alive(pid), "the new daemon retired too");
    assert_eq!(sb.daemon_pid(), Some(pid));
}

/// Ends `child` and every process under it by parent id, as Claude Code ends a mod's child.
fn kill_tree(child: &Child) {
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    {
        // The bridge leads a process group of its own (see `own_group`).
        let pgid = -(child.id() as libc::pid_t);
        // SAFETY: plain call on a process group this test made.
        assert_eq!(unsafe { libc::kill(pgid, libc::SIGKILL) }, 0);
    }
}

/// On Unix, starts the bridge in a process group of its own, so the group can be killed whole.
fn own_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    let _ = cmd;
}

/// The parent pid of process `pid`, from a process snapshot.
#[cfg(windows)]
fn parent_of(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: plain calls; the snapshot handle is closed below; `entry` is sized as required.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        assert_ne!(snap, INVALID_HANDLE_VALUE);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == pid {
                found = Some(entry.th32ParentProcessID);
                break;
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        found
    }
}

/// Whether `pid` names a process that has exited but whose process object something still
/// holds open, so the id cannot be given to another process.
#[cfg(windows)]
fn held_after_exit(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: plain calls; the handle is closed below.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code != STILL_ACTIVE as u32
    }
}

#[test]
fn ending_the_bridge_and_its_tree_leaves_the_daemon_and_the_next_bridge_reattaches() {
    let sb = Sandbox::new("tree");
    let mut b = sb.bridge_at(Path::new(BIN), own_group);
    b.greet("s", 100, 5);
    b.daemon_frame(Duration::from_secs(15));
    let pid = sb.daemon_pid().expect("no daemon answers");

    #[cfg(windows)]
    {
        // The daemon's parent is the intermediate: gone, and its id held for the daemon's life.
        let parent = parent_of(pid).expect("the daemon is not listed");
        assert_ne!(parent, b.child.id(), "the bridge started the daemon itself");
        assert!(
            held_after_exit(parent),
            "the daemon's parent id {parent} is free to be reused"
        );
    }
    #[cfg(target_os = "linux")]
    {
        // The daemon was reparented when the intermediate exited: its parent is not the bridge.
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let parent: u32 = status
            .lines()
            .find_map(|l| l.strip_prefix("PPid:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_ne!(parent, b.child.id(), "the bridge started the daemon itself");
    }

    kill_tree(&b.child);
    assert!(b.exits_within(Duration::from_secs(5)));
    drop(b);
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        reap::is_alive(pid),
        "the daemon died with the bridge's tree"
    );
    assert_eq!(sb.daemon_pid(), Some(pid));

    let mut next = sb.bridge();
    next.greet("s", 100, 5);
    next.daemon_frame(Duration::from_secs(15));
    assert_eq!(
        sb.daemon_pid(),
        Some(pid),
        "the next bridge started a new daemon"
    );
}

#[test]
fn a_bridge_whose_stdin_closes_exits_within_a_second() {
    let sb = Sandbox::new("stdin");
    let mut b = sb.bridge();
    b.greet("s", 100, 5);
    b.daemon_frame(Duration::from_secs(15));
    // The daemon is streaming; the shim goes away.
    drop(b.stdin.take());
    let closed = Instant::now();
    assert!(
        b.exits_within(Duration::from_secs(5)),
        "the bridge did not exit"
    );
    let took = closed.elapsed();
    assert!(
        took < Duration::from_secs(1),
        "the bridge took {took:?} to exit"
    );
}

#[test]
fn a_keepalive_comes_about_every_second() {
    let sb = Sandbox::new("keepalive");
    let mut b = sb.bridge();
    b.greet("s", 100, 5);
    let mut times = Vec::new();
    let end = Instant::now() + Duration::from_millis(4600);
    while let Some((at, _)) = b.line_where(end.saturating_duration_since(Instant::now()), |v| {
        v["type"] == "keepalive"
    }) {
        times.push(at);
        if Instant::now() >= end {
            break;
        }
    }
    assert!(times.len() >= 4, "{} keepalives", times.len());
    for pair in times.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            gap >= Duration::from_millis(700) && gap <= Duration::from_millis(1500),
            "a keepalive came {gap:?} after the one before"
        );
    }
}

#[test]
fn a_frames_size_tag_follows_a_size_update() {
    let sb = Sandbox::new("size");
    let mut b = sb.bridge();
    b.greet("s", 100, 5);
    let f = b.daemon_frame(Duration::from_secs(15));
    assert_eq!(
        (f["columns"].as_u64(), f["rows"].as_u64()),
        (Some(100), Some(5))
    );
    b.send(&json!({ "type": "site", "columns": 60, "maxRows": 2 }));
    let (_, f) = b
        .line_where(Duration::from_secs(10), |v| {
            v["type"] == "frame" && v["columns"] == 60 && v["rows"] == 2
        })
        .expect("no frame tagged for the new size");
    assert!(f["text"].as_str().unwrap().lines().count() <= 2, "{f}");
    b.send(&json!({ "type": "site", "columns": 60, "maxRows": 0 }));
    let (_, f) = b
        .line_where(Duration::from_secs(10), |v| {
            v["type"] == "frame" && v["rows"] == 0
        })
        .expect("no frame tagged for no rows");
    assert_eq!(f["text"], "");
}

/// The paths of every leaf of `v`, with their values.
fn leaves(v: &Value, at: &str, out: &mut HashMap<String, Value>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if at.is_empty() {
                    k.clone()
                } else {
                    format!("{at}.{k}")
                };
                leaves(v, &path, out);
            }
        }
        other => {
            out.insert(at.to_owned(), other.clone());
        }
    }
}

/// Every statusLine field the bridge maps from a mod source.
const MAPPED: &[&str] = &[
    "session_id",
    "cwd",
    "workspace.current_dir",
    "workspace.repo.host",
    "workspace.repo.owner",
    "workspace.repo.name",
    "transcript_path",
    "model.display_name",
    "context_window.used_percentage",
    "context_window.context_window_size",
    "context_window.total_input_tokens",
    "rate_limits.five_hour.used_percentage",
    "rate_limits.five_hour.resets_at",
    "rate_limits.seven_day.used_percentage",
    "rate_limits.seven_day.resets_at",
    "cost.total_cost_usd",
    "cost.total_duration_ms",
    "effort.level",
    "output_style.name",
];

fn fixture() -> Value {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mod-session.json"),
    )
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Checks a composed payload against the 3.x one: equal in every mapped field, with no other
/// field. `tolerance` lets the duration differ by that many milliseconds.
fn check_mapped(composed: &Value, statusline: &Value, tolerance: i64) {
    let (mut ours, mut theirs) = (HashMap::new(), HashMap::new());
    leaves(composed, "", &mut ours);
    leaves(statusline, "", &mut theirs);
    for path in MAPPED {
        let (a, b) = (&ours.get(*path), &theirs.get(*path));
        if *path == "cost.total_duration_ms" {
            let (a, b) = (a.unwrap().as_i64().unwrap(), b.unwrap().as_i64().unwrap());
            assert!((a - b).abs() <= tolerance, "{path}: {a} against {b}");
        } else {
            assert_eq!(a, b, "{path}");
        }
    }
    let extra: Vec<_> = ours
        .keys()
        .filter(|k| !MAPPED.contains(&k.as_str()))
        .collect();
    assert!(extra.is_empty(), "fields without a mod source: {extra:?}");
}

#[test]
fn the_composed_payload_matches_the_3x_payload_in_every_mapped_field() {
    let fx = fixture();
    let mut s = ModSession::default();
    for line in fx["shim"].as_array().unwrap() {
        s.apply(&ShimLine::decode(&line.to_string()).unwrap());
    }
    let composed = compose(&s, fx["now_ms"].as_i64().unwrap()).unwrap();
    check_mapped(&composed, &fx["statusline"], 0);
    // The fields with no mod source are left out, not set to null or zero.
    for absent in ["session_name", "pr", "thinking", "fast_mode", "version"] {
        assert!(composed.get(absent).is_none(), "{absent}");
    }
    assert!(composed["cost"].get("total_lines_added").is_none());
}

#[test]
fn the_bridge_marks_the_session_with_the_composed_payload() {
    let fx = fixture();
    let sb = Sandbox::new("marker");
    let mut b = sb.bridge();
    // The session started this long before now, as in the pair.
    let duration = fx["statusline"]["cost"]["total_duration_ms"]
        .as_i64()
        .unwrap();
    let started = gamebar::assets::now_ms() - duration;
    for line in fx["shim"].as_array().unwrap() {
        let mut line = line.clone();
        if line["type"] == "usage" {
            line["usage"]["startedAt"] = json!(started);
        }
        b.send(&line);
    }
    b.daemon_frame(Duration::from_secs(15));
    // The marker is written when the session is first drawn, and again once the rest of what the
    // shim sent has changed it.
    let marker = sb.marker("session-1");
    let read =
        || -> Option<Value> { serde_json::from_str(&std::fs::read_to_string(&marker).ok()?).ok() };
    assert!(eventually(Duration::from_secs(5), || read()
        .is_some_and(|m| m.get("output_style").is_some())));
    check_mapped(&read().unwrap(), &fx["statusline"], 5000);
    // Only the duration ticks from here on, and that alone writes no marker: the file, whose
    // duration would differ after a rewrite, stays as it is.
    let written = std::fs::read(&marker).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(
        std::fs::read(&marker).unwrap(),
        written,
        "the marker was written again"
    );
}

#[test]
fn an_unknown_shim_protocol_gets_a_notice_and_no_frame() {
    let sb = Sandbox::new("protocol");
    let mut b = sb.bridge();
    b.send(&json!({ "type": "hello", "protocol": 99, "version": "future" }));
    b.send(&json!({ "type": "site", "columns": 100, "maxRows": 5 }));
    b.send(&json!({ "type": "session", "id": "s" }));
    let (_, hello) = b
        .line_where(Duration::from_secs(5), |v| v["type"] == "hello")
        .expect("no hello");
    assert_eq!(hello["protocol"], PROTOCOL);
    let (_, notice) = b
        .line_where(Duration::from_secs(5), |v| v["type"] == "notice")
        .expect("no notice");
    assert!(notice["text"].as_str().unwrap().contains("99"), "{notice}");
    assert!(
        b.line_where(Duration::from_millis(2500), |v| v["type"] == "frame")
            .is_none(),
        "a frame came"
    );
    assert_eq!(sb.daemon_pid(), None, "a daemon was started");
}

#[test]
fn the_bridge_and_its_daemon_run_without_node_npm_bash_or_powershell() {
    let sb = Sandbox::new("path");
    // A PATH that holds none of them: an empty folder.
    let empty = sb.path().join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let mut b = sb.bridge_at(Path::new(BIN), |cmd| {
        cmd.env("PATH", &empty);
    });
    b.greet("s", 100, 5);
    let f = b.daemon_frame(Duration::from_secs(15));
    assert!(drawn(&f), "{f}");
    assert!(sb.daemon_pid().is_some());
}

#[test]
fn a_daemon_that_listens_but_never_answers_is_drawn_around_after_a_second() {
    let sb = Sandbox::new("mute");
    // An endpoint that takes every connection and answers none.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (bound, ready) = mpsc::channel();
    let (id, rt, flag) = (sb.id.clone(), sb.rt(), std::sync::Arc::clone(&stop));
    let mute = std::thread::spawn(move || {
        let mut server = gamebar::ipc::Server::bind(&id, &rt).unwrap();
        bound.send(()).unwrap();
        let mut held = Vec::new();
        while !flag.load(Ordering::SeqCst) {
            if let Ok(Some(conn)) = server.accept(Some(Duration::from_millis(100))) {
                held.push(conn);
            }
        }
    });
    ready.recv().unwrap();

    let mut b = sb.bridge();
    let sent = Instant::now();
    b.greet("s", 100, 5);
    let (at, f) = b
        .line_where(Duration::from_secs(10), |v| v["type"] == "frame")
        .expect("no frame");
    assert_eq!(f["source"], "local");
    assert!(drawn(&f), "{f}");
    let took = at - sent;
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_millis(2500),
        "the bridge drew on its own after {took:?}"
    );
    // A daemon listens, so none was started.
    assert!(!probe_claimed(&sb));
    stop.store(true, Ordering::SeqCst);
    mute.join().unwrap();
}

#[test]
fn an_inert_bridge_starts_no_daemon_and_draws_on_its_own() {
    let sb = Sandbox::new("inert");
    let mut b = sb.bridge_at(Path::new(BIN), |cmd| {
        cmd.env_remove(START_WHEN_INERT);
    });
    b.greet("s", 100, 5);
    let (_, f) = b
        .line_where(Duration::from_secs(10), |v| v["type"] == "frame")
        .expect("no frame");
    assert_eq!(f["source"], "local");
    assert!(drawn(&f), "{f}");
    // Long enough for a started daemon to answer.
    std::thread::sleep(Duration::from_secs(3));
    assert!(!probe_claimed(&sb), "a daemon start was claimed");
    assert_eq!(sb.daemon_pid(), None, "a daemon was started");
}

#[test]
fn a_sandbox_dropped_while_its_daemon_starts_leaves_no_daemon() {
    let sb = Sandbox::new("early");
    let (id, rt) = (sb.id.clone(), sb.rt());
    let mut b = sb.bridge();
    b.greet("s", 100, 5);
    assert!(eventually(Duration::from_secs(10), || probe_claimed(&sb)));
    // The test ends as soon as the start is claimed, before its daemon can answer.
    drop(b);
    drop(sb);
    std::thread::sleep(Duration::from_secs(3));
    let late = match daemon::request(
        &id,
        &rt,
        &Request::Status,
        Instant::now() + Duration::from_secs(2),
    ) {
        Ok(Answer::Status(s)) => Some(s.pid),
        _ => None,
    };
    if let Some(pid) = late {
        let _ = reap::terminate(pid);
        eventually(Duration::from_secs(5), || !reap::is_alive(pid));
        let _ = std::fs::remove_dir_all(rt.parent().unwrap());
        panic!("a daemon outlived its sandbox");
    }
}

/// Whether a daemon start was claimed in the sandbox.
fn probe_claimed(sb: &Sandbox) -> bool {
    gamebar::probe::claim_file(&sb.rt(), &sb.id).exists()
}
