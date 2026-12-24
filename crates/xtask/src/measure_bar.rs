//! `cargo xtask measure`: what N per-session bar processes cost.
//!
//! Starts `--sessions` processes of `claude-game-bar bar`, each fed by a fake shim over the line
//! protocol as the Claude Code mod feeds it: hello, the site, the session and its usage, then a
//! steady trickle of hook events and a usage update every second. Each process's CPU time,
//! resident memory and private memory are sampled every `--sample-ms` for `--secs`. The report
//! gives, per process, the CPU share of one core between its first and last sample, the first,
//! last, mean and peak resident memory and the mean and peak private memory (resident memory
//! counts the pages the processes share once each), and the frames, keepalives, warnings, notices
//! and errors it sent. In total it gives the CPU summed and the peak over sample times of the
//! summed memory, and whether the account's shared rate file held the readings at the end, so a
//! run in which the bars drew without it shows. Everything runs in a sandbox under the temp
//! directory, so the live bar's files are never touched; the bars make the sandbox's runtime
//! directory themselves, as they make the real one. The bars are inert, but for
//! `--bash-count on`, which lets each take its Git Bash count as a real session does (Windows
//! only; on by default there). They draw the minimal skin, or the one that `--skin` names, which
//! the sandbox gets as the user's own, so nothing is downloaded either way. At the end each says,
//! as `/game-bar skin debug` does, how long its frames took and how many were late.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::args::Args;

const HELP: &str = "usage: cargo xtask measure [options]
  --arms bar            the only arm there is; accepted so older command lines still run
  --sessions N          bar processes at once (default 3)
  --secs S              how long they run (default 60)
  --events-per-sec R    hook events each fake shim sends a second (default 2)
  --sample-ms MS        time between two samples of CPU and memory (default 1000)
  --bash-count on|off   each bar takes its Git Bash count, as on a real session (default on
                        on Windows, off elsewhere, where there is none)
  --columns N --rows N  the site each process draws (default 120 and 5)
  --skin NAME|DIR       the skin they draw: one of <repo>/skins, or the folder of any
                        (default the minimal skin)
  --exe PATH            the binary (default <repo>/target/release/claude-game-bar)
  --out DIR             where results go (default <repo>/target/measure/bar-<start time>)";

struct Config {
    sessions: usize,
    run: Duration,
    events_per_sec: f64,
    sample: Duration,
    columns: u32,
    rows: u32,
    bash_count: bool,
    skin: Option<PathBuf>,
    exe: PathBuf,
    repo: PathBuf,
    out: PathBuf,
}

impl Config {
    fn parse(argv: &[String]) -> Result<Option<Config>, String> {
        let args = Args::parse(
            argv,
            &[
                "arms",
                "sessions",
                "secs",
                "events-per-sec",
                "sample-ms",
                "columns",
                "rows",
                "bash-count",
                "skin",
                "exe",
                "out",
            ],
        )?;
        if args.help {
            println!("{HELP}");
            return Ok(None);
        }
        if let Some(arms) = args.str("arms").filter(|a| *a != "bar") {
            return Err(format!("--arms {arms}: only the bar arm is left"));
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let repo = std::fs::canonicalize(&repo).unwrap_or(repo);
        let exe_name = gamebar::bar::version::binary_name();
        let exe = args.str("exe").map_or_else(
            || repo.join("target").join("release").join(&exe_name),
            PathBuf::from,
        );
        if !exe.is_file() {
            return Err(format!("no binary at {}; pass --exe", exe.display()));
        }
        let started = gamebar::now_ms();
        let out = args.str("out").map_or_else(
            || {
                repo.join("target")
                    .join("measure")
                    .join(format!("bar-{started}"))
            },
            PathBuf::from,
        );
        let bash_count = match args.str("bash-count") {
            None => cfg!(windows),
            Some("on") => true,
            Some("off") => false,
            Some(other) => return Err(format!("--bash-count takes on or off, not {other}")),
        };
        let skin = args.str("skin").map(|skin| {
            let own = repo.join("skins").join(skin);
            let folder = if own.is_dir() { own } else { skin.into() };
            let folder = std::fs::canonicalize(&folder);
            folder.map_err(|e| format!("--skin {skin}: {e}"))
        });
        Ok(Some(Config {
            sessions: args.num("sessions", 3usize)?.max(1),
            run: Duration::from_secs(args.num("secs", 60u64)?.max(1)),
            events_per_sec: args.num("events-per-sec", 2.0f64)?.max(0.0),
            sample: Duration::from_millis(args.num("sample-ms", 1000u64)?.max(50)),
            columns: args.num("columns", 120u32)?,
            rows: args.num("rows", 5u32)?,
            bash_count,
            skin: skin.transpose()?,
            exe,
            repo,
            out,
        }))
    }
}

/// One bar process and what it sent.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: Arc<AtomicU64>,
    keepalives: Arc<AtomicU64>,
    /// Warning, notice and error lines.
    complaints: Arc<AtomicU64>,
    /// What it answered to the command at the end.
    reply: Arc<Mutex<Option<String>>>,
    samples: Vec<Sample>,
}

