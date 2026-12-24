//! Where a game's assets (images, scripts, conversation libraries) are found for a render.
//!
//! A skin names an asset as `<game>:<path>`; a path without a game is the skin's own, inside its
//! folder. A game's assets are in the `packages/<game>/` folder of a checkout of the repository.
//! Without one, the elements that need them draw their defaults.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::games::Registry;
use crate::host::{Host, observe};
use crate::js::Value;
use crate::warning::Warning;

/// `[A-Za-z0-9][A-Za-z0-9_-]*`
pub fn is_game_name(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f.is_ascii_alphanumeric())
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
}

fn is_dir<H: Host + ?Sized>(host: &mut H, p: &str) -> bool {
    host.stat(p).map(|s| s.is_dir).unwrap_or(false)
}

/// Where a checkout keeps each game's assets: `<package root>/packages`.
pub fn checkout_packages<H: Host + ?Sized>(host: &H) -> String {
    let p = host.paths();
    p.join(&[&p.cwd, "packages"])
}

/// A checkout's folder of the assets of `game`, or None.
pub fn checkout_root<H: Host + ?Sized>(
    host: &mut H,
    game: &str,
    packages_root: &str,
) -> Option<String> {
    if !is_game_name(game) {
        return None;
    }
    let dir = host.paths().join(&[packages_root, game]);
    if is_dir(host, &dir) { Some(dir) } else { None }
}

/// Is `file` anywhere but strictly inside `root`? `root` itself counts as outside.
pub fn leads_outside<H: Host + ?Sized>(host: &H, root: &str, file: &str) -> bool {
    let p = host.paths();
    let back = p.relative(root, file);
    let sep = p.sep();
    back.is_empty() || back == ".." || back.starts_with(&format!("..{sep}")) || p.is_absolute(&back)
}

/// `rel` inside `root`, whether it exists there or not; None for a path that leads out of it.
fn inside<H: Host + ?Sized>(host: &H, root: Option<&str>, rel: &str) -> Option<String> {
    let root = root?;
    if rel.is_empty() || host.paths().is_absolute(rel) {
        return None;
    }
    let file = host.paths().resolve(&[root, rel]);
    if leads_outside(host, root, &file) {
        None
    } else {
        Some(file)
    }
}

/// What an asset reference names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetRef {
    /// `<game>:<path>`
    Game { game: String, path: String },
    /// A reference that names an npm package (`npm:<name>` or `@scope/...`).
    Package { name: String },
    /// A path in the skin's own folder.
    Own { path: String },
}

/// `^([A-Za-z0-9][A-Za-z0-9_-]+):(.*)$`: a game's name of two characters or more (a drive letter
/// is not a game's name), a colon, a path.
fn game_ref(r: &str) -> Option<(String, String)> {
    let (g, rest) = r.split_once(':')?;
    // `.` matches no line terminator.
    if has_game_prefix(r) && !rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        Some((g.to_string(), rest.to_string()))
    } else {
        None
    }
}

pub fn parse_asset_ref(r: &str) -> AssetRef {
    if r.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("npm:")) {
        return AssetRef::Package {
            name: r[4..].split(':').next().unwrap_or("").to_string(),
        };
    }
    if r.starts_with('@') {
        return AssetRef::Package {
            name: r.split(':').next().unwrap_or("").to_string(),
        };
    }
    match game_ref(r) {
        Some((game, path)) => AssetRef::Game { game, path },
        None => AssetRef::Own {
            path: r.to_string(),
        },
    }
}

/// Does the reference start with a game's name and a colon (`^[A-Za-z0-9][A-Za-z0-9_-]+:`)?
pub fn has_game_prefix(r: &str) -> bool {
    r.split_once(':')
        .is_some_and(|(g, _)| g.len() >= 2 && is_game_name(g))
}

fn warning(cause: &str, subject: &str, message: String) -> Warning {
    Warning {
        key: format!("assets|{cause}|{subject}"),
        cause: cause.to_string(),
        skin: None,
        element: None,
        subject: Some(subject.to_string()),
        message,
    }
}

/// One render's asset lookups.
pub struct AssetResolver {
    folder: Option<String>,
    packages_root: String,
    roots: HashMap<String, Option<String>>,
    warned: IndexMap<String, Warning>,
}

impl AssetResolver {
    /// `folder` is where a skin's own references resolve (a user skin's folder, a bundled skin's
    /// game folder).
    pub fn new<H: Host + ?Sized>(host: &H, folder: Option<String>) -> AssetResolver {
        AssetResolver {
            folder,
            packages_root: checkout_packages(host),
            roots: HashMap::new(),
            warned: IndexMap::new(),
        }
    }

    fn warn(&mut self, w: Warning) {
        self.warned.entry(w.key.clone()).or_insert(w);
    }

