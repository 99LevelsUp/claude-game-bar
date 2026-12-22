//! The game registry, the skin selection and the warning line, as this layer hands them
//! to the render (the selection, the entry, the warnings). The command line and the whole render
//! are not run here.

mod common;

use std::rc::Rc;

use common::{Opts, TestHost, draw_named, obj, strip};
use gamebar_core::dirs::user_dir;
use gamebar_core::games::{Game, Registry, read_game};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::layout::fit::fit_tree;
use gamebar_core::nodes::FitEnv;
use gamebar_core::render::{RenderOptions, Scripts, WarningStore, render_session};
use gamebar_core::select::{
    Skin, find_skin, hidden_user_skins, list_skins, next_skin, save_skin, saved_skin, select_skin,
};
use gamebar_core::skin::expr::values_built;
use gamebar_core::skin::load::SkinCache;
use gamebar_core::skin::resolve::resolve_tree;
use gamebar_core::skin::vars::Scope;
use gamebar_core::skin::warnings::{WARNING_SECONDS, warning_line};
use gamebar_core::skin_assets::entry_of;

fn root(host: &TestHost) -> String {
    host.paths.cwd.clone()
}

fn repo(host: &TestHost, parts: &[&str]) -> String {
    let r = root(host);
    let mut all = vec![r.as_str()];
    all.extend(parts);
    host.paths.join(&all)
}

fn fixture_game(host: &mut TestHost, name: &str) -> Rc<Game> {
    let dir = repo(
        host,
        &["crates", "gamebar-core", "tests", "fixtures", "games", name],
    );
    Rc::new(read_game(host, &dir).expect("the fixture game reads"))
}

fn names(skins: &[Skin]) -> Vec<String> {
    skins.iter().map(|s| s.name.clone()).collect()
}

fn select(
    host: &mut TestHost,
    reg: &Registry,
    env: &[(&str, &str)],
) -> gamebar_core::select::Selected {
    let saved: Vec<(String, Option<String>)> = env
        .iter()
        .map(|(k, _)| (k.to_string(), host.env.get(*k).cloned()))
        .collect();
    for (k, v) in env {
        host.set_env(k, v);
    }
    let s = select_skin(host, reg).expect("selects");
    for (k, v) in saved {
        match v {
            Some(v) => host.set_env(&k, &v),
            None => {
                host.env.remove(&k);
            }
        }
    }
    s
}

/// A user skin `name`: a copy of `from` (a file of the repository) as skins/<name>/<name>.toml.
fn user_skin_from(host: &mut TestHost, name: &str, from: &str) {
    let text = host.get(from).expect("the fixture reads");
    user_skin_text(host, name, &text);
}

fn user_skin_text(host: &mut TestHost, name: &str, text: &str) {
    let dir = user_dir(host);
    let file = host
        .paths
        .join(&[&dir, "skins", name, &format!("{name}.toml")]);
    host.put(&file, text);
}

/// What an entry draws at `width`: the text of its first leaf.
fn drawn(host: &mut TestHost, cache: &mut SkinCache, skin: &Skin, width: f64) -> Option<String> {
    let entry = entry_of(host, cache, skin)?;
    let values = Obj::new();
    let scope = Scope::new(None, None, None, &values, 0.0, 0.0);
    let tree = resolve_tree(&entry.root, &scope, &values, &mut |_| {});
    let mut env = FitEnv {
        host,
        assets: None,
        step: "octant".into(),
    };
    let fit = fit_tree(tree, width, 3.0, &mut env, &mut |_| {});
    let mut p = fit.placed.as_ref()?;
    while let Some(k) = p.kids.first() {
        p = k;
    }
    fit.tree.nodes[p.r].p.at("text").as_str().map(String::from)
}

// ---- registry -----------------------------------------------------------------------------------

