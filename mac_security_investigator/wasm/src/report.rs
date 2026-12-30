//! Seal the assessment, resolve its exact support and publish the web report.
use crate::history;
use crate::mirror_neuron::{run::artifacts, skills::web_report};
use crate::posture::{self, Posture};
use crate::store::{self, fingerprint, list};
use crate::{changes, settings};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};

fn gap_label(gap: &str) -> &'static str {
    match gap {
        "byte_limit" => "The capture reached its byte limit.",
        "clock_changed" => "The system clock moved backward during capture.",
        "diagnostic_limit" => "The reader produced too much diagnostic output.",
        "file_limit" | "file_malformed" | "file_unreadable" => "A file could not be read.",
        "file_missing" | "value_missing" => "macOS has not recorded this value.",
        "inspection_unavailable" => "The Mac inspection did not run. Check that its skill is installed on this Mac.",
        "item_limit" => "There were more items than one scan can hold.",
        "log_reader_failed" => "The macOS log reader stopped with an error.",
        "log_reader_missing" => "The macOS log reader was unavailable.",
        "permission_denied" => "macOS did not allow access.",
        "record_limit" => "The capture reached its retained-record limit.",
        "requires_macos" => "This needs macOS.",
        "results_hidden" | "visibility_unverified" => "macOS hid the open ports from this co-worker.",
        "signature_unknown" => "The developer of some apps could not be read.",
        "stream_count_mismatch" => "The stream receipt count differed from the number of events read.",
        "stream_dropped_events" => "macOS reported dropped events.",
        "stream_ended_without_receipt" => "The stream stopped before confirming completion.",
        "time_limit" | "timeout" => "The check did not finish within the allowed time.",
        "tool_failed" | "tool_missing" => "A macOS tool was unavailable or failed.",
        "unparsed_or_out_of_scope_record" => "Some events could not be read or fell outside the observation scope.",
        "unparsed_stream_record" => "The log reader returned records in an unrecognized format.",
        "unrecognized_output" => "macOS answered in a format this version does not recognize.",
        _ => "An unspecified gap was reported.",
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|c| c.to_uppercase().collect::<String>() + letters.as_str()).unwrap_or_default()
}

fn yes(value: &Value) -> &'static str {
    if *value == true { "Yes" } else { "No" }
}

/// The name shown for a record beside a finding, in the inventory and in Evidence.
fn label(reference: &Value) -> String {
    let item = posture::section(text(&reference["source_id"])).map_or("Record", |s| s.item);
    format!("{item} {}", reference["locator"].as_i64().unwrap_or(0) + 1)
}

fn rating(risk: &Value) -> (&'static str, &'static str) {
    match text(&risk["level"]) {
        "high" => ("High risk", "Fix the high findings first."),
        "medium" => ("Needs attention", "Nothing is rated high, but some protection is missing."),
        "low" => ("Low risk", "Nothing I checked is rated high or medium."),
        _ => ("Not rated", "I could not read the security settings."),
    }
}

fn summary(report: &Value) -> String {
    let risk = &report["risk"];
    let (name, _) = rating(risk);
    let counts = &risk["counts"];
    let listed = ["high", "medium", "low"]
        .iter()
        .filter(|s| count(&counts[**s]) > 0)
        .map(|s| format!("{} {s}", counts[*s]))
        .collect::<Vec<_>>();
    let mut line = match listed.as_slice() {
        [] => format!("{name}. No findings."),
        [one] => format!("{name}. Findings: {one}."),
        [rest @ .., last] => format!("{name}. Findings: {} and {last}.", rest.join(", ")),
    };
    if risk["coverage_complete"] != true {
        line += " Some checks were incomplete. See Coverage.";
    }
    line
}

/// An ISO time to the second. The evidence keeps the exact value.
fn clock(time: &Value) -> String {
    match time.as_str().and_then(|t| t.get(..19)) {
        Some(t) => t.replace('T', " ") + " UTC",
        None => "an unknown time".into(),
    }
}

