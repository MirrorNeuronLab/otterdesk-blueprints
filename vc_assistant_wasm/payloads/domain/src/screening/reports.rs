//! Produce portable company dossiers, a batch report and a versioned incremental watch state.
use super::*;
use mirror_neuron::{
    sdk::workflow_context,
    skills::{client_report, docs_to_markdown, web_report},
};
use serde_json::Map;

fn add(files: &mut Map<String, Value>, r: Value) -> Result<()> {
    let path = r["path"]
        .as_str()
        .context("invalid output receipt")?
        .to_owned();
    if let Some(existing) = files.insert(path, r.clone()) {
        ensure!(existing == r, "two deliverables have the same path");
    }
    Ok(())
}
fn json_file(files: &mut Map<String, Value>, name: &str, value: &Value) -> Result<()> {
    add(files, commit(name, "json", value)?)
}
fn output_source(name: &str, original: &Value) -> Result<(Value, Value)> {
    let digest = original["sha256"]
        .as_str()
        .context("missing output digest")?;
    // The conversion skill takes binary inputs. Materialize the exact published JSON
    // bytes under their digest when the public output uses the committed-JSON contract.
    let input = if original["version"] == "mn.committed_json/v1" {
        let raw = artifacts::read(name, Some(digest)).map_err(anyhow::Error::msg)?;
        ensure!(
            store::hash(raw.as_bytes()) == digest,
            "published output changed"
        );
        store::write_text(&format!("vc/report-inputs/{digest}"), "source_bytes", &raw)?
    } else {
        original.clone()
    };
    let (_, ext) = name.rsplit_once('.').context("missing output extension")?;
    let converted = call(
        docs_to_markdown::convert,
        &json!({"suffix":format!(".{ext}"),"content_ref":input}),
    )?;
    let markdown = converted["markdown"]
        .as_str()
        .context("missing converted report")?;
    ensure!(
        converted["complete"] == true
            && converted["original_sha256"] == digest
            && converted["markdown_sha256"] == store::hash(markdown.as_bytes()),
        "invalid report conversion"
    );
    let source_name = format!("outputs/{name}.md");
    let reference = store::write_text(
        &format!("context_sources/{source_name}"),
        "output_source_markdown",
        markdown,
    )?;
    let request = json!({"name":source_name,"content_ref":reference,"original_ref":original,"alias":name,
        "extraction_method":converted["extraction_method"]});
    Ok((reference, request))
}
fn rendered(doc: &Value) -> Result<web_report::Rendered> {
    web_report::render(&doc.to_string()).map_err(anyhow::Error::msg)
}
fn table(id: &str, title: &str, columns: &[&str], rows: Vec<Value>) -> Value {
    json!({"id":id,"title":title,"blocks":[{"type":"table","columns":columns,"rows":rows}]})
}
fn dossier(a: &Value) -> Value {
    let methods = a["methods"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, m)| json!([id, m["status"], m["score"], m["status_reason"]]))
        .collect();
    let sources = list(&a["source_records"])
        .iter()
        .map(|s| json!([s["title"], s["source_type"], s["retrieved_at"], s["url"]]))
        .collect();
    let claims = list(&a["claim_records"])
        .iter()
        .map(|c| {
            json!([
                c["canonical_claim"],
                c["verification_status"],
                c["net_confidence"],
                list(&c["required_next_evidence"])
                    .iter()
                    .map(text)
                    .collect::<Vec<_>>()
                    .join(", ")
            ])
        })
        .collect();
    json!({"title":format!("{} screening report",text(&a["company_name"])),"identity":"VC Assistant","summary":format!("Evidence quality {} · {}. Review the sources and assumptions before deciding which claims to investigate.",a["evidence_quality_score"],text(&a["confidence_band"]).replace('_'," ")),
        "sections":[table("valuation","Seven valuation methods",&["Method","Status","Score","Basis"],methods),
        table("claims","Claims and open diligence questions",&["Claim","Status","Confidence","Evidence requested"],claims),
        table("sources","Dated evidence sources",&["Source","Type","Retrieved","Public URL"],sources)]})
}
fn analysis(value: &Value) -> Result<Value> {
    store::read(value, "vc_company_analysis", None)
}
pub fn companies(mut state: Value) -> Result<(Value, Value)> {
    let mut files = Map::new();
    let mut index = Vec::new();
    for entry in list(&state["queue"]) {
        let company = text(&entry["company_name"]);
        let id = slug(company);
        beacon("Rendering a company dossier");
        let mut a = analysis(&state["cached"]["analyses"][company])?;
        let sources: Vec<_> = a["research_ledger"]
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(_, v)| list(v).iter().cloned())
            .collect();
        let records = &state["records"][company];
        let warnings = sources
            .iter()
            .filter(|r| {
                matches!(
                    text(&r["status"]),
                    "failed" | "blocked" | "budget_exhausted" | "skill_unavailable"
                )
            })
            .collect::<Vec<_>>();
        a["evidence"] = records.clone();
        a["research_sources"] = json!(sources);
        a["warnings"] = json!(warnings);
        for (file, value) in [
            ("analysis", &a),
            ("method_scores", &a["methods"]),
            ("research_plan", &a["research_plan"]),
            ("agent_tool_trace", &a["agent_tool_trace"]),
            ("research_sources", &a["research_sources"]),
            ("sources", &a["research_sources"]),
            ("evidence", records),
            ("source_records", &a["source_records"]),
            ("evidence_items", &a["evidence_items"]),
            ("claims", &a["claim_records"]),
            ("evidence_graph", &a["evidence_graph"]),
            (
                "bayesian_claim_explanations",
                &a["bayesian_claim_explanations"],
            ),
            ("warnings", &a["warnings"]),
        ] {
            json_file(&mut files, &format!("{id}/{file}.json"), value)?;
        }
        for (folder, key) in [
            ("company_fact_tables", "fact_table"),
            ("research_ledgers", "research_ledger"),
            ("method_scores", "methods"),
            ("audit_findings", "audit"),
            ("evidence_items", "evidence_items"),
            ("claim_records", "claim_records"),
        ] {
            json_file(&mut files, &format!("{folder}/{id}.json"), &a[key])?;
        }
        let rendered = rendered(&dossier(&a))?;
        add(
            &mut files,
            store::write_text(&format!("{id}/analysis.md"), "markdown", &rendered.markdown)?,
        )?;
        index.push(json!({"company_name":company,"company_slug":id,"composite_score":a["composite_score"],"investment_score":a["investment_score"],"confidence_band":a["confidence_band"],
            "evidence_quality_score":a["evidence_quality_score"],"missing_methods":a["evidence_summary"]["missing_methods"],"processing_status":entry["status"],"cached_from_previous_run":a["cached_from_previous_run"],
            "cache_policy":entry["cache_policy"],"report_path":format!("{id}/analysis.md")}));
    }
    let n = index.len();
    state["report_files"] = files.into();
    state["company_index"] = json!({"blueprint_id":"vc_assistant_wasm","companies":index,"generated_at":state["started_at"]});
    Ok((state, json!({"company_count":n})))
}
pub fn prepare(state: Value, _inv: &Invocation) -> Result<(Value, Value)> {
    ensure!(
        list(&state["company_index"]["companies"]).len() == list(&state["queue"]).len(),
        "batch index is missing companies"
    );
    Ok((state, json!({})))
}
fn portable(value: &Value) -> Value {
    match value {
        Value::Object(_) if value["type"] == "artifact_ref" => {
            json!({"source_path":value["path"],"sha256":value["sha256"],"kind":value["kind"]})
        }
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| (k.clone(), portable(v)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(a) => Value::Array(a.iter().map(portable).collect()),
        other => other.clone(),
    }
}
pub fn publish(state: &mut Value, inv: &Invocation) -> Result<Value> {
    let run = inv.run_id()?;
    let mut files = state["report_files"]
        .as_object()
        .context("missing company output inventory")?
        .clone();
    let mut compact = Vec::new();
    let mut ledgers = Map::new();
    let mut cache = json!({"companies":{},"run_id":run});
    for entry in list(&state["queue"]) {
        let company = text(&entry["company_name"]);
        let id = slug(company);
        beacon("Preparing a company for the batch report");
        let a = analysis(&state["cached"]["analyses"][company])?;
        ledgers.insert(company.to_owned(), a["research_ledger"].clone());
        let mut row = a.clone();
        for key in [
            "evidence_items",
            "evidence_graph",
            "method_score_appendix",
            "bayesian_claim_explanations",
            "research_ledger",
            "fact_table",
            "truth_discovery",
        ] {
            row.as_object_mut().unwrap().remove(key);
        }
        row["claim_records"] = json!(
            list(&row["claim_records"])
                .iter()
                .take(8)
                .collect::<Vec<_>>()
        );
        row["source_records"] = json!(
            list(&row["source_records"])
                .iter()
                .take(12)
                .collect::<Vec<_>>()
        );
        row["analysis_path"] = format!("{id}/analysis.json").into();
        compact.push(row);
        let storage_key = format!(
            "vc-analysis-{}",
            &digest(&json!([company, entry["fingerprint"], run]))[..40]
        );
        let frozen = commit(&format!("vc/cache/{id}.json"), "job_state", &portable(&a))?;
        call(
            workflow_context::save_state,
            &json!({"key":storage_key,"expected_etag":null,"value_ref":frozen}),
        )?;
        cache["companies"][&id] = json!({"company_name":company,"fingerprint":entry["fingerprint"],"last_run_id":run,"analysis_key":storage_key});
    }
    let action_ledger = reviews::budget(json!({"action":"summary"}))?;
    let mut warnings = Vec::new();
    if action_ledger["exhausted"] == true {
        warnings.push(json!({"kind":"budget","status":"budget_exhausted","message":"The research action budget was exhausted."}));
    }
    let findings = state["actor_findings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (role, f) in &findings {
        if matches!(text(&f["status"]), "budget_exhausted" | "failed") {
            warnings.push(json!({"kind":"actor_review","actor_id":role,"status":f["status"]}));
        }
    }
    let research = decode(client_report::build_research_coverage(
        &json!(ledgers).to_string(),
    ))?;
    let methods = &state["method_coverage"];
    let quality = decode(client_report::build_artifact_quality_report(
        &json!(
            compact
                .iter()
                .map(|a| json!({"id":a["company_slug"],"status":a["audit"]["status"]}))
                .collect::<Vec<_>>()
        )
        .to_string(),
        None,
    ))?;
    let health = decode(client_report::build_run_health_report(
        Some(&json!({"artifact_quality":quality}).to_string()),
        Some(&json!(warnings).to_string()),
        None,
        None,
        None,
        Some("report_only"),
        None,
        Some(true),
    ))?;
    let index = &state["company_index"];
    let rows = list(&index["companies"])
        .iter()
        .map(|r| {
            json!([
                r["company_name"],
                r["investment_score"],
                r["evidence_quality_score"],
                r["confidence_band"],
                r["processing_status"]
            ])
        })
        .collect();
    let links=list(&index["companies"]).iter().map(|r|json!({"label":format!("{} dossier",text(&r["company_name"])),"path":r["report_path"]})).collect::<Vec<_>>();
    let doc = json!({"title":"VC heuristic company index","identity":"VC Assistant","summary":"Screening scores, evidence quality and open diligence questions for human review.",
        "sections":[table("companies","Company screening",&["Company","Screening score","Evidence quality","Confidence","Processing"],rows),
        {"id":"reports","title":"Company dossiers","blocks":[{"type":"attachments","items":links}]}]});
    let web = rendered(&doc)?;
    add(
        &mut files,
        store::write_text("company_index.md", "markdown", &web.markdown)?,
    )?;
    let web_ref = store::write_text("web/index.html", "html", &web.html)?;
    let ui = decode(artifacts::static_report(
        "web/index.html",
        text(&web_ref["sha256"]),
        "VC screening reports",
    ))?;
    add(&mut files, web_ref)?;
    let summary = client_report::render_run_summary(
        "VC screening run",
        &json!(compact).to_string(),
        Some("company_name"),
        Some("investment_score"),
    )
    .map_err(anyhow::Error::msg)?;
    add(
        &mut files,
        store::write_text("run_summary.md", "markdown", &summary)?,
    )?;
    let generated = state["started_at"].clone();
    let n = compact.len();
    let skipped = list(&state["queue"])
        .iter()
        .filter(|i| i["status"] == "unchanged_skipped")
        .count();
    let final_artifact = json!({"type":"vc_early_heuristic_analysis_reports","blueprint_id":"vc_assistant_wasm","run_id":run,"generated_at":generated,"report_only":true,"executive_summary":format!("Prepared screening reports for {n} companies. {skipped} unchanged packets reused their prior analysis."),
        "recommended_action":"review_scores_sources_and_assumptions_before_making_any_investment_decision","company_reports":compact,"company_count":n,"company_work_queue":state["queue"],
        "workflow_step_ids":policy()["steps"],"method_ids":policy()["scorers"].as_object().unwrap().values().collect::<Vec<_>>(),"method_coverage":methods,"research":{"coverage":research,"processed_company_count":n-skipped,"skipped_company_count":skipped},
        "actor_findings":findings,"research_warnings":warnings,"artifact_quality":quality,"run_health":health,"source_refs":["company_index.json","company_work_queue.json","action_ledger.json","research_coverage.json","method_coverage.json"]});
    let result = json!({"blueprint_id":"vc_assistant_wasm","run_id":run,"status":"completed","final_artifact":final_artifact});
    for (name, value) in [
        ("company_index.json", index),
        ("company_work_queue.json", &state["queue"]),
        ("action_ledger.json", &action_ledger),
        ("watch_state.json", &cache),
        ("research_coverage.json", &research),
        ("method_coverage.json", &methods),
        ("artifact_quality.json", &quality),
        ("run_health.json", &health),
        ("web_ui.json", &ui),
        ("final_artifact.json", &final_artifact),
        ("result.json", &result),
    ] {
        json_file(&mut files, name, value)?;
    }
    let watch = commit(
        "vc/cache/watch.json",
        "job_state",
        &json!({"watch_state":cache}),
    )?;
    if inv.config["source_context_enabled"] == true {
        let mut progress = progress_updates();
        let sources = files
            .iter()
            .filter(|(name, _)| {
                name.ends_with(".md") || name.ends_with(".json") || name.ends_with(".html")
            })
            .map(|(name, reference)| {
                let source = output_source(name, reference)?;
                progress("Converted a report for the source index");
                Ok(source)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut documents = Vec::with_capacity(sources.len());
        for (markdown, request) in sources {
            add(&mut files, markdown)?;
            documents.push(request);
        }
        let mut indexed = Vec::new();
        for batch in documents.chunks(32) {
            let response = call(
                workflow_context::index_document,
                &json!({"documents":batch}),
            )?;
            if response["status"] == "disabled" {
                break;
            }
            ensure!(
                response["status"] == "indexed"
                    && list(&response["documents"]).len() == batch.len(),
                "incomplete report source index"
            );
            for (document, receipt) in batch.iter().zip(list(&response["documents"])) {
                ensure!(
                    receipt["name"] == document["name"]
                        && receipt["markdown_sha256"] == document["content_ref"]["sha256"]
                        && receipt["document"]["revision"].is_string(),
                    "report source revision differs from its published bytes"
                );
                indexed.push(receipt.clone());
            }
        }
        json_file(
            &mut files,
            "context_sources/outputs.json",
            &json!({"sources":indexed}),
        )?;
    }
    call(
        workflow_context::save_state,
        &json!({"key":"vc-watch","expected_etag":state["watch_etag"],"value_ref":watch}),
    )?;
    beacon("Publishing the batch report");
    artifacts::publish(&json!(files).to_string()).map_err(anyhow::Error::msg)?;
    Ok(
        json!({"company_count":n,"processed_company_count":n-skipped,"skipped_company_count":skipped,"result":files["result.json"],"final_artifact":files["final_artifact.json"],"web_ui":ui}),
    )
}
