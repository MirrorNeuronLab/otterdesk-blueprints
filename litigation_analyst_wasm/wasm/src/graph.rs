//! The frozen case graph (`case/case_graph.json`) and its Membrane mirror.
//!
//! Nodes are sources, the matter's parties and transaction references,
//! correspondents and amounts; every edge is cited to the exact passage it came
//! from. Entity keys use Membrane's own scheme (`id:TX-104`, `name:harbor
//! supply`, `email:…`), so the relations written here meet the entities
//! Membrane extracts from passage text, and graph expansion can walk from a
//! passage in one document to a passage in another through what they share.
//!
//! The matter's cited financial events become notes linked to their passages,
//! dated records are chained with `follows` links into a chronology, and an
//! email reply follows the message it answers.
use crate::{memory, store};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

pub const GRAPH: &str = "case/case_graph.json";
static AMOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:USD|\$)\s?([0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.([0-9]{2}))?").unwrap());
static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap());
/// Membrane's identifier pattern; such references key as `id:<UPPER>`.
static IDENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Z]{2,}[-_]?\d{2,}|\d{3,}[-/]\d{2,}(?:[-/]\d+)*)$").unwrap());

/// The entity key Membrane would give this label, so both sides share a node.
pub fn key(kind: &str, label: &str) -> String {
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    match kind {
        "transaction" if IDENT.is_match(&label.to_uppercase()) => format!("id:{}", label.to_uppercase()),
        "party" | "transaction" => format!("name:{}", label.to_lowercase()),
        "person" => format!("email:{}", label.to_lowercase()),
        other => format!("{other}:{}", label.to_lowercase()),
    }
}

/// Milliseconds since the epoch for an RFC 2822 date or an ISO calendar date.
pub fn time_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(t) = DateTime::parse_from_rfc2822(text) {
        return Some(t.timestamp_millis());
    }
    let day = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
}

