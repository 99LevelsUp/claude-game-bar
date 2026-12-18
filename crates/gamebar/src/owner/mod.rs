//! Who a process runs as, and the owner-only security descriptors and the access lists read back
//! from files on Windows. The private folders ask.

pub mod windows;

/// The operating-system user a process runs as: the user SID's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserId(pub Vec<u8>);
