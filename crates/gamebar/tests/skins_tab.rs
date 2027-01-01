//! The tab of the settings window with the skins: what it lists, and what a press in it does.

mod session;
mod source_server;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebar::settings;
use gamebar::skins::source::{Source, official};
use gamebar::skins::store::{Previews, Store, turn};
use serde_json::{Value, json};
use session::{LONG, Session, User};
use source_server::{Reply, asset, skin};

const ANOTHER: &str = "a/skins";

/// A user without sources, with the official one and another that have skins with previews.
fn user() -> User {
    let user = User::new();
    for (source, names) in [
        (official().as_str(), ["doom", "test"]),
        (ANOTHER, ["doom", "zoo"]),
    ] {
        let of = |name: &str| skin(name, "1.0.0", source, vec![]);
        let archives = names.map(of);
        let all = [0, 1].map(|n| (names[n], "1.0.0", 1, archives[n].as_slice()));
        user.server.offer_with_previews(source, source, &all);
    }
    user
}

/// Each line's command, whether it is chosen, and what else it can do.
fn rows(window: &Value) -> Vec<(String, bool, Vec<String>)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let row = |row: &Value| {
        let actions = row["actions"].as_array().into_iter().flatten();
        let actions = actions.map(|a| text(&a["command"])).collect();
        (
            text(&row["command"]),
            row["isChosen"].as_bool().unwrap(),
            actions,
        )
    };
    window["rows"].as_array().unwrap().iter().map(row).collect()
}

fn is(command: &str, is_chosen: bool, actions: &[&str]) -> (String, bool, Vec<String>) {
    let actions = actions.iter().map(|a| (*a).to_owned()).collect();
    (command.into(), is_chosen, actions)
}

/// The next window that has `expected` for its lines.
fn shows(session: &Session, expected: &[(String, bool, Vec<String>)]) -> Value {
    let is_it = |l: &Value| {
        l["type"] == "window" && l["window"]["tab"] == "skins" && rows(&l["window"]) == expected
    };
    let line = session.line(LONG, is_it);
    line.unwrap_or_else(|| panic!("no window with {expected:#?}"))["window"].clone()
}

fn previews(user: &User) -> usize {
    let requests = user.server.requests();
    requests
        .iter()
        .filter(|r| r.contains(".preview.json"))
        .count()
}