/// One sample of a process.
struct Sample {
    /// The sampling round it was taken in, the same for every process.
    round: u64,
    at: Instant,
    /// CPU time in seconds.
    cpu: f64,
    /// Resident memory in bytes.
    rss: u64,
    /// Memory of the process's own in bytes: what it would free by ending.
    private: u64,
}

/// Runs the bar arm.
pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let Some(cfg) = Config::parse(argv)? else {
        return Ok(ExitCode::SUCCESS);
    };
    let sandbox = std::env::temp_dir().join(format!("gamebar-measure-bar-{}", gamebar::now_ms()));
    // The runtime directory is left to the bars, which make it private.
    for d in ["user", "home"] {
        std::fs::create_dir_all(sandbox.join(d)).map_err(|e| format!("sandbox: {e}"))?;
    }
    if let Some(skin) = &cfg.skin {
        copy(skin, &sandbox.join("user/skins").join(name_of(skin)))
            .map_err(|e| format!("{}: {e}", skin.display()))?;
    }
    let result = measure(&cfg, &sandbox).map(|mut report| {
        report["shared_file_holds_readings"] = json!(shared_file_holds_readings(&sandbox));
        report
    });
    let _ = std::fs::remove_dir_all(&sandbox);
    let report = result?;
    std::fs::create_dir_all(&cfg.out).map_err(|e| format!("{}: {e}", cfg.out.display()))?;
    let json_file = cfg.out.join("bar.json");
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    std::fs::write(&json_file, text + "\n").map_err(|e| format!("{}: {e}", json_file.display()))?;
    let md = markdown(&report);
    std::fs::write(cfg.out.join("bar.md"), &md).map_err(|e| e.to_string())?;
    println!("{md}");
    println!("results: {}", json_file.display());
    Ok(ExitCode::SUCCESS)
}

