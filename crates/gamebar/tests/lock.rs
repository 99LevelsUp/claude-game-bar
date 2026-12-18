//! The file lock: one holder of a lock file at a time, across processes, released when its holder
//! drops it or dies. Every test locks a file in its own temporary directory.

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gamebar::lock::FileLock;

/// The variable that turns [`hold_until_killed`] into a lock holder for another test's process.
const HOLD_VAR: &str = "GAMEBAR_TEST_HOLD_LOCK";

#[test]
fn a_second_acquire_waits_its_bound_and_then_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.lock");
    let held = FileLock::acquire(&path, Duration::ZERO).unwrap();

    let start = Instant::now();
    let err = FileLock::acquire(&path, Duration::from_millis(100)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut, "{err}");
    assert!(start.elapsed() >= Duration::from_millis(100));
    drop(held);
}

#[test]
fn an_acquire_after_the_holder_drops_the_lock_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.lock");
    drop(FileLock::acquire(&path, Duration::ZERO).unwrap());
    // Not at once: on Unix the lock belongs to the open file, and a child another test spawns in
    // this process holds a copy of it from its fork to its exec, so the release can come a moment
    // after the drop.
    FileLock::acquire(&path, Duration::from_secs(2)).unwrap();
}

#[test]
fn the_lock_file_stays_after_the_lock_is_released() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.lock");
    drop(FileLock::acquire(&path, Duration::ZERO).unwrap());
    assert!(path.is_file());
}

#[cfg(unix)]
#[test]
fn the_lock_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.lock");
    drop(FileLock::acquire(&path, Duration::ZERO).unwrap());
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn a_killed_holder_does_not_block_the_next_acquire() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.lock");

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hold_until_killed", "--test-threads=1"])
        .env(HOLD_VAR, &path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for_hold(child.stdout.take().unwrap());
    assert_eq!(
        FileLock::acquire(&path, Duration::ZERO).unwrap_err().kind(),
        io::ErrorKind::TimedOut,
        "the child should hold the lock"
    );

    child.kill().unwrap();
    child.wait().unwrap();
    FileLock::acquire(&path, Duration::from_secs(2)).unwrap();
}

/// A lock holder for [`a_killed_holder_does_not_block_the_next_acquire`]: does nothing unless that
/// test starts it with the lock path, then takes the lock, says so and waits to be killed.
#[test]
fn hold_until_killed() {
    let Some(path) = std::env::var_os(HOLD_VAR) else {
        return;
    };
    let _held = FileLock::acquire(Path::new(&path), Duration::ZERO).unwrap();
    // Written to the process's stdout itself: the test harness captures `println!`.
    let mut out = io::stdout();
    out.write_all(b"held\n").unwrap();
    out.flush().unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

fn wait_for_hold(stdout: std::process::ChildStdout) {
    for line in BufReader::new(stdout).lines() {
        // The harness prints the test's name on the same line first.
        if line.unwrap().trim_end().ends_with("held") {
            return;
        }
    }
    panic!("the lock holder exited before taking the lock");
}
