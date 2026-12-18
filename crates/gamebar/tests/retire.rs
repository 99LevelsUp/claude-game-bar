//! `claude-game-bar retire-3x`, run as Claude Code runs a status line: the payload on stdin, the
//! line it prints on stdout. Every test works in its own temporary directory, with the home, the
//! Claude config home and the user directory pointed there, so no real settings file is touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

/// The 3.x hook events, each of which 3.x wired.
const EVENTS: [&str; 11] = [
    "SessionStart",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionDenied",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "SessionEnd",
];

/// A version the mod accepts and one it does not.
const NEW_CC: &str = "2.9.0";
const OLD_CC: &str = "2.1.90";

struct Sandbox {
    root: tempfile::TempDir,
}

/// A path with forward slashes, as 3.x writes the paths in its commands.
fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

impl Sandbox {
    fn new() -> Sandbox {
        let root = tempfile::Builder::new()
            .prefix("gamebar-retire-test-")
            .tempdir()
            .unwrap();
        let sb = Sandbox { root };
        for d in [
            sb.home(),
            sb.config(),
            sb.user(),
            sb.project().join(".claude"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        sb.package("pkg", "claude-game-bar");
        sb.package("other", "other-tool");
        sb
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn home(&self) -> PathBuf {
        self.path("home")
    }

    fn config(&self) -> PathBuf {
        self.path("cfg")
    }

    fn user(&self) -> PathBuf {
        self.path("user")
    }

    fn project(&self) -> PathBuf {
        self.path("project")
    }

    fn user_settings(&self) -> PathBuf {
        self.config().join("settings.json")
    }

    /// A package folder `dir` named `name`, holding 3.x's scripts.
    fn package(&self, dir: &str, name: &str) {
        let root = self.path(dir);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("package.json"),
            json!({ "name": name }).to_string(),
        )
        .unwrap();
        for script in ["hook.js", "gamebar-client.sh", "statusline.js"] {
            std::fs::write(root.join("src").join(script), "").unwrap();
        }
    }

    fn script(&self, dir: &str, script: &str) -> String {
        slash(&self.path(dir).join("src").join(script))
    }

    /// Settings as 3.x wrote them: its status line and its hook on every event, plus the user's
    /// own hook, another package's hook with a script of the same name, a skin and the plugin.
    fn settings_3x(&self) -> Value {
        let mut hooks = serde_json::Map::new();
        for ev in EVENTS {
            let mut entry = json!({ "type": "command", "command": "node", "args": [self.script("pkg", "hook.js")] });
            if ev != "SessionEnd" {
                entry["async"] = json!(true);
            }
            hooks.insert(ev.to_owned(), json!([{ "hooks": [entry] }]));
        }
        hooks["PreToolUse"].as_array_mut().unwrap().push(
            json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "echo done" }] }),
        );
        hooks["Stop"].as_array_mut().unwrap().push(json!({
            "hooks": [{ "type": "command", "command": format!("node \"{}\"", self.script("other", "hook.js")) }]
        }));
        json!({
            "statusLine": {
                "type": "command",
                "command": format!("GAMEBAR_ROOT_HASH=0123456789 . \"{}\"", self.script("pkg", "gamebar-client.sh")),
            },
            "hooks": hooks,
            "env": { "GAMEBAR_SKIN": "doom" },
            "enabledPlugins": { "game-bar@claude-game-bar": true },
        })
    }

    fn payload(&self, version: &str) -> Value {
        json!({
            "version": version,
            "session_id": "s",
            "cwd": slash(&self.project()),
            "workspace": { "current_dir": slash(&self.project()), "project_dir": slash(&self.project()) },
        })
    }

    fn command(&self, env: &[(&str, &str)]) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.arg("retire-3x").current_dir(self.root.path());
        for (k, _) in std::env::vars_os() {
            let k = k.to_string_lossy();
            if ["GAMEBAR_", "DOOMBAR_", "CLAUDE_"]
                .iter()
                .any(|p| k.starts_with(p))
            {
                cmd.env_remove(k.as_ref());
            }
        }
        cmd.envs([
            ("HOME", self.home()),
            ("USERPROFILE", self.home()),
            ("CLAUDE_CONFIG_DIR", self.config()),
            ("GAMEBAR_USER_DIR", self.user()),
            ("GAMEBAR_RUNTIME_DIR", self.path("rt")),
        ]);
        cmd.envs(env.iter().copied());
        cmd
    }

    /// Runs the mode with `payload` on stdin; returns the line it printed.
    fn run(&self, payload: &Value, env: &[(&str, &str)]) -> String {
        let out = feed(self.command(env), payload).finished();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
}

