//! The metric registry: which metrics are used, how often their sources are read, and how long a
//! reading holds.
//!
//! A metric is measured only while something demands it. A demand belongs to an owner (a surface,
//! or the tree it shows) and may ask for its own frequency; a source is read at the shortest one
//! any live demand of its metrics asks for, and one reading serves them all. What costs nothing is
//! worked out at every render: the payload, the folded events and the account's rate limits, which
//! every session writes to the shared file whether it draws them or not.
//!
//! The registry reads no clock and starts no work of its own. A source is read inside `collect`, or
//! elsewhere by whoever asks `wants` and hands the result to `push`.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::host::{Host, env_get};
use crate::json::text;

use super::catalogue::{CATALOGUE, Metric, Source, metric};
use super::subagents::Meta;
use super::value::{Item, MetricValue, Values, put};
use super::{activity, models, ratelimits, reaction, session, shared, subagents, system, tasks};

/// Who demands a metric.
pub type Owner = u32;

/// A reading holds for this many times its source's frequency.
const HOLDS: f64 = 3.0;
/// So many failed reads in a row end a reading.
const FAILURES: u32 = 2;

/// Whether a value measured at `at` every `every` seconds, with `failures` failed reads since, still
/// stands at `now`.
pub fn holds(now: f64, at: f64, failures: u32, every: f64) -> bool {
    failures < FAILURES && now - at <= HOLDS * every
}

/// What was last read of one source.
struct Slot<T> {
    /// When it was last read, successfully or not.
    tried: Option<f64>,
    /// The last successful reading and its time.
    value: Option<(f64, T)>,
    /// The failed reads since.
    failures: u32,
    /// The seconds between two reads made elsewhere, 0 for a source read here.
    every: f64,
}

impl<T> Default for Slot<T> {
    fn default() -> Slot<T> {
        Slot {
            tried: None,
            value: None,
            failures: 0,
            every: 0.0,
        }
    }
}

impl<T> Slot<T> {
    fn due(&self, now: f64, every: f64) -> bool {
        // A clock set back must not hold the next read off.
        !self.tried.is_some_and(|at| at <= now && now - at < every)
    }

    fn record(&mut self, at: f64, value: Option<T>) {
        self.tried = Some(at);
        match value {
            Some(v) => {
                self.value = Some((at, v));
                self.failures = 0;
            }
            None => self.failures += 1,
        }
    }

    /// The last reading, whatever its age.
    fn last(&self) -> Option<&T> {
        self.value.as_ref().map(|(_, v)| v)
    }

    /// The reading while it holds.
    fn fresh(&self, now: f64, every: f64) -> Option<&T> {
        let (at, v) = self.value.as_ref()?;
        let every = every.max(self.every);
        holds(now, *at, self.failures, every).then_some(v)
    }
}

/// What the sources gave, for one session.
#[derive(Default)]
struct Readings {
    /// The sources whose reading is the metrics' values themselves.
    values: BTreeMap<Source, Slot<Values>>,
    transcript: Slot<session::Transcript>,
    /// Claude Code's task files.
    tasks: Slot<Value>,
    /// Claude Code's record of each subagent, None for one it has no record of.
    subagents: Slot<HashMap<String, Option<Meta>>>,
    family: Slot<Vec<Item>>,
    /// The models the family last learned from.
    family_seen: Vec<String>,
}

#[derive(Default)]
pub struct Registry {
    /// The frequency each demand asks for, None for the metric's own.
    demands: BTreeMap<(Owner, &'static str), Option<f64>>,
    readings: Readings,
    /// The session and the working directory of the last render.
    session: Option<String>,
    folder: Option<String>,
}

/// The frequency a demand gives `m`: the asked one within the metric's bounds, else its default.
fn bounded(m: &Metric, asked: Option<f64>) -> f64 {
    match asked.filter(|s| s.is_finite()) {
        Some(s) => s.clamp(m.every.min, m.every.max),
        None => m.every.default,
    }
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }

    /// Demands the metric `key` for `owner`, read every `every` seconds or at the metric's own
    /// frequency; a demand for the same metric replaces the owner's earlier one. False when no such
    /// metric exists.
    pub fn demand(&mut self, owner: Owner, key: &str, every: Option<f64>) -> bool {
        let known = metric(key);
        if let Some(m) = known {
            self.demands.insert((owner, m.key), every);
        }
        known.is_some()
    }

