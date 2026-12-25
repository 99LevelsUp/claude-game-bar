//! The account's shared rate file under its writer's lock: processes that update it at once
//! lose no reading, a held lock delays a write instead of stalling a frame, and a killed holder
//! blocks nobody. Every test works in its own temporary directory, named by GAMEBAR_RATELIMITS,
//! and never touches the live pool.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar::host::LiveHost;
use gamebar::lock::FileLock;
use gamebar::rates_writer::RatesWriter;
use gamebar_core::json::parse;
use gamebar_core::metrics::ratelimits::{rate_health_value, sync_rate_limits};
use serde_json::{Value, json};

/// Turns [`rates_worker`] into a worker for another test's process: `<dir>|<sid>|<index>|<of>`.
const WORKER_VAR: &str = "GAMEBAR_TEST_RATES_WORKER";
/// Turns [`lock_holder`] into a holder of a lock file for another test's process.
const HOLDER_VAR: &str = "GAMEBAR_TEST_RATES_HOLDER";
/// Frames each worker draws.
const FRAMES: usize = 8;
const WORKERS: usize = 10;

fn shared_file(dir: &Path) -> PathBuf {
    dir.join("rt").join("shared.json")
}

/// A live host sandboxed in `dir`: its runtime and user directories, the shared file, no
/// Claude Code configuration and no outside effects.
fn host<'s>(dir: &Path, rates: &'s RatesWriter) -> LiveHost<'s> {
    let env: HashMap<String, String> = [
        ("GAMEBAR_RUNTIME_DIR", dir.join("rt")),
        ("GAMEBAR_USER_DIR", dir.join("user")),
        ("GAMEBAR_RATELIMITS", shared_file(dir)),
        ("CLAUDE_CONFIG_DIR", dir.join("cfg")),
        ("GAMEBAR_INERT", PathBuf::from("1")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
    .collect();
    LiveHost::new(Arc::new(env.clone()), env).with_rates(rates)
}

/// One render's rate limits, as the metrics make them: the merged rate limits and the headroom.
fn frame(dir: &Path, rates: &RatesWriter, sid: &str, mine: &Value) -> (Value, Option<f64>) {
    let mut h = host(dir, rates);
    let (merged, rates) = sync_rate_limits(&mut h, mine, sid).unwrap();
    let data = json!({ "rate_limits": merged.clone() });
    let headroom = rate_health_value(&mut h, &data, Some(rates)).unwrap();
    (merged, headroom)
}

fn now_s() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        .floor()
}

/// The `k`-th reading of the workers' sequence: each one is a newer window than the one before,
/// so the pool keeps the highest whatever order the processes write in.
fn reading(base: f64, k: usize) -> Value {
    let k = k as f64;
    json!({
        "five_hour": { "used_percentage": k, "resets_at": base + 3600.0 + 61.0 * k },
        "seven_day": { "used_percentage": k / 2.0, "resets_at": base + 3.0 * 86400.0 + 61.0 * k },
    })
}

/// The `k`-th reading inside one window. A session without an id does not say when it saw a reading,
/// and then the highest of a window wins, whatever order the processes write in.
fn reading_in_one_window(base: f64, k: usize) -> Value {
    let mut r = reading(base, k);
    r["five_hour"]["resets_at"] = json!(base + 3600.0);
    r["seven_day"]["resets_at"] = json!(base + 3.0 * 86400.0);
    r
}

fn read(dir: &Path) -> Value {
    parse(&std::fs::read_to_string(shared_file(dir)).unwrap()).unwrap()
}

fn pct(v: &Value, k: &str) -> Option<f64> {
    v[k]["used_percentage"].as_f64()
}

fn sandbox() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("gamebar-")
        .tempdir()
        .unwrap();
    std::fs::create_dir_all(dir.path().join("rt")).unwrap();
    dir
}

