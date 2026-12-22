//! The investigation round's tasks. They share no inputs except the question:
//! each one writes its notes to the job's Membrane memory under the question's
//! tag, and the next task reads them back. The host serializes the writes of
//! parallel tasks per job. Retrieval always expands through the case graph,
//! and each note records which methods found the passage it cites.
use crate::mirror_neuron::motifs::actor_review;
use crate::{memory, model};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub struct Task {
    pub id: String,
    pub question: String,
}

impl Task {
    pub fn from(input: &Value) -> Result<Task> {
        let q = &input["task"]["question"];
        Ok(Task {
            id: q["id"].as_str().context("missing question id")?.to_owned(),
            question: q["question"].as_str().context("missing question text")?.to_owned(),
        })
    }
    /// Notes about this question only, matched on the field, not on text.
    pub(crate) fn only(&self) -> Value {
        json!({"field": "question_id", "op": "eq", "value": self.id})
    }
    pub(crate) fn tag(&self, stage: &str) -> String {
        format!("{stage}:{}", self.id)
    }
}

pub(crate) fn top_k(config: &Value) -> usize {
    (config["investigation"]["top_k"].as_u64().unwrap_or(3) as usize * 3).clamp(3, 24)
}

/// Window and output reserve from the context policy.
fn budget(config: &Value) -> u32 {
    let window = config["context"]["window_tokens"].as_u64().unwrap_or(65536);
    let output = config["context"]["output_tokens"].as_u64().unwrap_or(8192);
    // Leave room for the instructions and the answer.
    window.saturating_sub(output).saturating_sub(2048).clamp(1024, 1 << 20) as u32
}

fn passages(hits: &[Value]) -> Vec<Value> {
    hits.iter()
        .map(|h| json!({"item_id": h["item"]["id"], "source": h["item"]["meta"]["source"],
            "found_by": memory::methods(h), "text": h["item"]["text"]}))
        .collect()
}

/// Every quote must be an exact span of the passage it names.
pub(crate) fn check_quotes(rows: &[Value], texts: &BTreeMap<String, String>, field: &str) -> Result<()> {
    for row in rows {
        let id = row["item_id"].as_str().context("a citation has no item_id")?;
        let quote = row[field].as_str().map(str::trim).filter(|q| q.len() >= 8).context("a citation has no quote of at least 8 characters")?;
        let text = texts.get(id).with_context(|| format!("{id} is not one of the supplied passages"))?;
        ensure!(text.contains(quote), "the quote for {id} is not an exact span of that passage");
    }
    Ok(())
}

const EVIDENCE: &str = r#"{"type":"object","required":["evidence"],"properties":{"evidence":{"type":"array","maxItems":8,"items":{"type":"object","required":["item_id","quote","bearing"],"properties":{"item_id":{"type":"string"},"quote":{"type":"string"},"bearing":{"type":"string","enum":["supports","contradicts","context"]},"note":{"type":"string"}}}}}}"#;

/// Collect or counter-search: retrieve passages, keep the ones the model cites
/// exactly, and record each as an observation linked to its passage.
pub fn search(config: &Value, input: &Value, counter: bool) -> Result<Value> {
    let task = Task::from(input)?;
    let query = if counter {
        format!("{} Evidence that contradicts, reverses, qualifies or is missing", task.question)
    } else {
        task.question.clone()
    };
    // Hybrid retrieval, then two hops through shared entities and links.
    let hits = memory::retrieve(json!({"text": query, "kinds": ["source_chunk"], "k": top_k(config),
        "expand": true, "graph_hops": 2}))?;
    let found_by: BTreeMap<String, String> = hits.iter()
        .filter_map(|h| Some((h["item"]["id"].as_str()?.to_owned(), memory::methods(h)))).collect();
    let shown = passages(&hits);
    let texts: BTreeMap<String, String> = shown.iter()
        .filter_map(|p| Some((p["item_id"].as_str()?.to_owned(), p["text"].as_str()?.to_owned()))).collect();
    let role = if counter { "counterevidence_checker" } else { "evidence_collector" };
    let system = if counter {
        "You look for evidence against the working answer to a litigation question: reversals, qualifications, contradictions and missing records. Quote passages exactly. Do not infer intent, fraud or liability."
    } else {
        "You collect evidence for a litigation question. Quote passages exactly, character for character. Do not infer intent, fraud or liability."
    };
    let found = if shown.is_empty() {
        json!({"evidence": []})
    } else {
        let schema: Value = serde_json::from_str(EVIDENCE)?;
        let request = json!({"task": role, "question": task.question, "passages": shown});
        model::generate(system, &request, &schema, |v| {
            check_quotes(v["evidence"].as_array().context("evidence must be a list")?, &texts, "quote")
        })?
    };
    let stage = if counter { "counter" } else { "collect" };
    let notes: Vec<Value> = found["evidence"].as_array().into_iter().flatten().map(|e| {
        let bearing = e["bearing"].as_str().unwrap_or("context");
        json!({"kind": "observation", "author": role, "text": format!("\"{}\"{}", e["quote"].as_str().unwrap_or(""),
                e["note"].as_str().map(|n| format!(" — {n}")).unwrap_or_default()),
            "links": [{"type": "derived_from", "to": e["item_id"]}],
            "fields": {"bearing": bearing, "question_id": task.id, "quote": e["quote"], "item_id": e["item_id"],
                "found_by": e["item_id"].as_str().and_then(|id| found_by.get(id)).cloned().unwrap_or_default()},
            "tags": [task.tag(stage), task.tag("evidence")]})
    }).collect();
    let receipts = memory::note(&notes)?;
    Ok(json!({"question_id": task.id, "stage": stage, "observations": receipts.iter().map(|r| r["id"].clone()).collect::<Vec<_>>(),
        "retrieved": hits.len(), "via_graph": hits.iter().filter(|h| memory::via_graph(h)).count()}))
}

