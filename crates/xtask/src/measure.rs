//! `cargo xtask measure`: the measurement soak.
//!
//! Two arms run in alternating windows of equal length, never at the same time, each with the
//! same number of concurrent sessions:
//!
//! - `3x`: the 3.x bash client (`src/gamebar-client.sh`) against the 3.x Node render daemon
//!   (`node src/daemon.js`), the command written the way the 3.x installer writes it;
//! - `native`: the probe tick (`claude-game-bar probe-tick`) against the probe daemon, which the
//!   ticks start themselves.
//!
//! Every tick runs through the shell Claude Code uses for a statusLine command: Git Bash on
//! Windows, `/bin/sh` elsewhere. Each window runs in a fresh sandbox under the temp directory (the
//! runtime, user, config and temp directories all point there), so the soak never reads or writes
//! the live bar's files. The reaper is on in both arms unless `--reap off`.
//!
//! Recorded per window: every tick's wall time (p50, p95, max), how many ticks showed a live
//! frame, fork errors in the shell's stderr, frozen bars (a session with no live frame for longer
//! than `--frozen-secs`), and the live `bash.exe`/`sh.exe` count sampled once a second (Windows).
//! `scripts/measure-client.mjs` is the 3.x reference this mirrors.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use gamebar::probe::{LIVE_HEADER, LOCAL_HEADER};
use gamebar::reap;
use serde_json::{Value, json};

use crate::args::Args;

const HELP: &str = "usage: cargo xtask measure [options]
  --sessions N            concurrent sessions per window (default 3; a gate run needs 3 or more)
  --window-secs S         length of one window (default 900)
  --windows W             number of windows, arms alternating (default 16)
  --arms LIST             3x,native (default), or one of them (not a gate run); `bar` alone
                          measures per-session bar processes instead (`--arms bar --help`)
  --interval-ms MS        time from one tick's start to the next, per session (default 1000)
  --frozen-secs S         a session with no live frame for longer is a frozen bar (default 10)
  --tick-timeout-secs S   a tick still running then is killed and counted (default 30)
  --p95-limit-ms MS       the native arm's p95 line (default 150 on Windows, 100 elsewhere)
  --exe PATH              the binary for the native arm (default <repo>/target/release/claude-game-bar)
  --repo PATH             the 3.x checkout (default this repository)
  --bash PATH             Windows: the Git Bash to run ticks with; elsewhere: the bash 5 the 3.x
                          command hands the tick to (default: found like the 3.x installer does)
  --node PATH             node for the 3.x daemon (default node)
  --out DIR               where results go (default <repo>/target/measure/<start time>)
  --reap on|off           the reaper in both arms (default on; off is not a gate run)";

/// The 3.x client's offline line and the text of its greyed copy.
const LEGACY_OFFLINE: &str = "gamebar: offline\n";
const LEGACY_GREY: &str = " OFFLINE\x1b[0m";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arm {
    Legacy,
    Native,
}

impl Arm {
    fn name(self) -> &'static str {
        match self {
            Arm::Legacy => "3x",
            Arm::Native => "native",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A frame the daemon answered (native) or renewed (3.x).
    Live,
    /// The native tick's own frame: no daemon answered in time.
    Local,
    /// 3.x: the greyed copy of a frame the daemon stopped renewing.
    Grey,
    /// 3.x: the offline line.
    Offline,
    Empty,
    Timeout,
    Error,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Live => "live",
            Kind::Local => "local",
            Kind::Grey => "grey",
            Kind::Offline => "offline",
            Kind::Empty => "empty",
            Kind::Timeout => "timeout",
            Kind::Error => "error",
        }
    }
}

struct Config {
    sessions: usize,
    window: Duration,
    windows: usize,
    arms: Vec<Arm>,
    interval: Duration,
    frozen: Duration,
    tick_timeout: Duration,
    p95_limit_ms: f64,
    exe: PathBuf,
    repo: PathBuf,
    shell: PathBuf,
    legacy_bash: Option<PathBuf>,
    node: String,
    out: PathBuf,
    reap: bool,
}

fn default_repo() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."));
    without_verbatim_prefix(repo)
}

/// `canonicalize` on Windows returns a verbatim path (`\\?\D:\...`). Handed to node as the script
/// path, it makes 3.x's `src/daemon.js` miss its own "run as the main module" check (its file URL
/// is `D:\...`), so the daemon loads, does nothing and exits 0. A verbatim drive path loses the
/// prefix; a verbatim UNC path (`\\?\UNC\server\share`) becomes `\\server\share`.
fn without_verbatim_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

