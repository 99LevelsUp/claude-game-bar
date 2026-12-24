//! The daily look for newer skins: who does it, what is updated and what is only told of.

mod source_server;

use std::fs;
use std::path::PathBuf;
use std::sync::Barrier;
use std::time::{Duration, SystemTime};

use gamebar::settings::{self, Settings};
use gamebar::skins::folder::{downloaded_as, find};
use gamebar::skins::source::Source;
use gamebar::skins::store::{How, KEPT, Outcome, Store};
use gamebar::skins::update::{AGAIN, EVERY, Wish, check, find_offer, waiting_for};
use source_server::{Reply, SourceServer, file, skin};

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = EVERY.as_millis() as i64;
const HOUR: i64 = AGAIN.as_millis() as i64;
const INDEX: &str = "/a/skins/releases/download/skins/skins.json";

struct User {
    tmp: tempfile::TempDir,
    server: SourceServer,
    settings: Settings,
}

impl User {
    /// A user with `doom` 1.0.0 from `a/skins`.
    fn new() -> User {
        let settings = Settings {
            sources: ["a/skins", "b/skins"].map(source).into(),
            ..Settings::default()
        };
        let u = User {
            tmp: tempfile::tempdir().unwrap(),
            server: SourceServer::start(),
            settings,
        };
        for source in &u.settings.sources {
            settings::add_source(&u.dir(), source).unwrap();
        }
        u.offer("a/skins", "1.0.0");
        u.offer("b/skins", "0.1.0");
        let a = source("a/skins");
        let wish = Wish {
            name: "doom",
            source: Some(&a),
            version: None,
        };
        let offer = find_offer(&u.store(), &u.settings.sources, wish, NOW, true).unwrap();
        let done = u.store().install(&offer, NOW, &How::default());
        assert_eq!(done, Outcome::Installed);
        u
    }

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("user")
    }

    fn store(&self) -> Store {
        Store::new(self.dir(), self.server.server(), false)
    }

    fn offer(&self, source: &str, version: &str) {
        let archive = skin("doom", version, "x", vec![]);
        self.server.offer(source, &[("doom", version, 1, &archive)]);
    }

    fn check(&self, now: i64) -> Vec<String> {
        check(&self.store(), &self.settings, now)
    }

    fn version(&self) -> String {
        find(&self.dir(), "doom")
            .unwrap()
            .manifest
            .version
            .to_string()
    }

    /// How many requests there were so far that hold `what`.
    fn asked(&self, what: &str) -> usize {
        let all = self.server.requests();
        all.iter().filter(|r| r.contains(what)).count()
    }
}

fn source(text: &str) -> Source {
    Source::parse(text).unwrap()
}

#[test]
fn sessions_look_once_a_day_together() {
    let u = User::new();
    u.offer("a/skins", "1.1.0");
    let before = u.asked("skins.json");
    let start = Barrier::new(3);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                start.wait();
                assert_eq!(u.check(NOW), Vec::<String>::new());
            });
        }
    });
    assert_eq!(
        u.asked("skins.json"),
        before + 1,
        "only the source it is from"
    );
    assert_eq!(u.version(), "1.1.0");
    u.offer("a/skins", "1.2.0");
    u.check(NOW + DAY - 1);
    assert_eq!(u.version(), "1.1.0");
    u.check(NOW + DAY);
    assert_eq!(u.version(), "1.2.0");
    // What the source took back does not come in the place of a newer one.
    u.offer("a/skins", "1.1.0");
    u.check(NOW + 2 * DAY);
    assert_eq!(u.version(), "1.2.0");
    // A clock that was set back does not hold the next look off.
    u.offer("a/skins", "1.3.0");
    u.check(NOW - 300 * DAY);
    assert_eq!(u.version(), "1.3.0");
}

#[test]
fn a_pin_and_the_switch_hold_updates_back() {
    let mut u = User::new();
    u.offer("a/skins", "1.1.0");
    let before = u.server.requests().len();
    u.settings.pins = [("doom".to_owned(), "1.0.0".to_owned())].into();
    u.check(NOW);
    u.settings.pins.clear();
    u.settings.auto_update = false;
    u.check(NOW + DAY);
    assert_eq!(u.server.requests().len(), before, "a source was asked");
    assert_eq!(u.version(), "1.0.0");
    u.settings.auto_update = true;
    u.check(NOW + 2 * DAY);
    assert_eq!(u.version(), "1.1.0");
}

