//! `/game-bar …`: what the user asks of the bar in the chat and in the settings window.
//!
//! The mod waits a few seconds for an answer, so a thread of its own answers: it reads and changes
//! the settings and the files of the skins, and hands whatever needs the network to the thread that
//! downloads ([`super::keeper`]), which says later what came of it. Only `debug` is answered by the
//! render thread, for only that one has the skin.
//!
//! Every word of a command is checked before it becomes a part of a path, and every line of an
//! answer is cleaned, for a skin's texts are in it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gamebar_core::cells::printable;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{Key, Literal, ParamKind, VARS_ENTRIES, VARS_LEVELS, parse};
use gamebar_core::skin_manifest::{Declared, is_name, version_of};
use gamebar_core::text::JoinedEmoji;
use semver::Version;

use super::Out;
use super::keeper::{Errand, Keeper, Then};
use super::lines::BarLine;
use super::show::MINIMAL;
use super::window::{GLYPHS, SKIN, SKINS, Seen, Window, Windows};
use crate::fsx::real_dir;
use crate::lock::FileLock;
use crate::settings::{self, Settings};
use crate::skins::folder::{Downloaded, SkinFolder, downloaded, downloaded_as, find, is_own, list};
use crate::skins::source::{Source, official, with_official};
use crate::skins::store::{self, Basis, known_offers, note_use, turn};
use crate::skins::update::waiting_for;
use crate::skins::{data_folder, dev};
use crate::vars_store::{self, VarsStore};

/// The most lines of an answer, and characters of a line.
const LINES: usize = 400;
/// The most lines of the report about a skin: room for every element of the largest tree, with all
/// the rest. And the most bytes of an answer.
pub const REPORT: usize = 5000;
const BYTES: usize = 1 << 20;
/// Room for the longest names together with what to write next, which is at the end.
const WIDTH: usize = 700;
/// How long the mod waits for an answer, less the way to it.
const WAIT: Duration = Duration::from_millis(2800);
/// How often a change of a variable is tried while other processes save theirs, and how long after
/// one another.
const TRIES: usize = 20;
const PAUSE: Duration = Duration::from_millis(50);

const USAGE: &str = "\
/game-bar settings [skins|glyphs|skin]
/game-bar settings glyphs on|off <set>...
/game-bar settings glyphs reset
/game-bar settings skin <variable> <value>
/game-bar skin list
/game-bar skin use <skin>, or <owner>/<repository>/<skin>
/game-bar skin next
/game-bar skin add <owner>/<repository>
/game-bar skin remove <owner>/<repository>
/game-bar skin update [<skin>]
/game-bar skin update auto on|off
/game-bar skin pin <skin> [<version>]
/game-bar skin unpin <skin>
/game-bar skin params [<skin>]
/game-bar skin set <skin> <variable> <value>
/game-bar skin delete <skin>
/game-bar skin forget <skin>
/game-bar skin dev <skin>
/game-bar skin debug";

const INERT: &str = "nothing is downloaded here, as GAMEBAR_INERT is set";

/// A command, and what the session that it was given in knows.
pub struct Asked {
    pub id: u32,
    pub args: String,
    pub user_dir: PathBuf,
    /// The skin that the session's `GAMEBAR_SKIN` names.
    pub own: Option<String>,
    /// The name of the session's terminal.
    pub terminal: String,
    /// Whether the session's `GAMEBAR_GLYPHS` names its glyph sets.
    pub has_own_glyphs: bool,
    pub at: Instant,
}

impl Asked {
    fn seen(&self) -> Seen<'_> {
        Seen {
            terminal: &self.terminal,
            has_own_glyphs: self.has_own_glyphs,
            own: self.own.as_deref(),
        }
    }

    /// What stands after the first `words` words, as it was written, with its spaces.
    fn after(&self, words: usize) -> &str {
        let mut rest = self.args.trim();
        for _ in 0..words {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            rest = rest[end..].trim_start();
        }
        rest
    }
}

/// Lets the session look at once which skin it shows.
pub type Again = Arc<dyn Fn() + Send + Sync>;

/// The way to the thread that answers.
pub struct Commands(Option<Sender<Asked>>);

struct Desk {
    keeper: Keeper,
    again: Again,
    choices: Choices,
    out: Out,
}

/// What a session decides on: which skin is drawn, how the skin of a name is pinned, or whether a
/// repository is a source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Matter {
    Skin,
    Pin(String),
    Source(Source),
}

/// How often each matter was decided on in this session.
#[derive(Clone, Default)]
struct Choices(Arc<Mutex<BTreeMap<Matter, u64>>>);

