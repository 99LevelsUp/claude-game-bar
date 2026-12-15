//! A detached start keeps no descriptor of the process that started it. This test has a binary
//! of its own: while its inheritable pipe is open, no other test may start a child, or that child
//! would hold the pipe and the test would wrongly fail.
#![cfg(unix)]

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;

use gamebar::{reap, spawn};

/// A descriptor number above the 65,536 an earlier, bounded scan stopped at, used when the
/// open-files limit allows it.
const HIGH_FD: libc::c_int = 70_000;

/// Moves `fd` to a high number when the limit can be raised that far; returns the descriptor in
/// use.
fn maybe_move_high(fd: libc::c_int) -> libc::c_int {
    // SAFETY: an all-zero rlimit is valid; getrlimit fills it.
    let mut lim: libc::rlimit = unsafe { std::mem::zeroed() };
    // SAFETY: `lim` is a valid out parameter.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return fd;
    }
    let want = (HIGH_FD + 1) as libc::rlim_t;
    if lim.rlim_max != libc::RLIM_INFINITY && lim.rlim_max < want {
        return fd;
    }
    if lim.rlim_cur < want {
        lim.rlim_cur = want;
        // SAFETY: `lim` is valid; the soft limit stays within the hard one.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) } != 0 {
            return fd;
        }
    }
    // SAFETY: plain calls on descriptors this test owns; dup2 leaves the copy inheritable.
    unsafe {
        if libc::dup2(fd, HIGH_FD) != HIGH_FD {
            return fd;
        }
        libc::close(fd);
    }
    HIGH_FD
}

#[test]
fn a_detached_start_keeps_no_pipe_of_its_starter_open() {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `fds` has room for both ends. Without O_CLOEXEC both ends are inheritable.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: plain call; only the write end is left for a child to inherit.
    unsafe { libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC) };
    let write_fd = maybe_move_high(fds[1]);
    eprintln!("the inheritable pipe end is descriptor {write_fd}");
    // SAFETY: each descriptor is owned by exactly one File from here on.
    let mut reader = unsafe { File::from_raw_fd(fds[0]) };
    let writer = unsafe { File::from_raw_fd(write_fd) };

    let pid = spawn::spawn_detached(Path::new("/bin/sleep"), &["30"], Path::new("/")).unwrap();
    drop(writer);

    let mut pfd = libc::pollfd {
        fd: reader.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    let ready = unsafe { libc::poll(&mut pfd, 1, 2000) } == 1;
    let eof = ready && reader.read(&mut [0u8; 1]).map(|n| n == 0).unwrap_or(false);
    let _ = reap::terminate(pid);
    assert!(
        eof,
        "the detached process keeps the pipe (fd {write_fd}) of its starter open"
    );
}
