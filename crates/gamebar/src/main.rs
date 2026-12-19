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
        // Run in place of the old status line: removes the old wiring once the plugin takes over.
        [mode] if mode == "retire-3x" => gamebar::retire::run(),
        _ => {
            eprintln!("claude-game-bar {VERSION}: only --version is supported yet");
            ExitCode::from(2)
        }
    }
}
