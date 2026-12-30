//! Bounded, interpretive model analysis over authoritative procurement results
//! (port of `domain/llm_analysis.py`). The model may explain; it never changes numbers,
//! rankings or references.
use crate::mirror_neuron::run::model;
use crate::py::{self, Obj, list, text, truthy};
use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::LazyLock};

pub const MAX_LLM_CALLS: i64 = 5;
pub const SELECTED_AGENT_IDS: [&str; 5] = [
    "purchase_intake_analyst",
    "purchase_total_cost_analyst",
    "purchase_risk_reviewer",
    "purchase_recommendation_auditor",
    "purchase_report_writer",
];
const TCO_KEYS: [&str; 13] = [
    "base_purchase_price", "vendor_cash_cost", "landed_acquisition_cost", "internal_implementation_cost",
    "annual_energy_cost", "annual_financial_operating_cost", "annual_downtime_exposure", "annual_risk_exposure",
    "residual_value", "financial_npv_tco", "risk_adjusted_npv_tco", "equivalent_annual_cost",
    "risk_adjusted_cost_per_productive_hour",
];
const SCENARIO_KEYS: [&str; 6] = [
    "financial_npv_tco", "risk_adjusted_npv_tco", "equivalent_annual_cost", "annual_energy_cost",
    "annual_downtime_exposure", "residual_value",
];
const METHOD_KEYS: [&str; 6] = [
    "status", "monthly_payment", "nominal_cash_outflow", "present_value_cost", "incremental_present_value_vs_cash",
    "missing_terms",
];

pub fn prompt(name: &str) -> &'static str {
    match name {
        "purchase-intake-task.md" => include_str!("../../payloads/prompts/purchase-intake-task.md"),
        "purchase-tco-analysis-task.md" => include_str!("../../payloads/prompts/purchase-tco-analysis-task.md"),
        "purchase-risk-analysis-task.md" => include_str!("../../payloads/prompts/purchase-risk-analysis-task.md"),
        "purchase-decision-analysis-task.md" => {
            include_str!("../../payloads/prompts/purchase-decision-analysis-task.md")
        }
        "purchase-report-narrative-task.md" => {
            include_str!("../../payloads/prompts/purchase-report-narrative-task.md")
        }
        _ => panic!("unknown prompt {name}"),
    }
    .trim()
}

pub fn quick_test(config: &Value) -> bool {
    truthy(&config["execution"]["quick_test"])
        || matches!(
            py::text_or_empty(&config["llm"]["mode"]).to_lowercase().as_str(),
            "fake" | "mock" | "test"
        )
}

fn setting(raw: &Value, key: &str, default: i64, low: i64, high: i64) -> i64 {
    let value = raw.get(key).filter(|v| truthy(v)).and_then(Value::as_f64).map(|v| v.trunc() as i64);
    value.unwrap_or(default).clamp(low, high)
}

pub fn analysis_settings(config: &Value) -> Value {
    let raw = &config["llm_analysis"];
    json!({
        "max_calls_per_run": setting(raw, "max_calls_per_run", MAX_LLM_CALLS, 1, MAX_LLM_CALLS),
        "max_context_chars": setting(raw, "max_context_chars", 30000, 6000, 60000),
        "max_candidates": setting(raw, "max_candidates", 8, 1, 20),
        "max_list_items": setting(raw, "max_list_items", 10, 1, 20),
        "max_text_chars": setting(raw, "max_text_chars", 1600, 200, 4000),
    })
}

fn n(settings: &Value, key: &str) -> usize {
    settings[key].as_i64().expect("bounded setting") as usize
}

pub fn agent_selected(config: &Value, agent_id: &str) -> bool {
    let llm = &config["llm"];
    let spec = &llm["agents"][agent_id];
    llm.get("enabled") != Some(&Value::Bool(false))
        && spec.get("enabled") != Some(&Value::Bool(false))
        && SELECTED_AGENT_IDS.contains(&agent_id)
}

static TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?\$?\d[\d,]*(?:\.\d+)?%?").expect("pattern"));

/// `_NUMBER_RE.findall`, including its `(?<![A-Za-z0-9_])` look-behind.
fn number_tokens(source: &str) -> Vec<&str> {
    let mut tokens = vec![];
    let mut previous: Option<char> = None;
    let mut iter = source.char_indices().peekable();
    while let Some((at, c)) = iter.next() {
        let blocked = previous.is_some_and(|p| p.is_ascii_alphanumeric() || p == '_');
        if !blocked {
            if let Some(found) = TOKEN_RE.find(&source[at..]) {
                let end = at + found.end();
                tokens.push(&source[at..end]);
                previous = source[..end].chars().next_back();
                while iter.peek().is_some_and(|(i, _)| *i < end) {
                    iter.next();
                }
                continue;
            }
        }
        previous = Some(c);
    }
    tokens
}

