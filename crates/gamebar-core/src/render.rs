//! Render one session's bar. The skin selection names the skin, an entry of a game's skin file; it
//! is loaded, its parameters resolved for this render's values, fitted to the width and the row
//! budget, and drawn, with a warning line under it while any part of it needs the user's
//! attention. A skin that cannot be loaded (a file in the format before 3.0.0 among them) gives way
//! to the default game's default skin, with a warning. The skin's scripts run through the script
//! pass (`skin::scripts`) unless the caller turns them off.
//!
//! Everything about the session the drawing reads is built here for this render only, so sessions
//! rendered in turn never see each other's values or settings.

use crate::assets::{RenderAssets, record_usage};
use crate::games::{Game, Registry};
use crate::host::{Host, env_get};
use crate::js::{Obj, Value, parse_int, string_to_number};
use crate::layout::draw::draw_fit;
use crate::layout::fit::{OVERSIZED, fit_tree};
use crate::metrics::catalogue::blank_values;
use crate::metrics::ops;
use crate::metrics::reaction::{build_reaction, calm_reaction};
use crate::metrics::try_collect_values;
use crate::nodes::{FitEnv, RenderCtx, jmax, jmin};
use crate::raster::glyph_level::effective_step;
use crate::select::{Skin, find_skin, select_skin};
use crate::skin::expr::{meter_values, values_too_large};
use crate::skin::load::{GameStyle, SkinCache, game_style};
use crate::skin::resolve::{Report, resolve_tree};
use crate::skin::scripts::{Pass, ScriptOptions, run_scripts};
use crate::skin::vars::Scope;
use crate::skin::warnings::{make_warning, warning_line};
use crate::skin_assets::{entry_games, entry_of};
use crate::warning::Warning;

pub use crate::skin::scripts::ScriptState;

/// How the skin's scripts run.
pub enum Scripts<'a> {
    /// Not at all (the one-shot status line, a new process every render, and the read-only
    /// self-render of a tick).
    Off,
    /// A pass of this render's own, with no state kept between renders.
    Fresh,
    /// The host's pass, with this session's state kept between renders.
    Kept(&'a mut ScriptState),
}

/// Where the warning store keeps when each warning first appeared.
pub enum WarningStore<'a> {
    /// In memory, for as long as the process lives.
    Memory(&'a mut crate::js::Obj),
    /// In a state file.
    File(String),
}

/// What to draw.
pub struct RenderOptions<'a> {
    /// The session's payload (undefined for a blank render).
    pub data: Value,
    /// Seconds since the epoch, with a fraction.
    pub now: f64,
    /// Draw the skin empty: every metric at its type's empty value, a calm reaction, no scripts
    /// (the mugshot shows its default face), no warning line, and the render context's `blank`
    /// set, so a node that would make something up from those values (the chat) draws nothing.
    /// `data` is not read.
    pub blank: bool,
    /// A fixed session (`{ values, reaction }`) drawn instead of what the payload gives.
    pub session: Option<Value>,
    pub warning_store: WarningStore<'a>,
    pub scripts: Scripts<'a>,
}

/// The session's metric values and its reaction.
struct Session {
    values: Obj,
    reaction: Value,
}

/// The session's metric values and its reaction, from the payload. Err where 3.x threw (an outside
/// read that failed).
fn session_values(host: &mut dyn Host, data: &mut Value, now: f64) -> Result<Session, String> {
    let c = try_collect_values(host, data, now)?;
    let values = c.values;
    let exhausted = if values.has("ratelimit.5h") || values.has("ratelimit.7d") {
        let five = 100.0 - ops::or(values.at("ratelimit.5h"), Value::Num(0.0)).to_number();
        let seven = if values.has("ratelimit.7d") {
            100.0 - values.at("ratelimit.7d").to_number()
        } else {
            100.0
        };
        jmin(five, seven) <= 0.0
    } else {
        ops::or(values.at("context.hp"), Value::Num(0.0)).to_number() >= 99.0
    };
    let reaction = build_reaction(&c.st, &values, &c.god_until, exhausted, now);
    Ok(Session { values, reaction })
}

/// The columns Claude Code keeps from the status line: it draws it 2 columns in and cuts a line
/// that reaches into the last 2 columns with "…", so the bar gets COLUMNS minus 4 and degrades
/// itself instead of being cut. GAMEBAR_INDENT overrides it.
fn indent_of(host: &dyn Host) -> f64 {
    env_get(host, "INDENT").map_or(4.0, |s| string_to_number(&s))
}

fn columns_of(host: &dyn Host) -> f64 {
    let c = host.env("COLUMNS").filter(|s| !s.is_empty());
    parse_int(c.as_deref().unwrap_or("100"))
}