pub fn date(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

#[derive(Default)]
struct Graph {
    nodes: BTreeMap<String, Value>,
    edges: BTreeMap<String, Value>,
    citations: BTreeSet<(String, String)>,
}

impl Graph {
    fn node(&mut self, id: &str, kind: &str, label: &str) {
        self.nodes.entry(id.to_owned()).or_insert_with(|| json!({"node_id": id, "kind": kind, "label": label}));
    }
    fn edge(&mut self, from: &str, relation: &str, to: &str, passage: &str) {
        let id = store::sha256(format!("{from}\u{0}{relation}\u{0}{to}").as_bytes())[..16].to_owned();
        self.edges.entry(id.clone()).or_insert_with(|| json!({"edge_id": id, "source": from, "relation": relation, "target": to}));
        self.citations.insert((id, passage.to_owned()));
    }
}

fn amount(whole: &str, cents: Option<&str>) -> String {
    format!("USD {}.{}", whole.replace(',', ""), cents.unwrap_or("00"))
}

/// One dated record in the chronology.
struct Moment {
    ms: i64,
    passage: String,
    source: String,
    label: String,
}

/// Build the graph from the inventory's chunks; return its reference and the
/// question-drafting request for the next step.
pub fn build(config: &Value, inventory_ref: &Value) -> Result<Value> {
    let inventory = store::read(inventory_ref, "json")?;
    let matter = &inventory["matter"];
    let names = |field: &str| -> Vec<String> {
        matter[field].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_owned).collect()
    };
    let (parties, refs) = (names("parties"), names("transaction_refs"));
    let mut graph = Graph::default();
    let mut passages = Vec::new();
    let mut notes = Vec::new();
    let mut catalog = Vec::new();
    let mut moments = Vec::new();
    // Message-ID → (source node, first passage), and replies waiting for them.
    let mut messages: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut replies: Vec<(String, String, String)> = Vec::new();
    // Passage text by source, to place the matter's quoted events.
    let mut texts: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for source in inventory["sources"].as_array().into_iter().flatten().filter(|s| s["status"] == "ingested") {
        for document in source["documents"].as_array().into_iter().flatten() {
            let doc_id = document["source"].as_str().context("document source")?;
            let doc_node = key("source", doc_id);
            graph.node(&doc_node, "source", doc_id);
            catalog.push(json!({"source_id": doc_id, "title": document["title"], "fields": document["fields"]}));
            let ids: Vec<String> = document["items"].as_array().into_iter().flatten()
                .filter_map(|v| v.as_str().map(str::to_owned)).collect();
            let items = memory::read(&ids)?;
            let mut relations = BTreeSet::new();
            for item in &items {
                let passage = item["id"].as_str().context("item id")?;
                let text = item["text"].as_str().unwrap_or("");
                texts.entry(doc_id.to_owned()).or_default().push((passage.to_owned(), text.to_owned()));
                let span = &item["raw"]["span"];
                passages.push(json!({"passage_id": passage, "source_id": doc_id,
                    "start": span["start"], "end": span["end"], "first_line": span["first_line"],
                    "last_line": span["last_line"], "text_sha256": store::sha256(text.as_bytes())}));
                let lower = text.to_lowercase();
                let mut mention = |kind: &str, label: &str, relations: &mut BTreeSet<(String, String, String)>| {
                    let node = key(kind, label);
                    graph.node(&node, kind, label);
                    graph.edge(&doc_node, "mentions", &node, passage);
                    relations.insert((doc_node.clone(), "mentions".into(), node));
                };
                for label in parties.iter().chain(&refs) {
                    if lower.contains(&label.to_lowercase()) {
                        let kind = if refs.contains(label) { "transaction" } else { "party" };
                        mention(kind, label, &mut relations);
                    }
                }
                for caps in AMOUNT.captures_iter(text) {
                    mention("amount", &amount(&caps[1], caps.get(2).map(|m| m.as_str())), &mut relations);
                }
            }
            let first = items.first().and_then(|i| i["id"].as_str()).unwrap_or_default().to_owned();
            for (field, relation) in [("from", "sent"), ("to", "received"), ("cc", "received")] {
                let Some(value) = document["fields"][field].as_str() else { continue };
                for address in ADDRESS.find_iter(value) {
                    let person = key("person", address.as_str());
                    graph.node(&person, "person", address.as_str());
                    let (a, b) = if relation == "sent" { (person.clone(), doc_node.clone()) } else { (doc_node.clone(), person.clone()) };
                    graph.edge(&a, relation, &b, &first);
                    relations.insert((a, relation.into(), b));
                }
            }
            if !first.is_empty() {
                if let Some(id) = document["fields"]["message_id"].as_str() {
                    messages.insert(id.to_owned(), (doc_node.clone(), first.clone()));
                }
                if let Some(parent) = document["fields"]["in_reply_to"].as_str() {
                    replies.push((parent.to_owned(), doc_node.clone(), first.clone()));
                }
            }
            if let Some(ms) = document["fields"]["date"].as_str().and_then(time_ms).filter(|_| !first.is_empty()) {
                let label = document["title"].as_str().unwrap_or(doc_id).to_owned();
                moments.push(Moment { ms, passage: first.clone(), source: doc_id.to_owned(), label });
            }
            if !relations.is_empty() {
                notes.push(json!({"kind": "observation", "author": "case_index_builder",
                    "title": format!("Entities in {doc_id}"),
                    "text": format!("{doc_id} relates to: {}", relations.iter().map(|(_, r, t)| format!("{r} {t}")).collect::<Vec<_>>().join("; ")),
                    "links": ids.iter().map(|id| json!({"type": "derived_from", "to": id})).collect::<Vec<_>>(),
                    "relations": relations.iter().map(|(s, r, t)| json!({"source": s, "relation": r, "target": t})).collect::<Vec<_>>(),
                    "tags": ["case_graph"], "job_wide": true}));
            }
        }
    }
    let mut warnings = Vec::new();
    let events = financial_events(matter, &texts, &mut graph, &mut notes, &mut moments, &mut warnings);
    memory::note(&notes)?;
    let (timeline, follows) = chronology(moments)?;
    let mut threads = Vec::new();
    for (parent, reply_node, reply_passage) in &replies {
        if let Some((parent_node, parent_passage)) = messages.get(parent) {
            graph.edge(reply_node, "replies_to", parent_node, reply_passage);
            threads.push(json!({"from": reply_passage, "type": "follows", "to": parent_passage}));
        }
    }
    let reply_links = memory::link(&threads)?;
    let citations: Vec<Value> = graph.citations.iter().map(|(e, p)| json!({"edge_id": e, "passage_id": p})).collect();
    let nodes: Vec<Value> = graph.nodes.into_values().collect();
    let edges: Vec<Value> = graph.edges.into_values().collect();
    let tables = json!({"graph_nodes": nodes, "graph_edges": edges, "graph_passages": passages,
        "graph_citations": citations, "timeline": timeline});
    let digest = store::sha256(tables.to_string().as_bytes());
    let mut document = json!({"schema_version": "mn.litigation.case_graph.v2",
        "graph_snapshot": [{"graph_sha256": digest, "source_inventory_sha256": inventory_ref["sha256"],
            "node_count": nodes.len(), "edge_count": edges.len(), "passage_count": passages.len(),
            "financial_events": events, "chronology_links": follows, "reply_links": reply_links}],
        "warnings": warnings});
    for (k, v) in tables.as_object().unwrap() {
        document[k] = v.clone();
    }
    ensure!(!passages.is_empty(), "the case graph has no passages");
    let reference = store::commit(GRAPH, "json", &document)?;
    Ok(json!({"inventory": inventory_ref, "graph": reference, "graph_sha256": digest,
        "node_count": nodes.len(), "edge_count": edges.len(), "financial_events": events,
        "request": question_request(config, matter, &catalog, &nodes)}))
}

