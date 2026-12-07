//! The claude-game-bar binary. It only answers `--version` until the modes land.

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("claude-game-bar {VERSION}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("claude-game-bar {VERSION}: only --version is supported yet");
            ExitCode::from(2)
        }
    }
}