fn feed(mut cmd: Command, payload: &Value) -> std::process::Child {
    use std::io::Write;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    child
}

trait Finished {
    fn finished(self) -> Output;
}

impl Finished for std::process::Child {
    fn finished(self) -> Output {
        self.wait_with_output().unwrap()
    }
}

fn write(file: &Path, v: &Value) -> String {
    let text = serde_json::to_string_pretty(v).unwrap() + "\n";
    std::fs::write(file, &text).unwrap();
    text
}

fn read(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

/// `file` with `suffix` appended to its name.
fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// The copy retire-3x keeps of a file as it was.
fn bak(file: &Path) -> PathBuf {
    with_suffix(file, ".3x.bak")
}

/// Every command a settings value's hooks run, flattened.
fn hook_commands(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for groups in v["hooks"].as_object().into_iter().flat_map(|m| m.values()) {
        for g in groups.as_array().into_iter().flatten() {
            for h in g["hooks"].as_array().into_iter().flatten() {
                let args = h["args"].as_array().map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                out.push(format!(
                    "{} {}",
                    h["command"].as_str().unwrap_or(""),
                    args.unwrap_or_default()
                ));
            }
        }
    }
    out
}

#[test]
fn user_settings_lose_the_3x_wiring_and_keep_everything_else() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let before = write(&file, &sb.settings_3x());
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    assert!(!line.contains("kept"), "{line}");

    let after = read(&file);
    assert!(after.get("statusLine").is_none(), "{after}");
    let commands = hook_commands(&after);
    assert_eq!(commands.len(), 2, "{commands:?}");
    assert!(commands.iter().any(|c| c.starts_with("echo done")));
    assert!(commands.iter().any(|c| c.contains("other/src/hook.js")));
    assert_eq!(
        after["hooks"].as_object().unwrap().len(),
        2,
        "events left: {after}"
    );
    assert_eq!(after["env"]["GAMEBAR_SKIN"], "doom");
    assert_eq!(after["enabledPlugins"]["game-bar@claude-game-bar"], true);
    assert_eq!(std::fs::read_to_string(bak(&file)).unwrap(), before);

    // Run again, as the next second's status line would: nothing is left to do.
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("runs as the game-bar plugin"), "{line}");
    assert_eq!(std::fs::read_to_string(bak(&file)).unwrap(), before);
}

#[test]
fn an_entry_whose_package_cannot_be_told_is_kept_and_counted() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let mut settings = sb.settings_3x();
    // A folder with 3.x's script and no package.json, and a path relative to nowhere.
    let bare = sb.path("bare");
    std::fs::create_dir_all(bare.join("src")).unwrap();
    std::fs::write(bare.join("src").join("hook.js"), "").unwrap();
    for script in [
        slash(&bare.join("src").join("hook.js")),
        "src/hook.js".to_owned(),
    ] {
        settings["hooks"]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "hooks": [{ "type": "command", "command": "node", "args": [script] }] }));
    }
    write(&file, &settings);
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    assert!(
        line.contains("2 entries that only look like 3.x's were kept"),
        "{line}"
    );
    assert_eq!(hook_commands(&read(&file)).len(), 4);

    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("run `claude-game-bar install`"), "{line}");
}

#[test]
fn backups_that_exist_are_never_replaced() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    // 3.x's own backup, which may hold the user's status line from before 3.x.
    let own = with_suffix(&file, ".bak");
    std::fs::write(&own, "before 3.x\n").unwrap();
    write(&file, &sb.settings_3x());
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "before 3.x\n");

    // A copy left by an earlier run stays when 3.x wires the file again.
    std::fs::write(bak(&file), "earlier copy\n").unwrap();
    write(&file, &sb.settings_3x());
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    assert_eq!(
        std::fs::read_to_string(bak(&file)).unwrap(),
        "earlier copy\n"
    );
    assert!(read(&file).get("statusLine").is_none());
}

