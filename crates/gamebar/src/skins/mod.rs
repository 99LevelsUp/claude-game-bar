//! The skins of a user: a folder each in `skins` of the user directory, and what each keeps in
//! `skin-data`, where updates and removals do not reach it.

pub mod dev;
pub mod download;
pub mod folder;
pub mod preview;
pub mod source;
pub mod store;
pub mod unpack;
pub mod update;

use std::path::{Path, PathBuf};

/// Where the skin `name`, which has to be a valid name, keeps its variables.
pub fn data_folder(user_dir: &Path, name: &str) -> PathBuf {
    user_dir.join("skin-data").join(name)
}
