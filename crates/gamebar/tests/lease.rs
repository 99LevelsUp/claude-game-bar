//! Shared measurements: one session measures, the others read. A session here is a
//! [`SharedSources`] of its own over one runtime directory, as each bar process has; the lock is
//! the operating system's and tells two of them apart in one process as in two.

use std::cell::Cell;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use gamebar::bar::shared::{News, SharedSources, Tools, Wants};
use gamebar::bar::wall_clock;
use gamebar::lease::{self, Measured, Reading, Taken};
use gamebar::lock::FileLock;
use gamebar::tool::ToolCommand;
use gamebar_core::metrics::catalogue::Source;

/// The least time between two measurements here.
const WINDOW: Duration = Duration::from_millis(400);

/// Long enough for a command that ran out of its second on a loaded machine to be tried again.
const PATIENCE: Duration = Duration::from_secs(25);

fn tools() -> Tools {
    Tools {
        git: ToolCommand::git(),
        gh: None,
        count_bash: None,
        git_ttl: WINDOW,
        msys_ttl: WINDOW,
        clock: wall_clock,
    }
}

fn temp() -> tempfile::TempDir {
    let mut b = tempfile::Builder::new();
    b.prefix("gamebar-lease-test-").tempdir().unwrap()
}

/// The next reading of `source` that did not fail and for which `pred` holds.
fn next(s: &SharedSources, source: Source, pred: impl Fn(&Reading) -> bool) -> Option<Reading> {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        let of = |n: &News| is_measured(n, source) && n.reading.failures == 0 && pred(&n.reading);
        if let Some(n) = s.take().into_iter().find(of) {
            return Some(n.reading);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn is_measured(n: &News, source: Source) -> bool {
    n.source == source && n.reading.tried > 0.0
}

fn reading(tried: f64) -> Reading {
    Reading {
        at: tried,
        value: json!("old"),
        tried,
        failures: 0,
        every: 4.0,
    }
}

/// One value taken for `file` at `now`, asked for every `every` seconds.
fn take(file: &Path, every: f64, now: f64, measure: impl FnOnce() -> Measured) -> Taken {
    let due = |r: &Reading| now >= r.tried + every;
    lease::take(Some(file), None, every, || now, due, measure)
}

fn value(v: &str) -> impl FnOnce() -> Measured {
    let v = json!(v);
    move || Measured::Value(v)
}

#[test]
fn a_reading_serves_until_it_is_due_for_whoever_asks() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    let Taken::Reading(first) = take(&file, 4.0, 100.0, value("a")) else {
        panic!("not measured");
    };
    assert_eq!((first.at, first.every), (100.0, 4.0));
    let never = || panic!("measured again");
    assert_eq!(
        take(&file, 10.0, 103.0, never),
        Taken::Reading(first.clone())
    );
    // Due for the one that asks every 4 s, not for the one that asks every 10 s.
    assert_eq!(take(&file, 10.0, 105.0, never), Taken::Reading(first));
    let Taken::Reading(second) = take(&file, 4.0, 105.0, value("b")) else {
        panic!("not measured");
    };
    assert_eq!((second.value, second.at), (json!("b"), 105.0));
    // The faster one is gone: the slower one measures at its own pace.
    take(&file, 10.0, 115.0, value("c"));
    assert_eq!(lease::read(&file).unwrap().every, 10.0);
}

#[test]
fn whoever_finds_the_lock_held_goes_on_with_the_last_reading() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    let lock = dir.path().join("gamebar_shared_x.v1.json.lock");
    let held = FileLock::acquire(&lock, Duration::ZERO).unwrap();
    let never = || panic!("measured under another's lock");
    assert_eq!(take(&file, 4.0, 100.0, never), Taken::Busy(None));
    drop(held);
    let Taken::Reading(last) = take(&file, 4.0, 100.0, value("a")) else {
        panic!("not measured");
    };
    let _held = FileLock::acquire(&lock, Duration::ZERO).unwrap();
    let started = Instant::now();
    assert_eq!(take(&file, 4.0, 200.0, never), Taken::Busy(Some(last)));
    assert!(started.elapsed() < Duration::from_millis(200), "it waited");
}

