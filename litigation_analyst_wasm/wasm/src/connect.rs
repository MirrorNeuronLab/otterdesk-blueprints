//! Connect the dots for one question through the Membrane graph.
//!
//! The collector and counter-checker each recorded the passages they cited.
//! This task starts from those passages, asks Membrane for passages joined to
//! them only through shared entities (the same transaction, party, amount or
//! correspondent, up to two hops away), and has the model name each
//! connection it can quote on both sides. Every accepted connection becomes a
//! typed link between the two passages and an observation note, so later
//! retrieval and context assembly follow it. Supporting and contradicting
//! evidence for the same question are linked as contradictions, which context
//! assembly then always brings into the assessment together.
use crate::tasks::{Task, check_quotes, top_k};
use crate::{memory, model};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const CONNECTIONS: &str = r#"{"type":"object","required":["connections"],"properties":{"connections":{"type":"array","maxItems":8,"items":{"type":"object","required":["from_item","to_item","relation","from_quote","to_quote"],"properties":{"from_item":{"type":"string"},"to_item":{"type":"string"},"relation":{"type":"string","enum":["corroborates","contradicts","precedes","follows","same_event"]},"from_quote":{"type":"string"},"to_quote":{"type":"string"},"note":{"type":"string"}}}}}}"#;

/// How a connected passage bears on the anchor, as a Membrane link and the
/// bearing the assessment reads.
fn edge(relation: &str, anchor: &str, connected: &str) -> (Value, &'static str) {
    let (from, kind, to, bearing) = match relation {
        "corroborates" => (connected, "supports", anchor, "supports"),
        "contradicts" => (connected, "contradicts", anchor, "contradicts"),
        // The connected passage came first: the anchor follows it.
        "precedes" => (anchor, "follows", connected, "context"),
        "follows" => (connected, "follows", anchor, "context"),
        _ => (connected, "about", anchor, "context"),
    };
    (json!({"from": from, "type": kind, "to": to}), bearing)
}