#[test]
fn only_the_source_that_a_skin_is_from_updates_it() {
    let mut u = User::new();
    u.offer("b/skins", "9.0.0");
    u.check(NOW);
    assert_eq!(u.version(), "1.0.0");
    assert_eq!(u.asked("/b/skins/releases"), 0);
    // A source that the user removed is asked no more.
    u.offer("a/skins", "2.0.0");
    u.settings.sources.remove(0);
    let before = u.server.requests().len();
    u.check(NOW + DAY);
    assert_eq!(u.server.requests().len(), before);
    assert_eq!(u.version(), "1.0.0");
}

#[test]
fn a_source_that_does_not_answer_is_asked_again_in_an_hour() {
    let u = User::new();
    u.server.reply(INDEX, Reply::HangUp);
    assert_eq!(
        u.check(NOW),
        Vec::<String>::new(),
        "an offline user is told"
    );
    u.offer("a/skins", "1.1.0");
    u.check(NOW + HOUR - 1);
    assert_eq!(u.version(), "1.0.0");
    u.check(NOW + HOUR);
    assert_eq!(u.version(), "1.1.0");
}

#[test]
fn a_large_update_is_told_of_once_and_waits_for_the_users_word() {
    let u = User::new();
    let large_of = |version: &str, byte: u8| {
        let content = vec![byte; (200 << 20) + 1];
        let archive = skin("doom", version, "x", vec![file("package/big", &content)]);
        u.server.offer("a/skins", &[("doom", version, 1, &archive)]);
    };
    let large = |version: &str| large_of(version, 0);
    large("1.1.0");
    let told = u.check(NOW);
    let command = "/game-bar skin update doom confirm ";
    assert_eq!(told.len(), 1, "{told:?}");
    let size = "doom@1.1.0 from a/skins takes 201 MiB in 4 files and folders;";
    assert!(told[0].starts_with(size), "{told:?}");
    assert!(told[0].contains(command), "{told:?}");
    let code_of = |told: &str| told.rsplit(' ').next().unwrap().to_owned();
    let code = code_of(&told[0]);
    let packages = u.asked("doom-1.1.0");
    assert_eq!(u.check(NOW + DAY), Vec::<String>::new());
    assert_eq!(
        u.asked("doom-1.1.0"),
        packages,
        "downloaded again for nothing"
    );
    assert_eq!(u.version(), "1.0.0");

    // What the user agrees to is just the package that they were told of.
    let a = source("a/skins");
    let wish = Wish {
        name: "doom",
        source: Some(&a),
        version: None,
    };
    let offer = find_offer(&u.store(), &u.settings.sources, wish, NOW, true).unwrap();
    let agreed = |code| How {
        is_asked: true,
        agreed: Some(code),
        ..How::default()
    };
    large("1.2.0");
    let told = u.check(NOW + 2 * DAY);
    assert_eq!(told.len(), 1, "a new version is told of");
    let next_code = code_of(&told[0]);
    // The source takes it back, and offers what the user knows of already.
    let packages = u.asked("doom-1.1.0");
    large("1.1.0");
    assert_eq!(u.check(NOW + 3 * DAY), Vec::<String>::new());
    assert_eq!(u.asked("doom-1.1.0"), packages);
    // Whoever agreed to the other one gets nothing else instead. The next use tells of the one
    // that they can have.
    let outcome = u.store().install(&offer, NOW, &agreed(&next_code));
    assert!(matches!(outcome, Outcome::Large(_)), "{outcome:?}");
    let there = downloaded_as(&u.dir(), "doom").unwrap();
    let waiting = || waiting_for(&u.dir(), &u.settings, &there);
    assert!(waiting().unwrap().starts_with(size), "{:?}", waiting());
    assert_eq!(code_of(&waiting().unwrap()), code);
    let mut others = u.settings.clone();
    others.pins = [("doom".to_owned(), "1.0.0".to_owned())].into();
    assert_eq!(waiting_for(&u.dir(), &others, &there), None);
    others.pins.clear();
    others.sources.remove(0);
    assert_eq!(waiting_for(&u.dir(), &others, &there), None);
    large_of("1.2.0", 1);
    let told = u.check(NOW + 4 * DAY);
    assert_eq!(
        told,
        Vec::<String>::new(),
        "another package, no other version"
    );
    let now = find_offer(&u.store(), &u.settings.sources, wish, NOW, true).unwrap();
    assert_eq!(code_of(&waiting().unwrap()), now.sha256[..32]);
    // What the user was asked of is not what is there now.
    let outcome = u.store().install(&now, NOW, &agreed(&next_code));
    assert!(matches!(outcome, Outcome::Large(_)), "{outcome:?}");
    let outcome = u.store().install(&offer, NOW, &agreed(&code));
    assert_eq!(outcome, Outcome::Installed);
    assert_eq!(u.version(), "1.1.0");
}

