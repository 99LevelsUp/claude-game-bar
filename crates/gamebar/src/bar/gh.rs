//! The state of a branch's pull request, asked of GitHub through the user's own `gh`.
//!
//! One GraphQL request, since `gh pr view` makes several and often takes longer than a command
//! may. `gh` names the repository itself, so a fork's checkout asks its upstream.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use gamebar_core::json::{parse, text};
use gamebar_core::metrics::shared::PR_STATES;

use crate::lease::Measured;
use crate::tool::{Ran, ToolCommand};

const QUERY: &str = "query($owner: String!, $name: String!, $branch: String!) { \
    viewer { login } \
    repository(owner: $owner, name: $name) { \
    pullRequests(headRefName: $branch, first: 20, \
    orderBy: {field: CREATED_AT, direction: DESC}) { \
    nodes { state isDraft isCrossRepository headRepositoryOwner { login } } } } }";

/// The state of the newest pull request of `branch` in the repository checked out at `root`, whose
/// remote is on `site`. Null when there is none, or no `gh`; a `gh` that fails or gives no answer
/// fails the measurement.
pub fn measure(
    gh: &ToolCommand,
    root: &Path,
    site: &str,
    branch: &str,
    stop: &AtomicBool,
) -> Measured {
    let args = [
        "api",
        "graphql",
        &format!("--hostname={site}"),
        "-F",
        "owner={owner}",
        "-F",
        "name={repo}",
        "-f",
        &format!("branch={branch}"),
        "-f",
        &format!("query={QUERY}"),
    ];
    match gh.run(&args, Some(root), stop) {
        Ran::Done(out) => parse(&out)
            .and_then(|answer| state(&answer))
            .map_or(Measured::Failed, Measured::Value),
        Ran::Missing | Ran::TooLong => Measured::Value(Value::Null),
        Ran::Failed | Ran::TimedOut => Measured::Failed,
        Ran::Stopped => Measured::Stopped,
    }
}

/// The pull request's state in GitHub's answer, null when there is none; None when it is no answer. A pull request from someone else's fork can have a
/// branch of the same name, so one from a fork counts only when the fork is the user's.
fn state(answer: &Value) -> Option<Value> {
    let data = &answer["data"];
    let user = text(&data["viewer"]["login"]);
    let requests = data["repository"]["pullRequests"]["nodes"].as_array()?;
    let own = requests.iter().find(|r| {
        r["isCrossRepository"] == false
            || (!user.is_empty() && text(&r["headRepositoryOwner"]["login"]) == user)
    });
    let Some(own) = own else {
        return Some(Value::Null);
    };
    let [draft, open, merged, closed] = PR_STATES;
    let state = match (text(&own["state"]), own["isDraft"] == true) {
        ("OPEN", true) => draft,
        ("OPEN", false) => open,
        ("MERGED", _) => merged,
        ("CLOSED", _) => closed,
        _ => return None,
    };
    Some(json!(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(requests: Value) -> Value {
        json!({ "data": {
            "viewer": { "login": "me" },
            "repository": { "pullRequests": { "nodes": requests } },
        } })
    }

    fn request(state: &str, draft: bool, fork_of: Option<&str>) -> Value {
        json!({
            "state": state,
            "isDraft": draft,
            "isCrossRepository": fork_of.is_some(),
            "headRepositoryOwner": { "login": fork_of.unwrap_or("upstream") },
        })
    }

    #[test]
    fn the_newest_own_pull_request_gives_the_state() {
        for (state_name, draft, want) in [
            ("OPEN", true, "draft"),
            ("OPEN", false, "open"),
            ("MERGED", false, "merged"),
            ("CLOSED", true, "closed"),
        ] {
            let a = answer(json!([
                request("OPEN", false, Some("someone")),
                request(state_name, draft, None),
                request("CLOSED", false, None),
            ]));
            assert_eq!(state(&a), Some(json!(want)));
        }
        let mine = answer(json!([request("OPEN", false, Some("me"))]));
        assert_eq!(state(&mine), Some(json!("open")));
    }

    #[test]
    fn no_pull_request_is_not_the_same_as_no_answer() {
        let theirs = answer(json!([request("OPEN", false, Some("someone"))]));
        assert_eq!(state(&theirs), Some(Value::Null));
        assert_eq!(state(&answer(json!([]))), Some(Value::Null));
        assert_eq!(state(&json!({ "errors": [] })), None);
        assert_eq!(state(&Value::Null), None);
    }
}
