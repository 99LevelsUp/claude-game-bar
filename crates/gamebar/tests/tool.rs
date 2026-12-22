//! The commands the bar runs: bounded in time and output, and ended with every process they
//! started. This test binary stands in for the tools.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use gamebar::tool::{Ran, TIMEOUT, ToolCommand};

const FAKE: &str = "GAMEBAR_TEST_FAKE_TOOL";
const PIDS: &str = "GAMEBAR_TEST_FAKE_PIDS";

/// This test binary run as `name`, one of the fakes below.
fn fake(name: &str, pids: &Path) -> ToolCommand {
    ToolCommand {
        program: std::env::current_exe().unwrap(),
        prefix: [name, "--exact", "--nocapture", "--quiet", "--"]
            .map(String::from)
            .to_vec(),
        env: vec![
            (FAKE.to_owned(), name.to_owned()),
            (PIDS.to_owned(), pids.to_string_lossy().into_owned()),
        ],
    }
}

fn plays(name: &str) -> bool {
    std::env::var(FAKE).is_ok_and(|f| f == name)
}

fn note_pid(pid: u32) {
    let dir = PathBuf::from(std::env::var(PIDS).unwrap());
    std::fs::write(dir.join(pid.to_string()), "").unwrap();
}

/// Prints far more than is kept, then sleeps far past the timeout. Run on its own, it does nothing.
#[test]
fn fake_floods() {
    if !plays("fake_floods") {
        return;
    }
    let line = "x".repeat(1023) + "\n";
    let mut out = std::io::stdout().lock();
    for _ in 0..3 * 1024 {
        if out.write_all(line.as_bytes()).is_err() {
            break;
        }
    }
    std::thread::sleep(Duration::from_secs(30));
}

/// Sleeps far past the timeout. Run on its own, it does nothing.
#[test]
fn fake_sleeps() {
    if plays("fake_sleeps") {
        note_pid(std::process::id());
        std::thread::sleep(Duration::from_secs(30));
    }
}

/// Runs [`fake_sleeps`] as its own child, sharing its output, and waits for it, as the `git` on a
/// Windows PATH does. Run on its own, it does nothing.
#[test]
fn fake_launches() {
    if !plays("fake_launches") {
        return;
    }
    let _ = start_sleeper().wait();
}

fn start_sleeper() -> std::process::Child {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["fake_sleeps", "--exact", "--nocapture", "--"])
        .env(FAKE, "fake_sleeps")
        .spawn()
        .unwrap();
    note_pid(child.id());
    child
}

/// Starts [`fake_sleeps`], sharing its output, and succeeds without waiting for it. Run on its own,
/// it does nothing.
#[test]
fn fake_leaves_a_child() {
    if plays("fake_leaves_a_child") {
        drop(start_sleeper());
    }
}

fn pids(dir: &Path) -> Vec<u32> {
    let names = std::fs::read_dir(dir).unwrap();
    names
        .map(|e| e.unwrap().file_name().to_string_lossy().parse().unwrap())
        .collect()
}

#[test]
fn more_output_than_is_kept_fails_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let tool = fake("fake_floods", dir.path());
    // On a loaded machine it may not have written that much in time.
    let mut runs = (0..10).map(|_| tool.run(&[], None, &AtomicBool::new(false)));
    assert_eq!(runs.find(|r| *r != Ran::TimedOut), Some(Ran::TooLong));
}

#[test]
fn a_missing_tool_is_told_from_one_that_fails() {
    let none = ToolCommand {
        program: "gamebar-no-such-tool".into(),
        prefix: Vec::new(),
        env: Vec::new(),
    };
    let ran = none.run(&["x"], None, &AtomicBool::new(false));
    assert_eq!(ran, Ran::Missing);
    let failing = ToolCommand {
        program: std::env::current_exe().unwrap(),
        ..none
    };
    let ran = failing.run(&["--no-such-option"], None, &AtomicBool::new(false));
    assert_eq!(ran, Ran::Failed);
}

#[test]
fn a_command_that_is_done_leaves_no_process_behind() {
    let dir = tempfile::tempdir().unwrap();
    let tool = fake("fake_leaves_a_child", dir.path());
    // On a loaded machine it may not be done in time.
    let mut runs = (0..10).map(|_| tool.run(&[], None, &AtomicBool::new(false)));
    let ran = runs.find(|r| *r != Ran::TimedOut);
    assert!(matches!(ran, Some(Ran::Done(_))), "{ran:?}");
    assert!(!pids(dir.path()).is_empty());
    all_end(dir.path());
}

/// Waits for every process noted in `dir` to end.
fn all_end(dir: &Path) {
    let started = pids(dir);
    let end = Instant::now() + Duration::from_secs(3);
    while started.iter().any(|p| gamebar::procs::is_alive(*p)) {
        assert!(Instant::now() < end, "one of {started:?} still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_command_that_runs_out_of_time_ends_with_every_process_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let tool = fake("fake_launches", dir.path());
    // On a loaded machine the launcher may not reach its child in time.
    for _ in 0..10 {
        let started = Instant::now();
        let ran = tool.run(&[], None, &AtomicBool::new(false));
        assert_eq!(ran, Ran::TimedOut);
        assert!(started.elapsed() < TIMEOUT * 3, "{:?}", started.elapsed());
        if !pids(dir.path()).is_empty() {
            break;
        }
    }
    let started = pids(dir.path());
    assert!(!started.is_empty(), "the launcher never started its child");
    all_end(dir.path());
}

#[test]
fn a_command_ends_as_soon_as_it_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let ran = fake("fake_sleeps", dir.path()).run(&[], None, &AtomicBool::new(true));
    assert_eq!(ran, Ran::Stopped);
    assert!(started.elapsed() < TIMEOUT * 3, "{:?}", started.elapsed());
}