fn finding(case: &Value) -> Value {
    let mut found = text(&case["assessment"]).to_owned();
    if case["first_observed_at"].is_string() {
        let matched = count(&case["matched_records"]);
        found += &format!(
            " {matched} matching {}, from {} to {}.",
            if matched == 1 { "record" } else { "records" },
            clock(&case["first_observed_at"]),
            clock(&case["last_observed_at"])
        );
    }
    json!({
        "text": format!("{}: {}\nFound: {found}\nWhy it matters: {}\nWhat to do: {}\nConfidence: {}",
            capital(text(&case["severity"])), text(&case["title"]), text(&case["impact"]),
            text(&case["next_step"]), text(&case["confidence"])),
        "source_refs": list(&case["evidence_refs"]).iter().map(label).collect::<Vec<_>>(),
    })
}

fn assessment(report: &Value) -> Vec<Value> {
    let risk = &report["risk"];
    let cases = list(&report["cases"]);
    let changes = &report["changes"];
    let settings = &risk["settings"];
    let (name, meaning) = rating(risk);
    let judged = count(&settings["passed"]) + count(&settings["failed"]) + count(&settings["review"]);
    let mut blocks = vec![
        json!({"type": "metric", "label": "Overall", "value": name, "qualification": meaning}),
        json!({"type": "metric", "label": "High findings", "value": risk["counts"]["high"].to_string()}),
        json!({"type": "metric", "label": "Medium findings", "value": risk["counts"]["medium"].to_string()}),
        json!({"type": "metric", "label": "Settings passed", "value": format!("{} of {judged}", settings["passed"])}),
        json!({"type": "metric", "label": "Changes",
            "value": if changes["status"] == "ready" { list(&changes["items"]).len().to_string() } else { "Not compared".into() },
            "qualification": if changes["status"] == "first_scan" { "This is the first scan." } else { "Since your last scan" }}),
    ];
    if risk["coverage_complete"] != true {
        blocks.push(json!({"type": "warning", "text": "I could not check everything. Coverage lists what is missing."}));
    }
    if cases.is_empty() {
        blocks.push(json!({"type": "paragraph", "text": "No check matched a risk rule."}));
    } else {
        blocks.push(json!({"type": "findings", "items": cases.iter().map(finding).collect::<Vec<_>>()}));
    }
    blocks.push(json!({"type": "paragraph",
        "text": "A finding means that this Mac is more exposed. It does not prove that something is malicious, and a low rating does not prove that this Mac is safe. I changed nothing."}));
    blocks
}

fn change_blocks(changes: &Value) -> Vec<Value> {
    let paragraph = |text: String| vec![json!({"type": "paragraph", "text": text})];
    let items = list(&changes["items"]);
    match text(&changes["status"]) {
        "first_scan" => return paragraph("This is the first scan. The next one shows what changed.".into()),
        "ready" => {}
        _ => return vec![json!({"type": "warning", "text": "I could not read the previous scan, so changes are unknown."})],
    }
    let since = format!("Compared with the scan of {}.", text(&changes["compared_with"]));
    if items.is_empty() {
        return paragraph(format!("{since} Nothing changed in the sections I could read both times."));
    }
    let row = |c: &Value| {
        let kind = posture::SECTIONS.iter().find(|s| s.key == text(&c["section"])).map_or("", |s| s.name);
        json!([c["change"], kind, c["name"], c["before"].as_str().unwrap_or("–"), c["after"].as_str().unwrap_or("–")])
    };
    vec![json!({"type": "table", "caption": since, "columns": ["Change", "Type", "Name", "Before", "Now"],
        "rows": items.iter().map(row).collect::<Vec<_>>()})]
}

fn setting_blocks(posture: &Posture, now: &str) -> Vec<Value> {
    let rows: Vec<Value> = settings::judged(posture, now)
        .into_iter()
        .map(|(locator, id, name, value, outcome)| {
            json!([label(&posture.reference("settings", locator)), name, settings::shown(id, value), outcome.label()])
        })
        .collect();
    if rows.is_empty() {
        return vec![json!({"type": "warning", "text": "I could not read the security settings."})];
    }
    vec![json!({"type": "table", "columns": ["Ref", "Setting", "Value", "Result"], "rows": rows})]
}

