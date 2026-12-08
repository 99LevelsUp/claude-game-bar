//! Where a game's assets (images, scripts, conversation libraries) are found for a render, and
//! the record of which store versions the skins drawn use.
//!
//! A skin names an asset as `<game>:<path>`; a path without a game is the skin's own, inside its
//! folder. A game's assets are found:
//!   1. in a checkout of the repository, in its `packages/<game>/` folder;
//!   2. else in the store, as the one version of the game's npm package its manifest pins:
//!      `<user dir>/assets/<game>@<version>/node_modules/@claude-game-bar/<game>/`.
//!
//! A manifest whose version is 0.0.0 or whose integrity is not a sha512 one pins nothing: that
//! game's assets come from the checkout only. A pinned package that is missing is installed in the
//! background by the host while the element that needs it draws its default and the bar names the
//! package in a warning. Fetching and unpacking belong to the binary, not the core.

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;

use crate::dirs::user_dir;
use crate::games::{Game, Registry};
use crate::host::{Host, observe};
use crate::js::{Obj, Value, json_parse, json_stringify};
use crate::warning::Warning;

pub const RETRY_MS: f64 = 10.0 * 60.0 * 1000.0;
pub const USAGE_KEEP_MS: f64 = 30.0 * 24.0 * 3600.0 * 1000.0;
pub const USAGE_EVERY_MS: f64 = 60.0 * 1000.0;
pub const ASSET_SCOPE: &str = "@claude-game-bar/";

/// A game as the asset lookups need it: its name, its manifest's `[assets]` table and its folder.
#[derive(Clone, Debug)]
pub struct GameRef {
    pub name: String,
    pub assets: Value,
    pub dir: String,
}

/// The package a game's manifest pins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub game: String,
    pub package: String,
    pub version: String,
    pub integrity: String,
    /// The store folder's name, `<game>@<version>`.
    pub key: String,
}

/// `[A-Za-z0-9][A-Za-z0-9_-]*`
pub fn is_game_name(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f.is_ascii_alphanumeric())
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
}

