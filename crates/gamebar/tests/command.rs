//! `/game-bar skin …`, asked as the mod asks it: a line on a session's stdin, answered on its stdout.

mod source_server;

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gamebar::bar::lines::PROTOCOL;
use gamebar::bar::{Config, Out, SHARED_TTL, render, serve, wall_clock};
use gamebar::settings;
use gamebar::skins::folder::find;
use gamebar::tool::ToolCommand;
use gamebar_core::text::strip_ansi;
use serde_json::{Value, json};
use source_server::{Reply, SourceServer, file, manifest, skin};

/// How long the mod waits for an answer.
const REPLY: Duration = Duration::from_secs(3);
/// Long enough for anything on a busy machine.
const LONG: Duration = Duration::from_secs(30);

struct User {
    tmp: tempfile::TempDir,
    server: SourceServer,
}

/// A session's bar in this process.
struct Session {
    input: Option<PipeWriter>,
    lines: Receiver<Value>,
    served: Option<JoinHandle<()>>,
    asked: u32,
}

impl User {
    fn new() -> User {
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

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("user")
    }

    fn offer(&self, source: &str, skins: &[(&str, &str)]) {
        let of = |(name, version): &(&str, &str)| skin(name, version, source, vec![]);
        let archives: Vec<Vec<u8>> = skins.iter().map(of).collect();
        let all = skins.iter().zip(&archives);
        let all: Vec<_> = all.map(|((n, v), a)| (*n, *v, 1, a.as_slice())).collect();
        self.server.offer(source, &all);
    }

    /// Makes the user's own skin `name`, which draws `text`.
    fn own(&self, name: &str, text: &str, vars: &str) {
        let folder = self.dir().join("skins").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("manifest.toml"), manifest(name, "0.1.0") + vars).unwrap();
        let script = format!("surfaces.under = function() return text {{ value = '{text}' }} end");
        fs::write(folder.join("skin.luau"), script).unwrap();
    }

    fn session(&self) -> Session {
        self.session_with(&[], true)
    }

    fn session_with(&self, env: &[(&str, &str)], has_network: bool) -> Session {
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
            skins: has_network.then(|| self.server.server()),
            count_bash: None,
            git_ttl: SHARED_TTL,
            msys_ttl: SHARED_TTL,
            version: "test".into(),
            placed: None,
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
        };
        session.send(json!({ "type": "hello", "protocol": PROTOCOL, "version": "test" }));
        session.site(80);
        session.send(json!({ "type": "session", "id": "s", "model": "Opus" }));
        session
    }
}

impl Session {
    fn send(&mut self, line: Value) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    fn site(&mut self, columns: u32) {
        self.send(json!({ "type": "site", "columns": columns, "maxRows": 3 }));
    }

