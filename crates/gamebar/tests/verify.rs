//! Only the owner's undamaged binaries for this system become versions that a bar hands over to.

mod release;

use std::fs;
use std::path::Path;

use gamebar::bar::version::{Wanted, binary_name, look_up};
use gamebar::identity::BIN_DIR;
use gamebar::install::folders::{place, version_of};
use gamebar::install::verify::{MANIFEST, OWNER, Release, TARGET, undamaged, verified};
use gamebar::install::{Record, ensure_owner_only};
use release::{add, empty_install, key, lock, placed, release, signed};

fn folders(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir.join(BIN_DIR)).unwrap();
    let mut names: Vec<_> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Lets a test change a file that was placed.
fn overwrite(path: &Path, bytes: &[u8]) {
    let _ = fs::remove_file(path);
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_signed_version_is_placed_and_becomes_the_current_one() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let put = |version, binary: &[u8]| {
        place(
            &lock(&dir),
            binary,
            &release(version, binary),
            None,
            Some(&key()),
        )
        .unwrap()
    };
    let one = put("4.0.0", b"one");
    let two = put("4.1.0", b"two");
    assert_eq!(folders(&dir), [one.clone(), two.clone()]);
    assert_eq!(version_of(&two), Some("4.1.0"));
    let record = Record::read(&dir);
    assert_eq!(record.current.as_ref(), Some(&two));
    assert_eq!(record.previous.as_ref(), Some(&one));
    assert_eq!(record.highest.as_deref(), Some("4.1.0"));

    let exe = dir.join(BIN_DIR).join(&two).join(binary_name());
    assert_eq!(fs::read(&exe).unwrap(), b"two");
    assert!(fs::metadata(&exe).unwrap().permissions().readonly());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&exe).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o500);
    }
    // The same one again changes nothing.
    assert_eq!(put("4.1.0", b"two"), two);
    assert_eq!(Record::read(&dir), record);
}

#[test]
fn what_is_not_the_owners_for_this_system_is_refused_and_nothing_switches() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let good = release("4.1.0", b"binary");
    let other = signed("4.1.0", "sparc-sun-solaris", b"binary", 7);
    let renamed = Release {
        version: "4.2.0".into(),
        ..good.clone()
    };
    let here = Release {
        target: TARGET.into(),
        ..other.clone()
    };
    let not_signed = "its signature is not the owner's";
    let not_named = "it is not the binary that its manifest names";
    let cases = [
        (good.clone(), &b"changed"[..], not_named),
        (signed("4.1.0", TARGET, b"binary", 8), b"binary", not_signed),
        (renamed, b"binary", not_signed),
        (here, b"binary", not_signed),
        (other, b"binary", "it is for sparc-sun-solaris and this is "),
        (release("four", b"binary"), b"binary", "four is no version"),
    ];
    for (release, binary, why) in cases {
        let refused = place(&lock(&dir), binary, &release, None, Some(&key())).unwrap_err();
        assert!(refused.starts_with(why), "{refused}");
    }
    let refused = place(&lock(&dir), b"binary", &good, None, None).unwrap_err();
    assert!(refused.contains("knows no key"), "{refused}");
    assert!(folders(&dir).is_empty());
    assert_eq!(Record::read(&dir), Record::default());
}

#[test]
fn an_older_version_is_placed_only_when_it_is_asked_for() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let put = |version, asked| {
        place(
            &lock(&dir),
            b"x",
            &release(version, b"x"),
            asked,
            Some(&key()),
        )
    };
    put("4.1.0", None).unwrap();
    let record = Record::read(&dir);
    for asked in [None, Some("4.0.1"), Some("4.1.0")] {
        let refused = put("4.0.0", asked).unwrap_err();
        assert_eq!(refused, "4.0.0 is older than 4.1.0, which was here");
    }
    // One that comes before a release is older than it.
    put("4.1.0-rc.1", None).unwrap_err();
    let old = put("4.0.0", Some("4.0.0")).unwrap();
    assert!(folders(&dir).contains(&old));
    assert_eq!(Record::read(&dir), record, "it became the current one");
}

#[test]
fn a_damaged_version_is_placed_anew() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let release = release("4.0.0", b"binary");
    let put = || place(&lock(&dir), b"binary", &release, None, Some(&key())).unwrap();
    let name = put();
    let exe = dir.join(BIN_DIR).join(&name).join(binary_name());
    overwrite(&exe, b"half");
    assert_eq!(put(), name);
    assert_eq!(fs::read(&exe).unwrap(), b"binary");
    // The damaged one lies aside until old versions are removed.
    assert_eq!(folders(&dir).len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |mode| fs::Permissions::from_mode(mode);
        fs::set_permissions(&exe, mode(0o400)).unwrap();
        assert_eq!(put(), name);
        assert_eq!(
            fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
            0o500
        );
    }
}