fn bash_major(bash: &Path) -> u32 {
    Command::new(bash)
        .args([
            "--norc",
            "--noprofile",
            "-c",
            "echo \"${BASH_VERSINFO[0]}\"",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
}

impl Config {
    fn parse(argv: &[String]) -> Result<Option<Config>, String> {
        let args = Args::parse(
            argv,
            &[
                "sessions",
                "window-secs",
                "windows",
                "arms",
                "interval-ms",
                "frozen-secs",
                "tick-timeout-secs",
                "p95-limit-ms",
                "exe",
                "repo",
                "bash",
                "node",
                "out",
                "reap",
            ],
        )?;
        if args.help {
            println!("{HELP}");
            return Ok(None);
        }
        let repo = args.str("repo").map_or_else(default_repo, PathBuf::from);
        let arms = args
            .str("arms")
            .unwrap_or("3x,native")
            .split(',')
            .map(|a| match a.trim() {
                "3x" => Ok(Arm::Legacy),
                "native" => Ok(Arm::Native),
                other => Err(format!("--arms: unknown arm {other:?}")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if arms.is_empty() {
            return Err("--arms: no arm".into());
        }
        let exe_name = if cfg!(windows) {
            "claude-game-bar.exe"
        } else {
            "claude-game-bar"
        };
        let exe = args.str("exe").map_or_else(
            || repo.join("target").join("release").join(exe_name),
            PathBuf::from,
        );
        let (shell, legacy_bash) = if cfg!(windows) {
            let bash = PathBuf::from(
                args.str("bash")
                    .unwrap_or("C:/Program Files/Git/bin/bash.exe"),
            );
            if !bash.exists() {
                return Err(format!("no Git Bash at {}; pass --bash", bash.display()));
            }
            (bash, None)
        } else {
            let legacy = if arms.contains(&Arm::Legacy) {
                let found = match args.str("bash") {
                    Some(b) => Some(PathBuf::from(b)),
                    None => [
                        "/bin/bash",
                        "/usr/bin/bash",
                        "/usr/local/bin/bash",
                        "/opt/homebrew/bin/bash",
                    ]
                    .iter()
                    .map(PathBuf::from)
                    .find(|b| b.exists() && bash_major(b) >= 5),
                };
                Some(found.ok_or("no bash 5 for the 3x arm; pass --bash")?)
            } else {
                None
            };
            (PathBuf::from("/bin/sh"), legacy)
        };
        let reap = match args.str("reap").unwrap_or("on") {
            "on" => true,
            "off" => false,
            other => return Err(format!("--reap: on or off, not {other:?}")),
        };
        let started = gamebar::spawn::now_ms();
        let out = args.str("out").map_or_else(
            || {
                repo.join("target")
                    .join("measure")
                    .join(started.to_string())
            },
            PathBuf::from,
        );
        Ok(Some(Config {
            sessions: args.num("sessions", 3usize)?.max(1),
            window: Duration::from_secs(args.num("window-secs", 900u64)?.max(1)),
            windows: args.num("windows", 16usize)?.max(1),
            arms,
            interval: Duration::from_millis(args.num("interval-ms", 1000u64)?),
            frozen: Duration::from_secs(args.num("frozen-secs", 10u64)?),
            tick_timeout: Duration::from_secs(args.num("tick-timeout-secs", 30u64)?.max(1)),
            p95_limit_ms: args.num("p95-limit-ms", if cfg!(windows) { 150.0 } else { 100.0 })?,
            exe,
            repo,
            shell,
            legacy_bash,
            node: args.str("node").unwrap_or("node").to_string(),
            out,
            reap,
        }))
    }
}

/// A path as a shell word: forward slashes, quoted only when it must be.
fn shell_word(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if s.contains([
        ' ', '\t', '\'', '"', '$', '`', '\\', ';', '&', '|', '(', ')',
    ]) {
        format!("'{}'", s.replace('\'', r"'\''"))
    } else {
        s
    }
}

fn native_command(cfg: &Config) -> String {
    format!("{} probe-tick", shell_word(&cfg.exe))
}

/// The statusLine command the 3.x installer writes.
fn legacy_command(cfg: &Config, hash: &str) -> String {
    let client = cfg
        .repo
        .join("src")
        .join("gamebar-client.sh")
        .to_string_lossy()
        .replace('\\', "/");
    match &cfg.legacy_bash {
        None => format!(
            r#"GAMEBAR_ROOT_HASH={hash}; f="{client}"; if [ -r "$f" ]; then . "$f"; else echo 'gamebar: offline'; fi"#
        ),
        Some(bash) => format!(
            r#"b='{}'; f='{client}'; if [ -r "$f" ] && [ -x "$b" ]; then unset BASH_ENV; exec "$b" --norc --noprofile "$f" {hash}; else echo 'gamebar: offline'; fi"#,
            bash.display()
        ),
    }
}

/// The environment every process of one window gets: everything points into the sandbox.
fn sandbox_env(cfg: &Config, dir: &Path, install_id: &str) -> Vec<(String, Option<String>)> {
    let d = dir.to_string_lossy().into_owned();
    let user = dir.join("user").to_string_lossy().into_owned();
    let mut env: Vec<(String, Option<String>)> = [
        ("TEMP", d.as_str()),
        ("TMP", d.as_str()),
        ("TMPDIR", d.as_str()),
        ("GAMEBAR_RUNTIME_DIR", d.as_str()),
        ("DOOMBAR_RUNTIME_DIR", d.as_str()),
        ("GAMEBAR_USER_DIR", user.as_str()),
        ("DOOMBAR_USER_DIR", user.as_str()),
        ("CLAUDE_CONFIG_DIR", d.as_str()),
        ("GAMEBAR_INSTALL_ID", install_id),
        ("COLUMNS", "200"),
        ("GAMEBAR_GLYPHS", "octant"),
        ("GAMEBAR_SKIN", "doom"),
        ("GAMEBAR_RATELIMITS_SHARE", "0"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), Some(v.to_string())))
    .collect();
    for k in ["GAMEBAR_INERT", "DOOMBAR_INERT"] {
        env.push((k.to_string(), None));
    }
    for k in ["GAMEBAR_MSYS_REAP", "DOOMBAR_MSYS_REAP"] {
        env.push((k.to_string(), (!cfg.reap).then(|| "0".to_string())));
    }
    env
}

fn apply_env(cmd: &mut Command, env: &[(String, Option<String>)]) {
    for (k, v) in env {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
}

fn make_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

fn remove_dir(dir: &Path) {
    for _ in 0..50 {
        if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    eprintln!("xtask: could not remove {}", dir.display());
}

enum Daemon {
    Legacy(Child),
    Native(PathBuf),
}

impl Daemon {
    fn stop(self) {
        match self {
            Daemon::Legacy(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Daemon::Native(pid_file) => {
                let Some(pid) = fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                else {
                    return;
                };
                let _ = reap::terminate(pid);
                for _ in 0..100 {
                    if !reap::is_alive(pid) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }
}

/// Starts the 3.x daemon in the sandbox and waits for its heartbeat, whose name carries the
/// install hash the client command needs.
fn start_legacy_daemon(
    cfg: &Config,
    dir: &Path,
    env: &[(String, Option<String>)],
) -> Result<(Child, String), String> {
    // The daemon's stderr goes to a file in the sandbox, so a daemon that exits at once can be
    // diagnosed.
    let err_log = dir.join("daemon-3x.stderr.txt");
    let stderr = fs::File::create(&err_log)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let mut cmd = Command::new(&cfg.node);
    cmd.arg(cfg.repo.join("src").join("daemon.js"))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr);
    apply_env(&mut cmd, env);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {} src/daemon.js: {e}", cfg.node))?;
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        let hash = fs::read_dir(dir).ok().and_then(|rd| {
            rd.filter_map(Result::ok).find_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.strip_prefix("gamebar_daemon_")
                    .and_then(|r| r.strip_suffix(".json"))
                    .map(str::to_string)
            })
        });
        if let Some(hash) = hash {
            return Ok((child, hash));
        }
        if let Ok(Some(status)) = child.try_wait() {
            let said = fs::read_to_string(&err_log).unwrap_or_default();
            let said = said.trim();
            return Err(format!(
                "the 3.x daemon exited ({status}) before its first heartbeat; on Windows, is the \
                 live daemon of this checkout running? Run the soak from another worktree{}",
                if said.is_empty() {
                    String::new()
                } else {
                    format!("\nits stderr:\n{said}")
                }
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err("the 3.x daemon wrote no heartbeat within 30 s".into())
}

struct TickRecord {
    session: usize,
    start_ms: u64,
    wall_ms: f64,
    kind: Kind,
    fork_error: Option<String>,
    exit: Option<i32>,
}

fn classify(arm: Arm, out: &str) -> Kind {
    if out.trim().is_empty() {
        return Kind::Empty;
    }
    match arm {
        Arm::Native if out.starts_with(LIVE_HEADER) => Kind::Live,
        Arm::Native if out.starts_with(LOCAL_HEADER) => Kind::Local,
        Arm::Native => Kind::Error,
        Arm::Legacy if out == LEGACY_OFFLINE => Kind::Offline,
        Arm::Legacy if out.contains(LEGACY_GREY) => Kind::Grey,
        Arm::Legacy => Kind::Live,
    }
}

/// The line of stderr that shows an MSYS fork failure, if any.
fn fork_error(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .find(|l| (l.contains("add_item") && l.contains("errno")) || l.contains("fork: "))
        .map(|l| l.chars().take(200).collect())
}

struct TickSpec<'a> {
    shell: &'a Path,
    command: &'a str,
    env: &'a [(String, Option<String>)],
    payload: &'a [u8],
    timeout: Duration,
    arm: Arm,
}

/// One tick through the shell: wall time from the shell's start to its exit after the end of its
/// output.
fn one_tick(spec: &TickSpec) -> (f64, Kind, Option<String>, Option<i32>) {
    let t0 = Instant::now();
    let mut cmd = Command::new(spec.shell);
    cmd.arg("-c")
        .arg(spec.command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_env(&mut cmd, spec.env);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return (
                t0.elapsed().as_secs_f64() * 1000.0,
                Kind::Error,
                fork_error(&e.to_string()),
                None,
            );
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(spec.payload);
    }
    let (tx, rx) = mpsc::channel();
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = out.read_to_string(&mut s);
            let _ = tx.send(s);
        });
    }
    let (etx, erx) = mpsc::channel();
    if let Some(mut err) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            let _ = etx.send(s);
        });
    }
    let deadline = t0 + spec.timeout;
    let out = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    let mut status = None;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(1)),
            Err(_) => break,
        }
    }
    let wall = t0.elapsed().as_secs_f64() * 1000.0;
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let stderr = erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    let fork = fork_error(&stderr);
    let exit = status.and_then(|s| s.code());
    match (out, status) {
        (Ok(out), Some(_)) => (wall, classify(spec.arm, &out), fork, exit),
        _ => (wall, Kind::Timeout, fork, exit),
    }
}

