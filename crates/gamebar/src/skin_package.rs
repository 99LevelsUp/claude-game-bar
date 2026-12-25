//! A skin's package on disk, as its scripts read it and, in the user's own skin, write it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gamebar_core::host::FsError;
use gamebar_core::lua::{Done, ENTRY, Package};
use gamebar_core::raster::tile::{Job, Tile};

use crate::files::write_atomic_bytes;
use crate::fsx::{below, is_link, plain_name, read_file, refusal, resolve_inside};
use crate::host::fs_error;
use crate::install::folders::fold;
use crate::skin_images::{Loader, Wake, draw};
use crate::skins::folder::MANIFEST;

/// When a file was last written and how large it is; None when there is none.
type Stamp = Option<(SystemTime, u64)>;

/// A file as a script spelled it, which is how the system finds it, and what it was then.
struct Seen {
    path: String,
    stamp: Stamp,
}

/// The most files of an own skin that are looked at each second. When it has more, they take turns.
const WATCHED: usize = 200;
/// The most files that are watched at all.
const SEEN: usize = 20_000;

/// The folder of one skin.
pub struct SkinPackage {
    root: PathBuf,
    /// Whether it is the user's own, whose scripts may write.
    is_own: bool,
    /// The files that an own skin asked for. Here and in `written` they are known by their names
    /// as [`fold`] makes them, so that one file is not two when it is spelled in two ways.
    seen: RefCell<BTreeMap<String, Seen>>,
    /// The files that its scripts wrote. Nobody looks at them: every session that draws the skin
    /// writes them, and would start the others anew for it.
    written: RefCell<BTreeSet<String>>,
    /// The last of the files that was looked at.
    last: RefCell<String>,
    /// Scales the images; without it they are scaled at once.
    loader: Option<Loader>,
}

