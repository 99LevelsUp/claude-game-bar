//! Windows: a named pipe with an owner-only access list.
//!
//! Every handle is opened for overlapped I/O, so connect, read and write wait on an event with a
//! bounded timeout and a stalled peer is cancelled (`CancelIoEx`) instead of blocking the caller.
//! The server always keeps one listening instance, so from the first `bind` on no other process
//! can create the first instance of the same name.

use std::io;
use std::mem::zeroed;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE,
    ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_SEM_TIMEOUT, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_CREATE_PIPE_INSTANCE, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    FILE_READ_EA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
    FILE_WRITE_DATA, FILE_WRITE_EA, GetFileInformationByHandle, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    READ_CONTROL, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, SYNCHRONIZE, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
    PIPE_WAIT, WaitNamedPipeW,
};

use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, WaitForSingleObject,
};

pub use crate::owner::windows::{Access, AccessEntry, current_user, process_user};
use crate::owner::windows::{OwnerOnly, access_from};

use super::{FileKey, UserId, check_peer};
use crate::win::OwnedHandle;

/// What is left of `deadline`, in whole milliseconds, rounded up so a wait never spins at zero
/// while time remains.
fn millis_left(deadline: Instant) -> u32 {
    let left = deadline.saturating_duration_since(Instant::now());
    let ms = left.as_micros().div_ceil(1000);
    u32::try_from(ms).unwrap_or(INFINITE - 1)
}

/// The rights the owner's single access entry grants, spelled out right by right. The server
/// needs every one of them to create further instances of its own pipe (the rights its duplex
/// open mode implies, plus `FILE_CREATE_PIPE_INSTANCE`); the client asks for a subset.
pub const OWNER_ACCESS: u32 = FILE_READ_DATA
    | FILE_WRITE_DATA
    | FILE_CREATE_PIPE_INSTANCE
    | FILE_READ_EA
    | FILE_WRITE_EA
    | FILE_READ_ATTRIBUTES
    | FILE_WRITE_ATTRIBUTES
    | READ_CONTROL
    | SYNCHRONIZE;

/// What the client asks for when it opens the pipe: read and write data, nothing that would let
/// it create an instance.
const CLIENT_ACCESS: u32 = FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE;

const BUFFER_SIZE: u32 = 64 * 1024;

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The volume serial number and file index of `path`, a file or a directory.
pub fn file_key(path: &Path) -> io::Result<FileKey> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated. Every sharing mode is granted, so this short open never
    // stands in the way of a delete or a rename of the directory.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    let h = OwnedHandle(h);
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid; the call fills it.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    // SAFETY: `h` is an open handle and `info` a buffer of the right type.
    if unsafe { GetFileInformationByHandle(h.0, &mut info) } == 0 {
        return Err(last_error());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(FileKey(u64::from(info.dwVolumeSerialNumber), index))
}

fn pipe_name(name: &str) -> Vec<u16> {
    wide(&format!(r"\\.\pipe\{name}"))
}

fn new_event() -> io::Result<OwnedHandle> {
    // SAFETY: plain call; a manual-reset, unsignalled, unnamed event.
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    if h.is_null() {
        Err(last_error())
    } else {
        Ok(OwnedHandle(h))
    }
}

fn create_instance(name: &[u16], first: bool, sec: &OwnerOnly) -> io::Result<OwnedHandle> {
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let attrs = sec.attributes();
    // SAFETY: `name` is NUL-terminated and `attrs` points into `sec`, alive for the call.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER_SIZE,
            BUFFER_SIZE,
            0,
            &attrs,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: plain call.
        let code = unsafe { GetLastError() };
        // The first instance exists already (ours or another user's): someone holds the name.
        if first && code == ERROR_ACCESS_DENIED {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another daemon holds the pipe",
            ));
        }
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(OwnedHandle(h))
}

/// A pipe instance waiting for a client, with its overlapped connect.
struct Listening {
    pipe: OwnedHandle,
    event: OwnedHandle,
    ov: Box<OVERLAPPED>,
    pending: bool,
}

impl Listening {
    fn new(pipe: OwnedHandle) -> io::Result<Listening> {
        Ok(Listening {
            pipe,
            event: new_event()?,
            // SAFETY: an all-zero OVERLAPPED is its documented initial state.
            ov: Box::new(unsafe { zeroed() }),
            pending: false,
        })
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        if self.pending {
            let mut n = 0u32;
            // SAFETY: the OVERLAPPED stays alive until the cancelled connect has completed.
            unsafe {
                CancelIoEx(self.pipe.0, &*self.ov);
                GetOverlappedResult(self.pipe.0, &*self.ov, &mut n, 1);
            }
        }
    }
}

pub struct Server {
    name: Vec<u16>,
    /// The runtime directory and its identity at the bind.
    runtime_dir: PathBuf,
    key: FileKey,
    sec: OwnerOnly,
    /// The user a client must run as.
    peer: UserId,
    listening: Listening,
}