fn spawn_self(test: &str, var: &str, value: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--test-threads=1"])
        .env(var, value)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// Waits for the line a spawned test writes when it is ready, after the harness's own text.
fn wait_for(child: &mut Child, word: &str) {
    let out = child.stdout.take().unwrap();
    for line in BufReader::new(out).lines() {
        if line.unwrap().trim_end().ends_with(word) {
            return;
        }
    }
    panic!("the child exited before it said {word}");
}

/// Says `word` on the process's own stdout: the test harness captures `println!`.
fn say(word: &str) {
    let mut out = io::stdout();
    out.write_all(format!("{word}\n").as_bytes()).unwrap();
    out.flush().unwrap();
}

/// Processes that update one new file at once, each drawing its share of the readings: named
/// sessions, or ones without an id. The file they leave.
fn update_at_once(dir: &Path, named: bool) -> Value {
    let base = now_s();
    let mut workers: Vec<Child> = (0..WORKERS)
        .map(|j| {
            let sid = if named {
                format!("w{j}")
            } else {
                String::new()
            };
            let arg = format!("{}|{sid}|{j}|{base}", dir.display());
            spawn_self("rates_worker", WORKER_VAR, &arg)
        })
        .collect();
    for w in &mut workers {
        assert!(w.wait().unwrap().success(), "a worker failed");
    }
    read(dir)
}

#[test]
fn processes_updating_at_once_lose_no_climb() {
    let dir = sandbox();
    // From the first reading, which is 0, on.
    let rates = RatesWriter::new();
    frame(dir.path(), &rates, "", &reading_in_one_window(now_s(), 0));
    assert!(eventually(|| shared_file(dir.path()).exists()));
    let start = read(dir.path())["health"].clone();

    let file = update_at_once(dir.path(), false);
    let top = (WORKERS * FRAMES) as f64;
    let health = &file["health"];
    assert_eq!(health["p5"].as_f64(), Some(top));
    // One pass in order climbs from 0 to the top, each step counted once.
    let climbed = |k: &str| health[k].as_f64().unwrap() - start[k].as_f64().unwrap();
    assert_eq!((climbed("sum5"), climbed("sum7")), (top, top / 2.0));
}

#[test]
fn processes_updating_at_once_lose_no_reading() {
    let dir = sandbox();
    let file = update_at_once(dir.path(), true);
    let top = (WORKERS * FRAMES) as f64;
    let pool = &file["pool"];
    assert_eq!(pct(pool, "five_hour"), Some(top), "the highest reading");
    assert_eq!(pct(pool, "seven_day"), Some(top / 2.0));
    let sessions = pool["sessions"].as_object().unwrap();
    assert_eq!(sessions.len(), WORKERS, "every session's readings");
    let mut last: Vec<f64> = sessions
        .iter()
        .map(|(_, s)| pct(s, "five_hour").unwrap())
        .collect();
    last.sort_by(f64::total_cmp);
    let want: Vec<f64> = (0..WORKERS)
        .map(|j| ((FRAMES - 1) * WORKERS + j + 1) as f64)
        .collect();
    assert_eq!(last, want, "each session's last reading");
    let health = &file["health"];
    assert_eq!(health["p5"].as_f64(), Some(top));
    // Each reading is of a new window, so none of the climbs counts: the sums are as they start.
    assert_eq!(health["sum5"].as_f64(), Some(6.0));
    assert_eq!(health["sum7"].as_f64(), Some(1.0));
}

/// A worker for [`update_at_once`]: does nothing unless a test starts it, then draws its frames, each with the next reading of its share of the sequence.
#[test]
fn rates_worker() {
    let Some(arg) = std::env::var_os(WORKER_VAR) else {
        return;
    };
    let arg = arg.to_string_lossy().into_owned();
    let parts: Vec<&str> = arg.split('|').collect();
    let (dir, sid) = (Path::new(parts[0]), parts[1]);
    let j: usize = parts[2].parse().unwrap();
    let base: f64 = parts[3].parse().unwrap();
    let rates = RatesWriter::new();
    let nth = if sid.is_empty() {
        reading_in_one_window
    } else {
        reading
    };
    for i in 0..FRAMES {
        // Each reading is drawn once and never again: only the writer brings it to the file.
        frame(dir, &rates, sid, &nth(base, i * WORKERS + j + 1));
        std::thread::sleep(Duration::from_millis(5));
    }
    let last = ((FRAMES - 1) * WORKERS + j + 1) as f64;
    assert!(
        eventually(|| pooled(dir, last)),
        "{sid}: {last} never landed"
    );
}

fn eventually(mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

/// Does the shared file hold a session whose last 5-hour reading is `k`, or pool one that high?
fn pooled(dir: &Path, k: f64) -> bool {
    let Ok(text) = std::fs::read_to_string(shared_file(dir)) else {
        return false;
    };
    let Some(file) = parse(&text) else {
        return false;
    };
    let sessions = file["pool"]["sessions"].as_object();
    match sessions.filter(|s| !s.is_empty()) {
        Some(s) => s.iter().any(|(_, r)| pct(r, "five_hour") == Some(k)),
        None => pct(&file["pool"], "five_hour") >= Some(k),
    }
}

#[test]
fn a_held_lock_delays_the_write_and_the_frame_draws_the_merge() {
    let dir = sandbox();
    let file = shared_file(dir.path());
    let mine = reading(now_s(), 7);
    let lock = FileLock::acquire(
        &dir.path().join("rt").join("shared.json.lock"),
        Duration::ZERO,
    )
    .unwrap();

    let rates = RatesWriter::new();
    let (merged, headroom) = frame(dir.path(), &rates, "A", &mine);
    assert_eq!(pct(&merged, "five_hour"), Some(7.0));
    assert_eq!(headroom, Some(93.0));
    assert!(!file.exists(), "nothing is written");

    // The session stays idle: the reading lands all the same.
    drop(lock);
    assert!(eventually(|| file.exists()));
    assert_eq!(pct(&read(dir.path())["pool"], "five_hour"), Some(7.0));
}

#[test]
fn a_killed_holder_does_not_block_the_next_write() {
    let dir = sandbox();
    let lock = dir.path().join("rt").join("shared.json.lock");
    let mut holder = spawn_self("lock_holder", HOLDER_VAR, &lock.to_string_lossy());
    wait_for(&mut holder, "held");
    holder.kill().unwrap();
    holder.wait().unwrap();

    let rates = RatesWriter::new();
    frame(dir.path(), &rates, "A", &reading(now_s(), 3));
    assert!(eventually(|| shared_file(dir.path()).exists()));
    assert_eq!(pct(&read(dir.path())["pool"], "five_hour"), Some(3.0));
}

/// A lock holder for [`a_killed_holder_does_not_block_the_next_write`]: does nothing unless that
/// test starts it, then takes the lock, says so and waits to be killed.
#[test]
fn lock_holder() {
    let Some(path) = std::env::var_os(HOLDER_VAR) else {
        return;
    };
    let _held = FileLock::acquire(Path::new(&path), Duration::ZERO).unwrap();
    say("held");
    std::thread::sleep(Duration::from_secs(60));
}
