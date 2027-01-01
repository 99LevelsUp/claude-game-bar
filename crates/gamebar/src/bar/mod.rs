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
//! - the render thread, with a stack of [`RENDER_STACK`], makes every core call. It
//!   draws on each change and at each whole second, at most once per [`MIN_GAP`], and sends a
//!   frame only when its bytes or its size differ from the last one sent. In between it goes on
//!   with what moves in the skin ([`show`]), as often.
//!
//! The mod's hook events ([`events`]) become lines of the session's journal, which the render folds
//! into the session's state. What sessions measure for each other (git, the pull request, the Git
//! Bash count) comes from a thread of its own ([`shared`]) while a render demands it.
//!
//! Renders go through an [`overlay::Overlay`]: the session's own files live in memory, so the
//! process leaves none on disk. The account's shared rate file is updated under its lock by a
//! fourth thread ([`crate::rates_writer`]), so no render waits for the lock. The
//! runtime directory is made and checked before the first render that uses it; one that is not
//! private is hidden from every render, with a warning.
//!
//! Skins are downloaded and updated by a thread of its own as well ([`keeper`]), and another one
//! answers what the user asks for with `/game-bar` ([`command`]).
//!
//! When stdin closes or stdout breaks, the render thread finishes the render it is in, so no write
//! is left half done, and the process exits; a render that does not finish within [`EXIT_GRACE`]
//! is left to the process's end.

mod command;
pub mod effort;
pub mod events;
mod gh;
mod git;
mod keeper;
pub mod lines;
pub mod overlay;
pub mod payload;
pub mod render;
pub mod shared;
pub mod show;
mod skins_tab;
pub mod version;
mod window;

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gamebar_core::dirs::{runtime_dir, state_paths, user_dir};
use gamebar_core::glyph_sets::{GlyphSets, terminal};
use gamebar_core::host::{Host, env_get};
use gamebar_core::json::text;
use gamebar_core::metrics::catalogue::Source;
use gamebar_core::metrics::registry::Registry;
use serde_json::Value;

use crate::host::{FORWARDED_ENV, LiveHost};
use crate::install::fetch_bin;
use crate::install::folders::collect;
use crate::install::pins::Pin;
use crate::install::verify::{self, Key};
use crate::rates_writer::RatesWriter;
use crate::settings::note_told;
use crate::skins::download::Server;
use crate::tool::ToolCommand;

use command::{Again, Asked, Commands, REPORT, clean_to, is_debug};
use keeper::{Keeper, Task};
use lines::{BarLine, MAX_LINE, PROTOCOL, ShimLine};
use overlay::{Overlay, SessionFiles};
use payload::ModSession;
use render::{DrawnFrame, frame_text};
use shared::{SharedSources, Tools, Wants};
use show::Show;
use window::{Seen, Windows};

/// The stack of the render thread. A skin nests its elements, and the default 2 MiB of a spawned
/// thread leaves little room for walking them.
pub const RENDER_STACK: usize = 8 << 20;

/// How often the shim gets a keepalive line.
pub const KEEPALIVE: Duration = Duration::from_secs(1);

/// The least time between two renders: at most 10 a second.
pub const MIN_GAP: Duration = Duration::from_millis(100);

/// How long a render may go on after stdin closed or stdout broke before the process ends anyway:
/// under a second, so no process outlives its session by more.
pub const EXIT_GRACE: Duration = Duration::from_millis(800);

/// The default of `GAMEBAR_GIT_TTL` and `GAMEBAR_MSYS_TTL`: the least time between two
/// measurements of git and of the Git Bash count.
pub const SHARED_TTL: Duration = Duration::from_secs(4);

/// How often an installed binary looks whether it still is.
const INSTALLED: Duration = Duration::from_secs(1);

/// How long a session draws before it says that glyphs can be chosen: by then it has the session's
/// variables, and the settings for sure.
const GLYPHS_AFTER: Duration = Duration::from_secs(3);

/// The longest the render thread sleeps between looks at its timers.
const WAKE: Duration = Duration::from_millis(250);

