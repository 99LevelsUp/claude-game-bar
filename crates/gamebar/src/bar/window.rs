//! What the settings window shows: a tab for each area of the settings.
//!
//! The mod draws any window of this form and knows nothing of what is in it. It is told what the
//! window shows whenever that changes, by whomever ([`Windows`]), so an open window is never behind
//! for long. Pressing a row sends the row's command. Where there is no window, [`Window::lines`] says
//! the same in the chat.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use gamebar_core::cells::printable;
use gamebar_core::glyph_sets::GlyphSets;
use gamebar_core::lua::{Key, Literal, ParamKind, Stored};
use gamebar_core::skin_manifest::Declared;
use gamebar_core::text::JoinedEmoji;
use semver::Version;
use serde_json::{Value, json};

use super::Out;
use super::lines::BarLine;
use super::skins_tab;
use crate::settings::{self, Settings};
use crate::skins::data_folder;
use crate::skins::preview::Preview;
use crate::skins::store::changed;
use crate::vars_store::VarsStore;

/// A tab: the name that a command has, and the title.
pub type Tab = (&'static str, &'static str);
/// The tab with the skins to choose from, which is shown first.
pub const SKINS: &str = "skins";
pub const GLYPHS: &str = "glyphs";
/// The tab of the skin that is drawn, which is there only when something can be set in it.
pub const SKIN: &str = "skin";

const NOTHING: &str = "the skin that is drawn has nothing to set";

/// The most skins, or settings of a skin, that the window shows, and characters of a description and a
/// value.
pub const ROWS: usize = 50;
const DESCRIPTION: usize = 300;
const VALUE: usize = 200;
/// From this many looks in a row on, a file counts as one that cannot be read: an editor may be in
/// the middle of saving at a single one.
const UNREADABLE: u32 = 2;

