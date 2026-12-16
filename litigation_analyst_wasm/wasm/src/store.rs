//! Run artifacts, step results, upstream handoffs and JSON WIT calls.
use crate::mirror_neuron::{run::artifacts, skills::comparison_evidence};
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

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

pub fn commit(path: &str, kind: &str, value: &Value) -> Result<Value> {
    wit::commit_json(path, kind, value, artifacts::commit_json)
}

pub fn read(reference: &Value, kind: &str) -> Result<Value> {
    wit::read_json(reference, kind, None, artifacts::read)
}

/// A run artifact by path, if a step of this run committed it.
pub fn optional(path: &str) -> Result<Option<Value>> {
    match artifacts::read(path, None) {
        Ok(data) => Ok(Some(serde_json::from_str(&data)?)),
        Err(e) if e == "artifact_missing" => Ok(None),
        Err(e) => Err(anyhow::Error::msg(e)),
    }
}

/// Commit published text and check the receipt's digest.
pub fn write_text(path: &str, kind: &str, contents: &str) -> Result<Value> {
    let receipt = artifacts::commit(path, kind, contents).map_err(anyhow::Error::msg)?;
    let reference: Value = serde_json::from_str(&receipt)?;
    ensure!(reference["path"] == path, "published file path changed");
    let digest = reference["sha256"].as_str().context("missing published file digest")?;
    comparison_evidence::verify_file(contents.as_bytes(), digest)
        .map_err(anyhow::Error::msg)
        .context("published file digest changed")?;
    Ok(reference)
}

/// Read one mapped upstream step result, including a handoff from another executor.
pub fn upstream(inv: &Invocation, field: &str) -> Result<Value> {
    let previous = inv
        .step_input()
        .get(field)
        .filter(|value| !value.is_null())
        .with_context(|| format!("missing upstream {field}"))?;
    let reference = wit::import_result(previous, artifacts::import_block)?;
    read(&reference, "block_result")
}

pub fn beacon(sequence: u64, message: &str) {
    println!(
        "__MN_AGENT_BEACON__{}",
        json!({"progress_sequence": sequence, "message": message})
    );
}

fn publish(result: StepResult) -> Result<()> {
    let encoded = serde_json::to_string(&result)?;
    fs::write("/job/output.json", &encoded).context("publishing worker output")?;
    println!("{encoded}");
    Ok(())
}

/// Seal a main step's value as its block result.
pub fn finish(role: &str, value: &Value) -> Result<()> {
    let reference = commit(&format!("wit/{role}/result.json"), "block_result", value)?;
    let mut result = StepResult::completed(json!({"result": reference.clone()}))?;
    result.artifacts.push(reference);
    publish(result)
}

/// A child-round task or planner: Core reads `result` or `child_plan` inline.
pub fn finish_inline(outputs: Value) -> Result<()> {
    publish(StepResult::completed(outputs)?)
}
