//! What a session shows: the minimal skin, the user's own ones and what moves in them, drawn by the
//! bar's own render through a host in a temporary root.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use gamebar::bar::render::render;
use gamebar::bar::show::Show;
use gamebar::bar::{MIN_GAP, RenderInput, wall_clock};
use gamebar::host::LiveHost;
use gamebar_core::metrics::registry::Registry;
use gamebar_core::text::{strip_ansi, vlen};

struct Session {
    env: HashMap<String, String>,
    metrics: Registry,
    show: Show,
    data: Value,
    now: f64,
    root: tempfile::TempDir,
}

impl Drop for Session {
    /// Nothing is written into the root any more when it goes.
    fn drop(&mut self) {
        self.show.end();
    }
}

impl Session {
    fn new() -> Session {
        let root = tempfile::Builder::new()
            .prefix("gamebar-skin-test-")
            .tempdir()
            .unwrap();
        let at = |name: &str| root.path().join(name).to_string_lossy().into_owned();
        let env = [
            ("GAMEBAR_RUNTIME_DIR", at("rt")),
            ("GAMEBAR_USER_DIR", at("user")),
            ("CLAUDE_CONFIG_DIR", at("home")),
            ("HOME", at("home")),
            ("USERPROFILE", at("home")),
            ("GAMEBAR_INERT", "1".into()),
        ];
        fs::create_dir_all(root.path().join("rt")).unwrap();
        let now = wall_clock().floor();
        Session {
            env: env.map(|(k, v)| (k.to_owned(), v)).into(),
            metrics: Registry::new(),
            show: Show::new(Arc::new(|| ())),
            data: json!({
                "session_id": "s",
                "model": { "display_name": "Opus 5.5" },
                "effort": { "level": "high" },
                "workspace": { "current_dir": "/work/project" },
                "context_window": { "context_window_size": 1_000_000, "used_percentage": 40 },
                "rate_limits": {
                    "five_hour": { "used_percentage": 30, "resets_at": now + 8000.0 },
                    "seven_day": { "used_percentage": 75, "resets_at": now + 200_000.0 },
                },
            }),
            root,
            now,
        }
    }

    fn user(&self) -> PathBuf {
        self.root.path().join("user")
    }

    fn set(&mut self, key: &str, value: &str) {
        self.env.insert(key.into(), value.into());
    }

    fn skin(&self, name: &str, source: &str) -> PathBuf {
        let dir = self.user().join("skins").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("skin.luau"), source).unwrap();
        let manifest =
            format!("name = '{name}'\nversion = '1.0.0'\ndescription = ''\ncontract = 1\n");
        fs::write(dir.join("manifest.toml"), manifest).unwrap();
        dir
    }

    fn hung(&mut self, columns: u32, rows: u32, hangs: u32) -> Vec<String> {
        let mut host = LiveHost::new(Arc::new(self.env.clone()), self.env.clone());
        let input = RenderInput {
            metrics: &mut self.metrics,
            data: self.data.clone(),
            now: self.now,
            columns,
            rows,
            hangs,
            show: Some(&mut self.show),
        };
        render(&mut host, input).unwrap()
    }

    /// The lines once the skin has all that it uses.
    fn ansi(&mut self, columns: u32, rows: u32) -> Vec<String> {
        for _ in 0..5 {
            let lines = self.hung(columns, rows, 0);
            if !self.show.take_unsettled() {
                return lines;
            }
        }
        panic!("the skin does not settle");
    }

    fn drawn(&mut self, columns: u32, rows: u32) -> Vec<String> {
        plain(&self.ansi(columns, rows))
    }
}

fn plain(lines: &[String]) -> Vec<String> {
    let plain = lines.iter().map(|l| strip_ansi(l).trim_end().to_owned());
    plain.collect()
}

fn write_settings(user: &Path, text: &str) {
    fs::create_dir_all(user).unwrap();
    fs::write(user.join("settings.toml"), text).unwrap();
}