/// Some glyphs of each set, apart from one another, for many fonts draw them wider than a cell. Only
/// the lines of `box` join.
const SAMPLES: [(&str, &str); 29] = [
    ("half", "▀ ▄ ▌ ▐"),
    ("eighths", "▁ ▂ ▃ ▄ ▅ ▆ ▇ ▉ ▊ ▋ ▌ ▍ ▎ ▏"),
    (
        "shade",
        "░ ▒ ▓ \u{1fb8c} \u{1fb8d} \u{1fb8e} \u{1fb8f} \u{1fb90}",
    ),
    ("box", "┌─┬─┐ ╔═╦═╗ ╭─╮ ┏━┓"),
    ("braille", "⠁ ⠃ ⠇ ⡇ ⣇ ⣧ ⣷ ⣿"),
    ("quadrant", "▖ ▗ ▘ ▝ ▙ ▛ ▜ ▟ ▚ ▞"),
    ("sextant", "🬀 🬂 🬎 🬓 🬦 🬭 🬹 🬻"),
    (
        "octant",
        "\u{1cd48} \u{1cd96} \u{1cdbb} \u{1cdc0} \u{1cdcb} \u{1cdd3} \u{1cdd5} \u{1cde1} \u{1cde4} \u{1cde5}",
    ),
    ("wedge", "🬼 🬽 🬾 🬿 🭀 🭇 🭈 🭉 🭊 🭋"),
    ("triangle", "◢ ◣ ◥ ◤ \u{1fb9a} \u{1fb9b}"),
    ("diagonal", "╱ ╲ ╳"),
    (
        "line",
        "\u{1fb7d} \u{1fb76} \u{1fb7e} \u{1fb70} \u{1fb71} \u{1fb72} \u{1fb73} \u{1fb74} \u{1fb75} \u{1fb7c} \u{1fb7b} \u{1fb7f}",
    ),
    (
        "slant",
        "\u{1fba3} \u{1fba2} \u{1fba0} \u{1fba1} \u{1fbae} \u{1fbd0} \u{1fbd1} \u{1fbd2} \u{1fbd3}",
    ),
    (
        "circle",
        "\u{1fbee} \u{1fbed} \u{1fbe9} \u{1fbeb} \u{1fbef} \u{1fbec} \u{1fbe8} \u{1fbea}",
    ),
    (
        "separated",
        "\u{1cc21} \u{1cc22} \u{1cc26} \u{1cc29} \u{1cc2f} \u{1ce51} \u{1ce60} \u{1ce7a} \u{1ce8f}",
    ),
    (
        "sixteenth",
        "\u{1ce90} \u{1ce95} \u{1ce9a} \u{1ce9f} \u{1cea3} \u{1cea0} \u{1cea8} \u{1ceab}",
    ),
    (
        "large",
        "\u{1ce1a} \u{1ce1c} \u{1ce24} \u{1ce29} \u{1ce2f} \u{1ce32} \u{1ce33} \u{1ce3e} \u{1ce3c} \u{1ce43}",
    ),
    (
        "powerline",
        "\u{e0b0} \u{e0b1} \u{e0b2} \u{e0b3} \u{e0b4} \u{e0b5} \u{e0b6} \u{e0b7} \u{e0b8} \u{e0ba} \u{e0bc} \u{e0be}",
    ),
    ("shape", "■ □ ▣ ▲ ▼ ◆ ◇ ◈ ○ ◎ ● ◐ ◔ ⬒ ⬢"),
    (
        "shape_extended",
        "\u{1f780} \u{1f782} \u{1f784} \u{1f78a} \u{1f796} \u{1f7a1} \u{1f7b2} \u{1f7c6} \u{1f7d0}",
    ),
    ("arrow", "← ↑ → ↓ ↖ ↗ ↙ ↰ ↱ ↶ ↺ ⇄ ⇒ ⇢ ⇨"),
    ("arrow_long", "⟰ ⟱ ⟲ ⟳ ⟵ ⟶ ⟸ ⟹ ⟿ ⤙ ⤳ ⤶ ⤷ ⥀ ⥢"),
    (
        "arrow_heavy",
        "⬀ ⬁ ⬂ ⬃ ⭠ ⭡ ⭢ ⭣ ⮌ ⮎ ⮐ ⮕ \u{1f800} \u{1f814} \u{1f850}",
    ),
    ("number", "⁰ ⁴ ⁹ ⁺ ₀ ₁ ₉ ⅓ ⅔ ⅛ ⅞ Ⅰ Ⅳ Ⅹ ⅳ"),
    ("enclosed", "⓪ ① ② ⑩ ⑳ ⓿ ❶ ❷ ❿ ➀ ➊ ⑴ ⒈ Ⓐ ⓐ"),
    ("symbol", "★ ☆ ☀ ☁ ☎ ☑ ☠ ☯ ♔ ♚ ♠ ♥ ♫ ⚅ ⚔"),
    ("dingbat", "✂ ✎ ✓ ✔ ✗ ✘ ✚ ✦ ✪ ✶ ❄ ❤ ➔ ➤ ➾"),
    ("technical", "⌂ ⌘ ⌥ ⌫ ⌨ ⎇ ⎈ ⎋ ⏎ ⏏ ⏱ ⏴ ⏸ ⏺ ⏾"),
    ("emoji", "🤖 🧠 🔥 🎯 💰 🌓"),
];

/// What decides on the glyphs of a session.
#[derive(Clone, Debug, PartialEq)]
struct Glyphs {
    /// The name of the session's terminal.
    terminal: String,
    /// The sets that the user chose for it.
    confirmed: Option<GlyphSets>,
    /// Whether the session names its sets itself.
    is_overruled: bool,
}

/// What can be set in a skin.
#[derive(Clone, Debug, PartialEq)]
pub struct Settable {
    pub name: String,
    pub version: Version,
    pub vars: Vec<Declared>,
}

/// The skin that is drawn, and what is set in it.
struct Drawn {
    skin: Arc<Settable>,
    /// Its file, once the window has shown it.
    file: Option<File>,
}

/// The file with what is set in a skin.
struct File {
    store: VarsStore,
    /// What it said when that was last known.
    values: Arc<Stored>,
    /// How many looks in a row could not tell what is in it.
    failed: u32,
}

impl Drawn {
    fn window(&mut self, dir: &Path) -> Window {
        let file = match &mut self.file {
            Some(file) => {
                file.failed += 1;
                if let Some(now) = file.store.now() {
                    file.values = now;
                    file.failed = 0;
                }
                file
            }
            none => {
                let (store, values, warning) = VarsStore::open(data_folder(dir, &self.skin.name));
                let failed = if warning.is_some() { UNREADABLE } else { 0 };
                none.insert(File {
                    store,
                    values,
                    failed,
                })
            }
        };
        let mut window = Window::skin(&self.skin, &file.values);
        if file.failed >= UNREADABLE {
            let note = "What is saved cannot be read now, so this may not be what is set.";
            window.notes.push(note.into());
        }
        window
    }
}