    /// Ends every demand of `owner`.
    pub fn release(&mut self, owner: Owner) {
        self.demands.retain(|(of, _), _| *of != owner);
    }

    /// Seconds between two readings of the metric `key`, None while nothing demands it.
    pub fn every(&self, key: &str) -> Option<f64> {
        let m = metric(key)?;
        let asked = self.demands.iter().filter(|((_, k), _)| *k == m.key);
        asked.map(|(_, every)| bounded(m, *every)).reduce(f64::min)
    }

    /// Seconds between two readings of `source`, None while nothing demands a metric of it.
    pub fn wants(&self, source: Source) -> Option<f64> {
        let of = CATALOGUE.iter().filter(|m| m.sources.contains(&source));
        of.filter_map(|m| self.every(m.key)).reduce(f64::min)
    }

    /// Takes in a reading of `source` made elsewhere: the `value` measured at `at` (seconds since
    /// the epoch), the failed measurements since, and the seconds between two of them.
    pub fn push(&mut self, source: Source, at: f64, failures: u32, every: f64, value: &Value) {
        let slot = Slot {
            tried: Some(at),
            value: Some((at, shared::values(source, value))),
            failures,
            every,
        };
        self.readings.values.insert(source, slot);
    }

    /// The frequency of `source` when it is to be read now.
    fn due<T>(&self, source: Source, slot: &Slot<T>, now: f64) -> bool {
        self.wants(source).is_some_and(|every| slot.due(now, every))
    }

    /// Readings are of one session, and those of the working directory of one directory.
    fn follow(&mut self, session: &str, folder: &str) {
        // What was pushed before the first render is this session's too.
        if self.session.as_deref().is_some_and(|s| s != session) {
            // What is measured for every session is not of the old one.
            let mut values = std::mem::take(&mut self.readings.values);
            values.retain(|source, _| source.is_shared());
            self.readings = Readings {
                values,
                ..Readings::default()
            };
        }
        if self.folder.as_deref().is_some_and(|f| f != folder) {
            let values = &mut self.readings.values;
            values.retain(|source, _| !source.is_of_folder());
        }
        self.session = Some(session.to_owned());
        self.folder = Some(folder.to_owned());
    }