#[test]
fn a_failure_keeps_the_value_and_is_counted_for_everyone() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    take(&file, 4.0, 100.0, value("a"));
    for (now, failures) in [(104.0, 1), (108.0, 2)] {
        take(&file, 4.0, now, || Measured::Failed);
        let r = lease::read(&file).unwrap();
        assert_eq!((r.at, r.tried, r.failures), (100.0, now, failures));
        assert_eq!(r.value, "a");
    }
    take(&file, 4.0, 112.0, value("b"));
    assert_eq!(lease::read(&file).unwrap().failures, 0);
}

#[test]
fn a_damaged_file_and_a_missing_directory_count_as_no_reading() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    for text in [
        "",
        "{",
        "[]",
        "{\"v\":2,\"at\":1}",
        "{\"v\":1,\"at\":\"x\"}",
    ] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(lease::read(&file), None, "{text}");
    }
    assert!(matches!(
        take(&file, 4.0, 100.0, value("a")),
        Taken::Reading(_)
    ));
    // Without a directory to share through, the reading is the session's own.
    let own = reading(100.0);
    let measured = Cell::new(0);
    let mine = |now: f64| {
        let due = |r: &Reading| now >= r.tried + 4.0;
        lease::take(
            None,
            Some(&own),
            4.0,
            || now,
            due,
            || {
                measured.set(measured.get() + 1);
                Measured::Value(json!("new"))
            },
        )
    };
    assert_eq!(mine(103.0), Taken::Reading(own.clone()));
    assert!(matches!(mine(104.0), Taken::Reading(r) if r.value == "new"));
    assert_eq!(measured.get(), 1);
}

#[test]
fn where_no_lock_can_be_had_a_session_measures_for_itself() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    std::fs::create_dir(dir.path().join("gamebar_shared_x.v1.json.lock")).unwrap();
    let Taken::Reading(mine) = take(&file, 4.0, 100.0, value("a")) else {
        panic!("not measured");
    };
    assert_eq!(mine.value, "a");
    assert!(!file.exists(), "shared without the lock");
    keeps_its_own(&file, &mine);
    // Nor is anything lost where there is no directory.
    keeps_its_own(&lease::file(&dir.path().join("gone"), "x"), &mine);
}

/// A failure where nothing can be shared keeps what the session has.
fn keeps_its_own(file: &Path, mine: &Reading) {
    let (now, due) = (|| 104.0, |r: &Reading| r.tried < 104.0);
    let taken = lease::take(Some(file), Some(mine), 4.0, now, due, || Measured::Failed);
    let failed = Reading {
        tried: 104.0,
        failures: 1,
        ..mine.clone()
    };
    assert_eq!(taken, Taken::Reading(failed));
}

#[test]
fn a_reading_from_before_the_clock_was_set_back_gives_way_to_the_shared_one() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    let Taken::Reading(shared) = take(&file, 4.0, 801.0, value("a")) else {
        panic!("not measured");
    };
    let old = reading(1000.0);
    let due = |r: &Reading| r.tried > 802.0 + 60.0;
    let never = || panic!("measured again");
    let taken = lease::take(Some(&file), Some(&old), 4.0, || 802.0, due, never);
    assert_eq!(taken, Taken::Reading(shared));
}

const HOLD: &str = "GAMEBAR_TEST_HOLD_LEASE";

/// Measures for a minute under the lease, as the process the next test kills. Run on its own, it
/// does nothing.
#[test]
fn holder_measures() {
    let Ok(dir) = std::env::var(HOLD) else {
        return;
    };
    let dir = PathBuf::from(dir);
    take(&lease::file(&dir, "x"), 4.0, 100.0, || {
        std::fs::write(dir.join("measuring"), "").unwrap();
        std::thread::sleep(Duration::from_secs(60));
        Measured::Failed
    });
}

