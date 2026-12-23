//! The skins folder: own and downloaded skins, and those that do not load.

use std::fs;
use std::path::{Path, PathBuf};

use gamebar::skins::folder::{SkinFolder, downloaded, downloaded_as, find, list};

const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// Puts a skin into the folder `entry`.
fn skin(user: &Path, entry: &str, name: &str, version: &str, contract: u32) -> PathBuf {
    let dir = user.join("skins").join(entry);
    fs::create_dir_all(&dir).unwrap();
    let manifest = format!(
        "name = '{name}'\nversion = '{version}'\ndescription = ''\ncontract = {contract}\n"
    );
    fs::write(dir.join("manifest.toml"), manifest).unwrap();
    fs::write(dir.join("skin.luau"), "").unwrap();
    dir
}

fn mark(dir: &Path, name: &str, version: &str) {
    let marker =
        format!(r#"{{"source":"a/b","package":"{name}","version":"{version}","sha256":"{SHA}"}}"#);
    fs::write(dir.join("skin-marker.json"), marker).unwrap();
}

/// A downloaded skin.
fn package(user: &Path, name: &str, version: &str, contract: u32) -> PathBuf {
    let dir = skin(user, &format!("{name}@{version}"), name, version, contract);
    mark(&dir, name, version);
    dir
}

fn versions(skins: &[SkinFolder]) -> Vec<String> {
    let one = |s: &SkinFolder| format!("{} {}", s.manifest.name, s.manifest.version);
    skins.iter().map(one).collect()
}

#[test]
fn an_own_skin_stands_before_a_downloaded_one() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path();
    package(user, "doom", "1.0.0", 1);
    let found = find(user, "doom").unwrap();
    assert_eq!(found.marker.unwrap().source, "a/b");
    let own = skin(user, "doom", "doom", "0.1.0", 1);
    let found = find(user, "doom").unwrap();
    assert_eq!((found.path, found.marker), (own.clone(), None));
    assert_eq!(versions(&list(user).0), ["doom 0.1.0"]);

    // Also while it does not load.
    fs::remove_file(own.join("skin.luau")).unwrap();
    let why = find(user, "doom").unwrap_err();
    assert_eq!(why, "the skin \"doom\" is not used: it has no skin.luau");
}

#[test]
fn the_newest_downloaded_version_that_runs_is_used() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path();
    for (version, contract) in [("1.9.0", 1), ("1.10.0", 1), ("2.0.0", 2)] {
        package(user, "doom", version, contract);
    }
    assert_eq!(
        find(user, "doom").unwrap().manifest.version.to_string(),
        "1.10.0"
    );
    package(user, "aaa", "3.0.0", 1);
    let newest = downloaded_as(user, "doom").unwrap();
    assert_eq!(newest.version.to_string(), "2.0.0");

    package(user, "later", "1.0.0", 2);
    let why = find(user, "later").unwrap_err();
    assert!(why.contains("it is written for contract 2 "), "{why}");
}

#[test]
fn a_folder_with_a_version_is_the_bars_only_with_its_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path();
    skin(user, "none@1.0.0", "none", "1.0.0", 1);
    let other = skin(user, "other@1.0.0", "other", "1.0.0", 1);
    mark(&other, "other", "1.0.1");
    let broken = skin(user, "broken@1.0.0", "broken", "1.0.0", 1);
    fs::write(broken.join("skin-marker.json"), "{").unwrap();
    let odd = skin(user, "odd@1", "odd", "1.0.0", 1);
    mark(&odd, "odd", "1");
    // What the bar would not write is not its marker.
    for (name, old, new) in [
        ("source", "a/b", "A/b"),
        ("nowhere", "a/b", ""),
        ("digest", SHA, "x"),
    ] {
        let dir = package(user, name, "1.0.0", 1);
        let marker = fs::read_to_string(dir.join("skin-marker.json")).unwrap();
        fs::write(dir.join("skin-marker.json"), marker.replace(old, new)).unwrap();
    }
    #[cfg(unix)]
    {
        let dir = package(user, "linked", "1.0.0", 1);
        fs::rename(dir.join("skin-marker.json"), user.join("marker")).unwrap();
        std::os::unix::fs::symlink(user.join("marker"), dir.join("skin-marker.json")).unwrap();
    }
    assert_eq!(downloaded(user), []);
    for name in [
        "none", "other", "broken", "odd", "source", "nowhere", "digest",
    ] {
        let why = find(user, name).unwrap_err();
        assert_eq!(why, format!("there is no skin {name:?}"));
    }
    let (skins, wrong) = list(user);
    assert_eq!((skins.len(), wrong.len()), (0, 0), "{wrong:?}");
}

#[test]
fn a_skin_that_does_not_load_leaves_the_others_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path();
    skin(user, "good", "good", "1.0.0", 1);
    package(user, "better", "1.0.0", 1);
    let bad = skin(user, "bad", "bad", "1.0.0", 1);
    fs::write(bad.join("manifest.toml"), "name = ").unwrap();
    skin(user, "renamed", "good", "1.0.0", 1);
    let lying = package(user, "lying", "2.0.0", 1);
    let manifest = fs::read_to_string(lying.join("manifest.toml")).unwrap();
    fs::write(
        lying.join("manifest.toml"),
        manifest.replace("2.0.0", "2.0.1"),
    )
    .unwrap();
    skin(user, "Doom", "doom", "1.0.0", 1);
    fs::create_dir(user.join("skins").join("empty")).unwrap();
    fs::create_dir(user.join("skins").join(".tmp-1")).unwrap();
    fs::write(user.join("skins").join("file"), "").unwrap();

    let (skins, wrong) = list(user);
    assert_eq!(versions(&skins), ["better 1.0.0", "good 1.0.0"]);
    let parts = [
        "\"Doom\" is not the name of a skin",
        "\"bad\" is not used: manifest.toml: TOML parse error",
        "\"empty\" is not used: it has no manifest.toml",
        "\"lying\" is not used: manifest.toml says that it is version 2.0.1",
        "\"renamed\" is not used: manifest.toml names it \"good\"",
    ];
    assert_eq!(wrong.len(), parts.len(), "{wrong:?}");
    for (why, part) in wrong.iter().zip(parts) {
        assert!(why.contains(part), "{why}");
    }
}

#[test]
fn an_odd_name_never_becomes_a_path() {
    let tmp = tempfile::tempdir().unwrap();
    let user = tmp.path().join("user");
    skin(&user, "../../x", "x", "1.0.0", 1);
    for name in ["../../x", "Doom", "", "a/b", "doom@1.0.0"] {
        let why = find(&user, name).unwrap_err();
        assert_eq!(why, format!("{name:?} is not the name of a skin"));
    }
}
