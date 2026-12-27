//! `claude-game-bar bar`, driven as the mod's shim drives it: lines on its stdin, lines on its
//! stdout.
//!
//! Every process here runs in a temporary root with its own runtime, user and home directories,
//! inert, with the bar's own settings of the environment the tests run in dropped, so no test
//! reaches the live rate-limit file. A few tests run the bar in-process through
//! [`gamebar::bar::serve`] with a render of their own.

mod release;
mod source_server;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use gamebar::bar::lines::PROTOCOL;
use gamebar::bar::{
    Config, EXIT_GRACE, KEEPALIVE, Out, RenderInput, SHARED_TTL, events, serve, version, wall_clock,
};
use gamebar::identity::{BIN_DIR, Placed};
use gamebar::install;
use gamebar::install::verify::{Release, TARGET, asset, download_path, manifest_asset};
use gamebar::lock::FileLock;
use gamebar::tool::{TIMEOUT, ToolCommand};
use gamebar_core::dirs::{runtime_dir, session_paths, state_paths};
use gamebar_core::host::Host;
use gamebar_core::json::{stringify, text};
use gamebar_core::metrics::{ratelimits, tasks};
use gamebar_core::text::{strip_ansi, vlen};
use source_server::{Reply, SourceServer};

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
        self.bar_of(Path::new(BIN), env)
    }

    /// The bar of the binary at `exe`.
    fn bar_of(&self, exe: &Path, env: &[(&str, &str)]) -> Bar {
        let mut cmd = Command::new(exe);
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
        let mut child = release::start(|| cmd.spawn());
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
fn a_session_draws_its_skin_within_the_width() {
    let sb = Sandbox::new();
    let mut b = sb.bar();
    b.greet("s", 80, 3);
    // The first frame may come before the usage does.
    let text = |b: &Bar, columns: u32| {
        let (_, f) = line_where(&b.lines, Duration::from_secs(10), |v| {
            v["type"] == "frame"
                && v["columns"] == columns
                && v["text"].as_str().is_some_and(|t| t.contains("30%"))
        })
        .expect("no frame with the usage");
        strip_ansi(f["text"].as_str().unwrap())
    };
    let wide = text(&b, 80);
    assert_eq!(wide.lines().count(), 2, "{wide}");
    assert!(wide.contains("Opus 5.5") && wide.contains("40%"), "{wide}");
    b.send(&json!({ "type": "site", "columns": 36, "maxRows": 3 }));
    let narrow = text(&b, 36);
    assert!(narrow.lines().all(|l| vlen(l) <= 36), "{narrow}");
}

#[test]
fn the_session_says_whether_joined_emoji_are_drawn_apart() {
    let sb = Sandbox::new();
    let mut b = sb.bar();
    b.greet("s", 80, 3);
    b.send(&json!({
        "type": "session", "id": "s", "cwd": "/work/project", "model": "👩\u{200d}🚀",
    }));
    let drawn = |b: &Bar, start: &str| {
        line_where(&b.lines, Duration::from_secs(10), |v| {
            let text = v["text"].as_str().map(strip_ansi);
            text.is_some_and(|t| t.starts_with(start))
        })
        .is_some()
    };
    assert!(drawn(&b, "👩\u{200d}🚀 "));
    b.send(&json!({ "type": "env", "env": { "GAMEBAR_JOINED_EMOJI": "0" } }));
    assert!(drawn(&b, "👩🚀 "));
}

/// Puts a skin of the user's own into the sandbox.
fn own_skin(sb: &Sandbox, name: &str, source: &str) {
    let dir = sb.user().join("skins").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("skin.luau"), source).unwrap();
    let manifest = format!("name = '{name}'\nversion = '1.0.0'\ndescription = ''\ncontract = 1\n");
    std::fs::write(dir.join("manifest.toml"), manifest).unwrap();
}