#[test]
fn the_production_list() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).expect("the registry loads");
    assert_eq!(
        reg.game_names(),
        ["default", "doom", "minecraft"],
        "default, doom, then minecraft"
    );
    assert_eq!(reg.games.iter().filter(|g| g.default).count(), 1);
    assert_eq!(
        reg.default_game().unwrap().name,
        "default",
        "exactly one game is the default"
    );
    let bundled: Vec<String> = reg
        .bundled_skins()
        .into_iter()
        .map(|b| b.skin.name)
        .collect();
    assert_eq!(
        bundled,
        [
            "default",
            "doom",
            "doom-minimal",
            "doom-compact",
            "doom-line",
            "minecraft"
        ],
        "the bundled skins in registry order, each game's in its file's order"
    );
    let mut cache = SkinCache::new();
    for g in &reg.games {
        let dir = repo(&host, &["games", &g.name]);
        let manifest = host.get(&host.paths.join(&[&dir, "game.toml"])).unwrap();
        let m = gamebar_core::skin::toml_doc::parse_toml(&manifest).unwrap();
        assert_eq!(m.get("name").as_str(), Some(g.name.as_str()));
        assert_eq!(g.dir, dir);
        assert!(
            !g.description.is_empty(),
            "{}: read from games/{}/game.toml",
            g.name,
            g.name
        );
        assert!(
            g.skins
                .iter()
                .any(|s| Value::str(s.name.clone()).strict_eq(&g.default_skin)),
            "{}",
            g.name
        );
        if g.name == "default" {
            assert!(g.assets.is_none(), "default: it needs no asset package");
        } else {
            let a = g.assets.as_ref().expect("an asset package");
            assert_eq!(
                a.package.as_str(),
                Some(format!("@claude-game-bar/{}", g.name).as_str())
            );
            assert!(
                a.version.as_str().is_some() && a.integrity.as_str().is_some(),
                "{}: pinned",
                g.name
            );
        }
        let file = host.paths.join(&[&dir, &format!("{}.toml", g.name)]);
        assert!(
            g.skins
                .iter()
                .all(|s| s.file.as_deref() == Some(file.as_str()))
        );
        let f = cache.load(&mut host, &file);
        assert!(
            f.warnings.is_empty(),
            "{}: its skin file loads without a warning: {:?}",
            g.name,
            f.warnings
        );
    }
}

#[test]
fn the_fixture_game_is_data_only_and_draws() {
    let mut host = TestHost::new();
    let mut reg = Registry::load(&mut host).unwrap();
    let fixture = fixture_game(&mut host, "fixture-game");
    let dir = repo(
        &host,
        &[
            "crates",
            "gamebar-core",
            "tests",
            "fixtures",
            "games",
            "fixture-game",
        ],
    );
    assert_eq!(fixture.skins.len(), 1);
    let file = fixture.skins[0].file.clone().unwrap();
    assert!(
        file.starts_with(&dir),
        "its entry names only a skin from its own folder"
    );
    assert!(
        SkinCache::new().load(&mut host, &file).warnings.is_empty(),
        "its skin loads without a warning"
    );

    let before = select(&mut host, &reg, &[("GAMEBAR_SKIN", "fixture")]);
    assert_eq!(
        before.skin.name, "default",
        "before it is registered, the fixture skin is not drawn"
    );
    reg.games.push(fixture.clone());
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "fixture")]);
    assert_eq!(s.skin.name, "fixture");
    let mut cache = SkinCache::new();
    let o = Opts {
        width: 120.0,
        values: obj(r#"{"model.name":"Opus 5.5"}"#),
        ..Opts::default()
    };
    let d = draw_named(&mut host, &reg, &mut cache, "fixture", o);
    assert_eq!(d.text.len(), 1);
    assert!(
        d.text[0].trim().starts_with("FIXTURE Opus 5.5"),
        "it draws its own skin: {:?}",
        d.text
    );
}

#[test]
fn a_skin_whose_file_is_missing_has_no_entry() {
    let mut host = TestHost::new();
    let mut reg = Registry::load(&mut host).unwrap();
    let dir = host.at(&["ghost-game"]);
    host.put(
        &host.paths.join(&[&dir, "game.toml"]),
        "name = \"ghostgame\"\ndescription = \"a game whose skin file is missing\"\ndefault_skin = \"ghost\"\n",
    );
    reg.games.push(Rc::new(read_game(&mut host, &dir).unwrap()));
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "ghost")]);
    assert_eq!(s.skin.name, "ghost");
    assert!(
        s.skin.file.is_none(),
        "a skin a manifest names without a file"
    );
    // No entry to draw: the render draws the default game with a line naming the skin.
    assert!(entry_of(&mut host, &mut SkinCache::new(), &s.skin).is_none());
}