impl Choices {
    fn all(&self) -> MutexGuard<'_, BTreeMap<Matter, u64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that `matter` is decided on, by whoever has the turn: what they decide by is looked at
    /// while they hold it too.
    fn choose(&self, _turn: &FileLock, matter: Matter) -> Choice {
        let number = {
            let mut all = self.all();
            let number = all.entry(matter.clone()).or_default();
            *number += 1;
            *number
        };
        Choice {
            matter,
            number,
            choices: self.clone(),
        }
    }
}

/// A decision that something is first to be downloaded for.
pub struct Choice {
    matter: Matter,
    number: u64,
    choices: Choices,
}

impl Choice {
    /// Whether the session decided nothing else of the matter since.
    pub fn is_last(&self) -> bool {
        self.choices.all().get(&self.matter) == Some(&self.number)
    }
}

type Lines = Result<Vec<String>, String>;

/// `lines` as they may be shown.
pub fn clean(lines: &[String]) -> String {
    clean_to(lines, LINES)
}

/// `lines` as they may be shown, `most` of them.
pub fn clean_to(lines: &[String], most: usize) -> String {
    let one = |line: &String| {
        let line = line.replace(char::is_whitespace, " ");
        let line = printable(&line, JoinedEmoji::Together);
        line.chars().take(WIDTH).collect::<String>()
    };
    let mut left = BYTES;
    let has_room = |line: &String| {
        left = left.saturating_sub(line.len() + 1);
        left > 0
    };
    let all = lines.iter().take(most).map(one);
    let mut out: Vec<String> = all.take_while(has_room).collect();
    if lines.len() > out.len() {
        out.push(format!("and {} more lines", lines.len() - out.len()));
    }
    out.join("\n")
}

/// Whether `args` ask for what only the render thread knows.
pub fn is_debug(args: &str) -> bool {
    args.split_whitespace().eq(["skin", "debug"])
}

impl Commands {
    pub fn start(keeper: Keeper, again: Again, windows: Windows, out: Out) -> Commands {
        let (tell, asked) = channel::<Asked>();
        let desk = Desk {
            keeper,
            again,
            choices: Choices::default(),
            out: out.clone(),
        };
        let run = move || {
            for one in asked {
                let window = window(&one, &windows);
                let has_window = matches!(window, Some(Ok(_)));
                let answer = match window {
                    Some(window) => window.map(|window| {
                        if window.tab == SKINS {
                            desk.keeper.look_at(&one.user_dir);
                        }
                        window.lines()
                    }),
                    None => {
                        let answer = desk.answer(&one);
                        // At once, for it may have been a press in the window. What is wrong with the
                        // settings is in the answer.
                        let _ = windows.tell(&one.user_dir, &one.seen());
                        answer
                    }
                };
                let text = &clean(&answer.unwrap_or_else(|why| vec![why]));
                let id = one.id;
                out.say(&match one.at.elapsed() < WAIT {
                    true => BarLine::Reply {
                        id,
                        text,
                        has_window,
                    },
                    // Nobody waits for the answer any more.
                    false => BarLine::Result(text),
                });
            }
        };
        let started = std::thread::Builder::new()
            .name("gamebar-command".into())
            .spawn(run);
        Commands(started.is_ok().then_some(tell))
    }

    pub fn send(&self, asked: Asked) {
        if let Some(tell) = &self.0 {
            // The mod says when there is no answer.
            let _ = tell.send(asked);
        }
    }
}

/// The settings window after what `asked` changes in it; None when that is about something else.
fn window(asked: &Asked, windows: &Windows) -> Option<Result<Window, String>> {
    let words: Vec<&str> = asked.args.split_whitespace().collect();
    let done = match words.as_slice() {
        ["settings"] | ["settings", SKINS] => windows.open(SKINS),
        ["settings", GLYPHS] => windows.open(GLYPHS),
        ["settings", GLYPHS, "reset"] => {
            settings::choose_glyphs(&asked.user_dir, &asked.terminal, |_| Ok(None))
                .and_then(|()| windows.open(GLYPHS))
        }
        ["settings", GLYPHS, is @ ("on" | "off"), sets @ ..] if !sets.is_empty() => {
            switch_glyphs(asked, sets, *is == "on").and_then(|()| windows.open(GLYPHS))
        }
        ["settings", SKIN] => windows.open(SKIN),
        ["settings", SKIN, variable, _, ..] => {
            set_drawn(asked, windows, variable).map(|()| {
                // It is saved, also when a skin without settings is drawn by now.
                let _ = windows.open(SKIN);
            })
        }
        _ => return None,
    };
    Some(done.and_then(|()| windows.tell(&asked.user_dir, &asked.seen())))
}

