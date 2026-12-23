//! A skin's `manifest.toml`: its name, version and description, the contract it was written for, and
//! the variables that its user may set.
//!
//! ```toml
//! name = "doom"
//! version = "1.0.0"
//! description = "The session as DOOM's status bar."
//! contract = 1
//!
//! [vars.faces]
//! type = "number"
//! description = "How many faces there are."
//! default = 5
//! ```

use std::collections::BTreeMap;

use semver::Version;
use toml_edit::{DocumentMut, Item, TableLike, Value};

use crate::contract;
use crate::lua::{Key, Literal, Param, ParamKind, Stored, VARS_LEVELS, vars_over};

/// The longest name of a skin, and of a declared variable.
pub const LONGEST: usize = 64;
/// From this whole number on, a script cannot tell one from the next.
const WHOLE: u64 = 1 << 53;

/// A variable that a skin declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Declared {
    pub param: Param,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: Version,
    pub description: String,
    pub contract: i64,
    pub vars: Vec<Declared>,
}

/// Whether `name` can be a skin's: small letters, digits and hyphens, the first one no hyphen. Only
/// such a name becomes a part of a path.
pub fn is_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= LONGEST
        && name.starts_with(is_plain)
        && name.chars().all(|c| is_plain(c) || c == '-')
}

/// The version that `text` is, like `1.2.3`. Only such a text becomes a part of a path.
pub fn version_of(text: &str) -> Option<Version> {
    let version = Version::parse(text).ok()?;
    (text.len() <= LONGEST).then_some(version)
}

