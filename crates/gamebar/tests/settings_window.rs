//! `/game-bar settings`: the glyph sets of a terminal, chosen in one session and drawn in all of it.

mod session;
mod source_server;

use std::fs;
use std::path::Path;
use std::time::Duration;

use gamebar::settings;
use gamebar_core::glyph_sets::GlyphSets;
use serde_json::{Value, json};
use session::{LONG, Session, User};

const VSCODE: (&str, &str) = ("TERM_PROGRAM", "vscode");
/// It draws which of two sets the bar may use.
const SCRIPT: &str = "surfaces.under = function(room)
    local g = room.glyphs
    return text { value = (if g.octant then 'fine' else 'plain') .. (if g.half then '+half' else '') }
end";

fn user() -> User {
    let user = User::new();
    user.own("mine", "x", "");
    fs::write(user.dir().join("skins/mine/skin.luau"), SCRIPT).unwrap();
    settings::change(&user.dir(), |doc| settings::put(doc, "skin", "mine")).unwrap();
    user
}

fn is_on(window: &Value, set: &str) -> bool {
    let rows = window["rows"].as_array().unwrap();
    let row = rows.iter().find(|row| row["name"] == set).unwrap();
    row["isOn"].as_bool().unwrap()
}

fn told(session: &Session, within: Duration) -> bool {
    let has = |text: &str| text.contains("/game-bar settings");
    let is_it = |l: &Value| l["type"] == "warning" && l["text"].as_str().is_some_and(has);
    session.line(within, is_it).is_some()
}

#[test]
fn a_choice_counts_at_once_in_every_session_of_the_terminal_and_in_no_other() {
    let user = user();
    let mut one = user.session_with(&[VSCODE], false);
    let two = user.session_with(&[VSCODE], false);
    let mut other = user.session_with(&[("TERM_PROGRAM", "ghostty")], false);
    let mut own = user.session_with(&[VSCODE, ("GAMEBAR_GLYPHS", "half")], false);
    for session in [&one, &two, &other] {
        assert!(session.shows("fine+half"));
    }
    assert!(own.shows("plain+half"));

    let window = one.ask_window("settings glyphs").unwrap();
    assert_eq!(window["tab"], "glyphs");
    assert!(is_on(&window, "half") && is_on(&window, "octant"));
    let window = one.ask_window("settings glyphs off octant").unwrap();
    assert!(is_on(&window, "half") && !is_on(&window, "octant"));
    assert!(one.shows("plain+half"));
    assert!(two.shows("plain+half"));
    // Until it has looked at the settings for sure, which it does every second.
    std::thread::sleep(Duration::from_secs(2));
    other.site(70);
    let frame = other.line(LONG, |l| l["type"] == "frame" && l["columns"] == 70);
    assert!(frame.unwrap()["text"].to_string().contains("fine+half"));

    let window = one.ask_window("settings glyphs off half eighths").unwrap();
    assert!(!is_on(&window, "half") && !is_on(&window, "octant"));
    assert!(two.frame_with("plain").is_some_and(|f| !f.contains("half")));
    let settings = settings::read(&user.dir()).unwrap();
    assert!(settings.glyphs.keys().eq(["vscode"]));
    assert_eq!(settings.skin.as_deref(), Some("mine"));

    // A later start of a session reads it too.
    assert!(user.session_with(&[VSCODE], false).shows("plain"));
    assert!(
        user.session_with(&[("TERM_PROGRAM", "ghostty")], false)
            .shows("fine+half")
    );
    let window = own.ask_window("settings glyphs").unwrap();
    assert!(window["notes"].to_string().contains("GAMEBAR_GLYPHS"));
    own.site(70);
    assert!(own.shows("plain+half"));

    let window = one.ask_window("settings glyphs reset").unwrap();
    assert!(is_on(&window, "half") && is_on(&window, "octant"));
    assert!(two.shows("fine+half"));
}

#[test]
fn a_set_that_the_settings_do_not_name_is_on() {
    let user = user();
    settings::change(&user.dir(), |doc| {
        doc["glyphs_off"]["vscode"] =
            toml_edit::value(toml_edit::Array::from_iter(["octant", "huge"]));
    })
    .unwrap();
    let mut session = user.session_with(&[VSCODE], false);
    let window = session.ask_window("settings glyphs").unwrap();
    let rows = window["rows"].as_array().unwrap();
    let off = rows.iter().filter(|row| row["isOn"] == false);
    assert!(off.map(|row| &row["name"]).eq(["octant"]));
    // Having every set is a choice too.
    session.ask_window("settings glyphs on octant").unwrap();
    let sets = &settings::read(&user.dir()).unwrap().glyphs;
    assert_eq!(sets.get("vscode"), Some(&GlyphSets::all()));
    // What only a newer version knows stays off for it.
    let file = fs::read_to_string(user.dir().join("settings.toml")).unwrap();
    assert!(file.contains("vscode = [\"huge\"]"), "{file}");
}

