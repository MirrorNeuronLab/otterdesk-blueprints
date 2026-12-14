//! Document conversion, redaction, immutable source records, and incremental packet admission.
use super::*;
use mirror_neuron::{blueprints::company_packets, sdk::workflow_context, skills::docs_to_markdown};
use regex::Regex;
use serde_json::Map;
use std::collections::{BTreeMap, BTreeSet};

fn redact(source: &str) -> String {
    static RULES: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            (
                r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}",
                "[REDACTED-EMAIL]",
            ),
            (r"\b\d{3}[- ]?\d{2}[- ]?\d{4}\b", "[REDACTED-SSN]"),
            (
                r"(?:\+?1[-.\s]?)?\(?\b\d{3}\)?[-.\s]?\d{3}[-.\s]?\d{4}\b",
                "[REDACTED-PHONE]",
            ),
        ]
        .map(|(s, replace)| (Regex::new(s).unwrap(), replace))
        .into()
    });
    rules.iter().fold(source.to_owned(), |s, (r, replacement)| {
        r.replace_all(&s, *replacement).into_owned()
    })
}
fn company_for(file: &Value, groups: &[Value], body: &str) -> Result<String> {
    let relative = text(&file["relative_path"]);
    let group = groups
        .iter()
        .find(|g| list(&g["source_refs"]).contains(&file["path"]))
        .context("source is outside declared company packets")?;
    if !relative.contains('/') {
        static LABEL: OnceLock<Regex> = OnceLock::new();
        if let Some(value) = LABEL
            .get_or_init(|| {
                Regex::new(r"(?im)^[ \t]*(?:company|startup)[ \t]*[:-][ \t]*([^\r\n]+)").unwrap()
            })
            .captures(body)
        {
            return Ok(value[1].trim().chars().take(80).collect());
        }
    }
    Ok(text(&group["company_name"]).to_owned())
}
pub fn extract(mut state: Value, inv: &Invocation) -> Result<(Value, Value)> {
    let mut records: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut sources = Vec::new();
    let groups = list(&state["packets"]);
    for f in list(&state["files"]) {
        beacon("Converting a captured document");
        let sha = f["sha256"].as_str().context("missing source digest")?;
        let suffix = text(&f["suffix"]);
        let name = text(&f["relative_path"]);
        let base = digest(&json!([sha, suffix]));
        let path = format!("vc/markdown/{base}.json");
        let converted = if let Some(c) = optional(&path)? {
            c
        } else {
            let c = call(
                docs_to_markdown::convert,
                &json!({"content_ref":f["content_ref"],"suffix":suffix}),
            )?;
            ensure!(
                c["complete"] == true && c["original_sha256"] == sha,
                "incomplete or mismatched document conversion"
            );
            let markdown = c["markdown"]
                .as_str()
                .context("conversion returned no Markdown")?;
            ensure!(
                c["markdown_sha256"] == store::hash(markdown.as_bytes()),
                "invalid converted Markdown digest"
            );
            json!({"markdown":redact(markdown),"original_sha256":sha,"extraction_method":c["extraction_method"],"warnings":c["warnings"]})
        };
        let r = commit(&path, "vc_markdown", &converted)?;
        let markdown = text(&converted["markdown"]);
        let company = company_for(f, groups, markdown)?;
        let display = name.rsplit('/').next().unwrap_or(name);
        let mut record = json!({"path":f["path"],"filename":display,"source_relative_path":name,"company_name":company,"sha256":sha,"suffix":suffix,
            "text_preview":markdown.chars().take(1200).collect::<String>(),"character_count":markdown.chars().count(),"extraction_method":converted["extraction_method"],
            "markdown_reused":false,"ocr_required":false,"warnings":converted["warnings"],"markdown_artifact":r,"source_ref":f["artifact"]});
        if inv.config["source_context_enabled"] == true {
            let response = call(
                workflow_context::index_document,
                &json!({"documents":[{
                "name":format!("inputs/{name}.md"),"content_ref":r,"text_field":"markdown","original_ref":f["artifact"]}]}),
            )?;
            if response["status"] != "disabled" {
                let indexed = &response["documents"][0];
                ensure!(
                    response["status"] == "indexed"
                        && indexed["name"] == format!("inputs/{name}.md")
                        && indexed["markdown_sha256"] == store::hash(markdown.as_bytes())
                        && indexed["document"]["revision"].is_string(),
                    "source corpus receipt differs from converted document"
                );
                record["context_source"] = indexed["document"].clone();
            }
        }
        sources.push(json!({"relative_path":name,"original":f["artifact"],"markdown":r,"context_source":record["context_source"]}));
        records.entry(company).or_default().push(record);
    }
    if records.is_empty() {
        records.insert("Sample Startup".into(), vec![]);
    }
    let mut ids = BTreeSet::new();
    for name in records.keys() {
        ensure!(
            ids.insert(slug(name)),
            "company names collide in the output folder"
        );
    }
    let counts = json!({"company_count":records.len(),"document_count":sources.len()});
    state["records"] = json!(records);
    state["source_files"] = json!(sources);
    store::view("company_records.json", &state["records"])?;
    Ok((state, counts))
}
pub fn normalize(mut state: Value, inv: &Invocation) -> Result<(Value, Value)> {
    let old = call(workflow_context::read_state, &json!({"key":"vc-watch"}))?;
    let mut packets = Vec::new();
    let mut layers = Map::new();
    let mut count = 0;
    let previous = old["value"]["watch_state"].clone();
    let mut cached = Map::new();
    for (company, records) in state["records"]
        .as_object()
        .context("missing converted records")?
    {
        let id = slug(company);
        let mut files: Vec<_> = list(records)
            .iter()
            .map(|r| (text(&r["source_relative_path"]), text(&r["sha256"])))
            .collect();
        files.sort_unstable();
        let fingerprint = store::hash(
            files
                .iter()
                .map(|(p, h)| format!("{p}:{h}"))
                .collect::<Vec<_>>()
                .join("\n")
                .as_bytes(),
        );
        packets.push(json!([
            company,
            id,
            fingerprint,
            list(records).iter().map(|r| &r["path"]).collect::<Vec<_>>()
        ]));
        let evidence = evidence::layer(
            company,
            list(records),
            &[],
            text(&inv.config["fund_profile"]),
            text(&state["started_at"]),
        )?;
        count += list(&evidence["claim_records"]).len();
        layers.insert(
            company.clone(),
            commit(
                &format!("vc/evidence/local/{id}.json"),
                "vc_company_evidence",
                &evidence,
            )?,
        );
        store::view(&format!("company_evidence/{id}.json"), &evidence)?;
    }
    let queue = call(
        company_packets::build_queue,
        &json!({"packets":packets,"previous_state":previous,"force_reprocess":state["force_reprocess"]}),
    )?;
    let mut skipped = 0;
    for entry in list(&queue) {
        if entry["status"] == "unchanged_skipped" {
            let name = text(&entry["company_name"]);
            let id = slug(name);
            let key = previous["companies"][&id]["analysis_key"]
                .as_str()
                .context("missing cached company key")?;
            let saved = call(workflow_context::read_state, &json!({"key":key}))?;
            let mut analysis = saved["value"].clone();
            ensure!(analysis.is_object(), "cached analysis missing");
            analysis["cached_from_previous_run"] = true.into();
            analysis["processing_status"] = "unchanged_skipped".into();
            analysis["cache_policy"] = entry["cache_policy"].clone();
            ensure!(
                analysis["company_name"] == name,
                "cached analysis belongs to another company"
            );
            let r = commit(
                &format!("vc/cache/reused/{id}.json"),
                "vc_company_analysis",
                &analysis,
            )?;
            cached.insert(name.to_owned(), r);
            skipped += 1;
        }
    }
    let output = json!({"normalized_claim_count":count,"processed_company_count":list(&queue).len()-skipped,"skipped_company_count":skipped});
    state["evidence"] = layers.into();
    state["queue"] = queue;
    state["watch_etag"] = old["etag"].clone();
    state["cached"] = json!({"analyses":cached,"research_plans":{},"research_ledgers":{},"agent_tool_traces":{},"reconciliations":{}});
    store::view("company_work_queue.json", &state["queue"])?;
    Ok((state, output))
}
