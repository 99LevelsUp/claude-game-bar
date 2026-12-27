//! `install` and `uninstall`, with a directory of their own for everything and a program that stands in
//! for Claude Code; and the install scripts, with a release of their own.

mod release;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use gamebar::bar::version::binary_name;
use gamebar::cli::{Setup, install, install_dir, uninstall};
use gamebar::identity::BIN_DIR;
use gamebar::install::Record;
use gamebar::install::pins::Pin;
use gamebar::install::verify::{MANIFEST, TARGET, TARGETS, asset, install_command, manifest_asset};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_claude-game-bar");

/// The program that stands in for others.
fn fake_program() -> PathBuf {
    let name = format!("fake_program{}", std::env::consts::EXE_SUFFIX);
    let path = Path::new(BIN).with_file_name("examples").join(name);
    assert!(path.is_file(), "cargo build --examples makes {path:?}");
    path
}

struct Machine {
    root: TempDir,
}

impl Machine {
    fn new() -> Machine {
        let mut root = tempfile::Builder::new();
        let machine = Machine {
            root: root.prefix("gamebar-install-test-").tempdir().unwrap(),
        };
        for dir in ["path", "rt"] {
            fs::create_dir(machine.at(dir)).unwrap();
        }
        machine
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn user(&self) -> PathBuf {
        self.at("the user")
    }

    fn with_claude(self) -> Machine {
        fs::copy(fake_program(), self.claude()).unwrap();
        self
    }

    fn claude(&self) -> PathBuf {
        let name = format!("claude{}", std::env::consts::EXE_SUFFIX);
        self.at("path").join(name)
    }

    /// What Claude Code was started with.
    fn started(&self) -> Vec<String> {
        let log = fs::read_to_string(self.claude().with_extension("log")).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }

    /// The binary `body` of `version` in a new folder, as the install script leaves it.
    fn downloaded(&self, version: &str, body: &[u8]) -> PathBuf {
        let dir = self.at(&format!("download {version}"));
        fs::create_dir(&dir).unwrap();
        let manifest = release::release(version, body).to_json();
        fs::write(dir.join(MANIFEST), manifest).unwrap();
        let exe = dir.join(binary_name());
        fs::write(&exe, body).unwrap();
        exe
    }

    fn setup(&self, exe: PathBuf) -> Setup {
        Setup {
            user_dir: self.user(),
            install_dir: install_dir(&self.user()),
            runtime_dir: self.at("rt"),
            exe,
            path: OsString::from(self.at("path")),
            key: Some(release::key()),
        }
    }

    fn install(&self, version: &str) -> (Result<bool, String>, String) {
        let exe = self.downloaded(version, version.as_bytes());
        said(|out| install(&self.setup(exe), out))
    }

    fn uninstall(&self) -> (Result<bool, String>, String) {
        said(|out| uninstall(&self.setup(self.at("elsewhere")), out))
    }

    fn record(&self) -> Record {
        Record::read(&install_dir(&self.user()))
    }

    /// Puts a file into the user directory.
    fn put(&self, path: &str) -> PathBuf {
        let path = self.user().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x").unwrap();
        path
    }

    /// Puts a downloaded skin there.
    fn put_skin(&self) -> PathBuf {
        let marker = r#"{"package":"doom","version":"1.0.0","source":"a/b","sha256":""}"#;
        let marker = marker.replace("\"\"}", &format!("\"{}\"}}", "0".repeat(64)));
        let path = self.put("skins/doom@1.0.0/skin-marker.json");
        fs::write(&path, marker).unwrap();
        path
    }
}

fn said<T>(command: impl FnOnce(&mut dyn std::io::Write) -> T) -> (T, String) {
    let mut out = Vec::new();
    let answer = command(&mut out);
    (answer, String::from_utf8(out).unwrap())
}

#[test]
fn install_places_the_binary_and_has_claude_code_install_the_plugin() {
    let m = Machine::new().with_claude();
    let (done, said) = m.install("4.0.0");
    assert_eq!(done, Ok(true), "{said}");
    let dir = install_dir(&m.user());
    let folder = m.record().current.unwrap();
    let exe = dir.join(BIN_DIR).join(&folder).join(binary_name());
    assert_eq!(fs::read(&exe).unwrap(), b"4.0.0");
    assert_eq!(
        m.started(),
        [
            "plugin|marketplace|add|99LevelsUp/claude-game-bar".to_owned(),
            "plugin|marketplace|update|game-bar".into(),
            format!(
                "plugin|install|game-bar@game-bar|--config|installDir={}",
                dir.display()
            ),
            "plugin|update|game-bar@game-bar".into(),
        ]
    );
    let sources = gamebar::settings::read(&m.user()).unwrap().sources;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].as_str(), "99levelsup/claude-game-bar");
    let call = if cfg!(windows) { "& " } else { "" };
    let of_source = said
        .lines()
        .filter(|l| l.contains("99levelsup/claude-game-bar"));
    assert_eq!(of_source.count(), 1, "{said}");
    assert!(
        said.contains(&format!("run: {call}\"{}\" uninstall\n", exe.display())),
        "{said}"
    );

    // The next version, from another folder, belongs to the same install.
    assert_eq!(m.install("4.0.1").0, Ok(true));
    let record = m.record();
    assert!(record.current.unwrap().starts_with("4.0.1-"));
    assert_eq!(record.previous, Some(folder));
    assert_eq!(fs::read_dir(m.user().join("installs")).unwrap().count(), 1);
    let (done, _) = said_of_older(&m);
    assert!(done.unwrap_err().contains("4.0.0-old is older than 4.0.1"));
}

