//! Windows: a named pipe with an owner-only access list.
//!
//! Every handle is opened for overlapped I/O, so connect, read and write wait on an event with a
//! bounded timeout and a stalled peer is cancelled (`CancelIoEx`) instead of blocking the caller.
//! The server always keeps one listening instance, so from the first `bind` on no other process
//! can create the first instance of the same name.

use std::io;
use std::mem::{size_of, zeroed};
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
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAceEx,
    DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetTokenInformation, InitializeAcl,
    InitializeSecurityDescriptor, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, SetSecurityDescriptorOwner, TOKEN_QUERY, TOKEN_USER, TokenUser,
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
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject,
};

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

/// A pipe's owner and access list, as read back from the pipe.
#[derive(Debug)]
pub struct Access {
    pub owner: UserId,
    /// No access list at all, which lets everyone in.
    pub null_dacl: bool,
    pub entries: Vec<AccessEntry>,
}

/// One access-control entry.
#[derive(Debug, PartialEq, Eq)]
pub struct AccessEntry {
    pub allowed: bool,
    pub mask: u32,
    pub user: UserId,
}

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

/// The user SID of a process's primary token.
pub(crate) fn token_user(process: HANDLE) -> io::Result<UserId> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `token` receives a new handle on success.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(last_error());
    }
    let token = OwnedHandle(token);
    let mut len = 0u32;
    // SAFETY: a size query with no buffer; fails with ERROR_INSUFFICIENT_BUFFER and sets `len`.
    unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len) };
    if len == 0 {
        return Err(last_error());
    }
    // u64 elements keep the buffer aligned for TOKEN_USER and the SID inside it.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds at least `len` bytes.
    if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) }
        == 0
    {
        return Err(last_error());
    }
    // SAFETY: the call filled a TOKEN_USER at the start of `buf`, whose SID points into `buf`.
    unsafe {
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        Ok(sid_bytes(user.User.Sid))
    }
}

/// SAFETY: `sid` must point to a valid SID.
unsafe fn sid_bytes(sid: PSID) -> UserId {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let n = GetLengthSid(sid) as usize;
        UserId(std::slice::from_raw_parts(sid as *const u8, n).to_vec())
    }
}

/// A SID copied into an aligned buffer, for calls that take a PSID.
fn aligned_sid(user: &UserId) -> Vec<u64> {
    let mut buf = vec![0u64; user.0.len().div_ceil(8)];
    // SAFETY: `buf` has at least `user.0.len()` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(user.0.as_ptr(), buf.as_mut_ptr().cast::<u8>(), user.0.len())
    };
    buf
}

pub fn current_user() -> io::Result<UserId> {
    // SAFETY: the pseudo handle of the current process needs no closing.
    token_user(unsafe { GetCurrentProcess() })
}

/// The user a process runs as. Any failure (the process is gone, or its token is not readable by
/// this user) is an error, which the callers treat as a refusal.
pub fn process_user(pid: u32) -> io::Result<UserId> {
    // SAFETY: plain call; the handle is owned below.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return Err(last_error());
    }
    let h = OwnedHandle(h);
    token_user(h.0)
}

/// An owner-only security descriptor: owner and the single allowed entry are the current user,
/// and the access list is protected from inheritance. The buffers it points into live as long as
/// the struct.
pub(crate) struct OwnerOnly {
    _sid: Vec<u64>,
    _acl: Vec<u64>,
    sd: Box<SECURITY_DESCRIPTOR>,
}

impl OwnerOnly {
    /// For a pipe: the owner's entry grants [`OWNER_ACCESS`] and is not inherited.
    fn new(user: &UserId) -> io::Result<OwnerOnly> {
        OwnerOnly::with(user, OWNER_ACCESS, 0)
    }

    /// The owner's single entry grants `mask` and carries `ace_flags` (for a directory, the flags
    /// that pass it on to the files and folders created inside).
    pub(crate) fn with(user: &UserId, mask: u32, ace_flags: u32) -> io::Result<OwnerOnly> {
        let mut sid = aligned_sid(user);
        let psid: PSID = sid.as_mut_ptr().cast();
        let acl_len =
            size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + user.0.len();
        let acl_len = acl_len.div_ceil(4) * 4;
        let mut acl = vec![0u64; acl_len.div_ceil(8)];
        let pacl: *mut ACL = acl.as_mut_ptr().cast();
        // SAFETY: zeroed is a valid bit pattern for this plain C struct; it is initialised below.
        let mut sd: Box<SECURITY_DESCRIPTOR> = Box::new(unsafe { zeroed() });
        let psd: PSECURITY_DESCRIPTOR = (&mut *sd as *mut SECURITY_DESCRIPTOR).cast();
        // SAFETY: every pointer refers to a live buffer of the size given.
        unsafe {
            if InitializeAcl(pacl, acl_len as u32, ACL_REVISION) == 0
                || AddAccessAllowedAceEx(pacl, ACL_REVISION, ace_flags, mask, psid) == 0
                || InitializeSecurityDescriptor(psd, SECURITY_DESCRIPTOR_REVISION) == 0
                || SetSecurityDescriptorOwner(psd, psid, 0) == 0
                || SetSecurityDescriptorDacl(psd, 1, pacl, 0) == 0
                || SetSecurityDescriptorControl(psd, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
            {
                return Err(last_error());
            }
        }
        Ok(OwnerOnly {
            _sid: sid,
            _acl: acl,
            sd,
        })
    }

    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: (&*self.sd as *const SECURITY_DESCRIPTOR).cast_mut().cast(),
            bInheritHandle: 0,
        }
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
        let sec = OwnerOnly::new(&current_user()?)?;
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

/// The owner and access list a security descriptor points at.
///
/// SAFETY: `owner` must point to a valid SID and `dacl` to a valid access list or be null.
pub(crate) unsafe fn access_from(owner: PSID, dacl: *mut ACL) -> io::Result<Access> {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let owner = sid_bytes(owner);
        let mut entries = Vec::new();
        if !dacl.is_null() {
            for i in 0..u32::from((*dacl).AceCount) {
                let mut ace: *mut core::ffi::c_void = null_mut();
                if GetAce(dacl, i, &mut ace) == 0 {
                    return Err(last_error());
                }
                let header = &*(ace as *const ACE_HEADER);
                let kind = u32::from(header.AceType);
                if kind != ACCESS_ALLOWED_ACE_TYPE && kind != ACCESS_DENIED_ACE_TYPE {
                    // Conditional, object and other entry types lay out their SID elsewhere and
                    // may grant access; one that is not decoded counts as granting everything to
                    // someone else, so a check over these entries fails closed.
                    entries.push(AccessEntry {
                        allowed: true,
                        mask: u32::MAX,
                        user: UserId(Vec::new()),
                    });
                    continue;
                }
                let allowed = kind == ACCESS_ALLOWED_ACE_TYPE;
                let body = &*(ace as *const ACCESS_ALLOWED_ACE);
                let sid: PSID = (&body.SidStart as *const u32).cast_mut().cast();
                entries.push(AccessEntry {
                    allowed,
                    mask: body.Mask,
                    user: sid_bytes(sid),
                });
            }
        }
        Ok(Access {
            owner,
            null_dacl: dacl.is_null(),
            entries,
        })
    }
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
