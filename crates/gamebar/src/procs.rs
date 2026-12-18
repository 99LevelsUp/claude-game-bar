//! What the bar asks of the machine's processes: its own priority, whether a process lives, and
//! how many Git Bash shells run. Everything goes through native process APIs, never a shell or a
//! tool such as `tasklist`, which would add to the load the count measures.

use std::io;

/// Lowers the calling process to below-normal priority (Windows) or nice +10 (Unix), so the bar
/// yields to the work the machine is for.
pub fn lower_priority() -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
        };
        // SAFETY: the pseudo handle of the current process.
        if unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        // SAFETY: plain call. nice may legitimately return -1, so the result is not checked.
        unsafe { libc::nice(10) };
        Ok(())
    }
}

/// Whether a process with this pid is running.
pub fn is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        windows::is_alive(pid)
    }
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks that the process exists and may be signalled.
        unsafe { libc::kill(pid, 0) == 0 }
    }
}

/// The number of live `bash.exe` and `sh.exe` processes; `None` off Windows or when the process
/// list cannot be read.
pub fn msys_count() -> Option<usize> {
    #[cfg(windows)]
    {
        windows::msys_count()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, STILL_ACTIVE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    use crate::win::OwnedHandle;

    /// The image name is a Git Bash or MSYS shell.
    fn is_shell_name(name: &str) -> bool {
        name.eq_ignore_ascii_case("bash.exe") || name.eq_ignore_ascii_case("sh.exe")
    }

    /// Every process's image name, from a Toolhelp snapshot.
    fn image_names() -> io::Result<Vec<String>> {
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
            out.push(String::from_utf16_lossy(&entry.szExeFile[..len]));
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snap.0, &mut entry) };
        }
        Ok(out)
    }

    pub fn msys_count() -> Option<usize> {
        image_names()
            .ok()
            .map(|names| names.iter().filter(|n| is_shell_name(n)).count())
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_snapshot_lists_this_process_and_counts_shells() {
            let own = std::env::current_exe().unwrap();
            let own = own.file_name().unwrap().to_string_lossy();
            assert!(image_names().unwrap().iter().any(|n| n == own.as_ref()));
            assert!(msys_count().is_some());
            assert!(is_alive(std::process::id()));
        }
    }
}
