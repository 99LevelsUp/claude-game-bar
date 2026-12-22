//! Unpacking a verified package archive, a gzipped tarball, into a folder of the store.
//!
//! The archive keeps its files under `package/`; that prefix is stripped. Only plain files and
//! folders are taken. Anything else fails the whole tarball, and the caller discards the folder:
//! an entry outside `package/`, an absolute path, a `..` segment, a segment a file system reads as
//! more than a name (a drive or stream colon, a backslash, a Windows device name), a symbolic or
//! hard link, a device or a FIFO. Each file is created new, so nothing is written through anything
//! that was there before.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use flate2::read::GzDecoder;
use tar::{Archive, EntryType};

/// Unpacks the gzipped tarball `tgz` into `dest`, which must exist. Returns the number of files
/// written, or why the tarball was refused.
pub fn unpack(tgz: &[u8], dest: &Path) -> Result<usize, String> {
    let unreadable = |e: io::Error| format!("the tarball cannot be read ({e})");
    let mut archive = Archive::new(GzDecoder::new(tgz));
    let mut files = 0;
    for entry in archive.entries().map_err(unreadable)? {
        let mut entry = entry.map_err(unreadable)?;
        let raw = entry.path_bytes().into_owned();
        let kind = entry.header().entry_type();
        match kind {
            // Extended headers carry metadata of the entries around them, nothing to write.
            EntryType::XGlobalHeader | EntryType::XHeader => continue,
            EntryType::Regular | EntryType::Continuous | EntryType::Directory => {}
            _ => {
                return Err(format!(
                    "it holds a link or a special file ({})",
                    shown(&raw)
                ));
            }
        }
        let segments = package_path(&raw)?;
        if segments.is_empty() {
            continue; // `package/` itself
        }
        let target = segments.iter().fold(dest.to_path_buf(), |p, s| p.join(s));
        let written = |e: io::Error| format!("{} cannot be written ({e})", shown(&raw));
        if kind == EntryType::Directory {
            fs::create_dir_all(&target).map_err(written)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(written)?;
        }
        let mut file = File::create_new(&target).map_err(written)?;
        io::copy(&mut entry, &mut file).map_err(written)?;
        files += 1;
    }
    Ok(files)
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

/// An entry's path as a retry marker's reason may show it: printable and short.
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
