//! `/game-bar skin …`, asked as the mod asks it: a line on a session's stdin, answered on its stdout.

mod session;
mod source_server;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar::lease::{self, Measured};
use gamebar::settings;
use gamebar::skins::download::sha256_of;
use gamebar::skins::folder::find;
use serde_json::json;
use session::{LONG, REPLY, User};
use source_server::{Reply, asset, file, skin};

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
    s.ask("add a/skins");
    s.result();
    assert_eq!(settings::read(&u.dir()).unwrap().sources.len(), 1);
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
        u.add_source(source);
    }
    let mut s = u.session();
    let other = u.session();
    s.ask("use doom");
    let why = s.result();
    let choice = "choose one of a/skins/doom, b/skins/doom";
    assert!(why.contains(choice), "{why}");
    assert_eq!(settings::read(&u.dir()).unwrap().skin, None);
    for source in ["b/skins", "a/skins"] {
        s.ask(&format!("use {source}/doom"));
        assert_eq!(s.result(), "doom is the skin now");
        assert!(s.shows(source));
        // The same version from another source is another skin, in every session.
        assert!(other.shows(source), "{source}");
        let from = find(&u.dir(), "doom").unwrap().marker.unwrap().source;
        assert_eq!(from, source);
    }
    // The one that is there needs no source to name it.
    assert_eq!(s.ask("use doom"), "doom is the skin now");
    let why = s.ask("use c/skins/doom");
    assert!(why.starts_with("c/skins is no source of yours"), "{why}");
}

#[test]
fn a_declared_variable_is_set_and_a_wrong_value_changes_nothing() {
    let u = User::new();
    u.own("mine", "own", FACES);
    let mut s = u.session();
    // What is chosen before the first frame is no change, of which nothing is told.
    s.line(LONG, |l| l["type"] == "frame").expect("no frame");
    assert_eq!(s.ask("use mine"), "mine is the skin now");
    assert!(s.shows("own"));
    // Chosen once more, it starts anew: that is how one that hung comes back.
    let is_chosen = |s: &session::Session| s.line(LONG, |l| l["type"] == "chosen").is_some();
    assert!(is_chosen(&s));
    s.ask("use mine");
    assert!(is_chosen(&s));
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
    let deep = format!("set mine at {}{}", "{".repeat(40), "}".repeat(40));
    let why = s.ask(&deep);
    let has = "it must be a table: ";
    assert!(why.contains(has) && why.contains("too deep"), "{why}");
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
    u.add_source("a/skins");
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
    s.ask("pin doom 1.1.0");
    assert_eq!(s.result(), "doom stays at 1.1.0 until it is unpinned");
    s.ask("pin doom 1.0.0");
    assert_eq!(s.result(), "doom stays at 1.0.0 until it is unpinned");
    assert_eq!(s.ask("unpin doom"), "doom is updated again");
    assert_eq!(s.ask("unpin doom"), "doom is not pinned");
    let said = s.ask("unpin typo");
    assert_eq!(said, "typo is not pinned; there are doom, minimal");
    // It is no name, so nobody looks what is there.
    let said = s.ask("unpin ..");
    assert_eq!(said, ".. is not pinned; there are doom, minimal");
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
    u.add_source("a/skins");
    let mut s = u.session();
    // A yes that does not say to which package agrees to none.
    let code = sha256_of(&archive)[..32].to_owned();
    let yes = format!("use doom confirm {code}");
    for command in [
        "use doom",
        "use doom confirm",
        "use doom confirm 0123456789ab",
    ] {
        s.ask(command);
        let ask = s.result();
        assert!(ask.contains(" MiB in 4 files and folders"), "{ask}");
        assert!(ask.ends_with(&format!("/game-bar skin {yes}")), "{ask}");
        assert!(find(&u.dir(), "doom").is_err());
    }
    // One that does needs no session that remembers what it asked.
    let mut s = u.session();
    s.ask(&yes);
    assert_eq!(s.result(), "doom is the skin now");
    assert!(find(&u.dir(), "doom").is_ok());
}

