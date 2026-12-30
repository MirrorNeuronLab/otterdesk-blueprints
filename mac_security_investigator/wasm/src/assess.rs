//! Assess the current scan and cite retained source records.
use crate::posture::{Posture, SECTIONS};
use crate::signals::{SIGNALS, assessment};
use crate::store::{fingerprint, list};
use crate::{changes, risks};
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

pub fn assess_observation(scan: &Value, source: &Value, revision: &Value, limits: &Value) -> Value {
    let source_ref = json!({"scan_revision": revision, "source_id": source["source_id"]});
    let reference = |locator: i64| {
        let mut r = source_ref.clone();
        r["locator"] = locator.into();
        r
    };
    let limit = limits["max_log_evidence_per_issue"].as_u64().unwrap_or(8) as usize;
    let records = list(&source["records"]);
    let time = |index: usize| records[index]["time"]["earliest"].as_str().unwrap_or_default().to_owned();

    let mut cases = Vec::new();
    for signal in SIGNALS {
        let mut matches: Vec<(String, usize)> = (0..records.len())
            .filter(|&i| records[i]["fields"]["signal"] == signal)
            .map(|i| (time(i), i))
            .collect();
        if matches.is_empty() {
            continue;
        }
        matches.sort();
        // Show the first records and the last record when the evidence is capped.
        let samples: Vec<&(String, usize)> = if matches.len() <= limit {
            matches.iter().collect()
        } else {
            matches[..limit - 1].iter().chain(matches.last()).collect()
        };
        let mut case = assessment(signal);
        let extra = json!({
            "case_id": format!("case-{}", &fingerprint(&json!([scan["host_epoch_id"], scan["scan_id"], signal]))[..24]),
            "pattern_family": signal,
            "scope": source["scope"],
            "review_state": "open",
            "status": "MATCHED",
            "malicious_intent": "not_established",
            "matched_records": matches.len(),
            "first_observed_at": matches[0].0,
            "last_observed_at": matches[matches.len() - 1].0,
            "evidence_refs": samples.iter().map(|(_, i)| reference(*i as i64)).collect::<Vec<_>>(),
        });
        case.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        cases.push(case);
    }

    let recent: Vec<usize> = if cases.is_empty() {
        let mut order: Vec<usize> = (0..records.len()).collect();
        order.sort_by_key(|&i| time(i));
        let skip = order.len().saturating_sub(limit);
        order.split_off(skip)
    } else {
        Vec::new()
    };
    let receipt: Map<String, Value> = source
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "records")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let complete = receipt["availability"] == "available" && receipt["enumeration"] == "complete";
    let mut observation = json!({
        "scan_id": scan["scan_id"],
        "retained_records": records.len(),
        "receipt_ref": reference(-1),
        "recent_record_refs": recent.iter().map(|&i| reference(i as i64)).collect::<Vec<_>>(),
    });
    observation.as_object_mut().unwrap().extend(receipt.clone());
    json!({
        "schema_version": "mn.mac_security.analysis.v4",
        "host_epoch_id": scan["host_epoch_id"],
        "graph_revision": revision,
        "knowledge_cutoff": revision,
        "policy_version": "mac-risk-review-v1",
        "collection_scope": "macos_posture_and_unified_logs",
        "observation": observation,
        "cases": cases,
        "pending_matches": [],
        "deltas": [],
        "coverage": [receipt.clone()],
        "completeness": {
            "status": if complete { "complete_for_declared_scope" } else { "INCOMPLETE_SEARCH" },
            "unresolved": receipt["gaps"],
            "limits": limits,
        },
        "capability_limits": {"TB-01": "NOT_EVALUABLE", "TB-02": "NOT_EVALUABLE",
                              "TB-03": "NOT_EVALUABLE", "TB-05": "NOT_EVALUABLE",
                              "attributed_execution": "NOT_EVALUABLE"},
        "remediation_performed": false,
        "current_runtime_status": "unknown",
    })
}

