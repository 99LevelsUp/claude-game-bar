//! The table `metrics`: `metrics.git.branch` placed in an element shows the metric and is kept
//! fresh by the bar; `metrics.git.branch.value` is what it is now, for a decision.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use mlua::{Function, Lua, Table, UserData, UserDataFields, Value};

use super::Shared;
use super::budget::position;
use super::element::number;
use crate::metrics::catalogue::{CATALOGUE, Metric, fields};
use crate::metrics::history::{Aggregate, History, LONGEST};
use crate::metrics::value::{Item, Kind, MetricValue, Values};

/// One metric in a script.
pub struct Handle {
    pub metric: &'static Metric,
    shared: Rc<Shared>,
}

impl UserData for Handle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("value", |lua, this| {
            let values = this.shared.context.borrow().values.clone();
            let value = values.get(this.metric.key);
            this.shared.note_read(this.metric, value);
            value.map_or(Ok(Value::Nil), |v| to_lua(lua, v))
        });
        fields.add_field_method_get("every", |_, this| {
            let asked = this.shared.every.borrow().get(this.metric.key).copied();
            Ok(asked.unwrap_or(this.metric.every.default))
        });
        fields.add_field_method_set("every", |_, this, seconds: f64| {
            let every = this.metric.every;
            if !seconds.is_finite() {
                return Err(mlua::Error::runtime("every takes a number of seconds"));
            }
            let seconds = seconds.clamp(every.min, every.max);
            this.shared
                .every
                .borrow_mut()
                .insert(this.metric.key, seconds);
            this.shared.is_demand_new.set(true);
            Ok(())
        });
    }
}

/// An item of a list metric, wherever in the list it is.
#[derive(Debug)]
pub struct Place {
    pub key: Rc<str>,
    /// Where it was last.
    pub at: Cell<usize>,
}

impl Place {
    pub fn new(key: &str, at: usize) -> Place {
        Place {
            key: key.into(),
            at: Cell::new(at),
        }
    }
}

/// One field of an item.
#[derive(Clone, Debug)]
pub struct Field {
    pub metric: &'static Metric,
    pub item: Rc<Place>,
    pub name: &'static str,
    pub kind: Kind,
}

impl Field {
    /// Its value; None when the item is gone or does not have it.
    pub fn value<'a>(&self, values: &'a Values) -> Option<&'a MetricValue> {
        let items = values.get(self.metric.key)?.as_items()?;
        let is_it = |item: &&Item| *item.key == *self.item.key;
        let there = items.get(self.item.at.get()).filter(is_it);
        there.or_else(|| items.iter().find(is_it))?.get(self.name)
    }
}

/// One field of an item in a script.
pub struct FieldHandle {
    pub field: Field,
    shared: Rc<Shared>,
}

impl UserData for FieldHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("value", |lua, this| {
            let values = this.shared.context.borrow().values.clone();
            let value = this.field.value(&values);
            this.shared.note_field(&this.field, value);
            value.map_or(Ok(Value::Nil), |v| to_lua(lua, v))
        });
    }
}

/// What a list's `item` function is given for the item at `place`: its key and its fields.
pub(super) fn item(
    lua: &Lua,
    shared: &Rc<Shared>,
    metric: &'static Metric,
    place: &Rc<Place>,
) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for (name, kind) in fields(metric.key) {
        let field = Field {
            metric,
            item: place.clone(),
            name,
            kind: *kind,
        };
        let shared = shared.clone();
        table.raw_set(*name, lua.create_userdata(FieldHandle { field, shared })?)?;
    }
    table.raw_set("key", &*place.key)?;
    let missing = format!("the items of {} have no field ", metric.key);
    close(lua, &table, "item", missing)?;
    Ok(table)
}

