//! What came of a skin, as text for whoever makes it: where its elements are, what there was no room
//! for, how long its functions took and what is wrong.

use std::collections::BTreeMap;
use std::time::Duration;

use super::{Entry, Script, Surface};
use crate::render_timing::Took;

/// The most variables of a kind that are listed.
const NAMES: usize = 50;

/// How long the skin's functions and its layouts took. What runs in no surface has None.
#[derive(Default)]
pub(super) struct Timing {
    calls: BTreeMap<(Option<Surface>, Entry), Took>,
    pub layout: Took,
}

impl Timing {
    pub fn note_call(&mut self, surface: Option<Surface>, entry: Entry, time: Duration) {
        self.calls.entry((surface, entry)).or_default().note(time);
    }

    /// How often a surface was built.
    fn builds(&self) -> usize {
        let calls = self.calls.iter();
        let builds = calls.filter(|((_, entry), _)| *entry == Entry::Surface);
        builds.map(|(_, took)| took.count).sum()
    }

    /// The calls for `surface`, each with its part of the time it may take.
    fn lines(&self, surface: Option<Surface>) -> impl Iterator<Item = String> {
        let own = self.calls.iter().filter(move |((s, _), _)| *s == surface);
        own.map(|((_, entry), took)| {
            let what = match entry {
                Entry::Load => "loading",
                Entry::Surface => "the function",
                Entry::Part => "a function in a cell or of a list",
                Entry::Resume => "a coroutine",
                Entry::Click => "a click",
                Entry::Scale => "a scale",
            };
            let limit = entry.limit();
            let share = 100.0 * took.last.as_secs_f64() / limit.as_secs_f64();
            let limit = limit.as_millis();
            format!("  {what} took {took}, {share:.0} % of its {limit} ms")
        })
    }
}

/// `all` in one line, or as many as are listed; None when there are none.
fn listed(what: &str, all: Vec<String>) -> Option<String> {
    let more = all.len().saturating_sub(NAMES);
    let names = all.iter().take(NAMES).map(String::as_str);
    let names = names.collect::<Vec<_>>().join(", ");
    (!all.is_empty()).then(|| match more {
        0 => format!("{what}: {names}"),
        _ => format!("{what}: {names} and {more} more"),
    })
}

impl Script {
    /// How often the skin's functions built a surface.
    pub fn builds(&self) -> usize {
        self.timing.borrow().builds()
    }

    /// Where each element of `surface` is, and what there was no room for, in lines. Nothing in them
    /// depends on the machine.
    pub fn layout(&self, surface: Surface) -> Vec<String> {
        let mut out = Vec::new();
        let built = self.built.borrow();
        let Some(b) = built.iter().find(|b| b.surface == surface) else {
            return out;
        };
        let (width, height) = b.size;
        out.push(format!("{} {width}x{height}", surface.name()));
        let tree = self.shared.tree.borrow();
        if b.placed.is_none() {
            out.push("  it draws nothing".into());
        }
        for p in b.placed.iter().flatten() {
            let mut line = format!("  {}", tree.place(p));
            let (columns, rows) = p.needs;
            if columns > p.rect.width {
                line += &format!(", shrunk from {columns} columns");
            }
            if rows > p.rect.height {
                line += &format!(", shrunk from {rows} rows");
            }
            out.push(line);
        }
        if b.placed.is_some() {
            let lost = b.lost.iter();
            out.extend(lost.map(|what| format!("  {}, dropped", tree.name_of(*what))));
        }
        out
    }

    /// What there is to tell of the skin, in lines. They hold the skin's own text, so they must be
    /// cleaned before they are shown. Of a variable that is not declared they have the name and
    /// the size, never the value.
    pub fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        for surface in Surface::ALL {
            let layout = self.layout(surface);
            if layout.is_empty() {
                continue;
            }
            out.extend(layout);
            out.extend(self.error(surface).map(|e| format!("  error: {e}")));
            out.extend(self.timing.borrow().lines(Some(surface)));
        }
        out.push("the whole skin".into());
        let timing = self.timing.borrow();
        out.extend(timing.lines(None));
        out.push(format!("  a layout took {}", timing.layout));
        let own = self.undeclared_vars().into_iter();
        let own = own.map(|(name, bytes)| format!("{name} ({bytes} bytes)"));
        let (not_saved, lost) = self.vars_in_trouble();
        let vars = [
            listed("  variables of its own", own.collect()),
            listed("  variables that are not saved", not_saved),
            listed("  variables that another session changed first", lost),
        ];
        out.extend(vars.into_iter().flatten());
        let failures = self.shared.context.borrow().images.failures();
        out.extend(listed("  images that cannot be drawn", failures));
        out
    }
}