// SAFETY: the raw pointers inside (the security descriptor's owner and access list, the
// OVERLAPPED's event) point into heap buffers and kernel handles the server owns; none of them is
// tied to the thread that created it.
unsafe impl Send for Server {}

enum Connect {
    Connected,
    Waiting,
    /// The client connected and left before it was accepted.
    Gone,
}

impl Server {
    pub fn bind(name: &str, runtime_dir: &Path, peer: UserId) -> io::Result<Server> {
        // Without the directory's identity a replaced directory could not be told apart, so the
        // bind fails.
        let key = file_key(runtime_dir)?;
        let sec = OwnerOnly::with(&current_user()?, OWNER_ACCESS, 0)?;
        let name = pipe_name(name);
        let first = create_instance(&name, true, &sec)?;
        Ok(Server {
            listening: Listening::new(first)?,
            name,
            runtime_dir: runtime_dir.to_path_buf(),
            key,
            sec,
            peer,
        })
    }

    /// The runtime directory and its identity as bound: the pipe is not a file in it, so the
    /// directory is what tells whether this server still stands where it bound.
    pub fn anchor(&self) -> (&Path, FileKey) {
        (&self.runtime_dir, self.key)
    }

    fn start_connect(&mut self) -> io::Result<Connect> {
        let l = &mut self.listening;
        // SAFETY: an all-zero OVERLAPPED with only the event set, as ConnectNamedPipe expects.
        *l.ov = unsafe { zeroed() };
        l.ov.hEvent = l.event.0;
        // SAFETY: the OVERLAPPED lives in a Box owned by `l` until the operation completes.
        if unsafe { ConnectNamedPipe(l.pipe.0, &mut *l.ov) } != 0 {
            return Ok(Connect::Connected);
        }
        // SAFETY: plain call.
        match unsafe { GetLastError() } {
            ERROR_PIPE_CONNECTED => Ok(Connect::Connected),
            ERROR_IO_PENDING => {
                l.pending = true;
                Ok(Connect::Waiting)
            }
            ERROR_NO_DATA => Ok(Connect::Gone),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    pub fn accept(&mut self, timeout: Option<Duration>) -> io::Result<Option<Conn>> {
        let state = if self.listening.pending {
            Connect::Waiting
        } else {
            self.start_connect()?
        };
        let connected = match state {
            Connect::Connected => true,
            Connect::Gone => false,
            Connect::Waiting => {
                let ms = timeout.map_or(INFINITE, |t| {
                    u32::try_from(t.as_millis()).unwrap_or(INFINITE - 1)
                });
                let l = &mut self.listening;
                // SAFETY: plain wait on an owned event.
                match unsafe { WaitForSingleObject(l.event.0, ms) } {
                    WAIT_OBJECT_0 => {}
                    WAIT_TIMEOUT => return Ok(None),
                    _ => return Err(last_error()),
                }
                l.pending = false;
                let mut n = 0u32;
                // SAFETY: the connect has completed; the OVERLAPPED is still owned by `l`.
                unsafe { GetOverlappedResult(l.pipe.0, &*l.ov, &mut n, 0) != 0 }
            }
        };
        // Replace the instance before handing the old one out, so a listening instance (and the
        // name) never lapses.
        let next = Listening::new(create_instance(&self.name, false, &self.sec)?)?;
        let taken = std::mem::replace(&mut self.listening, next);
        if !connected {
            return Ok(None);
        }
        let (pipe, event) = taken.into_parts();
        let mut pid = 0u32;
        // SAFETY: plain call on a connected server instance.
        let peer = if unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) } == 0 {
            Err(last_error())
        } else {
            process_user(pid)
        };
        match peer.and_then(|p| check_peer(&self.peer, &p)) {
            Ok(()) => Ok(Some(Conn { pipe, event })),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a client of another user was refused",
            )),
        }
    }

    pub fn access(&self) -> io::Result<Access> {
        access_of(self.listening.pipe.0)
    }
}

impl Listening {
    /// The pipe and event of an instance whose connect has completed, so there is nothing left
    /// to cancel.
    fn into_parts(self) -> (OwnedHandle, OwnedHandle) {
        debug_assert!(!self.pending);
        let me = std::mem::ManuallyDrop::new(self);
        // SAFETY: each field is read exactly once and `me` is never dropped.
        unsafe {
            drop(std::ptr::read(&me.ov));
            (std::ptr::read(&me.pipe), std::ptr::read(&me.event))
        }
    }
}