/// The rows the bar may take: GAMEBAR_MAX_ROWS when set, else a third of the terminal's height
/// (LINES, which Claude Code sets before it runs the status line), else no limit. A skin taller
/// than this gives up rows. The warning line under the bar does not count: it comes and goes, and
/// the bar must not change size with it.
pub fn rows_of(host: &dyn Host) -> f64 {
    let max = parse_int(env_get(host, "MAX_ROWS").as_deref().unwrap_or(""));
    if max > 0.0 {
        return max;
    }
    let lines = parse_int(host.env("LINES").as_deref().unwrap_or(""));
    if lines > 0.0 {
        jmax(1.0, (lines / 3.0).floor())
    } else {
        f64::INFINITY
    }
}

/// The skin's game style: its variables and line sets, each checked, from the game's manifest.
fn style_of(host: &dyn Host, game: Option<&Game>) -> Result<GameStyle, String> {
    match game {
        None => Ok(GameStyle::default()),
        Some(g) => game_style(
            host,
            &Value::Obj(g.vars.clone()),
            &Value::Obj(g.lines.clone()),
            Some(&g.manifest),
        ),
    }
}

/// The default game's default skin, or None.
fn default_skin(host: &mut dyn Host, reg: &Registry) -> Option<Skin> {
    let game = reg.default_game()?;
    let name = game.default_skin.as_str()?.to_string();
    find_skin(host, reg, &name)
}

/// What one render shares between the selected skin and its fallback.
struct Render<'r, 'o> {
    reg: &'r Registry,
    cache: SkinCache,
    data: Value,
    now: f64,
    blank: bool,
    session: Option<Session>,
    store: WarningStore<'o>,
    scripts: Scripts<'o>,
}

/// The bar's lines, without newlines. Err when nothing can be drawn (the caller keeps its last
/// frame).
pub fn render_session(
    host: &mut dyn Host,
    options: RenderOptions<'_>,
) -> Result<Vec<String>, String> {
    let RenderOptions {
        data,
        now,
        blank,
        session,
        warning_store,
        scripts,
    } = options;
    let (session, scripts) = if blank {
        let session = Session {
            values: blank_values(),
            reaction: calm_reaction(&Obj::new()),
        };
        (Some(session), Scripts::Off)
    } else {
        let session = session.map(|s| Session {
            values: s.get("values").as_obj().cloned().unwrap_or_default(),
            reaction: s.get("reaction").clone(),
        });
        (session, scripts)
    };
    let reg = Registry::load(host)?;
    let mut r = Render {
        reg: &reg,
        cache: SkinCache::new(),
        data,
        now,
        blank,
        session,
        store: warning_store,
        scripts,
    };

    let selected = select_skin(host, &reg)?;
    let cannot = |name: &str| vec![format!("gamebar: skin {name} cannot be drawn")];
    match render_skin(host, &mut r, &selected.skin, selected.warnings.clone()) {
        Ok(lines) => Ok(lines.unwrap_or_else(|| cannot(&selected.skin.name))),
        Err(err) => {
            // A skin that fails while it is drawn (a defect, or a value its checks let through)
            // gives way to the default game's default skin, with a warning, so the bar never goes
            // blank for it. When the default fails too, the error goes to the caller.
            let Some(fallback) = default_skin(host, &reg) else {
                return Err(err);
            };
            if fallback.file == selected.skin.file {
                return Err(err);
            }
            let name = &selected.skin.name;
            let mut warnings = selected.warnings.clone();
            warnings.push(make_warning(
                format!("render|failed|{name}"),
                "render-failed",
                Some(name),
                format!(
                    "skin {name} failed to draw ({err}); drawing {}",
                    fallback.name
                ),
            ));
            let lines = render_skin(host, &mut r, &fallback, warnings)?;
            Ok(lines.unwrap_or_else(|| cannot(&fallback.name)))
        }
    }
}