#[test]
fn manifest_vars_and_lines_that_are_no_table_spread_as_3x_spread_them() {
    let mut host = TestHost::new();
    let dir = host.at(&["odd-style-game"]);
    host.put(
        &host.paths.join(&[&dir, "game.toml"]),
        "name = \"oddstyle\"
vars = \"abc\"
lines = [\"x\", \"y\"]
",
    );
    let game = read_game(&mut host, &dir).unwrap();
    // They are spread only when they are objects: a string gives nothing, not its characters,
    // and a list gives its indexes.
    assert_eq!(game.vars.len(), 0, "{:?}", game.vars);
    assert_eq!(game.lines.keys(), ["0", "1"]);
}

#[test]
fn doom_at_80_columns_draws_what_doom_minimal_draws() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    let mut cache = SkinCache::new();
    let o = || Opts {
        width: 78.0,
        rows: f64::INFINITY,
        values: common::raw_sample(),
        now: 1793500000.0,
        ..Opts::default()
    };
    let doom = draw_named(&mut host, &reg, &mut cache, "doom", o()).lines;
    let minimal = draw_named(&mut host, &reg, &mut cache, "doom-minimal", o()).lines;
    assert_eq!(doom, minimal);
}

#[test]
fn no_bundled_skin_is_placed_past_the_size_caps() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    let mut cache = SkinCache::new();
    let skins = [
        "default",
        "doom",
        "doom-minimal",
        "doom-compact",
        "doom-line",
        "minecraft",
    ];
    for name in skins {
        for width in (40..=400).step_by(20) {
            let o = Opts {
                width: width as f64,
                rows: f64::INFINITY,
                values: common::raw_sample(),
                now: 1793500000.0,
                ..Opts::default()
            };
            let d = draw_named(&mut host, &reg, &mut cache, name, o);
            assert!(!d.fit.oversized, "{name} at {width} columns");
        }
    }
}

/// A user skin of one label showing the length of `$a0` as text, where each of `links` variables
/// `a<i>` is `link` of `$a<i+1>` and the last is `last`.
fn chain_skin(links: usize, link: impl Fn(&str) -> String, last: &str) -> String {
    let mut vars: Vec<String> = (0..links)
        .map(|i| format!("a{i} = {}", link(&format!("$a{}", i + 1))))
        .collect();
    vars.push(format!("a{links} = {last}"));
    format!(
        "version = 2\n\n[skin.zz-chain]\nroot = \"top\"\nvars = {{ {} }}\n\n[element.top]\nkind = \"label\"\ntext = \"= len($a0) || ''\"\n",
        vars.join(", ")
    )
}

/// The lines `render_session` draws for the user skin `zz-chain` written as `text`.
fn render_chain(text: &str) -> Vec<String> {
    let mut host = TestHost::new();
    user_skin_text(&mut host, "zz-chain", text);
    host.set_env("GAMEBAR_SKIN", "zz-chain");
    host.set_env("COLUMNS", "300");
    let mut memory = Obj::new();
    let session = json_parse(r#"{"values": {}, "reaction": {}}"#).unwrap();
    render_session(
        &mut host,
        RenderOptions {
            data: Value::Undefined,
            now: 1793500000.0,
            blank: false,
            session: Some(session),
            warning_store: WarningStore::Memory(&mut memory),
            scripts: Scripts::Off,
        },
    )
    .expect("a skin is drawn")
}

#[test]
fn a_chain_that_builds_a_small_value_draws_it() {
    let lines = render_chain(&chain_skin(
        10,
        |next| format!("\"= {next} || {next}\""),
        "\"x\"",
    ));
    assert!(strip(&lines[0]).contains("1024"), "{lines:?}");
}

#[test]
fn a_chain_that_doubles_a_text_past_the_meter_draws_the_default_skin() {
    // 25 links double one byte to 32 MiB.
    let lines = render_chain(&chain_skin(
        25,
        |next| format!("\"= {next} || {next}\""),
        "\"x\"",
    ));
    let all = strip(&lines.join("\n"));
    assert!(
        all.contains("zz-chain failed to draw (Invalid string length)"),
        "{lines:?}"
    );
    assert_eq!(values_built(), 0, "the next render starts afresh");
}

#[test]
fn a_chain_that_doubles_a_list_past_the_meter_draws_the_default_skin() {
    // 20 links double one number to a list of 2^20 numbers.
    let lines = render_chain(&chain_skin(
        20,
        |next| format!("[\"{next}\", \"{next}\"]"),
        "1",
    ));
    let all = strip(&lines.join("\n"));
    assert!(
        all.contains("zz-chain failed to draw (Invalid string length)"),
        "{lines:?}"
    );
}

// ---- registry-v2 --------------------------------------------------------------------------------

/// The registry with the two v2 fixture games, the second of them the default.
fn v2(host: &mut TestHost) -> (Registry, Rc<Game>, Rc<Game>) {
    let mut reg = Registry::load(host).unwrap();
    reg.games = reg
        .games
        .iter()
        .map(|g| {
            let mut g = (**g).clone();
            g.default = false;
            Rc::new(g)
        })
        .collect();
    let fx = fixture_game(host, "fixture-v2");
    let fx_default = fixture_game(host, "fixture-v2-default");
    reg.games.push(fx.clone());
    reg.games.push(fx_default.clone());
    (reg, fx, fx_default)
}

#[test]
fn v2_entries_of_one_file() {
    let mut host = TestHost::new();
    let (reg, fx, _) = v2(&mut host);
    let skins: Vec<&str> = fx.skins.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        skins,
        ["fx", "fx-small"],
        "the game's skins are its file's entries"
    );
    assert!(
        list_skins(&mut host, &reg)
            .iter()
            .any(|s| s.name == "fx-small" && s.entry.as_deref() == Some("fx-small")),
        "skin list names each entry"
    );
    let mut cache = SkinCache::new();
    let s = find_skin(&mut host, &reg, "fx").unwrap();
    assert_eq!(
        drawn(&mut host, &mut cache, &s, 80.0).as_deref(),
        Some("WIDE-WIDE-WIDE")
    );
    assert_eq!(
        drawn(&mut host, &mut cache, &s, 10.0).as_deref(),
        Some("narrow"),
        "an entry draws its own root"
    );
}