fn said_of_older(m: &Machine) -> (Result<bool, String>, String) {
    m.install("4.0.0-old")
}

#[test]
fn a_binary_that_is_not_the_owners_changes_nothing() {
    let m = Machine::new().with_claude();
    let changed = m.downloaded("4.0.0", b"the bar");
    fs::write(&changed, "another").unwrap();
    let other = m.downloaded("4.0.1", b"the bar");
    let signed = release::signed("4.0.1", TARGET, b"the bar", 9).to_json();
    fs::write(other.with_file_name(MANIFEST), signed).unwrap();
    let system = m.downloaded("4.0.2", b"the bar");
    let target = TARGETS.iter().find(|t| **t != TARGET).unwrap();
    let signed = release::release("4.0.2", b"the bar");
    let signed = signed.to_json().replace(TARGET, target);
    fs::write(system.with_file_name(MANIFEST), signed).unwrap();
    let alone = m.downloaded("4.0.3", b"the bar");
    fs::remove_file(alone.with_file_name(MANIFEST)).unwrap();
    for (exe, why) in [
        (changed, "it is not the binary that its manifest names"),
        (other, "its signature is not the owner's"),
        (system, "it is for"),
        (alone, "its manifest cannot be read"),
    ] {
        let (done, said) = said(|out| install(&m.setup(exe), out));
        let error = done.unwrap_err();
        assert!(error.contains(why), "{error}");
        assert_eq!(said, "");
        assert!(!m.user().exists());
    }
    assert!(m.started().is_empty());
}