#[test]
fn what_moves_in_a_skin_is_drawn_between_the_seconds_and_not_too_often() {
    let sb = Sandbox::new();
    let source = "local n = 0
        local t = text { value = '0' }
        surfaces.under = function() return t end
        animate(function() while true do n += 1 t.value = tostring(n) wait(0.01) end end)";
    own_skin(&sb, "fast", source);
    let mut b = sb.bar();
    b.greet("s", 80, 3);
    b.send(&json!({ "type": "env", "env": { "GAMEBAR_SKIN": "fast" } }));
    let next = || {
        let is_number = |v: &Value| {
            let text = v["text"].as_str().map(strip_ansi);
            text.is_some_and(|t| t.trim().parse::<u32>().is_ok())
        };
        line_where(&b.lines, Duration::from_secs(10), is_number).expect("it does not move")
    };
    let (start, _) = next();
    let mut last = start;
    for _ in 0..12 {
        last = next().0;
    }
    let took = last - start;
    // Twelve gaps of 100 ms, less what the first line was late.
    assert!(took >= Duration::from_millis(1000), "{took:?}");
    assert!(took < Duration::from_secs(6), "{took:?}");
}

#[test]
fn another_skin_is_said_to_the_mod() {
    let sb = Sandbox::new();
    own_skin(
        &sb,
        "one",
        "surfaces.under = function() return text { value = 'one' } end",
    );
    let mut b = sb.bar();
    b.greet("s", 80, 3);
    b.frame(Duration::from_secs(10));
    b.send(&json!({ "type": "env", "env": { "GAMEBAR_SKIN": "one" } }));
    let is = |kind: &'static str| move |v: &Value| v["type"] == kind;
    let within = Duration::from_secs(10);
    assert!(line_where(&b.lines, within, is("chosen")).is_some());
    b.send(&json!({ "type": "env", "env": { "GAMEBAR_SKIN": "missing" } }));
    let (_, warning) = line_where(&b.lines, within, is("warning")).expect("no warning");
    assert_eq!(warning["text"], "gamebar: there is no skin \"missing\"");
}

// In-process: a render of the test's own.

static PANICS: AtomicUsize = AtomicUsize::new(0);

