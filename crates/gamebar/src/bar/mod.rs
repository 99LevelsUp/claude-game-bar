//! `claude-game-bar bar`: one session's whole bar, the child the Claude Code mod's shim holds.
//!
//! The shim and the process speak one JSON object per line on the process's stdin and stdout
//! ([`lines`]). From what the shim forwards (the status line's size, the session, its usage, the
//! settings the mod sees) the process composes the statusLine payload ([`payload`]) and draws the
//! session itself.
//!
//! Three threads share the work:
//!
//! - the reader takes the shim's lines from stdin and hands them on;
//! - the keepalive thread writes a keepalive line once a second from the moment the process
//!   starts, whatever the render is doing, and says in it for how long the render in progress has
//!   been running, so the shim can tell a live process from a stuck one;
//! - the render thread, with a stack of [`RENDER_STACK`], owns the script host and every core call.
//!   It draws on each change and at each whole second, at most once per [`MIN_GAP`], and sends a
//!   frame only when its bytes or its size differ from the last one sent.
//!
//! The mod's hook events ([`events`]) and the git probe's results ([`git`]) become lines of the
//! session's journal, which the render folds into the session's state.
//!
//! Renders go through an [`overlay::Overlay`]: the session's own files live in memory, so the
//! process leaves none on disk. The account's shared rate file is updated under its lock by a
//! fourth thread ([`crate::rates_writer`]), so no render waits for the lock. The
//! runtime directory is made and checked before the first render that uses it; one that is not
//! private is hidden from every render, with a warning.
//!
//! When stdin closes or stdout breaks, the render thread finishes the render it is in, so no write
//! is left half done, and the process exits; a render that does not finish within [`EXIT_GRACE`]
//! is left to the process's end.

pub mod events;
pub mod git;
pub mod lines;
pub mod overlay;
pub mod payload;
pub mod render;
pub mod version;

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gamebar_core::dirs::{runtime_dir, state_paths};
use gamebar_core::host::Host;
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::render::{RenderOptions, ScriptState, Scripts, WarningStore, render_session};

use crate::host::{FORWARDED_ENV, LiveHost, ScriptHost};
use crate::rates_writer::RatesWriter;

use git::{GIT_TTL, GitCommand, GitProbe};
use lines::{BarLine, MAX_LINE, PROTOCOL, ShimLine};
use overlay::{Overlay, SessionFiles};
use payload::ModSession;
use render::{DrawnFrame, frame_text, placements, sized_env};

/// The stack of the render thread. A skin's tree is walked recursively, and the default 2 MiB of
/// a spawned thread is not much above what a deep skin takes.
pub const RENDER_STACK: usize = 8 << 20;

/// How often the shim gets a keepalive line.
pub const KEEPALIVE: Duration = Duration::from_secs(1);

/// The least time between two renders: at most 10 a second.
pub const MIN_GAP: Duration = Duration::from_millis(100);

/// How long a render may go on after stdin closed or stdout broke before the process ends anyway:
/// under a second, so no process outlives its session by more.
pub const EXIT_GRACE: Duration = Duration::from_millis(800);

/// The loop period: one script pass per period.
pub const PASS_PERIOD: Duration = Duration::from_millis(500);

/// The default of `GAMEBAR_MSYS_TTL`: how often the bash count is taken.
pub const MSYS_TTL: Duration = Duration::from_secs(4);

/// The longest the render thread sleeps between looks at its timers.
const WAKE: Duration = Duration::from_millis(250);

