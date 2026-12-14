//! Decision-packet composition, report narrative and durable outputs
//! (ports of `reporting.py` and `web_report.py`).
use crate::case::{self, REVIEW_EFFECT};
use crate::llm::{self, Request};
use crate::mirror_neuron::run::artifacts;
use crate::mirror_neuron::skills::web_report;
use crate::py::{self, Obj, list, text, truthy};
use crate::review;
use crate::store;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub const BLUEPRINT_ID: &str = "procurement_manager_wasm";
pub const BLUEPRINT_NAME: &str = "Procurement Manager (Wasmtime)";
const CATEGORY: &str = "finance";
const OUTPUT_TYPE: &str = "procurement_manager_report";
const RECOMMENDATIONS: [&str; 5] = ["buy", "consider", "wait", "avoid", "insufficient_evidence"];
pub const BLOCKED_ACTIONS: [&str; 7] = [
    "buy_or_book", "pay_or_transfer_funds", "submit_application_or_offer", "contact_seller_provider_or_broker",
    "issue_purchase_order", "accept_supplier_quote", "sign_supplier_agreement",
];
const NARRATIVE_FIELDS: [&str; 4] = ["llm_generation", "llm_usage", "llm_warnings", "_llm_analysis_results"];
const CHECKPOINT: &str = "procurement/report-analysis.json";

fn arr(value: &Value) -> Vec<Value> {
    list(value).to_vec()
}

fn or_empty_obj(value: &Value) -> Value {
    py::or(value, &json!({})).clone()
}

fn build_final_artifact(state: &Value, warnings: &[Value], run_id: &str) -> Value {
    let inputs = &state["inputs"];
    let evidence = or_empty_obj(&state["evidence"]);
    let recommendation = or_empty_obj(&state["recommendation"]);
    let rag = or_empty_obj(&state["rag"]);
    let sources = arr(&state["sources"]);
    let request = or_empty_obj(&state["request"]);
    let mut refs: Vec<Value> = ["inputs.json", "events.jsonl", "result.json"].map(Value::from).to_vec();
    refs.extend(arr(&evidence["source_refs"]));
    refs.extend(arr(&rag["citations"]));
    refs.extend(sources.iter().filter(|s| truthy(&s["source_ref"])).map(|s| s["source_ref"].clone()));
    let description = py::text_or_empty(&inputs["item_description"]);
    let item = if description.is_empty() { "unspecified item".to_string() } else { description }.trim_end_matches('.').to_string();
    let documents: Vec<Value> = arr(&state["documents"])
        .into_iter()
        .map(|mut d| {
            if let Some(o) = d.as_object_mut() {
                o.shift_remove("text");
            }
            d
        })
        .collect();
    let mut knowledge = py::dict(&rag);
    knowledge.shift_remove("_rag_config");
    json!({
        "type": OUTPUT_TYPE, "schema_version": "mn.blueprint.procurement_manager.v1", "blueprint_id": BLUEPRINT_ID,
        "run_id": run_id, "status": "review_ready", "purchase_type": inputs["purchase_type"],
        "item_description": inputs["item_description"], "currency": py::or(&inputs["currency"], &json!("USD")),
        "executive_summary": format!("Research packet for {} purchase: {item}. Recommendation: {} with {} confidence.",
            text(&inputs["purchase_type"]), text(&recommendation["label"]), text(&recommendation["confidence"])),
        "recommended_action": recommendation["label"], "confidence": recommendation["confidence"],
        "recommendation_rationale": recommendation["rationale"],
        "intake_plan": or_empty_obj(&state["intake_plan"]), "request_source": request,
        "research_leads": arr(&request["research_links"]),
        "evidence": {"deterministic": evidence, "documents": documents, "public_sources": sources},
        "risk_flags": py::or(&recommendation["risk_flags"], &json!([])),
        "evidence_gaps": py::or(&recommendation["evidence_gaps"], &json!([])),
        "knowledge_rag": knowledge, "actor_findings": or_empty_obj(&state["actor_findings"]), "warnings": warnings,
        "next_steps": [
            "Refresh the preferred listing and request a written, all-in business quote for the exact configuration.",
            "Replace planning assumptions with approved company inputs and rerun low, base, and stress cases.",
            "Obtain technical-owner and procurement approval before issuing a purchase order or other commitment.",
        ],
        "source_refs": py::unique(refs),
        "review_boundary": {"review_required": true, "blocked_actions": BLOCKED_ACTIONS,
            "reason": "The assistant provides decision support only and does not perform purchase or booking actions."},
    })
}

static AMOUNT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d[\d,]*(?:\.\d+)?").expect("pattern"));

fn currency_amount(value: &Value) -> Option<f64> {
    if value.is_null() || value == "" {
        return None;
    }
    py::to_float(value).or_else(|| {
        let source = text(value);
        AMOUNT_RE.find(&source).and_then(|m| m.as_str().replace(',', "").parse().ok())
    })
}

fn currency(value: &Value, code: &str) -> String {
    match currency_amount(value) {
        Some(x) => format!("{code} {}", py::grouped(x, 2)),
        None => "Not quoted".into(),
    }
}

fn percent(value: &Value) -> String {
    currency_amount(value).map(|x| format!("{:.2}%", x * 100.0)).unwrap_or_else(|| "Not set".into())
}

fn unit_rate(value: &Value, code: &str) -> String {
    currency_amount(value).map(|x| format!("{code} {x:.4}")).unwrap_or_else(|| "Not set".into())
}

fn whole_or_repr(x: f64) -> String {
    if x.fract() == 0.0 && x.is_finite() { format!("{}", x as i64) } else { py::float_repr(x) }
}

