//! `claude-game-bar bar`, driven as the mod's shim drives it: lines on its stdin, lines on its
//! stdout.
//!
//! Every process here runs in a temporary root with its own runtime, user and home directories,
//! inert, with the bar's own settings of the environment the tests run in dropped, so no test
//! reaches the live rate-limit file. A few tests run the bar in-process through
//! [`gamebar::bar::serve`] with a render of their own.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use gamebar::bar::git::{GIT_TIMEOUT, GIT_TTL, GitCommand};
use gamebar::bar::lines::PROTOCOL;
use gamebar::bar::{Config, EXIT_GRACE, KEEPALIVE, Out, events, serve, version, wall_clock};
use gamebar::identity::{BIN_DIR, Placed};
use gamebar::install;
use gamebar::lock::FileLock;
use gamebar_core::dirs::{runtime_dir, session_paths, state_paths};
use gamebar_core::host::Host;
use gamebar_core::js::json_stringify;
use gamebar_core::metrics::{ratelimits, system, tasks};
use gamebar_core::render::RenderOptions;

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

/// A temporary root with a runtime, a user and a home directory.
struct Sandbox {
    root: PathBuf,
}

impl Drop for Sandbox {
    /// Removes the sandbox, trying again for a while: on Windows a file the bar wrote can stay
    /// open in another process (a virus scan) a moment after the bar ended.
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        while std::fs::remove_dir_all(&self.root).is_err()
            && self.root.exists()
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Sandbox {
    fn new() -> Sandbox {
        let root = tempfile::Builder::new()
            .prefix("gamebar-bar-test-")
            .tempdir()
            .unwrap()
            .keep();
        let sb = Sandbox { root };
        for d in [sb.user(), sb.home()] {
            std::fs::create_dir_all(&d).unwrap();
        }
        sb
    }

    fn path(&self) -> &Path {
        &self.root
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

    /// The bar with this sandbox's settings: its directories, inert. The bar's own settings of
    /// the test's environment are dropped.
    fn bar(&self) -> Bar {
        self.bar_with(&[])
    }

    fn bar_with(&self, env: &[(&str, &str)]) -> Bar {
        let mut cmd = Command::new(BIN);
        cmd.arg("bar").current_dir(self.path());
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
            ("CLAUDE_CONFIG_DIR", s(self.home())),
            ("GAMEBAR_INERT", "1".into()),
        ]);
        cmd.envs(env.iter().copied());
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Bar::start(cmd)
    }

    /// The names in the runtime directory.
    fn rt_names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.rt())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

/// A line the bar wrote, and when it arrived.
type Line = (Instant, Value);

/// A bar process, with its stdin held and its stdout read line by line on a thread.
struct Bar {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Line>,
}