#[test]
fn a_script_in_the_place_of_claude_code_is_never_started() {
    let m = Machine::new();
    let log = m.at("ran");
    #[cfg(windows)]
    for name in ["claude.cmd", "claude.bat", "claude.exe"] {
        let text = format!("@echo x> \"{}\"\r\n", log.display());
        fs::write(m.at("path").join(name), text).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(
            m.claude(),
            format!("#!/bin/sh\ntouch '{}'\n", log.display()),
        )
        .unwrap();
        fs::set_permissions(m.claude(), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (done, said) = m.install("4.0.0");
    assert_eq!(done, Ok(false));
    assert!(said.contains("not here as a program of its own"), "{said}");
    let option = format!("installDir={}", install_dir(&m.user()).display());
    let quote = if cfg!(windows) { '"' } else { '\'' };
    for line in [
        "  claude plugin marketplace add 99LevelsUp/claude-game-bar".to_owned(),
        "  claude plugin marketplace update game-bar".into(),
        format!("  claude plugin install game-bar@game-bar --config {quote}{option}{quote}"),
        "  claude plugin update game-bar@game-bar".into(),
    ] {
        assert!(said.lines().any(|l| l == line), "{line}\n{said}");
    }
    assert!(m.record().current.is_some());

    let (done, said) = m.uninstall();
    assert_eq!(done, Ok(false));
    assert!(
        said.contains("  claude plugin uninstall game-bar@game-bar\n"),
        "{said}"
    );
    assert!(!m.user().join("installs").exists());
    assert!(!log.exists());
}

#[test]
fn a_claude_code_in_a_relative_folder_is_none() {
    let m = Machine::new().with_claude();
    let find = |path: &str| gamebar::cli::claude::find(path.as_ref());
    assert_eq!(find(m.at("path").to_str().unwrap()), Some(m.claude()));
    // It is there, seen from the folder the tests run in.
    let mut made = tempfile::Builder::new();
    let made = made.prefix("gamebar-test-").tempdir_in(".").unwrap();
    let name = m.claude();
    fs::copy(&name, made.path().join(name.file_name().unwrap())).unwrap();
    let relative = made.path().file_name().unwrap().to_str().unwrap();
    assert!(Path::new(relative).is_dir());
    assert_eq!(find(relative), None);
}

#[test]
fn what_claude_code_fails_at_is_left_to_the_user() {
    let m = Machine::new().with_claude();
    fs::write(m.claude().with_extension("fails"), "plugin|install").unwrap();
    let (done, said) = m.install("4.0.0");
    assert_eq!(done, Ok(false));
    assert_eq!(m.started().len(), 4);
    let left: Vec<&str> = said.lines().filter(|l| l.starts_with("  claude")).collect();
    assert_eq!(left.len(), 1, "{said}");
    assert!(left[0].starts_with("  claude plugin install"));
}

#[test]
fn uninstall_removes_what_the_bar_made_and_keeps_what_the_user_did() {
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    m.put_skin();
    let kept = [
        m.put("notes.txt"),
        m.user().join("settings.toml"),
        m.put("skin-data/doom/vars.luau"),
        m.put("skins/.git/config"),
        m.put("skins/mine/skin.toml"),
        // Not marked as downloaded, so somebody made it.
        m.put("skins/other@1.0.0/skin.toml"),
    ];
    let gone = [
        m.put("models.json"),
        m.put("skins/.hashes.json"),
        m.put("skins/.update.json.lock"),
        m.put("skins/.tmp-0123456789abcdef/x"),
        m.user().join("settings.lock"),
        m.user().join("skins/doom@1.0.0"),
        m.user().join("installs"),
        m.at("rt/gamebar_shared_git.v1.json"),
        m.at("rt/claude-game-bar-ratelimits-global.json.lock"),
        m.put(".told-glyphs-vscode"),
    ];
    fs::write(&gone[7], "x").unwrap();
    fs::write(&gone[8], "x").unwrap();
    let foreign = ["gamebar_project", "gamebar.txt", "gamebar_recording.mp4"];
    let foreign = foreign.map(|name| m.at("rt").join(name));
    fs::create_dir(&foreign[0]).unwrap();
    fs::write(&foreign[1], "x").unwrap();
    fs::write(&foreign[2], "x").unwrap();
    for path in kept.iter().chain(&gone) {
        assert!(path.exists(), "{path:?}");
    }

    let (done, said) = m.uninstall();
    assert_eq!(done, Ok(true), "{said}");
    assert_eq!(
        m.started()[4..],
        [
            "plugin|uninstall|game-bar@game-bar",
            "plugin|marketplace|remove|game-bar"
        ]
    );
    for path in kept.iter().chain(&foreign) {
        assert!(path.exists(), "{path:?}");
    }
    for path in gone {
        assert!(!path.exists(), "{path:?}");
    }
    let mut named: Vec<&str> = said.lines().filter(|l| l.starts_with("  ")).collect();
    named.sort_unstable();
    let user = |path: &str| format!("  {}", m.user().join(path).display());
    let mut expected = [
        user("notes.txt"),
        user("settings.toml"),
        user("skin-data"),
        format!("  {}", m.user().join("skins").join(".git").display()),
        format!("  {}", m.user().join("skins").join("mine").display()),
        format!("  {}", m.user().join("skins").join("other@1.0.0").display()),
    ];
    expected.sort_unstable();
    assert_eq!(named, expected);
}

#[test]
fn uninstall_leaves_no_folder_when_the_user_made_nothing() {
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    fs::remove_file(m.user().join("settings.toml")).unwrap();
    assert_eq!(m.uninstall().0, Ok(true));
    assert!(!m.user().exists());
    // Again, with nothing there.
    assert_eq!(m.uninstall().0, Ok(true));
}

/// What a link in the place of a version leads to belongs to somebody else.
#[test]
fn uninstall_follows_no_link() {
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    let elsewhere = m.at("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let manifest = elsewhere.join(MANIFEST);
    fs::write(&manifest, "x").unwrap();
    let link = install_dir(&m.user())
        .join(BIN_DIR)
        .join("4.0.1-aaaaaaaaaa");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    #[cfg(windows)]
    {
        let mut make = Command::new("cmd");
        make.args(["/C", "mklink", "/J"]).arg(&link).arg(&elsewhere);
        assert!(make.output().unwrap().status.success());
    }
    let (done, said) = m.uninstall();
    assert_eq!(done, Ok(true), "{said}");
    assert!(manifest.exists() && !m.user().join("installs").exists());
}

#[test]
fn a_bar_that_does_not_end_is_told_of() {
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    let bin = install_dir(&m.user()).join(BIN_DIR);
    let _pin = Pin::take(&bin.join(m.record().current.unwrap())).unwrap();
    let (done, said) = m.uninstall();
    assert_eq!(done, Ok(false));
    assert!(
        said.contains("Not removed: a bar that still runs"),
        "{said}"
    );
    assert!(said.contains("removed but for what is named above"));
}

#[cfg(unix)]
#[test]
fn only_the_user_can_replace_an_install() {
    use std::os::unix::fs::PermissionsExt;
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    let installs = m.user().join("installs");
    let mode = fs::metadata(&installs).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    fs::set_permissions(&installs, fs::Permissions::from_mode(0o775)).unwrap();
    let why = m.install("4.0.1").0.unwrap_err();
    assert!(why.contains("installs"), "{why}");
}

#[cfg(unix)]
#[test]
fn an_install_that_others_may_write_to_is_not_removed() {
    use std::os::unix::fs::PermissionsExt;
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    let dir = install_dir(&m.user());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
    m.uninstall().0.unwrap_err();
    assert!(dir.join(BIN_DIR).exists());
}

#[test]
fn a_version_loses_its_manifest_before_a_bar_that_runs_is_waited_for() {
    let m = Machine::new().with_claude();
    m.install("4.0.0").0.unwrap();
    let bin = install_dir(&m.user()).join(BIN_DIR);
    let version = bin.join(m.record().current.unwrap());
    let pin = Pin::take(&version).unwrap();
    let manifest = version.join(MANIFEST);
    let ends = std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while manifest.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let is_gone = !manifest.exists() && version.exists();
        drop(pin);
        is_gone
    });
    let (done, said) = m.uninstall();
    assert!(ends.join().unwrap());
    assert_eq!(done, Ok(true), "{said}");
    assert!(!bin.exists());
}

/// The commands of the binary itself. It knows no key yet, or one that signed nothing here.
#[test]
fn the_binary_installs_nothing_that_is_not_released_and_uninstalls() {
    let m = Machine::new().with_claude();
    let exe = m.downloaded("4.0.0", &fs::read(BIN).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let run = |command: &str| -> Output {
        let mut program = Command::new(&exe);
        program
            .arg(command)
            .env("GAMEBAR_USER_DIR", m.user())
            .env("GAMEBAR_RUNTIME_DIR", m.at("rt"))
            .env("PATH", m.at("path"));
        release::start(|| program.output())
    };
    let out = run("install");
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8(out.stderr).unwrap();
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.contains("this binary cannot be installed"), "{error}");
    assert!(!m.user().exists());

    let own = m.put("skins/mine/skin.toml");
    let cache = m.put("models.json");
    let out = run("uninstall");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(own.exists() && !cache.exists());
    assert_eq!(m.started().len(), 2);
}

/// The command that `install` names: the installed program removes itself, though it runs.
#[test]
fn an_installed_binary_uninstalls_itself() {
    let m = Machine::new().with_claude();
    let exe = m.downloaded("4.0.0", &fs::read(BIN).unwrap());
    let (done, said) = said(|out| install(&m.setup(exe), out));
    assert_eq!(done, Ok(true), "{said}");
    let folder = m.record().current.unwrap();
    let dir = install_dir(&m.user());
    let exe = dir.join(BIN_DIR).join(folder).join(binary_name());
    fs::create_dir(m.at("tmp")).unwrap();
    // Another user directory of the environment does not lead it to another install.
    let mut program = Command::new(exe);
    program
        .arg("uninstall")
        .env("GAMEBAR_USER_DIR", m.at("elsewhere"))
        .env("GAMEBAR_RUNTIME_DIR", m.at("rt"))
        .env("PATH", m.at("path"))
        .env("TMP", m.at("tmp"));
    let out = release::start(|| program.output());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!m.user().join("installs").exists());
    assert!(m.user().join("settings.toml").exists());
}

