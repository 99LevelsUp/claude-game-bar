//! What sessions measure for each other: the values of a shared reading, which comes from a file
//! another session's process may have written, so a part of another type than expected is absent.

use serde_json::Value;

use crate::json::text;

use super::catalogue::Source;
use super::session::{NAME_CLIP, clip};
use super::value::{MetricValue, Values, put};

/// The states a pull request can be in.
pub const PR_STATES: [&str; 4] = ["draft", "open", "merged", "closed"];

/// The metrics a reading `v` of `source` gives:
///
/// - git: `{ "branch": text, "changed": n, "behind": n, "ahead": n, "added": n, "removed": n }`,
///   each left out when git has no answer (no upstream, no repository);
/// - the pull request: one of [`PR_STATES`];
/// - the Git Bash processes: their number.
pub fn values(source: Source, v: &Value) -> Values {
    let mut out = Values::new();
    match source {
        Source::Git => git_values(v, &mut out),
        Source::PullRequest => {
            let state = PR_STATES.into_iter().find(|s| *s == text(v));
            if let Some(state) = state {
                out.insert("git.pr", MetricValue::Enum(state.into()));
            }
        }
        Source::GitBash => put(&mut out, "system.gitbash", MetricValue::Count, count(v)),
        _ => {}
    }
    out
}

fn count(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| *n >= 0.0 && n.fract() == 0.0)
}

fn git_values(git: &Value, v: &mut Values) {
    use MetricValue::{Count, Counts};
    let branch = text(&git["branch"]);
    if !branch.is_empty() {
        v.insert("git.branch", MetricValue::text(branch));
    }
    let mut work = Vec::new();
    for (name, key) in [
        ("changed", "git.changed"),
        ("behind", "git.behind"),
        ("ahead", "git.ahead"),
    ] {
        if let Some(n) = count(&git[name]) {
            v.insert(key, Count(n));
            work.push((name, n));
        }
    }
    if !work.is_empty() {
        v.insert("git.work", Counts(work));
    }
    put(v, "git.added", Count, count(&git["added"]));
    put(v, "git.removed", Count, count(&git["removed"]));
}

/// `s` as a part of an address's path: a branch may have a `#` or a `%` in its name.
fn in_path(s: &str) -> String {
    use std::fmt::Write;
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

/// Links the branch to its page at the session's own remote, and cuts its name.
pub fn link_branch(v: &mut Values, repo: &Value) {
    let Some(MetricValue::Text { text: name, url }) = v.get_mut("git.branch") else {
        return;
    };
    let parts = [&repo["host"], &repo["owner"], &repo["name"]].map(text);
    if parts.iter().all(|p| !p.is_empty()) {
        let [site, owner, repo] = parts;
        let path = [owner, repo, "tree", name].map(in_path).join("/");
        *url = Some(format!("https://{site}/{path}"));
    }
    *name = clip(name, NAME_CLIP);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_part_that_is_not_what_it_should_be_is_absent() {
        let odd = json!({ "branch": 5, "changed": "3", "ahead": -1, "behind": 1.5, "added": 4, "removed": null });
        let v = values(Source::Git, &odd);
        assert_eq!(v.len(), 1);
        assert_eq!(v["git.added"], MetricValue::Count(4.0));
        assert!(values(Source::PullRequest, &json!("odd")).is_empty());
        assert!(values(Source::GitBash, &Value::Null).is_empty());
        let pr = values(Source::PullRequest, &json!("draft"));
        assert_eq!(pr["git.pr"], MetricValue::Enum("draft".into()));
    }

    #[test]
    fn a_long_branch_is_cut_and_its_link_is_whole() {
        let branch = "b".repeat(200);
        let mut v = values(Source::Git, &json!({ "branch": branch }));
        link_branch(
            &mut v,
            &json!({ "host": "git.example", "owner": "o", "name": "n" }),
        );
        let MetricValue::Text { text, url } = &v["git.branch"] else {
            panic!("no text");
        };
        assert!(text.chars().count() <= NAME_CLIP, "{text}");
        let mut odd = values(Source::Git, &json!({ "branch": "fix/a#1 50%é" }));
        link_branch(
            &mut odd,
            &json!({ "host": "h", "owner": "g/s", "name": "n" }),
        );
        let MetricValue::Text { url: odd, .. } = &odd["git.branch"] else {
            panic!("no text");
        };
        let want = "https://h/g/s/n/tree/fix/a%231%2050%25%C3%A9";
        assert_eq!(odd.as_deref(), Some(want));
        assert_eq!(
            url.as_deref(),
            Some(format!("https://git.example/o/n/tree/{branch}").as_str())
        );
    }
}