impl Bar {
    fn start(mut cmd: Command) -> Bar {
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || read_into(BufReader::new(stdout), &tx));
        Bar {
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
                "context": { "window": 1000000, "percent": 40 },
                "rateLimits": [{ "kind": "five_hour", "percentUsed": 30 }],
            },
        }));
    }

    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    fn frame(&self, within: Duration) -> Value {
        line_where(&self.lines, within, |v| v["type"] == "frame")
            .expect("no frame")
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

impl Drop for Bar {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Reads JSON lines from `from` into `to` until either end goes.
fn read_into(from: impl BufRead, to: &mpsc::Sender<Line>) {
    for line in from.lines() {
        let Ok(line) = line else { return };
        let v: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("not a JSON line: {e}: {line}"));
        if to.send((Instant::now(), v)).is_err() {
            return;
        }
    }
}

/// The next line for which `pred` holds within `within`, the others dropped.
fn line_where(
    lines: &Receiver<Line>,
    within: Duration,
    pred: impl Fn(&Value) -> bool,
) -> Option<Line> {
    let end = Instant::now() + within;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(line) if pred(&line.1) => return Some(line),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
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
fn the_first_frame_comes_after_the_greeting_and_keepalives_follow() {
    let sb = Sandbox::new();
    let mut b = sb.bar();
    let hello = line_where(&b.lines, Duration::from_secs(10), |v| v["type"] == "hello")
        .expect("no hello")
        .1;
    assert_eq!(hello["protocol"], PROTOCOL);
    let sent = Instant::now();
    b.greet("s", 100, 3);
    let (at, first) =
        line_where(&b.lines, Duration::from_secs(10), |v| v["type"] == "frame").expect("no frame");
    assert!(drawn(&first), "{first}");
    assert_eq!(
        (first["columns"].as_u64(), first["rows"].as_u64()),
        (Some(100), Some(3))
    );
    assert!(at - sent < Duration::from_secs(3), "took {:?}", at - sent);
    let keepalives = (0..2)
        .filter(|_| {
            line_where(&b.lines, Duration::from_secs(3), |v| {
                v["type"] == "keepalive"
            })
            .is_some()
        })
        .count();
    assert_eq!(keepalives, 2);
}

#[test]
fn a_new_site_draws_at_once_at_its_size() {
    let sb = Sandbox::new();
    let mut b = sb.bar();
    b.greet("s", 100, 3);
    b.frame(Duration::from_secs(10));
    let sent = Instant::now();
    b.send(&json!({ "type": "site", "columns": 60, "maxRows": 2 }));
    let (at, f) = line_where(&b.lines, Duration::from_secs(5), |v| {
        v["type"] == "frame" && v["columns"] == 60
    })
    .expect("no frame at the new size");
    assert_eq!(f["rows"], 2);
    assert!(
        at - sent < Duration::from_millis(700),
        "took {:?}",
        at - sent
    );
}

/// The names a session may leave in the runtime directory: the account's shared rate file and
/// its lock.
fn shared_by_design(name: &str) -> bool {
    name.starts_with("claude-game-bar-ratelimits-")
        && (name.ends_with(".json") || name.ends_with(".json.lock"))
}

#[test]
fn closed_processes_end_within_a_second_and_leave_no_session_file() {
    let sb = Sandbox::new();
    let mut bars: Vec<Bar> = ["a", "b", "c"]
        .iter()
        .map(|sid| {
            let mut b = sb.bar();
            b.greet(sid, 100, 3);
            // Events, so each session has a journal and a checkpoint to keep.
            b.send(
                &json!({ "type": "event", "name": "PreToolUse", "ev": { "tool_name": "Read" } }),
            );
            b.send(
                &json!({ "type": "event", "name": "PostToolUse", "ev": { "tool_name": "Read" } }),
            );
            b
        })
        .collect();
    for b in &bars {
        b.frame(Duration::from_secs(10));
    }
    // A few seconds of renders, so every per-second state is written at least once.
    std::thread::sleep(Duration::from_millis(2200));
    let closed = Instant::now();
    for b in &mut bars {
        b.close_stdin();
    }
    for b in &mut bars {
        assert!(
            b.exits_within(
                Duration::from_secs(1).saturating_sub(closed.elapsed()) + Duration::from_millis(50)
            ),
            "a process still runs a second after its stdin closed"
        );
    }
    let names = sb.rt_names();
    let stray: Vec<&String> = names.iter().filter(|n| !shared_by_design(n)).collect();
    assert!(stray.is_empty(), "left in the runtime directory: {stray:?}");
    assert!(
        names.iter().any(|n| n.ends_with(".json")),
        "no rate file was written: {names:?}"
    );
    assert!(
        names.iter().all(|n| !n.ends_with(".tmp")),
        "a write was left half done: {names:?}"
    );
}

#[test]
fn a_missing_runtime_directory_is_made_and_holds_the_account_file_and_its_lock() {
    // An inert bar, and one that acts on the machine as an installed one does.
    for inert in ["1", ""] {
        let sb = Sandbox::new();
        assert!(!sb.rt().exists());
        let mut b = sb.bar_with(&[("GAMEBAR_INERT", inert)]);
        b.greet("s", 100, 3);
        b.frame(Duration::from_secs(10));
        assert!(
            eventually(Duration::from_secs(5), || {
                let names = sb.rt_names();
                names
                    .iter()
                    .any(|n| n.starts_with("claude-game-bar-ratelimits-") && n.ends_with(".json"))
                    && names.iter().any(|n| n.ends_with(".json.lock"))
            }),
            "{:?}",
            sb.rt_names()
        );
        let names = sb.rt_names();
        assert!(names.iter().all(|n| shared_by_design(n)), "{names:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(sb.rt()).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_runtime_directory_open_to_others_is_left_alone_and_the_bar_still_draws() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    std::fs::create_dir(sb.rt()).unwrap();
    std::fs::set_permissions(sb.rt(), std::fs::Permissions::from_mode(0o777)).unwrap();
    let mut b = sb.bar();
    b.greet("s", 100, 3);
    // The warning and the frame come in either order.
    let (mut frame, mut warned) = (false, false);
    let end = Instant::now() + Duration::from_secs(10);
    while !(frame && warned) {
        let left = end.saturating_duration_since(Instant::now());
        let Some((_, v)) = line_where(&b.lines, left, |_| true) else {
            break;
        };
        frame |= v["type"] == "frame" && drawn(&v);
        warned |= v["type"] == "warning";
    }
    assert!(frame, "no frame");
    assert!(warned, "no warning");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(sb.rt_names(), Vec::<String>::new());
}

#[test]
fn two_processes_merge_their_readings_into_the_account_file() {
    let sb = Sandbox::new();
    let mut a = sb.bar();
    let mut b = sb.bar();
    a.greet("one", 100, 3);
    b.greet("two", 100, 3);
    let now = wall_clock() as i64;
    a.send(&json!({ "type": "usage", "usage": {
        "rateLimits": [{ "kind": "five_hour", "percentUsed": 30, "resetsAt": iso(now + 7200) }],
    }}));
    b.send(&json!({ "type": "usage", "usage": {
        "rateLimits": [{ "kind": "seven_day", "percentUsed": 70, "resetsAt": iso(now + 3 * 86400) }],
    }}));
    let shared = || -> Value {
        sb.rt_names()
            .into_iter()
            .find(|n| n.starts_with("claude-game-bar-ratelimits-") && n.ends_with(".json"))
            .and_then(|n| std::fs::read_to_string(sb.rt().join(n)).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    };
    assert!(
        eventually(Duration::from_secs(10), || {
            let pool = &shared()["pool"];
            pool["five_hour"]["used_percentage"] == 30 && pool["seven_day"]["used_percentage"] == 70
        }),
        "{}",
        shared()
    );
}

/// `secs` since the epoch as an ISO 8601 time in UTC.
fn iso(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[test]
/// A smoke check of a real tall skin. It does not prove the render thread's stack: the tall DOOM
/// tree draws even on 256 KiB, and the 8 MiB (`RENDER_STACK`) is the margin for deeper skins.
fn the_tall_doom_skin_draws() {
    let sb = Sandbox::new();
    let mut b = sb.bar_with(&[("GAMEBAR_SKIN", "doom")]);
    b.greet("s", 160, 30);
    let f = b.frame(Duration::from_secs(15));
    assert!(drawn(&f), "{f}");
    assert!(f["text"].as_str().unwrap().lines().count() > 3, "{f}");
}

#[test]
fn a_frame_reports_where_the_sessions_skin_draws() {
    let sb = Sandbox::new();
    let mut b = sb.bar_with(&[("GAMEBAR_SKIN", "doom")]);
    b.greet("s", 100, 3);
    let f = b.frame(Duration::from_secs(15));
    assert!(drawn(&f), "{f}");
    // A skin without a placements table draws its whole tree under the prompt through the mod.
    let placements = f["placements"].as_array().expect("doom can be drawn");
    assert_eq!(placements.len(), 1, "{f}");
    assert_eq!(placements[0]["surface"], "under_prompt_mod", "{f}");
    assert!(placements[0]["maxFps"].is_null(), "{f}");
    assert!(
        !placements[0]["node"].as_str().unwrap_or("").is_empty(),
        "{f}"
    );
}

// In-process: a render of the test's own.

static PANICS: AtomicUsize = AtomicUsize::new(0);

fn panics_once(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    if PANICS.fetch_add(1, Ordering::SeqCst) == 0 {
        panic!("a render that breaks");
    }
    Ok(vec!["fine".to_owned()])
}

/// Blocks until `release` is set, at most a minute.
fn block_until(release: &AtomicBool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !release.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
}

static BLOCKED: AtomicBool = AtomicBool::new(false);
static BLOCKED_STARTED: AtomicBool = AtomicBool::new(false);

/// A render that blocks until the test releases it.
fn blocked(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    BLOCKED_STARTED.store(true, Ordering::SeqCst);
    block_until(&BLOCKED);
    Ok(vec!["slow".to_owned()])
}

static HELD: AtomicBool = AtomicBool::new(false);
static HELD_STARTED: AtomicBool = AtomicBool::new(false);

/// Another render that blocks until the test releases it, for a test of its own.
fn held(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    HELD_STARTED.store(true, Ordering::SeqCst);
    block_until(&HELD);
    Ok(vec!["slow".to_owned()])
}

/// A bar served in-process with `render`, and what it writes.
struct InProcess {
    input: Option<std::io::PipeWriter>,
    lines: Receiver<Line>,
    served: Option<std::thread::JoinHandle<()>>,
    _root: tempfile::TempDir,
}

impl InProcess {
    fn start(render: gamebar::bar::RenderFn) -> InProcess {
        InProcess::start_with(render, |_, _| {})
    }

    /// A bar whose config `adjust` changes, given the test's root directory.
    fn start_with(
        render: gamebar::bar::RenderFn,
        adjust: impl FnOnce(&Path, &mut Config),
    ) -> InProcess {
        let hello = json!({ "type": "hello", "protocol": PROTOCOL, "version": "test" });
        InProcess::start_greeted(render, adjust, hello)
    }

    /// As [`InProcess::start_with`], greeted with `hello`.
    fn start_greeted(
        render: gamebar::bar::RenderFn,
        adjust: impl FnOnce(&Path, &mut Config),
        hello: Value,
    ) -> InProcess {
        let root = tempfile::Builder::new()
            .prefix("gamebar-bar-test-")
            .tempdir()
            .unwrap();
        let (in_read, input) = std::io::pipe().unwrap();
        let (out_read, out_write) = std::io::pipe().unwrap();
        let rt = root.path().join("rt").to_string_lossy().into_owned();
        let env: HashMap<String, String> = [("GAMEBAR_RUNTIME_DIR".to_owned(), rt)].into();
        let mut config = Config {
            package_root: root.path().to_string_lossy().into_owned(),
            base_env: Arc::new(env),
            inert: true,
            render,
            clock: wall_clock,
            count_bash: || None,
            git: GitCommand::default(),
            git_ttl: GIT_TTL,
            // The version every test's hello names, so a bar draws as its own version.
            version: "test".into(),
            placed: None,
            recheck: Duration::from_secs(60),
            lower_priority: false,
        };
        adjust(root.path(), &mut config);
        let served = std::thread::spawn(move || {
            serve(
                Box::new(BufReader::new(in_read)),
                Out::new(Box::new(out_write)),
                config,
            )
        });
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || read_into(BufReader::new(out_read), &tx));
        let mut p = InProcess {
            input: Some(input),
            lines,
            served: Some(served),
            _root: root,
        };
        for v in [
            hello,
            json!({ "type": "site", "columns": 40, "maxRows": 2 }),
            json!({ "type": "session", "id": "s" }),
        ] {
            writeln!(p.input.as_mut().unwrap(), "{v}").unwrap();
        }
        p
    }
}

impl InProcess {
    fn rt(&self) -> PathBuf {
        self._root.path().join("rt")
    }
}

impl Drop for InProcess {
    fn drop(&mut self) {
        self.input = None;
        if let Some(t) = self.served.take() {
            let _ = t.join();
        }
    }
}

/// A render that writes every file of the session, and one shared file, through its host.
fn writes_files(host: &mut dyn Host, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let p = session_paths(host, o.data.get("session_id"));
    for f in [p.checkpoint, p.journal, p.git, p.msys, p.adv, p.cpu] {
        host.write(&f, b"kept").unwrap();
        assert_eq!(host.read(&f).unwrap(), b"kept");
    }
    let rt = runtime_dir(host);
    let shared = host.paths().join(&[&rt, "shared.json"]);
    host.write(&shared, b"shared").unwrap();
    Ok(vec!["wrote".to_owned()])
}

#[test]
fn a_sessions_own_files_stay_in_memory_and_shared_ones_reach_the_disk() {
    let p = InProcess::start(writes_files);
    let f =
        line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    assert_eq!(f.1["text"], "wrote\n");
    let names: Vec<String> = std::fs::read_dir(p.rt())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["shared.json"]);
}

/// A render that draws the CPU use alone, or a dash before there is one.
fn cpu_use(host: &mut dyn Host, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let v = system::sys_values(host, o.data.get("cwd"), o.now)?;
    Ok(vec![match v.at("sys.cpu").as_num() {
        Some(p) => format!("cpu {p}"),
        None => "-".to_owned(),
    }])
}

#[test]
fn the_cpu_use_comes_from_a_sample_kept_in_memory() {
    let p = InProcess::start(cpu_use);
    let text = |within| {
        let f = line_where(&p.lines, within, |v| v["type"] == "frame").expect("no frame");
        f.1["text"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        text(Duration::from_secs(5)),
        "-\n",
        "nothing to compare with"
    );
    let second = text(Duration::from_secs(5));
    assert!(second.starts_with("cpu "), "{second}");
    let names: Vec<_> = std::fs::read_dir(p.rt())
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(names.is_empty(), "on the disk: {names:?}");
}

#[test]
fn a_render_still_running_when_stdin_closes_ends_within_the_grace() {
    let mut p = InProcess::start(held);
    assert!(eventually(Duration::from_secs(5), || HELD_STARTED
        .load(Ordering::SeqCst)));
    let closed = Instant::now();
    p.input = None;
    p.served.take().unwrap().join().unwrap();
    let took = closed.elapsed();
    HELD.store(true, Ordering::SeqCst);
    assert!(
        took >= EXIT_GRACE && took < Duration::from_secs(1),
        "serve ended {took:?} after stdin closed"
    );
}

static STALLED: AtomicBool = AtomicBool::new(false);
static STALLED_STARTED: AtomicBool = AtomicBool::new(false);

/// A third render that blocks until the test releases it.
fn stalled(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    STALLED_STARTED.store(true, Ordering::SeqCst);
    block_until(&STALLED);
    Ok(vec!["slow".to_owned()])
}

/// An output that takes every line until `BREAK_OUTPUT` is set, then fails.
struct BreaksWhenTold;

static BREAK_OUTPUT: AtomicBool = AtomicBool::new(false);

impl Write for BreaksWhenTold {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if BREAK_OUTPUT.load(Ordering::SeqCst) {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_render_still_running_when_stdout_breaks_ends_within_the_grace() {
    let root = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let (in_read, mut input) = std::io::pipe().unwrap();
    let rt = root.path().join("rt").to_string_lossy().into_owned();
    let config = Config {
        package_root: root.path().to_string_lossy().into_owned(),
        base_env: Arc::new([("GAMEBAR_RUNTIME_DIR".to_owned(), rt)].into()),
        inert: true,
        render: stalled,
        clock: wall_clock,
        count_bash: || None,
        git: GitCommand::default(),
        git_ttl: GIT_TTL,
        version: "test".into(),
        placed: None,
        recheck: Duration::from_secs(60),
        lower_priority: false,
    };
    let served = std::thread::spawn(move || {
        serve(
            Box::new(BufReader::new(in_read)),
            Out::new(Box::new(BreaksWhenTold)),
            config,
        )
    });
    for v in [
        json!({ "type": "hello", "protocol": PROTOCOL, "version": "test" }),
        json!({ "type": "site", "columns": 40, "maxRows": 2 }),
        json!({ "type": "session", "id": "s" }),
    ] {
        writeln!(input, "{v}").unwrap();
    }
    assert!(eventually(Duration::from_secs(5), || STALLED_STARTED
        .load(Ordering::SeqCst)));
    // stdin stays open: only the broken output ends the bar, found at the next keepalive at the
    // latest.
    let broke = Instant::now();
    BREAK_OUTPUT.store(true, Ordering::SeqCst);
    served.join().unwrap();
    let took = broke.elapsed();
    STALLED.store(true, Ordering::SeqCst);
    drop(input);
    assert!(
        took < KEEPALIVE + EXIT_GRACE + Duration::from_millis(500),
        "serve ended {took:?} after stdout broke"
    );
}

static STILL: AtomicUsize = AtomicUsize::new(0);

fn still(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    STILL.fetch_add(1, Ordering::SeqCst);
    Ok(vec!["the same".to_owned()])
}

static UNCHANGED: AtomicUsize = AtomicUsize::new(0);

/// The same frame every time, counted for this test alone: `still` is drawn by other tests too.
fn unchanged(_host: &mut dyn Host, _o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    UNCHANGED.fetch_add(1, Ordering::SeqCst);
    Ok(vec!["the same".to_owned()])
}

#[test]
fn an_unchanged_frame_is_drawn_each_second_but_sent_once() {
    let p = InProcess::start(unchanged);
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    let renders = UNCHANGED.load(Ordering::SeqCst);
    let again = line_where(&p.lines, Duration::from_millis(2500), |v| {
        v["type"] == "frame"
    });
    assert!(again.is_none(), "sent again: {again:?}");
    assert!(
        UNCHANGED.load(Ordering::SeqCst) >= renders + 2,
        "drawn {} times in 2.5 s",
        UNCHANGED.load(Ordering::SeqCst) - renders
    );
}

#[test]
fn a_render_that_panics_is_followed_by_a_normal_frame() {
    let p = InProcess::start(panics_once);
    let error = line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "error");
    assert_eq!(error.unwrap().1["text"], "the render failed");
    let f = line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame")
        .expect("no frame after the panic")
        .1;
    assert_eq!(f["text"], "fine\n");
}

#[test]
fn keepalives_go_on_while_a_render_is_blocked() {
    let p = InProcess::start(blocked);
    assert!(eventually(Duration::from_secs(5), || BLOCKED_STARTED
        .load(Ordering::SeqCst)));
    let start = Instant::now();
    let blocked_for = Duration::from_millis(6500);
    let mut stuck = Vec::new();
    while let Some((_, v)) = line_where(
        &p.lines,
        blocked_for.saturating_sub(start.elapsed()),
        |_| true,
    ) {
        assert_ne!(v["type"], "frame", "the blocked render drew: {v}");
        if v["type"] == "keepalive" {
            stuck.push(v["stuck_ms"].as_u64().unwrap());
        }
    }
    BLOCKED.store(true, Ordering::SeqCst);
    assert!(stuck.len() >= 5, "{stuck:?} in {blocked_for:?}");
    assert!(stuck.is_sorted(), "{stuck:?}");
    assert!(*stuck.last().unwrap() > 5000, "{stuck:?}");
    // The render ended: the process says it is well again.
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    line_where(&p.lines, Duration::from_secs(5), |v| {
        v["type"] == "keepalive" && v["stuck_ms"].as_u64().unwrap() < 1000
    })
    .expect("still stuck");
}

/// How long each render of [`pools_a_reading`] took.
static POOLING: Mutex<Vec<Duration>> = Mutex::new(Vec::new());

/// A render that pools a 5-hour reading that climbs with every render, so each one hands an update
/// over, and a 7-day one that never changes.
fn pools_a_reading(host: &mut dyn Host, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let started = Instant::now();
    let before = POOLING.lock().unwrap().len();
    let mine = gamebar_core::obj! {
        "five_hour" => gamebar_core::obj! { "used_percentage" => 10.0 + before as f64 },
        "seven_day" => gamebar_core::obj! { "used_percentage" => 30.0 },
    };
    let (merged, rates) = ratelimits::sync_rate_limits(host, &mine, o.data.get("session_id"))?;
    let data = gamebar_core::obj! { "rate_limits" => merged };
    ratelimits::rate_health_value(host, &data, Some(rates))?;
    let mut took = POOLING.lock().unwrap();
    took.push(started.elapsed());
    Ok(vec![format!("render {}", took.len())])
}

#[test]
fn a_held_rate_lock_stalls_no_frame_and_the_reading_lands_with_its_first_time() {
    let mut shared = PathBuf::new();
    let mut lock = None;
    let p = InProcess::start_with(pools_a_reading, |root, c| {
        shared = root.join("shared.json");
        lock = Some(FileLock::acquire(&root.join("shared.json.lock"), Duration::ZERO).unwrap());
        let mut env = (*c.base_env).clone();
        env.insert(
            "GAMEBAR_RATELIMITS".to_owned(),
            shared.to_string_lossy().into_owned(),
        );
        c.base_env = Arc::new(env);
    });
    let frame = |within| line_where(&p.lines, within, |v| v["type"] == "frame");
    let (first, _) = frame(Duration::from_secs(5)).expect("no frame");
    let first_drawn = wall_clock();
    // Frames go on at their pace of one a second while the lock is held.
    let mut last = first;
    while last - first < Duration::from_secs(2) {
        let (at, _) = frame(Duration::from_millis(1500)).expect("a frame was held up");
        last = at;
    }
    assert!(!shared.exists(), "written without the lock");
    // Every render had an update to hand over, and a render that wrote it itself would wait 50 ms
    // for the lock each time. The least of them is compared, since a busy machine slows some.
    let least = *POOLING.lock().unwrap().iter().min().unwrap();
    assert!(least < Duration::from_millis(40), "{least:?}");
    drop(lock.take());
    assert!(eventually(Duration::from_secs(5), || shared.exists()));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&shared).unwrap()).unwrap();
    let pool = &file["pool"];
    assert!(
        pool["five_hour"]["used_percentage"].as_f64().unwrap() >= 12.0,
        "{pool}"
    );
    assert_eq!(pool["seven_day"]["used_percentage"], 30);
    let at = pool["seven_day"]["at"].as_f64().unwrap();
    assert!(
        at <= first_drawn,
        "changed at {at}, first drawn {first_drawn}"
    );
}

// Events, git and the restart.

/// A render that draws the session's folded state as one JSON line: the journal folded into the
/// checkpoint, with the task list on disk laid over it, as the metrics read it.
fn state_dump(host: &mut dyn Host, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let st = tasks::load_state(host, &o.data)?;
    let dir = tasks::tasks_dir(&*host, o.data.get("session_id"));
    let disk = tasks::read_disk_tasks(host, &dir)?;
    let st = tasks::merge_disk_tasks(st, &disk);
    Ok(vec![json_stringify(&st, "").unwrap_or_default()])
}

impl InProcess {
    fn send(&mut self, v: Value) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{v}").unwrap();
        input.flush().unwrap();
    }

    fn event(&mut self, name: &str, ev: Value) {
        self.send(json!({ "type": "event", "name": name, "ev": ev }));
    }

    /// The state of the next frame for which `pred` holds, within `within`.
    fn state_where(&self, within: Duration, pred: impl Fn(&Value) -> bool) -> Option<Value> {
        line_where(&self.lines, within, |v| {
            v["type"] == "frame"
                && serde_json::from_str::<Value>(v["text"].as_str().unwrap().trim_end())
                    .is_ok_and(|st| pred(&st))
        })
        .map(|(_, v)| serde_json::from_str(v["text"].as_str().unwrap().trim_end()).unwrap())
    }
}

#[test]
fn a_tool_call_opens_and_closes_a_span() {
    let mut p = InProcess::start(state_dump);
    p.event("PreToolUse", json!({ "tool_name": "Read" }));
    let st = p
        .state_where(Duration::from_secs(5), |st| {
            st["spans"].as_array().is_some_and(|s| s.len() == 1)
        })
        .expect("no open span");
    assert!(st["spans"][0][1].is_null(), "{st}");
    p.event("PostToolUse", json!({ "tool_name": "Read" }));
    p.state_where(Duration::from_secs(5), |st| st["spans"][0][1].is_number())
        .expect("the span did not close");
}

#[test]
fn a_subagent_joins_the_squad_and_leaves_it() {
    let mut p = InProcess::start(state_dump);
    p.event(
        "PreToolUse",
        json!({ "tool_name": "Agent", "tool_input": { "subagent_type": "Explore", "description": "look around", "prompt": "long" } }),
    );
    p.event(
        "SubagentStart",
        json!({ "agent_id": "a1", "agent_type": "Explore" }),
    );
    let st = p
        .state_where(Duration::from_secs(5), |st| st["squad"]["a1"].is_object())
        .expect("no squad member");
    assert_eq!(st["squad"]["a1"]["desc"], "look around");
    p.event("SubagentStop", json!({ "agent_id": "a1" }));
    p.state_where(Duration::from_secs(5), |st| {
        st["squad"].as_object().is_some_and(|s| s.is_empty())
    })
    .expect("the member did not leave");
}

#[test]
fn tasks_and_errors_are_counted() {
    let mut p = InProcess::start(state_dump);
    p.event(
        "TaskCreated",
        json!({ "task_id": "1", "task_subject": "Do it" }),
    );
    p.state_where(Duration::from_secs(5), |st| {
        st["tasks"]["1"]["status"] == "pending"
    })
    .expect("no task");
    p.event("TaskCompleted", json!({ "task_id": "1" }));
    p.state_where(Duration::from_secs(5), |st| {
        st["tasks"]["1"]["status"] == "completed"
    })
    .expect("the task did not complete");
    for name in ["PostToolUseFailure", "PermissionDenied", "StopFailure"] {
        p.event(name, json!({ "tool_name": "Bash" }));
    }
    p.state_where(Duration::from_secs(5), |st| st["errors"] == 3)
        .expect("not three errors");
}

/// Runs git in `dir`, panicking when it fails.
fn git(dir: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "git {args:?}");
}

#[test]
fn the_branch_shows_after_the_first_probe() {
    let repo = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    git(
        repo.path(),
        &["-c", "init.defaultBranch=trunk", "init", "-q"],
    );
    let mut p = InProcess::start(state_dump);
    p.send(json!({ "type": "session", "cwd": repo.path().to_string_lossy() }));
    let st = p
        .state_where(Duration::from_secs(10), |st| st["git"]["br"].is_string())
        .expect("no branch");
    assert_eq!(st["git"]["br"], "trunk");
}

/// Stands in for git when the bar's probe runs this test binary: notes its pid in the directory
/// `GAMEBAR_TEST_FAKE_GIT` names, then sleeps far past the probe's timeout. Run on its own, it
/// does nothing.
#[test]
fn fake_git_sleeps() {
    let Ok(dir) = std::env::var("GAMEBAR_TEST_FAKE_GIT") else {
        return;
    };
    let pid = std::process::id();
    std::fs::write(Path::new(&dir).join(format!("{pid}.pid")), "").unwrap();
    std::thread::sleep(Duration::from_secs(30));
}

/// The pids the fake git noted in `dir`.
fn fake_git_pids(dir: &Path) -> Vec<u32> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| {
                let name = e.ok()?.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".pid")?.parse().ok()
            })
            .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_slow_git_holds_no_frame_back_and_dies_with_the_process() {
    let pids = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let pid_dir = pids.path().to_path_buf();
    let mut p = InProcess::start_with(state_dump, |_, c| {
        c.git = GitCommand {
            program: std::env::current_exe().unwrap(),
            prefix: ["fake_git_sleeps", "--exact", "--nocapture", "--"]
                .map(String::from)
                .to_vec(),
            env: vec![(
                "GAMEBAR_TEST_FAKE_GIT".to_owned(),
                pid_dir.to_string_lossy().into_owned(),
            )],
        };
    });
    p.send(json!({ "type": "session", "cwd": pids.path().to_string_lossy() }));
    assert!(eventually(Duration::from_secs(10), || !fake_git_pids(
        pids.path()
    )
    .is_empty()));
    // The probe runs; a change still draws at once.
    let sent = Instant::now();
    p.event(
        "TaskCreated",
        json!({ "task_id": "9", "task_subject": "Now" }),
    );
    p.state_where(Duration::from_secs(3), |st| st["tasks"]["9"].is_object())
        .expect("no frame while git runs");
    assert!(
        sent.elapsed() < Duration::from_millis(700),
        "took {:?}",
        sent.elapsed()
    );
    // A probe that ran out of time gives no git state, also once all three commands have.
    std::thread::sleep(3 * GIT_TIMEOUT + Duration::from_millis(500));
    p.event("TaskCompleted", json!({ "task_id": "9" }));
    let st = p
        .state_where(Duration::from_secs(3), |st| {
            st["tasks"]["9"]["status"] == "completed"
        })
        .expect("no frame");
    assert!(st["git"].is_null(), "{st}");
    // Its stdin closed, the process leaves no git behind.
    p.input = None;
    p.served.take().unwrap().join().unwrap();
    for pid in fake_git_pids(pids.path()) {
        assert!(
            eventually(Duration::from_secs(2), || !gamebar::procs::is_alive(pid)),
            "git {pid} still runs"
        );
    }
}

