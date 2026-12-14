//! Intake workers for a staged startup packet.
#[path = "../../../payloads/domain/src/intake.rs"]
mod intake;
use anyhow::{Context, Result, ensure};
use mn_sdk_worker::{Invocation, wit};
use serde_json::{Value, json};
use std::{fs, path::Path, process::ExitCode};
wit_bindgen::generate!({world:"intake-worker",generate_all});
use mirror_neuron::{run::artifacts, sdk::step_result};

fn commit(path: &str, kind: &str, value: &Value) -> Result<Value> {
    wit::commit_json(path, kind, value, artifacts::commit_json)
}
#[path = "../../../payloads/domain/src/screening/reviews.rs"]
mod reviews;
#[path = "../../../payloads/domain/src/screening/services.rs"]
mod services;
use existing as optional;
use services::{call, decode, list};
fn digest(value: &Value) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(value.to_string()))
}
fn read_ref(r: &Value, kind: &str, path: Option<&str>) -> Result<Value> {
    wit::read_json(r, kind, path, artifacts::read)
}
fn prior(input: &Value, role: &str) -> Result<Value> {
    let reference = wit::import_result(&input["previous"], artifacts::import_block)?;
    let packet = read_ref(&reference, "block_result", None)?;
    let state = read_ref(
        &packet["state"],
        "block_checkpoint",
        Some(&format!("vc/intake/{role}.json")),
    )?;
    ensure!(
        state["stage"] == role,
        "previous snapshot came from a different role"
    );
    Ok(state)
}
fn existing(path: &str) -> Result<Option<Value>> {
    match artifacts::read(path, None) {
        Ok(data) => Ok(Some(serde_json::from_str(&data)?)),
        Err(e) if e == "artifact_missing" => Ok(None),
        Err(e) => Err(anyhow::Error::msg(e)),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("VC worker failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
fn run() -> Result<()> {
    let job = Path::new("/job");
    let invocation = Invocation::load(job)?;
    let operation = invocation.operation()?;
    let role = match operation {
        "startup-folder-watcher" => "startup_folder_watcher",
        "company-packet-grouper" => "company_packet_grouper",
        _ => anyhow::bail!("unknown intake operation"),
    };
    let input = invocation.step_input();
    let (mut state, mut outputs, views) = match role {
        "startup_folder_watcher" => intake::watch(&invocation, job)?,
        "company_packet_grouper" => intake::group(prior(input, "startup_folder_watcher")?)?,
        _ => anyhow::bail!("unknown intake role"),
    };
    state["stage"] = role.into();
    reviews::review(&mut state, role, &invocation)?;
    for (name, value) in views {
        commit(&format!("workflow_state/{name}"), "workflow_state", &value)?;
    }
    let reference = commit(
        &format!("vc/intake/{role}.json"),
        "block_checkpoint",
        &state,
    )?;
    outputs["state"] = reference;
    let result = commit(&format!("wit/{role}/result.json"), "block_result", &outputs)?;
    let mut envelope = wit::completed(&result, step_result::completed)?;
    envelope.artifacts.push(result);
    let encoded = serde_json::to_string(&envelope)?;
    fs::write(job.join("output.json"), encoded.as_bytes()).context("publishing worker output")?;
    println!("{encoded}");
    Ok(())
}
