//! `claude-game-bar mod-bridge`: the child the Claude Code mod's shim holds, which draws the bar
//! under the prompt from the daemon's frames.
//!
//! The shim and the bridge speak one JSON object per line on the bridge's stdin and stdout
//! ([`lines`]). From what the shim forwards (the status line's size, the session, its usage, the
//! settings the mod sees) the bridge composes the statusLine payload ([`payload`]) and opens the
//! daemon's frame stream with it; it relays every frame, tagged with the size it was drawn for and
//! the placements of the session's skin, and sends the stream an update whenever the size, the
//! session or its usage changes (the session's duration at most once a second). It sends the shim
//! a keepalive line every second, so the shim can tell a live bridge from a stuck one.
//!
//! When no daemon answers, the bridge starts one ([`start`]) and, until a daemon serves it, draws
//! the session itself, read-only ([`local`]): at once when no daemon listens, after a second when
//! one listens but does not answer. When the stream closes (the daemon retired because its
//! install moved on to another version, or it stopped) the bridge connects again, starting the
//! install's current version when none listens.
//!
//! While it draws, the bridge keeps the session's marker, the payload file 3.x's hooks look for
//! to tell which install draws a session, fresh: written when it first draws a session, when the
//! session changes in more than its duration (at most once a second), and at least once a minute.
//! It writes no other file.
//!
//! When its stdin closes, the bridge exits at once. It never starts anything but its own binary.

pub mod lines;
pub mod local;
pub mod payload;
pub mod start;

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use gamebar_core::dirs::{FILE_PREFIX, sid_key};
use gamebar_core::js::Value as JsValue;

use crate::daemon::stream::MESSAGE_DEADLINE;
use crate::daemon::{Request, StreamFrame, StreamMessage, StreamOpen, StreamUpdate};
use crate::host::FORWARDED_ENV;
use crate::ipc::{self, Conn, MessageReader};

use lines::{BridgeLine, MAX_LINE, PROTOCOL, ShimLine, Source};
use local::Local;
use payload::ModSession;

/// How often the shim gets a keepalive line.
pub const KEEPALIVE: Duration = Duration::from_secs(1);

/// How long a daemon that listens may take to answer before the bridge draws on its own.
pub const LOCAL_AFTER: Duration = Duration::from_secs(1);

/// How often the session's marker is written again while the bridge draws it.
pub const MARKER_REFRESH: Duration = Duration::from_secs(60);

/// The least time between two writes of the marker.
pub const MARKER_GAP: Duration = Duration::from_secs(1);

/// How long a connection attempt may take.
const CONNECT_DEADLINE: Duration = Duration::from_millis(300);

/// The least time between two of the bridge's own renders.
const LOCAL_GAP: Duration = Duration::from_millis(100);

/// The first and the longest wait before connecting again after a failed attempt.
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MOST: Duration = Duration::from_secs(2);

/// The longest the loop sleeps between looks at its timers.
const WAKE: Duration = Duration::from_millis(250);

/// `claude-game-bar mod-bridge`.
pub fn run() -> ExitCode {
    let (events, inbox) = mpsc::channel();
    let to_main = events.clone();
    let reader = std::thread::Builder::new()
        .name("gamebar-shim".into())
        .spawn(move || read_shim(io::stdin().lock(), &to_main));
    if reader.is_err() {
        return ExitCode::FAILURE;
    }
    let own_env = crate::host::process_env();
    let mut bridge = Bridge::new(
        crate::identity::current().id,
        crate::env::runtime_dir(),
        &own_env,
        Local::new(
            crate::env::package_root().to_string_lossy().into_owned(),
            own_env.clone(),
        ),
        events,
    );
    bridge.run(&inbox);
    ExitCode::SUCCESS
}

/// What the main loop is told.
enum Event {
    Shim(ShimLine),
    /// A line from the shim that cannot be read, and why.
    BadLine(String),
    /// A message on the stream of this generation.
    Daemon(u64, StreamMessage),
    /// The stream of this generation closed.
    Gone(u64),
}