#[test]
fn an_open_window_follows_a_change_from_elsewhere() {
    let user = user();
    let mut one = user.session_with(&[VSCODE], false);
    let mut two = user.session_with(&[VSCODE], false);
    let window = two.ask_window("settings glyphs").unwrap();
    assert!(is_on(&window, "octant"));
    let shows = |is: bool| {
        let is_it = |l: &Value| l["type"] == "window" && is_on(&l["window"], "octant") == is;
        two.line(LONG, is_it).is_some()
    };
    one.ask_window("settings glyphs off octant").unwrap();
    assert!(shows(false));
    settings::choose_glyphs(&user.dir(), "vscode", |_| Ok(None)).unwrap();
    assert!(shows(true));

    // Also while the bar has no row to draw in.
    let none = json!({ "type": "site", "columns": 80, "maxRows": 0 });
    one.send(none);
    assert!(one.line(LONG, |l| l["rows"] == 0).is_some());
    let half = GlyphSets::named("half");
    settings::choose_glyphs(&user.dir(), "vscode", |_| Ok(half)).unwrap();
    let is_it = |l: &Value| l["type"] == "window" && !is_on(&l["window"], "octant");
    assert!(one.line(LONG, is_it).is_some());
}

#[test]
fn an_image_that_stays_the_same_is_drawn_with_the_new_glyphs() {
    let user = user();
    let folder = user.dir().join("skins/mine");
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins/test/calm.png");
    fs::copy(image, folder.join("a.png")).unwrap();
    let script = "surfaces.under = function() return image { src = 'a.png' } end";
    fs::write(folder.join("skin.luau"), script).unwrap();
    let mut session = user.session_with(&[VSCODE], false);
    let is_drawn = |session: &Session, is_it: fn(char) -> bool| {
        let has = |l: &Value| l["text"].as_str().is_some_and(|text| text.contains(is_it));
        let frame = session.line(LONG, |l| l["type"] == "frame" && has(l));
        assert!(frame.is_some());
    };
    is_drawn(&session, |c| ('\u{1cd00}'..='\u{1cde5}').contains(&c));
    session
        .ask_window("settings glyphs off octant,sextant,wedge")
        .unwrap();
    let is_drawn_without = |l: &Value| {
        let text = l["text"].as_str().unwrap_or_default();
        let is_block = |c| ('\u{2580}'..='\u{259f}').contains(&c);
        l["type"] == "frame" && text.contains(is_block) && !text.contains(|c| c >= '\u{1cd00}')
    };
    assert!(session.line(LONG, is_drawn_without).is_some());
}

#[test]
fn what_cannot_be_chosen_changes_nothing() {
    let user = user();
    let mut session = user.session_with(&[VSCODE], false);
    for sets in ["octant huge", "octant,huge", "octant, huge"] {
        let why = session.ask_all(&format!("settings glyphs on {sets}"));
        assert!(why.contains("\"huge\" is no glyph set"), "{why}");
    }
    let all = Vec::from_iter(GlyphSets::all().names()).join(" ");
    let why = session.ask_all(&format!("settings glyphs off {all}"));
    assert!(why.contains("one glyph set has to stay"), "{why}");
    session.ask_window("settings glyphs reset").unwrap();
    let file = fs::read_to_string(user.dir().join("settings.toml")).unwrap();
    assert!(!file.contains("glyphs"), "{file}");
    for args in [
        "settings glyphs on",
        "settings huge",
        "settings glyphs maybe half",
    ] {
        let text = session.ask_all(args);
        assert!(
            text.contains("/game-bar settings glyphs on|off <set>..."),
            "{text}"
        );
        assert!(session.ask_window(args).is_none(), "{args}");
    }
    let text = session.ask_all("settings glyphs");
    assert!(
        text.contains("[x] half") && text.contains("[x] octant"),
        "{text}"
    );
}

fn tabs(window: &Value) -> Vec<&str> {
    let tabs = window["tabs"].as_array().unwrap();
    tabs.iter().map(|t| t["name"].as_str().unwrap()).collect()
}