/// What decides on the list of the skins, but for what is in the folders of the user's own ones.
#[derive(PartialEq)]
struct Basis {
    settings: Settings,
    own: Option<String>,
    has_skin: bool,
    changed: [Option<SystemTime>; 3],
}

/// What the window needs to know of the session.
pub struct Seen<'a> {
    /// The name of its terminal.
    pub terminal: &'a str,
    /// Whether it names its glyph sets itself.
    pub has_own_glyphs: bool,
    /// The skin that it names itself.
    pub own: Option<&'a str>,
}

/// What the window was last told, and what that is by.
struct Told {
    tab: &'static str,
    /// The last list of the skins: the disk is not read for it every second.
    skins: Option<(Basis, Window)>,
    drawn: Option<Drawn>,
    glyphs: Option<Glyphs>,
    window: Option<Window>,
}

/// Tells the mod what the settings window shows.
#[derive(Clone)]
pub struct Windows {
    out: Out,
    told: Arc<Mutex<Told>>,
}

impl Windows {
    pub fn new(out: Out) -> Windows {
        let told = Told {
            tab: SKINS,
            skins: None,
            drawn: None,
            glyphs: None,
            window: None,
        };
        Windows {
            out,
            told: Arc::new(Mutex::new(told)),
        }
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `skin` is drawn now; None for one without a manifest. Says whether another one was before.
    pub fn draws(&self, skin: Option<&Arc<Settable>>) -> bool {
        let skin = skin.filter(|skin| !skin.vars.is_empty());
        let mut told = self.told();
        if told.drawn.as_ref().map(|d| &d.skin) == skin {
            return false;
        }
        told.drawn = skin.map(|skin| Drawn {
            skin: skin.clone(),
            file: None,
        });
        if skin.is_none() && told.tab == SKIN {
            told.tab = SKINS;
        }
        true
    }

    /// The name of the skin that is drawn, when something can be set in it.
    pub fn skin(&self) -> Result<String, String> {
        let told = self.told();
        let name = told.drawn.as_ref().map(|d| d.skin.name.clone());
        name.ok_or_else(|| NOTHING.into())
    }

    /// Shows the tab `tab` from now on.
    pub fn open(&self, tab: &'static str) -> Result<(), String> {
        let mut told = self.told();
        if tab == SKIN && told.drawn.is_none() {
            return Err(NOTHING.into());
        }
        told.tab = tab;
        told.skins = None;
        Ok(())
    }

    /// Tells the window by the settings in `dir` as they are now, when that is another one than the
    /// last.
    pub fn tell(&self, dir: &Path, seen: &Seen) -> Result<Window, String> {
        // Held while the settings are read: of two threads, the later one tells the later state.
        let mut told = self.told();
        let settings = settings::read(dir)?;
        let glyphs = Glyphs {
            terminal: seen.terminal.to_owned(),
            confirmed: settings.glyphs.get(seen.terminal).copied(),
            is_overruled: seen.has_own_glyphs,
        };
        let (tab, has_skin) = (told.tab, told.drawn.is_some());
        let window = match &mut told.drawn {
            Some(drawn) if tab == SKIN => drawn.window(dir),
            _ if tab == GLYPHS => Window::glyphs(&glyphs, has_skin),
            _ => {
                let basis = Basis {
                    settings,
                    own: seen.own.map(str::to_owned),
                    has_skin,
                    changed: changed(dir),
                };
                match &told.skins {
                    Some((old, window)) if *old == basis => window.clone(),
                    _ => {
                        let tabs = tabs(has_skin);
                        let window = skins_tab::window(dir, &basis.settings, seen.own, tabs);
                        told.skins = Some((basis, window.clone()));
                        window
                    }
                }
            }
        };
        told.glyphs = Some(glyphs);
        if told.window.as_ref() != Some(&window) {
            self.out.say(&BarLine::Window(&window));
            told.window = Some(window.clone());
        }
        Ok(window)
    }

    /// The terminal, when nothing decides on its glyphs yet.
    pub fn undecided(&self) -> Option<String> {
        let told = self.told();
        let glyphs = told.glyphs.as_ref()?;
        let is_open = glyphs.confirmed.is_none() && !glyphs.is_overruled;
        is_open.then(|| glyphs.terminal.clone())
    }
}

/// How a line is changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// Its command switches it, on or off as it is not now.
    Switch(bool),
    /// Its command chooses it among the others; this one is or is not chosen now.
    Choice(bool),
    /// Its command takes what is written into the field, which holds this now.
    Field(String),
    /// Not in the window.
    Fixed,
}