/// Reads the shim's lines until stdin closes, then ends the process: the shim is gone, and
/// nothing the bridge still holds matters to anyone.
fn read_shim(mut input: impl BufRead, events: &Sender<Event>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut input)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => std::process::exit(0),
            Ok(_) => {}
        }
        let event = if line.len() > MAX_LINE && !line.ends_with(b"\n") {
            skip_rest_of_line(&mut input);
            Event::BadLine(format!("a line is longer than {MAX_LINE} bytes"))
        } else {
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            match ShimLine::decode(text) {
                Ok(l) => Event::Shim(l),
                Err(why) => Event::BadLine(why),
            }
        };
        if events.send(event).is_err() {
            std::process::exit(0);
        }
    }
}

/// Reads to the end of the current line; ends the process when stdin closes first.
fn skip_rest_of_line(input: &mut impl BufRead) {
    let mut scrap = Vec::new();
    loop {
        scrap.clear();
        match input.take(64 << 10).read_until(b'\n', &mut scrap) {
            Ok(0) | Err(_) => std::process::exit(0),
            Ok(_) if scrap.ends_with(b"\n") => return,
            Ok(_) => {}
        }
    }
}

/// Where the protocol stands with the shim.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Greeting {
    Waiting,
    Spoken,
    /// The shim speaks another protocol, or did not start with hello: nothing is drawn.
    Refused,
}

/// An open stream.
struct Link {
    conn: Conn,
    generation: u64,
    /// What the stream is drawing, as last sent to the daemon.
    sent: StreamOpen,
}

/// The bridge's own renders, while no daemon serves it.
struct Fallback {
    local: Local,
    /// The last frame of its own it sent the shim.
    last: Option<StreamFrame>,
    last_at: Option<Instant>,
    /// Something changed since that frame.
    dirty: bool,
}

/// The marker written last: its session, its payload with the duration held still, and when.
struct Marker {
    sid: String,
    still: String,
    at: Instant,
}

struct Bridge {
    install_id: String,
    runtime_dir: PathBuf,
    /// The forwarded variables of the bridge's own environment.
    own_env: HashMap<String, String>,
    events: Sender<Event>,
    greeting: Greeting,
    site: Option<(u32, u32)>,
    session: ModSession,
    link: Option<Link>,
    generation: u64,
    retry_at: Instant,
    retry_wait: Duration,
    /// Since when no stream has served the session.
    unserved_since: Option<Instant>,
    /// The last attempt found no daemon listening.
    none_listens: bool,
    last_start: Option<Instant>,
    fallback: Fallback,
    marker: Option<Marker>,
    warned: HashSet<String>,
    next_keepalive: Instant,
}