    /// The next line for which `is_it` holds.
    fn line(&self, within: Duration, is_it: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + within;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).ok()?;
            if is_it(&line) {
                return Some(line);
            }
        }
    }

    /// The answer to `/game-bar <args>`.
    fn ask_all(&mut self, args: &str) -> String {
        self.asked += 1;
        let id = self.asked;
        self.send(json!({ "type": "command", "id": id, "args": args }));
        let reply = self.line(REPLY, |l| l["type"] == "reply");
        let reply = reply.unwrap_or_else(|| panic!("no answer to {args}"));
        assert_eq!(reply["id"], id);
        reply["text"].as_str().unwrap().to_owned()
    }

    /// The answer to `/game-bar skin <args>`.
    fn ask(&mut self, args: &str) -> String {
        self.ask_all(&format!("skin {args}"))
    }

    /// What came of a command that was answered before it was done.
    fn result(&self) -> String {
        let line = self.line(LONG, |l| l["type"] == "result");
        line.expect("no result")["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn shows(&self, text: &str) -> bool {
        self.line(LONG, |l| {
            l["type"] == "frame" && strip_ansi(l["text"].as_str().unwrap()).contains(text)
        })
        .is_some()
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

const FACES: &str = "[vars.faces]\ntype = 'number'\ndescription = 'How many.'\ndefault = 3\n\
    [vars.title]\ntype = 'string'\ndescription = 'Above.'\n\
    [vars.is_loud]\ntype = 'boolean'\ndescription = 'Noise.'\n\
    [vars.at]\ntype = 'table'\ndescription = 'Where.'\n";

#[test]
fn a_skin_from_a_source_is_found_chosen_and_drawn() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0"), ("plain", "2.0.0")]);
    let mut s = u.session();
    assert_eq!(
        s.ask("list"),
        "* minimal, a part of the bar\nno sources; /game-bar skin add <owner>/<repository>"
    );
    let why = s.ask("use doom");
    assert_eq!(why, "there is no skin \"doom\"; there are minimal");
    s.ask("add https://github.com/A/Skins");
    let said = "a/skins is a source now; it has doom 1.0.0, plain 2.0.0";
    assert_eq!(s.result(), said);
    let list = s.ask("list");
    assert!(
        list.contains("  doom 1.0.0, from a/skins, not installed"),
        "{list}"
    );
    s.ask("use doom");
    assert_eq!(s.result(), "doom is the skin now");
    assert!(s.shows("a/skins"));
    let list = s.ask("list");
    assert!(list.contains("* doom 1.0.0, from a/skins: d"), "{list}");
    s.ask("use dom");
    let why = s.result();
    let names = "there is no skin \"dom\"; there are doom, minimal, plain";
    assert!(why.ends_with(names), "{why}");
    assert_eq!(s.ask("next"), "minimal is the skin now");
    assert_eq!(s.ask("next"), "doom is the skin now");
    let said = s.ask("remove a/skins");
    assert!(said.starts_with("a/skins is no longer a source"), "{said}");
    let list = s.ask("list");
    assert!(list.contains("doom") && !list.contains("plain"), "{list}");
    assert_eq!(s.ask("remove a/skins"), "you have no sources");
}

#[test]
fn a_name_that_two_sources_have_needs_the_source() {
    let u = User::new();
    for source in ["a/skins", "b/skins"] {
        u.offer(source, &[("doom", "1.0.0")]);
        settings::add_source(&u.dir(), &source_of(source)).unwrap();
    }
    let mut s = u.session();
    s.ask("use doom");
    let why = s.result();
    let choice = "choose one of a/skins/doom, b/skins/doom";
    assert!(why.contains(choice), "{why}");
    assert_eq!(settings::read(&u.dir()).unwrap().skin, None);
    for source in ["b/skins", "a/skins"] {
        s.ask(&format!("use {source}/doom"));
        assert_eq!(s.result(), "doom is the skin now");
        assert!(s.shows(source));
        let from = find(&u.dir(), "doom").unwrap().marker.unwrap().source;
        assert_eq!(from, source);
    }
    // The one that is there needs no source to name it.
    assert_eq!(s.ask("use doom"), "doom is the skin now");
    let why = s.ask("use c/skins/doom");
    assert!(why.starts_with("c/skins is no source of yours"), "{why}");
}

fn source_of(text: &str) -> gamebar::skins::source::Source {
    gamebar::skins::source::Source::parse(text).unwrap()
}

#[test]
fn a_declared_variable_is_set_and_a_wrong_value_changes_nothing() {
    let u = User::new();
    u.own("mine", "own", FACES);
    let mut s = u.session();
    assert_eq!(s.ask("use mine"), "mine is the skin now");
    assert!(s.shows("own"));
    assert_eq!(s.ask("set mine faces 5"), "faces of mine is 5 now");
    let why = s.ask("set mine faces x");
    assert_eq!(why, "faces stays as it is: it must be a number");
    let said = s.ask("set mine title two  words");
    assert_eq!(said, "title of mine is \"two  words\" now");
    s.ask("set mine is_loud true");
    s.ask("set mine at { x = 1, 'a' }");
    for bad in ["is_loud 1", "at print", "at {", "faces nan"] {
        let why = s.ask(&format!("set mine {bad}"));
        assert!(why.contains("stays as it is"), "{bad}: {why}");
    }
    let why = s.ask("set mine other 1");
    let has = "it has faces, title, is_loud, at";
    assert!(why.contains(has), "{why}");
    let file = u.dir().join("skin-data/mine/vars.luau");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("faces = 5"), "{text}");
    let params = s.ask("params");
    let lines = [
        "faces = 5 (a number, 3 by default): How many.",
        "title = \"two  words\" (a string, not set by default): Above.",
    ];
    for line in lines {
        assert!(params.contains(line), "{params}");
    }
    let said = s.ask("forget mine");
    assert_eq!(said, "everything that mine saved is deleted");
    assert!(!file.exists());
    assert!(s.ask("params mine").contains("faces = 3 (a number)"));
    assert!(u.dir().join("skins/mine/skin.luau").exists());
    let why = s.ask("params minimal");
    assert!(why.contains("nothing to set"), "{why}");
}

