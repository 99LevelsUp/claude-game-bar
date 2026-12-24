//! The richest glyph step the terminal draws.
//!
//! A status line cannot ask the terminal what it draws, so the step comes from the terminal's
//! identity in the session's environment, checked in this order:
//!
//! - `GAMEBAR_GLYPHS`            an explicit step name always wins
//! - `TMUX`, `TERM=screen*/tmux*`  a multiplexer hides the real terminal: half blocks
//! - `TERM_PROGRAM`, `TERM`      terminals known to draw the legacy-computing glyphs themselves
//! - `VTE_VERSION`               VTE terminals (GNOME Terminal and others): up to wedges
//! - `WT_SESSION`                Windows Terminal: the step its test card passed on the owner's PC
//! - anything else               half blocks, which every font draws (the Windows console host too)
//!
//! The terminal-specific variables come before `WT_SESSION` because every process started from
//! a Windows Terminal tab inherits it, VS Code included, while Windows Terminal itself sets no
//! `TERM_PROGRAM`. VTE gets wedges, not octants: the VTE release that started drawing octants
//! itself could not be confirmed, and `GAMEBAR_GLYPHS=octant` turns them on.

use super::glyphs::{STEPS, step_index};
use crate::host::{Host, env_get};
use crate::js::js_trim;

/// Windows Terminal draws every step of the test card correctly.
pub const WINDOWS_TERMINAL_STEP: &str = "octant";

/// `TERM_PROGRAM` values (lower case) of terminals known to draw more than half blocks.
fn program_step(program: &str) -> Option<&'static str> {
    match program {
        "vscode" | "wezterm" => Some("wedge"),
        "ghostty" => Some("octant"),
        _ => None,
    }
}

/// `TERM` values of terminals known to draw octants.
fn term_step(term: &str) -> Option<&'static str> {
    match term {
        "xterm-kitty" | "xterm-ghostty" => Some("octant"),
        _ => None,
    }
}

/// `String(env[key] || "")`: unset and empty alike.
fn env_str<H: Host + ?Sized>(host: &H, key: &str) -> String {
    host.env(key).unwrap_or_default()
}

fn is_multiplexer<H: Host + ?Sized>(host: &H, term: &str) -> bool {
    !env_str(host, "TMUX").is_empty() || term.starts_with("screen") || term.starts_with("tmux")
}

fn is_step(s: &str) -> bool {
    STEPS.contains(&s)
}

/// The richest step the session's terminal draws.
pub fn terminal_step<H: Host + ?Sized>(host: &H) -> String {
    let over = js_trim(&env_get(host, "GLYPHS").unwrap_or_default()).to_lowercase();
    if is_step(&over) {
        return over;
    }
    let term = env_str(host, "TERM").to_lowercase();
    if is_multiplexer(host, &term) {
        return "half".into();
    }
    if let Some(s) = program_step(&env_str(host, "TERM_PROGRAM").to_lowercase()) {
        return s.into();
    }
    if let Some(s) = term_step(&term) {
        return s.into();
    }
    if !env_str(host, "VTE_VERSION").is_empty() {
        return "wedge".into();
    }
    if !env_str(host, "WT_SESSION").is_empty() {
        return WINDOWS_TERMINAL_STEP.into();
    }
    "half".into()
}

/// The step an image is drawn with: its own step, never above what the terminal draws. An image
/// that names no step (or an unknown one) may use everything the terminal allows.
pub fn effective_step<H: Host + ?Sized>(host: &H, image_step: Option<&str>) -> String {
    let terminal = terminal_step(host);
    match image_step {
        Some(own) if step_index(own) >= 0 && step_index(own) < step_index(&terminal) => {
            own.to_string()
        }
        _ => terminal,
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_host::MemHost;
    use super::*;

    fn host(env: &[(&str, &str)]) -> MemHost {
        let mut h = MemHost::new();
        for (k, v) in env {
            h.set_env(k, v);
        }
        h
    }

    fn step(env: &[(&str, &str)]) -> String {
        terminal_step(&host(env))
    }

    #[test]
    fn the_step_follows_the_terminal() {
        assert_eq!(step(&[]), "half");
        assert_eq!(effective_step(&host(&[]), Some("octant")), "half");
        assert_eq!(step(&[("WT_SESSION", "x")]), WINDOWS_TERMINAL_STEP);
        assert_eq!(
            step(&[("WT_SESSION", "x"), ("GAMEBAR_GLYPHS", "sextant")]),
            "sextant"
        );
        assert_eq!(
            effective_step(
                &host(&[("WT_SESSION", "x"), ("GAMEBAR_GLYPHS", "sextant")]),
                Some("octant")
            ),
            "sextant"
        );
        assert_eq!(
            step(&[("WT_SESSION", "x"), ("TMUX", "/tmp/tmux-1/default,1,0")]),
            "half"
        );
        assert_eq!(step(&[("TERM", "screen-256color")]), "half");
        assert_eq!(
            step(&[("WT_SESSION", "x"), ("TERM_PROGRAM", "vscode")]),
            "wedge"
        );
        assert_eq!(step(&[("TERM_PROGRAM", "vscode")]), "wedge");
        assert_eq!(step(&[("TERM_PROGRAM", "WezTerm")]), "wedge");
        assert_eq!(step(&[("TERM_PROGRAM", "ghostty")]), "octant");
        assert_eq!(step(&[("TERM", "xterm-kitty")]), "octant");
        assert_eq!(step(&[("VTE_VERSION", "7600")]), "wedge");
        assert_eq!(
            effective_step(&host(&[("VTE_VERSION", "1")]), Some("sextant")),
            "sextant"
        );
        assert_eq!(
            step(&[("GAMEBAR_GLYPHS", "huge"), ("WT_SESSION", "x")]),
            WINDOWS_TERMINAL_STEP
        );
        assert_eq!(step(&[("GAMEBAR_GLYPHS", " Quadrant ")]), "quadrant");
        assert_eq!(
            effective_step(&host(&[("TERM", "xterm-kitty")]), Some("quadrant")),
            "quadrant"
        );
        assert_eq!(
            effective_step(&host(&[("TERM", "xterm-kitty")]), None),
            "octant"
        );
        // An empty variable is as good as unset.
        assert_eq!(step(&[("WT_SESSION", ""), ("TMUX", "")]), "half");
    }
}
