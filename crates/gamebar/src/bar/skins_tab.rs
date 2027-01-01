//! The tab of the settings window with every skin there is: those on the disk and those that the
//! sources offer, the official one among them whether the user has it or not.
//!
//! It is made of what is on the disk. What the sources have and how that looks is asked for when the
//! window is opened ([`crate::skins::store::Store::look_at`]), and nothing else is downloaded before a
//! skin is chosen.

use std::collections::BTreeMap;
use std::path::Path;

use super::show::MINIMAL;
use super::window::{Action, Control, ROWS, Row, SKINS, Tab, Window, shown};
use crate::settings::Settings;
use crate::skins::folder::{SkinFolder, is_own, list};
use crate::skins::preview::Preview;
use crate::skins::source::{official, with_official};
use crate::skins::store::{Previews, known_offers};

/// How the skin that is a part of the bar looks, as `cargo xtask preview write` draws it.
const MINIMAL_PREVIEW: &str = include_str!("minimal.preview.json");
/// The most skins on the disk that the window says something is wrong with.
const WRONG: usize = 5;
const WHY: usize = 300;

/// Where a skin stands in the list: that of the bar first, the others by name and source, and last
/// the one that is there for checking the bar. So no line moves when another one is chosen.
fn place(name: &str, source: &str) -> (u8, String, String) {
    let group = match name {
        MINIMAL => 0,
        "test" => 2,
        _ => 1,
    };
    (group, name.into(), source.into())
}

/// The tab with the skins of the user directory `dir`. `own` is the skin that the session's own
/// variable names.
pub fn window(dir: &Path, settings: &Settings, own: Option<&str>, tabs: Vec<Tab>) -> Window {
    let (skins, wrong) = list(dir);
    let previews = Previews::read(dir);
    let offers = known_offers(dir);
    let official = official();
    let chosen = settings.skin.as_deref().unwrap_or(MINIMAL);
    let mut rows = BTreeMap::new();
    let minimal = Row {
        name: MINIMAL.into(),
        sample: "built in".into(),
        control: Control::Choice(chosen == MINIMAL),
        command: format!("skin use {MINIMAL}"),
        actions: Vec::new(),
        preview: serde_json::from_str(MINIMAL_PREVIEW)
            .ok()
            .and_then(|value| Preview::of(&value)),
    };
    rows.insert(place(MINIMAL, ""), minimal);
    let from = |source: &str| (source != official.as_str()).then(|| format!("from {source}"));
    // The bar draws its own skin of that name, whatever lies in the folder.
    for skin in skins.iter().filter(|skin| skin.manifest.name != MINIMAL) {
        let (name, version) = (&skin.manifest.name, &skin.manifest.version);
        let is_chosen = name == chosen;
        let mut actions = Vec::new();
        let sample = match &skin.marker {
            None => "your own".into(),
            Some(marker) => {
                if !is_chosen && own != Some(name) {
                    actions.push(Action {
                        label: "[x]".into(),
                        command: format!("skin delete {name}"),
                    });
                }
                let pinned = settings
                    .pins
                    .contains_key(name)
                    .then(|| "pinned".to_owned());
                let said = from(&marker.source).into_iter().chain(pinned);
                said.collect::<Vec<_>>().join(", ")
            }
        };
        let source = skin.marker.as_ref().map(|marker| marker.source.as_str());
        let row = Row {
            name: format!("{name} {version}"),
            sample,
            control: Control::Choice(is_chosen),
            command: format!("skin use {name}"),
            actions,
            preview: source.and_then(|source| previews.of(source, name)),
        };
        rows.insert(place(name, ""), row);
    }
    let is_there = |name: &str| skins.iter().any(|skin| skin.manifest.name == name);
    let mut is_chosen_there = chosen == MINIMAL || is_there(chosen);
    for source in with_official(&settings.sources) {
        for (name, version) in offers.get(source.as_str()).into_iter().flatten() {
            let is_it = |skin: &SkinFolder| skin.is_from(name, source.as_str());
            // One with the name of the bar's or of an own skin would not be drawn.
            if name == MINIMAL || is_own(dir, name) || skins.iter().any(is_it) {
                continue;
            }
            // It is on its way, or could not be downloaded.
            let is_chosen = name == chosen && !is_chosen_there;
            is_chosen_there |= is_chosen;
            let pin = settings.pins.get(name);
            let version = pin.map_or_else(|| version.to_string(), |pin| shown(pin, WHY));
            let said = from(source.as_str()).into_iter();
            let said = said.chain(pin.map(|_| "pinned".to_owned()));
            let said = said.chain(["downloads when chosen".to_owned()]);
            let row = Row {
                name: format!("{name} {version}"),
                sample: said.collect::<Vec<_>>().join(", "),
                control: Control::Choice(is_chosen),
                command: format!("skin use {source}/{name}"),
                actions: Vec::new(),
                preview: previews.of(source.as_str(), name),
            };
            rows.insert(place(name, source.as_str()), row);
        }
    }

    let mut notes = vec!["Select a skin to draw it in every session.".to_owned()];
    if let Some(own) = own {
        notes.push(format!(
            "GAMEBAR_SKIN names {} in this session, which goes before what is chosen here.",
            shown(own, WHY)
        ));
    }
    for source in with_official(&settings.sources) {
        if !offers.contains_key(source.as_str()) {
            notes.push(format!("What {source} has is not known yet."));
        }
    }
    notes.extend(wrong.iter().take(WRONG).map(|why| shown(why, WHY)));
    if rows.len() > ROWS {
        let more = rows.len() - ROWS;
        notes.push(format!("And {more} more: /game-bar skin list"));
    }
    Window {
        tab: SKINS,
        tabs,
        notes,
        rows: rows.into_values().take(ROWS).collect(),
        change: "skin use <skin>".into(),
    }
}
