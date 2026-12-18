//! One install's directory: its record, its lock and its version folders.
//!
//! Every install keeps `<user dir>/installs/<install id>/` to itself: `install.json` (the record),
//! `install.lock` (one writer at a time) and `bin/<version folder>/` (the binaries, never
//! overwritten). Moving to a new version is one settings write between two record writes, all
//! under the lock; nothing here ever looks outside the install's own directory.

pub mod folders;
pub mod lock;
pub(crate) mod private_dir;
pub mod record;

pub use folders::{collect_garbage, folder_name, touch_stamp};
pub use lock::InstallLock;
pub use private_dir::{check_owner_only, ensure_owner_only};
pub use record::{Record, Switched, Wiring, collect, reconcile, switch};
