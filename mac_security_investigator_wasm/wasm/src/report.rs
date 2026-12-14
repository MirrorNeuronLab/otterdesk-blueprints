//! Seal the live assessment, resolve its exact support and publish the web report.
use crate::history;
use crate::mirror_neuron::{run::artifacts, skills::web_report};
use crate::store::{self, fingerprint, list};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};

fn gap_label(gap: &str) -> &'static str {
    match gap {
        "byte_limit" => "The capture reached its byte limit.",
        "clock_changed" => "The system clock moved backward during capture.",
        "diagnostic_limit" => "The reader produced too much diagnostic output.",
        "log_reader_failed" => "The macOS log reader stopped with an error.",
        "log_reader_missing" => "The macOS log reader was unavailable.",
        "permission_denied" => "macOS denied access to all or part of the log stream.",
        "record_limit" => "The capture reached its retained-record limit.",
        "requires_macos" => "Live unified logging requires macOS.",
        "stream_count_mismatch" => "The stream receipt count differed from the number of events read.",
        "stream_dropped_events" => "macOS reported dropped events.",
        "stream_ended_without_receipt" => "The stream stopped before confirming completion.",
        "timeout" => "The reader did not close within the allowed time.",
        "unparsed_or_out_of_scope_record" => "Some events could not be read or fell outside the observation scope.",
        "unparsed_stream_record" => "The log reader returned records in an unrecognized format.",
        _ => "The log reader reported an unspecified coverage gap.",
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn summary(observation: &Value, issues: &[Value]) -> String {
    if !issues.is_empty() {
        let mut headline = if issues.len() == 1 {
            "One issue type needs review.".to_owned()
        } else {
            format!("{} issue types need review.", issues.len())
        };
        if observation["enumeration"] != "complete" {
            headline += " Coverage was incomplete.";
        }
        return headline;
    }
    if observation["availability"] != "available" {
        return "The live log stream was unavailable. The evidence was insufficient for an assessment.".into();
    }
    if observation["enumeration"] != "complete" {
        return "The available events did not match the review rules. Coverage was incomplete.".into();
    }
    if observation["retained_records"].as_u64() == Some(0) {
        return "No events matched the stream filter during this observation.".into();
    }
    "No observed events matched the review rules during this window.".into()
}

fn finding(case: &Value) -> Value {
    let matched = case["matched_records"].as_u64().unwrap_or(0);
    let mut count = if matched == 1 {
        "1 matching record.".to_owned()
    } else {
        format!("{matched} matching records.")
    };
    let shown = list(&case["evidence_refs"]).len() as u64;
    if shown < matched {
        count += &format!(" The evidence table shows {shown} records, including the first and last.");
    }
    let window = format!(
        "First observed {}. Last observed {}.",
        text(&case["first_observed_at"]),
        text(&case["last_observed_at"])
    );
    json!({
        "text": format!("{}. {} {} confidence in the interpretation of this signal. {count} {window} {}",
            text(&case["title"]), text(&case["assessment"]), text(&case["confidence"]), text(&case["next_step"])),
        "source_refs": list(&case["evidence_refs"]).iter()
            .map(|r| format!("Record {}", r["locator"].as_i64().unwrap_or(0) + 1)).collect::<Vec<_>>(),
    })
}

fn evidence_rows(refs: &[Value], evidence: &Map<String, Value>) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for reference in refs {
        let record = &evidence.get(&fingerprint(reference)).context("missing resolved evidence")?["record"];
        let fields = &record["fields"];
        let logger = ["process", "messageType"]
            .iter()
            .filter_map(|k| fields[*k].as_str().filter(|v| !v.is_empty()))
            .collect::<Vec<_>>()
            .join(" · ");
        let earliest = text(&record["time"]["earliest"]).replace('T', " ");
        let event_time = earliest.strip_suffix('Z').unwrap_or(&earliest).to_owned();
        rows.push(vec![
            format!("Record {}", reference["locator"].as_i64().unwrap_or(0) + 1),
            event_time,
            logger,
            fields["indicator"].as_str().unwrap_or("No review rule matched").to_owned(),
        ]);
    }
    rows.sort_by(|a, b| (&a[1], &a[0]).cmp(&(&b[1], &b[0])));
    Ok(rows.into_iter().map(|r| json!(r)).collect())
}

