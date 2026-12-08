//! Unix: a new session (`setsid`) with stdin, stdout and stderr on `/dev/null`.

use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

pub fn spawn_detached(exe: &Path, args: &[&str], cwd: &Path) -> io::Result<u32> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe, as pre_exec requires.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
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