#[cfg(unix)]
#[test]
fn the_backup_and_the_rewrite_keep_a_private_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let file = sb.user_settings();
    write(&file, &sb.settings_3x());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    for f in [file.clone(), bak(&file)] {
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", f.display());
    }
}

/// A status line command a test sets, and whether the line counts it as only looking like 3.x's.
type StatusLineCase = (&'static str, fn(&Sandbox) -> String, bool);

#[test]
fn a_status_line_that_is_not_3xs_stays() {
    let bare_script = |sb: &Sandbox| {
        let bare = sb.path("bare");
        std::fs::create_dir_all(bare.join("src")).unwrap();
        std::fs::write(bare.join("src").join("statusline.js"), "").unwrap();
        format!(
            "node \"{}\"",
            slash(&bare.join("src").join("statusline.js"))
        )
    };
    let cases: [StatusLineCase; 3] = [
        ("the user's own", |_| "bash ~/my-line.sh".to_owned(), false),
        (
            "another package's of the same name",
            |sb| format!(". \"{}\"", sb.script("other", "gamebar-client.sh")),
            false,
        ),
        ("one with no package", bare_script, true),
    ];
    for (what, command, counted) in cases {
        let sb = Sandbox::new();
        let file = sb.user_settings();
        let mut settings = sb.settings_3x();
        let command = command(&sb);
        settings["statusLine"]["command"] = json!(command);
        write(&file, &settings);
        let line = sb.run(&sb.payload(NEW_CC), &[]);
        assert!(line.contains("are removed"), "{what}: {line}");
        assert_eq!(line.contains("that only look"), counted, "{what}: {line}");
        assert_eq!(
            read(&file)["statusLine"]["command"],
            json!(command),
            "{what}"
        );
    }
}

#[test]
fn the_posix_status_line_3x_wrote_goes() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let mut settings = sb.settings_3x();
    // As 3.x's install writes it on Linux and macOS (src/install/shell.js).
    settings["statusLine"]["command"] = json!(format!(
        "b='/usr/bin/bash'; f='{}'; if [ -r \"$f\" ] && [ -x \"$b\" ]; then unset BASH_ENV; \
         exec \"$b\" --norc --noprofile \"$f\" 0123456789; else echo 'gamebar: offline'; fi",
        sb.script("pkg", "gamebar-client.sh")
    ));
    write(&file, &settings);
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    assert!(!line.contains("kept"), "{line}");
    assert!(read(&file).get("statusLine").is_none());
}

#[test]
fn an_older_claude_code_keeps_the_wiring_and_is_told_to_update() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let before = write(&file, &sb.settings_3x());
    for version in [OLD_CC, ""] {
        let line = sb.run(&sb.payload(version), &[]);
        assert!(line.contains("update Claude Code"), "{line}");
        assert!(line.contains("claude-game-bar@3"), "{line}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert!(!bak(&file).exists());
}

#[test]
fn without_the_plugin_enabled_the_wiring_stays_and_install_is_named() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let mut settings = sb.settings_3x();
    settings.as_object_mut().unwrap().remove("enabledPlugins");
    let before = write(&file, &settings);
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("run `claude-game-bar install`"), "{line}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

    // Enabled for the user, but the project's local file turns it off: the local file wins.
    settings["enabledPlugins"] = json!({ "game-bar@claude-game-bar": true });
    let before = write(&file, &settings);
    write(
        &sb.project().join(".claude").join("settings.local.json"),
        &json!({ "enabledPlugins": { "game-bar@claude-game-bar": false } }),
    );
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("run `claude-game-bar install`"), "{line}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn project_and_local_settings_are_cleaned_the_same_way() {
    let sb = Sandbox::new();
    write(
        &sb.user_settings(),
        &json!({ "enabledPlugins": { "game-bar@claude-game-bar": true } }),
    );
    let dir = sb.project().join(".claude");
    let mut project = sb.settings_3x();
    project.as_object_mut().unwrap().remove("enabledPlugins");
    let project_before = write(&dir.join("settings.json"), &project);
    let local = json!({
        "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "node", "args": [sb.script("pkg", "hook.js")] }] }] },
    });
    let local_before = write(&dir.join("settings.local.json"), &local);

    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("are removed"), "{line}");
    let p = read(&dir.join("settings.json"));
    assert!(p.get("statusLine").is_none());
    assert_eq!(hook_commands(&p).len(), 2);
    assert_eq!(read(&dir.join("settings.local.json")), json!({}));
    assert_eq!(
        std::fs::read_to_string(bak(&dir.join("settings.json"))).unwrap(),
        project_before
    );
    assert_eq!(
        std::fs::read_to_string(bak(&dir.join("settings.local.json"))).unwrap(),
        local_before
    );
}