/// A user with the skin `set`, which has settings and is drawn, and `mine`, which has none.
fn user_with_settings() -> User {
    let user = user();
    let vars = "[vars.wide]\ntype = 'boolean'\ndescription = 'Wide.'\n\
                [vars.title]\ntype = 'string'\ndescription = 'Title.'\ndefault = 'none'\n";
    user.own("set", "x", vars);
    let script = "surfaces.under = function()
        return text { value = `{vars.title}/{vars.wide}/` }
    end";
    fs::write(user.dir().join("skins/set/skin.luau"), script).unwrap();
    settings::change(&user.dir(), |doc| settings::put(doc, "skin", "set")).unwrap();
    user
}

fn has_tabs(session: &Session, names: &[&str]) -> Value {
    let is_it = |l: &Value| l["type"] == "window" && tabs(&l["window"]) == names;
    let line = session.line(LONG, is_it);
    line.unwrap_or_else(|| panic!("no window with {names:?}"))["window"].clone()
}

#[test]
fn the_skin_that_is_drawn_has_a_tab_when_it_has_settings() {
    let user = user_with_settings();
    let mut session = user.session_with(&[VSCODE], false);
    // The first window there is has it: the window is told after the skin is chosen.
    let window = session.line(LONG, |l| l["type"] == "window").unwrap()["window"].clone();
    assert_eq!(tabs(&window), ["skins", "glyphs", "skin"]);
    assert_eq!(window["tab"], "skins");
    let window = session.ask_window("settings skin").unwrap();
    assert_eq!(window["tab"], "skin");
    let first = session.ask_window("settings").unwrap();
    assert_eq!(first["tab"], "skins");
    assert_eq!(tabs(&first), ["skins", "glyphs", "skin"]);
    session.ask_window("settings skin").unwrap();
    // Nothing changes, so nothing is told, though it looks every second.
    let is_window = |l: &Value| l["type"] == "window";
    assert!(session.line(Duration::from_secs(3), is_window).is_none());
    assert_eq!(window["rows"][0]["isOn"], false);
    assert_eq!(window["rows"][1]["value"], "none");

    // The other skin has nothing to set: the tab is gone, and nobody can open it.
    session.ask("use mine");
    assert_eq!(has_tabs(&session, &["skins", "glyphs"])["tab"], "skins");
    assert!(session.ask_window("settings skin").is_none());
    let why = session.ask_all("settings skin wide true");
    assert!(why.contains("has nothing to set"), "{why}");

    // What was pressed for a skin that is not drawn any more changes no other.
    user.own(
        "third",
        "x",
        "[vars.wide]\ntype = 'boolean'\ndescription = 'x'\n",
    );
    session.ask("use third");
    has_tabs(&session, &["skins", "glyphs", "skin"]);
    let why = session.ask_all("settings skin set/wide true");
    assert!(why.contains("set is not drawn any more"), "{why}");
    for skin in ["set", "third"] {
        assert!(
            session
                .ask(&format!("params {skin}"))
                .contains("wide = not set")
        );
    }
    session.ask("use mine");
    has_tabs(&session, &["skins", "glyphs"]);

    session.ask("use set");
    assert_eq!(
        has_tabs(&session, &["skins", "glyphs", "skin"])["tab"],
        "skins"
    );
}

#[test]
fn the_tab_is_of_the_skin_that_the_session_draws() {
    let user = user_with_settings();
    // Its own variable names one that is not there, so the one in the settings is drawn.
    let mut session = user.session_with(&[VSCODE, ("GAMEBAR_SKIN", "gone")], false);
    has_tabs(&session, &["skins", "glyphs", "skin"]);
    let window = session.ask_window("settings skin").unwrap();
    assert!(window["notes"].to_string().contains("the skin set 0.1.0"));
    let mut other = user.session_with(&[VSCODE, ("GAMEBAR_SKIN", "mine")], false);
    assert!(other.shows("fine+half"));
    std::thread::sleep(Duration::from_secs(2));
    assert!(other.ask_window("settings skin").is_none());
}

#[test]
fn a_setting_that_the_skin_fails_by_can_be_taken_back() {
    let user = user_with_settings();
    let script = "surfaces.under = function()
        if vars.wide then error('too wide') end
        return text { value = 'narrow' }
    end";
    fs::write(user.dir().join("skins/set/skin.luau"), script).unwrap();
    let mut session = user.session_with(&[VSCODE], false);
    assert!(session.shows("narrow"));
    has_tabs(&session, &["skins", "glyphs", "skin"]);
    session.ask_window("settings skin set/wide true").unwrap();
    let has = |l: &Value| {
        l["text"]
            .as_str()
            .is_some_and(|text| text.contains("too wide"))
    };
    assert!(
        session
            .line(LONG, |l| l["type"] == "warning" && has(l))
            .is_some()
    );
    let window = session.ask_window("settings skin").unwrap();
    assert_eq!(window["rows"][0]["command"], "settings skin set/wide false");
    session.ask_window("settings skin set/wide false").unwrap();
    assert!(session.shows("narrow"));
}