fn name_of(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Copies the folder `from` to `to`.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

fn measure(cfg: &Config, sandbox: &Path) -> Result<Value, String> {
    let mut sessions = Vec::with_capacity(cfg.sessions);
    for i in 0..cfg.sessions {
        sessions.push(start(cfg, sandbox, i)?);
    }
    let started = Instant::now();
    let end = started + cfg.run;
    let mut next_event = started;
    let mut next_usage = started;
    let mut next_sample = started;
    let mut n = 0u64;
    let mut round = 0u64;
    let event_gap = if cfg.events_per_sec > 0.0 {
        Some(Duration::from_secs_f64(1.0 / cfg.events_per_sec))
    } else {
        None
    };
    while Instant::now() < end {
        let now = Instant::now();
        if let Some(gap) = event_gap
            && now >= next_event
        {
            n += 1;
            for s in &mut sessions {
                send(s, &event(n));
            }
            next_event += gap;
        }
        if now >= next_usage {
            let percent = 20 + (started.elapsed().as_secs() % 60);
            for s in &mut sessions {
                send(s, &usage(percent));
            }
            next_usage += Duration::from_secs(1);
        }
        if now >= next_sample {
            round += 1;
            for s in &mut sessions {
                if let Some((cpu, rss, private)) = sample_process(&s.child) {
                    let at = Instant::now();
                    s.samples.push(Sample {
                        round,
                        at,
                        cpu,
                        rss,
                        private,
                    });
                }
            }
            next_sample += cfg.sample;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let wall = started.elapsed().as_secs_f64();
    for s in &mut sessions {
        send(
            s,
            &json!({ "type": "command", "id": 1, "args": "skin debug" }),
        );
    }
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && sessions.iter().any(|s| s.reply.lock().unwrap().is_none()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut rows = Vec::new();
    for (i, s) in sessions.iter_mut().enumerate() {
        s.stdin = None;
        let ended = wait_exit(&mut s.child, Duration::from_secs(3));
        rows.push(summary(i, s, ended));
    }
    let total_cpu: f64 = rows.iter().filter_map(|r| r["cpu_percent"].as_f64()).sum();
    let total_mean: f64 = rows.iter().filter_map(|r| r["rss_mean_mib"].as_f64()).sum();
    let total_peak = peak_of_sums(&sessions, |s| s.rss);
    let private_peak = peak_of_sums(&sessions, |s| s.private);
    Ok(json!({
        "arm": "bar",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "sessions": cfg.sessions,
        "secs": round1(wall),
        "events_per_sec": cfg.events_per_sec,
        "bash_count": cfg.bash_count,
        "skin": cfg.skin.as_deref().map_or("minimal".into(), name_of),
        "site": { "columns": cfg.columns, "rows": cfg.rows },
        "processes": rows,
        "total": {
            "cpu_percent": round1(total_cpu),
            "rss_mean_mib": round1(total_mean),
            "rss_peak_mib": total_peak.map(round1),
            "private_peak_mib": private_peak.map(round1),
        },
    }))
}

/// Starts session `i` in the sandbox and greets it.
fn start(cfg: &Config, sandbox: &Path, i: usize) -> Result<Session, String> {
    let mut cmd = Command::new(&cfg.exe);
    cmd.arg("bar").current_dir(sandbox);
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if ["GAMEBAR_", "DOOMBAR_", "CLAUDE_"]
            .iter()
            .any(|p| k.starts_with(p))
        {
            cmd.env_remove(k.as_ref());
        }
    }
    let s = |d: &str| sandbox.join(d).to_string_lossy().into_owned();
    cmd.envs([
        ("GAMEBAR_RUNTIME_DIR", s("rt")),
        ("GAMEBAR_USER_DIR", s("user")),
        ("HOME", s("home")),
        ("USERPROFILE", s("home")),
        ("CLAUDE_CONFIG_DIR", s("home")),
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    cmd.env(
        "GAMEBAR_INERT",
        if cfg.bash_count { "measure" } else { "1" },
    );
    if let Some(skin) = &cfg.skin {
        cmd.env("GAMEBAR_SKIN", name_of(skin));
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", cfg.exe.display()))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let frames = Arc::new(AtomicU64::new(0));
    let keepalives = Arc::new(AtomicU64::new(0));
    let complaints = Arc::new(AtomicU64::new(0));
    let reply = Arc::new(Mutex::new(None));
    {
        let reply = Arc::clone(&reply);
        let (frames, keepalives, complaints) = (
            Arc::clone(&frames),
            Arc::clone(&keepalives),
            Arc::clone(&complaints),
        );
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                let line = serde_json::from_str::<Value>(&line).unwrap_or_default();
                match line["type"].as_str() {
                    Some("reply") => {
                        *reply.lock().unwrap() = line["text"].as_str().map(str::to_owned);
                        0
                    }
                    Some("frame") => frames.fetch_add(1, Ordering::Relaxed),
                    Some("keepalive") => keepalives.fetch_add(1, Ordering::Relaxed),
                    Some("warning" | "notice" | "error") => {
                        // A skin that fails costs less than one that draws.
                        eprintln!("session {i}: {line}");
                        complaints.fetch_add(1, Ordering::Relaxed)
                    }
                    _ => 0,
                };
            }
        });
    }
    let mut session = Session {
        child,
        stdin,
        frames,
        keepalives,
        complaints,
        reply,
        samples: Vec::new(),
    };
    let version = gamebar::VERSION;
    for line in [
        json!({ "type": "hello", "protocol": gamebar::bar::lines::PROTOCOL, "version": version }),
        json!({ "type": "site", "columns": cfg.columns, "maxRows": cfg.rows }),
        json!({
            "type": "session", "id": format!("measure-{i}"),
            "cwd": cfg.repo.to_string_lossy(), "model": "Opus 5.5",
        }),
        usage(20),
    ] {
        send(&mut session, &line);
    }
    Ok(session)
}

fn send(s: &mut Session, v: &Value) {
    if let Some(stdin) = s.stdin.as_mut()
        && (writeln!(stdin, "{v}").is_err() || stdin.flush().is_err())
    {
        s.stdin = None;
    }
}

/// The `n`th event of the trickle: tool calls opening and closing, a turn's end now and then.
fn event(n: u64) -> Value {
    let (name, ev) = match n % 10 {
        0 => ("Stop", json!({})),
        k if k % 2 == 1 => ("PreToolUse", json!({ "tool_name": "Read" })),
        _ => ("PostToolUse", json!({ "tool_name": "Read" })),
    };
    json!({ "type": "event", "name": name, "ev": ev })
}

/// A usage line whose readings the rate pool takes: windows that reset within their length.
fn usage(percent: u64) -> Value {
    let now = (gamebar::now_ms() / 1000) as i64;
    json!({ "type": "usage", "usage": {
        "context": { "window": 1_000_000, "percent": percent, "tokens": percent * 10_000 },
        "rateLimits": [
            { "kind": "five_hour", "percentUsed": percent / 2, "resetsAt": iso(now + 7200) },
            { "kind": "seven_day", "percentUsed": percent / 4, "resetsAt": iso(now + 3 * 86_400) },
        ],
        "cost": { "usd": percent as f64 / 10.0 },
    }})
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

/// Whether the account's shared rate file in the sandbox holds a five-hour reading.
fn shared_file_holds_readings(sandbox: &Path) -> bool {
    let Ok(dir) = std::fs::read_dir(sandbox.join("rt")) else {
        return false;
    };
    dir.filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("claude-game-bar-ratelimits-") && name.ends_with(".json")
        })
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .any(|v| v["pool"]["five_hour"]["used_percentage"].is_number())
}

fn wait_exit(child: &mut Child, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// MiB in `bytes`.
fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// The largest of `xs`, or None when there are none.
fn max(xs: impl Iterator<Item = f64>) -> Option<f64> {
    xs.fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))))
}

