//! Unpacking a verified package, a gzipped tarball.
//!
//! The archive keeps its files under `package/`; that prefix is stripped. Only plain files and
//! folders are taken. Anything else fails the whole tarball, and the caller discards the folder:
//! an entry outside `package/`, an absolute path, a `..` segment, a segment a file system reads as
//! more than a name (a drive or stream colon, a backslash, a Windows device name), a symbolic or
//! hard link, a device or a FIFO. Each file is created new, so nothing is written through anything
//! that was there before.
//!
//! How much there is in it is counted while it is read, for what an archive says of itself need not
//! be so.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use flate2::read::GzDecoder;
use tar::{Archive, EntryType, PaxExtensions};

/// The largest package that is measured to its end. What is over it is never installed.
const MEASURED: Size = Size {
    bytes: 8 << 30,
    files: 1_000_000,
};
/// The most folders that are only in the paths of the files, so that measuring did not count them.
const UNLISTED: usize = 10_000;
/// The largest header with a long name or other facts of an entry; it is held in memory.
const HEADER: u64 = 64 * 1024;

/// What a package takes: the bytes of its files, and how many files and folders it has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub files: u64,
}

impl Size {
    /// Whether it is no more than `most`.
    pub fn is_within(self, most: Size) -> bool {
        self.bytes <= most.bytes && self.files <= most.files
    }

    /// Counts one more entry, whose content goes to `out`.
    fn add(&mut self, entry: &mut impl Read, out: &mut impl Write, most: Size) -> Result<(), Stop> {
        self.files += 1;
        // The bytes before it are within the most.
        let left = most.bytes - self.bytes;
        self.bytes += io::copy(&mut entry.take(left + 1), out)?;
        if self.is_within(most) {
            Ok(())
        } else {
            Err(Stop::Large)
        }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mib = self.bytes.div_ceil(1 << 20);
        write!(f, "{mib} MiB in {} files and folders", self.files)
    }
}

enum Stop {
    Io(io::Error),
    Large,
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Stop {
        Stop::Io(e)
    }
}

fn unreadable(e: io::Error) -> String {
    format!("the tarball cannot be read ({e})")
}

/// Whether the facts in `pax` say how long the next entry is. This pass does not read them and the
/// other one goes by them, so an archive with one could show the two different entries.
fn has_size(pax: &[u8]) -> bool {
    let is_size = |fact: io::Result<tar::PaxExtension>| {
        fact.map_or(true, |fact| fact.key_bytes().eq_ignore_ascii_case(b"size"))
    };
    PaxExtensions::new(pax).any(is_size)
}

/// The size of the gzipped tarball `tgz`, without writing or holding any of it.
pub fn measure(tgz: &[u8]) -> Result<Size, String> {
    let mut archive = Archive::new(GzDecoder::new(tgz));
    let mut size = Size::default();
    // Raw: entries that only describe the next one come as they are, and are not read into memory.
    for entry in archive.entries().map_err(unreadable)?.raw(true) {
        let mut entry = entry.map_err(unreadable)?;
        let kind = entry.header().entry_type();
        match kind {
            EntryType::Regular | EntryType::Directory => {}
            EntryType::GNULongName
            | EntryType::GNULongLink
            | EntryType::XHeader
            | EntryType::XGlobalHeader => {
                if entry.size() > HEADER {
                    return Err("it holds a header that is too large".into());
                }
                let mut facts = Vec::new();
                entry.read_to_end(&mut facts).map_err(unreadable)?;
                if kind == EntryType::XHeader && has_size(&facts) {
                    return Err("it holds a header that cannot be relied on".into());
                }
            }
            _ => return Err(special(&entry.path_bytes())),
        }
        match size.add(&mut entry, &mut io::sink(), MEASURED) {
            Ok(()) => {}
            Err(Stop::Io(e)) => return Err(unreadable(e)),
            Err(Stop::Large) => return Err("it is far too large".into()),
        }
    }
    Ok(size)
}

fn special(path: &[u8]) -> String {
    format!("it holds a link or a special file ({})", shown(path))
}