fn is_ident_part(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// `^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$`
pub fn is_version(v: &str) -> bool {
    let (core, build) = match v.split_once('+') {
        Some((c, b)) => {
            if !is_ident_part(b) {
                return false;
            }
            (c, Some(b))
        }
        None => (v, None),
    };
    let _ = build;
    let (nums, pre) = match core.split_once('-') {
        Some((n, p)) => {
            if !is_ident_part(p) {
                return false;
            }
            (n, Some(p))
        }
        None => (core, None),
    };
    let _ = pre;
    let parts: Vec<&str> = nums.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `^sha512-[A-Za-z0-9+/]+={0,2}$`
pub fn is_integrity(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("sha512-") else {
        return false;
    };
    let body = rest.trim_end_matches('=');
    let pad = rest.len() - body.len();
    pad <= 2
        && !body.is_empty()
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
}

/// The package a game's manifest pins, or None for a placeholder (version 0.0.0, an integrity that
/// is not sha512) or a package outside the project's scope.
pub fn pin_of(game: &GameRef) -> Option<Pin> {
    if !game.assets.is_plain_object() || !is_game_name(&game.name) {
        return None;
    }
    let pkg = game.assets.get("package").as_str()?;
    if pkg != format!("{ASSET_SCOPE}{}", game.name) {
        return None;
    }
    let version = game.assets.get("version").as_str()?;
    if !is_version(version) || version == "0.0.0" {
        return None;
    }
    let integrity = game.assets.get("integrity").as_str()?;
    if !is_integrity(integrity) {
        return None;
    }
    Some(Pin {
        game: game.name.clone(),
        package: pkg.to_string(),
        version: version.to_string(),
        integrity: integrity.to_string(),
        key: format!("{}@{version}", game.name),
    })
}

fn is_dir<H: Host + ?Sized>(host: &mut H, p: &str) -> bool {
    host.stat(p).map(|s| s.is_dir).unwrap_or(false)
}

/// The store directory: `<user dir>/assets`.
pub fn assets_dir<H: Host + ?Sized>(host: &mut H) -> String {
    let u = user_dir(host);
    host.paths().join(&[&u, "assets"])
}

/// Where a checkout keeps each game's asset package: `<package root>/packages`.
pub fn checkout_packages<H: Host + ?Sized>(host: &H) -> String {
    let p = host.paths();
    p.join(&[&p.cwd, "packages"])
}

/// A checkout's folder of `game`'s assets, or None.
pub fn checkout_root<H: Host + ?Sized>(
    host: &mut H,
    game: &GameRef,
    packages_root: &str,
) -> Option<String> {
    if !is_game_name(&game.name) {
        return None;
    }
    let dir = host.paths().join(&[packages_root, &game.name]);
    if is_dir(host, &dir) { Some(dir) } else { None }
}

/// The store folder of a pinned package that is installed, or None.
pub fn installed_root<H: Host + ?Sized>(host: &mut H, pin: &Pin) -> Option<String> {
    let store = assets_dir(host);
    let mut parts = vec![store.as_str(), pin.key.as_str(), "node_modules"];
    parts.extend(pin.package.split('/'));
    let dir = host.paths().join(&parts);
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

/// A failed install's retry marker, while it holds: `(until, reason)`.
pub fn retry_state<H: Host + ?Sized>(
    host: &mut H,
    pin: &Pin,
    now_ms: f64,
) -> Option<(f64, String)> {
    let store = assets_dir(host);
    let file = host.paths().join(&[&store, &format!("{}.retry", pin.key)]);
    let text = host.read_text(&file).ok()?;
    let m = json_parse(&text).ok()?;
    let until = m.get("until");
    if until.is_finite_num() && now_ms < until.to_number() {
        let reason = m.get("reason");
        let reason = if reason.truthy() {
            reason.to_js_string()
        } else {
            String::new()
        };
        Some((until.to_number(), reason))
    } else {
        None
    }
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

fn minutes(ms: f64) -> f64 {
    (ms / 60000.0).ceil().max(1.0)
}

/// One render's asset lookups.
pub struct AssetResolver {
    now_ms: f64,
    folder: Option<String>,
    packages_root: String,
    /// Whether a missing pinned package may be installed (the fit's measuring lookups may not).
    install: bool,
    roots: HashMap<String, Option<String>>,
    warned: IndexMap<String, Warning>,
    used: BTreeSet<String>,
}

impl AssetResolver {
    /// `folder` is where a skin's own references resolve (a user skin's folder, a bundled skin's
    /// game folder); `install` is false for lookups that must never start an install.
    pub fn new<H: Host + ?Sized>(
        host: &H,
        now_ms: f64,
        folder: Option<String>,
        install: bool,
    ) -> AssetResolver {
        AssetResolver {
            now_ms,
            folder,
            packages_root: checkout_packages(host),
            install,
            roots: HashMap::new(),
            warned: IndexMap::new(),
            used: BTreeSet::new(),
        }
    }

    fn warn(&mut self, w: Warning) {
        self.warned.entry(w.key.clone()).or_insert(w);
    }

    /// The folder of game `name`'s assets, starting its install when it is missing. `lookup`
    /// finds a game by name in the registry.
    pub fn need<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        lookup: &dyn Fn(&str) -> Option<GameRef>,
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
                    // Where the game's assets were found is a recorded read: a case captured from
                    // an installed bar finds them in its store when it is replayed from a checkout.
                    let packages_root = self.packages_root.clone();
                    let found = observe(host, "assets.checkout", |h| {
                        Ok(Value::from(checkout_root(h, &game, &packages_root)))
                    })
                    .unwrap_or(Value::Null);
                    root = match found {
                        Value::Str(s) if !s.is_empty() => Some(s),
                        _ => self.pinned(host, &game),
                    };
                }
            }
        }
        self.roots.insert(name.to_string(), root.clone());
        root
    }

    fn pinned<H: Host + ?Sized>(&mut self, host: &mut H, game: &GameRef) -> Option<String> {
        let pin = pin_of(game)?;
        self.used.insert(pin.key.clone());
        let found = observe(host, "assets.installed", |h| {
            Ok(Value::from(installed_root(h, &pin)))
        })
        .unwrap_or(Value::Null);
        if let Value::Str(s) = found
            && !s.is_empty()
        {
            return Some(s);
        }
        let id = format!("{}@{}", pin.package, pin.version);
        if let Some((until, reason)) = retry_state(host, &pin, self.now_ms) {
            let why = if reason.is_empty() {
                String::new()
            } else {
                format!(" ({reason})")
            };
            let mins = crate::js::num_to_string(minutes(until - self.now_ms));
            self.warn(warning(
                "asset-failed",
                &id,
                format!(
                    "assets of {} ({id}) failed to install{why}; trying again in {mins} min",
                    game.name
                ),
            ));
            return None;
        }
        // A recorded read, so a replay never starts an install of its own. The measuring lookups
        // make the read too, with an install that does nothing.
        let install = self.install;
        let args = crate::obj! { "game" => game.name.clone(), "dir" => game.dir.clone(), "key" => pin.key.clone() };
        let _ = observe(host, "assets.install", |h| {
            if install {
                h.live("assets.install", &args)
            } else {
                Ok(Value::Undefined)
            }
        });
        self.warn(warning(
            "asset-missing",
            &id,
            format!(
                "assets of {} ({id}) are not installed yet; installing them in the background",
                game.name
            ),
        ));
        None
    }

    /// The file or folder a reference names, or None (the element then draws its default); a
    /// path its folder does not have is reported.
    pub fn resolve<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        lookup: &dyn Fn(&str) -> Option<GameRef>,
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

    /// The store folders (`<game>@<version>`) of the pinned games met so far, sorted.
    pub fn packages(&self) -> Vec<String> {
        self.used.iter().cloned().collect()
    }

    /// What the bar should say, one warning per package or reference, in the order first met.
    pub fn warnings(&self) -> Vec<Warning> {
        self.warned.values().cloned().collect()
    }
}

