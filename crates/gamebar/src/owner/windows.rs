//! Windows: the user a process runs as, owner-only security descriptors, and the owner and access
//! list read back from a security descriptor.

use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION, AddAccessAllowedAceEx, GetAce, GetLengthSid,
    GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR, PSID,
    SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, SetSecurityDescriptorOwner, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::UserId;
use crate::win::OwnedHandle;

fn last_error() -> io::Error {
    io::Error::last_os_error()
}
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