/// Stands in for a git that prints far more than a probe keeps, then succeeds. Run on its own, it
/// does nothing.
#[test]
fn fake_git_floods() {
    if std::env::var("GAMEBAR_TEST_FAKE_GIT_FLOOD").is_err() {
        return;
    }
    let line = "x".repeat(1023) + "\n";
    let mut out = std::io::stdout().lock();
    for _ in 0..3 * 1024 {
        if out.write_all(line.as_bytes()).is_err() {
            return;
        }
    }
}

#[test]
fn a_git_that_prints_more_than_is_kept_gives_no_value() {
    let dir = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let mut p = InProcess::start_with(state_dump, |_, c| {
        c.git = GitCommand {
            program: std::env::current_exe().unwrap(),
            prefix: ["fake_git_floods", "--exact", "--nocapture", "--quiet", "--"]
                .map(String::from)
                .to_vec(),
            env: vec![("GAMEBAR_TEST_FAKE_GIT_FLOOD".to_owned(), "1".to_owned())],
        };
    });
    p.send(json!({ "type": "session", "cwd": dir.path().to_string_lossy() }));
    let st = p
        .state_where(Duration::from_secs(10), |st| st["git"].is_object())
        .expect("no git state");
    let br = &st["git"]["br"];
    assert!(
        br.is_null(),
        "a branch of {} bytes was kept",
        br.as_str().map_or(0, str::len)
    );
}

