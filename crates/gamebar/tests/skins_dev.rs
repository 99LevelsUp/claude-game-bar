//! Making an own skin from a downloaded one, and what the bar never does to an own one.

mod session;
mod source_server;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use gamebar::lock::FileLock;
use gamebar::settings;
use gamebar::skins::folder::find;
use serde_json::Value;
use session::{LONG, Session, User};
use source_server::{file, skin};

/// The files under `dir` with what is in them, and the folders with nothing.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let is_dir = path.is_dir();
            all.insert(path.clone(), fs::read(&path).unwrap_or_default());
            if is_dir {
                folders.push(path);
            }
        }
    }
    all
}

#[test]
fn a_downloaded_skin_is_copied_and_drawn_by_every_session() {
    let u = User::new();
    let extra = vec![
        file("package/img/a.png", b"PNG"),
        file("package/img/skin-marker.json", b"{}"),
    ];
    let archive = skin("doom", "1.2.0", "a/skins", extra);
    u.server.offer("a/skins", &[("doom", "1.2.0", 1, &archive)]);
    u.add_source("a/skins");
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    assert!(s.shows("a/skins"));
    let other = u.session();
    assert!(other.shows("a/skins"));

    // Something is installed meanwhile, which holds the copy up and nothing else.
    let installing = FileLock::acquire(&u.dir().join("skins/.lock"), LONG).unwrap();
    assert_eq!(s.ask("dev doom"), "copying doom");
    assert!(s.ask("list").contains("* doom 1.2.0, from a/skins"));
    drop(installing);
    assert_eq!(s.result(), "doom is the skin now");
    let own = u.dir().join("skins/doom");
    let mut names: Vec<_> = tree(&own).into_keys().collect();
    names
        .iter_mut()
        .for_each(|n| *n = n.strip_prefix(&own).unwrap().into());
    let expected = [
        "img",
        "img/a.png",
        // Only the one at the top is the bar's.
        "img/skin-marker.json",
        "manifest.toml",
        "skin.luau",
    ];
    assert_eq!(names, expected.map(PathBuf::from));
    assert!(find(&u.dir(), "doom").unwrap().marker.is_none());
    assert!(u.dir().join("skins/doom@1.2.0/skin-marker.json").exists());
    assert!(s.ask("list").contains("* doom 1.2.0, in development"));

    let script = "surfaces.under = function() return text { value = 'mine' } end";
    fs::write(own.join("skin.luau"), script).unwrap();
    assert!(s.shows("mine"));
    assert!(other.shows("mine"));

    let why = s.ask("dev doom");
    assert!(why.contains("is there already"), "{why}");
    s.ask("update");
    assert_eq!(s.result(), "there is no skin to update");
    assert_eq!(fs::read_to_string(own.join("skin.luau")).unwrap(), script);
    // Its user takes it away, and the download is drawn again.
    fs::remove_dir_all(&own).unwrap();
    assert!(s.shows("a/skins"));
    for (name, part) in [
        ("dom", "there is no skin"),
        ("../doom", "is not the name"),
        ("..", "is not the name"),
    ] {
        let why = s.ask(&format!("dev {name}"));
        assert!(why.contains(part), "{why}");
    }
}

#[test]
fn an_image_appears_and_changes_with_its_file() {
    let u = User::new();
    let script = "surfaces.under = function() return row { text { value = 'face' }, image { src = 'a.png' } } end";
    u.own("face", "", "");
    fs::write(u.dir().join("skins/face/skin.luau"), script).unwrap();
    let has = |s: &Session, color: &str| {
        let is_it = |l: &Value| l["text"].as_str().is_some_and(|t| t.contains(color));
        s.line(LONG, |l| l["type"] == "frame" && is_it(l)).is_some()
    };
    let faces = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins/test");
    let file = u.dir().join("skins/face/a.png");
    let mut s = u.session();
    s.ask("use face");
    assert!(s.shows("face"));
    fs::copy(faces.join("calm.png"), &file).unwrap();
    assert!(has(&s, "48;2;240;200;60"));
    fs::copy(faces.join("hurt.png"), &file).unwrap();
    assert!(has(&s, "48;2;210;50;40"));
}

#[test]
fn a_copy_that_is_late_does_not_take_the_place_of_a_later_choice() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    let mut other = u.session();
    for in_this_one in [true, false] {
        if s.ask("use doom") != "doom is the skin now" {
            s.result();
        }
        let installing = FileLock::acquire(&u.dir().join("skins/.lock"), LONG).unwrap();
        s.ask("dev doom");
        let later = if in_this_one { &mut s } else { &mut other };
        assert_eq!(later.ask("use minimal"), "minimal is the skin now");
        drop(installing);
        let said = s.result();
        assert!(said.starts_with("doom is a skin of your own now"), "{said}");
        let chosen = settings::read(&u.dir()).unwrap().skin;
        assert_eq!(chosen.as_deref(), Some("minimal"));
        assert!(find(&u.dir(), "doom").unwrap().marker.is_none());
        fs::remove_dir_all(u.dir().join("skins/doom")).unwrap();
    }
}

