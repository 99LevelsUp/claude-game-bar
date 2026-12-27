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
const SAMPLES: [(&str, &str); 19] = [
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
    (
        "line",
        "\u{1fb7d}\u{1fb76}\u{1fb76}\u{1fb7e}\u{1fb70}\u{1fb71}\u{1fb72}\u{1fb73}\u{1fb74}\u{1fb75}\u{1fb7c}\u{1fb7b}\u{1fb7b}\u{1fb7f}",
    ),
    ("diagonal", "╱╲╱╲╳╳"),
    (
        "slant",
        "\u{1fba3}\u{1fba2}\u{1fba0}\u{1fba1}\u{1fbae}\u{1fbd0}\u{1fbd1}\u{1fbd2}\u{1fbd3}",
    ),
    ("triangle", "◢◣◥◤◢◤\u{1fb9a}\u{1fb9b}"),
    (
        "circle",
        "\u{1fbee}\u{1fbed}\u{1fbe9}\u{1fbeb}\u{1fbef}\u{1fbec}\u{1fbe8}\u{1fbea}",
    ),
    ("shade", "░▒▓\u{1fb8c}\u{1fb8d}\u{1fb8e}\u{1fb8f}\u{1fb90}"),
    (
        "separated",
        "\u{1cc21}\u{1cc22}\u{1cc26}\u{1cc29}\u{1cc2f}\u{1ce51}\u{1ce60}\u{1ce7a}\u{1ce8f}",
    ),
    (
        "sixteenth",
        "\u{1ce90}\u{1ce95}\u{1ce9a}\u{1ce9f}\u{1cea3}\u{1cea0}\u{1cea8}\u{1ceab}",
    ),
    (
        "large",
        "\u{1ce1a}\u{1ce1c}\u{1ce24}\u{1ce29}\u{1ce2f}\u{1ce32}\u{1ce33}\u{1ce3e}\u{1ce3c}\u{1ce43}",
    ),
    (
        "powerline",
        "\u{e0b0}\u{e0b1}\u{e0b2}\u{e0b3}\u{e0b4}\u{e0b5}\u{e0b6}\u{e0b7}\u{e0b8}\u{e0ba}\u{e0bc}\u{e0be}",
    ),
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
            "Check each set that looks right here: no empty boxes, no question marks, and gaps \
             only in separated."
                .to_owned(),
            match confirmed {
                Some(_) => format!("This holds for every session in this terminal ({terminal})."),
                None => format!(
                    "Nothing is chosen for this terminal ({terminal}) yet; checked is what every \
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
    use gamebar_core::cells::printable;
    use gamebar_core::raster::shapes::Shapes;
    use gamebar_core::text::{JoinedEmoji, vlen};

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
                _ => is_there(glyph),
            };
            assert!(sample.chars().all(is_its_own), "{set}");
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
