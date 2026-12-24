//! The machine's readings the live host answers: per-core CPU times, memory, disk use and the
//! local time. Each reads what Node's `os` and `fs` read (through libuv), so the values
//! mean what they mean in the recorded corpus:
//!
//! - CPU times are Node's `os.cpus()` times in milliseconds: `total` is the sum of user, nice,
//!   sys, idle and irq, `idle` the idle time. Linux reads the `cpuN` lines of `/proc/stat`
//!   (iowait, softirq and steal are left out, as libuv leaves them out); Windows reads the
//!   per-processor times of `NtQuerySystemInformation(SystemProcessorPerformanceInformation)`
//!   (kernel time includes the idle time, so sys is kernel minus idle; nice is 0).
//! - Memory is `os.freemem()` and `os.totalmem()` in bytes: `MemAvailable` and `MemTotal` of
//!   `/proc/meminfo`, or `ullAvailPhys` and `ullTotalPhys` of `GlobalMemoryStatusEx`.
//! - Disk use is `fs.statfsSync`'s `blocks` and `bfree`: `statvfs` on unix; on Windows the total
//!   bytes and the bytes available to this user of `GetDiskFreeSpaceExW`, one byte to a block (only
//!   their ratio is used).
//! - The local time comes from the operating system's own time zone rules.

use std::io;
use std::path::Path;

/// One core's cumulative times in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreTimes {
    pub total: f64,
    pub idle: f64,
}

/// Each core's times from the text of `/proc/stat`, `ms_per_tick` milliseconds to a tick (libuv's
/// whole-number `1000 / sysconf(_SC_CLK_TCK)`). The aggregate `cpu` line is skipped.
#[cfg(any(unix, test))]
pub(crate) fn parse_proc_stat(text: &str, ms_per_tick: u64) -> Vec<CoreTimes> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("cpu")?;
            let (num, fields) = rest.split_once(' ')?;
            if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let f: Vec<u64> = fields
                .split_whitespace()
                .take(6)
                .map(|s| s.parse().ok())
                .collect::<Option<_>>()?;
            if f.len() < 6 {
                return None;
            }
            let ms = |t: u64| t.saturating_mul(ms_per_tick) as f64;
            let [user, nice, sys, idle, _iowait, irq] =
                [f[0], f[1], f[2], f[3], f[4], f[5]].map(ms);
            Some(CoreTimes {
                total: user + nice + sys + idle + irq,
                idle,
            })
        })
        .collect()
}

/// `(free, total)` in bytes from the text of `/proc/meminfo`, or None when either is missing.
#[cfg(any(unix, test))]
pub(crate) fn parse_meminfo(text: &str) -> Option<(f64, f64)> {
    let field = |name: &str| {
        text.lines().find_map(|l| {
            let rest = l.strip_prefix(name)?.strip_prefix(':')?;
            let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kb as f64 * 1024.0)
        })
    };
    Some((field("MemAvailable")?, field("MemTotal")?))
}

/// The local time of day at `secs` (seconds since the epoch) in seconds since midnight.
pub fn time_of_day(secs: i64) -> io::Result<i64> {
    imp::time_of_day(secs)
}

/// The local time's offset from UTC in seconds at `secs`, east positive.
pub fn utc_offset(secs: i64) -> io::Result<i64> {
    imp::utc_offset(secs)
}

/// Each logical core's cumulative times.
pub fn cpu_times() -> io::Result<Vec<CoreTimes>> {
    imp::cpu_times()
}

/// `(free, total)` physical memory in bytes.
pub fn memory() -> io::Result<(f64, f64)> {
    imp::memory()
}

/// `(blocks, bfree)` of the file system holding `dir`.
pub fn disk(dir: &Path) -> io::Result<(f64, f64)> {
    imp::disk(dir)
}