/// The report document for the shared web-report template.
pub fn document(report: &Value, evidence: &Map<String, Value>) -> Result<Value> {
    let observation = &report["observation"];
    let cases = list(&report["cases"]);
    let coverage_status = if observation["enumeration"] == "complete" {
        "Complete within the selected scope"
    } else if observation["availability"] == "available" {
        "Partial"
    } else {
        "Unavailable"
    };
    let acquisition = &observation["acquisition"];
    let mut assessment = Vec::new();
    if !cases.is_empty() {
        assessment.push(json!({"type": "findings", "items": cases.iter().map(finding).collect::<Vec<_>>()}));
    } else if matches!(coverage_status, "Partial" | "Unavailable") {
        assessment.push(json!({"type": "paragraph", "text": "Check the capture gaps in Coverage before interpreting the empty issue list."}));
    }
    assessment.push(json!({"type": "paragraph",
        "text": "This review covers the events visible during this window. A log signal leaves malicious intent and system-wide safety undetermined."}));
    let mut refs: Vec<Value> = cases.iter().flat_map(|c| list(&c["evidence_refs"]).to_vec()).collect();
    if refs.is_empty() {
        refs = list(&observation["recent_record_refs"]).to_vec();
    }
    let rows = evidence_rows(&refs, evidence)?;
    let mut evidence_blocks = Vec::new();
    if !rows.is_empty() {
        evidence_blocks.push(json!({"type": "table",
            "caption": if cases.is_empty() { "Sample of the most recent observed log records." }
                       else { "Retained log metadata supporting the assessment, ordered by event time." },
            "columns": ["Record", "Time (UTC)", "Source", "Matched indicator"], "rows": rows}));
    }
    evidence_blocks.push(json!({"type": "paragraph",
        "text": "Evidence JSON in the output folder contains exact timestamps, subsystem and category when available, record locators, SHA-256 digests and the acquisition receipt. Message text, arguments and full process paths are discarded."}));
    let processes = list(&observation["processes"]).iter().map(text).collect::<Vec<_>>().join(", ");
    let mut coverage = vec![json!({"type": "table", "columns": ["Measure", "Observed"], "rows": [
        ["Coverage", coverage_status],
        ["Capture started (UTC)", acquisition["earliest"]],
        ["Capture ended (UTC)", if acquisition["latest"].is_string() { acquisition["latest"].clone() } else { json!("Unknown") }],
        ["Requested duration", format!("{} seconds", observation["requested_duration_seconds"])],
        ["Watched processes", processes],
        ["Stream filter", "Gatekeeper and application integrity indicators, plus fault-level messages"],
        ["Retained log records", observation["retained_records"]],
    ]})];
    for gap in list(&observation["gaps"]) {
        coverage.push(json!({"type": "warning", "text": gap_label(text(gap))}));
    }
    coverage.push(json!({"type": "paragraph",
        "text": "macOS may redact or omit messages. Coverage applies only to the selected log signals during the observed window."}));
    Ok(json!({
        "schema_version": "mn.report_document.v1",
        "title": "Mac security report",
        "identity": "Live system log observation",
        "summary": summary(observation, cases),
        "sections": [
            {"id": "assessment", "title": "Assessment", "blocks": assessment},
            {"id": "evidence", "title": "Evidence", "blocks": evidence_blocks},
            {"id": "coverage", "title": "Coverage", "blocks": coverage},
        ],
    }))
}

