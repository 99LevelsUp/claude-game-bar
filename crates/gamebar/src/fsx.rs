//! Links and containment: what a path really names, checked at the moment it is used.
//!
//! For folders others can plant files in: a link there must not lead out of the folder.

use std::ffi::OsStr;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// Whether `meta`, taken without following links, is a link: a symbolic link, or on Windows any
/// reparse point (a junction too).
pub fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// The metadata of `dir` itself when it is a real directory; None when it is a link or no
/// directory.
pub fn real_dir(dir: &Path) -> io::Result<Option<Metadata>> {
    let meta = fs::symlink_metadata(dir)?;
    Ok((meta.is_dir() && !is_link(&meta)).then_some(meta))
}

/// The content of the file `path`, at most one byte over `most` of it, so that the caller can tell
/// that it is too large. Anything but a file is refused, without waiting: opening a pipe takes until
/// somebody opens its other end.
pub fn read_file(path: &Path, most: usize) -> io::Result<Vec<u8>> {
    let refused = || io::Error::other("not a file");
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    // Windows does not open a folder and says only that access is denied.
    #[cfg(windows)]
    if !fs::metadata(path)?.is_file() {
        return Err(refused());
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    file.take(most as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The real path of `relative` inside `root`, resolved now. Refuses a `relative` that is not made
/// of plain names alone (absolute, with `..`, or with a `:`, which on Windows names a drive or a
/// stream of a file and is refused everywhere, so a package works on every system or on none) and
/// any link between `root` and the file, wherever it leads. `root` itself may be reached
/// through a link.
pub fn resolve_inside(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    below(&root.canonicalize()?, relative)
}

/// [`resolve_inside`] for a `root` that is a real path already.
pub(crate) fn below(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    let mut path = root.to_owned();
    for part in relative.components() {
        path.push(plain_name(part)?);
        if is_link(&fs::symlink_metadata(&path)?) {
            return Err(refusal());
        }
    }
    let path = path.canonicalize()?;
    if path == root || !path.starts_with(root) {
        return Err(refusal());
    }
    Ok(path)
}

/// The name that `part` of a path is; what is no plain name, or has a `:`, is refused.
pub(crate) fn plain_name(part: Component<'_>) -> io::Result<&OsStr> {
    match part {
        Component::Normal(name) if !name.to_string_lossy().contains(':') => Ok(name),
        _ => Err(refusal()),
    }
}

pub(crate) fn refusal() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the path is not one of plain names inside its folder",
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Makes `link` a directory link to `target`: a symbolic link on Unix, a junction on Windows
    /// (which needs no privilege).
    pub(crate) fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        }
    }

    /// A folder `root` with the file `a/b.luau`, beside a file `x`.
    fn package() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("a").join("b.luau"), "return 1").unwrap();
        fs::write(tmp.path().join("x"), "outside").unwrap();
        (tmp, root)
    }

    fn refused(root: &Path, relative: &str) {
        let err = resolve_inside(root, Path::new(relative)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{relative}");
    }

    #[test]
    fn a_plain_path_inside_the_root_resolves() {
        let (_tmp, root) = package();
        let found = resolve_inside(&root, Path::new("a/b.luau")).unwrap();
        assert_eq!(fs::read_to_string(found).unwrap(), "return 1");
        let missing = resolve_inside(&root, Path::new("a/none.luau")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_path_that_is_not_plain_names_is_refused() {
        let (tmp, root) = package();
        refused(&root, "a/../../x");
        refused(&root, "a/../a/b.luau");
        refused(&root, "./a/b.luau");
        refused(&root, "");
        refused(&root, &tmp.path().join("x").to_string_lossy());
        // Elsewhere than on Windows these are names a file can have.
        #[cfg(not(windows))]
        for name in ["C:a", r"C:\Windows\win.ini"] {
            fs::write(root.join(name), "").unwrap();
        }
        refused(&root, "C:a");
        refused(&root, r"C:\Windows\win.ini");
        refused(&root, "a/b.luau:stream");
        #[cfg(windows)]
        refused(&root, r"\a\b.luau");
    }

    #[test]
    fn a_path_through_a_link_is_refused_even_when_it_stays_inside() {
        let (tmp, root) = package();
        link_dir(tmp.path(), &root.join("out"));
        link_dir(&root.join("a"), &root.join("in"));
        refused(&root, "out/x");
        refused(&root, "in/b.luau");
        assert!(real_dir(&root.join("in")).unwrap().is_none());
        assert!(real_dir(&root.join("a")).unwrap().is_some());
    }

    #[test]
    fn what_is_no_file_is_not_opened() {
        let (tmp, root) = package();
        assert_eq!(read_file(&tmp.path().join("x"), 7).unwrap(), b"outside");
        assert_eq!(read_file(&tmp.path().join("x"), 3).unwrap(), b"outs");
        let missing = read_file(&root.join("none"), 1).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert_eq!(read_file(&root, 1).unwrap_err().to_string(), "not a file");
        #[cfg(unix)]
        {
            let pipe = root.join("pipe");
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            assert!(made.unwrap().success());
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || tell.send(read_file(&pipe, 1).is_err()));
            let wait = std::time::Duration::from_secs(10);
            assert_eq!(told.recv_timeout(wait), Ok(true));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_refused() {
        let (tmp, root) = package();
        std::os::unix::fs::symlink(tmp.path().join("x"), root.join("a").join("l.luau")).unwrap();
        refused(&root, "a/l.luau");
    }
}