/// Runs the install script of a release whose binary is a program that writes its arguments down.
/// Returns how it ended and whether the binary was started with `install`.
fn run_script(is_changed: bool) -> (Output, bool) {
    let m = Machine::new();
    let files = m.at("files");
    fs::create_dir(&files).unwrap();
    let binary = fs::read(fake_program()).unwrap();
    let hash: String = Sha256::digest(&binary)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut sent = binary;
    if is_changed {
        sent.push(0);
    }
    fs::write(files.join(asset(TARGET)), sent).unwrap();
    fs::write(files.join(manifest_asset(TARGET)), "{}").unwrap();
    let fill = |template: &str| {
        template
            .replace("{{VERSION}}", "4.0.0")
            .replace("{{BASE}}", "https://example.invalid/v4.0.0")
            .replace(&format!("{{{{SHA256:{TARGET}}}}}"), &hash)
    };
    let log = m.at("log");
    let mut command = script_command(&m, &fill);
    let out = command
        .env("FAKE_FILES", &files)
        .env("FAKE_PROGRAM_LOG", &log)
        .env("TMP", m.at("rt"))
        .env("TMPDIR", m.at("rt"))
        .output()
        .unwrap();
    // It leaves nothing where it downloaded to.
    assert_eq!(fs::read_dir(m.at("rt")).unwrap().count(), 0);
    let started = fs::read_to_string(log).unwrap_or_default();
    (out, started == "install\n")
}

