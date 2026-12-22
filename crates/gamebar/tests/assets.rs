//! Black-box tests of the package store against a local fixture: a plain HTTP server on 127.0.0.1
//! at a random port, serving archives built here. Nothing reaches the network.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use gamebar::assets::fetch::{MAX_DOWNLOAD, sha256_of};
use gamebar::assets::{FailureKind, Install, Package, Store};
use tar::{EntryType, Header};

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60 * 1000;

/// What the fixture server answers for a path.
#[derive(Clone)]
enum Reply {
    /// 200 with this body, announcing this length (more than the body: a dropped download).
    Body(Vec<u8>, usize),
    /// Closes the connection without an answer.
    HangUp,
}

type Routes = Arc<Mutex<HashMap<String, Reply>>>;

/// A server on 127.0.0.1 serving fixed bodies by path and counting the requests it got.
struct Server {
    addr: String,
    routes: Routes,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let routes: Routes = Arc::default();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, h, s) = (routes.clone(), hits.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = stream {
                    answer(stream, &r, &h);
                }
            }
        });
        Server {
            addr,
            routes,
            hits,
            stop,
            thread: Some(thread),
        }
    }

    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn serve(&self, path: &str, body: &[u8]) {
        self.reply(path, Reply::Body(body.to_vec(), body.len()));
    }

    fn reply(&self, path: &str, reply: Reply) {
        self.routes.lock().unwrap().insert(path.to_owned(), reply);
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn answer(stream: TcpStream, routes: &Mutex<HashMap<String, Reply>>, hits: &AtomicUsize) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return; // the wake-up connection of Drop
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    hits.fetch_add(1, Ordering::SeqCst);
    let path = request_line.split(' ').nth(1).unwrap_or("").to_owned();
    let reply = routes.lock().unwrap().get(&path).cloned();
    let mut out = &stream;
    let _ = match reply {
        Some(Reply::HangUp) => return,
        Some(Reply::Body(body, length)) => out
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                     Content-Length: {length}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .and_then(|()| out.write_all(&body)),
        None => out
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    };
    let _ = out.flush();
}

/// One entry of a fixture tarball. Names are written into the header raw, so an entry may say
/// what a well-behaved archiver would refuse to write.
enum Entry<'a> {
    File(&'a str, &'a [u8]),
    Dir(&'a str),
    Symlink(&'a str, &'a str),
    HardLink(&'a str, &'a str),
}

fn tgz(entries: &[Entry]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for entry in entries {
        let (name, kind, link, data): (&str, EntryType, &str, &[u8]) = match entry {
            Entry::File(n, d) => (n, EntryType::Regular, "", d),
            Entry::Dir(n) => (n, EntryType::Directory, "", b""),
            Entry::Symlink(n, l) => (n, EntryType::Symlink, l, b""),
            Entry::HardLink(n, l) => (n, EntryType::Link, l, b""),
        };
        let mut header = Header::new_ustar();
        let old = header.as_old_mut();
        assert!(name.len() <= old.name.len() && link.len() <= old.linkname.len());
        old.name[..name.len()].copy_from_slice(name.as_bytes());
        old.linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(if kind == EntryType::Directory {
            0o755
        } else {
            0o644
        });
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder.append(&header, data).unwrap();
    }
    let tar = builder.into_inner().unwrap();
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

fn good_tarball() -> Vec<u8> {
    tgz(&[
        Entry::File("package/skin.toml", b"name = \"doom\""),
        Entry::Dir("package/images/"),
        Entry::File("package/images/face.png", b"PNG"),
    ])
}

/// The package `doom` at `version`, served by `server`, whose archive must be `archive`.
fn package(server: &Server, version: &str, archive: &[u8]) -> Package {
    let url = format!("{}{}", server.base(), url_path(version));
    Package::new("doom", version, &url, &sha256_of(archive)).unwrap()
}

fn url_path(version: &str) -> String {
    format!("/releases/doom-{version}.tar.gz")
}

/// Every name under `root`, with whether it is a link, not following links.
fn walk(root: &Path) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let t = e.file_type().unwrap();
            if t.is_dir() {
                todo.push(e.path());
            }
            out.push((e.path(), t.is_symlink()));
        }
    }
    out
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn retry_marker(store: &Store, package: &Package) -> serde_json::Value {
    let text = fs::read_to_string(store.dir().join(format!("{}.retry", package.key()))).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// A process that has exited, waited for. Its handle is kept open, which keeps its id from being
/// reused while the test runs.
struct Exited(std::process::Child);

impl Exited {
    fn id(&self) -> u32 {
        self.0.id()
    }
}

fn exited() -> Exited {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_claude-game-bar"))
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child.wait().unwrap();
    Exited(child)
}

#[test]
fn a_matching_archive_is_stored_under_its_name_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let archive = good_tarball();
    let package = package(&server, "1.2.3", &archive);
    server.serve(&url_path("1.2.3"), &archive);
    let store = Store::new(dir.path().join("store"), false);

    assert_eq!(store.installed_root(&package), None);
    let root = store.dir().join("doom@1.2.3");
    assert_eq!(
        store.install(&package, NOW, false),
        Install::Installed(root.clone())
    );
    assert_eq!(fs::read(root.join("images/face.png")).unwrap(), b"PNG");
    assert!(root.join("skin.toml").is_file());
    // Nothing else is left in the store: no temporary folder, no lock, no retry marker.
    assert_eq!(names_in(store.dir()), ["doom@1.2.3"]);
    assert_eq!(server.hits(), 1);

    // Installed once, found from then on.
    assert_eq!(store.installed_root(&package), Some(root.clone()));
    assert_eq!(store.install(&package, NOW, false), Install::Present(root));
    assert_eq!(server.hits(), 1);
}