fn is_var_name(name: &str) -> bool {
    name.len() <= LONGEST
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The text `key` of `table`, which must be there.
fn text(table: &dyn TableLike, key: &str) -> Result<String, String> {
    let item = table.get(key).ok_or(format!("it has no {key}"))?;
    let text = item.as_str().ok_or(format!("its {key} must be a string"))?;
    Ok(text.to_owned())
}

fn literal(value: &Value, levels: usize) -> Result<Literal, String> {
    let within = || {
        levels
            .checked_sub(1)
            .ok_or(format!("is more than {VARS_LEVELS} levels deep"))
    };
    Ok(match value {
        Value::Boolean(is) => Literal::Flag(*is.value()),
        Value::Integer(n) if n.value().unsigned_abs() < WHOLE => Literal::Number(*n.value() as f64),
        Value::Integer(_) => return Err("holds a number that is too large".into()),
        Value::Float(n) if n.value().is_finite() => Literal::Number(*n.value()),
        Value::Float(_) => return Err("holds a number that is not finite".into()),
        Value::String(text) => Literal::from(text.value().as_str()),
        Value::Datetime(_) => return Err("holds a time".into()),
        Value::Array(items) => {
            let levels = within()?;
            let entry = |(n, item)| Ok((Key::Index(n), literal(item, levels)?));
            let entries = (1..).zip(items).map(entry);
            Literal::Table(entries.collect::<Result<_, String>>()?)
        }
        Value::InlineTable(table) => {
            let levels = within()?;
            let entry = |(key, value)| Ok((Key::from(key), literal(value, levels)?));
            Literal::Table(table.iter().map(entry).collect::<Result<_, String>>()?)
        }
    })
}

/// The variable `name` as `item` declares it.
fn declared(name: &str, item: &Item) -> Result<Declared, String> {
    if !is_var_name(name) {
        return Err(
            "a declared name has letters, digits and underscores, and starts with no digit".into(),
        );
    }
    let table = item.as_table_like().ok_or("it must be a table")?;
    let known = ["type", "description", "default"];
    if let Some((other, _)) = table.iter().find(|(key, _)| !known.contains(key)) {
        return Err(format!("there is no property {other}"));
    }
    let kind = match text(table, "type")?.as_str() {
        "number" => ParamKind::Number,
        "string" => ParamKind::Text,
        "boolean" => ParamKind::Flag,
        "table" => ParamKind::Table,
        _ => return Err("its type must be number, string, boolean or table".into()),
    };
    let default = table.get("default").map(|item| {
        let value = item.clone().into_value();
        literal(&value.map_err(|_| "is missing".to_owned())?, VARS_LEVELS)
    });
    let default = default
        .transpose()
        .map_err(|why| format!("its default {why}"))?;
    if default.as_ref().is_some_and(|value| !kind.has(value)) {
        return Err("its default is not of its type".into());
    }
    Ok(Declared {
        description: text(table, "description")?,
        param: Param {
            name: name.into(),
            kind,
            default,
        },
    })
}

/// The TOML document `source`. The error is the first line of the parser's: it says what and where,
/// and the rest is a drawing of it.
pub fn toml(source: &str) -> Result<DocumentMut, String> {
    source.parse().map_err(|e: toml_edit::TomlError| {
        let message = e.to_string();
        message.lines().next().unwrap_or("it is no TOML").to_owned()
    })
}

impl Manifest {
    /// Reads a manifest; the error says what is wrong with it.
    pub fn parse(source: &str) -> Result<Manifest, String> {
        let doc = toml(source)?;
        // First of all: a manifest for a later contract may hold what is not known here.
        let contract = doc.get("contract").ok_or("it has no contract")?;
        let contract = contract.as_integer();
        let contract = contract.ok_or("its contract must be a whole number")?;
        contract::check(contract)?;
        let name = text(&*doc, "name")?;
        if !is_name(&name) {
            return Err(format!("{name:?} is not the name of a skin"));
        }
        let version = text(&*doc, "version")?;
        let vars = match doc.get("vars") {
            Some(vars) => vars
                .as_table_like()
                .ok_or("its vars must be a table")?
                .iter(),
            None => Box::new(std::iter::empty()),
        };
        let vars = vars
            .map(|(name, item)| declared(name, item).map_err(|why| format!("vars.{name}: {why}")));
        let vars: Vec<Declared> = vars.collect::<Result<_, _>>()?;
        let defaults: Stored = vars
            .iter()
            .filter_map(|v| Some((Key::from(v.param.name.as_str()), v.param.default.clone()?)))
            .collect::<BTreeMap<_, _>>();
        if let Some(over) = vars_over(&defaults) {
            return Err(format!("the defaults of its vars are over {over}"));
        }
        Ok(Manifest {
            version: version_of(&version)
                .ok_or(format!("{version:?} is not a version like 1.2.3"))?,
            name,
            description: text(&*doc, "description")?,
            contract,
            vars,
        })
    }

    pub fn params(&self) -> Vec<Param> {
        self.vars.iter().map(|v| v.param.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "name = 'doom'\nversion = '1.2.3'\ndescription = 'x'\ncontract = 1\n";

    fn error(source: &str) -> String {
        Manifest::parse(source).unwrap_err()
    }

    #[test]
    fn a_manifest_says_what_a_skin_is() {
        let source = format!(
            "{HEAD}[vars.faces]\ntype = 'number'\ndescription = 'How many.'\ndefault = 5\n\
             [vars.own]\ntype = 'table'\ndescription = ''\n\
             [vars.own.default]\nlist = ['a', true]\ndeep = {{ x = 0.5 }}\n\
             [vars.none]\ntype = 'string'\ndescription = ''\n"
        );
        let manifest = Manifest::parse(&source).unwrap();
        assert_eq!(manifest.name, "doom");
        assert_eq!(manifest.version, Version::new(1, 2, 3));
        assert_eq!(manifest.contract, 1);
        let [faces, own, none] = &manifest.vars[..] else {
            panic!("{manifest:?}");
        };
        assert_eq!(faces.description, "How many.");
        assert_eq!(faces.param.default, Some(Literal::Number(5.0)));
        let default = own.param.default.as_ref().unwrap();
        let text = crate::lua::parse(b"{ list = { 'a', true }, deep = { x = 0.5 } }", 9, 9);
        assert_eq!(default, &text.unwrap());
        assert_eq!(
            (none.param.kind, &none.param.default),
            (ParamKind::Text, &None)
        );
    }

    #[test]
    fn a_skin_for_a_later_contract_is_refused_before_anything_else_in_it() {
        let later = error("contract = 2\nname = 7");
        assert!(
            later.starts_with("it is written for contract 2 "),
            "{later}"
        );
        assert_eq!(error("contract = 0"), "there is no contract 0");
        assert_eq!(
            error("contract = '1'"),
            "its contract must be a whole number"
        );
        assert_eq!(error("name = 'doom'"), "it has no contract");
    }

    #[test]
    fn what_is_wrong_is_said() {
        assert!(!error("name = ").contains('\n'));
        for (from, to, why) in [
            ("'doom'", "'Doom'", "\"Doom\" is not the name of a skin"),
            ("'1.2.3'", "'1.2'", "\"1.2\" is not a version like 1.2.3"),
            ("'1.2.3'", "3", "its version must be a string"),
            ("description = 'x'\n", "", "it has no description"),
        ] {
            assert_eq!(error(&HEAD.replace(from, to)), why);
        }
        let deep = format!("{}{}", "[".repeat(33), "]".repeat(33));
        for (var, why) in [
            ("default = 'a'", "its default is not of its type"),
            (
                "default = nan",
                "its default holds a number that is not finite",
            ),
            (
                "default = 9007199254740992",
                "its default holds a number that is too large",
            ),
            ("default = 2026-01-01", "its default holds a time"),
            (
                &format!("default = {deep}"),
                "its default is more than 32 levels deep",
            ),
            ("defualt = 1", "there is no property defualt"),
        ] {
            let source = format!("{HEAD}[vars.a]\ntype = 'number'\ndescription = ''\n{var}\n");
            assert_eq!(error(&source), format!("vars.a: {why}"));
        }
        let odd = error(&format!("{HEAD}[vars.'a b']\ntype = 'number'"));
        assert!(odd.starts_with("vars.a b: a declared name has"), "{odd}");
        let many = format!("[{}]", "0,".repeat(10_000));
        let source = format!("{HEAD}[vars.a]\ntype = 'table'\ndescription = ''\ndefault = {many}");
        assert_eq!(
            error(&source),
            "the defaults of its vars are over 10000 entries"
        );
    }

    #[test]
    fn only_a_plain_name_and_a_version_become_a_path() {
        let longest = "a".repeat(LONGEST);
        for name in ["doom", "0", "my-skin-2", &longest] {
            assert!(is_name(name), "{name}");
        }
        let longer = "a".repeat(LONGEST + 1);
        let odd = [
            "", "-a", "Doom", "../x", "a/b", "a\\b", "a.b", "a@1", "c:", "é", "a\n", &longer,
        ];
        for name in odd {
            assert!(!is_name(name), "{name}");
        }
        assert!(version_of("1.2.3-rc.1+b.5").is_some());
        let long = format!("1.0.0-{longest}");
        for version in [
            "",
            "1.0",
            "1.0.0.0",
            "v1.0.0",
            "1.0.0-",
            "01.0.0",
            "1.0.0-a/../x",
            &long,
        ] {
            assert!(version_of(version).is_none(), "{version}");
        }
    }

    #[test]
    fn the_minimal_skin_has_a_manifest() {
        let source = include_str!("../../../skins/minimal/manifest.toml");
        assert_eq!(Manifest::parse(source).unwrap().name, "minimal");
    }
}