#[test]
fn a_binary_knows_when_it_is_not_what_was_placed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let exe = add(&dir, "4.0.0", b"binary");
    let manifest = exe.with_file_name(MANIFEST);
    let right = fs::read(&manifest).unwrap();
    undamaged(&exe).unwrap();
    verified(&exe, Some(&key())).unwrap();
    assert!(verified(&exe, OWNER.as_ref()).is_err());

    let refused = |why: &str| {
        let said = undamaged(&exe).unwrap_err();
        assert!(said.starts_with(why), "{said}");
    };
    fs::write(&exe, b"half").unwrap();
    refused("it is not the binary that its manifest names");
    fs::write(&exe, b"binary").unwrap();
    // A right one of another version, whose folder this is not.
    fs::write(&manifest, release("4.0.1", b"binary").to_json()).unwrap();
    refused("its manifest is that of 4.0.1-");
    let long = [&right[..], &[b' '; 5000]].concat();
    for bad in [&b"{}"[..], b"no json", &long] {
        fs::write(&manifest, bad).unwrap();
        refused("its manifest cannot be read");
    }
    fs::remove_file(&manifest).unwrap();
    refused("its manifest cannot be read");
}

#[test]
fn a_manifest_is_read_as_it_was_written_and_holds_only_plain_names() {
    let right = release("4.0.0-rc.1", b"binary");
    let read = |release: &Release| Release::parse(release.to_json().as_bytes());
    assert_eq!(read(&right).unwrap(), right);
    let changes: [fn(&mut Release); 7] = [
        |r| r.version = "../4.0.0".into(),
        |r| r.version = "..".into(),
        |r| r.version = "4.0.0\nx".into(),
        |r| r.target = String::new(),
        |r| r.sha256 = r.sha256.to_uppercase(),
        |r| r.sha256.truncate(10),
        |r| r.signature.push('0'),
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut wrong = right.clone();
        // So that upper case is another text.
        wrong.sha256.replace_range(..1, "a");
        assert!(read(&wrong).is_ok());
        change(&mut wrong);
        assert!(read(&wrong).is_err(), "{i}");
    }
}

#[test]
fn an_installed_version_names_its_binary_the_records_folder_first() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let look = |wanted| look_up(wanted, "4.0.0", Some(&placed(&dir)), Some(&key()));
    assert_eq!(look("4.0.0"), Wanted::Own);
    assert_eq!(look("4.1.0"), Wanted::Missing);
    let all = [
        add(&dir, "4.1.0", b"a"),
        add(&dir, "4.1.0", b"b"),
        add(&dir, "4.1.0", b"c"),
    ];
    for exe in &all {
        let folder = exe.parent().unwrap().file_name().unwrap();
        let record = Record {
            current: Some(folder.to_str().unwrap().into()),
            ..Record::default()
        };
        record.write(&dir).unwrap();
        assert_eq!(look("4.1.0"), Wanted::Installed(exe.clone()));
    }
    // A binary that runs from no install has no folders to look in.
    assert_eq!(
        look_up("4.1.0", "4.0.0", None, Some(&key())),
        Wanted::Missing
    );
}

#[test]
fn only_a_verified_binary_is_handed_over_to() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let look = || look_up("4.1.0", "4.0.0", Some(&placed(&dir)), Some(&key()));
    let bin = dir.join(BIN_DIR);
    ensure_owner_only(&bin.join("4.1.0-cccccccccc")).unwrap();
    ensure_owner_only(&bin.join("4.1.0")).unwrap();
    fs::write(bin.join("4.1.0").join(binary_name()), "x").unwrap();
    assert_eq!(look(), Wanted::Missing);

    let exe = add(&dir, "4.1.0", b"binary");
    assert_eq!(look(), Wanted::Installed(exe.clone()));
    let unknown = look_up("4.1.0", "4.0.0", Some(&placed(&dir)), OWNER.as_ref());
    assert_eq!(unknown, Wanted::Missing);
    let manifest = exe.with_file_name(MANIFEST);
    fs::write(&manifest, signed("4.1.0", TARGET, b"binary", 8).to_json()).unwrap();
    assert_eq!(look(), Wanted::Missing, "signed by somebody else");
    fs::write(&manifest, release("4.1.0", b"binary").to_json()).unwrap();
    fs::write(&exe, b"changed").unwrap();
    assert_eq!(look(), Wanted::Missing, "changed since");
}

/// The binary a restart hands over to runs as this user: a folder on its way that another user may
/// write could have planted it, so the version is taken as missing.
#[cfg(unix)]
#[test]
fn a_version_behind_a_folder_others_may_write_is_passed_by() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = empty_install(tmp.path());
    let exe = add(&dir, "4.1.0", b"binary");
    let look = || look_up("4.1.0", "4.0.0", Some(&placed(&dir)), Some(&key()));
    for on_its_way in [&dir, &dir.join(BIN_DIR), exe.parent().unwrap()] {
        let mode = |m| fs::set_permissions(on_its_way, fs::Permissions::from_mode(m));
        mode(0o777).unwrap();
        assert_eq!(look(), Wanted::Missing, "{}", on_its_way.display());
        mode(0o700).unwrap();
        assert_eq!(look(), Wanted::Installed(exe.clone()));
    }
}

#[test]
fn a_folder_name_tells_its_version() {
    assert_eq!(version_of("4.0.0-0123456789"), Some("4.0.0"));
    assert_eq!(version_of("4.0.0-rc.1-abcdefABCD"), Some("4.0.0-rc.1"));
    assert_eq!(version_of("4.0.0-012345678"), None);
    assert_eq!(version_of("4.0.0-xyzxyzxyzx"), None);
    assert_eq!(version_of("-0123456789"), None);
}