fn canonical_token(token: &str) -> Option<String> {
    let cleaned = token.replace(['$', ','], "");
    let cleaned = cleaned.strip_suffix('%').unwrap_or(&cleaned);
    cleaned.parse::<f64>().ok().map(|x| py::format_g(x, 12))
}

pub fn canonical_numbers(value: &Value) -> BTreeSet<String> {
    number_tokens(&py::dumps(value, py::SORTED)).into_iter().filter_map(canonical_token).collect()
}

fn has_unknown_number(candidate: &str, allowed: &BTreeSet<String>) -> bool {
    number_tokens(candidate).into_iter().filter_map(canonical_token).any(|n| !allowed.contains(&n))
}

/// Bounds and allow-lists one validator shares across its fields.
pub struct Check<'a> {
    pub allowed_numbers: BTreeSet<String>,
    pub candidate_ids: BTreeSet<String>,
    pub source_refs: BTreeSet<String>,
    pub metric_refs: BTreeSet<String>,
    pub errors: Vec<String>,
    pub settings: &'a Value,
}

fn strings(value: &Value) -> BTreeSet<String> {
    list(value).iter().map(text).collect()
}

impl<'a> Check<'a> {
    pub fn new(fallback: &Value, settings: &'a Value) -> Self {
        Check {
            allowed_numbers: strings(&fallback["_allowed_numbers"]),
            candidate_ids: strings(&fallback["_candidate_ids"]),
            source_refs: strings(&fallback["_source_refs"]),
            metric_refs: strings(&fallback["_metric_refs"]),
            errors: vec![],
            settings,
        }
    }

    pub fn text_chars(&mut self, value: &Value, fallback: &str, field: &str, max_chars: usize) -> Value {
        let candidate = py::clean(value);
        if candidate.is_empty() {
            return fallback.into();
        }
        if has_unknown_number(&candidate, &self.allowed_numbers) {
            self.errors.push(format!("{field}: unsupported numeric claim"));
            return fallback.into();
        }
        py::cut(&candidate, max_chars).into()
    }

    pub fn text(&mut self, value: &Value, fallback: &Value, field: &str) -> Value {
        let max = n(self.settings, "max_text_chars");
        self.text_chars(value, &py::text_or_empty(fallback), field, max)
    }

    pub fn string_list(&mut self, value: &Value, fallback: &Value, field: &str) -> Value {
        let Some(items) = value.as_array() else { return Value::Array(list(fallback).to_vec()) };
        let mut result = vec![];
        for (index, item) in items.iter().take(n(self.settings, "max_list_items")).enumerate() {
            let candidate = py::clean(item);
            if candidate.is_empty() {
                continue;
            }
            if has_unknown_number(&candidate, &self.allowed_numbers) {
                self.errors.push(format!("{field}[{index}]: unsupported numeric claim"));
                continue;
            }
            result.push(Value::from(py::cut(&candidate, n(self.settings, "max_text_chars"))));
        }
        if result.is_empty() { Value::Array(list(fallback).to_vec()) } else { Value::Array(result) }
    }

    pub fn references(&mut self, value: &Value, fallback: &Value, field: &str, allowed: &BTreeSet<String>) -> Value {
        let Some(items) = value.as_array() else { return Value::Array(list(fallback).to_vec()) };
        let mut result = vec![];
        for item in items.iter().take(n(self.settings, "max_list_items")) {
            let reference = py::clean(item);
            if reference.is_empty() {
                continue;
            }
            if !allowed.contains(&reference) {
                self.errors.push(format!("{field}: unknown reference"));
                continue;
            }
            result.push(Value::from(reference));
        }
        Value::Array(py::unique(result))
    }

    pub fn source_list(&mut self, value: &Value, fallback: &Value, field: &str) -> Value {
        let allowed = self.source_refs.clone();
        self.references(value, fallback, field, &allowed)
    }
}

pub type Validator = fn(&Value, &Value, &Value) -> (Value, Vec<String>);

