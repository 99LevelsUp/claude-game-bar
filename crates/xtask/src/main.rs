//! Developer and release helpers for claude-game-bar, run as `cargo xtask <command>`.
//!
//! - `measure`: what N per-session bar processes cost in CPU and memory.
//! - `spawn-loop`: starts the binary a file names every few milliseconds and counts failed
//!   starts, for checking that a settings switch never breaks a start.

use std::process::ExitCode;

mod args;
mod measure_bar;
mod spawn_loop;

const USAGE: &str = "usage: cargo xtask <measure|spawn-loop> [options]
  measure     per-session bar processes' cost; `cargo xtask measure --help` lists its options
  spawn-loop  repeated starts of the binary a file names; `cargo xtask spawn-loop --help`";

fn main() -> ExitCode {
    let mut argv = std::env::args().skip(1);
    let cmd = argv.next();
    let rest: Vec<String> = argv.collect();
    let result = match cmd.as_deref() {
        Some("measure") => measure_bar::run(&rest),
        Some("spawn-loop") => spawn_loop::run(&rest),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}
