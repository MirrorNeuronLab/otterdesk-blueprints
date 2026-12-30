//! In-app reviews of the immutable case packet through the run's approval authority
//! (port of `case_review.py`). A retry finds the same request and its frozen window.
use crate::case;
use crate::mirror_neuron::run::approvals;
use crate::py::{self, list, text};
use crate::store;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;

pub const CASE_PACKET: &str = "workflow_state/procurement_case_packet.json";
pub const REVIEW_RECEIPT: &str = "workflow_state/procurement_case_review.json";
const REVIEW_WINDOW: &str = "procurement/case-review-window.json";

/// `verified_case_packet`: the assessment summary must name this exact packet.
pub fn verified_case_packet(summary: &Value) -> Result<Option<Value>> {
    ensure!(summary.get("case_packet").is_some(), "Report publication requires a verified case assessment");
    let reference = &summary["case_packet"];
    if reference.is_null() {
        ensure!(store::optional(CASE_PACKET)?.is_none(), "An absent case assessment cannot publish a stale case packet");
        return Ok(None);
    }
    ensure!(reference["path"] == CASE_PACKET, "Case assessment points to a different packet");
    let packet = store::read(reference, "procurement_case_packet", Some(CASE_PACKET))?;
    ensure!(
        packet["status"] == summary["status"] && packet["decision_digest"] == summary["decision_digest"],
        "Case packet differs from its assessment"
    );
    Ok(Some(packet))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Freeze one review window for every role, so a retry keeps the original expiry.
fn review_expiry(config: &Value) -> Result<i64> {
    if let Some(window) = store::optional(REVIEW_WINDOW)? {
        return window["expires_at"].as_i64().context("invalid review window");
    }
    let seconds = config["human_control"]["timeout_seconds"].as_i64().unwrap_or(3600);
    ensure!(seconds > 0, "The workflow has no time left to request a procurement review");
    let expires_at = now_ms() + seconds * 1000;
    store::commit(REVIEW_WINDOW, "procurement_review_window", &json!({"expires_at": expires_at}))?;
    Ok(expires_at)
}

fn decode(raw: &str) -> Result<Value> {
    Ok(serde_json::from_str(raw)?)
}

fn review_role(run_id: &str, packet: &Value, reviewer: &str, expires_at: i64) -> Result<Value> {
    let question = case::case_review_question(packet, reviewer);
    let mut preview = vec![text(&question["prompt"]), String::new()];
    preview.extend(list(&question["context"]).iter().map(|i| format!("{}: {}", text(&i["label"]), text(&i["value"]))));
    let request_id = format!("procurement-review-{}", py::fingerprint(&json!([run_id, packet["decision_digest"], reviewer])));
    let path = format!("procurement/case-reviews/{reviewer}.json");
    if let Some(outcome) = store::optional(&path)? {
        return Ok(outcome);
    }
    let request = json!({
        "request_id": request_id, "prompt": question["prompt"], "summary": question["summary"],
        "expires_at": expires_at, "markdown_review": preview.join("\n"), "snapshot_id": packet["decision_digest"],
    });
    // Creation is scoped and create-only; a retry resumes the existing request.
    let mut record = match approvals::status(&request_id) {
        Ok(raw) => decode(&raw)?,
        Err(_) if now_ms() < expires_at => decode(&approvals::request(&request.to_string()).map_err(anyhow::Error::msg)?)?,
        Err(_) => return Ok(json!({"status": "EXPIRED"})),
    };
    loop {
        for field in ["request_id", "prompt", "expires_at"] {
            ensure!(record["metadata"][field] == request[field], "Procurement review response belongs to a different request");
        }
        let decision = record.pointer("/receipt/answer/option_id").and_then(Value::as_str);
        let status = match (decision, record["state"].as_str()) {
            (Some("approve"), _) => Some("APPROVED"),
            (Some("revise"), _) => Some("CHANGES_REQUESTED"),
            (Some("reject"), _) => Some("REJECTED"),
            (Some(_), _) => bail!("Procurement review requires a valid terminal decision"),
            (None, Some("cancelled")) => Some("CANCELLED"),
            (None, Some("expired")) => Some("EXPIRED"),
            (None, _) if now_ms() >= expires_at => Some("EXPIRED"),
            _ => None,
        };
        if let Some(status) = status {
            let outcome = json!({"status": status, "request_id": request_id});
            if matches!(status, "APPROVED" | "CHANGES_REQUESTED" | "REJECTED") {
                store::commit(&path, "procurement_role_review", &outcome)?;
            }
            return Ok(outcome);
        }
        std::thread::sleep(Duration::from_millis(250));
        record = decode(&approvals::status(&request_id).map_err(anyhow::Error::msg)?)?;
    }
}

fn collect_reviews(run_id: &str, config: &Value, packet: &Value) -> Result<Value> {
    let reviewers = case::review_order(list(&packet["required_reviewers"]));
    let mock = packet["mode"] == "MOCK";
    let local: Vec<&String> = reviewers.iter().filter(|r| mock || *r == "owner").collect();
    let external: Vec<&String> = reviewers.iter().filter(|r| !local.contains(r)).collect();
    let mut outcomes = py::Obj::new();
    for role in &reviewers {
        let status = if external.contains(&role) { "EXTERNAL_REVIEW_REQUIRED" } else { "NOT_REQUESTED" };
        outcomes.insert(role.clone(), json!({"status": status}));
    }
    let mut status = if external.is_empty() { "APPROVED".to_string() } else { "EXTERNAL_REVIEW_REQUIRED".to_string() };
    if !local.is_empty() {
        let expires_at = review_expiry(config)?;
        for (index, reviewer) in local.iter().enumerate() {
            store::beacon(index as u64 + 1, &format!("Waiting for the {reviewer} review"));
            let outcome = review_role(run_id, packet, reviewer, expires_at)?;
            let result = text(&outcome["status"]);
            outcomes.insert((*reviewer).clone(), outcome);
            if result != "APPROVED" {
                status = result;
                break;
            }
        }
    }
    let pending: Vec<Value> = if status == "EXTERNAL_REVIEW_REQUIRED" {
        external.iter().map(|r| json!({"kind": "REVIEW", "reviewer": r, "status": "PENDING"})).collect()
    } else {
        vec![]
    };
    Ok(json!({"review_status": status, "review_outcomes": outcomes, "pending_actions": pending}))
}

/// `review_procurement_case`.
pub fn review_case(run_id: &str, config: &Value, assessment: &Value) -> Result<Value> {
    let packet = verified_case_packet(assessment)?;
    let review = match &packet {
        Some(p) if p["status"] == "READY_FOR_REVIEW" && py::truthy(&p["required_reviewers"]) => collect_reviews(run_id, config, p)?,
        _ => json!({}),
    };
    let receipt = store::commit(REVIEW_RECEIPT, "procurement_case_review", &json!({"assessment": assessment, "review": review}))?;
    Ok(json!({"case_assessment": assessment, "review_receipt": receipt}))
}

/// `reviewed_case_packet`: the packet with its review merged in.
pub fn reviewed_case_packet(summary: &Value) -> Result<Option<Value>> {
    let reference = &summary["review_receipt"];
    ensure!(reference["path"] == REVIEW_RECEIPT, "Report publication requires the procurement review receipt");
    let receipt = store::read(reference, "procurement_case_review", Some(REVIEW_RECEIPT))?;
    let assessment = &summary["case_assessment"];
    ensure!(&receipt["assessment"] == assessment, "Procurement review belongs to a different case assessment");
    let Some(mut packet) = verified_case_packet(assessment)? else { return Ok(None) };
    for (key, value) in py::dict(&receipt["review"]) {
        packet[key] = value;
    }
    Ok(Some(packet))
}
