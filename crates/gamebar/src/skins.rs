//! The user's skins: a folder each in `skins` of the user directory, and what each keeps in
//! `skin-data`, where updates and removals do not reach it.

use std::path::{Path, PathBuf};

use gamebar_core::lua::ENTRY;

/// The longest name of a skin.
const LONGEST: usize = 64;

/// Whether `name` can be a skin's: small letters, digits and hyphens, the first one no hyphen. Only
/// such a name becomes a part of a path.
pub fn is_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= LONGEST
        && name.starts_with(is_plain)
        && name.chars().all(|c| is_plain(c) || c == '-')
}

/// The folder of the skin `name`; the error says why there is none.
pub fn folder(user_dir: &Path, name: &str) -> Result<PathBuf, String> {
    if !is_name(name) {
        // As much of it as can be a name.
        let start: String = name.chars().take(LONGEST).collect();
        return Err(format!("{start:?} is not the name of a skin"));
    }
    let folder = user_dir.join("skins").join(name);
    if folder.join(ENTRY).is_file() {
        Ok(folder)
    } else {
        Err(format!("there is no skin {name:?}"))
    }
}

/// Where the skin `name`, which has to be a valid name, keeps its variables.
pub fn data_folder(user_dir: &Path, name: &str) -> PathBuf {
    user_dir.join("skin-data").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_name_becomes_a_path() {
        let longest = "a".repeat(LONGEST);
        for name in ["doom", "0", "my-skin-2", &longest] {
            assert!(is_name(name), "{name}");
        }
        let longer = "a".repeat(LONGEST + 1);
        let odd = [
            "", "-a", "Doom", "../x", "a/b", "a\\b", "a.b", "a@1", "c:", "é", "a\n", &longer,
        ];
        for name in odd {
            assert!(!is_name(name), "{name}");
            let why = folder(Path::new("."), name).unwrap_err();
            assert!(why.ends_with("is not the name of a skin"), "{why}");
        }
    }
}