/// Stands in for a git launcher (the `git` on a Windows PATH): runs [`fake_git_sleeps`] as its own
/// child, sharing its output, and waits for it. Run on its own, it does nothing.
#[test]
fn fake_git_launches() {
    if std::env::var("GAMEBAR_TEST_FAKE_GIT_LAUNCH").is_err() {
        return;
    }
    let Ok(mut child) = Command::new(std::env::current_exe().unwrap())
        .args(["fake_git_sleeps", "--exact", "--nocapture", "--"])
        .env_remove("GAMEBAR_TEST_FAKE_GIT_LAUNCH")
        .spawn()
    else {
        return;
    };
    // Noted at once, so a child killed before it notes itself is still counted.
    if let Ok(dir) = std::env::var("GAMEBAR_TEST_FAKE_GIT") {
        let _ = std::fs::write(Path::new(&dir).join(format!("{}.pid", child.id())), "");
    }
    let _ = child.wait();
}

#[test]
fn a_git_that_runs_out_of_time_ends_with_every_process_it_started() {
    let pids = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let pid_dir = pids.path().to_path_buf();
    let mut p = InProcess::start_with(state_dump, |_, c| {
        c.git = GitCommand {
            program: std::env::current_exe().unwrap(),
            prefix: ["fake_git_launches", "--exact", "--nocapture", "--"]
                .map(String::from)
                .to_vec(),
            env: vec![
                (
                    "GAMEBAR_TEST_FAKE_GIT".to_owned(),
                    pid_dir.to_string_lossy().into_owned(),
                ),
                ("GAMEBAR_TEST_FAKE_GIT_LAUNCH".to_owned(), "1".to_owned()),
            ],
        };
    });
    // On a loaded machine the launcher may not reach its child before the probe's timeout ends
    // it: each new directory asks for another probe until one does.
    let mut launched = false;
    for attempt in 0..10 {
        let cwd = pids.path().join(format!("try-{attempt}"));
        p.send(json!({ "type": "session", "cwd": cwd.to_string_lossy() }));
        launched = eventually(GIT_TIMEOUT * 3, || !fake_git_pids(pids.path()).is_empty());
        if launched {
            break;
        }
    }
    assert!(launched, "the launcher never started its git");
    // The process runs on: only the probe's timeout may end the launched git.
    for pid in fake_git_pids(pids.path()) {
        assert!(
            eventually(GIT_TIMEOUT + Duration::from_secs(3), || {
                !gamebar::procs::is_alive(pid)
            }),
            "git {pid}, started by the launcher, still runs"
        );
    }
    p.input = None;
    p.served.take().unwrap().join().unwrap();
}

