//! Inspect the Mac, then collect a bounded live window of selected security log events.
use crate::mirror_neuron::skills::macos_logs;
use crate::signals::{PROCESSES, signal_for};
use crate::store::{self, call, fingerprint, hash, list};
use crate::{policy, posture};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use chrono::{DateTime, FixedOffset, SecondsFormat, Timelike, Utc};
use mn_sdk_worker::Invocation;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const LEVELS: [&str; 4] = ["Default", "Info", "Error", "Fault"];
const MESSAGE_TYPES: [&str; 1] = ["fault"];
const MESSAGE_FRAGMENTS: [&str; 5] = [
    "Terminating process due to Gatekeeper rejection:",
    "GK eval - was allowed: 0",
    "signature validation failed",
    "validation failed because of missing trust and/or authorization",
    " not valid: Error Domain=AppleMobileFileIntegrityError Code=",
];

/// Python `datetime.isoformat()` for UTC, with the `+00:00` suffix written as `Z`.
pub fn iso(stamp: DateTime<Utc>) -> String {
    let stamp = stamp.with_nanosecond(stamp.nanosecond() / 1000 * 1000).unwrap_or(stamp);
    let format = if stamp.nanosecond() == 0 { SecondsFormat::Secs } else { SecondsFormat::Micros };
    stamp.to_rfc3339_opts(format, true)
}

pub fn now() -> String {
    iso(Utc::now())
}

/// Python `datetime.fromisoformat` for timezone-aware values, including `log` NDJSON timestamps.
pub fn timestamp(value: &str) -> Result<DateTime<FixedOffset>> {
    let normalized = value.replace('Z', "+00:00");
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(stamp) = DateTime::parse_from_str(&normalized, format) {
            return Ok(stamp);
        }
    }
    bail!("log event time lacks a timezone")
}

fn metadata(value: &str) -> bool {
    static PATTERN: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r"\A[A-Za-z0-9_.:-]{1,128}\z").unwrap())
        .is_match(value)
}

fn record(line: &[u8], epoch: &str, start: DateTime<FixedOffset>, end: DateTime<FixedOffset>) -> Result<Value> {
    let value: Value = serde_json::from_slice(line)?;
    let stamp = timestamp(value["timestamp"].as_str().context("missing time")?)?;
    ensure!(start <= stamp && stamp <= end, "log event is outside this observation window");
    let image = value["processImagePath"].as_str().context("missing process")?;
    let process = image.rsplit('/').next().unwrap_or(image);
    ensure!(PROCESSES.contains(&process), "log event is outside the selected process scope");
    let time = stamp.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
    let mut fields = Map::new();
    fields.insert("process".into(), process.into());
    fields.insert("log_record_sha256".into(), hash(line).into());
    for key in ["subsystem", "category"] {
        if let Some(text) = value[key].as_str().filter(|t| metadata(t)) {
            fields.insert(key.into(), text.into());
        }
    }
    let level = value["messageType"].as_str();
    if let Some(level) = level.filter(|l| LEVELS.contains(l)) {
        fields.insert("messageType".into(), level.into());
    }
    if let Some((signal, indicator)) = signal_for(image, value["eventMessage"].as_str(), level) {
        fields.insert("signal".into(), signal.into());
        fields.insert("indicator".into(), indicator.into());
    }
    Ok(json!({
        "kind": "event",
        "entity": format!("logger-{}", fingerprint(&json!([epoch, process]))),
        "capability": "diagnostic_event",
        "claim_class": "observed",
        "fields": fields,
        "time": {"earliest": time, "latest": time},
    }))
}

fn is_space(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c')
}

/// Normalize the host's observation into one retained source with explicit coverage.
pub fn source(observed: &Value, epoch: &str, started: &str, ended: &str) -> Result<Value> {
    let limits = policy();
    let (start, end) = (timestamp(started)?, timestamp(ended)?);
    let mut gaps: Vec<Value> = list(&observed["gaps"]).to_vec();
    if end < start {
        gaps.push("clock_changed".into());
    }
    let data = base64::engine::general_purpose::STANDARD
        .decode(observed["data_base64"].as_str().context("missing log data")?)
        .context("invalid log data")?;
    let max_records = limits["max_log_records"].as_u64().unwrap_or(2000) as usize;
    let mut records = Vec::new();
    let mut digests = HashSet::new();
    for line in data.split(|b| *b == b'\n') {
        if line.iter().all(is_space) {
            continue;
        }
        let Ok(record) = record(line, epoch, start, end) else {
            gaps.push("unparsed_or_out_of_scope_record".into());
            continue;
        };
        let digest = record["fields"]["log_record_sha256"].as_str().unwrap_or_default().to_owned();
        if digests.contains(&digest) {
            continue;
        }
        if records.len() >= max_records {
            gaps.push("record_limit".into());
            break;
        }
        records.push(record);
        digests.insert(digest);
    }
    let availability = observed["availability"].clone();
    let mut enumeration = observed["enumeration"].clone();
    if availability == "available" && !gaps.is_empty() {
        enumeration = "partial".into();
    }
    let mut seen = HashSet::new();
    gaps.retain(|gap| seen.insert(gap.to_string()));
    Ok(json!({
        "source_id": "unified-security-log",
        "source_name": "macOS unified log stream",
        "scope": "system",
        "requested_path": "macOS unified log stream",
        "collection_mode": "live",
        "parser_version": "unified-log-stream-v1",
        "capabilities": ["diagnostic_event"],
        "consistency": "non_atomic",
        "acquisition": {"earliest": started, "latest": if end >= start { json!(ended) } else { Value::Null }},
        "requested_duration_seconds": limits["observation_seconds"],
        "processes": PROCESSES,
        "filter": {"message_fragments": MESSAGE_FRAGMENTS, "message_types": MESSAGE_TYPES},
        "availability": availability,
        "enumeration": enumeration,
        "records": records,
        "gaps": gaps,
    }))
}