#[test]
fn v2_the_default_game() {
    let mut host = TestHost::new();
    let (reg, _, fx_default) = v2(&mut host);
    assert!(
        Rc::ptr_eq(&reg.default_game().unwrap(), &fx_default),
        "the game marked default = true"
    );
    let s = select(&mut host, &reg, &[]);
    assert_eq!(
        s.skin.name, "plain",
        "with no saved choice the default game is drawn"
    );
    assert!(Rc::ptr_eq(s.skin.game.as_ref().unwrap(), &fx_default));
    assert!(
        fx_default.assets.is_none(),
        "the default game needs no asset package"
    );
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "ghost")]);
    assert!(s.warnings.iter().any(|w| w.cause == "unknown-skin") && s.skin.name == "plain");
}

#[test]
fn v2_user_skins() {
    let mut host = TestHost::new();
    let (reg, _, _) = v2(&mut host);
    let mut cache = SkinCache::new();
    user_skin_text(
        &mut host,
        "mine",
        "version = 2\n[skin.other]\nroot = { kind = \"label\", text = \"other\" }\n[skin.mine]\nroot = { kind = \"label\", text = \"mine\" }\n",
    );
    let s = find_skin(&mut host, &reg, "mine").unwrap();
    assert_eq!(
        drawn(&mut host, &mut cache, &s, 80.0).as_deref(),
        Some("mine"),
        "its entry of its own name"
    );
    user_skin_text(
        &mut host,
        "theirs",
        "version = 2\n[skin.first]\nroot = { kind = \"label\", text = \"first\" }\n",
    );
    let s = find_skin(&mut host, &reg, "theirs").unwrap();
    assert_eq!(
        drawn(&mut host, &mut cache, &s, 80.0).as_deref(),
        Some("first"),
        "without it, its first"
    );
    user_skin_text(
        &mut host,
        "old",
        "version = 1\nroot = \"a\"\n[element.a]\nkind = \"row\"\n",
    );
    let s = find_skin(&mut host, &reg, "old").unwrap();
    assert!(
        entry_of(&mut host, &mut cache, &s).is_none(),
        "a user skin in the old format has no entry to draw"
    );
    let f = cache.load(&mut host, s.file.as_deref().unwrap());
    assert!(
        f.warnings
            .iter()
            .any(|w| w.cause == "old-format" && w.message.contains("before 3.0.0"))
    );
}

// ---- the selection ------------------------------------------------------------------------------

fn with_fixtures(host: &mut TestHost) -> (Registry, Rc<Game>) {
    let mut reg = Registry::load(host).unwrap();
    let fixture = fixture_game(host, "fixture-game");
    let sized = fixture_game(host, "fixture-sized");
    reg.games.push(fixture.clone());
    reg.games.push(sized);
    (reg, fixture)
}