#[test]
fn an_update_that_is_no_longer_large_needs_no_word() {
    let u = User::new();
    let content = vec![0; (200 << 20) + 1];
    let large = skin("doom", "1.1.0", "x", vec![file("package/big", &content)]);
    u.server.offer("a/skins", &[("doom", "1.1.0", 1, &large)]);
    assert_eq!(u.check(NOW).len(), 1);
    u.offer("a/skins", "1.1.0");
    assert_eq!(u.check(NOW + DAY), Vec::<String>::new());
    assert_eq!(u.version(), "1.1.0");
}

#[test]
fn a_look_removes_what_nobody_used_for_long_once_a_day() {
    let u = User::new();
    let marker = u.dir().join("skins/doom@1.0.0/skin-marker.json");
    // The source does not answer, so there is a look each hour.
    u.server.reply(INDEX, Reply::HangUp);
    u.check(NOW);
    let old = SystemTime::now() - KEPT - Duration::from_secs(60);
    let file = fs::File::options().write(true).open(&marker).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let asked = u.asked("skins.json");
    u.check(NOW + HOUR);
    assert_eq!(u.asked("skins.json"), asked + 1, "there was no look");
    assert!(marker.exists(), "it cleaned twice in a day");
    // Pinned while the look goes on, which knows older settings.
    settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
    u.check(NOW + DAY);
    assert!(marker.exists(), "a pinned one is removed");
    settings::pin(&u.dir(), "doom", None).unwrap();
    u.check(NOW + 2 * DAY);
    assert!(!marker.exists());
}

#[test]
fn an_update_is_no_use_of_a_skin() {
    let u = User::new();
    let marker = |version: &str| {
        let folder = u.dir().join(format!("skins/doom@{version}"));
        folder.join("skin-marker.json")
    };
    let age = |file: &PathBuf| {
        let at = fs::metadata(file).unwrap().modified().unwrap();
        at.elapsed().unwrap()
    };
    let day = Duration::from_secs(24 * 3600);
    let set = |file: &PathBuf, age| {
        let file = fs::File::options().write(true).open(file).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    };
    set(&marker("1.0.0"), 20 * day);
    u.offer("a/skins", "1.1.0");
    u.check(NOW);
    assert_eq!(u.version(), "1.1.0");
    assert!(age(&marker("1.1.0")) >= 20 * day);
    // One that nobody uses is not updated first.
    set(&marker("1.1.0"), KEPT + day);
    u.offer("a/skins", "1.2.0");
    u.check(NOW + DAY);
    assert_eq!(u.asked("doom-1.2.0"), 0);
    assert!(find(&u.dir(), "doom").is_err());
}

#[test]
fn a_download_that_fails_waits_from_when_it_failed() {
    let u = User::new();
    let index = r#"{"schema":1,"skins":[{"name":"doom","version":"1.1.0","contract":1,"sha256":"#;
    let index = format!("{index}\"{}\"}}]}}", "0".repeat(64)).into_bytes();
    let slow = Duration::from_millis(1500);
    u.server.reply(INDEX, Reply::Slow(slow, index.into()));
    assert_eq!(u.check(NOW).len(), 1);
    let retries = fs::read(u.dir().join("skins/.retry.json")).unwrap();
    let retries: serde_json::Value = serde_json::from_slice(&retries).unwrap();
    let until = retries["a/skins doom@1.1.0"]["until"].as_i64();
    let until = until.unwrap_or_else(|| panic!("{retries}"));
    assert!(until >= NOW + 600_000 + 1500, "{until}");
}