/// `known_source_refs`: every reference the evidence already holds.
pub fn known_source_refs(state: &Value) -> BTreeSet<String> {
    fn add(value: &Value, refs: &mut BTreeSet<String>) {
        match value {
            Value::String(s) if !s.trim().is_empty() => {
                refs.insert(s.trim().to_string());
            }
            Value::Object(map) => {
                for key in ["source_ref", "url", "source_url", "path", "ref"] {
                    if let Some(v) = map.get(key) {
                        add(v, refs);
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|v| add(v, refs)),
            _ => {}
        }
    }
    let mut refs: BTreeSet<String> = ["inputs.json", "events.jsonl", "result.json"].map(String::from).into();
    add(&state["evidence"]["source_refs"], &mut refs);
    add(&state["rag"]["citations"], &mut refs);
    add(&state["sources"], &mut refs);
    for candidate in list(&state["candidate_comparisons"]) {
        if candidate.is_object() {
            add(&candidate["source_ref"], &mut refs);
            add(&candidate["source_url"], &mut refs);
            add(&candidate["source_urls"], &mut refs);
        }
    }
    refs
}

pub fn allowed_source_refs(state: &Value, settings: &Value) -> Value {
    known_source_refs(state).into_iter().take(n(settings, "max_list_items")).collect()
}

/// `candidate_analysis_packet`: reference-addressed metrics for the model.
pub fn candidate_analysis_packet(comparisons: &[Value], max_candidates: usize) -> (Vec<Value>, Obj) {
    let mut packet = vec![];
    let mut metrics = Obj::new();
    for candidate in comparisons.iter().take(max_candidates) {
        if !candidate.is_object() {
            continue;
        }
        let id = py::text_or_empty(&candidate["candidate_id"]);
        if id.is_empty() {
            continue;
        }
        let failed: Vec<Value> = candidate["hard_constraint_checks"]
            .as_object()
            .map(|checks| checks.iter().filter(|(_, v)| !truthy(v)).map(|(k, _)| Value::from(k.clone())).collect())
            .unwrap_or_default();
        let refs = [candidate["source_ref"].clone(), candidate["source_url"].clone()]
            .into_iter()
            .chain(list(&candidate["source_urls"]).iter().cloned())
            .filter(truthy);
        let tco = py::dict(&candidate["tco"]);
        for key in TCO_KEYS {
            // A zero means nothing was assumed. Sent as a figure, it reads as a finding.
            if let Some(v) = tco.get(key).filter(|v| truthy(v)) {
                metrics.insert(format!("candidate.{id}.tco.{key}"), v.clone());
            }
        }
        for key in ["asking_price", "known_upfront_cost", "known_annual_carry",
                    "known_five_year_cost_before_financing_utilities_and_resale"] {
            if let Some(v) = candidate.get(key).filter(|v| !v.is_null()) {
                metrics.insert(format!("candidate.{id}.{key}"), v.clone());
            }
        }
        let mut scenarios = vec![];
        for (index, scenario) in list(&candidate["scenario_analysis"]).iter().enumerate() {
            if !scenario.is_object() {
                continue;
            }
            let mut refs = vec![];
            for key in SCENARIO_KEYS {
                if let Some(v) = scenario.get(key).filter(|v| !v.is_null()) {
                    let reference = format!("candidate.{id}.scenario.{index}.{key}");
                    metrics.insert(reference.clone(), v.clone());
                    refs.push(Value::from(reference));
                }
            }
            scenarios.push(json!({"name": scenario["name"], "metric_refs": refs}));
        }
        let mut methods = vec![];
        for method in list(&candidate["acquisition_method_analysis"]) {
            if method["status"] != "modeled" {
                continue;
            }
            let name = {
                let s = py::text_or_empty(&method["method"]);
                if s.is_empty() { "unknown".to_string() } else { s }
            };
            let mut refs = vec![];
            for key in METHOD_KEYS {
                if let Some(v) = method.get(key).filter(|v| !v.is_null()) {
                    let reference = format!("candidate.{id}.acquisition_method.{name}.{key}");
                    metrics.insert(reference.clone(), v.clone());
                    refs.push(Value::from(reference));
                }
            }
            methods.push(json!({"method": name, "metric_refs": refs}));
        }
        packet.push(json!({
            "candidate_id": id, "label": candidate["label"], "vendor": candidate["vendor"],
            "hard_constraints_passed": truthy(&candidate["hard_constraints_passed"]),
            "failed_hard_constraints": failed, "costs_not_quoted": candidate["costs_not_quoted"],
            "delivery_estimate": candidate["delivery_estimate"], "source_refs": py::unique(refs),
            "scenarios": scenarios, "acquisition_methods": methods,
        }));
    }
    (packet, metrics)
}

fn bounded_prompt(payload: &Value, max_chars: usize) -> String {
    let encoded = py::dumps(payload, py::SORTED);
    if py::chars(&encoded) <= max_chars {
        return encoded;
    }
    let mut context = py::cut(&encoded, 1000.max(max_chars.saturating_sub(300)));
    let compact = |context: &str| {
        py::dumps(
            &json!({"context_truncated": true, "context_hash": py::sha256(&encoded), "bounded_context": context}),
            py::SORTED,
        )
    };
    let mut result = compact(&context);
    while py::chars(&result) > max_chars && py::chars(&context) > 1000 {
        context = py::cut(&context, py::chars(&context) - 500);
        result = compact(&context);
    }
    result
}

/// Shortens a prompt that would be too long: earlier wording that repeats the figures goes
/// first, then the lowest-ranked options. Cutting the text instead would drop the output
/// contract, and the model could not answer.
fn fit(payload: &Value, max_chars: usize) -> Value {
    let mut payload = payload.clone();
    let too_long = |payload: &Value| py::chars(&py::dumps(payload, py::SORTED)) > max_chars;
    for detail in ["acquisition_method_tradeoffs", "assumption_sensitivities", "scenario_insights"] {
        if !too_long(&payload) {
            break;
        }
        if let Some(analysis) = payload.get_mut("analysis_interpretation").and_then(Value::as_object_mut) {
            analysis.shift_remove(detail);
        }
    }
    let mut left_out = 0;
    while too_long(&payload) && list(&payload["candidate_results"]).len() > 2 {
        let Some(last) = payload["candidate_results"].as_array_mut().and_then(|items| items.pop()) else { break };
        let prefix = format!("candidate.{}.", text(&last["candidate_id"]));
        if let Some(metrics) = payload.get_mut("authoritative_metrics").and_then(Value::as_object_mut) {
            metrics.retain(|key, _| !key.starts_with(&prefix));
        }
        left_out += 1;
        payload["lower_ranked_options_left_out"] = left_out.into();
    }
    payload
}

fn refresh_generation_summary(state: &mut Value) {
    let generation = &mut state["llm_generation"];
    let phases = generation["phases"].as_object().cloned().unwrap_or_default();
    let records: Vec<&Value> = phases.values().filter(|v| v.is_object()).collect();
    let statuses: BTreeSet<String> = records.iter().map(|r| py::text_or_empty(&r["status"])).collect();
    let status = if statuses.contains("completed_with_fallback") {
        "completed_with_fallback"
    } else if !records.is_empty() && statuses.iter().all(|s| s == "skipped_quick_test") {
        "skipped_quick_test"
    } else if !records.is_empty() {
        "completed"
    } else {
        "not_started"
    };
    let sum = |key: &str| records.iter().map(|r| r[key].as_i64().unwrap_or(0)).sum::<i64>();
    let calls = sum("calls");
    let max = if truthy(&generation["max_calls_per_run"]) { generation["max_calls_per_run"].clone() } else { MAX_LLM_CALLS.into() };
    let one = |key: &str| {
        let values: BTreeSet<String> = records
            .iter()
            .map(|r| { let v = py::text_or_empty(&r[key]); if v.is_empty() { "unknown".into() } else { v } })
            .collect();
        if values.len() == 1 { values.into_iter().next().expect("one value") } else { "multiple".into() }
    };
    let usage = json!({
        "provider": one("provider"), "model": one("model"), "calls": calls,
        "fallback_calls": records.iter().filter(|r| r["status"] == "completed_with_fallback").count(),
        "input_tokens": sum("input_tokens"), "output_tokens": sum("output_tokens"),
        "total_tokens": sum("total_tokens"), "estimated_tokens": sum("estimated_tokens"),
    });
    for (key, value) in [
        ("schema_version", json!("mn.blueprint.procurement_manager.llm_generation.v1")),
        ("status", json!(status)), ("max_calls_per_run", max), ("calls_made", json!(calls)),
        ("raw_prompt_persisted", json!(false)), ("phases", Value::Object(phases.clone())),
    ] {
        generation[key] = value;
    }
    state["llm_usage"] = usage;
}

fn warn(state: &mut Value, warning: Value) {
    if !state["llm_warnings"].is_array() {
        state["llm_warnings"] = json!([]);
    }
    state["llm_warnings"].as_array_mut().expect("warnings").push(warning);
}

pub struct Request<'a> {
    pub agent_id: &'a str,
    pub prompt_name: &'a str,
    pub payload: Value,
    pub fallback: Value,
    pub validator: Validator,
}

/// `generate_structured_analysis`: one bounded model call per agent and run, replayed
/// from state, validated against the deterministic fallback.
pub fn generate(state: &mut Value, config: &Value, request: Request) -> Result<Value> {
    let settings = analysis_settings(config);
    let Request { agent_id, prompt_name, payload, fallback, validator } = request;
    let (normalized_fallback, _) = validator(&fallback, &fallback, &settings);
    if !state["llm_generation"].is_object() {
        state["llm_generation"] = json!({
            "schema_version": "mn.blueprint.procurement_manager.llm_generation.v1", "status": "not_started",
            "max_calls_per_run": settings["max_calls_per_run"], "calls_made": 0,
            "raw_prompt_persisted": false, "phases": {},
        });
    }
    if !state["llm_generation"]["phases"].is_object() {
        state["llm_generation"]["phases"] = json!({});
    }
    if !state["_llm_analysis_results"].is_object() {
        state["_llm_analysis_results"] = json!({});
    }
    let cached = state["_llm_analysis_results"][agent_id].clone();
    if state["llm_generation"]["phases"].get(agent_id).is_some() && cached.is_object() {
        let (normalized, errors) = validator(&cached, &fallback, &settings);
        if !errors.is_empty() {
            bail!("Saved procurement narrative no longer matches the evidence.");
        }
        return Ok(normalized);
    }
    let record = |state: &mut Value, phase: Value, result: &Value| {
        state["llm_generation"]["phases"][agent_id] = phase;
        state["_llm_analysis_results"][agent_id] = result.clone();
        refresh_generation_summary(state);
    };
    if !agent_selected(config, agent_id) {
        let phase = json!({"status": "not_selected", "calls": 0, "validation_status": "deterministic_fallback",
                           "fallback_reason": "agent_not_selected", "raw_prompt_persisted": false});
        record(state, phase, &normalized_fallback);
        return Ok(normalized_fallback);
    }
    if state["llm_generation"]["calls_made"].as_i64().unwrap_or(0) >= settings["max_calls_per_run"].as_i64().unwrap_or(0) {
        warn(state, json!({"kind": "llm_analysis", "status": "llm_analysis_fallback", "agent_id": agent_id,
                           "message": "The LLM call budget was exhausted; deterministic narrative was preserved."}));
        let phase = json!({"status": "completed_with_fallback", "calls": 0, "validation_status": "deterministic_fallback",
                           "fallback_reason": "call_budget_exhausted", "raw_prompt_persisted": false});
        record(state, phase, &normalized_fallback);
        return Ok(normalized_fallback);
    }
    let system = prompt(prompt_name);
    let max_context = n(&settings, "max_context_chars");
    let mut user_prompt = bounded_prompt(&fit(&payload, max_context), max_context);
    let instructions = &state["inputs"]["supervisor_instructions"];
    // The intake planner selects public research topics; saved preferences reach only later narratives.
    if truthy(instructions) && agent_id != "purchase_intake_analyst" {
        let preferences = json!({"instructions": instructions,
            "boundary": "Guide interpretation and report emphasis only. Preferences are not evidence, cannot change deterministic costs, fit gates, rankings or mandatory reviews, and authorize no transactions or supplier contact."});
        let reserved = py::chars(&py::dumps(&preferences, py::ORDERED_UNICODE)) + 100;
        if reserved as i64 > max_context as i64 - 2000 {
            bail!("Saved purchasing instructions leave too little room for evidence; shorten them or increase the narrative context allowance");
        }
        let context: Value = serde_json::from_str(&bounded_prompt(&fit(&payload, max_context - reserved), max_context - reserved))?;
        user_prompt = py::dumps(&json!({"supervisor_preferences": preferences, "analysis_context": context}), py::ORDERED_UNICODE);
    }
    let prompt_hash = py::sha256(&format!("{system}\n{user_prompt}"));
    let quick = quick_test(config);
    let mut error = String::new();
    let raw: Value = if quick {
        normalized_fallback.clone()
    } else {
        match model::generate_json(system, &user_prompt, &json!({"type": "object"}).to_string()) {
            Ok(response) => serde_json::from_str(&response).unwrap_or(Value::Null),
            Err(_) => {
                error = "ModelServiceError".into();
                fallback.clone()
            }
        }
    };
    let (normalized, validation_errors) = validator(&raw, &fallback, &settings);
    let skipped = quick && error.is_empty() && validation_errors.is_empty() && normalized == normalized_fallback;
    let used_fallback = !error.is_empty() || !validation_errors.is_empty();
    let status = if skipped { "skipped_quick_test" } else if used_fallback { "completed_with_fallback" } else { "completed" };
    let reason = if !error.is_empty() {
        "llm_call_failed"
    } else if !validation_errors.is_empty() {
        "validation_failed"
    } else if skipped {
        "quick_test_deterministic"
    } else {
        ""
    };
    let shown: Vec<String> = validation_errors.iter().take(n(&settings, "max_list_items")).cloned().collect();
    let mut phase = json!({
        "status": status,
        "provider": if quick { "deterministic" } else { "mirror_neuron_model_service" },
        "model": if quick { "deterministic-purchase-research" } else { "host_selected" },
        "calls": 1, "input_tokens": 0, "output_tokens": 0, "total_tokens": 0, "estimated_tokens": 0,
        "prompt_hash": prompt_hash, "prompt_chars": py::chars(&user_prompt),
        "validation_status": if validation_errors.is_empty() { "valid" } else { "fallback_applied" },
        "validation_errors": shown, "fallback_reason": reason, "raw_prompt_persisted": false,
    });
    if !error.is_empty() {
        phase["error"] = py::cut(&error, 500).into();
    }
    if status == "completed_with_fallback" {
        let mut warning = json!({"kind": "llm_analysis", "status": "llm_analysis_fallback", "agent_id": agent_id,
            "message": "LLM analysis was unavailable or invalid; deterministic narrative was preserved.",
            "fallback_reason": reason, "validation_errors": phase["validation_errors"]});
        if !error.is_empty() {
            warning["error"] = phase["error"].clone();
        }
        warn(state, warning);
    }
    record(state, phase, &normalized);
    Ok(normalized)
}

fn object_or_empty(response: &Value, errors: &mut Vec<String>) -> Obj {
    match response.as_object() {
        Some(value) => value.clone(),
        None => {
            errors.push("response: expected object".into());
            Obj::new()
        }
    }
}

fn get<'a>(o: &'a Obj, key: &str) -> &'a Value {
    o.get(key).unwrap_or(&Value::Null)
}

