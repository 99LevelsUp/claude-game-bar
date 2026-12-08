//! The Claude model family the bar knows: one model per tier (Fable, Opus, Sonnet, Haiku, ...),
//! the newest version of each that it has seen. The chat casts its other players from it, so a new
//! model generation reaches the chat without anyone editing a list.
//!
//! The bar cannot ask Anthropic which models exist. It sees the running model's name and the
//! advisor's in every session and learns from those: a name of a known tier with a higher version
//! replaces that tier's model, a name of a new tier joins the family at its end. `SEED_FAMILY` is
//! where it starts; what it learned is kept in the user directory (`models.json`), shared by every
//! installation. A name is "<tier> <version>", the version digits and dots ("Opus 5.5"); a name
//! that does not read that way is not learned. A tier never leaves the family.

use crate::dirs::{user_dir, write_atomic};
use crate::host::Host;
use crate::js::{Obj, Value, is_js_whitespace, js_trim, json_parse, json_stringify};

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
pub fn parse_model(name: &Value) -> Option<Model> {
    let s = js_trim(name.as_str()?);
    let tier_len = s
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'-')
        .count();
    if tier_len == 0 || !s.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let tier = &s[..tier_len];
    let rest = &s[tier_len..];
    let version = rest.trim_start_matches(is_js_whitespace);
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
            .map(|p| crate::js::string_to_number(p))
            .collect(),
        name: format!("{tier} {version}"),
    })
}

/// Is version `a` newer than `b`, part by part (a missing part is 0)?
fn newer(a: &[f64], b: &[f64]) -> bool {
    for i in 0..a.len().max(b.len()) {
        let d = a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0);
        if d != 0.0 && !d.is_nan() {
            return d > 0.0;
        }
    }
    false
}

/// `family` (a list of names) with the `seen` names learned into it, in its order, new tiers at
/// the end. Names of `family` that do not parse are dropped.
pub fn learn_family(family: &[Value], seen: &[Value]) -> Vec<String> {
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
    out.into_iter().map(|m| m.name).collect()
}

/// Where the learned family is kept.
pub fn family_file<H: Host + ?Sized>(host: &mut H) -> String {
    let dir = user_dir(host);
    host.paths().join(&[&dir, "models.json"])
}

fn read_family<H: Host + ?Sized>(host: &mut H, file: &str) -> Vec<Value> {
    // None learned yet, or unreadable: the seed.
    match host.read_text(file).ok().map(|t| json_parse(&t)) {
        Some(Ok(data)) => match data.get("family").as_arr() {
            Some(a) => a.iter().filter(|n| n.as_str().is_some()).cloned().collect(),
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn names(v: &[String]) -> Value {
    Value::Arr(v.iter().map(|s| Value::Str(s.clone())).collect())
}

/// The family after learning the `seen` names (the running model, the advisor), written back when
/// it changed. Never fails: a file that cannot be read or written leaves the family the seed plus
/// what this render saw. (3.x kept the file's contents in memory until it changed; the result is
/// the same, so the port reads it each time.)
pub fn model_family<H: Host + ?Sized>(host: &mut H, seen: &[Value]) -> Vec<String> {
    let file = family_file(host);
    let known = read_family(host, &file);
    let mut start: Vec<Value> = SEED_FAMILY.iter().map(|s| Value::str(*s)).collect();
    start.extend(known.iter().cloned());
    let seen: Vec<Value> = seen.iter().filter(|n| n.truthy()).cloned().collect();
    let family = learn_family(&start, &seen);
    if json_stringify(&names(&family), "") != json_stringify(&Value::Arr(known), "") {
        let dir = host.paths().dirname(&file);
        if host.mkdir_all(&dir).is_ok() {
            let mut o = Obj::new();
            o.set("family", names(&family));
            if let Some(text) = json_stringify(&Value::Obj(o), "") {
                let _ = write_atomic(host, &file, &text); // the next render tries again
            }
        }
    }
    family
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::testhost::MemHost;

    fn strs(v: &[&str]) -> Vec<Value> {
        v.iter().map(|s| Value::str(*s)).collect()
    }

    const SEED: [&str; 4] = ["Fable 5.2", "Opus 5.5", "Sonnet 5.5", "Haiku 5.5"];

    #[test]
    fn display_names_read_as_tier_and_version() {
        let m = parse_model(&Value::str("Opus 5.5")).unwrap();
        assert_eq!(
            (m.tier.as_str(), m.version.as_slice(), m.name.as_str()),
            ("opus", &[5.0, 5.0][..], "Opus 5.5")
        );
        assert_eq!(
            parse_model(&Value::str(" Haiku 4.5 ")).unwrap().name,
            "Haiku 4.5"
        );
        assert_eq!(
            parse_model(&Value::str("Sonnet 6")).unwrap().version[0],
            6.0
        );
        for n in [
            Value::str(""),
            Value::str("Opus"),
            Value::str("claude-opus-5-5"),
            Value::str("5.5"),
            Value::str("Opus 5.5 beta"),
            Value::Null,
            Value::Num(42.0),
        ] {
            assert!(parse_model(&n).is_none(), "{n:?}");
        }
    }

    #[test]
    fn learning_keeps_one_model_per_tier() {
        let seed = strs(&SEED);
        assert_eq!(
            learn_family(&seed, &strs(&["Opus 5.6"])),
            ["Fable 5.2", "Opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        assert_eq!(learn_family(&seed, &strs(&["Opus 5.4", "Haiku 4.5"])), SEED);
        assert_eq!(learn_family(&seed, &strs(&["Opus 5.10"]))[1], "Opus 5.10");
        assert_eq!(
            learn_family(&seed, &strs(&["Kite 1.0"])),
            [
                "Fable 5.2",
                "Opus 5.5",
                "Sonnet 5.5",
                "Haiku 5.5",
                "Kite 1.0"
            ]
        );
        assert_eq!(
            learn_family(&seed, &strs(&["opus 5.6"])),
            ["Fable 5.2", "opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        assert_eq!(
            learn_family(
                &seed,
                &[Value::Null, Value::str("nonsense"), Value::Undefined]
            ),
            SEED
        );
    }

    #[test]
    fn the_family_is_kept_in_the_user_directory() {
        let mut h = MemHost::new();
        assert_eq!(model_family(&mut h, &[]), SEED);
        assert_eq!(
            model_family(&mut h, &strs(&["Opus 5.6"])),
            ["Fable 5.2", "Opus 5.6", "Sonnet 5.5", "Haiku 5.5"]
        );
        let file = family_file(&mut h);
        assert_eq!(
            h.text(&file).unwrap(),
            r#"{"family":["Fable 5.2","Opus 5.6","Sonnet 5.5","Haiku 5.5"]}"#
        );
        assert_eq!(model_family(&mut h, &strs(&["Opus 5.5"]))[1], "Opus 5.6");
        h.put(&file, "{ broken");
        assert_eq!(model_family(&mut h, &[]), SEED);
    }
}
