//! Unix: a new session (`setsid`) with stdin, stdout and stderr on `/dev/null` and no other
//! descriptor of the starting process.

use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// The highest descriptor the child looks at, whatever the open-files limit says.
const MAX_FD_SCAN: libc::c_int = 65_536;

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
    // library uses to report a failed exec, are left as they are.
    // SAFETY: plain call.
    let limit = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let max_fd = libc::c_int::try_from(limit)
        .unwrap_or(MAX_FD_SCAN)
        .clamp(3, MAX_FD_SCAN);
    // SAFETY: setsid and fcntl are async-signal-safe, as pre_exec requires; nothing allocates.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            for fd in 3..max_fd {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                    libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                }
            }
            Ok(())
        });
    }
    // The child is never waited for; once the caller exits it is reparented.
    let child = cmd.spawn()?;
    Ok(child.id())
}

pub fn lower_priority() -> io::Result<()> {
    // SAFETY: plain call. nice may legitimately return -1, so the result is not checked.
    unsafe { libc::nice(10) };
    Ok(())
}
