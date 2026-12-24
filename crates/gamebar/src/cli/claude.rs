//! Claude Code's own commands for plugins.
//!
//! Claude Code is started only as a program, directly. An installation by npm has a script in its
//! place (`claude.cmd`, or one that names its interpreter), which would need a shell: then nothing
//! is started, and the user gets the commands to run.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::say;
use crate::install::verify::REPOSITORY;

const MARKETPLACE: &str = "game-bar";
const PLUGIN: &str = "game-bar@game-bar";

/// What makes the plugin of this repository's marketplace installed, at its newest version, with the
/// install directory `install_dir`. All of it can be done again.
pub fn to_install(install_dir: &Path) -> Vec<Vec<String>> {
    let option = format!("installDir={}", install_dir.display());
    commands(&[
        &["marketplace", "add", REPOSITORY],
        // One that was added before is not looked up again by itself, nor is its plugin updated.
        &["marketplace", "update", MARKETPLACE],
        &["install", PLUGIN, "--config", &option],
        &["update", PLUGIN],
    ])
}

pub fn to_uninstall() -> Vec<Vec<String>> {
    commands(&[
        &["uninstall", PLUGIN],
        &["marketplace", "remove", MARKETPLACE],
    ])
}

fn commands(all: &[&[&str]]) -> Vec<Vec<String>> {
    let command = |args: &&[&str]| {
        let args = args.iter().map(|&a| a.to_owned());
        std::iter::once("plugin".to_owned()).chain(args).collect()
    };
    all.iter().map(command).collect()
}

/// The program `claude` in the folders of `path`.
pub fn find(path: &OsStr) -> Option<PathBuf> {
    let name = format!("claude{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(path)
        // A relative one depends on where the user is just now.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&name))
        .find(|file| is_program(file))
}

fn is_program(file: &Path) -> bool {
    let magic: &[u8] = if cfg!(windows) { b"MZ" } else { b"\x7fELF" };
    let mut start = vec![0; magic.len()];
    let is_file = std::fs::metadata(file).is_ok_and(|m| m.is_file());
    is_file
        && File::open(file).is_ok_and(|mut f| f.read_exact(&mut start).is_ok())
        && start == magic
}

/// Has Claude Code, looked for in `path`, do `commands`, and tells the user which of them are left
/// to them. Returns whether none is.
pub fn run(path: &OsStr, commands: Vec<Vec<String>>, out: &mut dyn Write) -> bool {
    let Some(claude) = find(path) else {
        say(
            out,
            "Claude Code is not here as a program of its own. Run this yourself:",
        );
        tell(&commands, out);
        return false;
    };
    let is_done = |args: &Vec<String>| {
        let mut command = Command::new(&claude);
        // What it says is for the user.
        let status = command.args(args).stdin(Stdio::null()).status();
        status.is_ok_and(|s| s.success())
    };
    let failed: Vec<_> = commands.into_iter().filter(|c| !is_done(c)).collect();
    if !failed.is_empty() {
        say(
            out,
            "Claude Code failed at this. Run it yourself when the reason is gone:",
        );
        tell(&failed, out);
    }
    failed.is_empty()
}

fn tell(commands: &[Vec<String>], out: &mut dyn Write) {
    for command in commands {
        let args: Vec<String> = command.iter().map(|a| quoted(a)).collect();
        say(out, &format!("  claude {}", args.join(" ")));
    }
}

/// `arg` as a shell takes it.
fn quoted(arg: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "@/._=:-".contains(c);
    if arg.chars().all(is_plain) {
        arg.to_owned()
    } else if cfg!(windows) {
        format!("\"{arg}\"")
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}
