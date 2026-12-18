//! The daemon: frames per session over the endpoint, eviction, retiring, the error answers, a
//! request left unrendered once its client stopped waiting, the reaper and inert gates, the note
//! left when another user holds the endpoint, and the exit when the runtime directory or the
//! socket file goes or is replaced.
//!
//! Every test works in its own temporary runtime, user and home directories with an install id of
//! its own, so it never reaches the live daemon. Every daemon a test starts runs with
//! `GAMEBAR_MSYS_REAP=0` and a stale age of a day, and is stopped by a guard, also when an
//! assertion fails; the real reaper never runs here. Tests that run the daemon in this process
//! inject a reaper that only counts.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gamebar::daemon::{self, Answer, Config, Exit, RenderRequest, Request};
use gamebar::identity::{self, BIN_DIR};
use gamebar::install::{self, Record, Wiring};
use gamebar::ipc::{self, Server, UserId};
use gamebar::probe;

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
            .prefix("gamebar-daemon-test-")
            .tempdir()
            .unwrap();
        let id = identity::install_id(Path::new(&format!(
            "daemon-test-{tag}-{}-{n}",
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

    /// The settings every daemon of this sandbox runs with: its directories and install id, the
    /// reaper off and, should it ever run, never old enough to pick anything.
    fn vars(&self) -> Vec<(String, String)> {
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        vec![
            ("GAMEBAR_RUNTIME_DIR".into(), s(self.rt())),
            ("GAMEBAR_USER_DIR".into(), s(self.user())),
            ("HOME".into(), s(self.home())),
            ("USERPROFILE".into(), s(self.home())),
            ("GAMEBAR_INSTALL_ID".into(), self.id.clone()),
            ("GAMEBAR_MSYS_REAP".into(), "0".into()),
            ("GAMEBAR_MSYS_REAP_AGE".into(), "86400000".into()),
        ]
    }

    /// The daemon at `exe` with this sandbox's settings and `extra` over them. The bar's own
    /// settings of the environment the tests run in are dropped.
    fn spawn_at(&self, exe: &Path, extra: &[(&str, &str)]) -> DaemonGuard {
        let mut cmd = Command::new(exe);
        cmd.arg("daemon")
            .current_dir(self.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, _) in std::env::vars_os() {
            let k = k.to_string_lossy();
            if ["GAMEBAR_", "DOOMBAR_", "CLAUDE_"]
                .iter()
                .any(|p| k.starts_with(p))
            {
                cmd.env_remove(k.as_ref());
            }
        }
        cmd.envs(self.vars());
        for (k, v) in extra {
            cmd.env(k, v);
        }
        // A binary another test thread has just copied may still be open for writing in a child
        // that thread is starting (Linux reports it as busy); it frees up at once.
        for _ in 0..50 {
            match cmd.spawn() {
                Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                started => return DaemonGuard(started.unwrap()),
            }
        }
        DaemonGuard(cmd.spawn().unwrap())
    }

    fn spawn(&self, extra: &[(&str, &str)]) -> DaemonGuard {
        self.spawn_at(Path::new(BIN), extra)
    }

    /// Asks this sandbox's daemon.
    fn ask(&self, request: &Request) -> io::Result<Answer> {
        daemon::request(
            &self.id,
            &self.rt(),
            request,
            Instant::now() + Duration::from_secs(5),
        )
    }

    /// Waits until the daemon answers a status request.
    fn wait_ready(&self) -> daemon::Status {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok(Answer::Status(s)) = self.ask(&Request::Status) {
                return s;
            }
            assert!(Instant::now() < end, "the daemon never answered");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The config of an in-process daemon with this sandbox's settings and `extra` over them.
    fn config(&self, extra: &[(&str, &str)], user: UserId) -> Config {
        let mut vars: HashMap<String, String> = self.vars().into_iter().collect();
        for (k, v) in extra {
            vars.insert(k.to_string(), v.to_string());
        }
        Config::from_vars(vars, user)
    }
}

/// Stops a daemon process the test started, also when an assertion failed.
struct DaemonGuard(Child);

impl DaemonGuard {
    /// Waits up to `within` for the daemon to exit on its own.
    fn exits_within(&mut self, within: Duration) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            if self.0.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A daemon run in this process, stopped and joined when dropped.
struct InProcess {
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<Exit>>,
}

impl InProcess {
    fn start(config: Config) -> InProcess {
        let stop = Arc::clone(&config.stop);
        InProcess {
            stop,
            thread: Some(std::thread::spawn(move || daemon::serve(config))),
        }
    }

    fn stop(mut self) -> Exit {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap()
    }
}

impl Drop for InProcess {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A statusLine payload for session `sid`.
fn payload(sid: &str) -> String {
    serde_json::json!({
        "session_id": sid,
        "model": { "display_name": "Opus" },
        "context_window": { "used_percentage": 42, "context_window_size": 1_000_000 },
        "cost": { "total_cost_usd": 1.5, "total_duration_ms": 3_725_000 },
    })
    .to_string()
}

fn render(sid: &str, env: &[(&str, &str)]) -> Request {
    Request::Render(RenderRequest {
        payload: payload(sid),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        cwd: None,
    })
}

fn frame_of(answer: Answer) -> String {
    match answer {
        Answer::Frame(f) => f,
        other => panic!("not a frame: {other:?}"),
    }
}

/// The text a terminal shows: escape sequences (colours, links) left out.
fn visible(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn widest(frame: &str) -> usize {
    visible(frame)
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0)
}

/// Waits until `cond` holds, up to `within`.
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

#[test]
fn each_session_is_rendered_with_its_own_environment() {
    let sb = Sandbox::new("env");
    let _d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    let narrow = frame_of(sb.ask(&render("narrow", &[("COLUMNS", "60")])).unwrap());
    let wide = frame_of(sb.ask(&render("wide", &[("COLUMNS", "160")])).unwrap());
    assert!(!narrow.is_empty() && !wide.is_empty());
    assert!(
        widest(&narrow) <= 60 && widest(&narrow) < widest(&wide),
        "narrow {} wide {}\n{}\n{}",
        widest(&narrow),
        widest(&wide),
        visible(&narrow),
        visible(&wide)
    );
    // The wide session's width did not stay behind for the narrow one.
    let again = frame_of(sb.ask(&render("narrow", &[("COLUMNS", "60")])).unwrap());
    assert_eq!(widest(&again), widest(&narrow));
    // A session that forwards no COLUMNS gets the default 100, not another session's value.
    let unset = frame_of(sb.ask(&render("unset", &[])).unwrap());
    let w = widest(&unset);
    assert!(w <= 100 && w > widest(&narrow) && w < widest(&wide), "{w}");
}

#[test]
fn a_session_not_rendered_within_the_ttl_is_evicted() {
    let sb = Sandbox::new("ttl");
    let ttl = Duration::from_secs(2);
    let _d = sb.spawn(&[("GAMEBAR_INERT", "1"), ("GAMEBAR_UNRENDERED_TTL", "2000")]);
    sb.wait_ready();
    let sessions = || match sb.ask(&Request::Status).unwrap() {
        Answer::Status(s) => s.sessions,
        other => panic!("{other:?}"),
    };
    // Each time is taken before its request is sent, so the daemon's own mark is never earlier.
    let gone_sent = Instant::now();
    frame_of(sb.ask(&render("gone", &[])).unwrap());
    // A session rendered again and again within the time to live is kept while the other goes.
    let end = Instant::now() + Duration::from_secs(15);
    let mut kept_sent;
    loop {
        kept_sent = Instant::now();
        frame_of(sb.ask(&render("kept", &[])).unwrap());
        if sessions() == 1 {
            break;
        }
        assert!(Instant::now() < end, "the idle session was never evicted");
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(gone_sent.elapsed() >= ttl, "evicted before its time");
    assert!(eventually(Duration::from_secs(15), || sessions() == 0));
    assert!(kept_sent.elapsed() >= ttl, "evicted before its time");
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

/// Places a copy of the binary, with the games next to it, in the owner-only
/// `<user>/installs/<id>/bin/<folder>/`, so the daemon runs as that version of the install;
/// returns the install directory and the copy.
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

#[test]
fn a_daemon_that_is_no_longer_current_answers_once_and_exits() {
    let sb = Sandbox::new("retire");
    let (dir, exe) = place(&sb, "v1");
    Record {
        current: Some("v2".into()),
        ..Record::default()
    }
    .write(&dir)
    .unwrap();
    let mut d = sb.spawn_at(&exe, &[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    // The status request was the one it answered; it leaves without another.
    assert!(d.exits_within(Duration::from_secs(5)), "it did not retire");
}

#[test]
fn a_daemon_that_is_current_keeps_serving() {
    let sb = Sandbox::new("current");
    let (dir, exe) = place(&sb, "v1");
    Record {
        current: Some("v1".into()),
        ..Record::default()
    }
    .write(&dir)
    .unwrap();
    let mut d = sb.spawn_at(&exe, &[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    frame_of(sb.ask(&render("s", &[])).unwrap());
    assert!(!d.exits_within(Duration::from_millis(1500)));
    frame_of(sb.ask(&render("s", &[])).unwrap());
}

#[test]
fn an_unknown_protocol_version_gets_one_error_and_the_daemon_serves_on() {
    let sb = Sandbox::new("version");
    let _d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut conn = ipc::connect(&sb.id, &sb.rt(), deadline).unwrap();
    conn.send(br#"{"v":99,"kind":"render","payload":"{}"}"#, deadline)
        .unwrap();
    match Answer::decode(&conn.recv(deadline).unwrap()).unwrap() {
        Answer::Error(e) => assert!(e.contains("99"), "{e}"),
        other => panic!("{other:?}"),
    }
    frame_of(sb.ask(&render("after", &[])).unwrap());
}

/// A render that panics for the session `boom` and draws one line for any other. Injected into an
/// in-process daemon, so no trigger ships in the binary.
fn fragile(
    _host: &mut gamebar::host::LiveHost<'_>,
    options: gamebar_core::render::RenderOptions<'_>,
) -> Result<Vec<String>, String> {
    if options.data.get("session_id").as_str() == Some("boom") {
        panic!("a render defect");
    }
    Ok(vec!["drawn".to_owned()])
}

#[test]
fn a_panic_in_one_render_answers_an_error_and_the_next_request_works() {
    let sb = Sandbox::new("panic");
    let mut config = sb.config(&[("GAMEBAR_INERT", "1")], ipc::current_user().unwrap());
    config.render = fragile;
    let d = InProcess::start(config);
    sb.wait_ready();
    match sb.ask(&render("boom", &[])).unwrap() {
        Answer::Error(e) => assert!(e.contains("failed"), "{e}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(frame_of(sb.ask(&render("fine", &[])).unwrap()), "drawn\n");
    match sb.ask(&Request::Status).unwrap() {
        Answer::Status(s) => assert_eq!(s.sessions, 1, "the panicked session is dropped"),
        other => panic!("{other:?}"),
    }
    assert_eq!(d.stop(), Exit::Stopped);
}

static SLOW_STARTED: AtomicBool = AtomicBool::new(false);
static SLOW_RENDERS: AtomicUsize = AtomicUsize::new(0);
static QUEUED_RENDERS: AtomicUsize = AtomicUsize::new(0);

/// How long the slow render takes: longer than the 2 s the daemon gives a client, shorter than
/// the queued request's client deadline plus that.
const SLOW: Duration = Duration::from_secs(3);

/// A render that takes [`SLOW`] for the session `slow`, counts the renders of `slow` and
/// `queued`, and draws one line. Injected into an in-process daemon.
fn slow_for_one(
    _host: &mut gamebar::host::LiveHost<'_>,
    options: gamebar_core::render::RenderOptions<'_>,
) -> Result<Vec<String>, String> {
    match options.data.get("session_id").as_str() {
        Some("slow") => {
            SLOW_RENDERS.fetch_add(1, Ordering::SeqCst);
            SLOW_STARTED.store(true, Ordering::SeqCst);
            std::thread::sleep(SLOW);
        }
        Some("queued") => {
            QUEUED_RENDERS.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
    Ok(vec!["drawn".to_owned()])
}

#[test]
fn a_request_whose_client_stopped_waiting_is_not_rendered() {
    let sb = Sandbox::new("expired");
    let mut config = sb.config(&[("GAMEBAR_INERT", "1")], ipc::current_user().unwrap());
    config.render = slow_for_one;
    let d = InProcess::start(config);
    sb.wait_ready();
    std::thread::scope(|s| {
        let slow = s.spawn(|| sb.ask(&render("slow", &[])));
        assert!(eventually(Duration::from_secs(10), || {
            SLOW_STARTED.load(Ordering::SeqCst)
        }));
        // The daemon stops waiting for this render after the client's 2 s, with the slow render
        // still running and the request still queued behind it.
        match sb.ask(&render("queued", &[])).unwrap() {
            Answer::Error(e) => assert!(e.contains("in time"), "{e}"),
            other => panic!("{other:?}"),
        }
        // Queued behind the expired one, the next request is rendered once the slow one ends.
        assert_eq!(frame_of(sb.ask(&render("next", &[])).unwrap()), "drawn\n");
        assert_eq!(
            QUEUED_RENDERS.load(Ordering::SeqCst),
            0,
            "the expired request was rendered"
        );
        assert_eq!(SLOW_RENDERS.load(Ordering::SeqCst), 1);
        let _ = slow.join();
    });
    assert_eq!(d.stop(), Exit::Stopped);
}

/// Runs an in-process daemon for a while with a reaper that only counts its runs.
fn reaper_runs(extra: &[(&str, &str)]) -> (usize, bool) {
    let sb = Sandbox::new("reap");
    let mut config = sb.config(extra, ipc::current_user().unwrap());
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&runs);
    config.reap = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        0
    });
    config.reap_every = Duration::from_millis(20);
    let d = InProcess::start(config);
    let status = sb.wait_ready();
    std::thread::sleep(Duration::from_millis(400));
    d.stop();
    (runs.load(Ordering::SeqCst), status.reaper)
}

#[test]
fn the_reaper_runs_only_when_neither_turned_off_nor_inert() {
    // MSYS_REAP=0 comes from the sandbox's settings; "1" turns it back on for the control case.
    assert_eq!(reaper_runs(&[]), (0, false));
    assert_eq!(
        reaper_runs(&[("GAMEBAR_INERT", "1"), ("GAMEBAR_MSYS_REAP", "1")]),
        (0, false)
    );
    let (runs, on) = reaper_runs(&[("GAMEBAR_MSYS_REAP", "1")]);
    assert!(on && runs >= 3, "the counting reaper ran {runs} times");
}

/// An install whose record a switch to `v2` left pending after it wrote the settings: reconcile
/// makes `v2` current.
fn pending_install(sb: &Sandbox) -> (PathBuf, PathBuf) {
    let (dir, exe) = place(sb, "v1");
    std::fs::create_dir_all(dir.join(BIN_DIR).join("v2")).unwrap();
    let settings = sb.home().join("settings.json");
    let tick = format!(
        "{} tick",
        dir.join(BIN_DIR)
            .join("v2")
            .join("claude-game-bar")
            .display()
    );
    let json = serde_json::json!({ "statusLine": { "type": "command", "command": tick } });
    std::fs::write(&settings, json.to_string()).unwrap();
    Record {
        current: Some("v1".into()),
        pending: Some("v2".into()),
        planned: vec![Wiring {
            file: settings,
            commands: vec![tick],
        }],
        ..Record::default()
    }
    .write(&dir)
    .unwrap();
    (dir, exe)
}

/// That an inert daemon never reaps is checked in this process with a counting reaper
/// (`the_reaper_runs_only_when_neither_turned_off_nor_inert`): a daemon process here always runs
/// with the reaper off.
#[test]
fn an_inert_daemon_renders_but_never_reconciles() {
    let sb = Sandbox::new("inert");
    let (dir, exe) = pending_install(&sb);
    let _d = sb.spawn_at(&exe, &[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    frame_of(sb.ask(&render("s", &[])).unwrap());
    let record = Record::read(&dir);
    assert_eq!(record.pending.as_deref(), Some("v2"), "it reconciled");
    assert_eq!(record.current.as_deref(), Some("v1"));
}

#[test]
fn a_daemon_settles_a_pending_record_at_its_start() {
    let sb = Sandbox::new("reconcile");
    let (dir, exe) = pending_install(&sb);
    let mut d = sb.spawn_at(&exe, &[]);
    let status = sb.wait_ready();
    assert!(!status.reaper);
    let record = Record::read(&dir);
    assert_eq!(record.current.as_deref(), Some("v2"));
    assert_eq!(record.pending, None);
    // It now runs a version that is not current, so the request it answered retired it.
    assert!(d.exits_within(Duration::from_secs(5)));
}

/// No second user exists here, so the daemon is told it runs as another user than the one that
/// holds the endpoint, as the IPC tests do.
#[test]
fn an_endpoint_held_by_another_user_leaves_a_note_the_tick_shows() {
    let sb = Sandbox::new("held");
    let held = daemon::held_file(&sb.rt(), &sb.id);

    // The same user holding it is just another daemon running: no note. (Each check connects
    // once, which takes the holder's one waiting pipe instance, so each gets a holder of its own.)
    let holder = Server::bind(&sb.id, &sb.rt()).unwrap();
    let mine = sb.config(&[], ipc::current_user().unwrap());
    assert_eq!(daemon::bind(&mine).err(), Some(Exit::AlreadyRunning));
    assert!(!held.exists());
    drop(holder);

    let holder = Server::bind(&sb.id, &sb.rt()).unwrap();
    let other = sb.config(&[], UserId(vec![9, 9, 9, 9]));
    assert_eq!(daemon::serve(other), Exit::HeldByOtherUser);
    assert!(held.exists());

    // The probe tick draws its own frame with the warning.
    let mut cmd = Command::new(BIN);
    cmd.arg("probe-tick")
        .envs(sb.vars())
        .env("GAMEBAR_INERT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"session_id":"held"}"#)
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(out.starts_with(probe::LOCAL_HEADER), "{out}");
    assert!(out.contains(probe::HELD_WARNING), "{out}");

    // Once the endpoint is free, the next daemon takes it and removes the note.
    drop(holder);
    let _d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    assert!(!held.exists());
}

#[test]
fn the_daemon_exits_when_its_runtime_directory_goes() {
    let sb = Sandbox::new("rtgone");
    let mut d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    assert!(eventually(Duration::from_secs(5), || {
        std::fs::remove_dir_all(sb.rt()).is_ok()
    }));
    assert!(
        d.exits_within(Duration::from_secs(5)),
        "it outlived its directory"
    );
}

#[test]
fn the_daemon_exits_when_its_runtime_directory_is_made_again() {
    let sb = Sandbox::new("rtagain");
    let mut d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    // Deleted and made again back to back, well within one of the daemon's looks, so it finds a
    // directory by that name each time it looks.
    assert!(eventually(Duration::from_secs(5), || {
        std::fs::remove_dir_all(sb.rt()).is_ok()
    }));
    gamebar::runtime_dir::ensure_runtime_dir(&sb.rt()).unwrap();
    // On Unix a new daemon can bind in the new directory at once; on Windows the old daemon
    // still holds the pipe, whose name does not live in the directory.
    #[cfg(unix)]
    let replacement = Server::bind(&sb.id, &sb.rt()).unwrap();
    assert!(
        d.exits_within(Duration::from_secs(5)),
        "it stayed on in a directory made again"
    );
    #[cfg(unix)]
    {
        assert!(
            std::fs::symlink_metadata(ipc::endpoint_path(&sb.id, &sb.rt())).is_ok(),
            "it removed the new daemon's socket"
        );
        drop(replacement);
    }
    // Once it is gone, a new daemon takes the endpoint.
    #[cfg(windows)]
    drop(Server::bind(&sb.id, &sb.rt()).unwrap());
}

#[cfg(unix)]
#[test]
fn the_daemon_exits_when_its_socket_file_goes() {
    let sb = Sandbox::new("sockgone");
    let mut d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    std::fs::remove_file(ipc::endpoint_path(&sb.id, &sb.rt())).unwrap();
    assert!(
        d.exits_within(Duration::from_secs(5)),
        "it outlived its socket file"
    );
}

#[cfg(unix)]
#[test]
fn the_daemon_exits_when_its_socket_file_is_replaced_and_leaves_the_new_one() {
    let sb = Sandbox::new("sockswap");
    let mut d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    let socket = ipc::endpoint_path(&sb.id, &sb.rt());
    let fresh = sb.rt().join("fresh.sock");
    let _other = std::os::unix::net::UnixListener::bind(&fresh).unwrap();
    // A rename swaps the file in one step, so the name is never missing when the daemon looks.
    std::fs::rename(&fresh, &socket).unwrap();
    assert!(
        d.exits_within(Duration::from_secs(5)),
        "it stayed on another socket file"
    );
    assert!(
        std::fs::symlink_metadata(&socket).is_ok(),
        "it removed the socket file that replaced its own"
    );
}

/// On Windows the daemon writes the live Git Bash count into the session's journal, where the
/// render folds it into `sys.zombies`, as 3.x's hook did.
#[cfg(windows)]
#[test]
fn the_bash_count_reaches_the_session_journal() {
    let sb = Sandbox::new("msys");
    let _d = sb.spawn(&[("GAMEBAR_INERT", "1")]);
    sb.wait_ready();
    let state = sb.path().join("state.json");
    let state_s = state.to_string_lossy().into_owned();
    frame_of(
        sb.ask(&render("msys", &[("GAMEBAR_STATE", &state_s)]))
            .unwrap(),
    );
    let journal = std::fs::read_to_string(format!("{state_s}.jsonl")).unwrap();
    let line: serde_json::Value = serde_json::from_str(journal.lines().next().unwrap()).unwrap();
    assert_eq!(line["name"], "msys");
    assert!(line["ev"]["msys"]["n"].as_u64().is_some(), "{line}");
    assert!(line["ts"].as_f64().is_some(), "{line}");
}