struct SessionResult {
    ticks: Vec<TickRecord>,
    frozen: usize,
    longest_gap: Duration,
}

fn session_loop(
    session: usize,
    spec: &TickSpec,
    soak_start: Instant,
    start: Instant,
    end: Instant,
    interval: Duration,
    frozen_after: Duration,
) -> SessionResult {
    let mut ticks = Vec::new();
    let mut last_live = start;
    let mut frozen = 0;
    let mut longest_gap = Duration::ZERO;
    while Instant::now() < end {
        let t0 = Instant::now();
        let (wall_ms, kind, fork_error, exit) = one_tick(spec);
        let now = Instant::now();
        if kind == Kind::Live {
            let gap = now - last_live;
            longest_gap = longest_gap.max(gap);
            if gap > frozen_after {
                frozen += 1;
            }
            last_live = now;
        }
        ticks.push(TickRecord {
            session,
            start_ms: (t0 - soak_start).as_millis() as u64,
            wall_ms,
            kind,
            fork_error,
            exit,
        });
        let next = t0 + interval;
        if next > Instant::now() {
            std::thread::sleep(next - Instant::now());
        }
    }
    let gap = Instant::now().saturating_duration_since(last_live);
    longest_gap = longest_gap.max(gap);
    if gap > frozen_after {
        frozen += 1;
    }
    SessionResult {
        ticks,
        frozen,
        longest_gap,
    }
}

