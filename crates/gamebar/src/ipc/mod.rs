//! Owner-only local IPC between the tick and the resident daemon.
//!
//! Windows: a named pipe created first-instance, reject-remote and with an access list that grants
//! only the current user, built from individual rights. Linux: a Unix socket in the private
//! runtime directory. Both ends check that the process at the other end runs as the same
//! operating-system user before a payload is sent or an answer is used.
//!
//! The endpoint name derives from the install id and the runtime directory, so a test or a replay
//! with a redirected runtime directory never reaches the live daemon. The name is `gamebar-` and
//! 16 hex digits, which no 3.x name takes: a 3.x pipe is `gamebar-` and a 10-digit hash, and a 3.x
//! socket is `gamebar_daemon_<hash>.sock`, so a 4.0 tick never reaches a 3.x Node daemon.
//!
//! Messages are framed as a 4-byte little-endian length followed by that many bytes. Every read
//! and write takes a deadline, so a peer that accepts and then stalls cannot hold the caller. A
//! connection held open ([`MessageReader`]) waits for the next message with no deadline of its
//! own and gives each message one once its length has arrived; [`Conn::try_clone`] lets one
//! thread read it while another writes.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;
#[cfg(unix)]
pub use unix::ensure_private_dir;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
use windows as imp;

/// The prefix of every 4.0 endpoint name.
pub const ENDPOINT_PREFIX: &str = "gamebar-";

/// The largest message either end accepts.
pub const MAX_MESSAGE: usize = 1 << 20;

/// The endpoint's name: the prefix and the first 16 hex digits of SHA-256 over the install id, a
/// NUL byte and the normalised runtime directory.
pub fn endpoint_name(install_id: &str, runtime_dir: &Path) -> String {
    let mut h = Sha256::new();
    h.update(install_id.as_bytes());
    h.update([0u8]);
    h.update(normalize_dir(runtime_dir).as_bytes());
    let digest = h.finalize();
    let hex = gamebar_core::js::hex_lower(&digest[..8]);
    format!("{ENDPOINT_PREFIX}{hex}")
}

/// The address a client connects to: a pipe path on Windows, a socket file elsewhere.
pub fn endpoint_path(install_id: &str, runtime_dir: &Path) -> PathBuf {
    let name = endpoint_name(install_id, runtime_dir);
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\{name}"))
    } else {
        runtime_dir.join(format!("{name}.sock"))
    }
}

/// A file kept next to the endpoint: `<endpoint name>.<ext>` in the runtime directory (the
/// daemon's pid, the start claim, the note that another user holds the endpoint).
pub fn endpoint_file(install_id: &str, runtime_dir: &Path, ext: &str) -> PathBuf {
    runtime_dir.join(format!("{}.{ext}", endpoint_name(install_id, runtime_dir)))
}

/// The file a daemon writes its pid into, next to its endpoint.
pub fn pid_file(runtime_dir: &Path, install_id: &str) -> PathBuf {
    endpoint_file(install_id, runtime_dir, "pid")
}

/// Writes this process's pid into the pid file of this install and runtime directory.
pub fn write_pid(runtime_dir: &Path, install_id: &str) -> io::Result<()> {
    crate::assets::write_atomic(
        &pid_file(runtime_dir, install_id),
        &std::process::id().to_string(),
    )
}

/// Makes the runtime directory when it is missing: owner-only on Unix (`ensure_private_dir`), a
/// plain directory on Windows.
pub fn ensure_runtime_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        ensure_private_dir(dir)
    }
    #[cfg(windows)]
    {
        std::fs::create_dir_all(dir)
    }
}

/// One spelling per directory: separators unified, case folded on Windows (paths there are case
/// insensitive), trailing separators removed.
fn normalize_dir(dir: &Path) -> String {
    let raw = dir.to_string_lossy();
    let mut s = if cfg!(windows) {
        raw.replace('\\', "/").to_lowercase()
    } else {
        raw.into_owned()
    };
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s
}

/// The operating-system user a process runs as: the user SID's bytes on Windows, the uid's bytes
/// elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserId(pub Vec<u8>);

/// The user this process runs as.
pub fn current_user() -> io::Result<UserId> {
    imp::current_user()
}

/// Accepts the peer only when it runs as `own`. An unknown identity (empty) never matches.
pub fn check_peer(own: &UserId, peer: &UserId) -> io::Result<()> {
    if !own.0.is_empty() && own == peer {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the process at the other end runs as another user",
        ))
    }
}

/// What tells a file or directory from another put in its place under the same name: the device
/// and inode on Unix, the volume serial number and file index on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileKey(u64, u64);

/// The [`FileKey`] of `path`; on Unix that of a link itself, not of what it points at.
pub fn file_key(path: &Path) -> io::Result<FileKey> {
    imp::file_key(path)
}

/// Whether what a server stands on is still the one it bound: its socket file on Unix, its
/// runtime directory on Windows (the pipe is not a file in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    Same,
    Gone,
    /// Another socket file or directory now has its name.
    Replaced,
}