/// The mean of `xs`, or None when there are none.
fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

/// The CPU share of one core between the first and the last sample, in percent; None with fewer
/// than two samples, since one sample spans no time.
fn cpu_percent(samples: &[Sample]) -> Option<f64> {
    let (a, b) = (samples.first()?, samples.last()?);
    let span = b.at.duration_since(a.at).as_secs_f64();
    (span > 0.0).then(|| (b.cpu - a.cpu) / span * 100.0)
}

/// The largest sum over the processes of one sampling round's `value`, in MiB: the memory they
/// held together at one time, not the sum of peaks each reached at another.
fn peak_of_sums(sessions: &[Session], value: impl Fn(&Sample) -> u64) -> Option<f64> {
    let mut sums = std::collections::BTreeMap::<u64, u64>::new();
    for s in sessions {
        for sample in &s.samples {
            *sums.entry(sample.round).or_default() += value(sample);
        }
    }
    max(sums.into_values().map(mib))
}

/// The lines of a debug report that say how long frames and their parts took.
fn of_frames(report: &str) -> Vec<&str> {
    let lines = report.lines().skip_while(|line| *line != "a frame").skip(1);
    let lines = lines.take_while(|line| line.starts_with(' '));
    lines.map(str::trim).collect()
}

fn summary(i: usize, s: &Session, ended: bool) -> Value {
    let report = s.reply.lock().unwrap();
    let rss: Vec<f64> = s.samples.iter().map(|x| mib(x.rss)).collect();
    let private: Vec<f64> = s.samples.iter().map(|x| mib(x.private)).collect();
    json!({
        "session": i,
        "pid": s.child.id(),
        "cpu_percent": cpu_percent(&s.samples).map(round1),
        "rss_first_mib": rss.first().copied().map(round1),
        "rss_last_mib": rss.last().copied().map(round1),
        "rss_mean_mib": mean(&rss).map(round1),
        "rss_peak_mib": max(rss.iter().copied()).map(round1),
        "private_mean_mib": mean(&private).map(round1),
        "private_peak_mib": max(private.iter().copied()).map(round1),
        "frames": s.frames.load(Ordering::Relaxed),
        "keepalives": s.keepalives.load(Ordering::Relaxed),
        "warnings_notices_errors": s.complaints.load(Ordering::Relaxed),
        "exited_on_stdin_close": ended,
        "samples": s.samples.len(),
        "frame": of_frames(report.as_deref().unwrap_or_default()),
    })
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn markdown(r: &Value) -> String {
    let mut s = format!(
        "## Bar arm: {} sessions, {} s, skin {}, {} on {}, Git Bash count {}\n\n| session | CPU % of one core | RSS first MiB | RSS last MiB | RSS mean MiB | RSS peak MiB | private mean MiB | private peak MiB | frames | keepalives | warnings | exited |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        r["sessions"],
        r["secs"],
        r["skin"].as_str().unwrap_or_default(),
        r["os"].as_str().unwrap_or_default(),
        r["arch"].as_str().unwrap_or_default(),
        if r["bash_count"] == true { "on" } else { "off" }
    );
    for p in r["processes"].as_array().into_iter().flatten() {
        s += &format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            p["session"],
            p["cpu_percent"],
            p["rss_first_mib"],
            p["rss_last_mib"],
            p["rss_mean_mib"],
            p["rss_peak_mib"],
            p["private_mean_mib"],
            p["private_peak_mib"],
            p["frames"],
            p["keepalives"],
            p["warnings_notices_errors"],
            p["exited_on_stdin_close"]
        );
    }
    let t = &r["total"];
    s += &format!(
        "| total | {} | | | {} | {} | | {} | | | | |\n\nTotal peaks are the largest sum over one sampling round. The shared rate file held the readings: {}\n",
        t["cpu_percent"],
        t["rss_mean_mib"],
        t["rss_peak_mib"],
        t["private_peak_mib"],
        r["shared_file_holds_readings"]
    );
    for p in r["processes"].as_array().into_iter().flatten() {
        s += &format!("\nA frame of session {}:\n\n", p["session"]);
        for line in p["frame"].as_array().into_iter().flatten() {
            s += &format!("- {}\n", line.as_str().unwrap_or_default());
        }
    }
    s
}

