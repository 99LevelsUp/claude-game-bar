//! `claude-game-bar daemon`: one resident process per install that serves every session's frames
//! over the install's endpoint and owns the state the sessions share.
//!
//! The daemon binds the endpoint of its install and runtime directory ([`crate::ipc`]), which
//! admits only processes of its own user, and answers each request ([`protocol`]) with the
//! session's frame. Its threads:
//! - the accept loop, on the main thread: takes connections, and stops the daemon when its runtime
//!   directory (or, on Unix, its socket file) is gone or is no longer the one it bound, which it
//!   looks at about once a second;
//! - one thread per connection, with a 1 MiB stack and inside `catch_unwind`: reads the request,
//!   hands it to the render thread with the client's deadline, writes the answer in one write; for
//!   a stream ([`stream`]) it stays, hands the session over on each update and each whole second
//!   and writes the frames, while a second thread of the stream reads the client's updates;
//! - the render thread ([`render`]), with an 8 MiB stack: draws every session in turn through a
//!   [`crate::host::LiveHost`] and keeps each session's state ([`sessions`]);
//! - the reaper thread, on Windows unless `GAMEBAR_MSYS_REAP=0` or `GAMEBAR_INERT=1`: terminates
//!   stale statusLine wrappers every `GAMEBAR_REAP_TICK` ms (15 s), the first time one period after
//!   the start;
//! - an asset thread per package a render finds missing, unless `GAMEBAR_INERT=1`.
//!
//! It has no idle exit. It stops when its runtime directory or socket file goes away or is
//! replaced (a directory deleted and made again, where a new daemon may bind), and it
//! retires: a daemon placed in an install whose record names another version folder as current
//! answers the request in hand (or sends a stream's frame), closes every stream and exits. The
//! record is read after the answer is sent, at most once a second for all sessions together. At
//! its start it settles an install record a crashed switch left pending (not under
//! `GAMEBAR_INERT=1`). When another user holds the endpoint it leaves a note for the tick
//! ([`held_file`]) and exits. It runs at below-normal priority once it holds the endpoint.

pub mod protocol;
pub mod render;
pub mod sessions;
pub mod shared;
pub mod stream;

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use crate::ipc::pid_file;
pub use protocol::{
    Answer, PlacementInfo, RenderRequest, Request, Status, StreamFrame, StreamMessage, StreamOpen,
    StreamUpdate,
};
pub use shared::{Config, Exit, ReapFn, RenderFn, held_file, render_with_core, wall_clock};

use render::{Job, Renderer};
use shared::{Stopper, Verdict, write_held};

use crate::ipc::{self, Conn, Footing, Server};

/// The stack of the render thread. A skin's tree is walked recursively, and the default 2 MiB of
/// a spawned thread is not much above what a deep skin takes.
pub const THREAD_STACK: usize = 8 << 20;

/// The stack of a connection thread, which only reads a request and writes an answer.
pub const CLIENT_STACK: usize = 1 << 20;

/// How long a client gets to send its request and take its answer, here and in the probe daemon.
pub(crate) const CLIENT_DEADLINE: Duration = Duration::from_secs(2);

/// The part of a client's deadline kept back from its render, so the answer, a frame or the
/// error that the render ran out of time, still goes out before the client stops waiting.
const ANSWER_MARGIN: Duration = Duration::from_millis(250);

/// How long the accept loop waits for a client before it looks at the stop flag again.
const ACCEPT_WAKE: Duration = Duration::from_millis(250);

/// How often the accept loop looks for its runtime directory and socket file.
const GONE_EVERY: Duration = Duration::from_secs(1);

/// The most connections served at once; a client past it is closed unanswered. Streams count
/// against it, and at most [`stream::MAX_STREAMS`] are open, so one-shot requests keep the rest.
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
    if let Err(e) = crate::runtime_dir::ensure_runtime_dir(&config.runtime_dir) {
        return Exit::Failed(e.to_string());
    }
    let mut server = match bind(&config) {
        Ok(s) => s,
        Err(why) => return why,
    };
    let _ = ipc::write_pid(&config.runtime_dir, &config.install_id);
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
    match std::thread::Builder::new()
        .name("gamebar-render".into())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                Renderer::new(render_config).run(inbox, &render_stop);
            }));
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
    let shared = Arc::new(Shared::default());
    let mut next_look = Instant::now();
    while !stopper.stopping() {
        if Instant::now() >= next_look {
            if let Some(why) = gone(config, server) {
                stopper.stop(why);
                break;
            }
            next_look = Instant::now() + GONE_EVERY;
        }
        match server.accept(Some(ACCEPT_WAKE)) {
            Ok(Some(conn)) => {
                if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue;
                }
                serve_connection(conn, config, stopper, jobs, &active, &shared);
            }
            Ok(None) => {}
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Why the daemon must stop because something it stands on went away or was replaced: its runtime
/// directory, or on Unix its socket file. A directory deleted and made again, where a new daemon
/// may bind, is no longer this daemon's.
fn gone(config: &Config, server: &Server) -> Option<Exit> {
    if !config.runtime_dir.is_dir() {
        return Some(Exit::RuntimeDirGone);
    }
    match server.footing() {
        Footing::Same => None,
        _ if cfg!(unix) => Some(Exit::EndpointGone),
        _ => Some(Exit::RuntimeDirGone),
    }
}

/// What every connection thread shares besides the config: the install's superseded verdict and
/// how many streams are open.
#[derive(Default)]
struct Shared {
    verdict: Verdict,
    streams: AtomicUsize,
}

/// One more on a count for as long as it lives, also when its thread unwinds; holds how many
/// there were before it.
struct Slot<'a> {
    before: usize,
    count: &'a AtomicUsize,
}