fn software_blocks(posture: &Posture) -> Vec<Value> {
    let place = |scope: &Value| match text(scope) {
        "system_daemon" => "All accounts, full control",
        "system_agent" => "All accounts",
        _ => "This account",
    };
    let table = |key: &str, caption: &str, columns: &[&str], row: &dyn Fn(&Value) -> Vec<Value>| {
        let rows: Vec<Value> = posture
            .items(key)
            .map(|(locator, item)| {
                let mut cells = vec![json!(label(&posture.reference(key, locator)))];
                cells.extend(row(item));
                cells.into()
            })
            .collect();
        if rows.is_empty() {
            let read = posture.available(key) && posture.source(key)["enumeration"] == "complete";
            return json!({"type": "paragraph", "text": format!("{caption}: {}", if read { "none found." } else { "not fully checked. See Coverage." })});
        }
        json!({"type": "table", "caption": caption, "columns": columns, "rows": rows})
    };
    vec![
        table("startup_items", "Software that starts automatically", &["Ref", "Name", "Runs for", "Program", "Developer"],
            &|i| vec![i["label"].clone(), place(&i["scope"]).into(),
                Some(text(&i["program"])).filter(|p| !p.is_empty()).unwrap_or("None").into(), changes::signer(i).into()]),
        table("applications", "Apps", &["Ref", "Name", "Version", "Developer"],
            &|i| vec![i["name"].clone(), i["version"].clone(), changes::signer(i).into()]),
        table("browser_extensions", "Browser extensions", &["Ref", "Name", "Browser", "From the store", "Access"],
            &|i| vec![Some(text(&i["name"])).filter(|n| !n.is_empty()).unwrap_or(text(&i["id"])).into(),
                i["browser"].clone(), yes(&i["from_store"]).into(), changes::access(i).into()]),
        table("system_extensions", "System extensions", &["Ref", "Name", "Identifier", "Developer ID"],
            &|i| vec![i["name"].clone(), i["bundle_id"].clone(), i["team"].clone()]),
        table("network_listeners", "Ports open to other devices", &["Ref", "Program", "Port", "On every network"],
            &|i| vec![i["process"].clone(), i["port"].clone(), yes(&i["every_network"]).into()]),
    ]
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
            label(reference),
            event_time,
            logger,
            fields["indicator"].as_str().unwrap_or("No review rule matched").to_owned(),
        ]);
    }
    rows.sort_by(|a, b| (&a[1], &a[0]).cmp(&(&b[1], &b[0])));
    Ok(rows.into_iter().map(|r| json!(r)).collect())
}

fn coverage_word(source: &Value) -> &'static str {
    match (text(&source["availability"]), text(&source["enumeration"])) {
        ("available", "complete") => "Complete",
        ("available", _) => "Partial",
        ("denied", _) => "Blocked by macOS",
        _ => "Not checked",
    }
}

fn coverage_blocks(report: &Value) -> Vec<Value> {
    let observation = &report["observation"];
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    for source in list(&report["coverage"]) {
        let live = source["source_id"] == observation["source_id"];
        let name = if live { "Live security log" } else { text(&source["source_name"]) };
        let records = if live { &observation["retained_records"] } else { &source["retained_records"] };
        rows.push(json!([name, coverage_word(source), records]));
        for gap in list(&source["gaps"]) {
            let line = format!("{name}: {}", gap_label(text(gap)));
            if !warnings.contains(&line) {
                warnings.push(line);
            }
        }
    }
    let mut blocks = vec![json!({"type": "table", "columns": ["Section", "Status", "Items read"], "rows": rows})];
    blocks.extend(warnings.into_iter().map(|w| json!({"type": "warning", "text": w})));
    if list(&report["coverage"]).iter().any(|s| s["source_id"] == "posture-browser-extensions" && s["availability"] == "denied") {
        blocks.push(json!({"type": "paragraph",
            "text": "macOS protects browser data. Check extensions yourself on your browser's extensions page."}));
    }
    let window = &observation["acquisition"];
    blocks.push(json!({"type": "paragraph", "text": format!(
        "I watched {} in the live log for {} seconds, from {} to {}. I kept Gatekeeper, app integrity and fault events.",
        list(&observation["processes"]).iter().map(text).collect::<Vec<_>>().join(" and "),
        observation["requested_duration_seconds"], clock(&window["earliest"]), clock(&window["latest"]))}));
    blocks.push(json!({"type": "paragraph",
        "text": "Not checked: files for malware, Safari extensions, login items that apps manage in System Settings, scheduled jobs of other accounts, ports opened by other accounts, passwords, and your router."}));
    blocks
}