fn business_days(value: &Value) -> String {
    match currency_amount(value) {
        None => "Verify with supplier".into(),
        Some(x) => format!("{} business {}", whole_or_repr(x), if x == 1.0 { "day" } else { "days" }),
    }
}

fn display_number(value: &Value) -> String {
    currency_amount(value).map(whole_or_repr).unwrap_or_else(|| "Verify".into())
}

fn build_procurement_summary(inputs: &Value, comparisons: &[Value], preferred_candidate: &Value) -> Value {
    let preferred = comparisons.iter().find(|c| &c["candidate_id"] == preferred_candidate).cloned().unwrap_or(json!({}));
    let tco = or_empty_obj(&preferred["tco"]);
    let landed = match tco.get("landed_acquisition_cost") {
        Some(v) => v.clone(),
        None => preferred["known_upfront_cost"].clone(),
    };
    let budget = inputs["budget"].clone();
    let budget_amount = currency_amount(&budget);
    let landed_amount = landed.as_f64();
    let status = match budget_amount {
        None => "not_set",
        Some(b) if landed_amount.is_some_and(|l| l <= b) => "within_budget",
        Some(_) => "over_budget_or_unverified",
    };
    let values: Vec<f64> = list(&preferred["scenario_analysis"]).iter().filter_map(|s| currency_amount(&s["risk_adjusted_npv_tco"])).collect();
    let low = values.iter().copied().reduce(f64::min).map(py::float).unwrap_or(Value::Null);
    let high = values.iter().copied().reduce(f64::max).map(py::float).unwrap_or(Value::Null);
    let headroom = budget_amount.zip(landed_amount).map(|(b, l)| py::float(py::round2(b - l))).unwrap_or(Value::Null);
    json!({
        "decision_status": "source_refresh_and_human_approval_required", "budget": budget, "budget_status": status,
        "preferred_candidate": preferred_candidate, "preferred_vendor": preferred["vendor"],
        "observed_base_price": tco["base_purchase_price"], "vendor_cash_cost": tco["vendor_cash_cost"],
        "landed_acquisition_cost": landed, "landed_budget_headroom": headroom, "known_upfront_cost": landed,
        "known_three_year_cost": preferred["known_three_year_cost"], "financial_npv_tco": tco["financial_npv_tco"],
        "risk_adjusted_npv_tco": tco["risk_adjusted_npv_tco"], "equivalent_annual_cost": tco["equivalent_annual_cost"],
        "risk_adjusted_cost_per_productive_hour": tco["risk_adjusted_cost_per_productive_hour"],
        "scenario_risk_adjusted_npv_low": low, "scenario_risk_adjusted_npv_high": high,
        "hard_constraints_passed": preferred["hard_constraints_passed"], "observed_at": preferred["observed_at"],
        "availability_status": preferred["availability_status"], "lead_time_business_days": preferred["lead_time_business_days"],
        "approval_checklist": [
            "Reopen every supplier source and confirm current price, stock, exact SKU/configuration, tax, fulfillment cost, and delivery date.",
            "Obtain a written business quote; a public listing is not a reserved price or inventory commitment.",
            "Confirm the exact configuration against technical requirements and obtain the technical owner's sign-off.",
            "Replace utilization, labor, downtime, maintenance, discount-rate, energy, and residual-value planning assumptions with approved company values.",
            "Confirm supplier warranty, return process, fulfillment responsibility, and support escalation path.",
            "Compare cash, financing, leasing, or rental only after complete, eligible transaction terms have been sourced.",
            "Obtain procurement approval before issuing a purchase order or making any commitment.",
        ],
    })
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn or_text(value: &Value, fallback: &str) -> String {
    let s = py::text_or_empty(value);
    if s.is_empty() { fallback.into() } else { s }
}

fn joined(value: &Value) -> String {
    list(value).iter().map(text).collect::<Vec<_>>().join(", ")
}

pub fn render_markdown(artifact: &Value) -> Result<String> {
    if artifact["procurement_case"].is_object() {
        return case::render_case_packet(&artifact["procurement_case"]);
    }
    let evidence = or_empty_obj(&artifact["evidence"]);
    let plan = or_empty_obj(&artifact["intake_plan"]);
    let summary = or_empty_obj(&artifact["procurement_summary"]);
    let comparisons = arr(&artifact["candidate_comparisons"]);
    let preferred = comparisons.iter().find(|c| c["candidate_id"] == artifact["preferred_candidate"]).cloned().unwrap_or(json!({}));
    let tco = or_empty_obj(&preferred["tco"]);
    let method = or_empty_obj(&preferred["tco_methodology"]);
    let code = or_text(&artifact["currency"], "USD");
    let horizon = if method["horizon_years"].is_null() { "Not recorded".to_string() } else { format!("{} years", text(&method["horizon_years"])) };
    let cost = |v: &Value| currency(v, &code);
    let generation = or_empty_obj(&artifact["llm_generation"]);
    let narrative = or_empty_obj(&artifact["report_narrative"]);
    let analysis = or_empty_obj(&artifact["analysis_interpretation"]);
    let risk = or_empty_obj(&artifact["risk_interpretation"]);
    let decision = or_empty_obj(&artifact["decision_analysis"]);
    let review = if truthy(&artifact["human_review"]) { artifact["human_review"].clone() } else { case::build_human_review(artifact) };
    let s = |k: &str| summary[k].clone();
    let gaps = arr(&artifact["evidence_gaps"]);
    let mut lines: Vec<String> = vec![
        "# Purchase review".into(), "".into(),
        format!("**Purchase brief:** {}", or_text(&artifact["item_description"], "Not specified")), "".into(),
        "## Decision brief".into(), "".into(),
        format!("**Recommendation:** {}. Human review required.", capitalize(&or_text(&artifact["recommended_action"], "Not assessed").replace('_', " "))),
        format!("**Proposed option:** {}", py::text_or_empty(py::or(py::or(&preferred["label"], &artifact["preferred_candidate"]), &json!("No eligible option")))),
        format!("**Supplier:** {}", or_text(&s("preferred_vendor"), "Not identified")),
        format!("**Confidence:** {}", text(&artifact["confidence"])), "".into(),
        or_text(&artifact["recommendation_rationale"], "No supported recommendation is available."), "".into(),
        format!("Comparison horizon: {horizon}. Currency: {code}. These modeled costs depend on the recorded planning assumptions."), "".into(),
        "| Cost basis | Amount | What it means |".into(), "| --- | ---: | --- |".into(),
        format!("| Landed acquisition | {} | Acquisition and deployment under the recorded assumptions |", cost(&s("landed_acquisition_cost"))),
        format!("| Lifecycle cost, present value | {} | Future modeled cash flows expressed in today's money |", cost(&s("financial_npv_tco"))),
        format!("| Risk-adjusted lifecycle cost | {} | Adds modeled disruption exposure; this is an estimate |", cost(&s("risk_adjusted_npv_tco"))),
        "".into(),
        format!("Source observed: {}. Current quote, stock and delivery still need confirmation.", or_text(&s("observed_at"), "Not recorded")),
        "".into(), "## Your next decision".into(), "".into(),
        format!("**{}**", text(&review["prompt"])), "".into(), text(&review["why_now"]), "".into(), text(&review["next_step"]), "".into(),
        REVIEW_EFFECT.into(), "".into(), "### Evidence to resolve before commitment".into(), "".into(),
    ];
    if gaps.is_empty() {
        lines.push("- Confirm the recorded source evidence and company planning assumptions.".into());
    } else {
        lines.extend(gaps.iter().map(|g| format!("- {}", text(g))));
    }
    lines.extend([
        "".into(), "## Executive summary".into(),
        py::text_or_empty(py::or(&narrative["executive_summary"], py::or(&artifact["executive_summary"], &json!("")))), "".into(),
        "## Decision rationale".into(),
        py::text_or_empty(py::or(&narrative["decision_rationale"], py::or(&artifact["recommendation_rationale"], &json!("")))), "".into(),
        "## Detailed cost and readiness".into(),
        format!("- Decision status: {}", or_text(&s("decision_status"), "human_review_required")),
        format!("- Preferred option: {}", or_text(&s("preferred_candidate"), "No eligible option")),
        format!("- Preferred supplier: {}", or_text(&s("preferred_vendor"), "Not identified")),
        format!("- Budget status: {}", or_text(&s("budget_status"), "not_set")),
        format!("- Observed base price: {}", cost(&s("observed_base_price"))),
        format!("- Landed acquisition cost: {}", cost(&s("landed_acquisition_cost"))),
        format!("- Landed-budget headroom: {}", cost(&s("landed_budget_headroom"))),
        format!("- Financial NPV TCO: {}", cost(&s("financial_npv_tco"))),
        format!("- Risk-adjusted NPV TCO: {}", cost(&s("risk_adjusted_npv_tco"))),
        format!("- Risk-adjusted equivalent annual cost: {}", cost(&s("equivalent_annual_cost"))),
        format!("- Risk-adjusted cost per productive hour: {}", cost(&s("risk_adjusted_cost_per_productive_hour"))),
        format!("- Scenario range, risk-adjusted NPV: {} to {}", cost(&s("scenario_risk_adjusted_npv_low")), cost(&s("scenario_risk_adjusted_npv_high"))),
        format!("- Source observed: {}", or_text(&s("observed_at"), "Timestamp missing")),
        format!("- Availability: {}", or_text(&s("availability_status"), "Verify with supplier")),
        format!("- Lead time: {}", business_days(&s("lead_time_business_days"))),
    ]);
    if generation["status"] == "completed_with_fallback" {
        lines.extend(["".into(), "> **LLM fallback warning:** One or more narrative sections used deterministic fallback text because model output was unavailable or failed validation. Numerical tables, hard gates, and rankings were not affected.".into()]);
    }
    lines.extend([
        "".into(), "## Financial interpretation".into(),
        or_text(py::or(&narrative["financial_interpretation"], &analysis["summary"]), "Deterministic tables are authoritative."), "".into(),
        "## Risk interpretation".into(),
        or_text(py::or(&narrative["risk_interpretation"], &risk["overall_posture"]), "See deterministic risk flags."), "".into(),
        "## Option comparison".into(),
        "| Option | Supplier | Observed price | Landed cost | Financial NPV | Risk-adjusted NPV | Risk-adjusted EAC | Hard gate |".into(),
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |".into(),
    ]);
    for c in &comparisons {
        let t = or_empty_obj(&c["tco"]);
        lines.push(format!("| {} | {} | {} | {} | {} | {} | {} | {} |",
            text(py::or(&c["label"], &c["candidate_id"])), or_text(&c["vendor"], "Not identified"),
            cost(&t["base_purchase_price"]), cost(&t["landed_acquisition_cost"]), cost(&t["financial_npv_tco"]),
            cost(&t["risk_adjusted_npv_tco"]), cost(&t["equivalent_annual_cost"]),
            if truthy(&c["hard_constraints_passed"]) { "Pass" } else { "Does not pass" }));
    }
    if comparisons.is_empty() {
        lines.push("| No structured options supplied | — | — | — | — | — | — | — |".into());
    }
    let tradeoffs = arr(py::or(&narrative["alternative_tradeoffs"], &decision["why_not_alternatives"]));
    if !tradeoffs.is_empty() {
        lines.extend(["".into(), "## Alternative tradeoffs".into()]);
        for item in tradeoffs.iter().filter(|i| i.is_object()) {
            lines.push(format!("- **{}:** {}", or_text(&item["candidate_id"], "Portfolio"),
                or_text(py::or(&item["interpretation"], &item["explanation"]), "See deterministic comparison.")));
        }
    }
    let points = arr(py::or(&narrative["negotiation_points"], &risk["negotiation_points"]));
    if !points.is_empty() {
        lines.extend(["".into(), "## Negotiation points".into()]);
        lines.extend(points.iter().map(|p| format!("- {}", text(p))));
    }
    let conditions = arr(py::or(&narrative["approval_conditions"], &decision["approval_conditions"]));
    if !conditions.is_empty() {
        lines.extend(["".into(), "## Approval conditions".into()]);
        lines.extend(conditions.iter().map(|p| format!("- {}", text(p))));
    }
    if preferred.as_object().is_some_and(|o| !o.is_empty()) {
        let m = |k: &str| method[k].clone();
        let excluded = joined(&tco["excluded_or_unpriced_costs"]);
        lines.extend([
            "".into(), "## Preferred option lifecycle cost analysis".into(),
            format!("- Model completeness: {}", or_text(&tco["model_status"], "Not assessed").replace('_', " ")),
            format!("- Vendor cash cost, including estimated tax: {}", cost(&tco["vendor_cash_cost"])),
            format!("- Internal implementation: {} ({} hours)", cost(&tco["internal_implementation_cost"]), display_number(&tco["internal_labor_hours"])),
            format!("- Planned annual energy: {} kWh / {}", display_number(&tco["annual_energy_kwh"]), cost(&tco["annual_energy_cost"])),
            format!("- Power planning inputs: {} W active component envelope and {} W idle", display_number(&tco["active_power_watts"]), display_number(&tco["idle_power_watts"])),
            format!("- Power evidence status: {}", or_text(&tco["power_measurement_status"], "No measurement status supplied")),
            format!("- Annual financial operating cost: {}", cost(&tco["annual_financial_operating_cost"])),
            format!("- Annual downtime exposure: {}", cost(&tco["annual_downtime_exposure"])),
            format!("- Expected year-{} residual value: {}", text(py::or(&m("horizon_years"), &json!(3))), cost(&tco["residual_value"])),
            format!("- Undiscounted lifecycle cost: {}", cost(&tco["undiscounted_lifecycle_cost"])),
            format!("- Excluded or unpriced items: {}", if excluded.is_empty() { "None recorded".to_string() } else { excluded }),
            "".into(), "### Planning assumptions".into(),
            format!("- Horizon: {} years; annual discount rate: {}", text(py::or(&m("horizon_years"), &json!("Not set"))), percent(&m("discount_rate"))),
            format!("- Sales-tax rate: {}; electricity: {}/kWh", percent(&m("tax_rate")), unit_rate(&m("electricity_rate_per_kwh"), &code)),
            format!("- Utilization: {} active plus {} idle hours/year", display_number(&m("active_hours_per_year")), display_number(&m("idle_hours_per_year"))),
            format!("- Loaded labor: {}/hour; downtime: {}/hour for {} hours/year", cost(&m("loaded_labor_cost_per_hour")),
                cost(&m("downtime_cost_per_hour")), display_number(&m("expected_downtime_hours_per_year"))),
            format!("- Maintenance reserve: {}/year; residual: {} of observed base price", cost(&m("annual_maintenance_reserve")), percent(&m("residual_value_percent"))),
            format!("- Methods applied: {}", joined(&m("methods"))),
        ]);
        lines.extend(["".into(), "### Scenario sensitivity".into(),
            "| Scenario | Financial NPV | Risk-adjusted NPV | Risk-adjusted EAC | Energy/year | Downtime/year | Residual |".into(),
            "| --- | ---: | ---: | ---: | ---: | ---: | ---: |".into()]);
        for sc in list(&preferred["scenario_analysis"]) {
            lines.push(format!("| {} | {} | {} | {} | {} | {} | {} |", text(&sc["name"]), cost(&sc["financial_npv_tco"]),
                cost(&sc["risk_adjusted_npv_tco"]), cost(&sc["equivalent_annual_cost"]), cost(&sc["annual_energy_cost"]),
                cost(&sc["annual_downtime_exposure"]), cost(&sc["residual_value"])));
        }
        lines.extend(["".into(), "### Acquisition funding method analysis".into(),
            "Funding-method amounts cover the supplier cash cost. Internal deployment and lifecycle costs remain outside this table and apply according to the selected structure.".into(),
            "".into(), "| Method | Status | Monthly payment | Nominal cash outflow | Present-value cost | Incremental PV vs cash |".into(),
            "| --- | --- | ---: | ---: | ---: | ---: |".into()]);
        for am in list(&preferred["acquisition_method_analysis"]) {
            let missing = joined(&am["missing_terms"]);
            let mut status = or_text(&am["status"], "unknown");
            if !missing.is_empty() {
                status = format!("{status}: {missing}");
            }
            lines.push(format!("| {} | {status} | {} | {} | {} | {} |", text(&am["method"]), cost(&am["monthly_payment"]),
                cost(&am["nominal_cash_outflow"]), cost(&am["present_value_cost"]), cost(&am["incremental_present_value_vs_cash"])));
        }
    }
    let det = &evidence["deterministic"];
    let det_get = |k: &str, default: Value| det.as_object().and_then(|o| o.get(k)).cloned().unwrap_or(default);
    let criteria = joined(&plan["decision_criteria"]);
    let unknowns = joined(&plan["unknowns"]);
    lines.extend([
        "".into(), "## Purchase decision frame".into(),
        format!("- Goal: {}", or_text(&plan["normalized_goal"], "Not specified")),
        format!("- Criteria: {}", if criteria.is_empty() { "Not specified".to_string() } else { criteria }),
        format!("- Unknowns: {}", if unknowns.is_empty() { "None recorded.".to_string() } else { unknowns }),
        "".into(), "## Evidence coverage".into(),
        format!("- Documents reviewed: {}", text(&det_get("document_count", json!(0)))),
        format!("- Live public-source refreshes completed in this run: {}", text(&det_get("public_source_count", json!(0)))),
        format!("- {}: {}", or_text(&det["price_evidence_label"], "Observed prices"), text(py::or(&det["observed_price_values"], &json!("Unknown")))),
        "".into(), "## Risk flags".into(),
    ]);
    let section = |lines: &mut Vec<String>, items: Vec<Value>, empty: &str| {
        if items.is_empty() {
            lines.push(format!("- {empty}"));
        } else {
            lines.extend(items.iter().map(|i| format!("- {}", text(i))));
        }
    };
    section(&mut lines, arr(&artifact["risk_flags"]), "None recorded by deterministic checks.");
    lines.extend(["".into(), "## Evidence gaps".into()]);
    section(&mut lines, gaps, "None recorded.");
    lines.extend(["".into(), "## Sources".into()]);
    section(&mut lines, arr(&artifact["source_refs"]), "No source references recorded.");
    lines.extend(["".into(), "## Next steps".into()]);
    lines.extend(list(&artifact["next_steps"]).iter().map(|i| format!("- {}", text(i))));
    lines.extend(["".into(), "## Approval checklist".into()]);
    lines.extend(list(&summary["approval_checklist"]).iter().map(|i| format!("- {}", text(i))));
    lines.extend(["".into(), "## Review boundary".into()]);
    let blocked = arr(&artifact["review_boundary"]["blocked_actions"]);
    let blocked = if blocked.is_empty() { BLOCKED_ACTIONS.map(Value::from).to_vec() } else { blocked };
    lines.extend(blocked.iter().map(|i| format!("- Do not: {}", text(i))));
    lines.extend(["".into(), "## Report details".into(), "".into(), format!("- Narrative status: {}", or_text(&generation["status"], "Not available"))]);
    lines.push("".into());
    Ok(lines.join("\n"))
}

fn artifact_quality(artifact: &Value) -> Value {
    let action = artifact["recommended_action"].as_str().unwrap_or("");
    let checks = json!([
        {"name": "recommendation_label_valid", "passed": RECOMMENDATIONS.contains(&action)},
        {"name": "source_refs_present", "passed": truthy(&artifact["source_refs"])},
        {"name": "review_boundary_present", "passed": truthy(&artifact["review_boundary"])},
        {"name": "evidence_gaps_explicit", "passed": artifact["evidence_gaps"].is_array()},
        {"name": "candidate_comparison_present", "passed": truthy(&artifact["candidate_comparisons"]) || truthy(&artifact["procurement_case"]["quote_outcomes"])},
        {"name": "procurement_summary_present", "passed": artifact["procurement_summary"].is_object()},
        {"name": "llm_generation_provenance_present", "passed": artifact["llm_generation"].is_object()},
        {"name": "report_narrative_present", "passed": artifact["report_narrative"].is_object()},
    ]);
    let passed = list(&checks).iter().all(|c| c["passed"] == true);
    json!({"schema_version": "mn.blueprint.artifact_quality.v1",
        "status": if passed { "usable_with_review" } else { "usable_with_review_warnings" }, "review_required": true,
        "quality_checks": checks, "warnings": py::or(&artifact["warnings"], &json!([]))})
}

/// `web_report.document`.
fn web_document(artifact: &Value) -> Value {
    let case = or_empty_obj(&artifact["procurement_case"]);
    let review = if truthy(&artifact["human_review"]) { artifact["human_review"].clone() } else { case::build_human_review(artifact) };
    let mut assessment = vec![
        json!({"type": "paragraph", "text": artifact["executive_summary"]}),
        json!({"type": "paragraph", "text": review["prompt"]}),
        json!({"type": "paragraph", "text": review["why_now"]}),
    ];
    if case["mode"] == "MOCK" {
        assessment.insert(0, json!({"type": "warning", "text": "Simulation with fictional suppliers and prices."}));
    }
    let has_case = case.as_object().is_some_and(|o| !o.is_empty());
    let mut evidence_blocks = vec![];
    if has_case {
        let rows: Vec<Value> = list(&case["quote_outcomes"]).iter().map(|q| {
            let cost = or_empty_obj(&q["cost"]);
            let subtotal = &cost["known_cost_over_comparison_horizon"];
            let status = if truthy(&q["comparable"]) { "Comparable".to_string() } else { or_text(&q["outcome"], "Unverified").replace('_', " ").to_lowercase() };
            let code = cost.get("currency").map(text).unwrap_or_default();
            let refs = joined(&q["evidence_refs"]);
            json!([py::or(&q["supplier_name"], &q["supplier_id"]), status,
                if subtotal.is_null() { "Not quoted".to_string() } else { format!("{code} {}", text(subtotal)).trim().to_string() },
                if refs.is_empty() { "No source recorded".to_string() } else { refs }])
        }).collect();
        evidence_blocks.push(if rows.is_empty() {
            json!({"type": "paragraph", "text": "The saved case contains no evaluated quotes."})
        } else {
            json!({"type": "table", "columns": ["Supplier", "Quote status", "Known horizon cost", "Source reference"], "rows": rows,
                "caption": "Quote outcomes in approval-packet.json"})
        });
    } else {
        let sources = arr(&artifact["evidence"]["public_sources"]);
        evidence_blocks.push(if sources.is_empty() {
            json!({"type": "paragraph", "text": "No public sources were recorded. Review the local evidence in evidence.json."})
        } else {
            let rows: Vec<Value> = sources.iter().take(40).map(|s| json!([
                text(py::or(py::or(&s["source_ref"], &s["url"]), &json!("Unspecified"))), or_text(&s["status"], "Not recorded")])).collect();
            json!({"type": "table", "columns": ["Source", "Recorded status"], "rows": rows,
                "caption": format!("Showing up to 40 of {} records in research_sources.json.", sources.len())})
        });
        let comparisons = arr(&artifact["candidate_comparisons"]);
        if !comparisons.is_empty() {
            let rows: Vec<Value> = comparisons.iter().take(40).map(|c| json!([
                or_text(&c["candidate_id"], "Unspecified"), c["vendor"], c["observed_at"], c["known_three_year_cost"]])).collect();
            evidence_blocks.push(json!({"type": "table", "columns": ["Option", "Vendor", "Observed", "Known three-year cost"], "rows": rows}));
        }
    }
    let gaps: Vec<Value> = arr(py::or(&case["limitations"], &artifact["evidence_gaps"])).into_iter().filter(Value::is_string).take(16).collect();
    let mut coverage: Vec<Value> = gaps.into_iter().map(|g| json!({"type": "paragraph", "text": g})).collect();
    coverage.push(json!({"type": "paragraph", "text": review["next_step"]}));
    coverage.push(json!({"type": "paragraph", "text": "Check source dates and unquoted terms before committing funds. This saved assessment cannot authorize a purchase."}));
    json!({"title": "Purchase review", "identity": py::or(&case["as_of"], &json!("Saved purchase evidence")), "sections": [
        {"id": "assessment", "title": "Assessment", "blocks": assessment},
        {"id": "evidence", "title": "Evidence", "blocks": evidence_blocks},
        {"id": "coverage", "title": "Coverage and next review", "blocks": coverage},
    ]})
}

fn published(value: &Value) -> String {
    py::dumps(value, py::PUBLISHED)
}

fn add(files: &mut Obj, reference: Value) -> Result<Value> {
    let path = reference["path"].as_str().context("invalid output receipt")?.to_owned();
    files.insert(path, reference.clone());
    Ok(reference)
}

/// Narrative state for a retry: the saved report analysis, if it matches this audit.
fn replay_analysis(state: &mut Value, audit: &Value) -> Result<()> {
    let Some(saved) = store::optional(CHECKPOINT)? else { return Ok(()) };
    let analysis = py::dict(&saved["analysis"]);
    ensure!(
        &saved["audit"] == audit
            && analysis.keys().all(|k| NARRATIVE_FIELDS.contains(&k.as_str()))
            && saved["digest"] == py::fingerprint(&json!({"audit": saved["audit"], "analysis": saved["analysis"]})),
        "Report analysis does not match the procurement audit checkpoint"
    );
    for (key, value) in analysis {
        state[key] = value;
    }
    Ok(())
}

pub fn publish_report(run_id: &str, config: &Value, audit: &Value, case_review: &Value) -> Result<Value> {
    let case_packet = review::reviewed_case_packet(case_review)?;
    let audit_ref = audit["state"].clone();
    let mut state = store::read(&audit_ref, "procurement_evidence", None)?;
    replay_analysis(&mut state, &audit_ref)?;
    let inputs = state["inputs"].clone();
    let mut warnings = arr(&state["document_warnings"]);
    warnings.extend(arr(&state["rag"]["warnings"]));
    warnings.extend(arr(&state["web_warnings"]));
    let mut fin = build_final_artifact(&state, &warnings, run_id);
    if let Some(packet) = &case_packet {
        fin["procurement_case"] = packet.clone();
    }
    let comparisons = arr(&state["candidate_comparisons"]);
    fin["candidate_comparisons"] = Value::Array(comparisons.clone());
    fin["preferred_candidate"] = state["recommendation"]["preferred_candidate"].clone();
    let mut refs = arr(&fin["source_refs"]);
    refs.extend(comparisons.iter().flat_map(|c| arr(&c["source_urls"])).filter(truthy));
    fin["source_refs"] = Value::Array(py::unique(refs));
    fin["procurement_summary"] = build_procurement_summary(&inputs, &comparisons, &fin["preferred_candidate"]);
    let settings = llm::analysis_settings(config);
    let (packet, metrics) = llm::candidate_analysis_packet(&comparisons, settings["max_candidates"].as_i64().unwrap_or(8) as usize);
    let decision = or_empty_obj(&state["decision_analysis"]);
    let risk = or_empty_obj(&state["risk_interpretation"]);
    let analysis = or_empty_obj(&state["analysis_interpretation"]);
    let payload = json!({
        "purchase": {"purchase_type": inputs["purchase_type"], "item_description": inputs["item_description"],
                     "budget": inputs["budget"], "priorities": py::or(&inputs["priorities"], &json!([]))},
        "authoritative_recommendation": {"label": fin["recommended_action"], "confidence": fin["confidence"],
            "preferred_candidate": fin["preferred_candidate"], "rationale": fin["recommendation_rationale"]},
        "procurement_summary": fin["procurement_summary"], "candidate_results": packet, "authoritative_metrics": metrics,
        "analysis_interpretation": analysis, "risk_interpretation": risk, "decision_analysis": decision,
        "deterministic_risk_flags": py::or(&fin["risk_flags"], &json!([])),
        "deterministic_evidence_gaps": py::or(&fin["evidence_gaps"], &json!([])),
        "allowed_source_refs": llm::allowed_source_refs(&state, &settings),
        "authority": {"rendering_is_deterministic": true, "numbers_hard_gates_ranking_and_recommendation_immutable": true,
                      "return_structured_narrative_not_markdown": true},
    });
    let posture = &risk["overall_posture"];
    let mut fallback = json!({
        "executive_summary": fin["executive_summary"],
        "decision_rationale": py::or(&fin["recommendation_rationale"], &json!("The deterministic recommendation requires human review.")),
        "financial_interpretation": py::or(&analysis["summary"], &json!("Deterministic lifecycle tables are authoritative; replace planning assumptions with approved business inputs before commitment.")),
        "risk_interpretation": if truthy(posture) {
            format!("The deterministic risk review has an {} posture and requires the listed verification before commitment.", text(posture))
        } else {
            "The deterministic risk flags and evidence gaps require review before commitment.".into()
        },
        "alternative_tradeoffs": list(&decision["why_not_alternatives"]).iter()
            .filter(|i| i.is_object() && truthy(&i["candidate_id"]))
            .map(|i| json!({"candidate_id": i["candidate_id"], "interpretation": i["explanation"]})).collect::<Vec<_>>(),
        "negotiation_points": arr(&risk["negotiation_points"]),
        "approval_conditions": arr(py::or(&decision["approval_conditions"], &fin["evidence_gaps"])),
        "source_refs": [],
    });
    for (k, v) in llm::validation_context(&state, &payload) {
        fallback[k] = v;
    }
    let mut full = payload.clone();
    full["output_contract"] = json!({
        "executive_summary": "string", "decision_rationale": "string", "financial_interpretation": "string",
        "risk_interpretation": "string", "alternative_tradeoffs": "list of candidate_id and interpretation",
        "negotiation_points": "list of strings", "approval_conditions": "list of strings",
        "source_refs": "list drawn from allowed_source_refs",
    });
    let narrative = llm::generate(&mut state, config, Request {
        agent_id: "purchase_report_writer", prompt_name: "purchase-report-narrative-task.md",
        payload: full, fallback, validator: llm::validate_report,
    })?;
    fin["executive_summary"] = py::or(&narrative["executive_summary"], &fin["executive_summary"]).clone();
    fin["analysis_interpretation"] = analysis.clone();
    fin["risk_interpretation"] = risk.clone();
    fin["decision_analysis"] = decision.clone();
    fin["report_narrative"] = narrative.clone();
    fin["llm_generation"] = or_empty_obj(&state["llm_generation"]);
    if let Some(packet) = &case_packet {
        let selected = packet["selected_supplier_id"].clone();
        let outcome = list(&packet["quote_outcomes"]).iter().find(|o| o["supplier_id"] == selected).cloned().unwrap_or(json!({}));
        let supplier = py::or(&outcome["supplier_name"], &selected).clone();
        let mut summary = format!("{}{}", if packet["mode"] == "MOCK" { "Simulation. " } else { "" },
            if truthy(&selected) { format!("{} has the lowest comparable known cost.", text(&supplier)) } else { "No supplier is ready for a purchase decision.".into() });
        let review = case::build_human_review(&fin);
        if review["stage"] == "review_outcome" {
            summary = format!("{summary} {}", text(&review["prompt"]));
        }
        let can_consider = truthy(&selected) && (!truthy(&packet["required_reviewers"]) || packet["review_status"] == "APPROVED");
        fin["status"] = packet["status"].clone();
        fin["recommended_action"] = if can_consider { "consider" } else { "wait" }.into();
        fin["preferred_candidate"] = selected.clone();
        fin["executive_summary"] = summary.clone().into();
        fin["recommendation_rationale"] = summary.clone().into();
        fin["next_steps"] = json!([review["next_step"]]);
        fin["human_review"] = review;
        let cost = or_empty_obj(&outcome["cost"]);
        fin["procurement_summary"] = json!({
            "decision_status": packet["status"], "review_status": packet["review_status"], "preferred_candidate": selected,
            "preferred_vendor": outcome["supplier_name"], "cash_due_at_order": cost["cash_due_at_order"],
            "known_cost_over_comparison_horizon": cost["known_cost_over_comparison_horizon"], "cost_label": cost["label"],
            "required_reviewers": py::or(&packet["required_reviewers"], &json!([])),
        });
        fin["report_narrative"]["executive_summary"] = summary.clone().into();
        fin["report_narrative"]["decision_rationale"] = summary.into();
        let mut refs = arr(&fin["source_refs"]);
        refs.extend(list(&packet["quote_outcomes"]).iter().flat_map(|o| arr(&o["evidence_refs"])));
        fin["source_refs"] = Value::Array(py::unique(refs));
    } else {
        fin["human_review"] = case::build_human_review(&fin);
    }
    let mut all_warnings = warnings.clone();
    all_warnings.extend(arr(&state["llm_warnings"]));
    fin["warnings"] = Value::Array(all_warnings);
    let mut refs = arr(&fin["source_refs"]);
    for section in [&analysis, &risk, &decision, &narrative] {
        refs.extend(arr(&section["source_refs"]).into_iter().filter(truthy));
    }
    fin["source_refs"] = Value::Array(py::unique(refs));
    let run_status = if state["llm_generation"]["status"] == "completed_with_fallback" { "completed_with_fallback" } else { "completed" };
    let llm_usage = or_empty_obj(&state["llm_usage"]);
    fin["llm_usage"] = llm_usage.clone();
    let mut analysis_fields = Obj::new();
    for key in NARRATIVE_FIELDS {
        if let Some(v) = state.get(key) {
            analysis_fields.insert(key.into(), v.clone());
        }
    }
    let saved = json!({"audit": audit_ref, "analysis": analysis_fields});
    if store::optional(CHECKPOINT)?.is_none() {
        let mut checkpoint = saved.clone();
        checkpoint["digest"] = py::fingerprint(&saved).into();
        store::commit(CHECKPOINT, "procurement_report_analysis", &checkpoint)?;
    }
    publish_documents(run_id, config, fin, &state, run_status, llm_usage)
}

fn publish_documents(run_id: &str, config: &Value, mut fin: Value, state: &Value, run_status: &str, llm_usage: Value) -> Result<Value> {
    store::beacon(2, "Publishing the purchase decision packet");
    let quality = artifact_quality(&fin);
    let warning_count = list(&fin["warnings"]).len();
    let health = json!({"schema_version": "mn.blueprint.run_health.v1",
        "status": if warning_count > 0 { "completed_with_warnings" } else { "completed" },
        "warning_count": warning_count, "llm": llm_usage});
    let case_packet = fin["procurement_case"].clone();
    let review_status = if case_packet.is_object() { text(&case_packet["review_status"]).to_lowercase() } else { "blocked_pending_review".into() };
    let ledger = json!([
        {"step": "purchase_intake", "status": "completed", "purchase_type": fin["purchase_type"]},
        {"step": "evidence_and_rag_review", "status": "completed", "source_refs": py::or(&fin["source_refs"], &json!([]))},
        {"step": "public_research", "status": "completed", "source_count": list(&fin["evidence"]["public_sources"]).len()},
        {"step": "supplier_comparison_and_tco", "status": "completed", "candidate_count": list(&fin["candidate_comparisons"]).len()},
        {"step": "recommendation_audit", "status": "completed", "label": fin["recommended_action"], "confidence": fin["confidence"]},
        {"step": "human_review_gate", "status": review_status, "blocked_actions": BLOCKED_ACTIONS},
    ]);
    fin["artifact_quality"] = quality.clone();
    fin["run_health"] = health.clone();
    fin["action_ledger"] = ledger.clone();
    let mut kinds: Vec<(&str, &str)> = vec![
        ("procurement_manager_json", "procurement_manager.json"), ("report_markdown", "procurement_manager_report.md"),
        ("evidence_json", "evidence.json"), ("research_sources_json", "research_sources.json"),
        ("knowledge_rag_json", "knowledge_rag.json"), ("action_ledger_json", "action_ledger.json"),
        ("artifact_quality_json", "artifact_quality.json"), ("run_health_json", "run_health.json"),
    ];
    if case_packet.is_object() {
        kinds.push(("approval_packet_json", "approval-packet.json"));
        kinds.push(("approval_packet_md", "approval-packet.md"));
    }
    let output_files: Vec<Value> = kinds.iter().map(|(kind, path)| json!({"kind": kind, "path": path})).collect();
    fin["output_files"] = Value::Array(output_files.clone());
    let result = json!({
        "identity": {"blueprint_id": BLUEPRINT_ID, "name": BLUEPRINT_NAME, "run_id": run_id},
        "blueprint": BLUEPRINT_ID, "name": BLUEPRINT_NAME, "category": CATEGORY,
        "run": {"run_id": run_id, "status": run_status}, "inputs": state["inputs"],
        "intake_plan": or_empty_obj(&state["intake_plan"]), "knowledge_rag": or_empty_obj(&state["rag"]),
        "research_sources": py::or(&state["sources"], &json!([])), "evidence": or_empty_obj(&state["evidence"]),
        "recommendation": or_empty_obj(&state["recommendation"]), "final_artifact": fin,
        "llm": fin["llm_usage"], "output_files": output_files,
    });
    let markdown = render_markdown(&fin)?;
    let evidence = or_empty_obj(&fin["evidence"]);
    let mut files = Obj::new();
    let write_json = |path: &str, value: &Value| store::write_text(path, "json", &published(value));
    let artifact = add(&mut files, write_json("procurement_manager.json", &fin)?)?;
    let report = add(&mut files, store::write_text("procurement_manager_report.md", "markdown", &markdown)?)?;
    add(&mut files, write_json("evidence.json", &evidence)?)?;
    add(&mut files, write_json("research_sources.json", py::or(&evidence["public_sources"], &json!([])))?)?;
    add(&mut files, write_json("knowledge_rag.json", &or_empty_obj(&fin["knowledge_rag"]))?)?;
    add(&mut files, write_json("action_ledger.json", &ledger)?)?;
    add(&mut files, write_json("artifact_quality.json", &quality)?)?;
    add(&mut files, write_json("run_health.json", &health)?)?;
    if case_packet.is_object() {
        add(&mut files, write_json("approval-packet.json", &case_packet)?)?;
        add(&mut files, store::write_text("approval-packet.md", "markdown", &case::render_case_packet(&case_packet)?)?)?;
    }
    add(&mut files, write_json("final_artifact.json", &fin)?)?;
    add(&mut files, write_json("result.json", &result)?)?;
    // Conversations read the saved report under a run-keyed context source.
    let context = format!("context_sources/outputs/{}/procurement_manager_report.md", py::sha256(run_id));
    add(&mut files, store::write_text(&context, "markdown", &markdown)?)?;
    let mut warnings = vec![];
    if config["web_ui"]["enabled"] != Value::Bool(false) {
        match web_report::render(&web_document(&fin).to_string()) {
            Ok(rendered) => {
                let preview = add(&mut files, store::write_text("web/index.html", "html", &rendered.html)?)?;
                let handle: Value = serde_json::from_str(
                    &artifacts::static_report("web/index.html", &text(&preview["sha256"]), "Purchase review").map_err(anyhow::Error::msg)?,
                )?;
                add(&mut files, store::commit("web_ui.json", "json", &handle)?)?;
            }
            Err(error) => warnings.push(json!({"status": "web_report_unavailable",
                "message": format!("The purchase packet was saved. The web report could not be published: {}", py::cut(&error, 300))})),
        }
    }
    artifacts::publish(&Value::Object(files.clone()).to_string()).map_err(anyhow::Error::msg)?;
    Ok(json!({
        "recommended_action": fin["recommended_action"], "final_artifact": artifact, "report": report,
        "publication_warnings": warnings,
        "published_files": {"schema_version": "mn.published_files/v1", "files": files},
    }))
}
