//! The claude-game-bar binary.

use std::process::ExitCode;

use gamebar::VERSION;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("claude-game-bar {VERSION}");
            ExitCode::SUCCESS
        }
        // One session's bar, the child the Claude Code mod holds.
        [mode] if mode == "bar" => gamebar::bar::run(),
        [command] if command == "install" => gamebar::cli::run(gamebar::cli::install),
        [command] if command == "uninstall" => gamebar::cli::run(gamebar::cli::uninstall),
        _ => {
            eprintln!("claude-game-bar {VERSION}: expected install, uninstall, bar or --version");
            ExitCode::from(2)
        }
    }
}