    /// The folder of game `name`'s assets. `lookup` gives the name of a game of the registry.
    pub fn need<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        lookup: &dyn Fn(&str) -> Option<String>,
        name: &str,
    ) -> Option<String> {
        if let Some(r) = self.roots.get(name) {
            return r.clone();
        }
        let mut root = None;
        if name.starts_with('@') || name.contains('/') || name.contains(':') {
            self.warn(warning(
                "asset-package",
                name,
                format!("{name}: assets are named by game (game:path), not by package; not used"),
            ));
        } else {
            match lookup(name) {
                None => self.warn(warning(
                    "unknown-game",
                    name,
                    format!("no game is called {name}; its assets are not used"),
                )),
                Some(game) => {
                    // Where the game's assets were found is a recorded read.
                    let packages_root = self.packages_root.clone();
                    let found = observe(host, "assets.checkout", |h| {
                        Ok(Value::from(checkout_root(h, &game, &packages_root)))
                    })
                    .unwrap_or(Value::Null);
                    root = match found {
                        Value::Str(s) if !s.is_empty() => Some(s),
                        _ => None,
                    };
                }
            }
        }
        self.roots.insert(name.to_string(), root.clone());
        root
    }

    /// The file or folder a reference names, or None (the element then draws its default); a
    /// path its folder does not have is reported.
    pub fn resolve<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        lookup: &dyn Fn(&str) -> Option<String>,
        r: &str,
    ) -> Option<String> {
        if r.is_empty() {
            return None;
        }
        let root = match parse_asset_ref(r) {
            AssetRef::Package { name } => {
                let n = if name.starts_with('@') {
                    name
                } else {
                    format!("npm:{name}")
                };
                return self.need(host, lookup, &n);
            }
            AssetRef::Own { path } => (self.folder.clone(), path),
            AssetRef::Game { game, path } => (self.need(host, lookup, &game), path),
        };
        let file = inside(host, root.0.as_deref(), &root.1)?;
        if host.exists(&file) {
            return Some(file);
        }
        self.report("asset-not-found", r);
        None
    }

    /// Reports a file an element could not use.
    pub fn report(&mut self, cause: &str, r: &str) {
        match cause {
            "asset-unreadable" => self.warn(warning(
                cause,
                r,
                format!("{r} cannot be read as a picture; drawing the default"),
            )),
            "asset-not-found" => self.warn(warning(
                cause,
                r,
                format!("{r} is not there; drawing the default"),
            )),
            _ => {}
        }
    }

    /// What the bar should say, one warning per package or reference, in the order first met.
    pub fn warnings(&self) -> Vec<Warning> {
        self.warned.values().cloned().collect()
    }
}

/// The lookup of a game by name in `registry`, as the asset lookups need it.
fn find_in(registry: &Registry) -> impl Fn(&str) -> Option<String> + '_ {
    move |n| registry.find_game(n).map(|g| g.name.clone())
}

/// One render's asset lookups with the registry's games: what the fit and the draw resolve a
/// skin's asset references through.
pub struct RenderAssets<'a> {
    pub lookups: AssetResolver,
    pub registry: &'a Registry,
}

impl<'a> RenderAssets<'a> {
    pub fn new(
        host: &dyn Host,
        registry: &'a Registry,
        folder: Option<String>,
    ) -> RenderAssets<'a> {
        RenderAssets {
            lookups: AssetResolver::new(host, folder),
            registry,
        }
    }

    /// The folder of game `name`'s assets.
    pub fn need(&mut self, host: &mut dyn Host, name: &str) -> Option<String> {
        self.lookups.need(host, &find_in(self.registry), name)
    }

    pub fn warnings(&self) -> Vec<Warning> {
        self.lookups.warnings()
    }
}

impl crate::nodes::AssetResolver for RenderAssets<'_> {
    fn resolve(&mut self, host: &mut dyn Host, reference: &str) -> Option<String> {
        self.lookups
            .resolve(host, &find_in(self.registry), reference)
    }

    fn report(&mut self, cause: &str, reference: &str) {
        self.lookups.report(cause, reference);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_posix_sibling_whose_name_holds_a_backslash_is_outside() {
        use crate::path::Platform;
        use crate::raster::test_host::MemHost;
        let posix = MemHost::with_platform(Platform::Linux);
        let file = posix.paths().resolve(&["/r/doom", "../doom\\x.png"]);
        assert_eq!(file, "/r/doom\\x.png");
        assert!(leads_outside(&posix, "/r/doom", &file));
        assert!(!leads_outside(&posix, "/r/doom", "/r/doom/x\\y.png"));
        let windows = MemHost::with_platform(Platform::Win32);
        assert!(!leads_outside(
            &windows,
            "C:\\r\\doom",
            "C:\\r\\doom\\x.png"
        ));
        assert!(leads_outside(
            &windows,
            "C:\\r\\doom",
            "C:\\r\\doom2\\x.png"
        ));
    }

    #[test]
    fn references_name_games_packages_or_own_paths() {
        assert_eq!(
            parse_asset_ref("doom:images/x.png"),
            AssetRef::Game {
                game: "doom".into(),
                path: "images/x.png".into()
            }
        );
        assert_eq!(
            parse_asset_ref("C:/x"),
            AssetRef::Own {
                path: "C:/x".into()
            }
        );
        assert_eq!(
            parse_asset_ref("npm:foo:bar"),
            AssetRef::Package { name: "foo".into() }
        );
        assert_eq!(
            parse_asset_ref("@scope/pkg:x"),
            AssetRef::Package {
                name: "@scope/pkg".into()
            }
        );
        assert_eq!(
            parse_asset_ref("images/x.png"),
            AssetRef::Own {
                path: "images/x.png".into()
            }
        );
    }
}