/// Sets `variable` of the skin that is drawn to what stands after it. As `<skin>/<variable>` it is
/// refused when another skin is drawn by now.
fn set_drawn(asked: &Asked, windows: &Windows, variable: &str) -> Result<(), String> {
    let dir = asked.user_dir.as_path();
    let settings = settings::read(dir)?;
    let skin = windows.skin()?;
    let variable = match variable.split_once('/') {
        Some((name, _)) if name != skin => return Err(format!("{name} is not drawn any more")),
        Some((_, variable)) => variable,
        None => variable,
    };
    set(dir, &settings, &skin, variable, asked.after(3))?;
    Ok(())
}

fn switch_glyphs(asked: &Asked, names: &[&str], is_on: bool) -> Result<(), String> {
    let names = names.join(",");
    let mut each = names.split(',').filter(|name| !name.is_empty());
    if let Some(name) = each.find(|name| GlyphSets::named(name).is_none()) {
        let all: Vec<&str> = GlyphSets::all().names().collect();
        return Err(format!(
            "{name:?} is no glyph set; they are {}",
            all.join(", ")
        ));
    }
    let named = GlyphSets::named(&names).ok_or("no glyph set is named")?;
    settings::choose_glyphs(&asked.user_dir, &asked.terminal, |old| {
        let old = old.unwrap_or_default();
        let new = if is_on {
            Some(old.with(named))
        } else {
            old.without(named)
        };
        new.map(Some)
            .ok_or_else(|| "one glyph set has to stay: the bar draws with them".into())
    })
}

/// The names of the skins that there are, and of those that the sources offer.
fn names(user_dir: &Path, settings: &Settings) -> BTreeSet<String> {
    let there = list(user_dir).0.into_iter().map(|s| s.manifest.name);
    let mut names: BTreeSet<String> = there.collect();
    names.extend(downloaded(user_dir).into_iter().map(|d| d.name));
    names.insert(MINIMAL.into());
    let offers = known_offers(user_dir);
    let of = |s: &Source| offers.get(s.as_str()).into_iter().flat_map(BTreeMap::keys);
    let sources = with_official(&settings.sources);
    names.extend(sources.iter().flat_map(of).cloned());
    names
}

/// The official source, when it is none of the user's and is the only one known to have the skin
/// `name`.
fn only_official(user_dir: &Path, settings: &Settings, name: &str) -> Option<Source> {
    let offers = known_offers(user_dir);
    let has = |source: &Source| {
        let of = offers.get(source.as_str());
        of.is_some_and(|skins| skins.contains_key(name))
    };
    let official = official();
    let is_it = has(&official) && !settings.sources.iter().any(has);
    is_it.then_some(official)
}

/// `why`, with the skins that there are.
pub fn with_names(why: &str, user_dir: &Path, settings: &Settings) -> String {
    let names: Vec<String> = names(user_dir, settings).into_iter().collect();
    format!("{why}; there are {}", names.join(", "))
}

/// Makes `name` the skin of every session. `own` is what the session's own variable names. The caller
/// has the turn.
pub fn select(user_dir: &Path, name: &str, own: Option<&str>) -> Result<String, String> {
    settings::change(user_dir, |doc| settings::put(doc, "skin", name))?;
    if let Some(there) = downloaded_as(user_dir, name) {
        // Before another session can remove it as one that nobody used for long.
        note_use(&there.path);
    }
    let said = format!("{name} is the skin now");
    Ok(match own.filter(|own| *own != name) {
        Some(own) => {
            format!("{said}, but GAMEBAR_SKIN names {own} here, so this session goes on with that")
        }
        None => said,
    })
}

/// The skin `name` as it is drawn; the error names the others when there is no such one.
fn skin(user_dir: &Path, settings: &Settings, name: &str) -> Result<SkinFolder, String> {
    if name == MINIMAL {
        return Err(format!(
            "{MINIMAL} is a part of the bar, without a folder and with nothing to set"
        ));
    }
    find(user_dir, name).map_err(|why| {
        let is_there = is_own(user_dir, name) || downloaded_as(user_dir, name).is_some();
        if is_there || !is_name(name) {
            why
        } else if names(user_dir, settings).contains(name) {
            format!("{name} is not installed; /game-bar skin use {name}")
        } else {
            with_names(&why, user_dir, settings)
        }
    })
}

