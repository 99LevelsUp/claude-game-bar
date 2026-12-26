//! A user with skins and sources of their own, and sessions of theirs, served in this process.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gamebar::bar::lines::PROTOCOL;
use gamebar::bar::{Config, Out, SHARED_TTL, render, serve, wall_clock};
use gamebar::settings;
use gamebar::skins::source::Source;
use gamebar::tool::ToolCommand;
use gamebar_core::text::strip_ansi;
use serde_json::{Value, json};

use super::source_server::{SourceServer, manifest, skin};

/// How long the mod waits for an answer.
pub const REPLY: Duration = Duration::from_secs(3);
/// Long enough for anything on a busy machine.
pub const LONG: Duration = Duration::from_secs(30);

pub struct User {
    tmp: tempfile::TempDir,
    pub server: SourceServer,
}

/// A session's bar in this process.
pub struct Session {
    input: Option<PipeWriter>,
    lines: Receiver<Value>,
    served: Option<JoinHandle<()>>,
    asked: u32,
    /// The results that came while something else was waited for.
    results: RefCell<VecDeque<Value>>,
    /// What the settings window shows.
    window: RefCell<Option<Value>>,
}

impl User {
    pub fn new() -> User {
        let user = User {
            tmp: tempfile::Builder::new()
                .prefix("gamebar-command-test-")
                .tempdir()
                .unwrap(),
            server: SourceServer::start(),
        };
        fs::create_dir_all(user.dir().join("skins")).unwrap();
        user
    }

    pub fn root(&self) -> &Path {
        self.tmp.path()
    }

    pub fn add_source(&self, source: &str) {
        settings::add_source(&self.dir(), &Source::parse(source).unwrap()).unwrap();
    }

    pub fn dir(&self) -> PathBuf {
        self.tmp.path().join("user")
    }

    pub fn offer(&self, source: &str, skins: &[(&str, &str)]) {
        let of = |(name, version): &(&str, &str)| skin(name, version, source, vec![]);
        let archives: Vec<Vec<u8>> = skins.iter().map(of).collect();
        let all = skins.iter().zip(&archives);
        let all: Vec<_> = all.map(|((n, v), a)| (*n, *v, 1, a.as_slice())).collect();
        self.server.offer(source, &all);
    }

    /// Makes the user's own skin `name`, which draws `text`.
    pub fn own(&self, name: &str, text: &str, vars: &str) {
        let folder = self.dir().join("skins").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("manifest.toml"), manifest(name, "0.1.0") + vars).unwrap();
        let script = format!("surfaces.under = function() return text {{ value = '{text}' }} end");
        fs::write(folder.join("skin.luau"), script).unwrap();
    }

    pub fn session(&self) -> Session {
        self.session_with(&[], true)
    }

    pub fn session_with(&self, env: &[(&str, &str)], has_network: bool) -> Session {
        let (in_read, input) = std::io::pipe().unwrap();
        let (out_read, out_write) = std::io::pipe().unwrap();
        let at = |name: &str| self.tmp.path().join(name).to_string_lossy().into_owned();
        let mut vars: HashMap<String, String> = [
            ("GAMEBAR_RUNTIME_DIR".to_owned(), at("rt")),
            ("GAMEBAR_USER_DIR".to_owned(), at("user")),
            ("CLAUDE_CONFIG_DIR".to_owned(), at("config")),
        ]
        .into();
        vars.extend(env.iter().map(|(k, v)| ((*k).into(), (*v).into())));
        let config = Config {
            base_env: Arc::new(vars),
            render: render::render,
            clock: wall_clock,
            git: ToolCommand::git(),
            gh: None,
            server: has_network.then(|| self.server.server()),
            count_bash: None,
            git_ttl: SHARED_TTL,
            msys_ttl: SHARED_TTL,
            version: "test".into(),
            placed: None,
            exe: None,
            key: None,
            recheck: Duration::from_secs(60),
            lower_priority: false,
        };
        let served = std::thread::spawn(move || {
            let input = Box::new(BufReader::new(in_read));
            serve(input, Out::new(Box::new(out_write)), config);
        });
        let (tell, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out_read).lines().map_while(Result::ok) {
                if tell.send(serde_json::from_str(&line).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut session = Session {
            input: Some(input),
            lines,
            served: Some(served),
            asked: 0,
            results: RefCell::default(),
            window: RefCell::default(),
        };
        session.send(json!({ "type": "hello", "protocol": PROTOCOL, "version": "test" }));
        session.site(80);
        session.send(json!({ "type": "session", "id": "s", "model": "Opus" }));
        session
    }
}

impl Drop for User {
    /// A bar that ended leaves its threads to the end of the process, which is not the end of a
    /// test: they can still write something.
    fn drop(&mut self) {
        for _ in 0..10 {
            let _ = fs::remove_dir_all(self.tmp.path());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Session {
    pub fn send(&mut self, line: Value) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    pub fn site(&mut self, columns: u32) {
        self.send(json!({ "type": "site", "columns": columns, "maxRows": 3 }));
    }

    /// The next line for which `is_it` holds.
    pub fn line(&self, within: Duration, is_it: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + within;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).ok()?;
            if line["type"] == "window" {
                *self.window.borrow_mut() = Some(line["window"].clone());
            }
            if is_it(&line) {
                return Some(line);
            }
            if line["type"] == "result" {
                self.results.borrow_mut().push_back(line);
            }
        }
    }

    /// The answer to `/game-bar <args>`.
    pub fn ask_all(&mut self, args: &str) -> String {
        self.reply(args)["text"].as_str().unwrap().to_owned()
    }

    /// The settings window that `/game-bar <args>` is answered with.
    pub fn ask_window(&mut self, args: &str) -> Option<Value> {
        let has_window = self.reply(args)["hasWindow"].as_bool().unwrap();
        has_window.then(|| self.window.borrow().clone().expect("no window was told"))
    }

    fn reply(&mut self, args: &str) -> Value {
        self.asked += 1;
        let id = self.asked;
        self.send(json!({ "type": "command", "id": id, "args": args }));
        let reply = self.line(REPLY, |l| l["type"] == "reply");
        let reply = reply.unwrap_or_else(|| panic!("no answer to {args}"));
        assert_eq!(reply["id"], id);
        reply
    }

    /// The answer to `/game-bar skin <args>`.
    pub fn ask(&mut self, args: &str) -> String {
        self.ask_all(&format!("skin {args}"))
    }

    /// What came of a command that was answered before it was done.
    pub fn result(&self) -> String {
        let early = self.results.borrow_mut().pop_front();
        let line = early.or_else(|| self.line(LONG, |l| l["type"] == "result"));
        line.expect("no result")["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The next frame that has `text` in it.
    pub fn frame_with(&self, text: &str) -> Option<String> {
        let of = |l: &Value| strip_ansi(l["text"].as_str().unwrap_or_default()).to_string();
        let line = self.line(LONG, |l| l["type"] == "frame" && of(l).contains(text));
        line.map(|l| of(&l))
    }

    pub fn shows(&self, text: &str) -> bool {
        self.frame_with(text).is_some()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input = None;
        if let Some(served) = self.served.take() {
            let _ = served.join();
        }
    }
}

/// Makes `link` a directory link to `target`, on Windows a junction, which needs no privilege.
pub fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let mut make = std::process::Command::new("cmd");
        make.args(["/C", "mklink", "/J"]);
        // It takes a `/` for the start of an option.
        make.args([link, target].map(|p| p.components().collect::<PathBuf>()));
        let made = make.stdout(std::process::Stdio::null()).status();
        assert!(made.unwrap().success());
    }
}
