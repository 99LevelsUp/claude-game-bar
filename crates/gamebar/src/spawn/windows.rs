//! Windows: `CreateProcessW` with handle inheritance off, a detached process (no console) in a
//! new process group, out of the caller's job; started again without the breakaway when the job
//! forbids it.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP,
    CreateProcessW, DETACHED_PROCESS, GetCurrentProcess, PROCESS_INFORMATION, STARTUPINFOW,
    SetPriorityClass,
};

/// Quotes one argument the way `CommandLineToArgvW` reads it back.
pub(crate) fn quote_arg(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn spawn_detached(exe: &Path, args: &[&str], cwd: &Path) -> io::Result<u32> {
    let mut line = String::new();
    quote_arg(&exe.to_string_lossy(), &mut line);
    for a in args {
        line.push(' ');
        quote_arg(a, &mut line);
    }
    let app = wide_path(exe);
    let dir = wide_path(cwd);
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match create(&app, &line, &dir, base | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            create(&app, &line, &dir, base)
        }
        r => r,
    }
}

fn create(app: &[u16], line: &str, dir: &[u16], flags: u32) -> io::Result<u32> {
    // CreateProcessW may write into the command line buffer, so it gets its own copy.
    let mut cmd: Vec<u16> = line.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: zeroed is the documented initial state; only `cb` is set. No STARTF_USESTDHANDLES:
    // with inheritance off the child gets none of this process's standard handles.
    let mut si: STARTUPINFOW = unsafe { zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as u32;
    // SAFETY: an out structure.
    let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };
    // SAFETY: all strings are NUL-terminated and live for the call; bInheritHandles is FALSE and
    // the environment is the caller's.
    let ok = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        // SAFETY: plain call.
        return Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ));
    }
    // SAFETY: both handles are owned by this call and closed once; the process keeps running.
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(pi.dwProcessId)
}

pub fn lower_priority() -> io::Result<()> {
    // SAFETY: the pseudo handle of the current process.
    if unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    fn q(a: &str) -> String {
        let mut s = String::new();
        quote_arg(a, &mut s);
        s
    }

    #[test]
    fn quotes_as_command_line_to_argv_reads_back() {
        assert_eq!(q("probe-daemon"), "probe-daemon");
        assert_eq!(q(r"C:\Program Files\x.exe"), r#""C:\Program Files\x.exe""#);
        assert_eq!(q(""), r#""""#);
        assert_eq!(q(r#"a"b"#), r#""a\"b""#);
        assert_eq!(q(r"a b\"), r#""a b\\""#);
    }
}