pub fn connect(config: &Value, input: &Value) -> Result<Value> {
    let task = Task::from(input)?;
    let observed = memory::retrieve(json!({"text": "", "tags": [task.tag("evidence")],
        "where": [task.only()], "kinds": ["observation"], "k": 24, "expand": false}))?;
    // Cited passages and how the earlier tasks said they bear on the question.
    let mut anchors: BTreeMap<String, (String, String)> = BTreeMap::new();
    for hit in &observed {
        let fields = &hit["item"]["fields"];
        if let (Some(id), Some(quote)) = (fields["item_id"].as_str(), fields["quote"].as_str()) {
            let bearing = fields["bearing"].as_str().unwrap_or("context").to_owned();
            anchors.entry(id.to_owned()).or_insert((bearing, quote.to_owned()));
        }
    }
    // Counterevidence against supporting evidence, recorded as graph edges.
    let mut links: Vec<Value> = Vec::new();
    for (against, (bearing, _)) in &anchors {
        if bearing != "contradicts" {
            continue;
        }
        for (support, (other, _)) in &anchors {
            if other == "supports" && support != against {
                links.push(json!({"from": against, "type": "contradicts", "to": support}));
            }
        }
    }
    links.truncate(32);
    let contradiction_links = memory::link(&links)?;
    if anchors.is_empty() {
        return Ok(json!({"question_id": task.id, "stage": "connect", "anchors": 0, "graph_candidates": 0,
            "connections": 0, "contradiction_links": contradiction_links}));
    }
    // The graph query: exact entity lookup on the cited quotes, expanded two hops.
    let seed_text = std::iter::once(task.question.as_str())
        .chain(anchors.values().map(|(_, q)| q.as_str())).collect::<Vec<_>>().join("\n");
    let hits = memory::retrieve(json!({"text": seed_text, "kinds": ["source_chunk"],
        "methods": ["entity", "graph"], "expand": true, "graph_hops": 2, "k": top_k(config) * 2}))?;
    let connected: Vec<&Value> = hits.iter()
        .filter(|h| h["item"]["id"].as_str().is_some_and(|id| !anchors.contains_key(id)))
        .take(12).collect();
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    let anchor_items = memory::read(&anchors.keys().cloned().collect::<Vec<_>>())?;
    for item in anchor_items.iter().chain(connected.iter().map(|h| &h["item"])) {
        if let (Some(id), Some(text)) = (item["id"].as_str(), item["text"].as_str()) {
            texts.insert(id.to_owned(), text.to_owned());
        }
    }
    let mut accepted = Vec::new();
    if !connected.is_empty() {
        let request = json!({"task": "connect_evidence", "question": task.question,
            "anchors": anchor_items.iter().map(|i| json!({"item_id": i["id"], "source": i["meta"]["source"],
                "bearing": anchors.get(i["id"].as_str().unwrap_or_default()).map(|a| a.0.clone()), "text": i["text"]})).collect::<Vec<_>>(),
            "connected": connected.iter().map(|h| json!({"item_id": h["item"]["id"], "source": h["item"]["meta"]["source"],
                "found_by": memory::methods(h), "text": h["item"]["text"]})).collect::<Vec<_>>()});
        let found = model::generate(
            "You connect evidence across case documents for one litigation question. Each anchor passage is already cited; each connected passage shares an entity with the anchors. Name a connection only when both quotes, copied exactly, show it. Do not infer intent, fraud or liability.",
            &request, &serde_json::from_str(CONNECTIONS)?,
            |v| {
                let rows = v["connections"].as_array().context("connections must be a list")?;
                for row in rows {
                    let (from, to) = (row["from_item"].as_str().unwrap_or(""), row["to_item"].as_str().unwrap_or(""));
                    ensure!(anchors.contains_key(from), "{from} is not an anchor passage");
                    ensure!(!anchors.contains_key(to) && texts.contains_key(to), "{to} is not a connected passage");
                }
                // Both sides must be exact spans of the passage they name.
                let sides: Vec<Value> = rows.iter().flat_map(|r| [
                    json!({"item_id": r["from_item"], "quote": r["from_quote"]}),
                    json!({"item_id": r["to_item"], "quote": r["to_quote"]}),
                ]).collect();
                check_quotes(&sides, &texts, "quote")
            },
        )?;
        accepted = found["connections"].as_array().cloned().unwrap_or_default();
    }
    let mut edges = Vec::new();
    let mut notes = Vec::new();
    for c in &accepted {
        let (from, to) = (c["from_item"].as_str().unwrap_or_default(), c["to_item"].as_str().unwrap_or_default());
        let relation = c["relation"].as_str().unwrap_or("same_event");
        let (link, bearing) = edge(relation, from, to);
        edges.push(link);
        let via = connected.iter().find(|h| h["item"]["id"] == to).map(|h| memory::methods(h)).unwrap_or_default();
        notes.push(json!({"kind": "observation", "author": "evidence_connector",
            "title": format!("{}: {relation}", task.id),
            "text": format!("\"{}\" {relation} \"{}\"{}", c["to_quote"].as_str().unwrap_or(""), c["from_quote"].as_str().unwrap_or(""),
                c["note"].as_str().map(|n| format!(" — {n}")).unwrap_or_default()),
            "links": [{"type": "derived_from", "to": to}, {"type": "about", "to": from}],
            "fields": {"question_id": task.id, "bearing": bearing, "relation": relation, "quote": c["to_quote"],
                "item_id": to, "from_item": from, "from_quote": c["from_quote"], "found_by": via},
            "tags": [task.tag("connect"), task.tag("evidence")]}));
    }
    let linked = memory::link(&edges)?;
    let receipts = memory::note(&notes)?;
    Ok(json!({"question_id": task.id, "stage": "connect", "anchors": anchors.len(),
        "graph_candidates": connected.len(), "via_graph": connected.iter().filter(|h| memory::via_graph(h)).count(),
        "connections": receipts.len(), "links": linked, "contradiction_links": contradiction_links}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relations_become_directed_membrane_links() {
        assert_eq!(edge("corroborates", "a", "b").0, json!({"from": "b", "type": "supports", "to": "a"}));
        assert_eq!(edge("precedes", "a", "b").0, json!({"from": "a", "type": "follows", "to": "b"}));
        assert_eq!(edge("follows", "a", "b").0, json!({"from": "b", "type": "follows", "to": "a"}));
        assert_eq!(edge("contradicts", "a", "b").1, "contradicts");
        assert_eq!(edge("same_event", "a", "b").0["type"], "about");
    }
}
