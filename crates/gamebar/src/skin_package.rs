//! A skin's package on disk, as its scripts read it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gamebar_core::host::FsError;
use gamebar_core::lua::{ENTRY, Package};

use crate::fsx::{read_file, resolve_inside};
use crate::host::fs_error;
use crate::skins::folder::MANIFEST;

/// When a file was last written and how large it is; None when there is none.
type Stamp = Option<(SystemTime, u64)>;

/// The folder of one skin.
pub struct SkinPackage {
    root: PathBuf,
    /// The files that were asked for, as they were then.
    seen: RefCell<BTreeMap<PathBuf, Stamp>>,
}

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl SkinPackage {
    pub fn new(root: PathBuf) -> Self {
        let package = Self {
            root,
            seen: RefCell::default(),
        };
        // Whatever becomes of the skin, these two decide what it is.
        package.note(MANIFEST);
        package.note(ENTRY);
        package
    }

    fn note(&self, path: &str) {
        let path = self.root.join(path);
        let now = stamp(&path);
        self.seen.borrow_mut().entry(path).or_insert(now);
    }

    /// Whether a file that the skin asked for is another one now.
    pub fn has_changed(&self) -> bool {
        let seen = self.seen.borrow();
        seen.iter().any(|(path, before)| stamp(path) != *before)
    }

    fn read_file(&self, path: &str, most: usize) -> io::Result<Vec<u8>> {
        let bytes = read_file(&resolve_inside(&self.root, Path::new(path))?, most)?;
        if bytes.len() > most {
            return Err(io::Error::other("the file is too large"));
        }
        Ok(bytes)
    }
}

impl Package for SkinPackage {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.note(path);
        self.read_file(path, most).map_err(fs_error)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::rc::Rc;

    use gamebar_core::lua::{Entry, Script, Vars};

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
        Script::load(Rc::new(SkinPackage::new(root)), Vars::default()).map_err(|e| e.message)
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

    #[test]
    fn a_folder_and_a_file_past_the_limit_are_refused() {
        let error = load("read('lib')").err().unwrap();
        assert_eq!(error, "skin.luau:1: lib: not a file");
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("a"), "12345").unwrap();
        let package = SkinPackage::new(tmp.path().to_path_buf());
        assert_eq!(package.read("a", 5).unwrap(), b"12345");
        assert!(matches!(package.read("a", 4), Err(FsError::Other(_))));
        assert_eq!(package.read("b", 4), Err(FsError::NotFound));
    }
}