    /// The demanded metrics' values at `now`, those with nothing to report left out. `data` is the
    /// render's own copy of the payload: the pooled rate limits replace its `rate_limits`.
    pub fn collect<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        data: &mut Value,
        now: f64,
    ) -> Result<Values, String> {
        let sid = text(&data["session_id"]).to_owned();
        self.follow(&sid, session::folder(data));
        // Account-wide limits: the freshest reading any session of the same Claude account has seen
        // (see `ratelimits::sync_rate_limits`; the account comes from `account`). A brand-new chat
        // that has not called the API yet gets them too. GAMEBAR_RATELIMITS_SHARE=0 turns it off.
        data["rate_limits"] = ratelimits::plausible_rate_limits(&data["rate_limits"], now);
        let mut shared_rates = None;
        if env_get(host, "RATELIMITS_SHARE").as_deref() != Some("0") {
            // On a failure the session keeps its own.
            if let Ok((merged, rates)) =
                ratelimits::sync_rate_limits(host, &data["rate_limits"], &sid)
            {
                data["rate_limits"] = merged;
                shared_rates = Some(rates);
            }
        }
        let data: &Value = data;
        let transcript = text(&data["transcript_path"]);
        let st = tasks::load_state(host, &sid)?;
        let st = self.with_task_files(host, st, &sid, now);

        let mut values = session::build_values(host, data, now);
        values.extend(self.activity(host, &st, transcript, now)?);
        self.read_system(host, session::folder(data), now);
        for (source, slot) in &self.readings.values {
            let every = self.wants(*source);
            if let Some(read) = every.and_then(|every| slot.fresh(now, every)) {
                values.extend(read.clone());
            }
        }
        shared::link_branch(&mut values, &data["workspace"]["repo"]);
        let god_until = self.read_transcript(host, &sid, transcript, &mut values, now);
        // What a session starts with, until a request or an older answer tells the level.
        if let Some(level) = data["effort"]["start"].as_str() {
            let level = MetricValue::Enum(level.to_owned());
            values.entry("model.effort").or_insert(level);
        }
        let headroom = ratelimits::rate_health_value(host, data, shared_rates)?;
        put(
            &mut values,
            "limits.headroom",
            MetricValue::Percent,
            headroom,
        );
        self.read_family(host, &mut values, now);
        values.extend(reaction::reaction_values(&st, &values, god_until, now));
        values.retain(|key, _| self.every(key).is_some());
        Ok(values)
    }

    /// The folded state `st` with Claude Code's task files laid over it.
    fn with_task_files<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        st: Value,
        sid: &str,
        now: f64,
    ) -> Value {
        if self.due(Source::Tasks, &self.readings.tasks, now) {
            let dir = tasks::tasks_dir(host, sid);
            let read = tasks::read_disk_tasks(host, dir.as_deref()).ok();
            self.readings.tasks.record(now, read);
        }
        match self.readings.tasks.last() {
            Some(disk) => tasks::merge_disk_tasks(st, disk),
            None => st,
        }
    }

    fn activity<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        st: &Value,
        transcript: &str,
        now: f64,
    ) -> Result<Values, String> {
        if self.wants(Source::Subagents).is_none() {
            return activity::activity_values(st, now, |_| Ok(None));
        }
        // A subagent's record is read as soon as the subagent is there, and all of them again when
        // they are due.
        if self.due(Source::Subagents, &self.readings.subagents, now) {
            self.readings.subagents.record(now, Some(HashMap::new()));
        }
        let mut read = self.readings.subagents.value.as_mut().map(|(_, r)| r);
        activity::activity_values(st, now, |id| {
            if let Some(meta) = read.as_ref().and_then(|r| r.get(id)) {
                return Ok(meta.clone());
            }
            let meta = subagents::subagent_meta(host, transcript, id).unwrap_or_default();
            if let Some(read) = &mut read {
                read.insert(id.to_owned(), meta.clone());
            }
            Ok(meta)
        })
    }

    fn read_system<H: Host + ?Sized>(&mut self, host: &mut H, folder: &str, now: f64) {
        for source in [Source::Memory, Source::Disk, Source::Cpu, Source::Clock] {
            let Some(every) = self.wants(source) else {
                continue;
            };
            let slot = self.readings.values.entry(source).or_default();
            if slot.due(now, every) {
                slot.record(now, system::measure(host, source, folder, now));
            }
        }
    }

    /// Sets the advisor's model, and the effort until the session tells it with a request, and
    /// returns until when a consult flashes.
    fn read_transcript<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        sid: &str,
        transcript: &str,
        values: &mut Values,
        now: f64,
    ) -> f64 {
        let Some(every) = self.wants(Source::Transcript) else {
            return 0.0;
        };
        let slot = &mut self.readings.transcript;
        let first = slot.last().is_none();
        // What is found once the path is known counts as the first reading.
        if !transcript.is_empty() && slot.due(now, every) {
            let search = slot.last().is_none_or(|t| t.answer.is_none());
            let read = session::read_transcript(host, transcript, search).ok();
            let read = read.map(|read| match slot.last() {
                Some(before) => read.after(before),
                None => read,
            });
            slot.record(now, read);
        }
        if let Some(answer) = slot.fresh(now, every).and_then(|t| t.answer.clone()) {
            if let Some(model) = answer.advisor {
                values.insert("model.advisor", MetricValue::text(model));
            }
            if let Some(effort) = answer.effort {
                let effort = MetricValue::Enum(effort);
                values.entry("model.effort").or_insert(effort);
            }
        }
        let consulted = slot.last().and_then(|t| t.consulted.as_deref());
        session::god_flash(host, sid, consulted, first, now)
    }

    /// Sets the newest model of each tier, learned from the models this session runs.
    fn read_family<H: Host + ?Sized>(&mut self, host: &mut H, values: &mut Values, now: f64) {
        let Some(every) = self.wants(Source::Family) else {
            return;
        };
        let seen: Vec<String> = ["model.name", "model.advisor"]
            .into_iter()
            .filter_map(|key| values.get(key)?.as_text().map(str::to_owned))
            .collect();
        let r = &mut self.readings;
        if r.family.due(now, every) || r.family_seen != seen {
            let family = models::model_family(host, &seen);
            let items = family.into_iter().map(|m| Item {
                key: m.tier,
                fields: vec![("name", MetricValue::text(m.name))],
            });
            r.family.record(now, Some(items.collect()));
            r.family_seen = seen;
        }
        if let Some(items) = r.family.last() {
            values.insert("model.family", MetricValue::Items(items.clone()));
        }
    }
}
