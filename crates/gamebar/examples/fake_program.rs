//! A program for the tests that stands in for Claude Code or for a released binary: it writes its
//! arguments down, a line for each start, and fails at those that the file beside it names.
//!
//! What it writes goes into `FAKE_PROGRAM_LOG`, or else beside it.

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let exe = std::env::current_exe().unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let line = args.join("|");
    let log = std::env::var_os("FAKE_PROGRAM_LOG").map(Into::into);
    let log = log.unwrap_or_else(|| exe.with_extension("log"));
    let mut log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(log)
        .unwrap();
    writeln!(log, "{line}").unwrap();
    let fails = std::fs::read_to_string(exe.with_extension("fails")).unwrap_or_default();
    ExitCode::from(u8::from(fails.lines().any(|start| line.starts_with(start))))
}