#[test]
fn a_pin_that_is_no_version_is_told_of() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    settings::pin(&u.dir(), "doom", Some("1.0")).unwrap();
    let mut s = u.session();
    let said = s.ask("use doom");
    let why = r#"doom is pinned to "1.0", which is no version; /game-bar skin unpin doom"#;
    assert_eq!(said, why);

    // Nor is it downloaded because a session asks for it.
    let s = u.session_with(&[("GAMEBAR_SKIN", "doom")], true);
    let is_it = |l: &serde_json::Value| {
        l["text"]
            .as_str()
            .is_some_and(|t| t.contains("its pin is no version"))
    };
    s.line(LONG, |l| l["type"] == "warning" && is_it(l))
        .expect("no warning");
    assert!(find(&u.dir(), "doom").is_err());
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
fn a_skin_that_comes_late_does_not_take_the_place_of_a_later_choice() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    let archive = skin("doom", "1.0.0", "a/skins", vec![]);
    let slow = Reply::Slow(Duration::from_secs(2), Arc::new(archive));
    u.server.reply(&asset("a/skins", "doom", "1.0.0"), slow);
    let mut s = u.session();
    s.ask("use doom");
    assert_eq!(s.ask("use minimal"), "minimal is the skin now");
    let said = s.result();
    let why = "doom@1.0.0 is not installed: you asked for something else meanwhile";
    assert_eq!(said, why);
    let chosen = settings::read(&u.dir()).unwrap().skin;
    assert_eq!(chosen.as_deref(), Some("minimal"));
    assert!(find(&u.dir(), "doom").is_err());

    // Also when both are of one name: what is there stays.
    u.server.offer(
        "b/skins",
        &[("doom", "1.0.0", 1, &skin("doom", "1.0.0", "b", vec![]))],
    );
    u.add_source("b/skins");
    s.ask("use a/skins/doom");
    assert_eq!(s.result(), "doom is the skin now");
    let slow = Reply::Slow(
        Duration::from_secs(2),
        Arc::new(skin("doom", "1.0.0", "b", vec![])),
    );
    u.server.reply(&asset("b/skins", "doom", "1.0.0"), slow);
    s.ask("use b/skins/doom");
    assert_eq!(s.ask("use a/skins/doom"), "doom is the skin now");
    assert_eq!(s.result(), why);
    let from = find(&u.dir(), "doom").unwrap().marker.unwrap().source;
    assert_eq!(from, "a/skins");
}

#[test]
fn what_is_asked_for_last_counts_for_a_pin_and_a_source_too() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0"), ("doom", "1.1.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    let slow = Reply::Slow(
        Duration::from_secs(1),
        Arc::new(skin("doom", "1.0.0", "a/skins", vec![])),
    );
    u.server.reply(&asset("a/skins", "doom", "1.0.0"), slow);
    s.ask("pin doom 1.0.0");
    let said = s.ask("pin doom 1.1.0");
    assert_eq!(said, "doom stays at 1.1.0 until it is unpinned");
    let why = "doom@1.0.0 is not installed: you asked for something else meanwhile";
    assert_eq!(s.result(), why);
    let pin = || settings::read(&u.dir()).unwrap().pins.get("doom").cloned();
    assert_eq!(pin().as_deref(), Some("1.1.0"));
    let version = || find(&u.dir(), "doom").unwrap().manifest.version.to_string();
    assert_eq!(version(), "1.1.0");

    // A source that is removed while something else downloads is not asked any more.
    u.offer("b/skins", &[("plain", "1.0.0")]);
    u.add_source("b/skins");
    s.ask("pin doom 1.0.0");
    s.ask("use b/skins/plain");
    assert!(s.ask("remove b/skins").contains("no longer a source"));
    assert_eq!(s.result(), "doom stays at 1.0.0 until it is unpinned");
    let why = s.result();
    assert!(why.contains("b/skins is no source of yours"), "{why}");
    let is_b = |r: &String| r.contains("/b/skins/");
    assert!(!u.server.requests().iter().any(is_b));
}

#[test]
fn an_unpin_and_a_removal_also_stop_what_is_only_on_its_way() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0"), ("doom", "1.1.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    let second = Duration::from_secs(1);
    let old = Arc::new(skin("doom", "1.0.0", "a/skins", vec![]));
    let path = asset("a/skins", "doom", "1.0.0");
    u.server.reply(&path, Reply::Slow(second, old));
    s.ask("pin doom 1.0.0");
    assert_eq!(s.ask("unpin doom"), "doom is not pinned");
    let why = "doom@1.0.0 is not installed: you asked for something else meanwhile";
    assert_eq!(s.result(), why);
    let version = || find(&u.dir(), "doom").unwrap().manifest.version.to_string();
    assert_eq!(version(), "1.1.0");

    let index = json!({ "schema": 1, "skins": [] }).to_string();
    let index = Arc::new(index.into_bytes());
    let slow = |source: &str| {
        let path = format!("/{source}/releases/download/skins/skins.json");
        u.server.reply(&path, Reply::Slow(second, index.clone()));
    };
    let sources = || settings::read(&u.dir()).unwrap().sources;
    // One that is none yet, and one that is and that another session removes.
    slow("b/skins");
    s.ask("add b/skins");
    assert!(s.ask("remove b/skins").contains("no source of yours"));
    let why = "b/skins is not added: you asked for something else meanwhile";
    assert_eq!(s.result(), why);
    slow("a/skins");
    s.ask("add a/skins");
    settings::remove_source(&u.dir(), &sources()[0]).unwrap();
    assert!(s.result().starts_with("a/skins is not added"));
    assert_eq!(sources(), []);
}

