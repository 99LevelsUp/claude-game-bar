//! The richest glyph step the terminal draws.
//!
//! A status line cannot ask the terminal what it draws, so the step comes from the terminal's
//! identity in the session's environment, checked in this order:
//!
//! - `GAMEBAR_GLYPHS`            an explicit step name always wins
//! - a confirmed step            saved by `claude-game-bar test-card` for the terminal's class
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
//!
//! A confirmed step is saved in the user directory (`glyphs.json`) under the terminal's class
//! ([`terminal_class`]), so it holds for every session in a terminal of that class until it is
//! answered again.

use super::glyphs::{STEPS, step_index};
use crate::dirs::user_dir;
use crate::host::{Host, env_get};
use crate::js::{Obj, Value, js_trim, json_parse, json_stringify};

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

/// A `TERM_PROGRAM` a class may be named after: 1 to 40 of `[a-z0-9._-]`.
fn class_name_ok(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// The class of terminal a session runs in, by the same identity the step is picked by: a
/// multiplexer, the program that names itself (`TERM_PROGRAM`), a known `TERM`, VTE, Windows
/// Terminal, or other. Not the exact environment: `WT_SESSION` is a new id in every tab.
pub fn terminal_class<H: Host + ?Sized>(host: &H) -> String {
    let term = env_str(host, "TERM").to_lowercase();
    if is_multiplexer(host, &term) {
        return "multiplexer".into();
    }
    let program = js_trim(&env_str(host, "TERM_PROGRAM")).to_lowercase();
    if class_name_ok(&program) {
        return program;
    }
    if term_step(&term).is_some() {
        return term;
    }
    if !env_str(host, "VTE_VERSION").is_empty() {
        return "vte".into();
    }
    if !env_str(host, "WT_SESSION").is_empty() {
        return "windows-terminal".into();
    }
    "other".into()
}

/// The file the confirmed steps are kept in.
pub fn glyphs_file<H: Host + ?Sized>(host: &mut H) -> String {
    let dir = user_dir(host);
    host.paths().join(&[&dir, "glyphs.json"])
}

/// The steps the user confirmed, by terminal class: `{ class: step }`, empty when none.
pub fn confirmed_steps<H: Host + ?Sized>(host: &mut H) -> Obj {
    let file = glyphs_file(host);
    let Ok(text) = host.read_text(&file) else {
        return Obj::new();
    };
    match json_parse(&text) {
        Ok(Value::Obj(o)) => match o.at("steps") {
            Value::Obj(steps) => steps.clone(),
            _ => Obj::new(),
        },
        _ => Obj::new(),
    }
}

/// Saves `step` for terminals of class `cls`, or forgets the class's step when `step` is None.
/// The file is removed when no step is left.
pub fn save_confirmed_step<H: Host + ?Sized>(host: &mut H, cls: &str, step: Option<&str>) {
    let mut steps = confirmed_steps(host);
    match step.filter(|s| !s.is_empty()) {
        Some(s) => steps.set(cls, Value::str(s)),
        None => {
            steps.remove(cls);
        }
    }
    let file = glyphs_file(host);
    if steps.is_empty() {
        let _ = host.remove(&file);
        return;
    }
    let dir = host.paths().dirname(&file);
    let _ = host.mkdir_all(&dir);
    let mut whole = Obj::new();
    whole.set("steps", Value::Obj(steps));
    let text = json_stringify(&Value::Obj(whole), "  ").unwrap_or_default() + "\n";
    let _ = host.write(&file, text.as_bytes());
}

/// Forgets every confirmed step (`uninstall`).
pub fn clear_confirmed_steps<H: Host + ?Sized>(host: &mut H) {
    let file = glyphs_file(host);
    let _ = host.remove(&file);
}

/// An answer to the test card's question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Nothing typed: keep the step.
    Keep,
    /// "auto": back to the step the terminal's identity gives.
    Forget,
    /// A step name, in any case.
    Step(String),
    /// Anything else.
    Invalid(String),
}

/// Reads an answer to the test card's question.
pub fn read_answer(answer: Option<&str>) -> Answer {
    let a = js_trim(answer.unwrap_or("")).to_lowercase();
    if a.is_empty() {
        Answer::Keep
    } else if a == "auto" {
        Answer::Forget
    } else if is_step(&a) {
        Answer::Step(a)
    } else {
        Answer::Invalid(a)
    }
}