#[test]
fn a_restarted_process_shows_the_tasks_on_disk_and_no_tool_counts() {
    let mut p = InProcess::start_with(state_dump, |root, c| {
        let dir = root.join("tasks");
        std::fs::create_dir_all(&dir).unwrap();
        let task = json!({ "id": "1", "subject": "Carried over", "description": "", "status": "in_progress" });
        std::fs::write(dir.join("1.json"), task.to_string()).unwrap();
        let mut env = (*c.base_env).clone();
        env.insert(
            "GAMEBAR_TASKS_DIR".to_owned(),
            dir.to_string_lossy().into_owned(),
        );
        c.base_env = Arc::new(env);
    });
    p.send(json!({ "type": "site", "columns": 40, "maxRows": 2 }));
    let st = p
        .state_where(Duration::from_secs(5), |st| {
            st["tasks"].as_object().is_some_and(|t| !t.is_empty())
        })
        .expect("no tasks from disk");
    let task = st["tasks"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    assert_eq!(task["title"], "Carried over", "{st}");
    assert_eq!(st["errors"].as_f64().unwrap_or(0.0), 0.0);
    assert!(st["spans"].as_array().is_none_or(|s| s.is_empty()), "{st}");
}

/// The state `journal` folds into, through the core's own fold, with the offset left out. `rt` is
/// a runtime directory of its own.
fn fold_journal(rt: &Path, journal: &[u8]) -> Value {
    std::fs::create_dir(rt).unwrap();
    let env: HashMap<String, String> = [(
        "GAMEBAR_RUNTIME_DIR".to_owned(),
        rt.to_string_lossy().into_owned(),
    )]
    .into();
    let mut host = gamebar::host::LiveHost::new("/", Arc::new(HashMap::new()), env);
    let data = gamebar_core::obj! { "session_id" => "s" };
    let file = state_paths(&mut host, data.get("session_id")).journal;
    std::fs::write(file, journal).unwrap();
    let st = tasks::load_state(&mut host, &data).unwrap();
    let mut st: Value = serde_json::from_str(&json_stringify(&st, "").unwrap()).unwrap();
    st.as_object_mut().unwrap().remove("offset");
    st
}

#[test]
fn a_3x_journal_replayed_as_event_lines_folds_the_same() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../corpus/journal-doom-200-tick5/state/before/runtime/gamebar_session-1.json.jsonl",
    );
    let recorded = std::fs::read(&corpus).unwrap();
    // Each line as the mod's event line becomes one: cut down, at the time it came. A git line
    // comes from the probe, as it is.
    let mut replayed = Vec::new();
    let mut names = Vec::new();
    for line in String::from_utf8(recorded.clone()).unwrap().lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let name = v["name"].as_str().unwrap();
        let ts = v["ts"].as_f64().unwrap();
        let ev = if name == "git" {
            v["ev"].clone()
        } else {
            events::slim(&v["ev"])
        };
        replayed.extend(events::journal_line(name, &ev, ts));
        names.push(name.to_owned());
    }
    assert!(names.len() >= 8, "a journal worth replaying: {names:?}");
    let dir = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let want = fold_journal(&dir.path().join("recorded"), &recorded);
    let got = fold_journal(&dir.path().join("replayed"), &replayed);
    assert!(
        want["squad"].is_object() && want["tasks"].is_object(),
        "{want}"
    );
    assert_eq!(got, want);
}

