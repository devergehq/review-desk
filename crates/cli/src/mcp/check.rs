//! Whether a call fits the tool's own list of arguments, asked before anything is done.
//!
//! The definitions that a session is shown are what is checked, so there is one list and not
//! two. A session that was open during an update still calls a tool as the version before
//! described it, so a refusal says what the tool takes now.

use serde_json::{Map, Value};

use super::tools;

/// The arguments with every null taken out, which counts as left out. Or why they do not fit.
pub(super) fn fitting(name: &str, given: &Value) -> Result<Value, String> {
    let all = tools::all();
    let Some(tool) = all.iter().find(|tool| tool["name"] == name) else {
        let names: Vec<_> = all
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        return Err(format!(
            "There is no tool `{name}`. Nothing was done. The tools are now {}.",
            names.join(", ")
        ));
    };

    let given = match given {
        Value::Null => Value::Object(Map::new()),
        given => without_nulls(given),
    };
    let takes = &tool["inputSchema"];
    let mut wrong = Vec::new();
    look(takes, &given, "", &mut wrong);
    if wrong.is_empty() {
        return Ok(given);
    }
    wrong.truncate(10);
    Err(format!(
        "{}. Nothing was done. `{name}` now takes {}.",
        wrong.join(". "),
        described(takes)
    ))
}

fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.clone(), without_nulls(value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(items) => items.iter().map(without_nulls).collect(),
        other => other.clone(),
    }
}

/// Everything about `value` that `takes` does not allow, each with the place it is at.
fn look(takes: &Value, value: &Value, at: &str, wrong: &mut Vec<String>) {
    let here = if at.is_empty() { "the arguments" } else { at };
    let kind = takes["type"].as_str().unwrap_or_default();
    let fits = match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.as_i64().is_some(),
        "boolean" => value.is_boolean(),
        _ => false,
    };
    if !fits {
        wrong.push(format!("`{here}` must be of type {kind}"));
        return;
    }

    if let Some(allowed) = takes["enum"].as_array() {
        if !allowed.contains(value) {
            let allowed: Vec<_> = allowed.iter().filter_map(Value::as_str).collect();
            wrong.push(format!("`{here}` must be one of {}", allowed.join(", ")));
        }
    }
    for (n, item) in value.as_array().into_iter().flatten().enumerate() {
        look(&takes["items"], item, &format!("{at}[{n}]"), wrong);
    }
    let Some(fields) = value.as_object() else {
        return;
    };
    let place = |name: &str| {
        if at.is_empty() {
            name.to_string()
        } else {
            format!("{at}.{name}")
        }
    };
    for (name, value) in fields {
        match takes["properties"].get(name) {
            Some(takes) => look(takes, value, &place(name), wrong),
            None => wrong.push(format!("`{}` is not an argument of this tool", place(name))),
        }
    }
    for name in needed(takes).filter(|name| !fields.contains_key(*name)) {
        wrong.push(format!("`{}` is needed", place(name)));
    }
}

fn needed(takes: &Value) -> impl Iterator<Item = &str> {
    takes["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// ``review` (integer, needed), `add` (array)``
fn described(takes: &Value) -> String {
    takes["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, one)| {
            let kind = one["type"].as_str().unwrap_or_default();
            let needed = if needed(takes).any(|needed| needed == name) {
                ", needed"
            } else {
                ""
            };
            format!("`{name}` ({kind}{needed})")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
