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

use super::{FileKey, UserId, check_peer};

/// The device and inode of `path` itself.
pub fn file_key(path: &Path) -> io::Result<FileKey> {
    let meta = fs::symlink_metadata(path)?;
    Ok(FileKey(meta.dev(), meta.ino()))
}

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
    /// The socket file as bound.
    key: FileKey,
    /// The user a client must run as.
    peer: UserId,
    _lock: File,
}

impl Server {
    pub fn bind(name: &str, runtime_dir: &Path, peer: UserId) -> io::Result<Server> {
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
        // The file's own identity: an fstat of the listener would give the socket's, not the
        // file's. Without it a replaced socket could not be told apart, so the bind fails.
        let key = file_key(&path)?;
        Ok(Server {
            listener,
            path,
            key,
            peer,
            _lock: lock,
        })
    }

    /// The socket file and its identity as bound.
    pub fn anchor(&self) -> (&Path, FileKey) {
        (&self.path, self.key)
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
        peer_user(&stream)
            .and_then(|peer| check_peer(&self.peer, &peer))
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
    /// Removes the socket file, unless another server's file has taken its name since the bind.
    fn drop(&mut self) {
        if file_key(&self.path).is_ok_and(|now| now == self.key) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn connect(
    name: &str,
    runtime_dir: &Path,
    deadline: Instant,
    expected: &UserId,
) -> io::Result<Conn> {
    let path = runtime_dir.join(format!("{name}.sock"));
    let stream = match connect_by(&path, deadline) {
        Ok(s) => s,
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
    peer_user(&stream)
        .and_then(|peer| check_peer(expected, &peer))
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the daemon runs as another user",
            )
        })?;
    Ok(Conn { stream })
}

/// How long to wait before trying again when the daemon's listen backlog is full.
const BACKLOG_RETRY: Duration = Duration::from_millis(5);

/// Connects without blocking past `deadline`. A blocking connect to a daemon that has stopped
/// accepting waits for as long as its listen backlog stays full; a Unix socket's non-blocking
/// connect instead fails at once with `EAGAIN` and is tried again on a new socket until the
/// deadline, or completes later (`EINPROGRESS`) and is waited for with `poll`.
fn connect_by(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    let bytes = path.as_os_str().as_bytes();
    // SAFETY: an all-zero sockaddr_un is valid; the family and path are set below.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the socket path is too long",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *src as libc::c_char;
    }
    let addr_len = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    loop {
        // SAFETY: plain call; the descriptor is owned below.
        let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a new descriptor nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        set_flags(&fd, true)?;
        // SAFETY: `addr` is a valid sockaddr_un of `addr_len` bytes.
        let rc = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_un).cast(),
                addr_len,
            )
        };
        if rc == 0 {
            set_flags(&fd, false)?;
            return Ok(UnixStream::from(fd));
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EAGAIN) => {
                let left = left(deadline)?;
                std::thread::sleep(left.min(BACKLOG_RETRY));
            }
            Some(libc::EINPROGRESS) => {
                wait_writable(&fd, deadline)?;
                set_flags(&fd, false)?;
                return Ok(UnixStream::from(fd));
            }
            _ => return Err(e),
        }
    }
}

/// Close-on-exec always; non-blocking while connecting.
fn set_flags(fd: &impl AsRawFd, nonblocking: bool) -> io::Result<()> {
    let raw = fd.as_raw_fd();
    // SAFETY: plain fcntl calls on an open descriptor.
    unsafe {
        if libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) != 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = libc::fcntl(raw, libc::F_GETFL);
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = if nonblocking {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };
        if libc::fcntl(raw, libc::F_SETFL, flags) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Waits for a pending connect to finish before `deadline` and returns its result.
fn wait_writable(fd: &impl AsRawFd, deadline: Instant) -> io::Result<()> {
    let raw = fd.as_raw_fd();
    loop {
        let ms = i32::try_from(left(deadline)?.as_millis()).unwrap_or(i32::MAX);
        let mut fds = libc::pollfd {
            fd: raw,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        let rc = unsafe { libc::poll(&mut fds, 1, ms.max(1)) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if rc == 0 {
            continue;
        }
        let mut err: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: `err` and `len` describe a buffer of the right size.
        let rc = unsafe {
            libc::getsockopt(
                raw,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut err as *mut libc::c_int).cast(),
                &mut len,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        return if err == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(err))
        };
    }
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
    /// A second descriptor on the same socket, so one thread can read while another writes. The
    /// read and write timeouts are separate socket options, so neither half moves the other's.
    pub fn try_clone(&self) -> io::Result<Conn> {
        Ok(Conn {
            stream: self.stream.try_clone()?,
        })
    }

    pub fn read(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(left(deadline)?))?;
        self.stream.read(buf).map_err(timed_out)
    }

    pub fn write_all(&mut self, buf: &[u8], deadline: Instant) -> io::Result<()> {
        self.stream.set_write_timeout(Some(left(deadline)?))?;
        self.stream.write_all(buf).map_err(timed_out)
    }
}
