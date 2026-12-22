//! One install's directory: its record, its lock and its version folders.
//!
//! Every install keeps `<user dir>/installs/<install id>/` to itself: `install.json` (the record),
//! `install.lock` (one writer at a time) and `bin/<version folder>/` (the binaries, never
//! overwritten). Nothing here ever looks outside the install's own directory.

pub mod folders;
pub mod lock;
pub(crate) mod private_dir;
pub mod record;

pub use folders::folder_name;
pub use lock::InstallLock;
pub use private_dir::{check_owner_only, ensure_owner_only};
pub use record::Record;
