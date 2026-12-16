//! Structured model calls: one schema-bound request, checked by the caller's
//! validator, with one retry that shows the model its validation error.
use crate::mirror_neuron::run::model;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

pub fn generate(
    system: &str,
    input: &Value,
    schema: &Value,
    validate: impl Fn(&Value) -> Result<()>,
) -> Result<Value> {
    let first = ask(system, input, schema)?;
    let error = match validate(&first) {
        Ok(()) => return Ok(first),
        Err(e) => e,
    };
    let retry = json!({"request": input, "previous_answer": first,
        "validation_error": format!("{error:#}"), "instruction": "Answer again, fixing the validation error."});
    let second = ask(system, &retry, schema)?;
    validate(&second).map_err(|e| anyhow!("the model's answer failed validation twice: {e:#}"))?;
    Ok(second)
}

fn ask(system: &str, input: &Value, schema: &Value) -> Result<Value> {
    let answer = model::generate_json(system, &input.to_string(), &schema.to_string())
        .map_err(|e| anyhow!("model request failed: {e}"))?;
    Ok(serde_json::from_str(&answer)?)
}

/// A string field, trimmed and bounded, or an error naming the field.
pub fn text(value: &Value, field: &str, max: usize) -> Result<String> {
    let s = value[field]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("missing {field}"))?;
    anyhow::ensure!(s.chars().count() <= max, "{field} is longer than {max} characters");
    Ok(s.to_owned())
}