/// The report document for the shared web-report template.
pub fn document(report: &Value, evidence: &Map<String, Value>, posture: &Posture, now: &str) -> Result<Value> {
    let observation = &report["observation"];
    let logged: Vec<Value> = list(&report["cases"]).iter().flat_map(|c| list(&c["evidence_refs"]).to_vec())
        .filter(|r| r["source_id"] == observation["source_id"]).collect();
    let sample = logged.is_empty();
    let refs = if sample { list(&observation["recent_record_refs"]).to_vec() } else { logged };
    let rows = evidence_rows(&refs, evidence)?;
    let mut events = Vec::new();
    if rows.is_empty() {
        events.push(json!({"type": "paragraph", "text": match (coverage_word(observation), count(&observation["retained_records"])) {
            ("Complete", 0) => "macOS logged no matching security events while I watched.",
            ("Complete", _) => "No logged event matched a rule.",
            _ => "The live log was not fully available. See Coverage.",
        }}));
    } else {
        events.push(json!({"type": "table",
            "caption": if sample { "The most recent events. None matched a rule." } else { "Events behind the findings, in time order." },
            "columns": ["Ref", "Time (UTC)", "Source", "Event"], "rows": rows}));
    }
    events.push(json!({"type": "paragraph",
        "text": "evidence.json in the output folder holds the exact records and digests. I discard log messages and startup arguments, because they can hold private data."}));
    Ok(json!({
        "schema_version": "mn.report_document.v1",
        "title": "Mac security report",
        "identity": format!("Scan of {}", clock(&observation["acquisition"]["earliest"])),
        "summary": summary(report),
        "sections": [
            {"id": "assessment", "title": "Assessment", "blocks": assessment(report)},
            {"id": "changes", "title": "Changes", "blocks": change_blocks(&report["changes"])},
            {"id": "settings", "title": "Settings", "blocks": setting_blocks(posture, now)},
            {"id": "software", "title": "Software", "blocks": software_blocks(posture)},
            {"id": "events", "title": "Security events", "blocks": events},
            {"id": "coverage", "title": "Coverage", "blocks": coverage_blocks(report)},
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
        bail!("Expected an assessment with a live log observation");
    }
    let (pinned, scans) = history::pinned(&investigated["revision_artifact"])?;
    let report_id = format!(
        "assessment-v5-{}",
        fingerprint(&json!([report["graph_revision"], report["policy_version"], report["completeness"]["limits"]]))
    );
    let mut references: Vec<Value> = list(&report["cases"]).iter().flat_map(|c| list(&c["evidence_refs"]).to_vec()).collect();
    references.push(report["observation"]["receipt_ref"].clone());
    references.extend(list(&report["observation"]["recent_record_refs"]).iter().cloned());
    references.extend(list(&report["coverage"]).iter().map(|c| c["receipt_ref"].clone()).filter(Value::is_object));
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
            let scan = scans.last().context("missing current scan")?;
            let now = scan["acquisition"]["latest"].as_str().context("missing scan time")?;
            let revision = report["graph_revision"].clone();
            report["report_document"] = document(&report, &evidence, &Posture::new(scan, &revision), now)?;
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
    let previous = store::optional("posture_previous.json")?.unwrap_or(Value::Null);
    if !changes::save(&investigated["baseline"], &previous) {
        // The report is already published. The next scan compares with the older baseline.
        store::beacon(3, "Kept the earlier scan as the baseline for changes");
    }
    Ok(json!({
        "report_id": report["report_id"],
        "case_count": list(&report["cases"]).len(),
        "risk": report["risk"],
        "final_artifact": final_artifact,
        "evidence": evidence_ref,
        "report": markdown,
        "preview": preview,
        "web_ui": web_ui,
        "published_files": {"schema_version": "mn.published_files/v1", "files": files},
    }))
}
