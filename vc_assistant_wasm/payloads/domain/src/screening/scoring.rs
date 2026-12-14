//! Preserve the identity and exact coverage of deterministic scoring branches across the parallel join.
use super::*;
use mirror_neuron::skills::scoring_framework as scoring;
use serde_json::Map;

pub fn branch(upstream: &Value, score_ref: &Value, role: &str) -> Result<(Value, Value)> {
    let base = packet(upstream)?["state"].clone();
    let state = store::checkpoint(&base, "research_reconciler")?;
    let r = wit::import_result(score_ref, artifacts::import_block)?;
    let computed = store::read(&r, "block_result", Some("wit/calculate-scores/result.json"))?;
    ensure!(
        computed["base"] == base,
        "scores belong to another research snapshot"
    );
    let companies = state["fact_tables"]
        .as_object()
        .context("missing reconciled facts")?;
    let scores = computed["scores"]
        .as_object()
        .context("missing calculated scores")?;
    ensure!(
        scores.keys().eq(companies.keys()),
        "scored company coverage changed"
    );
    let method = policy()["scorers"][role]
        .as_str()
        .context("unknown scorer")?;
    let mut selected = Map::new();
    let mut refs = Vec::new();
    for (company, table) in companies {
        let method_score = &scores[company][method];
        ensure!(
            method_score["method_id"] == method,
            "score belongs to a different method"
        );
        let id = slug(company);
        let reference = store::view(
            &format!("method_scores_by_method/{method}/{id}.json"),
            method_score,
        )?;
        store::view(
            &format!("company_fact_tables_by_method/{method}/{id}.json"),
            table,
        )?;
        refs.push(reference);
        selected.insert(company.clone(), method_score.clone());
    }
    let index = store::view(&format!("method_score_indexes/{method}.json"), &json!(refs))?;
    let out = json!({"method":method,"processed_company_count":selected.len(),"skipped_company_count":list(&state["queue"]).len()-selected.len(),"method_scores_artifact":index});
    Ok((
        json!({"branch":{"role":role,"method":method,"base":base,"calculated":r,"scores":selected},"review_context":reviews::review_context(&state)}),
        out,
    ))
}
pub fn audit(upstream: &Value, _inv: &Invocation) -> Result<(Value, Value)> {
    let roles = policy()["scorers"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let branches = store::branches(upstream, &roles)?;
    let base = &branches[0].2["branch"]["base"];
    let calculated = &branches[0].2["branch"]["calculated"];
    let computed = store::read(
        calculated,
        "block_result",
        Some("wit/calculate-scores/result.json"),
    )?;
    ensure!(
        &computed["base"] == base,
        "audit received different scoring inputs"
    );
    let mut state = store::checkpoint(base, "research_reconciler")?;
    let companies: Vec<_> = state["fact_tables"]
        .as_object()
        .context("missing audited facts")?
        .keys()
        .cloned()
        .collect();
    let mut by_company = json!({});
    for (role, r, b) in &branches {
        let branch = &b["branch"];
        let method = text(&policy()["scorers"][role]);
        ensure!(
            &branch["base"] == base
                && &branch["calculated"] == calculated
                && branch["method"] == method,
            "scoring branch identity mismatch"
        );
        let results = branch["scores"]
            .as_object()
            .context("missing specialist scores")?;
        ensure!(
            results.keys().eq(companies.iter()),
            "specialist company coverage mismatch"
        );
        for (company, score) in results {
            ensure!(
                score["method_id"] == method && score == &computed["scores"][company][method],
                "specialist changed a calculated score"
            );
            by_company[company][method] = score.clone();
        }
        state["scoring_branches"][role] = r.clone();
        store::merge_reviews(&mut state, b, role);
    }
    let required = roles
        .iter()
        .map(|r| text(&policy()["scorers"][r]).to_owned())
        .collect::<Vec<_>>();
    let mut indexes = Vec::new();
    for company in &companies {
        let methods = &by_company[company];
        let facts = &state["fact_tables"][company];
        let evidence = store::read(&state["evidence"][company], "vc_company_evidence", None)?;
        let summary = &evidence["company_evidence_summary"];
        let audit = decode(scoring::audit_method_scores(
            &methods.to_string(),
            Some(&required),
        ))?;
        let scored = methods
            .as_object()
            .unwrap()
            .values()
            .filter_map(|m| m["score"].as_f64())
            .collect::<Vec<_>>();
        let average = if scored.is_empty() {
            None
        } else {
            Some(((scored.iter().sum::<f64>() / scored.len() as f64) * 100.).round() / 100.)
        };
        let item = list(&state["queue"])
            .iter()
            .find(|i| i["company_name"] == company.as_str())
            .context("unknown scored company")?;
        let mut a = evidence.clone();
        for key in [
            "investment_score",
            "evidence_quality_score",
            "confidence_band",
            "recommendation",
            "dimension_scores",
            "score_caps",
        ] {
            a[key] = summary[key].clone();
        }
        for (k,v) in json!({"company_name":company,"company_slug":slug(company),"composite_score":summary["investment_score"],"method_average_score":average,"methods":methods,
            "method_score_appendix":methods,"method_count":required.len(),"fact_table":facts,"audit":audit,"report_only":true,"processing_status":"new_or_changed",
            "cached_from_previous_run":false,"cache_policy":item["cache_policy"],"research_plan":state["cached"]["research_plans"][company],
            "research_reconciliation":state["cached"]["reconciliations"][company],"research_ledger":state["cached"]["research_ledgers"][company],
            "agent_tool_trace":state["cached"]["agent_tool_traces"][company],"evidence_summary":{"document_count":facts["raw_counts"]["document_count"],
            "source_count":facts["raw_counts"]["research_source_count"],"substantive_source_count":facts["raw_counts"]["substantive_source_count"],"missing_methods":audit["insufficient_evidence_methods"]}}).as_object().unwrap(){a[k]=v.clone();}
        let id = slug(company);
        let r = commit(&format!("vc/analyses/{id}.json"), "vc_company_analysis", &a)?;
        state["cached"]["analyses"][company] = r;
        indexes.push(store::view(&format!("analyses/{id}.json"), &a)?);
        store::view(&format!("audit_findings/{id}.json"), &audit)?;
    }
    let mut summaries = Vec::new();
    for (company, r) in state["cached"]["analyses"]
        .as_object()
        .context("missing company analyses")?
    {
        let a = store::read(r, "vc_company_analysis", None)?;
        summaries.push(json!({"company_slug":slug(company),"methods":a["methods"],"evidence_summary":a["evidence_summary"]}));
    }
    state["method_coverage"] = decode(scoring::build_method_coverage(
        &json!(summaries).to_string(),
        Some("company_slug"),
    ))?;
    let r = store::view("audited_analysis_index.json", &json!(indexes))?;
    Ok((
        state,
        json!({"processed_company_count":companies.len(),"audited_analysis_index":r}),
    ))
}
