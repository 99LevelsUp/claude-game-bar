//! `claude-game-bar daemon`: one resident process per install that serves every session's frames
//! over the install's endpoint and owns the state the sessions share.
//!
//! The daemon binds the endpoint of its install and runtime directory ([`crate::ipc`]), which
//! admits only processes of its own user, and answers each request ([`protocol`]) with the
//! session's frame. Its threads:
//! - the accept loop, on the main thread: takes connections, and stops the daemon when its runtime
//!   directory (or, on Unix, its socket file) is gone;
//! - one thread per connection, with an 8 MiB stack and inside `catch_unwind`: reads the request,
//!   hands it to the render thread, writes the answer in one write;
//! - the render thread ([`render`]), with an 8 MiB stack: draws every session in turn through a
//!   [`crate::host::LiveHost`] and keeps each session's state ([`sessions`]);
//! - the reaper thread, on Windows unless `GAMEBAR_MSYS_REAP=0` or `GAMEBAR_INERT=1`: terminates
//!   stale statusLine wrappers every `GAMEBAR_REAP_TICK` ms (15 s), the first time one period after
//!   the start;
//! - an asset thread per package a render finds missing, unless `GAMEBAR_INERT=1`.
//!
//! It has no idle exit. It stops when its runtime directory or socket file goes away, and it
//! retires: a daemon placed in an install whose record names another version folder as current
//! answers the request in hand and exits. At its start it settles an install record a crashed
//! switch left pending (not under `GAMEBAR_INERT=1`). When another user holds the endpoint it
//! leaves a note for the tick ([`held_file`]) and exits. It runs at below-normal priority once
//! it holds the endpoint.

pub mod protocol;
pub mod render;
pub mod sessions;
pub mod shared;

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use protocol::{Answer, RenderRequest, Request, Status};
pub use shared::{Config, Exit, ReapFn, RenderFn, held_file, pid_file, render_with_core};

use render::{Job, Renderer};
use shared::{Stopper, write_held};

use crate::ipc::{self, Conn, Server};

/// The stack of the connection threads and the render thread. A skin's tree is walked
/// recursively, and the default 2 MiB of a spawned thread is not much above what a deep skin
/// takes.
pub const THREAD_STACK: usize = 8 << 20;

/// How long a client gets to send its request and take its answer.
const CLIENT_DEADLINE: Duration = Duration::from_secs(2);

/// How long the accept loop waits for a client before it looks at its directory again.
const ACCEPT_WAKE: Duration = Duration::from_millis(250);

/// The most connections served at once; a client past it is closed unanswered.
const MAX_CONNECTIONS: usize = 64;

/// `claude-game-bar daemon`.
pub fn run() -> ExitCode {
    let config = match Config::from_process() {
        Ok(c) => c,
        Err(_) => return ExitCode::FAILURE,
    };
    match serve(config) {
        Exit::HeldByOtherUser | Exit::Failed(_) => ExitCode::FAILURE,
        _ => ExitCode::SUCCESS,
    }
}

/// Takes the endpoint of `config`'s install as `config.user`. When the bind fails because another
/// user holds the endpoint, the note for the tick is written and the answer is
/// [`Exit::HeldByOtherUser`]; when a daemon of this user holds it, [`Exit::AlreadyRunning`].
/// A successful bind removes a note an earlier daemon left.
pub fn bind(config: &Config) -> Result<Server, Exit> {
    let (id, dir) = (&config.install_id, &config.runtime_dir);
    let held = held_file(dir, id);
    match Server::bind_expecting(id, dir, config.user.clone()) {
        Ok(server) => {
            let _ = std::fs::remove_file(&held);
            Ok(server)
        }
        Err(e) if is_taken(&e) && ipc::held_by_other_user(id, dir, &config.user) => {
            let _ = write_held(&held);
            Err(Exit::HeldByOtherUser)
        }
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => Err(Exit::AlreadyRunning),
        Err(e) => Err(Exit::Failed(e.to_string())),
    }
}

/// A bind error that can mean someone else holds the endpoint.
fn is_taken(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
    )
}

/// Runs the daemon of `config` until it stops; returns why.
pub fn serve(config: Config) -> Exit {
    if let Err(e) = ensure_dir(&config.runtime_dir) {
        return Exit::Failed(e.to_string());
    }
    let mut server = match bind(&config) {
        Ok(s) => s,
        Err(why) => return why,
    };
    let _ = crate::assets::write_atomic(
        &pid_file(&config.runtime_dir, &config.install_id),
        &std::process::id().to_string(),
    );
    // Lowered once the endpoint and pid file exist: on a busy machine a below-normal process can
    // wait seconds for its first time slice.
    let _ = crate::spawn::lower_priority();
    if !config.inert
        && let Some(placed) = &config.placed
    {
        let _ = crate::install::reconcile(&placed.install_dir);
    }

    let config = Arc::new(config);
    let stopper = Arc::new(Stopper::new(Arc::clone(&config.stop)));
    let (jobs, inbox) = mpsc::channel::<Job>();
    let mut threads = Vec::new();
    let (render_config, render_stop) = (Arc::clone(&config), Arc::clone(&stopper));
    // The renderer is made on its own thread: its script host cannot move between threads.
    match std::thread::Builder::new()
        .name("gamebar-render".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                Renderer::new(render_config).run(inbox, &render_stop);
            }));
            // A daemon that cannot render must not keep the endpoint from a successor.
            if !render_stop.stopping() {
                render_stop.stop(Exit::Failed("the render thread ended".to_owned()));
            }
        }) {
        Ok(t) => threads.push(t),
        Err(e) => return Exit::Failed(e.to_string()),
    }
    if config.reap_enabled
        && let Some(t) = start_reaper(&config, &stopper)
    {
        threads.push(t);
    }

    accept_loop(&mut server, &config, &stopper, &jobs);
    stopper.stop(Exit::Stopped);
    drop(jobs);
    join_all(threads);
    stopper.why()
}

