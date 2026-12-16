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
        [mode] if mode == "daemon" => gamebar::daemon::run(),
        [mode] if mode == "mod-bridge" => gamebar::bridge::run(),
        // Hidden: the short-lived intermediate through which a bridge starts the daemon.
        [mode] if mode == gamebar::bridge::start::INTERMEDIATE_MODE => {
            gamebar::bridge::start::run_intermediate()
        }
        // Hidden measurement modes: a native tick and daemon that exchange a fixed frame.
        [mode] if mode == "probe-tick" => gamebar::probe::run_tick(),
        [mode] if mode == "probe-daemon" => gamebar::probe::run_daemon(),
        _ => {
            eprintln!("claude-game-bar {VERSION}: only --version is supported yet");
            ExitCode::from(2)
        }
    }
}
