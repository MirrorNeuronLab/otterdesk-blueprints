//! WASI commands for the VC screening workflow. Runtime services cross typed WIT imports.
#[cfg(feature = "documents")]
mod documents;
#[cfg(any(feature = "documents", feature = "reconciliation"))]
mod evidence;
#[cfg(feature = "reconciliation")]
mod facts;
#[cfg(feature = "reconciliation")]
mod reconcile;
#[cfg(feature = "reports")]
mod reports;
#[cfg(feature = "research")]
mod research;
mod reviews;
#[cfg(feature = "scoring")]
mod scoring;
mod store;

use anyhow::{Context, Result, ensure};
use mn_sdk_worker::{Invocation, wit};
use serde_json::{Value, json};
use std::{fs, path::Path, process::ExitCode, sync::OnceLock};

#[cfg(feature = "documents")]
wit_bindgen::generate!({world: "documents-worker", generate_all});
#[cfg(feature = "research")]
wit_bindgen::generate!({world: "research-worker", generate_all});
#[cfg(feature = "reconciliation")]
wit_bindgen::generate!({world: "reconciliation-worker", generate_all});
#[cfg(feature = "scoring")]
wit_bindgen::generate!({world: "scoring-worker", generate_all});
#[cfg(feature = "reports")]
wit_bindgen::generate!({world: "reports-worker", generate_all});

use mirror_neuron::{run::artifacts, sdk::step_result};
pub(crate) use services::{call, decode, list};
#[cfg(any(feature = "research", feature = "scoring"))]
use store::packet;
#[cfg(any(feature = "documents", feature = "research", feature = "reports"))]
use store::snapshot;
use store::{commit, digest, optional};
mod services;
fn policy() -> &'static Value {
    static POLICY: OnceLock<Value> = OnceLock::new();
    POLICY.get_or_init(|| {
        serde_json::from_str(include_str!("screening-policy.json")).expect("valid screening policy")
    })
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn slug(s: &str) -> String {
    let parts = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>();
    if parts.is_empty() {
        "item".into()
    } else {
        parts.join("-").to_ascii_lowercase()
    }
}
#[cfg(feature = "reconciliation")]
fn active(state: &Value) -> impl Iterator<Item = &Value> {
    list(&state["queue"])
        .iter()
        .filter(|item| item["status"] != "unchanged_skipped")
}
fn beacon(message: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQUENCE: AtomicUsize = AtomicUsize::new(1);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    println!(
        "__MN_AGENT_BEACON__{}",
        json!({"progress_sequence":sequence,"message":message})
    );
}
#[cfg(any(feature = "documents", feature = "reconciliation", feature = "reports"))]
fn progress_updates() -> impl FnMut(&str) {
    use std::time::{Duration, Instant};
    let mut last = Instant::now();
    move |message| {
        if last.elapsed() >= Duration::from_secs(10) {
            beacon(message);
            last = Instant::now();
        }
    }
}
fn execute(inv: &Invocation, role: &str) -> Result<Value> {
    let input = inv.step_input();
    let upstream = input
        .get("result")
        .or_else(|| input.get("previous"))
        .context("missing upstream result")?;
    let receipt_path = format!("vc/operations/{role}.json");
    let input_hash = digest(&json!([upstream, input.get("wasm_scores"), inv.config]));
    if let Some(receipt) = optional(&receipt_path)? {
        ensure!(
            receipt["input_sha256"] == input_hash,
            "prior VC stage inputs changed"
        );
        store::read(
            &receipt["result"],
            "block_result",
            Some(&format!("wit/{role}/result.json")),
        )?;
        return Ok(receipt["result"].clone());
    }
    beacon(&role.replace('_', " "));
    let (mut state, mut output) = match role {
        #[cfg(feature = "documents")]
        "document_evidence_extractor" => {
            documents::extract(snapshot(upstream, "company_packet_grouper")?, inv)?
        }
        #[cfg(feature = "documents")]
        "claim_normalizer" => {
            documents::normalize(snapshot(upstream, "document_evidence_extractor")?, inv)?
        }
        #[cfg(feature = "research")]
        "research_planner" => research::plan(snapshot(upstream, "claim_normalizer")?, inv)?,
        #[cfg(feature = "reconciliation")]
        "research_reconciler" => reconcile::reconcile(upstream, inv)?,
        #[cfg(feature = "scoring")]
        "score_consistency_auditor" => scoring::audit(upstream, inv)?,
        #[cfg(feature = "reports")]
        "company_report_writer" => {
            reports::companies(snapshot(upstream, "score_consistency_auditor")?)?
        }
        #[cfg(feature = "reports")]
        "batch_index_writer" => {
            reports::prepare(snapshot(upstream, "company_report_writer")?, inv)?
        }
        #[cfg(feature = "scoring")]
        _ if policy()["scorers"].get(role).is_some() => {
            scoring::branch(upstream, &input["wasm_scores"], role)?
        }
        #[cfg(feature = "research")]
        _ if list(&policy()["researchers"]).iter().any(|r| r == role) => {
            research::collect(upstream, role, inv)?
        }
        _ => anyhow::bail!("unknown VC screening role {role}"),
    };
    state["stage"] = role.into();
    reviews::review(&mut state, role, inv)?;
    #[cfg(feature = "reports")]
    if role == "batch_index_writer" {
        output = reports::publish(&mut state, inv)?;
    }
    let reference = commit(
        &format!("vc/intake/{role}.json"),
        "block_checkpoint",
        &state,
    )?;
    if role == "research_reconciler" {
        output["valuation_inputs"] = commit(
            "vc/valuation/inputs.json",
            "vc_valuation_inputs",
            &json!({"base":reference,"fact_tables":state["fact_tables"]}),
        )?;
    }
    output["state"] = reference;
    let result = commit(&format!("wit/{role}/result.json"), "block_result", &output)?;
    commit(
        &receipt_path,
        "vc_stage_receipt",
        &json!({"input_sha256":input_hash,"result":result}),
    )?;
    Ok(result)
}
fn run() -> Result<()> {
    let inv = Invocation::load(Path::new("/job"))?;
    let role = inv.operation()?.replace('-', "_");
    let reference = execute(&inv, &role)?;
    let mut result = wit::completed(&reference, step_result::completed)?;
    result.artifacts.push(reference);
    let encoded = serde_json::to_string(&result)?;
    fs::write("/job/output.json", &encoded)?;
    println!("{encoded}");
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("VC screening failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