fn access_of(h: HANDLE) -> io::Result<Access> {
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the out pointers receive pointers into `sd`, which is freed below.
    let rc = unsafe {
        GetSecurityInfo(
            h,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    // SAFETY: `owner` and `dacl` point into `sd`, valid until LocalFree below.
    let result = unsafe { access_from(owner, dacl) };
    // SAFETY: `sd` was allocated by GetSecurityInfo.
    unsafe { LocalFree(sd) };
    result
}

pub fn connect(
    name: &str,
    _runtime_dir: &std::path::Path,
    deadline: Instant,
    expected: &UserId,
) -> io::Result<Conn> {
    let path = pipe_name(name);
    let pipe = loop {
        // SAFETY: `path` is NUL-terminated. Identification level: the server may learn who the
        // client is but cannot act as it.
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                CLIENT_ACCESS,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            break OwnedHandle(h);
        }
        // SAFETY: plain call.
        match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND => return Err(io::ErrorKind::NotFound.into()),
            ERROR_ACCESS_DENIED => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the pipe belongs to another user",
                ));
            }
            ERROR_PIPE_BUSY => {
                let ms = millis_left(deadline);
                if ms == 0 {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                // SAFETY: `path` is NUL-terminated.
                if unsafe { WaitNamedPipeW(path.as_ptr(), ms) } == 0 {
                    // SAFETY: plain call.
                    match unsafe { GetLastError() } {
                        ERROR_SEM_TIMEOUT => return Err(io::ErrorKind::TimedOut.into()),
                        ERROR_FILE_NOT_FOUND => return Err(io::ErrorKind::NotFound.into()),
                        _ => {}
                    }
                }
            }
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    };
    let mut pid = 0u32;
    // SAFETY: plain call on an open client handle.
    if unsafe { GetNamedPipeServerProcessId(pipe.0, &mut pid) } == 0 {
        return Err(last_error());
    }
    process_user(pid)
        .and_then(|peer| check_peer(expected, &peer))
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the daemon runs as another user",
            )
        })?;
    Ok(Conn {
        pipe,
        event: new_event()?,
    })
}

pub struct Conn {
    pipe: OwnedHandle,
    event: OwnedHandle,
}

impl Conn {
    /// A second handle on the same pipe, with an event of its own, so one thread can read while
    /// another writes.
    pub fn try_clone(&self) -> io::Result<Conn> {
        let mut dup: HANDLE = null_mut();
        // SAFETY: the pseudo handle of the current process needs no closing; `dup` receives a new
        // handle on success, owned below.
        let ok = unsafe {
            let me = GetCurrentProcess();
            DuplicateHandle(me, self.pipe.0, me, &mut dup, 0, 0, DUPLICATE_SAME_ACCESS)
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(Conn {
            pipe: OwnedHandle(dup),
            event: new_event()?,
        })
    }

    /// Runs one overlapped operation and waits for it until `deadline`; on timeout the operation
    /// is cancelled and waited for, so the OVERLAPPED on this stack frame is never left in use.
    /// An operation that completed before the cancel took hold keeps its result: the bytes a read
    /// took off the pipe are returned, never dropped.
    fn overlapped(
        &mut self,
        deadline: Instant,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<u32> {
        // SAFETY: an all-zero OVERLAPPED with only the event set.
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        ov.hEvent = self.event.0;
        if start(self.pipe.0, &mut ov) == 0 {
            // SAFETY: plain call.
            let code = unsafe { GetLastError() };
            if code != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            // SAFETY: plain wait on an owned event.
            if unsafe { WaitForSingleObject(self.event.0, millis_left(deadline)) } != WAIT_OBJECT_0
            {
                let mut n = 0u32;
                // SAFETY: cancel, then wait for the cancelled operation to finish with `ov`.
                let done = unsafe {
                    CancelIoEx(self.pipe.0, &ov);
                    GetOverlappedResult(self.pipe.0, &ov, &mut n, 1)
                };
                if done != 0 && n > 0 {
                    return Ok(n);
                }
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        let mut n = 0u32;
        // SAFETY: the operation has completed.
        if unsafe { GetOverlappedResult(self.pipe.0, &ov, &mut n, 0) } == 0 {
            return Err(last_error());
        }
        Ok(n)
    }

    pub fn read(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let ptr = buf.as_mut_ptr();
        // SAFETY: `buf` outlives the operation, which `overlapped` always waits out.
        let r = self.overlapped(deadline, |h, ov| unsafe {
            ReadFile(h, ptr, len, null_mut(), ov)
        });
        match r {
            Ok(n) => Ok(n as usize),
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            Err(e) => Err(e),
        }
    }

    pub fn write_all(&mut self, mut buf: &[u8], deadline: Instant) -> io::Result<()> {
        while !buf.is_empty() {
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            let ptr = buf.as_ptr();
            // SAFETY: `buf` outlives the operation, which `overlapped` always waits out.
            let n = self.overlapped(deadline, |h, ov| unsafe {
                WriteFile(h, ptr, len, null_mut(), ov)
            })?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            buf = &buf[n as usize..];
        }
        Ok(())
    }
}