/// Nearest-rank percentile of sorted values.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.clamp(1, sorted.len()) - 1])
}

fn round1(x: Option<f64>) -> Value {
    x.map_or(Value::Null, |v| json!((v * 10.0).round() / 10.0))
}

struct Window {
    arm: Arm,
    walls: Vec<f64>,
    summary: Value,
}

fn summarize_window(
    index: usize,
    arm: Arm,
    started_at: u64,
    cfg: &Config,
    sessions: &[SessionResult],
    msys: &[usize],
) -> Window {
    let ticks: Vec<&TickRecord> = sessions.iter().flat_map(|s| s.ticks.iter()).collect();
    let mut walls: Vec<f64> = ticks.iter().map(|t| t.wall_ms).collect();
    walls.sort_by(f64::total_cmp);
    let count = |k: Kind| ticks.iter().filter(|t| t.kind == k).count();
    let forks: Vec<&String> = ticks.iter().filter_map(|t| t.fork_error.as_ref()).collect();
    let nonzero_exit = ticks
        .iter()
        .filter(|t| t.exit.is_some_and(|c| c != 0))
        .count();
    let mut m = msys.to_vec();
    m.sort_unstable();
    let msys_json = if m.is_empty() {
        Value::Null
    } else {
        json!({
            "samples": m.len(),
            "min": m[0],
            "median": m[m.len() / 2],
            "max": m[m.len() - 1],
        })
    };
    let summary = json!({
        "index": index,
        "arm": arm.name(),
        "started_at_epoch_ms": started_at,
        "seconds": cfg.window.as_secs(),
        "sessions": cfg.sessions,
        "ticks": ticks.len(),
        "kinds": {
            "live": count(Kind::Live),
            "local": count(Kind::Local),
            "grey": count(Kind::Grey),
            "offline": count(Kind::Offline),
            "empty": count(Kind::Empty),
            "timeout": count(Kind::Timeout),
            "error": count(Kind::Error),
        },
        "nonzero_exit": nonzero_exit,
        "p50_ms": round1(percentile(&walls, 50.0)),
        "p95_ms": round1(percentile(&walls, 95.0)),
        "max_ms": round1(walls.last().copied()),
        "fork_errors": forks.len(),
        "fork_error_samples": forks.iter().take(5).collect::<Vec<_>>(),
        "frozen_bars": sessions.iter().map(|s| s.frozen).sum::<usize>(),
        "longest_gap_s": (sessions.iter().map(|s| s.longest_gap).max().unwrap_or_default().as_secs_f64() * 10.0).round() / 10.0,
        "msys": msys_json,
    });
    Window {
        arm,
        walls,
        summary,
    }
}

