//! The effort level a session starts with. Claude Code tells the level only with a request, so until
//! the first one it is worked out here the way Claude Code does: the environment, then the saved
//! levels, then the model's own default. A level given at launch (`--effort`) cannot be seen.

const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// What one source of settings says of the effort.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    /// `user`, `project`, `local`, `flag` or `policy`.
    pub source: String,
    /// `effortLevel`.
    pub level: Option<String>,
    /// `effortLevel` of the entries of `modelSettings`, by the model.
    pub models: Vec<(String, String)>,
}

/// The family and the version in a model's id, whatever stands around them: a provider's name, a
/// date or `[1m]`.
fn model(id: &str) -> Option<(&str, u32, u32)> {
    let (_, name) = id.split_once("claude-")?;
    let mut parts = name.split(|c: char| !c.is_ascii_alphanumeric());
    let family = parts.next()?;
    let mut number = || {
        let part = parts.next().filter(|p| p.len() < 3);
        part.and_then(|p| p.parse().ok())
    };
    let major = number()?;
    Some((family, major, number().unwrap_or(0)))
}

/// The level a session of the model `id` starts with. `env` is `CLAUDE_CODE_EFFORT_LEVEL`, `saved`
/// begins with the source that goes first. None for a model without effort or an unknown one, and
/// where no level is sent.
pub fn at_start(id: &str, env: Option<&str>, saved: &[Saved]) -> Option<String> {
    let known = |level: &str| LEVELS.contains(&level).then(|| level.to_owned());
    let (family, major, minor) = model(id)?;
    let version = (major, minor);
    let (first, new) = match family {
        "fable" => ((5, 0), (5, 2)),
        "opus" | "sonnet" => ((4, 6), (5, 5)),
        "haiku" => ((5, 5), (5, 5)),
        _ => return None,
    };
    if version < first {
        return None;
    }
    let env = env.map(str::trim);
    if matches!(env, Some("auto" | "unset")) {
        return None;
    }
    if let Some(level) = env.and_then(known) {
        return Some(level);
    }
    let is_new = version >= new;
    for one in saved {
        let of_model = one.models.iter().find(|(name, level)| {
            model(name) == Some((family, major, minor)) && known(level).is_some()
        });
        // The user's own level for all models does not count for the newer ones.
        let of_all = one.level.as_ref();
        let of_all = of_all.filter(|_| !(is_new && one.source == "user"));
        let level = of_model.map(|(_, level)| level).or(of_all);
        if let Some(level) = level.and_then(|level| known(level)) {
            return Some(level);
        }
    }
    let default = match (family, version) {
        _ if is_new => "medium",
        ("opus", (4, 7)) => "xhigh",
        _ => "high",
    };
    Some(default.to_owned())
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;

    fn saved(source: &str, level: Option<&str>, models: &[(&str, &str)]) -> Saved {
        let models = models.iter().map(|(m, l)| ((*m).into(), (*l).into()));
        Saved {
            source: source.into(),
            level: level.map(Into::into),
            models: models.collect(),
        }
    }

    #[test]
    fn a_model_has_its_own_default() {
        for (id, level) in [
            ("claude-opus-5-6", Some("medium")),
            ("claude-opus-5-5[1m]", Some("medium")),
            ("claude-haiku-5-5-20261001", Some("medium")),
            ("us.anthropic.claude-sonnet-5-5-v1:0", Some("medium")),
            ("claude-opus-6", Some("medium")),
            ("claude-fable-5-1", Some("high")),
            ("claude-sonnet-5", Some("high")),
            ("claude-sonnet-5-20260601", Some("high")),
            ("claude-opus-4-7", Some("xhigh")),
            ("claude-haiku-4-5-20251001", None),
            ("claude-3-5-sonnet-20241022", None),
            ("Opus 5.5", None),
            ("", None),
        ] {
            assert_eq!(at_start(id, None, &[]).as_deref(), level, "{id}");
        }
    }

    #[test]
    fn what_is_saved_goes_before_the_default() {
        let of = |id: &str, saved: &[Saved]| at_start(id, None, saved).unwrap();
        let user = saved("user", Some("high"), &[("claude-opus-5-5", "low")]);
        assert_eq!(of("claude-opus-5-5[1m]", from_ref(&user)), "low");
        // The user's level for all models counts for the older ones alone.
        assert_eq!(of("claude-opus-5-6", from_ref(&user)), "medium");
        assert_eq!(of("claude-opus-4-7", from_ref(&user)), "high");
        // That of a project counts for all, and its source goes first.
        let project = saved("project", Some("xhigh"), &[]);
        assert_eq!(of("claude-opus-5-5", &[project, user.clone()]), "xhigh");
        // One that is no level is passed over.
        let wrong = saved("local", Some("huge"), &[("claude-opus-5-5", "")]);
        assert_eq!(of("claude-opus-5-5", &[wrong, user]), "low");
    }

    #[test]
    fn the_environment_goes_first() {
        let user = [saved("user", None, &[("claude-opus-5-5", "low")])];
        let of = |env| at_start("claude-opus-5-5", Some(env), &user);
        assert_eq!(of("max").as_deref(), Some("max"));
        assert_eq!(of("auto"), None);
        assert_eq!(of("unset"), None);
        assert_eq!(of("huge").as_deref(), Some("low"));
        assert_eq!(at_start("claude-haiku-4-5", Some("max"), &user), None);
    }
}