/// `insufficient` comes first: it is the only status that is valid without citations.
const FINDING: &str = r#"{"type":"object","required":["status","finding","citations","qualifications","gaps"],"properties":{"status":{"type":"string","enum":["insufficient","supported","contradicted","mixed"]},"finding":{"type":"string"},"citations":{"type":"array","maxItems":12,"items":{"type":"object","required":["item_id","quote"],"properties":{"item_id":{"type":"string"},"quote":{"type":"string"}}}},"qualifications":{"type":"array","items":{"type":"string"}},"gaps":{"type":"array","items":{"type":"string"}}}}"#;

/// Assess: assemble a bounded packet around this question's observations and
/// record one finding whose citations are exact spans of cited passages.
pub fn assess(config: &Value, input: &Value) -> Result<Value> {
    let task = Task::from(input)?;
    let observed = memory::retrieve(json!({"text": "", "tags": [task.tag("evidence")],
        "where": [task.only()], "kinds": ["observation"], "k": 24, "expand": false}))?;
    let observations: Vec<String> = observed.iter().filter_map(|h| h["item"]["id"].as_str().map(str::to_owned)).collect();
    let cited: Vec<String> = observed.iter().filter_map(|h| h["item"]["fields"]["item_id"].as_str().map(str::to_owned)).collect();
    let mut pinned = cited.clone();
    pinned.sort();
    pinned.dedup();
    let packet = memory::assemble(json!({"task": task.question, "budget_tokens": budget(config), "pinned": pinned,
        "query": {"text": task.question, "kinds": ["source_chunk"], "expand": true, "graph_hops": 2}}))?;
    ensure!(packet["within_budget"] == true, "Membrane evidence exceeds the assessment context budget");
    let texts: BTreeMap<String, String> = packet["blocks"].as_array().into_iter().flatten()
        .filter(|b| b["kind"] == "source_chunk")
        .filter_map(|b| Some((b["item_id"].as_str()?.to_owned(), b["text"].as_str()?.to_owned()))).collect();
    // Earlier findings on related questions: context only, never citable.
    let related: Vec<Value> = memory::retrieve(json!({"text": task.question, "kinds": ["decision"],
        "tags": ["finding"], "k": 4, "expand": false}))?
        .into_iter().filter(|h| h["item"]["fields"]["question_id"] != task.id.as_str()).take(3).collect();
    let schema: Value = serde_json::from_str(FINDING)?;
    let request = json!({"task": "assess_hypothesis", "question": task.question,
        "related_findings": related.iter().map(|h| json!({"question_id": h["item"]["fields"]["question_id"],
            "status": h["item"]["fields"]["status"], "finding": h["item"]["text"]})).collect::<Vec<_>>(),
        "observations": observed.iter().map(|h| json!({"text": h["item"]["text"], "fields": h["item"]["fields"]})).collect::<Vec<_>>(),
        "passages": packet["blocks"].as_array().into_iter().flatten().filter(|b| b["kind"] == "source_chunk")
            .map(|b| json!({"item_id": b["item_id"], "label": b["label"], "text": b["text"]})).collect::<Vec<_>>(),
        "contradictions": packet["contradictions"]});
    let finding = model::generate(
        "You assess one litigation question from the supplied passages only. Cite each claim with an exact quote. State qualifications and missing records. Do not infer intent, fraud, liability or legal enforceability.",
        &request, &schema,
        |v| {
            let citations = v["citations"].as_array().context("citations must be a list")?;
            ensure!(!citations.is_empty() || v["status"] == "insufficient", "a finding other than insufficient needs citations");
            model::text(v, "finding", 4000)?;
            check_quotes(citations, &texts, "quote")
        },
    )?;
    let links: Vec<Value> = finding["citations"].as_array().into_iter().flatten()
        .map(|c| json!({"type": if finding["status"] == "contradicted" {"contradicts"} else {"supports"}, "to": c["item_id"]}))
        .chain(observations.iter().map(|o| json!({"type": "derived_from", "to": o})))
        .chain(related.iter().map(|h| json!({"type": "about", "to": h["item"]["id"]})))
        .collect();
    let mut detail = finding.clone();
    detail["contradictions_considered"] = packet["contradictions"].clone();
    detail["graph_blocks"] = packet["blocks"].as_array().into_iter().flatten()
        .filter(|b| b["found_by"].as_array().is_some_and(|f| f.iter().any(|m| m == "graph" || m == "contradicts")))
        .filter_map(|b| b["item_id"].as_str()).count().into();
    let receipt = memory::note(&[json!({"kind": "decision", "author": "hypothesis_assessor",
        "title": format!("{}: {}", task.id, task.question), "text": finding["finding"],
        "links": links, "fields": {"question_id": task.id, "status": finding["status"],
            "detail": detail.to_string()},
        "tags": [task.tag("finding"), "finding".to_owned()]})])?;
    let id = receipt.first().and_then(|r| r["id"].as_str()).context("no finding receipt")?.to_owned();
    Ok(json!({"question_id": task.id, "stage": "assess", "finding_id": id, "status": finding["status"],
        "within_budget": packet["within_budget"], "contradictions": packet["contradictions"],
        "related_findings": related.len()}))
}