/// Unpacks the gzipped tarball `tgz`, which [`measure`] went through, into `dest`, which must exist.
/// Returns its size, with the folders that only the paths in it name, or why it was refused; it stops
/// as soon as there is more in it than `most` and [`UNLISTED`].
pub fn unpack(tgz: &[u8], dest: &Path, most: Size) -> Result<Size, String> {
    let mut archive = Archive::new(GzDecoder::new(tgz));
    let mut size = Size::default();
    let mut unlisted = BTreeSet::new();
    for entry in archive.entries().map_err(unreadable)? {
        let mut entry = entry.map_err(unreadable)?;
        let raw = entry.path_bytes().into_owned();
        let kind = entry.header().entry_type();
        match kind {
            // Extended headers carry metadata of the entries around them, nothing to write.
            EntryType::XGlobalHeader | EntryType::XHeader => continue,
            EntryType::Regular | EntryType::Directory => {}
            _ => return Err(special(&raw)),
        }
        let segments = package_path(&raw)?;
        if segments.is_empty() && kind == EntryType::Directory {
            continue; // `package/` itself
        }
        let mut write = || -> Result<(), Stop> {
            let mut target = dest.to_path_buf();
            let (last, folders) = segments.split_last().unwrap_or((&"", &[]));
            for folder in folders {
                target.push(folder);
                if !target.is_dir() {
                    if unlisted.len() >= UNLISTED {
                        return Err(Stop::Large);
                    }
                    fs::create_dir(&target)?;
                    unlisted.insert(target.clone());
                }
            }
            target.push(last);
            if kind == EntryType::Directory {
                // It can come after what is in it.
                unlisted.remove(&target);
                if !target.is_dir() {
                    fs::create_dir(&target)?;
                }
                return size.add(&mut io::empty(), &mut io::sink(), most);
            }
            size.add(&mut entry, &mut File::create_new(&target)?, most)
        };
        write().map_err(|stop| match stop {
            Stop::Io(e) => format!("{} cannot be written ({e})", shown(&raw)),
            Stop::Large => "there is more in it than was said".into(),
        })?;
    }
    size.files += unlisted.len() as u64;
    Ok(size)
}

/// The segments of an entry's path below `package/`, or why the path is refused.
fn package_path(raw: &[u8]) -> Result<Vec<&str>, String> {
    let refuse = || format!("it holds a path outside its folder ({})", shown(raw));
    let path = std::str::from_utf8(raw).map_err(|_| refuse())?;
    if path.starts_with('/') {
        return Err(refuse());
    }
    let mut segments = path.split('/').filter(|s| !s.is_empty() && *s != ".");
    if segments.next() != Some("package") {
        return Err(refuse());
    }
    let rest: Vec<&str> = segments.collect();
    if rest.iter().all(|s| plain_segment(s)) {
        Ok(rest)
    } else {
        Err(refuse())
    }
}

/// Is `s` a name every file system reads as just a name inside its folder?
fn plain_segment(s: &str) -> bool {
    if s == ".." || s.chars().any(|c| c == '\\' || c == ':' || c.is_control()) {
        return false;
    }
    let stem = s.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    // COM and LPT take one digit, and the superscript digits count as digits there.
    let numbered = |c: char| matches!(c, '1'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}');
    let mut chars = upper.chars();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (matches!(upper.get(..3), Some("COM" | "LPT"))
            && upper.chars().count() == 4
            && chars.nth(3).is_some_and(numbered));
    !device
}

/// An entry's path as a message may show it: printable and short.
fn shown(raw: &[u8]) -> String {
    let text: String = String::from_utf8_lossy(raw)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().count() > 80 {
        format!("{}...", text.chars().take(80).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_paths_below_package_are_taken() {
        assert_eq!(package_path(b"package/a/b.png").unwrap(), ["a", "b.png"]);
        assert_eq!(package_path(b"./package//a").unwrap(), ["a"]);
        assert!(package_path(b"package/").unwrap().is_empty());
        for bad in [
            &b"/etc/passwd"[..],
            b"other/a",
            b"a",
            b"package/../x",
            b"package/a/../../x",
            b"package/C:/x",
            b"package/C:x",
            b"package/a\\..\\..\\x",
            b"package/x:stream",
            b"package/NUL",
            b"package/con.txt",
            b"package/com1",
            "package/COM\u{00B9}".as_bytes(),
            "package/lpt\u{00B2}.txt".as_bytes(),
            b"package/a\x00b",
            b"package/\xff",
        ] {
            assert!(package_path(bad).is_err(), "{}", shown(bad));
        }
        // Names that only look like devices are names.
        assert!(package_path(b"package/console.txt").is_ok());
        assert!(package_path(b"package/com10").is_ok());
    }
}