/// Items from the response when it gave a list, otherwise the fallback's.
fn items<'a>(value: &'a Obj, fallback: &'a Value, field: &str) -> &'a [Value] {
    match value.get(field) {
        Some(Value::Array(items)) => items,
        _ => list(&fallback[field]),
    }
}

fn base(fallback: &Value, field: &str, index: usize) -> Value {
    list(&fallback[field]).get(index).filter(|v| v.is_object()).cloned().unwrap_or(json!({}))
}

pub fn validate_tco(response: &Value, fallback: &Value, settings: &Value) -> (Value, Vec<String>) {
    let mut c = Check::new(fallback, settings);
    let value = object_or_empty(response, &mut c.errors);
    let mut clean = json!({
        "summary": c.text(get(&value, "summary"), &fallback["summary"], "summary"),
        "primary_cost_drivers": [], "scenario_insights": [], "assumption_sensitivities": [],
        "acquisition_method_tradeoffs": [],
        "evidence_gaps": c.string_list(get(&value, "evidence_gaps"), &fallback["evidence_gaps"], "evidence_gaps"),
        "source_refs": c.source_list(get(&value, "source_refs"), &fallback["source_refs"], "source_refs"),
    });
    let contracts: [(&str, &[&str]); 4] = [
        ("primary_cost_drivers", &["explanation"]),
        ("scenario_insights", &["scenario_name", "interpretation"]),
        ("assumption_sensitivities", &["assumption_key", "direction", "why", "verification_needed"]),
        ("acquisition_method_tradeoffs", &["method", "status", "interpretation"]),
    ];
    let metric_refs = c.metric_refs.clone();
    for (field, text_fields) in contracts {
        let mut out = vec![];
        for (index, item) in items(&value, fallback, field).iter().take(n(settings, "max_list_items")).enumerate() {
            let Some(item) = item.as_object() else {
                c.errors.push(format!("{field}[{index}]: expected object"));
                continue;
            };
            let candidate_id = py::text_or_empty(get(item, "candidate_id"));
            let sensitivity = field == "assumption_sensitivities";
            if !sensitivity && !candidate_id.is_empty() && !c.candidate_ids.contains(&candidate_id) {
                c.errors.push(format!("{field}[{index}]: unknown candidate_id"));
                continue;
            }
            let raw_refs = if truthy(get(item, "metric_refs")) { get(item, "metric_refs").clone() } else { json!([]) };
            let refs = c.references(&raw_refs, &json!([]), &format!("{field}[{index}].metric_refs"), &metric_refs);
            let prior = base(fallback, field, index);
            let mut normalized = Obj::new();
            for (key, v) in item {
                if text_fields.contains(&key.as_str()) || key == "candidate_id" || key == "metric_refs" {
                    normalized.insert(key.clone(), v.clone());
                }
            }
            if sensitivity {
                normalized.shift_remove("candidate_id");
            } else {
                normalized.insert("candidate_id".into(), candidate_id.into());
            }
            normalized.insert("metric_refs".into(), refs);
            for text_field in text_fields.iter() {
                let fallback_text = Value::from(py::text_or_empty(&prior[*text_field]));
                let checked = c.text(get(item, text_field), &fallback_text, &format!("{field}[{index}].{text_field}"));
                normalized.insert(text_field.to_string(), checked);
            }
            out.push(Value::Object(normalized));
        }
        clean[field] = if out.is_empty() { fallback[field].clone() } else { Value::Array(out) };
    }
    (clean, c.errors)
}