/// Waits until the bar has asked for the first preview.
fn wait_for_a_preview(user: &User) {
    let end = Instant::now() + LONG;
    while previews(user) == 0 {
        assert!(Instant::now() < end, "only {:?}", user.server.requests());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_official_skins_are_listed_and_choosing_one_downloads_it() {
    let user = user();
    let from = official();
    let of = |name: &str| format!("skin use {from}/{name}");
    let mut session = user.session();
    let window = session.ask_window("settings").unwrap();
    assert_eq!(window["tab"], "skins");
    let expected = [
        is("skin use minimal", true, &[]),
        is(&of("doom"), false, &[]),
        is(&of("test"), false, &[]),
    ];
    // The names come first, and the previews as soon as they are there.
    let mut window = shows(&session, &expected);
    if window["rows"][1]["preview"].is_null() {
        window = shows(&session, &expected);
    }
    let preview = &window["rows"][1]["preview"];
    assert_eq!(preview[0][0][0], format!("{from} doom"));
    assert_eq!(preview[0][0][1], "ff0000");
    assert!(window["rows"][0]["preview"][0][0][0].is_string());
    let packages = |r: &String| r.contains(".tar.gz");
    assert!(!user.server.requests().iter().any(packages));
    assert!(settings::read(&user.dir()).unwrap().sources.is_empty());

    session.ask_all(&of("doom"));
    assert!(session.result().contains("doom is the skin now"));
    let expected = [
        is("skin use minimal", false, &[]),
        is("skin use doom", true, &[]),
        is(&of("test"), false, &[]),
    ];
    let window = shows(&session, &expected);
    assert!(window["rows"][1]["preview"].is_array());
    assert_eq!(settings::read(&user.dir()).unwrap().sources, [official()]);

    // Another one is chosen: this one can be deleted, and is offered again then.
    let answer = session.ask("delete doom");
    assert!(answer.contains("choose another one first"), "{answer}");
    session.ask("use minimal");
    let window = session.ask_window("settings skins").unwrap();
    assert_eq!(
        rows(&window)[1],
        is("skin use doom", false, &["skin delete doom"])
    );
    let set = user.dir().join("skin-data/doom/vars.luau");
    fs::create_dir_all(set.parent().unwrap()).unwrap();
    fs::write(&set, "return {}").unwrap();
    assert!(session.ask("delete doom").contains("doom is deleted"));
    assert!(set.exists());
    assert!(!user.dir().join("skins/doom@1.0.0").exists());
    let window = session.ask_window("settings").unwrap();
    assert_eq!(rows(&window)[1], is(&of("doom"), false, &[]));
    // Nobody was asked again meanwhile.
    assert_eq!(previews(&user), 2);

    // Also by its name alone, and when the source was removed.
    session.ask(&format!("remove {from}"));
    session.ask("use doom");
    assert!(session.result().contains("doom is the skin now"));
}

#[test]
fn a_skin_of_another_source_stands_beside_one_of_its_name() {
    let user = user();
    user.add_source(ANOTHER);
    user.own("test", "mine", "");
    let from = official();
    let mut session = user.session_with(&[("GAMEBAR_SKIN", "zoo")], true);
    assert!(session.shows(ANOTHER), "the session draws what it names");
    session.ask_window("settings").unwrap();
    // The own skin hides the one that is offered, and the skin of this session has no cross.
    let window = shows(
        &session,
        &[
            is("skin use minimal", true, &[]),
            is(&format!("skin use {from}/doom"), false, &[]),
            is(&format!("skin use {ANOTHER}/doom"), false, &[]),
            is("skin use zoo", false, &[]),
            is("skin use test", false, &[]),
        ],
    );
    assert!(
        window["notes"]
            .to_string()
            .contains("GAMEBAR_SKIN names zoo")
    );
    assert!(window["rows"][2]["sample"].to_string().contains(ANOTHER));
    assert!(window["rows"][4]["preview"].is_null());
    for (name, why) in [
        ("zoo", "GAMEBAR_SKIN names zoo"),
        ("test", "your own skin"),
        ("minimal", "a part of the bar"),
        ("gone", "gone"),
    ] {
        let answer = session.ask(&format!("delete {name}"));
        assert!(answer.contains(why), "{answer}");
    }
    assert!(user.dir().join("skins/test/skin.luau").exists());
    assert!(user.dir().join("skins/zoo@1.0.0").exists());

    // One of them is downloaded; that of the other source is still offered.
    session.ask_all(&format!("skin use {from}/doom"));
    session.result();
    let rows = rows(&session.ask_window("settings").unwrap());
    assert_eq!(rows[1], is("skin use doom", true, &[]));
    assert_eq!(rows[2], is(&format!("skin use {ANOTHER}/doom"), false, &[]));
}

#[test]
fn a_preview_that_is_not_what_was_published_is_left_out() {
    let user = user();
    let from = official();
    let path = asset(from.as_str(), "doom", "1.0.0").replace(".tar.gz", ".preview.json");
    let other = br#"{"schema":1,"lines":[[["other",null,null]]]}"#;
    user.server.serve(&path, other);
    let mut session = user.session();
    session.ask_window("settings").unwrap();
    let has_test = |l: &Value| {
        let rows = l["window"]["rows"].as_array();
        rows.is_some_and(|rows| rows.len() == 3 && rows[2]["preview"].is_array())
    };
    let window = session.line(LONG, has_test).unwrap()["window"].clone();
    assert!(window["rows"][1]["preview"].is_null());
}

fn preview_of(name: &str) -> String {
    asset(official().as_str(), name, "1.0.0").replace(".tar.gz", ".preview.json")
}

#[test]
fn a_chosen_skin_does_not_wait_for_the_previews() {
    let user = user();
    let slow = Reply::Slow(Duration::from_secs(14), Arc::new(Vec::new()));
    user.server.reply(&preview_of("doom"), slow);
    let mut session = user.session();
    session.ask_window("settings").unwrap();
    let is_offered = |l: &Value| l["window"]["rows"].as_array().is_some_and(|r| r.len() == 3);
    session.line(LONG, is_offered).unwrap();
    wait_for_a_preview(&user);
    session.ask_all(&format!("skin use {}/test", official()));
    let result = session.line(Duration::from_secs(8), |l| l["type"] == "result");
    let text = result.expect("it waited")["text"].to_string();
    assert!(text.contains("test is the skin now"), "{text}");
}

#[test]
fn a_source_added_during_a_look_is_asked_after_it() {
    let user = user();
    let slow = Reply::Slow(Duration::from_secs(3), Arc::new(Vec::new()));
    user.server.reply(&preview_of("doom"), slow);
    let mut session = user.session();
    session.ask_window("settings").unwrap();
    wait_for_a_preview(&user);
    user.add_source(ANOTHER);
    session.ask_window("settings").unwrap();
    let has_zoo = |l: &Value| {
        let rows = l["window"]["rows"].as_array();
        let mut rows = rows.into_iter().flatten();
        rows.any(|row| row["name"] == "zoo 1.0.0" && row["preview"].is_array())
    };
    assert!(session.line(LONG, has_zoo).is_some());
}

#[test]
fn choosing_does_not_bring_back_a_source_that_was_just_removed() {
    let user = user();
    user.add_source(ANOTHER);
    let mut session = user.session();
    let held = turn(&user.dir()).unwrap();
    let args = format!("skin use {ANOTHER}/zoo");
    session.send(json!({ "type": "command", "id": 99, "args": args }));
    std::thread::sleep(Duration::from_millis(500));
    settings::remove_source(&user.dir(), &Source::parse(ANOTHER).unwrap()).unwrap();
    drop(held);
    let reply = session.line(LONG, |l| l["type"] == "reply").unwrap();
    let text = reply["text"].to_string();
    assert!(text.contains("is no source of yours"), "{text}");
    assert!(settings::read(&user.dir()).unwrap().sources.is_empty());
}

#[test]
fn a_source_is_asked_each_hour_and_sooner_for_what_is_missing() {
    const NOW: i64 = 1_800_000_000_000;
    const MINUTE: i64 = 60_000;
    let user = user();
    let (from, server) = (official(), &user.server);
    let store = Store::new(user.dir(), server.server(), false);
    let look = |at: i64| {
        let before = server.requests().len();
        store.look_at(&[official()], at);
        server.requests().len() - before
    };
    let has = |name: &str| Previews::read(&user.dir()).of(from.as_str(), name);

    // No network: the next look asks again.
    let index = format!("/{from}/releases/download/skins/skins.json");
    server.reply(&index, Reply::HangUp);
    look(NOW);
    assert!(has("doom").is_none());
    let of = |name: &str| skin(name, "1.0.0", "a", vec![]);
    let (doom, test) = (of("doom"), of("test"));
    let all: [(&str, &str, i64, &[u8]); 2] =
        [("doom", "1.0.0", 1, &doom), ("test", "1.0.0", 1, &test)];
    server.offer_with_previews(from.as_str(), "first", &all);
    assert_eq!(look(NOW + 1), 3);
    let first = has("doom").unwrap();

    assert_eq!(look(NOW + 59 * MINUTE), 0);
    // Only the index, for the previews are the same.
    assert_eq!(look(NOW + 61 * MINUTE), 1);

    // New ones, of which one cannot be had: it is asked for again soon.
    server.offer_with_previews(from.as_str(), "second", &all);
    let path = preview_of("doom");
    server.serve(&path, b"");
    server.reply(&path, Reply::HangUp);
    let later = NOW + 122 * MINUTE;
    look(later);
    assert!(has("doom").is_none());
    let second = has("test").unwrap();
    assert_ne!(second, first);
    assert_eq!(look(later + 9 * MINUTE), 0);
    server.offer_with_previews(from.as_str(), "second", &all);
    assert_eq!(look(later + 11 * MINUTE), 2);
    assert_ne!(has("doom").unwrap(), first);

    // A look at another source leaves them alone.
    let another = Source::parse(ANOTHER).unwrap();
    store.look_at(&[another], later);
    assert!(Previews::read(&user.dir()).of(ANOTHER, "zoo").is_some());
    assert!(has("doom").is_some());
}

#[test]
fn what_is_listed_is_what_a_press_gets() {
    let user = user();
    user.own("minimal", "mine", "");
    fs::write(
        user.dir().join("settings.toml"),
        "sources = ['a/skins', 'a/gone']\n[pins]\ndoom = '0.9.0'\n",
    )
    .unwrap();
    let store = Store::new(user.dir(), user.server.server(), false);
    store.look_at(&[official()], 1_800_000_000_000);
    let mut session = user.session_with(&[], false);
    let window = session.ask_window("settings").unwrap();
    assert_eq!(window["rows"][0]["sample"], "built in");
    assert!(window["rows"][0]["preview"].is_array());
    assert_eq!(window["rows"][1]["name"], "doom 0.9.0");
    assert_eq!(
        window["rows"][1]["sample"],
        json!("pinned, downloads when chosen")
    );
    let notes = window["notes"].to_string();
    for source in ["a/skins", "a/gone"] {
        assert!(
            notes.contains(&format!("What {source} has is not known yet")),
            "{notes}"
        );
    }
    assert!(!notes.contains(official().as_str()), "{notes}");
}

#[test]
fn nothing_is_asked_for_without_a_look_or_a_network() {
    let user = user();
    let mut session = user.session();
    assert!(session.line(LONG, |l| l["type"] == "window").is_some());
    session.ask_window("settings glyphs").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(user.server.requests().is_empty());

    let mut inert = user.session_with(&[], false);
    let window = inert.ask_window("settings").unwrap();
    assert_eq!(rows(&window), [is("skin use minimal", true, &[])]);
    assert!(window["notes"].to_string().contains("not known yet"));
    let answer = inert.ask_all(&format!("skin use {}/doom", official()));
    assert!(answer.contains("GAMEBAR_INERT"), "{answer}");
    assert!(!fs::exists(user.dir().join("settings.toml")).unwrap());
}
