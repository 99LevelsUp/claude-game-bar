//! The Claude model family the bar knows: one model per tier (Fable, Opus, Sonnet, Haiku, ...),
//! the newest version of each that it has seen, so a new model generation reaches a skin without
//! anyone editing a list.
//!
//! The bar cannot ask Anthropic which models exist. It sees the running model's name and the
//! advisor's in every session and learns from those: a name of a known tier with a higher version
//! replaces that tier's model, a name of a new tier joins the family at its end. `SEED_FAMILY` is
//! where it starts; what it learned is kept in the user directory (`models.json`), shared by every
//! installation. A name is "<tier> <version>", the version digits and dots ("Opus 5.5"); a name
//! that does not read that way is not learned. A tier never leaves the family.

use serde_json::json;

use crate::dirs::{read_json, user_dir, write_atomic};
use crate::host::Host;
use crate::json::stringify;

/// The newest model of each tier, before the bar has seen any session's model.
pub const SEED_FAMILY: [&str; 4] = ["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"];

/// A model's display name read as a tier and a version.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The tier, lower case.
    pub tier: String,
    pub version: Vec<f64>,
    /// `<tier> <version>` as written.
    pub name: String,
}

/// `^([A-Za-z][A-Za-z-]*)\s+(\d+(?:\.\d+)*)$` on the trimmed name, or None.
pub fn parse_model(name: &str) -> Option<Model> {
    let s = name.trim();
    let tier_len = s
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'-')
        .count();
    if tier_len == 0 || !s.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let tier = &s[..tier_len];
    let rest = &s[tier_len..];
    let version = rest.trim_start();
    if version.len() == rest.len() {
        return None; // no whitespace between them
    }
    let parts: Vec<&str> = version.split('.').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(Model {
        tier: tier.to_ascii_lowercase(),
        version: parts
            .iter()
            .map(|p| p.parse())
            .collect::<Result<_, _>>()
            .ok()?,
        name: format!("{tier} {version}"),
    })
}

/// Is version `a` newer than `b`, part by part (a missing part is 0)?
fn newer(a: &[f64], b: &[f64]) -> bool {
    for i in 0..a.len().max(b.len()) {
        let d = a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0);
        if d != 0.0 {
            return d > 0.0;
        }
    }
    false
}

/// `family` (a list of names) with the `seen` names learned into it, in its order, new tiers at
/// the end. Names of `family` that do not parse are dropped.
pub fn learn_family(family: &[String], seen: &[String]) -> Vec<Model> {
    let mut out: Vec<Model> = Vec::new();
    for n in family.iter().chain(seen) {
        let Some(p) = parse_model(n) else { continue };
        match out.iter().position(|m| m.tier == p.tier) {
            None => out.push(p),
            Some(i) => {
                if newer(&p.version, &out[i].version) {
                    out[i] = p;
                }
            }
        }
    }
    out
}

/// The name of the file that holds the learned family.
pub const FAMILY_FILE: &str = "models.json";

/// Where the learned family is kept.
pub fn family_file<H: Host + ?Sized>(host: &mut H) -> String {
    let dir = user_dir(host);
    host.paths().join(&[&dir, FAMILY_FILE])
}

fn read_family<H: Host + ?Sized>(host: &mut H, file: &str) -> Vec<String> {
    // None learned yet, or unreadable: the seed.
    let doc = read_json(host, file).unwrap_or_default();
    let names = doc["family"].as_array().into_iter().flatten();
    names
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect()
}

/// The family after learning the `seen` names (the running model, the advisor), written back when
/// it changed. Never fails: a file that cannot be read or written leaves the family the seed plus
/// what this render saw. The file is read each time; keeping its contents in memory until it
/// changed would give the same result.
pub fn model_family<H: Host + ?Sized>(host: &mut H, seen: &[String]) -> Vec<Model> {
    let file = family_file(host);
    let known = read_family(host, &file);
    let mut start: Vec<String> = SEED_FAMILY.map(str::to_owned).to_vec();
    start.extend(known.iter().cloned());
    let family = learn_family(&start, seen);
    let names: Vec<&str> = family.iter().map(|m| m.name.as_str()).collect();
    if names != known {
        let dir = host.paths().dirname(&file);
        if host.mkdir_all(&dir).is_ok() {
            let text = stringify(&json!({ "family": names }));
            let _ = write_atomic(host, &file, &text); // the next render tries again
        }
    }
    family
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::testhost::MemHost;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn names(family: Vec<Model>) -> Vec<String> {
        family.into_iter().map(|m| m.name).collect()
    }

    fn learned(family: &[String], seen: &[String]) -> Vec<String> {
        names(learn_family(family, seen))
    }

    fn family_of(h: &mut MemHost, seen: &[String]) -> Vec<String> {
        names(model_family(h, seen))
    }

    const SEED: [&str; 4] = ["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"];

    #[test]
    fn display_names_read_as_tier_and_version() {
        let m = parse_model("Opus 5.5").unwrap();
        assert_eq!(
            (m.tier.as_str(), m.version.as_slice(), m.name.as_str()),
            ("opus", &[5.0, 5.0][..], "Opus 5.5")
        );
        assert_eq!(parse_model(" Haiku 4.5 ").unwrap().name, "Haiku 4.5");
        assert_eq!(parse_model("Sonnet 6").unwrap().version[0], 6.0);
        for n in ["", "Opus", "claude-opus-5-5", "5.5", "Opus 5.5 beta"] {
            assert!(parse_model(n).is_none(), "{n:?}");
        }
    }

    #[test]
    fn learning_keeps_one_model_per_tier() {
        let seed = strs(&SEED);
        assert_eq!(
            learned(&seed, &strs(&["Opus 5.6"])),
            ["Fable 5.2", "Opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        assert_eq!(learned(&seed, &strs(&["Opus 5.4", "Haiku 4.5"])), SEED);
        assert_eq!(learned(&seed, &strs(&["Opus 5.10"]))[1], "Opus 5.10");
        assert_eq!(
            learned(&seed, &strs(&["Kite 1.0"])),
            [
                "Fable 5.2",
                "Opus 5.5",
                "Sonnet 5.5",
                "Haiku 5.5",
                "Kite 1.0"
            ]
        );
        assert_eq!(
            learned(&seed, &strs(&["opus 5.6"])),
            ["Fable 5.2", "opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        assert_eq!(learned(&seed, &strs(&["", "nonsense"])), SEED);
    }

    #[test]
    fn the_family_is_kept_in_the_user_directory() {
        let mut h = MemHost::new();
        assert_eq!(family_of(&mut h, &[]), SEED);
        assert_eq!(
            family_of(&mut h, &strs(&["Opus 5.6"])),
            ["Fable 5.2", "Opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        let file = family_file(&mut h);
        assert_eq!(
            h.text(&file).unwrap(),
            r#"{"family":["Fable 5.2","Opus 5.6","Sonnet 5.5","Haiku 5.5"]}"#
        );
        assert_eq!(family_of(&mut h, &strs(&["Opus 5.5"]))[1], "Opus 5.6");
        h.put(&file, "{ broken");
        assert_eq!(family_of(&mut h, &[]), SEED);
    }
}
