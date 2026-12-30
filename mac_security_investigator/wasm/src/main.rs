//! WASI command for every step of the Mac security investigator.
//! Mac inspection, log access, Job history and report rendering cross pinned WIT skill imports.
mod assess;
mod capture;
mod changes;
mod context;
mod history;
mod posture;
mod report;
mod risks;
mod settings;
mod signals;
mod store;

use anyhow::{Context, Result, bail, ensure};
use mn_sdk_worker::Invocation;
use serde_json::{Value, json};
use std::{path::Path, process::ExitCode, sync::OnceLock};

wit_bindgen::generate!({path: "wit", world: "mac-worker", generate_all});

/// Fixed investigation budgets; the output folder is the only operator setting.
pub fn policy() -> &'static Value {
    static POLICY: OnceLock<Value> = OnceLock::new();
    POLICY.get_or_init(|| {
        json!({"max_records": 20000, "max_scan_bytes": 8388608,
            "max_candidates": 256,
            "max_hops": 4, "max_nodes": 128, "max_edges": 128,
            "max_history_records": 100000, "max_history_bytes": 134217728,
            "max_witness_records": 256, "max_log_bytes": 4194304,
            "max_log_records": 2000, "observation_seconds": 120, "max_log_evidence_per_issue": 8})
    })
}

fn investigate(inv: &Invocation, reconciled: &Value) -> Result<Value> {
    store::beacon(1, "Assessing Mac security evidence");
    let revision_ref = &reconciled["revision_artifact"];
    let (pinned, scans) = history::pinned(revision_ref)?;
    let current = scans.last().context("missing current scan")?;
    let Some(live) = store::list(&current["sources"]).iter().find(|s| s["collection_mode"] == "live") else {
        bail!("Expected a scan with a live log observation");
    };
    let revision = &store::list(&pinned["receipts"]).last().context("missing receipt")?["revision"];
    let mut analysis = assess::assess_observation(current, live, revision, policy());
    let previous = changes::previous(&current["host_epoch_id"])?;
    assess::add_posture(&mut analysis, current, revision, &previous)?;
    let baseline = changes::baseline(&posture::Posture::new(current, revision), &current["host_epoch_id"],
        current["acquisition"]["latest"].as_str().context("missing scan time")?, &previous)?;
    let reference = store::commit("analysis.json", "mac_security_analysis", &analysis)?;
    let graph = context::enrich(inv, revision_ref, &analysis)?;
    store::commit("context_graph.json", "mac_security_context_graph", &graph)?;
    Ok(json!({
        "case_count": store::list(&analysis["cases"]).len(),
        "analysis": reference,
        "baseline": baseline,
        "revision_artifact": revision_ref,
    }))
}

fn run() -> Result<()> {
    let inv = Invocation::load(Path::new("/job"))?;
    let operation = inv.operation()?.to_owned();
    let (role, value) = match operation.as_str() {
        "capture-evidence" => ("capture", capture::capture(&inv)?),
        "reconcile" => ("reconcile", history::reconcile(&store::upstream(&inv)?)?),
        "investigate" => ("investigate", investigate(&inv, &store::upstream(&inv)?)?),
        "publish-review" => ("publish", report::publish(&store::upstream(&inv)?)?),
        _ => bail!("unknown Mac security operation"),
    };
    ensure!(value.is_object(), "step value must be an object");
    store::finish(role, &value)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Mac security worker failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