/// A host epoch identifies the Mac and user that the connection observed.
fn epoch(observed: &Value) -> Result<String> {
    let epoch = observed["host_epoch_id"]
        .as_str()
        .filter(|e| {
            e.strip_prefix("mac-logs-")
                .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .context("The Mac log connection did not identify the local host. Start this co-worker on a Mac.")?;
    Ok(epoch.to_owned())
}

fn acquire(scan_id: &str) -> Result<Value> {
    let inspected_from = now();
    let inspected = posture::inspect();
    let inspected_to = now();
    store::beacon(2, "Watching live Mac security logs");
    let started = now();
    let observed = call(
        macos_logs::observe,
        &json!({"duration_seconds": policy()["observation_seconds"]}),
    )?;
    let ended = now();
    let epoch = epoch(&observed)?;
    let source = source(&observed, &epoch, &started, &ended)?;
    let acquisition = json!({"earliest": inspected_from, "latest": source["acquisition"]["latest"]});
    let mut sources = posture::sources(inspected.as_ref(), &epoch, &inspected_from, &inspected_to);
    sources.push(source);
    Ok(json!({
        "host_epoch_id": epoch,
        "scan_id": scan_id,
        "acquisition": acquisition,
        "sources": sources,
        "self_activity": {"kind": "mac_security_acquisition", "runtime": "wasmtime"},
    }))
}

pub fn capture(inv: &Invocation) -> Result<Value> {
    store::beacon(1, "Checking Mac security settings and software");
    // A retried step replays its committed batch instead of observing a second window.
    let scans = match store::optional("scan_batch.json")? {
        Some(scans) => scans,
        None => json!([acquire(inv.run_id()?)?]),
    };
    let batch = list(&scans);
    ensure!(
        !batch.is_empty() && batch.iter().all(|s| s["host_epoch_id"] == batch[0]["host_epoch_id"]),
        "all scans must belong to one local host epoch"
    );
    let reference = store::commit("scan_batch.json", "mac_security_scans", &scans)?;
    Ok(json!({"scan_count": batch.len(), "scan_batch": reference}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(time: &str, image: &str, message: &str, level: &str) -> String {
        json!({"timestamp": time, "processImagePath": image, "eventMessage": message,
               "messageType": level, "subsystem": "com.apple.security", "category": "bad value!"})
        .to_string()
    }

    #[test]
    fn python_timestamps_parse_and_format() {
        assert_eq!(iso(DateTime::parse_from_rfc3339("2026-01-02T03:04:05Z").unwrap().into()), "2026-01-02T03:04:05Z");
        assert_eq!(
            iso(DateTime::parse_from_rfc3339("2026-01-02T03:04:05.120000Z").unwrap().into()),
            "2026-01-02T03:04:05.120000Z"
        );
        let stamp = timestamp("2026-01-02 03:04:05.123456-0700").unwrap();
        assert_eq!(stamp.with_timezone(&Utc).to_rfc3339(), "2026-01-02T10:04:05.123456+00:00");
        assert!(timestamp("2026-01-02T03:04:05").is_err());
    }

    #[test]
    fn source_redacts_dedupes_and_marks_gaps() {
        let ok = line("2026-01-02 10:00:01.000001+0000", "/usr/libexec/syspolicyd",
            "Terminating process due to Gatekeeper rejection: /private/secret", "Default");
        let outside = line("2026-01-02 10:00:01.000001+0000", "/usr/bin/other", "x", "Fault");
        let data = format!("{ok}\n{ok}\n{outside}\nnot json\n\n");
        let observed = json!({"availability": "available", "enumeration": "complete", "gaps": [],
            "data_base64": base64::engine::general_purpose::STANDARD.encode(data)});
        let epoch = format!("mac-logs-{}", "a".repeat(64));
        let source = source(&observed, &epoch, "2026-01-02T10:00:00Z", "2026-01-02T10:02:00Z").unwrap();
        let records = source["records"].as_array().unwrap();
        assert_eq!(records.len(), 1);
        let fields = &records[0]["fields"];
        assert_eq!(fields["signal"], "gatekeeper_block");
        assert_eq!(fields["subsystem"], "com.apple.security");
        assert!(fields.get("category").is_none());
        assert!(!records[0].to_string().contains("secret"));
        assert_eq!(records[0]["time"]["earliest"], "2026-01-02T10:00:01.000001Z");
        assert_eq!(source["gaps"], json!(["unparsed_or_out_of_scope_record"]));
        assert_eq!(source["enumeration"], "partial");
        assert_eq!(
            records[0]["entity"],
            format!("logger-{}", fingerprint(&json!([epoch, "syspolicyd"])))
        );
    }
}