#[test]
fn a_skin_that_a_session_draws_is_not_removed_as_unused() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0"), ("plain", "1.0.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    for name in ["plain", "doom"] {
        s.ask(&format!("use {name}"));
        s.result();
    }
    drop(s);
    let at = |name: &str| u.dir().join(format!("skins/{name}@1.0.0"));
    for name in ["plain", "doom"] {
        let marker = at(name).join("skin-marker.json");
        let marker = fs::File::options().write(true).open(marker).unwrap();
        let long_ago = std::time::SystemTime::now() - 40 * Duration::from_secs(24 * 3600);
        marker.set_modified(long_ago).unwrap();
    }
    let _ = fs::remove_file(u.dir().join("skins/.update.json"));
    let _s = u.session();
    let end = Instant::now() + LONG;
    while at("plain").exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!at("plain").exists(), "nothing was removed");
    assert!(at("doom").exists());
}

#[test]
fn the_next_use_asks_of_a_large_update() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    // Its own look comes with the first frame, and finds nothing to do before there is a skin.
    s.line(LONG, |l| l["type"] == "frame").expect("no frame");
    s.ask("debug");
    s.ask("use doom");
    s.result();
    // As the daily look of some session noted it.
    let file = u.dir().join("skins/.update.json");
    let note = |version: &str| {
        let key = format!("a/skins doom {version}");
        let one = json!({ "sha256": "0", "bytes": 300 << 20, "files": 5, "is_offered": true });
        let look = || Measured::Value(json!({ "waiting": { key: one } }));
        lease::take(Some(&file), None, 1.0, || 1.0, |_| true, look);
    };
    note("1.1.0");
    let said = s.ask("use doom");
    let lines: Vec<_> = said.lines().collect();
    assert_eq!(lines[0], "doom is the skin now");
    let ask = "doom@1.1.0 from a/skins takes 300 MiB in 5 files and folders; \
        to install it all the same: /game-bar skin update doom confirm 0";
    assert_eq!(lines[1..], [ask]);
    note("1.0.0");
    assert_eq!(s.ask("use doom"), "doom is the skin now");
}

#[test]
fn each_skin_that_is_updated_has_a_line_of_its_own() {
    let u = User::new();
    let names: Vec<String> = ('a'..='h').map(|c| c.to_string().repeat(60)).collect();
    let all: Vec<_> = names.iter().map(|n| (n.as_str(), "1.0.0")).collect();
    u.offer("a/skins", &all);
    u.add_source("a/skins");
    let mut s = u.session();
    for name in &names {
        s.ask(&format!("use {name}"));
        assert!(s.result().ends_with("is the skin now"));
    }
    s.ask("update");
    let said = s.result();
    let lines: Vec<_> = said.lines().collect();
    assert_eq!(lines.len(), names.len(), "{said}");
    let is_whole = |line: &&str| line.ends_with("is the newest version");
    assert!(lines.iter().all(is_whole), "{said}");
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
    // Another skin that builds its surface again and again, of which nothing is told after it.
    u.own("busy", "own", "");
    let busy = "local n = 0
        surfaces.under = function() return text { value = n } end
        animate(function() while true do wait(0.1) n += 1 refresh() end end)";
    fs::write(u.dir().join("skins/busy/skin.luau"), busy).unwrap();
    let count = |text: &str, line: &str, before: &str| -> usize {
        let line = text.lines().find(|l| l.contains(line)).expect(line);
        let number = line.split(before).next().unwrap().rsplit(' ').next();
        number.unwrap().parse().unwrap()
    };
    let end = Instant::now() + LONG;
    let mut s = u.session();
    s.line(LONG, |l| l["type"] == "frame").expect("no frame");
    s.ask("use busy");
    assert!(s.line(LONG, |l| l["type"] == "chosen").is_some());
    while count(&s.ask("debug"), "when a surface was built", "x)") < 3 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(100));
    }
    s.ask("use mine");
    assert!(s.line(LONG, |l| l["type"] == "chosen").is_some());
    let mut text = s.ask("debug");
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

    // One surface was built once; the frames of the seconds after that built none.
    while count(&text, "when none was", "x)") < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
        text = s.ask("debug");
    }
    assert_eq!(count(&text, "when a surface was built", "x)"), 1, "{text}");
    let others = count(&text, "when none was", "x)");
    assert!(others >= 2, "{text}");
    assert!(
        count(&text, "ready more than", " frames") < others,
        "{text}"
    );
}

#[test]
fn what_is_no_command_and_no_name_is_refused_before_it_is_a_path() {
    let u = User::new();
    let victim = u.root().join("victim");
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
        assert!(text.starts_with("/game-bar settings"), "{args}: {text}");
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
    u.add_source("a/skins");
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
