//! What the settings window shows: a tab for each area of the settings.
//!
//! The mod draws any window of this form and knows nothing of what is in it. It is told what the
//! window shows whenever that changes, by whomever ([`Windows`]), so an open window is never behind
//! for long. Pressing a row sends the row's command. Where there is no window, [`Window::lines`] says
//! the same in the chat.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use gamebar_core::glyph_sets::GlyphSets;
use serde_json::{Value, json};

use super::Out;
use super::lines::BarLine;
use crate::settings;

/// The tabs: the name that a command has, and the title.
const TABS: [(&str, &str); 1] = [(GLYPHS, "Glyphs")];
pub const GLYPHS: &str = "glyphs";

/// Some glyphs of each set that are used, as neighbours, so that gaps between them show.
const SAMPLES: [(&str, &str); 9] = [
    ("half", "▀▄▌▐▀▄▌▐"),
    ("eighths", "▁▂▃▄▅▆▇▉▊▋▌▍▎▏"),
    ("box", "┌─┬─┐╔═╦═╗╭─╮┏━┓"),
    ("braille", "⠁⠃⠇⡇⣇⣧⣷⣿"),
    ("emoji", "🤖🧠🔥🎯💰🌓"),
    ("quadrant", "▖▗▘▝▙▛▜▟▚▞"),
    ("sextant", "🬀🬂🬎🬓🬦🬭🬹🬻"),
    (
        "octant",
        "\u{1cd48}\u{1cd96}\u{1cdbb}\u{1cdc0}\u{1cdcb}\u{1cdd3}\u{1cdd5}\u{1cde1}\u{1cde4}\u{1cde5}",
    ),
    ("wedge", "🬼🬽🬾🬿🭀🭇🭈🭉🭊🭋"),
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

/// Tells the mod what the settings window shows.
#[derive(Clone)]
pub struct Windows {
    out: Out,
    told: Arc<Mutex<Option<Glyphs>>>,
}

impl Windows {
    pub fn new(out: Out) -> Windows {
        Windows {
            out,
            told: Arc::default(),
        }
    }

    /// Tells the window by the settings in `dir` as they are now, when that is another one than the
    /// last.
    pub fn tell(&self, dir: &Path, terminal: &str, is_overruled: bool) -> Result<Window, String> {
        // Held while the settings are read: of two threads, the later one tells the later state.
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let glyphs = Glyphs {
            terminal: terminal.to_owned(),
            confirmed: settings::read(dir)?.glyphs.get(terminal).copied(),
            is_overruled,
        };
        let window = Window::glyphs(&glyphs);
        if told.as_ref() != Some(&glyphs) {
            self.out.say(&BarLine::Window(&window));
            *told = Some(glyphs);
        }
        Ok(window)
    }

    /// The terminal, when the window says that nothing decides on its glyphs yet.
    pub fn undecided(&self) -> Option<String> {
        let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let glyphs = told.as_ref()?;
        let is_open = glyphs.confirmed.is_none() && !glyphs.is_overruled;
        is_open.then(|| glyphs.terminal.clone())
    }
}

/// A line that can be switched on and off.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: &'static str,
    pub sample: &'static str,
    pub is_on: bool,
    /// What to write after `/game-bar` to switch it.
    pub command: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The name of the tab that is shown.
    pub tab: &'static str,
    pub notes: Vec<String>,
    pub rows: Vec<Row>,
}

impl Window {
    fn glyphs(glyphs: &Glyphs) -> Window {
        let Glyphs {
            terminal,
            confirmed,
            is_overruled,
        } = glyphs;
        let mut notes = vec![
            "Check each set that looks right here: no gaps, no empty boxes, no question marks."
                .to_owned(),
            match confirmed {
                Some(_) => format!("This holds for every session in this terminal ({terminal})."),
                None => format!(
                    "Nothing is chosen for this terminal ({terminal}) yet; the bar uses what every \
                     terminal should have."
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
        let row = |(name, sample)| {
            let is_on = sets.has(name);
            let then = if is_on { "off" } else { "on" };
            Row {
                name,
                sample,
                is_on,
                command: format!("settings {GLYPHS} {then} {name}"),
            }
        };
        Window {
            tab: GLYPHS,
            notes,
            rows: SAMPLES.map(row).into(),
        }
    }

    /// The window as the mod takes it.
    pub fn json(&self) -> Value {
        let tab = |(name, title)| json!({ "name": name, "title": title, "command": format!("settings {name}") });
        let row = |row: &Row| {
            json!({
                "name": row.name,
                "sample": row.sample,
                "isOn": row.is_on,
                "command": row.command,
            })
        };
        json!({
            "tab": self.tab,
            "tabs": TABS.map(tab),
            "notes": self.notes,
            "rows": self.rows.iter().map(row).collect::<Vec<_>>(),
        })
    }

    /// The window in lines of text, with what to write to change something.
    pub fn lines(&self) -> Vec<String> {
        let mark = |row: &Row| if row.is_on { 'x' } else { ' ' };
        let row = |row: &Row| format!("[{}] {:<9} {}", mark(row), row.name, row.sample);
        let mut out = self.notes.clone();
        out.extend(self.rows.iter().map(row));
        out.push(format!("/game-bar settings {} on|off <set>...", self.tab));
        out
    }
}

#[cfg(test)]
mod tests {
    use gamebar_core::raster::shapes::Shapes;

    use super::*;

    #[test]
    fn every_set_has_a_sample_of_its_own_glyphs() {
        let sampled = SAMPLES.map(|(set, _)| set);
        assert!(GlyphSets::all().names().eq(sampled));
        for (set, sample) in SAMPLES {
            let shapes = Shapes::of(GlyphSets::named(set).unwrap());
            let is_there = |glyph| shapes.all().iter().any(|shape| shape.glyph == glyph);
            // The others have no shapes.
            if !["box", "braille", "emoji"].contains(&set) {
                assert!(sample.chars().all(is_there), "{set}");
            }
        }
    }

    #[test]
    fn a_row_switches_to_what_it_is_not() {
        let of = |confirmed, is_overruled| {
            Window::glyphs(&Glyphs {
                terminal: "t".into(),
                confirmed,
                is_overruled,
            })
        };
        let window = of(GlyphSets::named("half octant"), false);
        let command = |name: &str| {
            let row = window.rows.iter().find(|row| row.name == name).unwrap();
            (row.is_on, row.command.as_str())
        };
        assert_eq!(command("octant"), (true, "settings glyphs off octant"));
        assert_eq!(command("emoji"), (false, "settings glyphs on emoji"));
        assert!(window.lines().iter().any(|l| l.starts_with("[x] octant ")));
        assert!(!window.lines().concat().contains("GAMEBAR_GLYPHS"));
        let window = of(None, true);
        assert!(window.lines().concat().contains("GAMEBAR_GLYPHS"));
        assert!(window.rows[0].is_on && !window.rows[7].is_on);
    }
}