// Versions: every in-process bar's hello wants version "test".

/// An owner-only install under `root` with version folders `folders`, each holding a binary.
fn install_at(root: &Path, folders: &[&str]) -> Placed {
    let dir = root.join("install");
    install::ensure_owner_only(&dir).unwrap();
    install::ensure_owner_only(&dir.join(BIN_DIR)).unwrap();
    for f in folders {
        add_version(&dir, f);
    }
    Placed {
        install_dir: dir,
        folder: "4.0.0-0123456789".into(),
    }
}

/// Adds version folder `folder` with a binary to the install at `dir`; returns the binary.
fn add_version(dir: &Path, folder: &str) -> PathBuf {
    let path = dir.join(BIN_DIR).join(folder);
    install::ensure_owner_only(&path).unwrap();
    let exe = path.join(version::binary_name());
    std::fs::write(&exe, "binary").unwrap();
    exe
}

/// Whether the process `pid` runs below normal priority.
fn runs_lowered(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, OpenProcess,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: plain calls; the handle is closed once.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let class = GetPriorityClass(h);
            CloseHandle(h);
            class == BELOW_NORMAL_PRIORITY_CLASS
        }
    }
    #[cfg(unix)]
    {
        // SAFETY: plain call; the process's nice value.
        let nice = unsafe { libc::getpriority(libc::PRIO_PROCESS, pid as libc::id_t) };
        nice > 0
    }
}

