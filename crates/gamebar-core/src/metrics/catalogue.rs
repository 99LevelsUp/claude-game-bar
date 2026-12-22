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
    m("model.mode", "Thinking and fast mode", Kind::Items),
    m("model.style", "Output style", Kind::Enum),
    m("model.permission", "Permission mode", Kind::Enum),
    m("model.advisor", "Advisor model", Kind::Text),
    m("model.family", "The Claude model family", Kind::Items),
    m("context.used", "Context window used", Kind::Percent),
    m("limits.per5h", "5-hour usage limit used", Kind::Percent),
    m("limits.per7d", "7-day usage limit used", Kind::Percent),
    m(
        "limits.reset5h",
        "Seconds until the 5-hour limit resets",
        Kind::Duration,
    ),
    m(
        "limits.reset7d",
        "Seconds until the 7-day limit resets",
        Kind::Duration,
    ),
    m("limits.headroom", "Usage headroom left", Kind::Percent),
    m("session.cost", "Session cost in US dollars", Kind::Money),
    m(
        "session.id",
        "Session name, or its id when unnamed",
        Kind::Text,
    ),
    m("session.title", "Session name", Kind::Text),
    m(
        "session.duration",
        "Session duration in seconds",
        Kind::Duration,
    ),
    m("project.folder", "Project folder", Kind::Text),
    m("git.added", "Lines added", Kind::Count),
    m("git.removed", "Lines removed", Kind::Count),
    m("git.branch", "Git branch", Kind::Text),
    m("git.changed", "Changed files", Kind::Count),
    m("git.behind", "Commits behind upstream", Kind::Count),
    m("git.ahead", "Commits ahead of upstream", Kind::Count),
    m(
        "git.work",
        "Changed files and commits to pull or push",
        Kind::Counts,
    ),
    m("git.pr", "Pull request", Kind::Text),
    m(
        "activity.tools",
        "Tool activity over the last 30 seconds",
        Kind::Series,
    ),
    m("agents.running", "Running subagents", Kind::Count),
    m(
        "agents.list",
        "Running subagents and their time",
        Kind::Items,
    ),
    m(
        "tasks.progress",
        "Tasks done of all tasks: [done, total]",
        Kind::Ratio,
    ),
    m("tasks.list", "Task list", Kind::Items),
    m("activity.errors", "Failed tool calls", Kind::Count),
    m("system.memory", "Memory used", Kind::Percent),
    m("system.cpu", "CPU used", Kind::Percent),
    m("system.cores", "CPU use per core", Kind::Series),
    m("system.disk", "Disk used", Kind::Percent),
    m(
        "system.clock",
        "Local time of day in seconds since midnight",
        Kind::Time,
    ),
    m(
        "system.gitbash",
        "Live bash processes (Windows)",
        Kind::Count,
    ),
    m("save.leanctx", "Tokens saved by lean-ctx", Kind::Count),
    m("save.lingua", "Tokens saved by LLMLingua", Kind::Count),
    m(
        "save.leanctx.share",
        "Share of tokens saved by lean-ctx",
        Kind::Percent,
    ),
    m(
        "save.lingua.share",
        "Share of tokens saved by LLMLingua",
        Kind::Percent,
    ),
];

/// The catalogued metric `key`, or None.
pub fn metric(key: &str) -> Option<&'static Metric> {
    CATALOGUE.iter().find(|m| m.key == key)
}
