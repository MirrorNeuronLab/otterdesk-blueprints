//! Commit the captured batch to the Job's temporal history and pin this run's knowledge cutoff.
use crate::mirror_neuron::{run::artifacts, skills::temporal_graph};
use crate::store::{self, call};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

const REVISION: &str = "graph_revision.json";

pub fn reconcile(captured: &Value) -> Result<Value> {
    store::beacon(1, "Reconciling temporal security history");
    let batch = &captured["scan_batch"];
    ensure!(
        batch["kind"] == "mac_security_scans"
            && batch["path"] == "scan_batch.json"
            && batch["version"] == "mn.committed_json/v1"
            && batch["type"] == "artifact_ref",
        "Expected the captured scan batch"
    );
    let count = captured["scan_count"]
        .as_u64()
        .filter(|n| *n > 0)
        .context("Expected a nonempty scan batch")?;
    let mut receipts = Vec::new();
    let mut epoch = Value::Null;
    let mut revision = 0;
    for index in 0..count {
        let result = call(
            temporal_graph::ingest_scan,
            &json!({"batch": batch, "index": index, "max_bytes": 8388608}),
        )?;
        ensure!(
            result["scan_count"].as_u64() == Some(count)
                && result["host_epoch_id"].is_string()
                && (index == 0 || result["host_epoch_id"] == epoch),
            "Scan batch identity changed"
        );
        epoch = result["host_epoch_id"].clone();
        let receipt = &result["receipt"];
        let number = receipt["revision"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("Invalid ledger revision")?;
        revision = revision.max(number);
        receipts.push(receipt.clone());
    }
    let pinned = json!({"scan_batch": batch, "host_epoch_id": epoch, "revision": revision, "receipts": receipts});
    let reference = match store::commit(REVISION, "mac_security_revision", &pinned) {
        Ok(reference) => reference,
        Err(error) if error.to_string() == "artifact_conflict" => {
            // A duplicate ingestion returns a different receipt. A later attempt
            // cannot advance this run's knowledge cutoff, including when two
            // retries raced the first write.
            let original: Value = serde_json::from_str(
                &artifacts::read(REVISION, None).map_err(anyhow::Error::msg)?,
            )?;
            let earlier = store::list(&original["receipts"]);
            if original["scan_batch"] != *batch
                || original["host_epoch_id"] != epoch
                || original["revision"] != revision
                || earlier.len() != receipts.len()
                || earlier.iter().zip(&receipts).any(|(a, b)| a["revision"] != b["revision"])
            {
                bail!("Pinned graph revision belongs to different evidence");
            }
            store::commit(REVISION, "mac_security_revision", &original)?
        }
        Err(error) => return Err(error),
    };
    Ok(json!({"graph_revision": revision, "revision_artifact": reference}))
}

/// Read the pinned revision and the scan batch it names.
pub fn pinned(reference: &Value) -> Result<(Value, Vec<Value>)> {
    let pinned = store::read(reference, "mac_security_revision", Some(REVISION))?;
    let scans = store::read(&pinned["scan_batch"], "mac_security_scans", Some("scan_batch.json"))?;
    let scans = store::list(&scans).to_vec();
    ensure!(
        !scans.is_empty() && store::list(&pinned["receipts"]).len() == scans.len(),
        "pinned revision does not cover its scan batch"
    );
    Ok((pinned, scans))
}