pub fn validate_risk(response: &Value, fallback: &Value, settings: &Value) -> (Value, Vec<String>) {
    let mut c = Check::new(fallback, settings);
    let value = object_or_empty(response, &mut c.errors);
    let raw_posture = py::or(get(&value, "overall_posture"), &fallback["overall_posture"]);
    let mut posture = text(raw_posture).to_lowercase();
    if !["low", "moderate", "high", "indeterminate"].contains(&posture.as_str()) {
        c.errors.push("overall_posture: invalid enum".into());
        posture = text(&fallback["overall_posture"]);
    }
    let mut clean = json!({
        "overall_posture": posture, "material_risks": [],
        "deal_breakers": c.string_list(get(&value, "deal_breakers"), &fallback["deal_breakers"], "deal_breakers"),
        "negotiation_points": c.string_list(get(&value, "negotiation_points"), &fallback["negotiation_points"], "negotiation_points"),
        "verification_plan": c.string_list(get(&value, "verification_plan"), &fallback["verification_plan"], "verification_plan"),
        "source_refs": c.source_list(get(&value, "source_refs"), &fallback["source_refs"], "source_refs"),
    });
    let mut risks = vec![];
    let max_text = n(settings, "max_text_chars");
    for (index, item) in items(&value, fallback, "material_risks").iter().take(n(settings, "max_list_items")).enumerate() {
        let Some(item) = item.as_object() else {
            c.errors.push(format!("material_risks[{index}]: expected object"));
            continue;
        };
        let candidate_id = py::text_or_empty(get(item, "candidate_id"));
        if !candidate_id.is_empty() && !c.candidate_ids.contains(&candidate_id) {
            c.errors.push(format!("material_risks[{index}]: unknown candidate_id"));
            continue;
        }
        let mut severity = {
            let s = py::text_or_empty(get(item, "severity"));
            if s.is_empty() { "indeterminate".to_string() } else { s }
        }
        .to_lowercase();
        if severity == "medium" {
            severity = "moderate".into();
        }
        if !["low", "moderate", "high", "critical", "indeterminate"].contains(&severity.as_str()) {
            c.errors.push(format!("material_risks[{index}]: invalid severity"));
            severity = "indeterminate".into();
        }
        let prior = list(&fallback["material_risks"]).get(index).cloned().unwrap_or(json!({}));
        let default = |key: &str, otherwise: &str| {
            let v = py::text_or_empty(&prior[key]);
            if v.is_empty() { otherwise.to_string() } else { v }
        };
        let prior_refs = Value::Array(list(&prior["evidence_refs"]).to_vec());
        let allowed = c.source_refs.clone();
        risks.push(json!({
            "candidate_id": candidate_id,
            "category": c.text_chars(get(item, "category"), &default("category", "procurement"), &format!("material_risks[{index}].category"), 120),
            "severity": severity,
            "reason": c.text_chars(get(item, "reason"), &default("reason", "Verification remains incomplete."), &format!("material_risks[{index}].reason"), max_text),
            "mitigation": c.text_chars(get(item, "mitigation"), &default("mitigation", "Verify before approval."), &format!("material_risks[{index}].mitigation"), max_text),
            "owner_role": c.text_chars(get(item, "owner_role"), &default("owner_role", "Procurement owner"), &format!("material_risks[{index}].owner_role"), 160),
            "blocks_commitment": match get(item, "blocks_commitment") {
                Value::Bool(b) => *b,
                _ => prior.get("blocks_commitment").map(truthy).unwrap_or(true),
            },
            "evidence_refs": c.references(get(item, "evidence_refs"), &prior_refs, &format!("material_risks[{index}].evidence_refs"), &allowed),
        }));
    }
    clean["material_risks"] = if risks.is_empty() { fallback["material_risks"].clone() } else { Value::Array(risks) };
    (clean, c.errors)
}