fn arm_total(arm: Arm, windows: &[Window]) -> Value {
    let mine: Vec<&Window> = windows.iter().filter(|w| w.arm == arm).collect();
    let mut walls: Vec<f64> = mine.iter().flat_map(|w| w.walls.iter().copied()).collect();
    walls.sort_by(f64::total_cmp);
    let sum = |key: &str| -> u64 {
        mine.iter()
            .map(|w| w.summary[key].as_u64().unwrap_or(0))
            .sum()
    };
    let live: u64 = mine
        .iter()
        .map(|w| w.summary["kinds"]["live"].as_u64().unwrap_or(0))
        .sum();
    let msys_max = mine
        .iter()
        .filter_map(|w| w.summary["msys"]["max"].as_u64())
        .max();
    json!({
        "windows": mine.len(),
        "ticks": walls.len(),
        "live": live,
        "p50_ms": round1(percentile(&walls, 50.0)),
        "p95_ms": round1(percentile(&walls, 95.0)),
        "max_ms": round1(walls.last().copied()),
        "fork_errors": sum("fork_errors"),
        "frozen_bars": sum("frozen_bars"),
        "msys_max": msys_max,
    })
}

/// The pass rule of the measurement gate, applied to the native arm.
fn gate(cfg: &Config, windows: &[Window], legacy: &Value, native: &Value) -> Value {
    let mut not_a_gate_run = Vec::new();
    if cfg.sessions < 3 {
        not_a_gate_run.push("fewer than 3 sessions");
    }
    if !(cfg.arms.contains(&Arm::Legacy) && cfg.arms.contains(&Arm::Native)) {
        not_a_gate_run.push("not both arms");
    }
    if !windows.iter().any(|w| w.arm == Arm::Legacy)
        || !windows.iter().any(|w| w.arm == Arm::Native)
    {
        not_a_gate_run.push("an arm has no window yet");
    }
    if !cfg.reap {
        not_a_gate_run.push("reaper off");
    }
    let n_p95 = native["p95_ms"].as_f64();
    let l_p95 = legacy["p95_ms"].as_f64();
    let checks = json!({
        "native_fork_errors_zero": native["fork_errors"].as_u64() == Some(0),
        "native_frozen_bars_zero": native["frozen_bars"].as_u64() == Some(0),
        "native_p95_at_most_3x_p95": matches!((n_p95, l_p95), (Some(n), Some(l)) if n <= l),
        "native_p95_at_most_limit": n_p95.is_some_and(|n| n <= cfg.p95_limit_ms),
        "p95_limit_ms": cfg.p95_limit_ms,
    });
    let all = [
        "native_fork_errors_zero",
        "native_frozen_bars_zero",
        "native_p95_at_most_3x_p95",
        "native_p95_at_most_limit",
    ]
    .iter()
    .all(|k| checks[*k].as_bool() == Some(true));
    let verdict = if !not_a_gate_run.is_empty() {
        "not a gate run"
    } else if all {
        "pass"
    } else {
        "fail"
    };
    json!({ "verdict": verdict, "not_a_gate_run_because": not_a_gate_run, "checks": checks })
}

