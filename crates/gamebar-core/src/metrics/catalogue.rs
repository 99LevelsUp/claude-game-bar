//! The metric catalogue: every key the metric producers emit, with a human name and the type of
//! value it carries. A skin binds metrics by these ids. A key a session does not report is absent from its values, never empty.

use super::value::Kind;

/// Where a metric's value is read from when reading it costs something. A metric with no source here
/// comes with the session's payload and events at every render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// The end of the session's transcript.
    Transcript,
    /// Claude Code's records of the session's subagents.
    Subagents,
    /// Claude Code's task files.
    Tasks,
    /// The learned model family.
    Family,
    Memory,
    Disk,
    Cpu,
    Clock,
    /// git, run beside the render.
    Git,
    /// gh, run beside the render.
    PullRequest,
    /// The machine's processes, counted beside the render.
    GitBash,
}

impl Source {
    /// Whether one session measures it for all of them.
    pub fn is_shared(self) -> bool {
        matches!(self, Source::Git | Source::PullRequest | Source::GitBash)
    }

    /// Whether it is read of the session's working directory.
    pub fn is_of_folder(self) -> bool {
        matches!(self, Source::Disk | Source::Git | Source::PullRequest)
    }
}

/// Seconds between two readings of a metric: its own, and the bounds of what a skin may ask for.
/// They matter only to a metric with a source.
#[derive(Clone, Copy, Debug)]
pub struct Every {
    pub default: f64,
    pub min: f64,
    pub max: f64,
}

/// One catalogued metric: its id, human name, value type, sources and frequency.
#[derive(Debug)]
pub struct Metric {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub sources: &'static [Source],
    pub every: Every,
}

const fn m(key: &'static str, name: &'static str, kind: Kind) -> Metric {
    read(key, name, kind, &[], 1.0, 1.0)
}

/// A metric read from `sources` every `default` seconds, and at least `min` apart.
const fn read(
    key: &'static str,
    name: &'static str,
    kind: Kind,
    sources: &'static [Source],
    default: f64,
    min: f64,
) -> Metric {
    let every = Every {
        default,
        min,
        max: 3600.0,
    };
    Metric {
        key,
        name,
        kind,
        sources,
        every,
    }
}

const fn git(key: &'static str, name: &'static str, kind: Kind) -> Metric {
    read(key, name, kind, &[Source::Git], 30.0, 4.0)
}

/// Every metric, in the catalogue's order.
pub const CATALOGUE: &[Metric] = &[
    m("model.name", "Model", Kind::Text),
    read(
        "model.effort",
        "Effort level (low, medium, high, xhigh, max)",
        Kind::Enum,
        &[Source::Transcript],
        1.0,
        1.0,
    ),
    m("context.size", "Context window size", Kind::Text),
    m("model.style", "Output style", Kind::Text),
    m("model.permission", "Permission mode", Kind::Enum),
    read(
        "model.advisor",
        "Advisor model",
        Kind::Text,
        &[Source::Transcript],
        1.0,
        1.0,
    ),
    read(
        "model.family",
        "The newest model of each tier",
        Kind::Items,
        &[Source::Family, Source::Transcript],
        60.0,
        1.0,
    ),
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
    git("git.branch", "Git branch", Kind::Text),
    git("git.changed", "Changed files", Kind::Count),
    git("git.ahead", "Commits ahead of upstream", Kind::Count),
    git("git.behind", "Commits behind upstream", Kind::Count),
    git(
        "git.work",
        "Changed files and commits to pull or push",
        Kind::Counts,
    ),
    git("git.added", "Lines added in the working tree", Kind::Count),
    git(
        "git.removed",
        "Lines removed in the working tree",
        Kind::Count,
    ),
    read(
        "git.pr",
        "State of the branch's pull request",
        Kind::Enum,
        &[Source::PullRequest],
        60.0,
        10.0,
    ),
    m(
        "activity.tools",
        "Tool calls started in the last second",
        Kind::Count,
    ),
    read(
        "agents.running",
        "Running subagents",
        Kind::Count,
        &[Source::Subagents],
        1.0,
        1.0,
    ),
    read(
        "agents.list",
        "Running subagents and their time",
        Kind::Items,
        &[Source::Subagents],
        1.0,
        1.0,
    ),
    read(
        "tasks.progress",
        "Tasks done of all tasks",
        Kind::Ratio,
        &[Source::Tasks],
        1.0,
        1.0,
    ),
    read(
        "tasks.list",
        "Task list",
        Kind::Items,
        &[Source::Tasks],
        1.0,
        1.0,
    ),
    m(
        "activity.errors",
        "Failed tools and failed turns",
        Kind::Count,
    ),
    read(
        "system.memory",
        "Memory used",
        Kind::Percent,
        &[Source::Memory],
        1.0,
        1.0,
    ),
    read(
        "system.disk",
        "Disk used",
        Kind::Percent,
        &[Source::Disk],
        10.0,
        1.0,
    ),
    read(
        "system.cpu",
        "CPU used",
        Kind::Percent,
        &[Source::Cpu],
        1.0,
        1.0,
    ),
    read(
        "system.cores",
        "CPU use per core",
        Kind::Series,
        &[Source::Cpu],
        1.0,
        1.0,
    ),
    read(
        "system.clock",
        "Local time of day",
        Kind::Time,
        &[Source::Clock],
        1.0,
        1.0,
    ),
    read(
        "system.gitbash",
        "Git Bash processes (Windows)",
        Kind::Count,
        &[Source::GitBash],
        4.0,
        4.0,
    ),
    m(
        "reaction.expression",
        "The last event's expression",
        Kind::Enum,
    ),
    read(
        "reaction.flash",
        "The reaction to show right now",
        Kind::Enum,
        &[Source::Transcript],
        1.0,
        1.0,
    ),
    m(
        "reaction.health",
        "Health level, 0 (healthy) to 4",
        Kind::Count,
    ),
];

/// The fields that the items of the list metric `key` can have, with the type of their values. An
/// item has a key besides, and not always every field.
pub fn fields(key: &str) -> &'static [(&'static str, Kind)] {
    match key {
        "agents.list" => &[("label", Kind::Text), ("elapsed", Kind::Duration)],
        "model.family" => &[("name", Kind::Text)],
        "tasks.list" => &[("status", Kind::Enum), ("title", Kind::Text)],
        _ => &[],
    }
}

/// The catalogued metric `key`, or None.
pub fn metric(key: &str) -> Option<&'static Metric> {
    CATALOGUE.iter().find(|m| m.key == key)
}
