//! A skin's package on disk, as its scripts read it.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use gamebar_core::host::FsError;
use gamebar_core::lua::Package;

use crate::fsx::resolve_inside;

/// The folder of one skin.
pub struct SkinPackage {
    root: PathBuf,
}

impl SkinPackage {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn read_file(&self, path: &str, most: usize) -> io::Result<Vec<u8>> {
        let file = resolve_inside(&self.root, Path::new(path))?;
        // Opening anything else could wait for a writer that never comes.
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("not a file"));
        }
        let mut bytes = Vec::new();
        File::open(file)?
            .take(most as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > most {
            return Err(io::Error::other("the file is too large"));
        }
        Ok(bytes)
    }
}

impl Package for SkinPackage {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.read_file(path, most).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => FsError::NotFound,
            _ => FsError::Other(e.to_string()),
        })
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