/// The downloaded skin `name`; the user's own one is refused.
fn not_own(user_dir: &Path, settings: &Settings, name: &str) -> Result<Downloaded, String> {
    if is_own(user_dir, name) {
        return Err(format!(
            "{name} is your own skin, which the bar leaves as it is"
        ));
    }
    // One that is there and cannot be drawn is as good as any.
    let one = downloaded_as(user_dir, name).ok_or_else(|| skin(user_dir, settings, name).err());
    one.map_err(|why| why.unwrap_or_else(|| format!("{name} is not installed")))
}

/// The same, with the source that it is from, which the user must still have.
fn from_source(
    user_dir: &Path,
    settings: &Settings,
    name: &str,
) -> Result<(Downloaded, Source), String> {
    let one = not_own(user_dir, settings, name)?;
    let source = one.source_in(&settings.sources);
    let source = source.cloned().ok_or_else(|| {
        let from = &one.marker.source;
        format!("{name} is from {from}, which is no source of yours; /game-bar skin add {from}")
    })?;
    Ok((one, source))
}

/// What `text` is as a variable of the kind `kind`, or what is wrong with it.
pub fn value_of(kind: ParamKind, text: &str) -> Result<Literal, String> {
    let wrong = || format!("it must be {}", kind.name());
    let value = match kind {
        ParamKind::Number => {
            let number = text.parse().ok().filter(|n: &f64| n.is_finite());
            Literal::Number(number.ok_or_else(wrong)?)
        }
        ParamKind::Text if !text.starts_with(['"', '\'']) => text.into(),
        ParamKind::Table => {
            let why = |why| format!("{}: {why}", wrong());
            parse(text.as_bytes(), VARS_LEVELS, VARS_ENTRIES).map_err(why)?
        }
        _ => parse(text.as_bytes(), VARS_LEVELS, VARS_ENTRIES).map_err(|_| wrong())?,
    };
    kind.has(&value).then_some(value).ok_or_else(wrong)
}

fn variables(skin: &SkinFolder) -> Result<&[Declared], String> {
    let vars = &skin.manifest.vars;
    let name = &skin.manifest.name;
    let none = || format!("{name} has no variables that can be set");
    (!vars.is_empty())
        .then_some(vars.as_slice())
        .ok_or_else(none)
}

/// Sets a variable of the skin `name` in its file. The sessions see it there.
fn save(user_dir: &Path, name: &str, key: &Key, value: &Literal) -> Result<(), String> {
    let changes = [(key.clone(), Some(value.clone()))].into();
    let mut why = "other sessions are saving".to_owned();
    for _ in 0..TRIES {
        // Each time from the file as it is: what the user asks for now comes last.
        let (mut store, base, warning) = VarsStore::open(data_folder(user_dir, name));
        if let Some(warning) = warning {
            return Err(warning);
        }
        let answer = store.exchange(&base, &changes, true);
        if let Some(over) = answer.merged.left_out.get(key) {
            return Err(format!("{name} would have over {over} in its variables"));
        }
        if answer.is_done && answer.file.get(key) == Some(value) {
            return Ok(());
        }
        why = answer.warning.unwrap_or(why);
        std::thread::sleep(PAUSE);
    }
    Err(format!("{key} is not set: {why}"))
}

fn say(text: impl Into<String>) -> Lines {
    Ok(vec![text.into()])
}

impl Desk {
    fn answer(&self, asked: &Asked) -> Lines {
        let words: Vec<&str> = asked.args.split_whitespace().collect();
        let dir = asked.user_dir.as_path();
        let own = asked.own.as_deref();
        let ["skin", words @ ..] = words.as_slice() else {
            return usage();
        };
        let settings = settings::read(dir)?;
        match words {
            ["list"] => Ok(self.list(dir, &settings, own)),
            ["use", what, yes @ ..] if is_yes(yes) => {
                self.choose(asked, &settings, what, yes.get(1).copied())
            }
            ["next"] => self.next(dir, own),
            ["add", source] => self.add(dir, source),
            ["remove", source] => self.remove(dir, source),
            ["update"] => self.update(dir, None, None),
            ["update", "auto", is @ ("on" | "off")] => {
                let _turn = turn(dir)?;
                settings::change(dir, |doc| settings::put(doc, "auto_update", *is == "on"))?;
                say(format!("automatic updates of skins are {is}"))
            }
            ["update", name, yes @ ..] if is_yes(yes) => {
                self.update_one(dir, &settings, name, yes.get(1).copied())
            }
            ["pin", name] => {
                let held = turn(dir)?;
                let one = not_own(dir, &settings, name)?;
                self.choices.choose(&held, Matter::Pin((*name).into()));
                pin(dir, name, &one.version).and_then(say)
            }
            ["pin", name, version, yes @ ..] if is_yes(yes) => {
                self.pin(dir, name, version, yes.get(1).copied())
            }
            ["unpin", name] => {
                let held = turn(dir)?;
                // Also when there is no pin yet: one may be on its way.
                self.choices.choose(&held, Matter::Pin((*name).into()));
                if !settings::read(dir)?.pins.contains_key(*name) {
                    let why = format!("{name} is not pinned");
                    let is_known = is_own(dir, name) || names(dir, &settings).contains(*name);
                    return Err(match is_known {
                        true => why,
                        false => with_names(&why, dir, &settings),
                    });
                }
                settings::pin(dir, name, None)?;
                say(format!("{name} is updated again"))
            }
            ["params"] => {
                let name = own.or(settings.skin.as_deref()).unwrap_or(MINIMAL);
                params(dir, &settings, name)
            }
            ["params", name] => params(dir, &settings, name),
            ["set", name, variable, _, ..] => set(dir, &settings, name, variable, asked.after(4)),
            ["dev", name] => self.dev(asked, &settings, name),
            ["delete", name] => delete(dir, &settings, name, own),
            ["forget", name] => forget(dir, &settings, name),
            _ => usage(),
        }
    }

