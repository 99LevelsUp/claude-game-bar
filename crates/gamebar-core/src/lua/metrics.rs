//! The table `metrics`: `metrics.git.branch` placed in an element shows the metric and is kept
//! fresh by the bar; `metrics.git.branch.value` is what it is now, for a decision.

use std::collections::BTreeMap;
use std::rc::Rc;

use mlua::{Function, Lua, Table, UserData, UserDataFields, Value};

use super::Shared;
use super::budget::position;
use super::element::number;
use crate::metrics::catalogue::{CATALOGUE, Metric};
use crate::metrics::history::{Aggregate, History, LONGEST};
use crate::metrics::value::{Item, MetricValue};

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

/// Makes a name that is not in `table` an error that says so, and the table read-only.
fn close(lua: &Lua, table: &Table, prefix: String) -> mlua::Result<()> {
    let missing = lua.create_function(move |lua, (_, name): (Value, Value)| {
        let name = name.to_string()?;
        let at = position(lua);
        Err::<(), _>(mlua::Error::runtime(format!(
            "{at}there is no metric {prefix}{name}"
        )))
    })?;
    let meta = lua.create_table_from([("__index", missing)])?;
    meta.raw_set("__metatable", "metrics")?;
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
        close(lua, &table, format!("{group}."))?;
        all.raw_set(group, table)?;
    }
    close(lua, &all, String::new())?;
    Ok(all)
}