/// The daemon's end: holds the endpoint for as long as it lives.
pub struct Server(imp::Server);

impl Server {
    /// Takes the endpoint for this install and runtime directory. Fails with
    /// [`io::ErrorKind::AddrInUse`] when another daemon already holds it.
    pub fn bind(install_id: &str, runtime_dir: &Path) -> io::Result<Server> {
        Server::bind_expecting(install_id, runtime_dir, current_user()?)
    }

    /// [`Server::bind`], accepting only clients that run as `peer`. Tests use it to drive the
    /// refusal of another user's client, since no second user exists on a test machine.
    #[doc(hidden)]
    pub fn bind_expecting(
        install_id: &str,
        runtime_dir: &Path,
        peer: UserId,
    ) -> io::Result<Server> {
        imp::Server::bind(&endpoint_name(install_id, runtime_dir), runtime_dir, peer).map(Server)
    }

    /// Waits up to `timeout` (forever with `None`) for a client. `Ok(None)` when the time ran
    /// out; [`io::ErrorKind::PermissionDenied`] when a client of another user connected (its
    /// connection is already closed).
    pub fn accept(&mut self, timeout: Option<Duration>) -> io::Result<Option<Conn>> {
        Ok(self.0.accept(timeout)?.map(Conn))
    }

    /// Whether what this server stands on is still the one it bound. A read that fails counts as
    /// gone on Unix, as a stat of the socket file always has; elsewhere only a missing directory
    /// does, since a read can fail for a moment while the directory is in use.
    pub fn footing(&self) -> Footing {
        let (path, bound) = self.0.anchor();
        match file_key(path) {
            Ok(now) if now != bound => Footing::Replaced,
            Ok(_) => Footing::Same,
            Err(e) if cfg!(unix) || e.kind() == io::ErrorKind::NotFound => Footing::Gone,
            Err(_) => Footing::Same,
        }
    }

    /// The pipe's owner and access list, read back from the pipe itself.
    #[cfg(windows)]
    pub fn access(&self) -> io::Result<windows::Access> {
        self.0.access()
    }
}

/// Connects to the daemon of this install and runtime directory and checks that it runs as this
/// user. [`io::ErrorKind::NotFound`] when no daemon listens, [`io::ErrorKind::PermissionDenied`]
/// when the endpoint belongs to another user, [`io::ErrorKind::TimedOut`] when the deadline
/// passed while every pipe instance was busy.
pub fn connect(install_id: &str, runtime_dir: &Path, deadline: Instant) -> io::Result<Conn> {
    connect_expecting(install_id, runtime_dir, deadline, &current_user()?)
}

/// [`connect`], accepting only a daemon that runs as `peer`. Tests use it to drive the refusal of
/// another user's daemon, since no second user exists on a test machine.
#[doc(hidden)]
pub fn connect_expecting(
    install_id: &str,
    runtime_dir: &Path,
    deadline: Instant,
    peer: &UserId,
) -> io::Result<Conn> {
    imp::connect(
        &endpoint_name(install_id, runtime_dir),
        runtime_dir,
        deadline,
        peer,
    )
    .map(Conn)
}

/// Connects to the daemon of this install and runtime directory, sends `msg` and reads the
/// answer, all before `deadline`. The errors are those of [`connect`], [`Conn::send`] and
/// [`Conn::recv`], unchanged.
pub fn exchange(
    install_id: &str,
    runtime_dir: &Path,
    msg: &[u8],
    deadline: Instant,
) -> io::Result<Vec<u8>> {
    let mut conn = connect(install_id, runtime_dir, deadline)?;
    conn.send(msg, deadline)?;
    conn.recv(deadline)
}

/// `msg` as it goes over the endpoint: its 4-byte little-endian length, then the message.
fn framed(msg: &[u8]) -> io::Result<Vec<u8>> {
    if msg.len() > MAX_MESSAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message too large",
        ));
    }
    let len = u32::try_from(msg.len()).expect("bounded by MAX_MESSAGE");
    let mut out = Vec::with_capacity(4 + msg.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(msg);
    Ok(out)
}

/// Whether the endpoint of this install and runtime directory is held by a user other than `own`,
/// for a daemon whose bind failed. A connect that is refused because the other end runs as
/// another user (or, on Windows, because the pipe's access list keeps `own` out) says so; on Unix
/// a lock or socket file owned by another uid says so too. A daemon of `own` holding it, no
/// endpoint at all, or a busy one is not.
pub fn held_by_other_user(install_id: &str, runtime_dir: &Path, own: &UserId) -> bool {
    let deadline = Instant::now() + Duration::from_millis(500);
    if let Err(e) = connect_expecting(install_id, runtime_dir, deadline, own)
        && e.kind() == io::ErrorKind::PermissionDenied
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let name = endpoint_name(install_id, runtime_dir);
        for ext in ["lock", "sock"] {
            if let Ok(meta) = std::fs::symlink_metadata(runtime_dir.join(format!("{name}.{ext}")))
                && own.0 != meta.uid().to_le_bytes()
            {
                return true;
            }
        }
    }
    false
}