/// What one render draws.
pub struct RenderInput<'a> {
    /// The session's metrics: a render demands those it draws and collects them.
    pub metrics: &'a mut Registry,
    /// The session's payload.
    pub data: Value,
    /// Seconds since the epoch, with a fraction.
    pub now: f64,
    /// The status line's width, and the rows an answer may take.
    pub columns: u32,
    pub rows: u32,
    /// How often this session's process was ended because a render did not end.
    pub hangs: u32,
    /// The session's skin.
    pub show: Option<&'a mut Show>,
}

/// The render: a session's lines, without newlines, through the host.
pub type RenderFn = fn(&mut dyn Host, RenderInput<'_>) -> Result<Vec<String>, String>;

/// Everything the process runs with, read once at its start. Only [`Config::from_process`] reads
/// the process's environment, so tests can run a bar in-process with settings of their own.
pub struct Config {
    /// The process's environment, which every render's variables go over.
    pub base_env: Arc<HashMap<String, String>>,
    pub render: RenderFn,
    /// The time renders draw at, in seconds since the epoch.
    pub clock: fn() -> f64,
    /// How git is started.
    pub git: ToolCommand,
    /// How gh is started; None when `GAMEBAR_INERT=1`, as it uses the network.
    pub gh: Option<ToolCommand>,
    /// Where skins and the version that the mod wants are downloaded from; None when
    /// `GAMEBAR_INERT=1`.
    pub server: Option<Server>,
    /// Counts the live Git Bash shells; None off Windows and when `GAMEBAR_INERT=1`.
    pub count_bash: Option<fn() -> Option<usize>>,
    /// `GAMEBAR_GIT_TTL` and `GAMEBAR_MSYS_TTL`.
    pub git_ttl: Duration,
    pub msys_ttl: Duration,
    /// This binary's version, the version folder it runs from, and how often a process that is
    /// behind the mod's version looks for that version again.
    pub version: String,
    pub placed: Option<crate::identity::Placed>,
    /// The binary to compare with its manifest before anything is drawn; None for one that was not
    /// installed.
    pub exe: Option<PathBuf>,
    /// The key that the versions to hand over to are signed with.
    pub key: Option<Key>,
    pub recheck: Duration,
    /// Whether the process lowers its own priority once its hello is out (off for a bar served
    /// inside another program, such as a test).
    pub lower_priority: bool,
}

impl Config {
    /// The settings from this process's environment.
    pub fn from_process() -> Config {
        Config::from_vars(crate::host::process_env())
    }

    fn from_vars(vars: HashMap<String, String>) -> Config {
        let get = |k: &str| vars.get(k).filter(|v| !v.is_empty()).cloned();
        // `measure` is `1` but for the Git Bash count, whose cost `cargo xtask measure` is to see.
        let mode = vars.get("GAMEBAR_INERT").map(String::as_str);
        let inert = matches!(mode, Some("1" | "measure"));
        let counts = cfg!(windows) && mode != Some("1");
        let ttl = |k: &str| crate::env::env_millis(get(k).as_deref(), SHARED_TTL);
        let (git_ttl, msys_ttl) = (ttl("GAMEBAR_GIT_TTL"), ttl("GAMEBAR_MSYS_TTL"));
        let count: fn() -> Option<usize> = crate::procs::msys_count;
        let placed = crate::identity::current().placed;
        Config {
            base_env: Arc::new(vars),
            render: render::render,
            clock: wall_clock,
            git: ToolCommand::git(),
            gh: (!inert).then(ToolCommand::gh),
            server: (!inert).then(Server::github),
            count_bash: counts.then_some(count),
            git_ttl,
            msys_ttl,
            version: crate::VERSION.to_owned(),
            exe: placed.is_some().then(crate::identity::current_exe),
            // Without it no other version is looked for, downloaded or removed.
            placed: placed.filter(|_| !inert),
            key: verify::OWNER,
            recheck: version::RECHECK,
            lower_priority: true,
        }
    }
}

/// The real clock: seconds since the epoch, to the millisecond.
pub fn wall_clock() -> f64 {
    crate::now_ms() as f64 / 1000.0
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
        let (out, signal, events) = (out.clone(), signal.clone(), events.clone());
        std::thread::Builder::new()
            .name("gamebar-render".into())
            .stack_size(RENDER_STACK)
            .spawn(move || {
                // Sent however the thread ends, a panic outside a render's own guard included:
                // serve then returns, the process ends and the mod starts the next one.
                let _done = DoneOnDrop(signal);
                let to = events.clone();
                let wake = move || {
                    let _ = to.send(Inbox::Wake);
                };
                let again = move || {
                    let _ = events.send(Inbox::ChooseAgain);
                };
                let show = Show::new(Arc::new(wake));
                let mut bar = Bar::new(config, out, rendering, show, Arc::new(again));
                bar.run(&inbox);
                bar.show.end();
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
    /// The skin has something to go on with.
    Wake,
    /// The user chose a skin.
    ChooseAgain,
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

/// The most journal lines kept while nothing renders.
const MAX_PENDING: usize = 10_000;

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
    files: SessionFiles,
    metrics: Registry,
    show: Show,
    keeper: Keeper,
    commands: Commands,
    windows: Windows,
    /// The second in which the settings window was last looked after.
    window_at: f64,
    /// Whether the keeper knows the user's directory.
    is_kept: bool,
    started: Instant,
    /// Whether the user was told, now or before, that the terminal's glyphs can be chosen.
    is_glyphs_told: bool,
    hangs: u32,
    /// Each runtime directory checked, and whether it is private.
    runtime_dirs: HashMap<String, bool>,
    /// When the process, behind the version the mod wants, looks for it again.
    behind: Option<(String, Instant)>,
    /// The download of that version, and when the next one may begin.
    fetching: Option<JoinHandle<Result<bool, String>>>,
    fetch_at: Instant,
    /// When an installed binary last looked whether it still is.
    seen_installed: Instant,
    /// The binary to restart into has been named: the process ends.
    restarting: bool,
    /// Journal lines not yet in the journal: the events since the last render.
    pending: VecDeque<Vec<u8>>,
    shared: SharedSources,
    /// Keeps the version folder that the binary runs from in use.
    pin: Option<Pin>,
    /// The last frame and the last error sent since it.
    last: Option<DrawnFrame>,
    last_error: Option<String>,
    warned: Vec<String>,
}

impl Bar {
    fn new(config: Config, out: Out, rendering: Rendering, show: Show, again: Again) -> Bar {
        let server = config.server.clone();
        let keeper = Keeper::start(server, config.clock, Arc::clone(&again), out.clone());
        let windows = Windows::new(out.clone());
        Bar {
            behind: None,
            fetching: None,
            fetch_at: Instant::now(),
            seen_installed: Instant::now(),
            restarting: false,
            pending: VecDeque::new(),
            shared: SharedSources::start(Tools {
                git: config.git.clone(),
                gh: config.gh.clone(),
                count_bash: config.count_bash,
                git_ttl: config.git_ttl,
                msys_ttl: config.msys_ttl,
                clock: config.clock,
            }),
            own_env: config
                .base_env
                .iter()
                .filter(|(k, _)| FORWARDED_ENV.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            commands: Commands::start(keeper.clone(), again, windows.clone(), out.clone()),
            windows,
            window_at: 0.0,
            keeper,
            is_kept: false,
            started: Instant::now(),
            is_glyphs_told: false,
            config,
            out,
            rendering,
            rates: RatesWriter::new(),
            greeting: Greeting::Waiting,
            site: None,
            session: ModSession::default(),
            files: SessionFiles::new(),
            metrics: Registry::new(),
            show,
            hangs: 0,
            runtime_dirs: HashMap::new(),
            pin: None,
            last: None,
            last_error: None,
            warned: Vec::new(),
        }
    }

    /// Checks the binary that was installed, says that it is in use, and has old versions removed.
    fn settle_in(&mut self) {
        let Some(exe) = &self.config.exe else {
            return;
        };
        if let Err(why) = verify::undamaged(exe) {
            self.refuse(&format!(
                "the bar's binary is damaged: {why}; run: {}",
                verify::install_command(&self.config.version)
            ));
            return;
        }
        self.pin = exe.parent().and_then(|folder| Pin::take(folder).ok());
        // Without a pin nobody could tell that this one is in use.
        if let Some(placed) = self.config.placed.clone().filter(|_| self.pin.is_some()) {
            let remove_old = move || {
                let _ = collect(&placed.install_dir, crate::now_ms());
            };
            let _ = std::thread::Builder::new()
                .name("gamebar-collect".into())
                .spawn(remove_old);
        }
    }

    /// Whether the binary was installed and is no more: whoever removes it takes its manifest first
    /// and waits for the bars to end.
    fn is_uninstalled(&mut self) -> bool {
        let Some(exe) = &self.config.exe else {
            return false;
        };
        if self.seen_installed.elapsed() < INSTALLED {
            return false;
        }
        self.seen_installed = Instant::now();
        let manifest = exe.with_file_name(verify::MANIFEST).symlink_metadata();
        manifest.is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    }

    fn run(&mut self, inbox: &Receiver<Inbox>) {
        self.settle_in();
        // Something to draw that the shim has not seen: the first frame, or a change.
        let mut dirty = true;
        let mut is_woken = false;
        let mut next_tick = Instant::now();
        let mut last_cycle: Option<Instant> = None;
        loop {
            if self.out.is_broken() || self.restarting || self.is_uninstalled() {
                return;
            }
            self.take_fetched();
            if let Some((wanted, at)) = self.behind.clone()
                && Instant::now() >= at
            {
                self.want_version(&wanted);
                continue;
            }
            dirty |= self.take_news();
            let now = Instant::now();
            let earliest = last_cycle.map_or(now, |t| t + MIN_GAP);
            let refresh_at = if dirty { now } else { next_tick };
            let wake = if is_woken {
                Some(now)
            } else {
                self.show.next_wake()
            };
            let due = wake.map_or(refresh_at, |at| at.min(refresh_at));
            let due = due.max(earliest);
            if self.drawable() && now >= due {
                is_woken = false;
                self.rendering.set(Some(now));
                if now >= refresh_at {
                    self.cycle();
                    dirty = self.show.take_unsettled();
                    next_tick = next_whole_second(self.config.clock);
                } else {
                    self.go_on();
                }
                self.rendering.set(None);
                self.show.note_ready(due);
                self.tell_of_skin();
                last_cycle = Some(Instant::now());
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
                    Inbox::Wake => is_woken = true,
                    Inbox::ChooseAgain => {
                        self.show.choose_again();
                        dirty = true;
                    }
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

    /// Keeps a journal line for the next render. A bar with no room to draw in renders nothing, so
    /// the oldest lines go past [`MAX_PENDING`].
    fn remember(&mut self, line: Vec<u8>) {
        if self.pending.len() == MAX_PENDING {
            self.pending.pop_front();
        }
        self.pending.push_back(line);
    }

    fn drawable(&self) -> bool {
        self.greeting == Greeting::Spoken && self.site.is_some() && self.session.id.is_some()
    }

    /// Takes in one line of the shim; true when it changed what is drawn.
    fn take_line(&mut self, line: ShimLine) -> bool {
        match (self.greeting, line) {
            (Greeting::Refused, _) => false,
            (
                Greeting::Waiting,
                ShimLine::Hello {
                    protocol,
                    version,
                    hangs,
                    development,
                },
            ) if protocol == PROTOCOL => {
                self.greeting = Greeting::Spoken;
                self.show.is_development = development;
                self.hangs = hangs;
                if let Some(wanted) = version {
                    self.want_version(&wanted);
                }
                true
            }
            (
                Greeting::Waiting,
                ShimLine::Hello {
                    protocol, version, ..
                },
            ) => {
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
                self.refuse("the bar's mod did not start with hello; update both");
                false
            }
            (Greeting::Spoken, ShimLine::Hello { .. }) => false,
            (Greeting::Spoken, ShimLine::Site { columns, max_rows }) => {
                self.site = Some((columns, max_rows));
                true
            }
            (Greeting::Spoken, ShimLine::Event { name, ev }) => {
                let ts = (self.config.clock)();
                self.remember(events::journal_line(&name, &events::slim(&ev), ts));
                if events::may_change_git(&name, &ev) {
                    self.shared.changed();
                }
                true
            }
            (Greeting::Spoken, ShimLine::Command { id, args }) => {
                self.answer(id, args);
                false
            }
            (Greeting::Spoken, line) => self.session.apply(&line),
        }
    }

    /// Answers a command, or has it answered.
    fn answer(&self, id: u32, args: String) {
        if is_debug(&args) {
            let text = &clean_to(&self.show.report(), REPORT);
            let has_window = false;
            self.out.say(&BarLine::Reply {
                id,
                text,
                has_window,
            });
            return;
        }
        let base = Arc::clone(&self.config.base_env);
        let mut host = LiveHost::new(base, self.session_env());
        self.commands.send(Asked {
            id,
            args,
            user_dir: user_dir(&mut host).into(),
            own: env_get(&host, "SKIN").filter(|name| !name.is_empty()),
            terminal: terminal(&host),
            has_own_glyphs: GlyphSets::own(&host).is_some(),
            at: Instant::now(),
        });
    }

    /// Settles which binary draws: this one, the installed one of version `wanted` (answered with
    /// `restart`, after which the process ends), or this one behind, looking again later.
    fn want_version(&mut self, wanted: &str) {
        let (own, placed) = (&self.config.version, self.config.placed.as_ref());
        match version::look_up(wanted, own, placed, self.config.key.as_ref()) {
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
                self.fetch(wanted);
            }
        }
    }

    /// Has version `wanted` downloaded for the install that this binary is in.
    fn fetch(&mut self, wanted: &str) {
        let config = &self.config;
        let (Some(server), Some(key), Some(placed)) = (&config.server, config.key, &config.placed)
        else {
            return;
        };
        if self.fetching.is_some() || Instant::now() < self.fetch_at {
            return;
        }
        let (server, dir, wanted) = (
            server.clone(),
            placed.install_dir.clone(),
            wanted.to_owned(),
        );
        self.fetching = std::thread::Builder::new()
            .name("gamebar-fetch".into())
            .spawn(move || fetch_bin::fetch(&dir, &wanted, &server, &key))
            .ok();
    }

    /// Takes over what came of a download that ended.
    fn take_fetched(&mut self) {
        let Some(ended) = self.fetching.take_if(|f| f.is_finished()) else {
            return;
        };
        let came = ended.join().unwrap_or_else(|_| Err("it failed".into()));
        let Some((wanted, at)) = &mut self.behind else {
            return;
        };
        match came {
            Ok(true) => {
                *at = Instant::now();
                // Should it be gone again by then, it is not downloaded over and over.
                self.fetch_at = Instant::now() + fetch_bin::RETRY;
            }
            // Another process downloads it.
            Ok(false) => {}
            Err(why) => {
                let install = verify::install_command(wanted);
                let text = format!(
                    "gamebar: version {wanted} is not installed: {why}; it is tried again, or \
                     run: {install}"
                );
                self.fetch_at = Instant::now() + fetch_bin::RETRY;
                self.warn_once(text);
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
            self.shared.want(Wants::default()); // what is not drawn is not measured
            self.show.hide();
            Ok(DrawnFrame {
                frame: String::new(),
                columns,
                rows,
            })
        } else {
            self.draw(payload, columns, rows, second)
        };
        self.send(outcome);
        if self.windows.draws(self.show.settable()) || second != self.window_at {
            self.window_at = second;
            // By what was read just now: another session may have chosen meanwhile.
            if self.tell_window() {
                self.tell_of_glyphs();
            }
        }
    }

    /// Goes on with what moves in the skin and sends what changed.
    fn go_on(&mut self) {
        let Some((columns, rows)) = self.site else {
            return;
        };
        if rows == 0 {
            self.show.hide();
            return;
        }
        let show = &mut self.show;
        let lines = catch_unwind(AssertUnwindSafe(|| show.go_on()));
        let outcome = match lines {
            Ok(None) => return,
            Ok(Some(lines)) => Ok(DrawnFrame {
                frame: frame_text(&lines),
                columns,
                rows,
            }),
            Err(_) => Err(self.render_failed()),
        };
        self.send(outcome);
    }

    /// What a render that panicked leaves is not used again.
    fn render_failed(&mut self) -> String {
        self.show.drop_skin();
        "the render failed".to_owned()
    }

    /// Says what the settings window shows when that changed, whether or not anything is drawn. False
    /// when the settings cannot be read.
    fn tell_window(&self) -> bool {
        let base = Arc::clone(&self.config.base_env);
        let mut host = LiveHost::new(base, self.session_env());
        let dir = user_dir(&mut host);
        let own = env_get(&host, "SKIN").filter(|name| !name.is_empty());
        let seen = Seen {
            terminal: &terminal(&host),
            has_own_glyphs: GlyphSets::own(&host).is_some(),
            own: own.as_deref(),
        };
        self.windows.tell(Path::new(&dir), &seen).is_ok()
    }

    /// Says, once for each terminal, that its glyphs can be chosen.
    fn tell_of_glyphs(&mut self) {
        let is_time = self.started.elapsed() >= GLYPHS_AFTER && self.show.could_use_more();
        if self.is_glyphs_told || !is_time {
            return;
        }
        let (Some(terminal), Some(dir)) = (self.windows.undecided(), self.show.user_dir()) else {
            return;
        };
        let is_first = note_told(dir, &format!("glyphs-{terminal}"));
        self.is_glyphs_told = true;
        if is_first {
            self.warn_once(
                "gamebar: if the bar shows empty boxes or question marks, this terminal lacks some \
                 glyphs; switch those off in /game-bar settings glyphs"
                    .to_owned(),
            );
        }
    }

    /// Says what the user should know of the skin, and when it is another one.
    fn tell_of_skin(&mut self) {
        for text in self.show.take_warnings() {
            self.warn_once(format!("gamebar: {text}"));
        }
        if let Some(dir) = self.show.user_dir().filter(|_| !self.is_kept) {
            self.keeper.send(Task::Start(dir.to_owned()));
            self.is_kept = true;
        }
        if let Some(name) = self.show.take_missing() {
            self.keeper.send(Task::Fetch(name));
        }
        if self.show.take_chosen_anew() {
            self.hangs = 0;
            self.out.say(&BarLine::Chosen);
        }
    }

    fn send(&mut self, outcome: Result<DrawnFrame, String>) {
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
        payload: Value,
        columns: u32,
        rows: u32,
        now_s: f64,
    ) -> Result<DrawnFrame, String> {
        let env = self.session_env();
        let base = Arc::clone(&self.config.base_env);
        let render = self.config.render;
        let rates = &self.rates;
        let (files, runtime_dirs) = (&mut self.files, &mut self.runtime_dirs);
        let (metrics, show, hangs) = (&mut self.metrics, &mut self.show, self.hangs);
        let mut lines_in = std::mem::take(&mut self.pending);
        let (mut hidden_dir, mut shared_dir) = (None, None);
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            let mut live = LiveHost::new(base, env).with_rates(rates);
            let rt = runtime_dir(&mut live);
            let private = *runtime_dirs
                .entry(rt.clone())
                .or_insert_with(|| crate::runtime_dir::ensure_runtime_dir(Path::new(&rt)).is_ok());
            if private {
                shared_dir = Some(PathBuf::from(rt));
            } else {
                hidden_dir = Some(rt);
            }
            let sid = text(&payload["session_id"]).to_owned();
            if !lines_in.is_empty() {
                let journal = state_paths(&mut live, &sid).journal;
                for line in lines_in.drain(..) {
                    files.append(&journal, &line);
                }
            }
            let mut host = Overlay::new(&mut live, files, &sid, hidden_dir.as_deref());
            let input = RenderInput {
                metrics,
                data: payload,
                now: now_s,
                columns,
                rows,
                hangs,
                show: Some(show),
            };
            render(&mut host, input).map(|lines| frame_text(&lines))
        }));
        self.shared.want(Wants {
            dir: shared_dir,
            cwd: self.session.cwd.clone().unwrap_or_default(),
            repo: self
                .session
                .remote
                .as_deref()
                .and_then(payload::parse_remote),
            git: self.metrics.wants(Source::Git),
            pr: self.metrics.wants(Source::PullRequest),
            bash: self.metrics.wants(Source::GitBash),
        });
        if let Some(rt) = &hidden_dir {
            self.warn_once(format!(
                "gamebar: the runtime directory {rt} is not a private directory of this user; \
                 the bar draws without what sessions share there"
            ));
        }
        match drawn {
            Ok(Ok(frame)) => Ok(DrawnFrame {
                frame,
                columns,
                rows,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(self.render_failed()),
        }
    }

    /// Hands the readings that came to the metrics; true when there were any.
    fn take_news(&mut self) -> bool {
        let news = self.shared.take();
        for n in &news {
            // One of the directory the session has left is no longer the session's.
            let is_here = self.session.cwd.as_deref().unwrap_or_default() == n.cwd;
            if is_here || !n.source.is_of_folder() {
                let r = &n.reading;
                self.metrics
                    .push(n.source, r.at, r.failures, r.every, &r.value);
            }
        }
        !news.is_empty()
    }
}

/// The instant of the clock's next whole second.
fn next_whole_second(clock: fn() -> f64) -> Instant {
    let t = clock();
    Instant::now() + Duration::from_secs_f64((1.0 - (t - t.floor())).clamp(0.001, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            base_env: Arc::new(HashMap::new()),
            render: render::render,
            clock: wall_clock,
            git: ToolCommand::git(),
            gh: None,
            server: None,
            count_bash: None,
            git_ttl: SHARED_TTL,
            msys_ttl: SHARED_TTL,
            version: "4.0.0".into(),
            placed: None,
            exe: None,
            key: None,
            recheck: version::RECHECK,
            lower_priority: false,
        }
    }

    fn bar(config: Config) -> Bar {
        let out = Out::new(Box::new(io::sink()));
        let show = Show::new(Arc::new(|| ()));
        Bar::new(config, out, Rendering::default(), show, Arc::new(|| ()))
    }

    #[test]
    fn an_inert_bar_asks_no_network_and_counts_no_processes() {
        let of = |vars: &[(&str, &str)]| {
            let vars = vars.iter().map(|(k, v)| ((*k).into(), (*v).into()));
            Config::from_vars(vars.collect())
        };
        let inert = of(&[("GAMEBAR_INERT", "1"), ("GAMEBAR_GIT_TTL", "7000")]);
        assert!(inert.gh.is_none() && inert.server.is_none() && inert.count_bash.is_none());
        assert_eq!(inert.git_ttl, Duration::from_secs(7));
        let measured = of(&[("GAMEBAR_INERT", "measure")]);
        assert!(measured.gh.is_none() && measured.server.is_none());
        assert_eq!(measured.count_bash.is_some(), cfg!(windows));
        let live = of(&[]);
        assert!(live.gh.is_some() && live.server.is_some());
        assert_eq!(live.count_bash.is_some(), cfg!(windows));
    }

    #[test]
    fn lines_waiting_for_a_render_are_bounded() {
        let mut b = bar(config());
        for i in 0..MAX_PENDING + 2 {
            b.remember(i.to_string().into_bytes());
        }
        assert_eq!(b.pending.len(), MAX_PENDING);
        assert_eq!(b.pending[0], b"2");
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
