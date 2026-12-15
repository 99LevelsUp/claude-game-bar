//! Unix: a new session (`setsid`) with stdin, stdout and stderr on `/dev/null` and no other
//! descriptor of the starting process.

use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Where the fallback scan stops when the open-files limit is unlimited or unknown.
const MAX_FD_SCAN: libc::c_int = 1 << 20;

pub fn spawn_detached(exe: &Path, args: &[&str], cwd: &Path) -> io::Result<u32> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Every descriptor above stderr is marked close-on-exec in the child, so the daemon keeps no
    // pipe of the starting process open (a pipe kept open would leave its reader waiting for
    // end of file). Descriptors that are close-on-exec already, such as the one the standard
    // library uses to report a failed exec, close at exec as before.
    let scan_to = fallback_scan_limit();
    // SAFETY: setsid, syscall and fcntl are async-signal-safe, as pre_exec requires; nothing
    // allocates.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            if !mark_all_cloexec() {
                for fd in 3..scan_to {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                        libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                    }
                }
            }
            Ok(())
        });
    }
    // The child is never waited for; once the caller exits it is reparented.
    let child = cmd.spawn()?;
    Ok(child.id())
}

/// Marks every descriptor from 3 up close-on-exec in one call (Linux 5.11 and later). False when
/// the kernel does not offer it.
#[cfg(target_os = "linux")]
fn mark_all_cloexec() -> bool {
    // SAFETY: a plain system call with integer arguments; async-signal-safe.
    unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        ) == 0
    }
}

#[cfg(not(target_os = "linux"))]
fn mark_all_cloexec() -> bool {
    false
}

/// Where the fallback scan stops: the hard open-files limit (a descriptor above it exists only
/// when the limit was lowered after the descriptor was opened), capped where it is unlimited.
/// Read before the fork, since `getrlimit` is not on the list of calls a forked child may make.
fn fallback_scan_limit() -> libc::c_int {
    // SAFETY: an all-zero rlimit is valid; getrlimit fills it.
    let mut lim: libc::rlimit = unsafe { std::mem::zeroed() };
    // SAFETY: `lim` is a valid out parameter.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0
        || lim.rlim_max == libc::RLIM_INFINITY
    {
        return MAX_FD_SCAN;
    }
    libc::c_int::try_from(lim.rlim_max)
        .unwrap_or(MAX_FD_SCAN)
        .clamp(3, MAX_FD_SCAN)
}

pub fn lower_priority() -> io::Result<()> {
    // SAFETY: plain call. nice may legitimately return -1, so the result is not checked.
    unsafe { libc::nice(10) };
    Ok(())
}
