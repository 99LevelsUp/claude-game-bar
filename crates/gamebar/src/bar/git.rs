//! A worktree's git state: the branch, the commits ahead of and behind the upstream, the changed
//! files and the lines added and removed. Only counts leave this module, never a file's name.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::{Map, Value, json};

use crate::lease::Measured;
use crate::tool::{Ran, ToolCommand};

/// The worktree `cwd` lies in: the nearest folder with a `.git`, else `cwd` itself.
pub fn root_of(cwd: &Path) -> PathBuf {
    let root = cwd.ancestors().find(|d| d.join(".git").exists());
    root.unwrap_or(cwd).to_path_buf()
}

/// Measures the worktree at `root`: `{branch, behind, ahead, changed, added, removed}`, each left
/// out when git has no answer, or null outside a repository. A command that ran out of time fails
/// the measurement.
pub fn measure(git: &ToolCommand, root: &Path, stop: &AtomicBool) -> Measured {
    let mut out = Map::new();
    match counts(git, &root.to_string_lossy(), stop, &mut out) {
        Err(ended) => ended,
        Ok(()) if out.is_empty() => Measured::Value(Value::Null),
        Ok(()) => Measured::Value(Value::Object(out)),
    }
}

fn counts(
    git: &ToolCommand,
    root: &str,
    stop: &AtomicBool,
    out: &mut Map<String, Value>,
) -> Result<(), Measured> {
    let ask = |args: &[&str]| match git.run(&[&["-C", root], args].concat(), None, stop) {
        Ran::Done(text) => Ok(text),
        Ran::TimedOut => Err(Measured::Failed),
        Ran::Stopped => Err(Measured::Stopped),
    };
    let Some(branch) = ask(&["branch", "--show-current"])? else {
        return Ok(()); // no repository, or no git
    };
    out.insert("branch".into(), json!(branch));
    let sides = ask(&["rev-list", "--count", "--left-right", "@{u}...HEAD"])?;
    if let Some((behind, ahead)) = sides.as_deref().and_then(|s| s.split_once('\t'))
        && let (Ok(behind), Ok(ahead)) = (behind.parse::<u64>(), ahead.parse::<u64>())
    {
        out.insert("behind".into(), json!(behind));
        out.insert("ahead".into(), json!(ahead));
    }
    if let Some(status) = ask(&["status", "--porcelain"])? {
        out.insert("changed".into(), json!(status.lines().count()));
    }
    // Staged and unstaged changes together; before the first commit there are only staged ones.
    let diff = |against| {
        ask(&[
            "diff",
            "--shortstat",
            "--no-ext-diff",
            "--no-textconv",
            against,
        ])
    };
    let lines = match diff("HEAD")? {
        Some(lines) => Some(lines),
        None => diff("--cached")?,
    };
    if let Some(lines) = lines {
        let (added, removed) = shortstat(&lines);
        out.insert("added".into(), json!(added));
        out.insert("removed".into(), json!(removed));
    }
    Ok(())
}

/// The lines added and removed in ` 2 files changed, 5 insertions(+), 1 deletion(-)`, where a part
/// that is zero is left out.
fn shortstat(line: &str) -> (u64, u64) {
    let of = |sign: &str| {
        let part = line.split(',').find(|p| p.ends_with(sign))?;
        part.split_whitespace().next()?.parse().ok()
    };
    (of("(+)").unwrap_or(0), of("(-)").unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortstat_names_only_what_there_is() {
        let both = " 2 files changed, 5 insertions(+), 1 deletion(-)";
        assert_eq!(shortstat(both), (5, 1));
        assert_eq!(shortstat("1 file changed, 1 insertion(+)"), (1, 0));
        assert_eq!(shortstat("1 file changed, 12 deletions(-)"), (0, 12));
        assert_eq!(shortstat(""), (0, 0));
    }

    #[test]
    fn a_folder_of_a_worktree_belongs_to_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(root_of(&deep), deep);
        // A linked worktree has a file there.
        std::fs::write(dir.path().join(".git"), "gitdir: elsewhere").unwrap();
        assert_eq!(root_of(&deep), dir.path());
    }
}
