//! The frame stream: one connection, held open, on which a client sends a session's updates and
//! the daemon sends the session's frames ([`super::protocol`] has the messages).
//!
//! A stream has two threads. Its connection thread renders: it hands the session to the render
//! thread on each update and at each whole second of the daemon's clock, at most once per
//! [`MIN_GAP`] (10 a second) whether or not the frame changed, and writes a frame when the
//! frame's bytes or its size differ from the last one sent. Updates that land inside that gap
//! are drawn together once it has passed, so the
//! newest one is never left waiting for the next second. A reader thread, on a second handle of
//! the same connection, takes the client's messages while a frame is being written, so neither
//! side waits for the other.
//!
//! The stream has no deadline as a whole: it lasts as long as its client keeps it open. Each
//! message keeps one: a message must arrive whole within [`MESSAGE_DEADLINE`] of its length, and
//! a frame must be taken within it. A message that cannot be read gets an error and closes the
//! stream; nothing else is touched.
//!
//! While the stream is open its session is held, so it is never evicted; its time to live starts
//! when the stream closes. After each frame the daemon asks whether its install has moved on, as
//! it does after a one-shot answer, and retires when it has; every stream then closes.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use gamebar_core::dirs::sid_key;
use gamebar_core::js::{Value, parse_int};

use super::CLIENT_DEADLINE;
use super::protocol::{
    RenderRequest, StreamFrame, StreamMessage, StreamOpen, StreamUpdate, session_of,
};
use super::render::{Job, StreamJob, StreamOutcome};
use super::shared::{Config, Exit, Stopper, Verdict};
use crate::ipc::{Conn, MessageReader};

/// The most streams open at once; the connections past them are left to one-shot requests.
pub const MAX_STREAMS: usize = 32;

/// The least time between two frames of one stream: at most 10 a second.
pub const MIN_GAP: Duration = Duration::from_millis(100);

/// How long one message may take once it has started, either way.
pub const MESSAGE_DEADLINE: Duration = CLIENT_DEADLINE;

/// How often a stream's threads look at the daemon's stop flag and at each other while nothing
/// happens.
const WAKE: Duration = Duration::from_millis(250);

/// What the reader hands the connection thread.
enum Input {
    Update(StreamUpdate),
    /// A message that cannot be read, and why.
    Bad(String),
    /// The client went away.
    Closed,
}

/// What a stream draws: the session's payload and environment and the size of its surface.
struct Drawn {
    payload: String,
    env: HashMap<String, String>,
    cwd: Option<String>,
    columns: u32,
    rows: u32,
}

impl Drawn {
    fn apply(&mut self, u: StreamUpdate) {
        if let Some(p) = u.payload {
            self.payload = p;
        }
        if let Some(env) = u.env {
            self.env = env;
        }
        if let Some(cwd) = u.cwd {
            self.cwd = cwd;
        }
        if let Some(c) = u.columns {
            self.columns = c;
        }
        if let Some(r) = u.rows {
            self.rows = r;
        }
    }

    /// The session's key, as its renders key it.
    fn key(&self) -> String {
        let id = session_of(&self.payload).unwrap_or_default();
        sid_key(&Value::str(id))
    }

    /// The render request: the session's environment with its size set.
    fn request(&self) -> RenderRequest {
        RenderRequest {
            payload: self.payload.clone(),
            env: sized_env(&self.env, self.columns, self.rows),
            cwd: self.cwd.clone(),
        }
    }
}

/// `env` with the surface's size set: the render's width is `COLUMNS` minus `GAMEBAR_INDENT`,
/// so `COLUMNS` is the surface's columns and the indent 0; its row budget is the surface's rows,
/// or the session's own `GAMEBAR_MAX_ROWS` when that is lower (the render reads no older name).
pub fn sized_env(
    env: &HashMap<String, String>,
    columns: u32,
    rows: u32,
) -> HashMap<String, String> {
    let own = env
        .get("GAMEBAR_MAX_ROWS")
        .map(|v| parse_int(v))
        .filter(|n| *n > 0.0 && *n < f64::from(rows));
    let budget = own.map_or(rows, |n| n as u32);
    let mut env = env.clone();
    env.insert("COLUMNS".to_owned(), columns.to_string());
    env.insert("GAMEBAR_INDENT".to_owned(), "0".to_owned());
    env.insert("GAMEBAR_MAX_ROWS".to_owned(), budget.to_string());
    env
}

/// Keeps a session held for as long as the stream draws it, and moves the hold when the payload
/// names another session.
struct Hold<'a> {
    jobs: &'a Sender<Job>,
    key: String,
}