/// The render: a session's lines through the host, as `render_session` draws them.
pub type RenderFn = fn(&mut dyn Host, RenderOptions<'_>) -> Result<Vec<String>, String>;

/// Everything the process runs with, read once at its start. Only [`Config::from_process`] reads
/// the process's environment, so tests can run a bar in-process with settings of their own.
pub struct Config {
    /// The folder holding `games/`.
    pub package_root: String,
    /// The process's environment, which every render's variables go over.
    pub base_env: Arc<HashMap<String, String>>,
    /// `GAMEBAR_INERT=1`: no bash count.
    pub inert: bool,
    pub render: RenderFn,
    /// The time renders draw at, in seconds since the epoch.
    pub clock: fn() -> f64,
    /// Counts the live Git Bash shells (always None off Windows).
    pub count_bash: fn() -> Option<usize>,
    /// How git is started, and `GAMEBAR_GIT_TTL`.
    pub git: GitCommand,
    pub git_ttl: Duration,
    /// This binary's version, the version folder it runs from, and how often a process that is
    /// behind the mod's version looks for that version again.
    pub version: String,
    pub placed: Option<crate::identity::Placed>,
    pub recheck: Duration,
    /// Whether the process lowers its own priority once its hello is out (off for a bar served
    /// inside another program, such as a test).
    pub lower_priority: bool,
}

impl Config {
    /// The settings from this process's environment.
    pub fn from_process() -> Config {
        let vars = crate::host::process_env();
        let get = |k: &str| vars.get(k).filter(|v| !v.is_empty()).cloned();
        let inert = vars.get("GAMEBAR_INERT").map(String::as_str) == Some("1");
        let git_ttl = crate::env::env_millis(get("GAMEBAR_GIT_TTL").as_deref(), GIT_TTL);
        Config {
            package_root: crate::env::package_root().to_string_lossy().into_owned(),
            inert,
            base_env: Arc::new(vars),
            render: render_session,
            clock: wall_clock,
            count_bash: crate::procs::msys_count,
            git: GitCommand::default(),
            git_ttl,
            version: crate::VERSION.to_owned(),
            placed: crate::identity::current().placed,
            recheck: version::RECHECK,
            lower_priority: true,
        }
    }
}

/// The real clock: seconds since the epoch, to the millisecond.
pub fn wall_clock() -> f64 {
    crate::assets::now_ms() as f64 / 1000.0
}

/// Writes whole lines to the shim, from any thread; the first failed write ends every later one.
#[derive(Clone)]
pub struct Out {
    sink: Arc<Mutex<Box<dyn Write + Send>>>,
    broken: Arc<AtomicBool>,
    /// Told once, when the first write fails.
    on_break: Arc<Mutex<Option<Sender<Signal>>>>,
}

impl Out {
    pub fn new(sink: Box<dyn Write + Send>) -> Out {
        Out {
            sink: Arc::new(Mutex::new(sink)),
            broken: Arc::new(AtomicBool::new(false)),
            on_break: Arc::new(Mutex::new(None)),
        }
    }

    /// Tells `signal` when the shim can no longer be written to.
    fn tell_on_break(&self, signal: Sender<Signal>) {
        *self.on_break.lock().unwrap_or_else(|e| e.into_inner()) = Some(signal);
        if self.is_broken() {
            self.told_broken();
        }
    }

    fn told_broken(&self) {
        if let Some(signal) = self
            .on_break
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = signal.send(Signal::Gone);
        }
    }

    /// Writes `line` and its newline at once and flushes; false when the shim cannot be written to.
    pub fn say(&self, line: &BarLine) -> bool {
        if self.broken.load(Ordering::SeqCst) {
            return false;
        }
        let mut text = line.encode();
        text.push('\n');
        let mut sink = self.sink.lock().unwrap_or_else(|e| e.into_inner());
        let ok = sink.write_all(text.as_bytes()).is_ok() && sink.flush().is_ok();
        drop(sink);
        if !ok {
            self.broken.store(true, Ordering::SeqCst);
            self.told_broken();
        }
        ok
    }

    fn is_broken(&self) -> bool {
        self.broken.load(Ordering::SeqCst)
    }
}

/// `claude-game-bar bar`.
pub fn run() -> ExitCode {
    let out = Out::new(Box::new(io::stdout()));
    let input = Box::new(io::BufReader::new(io::stdin()));
    serve(input, out, Config::from_process());
    ExitCode::SUCCESS
}