/// Add the inspected posture, what changed and one rating to the live observation.
pub fn add_posture(analysis: &mut Value, scan: &Value, revision: &Value, previous: &Value) -> Result<()> {
    let posture = Posture::new(scan, revision);
    let now = scan["acquisition"]["latest"].as_str().context("missing scan time")?;
    let changes = changes::compare(&posture, previous);
    let mut cases = risks::assess(&posture, scan, &changes, now);
    cases.extend(list(&analysis["cases"]).iter().cloned());
    cases.sort_by_key(|c| risks::rank(&c["severity"]));

    let receipts: Vec<Value> = SECTIONS
        .iter()
        .map(|section| {
            let mut receipt = posture.source(section.key).clone();
            let count = list(&receipt["records"]).len();
            if let Some(fields) = receipt.as_object_mut() {
                fields.remove("records");
                fields.insert("retained_records".into(), count.into());
                fields.insert("receipt_ref".into(),
                    json!({"scan_revision": revision, "source_id": section.source, "locator": -1}));
            }
            receipt
        })
        .collect();
    let complete = analysis["completeness"]["status"] == "complete_for_declared_scope"
        && receipts.iter().all(|r| r["availability"] == "available" && r["enumeration"] == "complete");
    let mut unresolved: Vec<Value> = Vec::new();
    for receipt in receipts.iter().chain([&analysis["observation"]]) {
        for gap in list(&receipt["gaps"]) {
            unresolved.push(json!({"source_id": receipt["source_id"], "gap": gap}));
        }
    }
    analysis["risk"] = risks::rating(&cases, &posture, now, complete);
    analysis["cases"] = cases.into();
    analysis["changes"] = changes;
    analysis["completeness"]["status"] =
        if complete { "complete_for_declared_scope" } else { "INCOMPLETE_SEARCH" }.into();
    analysis["completeness"]["unresolved"] = unresolved.into();
    let mut coverage = receipts;
    coverage.extend(list(&analysis["coverage"]).iter().cloned());
    analysis["coverage"] = coverage.into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(time: &str, signal: Option<&str>) -> Value {
        let mut fields = json!({"process": "amfid"});
        if let Some(s) = signal {
            fields["signal"] = s.into();
        }
        json!({"fields": fields, "time": {"earliest": time, "latest": time}})
    }

    #[test]
    fn caps_evidence_and_keeps_the_last_record() {
        let mut records: Vec<Value> = (0..12)
            .map(|i| record(&format!("2026-01-01T00:00:{i:02}Z"), Some("signature_failure")))
            .collect();
        records.push(record("2026-01-01T00:01:00Z", None));
        let source = json!({"source_id": "s", "scope": "system", "availability": "available",
            "enumeration": "complete", "gaps": [], "records": records});
        let scan = json!({"host_epoch_id": "e", "scan_id": "r"});
        let limits = json!({"max_log_evidence_per_issue": 8});
        let report = assess_observation(&scan, &source, &json!(3), &limits);
        let case = &report["cases"][0];
        assert_eq!(case["matched_records"], 12);
        let locators: Vec<i64> = list(&case["evidence_refs"]).iter().map(|r| r["locator"].as_i64().unwrap()).collect();
        assert_eq!(locators, vec![0, 1, 2, 3, 4, 5, 6, 11]);
        assert_eq!(report["observation"]["recent_record_refs"], json!([]));
        assert_eq!(report["completeness"]["status"], "complete_for_declared_scope");
        assert!(report["observation"].get("records").is_none());
    }

    #[test]
    fn quiet_window_cites_the_most_recent_records() {
        let records: Vec<Value> = (0..10).map(|i| record(&format!("2026-01-01T00:00:{:02}Z", 9 - i), None)).collect();
        let source = json!({"source_id": "s", "scope": "system", "availability": "available",
            "enumeration": "partial", "gaps": ["record_limit"], "records": records});
        let report = assess_observation(&json!({"host_epoch_id": "e", "scan_id": "r"}), &source, &json!(1), &json!({"max_log_evidence_per_issue": 8}));
        let recent: Vec<i64> = list(&report["observation"]["recent_record_refs"]).iter().map(|r| r["locator"].as_i64().unwrap()).collect();
        assert_eq!(recent, vec![7, 6, 5, 4, 3, 2, 1, 0]);
        assert_eq!(report["completeness"]["status"], "INCOMPLETE_SEARCH");
    }
}