#[test]
fn the_minimal_skin_is_one_line_at_every_size() {
    let mut s = Session::new();
    for (columns, rows) in [
        (36, 3),
        (48, 3),
        (58, 1),
        (58, 3),
        (80, 1),
        (80, 3),
        (120, 3),
        (200, 5),
    ] {
        let lines = s.ansi(columns, rows);
        let text = plain(&lines).join("\n");
        println!("{columns}x{rows}\n{text}");
        assert_eq!(lines.len(), 1, "{text}");
        assert!(lines.iter().all(|l| vlen(l) <= columns as usize), "{text}");
        for part in ["🧠", "40%", "🕔", "2h13m", "📅", "2d07h"] {
            assert!(text.contains(part), "{part} at {columns}x{rows}\n{text}");
        }
        // The folder gives way first, then the model, and nothing is cut.
        assert_eq!(text.contains("Opus 5.5 🌔"), columns > 48, "{text}");
        assert_eq!(text.contains("project"), columns > 58, "{text}");
        assert!(!text.contains('…'), "{text}");
    }
    assert_eq!(s.show.take_warnings(), Vec::<String>::new());
    // Nothing was needed of the user's folder, and nothing was put there.
    assert!(!s.user().exists());

    s.set("GAMEBAR_GLYPHS", "half");
    let text = s.drawn(80, 3).join("\n");
    for word in ["Opus 5.5 high", "ctx ", "5h ", "7d "] {
        assert!(text.contains(word), "{text}");
    }
}

#[test]
fn a_limit_that_is_not_known_is_left_out_but_the_context_never() {
    let mut s = Session::new();
    s.data = json!({ "session_id": "s", "model": { "display_name": "Opus 5.5" } });
    for rows in [1, 3] {
        let text = s.drawn(80, rows).join("\n");
        assert!(text.contains("Opus 5.5"), "{text}");
        assert!(!text.contains(['🕔', '📅']), "{text}");
        assert!(text.contains("🧠") && text.contains(" -"), "{text}");
        assert!(!text.contains('%'), "{text}");
    }
}

#[test]
fn the_users_own_limit_of_rows_only_lowers_them() {
    let mut s = Session::new();
    let source = "surfaces.under = function(r) return text { value = `{r.ch_height}` } end";
    s.skin("tall", source);
    s.set("GAMEBAR_SKIN", "tall");
    for (own, rows) in [("3", "3"), ("9", "5"), ("0", "5"), ("x", "5")] {
        s.set("GAMEBAR_MAX_ROWS", own);
        assert_eq!(s.drawn(80, 5), [rows], "{own}");
    }
}

#[test]
fn the_first_skin_there_is_of_those_asked_for_is_drawn() {
    let mut s = Session::new();
    s.skin(
        "one",
        "surfaces.under = function() return text { value = 'one' } end",
    );
    s.skin(
        "two",
        "surfaces.under = function() return text { value = 'two' } end",
    );
    write_settings(&s.user(), "skin = \"two\"\n");
    assert_eq!(s.drawn(80, 3), ["two"]);
    assert!(!s.show.take_chosen_anew());
    s.set("GAMEBAR_SKIN", "one");
    assert_eq!(s.drawn(80, 3), ["one"]);
    assert!(s.show.take_chosen_anew());
    assert_eq!(s.show.take_warnings(), Vec::<String>::new());

    // One that is not there is told once, and the next one is drawn.
    s.set("GAMEBAR_SKIN", "missing");
    for _ in 0..3 {
        assert_eq!(s.drawn(80, 3), ["two"]);
    }
    assert_eq!(s.show.take_warnings(), ["there is no skin \"missing\""]);
    s.set("GAMEBAR_SKIN", "../skins/one");
    assert_eq!(s.drawn(80, 3), ["two"]);
    let why = ["\"../skins/one\" is not the name of a skin"];
    assert_eq!(s.show.take_warnings(), why);
    s.set("GAMEBAR_SKIN", "minimal");
    assert!(s.drawn(80, 3)[0].starts_with("Opus 5.5"));
}

#[test]
fn a_change_of_the_settings_is_seen_within_a_second() {
    let mut s = Session::new();
    s.skin(
        "one",
        "surfaces.under = function() return text { value = 'one' } end",
    );
    assert!(s.drawn(80, 3)[0].starts_with("Opus 5.5"));
    write_settings(&s.user(), "skin = \"one\"\n");
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(s.drawn(80, 3), ["one"]);
}

#[test]
fn a_development_build_is_marked_unless_there_is_an_error_to_mark() {
    let mut s = Session::new();
    s.show.is_development = true;
    let last = |lines: Vec<String>| lines.last().unwrap().chars().last();
    assert_eq!(last(s.drawn(80, 3)), Some('d'));
    s.skin("bad", "surfaces.under = function() error('no') end");
    s.set("GAMEBAR_SKIN", "bad");
    assert_eq!(last(s.drawn(80, 3)), Some('!'));
}

