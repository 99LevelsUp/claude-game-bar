//! Black-box tests of the asset store against a local fixture registry: a plain HTTP server on
//! 127.0.0.1 at a random port, serving tarballs built here. Nothing reaches the real registry.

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
use gamebar::assets::fetch::{MAX_DOWNLOAD, integrity_of};
use gamebar::assets::{FailureKind, Found, Install, Pin, Store, pin_of_manifest};
use tar::{EntryType, Header};

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60 * 1000;
const DAY: i64 = 24 * 60 * MINUTE;

/// What the fixture registry answers for a path.
#[derive(Clone)]
enum Reply {
    /// 200 with this body, announcing this length (more than the body: a dropped download).
    Body(Vec<u8>, usize),
    /// Closes the connection without an answer.
    HangUp,
}

type Routes = Arc<Mutex<HashMap<String, Reply>>>;

/// A registry on 127.0.0.1 serving fixed bodies by path and counting the requests it got.
struct Registry {
    addr: String,
    routes: Routes,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Registry {
    fn start() -> Registry {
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
        Registry {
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

impl Drop for Registry {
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
        Entry::File(
            "package/package.json",
            b"{\"name\":\"@claude-game-bar/doom\"}",
        ),
        Entry::Dir("package/images/"),
        Entry::File("package/images/face.png", b"PNG"),
    ])
}

fn pin_for(version: &str, tarball: &[u8]) -> Pin {
    Pin::new(
        "doom",
        "@claude-game-bar/doom",
        version,
        &integrity_of(tarball),
    )
    .unwrap()
}

fn url_path(version: &str) -> String {
    format!("/@claude-game-bar/doom/-/doom-{version}.tgz")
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

fn retry_marker(store: &Store, pin: &Pin) -> serde_json::Value {
    let text = fs::read_to_string(store.dir().join(format!("{}.retry", pin.key))).unwrap();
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
fn a_matching_tarball_is_stored_in_the_3x_layout() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    let pin = pin_for("1.2.3", &tarball);
    registry.serve(&url_path("1.2.3"), &tarball);
    let store = Store::new(user.path(), false).with_registry(registry.base());

    assert_eq!(store.locate("doom", Some(&pin), None), Found::Missing);
    let root = user
        .path()
        .join("assets/doom@1.2.3/node_modules/@claude-game-bar/doom");
    assert_eq!(
        store.need("doom", Some(&pin), None, NOW),
        Ok(Found::Installed(root.clone()))
    );
    assert_eq!(fs::read(root.join("images/face.png")).unwrap(), b"PNG");
    assert!(root.join("package.json").is_file());
    // Nothing else is left in the store: no temporary folder, no lock, no retry marker.
    assert_eq!(names_in(store.dir()), ["doom@1.2.3"]);
    assert_eq!(registry.hits(), 1);

    // Installed once, found from then on.
    assert_eq!(
        store.install(&pin, NOW, false),
        Install::Present(root.clone())
    );
    assert_eq!(
        store.locate("doom", Some(&pin), None),
        Found::Installed(root)
    );
    assert_eq!(registry.hits(), 1);
}

#[test]
fn a_wrong_sha512_is_discarded_and_held_back_for_the_retry_interval() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    // Not the pinned file, and not even a gzip stream: a failure here that names the integrity
    // shows the hash was checked before anything was decompressed.
    registry.serve(&url_path("1.0.0"), b"not the pinned tarball");
    let store = Store::new(user.path(), false).with_registry(registry.base());

    match store.install(&pin, NOW, false) {
        Install::Failed(f) => {
            assert_eq!(f.kind, FailureKind::Integrity);
            assert_eq!(f.reason, "its integrity is not the pinned one");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"]);
    let marker = retry_marker(&store, &pin);
    assert_eq!(
        marker.to_string(),
        format!(
            "{{\"until\":{},\"reason\":\"its integrity is not the pinned one\"}}",
            NOW + 10 * MINUTE
        )
    );

    // Held back for ten minutes.
    for at in [NOW + 5 * MINUTE, NOW + 10 * MINUTE - 1] {
        match store.install(&pin, at, false) {
            Install::Retry(r) => assert_eq!(r.until, NOW + 10 * MINUTE),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(registry.hits(), 1);

    // Then tried again: the registry now serves the pinned file.
    registry.serve(&url_path("1.0.0"), &tarball);
    assert!(matches!(
        store.install(&pin, NOW + 10 * MINUTE, false),
        Install::Installed(_)
    ));
    assert_eq!(registry.hits(), 2);
    assert_eq!(names_in(store.dir()), ["doom@1.0.0"]);
}

#[test]
fn an_install_the_user_asks_for_ignores_the_retry_marker() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    let store = Store::new(user.path(), false).with_registry(registry.base());

    // Nothing is served yet: the registry answers 404.
    assert!(matches!(
        store.install(&pin, NOW, false),
        Install::Failed(_)
    ));
    registry.serve(&url_path("1.0.0"), &tarball);
    assert!(matches!(
        store.install(&pin, NOW + MINUTE, false),
        Install::Retry(_)
    ));
    assert!(matches!(
        store.install(&pin, NOW + MINUTE, true),
        Install::Installed(_)
    ));
    assert_eq!(registry.hits(), 2);
}

#[test]
fn a_network_failure_is_a_fetch_failure_not_corruption() {
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    let half = tarball[..tarball.len() / 2].to_vec();
    let cases = [
        // The connection closes without an answer.
        (Some(Reply::HangUp), "the download failed"),
        // The connection drops halfway through the tarball.
        (
            Some(Reply::Body(half, tarball.len())),
            "the download failed",
        ),
        // The registry does not have the package.
        (None, "the registry answered 404"),
    ];
    for (reply, reason) in cases {
        let user = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        if let Some(reply) = reply {
            registry.reply(&url_path("1.0.0"), reply);
        }
        let store = Store::new(user.path(), false).with_registry(registry.base());
        match store.install(&pin, NOW, false) {
            Install::Failed(f) => {
                assert_eq!(f.kind, FailureKind::Fetch, "{}", f.reason);
                assert!(f.reason.starts_with(reason), "{}", f.reason);
                assert_eq!(retry_marker(&store, &pin)["reason"], f.reason.as_str());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"]);
    }
}

#[test]
fn a_download_over_the_size_cap_is_a_fetch_failure_that_names_the_size() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let pin = pin_for("1.0.0", &good_tarball());
    registry.serve(&url_path("1.0.0"), &vec![0u8; MAX_DOWNLOAD as usize + 1]);
    let store = Store::new(user.path(), false).with_registry(registry.base());

    match store.install(&pin, NOW, false) {
        Install::Failed(f) => {
            assert_eq!(f.kind, FailureKind::Fetch, "{}", f.reason);
            assert!(
                f.reason.starts_with("the download is larger than"),
                "{}",
                f.reason
            );
            assert_eq!(retry_marker(&store, &pin)["reason"], f.reason.as_str());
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
        let registry = Registry::start();
        let pin = pin_for("1.0.0", &tarball);
        registry.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(user.path(), false).with_registry(registry.base());

        match store.install(&pin, NOW, false) {
            Install::Failed(f) => {
                assert_eq!(f.kind, FailureKind::Unpack, "{name}: {}", f.reason);
                assert!(f.reason.starts_with(reason), "{name}: {}", f.reason);
                assert_eq!(retry_marker(&store, &pin)["reason"], f.reason.as_str());
            }
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"], "{name}");
    }
}

#[test]
fn a_fresh_lock_of_a_live_process_is_respected() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    registry.serve(&url_path("1.0.0"), &tarball);
    let store = Store::new(user.path(), false).with_registry(registry.base());
    fs::create_dir_all(store.dir()).unwrap();
    let lock = store.dir().join("install.lock");
    let held = format!(
        "{{\"pid\":{},\"time\":{}}}",
        std::process::id(),
        NOW - 10 * MINUTE + 1
    );
    fs::write(&lock, &held).unwrap();

    assert_eq!(store.install(&pin, NOW, false), Install::Locked);
    assert_eq!(
        store.remove_unused(NOW, &[]).skipped.as_deref(),
        Some("an install of assets is running")
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), held);
    assert_eq!(registry.hits(), 0);
}

#[test]
fn a_stale_lock_is_taken_over() {
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    // Older than ten minutes though its process lives; and fresh but its process is gone.
    let gone = exited();
    let stale = [(std::process::id(), NOW - 10 * MINUTE), (gone.id(), NOW)];
    for (pid, time) in stale {
        let user = tempfile::tempdir().unwrap();
        let registry = Registry::start();
        registry.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(user.path(), false).with_registry(registry.base());
        fs::create_dir_all(store.dir()).unwrap();
        let lock = store.dir().join("install.lock");
        fs::write(&lock, format!("{{\"pid\":{pid},\"time\":{time}}}")).unwrap();

        assert!(
            matches!(store.install(&pin, NOW, false), Install::Installed(_)),
            "pid {pid}"
        );
        assert!(!lock.exists(), "the lock is released after the install");
        assert_eq!(registry.hits(), 1);
    }
}

#[test]
fn versions_unused_for_30_days_are_removed_and_used_ones_stay() {
    let user = tempfile::tempdir().unwrap();
    let store = Store::new(user.path(), false);
    let assets = store.dir().to_path_buf();
    let gone = exited();
    let dead = gone.id();
    let own = std::process::id();
    for dir in [
        "doom@1.0.0",
        "minecraft@1.0.1",
        "old@0.1.0",
        "kept@2.0.0",
        "notes",
        &format!(".tmp-{dead}-abc"),
        &format!(".tmp-{own}-def"),
    ] {
        fs::create_dir_all(assets.join(dir).join("node_modules")).unwrap();
    }
    fs::write(assets.join("minecraft@1.0.1.retry"), "{}").unwrap();

    let hash = "0123abcd";
    assert!(store.record_usage("doom", &["doom@1.0.0".to_owned()], hash, NOW - 29 * DAY));
    assert!(store.record_usage(
        "minecraft",
        &["minecraft@1.0.1".to_owned()],
        hash,
        NOW - 31 * DAY
    ));
    // The record keeps its exact shape.
    assert_eq!(
        fs::read_to_string(store.usage_file(hash)).unwrap(),
        format!(
            "{{\"skins\":{{\"doom\":{{\"time\":{},\"packages\":[\"doom@1.0.0\"]}},\
             \"minecraft\":{{\"time\":{},\"packages\":[\"minecraft@1.0.1\"]}}}}}}",
            NOW - 29 * DAY,
            NOW - 31 * DAY
        )
    );

    let removal = store.remove_unused(NOW, &["kept@2.0.0".to_owned()]);
    assert_eq!(removal.skipped, None);
    assert_eq!(removal.removed, ["minecraft@1.0.1", "old@0.1.0"]);
    assert_eq!(
        names_in(&assets),
        [
            format!(".tmp-{own}-def"),
            "doom@1.0.0".to_owned(),
            "kept@2.0.0".to_owned(),
            "notes".to_owned(),
        ]
    );
}

#[test]
fn usage_is_written_at_most_once_a_minute_per_skin() {
    let user = tempfile::tempdir().unwrap();
    let store = Store::new(user.path(), false);
    let doom = ["doom@1.0.0".to_owned()];
    assert!(store.record_usage("doom", &doom, "ab", NOW));
    assert!(!store.record_usage("doom", &doom, "ab", NOW + MINUTE - 1));
    // Another process sees the file's record as fresh too.
    let other = Store::new(user.path(), false);
    assert!(!other.record_usage("doom", &doom, "ab", NOW + 1));
    assert!(store.record_usage("doom", &doom, "ab", NOW + MINUTE));
    // A changed chain is written at once; a skin using no package is not.
    assert!(store.record_usage("doom", &["doom@1.0.1".to_owned()], "ab", NOW + MINUTE + 1));
    assert!(!store.record_usage("default", &[], "ab", NOW));
    // A hash that is not lowercase hex names no record.
    assert!(!store.record_usage("doom", &doom, "../x", NOW));
    assert_eq!(names_in(user.path()), ["usage-ab.json"]);
    assert!(store.used_packages(NOW).contains("doom@1.0.1"));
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
        let pin = pin_for("1.0.0", &tarball);
        let registry = Registry::start();
        registry.serve(&url_path("1.0.0"), &tarball);
        let store = Store::new(&user, false).with_registry(registry.base());

        match store.install(&pin, NOW, false) {
            Install::Failed(f) => assert_eq!(f.kind, FailureKind::Unpack, "{name}: {}", f.reason),
            other => panic!("{name}: {other:?}"),
        }
        // Discarded: the store holds only the retry marker.
        assert_eq!(names_in(store.dir()), ["doom@1.0.0.retry"], "{name}");
        assert_eq!(registry.hits(), 1);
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
fn a_checkout_draws_from_its_packages_folder_and_fetches_nothing() {
    let user = tempfile::tempdir().unwrap();
    let checkout = tempfile::tempdir().unwrap();
    let packages = checkout.path().join("packages");
    fs::create_dir_all(packages.join("doom/images")).unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    registry.serve(&url_path("1.0.0"), &tarball);
    let store = Store::new(user.path(), false).with_registry(registry.base());

    // A placeholder pin: the checkout only.
    let placeholder = pin_of_manifest(
        "name = \"doom\"\n[assets]\npackage = \"@claude-game-bar/doom\"\n\
         version = \"0.0.0\"\nintegrity = \"\"\n",
    );
    assert_eq!(placeholder, None);
    assert_eq!(
        store.need("doom", placeholder.as_ref(), Some(&packages), NOW),
        Ok(Found::Checkout(packages.join("doom")))
    );
    // A real pin does not outrank the checkout either.
    let pin = pin_for("1.0.0", &tarball);
    assert_eq!(
        store.need("doom", Some(&pin), Some(&packages), NOW),
        Ok(Found::Checkout(packages.join("doom")))
    );
    // A game the checkout lacks and that pins nothing has no assets.
    assert_eq!(
        store.need("minecraft", None, Some(&packages), NOW),
        Ok(Found::Unpinned)
    );
    assert_eq!(registry.hits(), 0);
    assert!(!store.dir().exists());
}

#[test]
fn an_inert_store_fetches_nothing_and_writes_nothing() {
    let user = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let tarball = good_tarball();
    let pin = pin_for("1.0.0", &tarball);
    registry.serve(&url_path("1.0.0"), &tarball);
    let store = Store::new(user.path(), true).with_registry(registry.base());

    assert_eq!(
        store.need("doom", Some(&pin), None, NOW),
        Err(Install::Inert)
    );
    assert_eq!(store.install(&pin, NOW, true), Install::Inert);
    assert!(!store.record_usage("doom", std::slice::from_ref(&pin.key), "ab", NOW));
    assert_eq!(registry.hits(), 0);
    assert!(names_in(user.path()).is_empty(), "nothing is written");

    // Nor does it clean up a store that is there.
    fs::create_dir_all(store.dir().join("old@0.1.0")).unwrap();
    assert!(store.remove_unused(NOW, &[]).removed.is_empty());
    assert_eq!(names_in(store.dir()), ["old@0.1.0"]);
}