fn panics_once(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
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
fn blocked(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
    BLOCKED_STARTED.store(true, Ordering::SeqCst);
    block_until(&BLOCKED);
    Ok(vec!["slow".to_owned()])
}

static HELD: AtomicBool = AtomicBool::new(false);
static HELD_STARTED: AtomicBool = AtomicBool::new(false);

/// Another render that blocks until the test releases it, for a test of its own.
fn held(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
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
            base_env: Arc::new(env),
            render,
            clock: wall_clock,
            git: ToolCommand::git(),
            gh: None,
            server: None,
            count_bash: None,
            git_ttl: SHARED_TTL,
            msys_ttl: SHARED_TTL,
            // The version every test's hello names, so a bar draws as its own version.
            version: "test".into(),
            placed: None,
            exe: None,
            key: None,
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
fn writes_files(host: &mut dyn Host, o: RenderInput) -> Result<Vec<String>, String> {
    let p = session_paths(host, text(&o.data["session_id"]));
    for f in [p.checkpoint, p.journal, p.adv, p.cpu] {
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
fn cpu_use(host: &mut dyn Host, o: RenderInput) -> Result<Vec<String>, String> {
    let mut data = o.data;
    o.metrics.demand(1, "system.cpu", None);
    let v = o.metrics.collect(host, &mut data, o.now)?;
    Ok(vec![match v.get("system.cpu").and_then(|v| v.as_num()) {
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
    let names: Vec<String> = std::fs::read_dir(p.rt())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with("claude-game-bar-ratelimits-"))
        .collect();
    assert!(names.is_empty(), "on the disk: {names:?}");
}

static COUNTED: AtomicUsize = AtomicUsize::new(0);

#[test]
fn what_nothing_draws_is_not_measured() {
    let p = InProcess::start_with(cpu_use, |_, c| {
        c.count_bash = Some(|| Some(COUNTED.fetch_add(1, Ordering::SeqCst)));
    });
    for _ in 0..2 {
        line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    }
    assert_eq!(COUNTED.load(Ordering::SeqCst), 0);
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
fn stalled(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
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
        base_env: Arc::new([("GAMEBAR_RUNTIME_DIR".to_owned(), rt)].into()),
        render: stalled,
        clock: wall_clock,
        git: ToolCommand::git(),
        gh: None,
        server: None,
        count_bash: None,
        git_ttl: SHARED_TTL,
        msys_ttl: SHARED_TTL,
        version: "test".into(),
        placed: None,
        exe: None,
        key: None,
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

fn still(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
    STILL.fetch_add(1, Ordering::SeqCst);
    Ok(vec!["the same".to_owned()])
}

static UNCHANGED: AtomicUsize = AtomicUsize::new(0);

/// The same frame every time, counted for this test alone: `still` is drawn by other tests too.
fn unchanged(_host: &mut dyn Host, _o: RenderInput) -> Result<Vec<String>, String> {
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
fn pools_a_reading(host: &mut dyn Host, o: RenderInput) -> Result<Vec<String>, String> {
    let started = Instant::now();
    let before = POOLING.lock().unwrap().len();
    let mine = json!({
        "five_hour": { "used_percentage": 10.0 + before as f64 },
        "seven_day": { "used_percentage": 30.0 },
    });
    let (merged, rates) = ratelimits::sync_rate_limits(host, &mine, text(&o.data["session_id"]))?;
    let data = json!({ "rate_limits": merged });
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
fn state_dump(host: &mut dyn Host, o: RenderInput) -> Result<Vec<String>, String> {
    Ok(vec![stringify(&folded_state(host, &o.data)?)])
}

fn folded_state(host: &mut dyn Host, data: &Value) -> Result<Value, String> {
    let sid = text(&data["session_id"]);
    let st = tasks::load_state(host, sid)?;
    let dir = tasks::tasks_dir(&*host, sid);
    let disk = tasks::read_disk_tasks(host, dir.as_deref())?;
    Ok(tasks::merge_disk_tasks(st, &disk))
}

/// [`state_dump`] with the branch and the number of Git Bash shells drawn beside the state.
fn state_and_branch(host: &mut dyn Host, mut o: RenderInput) -> Result<Vec<String>, String> {
    o.metrics.demand(1, "git.branch", None);
    o.metrics.demand(1, "system.gitbash", None);
    let v = o.metrics.collect(host, &mut o.data, o.now)?;
    let mut st = folded_state(host, &o.data)?;
    st["branch"] = json!(v.get("git.branch").and_then(|b| b.as_text()));
    st["bash"] = json!(v.get("system.gitbash").and_then(|n| n.as_num()));
    Ok(vec![stringify(&st)])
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
fn a_tool_call_is_kept_with_its_time() {
    let mut p = InProcess::start(state_dump);
    p.event("PreToolUse", json!({ "tool_name": "Read" }));
    p.event("PostToolUse", json!({ "tool_name": "Read" }));
    let st = p
        .state_where(Duration::from_secs(5), |st| st["ts"].is_number())
        .expect("the call was not folded");
    let calls = st["calls"].as_array().unwrap();
    assert!(calls.len() == 1 && calls[0].is_number(), "{st}");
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
fn the_branch_and_the_shells_show_once_measured() {
    let repo = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    git(
        repo.path(),
        &["-c", "init.defaultBranch=trunk", "init", "-q"],
    );
    let mut p = InProcess::start_with(state_and_branch, |_, c| c.count_bash = Some(|| Some(3)));
    p.send(json!({ "type": "session", "cwd": repo.path().to_string_lossy() }));
    let st = p
        .state_where(Duration::from_secs(10), |st| {
            st["branch"].is_string() && st["bash"].is_number()
        })
        .expect("no branch");
    assert_eq!(st["branch"], "trunk");
    assert_eq!(st["bash"], 3);
}

#[test]
fn the_end_of_a_turn_has_git_measured_again() {
    let repo = tempfile::Builder::new()
        .prefix("gamebar-bar-test-")
        .tempdir()
        .unwrap();
    let on = |branch: &str| {
        let head = repo.path().join(".git").join("HEAD");
        std::fs::write(head, format!("ref: refs/heads/{branch}\n")).unwrap();
    };
    git(repo.path(), &["init", "-q"]);
    on("first");
    let window = Duration::from_millis(200);
    let mut p = InProcess::start_with(state_and_branch, |_, c| c.git_ttl = window);
    p.send(json!({ "type": "session", "cwd": repo.path().to_string_lossy() }));
    p.state_where(Duration::from_secs(10), |st| st["branch"] == "first")
        .expect("no branch");
    on("second");
    p.event("Stop", json!({}));
    // By itself it would be measured half a minute later.
    p.state_where(Duration::from_secs(10), |st| st["branch"] == "second")
        .expect("not measured again");
}

static COUNTED_IN_SIGHT: AtomicUsize = AtomicUsize::new(0);

#[test]
fn a_bar_with_no_rows_measures_nothing() {
    let window = Duration::from_millis(50);
    let mut p = InProcess::start_with(state_and_branch, |_, c| {
        c.count_bash = Some(|| Some(COUNTED_IN_SIGHT.fetch_add(1, Ordering::SeqCst)));
        c.msys_ttl = window;
    });
    let counted = || COUNTED_IN_SIGHT.load(Ordering::SeqCst);
    assert!(eventually(Duration::from_secs(20), || counted() > 1));
    p.send(json!({ "type": "site", "columns": 40, "maxRows": 0 }));
    line_where(&p.lines, Duration::from_secs(5), |v| v["rows"] == 0).expect("no empty frame");
    std::thread::sleep(window * 4);
    let ended = counted();
    // Longer than its frequency while it was demanded.
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(counted(), ended);
}

/// Stands in for git when the bar runs this test binary: notes its pid in the directory
/// `GAMEBAR_TEST_FAKE_GIT` names, then sleeps far past the timeout. Run on its own, it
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
    let mut p = InProcess::start_with(state_and_branch, |_, c| {
        c.git = ToolCommand {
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
    // Git runs; a change still draws at once.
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
    // One that ran out of time gives no value.
    std::thread::sleep(TIMEOUT + Duration::from_millis(500));
    p.event("TaskCompleted", json!({ "task_id": "9" }));
    let st = p
        .state_where(Duration::from_secs(3), |st| {
            st["tasks"]["9"]["status"] == "completed"
        })
        .expect("no frame");
    assert!(st["branch"].is_null(), "{st}");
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
    assert!(st["calls"].as_array().is_none_or(|s| s.is_empty()), "{st}");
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
    let mut host = gamebar::host::LiveHost::new(Arc::new(HashMap::new()), env);
    let file = state_paths(&mut host, "s").journal;
    std::fs::write(file, journal).unwrap();
    let mut st = tasks::load_state(&mut host, "s").unwrap();
    st.as_object_mut().unwrap().remove("offset");
    st
}

#[test]
fn a_3x_journal_replayed_as_event_lines_folds_the_same() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../corpus/journal-doom-200-tick5/state/before/runtime/gamebar_session-1.json.jsonl",
    );
    let recorded = std::fs::read(&corpus).unwrap();
    // Each line as the mod's event line becomes one: cut down, at the time it came.
    let mut replayed = Vec::new();
    let mut names = Vec::new();
    for line in String::from_utf8(recorded.clone()).unwrap().lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let name = v["name"].as_str().unwrap();
        let ts = v["ts"].as_f64().unwrap();
        replayed.extend(events::journal_line(name, &events::slim(&v["ev"]), ts));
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
        c.placed = Some(placed);
        c.key = Some(release::key());
    });
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    // A read off the render thread would come within this time.
    std::thread::sleep(Duration::from_millis(500));
    #[cfg(unix)]
    assert!(!is_being_read(&settings), "the settings file was opened");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), written);
}

/// The bar's own binary as an installed version `4.0.0` of this user.
fn installed(sb: &Sandbox) -> PathBuf {
    let mut dir = sb.user();
    for part in [gamebar::identity::INSTALLS_DIR, "0123456789", BIN_DIR] {
        dir.push(part);
        install::ensure_owner_only(&dir).unwrap();
    }
    let binary = std::fs::read(BIN).unwrap();
    let exe = release::add(dir.parent().unwrap(), "4.0.0", &binary);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    exe
}

/// What the bar of `exe` says first that is a frame or a notice.
fn first_word(sb: &Sandbox, exe: &Path) -> Value {
    let mut bar = sb.bar_of(exe, &[]);
    bar.greet("s", 80, 5);
    let word = line_where(&bar.lines, Duration::from_secs(10), |v| {
        v["type"] == "frame" || v["type"] == "notice"
    });
    let word = word.expect("neither a frame nor a notice").1;
    if word["type"] == "notice" {
        let more = line_where(&bar.lines, Duration::from_millis(1500), |v| {
            v["type"] == "frame" || v["type"] == "notice"
        });
        assert!(more.is_none(), "{more:?}");
    }
    bar.close_stdin();
    assert!(bar.exits_within(Duration::from_secs(2)));
    word
}

#[test]
fn an_installed_binary_draws_only_beside_its_own_manifest() {
    use gamebar::install::verify::MANIFEST;
    let sb = Sandbox::new();
    let exe = installed(&sb);
    let folder = exe.parent().unwrap();
    assert_eq!(first_word(&sb, &exe)["type"], "frame");
    assert_eq!(std::fs::read_dir(folder.join("pins")).unwrap().count(), 1);

    let manifest = folder.join(MANIFEST);
    let right = std::fs::read(&manifest).unwrap();
    std::fs::write(&manifest, release::release("4.0.0", b"x").to_json()).unwrap();
    let damaged = first_word(&sb, &exe);
    std::fs::remove_file(&manifest).unwrap();
    let missing = first_word(&sb, &exe);
    for said in [damaged, missing] {
        let text = said["text"].as_str().unwrap_or_default();
        assert!(
            text.contains("the bar's binary is damaged: its manifest"),
            "{said}"
        );
    }
    std::fs::write(&manifest, right).unwrap();
    assert_eq!(first_word(&sb, &exe)["type"], "frame");
}

/// The files of `release` with `binary` on `server`, as version `version`.
fn offer_version(server: &SourceServer, version: &str, release: &Release, binary: Reply) {
    let at = |file: &str| format!("{}/{file}", download_path(version));
    let manifest = at(&manifest_asset(TARGET));
    server.serve(&manifest, release.to_json().as_bytes());
    server.reply(&at(&asset(TARGET)), binary);
}

/// An installed bar of version 4.0.0 that downloads from `server`, with a mod of version `wanted`.
/// Returns its install directory as well.
fn behind(server: &SourceServer, wanted: &str, recheck: Duration) -> (InProcess, PathBuf) {
    let mut dir = PathBuf::new();
    let hello = json!({ "type": "hello", "protocol": PROTOCOL, "version": wanted });
    let p = InProcess::start_greeted(
        still,
        |root, c| {
            c.version = "4.0.0".into();
            c.recheck = recheck;
            let placed = install_at(root, &["4.0.0-0123456789"]);
            dir = placed.install_dir.clone();
            c.placed = Some(placed);
            c.key = Some(release::key());
            c.server = Some(server.server());
        },
        hello,
    );
    (p, dir)
}

const LONG: Duration = Duration::from_secs(60);

#[test]
fn a_version_that_the_mod_wants_is_downloaded_while_the_session_draws() {
    let server = SourceServer::start();
    let binary = Arc::new(b"the next bar".to_vec());
    let release = release::release("4.1.0", &binary);
    let slow = Reply::Slow(Duration::from_millis(800), binary.clone());
    offer_version(&server, "4.1.0", &release, slow);
    // Nothing looks again within the test, so the download itself leads to the handover.
    let (mut p, dir) = behind(&server, "4.1.0", LONG);
    // The binary is on its way, and what the session draws comes meanwhile.
    let asked = || server.requests().len() == 2;
    assert!(eventually(Duration::from_secs(5), asked));
    while p.lines.try_recv().is_ok() {}
    let site = json!({ "type": "site", "columns": 41, "maxRows": 2 });
    writeln!(p.input.as_mut().unwrap(), "{site}").unwrap();
    let is_word = |v: &Value| v["type"] == "restart" || v["type"] == "frame";
    let first = line_where(&p.lines, Duration::from_secs(5), is_word).expect("no frame");
    assert_eq!(first.1["type"], "frame");
    let restart = line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "restart")
        .expect("no restart")
        .1;
    let folder = dir.join(BIN_DIR).join(release.folder());
    let exe = folder.join(version::binary_name());
    assert_eq!(restart["path"], exe.to_string_lossy().as_ref());
    assert_eq!(std::fs::read(&exe).unwrap(), *binary);
    let record = install::Record::read(&dir);
    assert_eq!(record.current, Some(release.folder()));
}

#[test]
fn a_download_that_is_not_the_wanted_version_of_the_owner_is_placed_nowhere() {
    let binary = b"the next bar";
    let right = release::release("4.1.0", binary);
    let foreign = release::signed("4.1.0", TARGET, binary, 9);
    let other = release::release("4.2.0", binary);
    let same = |bytes: &[u8]| Reply::Body(Arc::new(bytes.to_vec()), bytes.len());
    for (release, sent, why, requests) in [
        (
            &foreign,
            same(binary),
            "its signature is not the owner's",
            1,
        ),
        (&other, same(binary), "its manifest is that of 4.2.0", 1),
        (&right, same(b"changed"), "it is not the binary", 2),
        (&right, Reply::HangUp, "the download failed", 2),
    ] {
        let server = SourceServer::start();
        offer_version(&server, "4.1.0", release, sent);
        let (p, dir) = behind(&server, "4.1.0", Duration::from_millis(100));
        let warning = line_where(&p.lines, Duration::from_secs(5), |v| {
            v["type"] == "warning" && v["text"].as_str().unwrap().contains("is not installed")
        });
        let warning = warning.expect("no warning").1;
        assert!(warning["text"].as_str().unwrap().contains(why), "{warning}");
        // It looks again and again and does not download again.
        let more = line_where(&p.lines, Duration::from_millis(600), |v| {
            v["type"] == "warning" || v["type"] == "restart"
        });
        assert!(more.is_none(), "{more:?}");
        assert_eq!(server.requests().len(), requests, "{why}");
        let folders = std::fs::read_dir(dir.join(BIN_DIR)).unwrap().count();
        assert_eq!(folders, 1, "{why}");
    }
}

#[test]
fn a_version_is_downloaded_only_when_it_is_wanted_and_by_one_process() {
    let server = SourceServer::start();
    let (p, _) = behind(&server, "4.0.0", Duration::from_millis(100));
    line_where(&p.lines, Duration::from_secs(5), |v| v["type"] == "frame").expect("no frame");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(server.requests(), Vec::<String>::new());

    let binary = Arc::new(b"the next bar".to_vec());
    let release = release::release("4.1.0", &binary);
    offer_version(&server, "4.1.0", &release, Reply::Body(binary.clone(), 12));
    let mut lock = None;
    let hello = json!({ "type": "hello", "protocol": PROTOCOL, "version": "4.1.0" });
    let p = InProcess::start_greeted(
        still,
        |root, c| {
            c.version = "4.0.0".into();
            c.recheck = Duration::from_millis(100);
            let placed = install_at(root, &["4.0.0-0123456789"]);
            let turn = placed.install_dir.join("fetch.lock");
            lock = Some(FileLock::acquire(&turn, Duration::ZERO).unwrap());
            c.placed = Some(placed);
            c.key = Some(release::key());
            c.server = Some(server.server());
        },
        hello,
    );
    let restart = |within| line_where(&p.lines, within, |v| v["type"] == "restart");
    assert!(restart(Duration::from_millis(600)).is_none());
    assert_eq!(server.requests(), Vec::<String>::new());
    // The other one ended without it.
    drop(lock);
    assert!(restart(Duration::from_secs(5)).is_some());
    assert_eq!(server.requests().len(), 2);
}

/// Whoever uninstalls takes the manifest away first, so that no bar starts again, and waits for those
/// that run.
#[test]
fn an_installed_binary_ends_soon_after_its_manifest_is_gone() {
    let sb = Sandbox::new();
    let exe = installed(&sb);
    let mut b = sb.bar_of(&exe, &[]);
    b.greet("s", 100, 3);
    b.frame(Duration::from_secs(10));
    assert!(!b.exits_within(Duration::from_millis(1500)));
    std::fs::remove_file(exe.with_file_name(install::verify::MANIFEST)).unwrap();
    assert!(b.exits_within(Duration::from_secs(3)));
}

/// What an ended placement left goes at a bar's start, but not at that of an inert one.
#[test]
fn an_inert_bar_removes_nothing_from_its_install() {
    for (inert, stays) in [("1", true), ("0", false)] {
        let sb = Sandbox::new();
        let exe = installed(&sb);
        let aside = exe.ancestors().nth(2).unwrap().join(".aside-0");
        install::ensure_owner_only(&aside).unwrap();
        let mut b = sb.bar_of(&exe, &[("GAMEBAR_INERT", inert)]);
        b.greet("s", 100, 3);
        b.frame(Duration::from_secs(10));
        let is_gone = eventually(Duration::from_secs(1), || !aside.exists());
        assert_eq!(is_gone, !stays, "inert {inert}");
    }
}

#[test]
fn a_development_build_marks_its_frames() {
    let sb = Sandbox::new();
    for is_development in [true, false] {
        let mut b = sb.bar();
        b.send(&json!({
            "type": "hello", "protocol": PROTOCOL, "development": is_development,
        }));
        b.greet("s", 100, 3);
        let frame = b.frame(Duration::from_secs(10));
        let text = strip_ansi(frame["text"].as_str().unwrap());
        assert_eq!(text.trim_end().ends_with('d'), is_development, "{text}");
    }
}

/// A build that a link in the place of a version leads to was not installed: it needs no manifest
/// and is not said to be in use.
#[test]
fn a_build_behind_a_linked_version_folder_is_no_installed_one() {
    let sb = Sandbox::new();
    let build = sb.path().join("target");
    std::fs::create_dir(&build).unwrap();
    std::fs::copy(BIN, build.join(version::binary_name())).unwrap();
    let bin = installed(&sb)
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let link = bin.join("4.0.0-aaaaaaaaaa");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&build, &link).unwrap();
    #[cfg(windows)]
    {
        let mut make = Command::new("cmd");
        make.args(["/C", "mklink", "/J"]).arg(&link).arg(&build);
        assert!(make.stdout(Stdio::null()).status().unwrap().success());
    }
    let word = first_word(&sb, &link.join(version::binary_name()));
    assert_eq!(word["type"], "frame", "{word}");
    assert!(!build.join("pins").exists());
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
        want = release::add(&placed.install_dir, "test", b"binary");
        c.placed = Some(placed);
        c.key = Some(release::key());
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
        c.key = Some(release::key());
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
    let exe = release::add(&placed_dir, "test", b"binary");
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
            c.key = Some(release::key());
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
    let exe = release::add(&placed_dir, "test", b"binary");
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
