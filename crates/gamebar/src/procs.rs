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

/// Whether a process with this pid is running; a process of another user still counts. Asked of
/// the system directly, never through a shell or a process listing.
pub fn is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    alive_os(pid)
}

#[cfg(unix)]
fn alive_os(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists and may be signalled.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive_os(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked before use and closed once; the exit code is written into a
    // local.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok == 0 || code == STILL_ACTIVE as u32
    }
}

#[cfg(test)]
mod alive_tests {
    #[test]
    fn this_process_is_alive_and_pid_zero_is_not() {
        assert!(super::is_alive(std::process::id()));
        assert!(!super::is_alive(0));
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

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_snapshot_lists_this_process() {
            let own = std::env::current_exe().unwrap();
            let own = own.file_name().unwrap().to_string_lossy();
            assert!(image_names().unwrap().iter().any(|n| n == own.as_ref()));
        }

        #[test]
        fn only_git_bash_and_msys_shells_count() {
            for (name, shell) in [
                ("bash.exe", true),
                ("BASH.EXE", true),
                ("sh.exe", true),
                ("fish.exe", false),
                ("bashx.exe", false),
                ("bash", false),
            ] {
                assert_eq!(is_shell_name(name), shell, "{name}");
            }
        }
    }
}