fn markdown(results: &Value) -> String {
    let mut s = String::new();
    let cfg = &results["config"];
    s.push_str(&format!(
        "Platform `{}`, {} sessions, windows of {} s, interval {} ms, frozen after {} s, reaper {}.\n\n",
        results["platform"].as_str().unwrap_or(""),
        cfg["sessions"],
        cfg["window_secs"],
        cfg["interval_ms"],
        cfg["frozen_secs"],
        cfg["reap"].as_str().unwrap_or(""),
    ));
    s.push_str("| arm | windows | ticks | live | p50 ms | p95 ms | max ms | fork errors | frozen bars | MSYS max |\n");
    s.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for arm in ["3x", "native"] {
        let a = &results["arms"][arm];
        if a["windows"].as_u64().unwrap_or(0) == 0 {
            continue;
        }
        s.push_str(&format!(
            "| {arm} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            a["windows"],
            a["ticks"],
            a["live"],
            a["p50_ms"],
            a["p95_ms"],
            a["max_ms"],
            a["fork_errors"],
            a["frozen_bars"],
            a["msys_max"]
        ));
    }
    let g = &results["gate"];
    s.push_str(&format!(
        "\nVerdict: **{}**",
        g["verdict"].as_str().unwrap_or("")
    ));
    if let Some(why) = g["not_a_gate_run_because"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        let why: Vec<&str> = why.iter().filter_map(Value::as_str).collect();
        s.push_str(&format!(" ({})", why.join(", ")));
    }
    s.push_str("\n\n");
    for (k, v) in g["checks"].as_object().into_iter().flatten() {
        s.push_str(&format!("- `{k}`: {v}\n"));
    }
    s.push_str("\n| window | arm | ticks | live | p95 ms | max ms | fork errors | frozen bars | longest gap s | MSYS median / max |\n");
    s.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for w in results["windows"].as_array().into_iter().flatten() {
        let msys = if w["msys"].is_null() {
            "n/a".to_string()
        } else {
            format!("{} / {}", w["msys"]["median"], w["msys"]["max"])
        };
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            w["index"],
            w["arm"].as_str().unwrap_or(""),
            w["ticks"],
            w["kinds"]["live"],
            w["p95_ms"],
            w["max_ms"],
            w["fork_errors"],
            w["frozen_bars"],
            w["longest_gap_s"],
            msys
        ));
    }
    s
}