#[test]
fn a_wrong_sha256_is_discarded_and_held_back_for_the_retry_interval() {
    let user = tempfile::tempdir().unwrap();
    let server = Server::start();
    let tarball = good_tarball();
    let package = package(&server, "1.0.0", &tarball);
    // Not the expected file, and not even a gzip stream: a failure here that names the integrity
    // shows the hash was checked before anything was decompressed.
    server.serve(&url_path("1.0.0"), b"not the expected archive");
    let store = Store::new(user.path(), false);

    match store.install(&package, NOW, false) {
        Install::Failed(f) => {
            assert_eq!(f.kind, FailureKind::Integrity);
            assert_eq!(f.reason, "its SHA-256 is not the expected one");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"]);
    let marker = retry_marker(&store, &package);
    assert_eq!(
        marker.to_string(),
        format!(
            "{{\"until\":{},\"reason\":\"its SHA-256 is not the expected one\"}}",
            NOW + 10 * MINUTE
        )
    );

    // Held back for ten minutes.
    for at in [NOW + 5 * MINUTE, NOW + 10 * MINUTE - 1] {
        match store.install(&package, at, false) {
            Install::Retry(r) => assert_eq!(r.until, NOW + 10 * MINUTE),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(server.hits(), 1);

    // Then tried again: the server now has the expected file.
    server.serve(&url_path("1.0.0"), &tarball);
    assert!(matches!(
        store.install(&package, NOW + 10 * MINUTE, false),
        Install::Installed(_)
    ));
    assert_eq!(server.hits(), 2);
    assert_eq!(names_in(store.dir()), ["doom@1.0.0"]);
}

#[test]
fn an_install_the_user_asks_for_ignores_the_retry_marker() {
    let user = tempfile::tempdir().unwrap();
    let server = Server::start();
    let tarball = good_tarball();
    let package = package(&server, "1.0.0", &tarball);
    let store = Store::new(user.path(), false);

    // Nothing is served yet: the server answers 404.
    assert!(matches!(
        store.install(&package, NOW, false),
        Install::Failed(_)
    ));
    server.serve(&url_path("1.0.0"), &tarball);
    assert!(matches!(
        store.install(&package, NOW + MINUTE, false),
        Install::Retry(_)
    ));
    assert!(matches!(
        store.install(&package, NOW + MINUTE, true),
        Install::Installed(_)
    ));
    assert_eq!(server.hits(), 2);
}

#[test]
fn a_network_failure_is_a_fetch_failure_not_corruption() {
    let tarball = good_tarball();
    let half = tarball[..tarball.len() / 2].to_vec();
    let cases = [
        // The connection closes without an answer.
        (Some(Reply::HangUp), "the download failed"),
        // The connection drops halfway through the tarball.
        (
            Some(Reply::Body(half, tarball.len())),
            "the download failed",
        ),
        // The server does not have the package.
        (None, "the server answered 404"),
    ];
    for (reply, reason) in cases {
        let user = tempfile::tempdir().unwrap();
        let server = Server::start();
        let package = package(&server, "1.0.0", &tarball);
        if let Some(reply) = reply {
            server.reply(&url_path("1.0.0"), reply);
        }
        let store = Store::new(user.path(), false);
        match store.install(&package, NOW, false) {
            Install::Failed(f) => {
                assert_eq!(f.kind, FailureKind::Fetch, "{}", f.reason);
                assert!(f.reason.starts_with(reason), "{}", f.reason);
                assert_eq!(retry_marker(&store, &package)["reason"], f.reason.as_str());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"]);
    }
}

#[test]
fn a_download_over_the_size_cap_is_a_fetch_failure_that_names_the_size() {
    let user = tempfile::tempdir().unwrap();
    let server = Server::start();
    let package = package(&server, "1.0.0", &good_tarball());
    server.serve(&url_path("1.0.0"), &vec![0u8; MAX_DOWNLOAD as usize + 1]);
    let store = Store::new(user.path(), false);

    match store.install(&package, NOW, false) {
        Install::Failed(f) => {
            assert_eq!(f.kind, FailureKind::Fetch, "{}", f.reason);
            assert!(
                f.reason.starts_with("the download is larger than"),
                "{}",
                f.reason
            );
            assert_eq!(retry_marker(&store, &package)["reason"], f.reason.as_str());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"]);
}

#[test]
fn a_verified_tarball_that_cannot_be_unpacked_is_an_unpack_failure() {
    let cases: [(&str, Vec<u8>, &str); 2] = [
        ("empty", tgz(&[Entry::Dir("package/")]), "it holds no files"),
        (
            "not gzip",
            b"hash matches but this is not gzip".to_vec(),
            "the tarball cannot be read",
        ),
    ];
    for (name, tarball, reason) in cases {
        let user = tempfile::tempdir().unwrap();
        let server = Server::start();
        let package = package(&server, "1.0.0", &tarball);
        server.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(user.path(), false);

        match store.install(&package, NOW, false) {
            Install::Failed(f) => {
                assert_eq!(f.kind, FailureKind::Unpack, "{name}: {}", f.reason);
                assert!(f.reason.starts_with(reason), "{name}: {}", f.reason);
                assert_eq!(retry_marker(&store, &package)["reason"], f.reason.as_str());
            }
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"], "{name}");
    }
}

#[test]
fn a_fresh_lock_of_a_live_process_is_respected() {
    let user = tempfile::tempdir().unwrap();
    let server = Server::start();
    let tarball = good_tarball();
    let package = package(&server, "1.0.0", &tarball);
    server.serve(&url_path("1.0.0"), &tarball);
    let store = Store::new(user.path(), false);
    fs::create_dir_all(store.dir()).unwrap();
    let lock = store.dir().join("install.lock");
    let held = format!(
        "{{\"pid\":{},\"time\":{}}}",
        std::process::id(),
        NOW - 10 * MINUTE + 1
    );
    fs::write(&lock, &held).unwrap();

    assert_eq!(store.install(&package, NOW, false), Install::Locked);
    assert_eq!(fs::read_to_string(&lock).unwrap(), held);
    assert_eq!(server.hits(), 0);
}

#[test]
fn a_stale_lock_is_taken_over() {
    let tarball = good_tarball();
    // Older than ten minutes though its process lives; and fresh but its process is gone.
    let gone = exited();
    let stale = [(std::process::id(), NOW - 10 * MINUTE), (gone.id(), NOW)];
    for (pid, time) in stale {
        let user = tempfile::tempdir().unwrap();
        let server = Server::start();
        let package = package(&server, "1.0.0", &tarball);
        server.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(user.path(), false);
        fs::create_dir_all(store.dir()).unwrap();
        let lock = store.dir().join("install.lock");
        fs::write(&lock, format!("{{\"pid\":{pid},\"time\":{time}}}")).unwrap();

        assert!(
            matches!(store.install(&package, NOW, false), Install::Installed(_)),
            "pid {pid}"
        );
        assert!(!lock.exists(), "the lock is released after the install");
        assert_eq!(server.hits(), 1);
    }
}

#[test]
fn a_hostile_tarball_writes_nothing_outside_its_temporary_folder() {
    let root = tempfile::tempdir().unwrap();
    let absolute = format!(
        "{}/abs-escape.txt",
        root.path().display().to_string().replace('\\', "/")
    );
    let up = "package/../../../../../../escape.txt";
    let cases: Vec<(&str, Vec<Entry>)> = vec![
        ("dot-dot", vec![Entry::File(up, b"x")]),
        ("absolute", vec![Entry::File(&absolute, b"x")]),
        (
            "symlink",
            vec![
                Entry::Symlink("package/link", "../../../../../.."),
                Entry::File("package/link/escape.txt", b"x"),
            ],
        ),
        (
            "hard-link",
            vec![Entry::HardLink(
                "package/hard",
                "../../../../../../victim.txt",
            )],
        ),
    ];
    fs::write(root.path().join("victim.txt"), "original").unwrap();
    for (name, bad) in cases {
        let user = root.path().join(name);
        let mut entries = vec![Entry::File("package/ok.txt", b"ok")];
        entries.extend(bad);
        let tarball = tgz(&entries);
        let server = Server::start();
        let package = package(&server, "1.0.0", &tarball);
        server.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(&user, false);

        match store.install(&package, NOW, false) {
            Install::Failed(f) => assert_eq!(f.kind, FailureKind::Unpack, "{name}: {}", f.reason),
            other => panic!("{name}: {other:?}"),
        }
        // Discarded: the store holds only the retry marker.
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"], "{name}");
        assert_eq!(server.hits(), 1);
    }
    for (path, link) in walk(root.path()) {
        assert!(!link, "a link was made: {}", path.display());
        let file = path.file_name().unwrap().to_string_lossy();
        assert!(
            !["escape.txt", "abs-escape.txt", "hard", "link"].contains(&file.as_ref()),
            "written outside: {}",
            path.display()
        );
    }
    assert_eq!(
        fs::read_to_string(root.path().join("victim.txt")).unwrap(),
        "original"
    );
}

#[test]
fn an_inert_store_fetches_nothing_and_writes_nothing() {
    let user = tempfile::tempdir().unwrap();
    let server = Server::start();
    let tarball = good_tarball();
    let package = package(&server, "1.0.0", &tarball);
    server.serve(&url_path("1.0.0"), &tarball);
    let store = Store::new(user.path(), true);

    assert_eq!(store.install(&package, NOW, true), Install::Inert);
    assert_eq!(server.hits(), 0);
    assert!(names_in(user.path()).is_empty(), "nothing is written");
}