impl<'a> Hold<'a> {
    fn new(jobs: &'a Sender<Job>, key: String) -> Hold<'a> {
        let _ = jobs.send(Job::Hold(key.clone()));
        Hold { jobs, key }
    }

    fn move_to(&mut self, key: String) {
        if key != self.key {
            let _ = self.jobs.send(Job::Hold(key.clone()));
            let old = std::mem::replace(&mut self.key, key);
            let _ = self.jobs.send(Job::Release(old));
        }
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        let _ = self.jobs.send(Job::Release(std::mem::take(&mut self.key)));
    }
}

/// Sets a flag when dropped, also when the thread that holds it unwinds.
struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Serves the stream `open` on `conn` until the client closes it, a message cannot be read or
/// written, or the daemon stops.
pub(super) fn serve(
    conn: Conn,
    open: StreamOpen,
    config: &Config,
    stopper: &Stopper,
    jobs: &Sender<Job>,
    verdict: &Verdict,
) {
    let Ok(read_half) = conn.try_clone() else {
        return;
    };
    let ended = Arc::new(AtomicBool::new(false));
    let (inputs, inbox) = mpsc::channel();
    let reader_ended = Arc::clone(&ended);
    let reader = std::thread::Builder::new()
        .name("gamebar-stream-reader".into())
        .stack_size(super::CLIENT_STACK)
        .spawn(move || read_loop(read_half, &inputs, &reader_ended));
    if reader.is_err() {
        return;
    }
    let _end = SetOnDrop(ended);
    let StreamOpen {
        payload,
        env,
        cwd,
        columns,
        rows,
    } = open;
    let drawn = Drawn {
        payload,
        env,
        cwd,
        columns,
        rows,
    };
    let hold = Hold::new(jobs, drawn.key());
    Pump {
        writer: conn,
        config,
        stopper,
        jobs,
        verdict,
        drawn,
        hold,
        last: None,
        last_error: None,
        last_cycle: None,
    }
    .run(&inbox);
}

/// Takes the client's messages until the client goes, a message cannot be read, or the stream
/// ends.
fn read_loop(conn: Conn, inputs: &Sender<Input>, ended: &AtomicBool) {
    let mut reader = MessageReader::new(conn);
    while !ended.load(Ordering::SeqCst) {
        let input = match reader.next(Instant::now() + WAKE, MESSAGE_DEADLINE) {
            Ok(None) => continue,
            Ok(Some(bytes)) => match StreamUpdate::decode(&bytes) {
                Ok(u) => Input::Update(u),
                Err(why) => Input::Bad(why),
            },
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Input::Bad(e.to_string()),
            Err(_) => Input::Closed,
        };
        let last = !matches!(input, Input::Update(_));
        if inputs.send(input).is_err() || last {
            return;
        }
    }
}

/// Whether the stream goes on.
enum Flow {
    On,
    End,
}

/// The connection thread's side of a stream: renders and writes frames.
struct Pump<'a> {
    writer: Conn,
    config: &'a Config,
    stopper: &'a Stopper,
    jobs: &'a Sender<Job>,
    verdict: &'a Verdict,
    drawn: Drawn,
    hold: Hold<'a>,
    /// The last frame sent.
    last: Option<Arc<StreamFrame>>,
    /// The last error sent since that frame.
    last_error: Option<String>,
    /// When the last cycle ended, whether or not it sent anything: the next one waits
    /// [`MIN_GAP`] from it, so updates that draw the same bytes are not drawn more often.
    last_cycle: Option<Instant>,
}

