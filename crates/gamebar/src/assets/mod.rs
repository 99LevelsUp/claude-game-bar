//! The asset store: where a game's assets (images, scripts, conversation libraries) are found, how a
//! missing one gets installed, and when an installed one goes. It keeps 3.x's store
//! (`src/platform/assets.js`) file for file, so a 3.x bar and this binary share one store.
//!
//! A game's assets are found:
//!   1. in a checkout of the repository, in its `packages/<game>/` folder;
//!   2. else in the store, as the one version of the game's npm package its manifest pins:
//!      `<user dir>/assets/<game>@<version>/node_modules/@claude-game-bar/<game>/`.
//!
//! A manifest pins its package by exact version and npm integrity (sha512). A manifest whose
//! version is 0.0.0 or whose integrity is not a sha512 one pins nothing: that game's assets come
//! from the checkout only, nothing is installed and nothing is reported.
//!
//! A pinned package that is missing is fetched from the npm registry over HTTPS ([`fetch`]); the
//! whole tarball must hash to the pinned sha512 before anything is decompressed. It is unpacked
//! into a temporary folder inside the store ([`unpack`]) that takes only plain files and folders,
//! then renamed to `<game>@<version>` under the store's lock, never over one that exists
//! ([`store`]).

pub mod fetch;
mod lock;
pub mod store;
pub mod unpack;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use lock::{alive, write_atomic, write_atomic_bytes};
pub use store::{Failure, FailureKind, Found, Install, Removal, Retry, Store};

/// The prefix of an npm integrity string, `sha512-<base64>`.
pub const SHA512_PREFIX: &str = "sha512-";

/// The npm scope every game's asset package lives in.
pub const ASSET_SCOPE: &str = "@claude-game-bar/";

/// The manifests of the games this binary knows, compiled in, by game name. A game the registry
/// (`src/games/index.js`) lists must be here too; a test compares the two.
const MANIFESTS: &[(&str, &str)] = &[
    (
        "default",
        include_str!("../../../../src/games/default/game.toml"),
    ),
    ("doom", include_str!("../../../../src/games/doom/game.toml")),
    (
        "minecraft",
        include_str!("../../../../src/games/minecraft/game.toml"),
    ),
];

/// The version of a game's asset package a manifest pins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// The game's name.
    pub game: String,
    /// The npm package, `@claude-game-bar/<game>`.
    pub package: String,
    /// The exact version.
    pub version: String,
    /// The npm integrity of the package's tarball, `sha512-<base64>`.
    pub integrity: String,
    /// The store folder's name, `<game>@<version>`.
    pub key: String,
}

impl Pin {
    /// The pin of `package` at `version` for `game`, or `None` when it pins nothing usable, as
    /// 3.x's `pinOf` decides: a package outside the project's scope or not named after its game,
    /// a version that is not semver-shaped or is the placeholder 0.0.0, or an integrity that is not
    /// a sha512 one.
    pub fn new(game: &str, package: &str, version: &str, integrity: &str) -> Option<Pin> {
        if !is_game_name(game) || package != format!("{ASSET_SCOPE}{game}") {
            return None;
        }
        if !is_version(version) || version == "0.0.0" || !is_integrity(integrity) {
            return None;
        }
        Some(Pin {
            game: game.to_owned(),
            package: package.to_owned(),
            version: version.to_owned(),
            integrity: integrity.to_owned(),
            key: format!("{game}@{version}"),
        })
    }
}

/// The pin a game manifest's text (`game.toml`) holds in its `[assets]` table, or `None`.
pub fn pin_of_manifest(text: &str) -> Option<Pin> {
    let manifest: toml::Table = text.parse().ok()?;
    let name = manifest.get("name")?.as_str()?;
    let assets = manifest.get("assets")?.as_table()?;
    Pin::new(
        name,
        assets.get("package")?.as_str()?,
        assets.get("version")?.as_str()?,
        assets.get("integrity")?.as_str()?,
    )
}

/// The pins compiled into this binary from the game manifests, one per game that pins a package,
/// in the games' name order.
pub fn pins() -> &'static [Pin] {
    static PINS: OnceLock<Vec<Pin>> = OnceLock::new();
    PINS.get_or_init(|| {
        MANIFESTS
            .iter()
            .filter_map(|(_, text)| pin_of_manifest(text))
            .collect()
    })
}

/// The compiled-in pin of game `game`, or `None` when it pins nothing.
pub fn pin(game: &str) -> Option<&'static Pin> {
    pins().iter().find(|p| p.game == game)
}

/// The names of the games whose manifests are compiled in, sorted.
pub fn games() -> impl Iterator<Item = &'static str> {
    MANIFESTS.iter().map(|(name, _)| *name)
}

/// The folder of game `game`'s assets in a checkout whose packages live in `packages_root`
/// (`<checkout>/packages`), or `None` when there is none.
pub fn checkout_root(game: &str, packages_root: &Path) -> Option<PathBuf> {
    if !is_game_name(game) {
        return None;
    }
    let dir = packages_root.join(game);
    dir.is_dir().then_some(dir)
}

/// The time now in milliseconds since the Unix epoch, as 3.x's `Date.now()`.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*$`
pub(crate) fn is_game_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && is_alnum(b[0])
        && b[1..]
            .iter()
            .all(|&c| is_alnum(c) || c == b'_' || c == b'-')
}