#[test]
fn a_bar_lowers_its_priority_once_it_has_said_hello() {
    let sb = Sandbox::new();
    let mut bar = sb.bar();
    line_where(&bar.lines, Duration::from_secs(5), |v| v["type"] == "hello").expect("no hello");
    let pid = bar.child.id();
    assert!(
        eventually(Duration::from_secs(2), || runs_lowered(pid)),
        "the bar still runs at normal priority"
    );
    bar.close_stdin();
    assert!(bar.exits_within(Duration::from_secs(2)));
}

#[test]
fn the_shared_daemon_and_probe_modes_are_unknown() {
    for mode in ["daemon", "probe-tick", "probe-daemon", "tick"] {
        let status = Command::new(BIN)
            .arg(mode)
            .env("GAMEBAR_INERT", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(2), "{mode}");
    }
}

/// A Claude Code settings file at `file` that `command` runs from. On Unix it is a pipe nobody
/// writes to, so a process that opens it to read stays there, where [`is_being_read`] finds it.
fn settings_naming(file: &Path, command: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let _ = command;
        let path = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
        // SAFETY: `path` is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }
    #[cfg(windows)]
    {
        let json = json!({ "statusLine": { "type": "command", "command": command } });
        std::fs::write(file, json.to_string()).unwrap();
    }
}