#[test]
fn a_pinned_skin_stays_and_an_unpinned_one_is_updated() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0"), ("doom", "1.1.0")]);
    settings::add_source(&u.dir(), &source_of("a/skins")).unwrap();
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    let version = || find(&u.dir(), "doom").unwrap().manifest.version.to_string();
    assert_eq!(version(), "1.1.0");
    s.ask("pin doom 1.0.0");
    assert_eq!(s.result(), "doom stays at 1.0.0 until it is unpinned");
    assert_eq!(version(), "1.0.0");
    let why = s.ask("update doom");
    assert!(why.contains("doom is pinned to 1.0.0"), "{why}");
    s.ask("update");
    assert_eq!(s.result(), "there is no skin to update");
    assert_eq!(s.ask("unpin doom"), "doom is updated again");
    assert_eq!(s.ask("unpin doom"), "doom is not pinned");
    s.ask("update doom");
    assert_eq!(s.result(), "doom is 1.1.0 now, after 1.0.0");
    s.ask("update");
    assert_eq!(s.result(), "doom 1.1.0 is the newest version");
    let said = s.ask("pin doom");
    assert_eq!(said, "doom stays at 1.1.0 until it is unpinned");
    assert!(s.ask("list").contains("from a/skins, pinned"));
    s.ask("update auto off");
    assert!(!settings::read(&u.dir()).unwrap().auto_update);
    s.ask("update auto on");
    assert!(settings::read(&u.dir()).unwrap().auto_update);
}

#[test]
fn a_large_skin_is_installed_only_after_a_yes_to_that_very_package() {
    let u = User::new();
    let big = vec![0; 201 << 20];
    let archive = skin("doom", "1.0.0", "x", vec![file("package/big", &big)]);
    u.server.offer("a/skins", &[("doom", "1.0.0", 1, &archive)]);
    settings::add_source(&u.dir(), &source_of("a/skins")).unwrap();
    let mut s = u.session();
    // Nobody was asked yet, so there is nothing to agree to.
    for command in ["use doom confirm", "use doom"] {
        s.ask(command);
        let ask = s.result();
        assert!(ask.contains(" MiB in 4 files and folders"), "{ask}");
        assert!(ask.ends_with("/game-bar skin use doom confirm"), "{ask}");
        assert!(find(&u.dir(), "doom").is_err());
    }
    s.ask("use doom confirm");
    assert_eq!(s.result(), "doom is the skin now");
    assert!(find(&u.dir(), "doom").is_ok());
}

#[test]
fn a_slow_source_holds_up_neither_the_answer_nor_the_frames() {
    let u = User::new();
    let slow = REPLY + Duration::from_secs(2);
    let index = json!({ "schema": 1, "skins": [] }).to_string();
    u.server.reply(
        "/a/skins/releases/download/skins/skins.json",
        Reply::Slow(slow, Arc::new(index.into_bytes())),
    );
    let mut s = u.session();
    s.line(LONG, |l| l["type"] == "frame").expect("no frame");
    let start = Instant::now();
    assert_eq!(s.ask("add a/skins"), "asking a/skins for its skins");
    for columns in [90, 100, 110] {
        s.site(columns);
        let frame = s.line(REPLY, |l| l["type"] == "frame" && l["columns"] == columns);
        let frame = frame.expect("the frames stopped");
        assert!(!frame["text"].as_str().unwrap().trim().is_empty());
    }
    // Other commands are answered meanwhile.
    s.ask("list");
    assert!(start.elapsed() < slow, "it was no slow source");
    let said = s.result();
    assert!(said.starts_with("a/skins is a source now"), "{said}");
    assert!(start.elapsed() >= slow);
}