#[test]
fn a_skin_that_hung_twice_is_left_out_until_another_is_chosen() {
    let mut s = Session::new();
    s.skin(
        "one",
        "surfaces.under = function() return text { value = 'one' } end",
    );
    s.skin(
        "two",
        "surfaces.under = function() return text { value = 'two' } end",
    );
    s.set("GAMEBAR_SKIN", "one");
    assert!(plain(&s.hung(80, 3, 2))[0].starts_with("Opus 5.5"));
    // A choice that does not count here changes nothing.
    write_settings(&s.user(), "skin = \"two\"\n");
    std::thread::sleep(Duration::from_millis(1100));
    assert!(plain(&s.hung(80, 3, 2))[0].starts_with("Opus 5.5"));
    assert!(!s.show.take_chosen_anew());
    s.set("GAMEBAR_SKIN", "two");
    assert_eq!(plain(&s.hung(80, 3, 2)), ["two"]);
}

#[test]
fn a_skin_that_fails_gives_way_to_the_minimal_one_with_a_mark() {
    let mut s = Session::new();
    s.skin("broken", "local x = nil + 1");
    s.set("GAMEBAR_SKIN", "broken");
    let lines = s.drawn(80, 3);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("Opus 5.5"), "{lines:?}");
    assert!(lines[0].ends_with('!'), "{lines:?}");
    let warnings = s.show.take_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("broken"), "{warnings:?}");
}

#[test]
fn a_frame_without_a_change_reads_no_file_and_runs_no_script() {
    let mut s = Session::new();
    let dir = s.skin(
        "counting",
        "local n = 0
        surfaces.under = function()
            n += 1
            return text { value = `{n} {metrics.model.name.value}` }
        end",
    );
    s.set("GAMEBAR_SKIN", "counting");
    let first = s.drawn(80, 3);
    assert!(first[0].ends_with("Opus 5.5"), "{first:?}");
    fs::remove_dir_all(dir).unwrap();
    for _ in 0..3 {
        assert_eq!(s.drawn(80, 3), first);
        assert_eq!(plain(&s.show.go_on().unwrap()), first);
    }
    assert_eq!(s.show.take_warnings(), Vec::<String>::new());
}

#[test]
fn a_text_that_scrolls_goes_on_between_two_refreshes() {
    let mut s = Session::new();
    s.skin(
        "moving",
        "surfaces.under = function()
            return text {
                value = 'a text that is too long for its place',
                max_ch_width = 10,
                scroll = true,
                scroll_speed = 10,
            }
        end",
    );
    s.set("GAMEBAR_SKIN", "moving");
    let first = s.drawn(80, 3);
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let at = s.show.next_wake().expect("nothing moves");
        assert!(at < end, "it does not move");
        std::thread::sleep(at.saturating_duration_since(Instant::now()).max(MIN_GAP));
        if plain(&s.show.go_on().unwrap()) != first {
            break;
        }
    }
    // Without room only the variables go on, also when the text is long due. There is no time for
    // them while their thread works.
    std::thread::sleep(Duration::from_secs(1));
    let next = loop {
        s.show.hide();
        if let Some(next) = s.show.next_wake() {
            break next;
        }
        assert!(Instant::now() < end, "the variables do not go on");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(next > Instant::now(), "it goes on where nothing is drawn");
}

#[test]
fn the_variables_of_a_skin_are_kept() {
    let mut s = Session::new();
    s.skin(
        "keeping",
        "local before = vars.runs or 0
        vars.runs = before + 1
        surfaces.under = function() return text { value = `{before}` } end",
    );
    s.set("GAMEBAR_SKIN", "keeping");
    assert_eq!(s.drawn(80, 3), ["0"]);
    s.show.end();
    let file = s.user().join("skin-data").join("keeping").join("vars.luau");
    assert!(fs::read_to_string(&file).unwrap().contains("runs = 1"));
    assert_eq!(s.drawn(80, 3), ["1"]);
}

#[test]
fn a_skin_has_the_defaults_that_its_manifest_declares() {
    let mut s = Session::new();
    let source = "surfaces.under = function() return text { value = `{vars.faces}` } end";
    let manifest = s.skin("counted", source).join("manifest.toml");
    let declared = "[vars.faces]\ntype = 'number'\ndescription = ''\ndefault = 5\n";
    let text = fs::read_to_string(&manifest).unwrap() + declared;
    fs::write(&manifest, text).unwrap();
    s.set("GAMEBAR_SKIN", "counted");
    assert_eq!(s.drawn(80, 3), ["5"]);
}