/// Resolve a record locator against the pinned, hash-verified scan batch.
fn resolve(reference: &Value, pinned: &Value, scans: &[Value]) -> Result<Value> {
    let index = list(&pinned["receipts"])
        .iter()
        .position(|r| r["revision"] == reference["scan_revision"])
        .context("required claim has unavailable source support")?;
    let scan = &scans[index];
    let source = list(&scan["sources"])
        .iter()
        .find(|s| {
            s["source_id"] == reference["source_id"]
                && reference.get("scope").is_none_or(|scope| s["scope"] == *scope)
        })
        .context("required claim has unavailable source support")?;
    let records = list(&source["records"]);
    let locator = reference["locator"].as_i64().context("invalid evidence locator")?;
    ensure!(
        -1 <= locator && locator < records.len() as i64,
        "required claim has unavailable source support"
    );
    let receipt: Map<String, Value> = source
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "records")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(json!({
        "status": "retained",
        "record": if locator >= 0 { records[locator as usize].clone() } else { Value::Null },
        "source_receipt": receipt,
        "scan_id": scan["scan_id"],
        "scan_sha256": fingerprint(scan),
        "acquisition": scan["acquisition"],
    }))
}

fn add(files: &mut Map<String, Value>, reference: Value) -> Result<Value> {
    let path = reference["path"].as_str().context("invalid output receipt")?.to_owned();
    files.insert(path, reference.clone());
    Ok(reference)
}

pub fn publish(investigated: &Value) -> Result<Value> {
    store::beacon(1, "Projecting the security evidence report");
    let mut report = store::read(&investigated["analysis"], "mac_security_analysis", Some("analysis.json"))?;
    if report.get("observation").is_none() {
        bail!("The Wasm investigator publishes live log observations only");
    }
    let (pinned, scans) = history::pinned(&investigated["revision_artifact"])?;
    let report_id = format!(
        "assessment-v4-{}",
        fingerprint(&json!([report["graph_revision"], report["policy_version"], report["completeness"]["limits"]]))
    );
    let mut references: Vec<Value> = list(&report["cases"]).iter().flat_map(|c| list(&c["evidence_refs"]).to_vec()).collect();
    references.push(report["observation"]["receipt_ref"].clone());
    references.extend(list(&report["observation"]["recent_record_refs"]).iter().cloned());
    let mut evidence = Map::new();
    for reference in &references {
        evidence.insert(fingerprint(reference), resolve(reference, &pinned, &scans)?);
    }
    // A retry reuses the sealed assessment, so the published report cannot drift.
    let sealed_path = format!("mac/reports/{report_id}.json");
    report = match store::optional(&sealed_path)? {
        Some(sealed) => sealed,
        None => {
            report["report_id"] = report_id.clone().into();
            report["report_document"] = document(&report, &evidence)?;
            store::commit(&sealed_path, "mac_security_report", &report)?;
            report
        }
    };
    let mut published = report.clone();
    published["output_files"] = json!([
        {"kind": "final_artifact", "path": "final_artifact.json"},
        {"kind": "evidence", "path": "evidence.json"},
        {"kind": "report", "path": "report.md"},
    ]);
    let rendered = web_report::render(&report["report_document"].to_string()).map_err(anyhow::Error::msg)?;
    let mut files = Map::new();
    let final_artifact = add(&mut files, store::commit("final_artifact.json", "json", &published)?)?;
    let evidence_ref = add(&mut files, store::commit("evidence.json", "json", &Value::Object(evidence))?)?;
    let markdown = add(&mut files, store::write_text("report.md", "markdown", &rendered.markdown)?)?;
    let preview = add(&mut files, store::write_text("web/index.html", "html", &rendered.html)?)?;
    let ui: Value = serde_json::from_str(
        &artifacts::static_report("web/index.html", text(&preview["sha256"]), "Mac security report")
            .map_err(anyhow::Error::msg)?,
    )?;
    let web_ui = add(&mut files, store::commit("web_ui.json", "json", &ui)?)?;
    store::beacon(2, "Publishing the security report");
    artifacts::publish(&Value::Object(files.clone()).to_string()).map_err(anyhow::Error::msg)?;
    Ok(json!({
        "report_id": report["report_id"],
        "case_count": list(&report["cases"]).len(),
        "final_artifact": final_artifact,
        "evidence": evidence_ref,
        "report": markdown,
        "preview": preview,
        "web_ui": web_ui,
        "published_files": {"schema_version": "mn.published_files/v1", "files": files},
    }))
}