impl Pump<'_> {
    fn run(mut self, inbox: &Receiver<Input>) {
        // Something to draw that the client has not seen: the first frame, or an update.
        let mut dirty = true;
        let mut next_tick = Instant::now();
        while !self.stopper.stopping() {
            let now = Instant::now();
            let earliest = self.last_cycle.map_or(now, |t| t + MIN_GAP);
            let due = if dirty {
                earliest
            } else {
                next_tick.max(earliest)
            };
            if now >= due {
                if let Flow::End = self.cycle() {
                    return;
                }
                dirty = false;
                next_tick = next_whole_second(self.config.clock);
                continue;
            }
            let first = match inbox.recv_timeout((due - now).min(WAKE)) {
                Ok(input) => input,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Every update already waiting is drawn in one render.
            let mut input = Some(first);
            while let Some(i) = input.take() {
                match i {
                    Input::Update(u) => {
                        let new_payload = u.payload.is_some();
                        self.drawn.apply(u);
                        if new_payload {
                            self.hold.move_to(self.drawn.key());
                        }
                        dirty = true;
                    }
                    Input::Bad(why) => {
                        self.send(&StreamMessage::Error(why));
                        return;
                    }
                    Input::Closed => return,
                }
                input = match inbox.try_recv() {
                    Ok(i) => Some(i),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                };
            }
        }
    }

    /// Draws the session once and sends what changed; then retires the daemon when its install
    /// has moved on.
    fn cycle(&mut self) -> Flow {
        let (columns, rows) = (self.drawn.columns, self.drawn.rows);
        let outcome = if rows == 0 {
            // No row to draw on: an empty frame, without a render.
            let empty = StreamFrame {
                frame: String::new(),
                columns,
                rows,
                placements: None,
            };
            if self.last.as_deref() == Some(&empty) {
                StreamOutcome::Unchanged
            } else {
                StreamOutcome::Frame(empty)
            }
        } else {
            let job = StreamJob {
                request: self.drawn.request(),
                columns,
                rows,
                last: self.last.clone(),
            };
            match self.render(job) {
                Some(outcome) => outcome,
                None => return Flow::End,
            }
        };
        let message = match outcome {
            StreamOutcome::Unchanged => None,
            StreamOutcome::Error(e) if self.last_error.as_ref() == Some(&e) => None,
            StreamOutcome::Error(e) => {
                self.last_error = Some(e.clone());
                Some(StreamMessage::Error(e))
            }
            StreamOutcome::Frame(frame) => {
                self.last = Some(Arc::new(frame.clone()));
                self.last_error = None;
                Some(StreamMessage::Frame(frame))
            }
        };
        let sent = message.is_none_or(|m| self.send(&m));
        self.last_cycle = Some(Instant::now());
        if !sent {
            return Flow::End;
        }
        if self.verdict.at(Instant::now(), || self.config.superseded()) {
            self.stopper.stop(Exit::Retired);
            return Flow::End;
        }
        Flow::On
    }

    /// Hands `job` to the render thread and waits for it for as long as the daemon runs.
    fn render(&self, job: StreamJob) -> Option<StreamOutcome> {
        let (reply, outcome) = mpsc::channel();
        self.jobs.send(Job::Stream(job, reply)).ok()?;
        loop {
            match outcome.recv_timeout(WAKE) {
                Ok(o) => return Some(o),
                Err(RecvTimeoutError::Timeout) if !self.stopper.stopping() => {}
                Err(_) => return None,
            }
        }
    }

    /// Writes one message; false when it could not go out whole in time.
    fn send(&mut self, msg: &StreamMessage) -> bool {
        self.writer
            .send(&msg.encode(), Instant::now() + MESSAGE_DEADLINE)
            .is_ok()
    }
}

/// The instant of the clock's next whole second.
fn next_whole_second(clock: fn() -> f64) -> Instant {
    Instant::now() + to_next_whole_second(clock())
}

/// The time from `t`, in seconds, to the next whole second: at least 1 ms, at most a second.
fn to_next_whole_second(t: f64) -> Duration {
    Duration::from_secs_f64((1.0 - (t - t.floor())).clamp(0.001, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_size_is_set_over_the_sessions_own_settings() {
        let sized = sized_env(
            &env(&[("COLUMNS", "200"), ("GAMEBAR_INDENT", "4"), ("LINES", "9")]),
            80,
            5,
        );
        assert_eq!(sized["COLUMNS"], "80");
        assert_eq!(sized["GAMEBAR_INDENT"], "0");
        assert_eq!(sized["GAMEBAR_MAX_ROWS"], "5");
        assert_eq!(sized["LINES"], "9");
        // A lower budget of the session's own is kept; a higher one, or none, is not.
        let budget =
            |pairs: &[(&str, &str)]| sized_env(&env(pairs), 80, 5)["GAMEBAR_MAX_ROWS"].clone();
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "3")]), "3");
        assert_eq!(budget(&[("DOOMBAR_MAX_ROWS", "2")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "9")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "0")]), "5");
        assert_eq!(budget(&[("GAMEBAR_MAX_ROWS", "x")]), "5");
    }

    #[test]
    fn the_next_tick_is_the_next_whole_second() {
        assert_eq!(to_next_whole_second(100.5), Duration::from_millis(500));
        assert_eq!(to_next_whole_second(100.0), Duration::from_secs(1));
        assert_eq!(to_next_whole_second(100.99995), Duration::from_millis(1));
    }
}