    /// Hands `errand` on; `now` is what the user is told meanwhile.
    fn send(&self, dir: &Path, errand: Errand, now: String) -> Lines {
        if self.keeper.ask(dir, errand) {
            say(now)
        } else {
            Err(INERT.into())
        }
    }

    fn list(&self, dir: &Path, settings: &Settings, own: Option<&str>) -> Vec<String> {
        let (skins, wrong) = list(dir);
        let chosen = settings.skin.as_deref().unwrap_or(MINIMAL);
        let mark = |name: &str| if name == chosen { "*" } else { " " };
        let mut lines = BTreeMap::new();
        for skin in &skins {
            let m = &skin.manifest;
            let from = match &skin.marker {
                Some(marker) => format!("from {}", marker.source),
                None => "in development".into(),
            };
            let pinned = if settings.pins.contains_key(&m.name) && skin.marker.is_some() {
                ", pinned"
            } else {
                ""
            };
            let line = format!(
                "{} {} {}, {from}{pinned}: {}",
                mark(&m.name),
                m.name,
                m.version,
                m.description
            );
            lines.insert((m.name.clone(), String::new()), line);
        }
        let minimal = format!("{} {MINIMAL}, a part of the bar", mark(MINIMAL));
        lines.insert((MINIMAL.into(), String::new()), minimal);
        let offers = known_offers(dir);
        for source in with_official(&settings.sources) {
            for (name, version) in offers.get(source.as_str()).into_iter().flatten() {
                if !skins.iter().any(|s| s.is_from(name, source.as_str())) {
                    let line = format!("  {name} {version}, from {source}, not installed");
                    lines.insert((name.clone(), source.to_string()), line);
                }
            }
        }
        let mut out: Vec<String> = lines.into_values().collect();
        out.extend(wrong);
        let sources: Vec<&str> = settings.sources.iter().map(Source::as_str).collect();
        out.push(match sources.is_empty() {
            true => "no sources; /game-bar skin add <owner>/<repository>".into(),
            false => format!("sources: {}", sources.join(", ")),
        });
        if !settings.auto_update {
            out.push("automatic updates are off".into());
        }
        if let Some(own) = own {
            out.push(format!("GAMEBAR_SKIN names {own} in this session"));
        }
        out
    }

    fn select(&self, dir: &Path, name: &str, own: Option<&str>) -> Lines {
        self.select_now(&turn(dir)?, dir, name, own)
    }

    fn select_now(&self, held: &FileLock, dir: &Path, name: &str, own: Option<&str>) -> Lines {
        self.choices.choose(held, Matter::Skin);
        let said = select(dir, name, own)?;
        (self.again)();
        say(said)
    }