/// Whether someone has the pipe at `file` open to read: only then does a writer that does not wait
/// open it.
#[cfg(unix)]
fn is_being_read(file: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(file)
        .is_ok()
}

/// An installed bar whose record, written by an older build, names a settings file and a switch
/// left pending: it reads no settings file and leaves the record as it is.
#[test]
fn an_installed_bar_reads_no_claude_code_settings_file() {
    let mut settings = PathBuf::new();
    let mut record = PathBuf::new();
    let mut written = String::new();
    let p = InProcess::start_with(still, |root, c| {
        let placed = install_at(root, &["v1", "v2"]);
        let exe = placed.install_dir.join(BIN_DIR).join("v2");
        let command = format!("{} bar", exe.join(version::binary_name()).display());
        settings = root.join("settings.json");
        settings_naming(&settings, &command);
        let wiring = json!([{ "file": settings, "commands": [command] }]);
        written = json!({ "current": "v1", "pending": "v2", "planned": wiring }).to_string();
        record = placed.install_dir.join(install::record::RECORD_FILE);
        std::fs::write(&record, &written).unwrap();
        let mut env = (*c.base_env).clone();
        env.insert(
            "CLAUDE_CONFIG_DIR".to_owned(),
            root.to_string_lossy().into_owned(),
        );
        c.base_env = Arc::new(env);
        c.inert = false;
        c.placed = Some(placed);
    });
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    // A read off the render thread would come within this time.
    std::thread::sleep(Duration::from_millis(500));
    #[cfg(unix)]
    assert!(!is_being_read(&settings), "the settings file was opened");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), written);
}

#[test]
fn the_wanted_version_of_its_own_draws_without_a_notice() {
    let p = InProcess::start(still);
    let first = line_where(&p.lines, Duration::from_secs(5), |v| {
        v["type"] == "frame" || v["type"] == "notice" || v["type"] == "restart"
    })
    .expect("nothing drawn")
    .1;
    assert_eq!(first["type"], "frame", "{first}");
}

#[test]
fn an_installed_wanted_version_takes_over() {
    let mut want = PathBuf::new();
    let mut p = InProcess::start_with(still, |root, c| {
        c.version = "4.0.0".into();
        let placed = install_at(root, &["4.0.0-0123456789"]);
        want = add_version(&placed.install_dir, "test-aaaaaaaaaa");
        c.placed = Some(placed);
    });
    let restart = line_where(&p.lines, Duration::from_secs(5), |v| {
        v["type"] == "restart" || v["type"] == "frame"
    })
    .expect("no answer")
    .1;
    assert_eq!(restart["type"], "restart", "{restart}");
    assert_eq!(restart["path"], want.to_string_lossy().as_ref());
    // The process ends without the mod closing its stdin.
    let served = p.served.take().unwrap();
    assert!(eventually(Duration::from_secs(3), || served.is_finished()));
}

#[test]
fn a_missing_wanted_version_draws_behind_and_takes_over_once_it_appears() {
    let mut placed_dir = PathBuf::new();
    let p = InProcess::start_with(still, |root, c| {
        c.version = "4.0.0".into();
        c.recheck = Duration::from_millis(300);
        let placed = install_at(root, &["4.0.0-0123456789"]);
        placed_dir = placed.install_dir.clone();
        c.placed = Some(placed);
    });
    // A warning, kept as a toast: a notice would go with the first frame.
    let warning = line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "warning")
        .expect("no warning")
        .1;
    assert!(
        warning["text"].as_str().unwrap().contains("test"),
        "{warning}"
    );
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame")
        .expect("no frame while behind");
    let bin = std::fs::read_dir(placed_dir.join(BIN_DIR)).unwrap().count();
    assert_eq!(bin, 1, "a folder was made for the missing version");
    let exe = add_version(&placed_dir, "test-bbbbbbbbbb");
    let restart = line_where(&p.lines, Duration::from_secs(3), |v| v["type"] == "restart")
        .expect("no restart once the version appeared")
        .1;
    assert_eq!(restart["path"], exe.to_string_lossy().as_ref());
}

#[test]
fn a_mod_of_another_protocol_hands_over_once_its_version_appears() {
    let mut placed_dir = PathBuf::new();
    let hello = json!({ "type": "hello", "protocol": PROTOCOL + 1, "version": "test" });
    let p = InProcess::start_greeted(
        still,
        |root, c| {
            c.version = "4.0.0".into();
            c.recheck = Duration::from_millis(300);
            let placed = install_at(root, &["4.0.0-0123456789"]);
            placed_dir = placed.install_dir.clone();
            c.placed = Some(placed);
        },
        hello,
    );
    let notice = line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "notice")
        .expect("no notice")
        .1;
    assert!(
        notice["text"].as_str().unwrap().contains("protocol"),
        "{notice}"
    );
    let exe = add_version(&placed_dir, "test-cccccccccc");
    let restart = line_where(&p.lines, Duration::from_secs(3), |v| {
        v["type"] == "restart" || v["type"] == "frame"
    })
    .expect("no restart once the version appeared")
    .1;
    assert_eq!(restart["type"], "restart", "{restart}");
    assert_eq!(restart["path"], exe.to_string_lossy().as_ref());
}

#[test]
fn a_mod_of_another_protocol_gets_a_notice_and_no_frame() {
    let sb = Sandbox::new();
    let mut b = sb.bar();
    b.send(&json!({ "type": "hello", "protocol": PROTOCOL + 1, "version": "test" }));
    b.send(&json!({ "type": "site", "columns": 80, "maxRows": 3 }));
    b.send(&json!({ "type": "session", "id": "s" }));
    let notice =
        line_where(&b.lines, Duration::from_secs(5), |v| v["type"] == "notice").expect("no notice");
    assert!(notice.1["text"].as_str().unwrap().contains("protocol"));
    assert!(line_where(&b.lines, Duration::from_secs(2), |v| v["type"] == "frame").is_none());
}