/// The richest step the session's terminal draws. `confirmed` stands in for the saved steps
/// (tests); None reads them from the user directory, and only when `GAMEBAR_GLYPHS` names no
/// step.
pub fn terminal_step<H: Host + ?Sized>(host: &mut H, confirmed: Option<&Obj>) -> String {
    let over = js_trim(&env_get(host, "GLYPHS").unwrap_or_default()).to_lowercase();
    if is_step(&over) {
        return over;
    }
    let cls = terminal_class(host);
    let saved = match confirmed {
        Some(c) => c.at(&cls).clone(),
        None => confirmed_steps(host).at(&cls).clone(),
    };
    if let Some(s) = saved.as_str().filter(|s| is_step(s)) {
        return s.to_string();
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
pub fn effective_step<H: Host + ?Sized>(host: &mut H, image_step: Option<&str>) -> String {
    let terminal = terminal_step(host, None);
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
        h.set_env("GAMEBAR_USER_DIR", "/user");
        for (k, v) in env {
            h.set_env(k, v);
        }
        h
    }

    fn step(env: &[(&str, &str)]) -> String {
        terminal_step(&mut host(env), None)
    }

    #[test]
    fn the_step_follows_the_terminal() {
        assert_eq!(step(&[]), "half");
        assert_eq!(effective_step(&mut host(&[]), Some("octant")), "half");
        assert_eq!(step(&[("WT_SESSION", "x")]), WINDOWS_TERMINAL_STEP);
        assert_eq!(
            step(&[("WT_SESSION", "x"), ("GAMEBAR_GLYPHS", "sextant")]),
            "sextant"
        );
        assert_eq!(
            effective_step(
                &mut host(&[("WT_SESSION", "x"), ("GAMEBAR_GLYPHS", "sextant")]),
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
            step(&[("GAMEBAR_GLYPHS", "huge"), ("WT_SESSION", "x")]),
            WINDOWS_TERMINAL_STEP
        );
        assert_eq!(step(&[("GAMEBAR_GLYPHS", " Quadrant ")]), "quadrant");
        assert_eq!(
            effective_step(&mut host(&[("TERM", "xterm-kitty")]), Some("quadrant")),
            "quadrant"
        );
        assert_eq!(
            effective_step(&mut host(&[("TERM", "xterm-kitty")]), None),
            "octant"
        );
        // An empty variable is as good as unset.
        assert_eq!(step(&[("WT_SESSION", ""), ("TMUX", "")]), "half");
    }

    #[test]
    fn terminal_classes() {
        let cls = |env: &[(&str, &str)]| terminal_class(&host(env));
        assert_eq!(cls(&[]), "other");
        assert_eq!(cls(&[("WT_SESSION", "a")]), "windows-terminal");
        assert_eq!(cls(&[("WT_SESSION", "b")]), "windows-terminal");
        assert_eq!(cls(&[("VTE_VERSION", "7600")]), "vte");
        assert_eq!(
            cls(&[("WT_SESSION", "x"), ("TERM_PROGRAM", "vscode")]),
            "vscode"
        );
        assert_eq!(cls(&[("TERM_PROGRAM", "iTerm.app")]), "iterm.app");
        assert_eq!(cls(&[("TERM", "xterm-kitty")]), "xterm-kitty");
        assert_eq!(
            cls(&[("WT_SESSION", "x"), ("TMUX", "/tmp/t,1,0")]),
            "multiplexer"
        );
        assert_eq!(cls(&[("TERM_PROGRAM", "../../etc")]), "other");
    }

    fn confirmed(cls: &str, step: &str) -> Obj {
        let mut o = Obj::new();
        o.set(cls, Value::str(step));
        o
    }

    #[test]
    fn a_confirmed_step_comes_after_the_override() {
        let vte = |extra: &[(&str, &str)], c: Obj| {
            let mut env = vec![("VTE_VERSION", "1")];
            env.extend_from_slice(extra);
            terminal_step(&mut host(&env), Some(&c))
        };
        assert_eq!(vte(&[], confirmed("vte", "octant")), "octant");
        assert_eq!(
            terminal_step(
                &mut host(&[("WT_SESSION", "x")]),
                Some(&confirmed("vte", "half"))
            ),
            WINDOWS_TERMINAL_STEP
        );
        assert_eq!(
            vte(
                &[("GAMEBAR_GLYPHS", "quadrant")],
                confirmed("vte", "octant")
            ),
            "quadrant"
        );
        assert_eq!(vte(&[], confirmed("vte", "huge")), "wedge");
        assert_eq!(
            effective_step(&mut host(&[("VTE_VERSION", "1")]), Some("sextant")),
            "sextant"
        );
    }

    #[test]
    fn confirmed_steps_are_saved_read_and_forgotten() {
        let mut h = host(&[("VTE_VERSION", "1")]);
        assert!(confirmed_steps(&mut h).is_empty());
        assert_eq!(terminal_step(&mut h, None), "wedge");
        save_confirmed_step(&mut h, "vte", Some("octant"));
        save_confirmed_step(&mut h, "windows-terminal", Some("sextant"));
        assert_eq!(terminal_step(&mut h, None), "octant");
        h.set_env("VTE_VERSION", "");
        h.set_env("WT_SESSION", "x");
        assert_eq!(terminal_step(&mut h, None), "sextant");
        h.set_env("WT_SESSION", "");
        h.set_env("VTE_VERSION", "1");
        save_confirmed_step(&mut h, "vte", None);
        assert_eq!(terminal_step(&mut h, None), "wedge");
        let left = json_stringify(&Value::Obj(confirmed_steps(&mut h)), "").unwrap();
        assert_eq!(left, r#"{"windows-terminal":"sextant"}"#);
        clear_confirmed_steps(&mut h);
        let file = glyphs_file(&mut h);
        assert!(!h.exists(&file));

        save_confirmed_step(&mut h, "vte", Some("octant"));
        let text = h.read_text(&file).unwrap();
        assert_eq!(text, "{\n  \"steps\": {\n    \"vte\": \"octant\"\n  }\n}\n");
        save_confirmed_step(&mut h, "vte", None);
        assert!(!h.exists(&file));

        // A file that is not JSON, or whose steps are not an object, confirms nothing.
        h.put(&file, b"{not json");
        assert!(confirmed_steps(&mut h).is_empty());
        h.put(&file, br#"{"steps":["octant"]}"#);
        assert!(confirmed_steps(&mut h).is_empty());
    }

    #[test]
    fn test_card_answers() {
        assert_eq!(read_answer(Some("")), Answer::Keep);
        assert_eq!(read_answer(Some("  ")), Answer::Keep);
        assert_eq!(read_answer(None), Answer::Keep);
        assert_eq!(read_answer(Some(" Octant ")), Answer::Step("octant".into()));
        assert_eq!(read_answer(Some("auto")), Answer::Forget);
        assert_eq!(read_answer(Some("huge")), Answer::Invalid("huge".into()));
    }
}