/// `\d+\.\d+\.\d+` at the start of `s`; returns the rest.
fn split_core_version(s: &str) -> Option<&str> {
    let mut rest = s;
    for i in 0..3 {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &rest[digits..];
        if i < 2 {
            rest = rest.strip_prefix('.')?;
        }
    }
    Some(rest)
}

fn is_ident_chars(s: &str, extra: &[u8]) -> bool {
    s.bytes().all(|c| is_alnum(c) || extra.contains(&c))
}

/// `^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$`
pub(crate) fn is_version(s: &str) -> bool {
    let Some(rest) = split_core_version(s) else {
        return false;
    };
    let (pre, build) = match rest.find('+') {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let pre_ok = pre.is_empty()
        || pre
            .strip_prefix('-')
            .is_some_and(|p| !p.is_empty() && is_ident_chars(p, b".-"));
    let build_ok = build.is_none_or(|b| !b.is_empty() && is_ident_chars(b, b".-"));
    pre_ok && build_ok
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]*@\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]*)?$`: a store folder of one
/// version, the only folders the cleanup removes.
pub(crate) fn is_version_dir(s: &str) -> bool {
    let Some((game, version)) = s.split_once('@') else {
        return false;
    };
    if !is_game_name(game) {
        return false;
    }
    let Some(rest) = split_core_version(version) else {
        return false;
    };
    rest.is_empty()
        || (matches!(rest.as_bytes()[0], b'-' | b'+') && is_ident_chars(&rest[1..], b".+-"))
}

/// `^sha512-[A-Za-z0-9+/]+={0,2}$`
pub(crate) fn is_integrity(s: &str) -> bool {
    let Some(b64) = s.strip_prefix(SHA512_PREFIX) else {
        return false;
    };
    let body = b64.trim_end_matches('=');
    let pad = b64.len() - body.len();
    !body.is_empty() && pad <= 2 && body.bytes().all(|c| is_alnum(c) || c == b'+' || c == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "sha512-m/Mpt9S2N9KqLVxUG8Gnob7ULj3lzpEuWQwS0SMCPFLbRMnCWs8Ie3VtViY0ljOI08sdOy2AY3kuFt9NMwQqAA==";

    fn games_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/games")
    }

    #[test]
    fn a_pin_is_valid_only_as_3x_pin_of_says() {
        let pkg = "@claude-game-bar/doom";
        assert!(Pin::new("doom", pkg, "1.0.0", SHA).is_some());
        assert!(Pin::new("doom", pkg, "1.2.3-rc.1+b.5", SHA).is_some());
        // The placeholder version pins nothing.
        assert!(Pin::new("doom", pkg, "0.0.0", SHA).is_none());
        // A package outside the scope, or not named after its game.
        assert!(Pin::new("doom", "@evil/doom", "1.0.0", SHA).is_none());
        assert!(Pin::new("doom", "@claude-game-bar/minecraft", "1.0.0", SHA).is_none());
        // Not a semver-shaped version.
        for v in ["1.0", "v1.0.0", "1.0.0-", "1.0.0+", "1.0.0/../x", ""] {
            assert!(Pin::new("doom", pkg, v, SHA).is_none(), "{v}");
        }
        // Not a sha512 integrity, or an empty one.
        for i in ["sha1-abc=", "", "sha512-", "sha512-a===", "sha512-a b"] {
            assert!(Pin::new("doom", pkg, "1.0.0", i).is_none(), "{i}");
        }
        // A game name that could leave the store.
        assert!(Pin::new("../x", "@claude-game-bar/../x", "1.0.0", SHA).is_none());
        let p = Pin::new("doom", pkg, "1.0.0", SHA).unwrap();
        assert_eq!(p.key, "doom@1.0.0");
    }

    #[test]
    fn a_placeholder_manifest_pins_nothing() {
        let text = "name = \"doom\"\n[assets]\npackage = \"@claude-game-bar/doom\"\n\
                    version = \"0.0.0\"\nintegrity = \"\"\n";
        assert!(pin_of_manifest(text).is_none());
        assert!(pin_of_manifest("name = \"default\"\n").is_none());
    }

    #[test]
    fn version_folders_match_3x() {
        for ok in [
            "doom@1.0.0",
            "doom@1.0.0-rc.1",
            "a_b-c@10.20.30+x.y",
            "doom@1.0.0-",
        ] {
            assert!(is_version_dir(ok), "{ok}");
        }
        for bad in [
            ".tmp-1-x",
            "doom",
            "doom@1.0",
            "@1.0.0",
            "-doom@1.0.0",
            "doom@1.0.0 x",
            "doom@1.0.0.retry",
        ] {
            assert!(!is_version_dir(bad), "{bad}");
        }
    }

    #[test]
    fn compiled_pins_match_the_manifests_on_disk() {
        for name in games() {
            let text = std::fs::read_to_string(games_dir().join(name).join("game.toml")).unwrap();
            assert_eq!(pin_of_manifest(&text).as_ref(), pin(name), "{name}");
        }
        assert!(pin("doom").is_some());
        assert!(pin("minecraft").is_some());
        assert!(pin("default").is_none());
        for p in pins() {
            assert_eq!(p.package, format!("{ASSET_SCOPE}{}", p.game));
        }
    }

    #[test]
    fn every_game_of_the_registry_is_compiled_in() {
        let mut on_disk: Vec<String> = std::fs::read_dir(games_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().join("game.toml").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        on_disk.sort();
        assert_eq!(on_disk, games().collect::<Vec<_>>());
    }
}