/// The script's text run as the documented command does, with a download from `FAKE_FILES`.
#[cfg(windows)]
fn script_command(m: &Machine, fill: &dyn Fn(&str) -> String) -> Command {
    let text = fill(include_str!("../../../installers/install.ps1.tmpl"));
    let script = m.at("install.ps1");
    fs::write(&script, text).unwrap();
    let shell = format!(
        "function Invoke-WebRequest {{ param([switch]$UseBasicParsing, $Uri, $OutFile) \
         Copy-Item (Join-Path $env:FAKE_FILES (Split-Path $Uri -Leaf)) $OutFile }}; \
         [IO.File]::ReadAllText('{}') | Invoke-Expression; exit $code",
        script.display()
    );
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &shell]);
    command
}

#[cfg(unix)]
fn script_command(m: &Machine, fill: &dyn Fn(&str) -> String) -> Command {
    use std::os::unix::fs::PermissionsExt;
    let text = fill(include_str!("../../../installers/install.sh.tmpl"));
    let script = m.at("install.sh");
    fs::write(&script, text).unwrap();
    let curl = m.at("path/curl");
    let fake = "#!/bin/sh\nwhile [ $# -gt 1 ]; do [ \"$1\" = -o ] && to=$2; shift; done\n\
                cp \"$FAKE_FILES/${1##*/}\" \"$to\"\n";
    fs::write(&curl, fake).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).unwrap();
    let path = format!(
        "{}:{}",
        m.at("path").display(),
        std::env::var("PATH").unwrap()
    );
    let mut command = Command::new("sh");
    command.arg(script).env("PATH", path);
    command
}

#[test]
fn the_install_script_runs_only_the_binary_it_was_made_for() {
    let (out, is_started) = run_script(false);
    assert!(out.status.success() && is_started, "{out:?}");
    let (out, is_started) = run_script(true);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!is_started);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("not the released binary"), "{error}");
}

#[test]
fn the_command_that_installs_names_the_script_of_a_version() {
    let command = install_command("4.0.0");
    let script = if cfg!(windows) {
        "install.ps1"
    } else {
        "install.sh"
    };
    let url = "https://github.com/99LevelsUp/claude-game-bar/releases/download/v4.0.0/";
    assert!(command.contains(&format!("{url}{script} |")), "{command}");
}
