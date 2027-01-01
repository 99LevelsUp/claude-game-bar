//! Developer and release helpers for claude-game-bar, run as `cargo xtask <command>`.
//!
//! - `measure`: what N per-session bar processes cost in CPU and memory.
//! - `golden`: what the skins of this repository show, compared with what they showed.
//! - `preview`: what the settings window shows of the skins of this repository.
//! - `sweep`: a skin at every size.
//! - `skins`: the packages of the skins, for their release.
//! - `release`: the signed files of a release of the bar.

use std::process::ExitCode;

mod args;
#[cfg(test)]
mod doom;
mod frames;
mod golden;
mod measure_bar;
#[cfg(test)]
mod minecraft;
#[cfg(test)]
mod play;
mod preview;
mod release;
mod skins;
mod sweep;
#[cfg(test)]
mod test_skin;

const USAGE: &str = "usage: cargo xtask measure|golden|preview|sweep|skins|release [options]
  measure  per-session bar processes' cost; `cargo xtask measure --help` lists its options
  golden   the golden frames: check, show, accept or rects
  preview  the previews of the skins
  sweep    a skin at every size
  skins    packs the skins that are not published yet
  release  signs the files of a release, or makes the key";

fn main() -> ExitCode {
    let mut argv = std::env::args().skip(1);
    let cmd = argv.next();
    let rest: Vec<String> = argv.collect();
    let result = match cmd.as_deref() {
        Some("measure") => measure_bar::run(&rest),
        Some("golden") => golden::run(&rest),
        Some("preview") => preview::run(&rest),
        Some("sweep") => sweep::run(&rest),
        Some("skins") => skins::run(&rest),
        Some("release") => release::run(&rest),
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