#[test]
fn debug_tells_of_the_skin_and_of_its_variables_by_name_only() {
    let u = User::new();
    u.own("mine", "own", "");
    let script = "vars.token = 'secret'
        surfaces.under = function()
            return row { text { value = 'long text', min_ch_width = 90 }, text { value = 'x' } }
        end";
    fs::write(u.dir().join("skins/mine/skin.luau"), script).unwrap();
    let mut s = u.session();
    s.ask("use mine");
    assert!(s.line(LONG, |l| l["type"] == "chosen").is_some());
    let mut text = s.ask("debug");
    let end = Instant::now() + LONG;
    while !text.contains("token (8 bytes)") && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        text = s.ask("debug");
    }
    for part in [
        "the skin mine",
        "under 80x3",
        "text, dropped",
        "the function took",
        "% of its 20 ms",
        "a layout took",
        "the cells took",
        "variables of its own: token (8 bytes)",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn what_is_no_command_and_no_name_is_refused_before_it_is_a_path() {
    let u = User::new();
    let victim = u.tmp.path().join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("vars.luau"), "return 1").unwrap();
    let mut s = u.session();
    for args in [
        "",
        "skin",
        "skin nothing",
        "skin use",
        "skin set a b",
        "other",
    ] {
        let text = s.ask_all(args);
        assert!(text.starts_with("/game-bar skin list"), "{args}: {text}");
    }
    for name in ["../victim", "..", "Doom", "a\\b", "C:x"] {
        for command in ["use", "update", "pin", "params", "forget"] {
            let text = s.ask(&format!("{command} {name}"));
            assert!(
                text.contains(" is no") || text.contains("no source"),
                "{command}: {text}"
            );
        }
        s.ask(&format!("set {name} a 1"));
    }
    assert!(s.ask("add a/b/c").contains("is no source"));
    assert!(victim.join("vars.luau").exists());
    // Nothing of what was refused left a trace.
    assert!(!u.dir().join("settings.toml").exists());
    assert!(!u.dir().join("skin-data").exists());
}

#[test]
fn the_users_own_skin_is_marked_and_left_alone() {
    let u = User::new();
    u.offer("a/skins", &[("mine", "9.0.0")]);
    settings::add_source(&u.dir(), &source_of("a/skins")).unwrap();
    u.own("mine", "own", "");
    let before = fs::read_to_string(u.dir().join("skins/mine/manifest.toml")).unwrap();
    let mut s = u.session();
    assert!(s.ask("list").contains("  mine 0.1.0, in development: d"));
    for command in ["update mine", "pin mine", "pin mine 9.0.0"] {
        let why = s.ask(command);
        assert!(why.starts_with("mine is your own skin"), "{why}");
    }
    let why = s.ask("use a/skins/mine");
    assert!(why.contains("stands before it"), "{why}");
    s.ask("update");
    assert_eq!(s.result(), "there is no skin to update");
    let after = fs::read_to_string(u.dir().join("skins/mine/manifest.toml")).unwrap();
    assert_eq!(after, before);
}

#[test]
fn a_session_with_a_skin_of_its_own_says_so() {
    let u = User::new();
    u.own("mine", "own", "");
    let mut s = u.session_with(&[("GAMEBAR_SKIN", "mine")], false);
    let said = s.ask("use minimal");
    assert!(said.contains("GAMEBAR_SKIN names mine here"), "{said}");
    // Without the network everything else is still answered.
    let why = s.ask("add a/skins");
    assert!(why.starts_with("nothing is downloaded here"), "{why}");
    assert!(s.ask("list").contains("GAMEBAR_SKIN names mine"));
}

#[test]
fn settings_that_cannot_be_read_are_not_changed() {
    let u = User::new();
    let file = u.dir().join("settings.toml");
    fs::write(&file, "skin = [").unwrap();
    let mut s = u.session();
    let why = s.ask("use minimal");
    assert!(why.contains("settings.toml is not used"), "{why}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "skin = [");
}