fn write_results(cfg: &Config, started_at: u64, windows: &[Window]) -> Result<Value, String> {
    let legacy = arm_total(Arm::Legacy, windows);
    let native = arm_total(Arm::Native, windows);
    let gate = gate(cfg, windows, &legacy, &native);
    let results = json!({
        "started_at_epoch_ms": started_at,
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "config": {
            "sessions": cfg.sessions,
            "window_secs": cfg.window.as_secs(),
            "windows": cfg.windows,
            "arms": cfg.arms.iter().map(|a| a.name()).collect::<Vec<_>>(),
            "interval_ms": cfg.interval.as_millis() as u64,
            "frozen_secs": cfg.frozen.as_secs(),
            "tick_timeout_secs": cfg.tick_timeout.as_secs(),
            "shell": cfg.shell.display().to_string(),
            "exe": cfg.exe.display().to_string(),
            "reap": if cfg.reap { "on" } else { "off" },
        },
        "arms": { "3x": legacy, "native": native },
        "gate": gate,
        "windows": windows.iter().map(|w| w.summary.clone()).collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?;
    fs::write(cfg.out.join("results.json"), text).map_err(|e| format!("results.json: {e}"))?;
    fs::write(cfg.out.join("results.md"), markdown(&results))
        .map_err(|e| format!("results.md: {e}"))?;
    Ok(results)
}

fn payload(session: usize, repo: &Path) -> Vec<u8> {
    let cwd = repo.to_string_lossy();
    json!({
        "session_id": format!("measure-{session}"),
        "cwd": cwd,
        "workspace": { "current_dir": cwd, "project_dir": cwd },
        "model": { "id": "claude-opus-5-5", "display_name": "Opus" },
        "transcript_path": "",
        "context_window": { "used_percentage": 42, "context_window_size": 200000 },
        "cost": { "total_cost_usd": 0.42, "total_duration_ms": 120000, "total_api_duration_ms": 30000 },
    })
    .to_string()
    .into_bytes()
}

fn run_window(
    cfg: &Config,
    index: usize,
    arm: Arm,
    soak_id: u64,
    soak_start: Instant,
    csv: &Mutex<File>,
) -> Result<Window, String> {
    let dir = std::env::temp_dir().join(format!("gamebar-measure-{soak_id}-{index}"));
    make_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    make_dir(&dir.join("user")).map_err(|e| e.to_string())?;
    let install_id =
        gamebar::identity::install_id(Path::new(&format!("measure-{soak_id}-{index}")));
    let env = sandbox_env(cfg, &dir, &install_id);
    let (command, daemon) = match arm {
        Arm::Legacy => match start_legacy_daemon(cfg, &dir, &env) {
            Ok((child, hash)) => (legacy_command(cfg, &hash), Daemon::Legacy(child)),
            Err(e) => {
                remove_dir(&dir);
                return Err(e);
            }
        },
        Arm::Native => (
            native_command(cfg),
            Daemon::Native(gamebar::probe::pid_file(&dir, &install_id)),
        ),
    };
    let started_at = gamebar::spawn::now_ms();
    let start = Instant::now();
    let end = start + cfg.window;

    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut samples = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                if let Some(n) = reap::msys_count() {
                    samples.push(n);
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            samples
        })
    };

    let payloads: Vec<Vec<u8>> = (0..cfg.sessions).map(|s| payload(s, &cfg.repo)).collect();
    let sessions: Vec<SessionResult> = std::thread::scope(|scope| {
        let handles: Vec<_> = payloads
            .iter()
            .enumerate()
            .map(|(s, p)| {
                let spec = TickSpec {
                    shell: &cfg.shell,
                    command: &command,
                    env: &env,
                    payload: p,
                    timeout: cfg.tick_timeout,
                    arm,
                };
                scope.spawn(move || {
                    session_loop(s, &spec, soak_start, start, end, cfg.interval, cfg.frozen)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("session thread"))
            .collect()
    });
    stop.store(true, Ordering::Relaxed);
    let msys = sampler.join().unwrap_or_default();
    daemon.stop();
    remove_dir(&dir);

    {
        let mut f = csv.lock().expect("csv");
        for s in &sessions {
            for t in &s.ticks {
                let _ = writeln!(
                    f,
                    "{index},{},{},{},{:.2},{},{},{}",
                    arm.name(),
                    t.session,
                    t.start_ms,
                    t.wall_ms,
                    t.kind.name(),
                    u8::from(t.fork_error.is_some()),
                    t.exit.map_or(String::new(), |c| c.to_string())
                );
            }
        }
        let _ = f.flush();
    }
    Ok(summarize_window(
        index, arm, started_at, cfg, &sessions, &msys,
    ))
}

/// A window in which no tick showed a live frame: the arm does not work at all (a daemon that
/// never came up, a client that only prints the offline line), and its timings mean nothing.
fn window_is_dead(summary: &Value) -> bool {
    summary["kinds"]["live"].as_u64() == Some(0)
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    // The bar arm runs on its own: per-session processes, not ticks in alternating windows.
    if argv.windows(2).any(|w| w[0] == "--arms" && w[1] == "bar") {
        return crate::measure_bar::run(argv);
    }
    let Some(cfg) = Config::parse(argv)? else {
        return Ok(ExitCode::SUCCESS);
    };
    if cfg.arms.contains(&Arm::Native) {
        let ok = Command::new(&cfg.exe)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok {
            return Err(format!(
                "{} does not run; build it with `cargo build --release -p gamebar` or pass --exe",
                cfg.exe.display()
            ));
        }
    }
    if cfg.arms.contains(&Arm::Legacy) && !cfg.repo.join("src").join("daemon.js").exists() {
        return Err(format!("no 3.x checkout at {}", cfg.repo.display()));
    }
    fs::create_dir_all(&cfg.out).map_err(|e| format!("{}: {e}", cfg.out.display()))?;
    let csv = File::create(cfg.out.join("ticks.csv")).map_err(|e| e.to_string())?;
    let csv = Mutex::new(csv);
    {
        let mut f = csv.lock().expect("csv");
        let _ = writeln!(
            f,
            "window,arm,session,start_ms,wall_ms,kind,fork_error,exit"
        );
    }
    let soak_id = gamebar::spawn::now_ms();
    let soak_start = Instant::now();
    eprintln!(
        "measure: {} windows of {} s, arms {}, {} sessions, results in {}",
        cfg.windows,
        cfg.window.as_secs(),
        cfg.arms
            .iter()
            .map(|a| a.name())
            .collect::<Vec<_>>()
            .join(","),
        cfg.sessions,
        cfg.out.display()
    );
    let mut windows = Vec::new();
    for i in 0..cfg.windows {
        let arm = cfg.arms[i % cfg.arms.len()];
        eprintln!("measure: window {i} ({})", arm.name());
        let w = run_window(&cfg, i, arm, soak_id, soak_start, &csv)?;
        eprintln!(
            "measure: window {i} ({}): {} ticks, p95 {} ms, {} fork errors, {} frozen bars",
            arm.name(),
            w.summary["ticks"],
            w.summary["p95_ms"],
            w.summary["fork_errors"],
            w.summary["frozen_bars"]
        );
        let dead = window_is_dead(&w.summary);
        windows.push(w);
        write_results(&cfg, soak_id, &windows)?;
        if dead {
            return Err(format!(
                "window {i} ({}) never showed a live frame: that arm is not working, so its \
                 numbers would mean nothing; stopping (results so far in {})",
                arm.name(),
                cfg.out.display()
            ));
        }
    }
    let results = write_results(&cfg, soak_id, &windows)?;
    println!("{}", markdown(&results));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repo_path_loses_its_verbatim_prefix() {
        let strip = |s: &str| without_verbatim_prefix(PathBuf::from(s));
        assert_eq!(strip(r"\\?\D:\work\bar"), PathBuf::from(r"D:\work\bar"));
        assert_eq!(
            strip(r"\\?\UNC\host\share\bar"),
            PathBuf::from(r"\\host\share\bar")
        );
        assert_eq!(strip(r"D:\work\bar"), PathBuf::from(r"D:\work\bar"));
        assert_eq!(strip("/home/me/bar"), PathBuf::from("/home/me/bar"));
        assert!(!default_repo().to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn percentile_is_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 95.0), Some(95.0));
        assert_eq!(percentile(&v, 50.0), Some(50.0));
        assert_eq!(percentile(&[7.0], 95.0), Some(7.0));
        assert_eq!(percentile(&[], 95.0), None);
    }

    #[test]
    fn classifies_both_arms() {
        assert_eq!(
            classify(Arm::Native, &gamebar::probe::frame(true)),
            Kind::Live
        );
        assert_eq!(
            classify(Arm::Native, &gamebar::probe::frame(false)),
            Kind::Local
        );
        assert_eq!(classify(Arm::Legacy, "gamebar: offline\n"), Kind::Offline);
        assert_eq!(
            classify(Arm::Legacy, "x\x1b[38;2;1;1;1m OFFLINE\x1b[0m\n"),
            Kind::Grey
        );
        assert_eq!(classify(Arm::Legacy, "hud\n"), Kind::Live);
        assert_eq!(classify(Arm::Legacy, "\n"), Kind::Empty);
    }

    #[test]
    fn a_window_without_a_live_tick_is_dead() {
        assert!(window_is_dead(
            &json!({ "kinds": { "live": 0, "offline": 900 } })
        ));
        assert!(!window_is_dead(
            &json!({ "kinds": { "live": 1, "offline": 899 } })
        ));
    }

    #[test]
    fn recognises_msys_fork_errors() {
        let e = "      0 [main] bash 1234 child_info_fork::abort: add_item (\"\\??\\C:\\x\", \"/\", ...) failed, errno 1";
        assert!(fork_error(e).is_some());
        assert!(fork_error("bash: fork: retry: Resource temporarily unavailable").is_some());
        assert!(fork_error("bash: warning: something else").is_none());
    }
}