#[test]
fn a_file_that_cannot_be_read_is_told() {
    let user = user_with_settings();
    let mut session = user.session_with(&[VSCODE], false);
    has_tabs(&session, &["skins", "glyphs", "skin"]);
    let note = "cannot be read now";
    let window = session.ask_window("settings skin title mine").unwrap();
    assert!(!window["notes"].to_string().contains(note));
    let file = user.dir().join("skin-data/set/vars.luau");
    assert!(file.is_file());
    fs::write(&file, "{ title = ").unwrap();
    let is_it = |l: &Value| l["window"]["notes"].to_string().contains(note);
    let line = session
        .line(LONG, |l| l["type"] == "window" && is_it(l))
        .unwrap();
    assert_eq!(line["window"]["rows"][1]["value"], "mine");
    fs::write(&file, "{ title = 'new' }").unwrap();
    let is_new = |l: &Value| l["window"]["rows"][1]["value"] == "new" && !is_it(l);
    assert!(
        session
            .line(LONG, |l| l["type"] == "window" && is_new(l))
            .is_some()
    );
}

#[test]
fn a_setting_of_the_skin_counts_at_once_and_the_tab_follows_it() {
    let user = user_with_settings();
    let mut one = user.session_with(&[VSCODE], false);
    let mut two = user.session_with(&[VSCODE], false);
    has_tabs(&one, &["skins", "glyphs", "skin"]);
    has_tabs(&two, &["skins", "glyphs", "skin"]);
    two.ask_window("settings skin").unwrap();

    let window = one.ask_window("settings skin wide true").unwrap();
    assert_eq!(window["rows"][0]["isOn"], true);
    assert_eq!(window["rows"][0]["command"], "settings skin set/wide false");
    assert!(one.shows("none/true/"));
    let window = one.ask_window("settings skin title  a  b ").unwrap();
    assert_eq!(window["rows"][1]["value"], "a  b");
    assert!(two.shows("a  b/true/"));
    let window = one.ask_window("settings skin title \"\"").unwrap();
    assert_eq!(window["rows"][1]["value"], "");

    // What another session sets is in an open window too, and the tab stays the one that is shown.
    one.ask("set set title there");
    let is_it = |l: &Value| l["type"] == "window" && l["window"]["rows"][1]["value"] == "there";
    let line = two.line(LONG, is_it).unwrap();
    assert_eq!(line["window"]["tab"], "skin");

    let why = one.ask_all("settings skin wide maybe");
    assert!(why.contains("wide stays as it is"), "{why}");
    let why = one.ask_all("settings skin tall true");
    assert!(why.contains("no variable \"tall\""), "{why}");
    let text = one.ask_all("settings skin");
    assert!(
        text.contains("[x] wide") && text.contains("title = there: Title."),
        "{text}"
    );
    assert!(text.contains("/game-bar settings skin set/<variable> <value>"));
}

#[test]
fn nothing_is_told_while_the_chosen_skin_does_not_draw() {
    let user = user();
    user.own("broken", "x", "");
    fs::write(user.dir().join("skins/broken/skin.luau"), "error('no')").unwrap();
    let mut session = user.session_with(&[VSCODE], false);
    session.ask("use broken");
    assert!(!told(&session, Duration::from_secs(5)));
    session.ask("use mine");
    assert!(told(&session, LONG));
}

#[test]
fn a_terminal_without_a_choice_is_told_of_once() {
    let user = user();
    assert!(told(&user.session_with(&[VSCODE], false), LONG));
    assert!(told(
        &user.session_with(&[("TERM_PROGRAM", "ghostty")], false),
        LONG
    ));
    // Long enough for it to come.
    let silent = Duration::from_secs(5);
    let own = [("TERM_PROGRAM", "other"), ("GAMEBAR_GLYPHS", "half")];
    let minimal = [("TERM_PROGRAM", "third"), ("GAMEBAR_SKIN", "minimal")];
    let chosen = [("TERM_PROGRAM", "fourth")];
    let half = GlyphSets::named("half");
    settings::choose_glyphs(&user.dir(), "fourth", |_| Ok(half)).unwrap();
    let sessions =
        [&[VSCODE][..], &own, &minimal, &chosen].map(|env| user.session_with(env, false));
    let all = sessions.map(|one| std::thread::spawn(move || told(&one, silent)));
    assert_eq!(all.map(|one| one.join().unwrap()), [false; 4]);
}