/// Something else that can be done with a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: String,
    /// What to write after `/game-bar` to do it.
    pub command: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub sample: String,
    pub control: Control,
    /// What to write after `/game-bar` to change it.
    pub command: String,
    pub actions: Vec<Action>,
    /// How it looks.
    pub preview: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The name of the tab that is shown.
    pub tab: &'static str,
    pub tabs: Vec<Tab>,
    pub notes: Vec<String>,
    pub rows: Vec<Row>,
    /// What to write after `/game-bar` to change any of the rows.
    pub change: String,
}

/// The tabs there are.
fn tabs(has_skin: bool) -> Vec<Tab> {
    let skin = has_skin.then_some((SKIN, "Settings"));
    let all = [(SKINS, "Skins"), (GLYPHS, "Glyphs")];
    all.into_iter().chain(skin).collect()
}

/// `text` of a skin as one line that may be shown, with at most `most` characters.
pub fn shown(text: &str, most: usize) -> String {
    let text = text.replace(char::is_whitespace, " ");
    let text = printable(&text, JoinedEmoji::Together);
    if text.chars().count() <= most {
        return text.into();
    }
    text.chars().take(most - 1).chain(['…']).collect()
}

/// `value` as it is written into a field and read back from there.
fn field(value: Option<&Literal>) -> Option<String> {
    let text = match value {
        None => String::new(),
        Some(value @ Literal::Text(text)) => match std::str::from_utf8(text) {
            // What starts with a quote is read as one in quotes.
            Ok(text)
                if text.trim() == text
                    && !text.starts_with(['"', '\''])
                    && shown(text, usize::MAX) == text =>
            {
                text.into()
            }
            _ => value.write(),
        },
        Some(value) => value.write(),
    };
    (shown(&text, VALUE) == text).then_some(text)
}

impl Window {
    fn glyphs(glyphs: &Glyphs, has_skin: bool) -> Window {
        let Glyphs {
            terminal,
            confirmed,
            is_overruled,
        } = glyphs;
        let mut notes = vec![
            "Switch off each set that looks wrong here, such as empty boxes or question marks."
                .to_owned(),
            match confirmed {
                Some(_) => format!("This holds for every session in this terminal ({terminal})."),
                None => format!(
                    "Nothing is chosen for this terminal ({terminal}) yet; every set is on to begin with."
                ),
            },
        ];
        if *is_overruled {
            notes.push(
                "GAMEBAR_GLYPHS names the sets of this session, so what is checked here does not \
                 count in it."
                    .into(),
            );
        }
        let sets = confirmed.unwrap_or_default();
        let row = |(name, sample): (&str, &str)| {
            let is_on = sets.has(name);
            let then = if is_on { "off" } else { "on" };
            Row {
                name: name.into(),
                sample: sample.into(),
                control: Control::Switch(is_on),
                command: format!("settings {GLYPHS} {then} {name}"),
                actions: Vec::new(),
                preview: None,
            }
        };
        Window {
            tab: GLYPHS,
            tabs: tabs(has_skin),
            notes,
            rows: SAMPLES.map(row).into(),
            change: format!("settings {GLYPHS} on|off <set>..."),
        }
    }