#[test]
fn the_user_directory() {
    let mut host = TestHost::new();
    let user = host.at(&["user"]);
    assert_eq!(
        user_dir(&mut host),
        user,
        "the user directory follows GAMEBAR_USER_DIR"
    );
    host.env.remove("GAMEBAR_USER_DIR");
    let home = host.home.clone();
    assert_eq!(
        user_dir(&mut host),
        host.paths.join(&[&home, ".claude", "claude-game-bar"])
    );
}

#[test]
fn nothing_chosen_draws_the_default_game() {
    let mut host = TestHost::new();
    let (reg, fixture) = with_fixtures(&mut host);
    let s = select(&mut host, &reg, &[]);
    assert!(s.skin.name == "default" && s.warnings.is_empty());
    assert_eq!(s.source, "default");
    assert_eq!(
        select(&mut host, &reg, &[("GAMEBAR_THEME", "fixture")])
            .skin
            .name,
        "default",
        "GAMEBAR_THEME is not read"
    );
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "fixture")]);
    assert_eq!(
        s.skin.file, fixture.skins[0].file,
        "the selection carries the skin's file"
    );
    assert_eq!(s.skin.entry.as_deref(), Some("fixture"), "and its entry");
}

#[test]
fn the_sessions_skin_and_the_saved_skin() {
    let mut host = TestHost::new();
    let (reg, _) = with_fixtures(&mut host);
    save_skin(&mut host, "sized-minimal").unwrap();
    assert_eq!(
        saved_skin(&mut host).as_deref(),
        Some("sized-minimal"),
        "a saved skin reads back"
    );
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "fixture")]);
    assert_eq!((s.skin.name.as_str(), s.source), ("fixture", "session"));
    // The name from before 1.0.0 is not read.
    let s = select(&mut host, &reg, &[("DOOMBAR_SKIN", "fixture")]);
    assert_eq!(
        (s.skin.name.as_str(), s.source),
        ("sized-minimal", "saved"),
        "DOOMBAR_SKIN is ignored"
    );
    save_skin(&mut host, "fixture").unwrap();
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "nope")]);
    assert!(s.skin.name == "fixture" && s.warnings.iter().any(|w| w.message.contains("nope")));
    save_skin(&mut host, "gone").unwrap();
    let s = select(&mut host, &reg, &[]);
    assert!(
        s.skin.name == "default" && s.warnings.iter().any(|w| w.message.contains("gone")),
        "a saved skin that is gone gives way to the default"
    );
    let k1 = s.warnings[0].key.clone();
    assert_eq!(
        select(&mut host, &reg, &[]).warnings[0].key,
        k1,
        "a warning's key stays the same"
    );
    let s = select(
        &mut host,
        &reg,
        &[("GAMEBAR_SKIN", "../fixture-game/skins/fixture")],
    );
    assert_ne!(
        s.skin.name, "../fixture-game/skins/fixture",
        "a name that is a path is no skin"
    );
}