impl Bridge {
    fn new(
        install_id: String,
        runtime_dir: PathBuf,
        own_env: &HashMap<String, String>,
        local: Local,
        events: Sender<Event>,
    ) -> Bridge {
        let now = Instant::now();
        Bridge {
            install_id,
            runtime_dir,
            own_env: own_env
                .iter()
                .filter(|(k, _)| FORWARDED_ENV.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            events,
            greeting: Greeting::Waiting,
            site: None,
            session: ModSession::default(),
            link: None,
            generation: 0,
            retry_at: now,
            retry_wait: RETRY_FIRST,
            unserved_since: None,
            none_listens: false,
            last_start: None,
            fallback: Fallback {
                local,
                last: None,
                last_at: None,
                dirty: true,
            },
            marker: None,
            warned: HashSet::new(),
            next_keepalive: now,
        }
    }

    fn run(&mut self, inbox: &Receiver<Event>) {
        self.say(&BridgeLine::Hello);
        loop {
            self.step(Instant::now());
            let now = Instant::now();
            let mut wake = self.next_keepalive.min(now + WAKE);
            if self.drawable() && self.link.is_none() {
                wake = wake.min(self.retry_at);
            }
            match inbox.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(event) => self.handle(event),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Writes one line to the shim; a shim that cannot be written to is gone.
    fn say(&mut self, line: &BridgeLine) {
        let mut text = line.encode();
        text.push('\n');
        let mut out = io::stdout().lock();
        if out.write_all(text.as_bytes()).is_err() || out.flush().is_err() {
            std::process::exit(0);
        }
    }

    /// A warning, once per text for the life of the bridge.
    fn warn_once(&mut self, text: String) {
        if self.warned.insert(text.clone()) {
            self.say(&BridgeLine::Warning(&text));
        }
    }

    fn drawable(&self) -> bool {
        self.greeting == Greeting::Spoken && self.site.is_some() && self.session.id.is_some()
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Shim(line) => self.take_shim_line(line),
            Event::BadLine(why) => {
                if self.greeting != Greeting::Refused {
                    self.say(&BridgeLine::Error(&why));
                }
            }
            Event::Daemon(g, msg) if self.serving(g) => match msg {
                StreamMessage::Frame(f) => {
                    self.retry_wait = RETRY_FIRST;
                    self.unserved_since = None;
                    self.fallback.last = None;
                    self.say(&BridgeLine::Frame(&f, Source::Daemon));
                }
                StreamMessage::Error(e) => self.say(&BridgeLine::Error(&e)),
            },
            Event::Gone(g) if self.serving(g) => {
                self.link = None;
                let now = Instant::now();
                self.unserved_since.get_or_insert(now);
                self.none_listens = false;
                self.back_off(now);
                self.fallback.dirty = true;
            }
            Event::Daemon(..) | Event::Gone(_) => {}
        }
    }

    /// Waits the current retry wait before the next attempt, and doubles it up to [`RETRY_MOST`].
    fn back_off(&mut self, now: Instant) {
        self.retry_at = now + self.retry_wait;
        self.retry_wait = (self.retry_wait * 2).min(RETRY_MOST);
    }

    /// Whether generation `g` is the open stream's.
    fn serving(&self, g: u64) -> bool {
        self.link.as_ref().is_some_and(|l| l.generation == g)
    }

    fn take_shim_line(&mut self, line: ShimLine) {
        match (self.greeting, line) {
            (Greeting::Refused, _) => {}
            (Greeting::Waiting, ShimLine::Hello { protocol }) if protocol == PROTOCOL => {
                self.greeting = Greeting::Spoken;
            }
            (Greeting::Waiting, ShimLine::Hello { protocol }) => {
                self.refuse(&format!(
                    "the bar's mod speaks protocol {protocol} and its binary {PROTOCOL}; \
                     update the two to matching versions"
                ));
            }
            (Greeting::Waiting, _) => {
                self.refuse("the bar's mod did not start with hello");
            }
            (Greeting::Spoken, ShimLine::Hello { .. }) => {}
            (Greeting::Spoken, ShimLine::Site { columns, max_rows }) => {
                self.site = Some((columns, max_rows));
                self.fallback.dirty = true;
            }
            (Greeting::Spoken, line) => {
                if self.session.apply(&line) {
                    self.fallback.dirty = true;
                }
            }
        }
    }

    fn refuse(&mut self, why: &str) {
        self.greeting = Greeting::Refused;
        self.say(&BridgeLine::Notice(why));
    }

    /// What the stream should draw now. The session's duration counts whole seconds, so the
    /// payload changes at most once a second while nothing else does.
    fn wanted(&self, second: i64) -> Option<StreamOpen> {
        let (columns, rows) = self.site?;
        let payload = payload::compose(&self.session, second * 1000)?.to_string();
        let mut env = self.own_env.clone();
        for (k, v) in &self.session.env {
            match v {
                Some(v) => env.insert(k.clone(), v.clone()),
                None => env.remove(k),
            };
        }
        Some(StreamOpen {
            payload,
            env,
            cwd: self.session.cwd.clone(),
            columns,
            rows,
        })
    }

    fn step(&mut self, now: Instant) {
        if self.greeting != Greeting::Refused && now >= self.next_keepalive {
            self.say(&BridgeLine::Keepalive);
            self.next_keepalive = now + KEEPALIVE;
        }
        if !self.drawable() {
            return;
        }
        let second = crate::assets::now_ms().div_euclid(1000);
        let Some(want) = self.wanted(second) else {
            return;
        };
        if self.link.is_some() {
            self.update(&want);
        } else if now >= self.retry_at {
            self.connect(&want, now);
        }
        if self.unserved_since.is_some() {
            self.draw_locally(&want, now, second as f64);
        }
        self.refresh_marker(&want, now);
    }

    /// Sends the stream what changed.
    fn update(&mut self, want: &StreamOpen) {
        let Some(link) = &mut self.link else {
            return;
        };
        if link.sent == *want {
            return;
        }
        let sent = &link.sent;
        let u = StreamUpdate {
            payload: (sent.payload != want.payload).then(|| want.payload.clone()),
            env: (sent.env != want.env).then(|| want.env.clone()),
            cwd: (sent.cwd != want.cwd).then(|| want.cwd.clone()),
            columns: (sent.columns != want.columns).then_some(want.columns),
            rows: (sent.rows != want.rows).then_some(want.rows),
        };
        if link
            .conn
            .send(&u.encode(), Instant::now() + MESSAGE_DEADLINE)
            .is_ok()
        {
            link.sent = want.clone();
        } else {
            let g = link.generation;
            self.handle(Event::Gone(g));
        }
    }

    /// Opens the stream; when no daemon listens, starts one.
    fn connect(&mut self, want: &StreamOpen, now: Instant) {
        let (id, dir) = (self.install_id.clone(), self.runtime_dir.clone());
        match open_stream(&id, &dir, want) {
            Ok(conn) => {
                let Ok(read_half) = conn.try_clone() else {
                    self.retry_at = now + self.retry_wait;
                    return;
                };
                self.generation += 1;
                let (generation, events) = (self.generation, self.events.clone());
                let started = std::thread::Builder::new()
                    .name("gamebar-stream".into())
                    .spawn(move || read_stream(read_half, generation, &events));
                if started.is_err() {
                    self.retry_at = now + self.retry_wait;
                    return;
                }
                self.link = Some(Link {
                    conn,
                    generation,
                    sent: want.clone(),
                });
                // Served once its first frame comes; a daemon that never sends one is drawn
                // around as one that does not answer.
                self.unserved_since.get_or_insert(now);
                self.none_listens = false;
            }
            Err(e) => {
                self.unserved_since.get_or_insert(now);
                self.none_listens = e.kind() == io::ErrorKind::NotFound;
                if e.kind() == io::ErrorKind::PermissionDenied
                    || crate::daemon::held_file(&dir, &id).exists()
                {
                    self.warn_once("gamebar: the bar's endpoint is held by another user".into());
                }
                if self.none_listens {
                    self.start_daemon(now);
                    self.retry_at = now + RETRY_FIRST;
                } else {
                    self.back_off(now);
                }
            }
        }
    }

    fn start_daemon(&mut self, now: Instant) {
        if self
            .last_start
            .is_some_and(|t| now.duration_since(t) < LOCAL_AFTER)
        {
            return;
        }
        self.last_start = Some(now);
        if let Err(e) = start::start_daemon(&self.runtime_dir, &self.install_id) {
            self.warn_once(format!(
                "gamebar: the bar's daemon could not be started: {e}"
            ));
        }
    }

    /// Draws the session read-only while no daemon serves it: at once when none listens, after
    /// [`LOCAL_AFTER`] when one does not answer; on every change and at each whole second.
    fn draw_locally(&mut self, want: &StreamOpen, now: Instant, now_s: f64) {
        let waited = self
            .unserved_since
            .is_some_and(|t| now.duration_since(t) >= LOCAL_AFTER);
        if !(self.none_listens || waited) {
            return;
        }
        let fb = &mut self.fallback;
        if fb
            .last_at
            .is_some_and(|t| now.duration_since(t) < LOCAL_GAP)
        {
            return;
        }
        let tick = fb
            .last_at
            .is_none_or(|t| now.duration_since(t) >= KEEPALIVE);
        if !fb.dirty && !tick {
            return;
        }
        fb.dirty = false;
        fb.last_at = Some(now);
        let drawn = fb
            .local
            .draw(&want.payload, &want.env, want.columns, want.rows, now_s);
        match drawn {
            Ok(frame) if self.fallback.last.as_ref() != Some(&frame) => {
                self.say(&BridgeLine::Frame(&frame, Source::Local));
                self.fallback.last = Some(frame);
            }
            Ok(_) => {}
            Err(e) => self.say(&BridgeLine::Error(&e)),
        }
    }

    /// Writes the session's marker while the bridge draws it: when it first draws it, when the
    /// session changes in more than its duration (at most once per [`MARKER_GAP`]), and at least
    /// once per [`MARKER_REFRESH`].
    fn refresh_marker(&mut self, want: &StreamOpen, now: Instant) {
        if self.link.is_none() && self.fallback.last.is_none() {
            return;
        }
        let Some(id) = self.session.id.clone() else {
            return;
        };
        // The payload with the duration held still, so the ticking duration alone writes nothing.
        let Some(still) = payload::compose(&self.session, 0).map(|p| p.to_string()) else {
            return;
        };
        if !marker_due(self.marker.as_ref(), &id, &still, now) {
            return;
        }
        let file = marker_file(&self.runtime_dir, &self.install_id, &id);
        if crate::assets::write_atomic(&file, &want.payload).is_ok() {
            self.marker = Some(Marker {
                sid: id,
                still,
                at: now,
            });
        }
    }
}

/// Whether the marker is written at `now`, after `last`: for another session, at least once per
/// [`MARKER_REFRESH`], and when the session changed in more than its duration (`still` differs) at
/// most once per [`MARKER_GAP`].
fn marker_due(last: Option<&Marker>, sid: &str, still: &str, now: Instant) -> bool {
    match last {
        None => true,
        Some(m) if m.sid != sid => true,
        Some(m) => {
            let age = now.duration_since(m.at);
            age >= MARKER_REFRESH || (m.still != still && age >= MARKER_GAP)
        }
    }
}

/// The marker of session `sid` drawn by install `install_id`: 3.x's payload file,
/// `gamebar_payload_<install id>_<session key>.json` in the runtime directory.
pub fn marker_file(runtime_dir: &Path, install_id: &str, sid: &str) -> PathBuf {
    let key = sid_key(&JsValue::str(sid));
    runtime_dir.join(format!("{FILE_PREFIX}payload_{install_id}_{key}.json"))
}

/// Connects to the daemon and opens a stream drawing `want`.
fn open_stream(id: &str, dir: &Path, want: &StreamOpen) -> io::Result<Conn> {
    let mut conn = ipc::connect(id, dir, Instant::now() + CONNECT_DEADLINE)?;
    let open = Request::Stream(want.clone());
    conn.send(&open.encode(), Instant::now() + MESSAGE_DEADLINE)?;
    Ok(conn)
}

/// Hands the main loop every message of the stream of `generation` until it closes.
fn read_stream(conn: Conn, generation: u64, events: &Sender<Event>) {
    let mut reader = MessageReader::new(conn);
    loop {
        match reader.next(Instant::now() + WAKE, MESSAGE_DEADLINE) {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                let event = match StreamMessage::decode(&bytes) {
                    Ok(m) => Event::Daemon(generation, m),
                    Err(_) => Event::Gone(generation),
                };
                let last = matches!(event, Event::Gone(_));
                if events.send(event).is_err() || last {
                    return;
                }
            }
            Err(_) => {
                let _ = events.send(Event::Gone(generation));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_is_named_as_3x_names_it() {
        let f = marker_file(Path::new("rt"), "0123456789", "abc-1");
        assert_eq!(
            f,
            Path::new("rt").join("gamebar_payload_0123456789_abc-1.json")
        );
    }

    #[test]
    fn the_marker_is_written_once_a_minute_and_on_a_change_at_most_once_a_second() {
        let t0 = Instant::now();
        let last = Marker {
            sid: "s".into(),
            still: "a".into(),
            at: t0,
        };
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert!(marker_due(None, "s", "a", t0), "the first draw");
        assert!(marker_due(Some(&last), "t", "a", at(1)), "another session");
        assert!(
            !marker_due(Some(&last), "s", "a", at(59_999)),
            "nothing changed"
        );
        assert!(marker_due(Some(&last), "s", "a", at(60_000)), "a minute");
        assert!(
            !marker_due(Some(&last), "s", "b", at(999)),
            "a change too soon"
        );
        assert!(marker_due(Some(&last), "s", "b", at(1000)), "a change");
    }
}