/// Serves one session from `input` to `out` until `input` ends or `out` breaks, then waits for the
/// render in progress at most [`EXIT_GRACE`].
pub fn serve(input: Box<dyn BufRead + Send>, out: Out, config: Config) {
    // The keepalive thread runs until this sender is dropped, when `serve` returns.
    let (_stop, stopped) = mpsc::channel::<()>();
    let (events, inbox) = mpsc::channel();
    let (signal, signals) = mpsc::channel::<Signal>();
    out.tell_on_break(signal.clone());
    out.say(&BarLine::Hello);
    // Lowered once the hello is out, and before the other threads start so they inherit it: on a
    // busy machine a below-normal process can wait seconds for its first time slice, and the mod
    // ends a child that stays silent too long.
    if config.lower_priority {
        let _ = crate::procs::lower_priority();
    }
    let rendering = Rendering::default();
    let keepalive = {
        let (out, rendering) = (out.clone(), rendering.clone());
        std::thread::Builder::new()
            .name("gamebar-keepalive".into())
            .spawn(move || keep_alive(&out, &rendering, &stopped))
    };
    let render = {
        let (out, signal) = (out.clone(), signal.clone());
        std::thread::Builder::new()
            .name("gamebar-render".into())
            .stack_size(RENDER_STACK)
            .spawn(move || {
                // Sent however the thread ends, a panic outside a render's own guard included:
                // serve then returns, the process ends and the mod starts the next one.
                let _done = DoneOnDrop(signal);
                Bar::new(config, out, rendering).run(&inbox);
            })
    };
    if keepalive.is_err() || render.is_err() {
        return;
    }
    let started = std::thread::Builder::new()
        .name("gamebar-reader".into())
        .spawn(move || {
            read_lines(input, &events);
            let _ = events.send(Inbox::Closed);
            let _ = signal.send(Signal::Gone);
        });
    if started.is_err() {
        return;
    }
    // Wait for the render thread; once stdin has closed or stdout broken, at most EXIT_GRACE more.
    let mut deadline: Option<Instant> = None;
    loop {
        let next = match deadline {
            None => signals.recv().ok(),
            Some(at) => signals
                .recv_timeout(at.saturating_duration_since(Instant::now()))
                .ok(),
        };
        match next {
            Some(Signal::Gone) => {
                deadline.get_or_insert_with(|| Instant::now() + EXIT_GRACE);
            }
            Some(Signal::Done) | None => break,
        }
    }
}

/// What the waiting `serve` is told.
enum Signal {
    /// The render thread has ended.
    Done,
    /// stdin closed or stdout broke: the session is gone.
    Gone,
}

/// Tells `serve` the render thread ended when it is dropped, on a return or an unwind alike.
struct DoneOnDrop(Sender<Signal>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(Signal::Done);
    }
}

/// When the render in progress started, None while there is none: shared by the render thread and
/// the keepalive thread.
#[derive(Clone, Default)]
struct Rendering(Arc<Mutex<Option<Instant>>>);

impl Rendering {
    fn set(&self, started: Option<Instant>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = started;
    }

    /// For how long the render in progress has been running, in milliseconds; 0 without one.
    fn stuck_ms(&self) -> u64 {
        let started = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        started.map_or(0, |t| {
            u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
        })
    }
}

/// Writes a keepalive once per [`KEEPALIVE`] until `stopped` ends or the shim is gone.
fn keep_alive(out: &Out, rendering: &Rendering, stopped: &Receiver<()>) {
    loop {
        let stuck_ms = rendering.stuck_ms();
        if !out.say(&BarLine::Keepalive { stuck_ms }) {
            return;
        }
        match stopped.recv_timeout(KEEPALIVE) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// What the render thread is told.
enum Inbox {
    Line(ShimLine),
    /// A line from the shim that cannot be read, and why.
    BadLine(String),
    /// stdin closed.
    Closed,
}

/// Reads the shim's lines until the input ends or the render thread is gone.
fn read_lines(mut input: Box<dyn BufRead + Send>, events: &Sender<Inbox>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut input)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let event = if line.len() > MAX_LINE && !line.ends_with(b"\n") {
            if !skip_rest_of_line(&mut input) {
                return;
            }
            Inbox::BadLine(format!("a line is longer than {MAX_LINE} bytes"))
        } else {
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            match ShimLine::decode(text) {
                Ok(l) => Inbox::Line(l),
                Err(why) => Inbox::BadLine(why),
            }
        };
        if events.send(event).is_err() {
            return;
        }
    }
}