#[test]
fn user_skins_never_take_a_bundled_name() {
    let mut host = TestHost::new();
    let (reg, fixture) = with_fixtures(&mut host);
    let basic = repo(
        &host,
        &[
            "crates",
            "gamebar-core",
            "tests",
            "fixtures",
            "skins-v2",
            "basic.toml",
        ],
    );
    user_skin_from(&mut host, "zz-mine", &basic);
    user_skin_from(&mut host, "fixture", &basic);
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "zz-mine")]);
    let user = user_dir(&mut host);
    assert_eq!(
        s.skin.file,
        Some(
            host.paths
                .join(&[&user, "skins", "zz-mine", "zz-mine.toml"])
        )
    );
    assert!(
        s.skin.game.is_none() && s.skin.user,
        "a user skin is found in the user directory"
    );
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "fixture")]);
    assert_eq!(
        s.skin.file, fixture.skins[0].file,
        "a user skin cannot take a bundled skin's name"
    );
    let hidden: Vec<_> = s
        .warnings
        .iter()
        .filter(|w| w.cause == "hidden-skin")
        .collect();
    assert!(
        hidden.len() == 1 && hidden[0].message.contains("skins/fixture/"),
        "{:?}",
        s.warnings
    );
    let none =
        |s: gamebar_core::select::Selected| s.warnings.iter().all(|w| w.cause != "hidden-skin");
    assert!(none(select(
        &mut host,
        &reg,
        &[("GAMEBAR_SKIN", "zz-mine")]
    )));
    assert!(none(select(
        &mut host,
        &reg,
        &[("GAMEBAR_SKIN", "sized-full")]
    )));
    assert_eq!(
        names(&hidden_user_skins(&mut host, &reg)),
        ["fixture"],
        "the hidden user skins are listed apart"
    );
    assert_eq!(
        find_skin(&mut host, &reg, "sized").unwrap().name,
        "sized-full",
        "a game's name finds its default"
    );

    let listed = names(&list_skins(&mut host, &reg));
    let bundled: Vec<String> = reg
        .bundled_skins()
        .into_iter()
        .map(|b| b.skin.name)
        .collect();
    let mut want = bundled.clone();
    want.push("zz-mine".into());
    assert_eq!(
        listed, want,
        "the bundled skins in registry order, then the user's"
    );
    assert_eq!(
        bundled[bundled.len() - 3..],
        ["fixture", "sized-full", "sized-minimal"]
    );
    let unique: std::collections::HashSet<&String> = bundled.iter().collect();
    assert_eq!(unique.len(), bundled.len(), "no name twice");
    assert_eq!(
        next_skin(&mut host, &reg, &bundled[0]),
        Some(bundled[1].clone())
    );
    assert_eq!(
        next_skin(&mut host, &reg, "sized-minimal").as_deref(),
        Some("zz-mine")
    );
    assert_eq!(
        next_skin(&mut host, &reg, "zz-mine"),
        Some(bundled[0].clone()),
        "wraps to the first bundled skin"
    );
}

#[test]
fn the_skin_cycle() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    assert_eq!(
        next_skin(&mut host, &reg, "minecraft").as_deref(),
        Some("default"),
        "wraps to the default game's"
    );
    assert_eq!(
        next_skin(&mut host, &reg, "default").as_deref(),
        Some("doom")
    );
    assert_eq!(
        next_skin(&mut host, &reg, "doom").as_deref(),
        Some("doom-minimal"),
        "on through the skins"
    );
}

// ---- a skin that does not load ------------------------------------------------------------------

#[test]
fn a_broken_skin_warns_and_has_no_entry() {
    let mut host = TestHost::new();
    let reg = Registry::load(&mut host).unwrap();
    user_skin_text(
        &mut host,
        "broken",
        "version = 2\n[skin.broken\nroot = \"a\"\n",
    );
    let s = select(&mut host, &reg, &[("GAMEBAR_SKIN", "broken")]);
    assert_eq!(s.skin.name, "broken");
    let mut cache = SkinCache::new();
    assert!(
        entry_of(&mut host, &mut cache, &s.skin).is_none(),
        "no entry: the render falls back to the default"
    );
    let file = s.skin.file.clone().unwrap();
    let f = cache.load(&mut host, &file);
    assert_eq!(f.warnings.len(), 1);
    let w = &f.warnings[0];
    assert_eq!(w.cause, "parse-error");
    assert_eq!(
        w.key,
        format!("{file}||parse-error|"),
        "the warning key: file, element, cause, subject"
    );
    assert!(
        w.message
            .starts_with("skin \"broken.toml\" does not parse: "),
        "{}",
        w.message
    );
    assert!(!w.message.contains('\n'), "only the parser's first line");
    // What the render falls back to: the default game's default skin, which draws.
    let default = find_skin(&mut host, &reg, "default").unwrap();
    assert!(entry_of(&mut host, &mut cache, &default).is_some());
    // And the warning line it shows.
    let mut seen = Obj::new();
    let line = warning_line(
        &mut host,
        &f.warnings,
        &mut WarningStore::Memory(&mut seen),
        100.0,
        200.0,
    )
    .unwrap()
    .expect("a warning line");
    assert_eq!(line, format!("\x1b[2mgamebar: {}\x1b[0m", w.message));
}

// ---- the warning line ---------------------------------------------------------------------------

fn warned(host: &mut TestHost) -> Vec<gamebar_core::warning::Warning> {
    let from = repo(
        host,
        &[
            "crates",
            "gamebar-core",
            "tests",
            "fixtures",
            "skins-v2",
            "unknown-root-param.toml",
        ],
    );
    user_skin_from(host, "warned", &from);
    let user = user_dir(host);
    let file = host.paths.join(&[&user, "skins", "warned", "warned.toml"]);
    let f = SkinCache::new().load(host, &file);
    assert_eq!(f.warnings.len(), 1, "one warning: {:?}", f.warnings);
    f.warnings.clone()
}