/// Whoever asked for a copy looked at one package; another one is not theirs to go on from.
#[test]
fn a_copy_is_made_only_of_what_was_there_when_it_was_asked_for() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    let installing = FileLock::acquire(&u.dir().join("skins/.lock"), LONG).unwrap();
    s.ask("dev doom");
    let marker = u.dir().join("skins/doom@1.0.0/skin-marker.json");
    let text = fs::read_to_string(&marker).unwrap();
    fs::write(&marker, text.replace("a/skins", "b/skins")).unwrap();
    drop(installing);
    let why = s.result();
    assert!(why.contains("took its place meanwhile"), "{why}");
    assert!(!u.dir().join("skins/doom").exists());
}

#[test]
fn a_skin_with_a_link_in_it_is_not_copied() {
    let u = User::new();
    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    let mut s = u.session();
    s.ask("use doom");
    s.result();
    let victim = u.root().join("victim");
    fs::create_dir(&victim).unwrap();
    fs::write(victim.join("secret"), "x").unwrap();
    session::link_dir(&victim, &u.dir().join("skins/doom@1.0.0/img"));
    s.ask("dev doom");
    let why = s.result();
    assert!(why.contains("is a link"), "{why}");
    let mut left = tree(&u.dir().join("skins")).into_keys();
    let is_new = |p: PathBuf| {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        name == "doom" || name.starts_with(".tmp-")
    };
    assert!(!left.any(is_new), "a part of the copy is left");
    assert!(victim.join("secret").exists());
}

#[test]
fn only_an_own_skin_writes_and_only_in_its_folder() {
    let u = User::new();
    let script = "local is_done, why = pcall(write, 'state.txt', 'a\\0b')
            local is_out, no = pcall(write, 'out/x.txt', 'x')
            surfaces.under = function()
                return column { text { value = is_done and tostring(read 'state.txt' == 'a\\0b') or string.match(tostring(why), 'only a skin in development') },
                    text { value = is_out and 'out' or string.match(tostring(no), 'inside its folder') } }
            end";
    u.own("mine", "x", "");
    let mine = u.dir().join("skins/mine");
    let victim = u.root().join("victim");
    fs::create_dir(&victim).unwrap();
    session::link_dir(&victim, &mine.join("out"));
    fs::write(mine.join("skin.luau"), script).unwrap();
    let mut s = u.session();
    s.ask("use mine");
    let frame = s.frame_with("true").expect("it did not write");
    assert!(frame.contains("inside its folder"), "{frame}");
    assert_eq!(fs::read(mine.join("state.txt")).unwrap(), b"a\0b");
    assert_eq!(fs::read_dir(&victim).unwrap().count(), 0);

    u.offer("a/skins", &[("doom", "1.0.0")]);
    u.add_source("a/skins");
    s.ask("use doom");
    s.result();
    let doom = u.dir().join("skins/doom@1.0.0");
    let before = tree(&doom).len();
    s.ask("use minimal");
    fs::write(doom.join("skin.luau"), script).unwrap();
    s.ask("use doom");
    assert!(s.shows("only a skin in development"));
    assert_eq!(tree(&doom).len(), before);
}

#[test]
fn no_command_changes_a_folder_that_the_bar_did_not_make() {
    let u = User::new();
    u.offer(
        "a/skins",
        &[("doom", "1.0.0"), ("mine", "9.0.0"), ("odd", "1.0.0")],
    );
    u.add_source("a/skins");
    u.own(
        "mine",
        "own",
        "[vars.n]\ntype = 'number'\ndescription = 'N.'\n",
    );
    let skins = u.dir().join("skins");
    // One that looks as if it were downloaded, one that is broken, and one that is no skin.
    fs::create_dir(skins.join("odd@1.0.0")).unwrap();
    fs::write(skins.join("odd@1.0.0/skin.luau"), "x").unwrap();
    fs::create_dir(skins.join("broken")).unwrap();
    fs::write(skins.join("broken/notes.txt"), "keep").unwrap();
    fs::create_dir(skins.join("Notes")).unwrap();
    let kept = ["mine", "odd@1.0.0", "broken", "Notes"].map(|n| skins.join(n));
    let look = || kept.each_ref().map(|dir| (dir.is_dir(), tree(dir)));
    let before = look();

    let mut s = u.session();
    let mut commands: Vec<String> = ["list", "next", "add a/skins", "update", "params", "debug"]
        .map(String::from)
        .into();
    for name in [
        "mine",
        "odd",
        "odd@1.0.0",
        "broken",
        "Notes",
        "notes",
        "a/skins/mine",
        "a/skins/odd",
    ] {
        for command in ["use", "update", "pin", "unpin", "params", "dev", "forget"] {
            commands.push(format!("{command} {name}"));
            commands.push(format!("{command} {name} confirm"));
        }
        commands.push(format!("pin {name} 1.0.0"));
        commands.push(format!("pin {name} 9.0.0 confirm"));
        commands.push(format!("set {name} n 1"));
    }
    commands.push("remove a/skins".into());
    for command in &commands {
        s.ask(command);
        assert!(look() == before, "{command}");
    }
    // What was handed to the other thread is done once it has answered this.
    s.ask("add no/such");
    while !s.result().contains("no/such") {}
    assert!(look() == before, "a download");
    settings::read(&u.dir()).unwrap();
}
