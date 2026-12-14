//! Run artifacts, block handoffs and the canonical fingerprint shared with the temporal-graph skill.
use crate::mirror_neuron::run::artifacts;
use anyhow::{Context, Result, ensure};
use mn_sdk_worker::{Invocation, StepResult, wit};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;

pub type Call = fn(&str) -> std::result::Result<String, String>;

/// Invoke a JSON-in, JSON-out WIT operation.
pub fn call(f: Call, args: &Value) -> Result<Value> {
    let response = f(&args.to_string()).map_err(anyhow::Error::msg)?;
    Ok(serde_json::from_str(&response)?)
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// SHA-256 of Python's `json.dumps(sort_keys=True, ensure_ascii=False, separators=(",", ":"))`,
/// so identifiers match `mn_temporal_graph_skill.fingerprint`.
pub fn fingerprint(value: &Value) -> String {
    hash(&canonical(value))
}

/// Sorted keys, compact separators and unescaped non-ASCII text.
pub fn canonical(value: &Value) -> Vec<u8> {
    fn write(value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort_unstable();
                out.push(b'{');
                for (i, key) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    serde_json::to_writer(&mut *out, key).expect("in-memory write");
                    out.push(b':');
                    write(&map[key], out);
                }
                out.push(b'}');
            }
            Value::Array(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    write(item, out);
                }
                out.push(b']');
            }
            other => serde_json::to_writer(&mut *out, other).expect("in-memory write"),
        }
    }
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

pub fn commit(path: &str, kind: &str, value: &Value) -> Result<Value> {
    wit::commit_json(path, kind, value, artifacts::commit_json)
}

pub fn read(reference: &Value, kind: &str, path: Option<&str>) -> Result<Value> {
    wit::read_json(reference, kind, path, artifacts::read)
}

pub fn optional(path: &str) -> Result<Option<Value>> {
    match artifacts::read(path, None) {
        Ok(data) => Ok(Some(serde_json::from_str(&data)?)),
        Err(e) if e == "artifact_missing" => Ok(None),
        Err(e) => Err(anyhow::Error::msg(e)),
    }
}

/// Commit text such as Markdown or HTML and check the receipt.
pub fn write_text(path: &str, kind: &str, contents: &str) -> Result<Value> {
    let receipt = artifacts::commit(path, kind, contents).map_err(anyhow::Error::msg)?;
    let reference: Value = serde_json::from_str(&receipt)?;
    ensure!(
        reference["path"] == path && reference["sha256"] == hash(contents.as_bytes()),
        "published file digest changed"
    );
    Ok(reference)
}

/// Read the upstream step's block result, including a handoff from another executor.
pub fn upstream(inv: &Invocation) -> Result<Value> {
    let previous = inv
        .step_input()
        .get("previous")
        .context("missing upstream step result")?;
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

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