fn shows(line: &Option<String>) -> bool {
    line.as_deref()
        .is_some_and(|l| strip(l).starts_with("gamebar: ") && l.contains("glow"))
}

#[test]
fn the_warning_line_in_a_file() {
    let mut host = TestHost::new();
    let w = warned(&mut host);
    let seen = host.at(&["runtime", "warnings.json"]);
    let mut store = WarningStore::File(seen.clone());
    let now = 1_793_500_000.0;
    assert!(
        shows(&warning_line(&mut host, &w, &mut store, now, 120.0).unwrap()),
        "the first render shows it"
    );
    // The file's bytes: JSON.stringify of { key: { first, last } }, compact, with no newline.
    let mut key = String::new();
    gamebar_core::js::json_quote(&mut key, &w[0].key);
    assert_eq!(
        host.get(&seen).as_deref(),
        Some(format!("{{{key}:{{\"first\":1793500000,\"last\":1793500000}}}}").as_str()),
        "and keeps when it first appeared in the file, as compact JSON"
    );
    assert!(
        shows(&warning_line(&mut host, &w, &mut store, now + 1.0, 120.0).unwrap()),
        "a render after it shows it"
    );

    let times = json_parse(&host.get(&seen).unwrap()).unwrap();
    let shifted = |df: f64, dl: f64| {
        let mut o = Obj::new();
        for (k, t) in times.as_obj().unwrap().entries() {
            let mut s = Obj::new();
            s.set("first", Value::Num(t.get("first").to_number() + df));
            s.set("last", Value::Num(t.get("last").to_number() + dl));
            o.set(k.clone(), Value::Obj(s));
        }
        gamebar_core::js::json_stringify(&Value::Obj(o), "").unwrap()
    };
    host.put(&seen, &shifted(-WARNING_SECONDS, 0.0));
    assert_eq!(
        warning_line(&mut host, &w, &mut store, now + 1.0, 120.0).unwrap(),
        None,
        "gone after 60 s"
    );
    host.put(
        &seen,
        &shifted(-10.0 * WARNING_SECONDS, -WARNING_SECONDS - 2.0),
    );
    assert!(
        shows(&warning_line(&mut host, &w, &mut store, now + 1.0, 120.0).unwrap()),
        "a cause that came back shows"
    );
}

#[test]
fn the_warning_line_in_memory() {
    let mut host = TestHost::new();
    let w = warned(&mut host);
    let mut seen = Obj::new();
    let now = 1000.0;
    let line = warning_line(
        &mut host,
        &w,
        &mut WarningStore::Memory(&mut seen),
        now,
        120.0,
    )
    .unwrap();
    assert!(shows(&line));
    assert!(
        host.observed.iter().any(|n| n == "warnings"),
        "the store in memory is read through observe"
    );
    let line = warning_line(
        &mut host,
        &w,
        &mut WarningStore::Memory(&mut seen),
        now + WARNING_SECONDS,
        120.0,
    )
    .unwrap();
    assert_eq!(line, None, "quiet once it is 60 s old");
    let line = warning_line(
        &mut host,
        &w,
        &mut WarningStore::Memory(&mut seen),
        now + 3.0 * WARNING_SECONDS,
        120.0,
    )
    .unwrap();
    assert!(shows(&line), "back after it ended: new again");

    // More causes are counted, and a line wider than the terminal ends with an ellipsis.
    let mut two = w.clone();
    let mut other = w[0].clone();
    other.key = "another".into();
    two.push(other);
    let mut fresh = Obj::new();
    let line = warning_line(
        &mut host,
        &two,
        &mut WarningStore::Memory(&mut fresh),
        5.0,
        200.0,
    )
    .unwrap()
    .unwrap();
    assert!(strip(&line).ends_with(" (+1 more)"), "{line:?}");
    let mut fresh = Obj::new();
    let line = warning_line(
        &mut host,
        &two,
        &mut WarningStore::Memory(&mut fresh),
        5.0,
        30.0,
    )
    .unwrap()
    .unwrap();
    assert_eq!(gamebar_core::text::vlen(&line), 30);
    assert!(strip(&line).ends_with('…'), "{line:?}");
}