/// The process's CPU time in seconds, its resident memory and its private memory in bytes.
#[cfg(windows)]
fn sample_process(child: &Child) -> Option<(f64, u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetProcessTimes;

    let h = child.as_raw_handle();
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: `h` is the child's live process handle; the four out values are plain structs.
    let ok = unsafe { GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    let t = |f: FILETIME| {
        ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) as f64 / 1e7
    };
    // SAFETY: zeroed is a valid PROCESS_MEMORY_COUNTERS_EX; the call fills it.
    let mut mem: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: `mem` is a buffer of `size` bytes; the call takes the extended counters by the
    // basic type's pointer and the size it is told.
    let filled = unsafe {
        K32GetProcessMemoryInfo(h, (&raw mut mem).cast::<PROCESS_MEMORY_COUNTERS>(), size)
    };
    if filled == 0 {
        return None;
    }
    Some((
        t(kernel) + t(user),
        mem.WorkingSetSize as u64,
        mem.PrivateUsage as u64,
    ))
}

/// The process's CPU time in seconds, its resident memory and its private memory (resident less
/// the pages it shares) in bytes, from `/proc`.
#[cfg(unix)]
fn sample_process(child: &Child) -> Option<(f64, u64, u64)> {
    let pid = child.id();
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let ticks = fields.get(11)?.parse::<f64>().ok()? + fields.get(12)?.parse::<f64>().ok()?;
    // SAFETY: sysconf has no preconditions.
    let (hz, page) = unsafe {
        (
            libc::sysconf(libc::_SC_CLK_TCK),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let mut pages = statm.split_whitespace().skip(1);
    let resident: u64 = pages.next()?.parse().ok()?;
    let shared: u64 = pages.next()?.parse().ok()?;
    let page = page.max(1) as u64;
    Some((
        ticks / hz.max(1) as f64,
        resident * page,
        resident.saturating_sub(shared) * page,
    ))
}