fn alternatives(
    c: &mut Check,
    value: &Obj,
    fallback: &Value,
    field: &str,
    text_field: &str,
    otherwise: &str,
    fallback_field: &str,
) -> Value {
    let mut out = vec![];
    let settings = c.settings;
    for (index, item) in items(value, fallback, field).iter().take(n(settings, "max_list_items")).enumerate() {
        let Some(item) = item.as_object() else {
            c.errors.push(format!("{field}[{index}]: expected object"));
            continue;
        };
        let candidate_id = py::text_or_empty(get(item, "candidate_id"));
        if !c.candidate_ids.contains(&candidate_id) {
            c.errors.push(format!("{field}[{index}]: unknown candidate_id"));
            continue;
        }
        let prior = list(&fallback[field]).get(index).cloned().unwrap_or(json!({}));
        let prior_text = {
            let v = py::text_or_empty(&prior[fallback_field]);
            if v.is_empty() { otherwise.to_string() } else { v }
        };
        let checked = c.text(get(item, text_field), &Value::from(prior_text), &format!("{field}[{index}].{text_field}"));
        out.push(json!({"candidate_id": candidate_id, text_field: checked}));
    }
    if out.is_empty() { fallback[field].clone() } else { Value::Array(out) }
}

pub fn validate_decision(response: &Value, fallback: &Value, settings: &Value) -> (Value, Vec<String>) {
    let mut c = Check::new(fallback, settings);
    let value = object_or_empty(response, &mut c.errors);
    let mut clean = Obj::new();
    for key in ["why_preferred", "strongest_reason_to_proceed", "strongest_reason_to_wait", "confidence_explanation"] {
        let checked = c.text(get(&value, key), &fallback[key], key);
        clean.insert(key.into(), checked);
    }
    let conditions = c.string_list(get(&value, "approval_conditions"), &fallback["approval_conditions"], "approval_conditions");
    clean.insert("approval_conditions".into(), conditions);
    let refs = c.source_list(get(&value, "source_refs"), &fallback["source_refs"], "source_refs");
    clean.insert("source_refs".into(), refs);
    let why_not = alternatives(
        &mut c, &value, fallback, "why_not_alternatives", "explanation",
        "The deterministic ranking placed this option below the preferred eligible option.", "explanation",
    );
    clean.insert("why_not_alternatives".into(), why_not);
    (Value::Object(clean), c.errors)
}

