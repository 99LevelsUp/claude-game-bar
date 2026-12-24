//! Developer and release helpers for claude-game-bar, run as `cargo xtask <command>`.
//!
//! - `measure`: what N per-session bar processes cost in CPU and memory.

use std::process::ExitCode;

mod args;
mod measure_bar;

const USAGE: &str = "usage: cargo xtask measure [options]
  measure  per-session bar processes' cost; `cargo xtask measure --help` lists its options";

fn main() -> ExitCode {
    let mut argv = std::env::args().skip(1);
    let cmd = argv.next();
    let rest: Vec<String> = argv.collect();
    let result = match cmd.as_deref() {
        Some("measure") => measure_bar::run(&rest),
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
