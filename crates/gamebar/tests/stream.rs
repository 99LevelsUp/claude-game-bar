//! The daemon's frame stream: a connection held open on which a client sends a session's updates
//! and the daemon sends its frames.
//!
//! Every daemon here runs in this process, in its own temporary runtime, user and home
//! directories with an install id of its own, inert and with the reaper off, so it never reaches
//! the live daemon or any process of the machine. It is stopped and joined when its guard drops.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

use gamebar::daemon::stream::{MAX_STREAMS, MIN_GAP};
use gamebar::daemon::{
    self, Answer, Config, Exit, Request, StreamFrame, StreamMessage, StreamOpen, StreamUpdate,
};
use gamebar::host::{FORWARDED_ENV, LiveHost};
use gamebar::identity::{self, Placed};
use gamebar::install::Record;
use gamebar::ipc::{self, Conn, MessageReader, Server};
use gamebar_core::host::{DirEntry, Host};
use gamebar_core::js::{Obj, Value, json_stringify, parse_int, string_to_number};
use gamebar_core::render::{RenderOptions, ScriptState, Scripts, WarningStore, render_session};
use gamebar_core::replay::{Case, CaseHost, PackageFiles};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A temporary root with a runtime, a user and a home directory, and an install id of its own.
struct Sandbox {
    root: tempfile::TempDir,
    id: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = tempfile::Builder::new()
            .prefix("gamebar-stream-test-")
            .tempdir()
            .unwrap();
        let id = identity::install_id(Path::new(&format!(
            "stream-test-{tag}-{}-{n}",
            std::process::id()
        )));
        let sb = Sandbox { root, id };
        for d in [sb.rt(), sb.user(), sb.home()] {
            fs::create_dir_all(&d).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(sb.rt(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        sb
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn rt(&self) -> PathBuf {
        self.path().join("rt")
    }

    fn user(&self) -> PathBuf {
        self.path().join("user")
    }

    fn home(&self) -> PathBuf {
        self.path().join("home")
    }

    /// The config of a daemon of this sandbox: inert, the reaper off, the checkout as its package,
    /// drawing with `render`.
    fn config(&self, render: daemon::RenderFn) -> Config {
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        let vars: HashMap<String, String> = [
            ("GAMEBAR_RUNTIME_DIR", s(self.rt())),
            ("GAMEBAR_USER_DIR", s(self.user())),
            ("HOME", s(self.home())),
            ("USERPROFILE", s(self.home())),
            ("GAMEBAR_INSTALL_ID", self.id.clone()),
            ("GAMEBAR_INERT", "1".into()),
            ("GAMEBAR_MSYS_REAP", "0".into()),
            ("GAMEBAR_MSYS_REAP_AGE", "86400000".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let mut config = Config::from_vars(vars, ipc::current_user().unwrap());
        config.package_root = repo_root().to_string_lossy().into_owned();
        config.render = render;
        config
    }

    fn ask(&self, request: &Request) -> io::Result<Answer> {
        daemon::request(
            &self.id,
            &self.rt(),
            request,
            Instant::now() + Duration::from_secs(5),
        )
    }

    fn sessions(&self) -> usize {
        match self.ask(&Request::Status).unwrap() {
            Answer::Status(s) => s.sessions,
            other => panic!("{other:?}"),
        }
    }

    fn wait_ready(&self) {
        let end = Instant::now() + Duration::from_secs(15);
        while !matches!(self.ask(&Request::Status), Ok(Answer::Status(_))) {
            assert!(Instant::now() < end, "the daemon never answered");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Starts a daemon of this sandbox with `config` and waits until it answers.
    fn start(&self, config: Config) -> InProcess {
        let d = self.start_unasked(config);
        self.wait_ready();
        d
    }

    /// Starts a daemon of this sandbox with `config` and waits until its endpoint takes a
    /// connection, asking it nothing (an answer can retire a daemon whose install moved on).
    fn start_unasked(&self, config: Config) -> InProcess {
        let stop = Arc::clone(&config.stop);
        let d = InProcess {
            stop,
            thread: Some(std::thread::spawn(move || daemon::serve(config))),
        };
        let end = Instant::now() + Duration::from_secs(15);
        while ipc::connect(
            &self.id,
            &self.rt(),
            Instant::now() + Duration::from_secs(1),
        )
        .is_err()
        {
            assert!(Instant::now() < end, "the daemon never listened");
            std::thread::sleep(Duration::from_millis(20));
        }
        d
    }

    fn open(&self, open: StreamOpen) -> Client {
        let mut writer = ipc::connect(
            &self.id,
            &self.rt(),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        writer
            .send(
                &Request::Stream(open).encode(),
                Instant::now() + Duration::from_secs(5),
            )
            .unwrap();
        let reader = MessageReader::new(writer.try_clone().unwrap());
        Client { writer, reader }
    }
}

/// A daemon run in this process, stopped and joined when dropped.
struct InProcess {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Exit>>,
}

impl InProcess {
    /// Waits up to `within` for the daemon to stop on its own and says why it did.
    fn stopped_within(mut self, within: Duration) -> Option<Exit> {
        let end = Instant::now() + within;
        while !self.thread.as_ref().unwrap().is_finished() {
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(self.thread.take().unwrap().join().unwrap())
    }
}

impl Drop for InProcess {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A stream's client end.
struct Client {
    writer: Conn,
    reader: MessageReader,
}

impl Client {
    fn update(&mut self, u: &StreamUpdate) -> io::Result<()> {
        self.writer
            .send(&u.encode(), Instant::now() + Duration::from_secs(5))
    }

    /// The next message, or None when none came within `within`.
    fn next(&mut self, within: Duration) -> io::Result<Option<StreamMessage>> {
        let bytes = self
            .reader
            .next(Instant::now() + within, Duration::from_secs(5))?;
        Ok(bytes.map(|b| StreamMessage::decode(&b).unwrap()))
    }

    fn frame(&mut self) -> StreamFrame {
        match self.next(Duration::from_secs(10)).unwrap() {
            Some(StreamMessage::Frame(f)) => f,
            other => panic!("not a frame: {other:?}"),
        }
    }

    /// Whether the daemon closes the stream within `within`, every message before that dropped.
    fn closed_within(&mut self, within: Duration) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            match self.next(Duration::from_millis(100)) {
                Ok(_) => {}
                Err(_) => return true,
            }
        }
        false
    }
}

/// A statusLine payload for session `sid` with `extra` fields.
fn payload(sid: &str, extra: serde_json::Value) -> String {
    let mut v = serde_json::json!({ "session_id": sid });
    if let serde_json::Value::Object(extra) = extra {
        v.as_object_mut().unwrap().extend(extra);
    }
    v.to_string()
}

fn open_at(sid: &str, extra: serde_json::Value, columns: u32, rows: u32) -> StreamOpen {
    StreamOpen {
        payload: payload(sid, extra),
        columns,
        rows,
        ..StreamOpen::default()
    }
}

fn with_payload(sid: &str, extra: serde_json::Value) -> StreamUpdate {
    StreamUpdate {
        payload: Some(payload(sid, extra)),
        ..StreamUpdate::default()
    }
}

/// A render that says what it was handed: the payload's `n`, the size settings, and with
/// `counted` how often this session was drawn (kept in its script state, so an eviction starts
/// it again), with `big` a line that long.
fn echo(host: &mut LiveHost<'_>, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let env = |k: &str| host.env(k).unwrap_or_default();
    let mut lines = vec![format!(
        "n={} cols={} indent={} rows={}",
        o.data.get("n").to_js_string(),
        env("COLUMNS"),
        env("GAMEBAR_INDENT"),
        env("GAMEBAR_MAX_ROWS"),
    )];
    if o.data.get("counted").truthy() {
        let Scripts::Kept(state) = o.scripts else {
            return Err("no kept state".into());
        };
        let n = count_of(state) + 1.0;
        state.set("count", Value::Num(n));
        lines.push(format!("count={n}"));
    }
    if let Some(big) = o.data.get("big").as_num() {
        lines.push("x".repeat(big as usize));
    }
    Ok(lines)
}

fn count_of(state: &ScriptState) -> f64 {
    state
        .0
        .iter()
        .find(|(k, _)| k == "count")
        .map_or(0.0, |(_, v)| v.to_number())
}

fn first_line(f: &StreamFrame) -> &str {
    f.frame.lines().next().unwrap_or("")
}

#[test]
fn a_frame_carries_the_size_it_was_drawn_for_and_a_new_size_draws_again() {
    let sb = Sandbox::new("size");
    let _d = sb.start(sb.config(echo));
    let mut c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    let f = c.frame();
    assert_eq!((f.columns, f.rows), (80, 3));
    assert_eq!(f.frame, "n=0 cols=80 indent=0 rows=3\n");

    c.update(&StreamUpdate {
        columns: Some(60),
        rows: Some(2),
        ..StreamUpdate::default()
    })
    .unwrap();
    let f = c.frame();
    assert_eq!((f.columns, f.rows), (60, 2));
    assert_eq!(first_line(&f), "n=0 cols=60 indent=0 rows=2");

    // The session's own lower budget is kept; the frame still carries the surface's size.
    let own = StreamUpdate {
        env: Some([("GAMEBAR_MAX_ROWS".to_owned(), "1".to_owned())].into()),
        ..StreamUpdate::default()
    };
    c.update(&own).unwrap();
    let f = c.frame();
    assert_eq!((f.columns, f.rows), (60, 2));
    assert_eq!(first_line(&f), "n=0 cols=60 indent=0 rows=1");

    // The same bytes at another size go out again, tagged with the new size.
    c.update(&StreamUpdate {
        rows: Some(3),
        ..StreamUpdate::default()
    })
    .unwrap();
    let again = c.frame();
    assert_eq!((again.columns, again.rows), (60, 3));
    assert_eq!(again.frame, f.frame);

    // No row: an empty frame, without a render.
    c.update(&StreamUpdate {
        rows: Some(0),
        ..StreamUpdate::default()
    })
    .unwrap();
    let f = c.frame();
    assert_eq!((f.columns, f.rows, f.frame.as_str()), (60, 0, ""));
    assert_eq!(f.placements, None);
}

#[test]
fn a_frame_goes_out_only_when_its_bytes_change() {
    let sb = Sandbox::new("same");
    let _d = sb.start(sb.config(echo));
    let mut c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    c.frame();
    // Updates that draw the same bytes, and two whole seconds of ticks, send nothing.
    for dir in ["/a", "/b", "/c"] {
        c.update(&StreamUpdate {
            cwd: Some(Some(dir.to_owned())),
            payload: Some(payload("s", serde_json::json!({ "n": 0, "other": dir }))),
            ..StreamUpdate::default()
        })
        .unwrap();
        std::thread::sleep(MIN_GAP * 2);
    }
    let quiet = c.next(Duration::from_millis(2500)).unwrap();
    assert!(quiet.is_none(), "{quiet:?}");
    // A change goes out.
    c.update(&with_payload("s", serde_json::json!({ "n": 1 })))
        .unwrap();
    assert_eq!(first_line(&c.frame()), "n=1 cols=80 indent=0 rows=3");
}

#[test]
fn a_session_gets_at_most_ten_frames_a_second_and_its_newest_state_last() {
    let sb = Sandbox::new("rate");
    let _d = sb.start(sb.config(echo));
    let c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    let Client { mut writer, reader } = c;
    let watcher = std::thread::spawn(move || {
        let mut reader = reader;
        let mut seen = Vec::new();
        let end = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < end {
            let wake = Instant::now() + Duration::from_millis(50);
            if let Some(bytes) = reader.next(wake, Duration::from_secs(5)).unwrap()
                && let StreamMessage::Frame(f) = StreamMessage::decode(&bytes).unwrap()
            {
                seen.push((Instant::now(), first_line(&f).to_owned()));
            }
        }
        seen
    });
    // 50 changes, one every 10 ms.
    let mut last_sent = Instant::now();
    for n in 1..=50 {
        let u = with_payload("s", serde_json::json!({ "n": n }));
        writer
            .send(&u.encode(), Instant::now() + Duration::from_secs(5))
            .unwrap();
        last_sent = Instant::now();
        std::thread::sleep(Duration::from_millis(10));
    }
    let seen = watcher.join().unwrap();
    let span = last_sent.duration_since(seen[0].0);
    // The first frame, then at most one per 100 ms while the changes came, and one after.
    let most = 2 + (span.as_millis() / MIN_GAP.as_millis()) as usize;
    assert!(
        seen.len() >= 3 && seen.len() <= most,
        "{} frames in {span:?}: {:?}",
        seen.len(),
        seen.iter().map(|(_, l)| l).collect::<Vec<_>>()
    );
    let (arrived, newest) = seen.last().unwrap();
    assert_eq!(newest, "n=50 cols=80 indent=0 rows=3");
    // The newest change does not wait for the next whole second.
    assert!(
        arrived.saturating_duration_since(last_sent) < Duration::from_millis(700),
        "{:?}",
        arrived.saturating_duration_since(last_sent)
    );
}

/// How often [`counting`] drew; only the test that reads it draws with it.
static COUNTED_RENDERS: AtomicU64 = AtomicU64::new(0);

/// [`echo`], counting each render.
fn counting(host: &mut LiveHost<'_>, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    COUNTED_RENDERS.fetch_add(1, Ordering::SeqCst);
    echo(host, o)
}

#[test]
fn updates_that_draw_the_same_bytes_are_drawn_at_most_ten_times_a_second() {
    let sb = Sandbox::new("paced");
    let _d = sb.start(sb.config(counting));
    let mut c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    c.frame();
    std::thread::sleep(MIN_GAP * 2);
    let before = COUNTED_RENDERS.load(Ordering::SeqCst);
    let start = Instant::now();
    // 100 updates, one every 5 ms, none of which changes the frame.
    for i in 0..100 {
        c.update(&with_payload(
            "s",
            serde_json::json!({ "n": 0, "other": i }),
        ))
        .unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    let span = start.elapsed();
    let renders = COUNTED_RENDERS.load(Ordering::SeqCst) - before;
    // At most one per 100 ms while the updates came, one after, and one per whole second.
    let most = 2 + span.as_millis() / MIN_GAP.as_millis() + u128::from(span.as_secs() + 1);
    assert!(u128::from(renders) <= most, "{renders} renders in {span:?}");
    let quiet = c.next(Duration::from_millis(300)).unwrap();
    assert!(quiet.is_none(), "{quiet:?}");
}

#[test]
fn a_stream_outlives_the_client_deadline_and_a_one_shot_request_does_not() {
    let sb = Sandbox::new("deadline");
    let _d = sb.start(sb.config(echo));
    let mut c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    c.frame();
    std::thread::sleep(Duration::from_secs(3));
    c.update(&with_payload("s", serde_json::json!({ "n": 1 })))
        .unwrap();
    assert_eq!(first_line(&c.frame()), "n=1 cols=80 indent=0 rows=3");

    // A one-shot client that says nothing for longer than its deadline is let go.
    let mut idle = ipc::connect(&sb.id, &sb.rt(), Instant::now() + Duration::from_secs(5)).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    let late = Instant::now() + Duration::from_secs(2);
    let answered = idle
        .send(&Request::Status.encode(), late)
        .and_then(|_| idle.recv(late));
    assert!(answered.is_err(), "{answered:?}");
}

#[test]
fn a_streamed_session_is_never_evicted_and_goes_after_its_stream_closes() {
    let sb = Sandbox::new("evict");
    let mut config = sb.config(echo);
    config.unrendered_ttl = Duration::from_millis(100);
    let _d = sb.start(config);
    let mut c = sb.open(open_at(
        "held",
        serde_json::json!({ "n": 0, "counted": true }),
        80,
        3,
    ));
    // Each whole second draws the session again with the state it kept: an eviction between two
    // seconds would start its count again.
    let mut counts = Vec::new();
    while counts.len() < 4 {
        let f = c.frame();
        counts.push(f.frame.lines().nth(1).unwrap().to_owned());
    }
    assert_eq!(counts, ["count=1", "count=2", "count=3", "count=4"]);
    assert_eq!(sb.sessions(), 1);
    drop(c);
    let end = Instant::now() + Duration::from_secs(5);
    while sb.sessions() != 0 {
        assert!(Instant::now() < end, "the session outlived its ttl");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_stream_that_names_another_session_holds_it_and_lets_the_first_go() {
    let sb = Sandbox::new("switch");
    let mut config = sb.config(echo);
    config.unrendered_ttl = Duration::from_millis(100);
    let _d = sb.start(config);
    let mut c = sb.open(open_at(
        "first",
        serde_json::json!({ "n": 0, "counted": true }),
        80,
        3,
    ));
    c.frame();
    c.update(&with_payload(
        "second",
        serde_json::json!({ "n": 1, "counted": true }),
    ))
    .unwrap();
    let mut counts = Vec::new();
    while counts.len() < 3 {
        let f = c.frame();
        if first_line(&f).starts_with("n=1") {
            counts.push(f.frame.lines().nth(1).unwrap().to_owned());
        }
    }
    assert_eq!(counts, ["count=1", "count=2", "count=3"]);
    let end = Instant::now() + Duration::from_secs(5);
    while sb.sessions() != 1 {
        assert!(Instant::now() < end, "the first session is still held");
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(c);
    let end = Instant::now() + Duration::from_secs(5);
    while sb.sessions() != 0 {
        assert!(Instant::now() < end, "the second session outlived its ttl");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn an_update_sent_while_a_frame_is_written_arrives_whole_and_so_does_the_frame() {
    let sb = Sandbox::new("both");
    let _d = sb.start(sb.config(echo));
    // A frame far larger than the endpoint's buffers: the daemon is still writing it while the
    // client, reading nothing yet, writes an update larger than the buffers too.
    let big = 600_000;
    let mut c = sb.open(open_at(
        "s",
        serde_json::json!({ "n": 0, "big": big }),
        80,
        3,
    ));
    std::thread::sleep(Duration::from_millis(300));
    let pad = "y".repeat(300_000);
    c.update(&with_payload(
        "s",
        serde_json::json!({ "n": 1, "big": big, "pad": pad }),
    ))
    .unwrap();
    let first = c.frame();
    assert_eq!(first_line(&first), "n=0 cols=80 indent=0 rows=3");
    assert_eq!(first.frame.lines().nth(1).unwrap().len(), big);
    let second = c.frame();
    assert_eq!(first_line(&second), "n=1 cols=80 indent=0 rows=3");
    assert_eq!(second.frame.lines().nth(1).unwrap().len(), big);
}

#[test]
fn a_bad_message_closes_only_its_own_stream() {
    let sb = Sandbox::new("bad");
    let _d = sb.start(sb.config(echo));
    let mut good = sb.open(open_at("good", serde_json::json!({ "n": 0 }), 80, 3));
    let mut garbled = sb.open(open_at("garbled", serde_json::json!({ "n": 0 }), 80, 3));
    let mut huge = sb.open(open_at("huge", serde_json::json!({ "n": 0 }), 80, 3));
    for c in [&mut good, &mut garbled, &mut huge] {
        c.frame();
    }
    let soon = Instant::now() + Duration::from_secs(5);
    garbled.writer.send(b"not json", soon).unwrap();
    match garbled.next(Duration::from_secs(5)).unwrap() {
        Some(StreamMessage::Error(why)) => assert!(why.contains("not JSON"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(garbled.closed_within(Duration::from_secs(5)));
    let too_long = u32::try_from(ipc::MAX_MESSAGE + 1).unwrap().to_le_bytes();
    huge.writer.write_raw(&too_long, soon).unwrap();
    assert!(huge.closed_within(Duration::from_secs(5)));

    good.update(&with_payload("good", serde_json::json!({ "n": 1 })))
        .unwrap();
    assert_eq!(first_line(&good.frame()), "n=1 cols=80 indent=0 rows=3");
    assert!(matches!(sb.ask(&Request::Status), Ok(Answer::Status(_))));
}

#[test]
fn a_stream_request_that_cannot_be_read_gets_an_error_a_stream_client_reads() {
    let sb = Sandbox::new("refused");
    let _d = sb.start(sb.config(echo));
    let mut conn = ipc::connect(&sb.id, &sb.rt(), Instant::now() + Duration::from_secs(5)).unwrap();
    let soon = Instant::now() + Duration::from_secs(5);
    let no_columns = br#"{"v":1,"kind":"stream","payload":"{\"session_id\":\"s\"}","rows":3}"#;
    conn.send(no_columns, soon).unwrap();
    match StreamMessage::decode(&conn.recv(soon).unwrap()).unwrap() {
        StreamMessage::Error(why) => assert!(why.contains("columns"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_daemon_whose_install_moved_on_closes_its_streams_and_retires() {
    let sb = Sandbox::new("retire");
    let mut config = sb.config(echo);
    let install_dir = sb.path().join("install");
    fs::create_dir_all(&install_dir).unwrap();
    Record {
        current: Some("4.0.1-b".to_owned()),
        ..Record::default()
    }
    .write(&install_dir)
    .unwrap();
    config.placed = Some(Placed {
        install_dir,
        folder: "4.0.0-a".to_owned(),
    });
    let d = sb.start_unasked(config);
    let mut c = sb.open(open_at("s", serde_json::json!({ "n": 0 }), 80, 3));
    // The frame in hand goes out; then the stream closes and the daemon retires.
    c.frame();
    assert!(c.closed_within(Duration::from_secs(5)));
    assert_eq!(
        d.stopped_within(Duration::from_secs(5)),
        Some(Exit::Retired)
    );
}

#[test]
fn the_streams_past_the_cap_are_refused_and_one_shot_requests_still_answer() {
    let sb = Sandbox::new("cap");
    let _d = sb.start(sb.config(echo));
    let mut open: Vec<Client> = (0..MAX_STREAMS)
        .map(|i| {
            sb.open(open_at(
                &format!("s{i}"),
                serde_json::json!({ "n": i }),
                80,
                3,
            ))
        })
        .collect();
    for c in &mut open {
        c.frame();
    }
    let mut past = sb.open(open_at("past", serde_json::json!({ "n": 0 }), 80, 3));
    match past.next(Duration::from_secs(5)).unwrap() {
        Some(StreamMessage::Error(why)) => assert!(why.contains("too many"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(past.closed_within(Duration::from_secs(5)));
    assert!(matches!(sb.ask(&Request::Status), Ok(Answer::Status(_))));
    // A stream that closes makes room for another.
    drop(open.pop());
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let mut next = sb.open(open_at("next", serde_json::json!({ "n": 0 }), 80, 3));
        if let Ok(Some(StreamMessage::Frame(_))) = next.next(Duration::from_secs(5)) {
            break;
        }
        assert!(Instant::now() < end, "no room came free");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_frame_reports_where_the_sessions_skin_draws() {
    let sb = Sandbox::new("placements");
    let _d = sb.start(sb.config(daemon::render_with_core));
    let mut open = open_at("s", serde_json::json!({}), 100, 3);
    open.env = [("GAMEBAR_SKIN".to_owned(), "doom".to_owned())].into();
    let mut c = sb.open(open);
    let f = c.frame();
    assert!(!f.frame.is_empty());
    let placements = f.placements.expect("doom can be drawn");
    // A skin without a placements table draws its whole tree under the prompt through the mod.
    assert_eq!(placements.len(), 1, "{placements:?}");
    assert_eq!(placements[0].surface, "under_prompt_mod");
    assert_eq!(placements[0].max_fps, None);
    assert!(!placements[0].node.is_empty());
}

// --- the corpus, through a stream ---

/// The case a corpus render draws, and the time the daemon's clock reads. One test sets them, one
/// case at a time, before it opens that case's stream.
static CASE: Mutex<Option<PathBuf>> = Mutex::new(None);
static CASE_NOW: AtomicU64 = AtomicU64::new(0);

fn case_clock() -> f64 {
    f64::from_bits(CASE_NOW.load(Ordering::SeqCst))
}

/// The repository checkout as the bar's package.
struct Checkout(PathBuf);

impl PackageFiles for Checkout {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        let p = self.0.join(rel);
        if p.is_file() { fs::read(p).ok() } else { None }
    }
    fn read_dir(&self, rel: &str) -> Option<Vec<DirEntry>> {
        let p = self.0.join(rel);
        if !p.is_dir() {
            return None;
        }
        let mut out: Vec<DirEntry> = fs::read_dir(p)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: e.path().is_dir(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Some(out)
    }
}

fn load(dir: &Path) -> Case {
    Case::load(|rel| fs::read(dir.join(rel)).ok()).expect("a readable case")
}

/// Whether a recorded setting names one of the bar's own directories by its root token: such a
/// setting stays with the replay host and is not sent through the stream.
fn rooted(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        ["{runtime}", "{user}", "{package}"]
            .iter()
            .any(|t| s.contains(t))
    })
}

/// Draws the case set in [`CASE`] with the replay host, from what the stream handed the daemon:
/// the payload, the forwarded settings (the size among them) and the time. Everything else (the
/// files, every outside read, a fixed session, the scripts and the warning store) comes from the
/// recording, as the corpus test draws it.
fn corpus_render(host: &mut LiveHost<'_>, o: RenderOptions<'_>) -> Result<Vec<String>, String> {
    let dir = CASE.lock().unwrap().clone().expect("a case is set");
    let mut case = load(&dir);
    let Value::Obj(record) = &mut case.record else {
        return Err("the record is not an object".into());
    };
    let mut env = record.at("env").as_obj().cloned().unwrap_or_default();
    for name in FORWARDED_ENV {
        if env.get(name).is_some_and(rooted) {
            continue;
        }
        match host.env(name) {
            Some(v) => env.set(*name, Value::str(v)),
            None => {
                env.remove(name);
            }
        }
    }
    record.set("env", Value::Obj(env));
    let package = Checkout(repo_root());
    let mut replay = CaseHost::new(&case, &package);
    let record = &case.record;
    let mut kept = match record.get("scripts").as_str() {
        Some("kept") => Some(script_state(
            &replay.expand_value(record.get("scriptState").get("before")),
        )),
        _ => None,
    };
    let scripts = match (&mut kept, record.get("scripts")) {
        (Some(state), _) => Scripts::Kept(state),
        (None, Value::Bool(false)) => Scripts::Off,
        _ => Scripts::Fresh,
    };
    let mut memory = Obj::new();
    let warning_store = match record.get("warningStore").as_str() {
        Some("memory") | None => WarningStore::Memory(&mut memory),
        Some(alias) => WarningStore::File(replay.file_of(alias)),
    };
    let blank = record.get("blank").truthy();
    let session = match record.get("session") {
        Value::Null | Value::Undefined => None,
        s => Some(s.clone()),
    };
    render_session(
        &mut replay,
        RenderOptions {
            data: if blank { Value::Undefined } else { o.data },
            now: o.now,
            blank,
            session,
            warning_store,
            scripts,
        },
    )
}

fn script_state(v: &Value) -> ScriptState {
    ScriptState(
        v.as_arr()
            .map(|a| {
                a.iter()
                    .map(|e| (e.idx(0).to_js_string(), e.idx(1).clone()))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// The width and row budget a case was drawn at, as the render reads them from its settings: the
/// columns less the indent, and `GAMEBAR_MAX_ROWS`, else a third of `LINES`, else none.
fn size_of(env: &Obj) -> (f64, Option<f64>) {
    let get = |k: &str| env.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let columns = match get("COLUMNS") {
        c if c.is_empty() => parse_int("100"),
        c => parse_int(&c),
    };
    let indent = env
        .get("GAMEBAR_INDENT")
        .and_then(Value::as_str)
        .map_or(4.0, string_to_number);
    let max = parse_int(&get("GAMEBAR_MAX_ROWS"));
    let lines = parse_int(&get("LINES"));
    let rows = if max > 0.0 {
        Some(max)
    } else if lines > 0.0 {
        Some((lines / 3.0).floor().max(1.0))
    } else {
        None
    };
    (columns - indent, rows)
}

/// The settings a case's size is read from, which the stream's own columns and rows replace.
const SIZE_SETTINGS: [&str; 4] = ["COLUMNS", "LINES", "GAMEBAR_INDENT", "GAMEBAR_MAX_ROWS"];

/// A row budget no skin reaches, for a case drawn with none.
const NO_BUDGET: u32 = 10_000;

#[test]
fn every_corpus_case_streamed_at_its_size_and_time_draws_its_bytes() {
    let sb = Sandbox::new("corpus");
    let mut config = sb.config(corpus_render);
    config.clock = case_clock;
    let _d = sb.start(config);
    let root = repo_root();
    let mut names: Vec<String> = fs::read_dir(root.join("corpus"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().join("case.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut failed = Vec::new();
    let mut streamed = 0;
    for name in &names {
        let dir = root.join("corpus").join(name);
        let case = load(&dir);
        let record = &case.record;
        let env = record.get("env").as_obj().cloned().unwrap_or_default();
        let (width, rows) = size_of(&env);
        let now = record.get("now").to_number();
        assert!(
            width >= 0.0 && width.fract() == 0.0,
            "{name}: width {width}"
        );
        // A blank case reads no payload; a stream still names its session.
        let mut data = record.get("payload").clone();
        if !matches!(data, Value::Obj(_)) {
            data = Value::Obj(Obj::new());
        }
        if !data
            .get("session_id")
            .as_str()
            .is_some_and(|s| !s.is_empty())
            && let Value::Obj(o) = &mut data
        {
            o.set("session_id", Value::str(format!("corpus-{name}")));
        }
        let sent_env: HashMap<String, String> = env
            .entries()
            .into_iter()
            .filter(|(k, v)| FORWARDED_ENV.contains(&k.as_str()) && !rooted(v))
            // The size reaches the render only through the stream's columns and rows.
            .filter(|(k, _)| !SIZE_SETTINGS.contains(&k.as_str()))
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect();
        *CASE.lock().unwrap() = Some(dir.clone());
        // The stream draws at the clock's whole second; the case's time, in the middle of it.
        CASE_NOW.store(now.to_bits(), Ordering::SeqCst);
        let mut c = sb.open(StreamOpen {
            payload: json_stringify(&data, "").unwrap(),
            env: sent_env,
            cwd: None,
            columns: width as u32,
            rows: rows.map_or(NO_BUDGET, |r| r as u32),
        });
        let got = match c.next(Duration::from_secs(20)).unwrap() {
            Some(StreamMessage::Frame(f)) => f,
            other => panic!("{name}: {other:?}"),
        };
        drop(c);
        streamed += 1;
        let want = String::from_utf8_lossy(case.output.as_deref().unwrap_or_default());
        // The corpus records the lines joined by newlines with one after the last, so a render of
        // no lines (two cases) is "\n" there; a frame ends each line with a newline, so it is "".
        let got_text = if got.frame.is_empty() {
            "\n"
        } else {
            got.frame.as_str()
        };
        if got_text != want {
            failed.push(format!(
                "{name} (now {now}): first difference at byte {}",
                gamebar_core::replay::first_difference(got_text.as_bytes(), want.as_bytes())
            ));
        }
    }
    eprintln!(
        "corpus through a stream: {streamed} cases, {} differ",
        failed.len()
    );
    assert!(streamed > 0);
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// --- the reader of a connection held open ---

/// A server and a client connected to it, in a sandbox of their own.
fn pair(tag: &str) -> (Sandbox, Server, Conn, Conn) {
    let sb = Sandbox::new(tag);
    let mut server = Server::bind(&sb.id, &sb.rt()).unwrap();
    let (id, rt) = (sb.id.clone(), sb.rt());
    let client = std::thread::spawn(move || {
        ipc::connect(&id, &rt, Instant::now() + Duration::from_secs(5)).unwrap()
    });
    let end = Instant::now() + Duration::from_secs(5);
    let accepted = loop {
        if let Some(c) = server.accept(Some(Duration::from_millis(100))).unwrap() {
            break c;
        }
        assert!(Instant::now() < end, "no client came");
    };
    (sb, server, accepted, client.join().unwrap())
}

#[test]
fn a_length_that_arrives_in_parts_across_wakes_is_kept() {
    let (_sb, _server, accepted, mut client) = pair("parts");
    let mut reader = MessageReader::new(accepted);
    let soon = Instant::now() + Duration::from_secs(5);
    client.write_raw(&[5, 0], soon).unwrap();
    let wake = Duration::from_millis(100);
    assert!(
        reader
            .next(Instant::now() + wake, Duration::from_secs(5))
            .unwrap()
            .is_none()
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        reader
            .next(Instant::now() + wake, Duration::from_secs(5))
            .unwrap()
            .is_none()
    );
    client
        .write_raw(&[0, 0, b'h', b'e', b'l', b'l', b'o'], soon)
        .unwrap();
    let got = reader
        .next(
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(got.as_deref(), Some(&b"hello"[..]));
}

#[test]
fn a_message_body_gets_its_deadline_once_its_length_has_arrived() {
    let (_sb, _server, accepted, mut client) = pair("body");
    let mut reader = MessageReader::new(accepted);
    let writer = std::thread::spawn(move || {
        let soon = Instant::now() + Duration::from_secs(5);
        client.write_raw(&3u32.to_le_bytes(), soon).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        client.write_raw(b"abc", soon).unwrap();
        client
    });
    // The wake passes while the body is on its way; the message still arrives whole.
    let start = Instant::now();
    let mut got = None;
    while got.is_none() {
        got = reader
            .next(
                Instant::now() + Duration::from_millis(100),
                Duration::from_secs(2),
            )
            .unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(got.as_deref(), Some(&b"abc"[..]));
    let _client = writer.join().unwrap();
}

#[test]
fn a_peer_that_stalls_inside_a_message_is_dropped() {
    let (_sb, _server, accepted, mut client) = pair("stall");
    let mut reader = MessageReader::new(accepted);
    client
        .write_raw(
            &10u32.to_le_bytes(),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
    client
        .write_raw(b"abc", Instant::now() + Duration::from_secs(5))
        .unwrap();
    let start = Instant::now();
    let err = loop {
        match reader.next(
            Instant::now() + Duration::from_millis(100),
            Duration::from_millis(300),
        ) {
            Ok(None) => assert!(start.elapsed() < Duration::from_secs(5)),
            Ok(Some(m)) => panic!("{m:?}"),
            Err(e) => break e,
        }
    };
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}
