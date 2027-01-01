//! The tab of the settings window with the skins: what it lists, and what a press in it does.

mod session;
mod source_server;

use std::fs;
use std::time::Duration;

use gamebar::settings;
use gamebar::skins::source::official;
use serde_json::Value;
use session::{LONG, Session, User};
use source_server::{asset, skin};

const ANOTHER: &str = "a/skins";

/// A user without sources, with the official one and another that have skins with previews.
fn user() -> User {
    let user = User::new();
    for (source, names) in [
        (official().as_str(), ["doom", "test"]),
        (ANOTHER, ["doom", "other"]),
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

#[test]
fn the_official_skins_are_listed_and_choosing_one_downloads_it() {
    let user = user();
    let from = official();
    let of = |name: &str| format!("skin use {from}/{name}");
    let mut session = user.session();
    let window = session.ask_window("settings").unwrap();
    assert_eq!(window["tab"], "skins");
    let expected = [
        is(&of("doom"), false, &[]),
        is("skin use minimal", true, &[]),
        is(&of("test"), false, &[]),
    ];
    // The names come first, and the previews as soon as they are there.
    let mut window = shows(&session, &expected);
    if window["rows"][0]["preview"].is_null() {
        window = shows(&session, &expected);
    }
    let preview = &window["rows"][0]["preview"];
    assert_eq!(preview[0][0][0], format!("{from} doom"));
    assert_eq!(preview[0][0][1], "ff0000");
    assert!(window["rows"][1]["preview"][0][0][0].is_string());
    let packages = |r: &String| r.contains(".tar.gz");
    assert!(!user.server.requests().iter().any(packages));
    assert!(settings::read(&user.dir()).unwrap().sources.is_empty());

    session.ask_all(&of("doom"));
    assert!(session.result().contains("doom is the skin now"));
    let expected = [
        is("skin use doom", true, &[]),
        is("skin use minimal", false, &[]),
        is(&of("test"), false, &[]),
    ];
    let window = shows(&session, &expected);
    assert!(window["rows"][0]["preview"].is_array());
    assert_eq!(settings::read(&user.dir()).unwrap().sources, [official()]);

    // Another one is chosen: this one can be deleted, and is offered again then.
    let answer = session.ask("delete doom");
    assert!(answer.contains("choose another one first"), "{answer}");
    session.ask("use minimal");
    let window = session.ask_window("settings skins").unwrap();
    assert_eq!(
        rows(&window)[0],
        is("skin use doom", false, &["skin delete doom"])
    );
    assert!(session.ask("delete doom").contains("doom is deleted"));
    assert!(!user.dir().join("skins/doom@1.0.0").exists());
    let window = session.ask_window("settings").unwrap();
    assert_eq!(rows(&window)[0], is(&of("doom"), false, &[]));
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
    let mut session = user.session_with(&[("GAMEBAR_SKIN", "other")], true);
    assert!(session.shows(ANOTHER), "the session draws what it names");
    session.ask_window("settings").unwrap();
    // The own skin hides the one that is offered, and the skin of this session has no cross.
    let window = shows(
        &session,
        &[
            is(&format!("skin use {from}/doom"), false, &[]),
            is(&format!("skin use {ANOTHER}/doom"), false, &[]),
            is("skin use minimal", true, &[]),
            is("skin use other", false, &[]),
            is("skin use test", false, &[]),
        ],
    );
    assert!(
        window["notes"]
            .to_string()
            .contains("GAMEBAR_SKIN names other")
    );
    assert!(window["rows"][1]["sample"].to_string().contains(ANOTHER));
    assert!(window["rows"][4]["preview"].is_null());
    for (name, why) in [
        ("other", "GAMEBAR_SKIN names other"),
        ("test", "your own skin"),
        ("minimal", "a part of the bar"),
        ("gone", "gone"),
    ] {
        let answer = session.ask(&format!("delete {name}"));
        assert!(answer.contains(why), "{answer}");
    }
    assert!(user.dir().join("skins/test/skin.luau").exists());
    assert!(user.dir().join("skins/other@1.0.0").exists());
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
    assert!(window["rows"][0]["preview"].is_null());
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