    fn skin(skin: &Settable, values: &Stored) -> Window {
        let Settable {
            name,
            version,
            vars,
        } = skin;
        let mut notes = vec![format!(
            "The settings of the skin {name} {version}. They hold for every session that draws it."
        )];
        if vars.len() > ROWS {
            let more = vars.len() - ROWS;
            notes.push(format!("And {more} more: /game-bar skin params {name}"));
        }
        let row = |declared: &Declared| {
            let param = &declared.param;
            let is_right = |value: &&Literal| param.kind.has(value);
            let value = values.get(&Key::from(param.name.as_str())).filter(is_right);
            let default = param.default.as_ref();
            let mut sample = shown(&declared.description, DESCRIPTION);
            if let Some(default) = default.filter(|_| value.is_some_and(|v| Some(v) != default)) {
                let default = shown(&default.write(), VALUE);
                sample.push_str(&format!(" ({default} by default)"));
            }
            let value = value.or(default);
            if value.is_none() {
                sample.push_str(" (not set)");
            }
            // With the skin: another one may be drawn when the command comes.
            let mut command = format!("settings {SKIN} {name}/{}", param.name);
            let control = if param.kind == ParamKind::Flag {
                let is_on = value == Some(&Literal::Flag(true));
                command.push_str(if is_on { " false" } else { " true" });
                Control::Switch(is_on)
            } else if let Some(text) = field(value) {
                Control::Field(text)
            } else {
                sample.push_str(&format!(
                    " (not to be changed here: /game-bar skin params {name})"
                ));
                Control::Fixed
            };
            Row {
                name: param.name.clone(),
                sample,
                control,
                command,
                actions: Vec::new(),
                preview: None,
            }
        };
        Window {
            tab: SKIN,
            tabs: tabs(true),
            notes,
            rows: vars.iter().take(ROWS).map(row).collect(),
            change: format!("settings {SKIN} {name}/<variable> <value>"),
        }
    }

    /// The window as the mod takes it.
    pub fn json(&self) -> Value {
        let tab = |(name, title): &Tab| json!({ "name": name, "title": title, "command": format!("settings {name}") });
        let row = |row: &Row| {
            let mut line = json!({
                "name": row.name,
                "sample": row.sample,
                "command": row.command,
            });
            match &row.control {
                Control::Switch(is_on) => line["isOn"] = json!(is_on),
                Control::Choice(is_chosen) => line["isChosen"] = json!(is_chosen),
                Control::Field(text) => line["value"] = json!(text),
                Control::Fixed => {}
            }
            if !row.actions.is_empty() {
                let action = |a: &Action| json!({ "label": a.label, "command": a.command });
                line["actions"] = row.actions.iter().map(action).collect();
            }
            if let Some(preview) = &row.preview {
                line["preview"] = preview.lines_value();
            }
            line
        };
        json!({
            "tab": self.tab,
            "tabs": self.tabs.iter().map(tab).collect::<Vec<_>>(),
            "notes": self.notes,
            "rows": self.rows.iter().map(row).collect::<Vec<_>>(),
        })
    }

