//! The metric catalogue: every key the metric producers emit, with a human name and the type of
//! value it carries. A skin binds metrics by these ids, and a visual says which value types it can
//! draw. A key a session does not report is absent from its values, never empty.

use super::value::Kind;

/// One catalogued metric: its id, human name and value type.
pub struct Metric {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
}

const fn m(key: &'static str, name: &'static str, kind: Kind) -> Metric {
    Metric { key, name, kind }
}

/// Every metric, in the catalogue's order.
pub const CATALOGUE: &[Metric] = &[
    m("model.name", "Model", Kind::Text),
    m(
        "model.effort",
        "Effort level (low, medium, high, xhigh, max)",
        Kind::Enum,
    ),
    m("context.size", "Context window size", Kind::Text),
    m("model.style", "Output style", Kind::Text),
    m("model.permission", "Permission mode", Kind::Enum),
    m("model.advisor", "Advisor model", Kind::Text),
    m("model.family", "The newest model of each tier", Kind::Items),
    m("context.used", "Context window used", Kind::Percent),
    m("limits.per5h", "5-hour usage limit used", Kind::Percent),
    m("limits.per7d", "7-day usage limit used", Kind::Percent),
    m(
        "limits.reset5h",
        "Time until the 5-hour limit resets",
        Kind::Duration,
    ),
    m(
        "limits.reset7d",
        "Time until the 7-day limit resets",
        Kind::Duration,
    ),
    m("limits.headroom", "Usage headroom left", Kind::Percent),
    m("session.cost", "Session cost in US dollars", Kind::Money),
    m("session.id", "Session id", Kind::Text),
    m("session.duration", "Session duration", Kind::Duration),
    m("project.folder", "Project folder", Kind::Text),
    m("git.branch", "Git branch", Kind::Text),
    m("git.changed", "Changed files", Kind::Count),
    m("git.ahead", "Commits ahead of upstream", Kind::Count),
    m("git.behind", "Commits behind upstream", Kind::Count),
    m(
        "git.work",
        "Changed files and commits to pull or push",
        Kind::Counts,
    ),
    m("git.added", "Lines added in the working tree", Kind::Count),
    m(
        "git.removed",
        "Lines removed in the working tree",
        Kind::Count,
    ),
    m("git.pr", "State of the branch's pull request", Kind::Enum),
    m(
        "activity.tools",
        "Tool calls started in the last second",
        Kind::Count,
    ),
    m("agents.running", "Running subagents", Kind::Count),
    m(
        "agents.list",
        "Running subagents and their time",
        Kind::Items,
    ),
    m("tasks.progress", "Tasks done of all tasks", Kind::Ratio),
    m("tasks.list", "Task list", Kind::Items),
    m(
        "activity.errors",
        "Failed tools and failed turns",
        Kind::Count,
    ),
    m("system.memory", "Memory used", Kind::Percent),
    m("system.disk", "Disk used", Kind::Percent),
    m("system.cpu", "CPU used", Kind::Percent),
    m("system.cores", "CPU use per core", Kind::Series),
    m("system.clock", "Local time of day", Kind::Time),
    m(
        "system.gitbash",
        "Git Bash processes (Windows)",
        Kind::Count,
    ),
    m(
        "reaction.expression",
        "The last event's expression",
        Kind::Enum,
    ),
    m(
        "reaction.flash",
        "The reaction to show right now",
        Kind::Enum,
    ),
    m(
        "reaction.health",
        "Health level, 0 (healthy) to 4",
        Kind::Count,
    ),
];

/// The catalogued metric `key`, or None.
pub fn metric(key: &str) -> Option<&'static Metric> {
    CATALOGUE.iter().find(|m| m.key == key)
}