#[test]
fn a_holder_killed_while_measuring_does_not_keep_the_next_one_out() {
    let dir = temp();
    let file = lease::file(dir.path(), "x");
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args(["holder_measures", "--exact"])
        .env(HOLD, dir.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !dir.path().join("measuring").exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    let meanwhile = take(&file, 4.0, 200.0, value("a"));
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(meanwhile, Taken::Busy(None));
    // The system releases a dead process's lock at once, but not before `wait` returns everywhere.
    let end = Instant::now() + Duration::from_secs(5);
    while !matches!(take(&file, 4.0, 200.0, value("a")), Taken::Reading(_)) {
        assert!(Instant::now() < end, "still locked");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_file_nobody_wrote_for_a_day_goes_with_its_lock() {
    let dir = temp();
    let hours = |n: u64| SystemTime::now() - Duration::from_secs(n * 3600);
    let put = |name: &str, at| {
        let f = File::create(dir.path().join(name)).unwrap();
        f.set_modified(at).unwrap();
    };
    put("gamebar_shared_old.json", hours(25));
    put("gamebar_shared_old.json.lock", hours(25));
    put("gamebar_shared_used.json", hours(1));
    // A lock is opened, never written: it is as old as its first use.
    put("gamebar_shared_used.json.lock", hours(100));
    put("gamebar_shared_left.json.7.tmp", hours(25));
    put("gamebar_shared_alone.json.lock", hours(25));
    put("gamebar_shared_busy.json", hours(25));
    put("another.json", hours(100));
    // One being measured right now stays.
    let busy = dir.path().join("gamebar_shared_busy.json.lock");
    let _busy = FileLock::acquire(&busy, Duration::ZERO).unwrap();
    lease::sweep(dir.path());
    let names = std::fs::read_dir(dir.path()).unwrap();
    let mut left: Vec<_> = names
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    let want = [
        "another.json",
        "gamebar_shared_busy.json",
        "gamebar_shared_busy.json.lock",
        "gamebar_shared_used.json",
        "gamebar_shared_used.json.lock",
    ];
    assert_eq!(left, want);
}

static COUNTS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn three_sessions_count_the_shells_once_per_window() {
    let dir = temp();
    let mut sessions: Vec<SharedSources> = (0..3)
        .map(|_| {
            SharedSources::start(Tools {
                count_bash: Some(|| Some(COUNTS.fetch_add(1, Ordering::SeqCst))),
                ..tools()
            })
        })
        .collect();
    let wants = |bash| Wants {
        dir: Some(dir.path().to_path_buf()),
        bash,
        ..Wants::default()
    };
    for s in &mut sessions {
        s.want(wants(None));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(COUNTS.load(Ordering::SeqCst), 0, "counted for nobody");

    let started = Instant::now();
    for s in &mut sessions {
        s.want(wants(Some(0.1))); // more often than the window allows
    }
    std::thread::sleep(WINDOW * 5);
    let counted = COUNTS.load(Ordering::SeqCst);
    let most = started.elapsed().as_millis() / WINDOW.as_millis() + 1;
    assert!(
        counted >= 2 && counted as u128 <= most,
        "{counted} of {most}"
    );
    // Each of them has what one of them counted.
    for s in &sessions {
        assert!(next(s, Source::GitBash, |r| r.value.is_number()).is_some());
    }

    for s in &mut sessions {
        s.want(wants(None));
    }
    std::thread::sleep(WINDOW);
    let ended = COUNTS.load(Ordering::SeqCst);
    std::thread::sleep(WINDOW * 2);
    assert_eq!(COUNTS.load(Ordering::SeqCst), ended, "counted for nobody");
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "init.defaultBranch=trunk",
            "-c",
            "core.autocrlf=false",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "git {args:?}");
}

/// A repository on `trunk` with one commit of a three-line file and a folder `sub`.
fn repo() -> tempfile::TempDir {
    let repo = temp();
    let path = repo.path();
    git(path, &["init", "-q"]);
    std::fs::create_dir(path.join("sub")).unwrap();
    std::fs::write(path.join("sub").join("a"), "1\n2\n3\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "one"]);
    repo
}

fn git_wants(dir: &Path, cwd: &Path) -> Wants {
    Wants {
        dir: Some(dir.to_path_buf()),
        cwd: cwd.to_string_lossy().into_owned(),
        git: Some(60.0),
        ..Wants::default()
    }
}

#[test]
fn one_measurement_of_git_serves_every_session_in_the_worktree() {
    let (dir, repo) = (temp(), repo());
    let sub = repo.path().join("sub");
    let mut first = SharedSources::start(tools());
    first.want(git_wants(dir.path(), repo.path()));
    let measured = next(&first, Source::Git, |_| true).expect("no reading");
    let clean = json!({ "branch": "trunk", "changed": 0, "added": 0, "removed": 0 });
    assert_eq!(measured.value, clean);
    let mut second = SharedSources::start(tools());
    second.want(git_wants(dir.path(), &sub));
    assert_eq!(next(&second, Source::Git, |_| true), Some(measured.clone()));

    // A session that moves within the worktree keeps the reading.
    first.want(git_wants(dir.path(), &sub));
    let moved = next(&first, Source::Git, |_| true).expect("the reading was lost");
    assert_eq!(moved, measured);

    // Lines staged and not staged count together, and a change is seen before the next minute.
    std::fs::write(repo.path().join("b"), "1\n2\n").unwrap();
    git(repo.path(), &["add", "b"]);
    std::fs::write(sub.join("a"), "1\n2\nthree\n").unwrap();
    first.changed();
    let after = next(&first, Source::Git, |r| r.value != clean).expect("the change was not seen");
    let changed = json!({ "branch": "trunk", "changed": 2, "added": 3, "removed": 1 });
    assert_eq!(after.value, changed);
    assert!(after.at >= measured.at + WINDOW.as_secs_f64(), "too early");
}

/// The next reading of `source` with failures.
fn next_failed(s: &SharedSources, source: Source) -> Reading {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        let of = |n: &News| is_measured(n, source) && n.reading.failures > 0;
        if let Some(n) = s.take().into_iter().find(of) {
            return n.reading;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("it did not fail");
}

#[test]
fn a_git_that_fails_keeps_the_last_reading() {
    let (dir, repo) = (temp(), repo());
    let mut s = SharedSources::start(tools());
    s.want(git_wants(dir.path(), repo.path()));
    let good = next(&s, Source::Git, |_| true).expect("no reading");
    std::fs::write(repo.path().join(".git").join("index"), "damaged").unwrap();
    s.changed();
    let failed = next_failed(&s, Source::Git);
    assert_eq!((failed.value, failed.at), (good.value, good.at));
}

#[test]
fn a_folder_left_and_come_back_to_has_its_reading_again() {
    let (dir, repo, other) = (temp(), repo(), temp());
    let mut s = SharedSources::start(tools());
    let here = git_wants(dir.path(), repo.path());
    s.want(here.clone());
    let first = next(&s, Source::Git, |_| true).expect("no reading");
    s.want(git_wants(dir.path(), other.path()));
    s.want(here);
    assert_eq!(
        next(&s, Source::Git, |r| r.value == first.value),
        Some(first)
    );
}

#[test]
fn commits_ahead_and_behind_are_counted_each_way() {
    let (dir, repo) = (temp(), repo());
    let commit = |name: &str| git(repo.path(), &["commit", "-q", "--allow-empty", "-m", name]);
    git(repo.path(), &["branch", "upstream"]);
    commit("mine");
    commit("mine too");
    git(repo.path(), &["checkout", "-q", "upstream"]);
    commit("theirs");
    git(repo.path(), &["checkout", "-q", "trunk"]);
    git(repo.path(), &["branch", "-q", "--set-upstream-to=upstream"]);
    let mut s = SharedSources::start(tools());
    s.want(git_wants(dir.path(), repo.path()));
    let r = next(&s, Source::Git, |_| true).expect("no reading");
    assert_eq!(
        (&r.value["ahead"], &r.value["behind"]),
        (&json!(2), &json!(1))
    );
}

#[test]
fn a_program_the_repository_names_is_not_run() {
    let (dir, repo) = (temp(), repo());
    let mark = dir.path().join("ran");
    let program = format!("touch '{}' #", mark.to_string_lossy().replace('\\', "/"));
    git(repo.path(), &["config", "core.fsmonitor", &program]);
    git(repo.path(), &["status"]);
    assert!(mark.exists(), "git itself does not run it");
    std::fs::remove_file(&mark).unwrap();
    let mut s = SharedSources::start(tools());
    s.want(git_wants(dir.path(), repo.path()));
    next(&s, Source::Git, |_| true).expect("no reading");
    assert!(!mark.exists(), "it ran");
}

#[test]
fn a_repository_without_a_commit_and_a_plain_folder_are_told_apart() {
    let (dir, fresh, plain) = (temp(), temp(), temp());
    git(fresh.path(), &["init", "-q"]);
    std::fs::write(fresh.path().join("a"), "1\n").unwrap();
    git(fresh.path(), &["add", "a"]);
    let mut s = SharedSources::start(tools());
    s.want(git_wants(dir.path(), fresh.path()));
    let r = next(&s, Source::Git, |_| true).expect("no reading");
    let staged = json!({ "branch": "trunk", "changed": 1, "added": 1, "removed": 0 });
    assert_eq!(r.value, staged);
    s.want(git_wants(dir.path(), plain.path()));
    let r = next(&s, Source::Git, |_| true).expect("no reading");
    assert_eq!(r.value, Value::Null);
}

/// A `gh` in `dir` that notes each call in `calls` and then runs `then`, a line of the system's
/// own shell.
fn fake_gh(dir: &Path, then: &str) -> ToolCommand {
    let (program, prefix) = if cfg!(windows) {
        let script = dir.join("gh.cmd");
        let calls = dir.join("calls");
        let text = format!("@echo x>>\"{}\"\r\n@{then}\r\n", calls.display());
        std::fs::write(&script, text).unwrap();
        (script, Vec::new())
    } else {
        let script = dir.join("gh.sh");
        let calls = dir.join("calls");
        std::fs::write(&script, format!("echo x >>'{}'\n{then}\n", calls.display())).unwrap();
        let script = script.to_string_lossy().into_owned();
        (PathBuf::from("/bin/sh"), vec![script])
    };
    ToolCommand {
        program,
        prefix,
        env: Vec::new(),
    }
}

fn missing_tool() -> ToolCommand {
    ToolCommand {
        program: "gamebar-no-such-tool".into(),
        prefix: Vec::new(),
        env: Vec::new(),
    }
}

/// A `gh` in `dir` that answers that the branch has a pull request in `state`.
fn answering_gh(dir: &Path, state: &str, is_draft: bool) -> ToolCommand {
    let answer = json!({ "data": { "viewer": { "login": "me" }, "repository": {
        "pullRequests": { "nodes": [
            { "state": state, "isDraft": is_draft, "isCrossRepository": false },
        ] },
    } } });
    let said = dir.join("answer.json");
    std::fs::write(&said, answer.to_string()).unwrap();
    let print = if cfg!(windows) { "type" } else { "cat" };
    fake_gh(dir, &format!("{print} \"{}\"", said.display()))
}

fn pr_wants(dir: &Path, repo: &Path) -> Wants {
    Wants {
        repo: Some(("git.example".into(), "o".into(), "n".into())),
        pr: Some(60.0),
        ..git_wants(dir, repo)
    }
}

#[test]
fn the_pull_request_is_asked_for_only_while_it_is_demanded() {
    let (dir, repo, bin) = (temp(), repo(), temp());
    let mut s = SharedSources::start(Tools {
        gh: Some(answering_gh(bin.path(), "OPEN", true)),
        ..tools()
    });
    s.want(Wants {
        pr: None,
        ..pr_wants(dir.path(), repo.path())
    });
    next(&s, Source::Git, |_| true).expect("no reading");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!bin.path().join("calls").exists(), "gh ran for nobody");
    s.want(pr_wants(dir.path(), repo.path()));
    let r = next(&s, Source::PullRequest, |_| true).expect("no reading");
    assert_eq!(r.value, "draft");
}

#[test]
fn a_gh_that_fails_is_a_failure_and_not_a_branch_without_a_pull_request() {
    let (repo, bin) = (repo(), temp());
    let fail = if cfg!(windows) { "exit /b 1" } else { "exit 1" };
    for then in [fail, "echo no answer"] {
        let dir = temp();
        let mut s = SharedSources::start(Tools {
            gh: Some(fake_gh(bin.path(), then)),
            ..tools()
        });
        s.want(pr_wants(dir.path(), repo.path()));
        assert_eq!(next_failed(&s, Source::PullRequest).at, 0.0, "{then}");
    }
}

#[test]
fn a_pull_request_goes_with_the_branch_git_no_longer_gives() {
    let (dir, repo, bin) = (temp(), repo(), temp());
    let mut s = SharedSources::start(Tools {
        gh: Some(answering_gh(bin.path(), "OPEN", false)),
        ..tools()
    });
    s.want(pr_wants(dir.path(), repo.path()));
    let open = next(&s, Source::PullRequest, |_| true).expect("no reading");
    assert_eq!(open.value, "open");
    std::fs::write(repo.path().join(".git").join("index"), "damaged").unwrap();
    s.changed();
    // What was asked by the branch is told gone, but not before git's second failure in a row.
    let end = Instant::now() + PATIENCE;
    let mut failures = 0;
    'told: loop {
        for n in s.take() {
            match n.source {
                Source::Git => failures = n.reading.failures,
                _ if n.reading.tried == 0.0 => break 'told,
                _ => {}
            }
        }
        assert!(Instant::now() < end, "still there");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(failures, 2);
}

const SLOW_GIT: &str = "GAMEBAR_TEST_SLOW_GIT";

/// Stands in for a git that takes a while for each command. Run on its own, it does nothing.
#[test]
fn fake_git_takes_a_while() {
    if let Ok(dir) = std::env::var(SLOW_GIT) {
        std::fs::write(Path::new(&dir).join("started"), "").unwrap();
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
fn a_change_while_git_runs_has_it_measured_again() {
    let (dir, folder) = (temp(), temp());
    let git = ToolCommand {
        program: std::env::current_exe().unwrap(),
        prefix: ["fake_git_takes_a_while", "--exact", "--quiet", "--"]
            .map(String::from)
            .to_vec(),
        env: vec![(
            SLOW_GIT.to_owned(),
            folder.path().to_string_lossy().into_owned(),
        )],
    };
    let mut s = SharedSources::start(Tools {
        git,
        // One that failed would be asked again soon and take git along.
        gh: Some(missing_tool()),
        ..tools()
    });
    s.want(pr_wants(dir.path(), folder.path()));
    let end = Instant::now() + PATIENCE;
    while !folder.path().join("started").exists() {
        assert!(Instant::now() < end, "git was not run");
        std::thread::sleep(Duration::from_millis(5));
    }
    s.changed();
    let first = next(&s, Source::Git, |_| true).expect("no reading");
    // By itself it would be measured a minute later.
    next(&s, Source::Git, |r| r.at > first.at).expect("the change was lost");
}

static FAILING: AtomicUsize = AtomicUsize::new(0);

#[test]
fn a_count_that_fails_keeps_the_last_one() {
    let dir = temp();
    let mut s = SharedSources::start(Tools {
        count_bash: Some(|| (FAILING.fetch_add(1, Ordering::SeqCst) == 0).then_some(3)),
        ..tools()
    });
    s.want(Wants {
        dir: Some(dir.path().to_path_buf()),
        bash: Some(0.1),
        ..Wants::default()
    });
    let failed = next_failed(&s, Source::GitBash);
    assert_eq!(failed.value, 3);
    // Held by how often this session has it measured, not by what it asked for.
    assert_eq!(failed.every, WINDOW.as_secs_f64());
}

#[test]
fn no_gh_and_a_hanging_one_leave_git_as_it_is() {
    let (repo, bin) = (repo(), temp());
    let sleep = if cfg!(windows) {
        "ping -n 20 127.0.0.1 >nul"
    } else {
        "sleep 20"
    };
    for (gh, failures) in [(missing_tool(), 0), (fake_gh(bin.path(), sleep), 1)] {
        let dir = temp();
        let mut s = SharedSources::start(Tools {
            gh: Some(gh),
            ..tools()
        });
        let started = Instant::now();
        s.want(pr_wants(dir.path(), repo.path()));
        // The two can come at once.
        let mut news = Vec::new();
        let (pr, git) = loop {
            let pr = news.iter().find(|n| is_measured(n, Source::PullRequest));
            let git = |n: &&News| is_measured(n, Source::Git) && n.reading.failures == 0;
            if let (Some(pr), Some(git)) = (pr, news.iter().find(git)) {
                break (&pr.reading, &git.reading);
            }
            assert!(started.elapsed() < PATIENCE, "no reading");
            std::thread::sleep(Duration::from_millis(10));
            news.extend(s.take());
        };
        assert_eq!(git.value["branch"], "trunk");
        assert_eq!((&pr.value, pr.failures), (&Value::Null, failures));
    }
}