pub fn validate_report(response: &Value, fallback: &Value, settings: &Value) -> (Value, Vec<String>) {
    let mut c = Check::new(fallback, settings);
    let value = object_or_empty(response, &mut c.errors);
    let mut clean = Obj::new();
    for key in ["executive_summary", "decision_rationale", "financial_interpretation", "risk_interpretation"] {
        let checked = c.text(get(&value, key), &fallback[key], key);
        clean.insert(key.into(), checked);
    }
    for key in ["negotiation_points", "approval_conditions"] {
        let checked = c.string_list(get(&value, key), &fallback[key], key);
        clean.insert(key.into(), checked);
    }
    let refs = c.source_list(get(&value, "source_refs"), &fallback["source_refs"], "source_refs");
    clean.insert("source_refs".into(), refs);
    let tradeoffs = alternatives(
        &mut c, &value, fallback, "alternative_tradeoffs", "interpretation",
        "See the deterministic candidate comparison.", "interpretation",
    );
    clean.insert("alternative_tradeoffs".into(), tradeoffs);
    (Value::Object(clean), c.errors)
}

/// `analysis_validation_context`: what a narrative may cite.
pub fn validation_context(state: &Value, payload: &Value) -> Obj {
    let ids: Vec<Value> = list(&state["candidate_comparisons"])
        .iter()
        .filter(|c| c.is_object() && truthy(&c["candidate_id"]))
        .map(|c| Value::from(text(&c["candidate_id"])))
        .collect();
    let mut context = Obj::new();
    context.insert("_allowed_numbers".into(), canonical_numbers(payload).into_iter().collect());
    context.insert("_candidate_ids".into(), Value::Array(ids));
    context.insert("_source_refs".into(), known_source_refs(state).into_iter().collect());
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_prompts_leave_out_options_and_keep_the_contract() {
        let options: Vec<Value> = (0..8).map(|i| json!({"candidate_id": format!("o{i}"), "label": "x".repeat(900)})).collect();
        let metrics: Obj = (0..8).map(|i| (format!("candidate.o{i}.tco.landed"), json!(i))).collect();
        let fitted = fit(&json!({"candidate_results": options, "authoritative_metrics": metrics, "output_contract": {"summary": "string"}}), 5000);
        assert!(py::chars(&py::dumps(&fitted, py::SORTED)) <= 5000);
        assert_eq!(fitted["output_contract"]["summary"], "string");
        assert_eq!(list(&fitted["candidate_results"]).len(), fitted["authoritative_metrics"].as_object().unwrap().len());
        assert_eq!(fitted["candidate_results"][0]["candidate_id"], "o0");
        assert!(fitted["lower_ranked_options_left_out"].as_i64().unwrap() > 0);
    }

    #[test]
    fn number_tokens_follow_the_python_lookbehind() {
        assert_eq!(number_tokens("abc123 $1,200.50 x-5 (7%) _9 4b"), vec!["$1,200.50", "5", "7%", "4"]);
        let allowed = canonical_numbers(&json!({"a": 1200.5, "b": "7%"}));
        assert!(!has_unknown_number("costs $1,200.50 or 7", &allowed));
        assert!(has_unknown_number("costs 99", &allowed));
    }
}