#[test]
fn a_source_that_fails_after_a_slow_one_waits_from_when_it_failed() {
    let u = User::new();
    fs::remove_dir_all(u.dir().join("skins/doom@1.0.0")).unwrap();
    let slow = Duration::from_millis(1500);
    let empty = br#"{"schema":1,"skins":[]}"#.to_vec();
    u.server.reply(INDEX, Reply::Slow(slow, empty.into()));
    u.server.reply(&INDEX.replace("/a/", "/b/"), Reply::HangUp);
    let wish = Wish {
        name: "doom",
        source: None,
        version: None,
    };
    find_offer(&u.store(), &u.settings.sources, wish, NOW, false).unwrap_err();
    let retries = fs::read(u.dir().join("skins/.retry.json")).unwrap();
    let retries: serde_json::Value = serde_json::from_slice(&retries).unwrap();
    let mut untils = retries.as_object().unwrap().values();
    let until = untils.next().and_then(|v| v["until"].as_i64()).unwrap();
    assert!(until >= NOW + 600_000 + 1500, "{retries}");
}

#[test]
fn who_tries_a_version_out_gets_the_next_one_like_it() {
    let u = User::new();
    let offer = |versions: &[&str]| {
        let archives: Vec<_> = versions
            .iter()
            .map(|v| skin("doom", v, "x", vec![]))
            .collect();
        let all: Vec<_> = versions.iter().zip(&archives).collect();
        let all: Vec<_> = all
            .iter()
            .map(|(v, a)| ("doom", **v, 1, a.as_slice()))
            .collect();
        u.server.offer("a/skins", &all);
    };
    offer(&["1.0.0", "2.0.0-rc.1"]);
    u.check(NOW);
    assert_eq!(
        u.version(),
        "1.0.0",
        "nobody asked for a version to try out"
    );
    let a = source("a/skins");
    let rc = "2.0.0-rc.1".parse().unwrap();
    let wish = Wish {
        name: "doom",
        source: Some(&a),
        version: Some(&rc),
    };
    let offered = find_offer(&u.store(), &u.settings.sources, wish, NOW, true).unwrap();
    let done = u.store().install(&offered, NOW, &How::default());
    assert_eq!(done, Outcome::Installed);
    offer(&["1.1.0", "2.0.0-rc.1", "2.0.0-rc.2"]);
    u.check(NOW + DAY);
    assert_eq!(u.version(), "2.0.0-rc.2");
    offer(&["2.0.0", "2.1.0-rc.1"]);
    u.check(NOW + 2 * DAY);
    assert_eq!(u.version(), "2.0.0");
}

#[test]
fn a_name_that_several_sources_have_needs_its_source() {
    let u = User::new();
    let find = |source: Option<&Source>, version: Option<&str>| {
        let version = version.map(|v| v.parse().unwrap());
        let wish = Wish {
            name: "doom",
            source,
            version: version.as_ref(),
        };
        find_offer(&u.store(), &u.settings.sources, wish, NOW, true)
    };
    let there = find(None, None).unwrap();
    assert_eq!(there.source, source("a/skins"), "it is from there");
    // One from a source that is none any more is not taken from another one unasked.
    let others = &u.settings.sources[1..];
    let wish = |source| Wish {
        name: "doom",
        source,
        version: None,
    };
    let why = find_offer(&u.store(), others, wish(None), NOW, true).unwrap_err();
    assert_eq!(why, "doom is from a/skins, which is no source of yours");
    find_offer(&u.store(), others, wish(Some(&others[0])), NOW, true).unwrap();
    fs::remove_dir_all(u.dir().join("skins/doom@1.0.0")).unwrap();
    let why = find(None, None).unwrap_err();
    assert!(why.contains("a/skins/doom, b/skins/doom"), "{why}");
    let b = source("b/skins");
    assert_eq!(find(Some(&b), None).unwrap().version.to_string(), "0.1.0");
    assert_eq!(find(None, Some("1.0.0")).unwrap().source, source("a/skins"));
    let why = find(Some(&b), Some("1.0.0")).unwrap_err();
    assert_eq!(why, "b/skins: there is no doom@1.0.0");
}
