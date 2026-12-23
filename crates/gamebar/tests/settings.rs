//! `settings.toml`, shared by every session and edited by hand.

use std::fs;
use std::path::Path;

use gamebar::settings::{Settings, SettingsFile, change, put};
use toml_edit::value;

fn write(dir: &Path, text: &str) {
    fs::write(dir.join("settings.toml"), text).unwrap();
}

fn read(dir: &Path) -> String {
    fs::read_to_string(dir.join("settings.toml")).unwrap()
}

fn skin(file: &SettingsFile) -> Option<&str> {
    file.settings().skin.as_deref()
}

#[test]
fn changes_of_different_entries_at_once_all_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("user");
    std::thread::scope(|scope| {
        for i in 0..8 {
            let dir = &dir;
            scope.spawn(move || change(dir, |doc| doc[&format!("k{i}")] = value(i)).unwrap());
        }
    });
    let text = read(&dir);
    assert!((0..8).all(|i| text.contains(&format!("k{i} = {i}\n"))));
}

#[test]
fn a_change_keeps_what_the_user_wrote() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write(dir, "# mine\nskin = 'doom' # for now\n\n[other]\nx = 1\n");
    change(dir, |doc| put(doc, "skin", "minecraft")).unwrap();
    let text = "# mine\nskin = \"minecraft\" # for now\n\n[other]\nx = 1\n";
    assert_eq!(read(dir), text);
}

#[test]
fn a_change_is_seen_by_another_session_at_its_next_look() {
    let tmp = tempfile::tempdir().unwrap();
    let mut other = SettingsFile::new(tmp.path().to_path_buf());
    assert_eq!(other.look(), None);
    assert_eq!(other.settings(), &Settings::default());
    change(tmp.path(), |doc| doc["skin"] = value("doom")).unwrap();
    assert_eq!(skin(&other), None);
    assert_eq!(other.look(), None);
    assert_eq!(skin(&other), Some("doom"));
}

#[test]
fn a_broken_file_is_left_alone_and_told_of_once() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write(dir, "skin = ");
    let mut file = SettingsFile::new(dir.to_path_buf());
    let told = file.look().unwrap();
    assert!(told.contains("settings.toml is not used: "), "{told}");
    assert!(!told.contains('\n'), "{told}");
    assert_eq!((file.look(), skin(&file)), (None, None));
    let refused = change(dir, |doc| doc["skin"] = value("doom")).unwrap_err();
    assert!(refused.contains("is not changed: "), "{refused}");
    assert_eq!(read(dir), "skin = ");

    // Whoever runs goes on with what was right, and hears of the next mistake again.
    write(dir, "skin = 'doom'");
    assert_eq!(file.look(), None);
    write(dir, "skin = ");
    assert!(file.look().is_some());
    assert_eq!(skin(&file), Some("doom"));
    fs::write(dir.join("settings.toml"), [0xff, 0xfe]).unwrap();
    assert!(file.look().is_some());
    write(dir, &"#".repeat((1 << 20) + 1));
    assert!(file.look().unwrap().contains("over 1048576 bytes"));
}

#[test]
fn a_change_that_makes_the_file_too_large_to_read_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let full = "#".repeat((1 << 20) - 1) + "\n";
    write(tmp.path(), &full);
    let refused = change(tmp.path(), |doc| put(doc, "skin", "doom")).unwrap_err();
    assert!(refused.contains("would be over"), "{refused}");
    assert_eq!(read(tmp.path()), full);
}

#[test]
fn a_file_that_is_gone_counts_at_the_second_look() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    write(dir, "skin = 'doom'");
    let mut file = SettingsFile::new(dir.to_path_buf());
    file.look();
    fs::remove_file(dir.join("settings.toml")).unwrap();
    file.look();
    assert_eq!(skin(&file), Some("doom"));
    file.look();
    assert_eq!(skin(&file), None);
}

#[test]
fn an_entry_of_the_wrong_type_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "skin = 7");
    let mut file = SettingsFile::new(tmp.path().to_path_buf());
    assert_eq!((file.look(), skin(&file)), (None, None));
}

#[test]
fn sources_are_repositories() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "sources = ['a/b', 7, '../x', 'https://github.com/C/d']",
    );
    let mut file = SettingsFile::new(tmp.path().to_path_buf());
    assert_eq!(file.look(), None);
    let sources = file.settings().sources.iter().map(|s| s.as_str());
    assert_eq!(sources.collect::<Vec<_>>(), ["a/b", "c/d"]);
}

#[test]
fn pins_and_the_switch_for_updates_are_read() {
    let tmp = tempfile::tempdir().unwrap();
    let mut file = SettingsFile::new(tmp.path().to_path_buf());
    let mut read = |text: &str| {
        write(tmp.path(), text);
        assert_eq!(file.look(), None);
        file.settings().clone()
    };
    let is = read("auto_update = false\n[pins]\ndoom = '1.0.0'\nother = 3\n");
    assert!(!is.auto_update);
    let pins = [("doom", "1.0.0"), ("other", "")];
    assert!(is.pins.iter().map(|(k, v)| (&k[..], &v[..])).eq(pins));
    let is = read("auto_update = 'x'\npins = 'doom'\n");
    assert!(is.auto_update && is.pins.is_empty());
}