/// What the file `path` of the package in `root` is now; none when it is where nothing is read.
fn stamp(root: &Path, path: &str) -> Stamp {
    let meta = std::fs::metadata(below(root, Path::new(path)).ok()?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The file `path` of the package at `root`, when it has at most `most` bytes.
pub(crate) fn read_inside(root: &Path, path: &str, most: usize) -> io::Result<Vec<u8>> {
    let bytes = read_file(&resolve_inside(root, Path::new(path))?, most)?;
    if bytes.len() > most {
        return Err(io::Error::other("the file is too large"));
    }
    Ok(bytes)
}

impl SkinPackage {
    pub fn new(root: PathBuf, is_own: bool) -> Self {
        let package = Self {
            root,
            is_own,
            seen: RefCell::default(),
            written: RefCell::default(),
            last: RefCell::default(),
            loader: None,
        };
        // Whatever becomes of the skin, these two decide what it is.
        package.note(MANIFEST);
        package.note(ENTRY);
        package
    }

    /// Has its images scaled by a thread, which calls `wake` when one is ready.
    pub fn with_loader(mut self, wake: Wake) -> Self {
        self.loader = Some(Loader::new(wake));
        self
    }

    fn note(&self, path: &str) {
        // A downloaded skin is replaced as a whole, so nobody asks about its files.
        if !self.is_own {
            return;
        }
        let name = fold(path);
        let mut seen = self.seen.borrow_mut();
        let is_known = seen.contains_key(&name) || self.written.borrow().contains(&name);
        if seen.len() < SEEN && !is_known {
            let root = self.root.canonicalize();
            let stamp = root.ok().and_then(|root| stamp(&root, path));
            let path = path.into();
            seen.insert(name, Seen { path, stamp });
        }
    }

    /// Whether a file that the user's own skin asked for is another one now.
    pub fn has_changed(&self) -> bool {
        let root = self.root.canonicalize();
        let now = |path: &str| root.as_ref().ok().and_then(|root| stamp(root, path));
        let seen = self.seen.borrow();
        let mut last = self.last.borrow_mut();
        let from = (Bound::Excluded(last.as_str()), Bound::Unbounded);
        let next: Vec<_> = seen
            .range::<str, _>(from)
            .chain(seen.range::<str, _>((Bound::Unbounded, Bound::Included(last.as_str()))))
            .take(WATCHED)
            .collect();
        if let Some((name, _)) = next.last() {
            last.clone_from(name);
        }
        next.into_iter()
            .any(|(_, file)| now(&file.path) != file.stamp)
    }

    fn write_file(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        let path = Path::new(path);
        let last = path.components().next_back();
        let name = plain_name(last.ok_or_else(refusal)?)?;
        let folder = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(folder) => resolve_inside(&self.root, folder)?,
            None => self.root.canonicalize()?,
        };
        let file = folder.join(name);
        match std::fs::symlink_metadata(&file) {
            Ok(meta) if is_link(&meta) => return Err(refusal()),
            Ok(meta) if !meta.is_file() => return Err(io::Error::other("not a file")),
            _ => {}
        }
        write_atomic_bytes(&file, bytes)
    }
}

impl Package for SkinPackage {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.note(path);
        read_inside(&self.root, path, most).map_err(fs_error)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        if !self.is_own {
            return Err(FsError::Other(
                "only a skin in development writes files".into(),
            ));
        }
        self.write_file(path, bytes).map_err(fs_error)?;
        let name = fold(path);
        self.seen.borrow_mut().remove(&name);
        let mut written = self.written.borrow_mut();
        if written.len() < SEEN {
            written.insert(name);
        }
        Ok(())
    }

    fn head(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.note(path);
        let file = resolve_inside(&self.root, Path::new(path));
        let bytes = file.and_then(|file| read_file(&file, most));
        let mut bytes = bytes.map_err(fs_error)?;
        // It has one more when the file has.
        bytes.truncate(most);
        Ok(bytes)
    }

    fn start(&self, number: u64, job: &Job) -> Option<Result<Tile, String>> {
        self.note(&job.path);
        match &self.loader {
            Some(loader) => loader.start(number, &self.root, job),
            None => Some(draw(&self.root, job)),
        }
    }

    fn finished(&self) -> Vec<Done> {
        self.loader
            .as_ref()
            .map(Loader::finished)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use gamebar_core::lua::{Entry, Script, StepClock, Vars};

    use super::*;
    use crate::fsx::tests::link_dir;

    /// Loads a skin whose entry file is `source`, beside a folder it must not reach.
    fn load(source: &str) -> Result<Script, String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("skin");
        fs::create_dir_all(root.join("lib")).unwrap();
        fs::write(root.join("lib/x.luau"), "return 7").unwrap();
        fs::write(root.join("skin.luau"), source).unwrap();
        fs::create_dir(tmp.path().join("outside")).unwrap();
        fs::write(tmp.path().join("outside/x.luau"), "return 'outside'").unwrap();
        link_dir(&tmp.path().join("outside"), &root.join("out"));
        link_dir(&root.join("lib"), &root.join("in"));
        #[cfg(unix)]
        std::os::unix::fs::symlink("../outside/x.luau", root.join("file.luau")).unwrap();
        Script::load(
            Rc::new(SkinPackage::new(root, false)),
            Vars::default(),
            Rc::new(StepClock::standing()),
        )
        .map_err(|e| e.message)
    }

    #[test]
    fn a_skin_loads_its_own_modules_and_files() {
        let script = load("local x, text = require('lib/x'), read('lib/x.luau') surfaces.under = function() return x .. text end").unwrap();
        let under = script.surface("under").unwrap();
        let out: String = script.enter(Entry::Load, |_| under.call(())).unwrap();
        assert_eq!(out, "7return 7");
    }

    #[test]
    fn a_link_in_the_package_leads_nowhere() {
        let mut names = vec!["out/x", "in/x"];
        if cfg!(unix) {
            names.push("file");
        }
        for name in names {
            for call in [format!("require('{name}')"), format!("read('{name}.luau')")] {
                let error = load(&call).err().unwrap();
                assert!(error.contains("inside its folder"), "{call}: {error}");
            }
        }
    }

    const CALM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../skins/test/calm.png");

    fn job(path: &str) -> Job {
        Job {
            path: path.into(),
            sheet: None,
            canvas: (10, 10),
            cells: (4, 2),
        }
    }

    #[test]
    fn images_are_scaled_beside_the_drawing() {
        let tmp = tempfile::tempdir().unwrap();
        fs::copy(CALM, tmp.path().join("a.png")).unwrap();
        let of = || {
            let (sender, woken) = channel();
            let wake: Wake = Arc::new(move || _ = sender.send(()));
            let package = SkinPackage::new(tmp.path().to_path_buf(), true);
            (package.with_loader(wake), woken)
        };
        let (one, woken) = of();
        let (other, other_woken) = of();
        assert!(one.finished().is_empty());
        for (package, number, path) in
            [(&one, 1, "a.png"), (&other, 2, "a.png"), (&one, 3, "b.png")]
        {
            assert!(
                package.start(number, &job(path)).is_none(),
                "it takes a while"
            );
        }
        for woken in [&woken, &woken, &other_woken] {
            woken.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        let done = one.finished();
        assert_eq!(done.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(done[0].1.as_ref().unwrap().size(), (4, 2));
        let missing = done[1].1.as_ref().err().unwrap();
        assert_eq!(missing, "no such file in the skin");
        // Each has what it asked for.
        assert_eq!(other.finished()[0].0, 2);
        assert!(one.finished().is_empty());
        // Both files are watched, also the one that is not there yet.
        assert!(!one.has_changed());
        fs::copy(CALM, tmp.path().join("b.png")).unwrap();
        assert!(one.has_changed());
    }

    #[test]
    fn an_image_behind_a_link_is_not_drawn() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, outside) = (tmp.path().join("skin"), tmp.path().join("outside"));
        fs::create_dir_all(root.join("img")).unwrap();
        fs::create_dir(&outside).unwrap();
        for folder in [&root.join("img"), &outside] {
            fs::copy(CALM, folder.join("a.png")).unwrap();
        }
        link_dir(&outside, &root.join("out"));
        let package = SkinPackage::new(root.clone(), true);
        let start = |path: &str| {
            package
                .start(0, &job(path))
                .unwrap()
                .map(|tile| tile.size())
        };
        assert!(package.head("out/a.png", 33).is_err());
        assert!(
            start("out/a.png")
                .unwrap_err()
                .contains("inside its folder")
        );
        // One that became a link after somebody looked at it.
        assert_eq!(package.head("img/a.png", 33).unwrap().len(), 33);
        assert_eq!(start("img/a.png"), Ok((4, 2)));
        fs::remove_dir_all(root.join("img")).unwrap();
        link_dir(&outside, &root.join("img"));
        assert!(
            start("img/a.png")
                .unwrap_err()
                .contains("inside its folder")
        );
    }

    #[test]
    fn a_folder_and_a_file_past_the_limit_are_refused() {
        let error = load("read('lib')").err().unwrap();
        assert_eq!(error, "skin.luau:1: lib: not a file");
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a"), "12345").unwrap();
        let package = SkinPackage::new(tmp.path().to_path_buf(), false);
        assert_eq!(package.read("a", 5).unwrap(), b"12345");
        assert!(matches!(package.read("a", 4), Err(FsError::Other(_))));
        assert_eq!(package.read("b", 4), Err(FsError::NotFound));
    }

    #[test]
    fn the_files_of_a_skin_with_many_take_turns() {
        let tmp = tempfile::tempdir().unwrap();
        let package = SkinPackage::new(tmp.path().to_path_buf(), true);
        for n in 0..2 * WATCHED {
            assert_eq!(package.read(&n.to_string(), 1), Err(FsError::NotFound));
        }
        // Three looks get to each of them at least once.
        let looks = || (0..3).filter(|_| package.has_changed()).count();
        assert_eq!(looks(), 0);
        for changed in ["0", "399", ENTRY] {
            fs::write(tmp.path().join(changed), "").unwrap();
            assert!(looks() > 0, "{changed}");
            fs::remove_file(tmp.path().join(changed)).unwrap();
            assert_eq!(looks(), 0, "{changed}");
        }
    }

    #[test]
    fn nothing_behind_a_link_is_watched() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, victim) = (tmp.path().join("skin"), tmp.path().join("victim"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("x"), "1").unwrap();
        link_dir(&victim, &root.join("out"));
        let package = SkinPackage::new(root, true);
        assert!(package.read("out/x", 1).is_err());
        assert_eq!(package.seen.borrow()["out/x"].stamp, None);
        fs::write(victim.join("x"), "22").unwrap();
        assert!(!package.has_changed());
    }

    #[test]
    fn an_own_skin_writes_inside_its_folder_without_starting_anew() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("skin");
        fs::create_dir_all(root.join("lib")).unwrap();
        let package = SkinPackage::new(root.clone(), true);
        for path in ["a", "lib/a", "b"] {
            // One is written before anybody asked for it.
            if path != "b" {
                assert_eq!(package.read(path, 9), Err(FsError::NotFound));
            }
            package.write(path, b"1").unwrap();
            package.write(path, b"\xff\0").unwrap();
            assert_eq!(package.read(path, 9).unwrap(), b"\xff\0");
        }
        assert!(!package.has_changed());
        assert_eq!(package.write("none/a", b""), Err(FsError::NotFound));
        link_dir(&root.join("lib"), &root.join("in"));
        fs::write(tmp.path().join("outside"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../outside", root.join("file")).unwrap();
        #[cfg(unix)]
        assert!(package.write("file", b"").is_err());
        for path in [
            "in/a",
            "in",
            "lib",
            "..",
            "../outside",
            "lib/../a",
            "a:b",
            "",
        ] {
            assert!(package.write(path, b"").is_err(), "{path}");
        }
        assert_eq!(fs::read(tmp.path().join("outside")).unwrap(), b"x");
        assert_eq!(fs::read_dir(root.join("lib")).unwrap().count(), 1);
        // Another session's scripts write them too.
        for path in ["a", "b"] {
            fs::write(root.join(path), "another").unwrap();
            assert_eq!(package.read(path, 9).unwrap(), b"another");
            fs::write(root.join(path), "one more").unwrap();
        }
        assert!(!package.has_changed());
        // Windows finds the same file under both names.
        if cfg!(windows) {
            assert_eq!(package.read("state", 9), Err(FsError::NotFound));
            package.write("State", b"1").unwrap();
            assert!(!package.has_changed());
        }
        // In small letters this one is a name that nothing finds.
        fs::write(root.join("İ"), "1").unwrap();
        package.read("İ", 9).unwrap();
        assert!(!package.has_changed());
        fs::write(root.join("İ"), "by hand").unwrap();
        assert!(package.has_changed());
        package.write("İ", b"1").unwrap();
        assert!(!package.has_changed());
        assert_eq!(package.read("c", 9), Err(FsError::NotFound));
        fs::write(root.join("c"), "by hand").unwrap();
        assert!(package.has_changed());
    }
}
