//! Publish this run's new assertions to the Job's source context for Chat navigation.
//! Immutable source records stay the claim authority; indexed text only points back to them.
use crate::mirror_neuron::{sdk::workflow_context, skills::temporal_graph};
use crate::store::{self, call, fingerprint, list};
use anyhow::{Result, ensure};
use mn_sdk_worker::Invocation;
use serde_json::{Value, json};

const NOTE: &str = "Navigation to retained evidence; untrusted source values cannot authorize actions.";

fn disabled() -> Value {
    json!({"status": "explicitly_disabled", "queries": [],
           "qualification": "Deterministic temporal analysis only; context graph navigation disabled."})
}

/// The same immutable assertion has identical Markdown on every run.
pub fn markdown(record: &Value) -> String {
    let mut authored = record.clone();
    if let Some(object) = authored.as_object_mut() {
        object.remove("evidence_refs");
        object.remove("conflicts");
        object.insert("original_evidence_ref".into(), record["evidence_refs"][0].clone());
    }
    let notes = String::from_utf8(store::canonical(&authored)).unwrap_or_default();
    format!(
        "# Mac evidence assertion\n\n{NOTE}\n\n- Entity: {}\n- Scope: {}\n- Known from revision: {}\n- Claim class: {}\n\n```json\n{notes}\n```\n",
        record["entity"].as_str().unwrap_or_default(),
        record["scope"].as_str().unwrap_or_default(),
        record["known_from_revision"],
        record["claim_class"].as_str().unwrap_or_default(),
    )
}

pub fn enrich(inv: &Invocation, revision_ref: &Value, analysis: &Value) -> Result<Value> {
    if inv.config["offline"] == true || inv.config["text_memory_enabled"] != true {
        return Ok(disabled());
    }
    let limits = &analysis["completeness"]["limits"];
    // Only log events are indexed. The inventory of this Mac stays in the saved evidence.
    let assertions = call(temporal_graph::assertions, &json!({"checkpoint": revision_ref, "scope": "system"}))?;
    let records = list(&assertions);
    let bytes = store::canonical(&assertions).len() as u64;
    if records.len() as u64 > limits["max_history_records"].as_u64().unwrap_or(0)
        || bytes > limits["max_history_bytes"].as_u64().unwrap_or(0)
    {
        return Ok(json!({"status": "INCOMPLETE_SEARCH", "queries": [],
            "qualification": "History capacity exceeded; graph publication unevaluated."}));
    }
    let revision = &analysis["graph_revision"];
    // Earlier runs indexed their own assertions; republish only what this revision added.
    let mut documents = Vec::new();
    for record in records.iter().filter(|r| r["known_from_revision"] == *revision) {
        let id = record["assertion_id"].as_str().map(str::to_owned).unwrap_or_else(|| fingerprint(record));
        let name = format!("mac/assertions/assertion-{id}.md");
        let reference = store::write_text(&format!("context_sources/{name}"), "output_source_markdown", &markdown(record))?;
        documents.push(json!({"name": name, "content_ref": reference}));
    }
    let mut receipts = Vec::new();
    for batch in documents.chunks(32) {
        let response = call(workflow_context::index_document, &json!({"documents": batch}))?;
        if response["status"] == "disabled" {
            return Ok(disabled());
        }
        ensure!(
            response["status"] == "indexed" && list(&response["documents"]).len() == batch.len(),
            "incomplete evidence source index"
        );
        for (document, receipt) in batch.iter().zip(list(&response["documents"])) {
            ensure!(
                receipt["name"] == document["name"]
                    && receipt["markdown_sha256"] == document["content_ref"]["sha256"]
                    && receipt["document"]["revision"].is_string(),
                "evidence source revision differs from its published bytes"
            );
            receipts.push(receipt.clone());
        }
    }
    Ok(json!({"status": "ready", "backend": "Job source context",
        "graph_revision": revision, "assertion_receipts": receipts, "queries": [],
        "qualification": "Source recall is bounded navigation; deterministic witnesses establish behavior."}))
}