/// The matter's cited financial events: each becomes a graph edge
/// (transaction → event → amount) and a dated note linked to the passage that
/// quotes it. An event whose quote is in no passage is reported, not recorded.
fn financial_events(matter: &Value, texts: &BTreeMap<String, Vec<(String, String)>>, graph: &mut Graph,
                    notes: &mut Vec<Value>, moments: &mut Vec<Moment>, warnings: &mut Vec<Value>) -> usize {
    let mut recorded = 0;
    for event in matter["financial_events"].as_array().into_iter().flatten() {
        let (Some(source), Some(quote), Some(kind)) =
            (event["source_id"].as_str(), event["quote"].as_str(), event["event_type"].as_str()) else { continue };
        let Some(passage) = texts.get(source).into_iter().flatten().find(|(_, t)| t.contains(quote.trim())).map(|(p, _)| p.clone()) else {
            warnings.push(json!({"source_id": source, "warning": "a matter financial event quotes no passage of its source"}));
            continue;
        };
        let reference = event["transaction_ref"].as_str().unwrap_or("unreferenced");
        let value = event["amount"].as_str().unwrap_or("").trim_start_matches('+');
        let (whole, cents) = value.split_once('.').map_or((value, None), |(w, c)| (w, Some(c)));
        let money = amount(whole, cents);
        let (tx, amt) = (key("transaction", reference), key("amount", &money));
        graph.node(&tx, "transaction", reference);
        graph.node(&amt, "amount", &money);
        graph.edge(&tx, kind, &amt, &passage);
        let ms = event["event_date"].as_str().and_then(time_ms);
        let label = format!("{reference} {kind} {money}");
        let mut note = json!({"kind": "observation", "author": "case_index_builder", "title": label,
            "text": format!("{kind} of {money} for {reference}: \"{}\"", quote.trim()),
            "links": [{"type": "derived_from", "to": passage}],
            "relations": [{"source": tx, "relation": kind, "target": amt}],
            "fields": {"event_type": kind, "amount": money, "transaction_ref": reference,
                "source_id": source, "item_id": passage, "quote": quote.trim()},
            "tags": ["financial_event", "case_graph"], "job_wide": true});
        if let Some(ms) = ms {
            note["time_ms"] = ms.into();
            moments.push(Moment { ms, passage: passage.clone(), source: source.to_owned(), label });
        }
        notes.push(note);
        recorded += 1;
    }
    recorded
}

/// Order dated records and chain consecutive passages with `follows` links.
fn chronology(mut moments: Vec<Moment>) -> Result<(Vec<Value>, u64)> {
    moments.sort_by(|a, b| (a.ms, &a.passage, &a.label).cmp(&(b.ms, &b.passage, &b.label)));
    let timeline: Vec<Value> = moments.iter().map(|m| json!({"time_ms": m.ms, "date": date(m.ms),
        "source_id": m.source, "passage_id": m.passage, "label": m.label})).collect();
    let mut links = Vec::new();
    for pair in moments.windows(2) {
        if pair[0].passage != pair[1].passage && pair[0].ms < pair[1].ms {
            links.push(json!({"from": pair[1].passage, "type": "follows", "to": pair[0].passage}));
        }
    }
    links.dedup();
    Ok((timeline, memory::link(&links)?))
}

/// The structured-model request for the draft-questions step.
fn question_request(config: &Value, matter: &Value, catalog: &[Value], nodes: &[Value]) -> Value {
    let max = config["rounds"]["max_review_questions"].as_u64().unwrap_or(8);
    json!({
        "system": "You draft investigation questions for a litigation review team. Ask only questions that the listed case sources could answer. Do not infer intent, fraud or liability. Return JSON that matches the schema.",
        "prompt": {
            "task": "draft_case_questions",
            "goal": config["goal"], "supervisor_instructions": config["supervisor_instructions"],
            "matter": {"title": matter["title"], "intended_decision": matter["intended_decision"],
                "issues": matter["issues"], "parties": matter["parties"], "transaction_refs": matter["transaction_refs"]},
            "sources": catalog.iter().take(200).collect::<Vec<_>>(),
            "entities": nodes.iter().filter(|n| n["kind"] != "source").take(200).collect::<Vec<_>>(),
            "max_questions": max,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_match_membrane_entity_keys() {
        assert_eq!(key("transaction", "tx-104"), "id:TX-104");
        assert_eq!(key("party", "Harbor  Supply"), "name:harbor supply");
        assert_eq!(key("person", "Ops@Northstar.test"), "email:ops@northstar.test");
        assert_eq!(key("transaction", "spring order"), "name:spring order");
    }

    #[test]
    fn dates_parse_from_headers_and_ledgers() {
        let day = time_ms("2025-01-08").unwrap();
        assert_eq!(date(day), "2025-01-08");
        assert_eq!(date(time_ms("Wed, 8 Jan 2025 09:30:00 +0000").unwrap()), "2025-01-08");
        assert!(time_ms("soon").is_none());
    }
}
