//! Windows: the process list from a Toolhelp snapshot, the creation time from `GetProcessTimes`,
//! the command line from `NtQueryInformationProcess(ProcessCommandLineInformation)`, which needs
//! only limited query access (no reading of the other process's memory), and termination through
//! the handle that was opened when the process was listed. An open handle keeps the process
//! object, so its pid cannot be reused by another process before the terminate.

use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    FILETIME, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE, UNICODE_STRING,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
};

use super::{ProcInfo, is_shell_name, select_stale};
use crate::ipc::UserId;
use crate::ipc::windows::{current_user, token_user};
use crate::win::OwnedHandle;

/// Every process as (pid, image name).
fn snapshot() -> io::Result<Vec<(u32, String)>> {
    // SAFETY: plain call; the handle is owned below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snap = OwnedHandle(snap);
    // SAFETY: zeroed with `dwSize` set, as Process32FirstW requires.
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut out = Vec::new();
    // SAFETY: `entry` is a valid, sized PROCESSENTRY32W for every call.
    let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) };
    while ok != 0 {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        out.push((entry.th32ProcessID, name));
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap.0, &mut entry) };
    }
    Ok(out)
}

pub fn msys_count() -> Option<usize> {
    snapshot()
        .ok()
        .map(|list| list.iter().filter(|(_, n)| is_shell_name(n)).count())
}

fn creation_time(h: HANDLE) -> Option<u64> {
    // SAFETY: four out structures.
    let (mut c, mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { (zeroed(), zeroed(), zeroed(), zeroed()) };
    // SAFETY: a handle with limited query access.
    if unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) } == 0 {
        return None;
    }
    Some((u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime))
}

/// Now as a FILETIME value (100 ns units since 1601-01-01).
fn filetime_now() -> u64 {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH_DIFF + (since.as_nanos() / 100) as u64
}

/// The process's command line, or `None` when it cannot be read.
pub(crate) fn command_line(h: HANDLE) -> Option<String> {
    let mut len = 0u32;
    // SAFETY: a size query with no buffer; it reports the size needed in `len`.
    unsafe { NtQueryInformationProcess(h, ProcessCommandLineInformation, null_mut(), 0, &mut len) };
    if (len as usize) < size_of::<UNICODE_STRING>() {
        return None;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    let cap = buf.len() * 8;
    // SAFETY: `buf` holds `cap >= len` bytes, aligned for UNICODE_STRING.
    let status = unsafe {
        NtQueryInformationProcess(
            h,
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    };
    if status < 0 {
        return None;
    }
    // SAFETY: on success the buffer starts with a UNICODE_STRING whose text follows it inside
    // the same buffer; the range is checked before it is read.
    unsafe {
        let us = &*(buf.as_ptr() as *const UNICODE_STRING);
        let chars = usize::from(us.Length) / 2;
        if chars == 0 || us.Buffer.is_null() {
            return Some(String::new());
        }
        let start = buf.as_ptr() as usize;
        let text = us.Buffer as usize;
        if text < start || text + chars * 2 > start + cap {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            us.Buffer, chars,
        )))
    }
}

/// Every Git Bash shell that runs as `user`, and in the same order the handles they were read
/// through (query and terminate access). A process this user may not open is left out; one that opens is still left
/// out unless its token runs as `user`, because an elevated or debug-privileged daemon can open
/// other users' processes too. The command line is read only for a shell at least `min_age` old:
/// a younger one is never selected, so its command line is not looked at.
fn open_shells(user: &UserId, min_age: Duration) -> (Vec<ProcInfo>, Vec<OwnedHandle>) {
    let Ok(list) = snapshot() else {
        return (Vec::new(), Vec::new());
    };
    let now = filetime_now();
    let mut infos = Vec::new();
    let mut handles = Vec::new();
    for (pid, name) in list {
        if !is_shell_name(&name) {
            continue;
        }
        // SAFETY: plain call; the handle is owned below.
        let h = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                0,
                pid,
            )
        };
        if h.is_null() {
            continue;
        }
        let h = OwnedHandle(h);
        if !token_user(h.0).is_ok_and(|owner| &owner == user) {
            continue;
        }
        let Some(created) = creation_time(h.0) else {
            continue;
        };
        let age = Duration::from_nanos(now.saturating_sub(created).saturating_mul(100));
        let cmdline = if age >= min_age {
            command_line(h.0)
        } else {
            None
        };
        infos.push(ProcInfo {
            pid,
            name,
            cmdline,
            age,
        });
        handles.push(h);
    }
    (infos, handles)
}

pub fn shells_of(user: &UserId) -> Vec<ProcInfo> {
    open_shells(user, Duration::ZERO).0
}

pub fn reap_stale(min_age: Duration) -> usize {
    let Ok(own_user) = current_user() else {
        return 0;
    };
    // SAFETY: plain call.
    let own = unsafe { GetCurrentProcessId() };
    let (infos, handles) = open_shells(&own_user, min_age);
    let stale = select_stale(&infos, min_age, own);
    let mut killed = 0;
    for (info, h) in infos.iter().zip(&handles) {
        // SAFETY: the handle has terminate access and still refers to the listed process.
        if stale.contains(&info.pid) && unsafe { TerminateProcess(h.0, 1) } != 0 {
            killed += 1;
        }
    }
    killed
}

pub fn is_alive(pid: u32) -> bool {
    // SAFETY: plain call; the handle is owned below.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return false;
    }
    let h = OwnedHandle(h);
    let mut code = 0u32;
    // SAFETY: a handle with limited query access.
    unsafe { GetExitCodeProcess(h.0, &mut code) != 0 && code == STILL_ACTIVE as u32 }
}

pub fn terminate(pid: u32) -> io::Result<()> {
    // SAFETY: plain call; the handle is owned below.
    let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    let h = OwnedHandle(h);
    // SAFETY: a handle with terminate access.
    if unsafe { TerminateProcess(h.0, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    #[test]
    fn reads_this_process_command_line_and_creation_time() {
        // SAFETY: the pseudo handle of the current process.
        let h = unsafe { GetCurrentProcess() };
        let line = command_line(h).expect("own command line");
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_string_lossy().to_lowercase();
        assert!(line.to_lowercase().contains(&stem), "{line}");
        assert!(creation_time(h).unwrap() < filetime_now());
    }

    #[test]
    fn the_snapshot_lists_this_process() {
        // SAFETY: plain call.
        let own = unsafe { GetCurrentProcessId() };
        assert!(snapshot().unwrap().iter().any(|(pid, _)| *pid == own));
        assert!(msys_count().is_some());
    }
}
