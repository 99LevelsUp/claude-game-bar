//! Downloading skins from a source: what is installed, what is refused, and what is left behind.

mod source_server;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use gamebar::lock::FileLock;
use gamebar::settings;
use gamebar::skins::folder::{downloaded_as, find};
use gamebar::skins::source::{Offer, Source, newest};
use gamebar::skins::store::{Basis, How, KEPT, Outcome, Over, Store, note_use, turn};
use source_server::{Entry, Reply, SourceServer, asset, file, skin, tgz};
use tar::EntryType;

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60 * 1000;
const FROM: &str = "a/skins";
const ANOTHER: &str = "another one is there by now";
const PINNED: &str = "it was pinned or unpinned meanwhile";
const UNWANTED: &str = "you asked for something else meanwhile";

struct User {
    tmp: tempfile::TempDir,
    source: SourceServer,
}

impl User {
    fn new() -> User {
        let user = User {
            tmp: tempfile::tempdir().unwrap(),
            source: SourceServer::start(),
        };
        for source in [FROM, "b/skins"] {
            settings::add_source(&user.dir(), &Source::parse(source).unwrap()).unwrap();
        }
        user
    }

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("user")
    }

    fn store(&self) -> Store {
        Store::new(self.dir(), self.source.server(), false)
    }

    fn offers(&self, source: &str) -> Vec<Offer> {
        let source = Source::parse(source).unwrap();
        self.store().offers(&source, NOW, true).unwrap()
    }

    fn doom(&self, source: &str) -> Offer {
        newest(&self.offers(source), "doom").unwrap().clone()
    }

    fn install(&self, offer: &Offer) -> Outcome {
        let how = How {
            is_asked: true,
            ..How::default()
        };
        self.store().install(offer, NOW, &how)
    }

    /// What is in the skins folder besides the store's own files.
    fn skins(&self) -> Vec<String> {
        let entries = fs::read_dir(self.dir().join("skins")).into_iter().flatten();
        let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
        let own = [
            ".lock",
            ".turn",
            ".hashes.json",
            ".retry.json",
            ".offers.json",
        ];
        let mut names: Vec<_> = names.filter(|n| !own.contains(&n.as_str())).collect();
        names.sort();
        names
    }

    fn packages(&self) -> usize {
        let requests = self.source.requests();
        requests.iter().filter(|r| r.contains(".tar.gz")).count()
    }
}

fn failed(outcome: Outcome) -> String {
    match outcome {
        Outcome::Failed(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_skin_is_installed_with_a_marker_and_only_once() {
    let u = User::new();
    let archive = skin(
        "doom",
        "1.0.0",
        "x",
        vec![file("package/img/a.png", b"PNG")],
    );
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let offer = u.doom(FROM);
    assert_eq!(u.install(&offer), Outcome::Installed);
    assert_eq!(u.install(&offer), Outcome::Present);
    assert_eq!(u.packages(), 1);
    assert_eq!(u.skins(), ["doom@1.0.0"]);

    let found = find(&u.dir(), "doom").unwrap();
    let marker = found.marker.unwrap();
    assert_eq!(
        (marker.source.as_str(), marker.sha256),
        (FROM, offer.sha256)
    );
    assert_eq!(fs::read(found.path.join("img/a.png")).unwrap(), b"PNG");
    // The requests say nothing of who asks.
    for request in u.source.requests() {
        let headers = request.lines().skip(1).filter(|l| !l.is_empty());
        let names: Vec<_> = headers.map(|l| l.split(':').next().unwrap()).collect();
        let known = ["host", "user-agent", "accept", "accept-encoding"];
        let is_known = |n: &&str| known.contains(&n.to_lowercase().as_str());
        assert!(names.iter().all(is_known), "{request}");
        assert!(request.contains("claude-game-bar/"), "{request}");
    }
}

#[test]
fn a_package_other_than_the_index_says_is_not_installed() {
    let u = User::new();
    u.source.offer(FROM, &[("doom", "1.0.0", 1, b"good")]);
    let offer = u.doom(FROM);
    // No archive at all: it is refused before anything looks into it.
    u.source.serve(&asset(FROM, "doom", "1.0.0"), b"bad");
    let why = failed(u.install(&offer));
    assert!(
        why.ends_with("its SHA-256 is not the one in skins.json"),
        "{why}"
    );
    assert!(why.starts_with("a/skins doom@1.0.0: "), "{why}");
    assert_eq!(u.skins(), Vec::<String>::new());
}

#[test]
fn a_version_stays_what_it_was_at_its_first_install() {
    let u = User::new();
    let first = skin("doom", "1.0.0", "first", vec![]);
    let other = skin("doom", "1.0.0", "other", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &first)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);

    // Also after its folder is gone, and with an index that agrees with the new package.
    fs::remove_dir_all(u.dir().join("skins/doom@1.0.0")).unwrap();
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &other)]);
    let why = failed(u.install(&u.doom(FROM)));
    assert!(why.starts_with("a/skins doom@1.0.0: "), "{why}");
    assert!(why.contains("at its first install"), "{why}");
    assert_eq!(u.skins(), Vec::<String>::new());

    // The same version from another source is another package.
    u.source.offer("b/skins", &[("doom", "1.0.0", 1, &other)]);
    assert_eq!(u.install(&u.doom("b/skins")), Outcome::Installed);

    // The first one is good, whatever the index says.
    u.source.serve(&asset(FROM, "doom", "1.0.0"), &first);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    let found = find(&u.dir(), "doom").unwrap();
    assert_eq!(found.marker.unwrap().source, FROM);
    assert_eq!(u.skins(), ["doom@1.0.0"]);
}

