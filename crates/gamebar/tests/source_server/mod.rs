//! A skin source for tests: a plain HTTP server on 127.0.0.1 at a random port, and packages built
//! here. Nothing reaches the network.

#![allow(dead_code)] // each test file uses its own part of it

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use gamebar::skins::download::{self, sha256_of};
use serde_json::{Value, json};
use tar::{EntryType, Header};

/// What the server answers for a path.
#[derive(Clone)]
pub enum Reply {
    /// 200 with this body, announcing this length: more than the body is a dropped download.
    Body(Arc<Vec<u8>>, usize),
    Redirect(String),
    /// 200 with this body, after this time.
    Slow(Duration, Arc<Vec<u8>>),
    /// Closes the connection without an answer.
    HangUp,
}

#[derive(Default)]
struct Shared {
    replies: Mutex<HashMap<String, Reply>>,
    /// The head of every request.
    requests: Mutex<Vec<String>>,
    is_over: AtomicBool,
}

pub struct SourceServer {
    addr: String,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl SourceServer {
    pub fn start() -> SourceServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let shared = Arc::<Shared>::default();
        let theirs = shared.clone();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if theirs.is_over.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = stream {
                    // A slow answer holds up no other one.
                    let theirs = theirs.clone();
                    std::thread::spawn(move || answer(stream, &theirs));
                }
            }
        });
        SourceServer {
            addr,
            shared,
            thread: Some(thread),
        }
    }

    pub fn server(&self) -> download::Server {
        download::Server::at(format!("http://{}", self.addr))
    }

    pub fn reply(&self, path: &str, reply: Reply) {
        let mut replies = self.shared.replies.lock().unwrap();
        replies.insert(path.to_owned(), reply);
    }

    pub fn serve(&self, path: &str, body: &[u8]) {
        self.reply(path, Reply::Body(Arc::new(body.to_vec()), body.len()));
    }

    /// Offers `skins`, each a name, a version, its contract and its archive, from `source`.
    pub fn offer(&self, source: &str, skins: &[(&str, &str, i64, &[u8])]) {
        let mut entries = Vec::new();
        for (name, version, contract, archive) in skins {
            self.serve(&asset(source, name, version), archive);
            entries.push(json!({
                "name": name,
                "version": version,
                "contract": contract,
                "sha256": sha256_of(archive),
            }));
        }
        self.index(source, &json!({ "schema": 1, "skins": entries }));
    }

    /// Offers them each with a preview that shows `text` and the skin's name.
    pub fn offer_with_previews(
        &self,
        source: &str,
        text: &str,
        skins: &[(&str, &str, i64, &[u8])],
    ) {
        self.offer(source, skins);
        let entry = |(name, version, contract, archive): &(&str, &str, i64, &[u8])| {
            let line = json!([[format!("{text} {name}"), "ff0000", null]]);
            let preview = json!({ "schema": 1, "lines": [line] }).to_string();
            let file = format!("{name}-{version}.preview.json");
            let path = format!("/{source}/releases/download/skins/{file}");
            self.serve(&path, preview.as_bytes());
            json!({
                "name": name,
                "version": version,
                "contract": contract,
                "sha256": sha256_of(archive),
                "preview": sha256_of(preview.as_bytes()),
            })
        };
        let entries: Vec<Value> = skins.iter().map(entry).collect();
        self.index(source, &json!({ "schema": 1, "skins": entries }));
    }

    pub fn index(&self, source: &str, index: &Value) {
        let path = format!("/{source}/releases/download/skins/skins.json");
        self.serve(&path, index.to_string().as_bytes());
    }

    pub fn requests(&self) -> Vec<String> {
        self.shared.requests.lock().unwrap().clone()
    }
}

/// The path of a package.
pub fn asset(source: &str, name: &str, version: &str) -> String {
    format!("/{source}/releases/download/skins/{name}-{version}.tar.gz")
}

impl Drop for SourceServer {
    fn drop(&mut self) {
        self.shared.is_over.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn answer(stream: TcpStream, shared: &Shared) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut head = String::new();
    while reader.read_line(&mut head).unwrap_or(0) > 0 && !head.ends_with("\r\n\r\n") {}
    let Some(path) = head.split(' ').nth(1).map(str::to_owned) else {
        return; // the connection that wakes the server up for its end
    };
    shared.requests.lock().unwrap().push(head);
    let reply = shared.replies.lock().unwrap().get(&path).cloned();
    let empty = Arc::new(Vec::new());
    let (status, body) = match reply {
        Some(Reply::HangUp) => return,
        Some(Reply::Body(body, length)) => (format!("200 OK\r\nContent-Length: {length}"), body),
        Some(Reply::Slow(time, body)) => {
            std::thread::sleep(time);
            (format!("200 OK\r\nContent-Length: {}", body.len()), body)
        }
        Some(Reply::Redirect(to)) => (
            format!("302 Found\r\nLocation: {to}\r\nContent-Length: 0"),
            empty,
        ),
        None => ("404 Not Found\r\nContent-Length: 0".into(), empty),
    };
    let mut out = &stream;
    // A client that has enough closes the connection in the middle.
    let _ = write!(out, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n");
    let _ = out.write_all(&body);
    let _ = out.flush();
}

/// One entry of a package: its name, its kind, where it links to and its content. A name is written
/// as it is, so an entry may say what a well-behaved archiver would refuse to write.
pub struct Entry<'a>(pub &'a str, pub EntryType, pub &'a str, pub &'a [u8]);

pub fn file<'a>(name: &'a str, content: &'a [u8]) -> Entry<'a> {
    Entry(name, EntryType::Regular, "", content)
}

pub fn tgz(entries: &[Entry]) -> Vec<u8> {
    let gz = GzEncoder::new(Vec::new(), Compression::fast());
    let mut builder = tar::Builder::new(gz);
    for Entry(name, kind, link, content) in entries {
        let mut header = Header::new_ustar();
        let old = header.as_old_mut();
        old.name[..name.len()].copy_from_slice(name.as_bytes());
        old.linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o644);
        header.set_size(content.len() as u64);
        header.set_cksum();
        builder.append(&header, *content).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

pub fn manifest(name: &str, version: &str) -> String {
    format!("name = '{name}'\nversion = '{version}'\ndescription = 'd'\ncontract = 1\n")
}

/// A skin that draws `text`, with `more` in its package.
pub fn skin(name: &str, version: &str, text: &str, more: Vec<Entry>) -> Vec<u8> {
    let manifest = manifest(name, version);
    let script = format!("surfaces.under = function() return text {{ value = '{text}' }} end");
    let mut entries = vec![
        Entry("package/", EntryType::Directory, "", b""),
        file("package/manifest.toml", manifest.as_bytes()),
        file("package/skin.luau", script.as_bytes()),
    ];
    entries.extend(more);
    tgz(&entries)
}