/// Reads to the end of the current line; false when the input ends first.
fn skip_rest_of_line(input: &mut Box<dyn BufRead + Send>) -> bool {
    let mut scrap = Vec::new();
    loop {
        scrap.clear();
        match input.take(64 << 10).read_until(b'\n', &mut scrap) {
            Ok(0) | Err(_) => return false,
            Ok(_) if scrap.ends_with(b"\n") => return true,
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

/// The render thread's state.
struct Bar {
    config: Config,
    out: Out,
    rendering: Rendering,
    /// The writer of the account's shared rate file.
    rates: RatesWriter,
    /// The forwarded variables of the process's own environment.
    own_env: HashMap<String, String>,
    greeting: Greeting,
    site: Option<(u32, u32)>,
    session: ModSession,
    scripts: ScriptHost,
    script_state: ScriptState,
    pass_started: Option<Instant>,
    files: SessionFiles,
    /// When each warning under the bar first appeared.
    warnings: Obj,
    /// Each runtime directory checked, and whether it is private.
    runtime_dirs: HashMap<String, bool>,
    /// When the process, behind the version the mod wants, looks for it again.
    behind: Option<(String, Instant)>,
    /// The binary to restart into has been named: the process ends.
    restarting: bool,
    /// Journal lines not yet in the journal: events and git probes since the last render.
    pending: Vec<Vec<u8>>,
    git: GitProbe,
    /// The bash count last put into the journal, when the count was last taken, and how often it is
    /// taken (`GAMEBAR_MSYS_TTL`).
    bash: Option<usize>,
    bash_at: Option<Instant>,
    msys_ttl: Duration,
    /// The last frame and the last error sent since it.
    last: Option<DrawnFrame>,
    last_error: Option<String>,
    warned: Vec<String>,
}

impl Bar {
    fn new(config: Config, out: Out, rendering: Rendering) -> Bar {
        let msys_ttl = crate::env::env_millis(
            config
                .base_env
                .get("GAMEBAR_MSYS_TTL")
                .filter(|v| !v.is_empty())
                .map(String::as_str),
            MSYS_TTL,
        );
        Bar {
            msys_ttl,
            behind: None,
            restarting: false,
            pending: Vec::new(),
            git: GitProbe::start(config.git.clone(), config.git_ttl),
            own_env: config
                .base_env
                .iter()
                .filter(|(k, _)| FORWARDED_ENV.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            config,
            out,
            rendering,
            rates: RatesWriter::new(),
            greeting: Greeting::Waiting,
            site: None,
            session: ModSession::default(),
            scripts: ScriptHost::new(),
            script_state: ScriptState::default(),
            pass_started: None,
            files: SessionFiles::new(),
            warnings: Obj::new(),
            runtime_dirs: HashMap::new(),
            bash: None,
            bash_at: None,
            last: None,
            last_error: None,
            warned: Vec::new(),
        }
    }

    fn run(&mut self, inbox: &Receiver<Inbox>) {
        // Something to draw that the shim has not seen: the first frame, or a change.
        let mut dirty = true;
        let mut next_tick = Instant::now();
        let mut last_cycle: Option<Instant> = None;
        loop {
            if self.out.is_broken() || self.restarting {
                return;
            }
            if let Some((wanted, at)) = self.behind.clone()
                && Instant::now() >= at
            {
                self.want_version(&wanted);
                continue;
            }
            for snap in self.git.take() {
                let ts = (self.config.clock)();
                let ev = serde_json::json!({ "git": snap });
                self.pending.push(events::journal_line("git", &ev, ts));
                dirty = true;
            }
            let now = Instant::now();
            let earliest = last_cycle.map_or(now, |t| t + MIN_GAP);
            let due = if dirty {
                earliest
            } else {
                next_tick.max(earliest)
            };
            if self.drawable() && now >= due {
                self.rendering.set(Some(now));
                self.cycle();
                self.rendering.set(None);
                last_cycle = Some(Instant::now());
                dirty = false;
                next_tick = next_whole_second(self.config.clock);
                continue;
            }
            let wait = if self.drawable() {
                (due - now).min(WAKE)
            } else {
                WAKE
            };
            let first = match inbox.recv_timeout(wait) {
                Ok(e) => e,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Every line already waiting is taken before the next render.
            let mut event = Some(first);
            while let Some(e) = event.take() {
                match e {
                    Inbox::Closed => return,
                    Inbox::Line(line) => dirty |= self.take_line(line),
                    Inbox::BadLine(why) => {
                        if self.greeting != Greeting::Refused {
                            self.out.say(&BarLine::Error(&why));
                        }
                    }
                }
                event = inbox.try_recv().ok();
            }
        }
    }

    fn drawable(&self) -> bool {
        self.greeting == Greeting::Spoken && self.site.is_some() && self.session.id.is_some()
    }

    /// Takes in one line of the shim; true when it changed what is drawn.
    fn take_line(&mut self, line: ShimLine) -> bool {
        match (self.greeting, line) {
            (Greeting::Refused, _) => false,
            (Greeting::Waiting, ShimLine::Hello { protocol, version }) if protocol == PROTOCOL => {
                self.greeting = Greeting::Spoken;
                if let Some(wanted) = version {
                    self.want_version(&wanted);
                }
                true
            }
            (Greeting::Waiting, ShimLine::Hello { protocol, version }) => {
                self.refuse(&format!(
                    "the bar's mod speaks protocol {protocol} and its binary {PROTOCOL}; \
                     update the two to matching versions"
                ));
                // The version the mod wants speaks its protocol: it takes over once it is there.
                if let Some(wanted) = version {
                    self.want_version(&wanted);
                }
                false
            }
            (Greeting::Waiting, _) => {
                self.refuse("the bar's mod did not start with hello");
                false
            }
            (Greeting::Spoken, ShimLine::Hello { .. }) => false,
            (Greeting::Spoken, ShimLine::Site { columns, max_rows }) => {
                self.site = Some((columns, max_rows));
                true
            }
            (Greeting::Spoken, ShimLine::Event { name, ev }) => {
                let ts = (self.config.clock)();
                self.pending
                    .push(events::journal_line(&name, &events::slim(&ev), ts));
                if events::wants_git(&name, &ev)
                    && let Some(cwd) = self.session.cwd.clone()
                {
                    self.git.ask(&cwd, name == "SessionStart", Instant::now());
                }
                true
            }
            (Greeting::Spoken, line) => {
                let changed = self.session.apply(&line);
                // A directory the probe has not seen is probed at once.
                if let Some(cwd) = self.session.cwd.clone()
                    && self.git.last_dir() != Some(cwd.as_str())
                {
                    self.git.ask(&cwd, true, Instant::now());
                }
                changed
            }
        }
    }

    /// Settles which binary draws: this one, the installed one of version `wanted` (answered with
    /// `restart`, after which the process ends), or this one behind, looking again later.
    fn want_version(&mut self, wanted: &str) {
        let (own, placed) = (&self.config.version, self.config.placed.as_ref());
        match version::look_up(wanted, own, placed) {
            version::Wanted::Own => self.behind = None,
            version::Wanted::Installed(exe) => {
                self.out.say(&BarLine::Restart(&exe.to_string_lossy()));
                self.behind = None;
                self.restarting = true;
            }
            version::Wanted::Missing => {
                // A refused mod has its notice already. A warning, not a notice: the bar draws
                // while behind, and its first frame takes a notice's place.
                if self.behind.is_none() && self.greeting != Greeting::Refused {
                    self.out.say(&BarLine::Warning(&format!(
                        "gamebar: the bar's plugin wants version {wanted} and this binary is \
                         {own}; it draws what it can until {wanted} is installed"
                    )));
                }
                self.behind = Some((wanted.to_owned(), Instant::now() + self.config.recheck));
            }
        }
    }

    fn refuse(&mut self, why: &str) {
        self.greeting = Greeting::Refused;
        self.out.say(&BarLine::Notice(why));
    }

    fn warn_once(&mut self, text: String) {
        if !self.warned.contains(&text) {
            self.out.say(&BarLine::Warning(&text));
            self.warned.push(text);
        }
    }

    /// The session's forwarded variables: the process's own, with the mod's over them.
    fn session_env(&self) -> HashMap<String, String> {
        let mut env = self.own_env.clone();
        for (k, v) in &self.session.env {
            match v {
                Some(v) => env.insert(k.clone(), v.clone()),
                None => env.remove(k),
            };
        }
        env
    }

    /// Draws the session once at the clock's whole second and sends what changed.
    fn cycle(&mut self) {
        let Some((columns, rows)) = self.site else {
            return;
        };
        let second = (self.config.clock)().floor();
        let Some(payload) = payload::compose(&self.session, second as i64 * 1000) else {
            return;
        };
        let outcome = if rows == 0 {
            Ok(DrawnFrame {
                frame: String::new(),
                columns,
                rows,
                placements: None,
            })
        } else {
            self.draw(&payload.to_string(), columns, rows, second)
        };
        match outcome {
            Ok(frame) => {
                if self.last.as_ref() != Some(&frame) {
                    self.out.say(&BarLine::Frame(&frame));
                    self.last = Some(frame);
                }
                self.last_error = None;
            }
            Err(e) => {
                if self.last_error.as_ref() != Some(&e) {
                    self.out.say(&BarLine::Error(&e));
                    self.last_error = Some(e);
                }
            }
        }
    }

    /// One render of the session's `payload` at `columns` and `rows`, at `now_s`.
    fn draw(
        &mut self,
        payload: &str,
        columns: u32,
        rows: u32,
        now_s: f64,
    ) -> Result<DrawnFrame, String> {
        let data = match json_parse(payload) {
            Ok(v @ Value::Obj(_)) => v,
            _ => return Err("the payload is not a JSON object".to_owned()),
        };
        let now = Instant::now();
        if self
            .pass_started
            .is_none_or(|t| now.duration_since(t) >= PASS_PERIOD)
        {
            self.scripts.start_pass();
            self.pass_started = Some(now);
        }
        let env = sized_env(&self.session_env(), columns, rows);
        let count = self.bash_count(now);
        let last = self
            .last
            .as_ref()
            .map(|l| (l.frame.clone(), l.columns, l.rows));
        let (root, base) = (&self.config.package_root, Arc::clone(&self.config.base_env));
        let render = self.config.render;
        let (scripts, script_state) = (&mut self.scripts, &mut self.script_state);
        let rates = &self.rates;
        let (files, warnings, runtime_dirs) =
            (&mut self.files, &mut self.warnings, &mut self.runtime_dirs);
        let bash = &mut self.bash;
        let mut lines_in = std::mem::take(&mut self.pending);
        let mut hidden_dir = None;
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            let mut live = LiveHost::new(root, base, env)
                .with_scripts(scripts)
                .with_rates(rates);
            let rt = runtime_dir(&mut live);
            let private = *runtime_dirs
                .entry(rt.clone())
                .or_insert_with(|| crate::runtime_dir::ensure_runtime_dir(Path::new(&rt)).is_ok());
            if !private {
                hidden_dir = Some(rt);
            }
            let sid = data.get("session_id").clone();
            if let Some(n) = count
                && *bash != Some(n)
            {
                lines_in.push(msys_line(n, now_s));
                *bash = Some(n);
            }
            if !lines_in.is_empty() {
                let journal = state_paths(&mut live, &sid).journal;
                for line in lines_in.drain(..) {
                    files.append(&journal, &line);
                }
            }
            let mut host = Overlay::new(&mut live, files, &sid, hidden_dir.as_deref());
            let lines = render(
                &mut host,
                RenderOptions {
                    data,
                    now: now_s,
                    blank: false,
                    session: None,
                    warning_store: WarningStore::Memory(warnings),
                    scripts: Scripts::Kept(script_state),
                },
            )?;
            let frame = frame_text(&lines);
            let same = last
                .as_ref()
                .is_some_and(|(f, c, r)| *f == frame && *c == columns && *r == rows);
            let placed = if same { None } else { placements(&mut host) };
            drop(host);
            Ok::<_, String>((frame, placed))
        }));
        if let Some(rt) = &hidden_dir {
            self.warn_once(format!(
                "gamebar: the runtime directory {rt} is not a private directory of this user; \
                 the bar draws without the shared rate limits"
            ));
        }
        match drawn {
            Ok(Ok((frame, placed))) => {
                let placements =
                    placed.or_else(|| self.last.as_ref().and_then(|l| l.placements.clone()));
                Ok(DrawnFrame {
                    frame,
                    columns,
                    rows,
                    placements,
                })
            }
            Ok(Err(e)) => Err(e),
            Err(_) => {
                self.restart_scripts();
                Err("the render failed".to_owned())
            }
        }
    }

    /// Starts the script host and the scripts' state again, after a render that panicked may have
    /// left them half changed.
    fn restart_scripts(&mut self) {
        self.scripts = ScriptHost::new();
        self.script_state = ScriptState::default();
        self.pass_started = None;
    }

    /// The Git Bash count, taken at most once per [`MSYS_TTL`]; None when inert or off Windows.
    fn bash_count(&mut self, now: Instant) -> Option<usize> {
        if self.config.inert {
            return None;
        }
        if self
            .bash_at
            .is_some_and(|t| now.saturating_duration_since(t) < self.msys_ttl)
        {
            return self.bash;
        }
        self.bash_at = Some(now);
        (self.config.count_bash)()
    }
}

/// The journal line for a bash count `n`, which the render folds into
/// `sys.zombies`.
fn msys_line(n: usize, now_s: f64) -> Vec<u8> {
    events::journal_line("msys", &serde_json::json!({ "msys": { "n": n } }), now_s)
}

/// The instant of the clock's next whole second.
fn next_whole_second(clock: fn() -> f64) -> Instant {
    let t = clock();
    Instant::now() + Duration::from_secs_f64((1.0 - (t - t.floor())).clamp(0.001, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(inert: bool) -> Config {
        Config {
            package_root: ".".into(),
            base_env: Arc::new(HashMap::new()),
            inert,
            render: render_session,
            clock: wall_clock,
            count_bash: || Some(3),
            git: GitCommand::default(),
            git_ttl: GIT_TTL,
            version: "4.0.0".into(),
            placed: None,
            recheck: version::RECHECK,
            lower_priority: false,
        }
    }

    fn bar(config: Config) -> Bar {
        Bar::new(config, Out::new(Box::new(io::sink())), Rendering::default())
    }

    #[test]
    fn only_a_bar_that_is_not_inert_counts_shells() {
        assert_eq!(bar(config(false)).bash_count(Instant::now()), Some(3));
        assert_eq!(bar(config(true)).bash_count(Instant::now()), None);
    }

    #[test]
    fn the_shell_count_is_taken_at_most_once_per_its_time_to_live() {
        let mut b = bar(config(false));
        let t0 = Instant::now();
        assert_eq!(b.bash_count(t0), Some(3));
        b.bash = Some(3);
        b.config.count_bash = || Some(9);
        assert_eq!(b.bash_count(t0 + MSYS_TTL / 2), Some(3));
        assert_eq!(b.bash_count(t0 + MSYS_TTL), Some(9));
    }

    #[test]
    fn a_shell_count_is_a_journal_line_the_fold_reads() {
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("gamebar_s.json.jsonl");
        std::fs::write(journal, msys_line(4, 12.5)).unwrap();
        let env: HashMap<String, String> = [(
            "GAMEBAR_RUNTIME_DIR".to_owned(),
            dir.path().to_string_lossy().into_owned(),
        )]
        .into();
        let mut host = LiveHost::new("/", Arc::new(HashMap::new()), env);
        let data = gamebar_core::obj! { "session_id" => "s" };
        let st = gamebar_core::metrics::tasks::load_state(&mut host, &data).unwrap();
        assert_eq!(st.get("msys").get("n").as_num(), Some(4.0));
    }

    #[test]
    fn a_render_thread_that_panics_still_says_it_is_done() {
        let (signal, signals) = mpsc::channel();
        let ended = std::thread::spawn(move || {
            let _done = DoneOnDrop(signal);
            panic!("a render thread fails outside a render");
        })
        .join();
        assert!(ended.is_err());
        assert!(matches!(signals.try_recv(), Ok(Signal::Done)));
    }

    #[test]
    fn a_broken_output_says_so_once_and_writes_no_more() {
        /// Fails its first write and counts every write after it.
        struct BreaksOnce(Arc<Mutex<usize>>);
        impl Write for BreaksOnce {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                let mut n = self.0.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                }
                Ok(b.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let writes = Arc::new(Mutex::new(0));
        let out = Out::new(Box::new(BreaksOnce(Arc::clone(&writes))));
        let (signal, signals) = mpsc::channel();
        out.tell_on_break(signal);
        assert!(!out.say(&BarLine::Keepalive { stuck_ms: 0 }));
        assert!(out.is_broken());
        assert!(!out.say(&BarLine::Keepalive { stuck_ms: 0 }));
        assert_eq!(*writes.lock().unwrap(), 1);
        assert!(matches!(signals.try_recv(), Ok(Signal::Gone)));
        assert!(signals.try_recv().is_err());
    }
}