/// Longer than the time between two looks at the disk.
const LOOK: Duration = Duration::from_millis(1100);

fn saying(text: &str) -> String {
    format!("surfaces.under = function() return text {{ value = `{text}` }} end")
}

#[test]
fn a_saved_file_of_the_users_own_skin_is_drawn() {
    let mut s = Session::new();
    let dir = s.skin("mine", &saying("{require('part')} {vars.n or 0}"));
    fs::write(
        dir.join("part.luau"),
        "vars.n = (vars.n or 0) + 1 return 'one'",
    )
    .unwrap();
    s.set("GAMEBAR_SKIN", "mine");
    let first = s.drawn(80, 3);
    assert_eq!(first, ["one 1"], "{:?}", s.show.take_warnings());
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["one 1"], "started anew for nothing");

    // What it had in its variables is saved first.
    fs::write(dir.join("part.luau"), "return 'another'").unwrap();
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["another 1"]);
    assert!(s.show.take_chosen_anew());

    // A mistake is shown and nothing else happens; it is over once the file is right.
    fs::write(dir.join("skin.luau"), "surfaces.under = ").unwrap();
    std::thread::sleep(LOOK);
    let lines = s.drawn(80, 3);
    assert!(lines[0].starts_with("Opus 5.5"), "{lines:?}");
    let warnings = s.show.take_warnings();
    assert!(warnings[0].contains("skin.luau:1"), "{warnings:?}");
    fs::write(dir.join("skin.luau"), saying("right")).unwrap();
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["right"]);

    // The same for a manifest that cannot be read.
    let manifest = fs::read(dir.join("manifest.toml")).unwrap();
    fs::write(dir.join("manifest.toml"), "name = ").unwrap();
    std::thread::sleep(LOOK);
    assert!(s.drawn(80, 3)[0].starts_with("Opus 5.5"));
    fs::write(dir.join("manifest.toml"), manifest).unwrap();
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["right"]);
    assert_eq!(s.show.take_missing(), None, "an own skin is no missing one");
}

/// Makes the own skin `name` of `s` a downloaded one of `version` that draws its version.
fn download(s: &Session, name: &str, version: &str) -> PathBuf {
    let own = s.skin(name, &saying(version));
    let manifest = own.join("manifest.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(&manifest, text.replace("1.0.0", version)).unwrap();
    let marker = json!({
        "source": "a/skins", "package": name, "version": version, "sha256": "0".repeat(64),
    });
    fs::write(own.join("skin-marker.json"), marker.to_string()).unwrap();
    let at = own.with_file_name(format!("{name}@{version}"));
    fs::rename(own, &at).unwrap();
    at
}

#[test]
fn a_session_goes_on_with_the_version_that_another_one_installed() {
    let mut s = Session::new();
    s.set("GAMEBAR_SKIN", "doom");
    assert!(s.drawn(80, 3)[0].starts_with("Opus 5.5"));
    assert_eq!(s.show.take_missing().as_deref(), Some("doom"));
    std::thread::sleep(LOOK);
    assert!(s.drawn(80, 3)[0].starts_with("Opus 5.5"));
    assert_eq!(s.show.take_missing(), None, "asked for each second");
    assert_eq!(s.show.take_warnings(), ["there is no skin \"doom\""]);

    let old = download(&s, "doom", "1.0.0");
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["1.0.0"]);
    fs::remove_dir_all(old).unwrap();
    download(&s, "doom", "1.1.0");
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["1.1.0"]);
    // An own one stands before it as soon as it is there.
    s.skin("doom", &saying("mine"));
    std::thread::sleep(LOOK);
    assert_eq!(s.drawn(80, 3), ["mine"]);
    assert_eq!(s.show.take_warnings(), Vec::<String>::new());
}

#[test]
fn a_skin_that_hung_is_tried_again_when_it_is_chosen_again() {
    let mut s = Session::new();
    s.skin("one", &saying("one"));
    s.set("GAMEBAR_SKIN", "one");
    assert!(plain(&s.hung(80, 3, 2))[0].starts_with("Opus 5.5"));
    s.show.choose_again();
    assert_eq!(plain(&s.hung(80, 3, 2)), ["one"]);
    assert!(s.show.take_chosen_anew());
}