/// A registry game as the asset lookups need it.
pub fn game_ref_of(game: &Game) -> GameRef {
    GameRef {
        name: game.name.clone(),
        assets: game.assets.as_ref().map_or(Value::Undefined, |a| {
            crate::obj! {
                "package" => a.package.clone(),
                "version" => a.version.clone(),
                "integrity" => a.integrity.clone(),
            }
        }),
        dir: game.dir.clone(),
    }
}

/// The lookup of a game by name in `registry`, as the asset lookups need it.
fn find_in(registry: &Registry) -> impl Fn(&str) -> Option<GameRef> + '_ {
    move |n| registry.find_game(n).map(|g| game_ref_of(&g))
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
        now_ms: f64,
        folder: Option<String>,
        install: bool,
    ) -> RenderAssets<'a> {
        RenderAssets {
            lookups: AssetResolver::new(host, now_ms, folder, install),
            registry,
        }
    }

    /// The folder of game `name`'s assets, starting its install when it is missing.
    pub fn need(&mut self, host: &mut dyn Host, name: &str) -> Option<String> {
        self.lookups.need(host, &find_in(self.registry), name)
    }

    pub fn packages(&self) -> Vec<String> {
        self.lookups.packages()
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

/// Records that `skin` was drawn now with the store folders `packages`; at most once a minute per
/// skin, and nothing for a skin that uses no package. The file is named by the installation's hash,
/// a recorded read. Returns whether it wrote.
pub fn record_usage<H: Host + ?Sized>(
    host: &mut H,
    skin: &str,
    packages: &[String],
    now_ms: f64,
) -> bool {
    let list: Vec<String> = packages
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if list.is_empty() {
        return false;
    }
    let Ok(hash) = observe(host, "assets.usage", |h| {
        h.live("assets.usage", &Value::Undefined)
    }) else {
        return false;
    };
    let u = user_dir(host);
    let file = host
        .paths()
        .join(&[&u, &format!("usage-{}.json", hash.to_js_string())]);
    let sig = list.join(",");
    let mut data = host
        .read_text(&file)
        .ok()
        .and_then(|t| json_parse(&t).ok())
        .unwrap_or(Value::Null);
    let skins_ok = matches!(&data, Value::Obj(_)) && data.get("skins").is_plain_object();
    if !skins_ok {
        data = crate::obj! { "skins" => Obj::new() };
    }
    let cur = data.get("skins").get(skin).clone();
    if let Some(cur_packages) = cur.get("packages").as_arr() {
        let cur_sig = Value::Arr(cur_packages.clone()).to_js_string();
        let time = cur.get("time");
        // `now >= seen.time && now - seen.time < USAGE_EVERY_MS` with JavaScript's comparisons:
        // a missing time compares false.
        if cur_sig == sig
            && time.is_finite_num()
            && now_ms >= time.to_number()
            && now_ms - time.to_number() < USAGE_EVERY_MS
        {
            return false;
        }
    }
    let entry = crate::obj! { "time" => now_ms, "packages" => Value::Arr(list.into_iter().map(Value::Str).collect()) };
    if let Some(skins) = data
        .as_obj_mut()
        .and_then(|o| o.get_mut("skins"))
        .and_then(Value::as_obj_mut)
    {
        skins.set(skin, entry);
    }
    let dir = host.paths().dirname(&file);
    if host.mkdir_all(&dir).is_err() {
        return false;
    }
    let text = json_stringify(&data, "").unwrap_or_default();
    host.write(&file, text.as_bytes()).is_ok()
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
    fn versions_and_integrities_are_checked() {
        assert!(is_version("1.2.3"));
        assert!(is_version("1.2.3-rc.1+b5"));
        assert!(!is_version("1.2"));
        assert!(!is_version("v1.2.3"));
        assert!(is_integrity("sha512-abc+/="));
        assert!(!is_integrity("sha1-abc"));
        assert!(!is_integrity("sha512-ab==="));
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