#[cfg(unix)]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::{CoreTimes, parse_meminfo, parse_proc_stat};

    fn local(secs: i64) -> io::Result<libc::tm> {
        let t = secs as libc::time_t;
        // SAFETY: a zeroed tm is a valid out value; localtime_r writes it and returns null on
        // failure.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(tm)
    }

    pub(super) fn time_of_day(secs: i64) -> io::Result<i64> {
        let tm = local(secs)?;
        Ok(i64::from(tm.tm_hour) * 3600 + i64::from(tm.tm_min) * 60 + i64::from(tm.tm_sec))
    }

    pub(super) fn utc_offset(secs: i64) -> io::Result<i64> {
        // c_long is i64 only on 64-bit targets.
        #[allow(clippy::unnecessary_cast)]
        let offset = local(secs)?.tm_gmtoff as i64;
        Ok(offset)
    }

    pub(super) fn cpu_times() -> io::Result<Vec<CoreTimes>> {
        let text = std::fs::read_to_string("/proc/stat")?;
        // SAFETY: sysconf has no preconditions.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if ticks <= 0 {
            return Err(io::Error::other("no clock tick rate"));
        }
        let cores = parse_proc_stat(&text, 1000 / ticks as u64);
        if cores.is_empty() {
            return Err(io::Error::other("no cpu lines in /proc/stat"));
        }
        Ok(cores)
    }

    /// libuv's rule: `MemAvailable` and `MemTotal` from /proc/meminfo, else the kernel's free and
    /// total pages from `sysinfo`.
    pub(super) fn memory() -> io::Result<(f64, f64)> {
        let figures = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| parse_meminfo(&text));
        match figures {
            Some(m) => Ok(m),
            None => sysinfo_memory(),
        }
    }

    #[cfg(target_os = "linux")]
    fn sysinfo_memory() -> io::Result<(f64, f64)> {
        // SAFETY: a zeroed sysinfo is a valid out value; sysinfo fills it on success.
        let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
        if unsafe { libc::sysinfo(&mut info) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let unit = f64::from(info.mem_unit);
        Ok((info.freeram as f64 * unit, info.totalram as f64 * unit))
    }

    #[cfg(not(target_os = "linux"))]
    fn sysinfo_memory() -> io::Result<(f64, f64)> {
        Err(io::Error::other("no memory figures in /proc/meminfo"))
    }

    pub(super) fn disk(dir: &Path) -> io::Result<(f64, f64)> {
        let c = CString::new(dir.as_os_str().as_bytes())?;
        // SAFETY: a zeroed statvfs is a valid out value; statvfs fills it on success.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((st.f_blocks as f64, st.f_bfree as f64))
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    };
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_sys::Win32::System::SystemInformation::{
        GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
    };
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, GetTimeZoneInformation, SystemTimeToTzSpecificLocalTime,
        TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION,
    };
    use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;

    use super::CoreTimes;

    /// Seconds from 1601-01-01 (the FILETIME epoch) to 1970-01-01.
    const FILETIME_EPOCH_S: i64 = 11_644_473_600;
    const TIME_ZONE_ID_STANDARD: u32 = 1;
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

    pub(super) fn time_of_day(secs: i64) -> io::Result<i64> {
        let ticks = secs
            .checked_add(FILETIME_EPOCH_S)
            .and_then(|s| s.checked_mul(10_000_000))
            .filter(|t| *t >= 0)
            .ok_or_else(|| io::Error::other("a time out of range"))?;
        let ft = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        // SAFETY: valid pointers to initialised values; a null zone means the current one.
        let ok = unsafe {
            FileTimeToSystemTime(&ft, &mut utc) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
        };
        if !ok {
            return Err(io::Error::last_os_error());
        }
        Ok(
            i64::from(local.wHour) * 3600
                + i64::from(local.wMinute) * 60
                + i64::from(local.wSecond),
        )
    }

    /// The current offset: Windows keeps one zone's rules, and the bias in force now is the one
    /// `GetTimeZoneInformation` names, whatever `secs` is.
    pub(super) fn utc_offset(_secs: i64) -> io::Result<i64> {
        let mut tz = TIME_ZONE_INFORMATION::default();
        // SAFETY: a valid pointer to an initialised value.
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        // A bias is in minutes west of UTC: UTC = local + bias.
        let bias = match id {
            TIME_ZONE_ID_INVALID => return Err(io::Error::last_os_error()),
            TIME_ZONE_ID_STANDARD => tz.Bias + tz.StandardBias,
            TIME_ZONE_ID_DAYLIGHT => tz.Bias + tz.DaylightBias,
            _ => tz.Bias,
        };
        Ok(-i64::from(bias) * 60)
    }

    pub(super) fn cpu_times() -> io::Result<Vec<CoreTimes>> {
        let mut info = SYSTEM_INFO::default();
        // SAFETY: a valid pointer to an initialised value.
        unsafe { GetSystemInfo(&mut info) };
        let n = info.dwNumberOfProcessors as usize;
        if n == 0 {
            return Err(io::Error::other("no processors"));
        }
        let item = std::mem::size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        let mut buf = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); n];
        let mut got = 0u32;
        // SAFETY: the buffer holds `n` entries of the class's struct, and its size says so.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                buf.as_mut_ptr().cast(),
                (n * item) as u32,
                &mut got,
            )
        };
        if status < 0 {
            return Err(io::Error::other(format!(
                "NtQuerySystemInformation failed: {status:#x}"
            )));
        }
        buf.truncate(got as usize / item);
        // libuv's split, each part in whole milliseconds: user, sys (kernel time less the idle
        // time it includes), idle and irq (the interrupt time, the second reserved field).
        let ms = |t: i64| (t / 10_000) as f64;
        Ok(buf
            .iter()
            .map(|p| {
                let idle = ms(p.IdleTime);
                CoreTimes {
                    total: ms(p.UserTime)
                        + ms(p.KernelTime - p.IdleTime)
                        + idle
                        + ms(p.Reserved1[1]),
                    idle,
                }
            })
            .collect())
    }

    pub(super) fn memory() -> io::Result<(f64, f64)> {
        let mut m = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: a valid pointer to an initialised value with its length set.
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((m.ullAvailPhys as f64, m.ullTotalPhys as f64))
    }

    pub(super) fn disk(dir: &Path) -> io::Result<(f64, f64)> {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let (mut avail, mut total) = (0u64, 0u64);
        // SAFETY: a null-terminated wide path and valid pointers; the total free bytes are not asked
        // for (null is allowed).
        if unsafe {
            GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, std::ptr::null_mut())
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // libuv reads `GetDiskFreeSpaceW`, whose free clusters are those available to this user
        // (per-user quotas included): the bytes available to the caller.
        Ok((total as f64, avail as f64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_gives_each_core_as_libuv_reads_it() {
        let text = "cpu  10 20 30 40 50 60 70 80 0 0\n\
                    cpu0 1 2 3 4 5 6 7 8 0 0\n\
                    cpu1 10 0 0 90 100 0 1000 0 0 0\n\
                    intr 1 2 3\n\
                    cpux 1 2 3 4 5 6\n";
        let cores = parse_proc_stat(text, 10);
        assert_eq!(
            cores,
            [
                // user + nice + sys + idle + irq; iowait (5) and softirq (7) left out
                CoreTimes {
                    total: (1 + 2 + 3 + 4 + 6) as f64 * 10.0,
                    idle: 40.0
                },
                CoreTimes {
                    total: 1000.0,
                    idle: 900.0
                },
            ]
        );
    }

    #[test]
    fn meminfo_gives_available_and_total_bytes() {
        let text = "MemTotal:       16000 kB\nMemFree:         1000 kB\nMemAvailable:    4000 kB\n";
        assert_eq!(
            parse_meminfo(text),
            Some((4000.0 * 1024.0, 16000.0 * 1024.0))
        );
        assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
    }
}