const REVIEW: &str = r#"{"type":"object","required":["decision","reasons"],"properties":{"decision":{"type":"string","enum":["accept","revise","reject"]},"reasons":{"type":"array","items":{"type":"string"}}}}"#;

/// Review: re-check every citation against stored text, then ask an
/// independent reviewer. The actor-review motif combines the two outcomes.
pub fn review(input: &Value) -> Result<Value> {
    let task = Task::from(input)?;
    let found = memory::retrieve(json!({"text": "", "tags": [task.tag("finding")],
        "where": [task.only()], "kinds": ["decision"], "k": 1, "expand": false}))?;
    let finding = found.first().map(|h| h["item"].clone()).context("the assessment recorded no finding")?;
    let finding_id = finding["id"].as_str().context("finding id")?.to_owned();
    let detail: Value = serde_json::from_str(finding["fields"]["detail"].as_str().context("finding detail")?)?;
    let citations: Vec<Value> = detail["citations"].as_array().cloned().unwrap_or_default();
    let ids: Vec<String> = citations.iter().filter_map(|c| c["item_id"].as_str().map(str::to_owned)).collect();
    let checks = memory::verify(&ids)?;
    let items = memory::read(&ids)?;
    let texts: BTreeMap<String, String> = items.iter()
        .filter_map(|i| Some((i["id"].as_str()?.to_owned(), i["text"].as_str()?.to_owned()))).collect();
    let intact = checks.iter().all(|c| c["found"] == true && c["text_intact"] == true && c["span_matches"] != false)
        && check_quotes(&citations, &texts, "quote").is_ok();
    let reviewer = model::generate(
        "You review one draft litigation finding for a supervising attorney. Accept it only if every statement is supported by its quoted passages and its qualifications are stated. Do not add facts.",
        &json!({"task": "review_finding", "question": task.question, "finding": detail,
            "passages": items.iter().map(|i| json!({"item_id": i["id"], "text": i["text"]})).collect::<Vec<_>>()}),
        &serde_json::from_str(REVIEW)?,
        |v| { ensure!(v["reasons"].is_array(), "reasons must be a list"); Ok(()) },
    )?;
    let accepted = reviewer["decision"] == "accept";
    let (completed, failed): (Vec<&str>, Vec<&str>) = [("citation_check", intact), ("evidence_reviewer", accepted)]
        .into_iter().fold((vec![], vec![]), |(mut c, mut f), (id, ok)| { if ok { c.push(id) } else { f.push(id) }; (c, f) });
    let outcome = actor_review::decide(&json!({"reviewers": ["citation_check", "evidence_reviewer"],
        "failure_policy": "fail", "completed": completed, "failed": failed}).to_string());
    let status = match &outcome {
        Ok(raw) => serde_json::from_str::<Value>(raw)?["status"].as_str().unwrap_or("completed").to_owned(),
        Err(_) => "rejected".to_owned(),
    };
    let accepted = status == "completed";
    memory::note(&[json!({"kind": "note", "author": "finding_reviewer",
        "text": format!("Review of {}: {} — {}", task.id, reviewer["decision"].as_str().unwrap_or(""),
            reviewer["reasons"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect::<Vec<_>>().join("; ")),
        "links": [{"type": "about", "to": finding_id}],
        "fields": {"question_id": task.id, "review": if accepted {"accepted"} else {"rejected"}, "citations_intact": intact},
        "tags": [task.tag("review")]})])?;
    Ok(json!({"question_id": task.id, "question": task.question, "finding_id": finding_id, "accepted": accepted,
        "citations_intact": intact, "reviewer": reviewer, "status": detail["status"]}))
}
