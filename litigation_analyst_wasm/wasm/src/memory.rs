//! The job's Membrane memory through the pinned SDK component. The host binds
//! the job, this execution and the index profile; nothing here names them.
//!
//! Membrane is the investigation's shared working memory. Sources are ingested
//! once; every task then writes typed notes, links items to each other
//! (`supports`, `contradicts`, `follows`, `about`, `derived_from`) and asserts
//! entity relations. Retrieval expands through that graph, and context
//! assembly pulls contradicting items into each packet.
use crate::mirror_neuron::sdk::membrane;
use crate::store::call;
use anyhow::{Context, Result};
use serde_json::{Value, json};

pub fn ingest(documents: &[Value]) -> Result<Vec<Value>> {
    let mut receipts = Vec::with_capacity(documents.len());
    // Keep each request well under the 2 MB argument limit.
    let mut batch: Vec<&Value> = Vec::new();
    let mut size = 0;
    for document in documents {
        let cost = document.to_string().len();
        if !batch.is_empty() && size + cost > 1_500_000 {
            receipts.extend(list(call(membrane::ingest, &json!({"documents": batch}))?)?);
            batch.clear();
            size = 0;
        }
        batch.push(document);
        size += cost;
    }
    if !batch.is_empty() {
        receipts.extend(list(call(membrane::ingest, &json!({"documents": batch}))?)?);
    }
    Ok(receipts)
}

pub fn note(notes: &[Value]) -> Result<Vec<Value>> {
    if notes.is_empty() {
        return Ok(Vec::new());
    }
    list(call(membrane::note, &json!({"notes": notes}))?)
}

/// Typed edges between existing items: `{from, type, to}`. Returns how many
/// were new.
pub fn link(links: &[Value]) -> Result<u64> {
    if links.is_empty() {
        return Ok(0);
    }
    let linked = call(membrane::link, &json!({"links": links}))?;
    Ok(linked["linked"].as_u64().unwrap_or(0))
}

pub fn read(ids: &[String]) -> Result<Vec<Value>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    list(call(membrane::read, &json!({"ids": ids}))?)
}

pub fn verify(ids: &[String]) -> Result<Vec<Value>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    list(call(membrane::verify, &json!({"ids": ids}))?)
}

/// Ranked hits; each keeps `found_by`, the methods that proposed it.
pub fn retrieve(query: Value) -> Result<Vec<Value>> {
    let result = call(membrane::retrieve, &query)?;
    list(result["hits"].clone())
}

/// Whether a hit was reached by expanding through the graph.
pub fn via_graph(hit: &Value) -> bool {
    hit["found_by"].as_array().into_iter().flatten().any(|f| f["method"] == "graph")
}

/// The methods that proposed a hit, comma-separated, for a note field.
pub fn methods(hit: &Value) -> String {
    hit["found_by"].as_array().into_iter().flatten()
        .filter_map(|f| f["method"].as_str()).collect::<Vec<_>>().join(",")
}

pub fn assemble(request: Value) -> Result<Value> {
    call(membrane::assemble, &request)
}

pub fn status() -> Result<Value> {
    call(membrane::status, &json!({}))
}

fn list(value: Value) -> Result<Vec<Value>> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(anyhow::anyhow!("expected a list from Membrane, got {other}")),
    }
    .context("unexpected Membrane reply")
}