/// One connection, at either end.
pub struct Conn(imp::Conn);

impl Conn {
    /// A second handle on the same connection, for a thread that writes while this one reads.
    pub fn try_clone(&self) -> io::Result<Conn> {
        self.0.try_clone().map(Conn)
    }

    /// Sends one message, or fails with [`io::ErrorKind::TimedOut`] at the deadline. The length
    /// and the body go out in one write, so a reader never wakes for a length alone.
    pub fn send(&mut self, msg: &[u8], deadline: Instant) -> io::Result<()> {
        self.0.write_all(&framed(msg)?, deadline)
    }

    /// Writes `bytes` as they are, unframed. Tests use it to send what no well-behaved peer sends.
    #[doc(hidden)]
    pub fn write_raw(&mut self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        self.0.write_all(bytes, deadline)
    }

    /// Receives one message, or fails with [`io::ErrorKind::TimedOut`] at the deadline.
    pub fn recv(&mut self, deadline: Instant) -> io::Result<Vec<u8>> {
        let mut len = [0u8; 4];
        self.read_exact(&mut len, deadline)?;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_MESSAGE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "message too large",
            ));
        }
        let mut body = vec![0u8; len];
        self.read_exact(&mut body, deadline)?;
        Ok(body)
    }

    fn read_exact(&mut self, mut buf: &mut [u8], deadline: Instant) -> io::Result<()> {
        while !buf.is_empty() {
            let n = self.0.read(buf, deadline)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf = &mut buf[n..];
        }
        Ok(())
    }
}

/// Reads the messages of a connection held open. Between messages it waits as long as the peer
/// stays, waking at the caller's times so the caller can look at its own state; the length bytes
/// that have arrived when it wakes are kept for the next call. Once a message's whole length has
/// arrived, its body must arrive within the time given, so a timeout never cuts a message off and
/// a peer that stalls inside one is dropped.
pub struct MessageReader {
    conn: Conn,
    len: [u8; 4],
    have: usize,
}

impl MessageReader {
    pub fn new(conn: Conn) -> MessageReader {
        MessageReader {
            conn,
            len: [0; 4],
            have: 0,
        }
    }

    /// The next message; `Ok(None)` when its length has not wholly arrived by `wake`. The body
    /// gets `body_within` from the moment the length is complete. A message longer than
    /// [`MAX_MESSAGE`] is [`io::ErrorKind::InvalidData`]; a peer gone is
    /// [`io::ErrorKind::UnexpectedEof`].
    pub fn next(&mut self, wake: Instant, body_within: Duration) -> io::Result<Option<Vec<u8>>> {
        while self.have < self.len.len() {
            match self.conn.0.read(&mut self.len[self.have..], wake) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.have += n,
                Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        let len = u32::from_le_bytes(self.len) as usize;
        self.have = 0;
        if len > MAX_MESSAGE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "message too large",
            ));
        }
        let mut body = vec![0u8; len];
        self.conn
            .read_exact(&mut body, Instant::now() + body_within)?;
        Ok(Some(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_name_has_prefix_and_fixed_length() {
        let n = endpoint_name("abc", Path::new("/tmp/x"));
        assert!(n.starts_with("gamebar-"));
        assert_eq!(n.len(), "gamebar-".len() + 16);
        assert!(n["gamebar-".len()..].bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn endpoint_name_depends_on_install_id_and_runtime_dir() {
        let a = endpoint_name("one", Path::new("/run/a"));
        assert_ne!(a, endpoint_name("two", Path::new("/run/a")));
        assert_ne!(a, endpoint_name("one", Path::new("/run/b")));
        assert_eq!(a, endpoint_name("one", Path::new("/run/a/")));
    }

    #[cfg(windows)]
    #[test]
    fn endpoint_name_ignores_case_and_separators_on_windows() {
        assert_eq!(
            endpoint_name("id", Path::new(r"C:\Users\X\AppData\Local\Temp")),
            endpoint_name("id", Path::new("c:/users/x/appdata/local/temp/"))
        );
    }

    #[test]
    fn a_message_is_framed_in_one_buffer() {
        assert_eq!(framed(b"abc").unwrap(), b"\x03\0\0\0abc");
        assert_eq!(framed(b"").unwrap(), b"\0\0\0\0");
        let err = framed(&vec![0; MAX_MESSAGE + 1]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn check_peer_accepts_only_the_same_user() {
        let own = UserId(vec![1, 2, 3]);
        assert!(check_peer(&own, &UserId(vec![1, 2, 3])).is_ok());
        let err = check_peer(&own, &UserId(vec![1, 2, 4])).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(check_peer(&UserId(vec![]), &UserId(vec![])).is_err());
    }
}
