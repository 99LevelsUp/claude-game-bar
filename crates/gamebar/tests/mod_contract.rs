//! The Claude Code mod and this binary must agree on a few constants, and the mod's own test
//! harness can read neither its manifest nor a file. These tests read the mod's sources and keep
//! the two sides in step:
//!
//! - the mod names its version twice, in its manifest and in the hello its hooks module sends, and
//!   both must be the binary's own version: a process whose version is not the one the mod wants
//!   looks for that version's binary and draws as behind until it finds one;
//! - the marketplace names the tag of that version, never a branch: what it names is what users run;
//! - the mod reads each forwarded setting by a literal name, so its list must be the binary's
//!   [`FORWARDED_ENV`], and both must be the per-session settings the product documents;
//! - both sides name the line protocol they speak, and a bump on one side alone would leave every
//!   session on its mismatch notice;
//! - the manifest's Claude Code floor must read as `>=X.Y.Z`, and CI tests the mod on that version.

use std::collections::BTreeSet;

use gamebar::bar::lines::PROTOCOL;
use gamebar::host::FORWARDED_ENV;

const MANIFEST: &str = include_str!("../../../mod/.claude-plugin/plugin.json");
const HOOKS: &str = include_str!("../../../mod/hooks/index.ts");

const INSTALL: &str = include_str!("../../../mod/hooks/install.ts");

fn manifest() -> serde_json::Value {
    serde_json::from_str(MANIFEST).expect("mod/.claude-plugin/plugin.json parses")
}

/// The value of the hooks module's top-level `const <name> = <value>` line, without quotes.
fn hooks_const(name: &str) -> String {
    let prefix = format!("const {name} = ");
    let line = HOOKS
        .lines()
        .map(str::trim_end)
        .find(|l| l.starts_with(&prefix))
        .unwrap_or_else(|| panic!("mod/hooks/index.ts declares no `const {name}`"));
    line[prefix.len()..].trim_matches('\'').to_string()
}

#[test]
fn the_mod_the_manifest_and_the_binary_share_one_version() {
    let manifest = manifest();
    let declared = manifest["version"]
        .as_str()
        .expect("the manifest names a version");
    assert_eq!(
        hooks_const("VERSION"),
        declared,
        "the hello's version is the manifest's"
    );
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        declared,
        "the binary's version is the manifest's"
    );
}

#[test]
fn the_marketplace_names_the_tag_of_this_version() {
    let text = include_str!("../../../.claude-plugin/marketplace.json");
    let marketplace: serde_json::Value = serde_json::from_str(text).unwrap();
    let plugins = marketplace["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0]["name"], manifest()["name"]);
    let source = &plugins[0]["source"];
    let tag = concat!("v", env!("CARGO_PKG_VERSION"));
    assert_eq!(source["ref"], tag);
    assert_eq!(source["path"], "mod");
    assert_eq!(
        source["url"],
        "https://github.com/99LevelsUp/claude-game-bar.git"
    );
}

/// The command that a notice names must be there.
#[test]
fn the_mod_and_the_binary_name_the_same_install_scripts() {
    let from = gamebar::install::verify::download_url("${version}");
    assert!(INSTALL.contains(&format!("const from = `{from}`")));
    for command in [
        "`irm ${from}/install.ps1 | iex`",
        "`curl -fsSL ${from}/install.sh | sh`",
    ] {
        assert!(INSTALL.contains(command), "{command}");
    }
}

#[test]
fn the_mod_forwards_the_settings_the_binary_reads() {
    let settings = BTreeSet::from([
        "GAMEBAR_SKIN",
        "GAMEBAR_MAX_ROWS",
        "GAMEBAR_GLYPHS",
        "GAMEBAR_JOINED_EMOJI",
        "TERM",
        "TERM_PROGRAM",
        "TMUX",
        "VTE_VERSION",
        "WT_SESSION",
        "SSH_CONNECTION",
        "SSH_TTY",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_CODE_TASK_LIST_ID",
        "CLAUDE_CODE_EFFORT_LEVEL",
    ]);
    let binary: BTreeSet<&str> = FORWARDED_ENV.iter().copied().collect();
    assert_eq!(binary, settings, "the per-session settings, no others");
    assert_eq!(binary.len(), FORWARDED_ENV.len(), "no name twice");
    let mut module = BTreeSet::new();
    for piece in HOOKS.split("$.env.get('").skip(1) {
        let name = piece.split('\'').next().unwrap_or_default();
        module.insert(name);
    }
    assert_eq!(
        module, binary,
        "the mod's $.env.get names are the binary's FORWARDED_ENV"
    );
}

#[test]
fn the_mod_and_the_binary_speak_one_protocol() {
    let declared: u64 = hooks_const("PROTOCOL")
        .parse()
        .expect("the mod's PROTOCOL is a number");
    assert_eq!(declared, PROTOCOL);
}

#[test]
fn the_manifest_floor_reads_as_a_lowest_version() {
    let manifest = manifest();
    let floor = manifest["engines"]["claude-code"]
        .as_str()
        .expect("the manifest names a Claude Code floor");
    let version = floor
        .strip_prefix(">=")
        .unwrap_or_else(|| panic!("{floor} starts with >="));
    let parts: Vec<&str> = version.split('.').collect();
    assert!(
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
        "{floor} reads as >=X.Y.Z"
    );
}

#[test]
fn the_mod_is_tested_on_the_oldest_claude_code_it_allows() {
    let manifest = manifest();
    let floor = manifest["engines"]["claude-code"].as_str().unwrap();
    let workflow = include_str!("../../../.github/workflows/rust.yml");
    let oldest = format!("claude: [\"{}\",", floor.trim_start_matches(">="));
    assert!(workflow.contains(&oldest), "{oldest}");
}