#[test]
fn what_was_remembered_and_cannot_be_read_is_not_forgotten() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let hashes = u.dir().join("skins/.hashes.json");
    fs::create_dir_all(hashes.parent().unwrap()).unwrap();
    fs::write(&hashes, "{ broken").unwrap();
    let why = failed(u.install(&u.doom(FROM)));
    assert!(why.contains(".hashes.json"), "{why}");
    assert_eq!(fs::read_to_string(&hashes).unwrap(), "{ broken");
    assert_eq!(u.packages(), 0);
}

#[test]
fn a_new_version_takes_the_place_of_the_old_one() {
    let u = User::new();
    let old = skin("doom", "1.0.0", "old", vec![]);
    let new = skin("doom", "1.1.0", "new", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    // The user's own folders stay, whatever they are called.
    for own in ["doom", "doom@1.0.5", "doom@x"] {
        fs::create_dir_all(u.dir().join("skins").join(own)).unwrap();
    }
    u.source.offer(FROM, &[("doom", "1.1.0", 1, &new)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    assert_eq!(u.skins(), ["doom", "doom@1.0.5", "doom@1.1.0", "doom@x"]);

    // Where one of them is in the way, the old version stays.
    fs::create_dir_all(u.dir().join("skins/doom@1.2.0")).unwrap();
    let next = skin("doom", "1.2.0", "next", vec![]);
    u.source.offer(FROM, &[("doom", "1.2.0", 1, &next)]);
    let why = failed(u.install(&u.doom(FROM)));
    assert!(why.contains("is not the bar's"), "{why}");
    let left = ["doom", "doom@1.0.5", "doom@1.1.0", "doom@1.2.0", "doom@x"];
    assert_eq!(u.skins(), left);
    // That was no install, so what comes next is the first one.
    fs::remove_dir(u.dir().join("skins/doom@1.2.0")).unwrap();
    let again = skin("doom", "1.2.0", "again", vec![]);
    u.source.offer(FROM, &[("doom", "1.2.0", 1, &again)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
}

#[test]
fn an_update_takes_the_place_only_of_what_it_was_made_for() {
    let u = User::new();
    let archives = ["1.0.0", "1.1.0"].map(|v| skin("doom", v, "x", vec![]));
    let [old, new] = &archives;
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    u.source.offer("b/skins", &[("doom", "1.0.0", 1, old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    let how = How {
        over: Over::This(downloaded_as(&u.dir(), "doom").unwrap()),
        ..How::default()
    };
    // Another session takes it from another source, with the same version.
    assert_eq!(u.install(&u.doom("b/skins")), Outcome::Installed);
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    let update = || u.store().install(&u.doom(FROM), NOW, &how);
    assert_eq!(update(), Outcome::Changed(ANOTHER));
    assert_eq!(
        find(&u.dir(), "doom").unwrap().marker.unwrap().source,
        "b/skins"
    );

    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
    assert_eq!(update(), Outcome::Changed(PINNED));
    assert_eq!(u.skins(), ["doom@1.0.0"]);
    settings::pin(&u.dir(), "doom", None).unwrap();
    assert_eq!(update(), Outcome::Installed);
    assert_eq!(u.skins(), ["doom@1.1.0"]);
}

/// Waits until `is_so`.
fn until(is_so: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !is_so() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn what_is_decided_while_a_package_comes_stays() {
    let archives = ["1.0.0", "1.1.0"].map(|v| skin("doom", v, "x", vec![]));
    let [old, new] = &archives;
    let is_unpacked = |u: &User| u.skins().iter().any(|n| n.starts_with(".tmp-"));

    // An update, and its user pins what is there.
    let u = User::new();
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    let offer = u.doom(FROM);
    let over = |over| How {
        over,
        ..How::default()
    };
    let update = Over::This(downloaded_as(&u.dir(), "doom").unwrap());
    std::thread::scope(|scope| {
        let turn = turn(&u.dir()).unwrap();
        let updated = scope.spawn(|| u.store().install(&offer, NOW, &over(update)));
        until(|| is_unpacked(&u));
        settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
        drop(turn);
        assert_eq!(updated.join().unwrap(), Outcome::Changed(PINNED));
    });
    assert_eq!(u.skins(), ["doom@1.0.0"]);

    // One that was missing, and another session installed it from elsewhere.
    let missing = || u.store().install(&offer, NOW, &over(Over::Nothing));
    settings::pin(&u.dir(), "doom", None).unwrap();
    assert_eq!(missing(), Outcome::Changed(ANOTHER));
    // One that cannot be drawn is as good as none.
    fs::remove_file(u.dir().join("skins/doom@1.0.0/skin.luau")).unwrap();
    assert_eq!(missing(), Outcome::Installed);
    assert_eq!(u.skins(), ["doom@1.1.0"]);

    // One that is no longer wanted when it is there.
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    let offer = u.doom(FROM);
    let is_wanted = AtomicBool::new(true);
    std::thread::scope(|scope| {
        let turn = turn(&u.dir()).unwrap();
        let used = scope.spawn(|| {
            let how = How {
                wanted: Some(&|| is_wanted.load(Ordering::SeqCst)),
                ..How::default()
            };
            u.store().install(&offer, NOW, &how)
        });
        until(|| is_unpacked(&u));
        is_wanted.store(false, Ordering::SeqCst);
        drop(turn);
        assert_eq!(used.join().unwrap(), Outcome::Changed(UNWANTED));
    });
    assert_eq!(u.skins(), ["doom@1.1.0"]);
}

#[test]
fn an_update_by_itself_comes_only_while_the_user_lets_it() {
    let u = User::new();
    let archives = ["1.0.0", "1.1.0"].map(|v| skin("doom", v, "x", vec![]));
    let [old, new] = &archives;
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    let offer = u.doom(FROM);
    let there = downloaded_as(&u.dir(), "doom").unwrap();
    let how = |is_asked| How {
        is_asked,
        over: Over::This(there.clone()),
        ..How::default()
    };
    let changed_while_it_comes = |change: &dyn Fn()| {
        std::thread::scope(|scope| {
            let turn = turn(&u.dir()).unwrap();
            let updated = scope.spawn(|| u.store().install(&offer, NOW, &how(false)));
            until(|| u.skins().iter().any(|n| n.starts_with(".tmp-")));
            change();
            drop(turn);
            updated.join().unwrap()
        })
    };
    let switch = |is_on: bool| {
        settings::change(&u.dir(), |doc| settings::put(doc, "auto_update", is_on)).unwrap();
    };
    let outcome = changed_while_it_comes(&|| switch(false));
    assert_eq!(outcome, Outcome::Changed("automatic updates are off"));
    switch(true);
    let from = Source::parse(FROM).unwrap();
    let outcome = changed_while_it_comes(&|| settings::remove_source(&u.dir(), &from).unwrap());
    let why = "its source is none of yours any more";
    assert_eq!(outcome, Outcome::Changed(why));
    assert_eq!(u.skins(), ["doom@1.0.0"]);

    // Neither is that source asked for anything.
    let asked = u.source.requests().len();
    u.store().offers(&from, NOW, true).unwrap_err();
    let outcome = u.store().install(&offer, NOW, &how(true));
    assert_eq!(outcome, Outcome::Changed(why));
    assert_eq!(u.source.requests().len(), asked);

    // Whoever asks for the update themselves gets it with the switch off.
    settings::add_source(&u.dir(), &from).unwrap();
    switch(false);
    let outcome = u.store().install(&offer, NOW, &how(true));
    assert_eq!(outcome, Outcome::Installed);
}

#[test]
fn what_is_done_with_a_skin_is_one_step_with_its_install() {
    let u = User::new();
    let archives = ["1.0.0", "1.1.0"].map(|v| skin("doom", v, "x", vec![]));
    let [old, new] = &archives;
    let basis = |is_choice| {
        let settings = settings::read(&u.dir()).unwrap();
        Basis::of(&u.dir(), &settings, "doom", is_choice)
    };
    let done = AtomicUsize::new(0);
    let commit = || {
        done.fetch_add(1, Ordering::SeqCst);
        let turn = u.dir().join("skins/.turn");
        FileLock::acquire(&turn, Duration::ZERO).expect_err("another one can decide something");
        Ok(())
    };
    let install = |offer: &Offer, basis| {
        let how = How {
            is_asked: true,
            over: Over::Asked(basis),
            commit: Some(&commit),
            ..How::default()
        };
        let before = done.load(Ordering::SeqCst);
        let outcome = u.store().install(offer, NOW, &how);
        (outcome, done.load(Ordering::SeqCst) - before)
    };
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    let offer = u.doom(FROM);
    assert_eq!(install(&offer, basis(true)), (Outcome::Installed, 1));
    assert_eq!(install(&offer, basis(true)), (Outcome::Present, 1));

    // Whatever another session decides meanwhile counts, whether there is something to download or
    // not.
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    let next = u.doom(FROM);
    let refused = (Outcome::Changed(UNWANTED), 0);
    for offer in [&offer, &next] {
        let (use_it, pin_it) = (basis(true), basis(false));
        settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
        assert_eq!(install(offer, use_it.clone()), refused);
        assert_eq!(install(offer, pin_it.clone()), refused);
        settings::pin(&u.dir(), "doom", None).unwrap();
        settings::change(&u.dir(), |doc| settings::put(doc, "skin", "other")).unwrap();
        assert_eq!(install(offer, use_it), refused);
        let (outcome, times) = install(offer, pin_it);
        assert!(matches!(outcome, Outcome::Installed | Outcome::Present));
        assert_eq!(times, 1, "a pin has nothing to do with the choice");
        settings::change(&u.dir(), |doc| settings::put(doc, "skin", "doom")).unwrap();
    }
    assert_eq!(u.skins(), ["doom@1.1.0"]);
    u.source.offer("b/skins", &[("doom", "1.0.0", 1, old)]);
    let from_a = basis(false);
    assert_eq!(u.install(&u.doom("b/skins")), Outcome::Installed);
    assert_eq!(install(&next, from_a), refused);
    assert_eq!(u.skins(), ["doom@1.0.0"]);
}

#[test]
fn a_damaged_skin_is_mended_only_from_where_it_is() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    for source in [FROM, "b/skins"] {
        u.source.offer(source, &[("doom", "1.0.0", 1, &archive)]);
    }
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    fs::remove_file(u.dir().join("skins/doom@1.0.0/skin.luau")).unwrap();
    let how = How {
        over: Over::Nothing,
        ..How::default()
    };
    let mend = |source| u.store().install(&u.doom(source), NOW, &how);
    assert_eq!(mend("b/skins"), Outcome::Changed(ANOTHER));
    assert_eq!(mend(FROM), Outcome::Installed);
}

#[test]
fn an_archive_that_shows_two_readers_different_entries_is_refused() {
    let u = User::new();
    let size = |key: &str| {
        let fact = format!("{key}=512\n");
        format!("{} {fact}", fact.len() + 3).into_bytes()
    };
    for (key, is_taken) in [("size", false), ("gize", true)] {
        let facts = size(key);
        let entries = vec![
            Entry("package/facts", EntryType::XHeader, "", &facts),
            file("package/a", b"a"),
        ];
        let archive = skin("doom", "1.0.0", key, entries);
        u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
        let outcome = u.install(&u.doom(FROM));
        if is_taken {
            assert_eq!(outcome, Outcome::Installed);
        } else {
            assert!(failed(outcome).contains("cannot be relied on"));
        }
    }
}

#[test]
fn a_failed_index_is_noted_while_a_package_comes() {
    let u = User::new();
    let source = Source::parse(FROM).unwrap();
    fs::create_dir_all(u.dir().join("skins")).unwrap();
    let lock = u.dir().join("skins/.lock");
    let _held = FileLock::acquire(&lock, Duration::ZERO).unwrap();
    u.store().offers(&source, NOW, false).unwrap_err();
    let asked = u.source.requests().len();
    u.store().offers(&source, NOW + MINUTE, false).unwrap_err();
    assert_eq!(u.source.requests().len(), asked);
}

#[test]
fn a_package_that_is_not_what_it_should_be_is_refused_whole() {
    let marker = |name| skin("doom", "1.0.0", "x", vec![file(name, b"{}")]);
    let up = "package/../../../../escape.txt";
    let special = |kind, link| {
        let entry = Entry("package/special", kind, link, b"");
        skin("doom", "1.0.0", "x", vec![entry])
    };
    let cases = [
        (
            "marker",
            marker("package/skin-marker.json"),
            "skin-marker.json",
        ),
        (
            "marker case",
            marker("package/Skin-Marker.JSON"),
            "skin-marker.json",
        ),
        (
            "name",
            skin("other", "1.0.0", "x", vec![]),
            "names it \"other\"",
        ),
        (
            "version",
            skin("doom", "1.0.1", "x", vec![]),
            "version 1.0.1",
        ),
        ("empty", tgz(&[]), "it has no manifest.toml"),
        ("no gzip", b"nothing".to_vec(), "cannot be read"),
        (
            "up",
            skin("doom", "1.0.0", "x", vec![file(up, b"x")]),
            "outside its folder",
        ),
        (
            "absolute",
            tgz(&[file("/escape.txt", b"x")]),
            "outside its folder",
        ),
        ("twice", marker("package/skin.luau"), "cannot be written"),
        (
            "continuous",
            special(EntryType::Continuous, ""),
            "special file",
        ),
        (
            "symlink",
            special(EntryType::Symlink, "../../.."),
            "special file",
        ),
        (
            "hard link",
            special(EntryType::Link, "../../victim"),
            "special file",
        ),
        ("device", special(EntryType::Char, ""), "special file"),
        ("pipe", special(EntryType::Fifo, ""), "special file"),
    ];
    for (case, archive, expected) in cases {
        let u = User::new();
        u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
        let why = failed(u.install(&u.doom(FROM)));
        assert!(why.contains(expected), "{case}: {why}");
        assert_eq!(u.skins(), Vec::<String>::new(), "{case}");
        assert!(!u.dir().join("skins/.hashes.json").exists(), "{case}");
        assert_eq!(fs::read_dir(u.tmp.path()).unwrap().count(), 1, "{case}");
    }
}

#[test]
fn a_large_package_is_measured_and_waits_for_its_user() {
    const SIZE: usize = 201 << 20;
    let u = User::new();
    let archive = skin(
        "doom",
        "1.0.0",
        "x",
        vec![file("package/big", &vec![0; SIZE])],
    );
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let offer = u.doom(FROM);
    let Outcome::Large(asked) = u.install(&offer) else {
        panic!("it did not ask");
    };
    assert_eq!(asked.sha256, offer.sha256);
    assert_eq!(asked.size.files, 4);
    assert!(asked.size.bytes > SIZE as u64);
    assert_eq!(u.skins(), Vec::<String>::new());

    let agree = |code| {
        let how = How {
            is_asked: true,
            agreed: Some(code),
            ..How::default()
        };
        u.store().install(&offer, NOW, &how)
    };
    for other in ["", "0", &asked.sha256[..11], &asked.sha256] {
        assert_eq!(agree(other), Outcome::Large(asked.clone()), "{other}");
    }
    assert_eq!(agree(asked.code()), Outcome::Installed);
    assert_eq!(u.skins(), ["doom@1.0.0"]);
}

#[test]
fn nobody_is_asked_about_what_they_decided_against_meanwhile() {
    let big = vec![0; 201 << 20];
    let folders: Vec<_> = (0..5_100).map(|n| format!("package/{n}/a")).collect();
    let folders = folders.iter().map(|n| file(n, b"")).collect();
    for entries in [vec![file("package/big", &big)], folders] {
        let u = User::new();
        let old = skin("doom", "1.0.0", "x", vec![]);
        u.source.offer(FROM, &[("doom", "1.0.0", 1, &old)]);
        assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
        let new = skin("doom", "1.1.0", "x", entries);
        u.source.offer(FROM, &[("doom", "1.1.0", 1, &new)]);
        let slow = Reply::Slow(Duration::from_secs(1), Arc::new(new));
        u.source.reply(&asset(FROM, "doom", "1.1.0"), slow);
        let offer = u.doom(FROM);
        let there = downloaded_as(&u.dir(), "doom").unwrap();
        let update = || {
            let how = How {
                over: Over::This(there.clone()),
                ..How::default()
            };
            u.store().install(&offer, NOW, &how)
        };
        let outcome = std::thread::scope(|scope| {
            let updated = scope.spawn(update);
            until(|| u.packages() == 2);
            settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
            updated.join().unwrap()
        });
        assert_eq!(outcome, Outcome::Changed(PINNED));
        settings::pin(&u.dir(), "doom", None).unwrap();
        assert!(matches!(update(), Outcome::Large(_)));
    }
}

#[test]
fn what_cannot_be_settled_is_not_installed() {
    let u = User::new();
    let archives = ["1.0.0", "1.1.0"].map(|v| skin("doom", v, "x", vec![]));
    let [old, new] = &archives;
    u.source.offer(FROM, &[("doom", "1.0.0", 1, old)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
    let hashes = || fs::read(u.dir().join("skins/.hashes.json")).unwrap();
    let before = hashes();
    u.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    // Where nothing is there, nothing is there afterwards.
    let other = User::new();
    other.source.offer(FROM, &[("doom", "1.1.0", 1, new)]);
    let fail = || Err("no".to_owned());
    let how = How {
        is_asked: true,
        commit: Some(&fail),
        ..How::default()
    };
    failed(other.store().install(&other.doom(FROM), NOW, &how));
    assert!(other.skins().is_empty(), "{:?}", other.skins());
    let record = fs::read_to_string(other.dir().join("skins/.hashes.json")).unwrap();
    assert!(!record.contains("doom"), "{record}");
    let settings = settings::read(&u.dir()).unwrap();
    let install = |commit: &dyn Fn() -> Result<(), String>| {
        let how = How {
            is_asked: true,
            over: Over::Asked(Basis::of(&u.dir(), &settings, "doom", false)),
            commit: Some(commit),
            ..How::default()
        };
        u.store().install(&u.doom(FROM), NOW, &how)
    };
    let why = failed(install(&|| Err("the settings are locked".into())));
    assert!(why.ends_with("the settings are locked"), "{why}");
    assert_eq!(u.skins(), ["doom@1.0.0"]);
    find(&u.dir(), "doom").unwrap();
    assert_eq!(hashes(), before);
    assert_eq!(install(&|| Ok(())), Outcome::Installed);
    assert_eq!(u.skins(), ["doom@1.1.0"]);
}

/// Windows renames no folder with an open file in it.
#[cfg(windows)]
#[test]
fn what_cannot_be_put_back_stays_and_is_told_of() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let held = std::cell::RefCell::new(None);
    let commit = || {
        let path = u.dir().join("skins/doom@1.0.0/manifest.toml");
        *held.borrow_mut() = Some(fs::File::open(path).unwrap());
        Err("the settings are locked".to_owned())
    };
    let how = How {
        is_asked: true,
        commit: Some(&commit),
        ..How::default()
    };
    let why = failed(u.store().install(&u.doom(FROM), NOW, &how));
    let end = "the settings are locked; doom@1.0.0 is there all the same";
    assert!(why.ends_with(end), "{why}");
    find(&u.dir(), "doom").unwrap();
    // It is installed, so what its first install was is remembered.
    let record = fs::read_to_string(u.dir().join("skins/.hashes.json")).unwrap();
    assert!(record.contains("doom@1.0.0"), "{record}");
}

#[test]
fn what_is_asked_for_may_come_by_itself_meanwhile() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let settings = settings::read(&u.dir()).unwrap();
    let basis = Basis::of(&u.dir(), &settings, "doom", true);
    let by_itself = How {
        over: Over::Nothing,
        ..How::default()
    };
    let offer = u.doom(FROM);
    let outcome = u.store().install(&offer, NOW, &by_itself);
    assert_eq!(outcome, Outcome::Installed);
    let is_done = std::cell::Cell::new(false);
    let commit = || {
        is_done.set(true);
        Ok(())
    };
    let asked = How {
        is_asked: true,
        over: Over::Asked(basis),
        commit: Some(&commit),
        ..How::default()
    };
    assert_eq!(u.store().install(&offer, NOW, &asked), Outcome::Present);
    assert!(is_done.get());
}

#[test]
fn a_chosen_skin_comes_only_in_the_version_that_it_is_pinned_to() {
    let u = User::new();
    let archive = skin("doom", "1.1.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.1.0", 1, &archive)]);
    settings::pin(&u.dir(), "doom", Some("1.0.0")).unwrap();
    let settings = settings::read(&u.dir()).unwrap();
    let install = |is_choice| {
        let how = How {
            is_asked: true,
            over: Over::Asked(Basis::of(&u.dir(), &settings, "doom", is_choice)),
            ..How::default()
        };
        u.store().install(&u.doom(FROM), NOW, &how)
    };
    assert_eq!(install(true), Outcome::Changed(PINNED));
    assert_eq!(install(false), Outcome::Installed);
}

#[test]
fn a_package_of_many_files_waits_for_its_user() {
    let u = User::new();
    let names: Vec<_> = (0..10_000).map(|n| format!("package/{n}")).collect();
    let files = names.iter().map(|n| file(n, b"")).collect();
    let archive = skin("doom", "1.0.0", "x", files);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    match u.install(&u.doom(FROM)) {
        Outcome::Large(asked) => assert_eq!(asked.size.files, 10_003),
        other => panic!("{other:?}"),
    }
}

#[test]
fn folders_that_only_the_paths_name_are_bounded_too() {
    let u = User::new();
    let files = |names: &[String]| {
        let entries = names.iter().map(|n| file(n, b"")).collect();
        skin("doom", "1.0.0", "x", entries)
    };
    let names: Vec<_> = (0..100).map(|n| format!("package/{n}/a")).collect();
    let few = files(&names);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &few)]);
    assert_eq!(u.install(&u.doom(FROM)), Outcome::Installed);
    // Together they are over what is installed without a word.
    let half: Vec<_> = (0..5_100).map(|n| format!("package/{n}/a")).collect();
    let half = files(&half);
    u.source.offer("b/skins", &[("doom", "1.0.0", 1, &half)]);
    let Outcome::Large(large) = u.install(&u.doom("b/skins")) else {
        panic!("it was not asked about");
    };
    assert!(large.size.files > 10_200, "{}", large.size);
    // A folder that is listed after what is in it is one all the same.
    let names: Vec<_> = (0..4_000).map(|n| format!("package/{n}/")).collect();
    let inner: Vec<_> = names.iter().map(|n| format!("{n}a")).collect();
    let files_first = inner.iter().map(|n| file(n, b""));
    let folders = names
        .iter()
        .map(|n| Entry(n, EntryType::Directory, "", b""));
    let late = skin("doom", "1.0.0", "x", files_first.chain(folders).collect());
    let u2 = User::new();
    u2.source.offer("b/skins", &[("doom", "1.0.0", 1, &late)]);
    assert_eq!(u2.install(&u2.doom("b/skins")), Outcome::Installed);
    let deep: Vec<_> = (0..5_100).map(|n| format!("package/{n}/b/a")).collect();
    let many = files(&deep);
    u.source.offer("b/skins", &[("doom", "1.0.0", 1, &many)]);
    let why = failed(u.install(&u.doom("b/skins")));
    assert!(why.contains("there is more in it than was said"), "{why}");
    assert_eq!(u.skins(), ["doom@1.0.0"]);
}

#[test]
fn what_failed_is_not_tried_again_by_itself_for_ten_minutes() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let offer = u.doom(FROM);
    let path = asset(FROM, "doom", "1.0.0");
    let half = Arc::new(archive[..archive.len() / 2].to_vec());
    let by_itself = |now| u.store().install(&offer, now, &How::default());
    u.source.reply(&path, Reply::Body(half, archive.len()));
    let why = failed(by_itself(NOW));
    assert!(why.contains("the download failed"), "{why}");
    u.source.reply(&path, Reply::HangUp);
    for at in [NOW + MINUTE, NOW + 10 * MINUTE] {
        assert_eq!(by_itself(at), Outcome::Held(why.clone()));
    }
    assert_eq!(u.packages(), 1);
    // The time counts from when it failed.
    failed(by_itself(NOW + 11 * MINUTE));
    assert_eq!(u.packages(), 2);

    // The user need not wait, and a success ends it.
    u.source.serve(&path, &archive);
    assert_eq!(u.install(&offer), Outcome::Installed);
    fs::remove_dir_all(u.dir().join("skins/doom@1.0.0")).unwrap();
    assert_eq!(by_itself(NOW + 11 * MINUTE), Outcome::Installed);
}

#[test]
fn an_index_that_is_not_right_changes_nothing() {
    let u = User::new();
    let source = Source::parse(FROM).unwrap();
    let why = u.store().offers(&source, NOW, false).unwrap_err();
    assert_eq!(why, "a/skins: the server answered 404");
    u.source.offer(FROM, &[("../doom", "1.0.0", 1, b"")]);
    let later = NOW + MINUTE;
    assert_eq!(u.store().offers(&source, later, false).unwrap_err(), why);
    let why = u.store().offers(&source, NOW, true).unwrap_err();
    assert!(why.contains("its entry 1 is not right"), "{why}");

    let path = format!("/{FROM}/releases/download/skins/skins.json");
    u.source.serve(&path, &vec![b' '; (1 << 20) + 1]);
    let why = u.store().offers(&source, NOW, true).unwrap_err();
    assert!(why.contains("larger than 1 MiB"), "{why}");
}

#[test]
fn five_redirects_are_followed_and_no_more() {
    let u = User::new();
    for n in 0..6 {
        let to = Reply::Redirect(format!("/{}", n + 1));
        u.source.reply(&format!("/{n}"), to);
    }
    u.source.serve("/6", b"end");
    let get = |path| u.source.server().get(path, 100);
    assert_eq!(get("/1").unwrap(), b"end");
    let why = get("/0").unwrap_err();
    assert!(why.contains("redirect"), "{why}");
}

#[test]
fn an_inert_store_asks_nobody_and_writes_nothing() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let offer = u.doom(FROM);
    fs::remove_dir_all(u.dir()).unwrap();
    let asked = u.source.requests().len();
    let store = Store::new(u.dir(), u.source.server(), true);
    assert_eq!(store.install(&offer, NOW, &How::default()), Outcome::Inert);
    assert!(store.offers(&offer.source, NOW, true).is_err());
    store.clean();
    assert_eq!(u.source.requests().len(), asked);
    assert!(!u.dir().exists());
}

#[test]
fn two_do_not_install_at_once_and_what_a_killed_one_left_goes() {
    let u = User::new();
    let archive = skin("doom", "1.0.0", "x", vec![]);
    u.source.offer(FROM, &[("doom", "1.0.0", 1, &archive)]);
    let offer = u.doom(FROM);
    // Only what has the very form of the bar's own names is the bar's.
    let left = ".tmp-0123456789abcdef";
    let own = [".tmp-0000456789ABCDEF", ".tmp-0123", ".tmp-mine"];
    for name in own.iter().chain([&left]) {
        fs::create_dir_all(u.dir().join("skins").join(name).join("package")).unwrap();
    }
    let lock = u.dir().join("skins/.lock");
    let held = FileLock::acquire(&lock, Duration::ZERO).unwrap();
    let by_itself = || u.store().install(&offer, NOW, &How::default());
    assert_eq!(by_itself(), Outcome::Busy);
    assert!(u.skins().contains(&left.to_owned()));
    drop(held);
    assert_eq!(by_itself(), Outcome::Installed);
    let mut expected = own.to_vec();
    expected.push("doom@1.0.0");
    assert_eq!(u.skins(), expected);
}

fn age(folder: &Path, by: Duration) {
    let marker = fs::File::options()
        .write(true)
        .open(folder.join("skin-marker.json"))
        .unwrap();
    marker.set_modified(SystemTime::now() - by).unwrap();
}

#[test]
fn a_skin_that_nobody_uses_for_a_month_is_removed() {
    let u = User::new();
    let names = ["fresh", "noted", "old", "pinned"];
    let archives = names.map(|name| skin(name, "1.0.0", "x", vec![]));
    let all: Vec<_> = names.iter().zip(&archives).collect();
    let all: Vec<_> = all
        .iter()
        .map(|(n, a)| (**n, "1.0.0", 1, a.as_slice()))
        .collect();
    u.source.offer(FROM, &all);
    let at = |name: &str| u.dir().join("skins").join(format!("{name}@1.0.0"));
    for offer in u.offers(FROM) {
        assert_eq!(u.install(&offer), Outcome::Installed);
    }
    for name in ["noted", "old", "pinned"] {
        age(&at(name), KEPT + Duration::from_secs(60));
    }
    // The user's own ones are never removed.
    fs::create_dir_all(u.dir().join("skins/mine")).unwrap();
    assert!(note_use(&at("noted")));
    assert!(!note_use(&at("missing")));
    settings::pin(&u.dir(), "pinned", Some("1.0.0")).unwrap();
    u.store().clean();
    let left = ["fresh@1.0.0", "mine", "noted@1.0.0", "pinned@1.0.0"];
    assert_eq!(u.skins(), left);
}