    fn choose(
        &self,
        asked: &Asked,
        settings: &Settings,
        what: &str,
        agreed: Option<&str>,
    ) -> Lines {
        let dir = asked.user_dir.as_path();
        let own = asked.own.as_deref();
        let (source, name) = match what.rsplit_once('/') {
            Some((source, name)) => (Some(source_of(source)?), name),
            None => (None, what),
        };
        if !is_name(name) {
            return Err(format!("{name:?} is not the name of a skin"));
        }
        if let Some(source) = &source {
            offering(settings, source)?;
            if is_own(dir, name) || name == MINIMAL {
                return Err(format!(
                    "{name} from {source} would not be drawn: your own skin or the bar's of that name \
                     stands before it"
                ));
            }
        } else if name == MINIMAL || is_own(dir, name) {
            if name != MINIMAL {
                find(dir, name)?;
            }
            return self.select(dir, name, own);
        }
        let held = turn(dir)?;
        let settings = &settings::read(dir)?;
        if let Some(source) = &source {
            // Another session may have removed it meanwhile.
            offering(settings, source)?;
        }
        let there = downloaded_as(dir, name).filter(|d| {
            let is_from = |s: &Source| s.as_str() == d.marker.source;
            source.as_ref().is_none_or(is_from)
        });
        if let Some(there) = there.filter(|_| find(dir, name).is_ok()) {
            let mut said = self.select_now(&held, dir, name, own)?;
            said.extend(waiting_for(dir, settings, &there));
            return Ok(said);
        }
        let source = source.or_else(|| only_official(dir, settings, name));
        let settings = &match &source {
            // The skins of the official one are always listed, so choosing one makes it a source.
            Some(source) if !settings.sources.contains(source) => {
                if !self.keeper.is_there() {
                    return Err(INERT.into());
                }
                self.choices.choose(&held, Matter::Source(source.clone()));
                settings::add_source(dir, source)?;
                settings::read(dir)?
            }
            _ => settings.clone(),
        };
        if settings.sources.is_empty() {
            let why = format!("there is no skin {name:?}");
            return Err(with_names(&why, dir, settings));
        }
        let pinned = settings.pins.get(name).map(|pin| {
            version_of(pin).ok_or_else(|| {
                format!(
                    "{name} is pinned to {pin:?}, which is no version; /game-bar skin unpin {name}"
                )
            })
        });
        let version = pinned.transpose()?;
        let errand = Errand::Get {
            source,
            name: name.into(),
            version,
            agreed: agreed.map(str::to_owned),
            command: format!("/game-bar skin use {what} confirm"),
            choice: self.choices.choose(&held, Matter::Skin),
            basis: Basis::of(dir, settings, name, true).into(),
            then: Then::Use {
                own: asked.own.clone(),
            },
        };
        self.send(
            dir,
            errand,
            format!("looking for {name} and downloading it"),
        )
    }

    /// Copies a downloaded skin to an own one and chooses that. A large one takes longer than the mod
    /// waits for an answer, so the copy has a thread of its own, which says what came of it.
    fn dev(&self, asked: &Asked, settings: &Settings, name: &str) -> Lines {
        let dir = asked.user_dir.clone();
        if downloaded_as(&dir, name).is_none() {
            skin(&dir, settings, name)?;
        }
        let held = turn(&dir)?;
        let there = find(&dir, name)?.marker;
        let there = there.ok_or_else(|| format!("a skin {name} of your own is there already"))?;
        let choice = self.choices.choose(&held, Matter::Skin);
        let basis = Basis::of(&dir, &settings::read(&dir)?, name, true);
        // Whoever has the turn has it for a moment only.
        drop(held);
        let (name, own) = (name.to_owned(), asked.own.clone());
        let (again, out) = (self.again.clone(), self.out.clone());
        let now = format!("copying {name}");
        let copy = move || {
            let choose = |()| {
                let _turn = turn(&dir)?;
                let is_same = Basis::of(&dir, &settings::read(&dir)?, &name, true) == basis;
                if !is_same || !choice.is_last() {
                    return Ok(format!(
                        "{name} is a skin of your own now; it is not chosen, as you asked for \
                         something else meanwhile"
                    ));
                }
                let said = select(&dir, &name, own.as_deref())?;
                again();
                Ok(said)
            };
            let said = dev::start(&dir, &name, &there).and_then(choose);
            out.say(&BarLine::Result(&clean(&[said.unwrap_or_else(|why| why)])));
        };
        let copying = std::thread::Builder::new().name("gamebar-copy".into());
        let copying = copying.spawn(copy);
        copying.map_err(|e| format!("it is not copied: {e}"))?;
        say(now)
    }

    fn next(&self, dir: &Path, own: Option<&str>) -> Lines {
        let held = turn(dir)?;
        let settings = settings::read(dir)?;
        let mut names: BTreeSet<String> =
            list(dir).0.into_iter().map(|s| s.manifest.name).collect();
        names.insert(MINIMAL.into());
        let now = settings.skin.as_deref().unwrap_or(MINIMAL);
        let after = names.iter().find(|name| name.as_str() > now);
        let next = after.or(names.first()).filter(|name| *name != now);
        let next = next.ok_or("there is no other skin; /game-bar skin add <owner>/<repository>")?;
        self.select_now(&held, dir, next, own)
    }