/// The selected skin, fitted, its scripts run and drawn, or None when nothing of it (nor of the
/// default skin) can be drawn. A node whose asset is missing draws its default, and the warning
/// line names the missing package.
fn render_skin(
    host: &mut dyn Host,
    r: &mut Render,
    selected: &Skin,
    mut warnings: Vec<Warning>,
) -> Result<Option<Vec<String>>, String> {
    let mut skin = selected.clone();
    let mut entry = entry_of(host, &mut r.cache, &skin);
    if entry.is_none() {
        // A skin that has no file, does not load or is in the format before 3.0.0 draws the
        // default game's default skin; the file's own warnings say why.
        if let Some(file) = &skin.file {
            warnings.extend(r.cache.load(host, file).warnings.iter().cloned());
        }
        let fallback = default_skin(host, r.reg);
        let name = &selected.name;
        warnings.push(make_warning(
            format!("selection|no-entry|{name}"),
            "no-entry",
            Some(name),
            format!(
                "skin {name} cannot be drawn; drawing {}",
                fallback.as_ref().map_or("nothing", |f| f.name.as_str())
            ),
        ));
        let Some(fallback) = fallback else {
            return Ok(None);
        };
        skin = fallback;
        entry = entry_of(host, &mut r.cache, &skin);
    }
    let Some(entry) = entry else {
        return Ok(None);
    };
    let Some(file) = skin.file.clone() else {
        return Ok(None);
    };
    let loaded = r.cache.load(host, &file);
    warnings.extend(loaded.warnings.iter().cloned());
    // The folder the skin's own script paths are read from: a user skin's folder, a bundled
    // skin's game folder.
    let folder = match &skin.game {
        Some(g) if !skin.user && !g.dir.is_empty() => g.dir.clone(),
        _ => host.paths().dirname(&file),
    };
    // A user skin that names a game (`game = "doom"`) draws with that game's style.
    let game = skin
        .game
        .clone()
        .or_else(|| loaded.game.as_deref().and_then(|g| r.reg.find_game(g)));
    let style = style_of(host, game.as_deref())?;
    warnings.extend(style.warnings.iter().cloned());

    let session = match &r.session {
        Some(s) => Session {
            values: s.values.clone(),
            reaction: s.reaction.clone(),
        },
        None => session_values(host, &mut r.data, r.now)?,
    };
    let (values, reaction) = (&session.values, &session.reaction);
    let now = r.now;
    let width = jmax(0.0, columns_of(host) - indent_of(host));
    let tick = now.floor();
    let _meter = meter_values();
    let scope = Scope::new(
        Some(&style.vars),
        entry.vars.as_ref(),
        None,
        values,
        now,
        tick,
    );
    let label = host.paths().basename(&file);
    let mut reported: Vec<Warning> = Vec::new();
    let mut report = |w: Report| {
        reported.push(Warning {
            key: [file.as_str(), &w.path, &w.cause, &w.subject].join("|"),
            cause: w.cause,
            skin: Some(file.clone()),
            element: Some(w.element.clone()),
            subject: Some(w.subject),
            message: format!("skin \"{label}\", element \"{}\": {}", w.element, w.message),
        })
    };
    let tree = resolve_tree(&entry.root, &scope, values, &mut report);
    // What the fit measures with: the skin's assets found from its folder, so a sprite is sized
    // by its frames. Lookups only: a missing package is installed and reported below.
    let mut measure = RenderAssets::new(host, r.reg, now * 1000.0, Some(folder.clone()), false);
    let step = effective_step(host, None);
    let rows = rows_of(host);
    let fit = fit_tree(
        tree,
        width,
        rows,
        &mut FitEnv {
            host,
            assets: Some(&mut measure),
            step: step.clone(),
        },
        &mut report,
    );
    // Every expression of the skin is evaluated by now (the scripts meter their own), so a skin
    // past the meter fails before it installs assets or runs scripts.
    if values_too_large() {
        return Err(OVERSIZED.into());
    }
    warnings.append(&mut reported);
    // Assets come through the asset store: the skin's own references from its folder, a game's
    // from the checkout or the installed package. Every game the whole tree uses is looked up
    // now, so a missing package starts installing before a narrower terminal needs it.
    let mut assets = RenderAssets::new(host, r.reg, now * 1000.0, Some(folder.clone()), true);
    for g in entry_games(&entry) {
        assets.need(host, &g);
    }
    let mut outputs = Obj::new();
    let mut fresh = ScriptState::default();
    let run = match &mut r.scripts {
        Scripts::Off => None,
        Scripts::Fresh => Some((&mut fresh, Pass::Own)),
        Scripts::Kept(state) => Some((&mut **state, Pass::Shared)),
    };
    if let Some((state, pass)) = run {
        let options = ScriptOptions {
            file: Some(&file),
            folder: &folder,
            values,
            reaction,
            now,
            tick,
            pass,
        };
        let run = run_scripts(host, &fit, options, state, &mut assets)?;
        outputs = run.scripts;
        warnings.extend(run.warnings);
    }
    let mut ctx = RenderCtx {
        host,
        assets: Some(&mut assets),
        tick,
        step,
        now,
        blank: r.blank,
    };
    let lines = draw_fit(&fit, width, values, &mut ctx, &outputs, &style.lines)?;
    if r.blank {
        return Ok(Some(lines));
    }
    warnings.extend(assets.warnings());
    record_usage(host, &selected.name, &assets.packages(), now * 1000.0);
    let mut lines = lines;
    if let Some(line) = warning_line(host, &warnings, &mut r.store, now, width)? {
        lines.push(line);
    }
    Ok(Some(lines))
}