    /// The window in lines of text, with what to write to change something.
    pub fn lines(&self) -> Vec<String> {
        let width = self.rows.iter().map(|row| row.name.len()).max();
        let width = width.unwrap_or_default();
        let row = |Row {
                       name,
                       sample,
                       control,
                       ..
                   }: &Row| match control {
            Control::Switch(is_on) => {
                let mark = if *is_on { 'x' } else { ' ' };
                format!("[{mark}] {name:<width$} {sample}")
            }
            Control::Choice(is_chosen) => {
                let mark = if *is_chosen { '•' } else { ' ' };
                let line = format!("({mark}) {name:<width$} {sample}");
                line.trim_end().into()
            }
            Control::Field(text) => format!("{name} = {text}: {sample}"),
            Control::Fixed => format!("{name}: {sample}"),
        };
        let mut out = self.notes.clone();
        out.extend(self.rows.iter().map(row));
        out.push(format!("/game-bar {}", self.change));
        let others = self.tabs.iter().filter(|(name, _)| *name != self.tab);
        out.extend(others.map(|(name, _)| format!("/game-bar settings {name}")));
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use gamebar_core::raster::shapes::Shapes;
    use gamebar_core::skin_manifest::Manifest;
    use gamebar_core::text::vlen;

    use super::super::command::value_of;
    use super::*;

    #[test]
    fn every_set_has_a_sample_of_its_own_glyphs() {
        let sampled = SAMPLES.map(|(set, _)| set);
        assert!(GlyphSets::all().names().eq(sampled));
        for (set, sample) in SAMPLES {
            let shapes = Shapes::of(GlyphSets::named(set).unwrap());
            let is_there = |glyph| shapes.all().iter().any(|shape| shape.glyph == glyph);
            let is_its_own = |glyph: char| match set {
                "box" => ('\u{2500}'..='\u{2570}').contains(&glyph),
                "braille" => ('\u{2800}'..='\u{28ff}').contains(&glyph),
                "emoji" => glyph > '\u{1f300}',
                "line" => ('\u{1fb70}'..='\u{1fb7f}').contains(&glyph),
                "diagonal" => ('\u{2571}'..='\u{2573}').contains(&glyph),
                "slant" => {
                    ('\u{1fba0}'..='\u{1fbae}').contains(&glyph)
                        || ('\u{1fbd0}'..='\u{1fbdf}').contains(&glyph)
                }
                "triangle" => "◢◣◤◥\u{1fb9a}\u{1fb9b}".contains(glyph),
                "circle" => ('\u{1fbe8}'..='\u{1fbef}').contains(&glyph),
                "shade" => "░▒▓".contains(glyph) || ('\u{1fb8c}'..='\u{1fb90}').contains(&glyph),
                "separated" => {
                    ('\u{1cc21}'..='\u{1cc2f}').contains(&glyph)
                        || ('\u{1ce51}'..='\u{1ce8f}').contains(&glyph)
                }
                "sixteenth" => ('\u{1ce90}'..='\u{1ceaf}').contains(&glyph),
                "large" => ('\u{1ce1a}'..='\u{1ce50}').contains(&glyph),
                "powerline" => ('\u{e0b0}'..='\u{e0bf}').contains(&glyph),
                "shape" => {
                    ('\u{25a0}'..='\u{25ff}').contains(&glyph) && !"◢◣◤◥".contains(glyph)
                        || ('\u{2b12}'..='\u{2b2f}').contains(&glyph)
                }
                "shape_extended" => ('\u{1f780}'..='\u{1f7d4}').contains(&glyph),
                "arrow" => ('\u{2190}'..='\u{21ff}').contains(&glyph),
                "arrow_long" => {
                    ('\u{27f0}'..='\u{27ff}').contains(&glyph)
                        || ('\u{2900}'..='\u{297f}').contains(&glyph)
                }
                "arrow_heavy" => {
                    ('\u{2b00}'..='\u{2b11}').contains(&glyph)
                        || ('\u{2b30}'..='\u{2bb8}').contains(&glyph)
                        || ('\u{1f800}'..='\u{1f8b1}').contains(&glyph)
                }
                "symbol" => ('\u{2600}'..='\u{26ff}').contains(&glyph),
                "dingbat" => {
                    ('\u{2700}'..='\u{27bf}').contains(&glyph)
                        && !('\u{2776}'..='\u{2793}').contains(&glyph)
                }
                "technical" => ('\u{2300}'..='\u{23ff}').contains(&glyph),
                "enclosed" => {
                    ('\u{2460}'..='\u{24ff}').contains(&glyph)
                        || ('\u{2776}'..='\u{2793}').contains(&glyph)
                }
                "number" => {
                    ('\u{2070}'..='\u{209c}').contains(&glyph)
                        || ('\u{2150}'..='\u{218b}').contains(&glyph)
                }
                _ => is_there(glyph),
            };
            let glyphs = || sample.chars().filter(|glyph| *glyph != ' ');
            assert!(glyphs().all(is_its_own), "{set}");
            if set != "box" {
                let all: Vec<String> = glyphs().map(String::from).collect();
                assert_eq!(sample, all.join(" "), "{set}");
                let once: BTreeSet<&String> = all.iter().collect();
                assert_eq!(once.len(), all.len(), "{set}");
            }
            // With the names of the sets that fits in a window of 50 columns.
            assert!(vlen(sample) < 30, "{set}");
            // The bar counts one column for each and lets it through to the terminal.
            if set != "emoji" {
                assert_eq!(vlen(sample), sample.chars().count(), "{set}");
            }
            assert_eq!(printable(sample, JoinedEmoji::Together), sample, "{set}");
        }
    }

    #[test]
    fn a_row_switches_to_what_it_is_not() {
        let of = |confirmed, is_overruled| {
            let glyphs = Glyphs {
                terminal: "t".into(),
                confirmed,
                is_overruled,
            };
            Window::glyphs(&glyphs, false)
        };
        let window = of(GlyphSets::named("half octant"), false);
        let command = |name: &str| {
            let row = window.rows.iter().find(|row| row.name == name).unwrap();
            (row.control.clone(), row.command.as_str())
        };
        assert_eq!(
            command("octant"),
            (Control::Switch(true), "settings glyphs off octant")
        );
        assert_eq!(
            command("emoji"),
            (Control::Switch(false), "settings glyphs on emoji")
        );
        assert!(window.lines().iter().any(|l| l.starts_with("[x] octant ")));
        assert!(!window.lines().concat().contains("GAMEBAR_GLYPHS"));
        let window = of(None, true);
        assert!(window.lines().concat().contains("GAMEBAR_GLYPHS"));
        let is_on = |row: &Row| row.control == Control::Switch(true);
        assert!(window.rows.iter().all(is_on));
    }

    fn settings(vars: &str, values: &[(&str, Literal)]) -> Window {
        let manifest =
            format!("name = 'a'\nversion = '1.2.3'\ndescription = 'x'\ncontract = 1\n{vars}");
        let manifest = Manifest::parse(&manifest).unwrap();
        let skin = Settable {
            name: manifest.name,
            version: manifest.version,
            vars: manifest.vars,
        };
        let values = values.iter().map(|(k, v)| (Key::from(*k), v.clone()));
        Window::skin(&skin, &values.collect())
    }

    #[test]
    fn a_skins_settings_are_switched_or_written() {
        let vars = "[vars.wide]\ntype = 'boolean'\ndescription = 'Wide.'\ndefault = true\n\
                    [vars.most]\ntype = 'number'\ndescription = 'Most.'\ndefault = 5\n\
                    [vars.title]\ntype = 'string'\ndescription = 'Title.'\n";
        let window = settings(vars, &[]);
        let row = |window: &Window, n: usize| {
            let Row {
                control,
                sample,
                command,
                ..
            } = window.rows[n].clone();
            (control, sample, command)
        };
        let is = |control, sample: &str, command: &str| (control, sample.into(), command.into());
        let on = is(Control::Switch(true), "Wide.", "settings skin a/wide false");
        assert_eq!(row(&window, 0), on);
        let five = is(Control::Field("5".into()), "Most.", "settings skin a/most");
        assert_eq!(row(&window, 1), five);
        let none = is(
            Control::Field(String::new()),
            "Title. (not set)",
            "settings skin a/title",
        );
        assert_eq!(row(&window, 2), none);

        // One of another type counts as not there.
        let values = [
            ("wide", Literal::Flag(false)),
            ("most", Literal::from("many")),
            ("title", Literal::from("so it is")),
        ];
        let window = settings(vars, &values);
        let off = is(
            Control::Switch(false),
            "Wide. (true by default)",
            "settings skin a/wide true",
        );
        assert_eq!(row(&window, 0), off);
        assert_eq!(row(&window, 1), five);
        assert_eq!(row(&window, 2).0, Control::Field("so it is".into()));
        let lines = window.lines();
        assert!(
            lines.contains(&"title = so it is: Title.".into()),
            "{lines:#?}"
        );
        assert!(lines.contains(&"/game-bar settings glyphs".into()));
    }

    #[test]
    fn a_skins_text_is_shown_as_one_line_without_escapes() {
        let vars = format!(
            "[vars.a]\ntype = 'string'\ndescription = \"one\\ntwo \\u001b[31mred{}\"\n",
            "x".repeat(5000)
        );
        let of = |text: &str| {
            let row = settings(&vars, &[("a", text.into())]).rows.remove(0);
            assert!(row.sample.starts_with("one two "), "{}", row.sample);
            assert!(!row.sample.contains(char::is_control));
            assert!(row.sample.chars().count() < DESCRIPTION + 100);
            row.control
        };
        for text in ["'a", "\"", " a ", "a\nb", "\u{1b}[31m"] {
            let Control::Field(field) = of(text) else {
                panic!("{text:?} has no field");
            };
            assert!(!field.contains(char::is_control), "{field:?}");
            assert_eq!(value_of(ParamKind::Text, &field), Ok(text.into()));
        }
        // A cut value would be saved as it is cut.
        assert_eq!(of(&"x".repeat(VALUE + 1)), Control::Fixed);
        assert_ne!(of(&"x".repeat(VALUE)), Control::Fixed);
    }

    #[test]
    fn a_skin_with_very_many_settings_shows_the_first_ones() {
        let one = |n: usize| format!("[vars.v{n}]\ntype = 'number'\ndescription = 'x'\n");
        let window = settings(&(0..ROWS + 3).map(one).collect::<String>(), &[]);
        assert_eq!(window.rows.len(), ROWS);
        assert!(window.notes[1].contains("3 more: /game-bar skin params a"));
    }
}
