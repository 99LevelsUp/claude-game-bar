use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

#[test]
fn version_flag_prints_name_and_version() {
    let out = Command::new(BIN).arg("--version").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        text.trim_end(),
        format!("claude-game-bar {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn any_other_argument_fails() {
    for mode in ["tick", "retire-3x"] {
        let out = Command::new(BIN).arg(mode).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{mode}");
        assert!(out.stdout.is_empty(), "{mode}");
    }
}
