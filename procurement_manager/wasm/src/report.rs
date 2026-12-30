//! Decision-packet composition, report narrative and durable outputs
//! (ports of `reporting.py` and `web_report.py`).
use crate::case::{self, REVIEW_EFFECT};
use crate::decision;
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

pub const BLUEPRINT_ID: &str = "procurement_manager";
pub const BLUEPRINT_NAME: &str = "Procurement Manager";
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
    let support = or_empty_obj(&state["decision_support"]);
    let mut next_steps: Vec<String> = vec![];
    if truthy(&support["supplier_questions"]) {
        next_steps.push("Send the questions in supplier_questions.md and get written answers.".into());
    }
    if truthy(&support["decide_by"]) {
        next_steps.push(format!("Decide by {}: {}.", text(&support["decide_by"]["date"]), text(&support["decide_by"]["reason"])));
    }
    next_steps.push("Add the answers to your files or settings, then start a new run.".into());
    next_steps.push("Get your usual purchase approval before you order.".into());
    let mut knowledge = py::dict(&rag);
    knowledge.shift_remove("_rag_config");
    json!({
        "type": OUTPUT_TYPE, "schema_version": "mn.blueprint.procurement_manager.v1", "blueprint_id": BLUEPRINT_ID,
        "run_id": run_id, "status": "review_ready", "purchase_type": inputs["purchase_type"],
        "item_description": inputs["item_description"], "currency": py::or(&support["currency"], &json!("USD")),
        "executive_summary": format!("{item}: {}", text(&support["headline"])), "decision_support": support,
        "recommended_action": recommendation["label"], "confidence": recommendation["confidence"],
        "recommendation_rationale": recommendation["rationale"],
        "intake_plan": or_empty_obj(&state["intake_plan"]), "request_source": request,
        "research_leads": arr(&request["research_links"]),
        "evidence": {"deterministic": evidence, "documents": documents, "public_sources": sources},
        "risk_flags": py::or(&recommendation["risk_flags"], &json!([])),
        "evidence_gaps": py::or(&recommendation["evidence_gaps"], &json!([])),
        "knowledge_rag": knowledge, "actor_findings": or_empty_obj(&state["actor_findings"]), "warnings": warnings,
        "next_steps": next_steps,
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
            "Get a written quote with the exact item, quantity, price, tax, delivery cost and date.",
            "Confirm it meets your requirements with the person responsible for them.",
            "Confirm warranty, returns, support and payment terms.",
            "Replace planning assumptions with your own figures.",
            "Get your usual purchase approval before you commit.",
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
    let esc = |v: &Value| case::escape(&text(v));
    let support = or_empty_obj(&artifact["decision_support"]);
    let code = or_text(&support["currency"], "USD");
    let cost = |v: &Value| currency(v, &code);
    let generation = or_empty_obj(&artifact["llm_generation"]);
    let review = if truthy(&artifact["human_review"]) { artifact["human_review"].clone() } else { case::build_human_review(artifact) };
    let mut lines: Vec<String> = vec![
        "# Purchase review".into(), "".into(),
        format!("**Purchase brief:** {}", case::escape(&or_text(&artifact["item_description"], "Not specified"))), "".into(),
        "## Decision brief".into(), "".into(), format!("**{}**", esc(&support["headline"])), "".into(),
    ];
    lines.extend(list(&support["reasons"]).iter().map(|r| format!("- {}", esc(r))));
    if truthy(&support["decide_by"]) {
        lines.push(format!("- **Decide by {}:** {}.", text(&support["decide_by"]["date"]), esc(&support["decide_by"]["reason"])));
    }
    if generation["status"] == "completed_with_fallback" {
        lines.extend(["".into(), "> **LLM fallback warning:** The model was unavailable or its text failed a check, so standard wording is used where needed. Costs, checks and ranking are not affected.".into()]);
    }
    let options = arr(&support["options"]);
    lines.extend(["".into(), "## Options at a glance".into(), "".into()]);
    if options.is_empty() {
        lines.push("No option with a price was found.".into());
    } else {
        let lifetime = or_text(&support["lifetime_label"], "Lifetime cost");
        lines.push(format!("| Option | Status | Upfront cost | {lifetime} | What to know |"));
        lines.push("| --- | --- | ---: | ---: | --- |".into());
        for o in &options {
            lines.push(format!("| {} | {} | {} | {} | {} |", esc(&o["option"]), decision::status_words(o),
                cost(&o["upfront_cost"]), cost(&o["lifetime_cost"]), esc(&o["note"])));
        }
        lines.extend(["".into(), format!("{lifetime} adds yearly fees, upkeep and any planning assumptions to the upfront cost, less resale value. Costs listed as not quoted are missing from these totals.")]);
    }
    if truthy(&support["what_could_change"]) {
        lines.extend(["".into(), "## What could change this".into(), "".into()]);
        lines.extend(list(&support["what_could_change"]).iter().map(|c| format!("- {}", esc(c))));
    }
    lines.extend(case::ask_suppliers(&support));
    lines.extend(["".into(), "## Your next decision".into(), "".into(), format!("**{}**", esc(&review["prompt"])), "".into(),
        esc(&review["why_now"]), "".into(), esc(&review["next_step"]), "".into(), REVIEW_EFFECT.into(),
        "".into(), "## How I read your request".into(), "".into()]);
    for row in list(&support["request_as_read"]) {
        let note = py::text_or_empty(&row["note"]);
        lines.push(format!("- **{}:** {}{}", esc(&row["label"]), esc(&row["value"]), if note.is_empty() { String::new() } else { format!(" ({})", note.to_lowercase()) }));
    }
    lines.extend(list(&support["reading_notes"]).iter().map(|n| format!("- {}", esc(n))));
    let files = arr(&support["files"]);
    if !files.is_empty() {
        lines.extend(["".into(), "### Files".into(), "".into(), "| File | Used as | Note |".into(), "| --- | --- | --- |".into()]);
        lines.extend(files.iter().map(|f| format!("| {} | {} | {} |", esc(&f["name"]), esc(&f["used_as"]), esc(&f["note"]))));
    }
    let gaps = arr(&artifact["evidence_gaps"]);
    lines.extend(["".into(), "## Before you commit".into(), "".into()]);
    lines.extend(gaps.iter().map(|g| format!("- {}", esc(g))));
    lines.push("- Get your usual purchase approval before you order.".into());
    let narrative = or_empty_obj(&artifact["analyst_notes"]);
    if truthy(&narrative) {
        lines.extend(["".into(), "## Analyst notes".into()]);
        for (title, key) in [("Rationale", "decision_rationale"), ("Cost", "financial_interpretation"), ("Risk", "risk_interpretation")] {
            let body = py::text_or_empty(&narrative[key]);
            if !body.is_empty() {
                lines.extend(["".into(), format!("**{title}.** {}", case::escape(&body))]);
            }
        }
        let points = arr(&narrative["negotiation_points"]);
        if !points.is_empty() {
            lines.extend(["".into(), "Points to negotiate:".into(), "".into()]);
            lines.extend(points.iter().map(|p| format!("- {}", esc(p))));
        }
    }
    lines.extend(cost_details(artifact, &support, &code));
    let flags = arr(&artifact["risk_flags"]);
    if !flags.is_empty() {
        lines.extend(["".into(), "## Risk flags".into(), "".into()]);
        let options = arr(&artifact["candidate_comparisons"]);
        lines.extend(flags.iter().map(|flag| {
            let flag = text(flag);
            let named = flag.split_once(": ").and_then(|(id, rest)| {
                options.iter().find(|o| o["candidate_id"] == id).map(|o| format!("{}: {rest}", decision::option_name(o)))
            });
            format!("- {}", case::escape(&named.unwrap_or(flag)))
        }));
    }
    let hidden = ["inputs.json", "events.jsonl", "result.json", "knowledge/"];
    // A page that was blocked or failed supports nothing, so only pages that were read are sources.
    let pages = arr(&artifact["evidence"]["public_sources"]);
    let sources: Vec<Value> = arr(&artifact["source_refs"]).into_iter().filter(|s| !hidden.contains(&text(s).as_str())).filter_map(|s| {
        let mut records = pages.iter().filter(|p| p["source_ref"] == s).peekable();
        if records.peek().is_none() {
            return Some(s);
        }
        let read = records.find(|p| p["status"] == "observed")?;
        let (title, url) = (py::text_or_empty(&read["title"]), py::text_or_empty(&read["url"]));
        Some(if title.is_empty() { url } else { format!("{title}: {url}") }.into())
    }).collect();
    lines.extend(["".into(), "## Sources".into(), "".into()]);
    if sources.is_empty() {
        lines.push("- No source references recorded.".into());
    }
    lines.extend(sources.iter().map(|s| format!("- {}", esc(s))));
    let failed = |w: &Value| w["skill"] == "agent-browser" && w["status"] == "failed";
    let tried = !pages.is_empty() || list(&artifact["warnings"]).iter().any(failed);
    if tried && !pages.iter().any(|p| p["status"] == "observed") {
        lines.extend(["".into(), "No public web page could be read in this run. The figures come only from your files, and any links above were not checked.".into()]);
    }
    lines.extend(["".into(), "## About this report".into(), "".into(),
        "I compared options only. I did not contact suppliers, accept a quote, place an order or spend money.".into(),
        format!("Confidence in the recommendation: {}. Compared as of {}.", text(&artifact["confidence"]), or_text(&artifact["request_source"]["as_of"], "an unrecorded date")),
        "".into()]);
    Ok(lines.join("\n"))
}

/// Cost build-up, assumptions, scenarios and funding for the pick, or the closest option.
fn cost_details(artifact: &Value, support: &Value, code: &str) -> Vec<String> {
    let comparisons = arr(&artifact["candidate_comparisons"]);
    let id = py::or(&artifact["preferred_candidate"], &support["closest_option"]["candidate_id"]).clone();
    let Some(option) = comparisons.iter().find(|c| c["candidate_id"] == id && c["price_stated"] == true) else { return vec![] };
    let cost = |v: &Value| currency(v, code);
    let (tco, method) = (&option["tco"], &option["tco_methodology"]);
    let positive = |v: &Value| currency_amount(v).is_some_and(|x| x != 0.0);
    let mut lines: Vec<String> = vec!["".into(), format!("## Cost details: {}", case::escape(&decision::option_name(option))), "".into(),
        "| Cost | Amount |".into(), "| --- | ---: |".into()];
    let mut row = |label: String, value: &Value| lines.push(format!("| {label} | {} |", cost(value)));
    row("Price".into(), &tco["base_purchase_price"]);
    if positive(&tco["mandatory_options_cost"]) {
        row("Required options".into(), &tco["mandatory_options_cost"]);
    }
    let extras = currency_amount(&tco["taxable_vendor_cost"]).unwrap_or(0.0)
        - currency_amount(&tco["base_purchase_price"]).unwrap_or(0.0) - currency_amount(&tco["mandatory_options_cost"]).unwrap_or(0.0);
    if extras > 0.0 {
        row("Shipping, setup and other quoted charges".into(), &py::float(py::round2(extras)));
    }
    match option["tax_basis"].as_str() {
        Some("quoted") => row("Sales tax, as quoted or included".into(), &tco["sales_tax_estimate"]),
        Some("estimated") => row(format!("Sales tax, estimated at {}", percent(&option["tax_rate"])), &tco["sales_tax_estimate"]),
        _ => {}
    }
    if positive(&tco["internal_implementation_cost"]) {
        row(format!("Your own setup work ({} hours)", display_number(&tco["internal_labor_hours"])), &tco["internal_implementation_cost"]);
    }
    row("**Upfront cost**".into(), &tco["landed_acquisition_cost"]);
    for (label, key) in [("Energy per year", "annual_energy_cost"), ("Upkeep per year", "annual_maintenance_reserve"),
                         ("Support and software per year", "annual_support_and_software_cost"),
                         ("Downtime allowance per year", "annual_downtime_exposure"), ("Resale value at the end", "residual_value")] {
        if positive(&tco[key]) {
            row(label.into(), &tco[key]);
        }
    }
    if tco["financial_npv_tco"] != tco["risk_adjusted_npv_tco"] {
        row("Cost over the period, without downtime and risk".into(), &tco["financial_npv_tco"]);
    }
    row(format!("**{}**", or_text(&support["lifetime_label"], "Lifetime cost")), &tco["risk_adjusted_npv_tco"]);
    row("Average cost per year".into(), &tco["equivalent_annual_cost"]);
    let open = joined(&py::unique(arr(&option["costs_not_quoted"]).into_iter().chain(arr(&tco["excluded_or_unpriced_costs"]))).into());
    if !open.is_empty() {
        lines.extend(["".into(), format!("Not included: {}.", case::escape(&open))]);
    }
    let m = |k: &str| method[k].clone();
    let mut assumed = vec![format!("{} years", text(&m("horizon_years")))];
    for (label, value, shown) in [
        ("discount rate", m("discount_rate"), percent(&m("discount_rate"))),
        ("electricity per kWh", m("electricity_rate_per_kwh"), unit_rate(&m("electricity_rate_per_kwh"), code)),
        ("active hours a year", m("active_hours_per_year"), display_number(&m("active_hours_per_year"))),
        ("idle hours a year", m("idle_hours_per_year"), display_number(&m("idle_hours_per_year"))),
        ("labor per hour", m("loaded_labor_cost_per_hour"), cost(&m("loaded_labor_cost_per_hour"))),
        ("downtime per hour", m("downtime_cost_per_hour"), cost(&m("downtime_cost_per_hour"))),
        ("downtime hours a year", m("expected_downtime_hours_per_year"), display_number(&m("expected_downtime_hours_per_year"))),
        ("upkeep a year", m("annual_maintenance_reserve"), cost(&m("annual_maintenance_reserve"))),
        ("resale value", m("residual_value_percent"), percent(&m("residual_value_percent"))),
    ] {
        if positive(&value) {
            assumed.push(format!("{label} {shown}"));
        }
    }
    lines.extend(["".into(), format!("Assumptions, not supplier facts: {}. Change them under Cost assumptions.", assumed.join("; "))]);
    let scenarios = arr(&option["scenario_analysis"]);
    if !scenarios.is_empty() {
        lines.extend(["".into(), "| Scenario | Cost over the period | Average per year |".into(), "| --- | ---: | ---: |".into()]);
        lines.extend(scenarios.iter().map(|s| format!("| {} | {} | {} |", case::escape(&text(&s["name"])), cost(&s["risk_adjusted_npv_tco"]), cost(&s["equivalent_annual_cost"]))));
    }
    let funding: Vec<Value> = arr(&option["acquisition_method_analysis"]).into_iter().filter(|a| a["status"] == "modeled").collect();
    if funding.len() > 1 {
        lines.extend(["".into(), "| Way to pay | Monthly payment | Total paid | Cost in today's money | Compared with cash |".into(), "| --- | ---: | ---: | ---: | ---: |".into()]);
        lines.extend(funding.iter().map(|a| format!("| {} | {} | {} | {} | {} |", case::escape(&capitalize(&text(&a["method"]))),
            if a["monthly_payment"].is_null() { "None".into() } else { cost(&a["monthly_payment"]) },
            cost(&a["nominal_cash_outflow"]), cost(&a["present_value_cost"]), cost(&a["incremental_present_value_vs_cash"]))));
    }
    lines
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

fn paragraph(body: impl Into<String>) -> Value {
    json!({"type": "paragraph", "text": body.into()})
}

fn metric(label: &str, value: String, note: String) -> Value {
    json!({"type": "metric", "label": label, "value": value, "qualification": note})
}

/// Questions per supplier, and one copy action for each message (the page allows eight).
fn supplier_section(support: &Value) -> (Option<Value>, Vec<Value>) {
    let asks = arr(&support["supplier_questions"]);
    if asks.is_empty() {
        return (None, vec![]);
    }
    let mut blocks = vec![paragraph("Copy a message from the Actions menu, or open supplier_questions.md. Nothing has been sent.")];
    let items: Vec<Value> = asks.iter().map(|a| json!({"source_refs": [],
        "text": format!("{}\n{}", text(&a["supplier"]), list(&a["questions"]).iter().map(text).collect::<Vec<_>>().join("\n"))})).collect();
    blocks.push(json!({"type": "findings", "items": items}));
    let copies = asks.iter().take(8).map(|a| json!({"label": py::cut(&format!("Copy questions for {}", text(&a["supplier"])), 80), "text": a["draft"]})).collect();
    (Some(json!({"id": "questions", "title": "Ask the suppliers", "blocks": blocks})), copies)
}

/// `web_report.document`.
fn web_document(artifact: &Value) -> Value {
    let case = or_empty_obj(&artifact["procurement_case"]);
    let has_case = case.as_object().is_some_and(|o| !o.is_empty());
    let review = if truthy(&artifact["human_review"]) { artifact["human_review"].clone() } else { case::build_human_review(artifact) };
    let support = or_empty_obj(&artifact["decision_support"]);
    let summary = &artifact["procurement_summary"];
    let code = or_text(&support["currency"], "USD");
    let cost = |v: &Value| currency(v, &code);
    let mut decision = vec![paragraph(if has_case { text(&artifact["executive_summary"]) } else { text(&support["headline"]) })];
    if case["mode"] == "MOCK" {
        decision.insert(0, json!({"type": "warning", "text": "Simulation with fictional suppliers and prices."}));
    }
    if truthy(&artifact["preferred_candidate"]) {
        if has_case {
            decision.push(metric("Cash due at order", cost(&summary["cash_due_at_order"]), String::new()));
            decision.push(metric("Known cost", cost(&summary["known_cost_over_comparison_horizon"]), format!("Over {} months", text(&case["requirements"]["horizon_months"]))));
        } else if let Some(lead) = list(&support["options"]).iter().find(|o| o["candidate_id"] == artifact["preferred_candidate"]) {
            let open = joined(&lead["not_quoted"]);
            decision.push(metric("Upfront cost", cost(&lead["upfront_cost"]), if open.is_empty() { String::new() } else { format!("Before {open}") }));
            decision.push(metric(&or_text(&support["lifetime_label"], "Lifetime cost"), cost(&lead["lifetime_cost"]), String::new()));
            if !summary["landed_budget_headroom"].is_null() {
                decision.push(metric("Under budget by", cost(&summary["landed_budget_headroom"]), String::new()));
            }
        }
    }
    if truthy(&support["decide_by"]) {
        decision.push(metric("Decide by", text(&support["decide_by"]["date"]), capitalize(&text(&support["decide_by"]["reason"]))));
    }
    decision.extend(list(&support["reasons"]).iter().map(|r| paragraph(text(r))));
    decision.push(paragraph(format!("Your next decision: {} {}", text(&review["prompt"]), text(&review["why_now"]))));

    let mut options = vec![];
    if has_case {
        let rows: Vec<Value> = list(&case["quote_outcomes"]).iter().map(|q| {
            let status = if truthy(&q["comparable"]) { "Comparable".to_string() } else { capitalize(&or_text(&q["outcome"], "Unverified").replace('_', " ")) };
            let refs = joined(&q["evidence_refs"]);
            json!([py::or(&q["supplier_name"], &q["supplier_id"]), status, cost(&q["cost"]["cash_due_at_order"]), cost(&q["cost"]["known_cost_over_comparison_horizon"]),
                or_text(&q["quote_expires"], "Not stated"), if refs.is_empty() { "No source recorded".to_string() } else { refs }])
        }).collect();
        options.push(if rows.is_empty() {
            paragraph("The saved case contains no evaluated quotes.")
        } else {
            json!({"type": "table", "columns": ["Supplier", "Quote status", "Cash due at order", "Known cost", "Valid until", "Source"], "rows": rows,
                "caption": "Quote outcomes in approval-packet.json"})
        });
    } else {
        let rows: Vec<Value> = list(&support["options"]).iter().map(|o| json!([text(&o["option"]),
            if o["status"] == "Met" && truthy(&o["not_stated"]) { json!("Partial") } else { o["status"].clone() }, cost(&o["upfront_cost"]), cost(&o["lifetime_cost"]),
            or_text(&o["valid_until"], "Not stated"), text(&o["note"])])).collect();
        options.push(if rows.is_empty() {
            paragraph("No option with a price was found.")
        } else {
            json!({"type": "table", "columns": ["Option", "Status", "Upfront cost", or_text(&support["lifetime_label"], "Lifetime cost"), "Valid until", "What to know"],
                "rows": rows, "caption": "Also saved as quote_comparison.csv"})
        });
    }
    if truthy(&support["what_could_change"]) {
        options.push(json!({"type": "findings", "items": list(&support["what_could_change"]).iter().map(|c| json!({"text": text(c), "source_refs": []})).collect::<Vec<_>>()}));
    }

    let mut evidence = vec![];
    if !has_case {
        evidence.push(json!({"type": "table", "columns": ["Your request", "As I read it", "Note"], "caption": "How I read your request",
            "rows": list(&support["request_as_read"]).iter().map(|r| json!([text(&r["label"]), text(&r["value"]), text(&r["note"])])).collect::<Vec<_>>()}));
        evidence.extend(list(&support["reading_notes"]).iter().map(|n| json!({"type": "warning", "text": text(n)})));
        if truthy(&support["files"]) {
            evidence.push(json!({"type": "table", "columns": ["File", "Used as", "Note"], "caption": "Your files",
                "rows": list(&support["files"]).iter().take(200).map(|f| json!([text(&f["name"]), text(&f["used_as"]), text(&f["note"])])).collect::<Vec<_>>()}));
        }
        let sources = arr(&artifact["evidence"]["public_sources"]);
        if !sources.is_empty() {
            let rows: Vec<Value> = sources.iter().take(40).map(|s| json!([
                text(py::or(py::or(&s["source_ref"], &s["url"]), &json!("Unspecified"))), or_text(&s["status"], "Not recorded")])).collect();
            evidence.push(json!({"type": "table", "columns": ["Public source", "Recorded status"], "rows": rows,
                "caption": format!("Showing up to 40 of {} records in research_sources.json.", sources.len())}));
        }
    }
    evidence.extend(arr(py::or(&case["limitations"], &artifact["evidence_gaps"])).iter().filter(|g| g.is_string()).take(16).map(|g| paragraph(text(g))));
    evidence.push(paragraph(text(&review["next_step"])));
    evidence.push(paragraph("Check source dates and unquoted terms before you commit funds. This saved assessment cannot authorize a purchase."));
    let (questions, copies) = supplier_section(&support);
    let mut sections = vec![json!({"id": "decision", "title": "Decision", "blocks": decision}), json!({"id": "options", "title": "Options", "blocks": options})];
    sections.extend(questions);
    sections.push(json!({"id": "evidence", "title": "Evidence and assumptions", "blocks": evidence}));
    json!({"title": "Purchase review", "identity": py::cut(&text(py::or(&case["as_of"], py::or(&artifact["item_description"], &json!("Saved purchase evidence")))), 300),
        "sections": sections, "copies": copies})
}

/// A note a buyer can read: options by name, and nothing that still carries an internal field name.
fn plain_note(note: &Value, names: &[(String, String)]) -> Option<Value> {
    static INTERNAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[a-z]+(?:_[a-z0-9]+)+\b").expect("pattern"));
    let named = |source: &str| {
        let mut ordered: Vec<_> = names.iter().filter(|(id, _)| !id.is_empty()).collect();
        ordered.sort_by_key(|(id, _)| std::cmp::Reverse(id.len()));
        let text = ordered.iter().fold(source.to_string(), |text, (id, name)| text.replace(id.as_str(), name));
        (!INTERNAL.is_match(&text)).then_some(text)
    };
    match note {
        Value::String(source) => named(source).map(Value::from),
        Value::Array(items) => {
            let kept: Vec<Value> = items.iter().filter_map(|i| named(&text(i))).map(Value::from).collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        _ => None,
    }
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
        "decision_support": decision::for_narrative(&fin["decision_support"]),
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
            format!("Open risk is {}. Check the listed items before you commit.", text(posture))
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
    let (standard, _) = llm::validate_report(&fallback, &fallback, &settings);
    let narrative = llm::generate(&mut state, config, Request {
        agent_id: "purchase_report_writer", prompt_name: "purchase-report-narrative-task.md",
        payload: full, fallback, validator: llm::validate_report,
    })?;
    fin["executive_summary"] = py::or(&narrative["executive_summary"], &fin["executive_summary"]).clone();
    fin["analysis_interpretation"] = analysis.clone();
    fin["risk_interpretation"] = risk.clone();
    fin["decision_analysis"] = decision.clone();
    fin["report_narrative"] = narrative.clone();
    // Only wording the model wrote; the standard wording repeats what the report calculates.
    let names: Vec<(String, String)> = comparisons.iter().map(|c| (text(&c["candidate_id"]), decision::option_name(c))).collect();
    fin["analyst_notes"] = py::dict(&narrative).into_iter()
        .filter(|(k, v)| matches!(k.as_str(), "decision_rationale" | "financial_interpretation" | "risk_interpretation" | "negotiation_points") && *v != standard[k])
        .filter_map(|(k, v)| plain_note(&v, &names).map(|v| (k, v)))
        .collect::<Obj>().into();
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
        let mut support = decision::case(packet);
        support["headline"] = summary.clone().into();
        fin["currency"] = support["currency"].clone();
        fin["decision_support"] = support;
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
        ("supplier_questions_md", "supplier_questions.md"), ("quote_comparison_csv", "quote_comparison.csv"),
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
    add(&mut files, store::write_text("supplier_questions.md", "markdown", &decision::questions_markdown(&fin["decision_support"]))?)?;
    add(&mut files, store::write_text("quote_comparison.csv", "csv", &decision::comparison_csv(&fin))?)?;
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