impl<'a> Slot<'a> {
    fn take(count: &'a AtomicUsize) -> Slot<'a> {
        let before = count.fetch_add(1, Ordering::SeqCst);
        Slot { before, count }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one client on a thread of its own.
fn serve_connection(
    conn: Conn,
    config: &Arc<Config>,
    stopper: &Arc<Stopper>,
    jobs: &Sender<Job>,
    active: &Arc<AtomicUsize>,
    shared: &Arc<Shared>,
) {
    let (config, stopper, jobs) = (Arc::clone(config), Arc::clone(stopper), jobs.clone());
    let (active_here, shared) = (Arc::clone(active), Arc::clone(shared));
    active.fetch_add(1, Ordering::SeqCst);
    let started = std::thread::Builder::new()
        .name("gamebar-client".into())
        .stack_size(CLIENT_STACK)
        .spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                handle(conn, &config, &stopper, &jobs, &shared);
            }));
            active_here.fetch_sub(1, Ordering::SeqCst);
        });
    if started.is_err() {
        active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Reads one request, gets its answer and writes it back; retires the daemon after answering when
/// its install has moved on. A stream request instead holds the connection open
/// ([`stream::serve`]) while fewer than [`stream::MAX_STREAMS`] are.
fn handle(mut conn: Conn, config: &Config, stopper: &Stopper, jobs: &Sender<Job>, shared: &Shared) {
    let deadline = Instant::now() + CLIENT_DEADLINE;
    let Ok(bytes) = conn.recv(deadline) else {
        return;
    };
    let verdict = &shared.verdict;
    let answer = match Request::decode(&bytes) {
        Err(why) => Answer::Error(why),
        Ok(Request::Stream(open)) => {
            let slot = Slot::take(&shared.streams);
            if slot.before < stream::MAX_STREAMS {
                stream::serve(conn, open, config, stopper, jobs, verdict);
            } else {
                let full = StreamMessage::Error("too many streams are open".to_owned());
                let _ = conn.send(&full.encode(), deadline);
            }
            return;
        }
        Ok(request) => ask(request, jobs, deadline - ANSWER_MARGIN),
    };
    answer_then_retire(
        || {
            let _ = conn.send(&answer.encode(), deadline);
        },
        || verdict.at(Instant::now(), || config.superseded()),
        stopper,
    );
}

/// Sends the answer, and only then asks whether the install moved on, so no client waits for the
/// install record; retires the daemon when it did.
fn answer_then_retire(send: impl FnOnce(), superseded: impl FnOnce() -> bool, stopper: &Stopper) {
    send();
    if superseded() {
        stopper.stop(Exit::Retired);
    }
}

/// Hands `request` to the render thread and waits for its answer until `deadline`.
fn ask(request: Request, jobs: &Sender<Job>, deadline: Instant) -> Answer {
    let (reply, answer) = mpsc::channel();
    let job = match request {
        Request::Render(r) => Job::Render(r, reply, deadline),
        Request::Status => Job::Status(reply),
        Request::Stream(_) => {
            return Answer::Error("a stream is not a one-shot request".to_owned());
        }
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
            while stopper.sleep(every) {
                reap();
            }
        })
        .ok()
}

fn join_all(threads: Vec<JoinHandle<()>>) {
    for t in threads {
        let _ = t.join();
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
    let bytes = ipc::exchange(install_id, runtime_dir, &request.encode(), deadline)?;
    Answer::decode(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn the_answer_goes_out_before_the_record_is_read() {
        let stopper = Stopper::new(Arc::new(AtomicBool::new(false)));
        let steps = RefCell::new(Vec::new());
        answer_then_retire(
            || steps.borrow_mut().push("send"),
            || {
                steps.borrow_mut().push("read");
                true
            },
            &stopper,
        );
        assert_eq!(*steps.borrow(), ["send", "read"]);
        assert_eq!(stopper.why(), Exit::Retired);
    }
}
