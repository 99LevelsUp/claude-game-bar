//! `cargo xtask spawn-loop`: starts the binary named in a file every few milliseconds, each start
//! on its own thread so a slow start never delays the next one, and counts every start that failed
//! or printed something other than the binary's version line. The file is read again before every
//! start, so replacing its content while the loop runs stands in for a settings switch to a new
//! version folder.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::args::Args;

const HELP: &str = "usage: cargo xtask spawn-loop --exe-from <file> [--every-ms 10] [--secs 120]
  --exe-from  a text file whose first line is the binary's path; read before every start
  --every-ms  milliseconds between starts (default 10)
  --secs      how long the loop runs (default 120)";

/// One start: the path it used, how long it took, and why it failed.
struct Outcome {
    path: String,
    took: Duration,
    failure: Option<String>,
}

fn start_once(file: PathBuf) -> Outcome {
    let t0 = Instant::now();
    let path = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| t.lines().next().map(|l| l.trim().to_string()))
        .unwrap_or_default();
    let failure = match Command::new(&path)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Err(e) => Some(format!("start failed: {e}")),
        Ok(o) => {
            let out = String::from_utf8_lossy(&o.stdout);
            (!(o.status.success() && out.starts_with("claude-game-bar ")))
                .then(|| format!("{}, stdout {:?}", o.status, out.trim_end()))
        }
    };
    Outcome {
        path,
        took: t0.elapsed(),
        failure,
    }
}

pub fn run(argv: &[String]) -> Result<ExitCode, String> {
    let args = Args::parse(argv, &["exe-from", "every-ms", "secs"])?;
    if args.help {
        println!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    let file = PathBuf::from(args.str("exe-from").ok_or("--exe-from is required")?);
    let every = Duration::from_millis(args.num("every-ms", 10u64)?.max(1));
    let total = Duration::from_secs(args.num("secs", 120u64)?);

    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let mut next = start;
    let mut launched = 0u64;
    while start.elapsed() < total {
        let tx = tx.clone();
        let file = file.clone();
        std::thread::spawn(move || {
            let _ = tx.send(start_once(file));
        });
        launched += 1;
        next += every;
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    drop(tx);

    let mut per_path: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut slowest = Duration::ZERO;
    for o in rx {
        let entry = per_path.entry(o.path.clone()).or_default();
        entry.0 += 1;
        slowest = slowest.max(o.took);
        if let Some(why) = o.failure {
            entry.1 += 1;
            if failures.len() < 20 {
                failures.push(format!("{}: {why}", o.path));
            }
        }
    }
    let failed: u64 = per_path.values().map(|v| v.1).sum();
    println!(
        "{launched} starts over {:.1} s (one every {} ms), {failed} failed, slowest {} ms",
        total.as_secs_f64(),
        every.as_millis(),
        slowest.as_millis()
    );
    for (path, (n, f)) in &per_path {
        println!("  {n:>7} starts, {f:>5} failed: {path}");
    }
    for f in &failures {
        println!("  failure: {f}");
    }
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