/// A value as a script reads it: a number, a text, or a table of them.
fn to_lua(lua: &Lua, value: &MetricValue) -> mlua::Result<Value> {
    let table = match value {
        MetricValue::Percent(n)
        | MetricValue::Count(n)
        | MetricValue::Money(n)
        | MetricValue::Duration(n)
        | MetricValue::Time(n) => return Ok(Value::Number(*n)),
        MetricValue::Text { text, .. } | MetricValue::Enum(text) => {
            return Ok(Value::String(lua.create_string(text)?));
        }
        MetricValue::Ratio { done, total } => {
            lua.create_table_from([("done", *done), ("total", *total)])?
        }
        MetricValue::Counts(counts) => lua.create_table_from(counts.iter().copied())?,
        MetricValue::Series(points) => lua.create_sequence_from(points.iter().copied())?,
        MetricValue::Items(items) => {
            let items = items.iter().map(|item| item_to_lua(lua, item));
            lua.create_sequence_from(items.collect::<mlua::Result<Vec<_>>>()?)?
        }
    };
    Ok(Value::Table(table))
}

fn item_to_lua(lua: &Lua, item: &Item) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for (name, value) in &item.fields {
        table.raw_set(*name, to_lua(lua, value)?)?;
    }
    table.raw_set("key", item.key.as_str())?;
    Ok(table)
}

/// Makes a name that is not in `table` an error that says it is `missing`, and the table, which is
/// one of `what`, read-only.
fn close(lua: &Lua, table: &Table, what: &str, missing: String) -> mlua::Result<()> {
    let missing = lua.create_function(move |lua, (_, name): (Value, Value)| {
        let name = name.to_string()?;
        let at = position(lua);
        Err::<(), _>(mlua::Error::runtime(format!("{at}{missing}{name}")))
    })?;
    let meta = lua.create_table_from([("__index", missing)])?;
    meta.raw_set("__metatable", what)?;
    table.set_metatable(Some(meta))?;
    table.set_readonly(true);
    Ok(())
}

impl UserData for History {}

/// `history(metric, seconds, aggregate)`: what the metric was, for a graph or as one value.
pub(super) fn history(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Function> {
    let read = |metric: &Value, span: &Value, aggregate: Option<String>| {
        let handle = metric
            .as_userdata()
            .and_then(|data| data.borrow::<Handle>().ok());
        let metric = handle.ok_or("a history is one of a metric")?.metric;
        if !metric.kind.is_amount() {
            return Err(format!("{} is not a number", metric.key));
        }
        let span = number(span).filter(|n| n.fract() == 0.0 && (1.0..=LONGEST as f64).contains(n));
        let aggregate = match aggregate {
            None => Aggregate::of(metric.kind),
            Some(name) => Aggregate::named(&name)
                .ok_or_else(|| format!("a history is a sum, avg, max or last, not {name:?}"))?,
        };
        Ok(History {
            metric,
            span: span.ok_or_else(|| {
                format!("a history has a whole number of seconds from 1 to {LONGEST}")
            })? as usize,
            aggregate,
        })
    };
    let shared = shared.clone();
    lua.create_function(
        move |lua, (metric, span, aggregate): (Value, Value, Option<String>)| {
            let history = read(&metric, &span, aggregate)
                .map_err(|e: String| mlua::Error::runtime(format!("{}{e}", position(lua))))?;
            let mut context = shared.context.borrow_mut();
            let values = context.values.clone();
            Rc::make_mut(&mut context.histories).ask(&history, &values);
            lua.create_userdata(history)
        },
    )
}

/// The table `metrics`.
pub(super) fn table(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Table> {
    let mut groups: BTreeMap<&str, Table> = BTreeMap::new();
    let all = lua.create_table()?;
    for metric in CATALOGUE {
        let (group, name) = metric.key.split_once('.').expect("group.name");
        if !groups.contains_key(group) {
            groups.insert(group, lua.create_table()?);
        }
        let handle = lua.create_userdata(Handle {
            metric,
            shared: shared.clone(),
        })?;
        groups[group].raw_set(name, handle)?;
    }
    for (group, table) in groups {
        close(
            lua,
            &table,
            "metrics",
            format!("there is no metric {group}."),
        )?;
        all.raw_set(group, table)?;
    }
    close(lua, &all, "metrics", "there is no metric ".into())?;
    Ok(all)
}