/// Accepts clients until the daemon stops, and stops it when its directory or socket goes.
fn accept_loop(
    server: &mut Server,
    config: &Arc<Config>,
    stopper: &Arc<Stopper>,
    jobs: &Sender<Job>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stopper.stopping() {
        if let Some(why) = gone(config) {
            stopper.stop(why);
            break;
        }
        match server.accept(Some(ACCEPT_WAKE)) {
            Ok(Some(conn)) => {
                if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue;
                }
                serve_connection(conn, config, stopper, jobs, &active);
            }
            Ok(None) => {}
            // A client of another user: its connection is closed already.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Why the daemon must stop because something it stands on went away: its runtime directory, or
/// on Unix its socket file.
fn gone(config: &Config) -> Option<Exit> {
    if !config.runtime_dir.is_dir() {
        return Some(Exit::RuntimeDirGone);
    }
    #[cfg(unix)]
    {
        let socket = ipc::endpoint_path(&config.install_id, &config.runtime_dir);
        if std::fs::symlink_metadata(socket).is_err() {
            return Some(Exit::EndpointGone);
        }
    }
    None
}

/// Serves one client on a thread of its own.
fn serve_connection(
    conn: Conn,
    config: &Arc<Config>,
    stopper: &Arc<Stopper>,
    jobs: &Sender<Job>,
    active: &Arc<AtomicUsize>,
) {
    let (config, stopper, jobs) = (Arc::clone(config), Arc::clone(stopper), jobs.clone());
    let active_here = Arc::clone(active);
    active.fetch_add(1, Ordering::SeqCst);
    // A thread that cannot start drops the connection with it, which closes it.
    let started = std::thread::Builder::new()
        .name("gamebar-client".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                handle(conn, &config, &stopper, &jobs);
            }));
            active_here.fetch_sub(1, Ordering::SeqCst);
        });
    if started.is_err() {
        active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Reads one request, gets its answer and writes it back; retires the daemon after answering when
/// its install has moved on.
fn handle(mut conn: Conn, config: &Config, stopper: &Stopper, jobs: &Sender<Job>) {
    let deadline = Instant::now() + CLIENT_DEADLINE;
    let Ok(bytes) = conn.recv(deadline) else {
        return;
    };
    let answer = match Request::decode(&bytes) {
        Err(why) => Answer::Error(why),
        Ok(request) => ask(request, jobs, deadline),
    };
    let retire = config.superseded();
    let _ = conn.send(&answer.encode(), deadline);
    if retire {
        stopper.stop(Exit::Retired);
    }
}

/// Hands `request` to the render thread and waits for its answer until `deadline`.
fn ask(request: Request, jobs: &Sender<Job>, deadline: Instant) -> Answer {
    let (reply, answer) = mpsc::channel();
    let job = match request {
        Request::Render(r) => Job::Render(r, reply),
        Request::Status => Job::Status(reply),
    };
    if jobs.send(job).is_err() {
        return Answer::Error("the daemon is stopping".to_owned());
    }
    answer
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| Answer::Error("the render did not finish in time".to_owned()))
}

/// Starts the reaper thread: it runs the reaper once per period, the first time one period after
/// the start, until the daemon stops.
fn start_reaper(config: &Arc<Config>, stopper: &Arc<Stopper>) -> Option<JoinHandle<()>> {
    let (reap, every, stopper) = (
        Arc::clone(&config.reap),
        config.reap_every,
        Arc::clone(stopper),
    );
    std::thread::Builder::new()
        .name("gamebar-reaper".into())
        .spawn(move || {
            loop {
                if !wait(every, &stopper) {
                    return;
                }
                reap();
            }
        })
        .ok()
}

/// Waits `period`, looking at the stop flag in short steps; false once the daemon stops.
fn wait(period: Duration, stopper: &Stopper) -> bool {
    const STEP: Duration = Duration::from_millis(50);
    let start = Instant::now();
    loop {
        if stopper.stopping() {
            return false;
        }
        let left = period.saturating_sub(start.elapsed());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(STEP));
    }
}

fn join_all(threads: Vec<JoinHandle<()>>) {
    for t in threads {
        let _ = t.join();
    }
}

fn ensure_dir(dir: &std::path::Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        ipc::ensure_private_dir(dir)
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Sends `request` to the daemon of this install and runtime directory and reads its answer; for
/// tests and tools until the tick speaks the protocol.
pub fn request(
    install_id: &str,
    runtime_dir: &std::path::Path,
    request: &Request,
    deadline: Instant,
) -> io::Result<Answer> {
    let mut conn = ipc::connect(install_id, runtime_dir, deadline)?;
    conn.send(&request.encode(), deadline)?;
    let bytes = conn.recv(deadline)?;
    Answer::decode(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}
