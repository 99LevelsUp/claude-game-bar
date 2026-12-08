//! Linux (and other Unix): a Unix socket in the private runtime directory.
//!
//! The directory must be a real directory owned by this user with no group or other access; the
//! socket file is made 0600. One daemon per endpoint is enforced by an exclusive lock on a lock
//! file held for the daemon's life, and a socket file left by a dead daemon is removed only after
//! a connect to it is refused. Both ends check the peer's uid from the kernel's peer credentials.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{UserId, check_peer};

fn uid_bytes(uid: u32) -> UserId {
    UserId(uid.to_le_bytes().to_vec())
}

pub fn current_user() -> io::Result<UserId> {
    // SAFETY: geteuid cannot fail.
    Ok(uid_bytes(unsafe { libc::geteuid() }))
}

/// The uid of the process at the other end of a connected socket, from the kernel.
#[cfg(target_os = "linux")]
pub fn peer_user(stream: &UnixStream) -> io::Result<UserId> {
    // SAFETY: an all-zero ucred is valid; getsockopt fills it.
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` describe a buffer of the right size.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid_bytes(cred.uid))
}

/// The uid of the process at the other end of a connected socket, from the kernel.
#[cfg(not(target_os = "linux"))]
pub fn peer_user(stream: &UnixStream) -> io::Result<UserId> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: plain call with two out parameters.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(uid_bytes(uid))
}

/// Creates the runtime directory (0700) when it is missing, then accepts it only when it is a
/// real directory of this user that no one else can enter.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let meta = fs::symlink_metadata(dir)?;
    // SAFETY: geteuid cannot fail.
    let euid = unsafe { libc::geteuid() };
    if !meta.file_type().is_dir() || meta.uid() != euid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the runtime directory is not a private directory of this user",
        ));
    }
    Ok(())
}

pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    _lock: File,
}

impl Server {
    pub fn bind(name: &str, runtime_dir: &Path) -> io::Result<Server> {
        ensure_private_dir(runtime_dir)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(runtime_dir.join(format!("{name}.lock")))?;
        // SAFETY: plain call on an open descriptor.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = io::Error::last_os_error();
            return Err(if e.kind() == io::ErrorKind::WouldBlock {
                io::Error::new(io::ErrorKind::AddrInUse, "another daemon holds the socket")
            } else {
                e
            });
        }
        let path = runtime_dir.join(format!("{name}.sock"));
        if fs::symlink_metadata(&path).is_ok() {
            // Something answers there although the lock was free: leave it alone.
            if UnixStream::connect(&path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "a process already listens on the socket",
                ));
            }
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Server {
            listener,
            path,
            _lock: lock,
        })
    }

    pub fn accept(&mut self, timeout: Option<Duration>) -> io::Result<Option<Conn>> {
        let ms = timeout.map_or(-1, |t| i32::try_from(t.as_millis()).unwrap_or(i32::MAX));
        let mut fds = libc::pollfd {
            fd: self.listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        let rc = unsafe { libc::poll(&mut fds, 1, ms) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if rc == 0 {
            return Ok(None);
        }
        let stream = match self.listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        stream.set_nonblocking(false)?;
        let own = current_user()?;
        peer_user(&stream)
            .and_then(|peer| check_peer(&own, &peer))
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "a client of another user was refused",
                )
            })?;
        Ok(Some(Conn { stream }))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn connect(name: &str, runtime_dir: &Path, deadline: Instant) -> io::Result<Conn> {
    let path = runtime_dir.join(format!("{name}.sock"));
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        // No socket, or a socket nobody listens on: no daemon.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(io::ErrorKind::NotFound.into());
        }
        Err(e) => return Err(e),
    };
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let own = current_user()?;
    peer_user(&stream)
        .and_then(|peer| check_peer(&own, &peer))
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the daemon runs as another user",
            )
        })?;
    Ok(Conn { stream })
}

pub struct Conn {
    stream: UnixStream,
}

fn left(deadline: Instant) -> io::Result<Duration> {
    let d = deadline.saturating_duration_since(Instant::now());
    if d.is_zero() {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Ok(d)
    }
}

fn timed_out(e: io::Error) -> io::Error {
    if matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ) {
        io::ErrorKind::TimedOut.into()
    } else {
        e
    }
}

impl Conn {
    pub fn read(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(left(deadline)?))?;
        self.stream.read(buf).map_err(timed_out)
    }

    pub fn write_all(&mut self, buf: &[u8], deadline: Instant) -> io::Result<()> {
        self.stream.set_write_timeout(Some(left(deadline)?))?;
        self.stream.write_all(buf).map_err(timed_out)
    }
}
