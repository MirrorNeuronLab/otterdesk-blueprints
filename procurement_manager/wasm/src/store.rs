//! Run artifacts, block handoffs and host calls.
use crate::mirror_neuron::run::artifacts;
use crate::py;
use anyhow::{Context, Result, ensure};
use mn_sdk_worker::{Invocation, StepResult, wit};
use serde_json::{Value, json};
use std::fs;

pub type Call = fn(&str) -> std::result::Result<String, String>;

/// Invoke a JSON-in, JSON-out WIT operation.
pub fn call(f: Call, args: &Value) -> Result<Value> {
    let response = f(&args.to_string()).map_err(anyhow::Error::msg)?;
    Ok(serde_json::from_str(&response)?)
}

pub fn hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub fn commit(path: &str, kind: &str, value: &Value) -> Result<Value> {
    wit::commit_json(path, kind, value, artifacts::commit_json)
}

pub fn read(reference: &Value, kind: &str, path: Option<&str>) -> Result<Value> {
    wit::read_json(reference, kind, path, artifacts::read).map(crate::py::sorted_keys)
}

pub fn optional(path: &str) -> Result<Option<Value>> {
    match artifacts::read(path, None) {
        Ok(data) => Ok(Some(crate::py::sorted_keys(serde_json::from_str(&data)?))),
        Err(e) if e == "artifact_missing" => Ok(None),
        Err(e) => Err(anyhow::Error::msg(e)),
    }
}

/// Commit published text (Markdown, HTML or Python-formatted JSON) and check the receipt.
pub fn write_text(path: &str, kind: &str, contents: &str) -> Result<Value> {
    let receipt = artifacts::commit(path, kind, contents).map_err(anyhow::Error::msg)?;
    let reference: Value = serde_json::from_str(&receipt)?;
    ensure!(
        reference["path"] == path && reference["sha256"] == py::sha256(contents),
        "published file digest changed"
    );
    Ok(reference)
}

/// Read one mapped upstream step result, including a handoff from another executor.
pub fn upstream(inv: &Invocation, field: &str) -> Result<Value> {
    let previous = inv
        .step_input()
        .get(field)
        .with_context(|| format!("missing upstream {field}"))?;
    let reference = wit::import_result(previous, artifacts::import_block)?;
    read(&reference, "block_result", None)
}

pub fn beacon(sequence: u64, message: &str) {
    println!(
        "__MN_AGENT_BEACON__{}",
        json!({"progress_sequence": sequence, "message": message})
    );
}

/// Seal a step's value as its block result and publish the worker output.
pub fn finish(role: &str, value: &Value) -> Result<()> {
    let reference = commit(&format!("wit/{role}/result.json"), "block_result", value)?;
    let mut result = StepResult::completed(json!({"result": reference.clone()}))?;
    result.artifacts.push(reference);
    let encoded = serde_json::to_string(&result)?;
    fs::write("/job/output.json", &encoded).context("publishing worker output")?;
    println!("{encoded}");
    Ok(())
}