#[test]
fn a_settings_file_that_does_not_parse_is_left_alone() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    std::fs::write(&file, "{ \"statusLine\": ").unwrap();
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("is not valid JSON"), "{line}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{ \"statusLine\": "
    );
    assert!(!bak(&file).exists());
}

#[test]
fn two_runs_at_once_rewrite_once_and_neither_fails() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let before = write(&file, &sb.settings_3x());
    let payload = sb.payload(NEW_CC);
    let runs: Vec<_> = (0..2).map(|_| feed(sb.command(&[]), &payload)).collect();
    for out in runs.into_iter().map(Finished::finished) {
        assert!(out.status.success(), "{out:?}");
        assert!(!out.stdout.is_empty());
    }
    let after = read(&file);
    assert!(after.get("statusLine").is_none());
    assert_eq!(hook_commands(&after).len(), 2);
    assert_eq!(std::fs::read_to_string(bak(&file)).unwrap(), before);
}

#[test]
fn a_linked_settings_file_is_left_alone() {
    let sb = Sandbox::new();
    let target = sb.path("elsewhere.json");
    let before = write(&target, &sb.settings_3x());
    let file = sb.user_settings();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&target, &file);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&target, &file);
    if linked.is_err() {
        // Creating a link needs a privilege this Windows account may not have.
        eprintln!("skipped: no symbolic link could be made here");
        return;
    }
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("is a link"), "{line}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), before);
    assert!(!bak(&file).exists());
}

#[test]
fn a_linked_settings_folder_is_left_alone() {
    let sb = Sandbox::new();
    write(
        &sb.user_settings(),
        &json!({ "enabledPlugins": { "game-bar@claude-game-bar": true } }),
    );
    let target = sb.path("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    let before = write(&target.join("settings.json"), &sb.settings_3x());
    let dir = sb.project().join(".claude");
    std::fs::remove_dir(&dir).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &dir).unwrap();
    // A junction, which needs no privilege, unlike a symbolic link.
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&dir)
            .arg(&target)
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    let line = sb.run(&sb.payload(NEW_CC), &[]);
    assert!(line.contains("is a link"), "{line}");
    assert_eq!(
        std::fs::read_to_string(target.join("settings.json")).unwrap(),
        before
    );
    assert!(!target.join("settings.json.3x.bak").exists());
}

#[test]
fn a_project_root_that_is_not_plain_is_never_written() {
    let sb = Sandbox::new();
    write(
        &sb.user_settings(),
        &json!({ "enabledPlugins": { "game-bar@claude-game-bar": true } }),
    );
    let elsewhere = sb.path("elsewhere");
    std::fs::create_dir_all(elsewhere.join(".claude")).unwrap();
    let file = elsewhere.join(".claude").join("settings.json");
    let before = write(&file, &sb.settings_3x());
    let roundabout = format!("{}/../elsewhere", slash(&sb.project()));
    for root in [roundabout.as_str(), "elsewhere"] {
        let mut payload = sb.payload(NEW_CC);
        payload["workspace"]["project_dir"] = json!(root);
        let line = sb.run(&payload, &[]);
        assert!(
            line.contains("runs as the game-bar plugin"),
            "{root}: {line}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before, "{root}");
    }
}

#[test]
fn an_inert_run_writes_nothing() {
    let sb = Sandbox::new();
    let file = sb.user_settings();
    let before = write(&file, &sb.settings_3x());
    let line = sb.run(&sb.payload(NEW_CC), &[("GAMEBAR_INERT", "1")]);
    assert!(line.contains("inert"), "{line}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert!(!bak(&file).exists());
}