    fn add(&self, dir: &Path, text: &str) -> Lines {
        let source = source_of(text)?;
        let now = format!("asking {source} for its skins");
        let held = turn(dir)?;
        let errand = Errand::Add {
            choice: self.choices.choose(&held, Matter::Source(source.clone())),
            was_there: settings::read(dir)?.sources.contains(&source),
            source,
        };
        self.send(dir, errand, now)
    }

    fn remove(&self, dir: &Path, text: &str) -> Lines {
        let source = source_of(text)?;
        let held = turn(dir)?;
        // Also when it is none yet: it may be on its way.
        self.choices.choose(&held, Matter::Source(source.clone()));
        let sources = settings::read(dir)?.sources;
        if !sources.contains(&source) {
            let all: Vec<&str> = sources.iter().map(Source::as_str).collect();
            return Err(match all.is_empty() {
                true => "you have no sources".into(),
                false => format!(
                    "{source} is no source of yours; they are {}",
                    all.join(", ")
                ),
            });
        }
        settings::remove_source(dir, &source)?;
        say(format!(
            "{source} is no longer a source; the skins from it stay, without updates"
        ))
    }

    fn update(&self, dir: &Path, name: Option<&str>, agreed: Option<&str>) -> Lines {
        let now = format!(
            "looking for a newer version of {}",
            name.unwrap_or("every skin")
        );
        let name = name.map(str::to_owned);
        let agreed = agreed.map(str::to_owned);
        self.send(dir, Errand::Update { name, agreed }, now)
    }

    fn update_one(
        &self,
        dir: &Path,
        settings: &Settings,
        name: &str,
        agreed: Option<&str>,
    ) -> Lines {
        from_source(dir, settings, name)?;
        if let Some(version) = settings.pins.get(name) {
            return Err(format!(
                "{name} is pinned to {version}; /game-bar skin unpin {name} first"
            ));
        }
        self.update(dir, Some(name), agreed)
    }

    fn pin(&self, dir: &Path, name: &str, version: &str, agreed: Option<&str>) -> Lines {
        let wanted = version_of(version);
        let wanted = wanted.ok_or_else(|| format!("{version:?} is not a version like 1.2.3"))?;
        let held = turn(dir)?;
        let settings = &settings::read(dir)?;
        if downloaded_as(dir, name).is_some_and(|d| d.version == wanted) && !is_own(dir, name) {
            self.choices.choose(&held, Matter::Pin(name.into()));
            return pin(dir, name, &wanted).and_then(say);
        }
        let (_, source) = from_source(dir, settings, name)?;
        let errand = Errand::Get {
            source: Some(source),
            name: name.into(),
            command: format!("/game-bar skin pin {name} {wanted} confirm"),
            version: Some(wanted),
            agreed: agreed.map(str::to_owned),
            choice: self.choices.choose(&held, Matter::Pin(name.into())),
            basis: Basis::of(dir, settings, name, false).into(),
            then: Then::Pin,
        };
        self.send(dir, errand, format!("downloading {name} {version}"))
    }
}

/// Whether a command that can agree to a large package may end with `words`. Without the code of the
/// package it agrees to none, and is answered with the code.
fn is_yes(words: &[&str]) -> bool {
    matches!(words, [] | ["confirm"] | ["confirm", _])
}

fn usage() -> Lines {
    Ok(USAGE.lines().map(str::to_owned).collect())
}

fn source_of(text: &str) -> Result<Source, String> {
    let why =
        || format!("{text:?} is no source; one is a repository on GitHub, <owner>/<repository>");
    Source::parse(text).ok_or_else(why)
}

/// Pins the skin `name` to `version`, which is there. The caller has the turn.
pub fn pin(dir: &Path, name: &str, version: &Version) -> Result<String, String> {
    settings::pin(dir, name, Some(&version.to_string()))?;
    Ok(format!("{name} stays at {version} until it is unpinned"))
}

fn params(dir: &Path, settings: &Settings, name: &str) -> Lines {
    let skin = skin(dir, settings, name)?;
    let vars = variables(&skin)?;
    let (_, stored, warning) = VarsStore::open(data_folder(dir, name));
    let line = |v: &Declared| {
        let p = &v.param;
        let default = p.default.as_ref();
        let is_right = |value: &&Literal| p.kind.has(value);
        let value = stored.get(&Key::from(p.name.as_str())).filter(is_right);
        let write = |value: Option<&Literal>| value.map_or("not set".into(), Literal::write);
        let is_default = match value.is_none() || value == default {
            true => String::new(),
            false => format!(", {} by default", write(default)),
        };
        let value = write(value.or(default));
        format!(
            "{} = {value} ({}{is_default}): {}",
            p.name,
            p.kind.name(),
            v.description
        )
    };
    let mut out: Vec<String> = vars.iter().map(line).collect();
    out.extend(warning);
    Ok(out)
}

