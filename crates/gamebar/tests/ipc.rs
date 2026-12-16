//! The owner-only IPC, the detached daemon start, the probe tick's deadline and the reaper's
//! selection. Every test points the runtime directory at its own temp directory and uses its own
//! install id, so it never reaches a live daemon; every process a test starts is stopped by a
//! guard, also when an assertion fails. The probe daemon runs with the reaper off, so a test
//! never touches a process it did not start.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gamebar::ipc::{self, Server, UserId};
use gamebar::probe::{self, LIVE_HEADER, LOCAL_HEADER, TickOutcome};
use gamebar::reap::{self, ProcInfo};

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A fresh runtime directory (0700 on Unix) and install id, removed on drop.
struct Sandbox {
    dir: PathBuf,
    id: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let id = gamebar::identity::install_id(Path::new(&format!(
            "test-{tag}-{}-{n}-{nanos}",
            std::process::id()
        )));
        let dir = std::env::temp_dir().join(format!("gamebar-{id}"));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        Sandbox { dir, id }
    }

    /// The probe binary with this sandbox's runtime directory and install id, the reaper off.
    fn command(&self, mode: &str) -> Command {
        let mut c = Command::new(BIN);
        c.arg(mode)
            .env("GAMEBAR_RUNTIME_DIR", &self.dir)
            .env("GAMEBAR_INSTALL_ID", &self.id)
            .env("GAMEBAR_MSYS_REAP", "0")
            .env_remove("GAMEBAR_INERT");
        c
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // A daemon that just died may still hold its working directory for a moment.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Stops a daemon the test started, also when an assertion failed. Without a pid yet it waits a
/// while longer for the daemon's pid file, so a daemon that started late is stopped too.
struct DaemonGuard {
    pid: Option<u32>,
    pid_file: PathBuf,
    late_wait: Duration,
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let pid = self
            .pid
            .or_else(|| wait_for_pid(&self.pid_file, self.late_wait));
        if let Some(pid) = pid {
            let _ = reap::terminate(pid);
            for _ in 0..50 {
                if !reap::is_alive(pid) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn wait_for_pid(file: &Path, within: Duration) -> Option<u32> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Ok(text) = std::fs::read_to_string(file)
            && let Ok(pid) = text.trim().parse()
        {
            return Some(pid);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Runs the probe tick with a payload on stdin and reads both output pipes to their end; returns
/// stdout and how long it took until stdout reached its end, or `None` when stdout or stderr did
/// not reach its end within 10 s (a process still holds it). Never hangs.
fn run_tick(sb: &Sandbox, extra_env: &[(&str, &str)]) -> Option<(String, Duration)> {
    let mut cmd = sb.command("probe-tick");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let start = Instant::now();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(br#"{"session_id":"probe-test"}"#).unwrap();
    }
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        let _ = tx.send((out, start.elapsed()));
    });
    let (err_tx, err_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut err = String::new();
        let _ = stderr.read_to_string(&mut err);
        let _ = err_tx.send(());
    });
    let end = start + Duration::from_secs(10);
    let got = rx.recv_timeout(end.saturating_duration_since(Instant::now()));
    let err_closed = err_rx
        .recv_timeout(end.saturating_duration_since(Instant::now()))
        .is_ok();
    let _ = child.kill();
    let _ = child.wait();
    got.ok().filter(|_| err_closed)
}

#[test]
fn a_second_daemon_cannot_take_the_endpoint() {
    let sb = Sandbox::new("first");
    let _first = Server::bind(&sb.id, &sb.dir).unwrap();
    let second = Server::bind(&sb.id, &sb.dir)
        .err()
        .expect("second bind must fail");
    assert_eq!(second.kind(), io::ErrorKind::AddrInUse);
}

#[test]
fn the_endpoint_comes_free_when_its_daemon_is_gone() {
    let sb = Sandbox::new("free");
    drop(Server::bind(&sb.id, &sb.dir).unwrap());
    Server::bind(&sb.id, &sb.dir).unwrap();
}

#[test]
fn a_redirected_runtime_dir_gets_its_own_endpoint() {
    let a = Sandbox::new("redirect");
    let b = Sandbox::new("redirect");
    let _server = Server::bind(&a.id, &a.dir).unwrap();
    // Same install id, other runtime directory: no daemon there.
    let err = ipc::connect(&a.id, &b.dir, Instant::now() + Duration::from_millis(200))
        .err()
        .expect("must not reach the other directory's daemon");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[test]
fn round_trip_over_the_endpoint() {
    let sb = Sandbox::new("roundtrip");
    let mut server = Server::bind(&sb.id, &sb.dir).unwrap();
    let handle = std::thread::spawn(move || {
        let mut conn = server
            .accept(Some(Duration::from_secs(5)))
            .unwrap()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let msg = conn.recv(deadline).unwrap();
        conn.send(&[msg.as_slice(), b" back"].concat(), deadline)
            .unwrap();
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut conn = ipc::connect(&sb.id, &sb.dir, deadline).unwrap();
    conn.send(b"there", deadline).unwrap();
    assert_eq!(conn.recv(deadline).unwrap(), b"there back");
    handle.join().unwrap();
}

/// No other user can be created here, so this checks the access list the pipe carries: the
/// current user owns it and is the only one allowed in, with the rights spelled out one by one.
#[cfg(windows)]
#[test]
fn the_pipe_admits_only_its_owner() {
    use gamebar::ipc::windows::OWNER_ACCESS;
    let sb = Sandbox::new("dacl");
    let server = Server::bind(&sb.id, &sb.dir).unwrap();
    let me = ipc::current_user().unwrap();
    let access = server.access().unwrap();
    assert_eq!(access.owner, me);
    assert_eq!(access.entries.len(), 1, "{:?}", access.entries);
    let entry = &access.entries[0];
    assert!(entry.allowed);
    assert_eq!(entry.user, me);
    assert_eq!(entry.mask, OWNER_ACCESS);
    // No generic rights: GENERIC_ALL, GENERIC_EXECUTE, GENERIC_WRITE, GENERIC_READ.
    assert_eq!(entry.mask & 0xF000_0000, 0);
}

/// No other user can be created here, so this checks the permission bits: the socket is 0600
/// inside a 0700 directory of this user.
#[cfg(unix)]
#[test]
fn the_socket_admits_only_its_owner() {
    use std::os::unix::fs::MetadataExt;
    let sb = Sandbox::new("perms");
    let _server = Server::bind(&sb.id, &sb.dir).unwrap();
    let sock = ipc::endpoint_path(&sb.id, &sb.dir);
    assert_eq!(std::fs::metadata(&sock).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(&sb.dir).unwrap().mode() & 0o777, 0o700);
}

#[cfg(unix)]
#[test]
fn a_runtime_dir_others_can_enter_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new("opendir");
    std::fs::set_permissions(&sb.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = Server::bind(&sb.id, &sb.dir).err().expect("must refuse");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}

#[cfg(unix)]
#[test]
fn a_stale_socket_file_is_replaced_after_a_refused_connect() {
    let sb = Sandbox::new("stale");
    let sock = ipc::endpoint_path(&sb.id, &sb.dir);
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    assert!(sock.exists());
    let _server = Server::bind(&sb.id, &sb.dir).unwrap();
}

#[test]
fn a_server_of_another_user_is_refused() {
    let me = ipc::current_user().unwrap();
    #[cfg(windows)]
    let other = UserId(vec![1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]); // S-1-5-18, LocalSystem
    #[cfg(unix)]
    let other = {
        let mut uid = [0u8; 4];
        uid.copy_from_slice(&me.0);
        UserId(
            u32::from_le_bytes(uid)
                .wrapping_add(1)
                .to_le_bytes()
                .to_vec(),
        )
    };
    assert_ne!(me, other);
    let err = ipc::check_peer(&me, &other).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    ipc::check_peer(&me, &me.clone()).unwrap();
}

/// Both ends of a real connection refuse a peer that does not run as the user they expect. No
/// second user exists here, so each end is told to expect another user instead.
#[test]
fn both_ends_refuse_a_peer_of_another_user() {
    let other = UserId(vec![9, 9, 9, 9]);
    let deadline = Instant::now() + Duration::from_secs(5);

    let sb = Sandbox::new("refuse-client");
    let mut server = Server::bind_expecting(&sb.id, &sb.dir, other.clone()).unwrap();
    let accepted = std::thread::spawn(move || {
        server
            .accept(Some(Duration::from_secs(5)))
            .map(|conn| conn.is_some())
    });
    let client = ipc::connect(&sb.id, &sb.dir, deadline).unwrap();
    let err = accepted.join().unwrap().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    drop(client);

    let sb = Sandbox::new("refuse-server");
    let mut server = Server::bind(&sb.id, &sb.dir).unwrap();
    let served = std::thread::spawn(move || {
        let _ = server.accept(Some(Duration::from_secs(5)));
    });
    let err = ipc::connect_expecting(&sb.id, &sb.dir, deadline, &other)
        .err()
        .expect("the daemon must be refused");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    served.join().unwrap();
}

/// A daemon that has stopped accepting, its listen backlog full: a connect still ends by its
/// deadline instead of waiting for room in the backlog.
#[cfg(target_os = "linux")]
#[test]
fn a_full_backlog_leaves_the_connect_by_its_deadline() {
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixListener;

    let sb = Sandbox::new("backlog");
    let path = sb
        .dir
        .join(format!("{}.sock", ipc::endpoint_name(&sb.id, &sb.dir)));
    let listener = UnixListener::bind(&path).unwrap();
    // SAFETY: plain call on a listening socket; it shrinks the backlog to one pending client.
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    let mut held = Vec::new();
    for _ in 0..64 {
        let started = Instant::now();
        match ipc::connect(&sb.id, &sb.dir, started + Duration::from_millis(200)) {
            Ok(conn) => held.push(conn),
            Err(e) => {
                assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{e}");
                assert!(started.elapsed() < Duration::from_secs(1));
                return;
            }
        }
    }
    panic!("the backlog never filled");
}

/// A daemon that accepts and never answers: the tick still ends by its deadline with its own
/// frame, and starts nothing.
#[test]
fn a_stalled_daemon_leaves_the_tick_within_its_deadline() {
    let sb = Sandbox::new("stall");
    let mut server = Server::bind(&sb.id, &sb.dir).unwrap();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let conn = server.accept(Some(Duration::from_secs(5))).unwrap();
        let _ = done_rx.recv_timeout(Duration::from_secs(10));
        drop(conn);
    });
    let start = Instant::now();
    let deadline = start + probe::DEADLINE;
    let mut out = Vec::new();
    let outcome = probe::tick(b"{}", &sb.dir, &sb.id, deadline, &mut out).unwrap();
    let took = start.elapsed();
    let _ = done_tx.send(());
    holder.join().unwrap();
    assert_eq!(outcome, TickOutcome::Unanswered);
    assert!(String::from_utf8(out).unwrap().starts_with(LOCAL_HEADER));
    assert!(
        took < probe::DEADLINE + Duration::from_millis(250),
        "took {took:?}"
    );
    assert!(!probe::claim_file(&sb.dir, &sb.id).exists());
}

/// The same through the binary, as Claude Code runs it.
#[test]
fn a_stalled_daemon_leaves_the_tick_process_exiting_early() {
    let sb = Sandbox::new("stallbin");
    let mut server = Server::bind(&sb.id, &sb.dir).unwrap();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let conn = server.accept(Some(Duration::from_secs(10))).unwrap();
        let _ = done_rx.recv_timeout(Duration::from_secs(15));
        drop(conn);
    });
    let run = run_tick(&sb, &[]);
    let _ = done_tx.send(());
    holder.join().unwrap();
    let (out, took) = run.expect("the tick's output must reach its end");
    assert!(out.starts_with(LOCAL_HEADER), "{out:?}");
    assert!(took < Duration::from_secs(3), "took {took:?}");
}

/// The tick finds no daemon, prints its own frame, starts one detached and exits; its caller sees
/// the end of the tick's output at once, and the daemon keeps running after the tick is gone and
/// answers the next tick.
#[test]
fn a_detached_daemon_outlives_the_tick_without_holding_its_output() {
    let sb = Sandbox::new("detach");
    let first = run_tick(&sb, &[]);
    let pid_file = probe::pid_file(&sb.dir, &sb.id);
    let pid = wait_for_pid(&pid_file, Duration::from_secs(10));
    let _guard = DaemonGuard {
        pid,
        pid_file,
        late_wait: Duration::from_secs(20),
    };
    let (out, took) = first.expect("the daemon must not hold the tick's stdout or stderr");
    assert!(out.starts_with(LOCAL_HEADER), "{out:?}");
    assert!(took < Duration::from_secs(3), "end of output took {took:?}");
    let pid = pid.expect("the tick must start a daemon");
    assert!(reap::is_alive(pid), "the daemon must outlive the tick");
    // The daemon runs below normal priority, so on a busy machine (tests run in parallel) it may
    // miss a tick's deadline; it must answer one of the next few.
    let mut answered = false;
    for _ in 0..10 {
        let (out, took) = run_tick(&sb, &[]).expect("a later tick's output must end");
        assert!(took < Duration::from_secs(3), "took {took:?}");
        if out.starts_with(LIVE_HEADER) {
            answered = true;
            break;
        }
        assert!(out.starts_with(LOCAL_HEADER), "{out:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(answered, "the daemon never answered a tick");
    assert!(reap::is_alive(pid));
}

#[test]
fn an_inert_tick_starts_no_daemon() {
    let sb = Sandbox::new("inert");
    let (out, _) = run_tick(&sb, &[("GAMEBAR_INERT", "1")]).expect("the tick's output must end");
    assert!(out.starts_with(LOCAL_HEADER), "{out:?}");
    let pid_file = probe::pid_file(&sb.dir, &sb.id);
    let pid = wait_for_pid(&pid_file, Duration::from_secs(1));
    let _guard = DaemonGuard {
        pid,
        pid_file,
        late_wait: Duration::ZERO,
    };
    assert_eq!(pid, None);
    assert!(!probe::claim_file(&sb.dir, &sb.id).exists());
}

/// The reaper considers only shells that run as the user it expects: a shell this test starts
/// is a candidate for the current user and not for another one. Nothing is terminated by the
/// reaper; the test stops its own child.
#[cfg(windows)]
#[test]
fn the_reaper_considers_only_shells_of_its_own_user() {
    let sb = Sandbox::new("own-shell");
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let shell = sb.dir.join("sh.exe");
    std::fs::copy(Path::new(&system_root).join(r"System32\PING.EXE"), &shell).unwrap();
    let mut child = Command::new(&shell)
        .args(["-n", "30", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let me = ipc::current_user().unwrap();
    let local_system = UserId(vec![1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]);
    let mine = reap::shells_of(&me).iter().any(|p| p.pid == pid);
    let foreign = reap::shells_of(&local_system).iter().any(|p| p.pid == pid);
    let _ = child.kill();
    let _ = child.wait();
    assert!(mine, "a shell of this user must be a candidate");
    assert!(!foreign, "a shell must not be a candidate for another user");
}

fn proc(pid: u32, name: &str, cmdline: Option<&str>, age_secs: u64) -> ProcInfo {
    ProcInfo {
        pid,
        name: name.to_string(),
        cmdline: cmdline.map(str::to_string),
        age: Duration::from_secs(age_secs),
    }
}

#[test]
fn the_reaper_selects_only_stale_statusline_wrappers() {
    let git_bash = r#""C:\Program Files\Git\bin\bash.exe" -c "#;
    let procs = vec![
        // Stale wrappers of the 4.0 binary in a tick mode: selected.
        proc(
            10,
            "bash.exe",
            Some(&format!(
                r#"{git_bash}"D:/x/claude-game-bar.exe probe-tick""#
            )),
            30,
        ),
        proc(
            11,
            "sh.exe",
            Some("/usr/bin/sh -c 'C:/x/claude-game-bar probe-tick'"),
            11,
        ),
        proc(
            12,
            "BASH.EXE",
            Some(r#"bash -c "D:/x/CLAUDE-GAME-BAR.EXE tick""#),
            10,
        ),
        // A quoted path with a space, its quotes escaped as Windows passes a `bash -c` argument.
        proc(
            15,
            "bash.exe",
            Some(r#"bash -c "\"C:/Users/A B/x/claude-game-bar.exe\" tick""#),
            20,
        ),
        // 3.x's statusLine wrappers: selected while 4.0 still forwards from 3.x.
        proc(
            13,
            "bash.exe",
            Some(r#"bash -c "GAMEBAR_ROOT_HASH=abc; f="C:/p/src/gamebar-client.sh"; . "$f"""#),
            20,
        ),
        proc(
            14,
            "bash.exe",
            Some(r#"bash -c "node C:/p/src/statusline.js""#),
            20,
        ),
        // Fresh wrapper: left alone.
        proc(
            20,
            "bash.exe",
            Some(&format!(
                r#"{git_bash}"D:/x/claude-game-bar.exe probe-tick""#
            )),
            2,
        ),
        // Unrelated shells: left alone.
        proc(21, "bash.exe", Some(r#"bash -c "git status""#), 600),
        proc(
            22,
            "bash.exe",
            Some(r#"bash -c "D:/x/claude-game-bar.exe hook PreToolUse""#),
            600,
        ),
        proc(
            23,
            "bash.exe",
            Some(r#"bash -c "D:/x/my-claude-game-bar.exe probe-tick""#),
            600,
        ),
        proc(
            24,
            "bash.exe",
            Some(r#"bash -c "D:/x/claude-game-bar.exe probe-ticker""#),
            600,
        ),
        proc(
            29,
            "bash.exe",
            Some(r#"bash -c "\"C:/Users/A B/x/claude-game-bar.exe\" hook Stop""#),
            600,
        ),
        // Unreadable command line: left alone.
        proc(25, "bash.exe", None, 600),
        // Not a shell: left alone.
        proc(
            26,
            "claude-game-bar.exe",
            Some("claude-game-bar.exe probe-tick"),
            600,
        ),
        proc(27, "node.exe", Some("node C:/p/src/statusline.js"), 600),
        // This process: left alone.
        proc(
            28,
            "bash.exe",
            Some(r#"bash -c "claude-game-bar probe-tick""#),
            600,
        ),
    ];
    let mut picked = reap::select_stale(&procs, reap::DEFAULT_MIN_AGE, 28);
    picked.sort_unstable();
    assert_eq!(picked, vec![10, 11, 12, 13, 14, 15]);
}

/// A server that cannot read what it stands on could not tell it replaced later, so it does not
/// bind. (On Unix the bind makes its directory, so a missing one is not a case there.)
#[cfg(windows)]
#[test]
fn a_server_whose_directory_cannot_be_read_does_not_bind() {
    let sb = Sandbox::new("unread");
    let missing = sb.dir.join("missing");
    let refused = Server::bind(&sb.id, &missing)
        .err()
        .expect("the bind succeeded");
    assert_eq!(refused.kind(), io::ErrorKind::NotFound);
}