fn set(dir: &Path, settings: &Settings, name: &str, variable: &str, text: &str) -> Lines {
    let skin = skin(dir, settings, name)?;
    let vars = variables(&skin)?;
    let Some(declared) = vars.iter().find(|v| v.param.name == variable) else {
        let all: Vec<&str> = vars.iter().map(|v| v.param.name.as_str()).collect();
        return Err(format!(
            "{name} has no variable {variable:?}; it has {}",
            all.join(", ")
        ));
    };
    let value = value_of(declared.param.kind, text);
    let value = value.map_err(|why| format!("{variable} stays as it is: {why}"))?;
    save(dir, name, &Key::from(variable), &value)?;
    say(format!("{variable} of {name} is {} now", value.write()))
}

/// Whether the user can choose what `source` offers; the error is why not.
fn offering(settings: &Settings, source: &Source) -> Result<(), String> {
    if settings.sources.contains(source) || *source == official() {
        return Ok(());
    }
    Err(format!(
        "{source} is no source of yours; /game-bar skin add {source}"
    ))
}

/// Deletes the downloaded skin `name`; `own` is what the session's own variable names.
fn delete(dir: &Path, settings: &Settings, name: &str, own: Option<&str>) -> Lines {
    if name == MINIMAL {
        return Err(format!("{MINIMAL} is a part of the bar"));
    }
    not_own(dir, settings, name)?;
    if own == Some(name) {
        return Err(format!(
            "GAMEBAR_SKIN names {name} here, so this session draws it"
        ));
    }
    store::delete(dir, name)?;
    say(format!("{name} is deleted; what is set in it stays"))
}

/// Deletes the data folder of the skin `name`, whether that is there or not.
fn forget(dir: &Path, settings: &Settings, name: &str) -> Lines {
    if !is_name(name) {
        return Err(format!("{name:?} is not the name of a skin"));
    }
    let folder = data_folder(dir, name);
    let failed = |e: io::Error| format!("{} is not deleted: {e}", folder.display());
    match real_dir(&folder) {
        Ok(Some(_)) => {}
        Ok(None) => return Err(failed(io::Error::other("it is a link or no folder"))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            skin(dir, settings, name)?;
            return say(format!("{name} has saved nothing"));
        }
        Err(e) => return Err(failed(e)),
    }
    let failed = |e| format!("not all of {} is deleted: {e}", folder.display());
    vars_store::delete(&folder).map_err(failed)?;
    say(format!("everything that {name} saved is deleted"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::SystemTime;

    use serde_json::json;

    use super::*;
    use crate::skins::folder::MARKER;
    use crate::skins::store::KEPT;

    #[test]
    fn a_skin_counts_as_used_from_when_it_is_chosen() {
        let user = tempfile::tempdir().unwrap();
        let there = user.path().join("skins/doom@1.0.0");
        fs::create_dir_all(&there).unwrap();
        let marker = there.join(MARKER);
        let json = json!({
            "source": "a/skins",
            "package": "doom",
            "version": "1.0.0",
            "sha256": "0".repeat(64),
        });
        fs::write(&marker, json.to_string()).unwrap();
        assert!(downloaded_as(user.path(), "doom").is_some());
        let file = fs::File::options().write(true).open(&marker).unwrap();
        file.set_modified(SystemTime::now() - 2 * KEPT).unwrap();
        drop(file);
        select(user.path(), "doom", None).unwrap();
        let used = fs::metadata(marker).unwrap().modified().unwrap();
        assert!(used.elapsed().unwrap() < KEPT / 2);
    }

    #[test]
    fn a_long_answer_says_what_is_left_out() {
        let lines = vec!["x".to_owned(); REPORT + 1];
        let last = |text: &str| text.lines().last().unwrap().to_owned();
        let all = clean(&lines);
        assert_eq!(all.lines().count(), LINES + 1);
        assert_eq!(last(&all), "and 4601 more lines");
        assert_eq!(last(&clean_to(&lines, REPORT)), "and 1 more lines");
        assert_eq!(last(&clean_to(&lines[1..], REPORT)), "x");
        let wide = vec!["\u{1F600}".repeat(WIDTH); REPORT];
        let all = clean_to(&wide, REPORT);
        assert!(all.len() < BYTES + 100, "{}", all.len());
        assert!(last(&all).ends_with(" more lines"));
    }
}
