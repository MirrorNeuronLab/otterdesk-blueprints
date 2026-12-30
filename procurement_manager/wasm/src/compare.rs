//! Candidate research, lifecycle cost model, risk review and recommendation audit
//! (port of `domain/comparison.py`). Float arithmetic follows Python step for step,
//! including where an empty `sum()` stays the integer 0.
use crate::decision;
use crate::llm::{self, Request};
use crate::py::{self, Obj, list, text, truthy};
use crate::{quotes, research};
use anyhow::{Result, bail};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Value, json};
use std::{cmp::Ordering, sync::LazyLock};

static MONEY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d[\d,]*(?:\.\d+)?").expect("pattern"));
static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d+(?:\.\d+)?").expect("pattern"));

fn missing(value: &Value) -> bool {
    value.is_null() || value == ""
}

/// `float(value)`, or a regex scrape of `str(value)` when that fails.
fn scrape(value: &Value, pattern: &Regex, strip_commas: bool) -> Option<f64> {
    if let Some(x) = py::to_float(value) {
        return Some(x);
    }
    let source = text(value);
    let found = pattern.find(&source)?.as_str();
    let cleaned = if strip_commas { found.replace(',', "") } else { found.to_string() };
    cleaned.parse().ok()
}

pub fn money(value: &Value) -> Option<f64> {
    if missing(value) { None } else { scrape(value, &MONEY_RE, true).map(py::round2) }
}

pub fn number(value: &Value) -> Option<f64> {
    if missing(value) { None } else { scrape(value, &NUMBER_RE, false) }
}

fn rate(value: &Value) -> Option<f64> {
    let n = number(value)?;
    Some(if value.as_str().is_some_and(|s| s.contains('%')) { n / 100.0 } else { n })
}

fn or0(x: Option<f64>) -> f64 {
    x.filter(|v| *v != 0.0).unwrap_or(0.0)
}

const ALIASES: [(&str, &str); 7] = [
    ("min_warranty_years", "warranty_years"),
    ("local_delivery_required", "local_delivery_available"),
    ("local_setup_required", "local_setup_available"),
    ("local_pickup_required", "local_pickup_available"),
    ("shipping_required", "shipping_available"),
    ("available_for_purchase_required", "available_for_purchase"),
    ("max_lead_time_business_days", "lead_time_business_days"),
];

fn candidate_value(candidate: &Obj, key: &str) -> Value {
    if let Some(v) = candidate.get(key) {
        return v.clone();
    }
    let alias = ALIASES.iter().find(|(k, _)| *k == key).map(|(_, a)| *a);
    if let Some(a) = alias.and_then(|a| candidate.get(a)) {
        return a.clone();
    }
    let empty = Obj::new();
    let specs = candidate.get("specifications").and_then(Value::as_object).unwrap_or(&empty);
    if let Some(v) = specs.get(key).or_else(|| specs.get(alias.unwrap_or(""))) {
        return v.clone();
    }
    // Suppliers state `width_cm` or `system_ram_gb`; requirements ask for `max_width` or `min_system_ram_gb`.
    let Some(name) = key.strip_prefix("min_").or_else(|| key.strip_prefix("max_")) else { return Value::Null };
    let unit = |k: &str| k.strip_prefix(name).is_some_and(|rest| rest.starts_with('_') && !rest[1..].contains('_'));
    let found = candidate.get(name).or_else(|| specs.get(name));
    found.or_else(|| specs.iter().find(|(k, _)| unit(k)).map(|(_, v)| v)).cloned().unwrap_or(Value::Null)
}

/// Words match when the supplier's value states the required one: `Matte black` meets `black`.
fn states(observed: &Value, required: &Value) -> bool {
    let words = |v: &Value| format!(" {} ", crate::inputs::normalize_label(&text(v)));
    let (observed, required) = (words(observed), words(required));
    observed == required
        || (required.trim().len() > 1 && observed.contains(&required)
            && ![" no ", " not ", " non ", " without ", " except "].iter().any(|n| observed.contains(n)))
}

/// What each option is checked against: the comparison date, currency and deadline.
struct Terms {
    as_of: Option<NaiveDate>,
    needed_by: Option<NaiveDate>,
    currency: String,
}

/// The gates an option must pass, and each requirement's result: met, not met or not stated.
/// Requirements in free words cannot be checked; they are listed for the supplier to confirm.
fn constraint_checks(inputs: &Obj, candidate: &Obj, metrics: &Obj, terms: &Terms) -> (Obj, Vec<Value>, Option<NaiveDate>) {
    let get = |k: &str| candidate.get(k).cloned().unwrap_or(Value::Null);
    let priced = metrics["price_stated"] == true;
    let (mut checks, mut results) = (Obj::new(), vec![]);
    let mut put = |key: &str, passed: bool, stated: bool, required: Value, observed: Value| {
        let result = if passed { "met" } else if stated { "not_met" } else { "not_stated" };
        results.push(json!({"key": key, "result": result, "required": required, "observed": observed}));
        if !key.starts_with("must_have_") {
            checks.insert(key.into(), passed.into());
        }
    };
    let budget = money(inputs.get("budget").unwrap_or(&Value::Null));
    let total = metrics["landed_acquisition_cost"].as_f64();
    put("budget", budget.is_none() || priced && total.zip(budget).is_some_and(|(q, b)| q <= b), priced, opt(budget), opt(total.filter(|_| priced)));
    for (key, required) in &py::dict(inputs.get("constraints").unwrap_or(&Value::Null)) {
        if missing(required) {
            continue;
        }
        if key.starts_with("must_have_") {
            put(key, false, false, required.clone(), Value::Null);
            continue;
        }
        let observed = candidate_value(candidate, key);
        let passed = if key.starts_with("min_") || key.starts_with("max_") {
            match (number(&observed), number(required)) {
                (Some(o), Some(r)) => if key.starts_with("min_") { o >= r } else { o <= r },
                _ => false,
            }
        } else if key.ends_with("_required") {
            truthy(&observed) == truthy(required)
        } else {
            !missing(&observed) && states(&observed, required)
        };
        put(key, passed, !missing(&observed), required.clone(), observed);
    }
    put("landed_cost_inputs_present", priced, false, Value::Null, Value::Null);
    // These apply only when the quote settles them; an unstated date is a question, not a failure.
    if let (Some(valid), Some(today)) = (quotes::date(&py::text_or_empty(&get("quote_valid_until"))), terms.as_of) {
        put("quote_current", valid >= today, true, today.to_string().into(), valid.to_string().into());
    }
    if let Some(code) = quotes::currency_code(&py::text_or_empty(&get("currency"))).filter(|c| *c != terms.currency) {
        put("currency_matches", false, true, terms.currency.clone().into(), code.into());
    }
    let delivery = quotes::date(&py::text_or_empty(&get("delivery_date"))).or_else(|| {
        terms.as_of.zip(number(&get("lead_time_business_days")).filter(|d| *d >= 0.0)).map(|(t, d)| decision::business_days(t, d.ceil() as i64))
    });
    if let (Some(needed), Some(delivery)) = (terms.needed_by, delivery) {
        put("needed_by", delivery <= needed, true, needed.to_string().into(), delivery.to_string().into());
    }
    (checks, results, delivery)
}

#[derive(Clone)]
pub struct Parameters {
    horizon_years: i64,
    discount_rate: f64,
    tax_rate: Option<f64>,
    electricity_rate_per_kwh: Option<f64>,
    active_hours_per_year: f64,
    idle_hours_per_year: f64,
    loaded_labor_cost_per_hour: f64,
    downtime_cost_per_hour: f64,
    expected_downtime_hours_per_year: f64,
    annual_maintenance_reserve: f64,
    residual_value_percent: f64,
    scenarios: Vec<Value>,
    source_refs: Vec<Value>,
}

fn horizon(value: &Value, default: i64) -> i64 {
    let n = number(value).filter(|v| *v != 0.0).map(|v| v.trunc() as i64).unwrap_or(default);
    n.max(1)
}

fn analysis_parameters(inputs: &Obj) -> Result<Parameters> {
    let raw = py::dict(inputs.get("analysis").unwrap_or(&Value::Null));
    let get = |k: &str| raw.get(k).cloned().unwrap_or(Value::Null);
    let p = Parameters {
        horizon_years: horizon(&get("horizon_years"), 3),
        discount_rate: or0(rate(&get("discount_rate"))),
        tax_rate: rate(&get("tax_rate")),
        electricity_rate_per_kwh: number(&get("electricity_rate_per_kwh")),
        active_hours_per_year: or0(number(&get("active_hours_per_year"))),
        idle_hours_per_year: or0(number(&get("idle_hours_per_year"))),
        loaded_labor_cost_per_hour: or0(money(&get("loaded_labor_cost_per_hour"))),
        downtime_cost_per_hour: or0(money(&get("downtime_cost_per_hour"))),
        expected_downtime_hours_per_year: or0(number(&get("expected_downtime_hours_per_year"))),
        annual_maintenance_reserve: or0(money(&get("annual_maintenance_reserve"))),
        residual_value_percent: or0(rate(&get("residual_value_percent"))),
        scenarios: list(&get("scenarios")).to_vec(),
        source_refs: list(&get("source_refs")).to_vec(),
    };
    for (key, value) in [
        ("discount_rate", Some(p.discount_rate)), ("tax_rate", p.tax_rate),
        ("electricity_rate_per_kwh", p.electricity_rate_per_kwh), ("active_hours_per_year", Some(p.active_hours_per_year)),
        ("idle_hours_per_year", Some(p.idle_hours_per_year)), ("loaded_labor_cost_per_hour", Some(p.loaded_labor_cost_per_hour)),
        ("downtime_cost_per_hour", Some(p.downtime_cost_per_hour)),
        ("expected_downtime_hours_per_year", Some(p.expected_downtime_hours_per_year)),
        ("annual_maintenance_reserve", Some(p.annual_maintenance_reserve)),
        ("residual_value_percent", Some(p.residual_value_percent)),
    ] {
        if value.is_some_and(|v| v < 0.0) {
            bail!("analysis.{key} must be non-negative");
        }
    }
    if p.residual_value_percent > 1.0 {
        bail!("analysis.residual_value_percent must be between 0 and 1");
    }
    Ok(p)
}

fn annuity_factor(rate: f64, years: i64) -> f64 {
    if rate == 0.0 { years as f64 } else { (1.0 - (1.0 + rate).powf(-(years as f64))) / rate }
}

fn recovery_factor(rate: f64, years: i64) -> f64 {
    if rate == 0.0 {
        return 1.0 / years as f64;
    }
    let growth = (1.0 + rate).powf(years as f64);
    rate * growth / (growth - 1.0)
}

/// A Python `sum()` result: the integer 0 when nothing was added.
#[derive(Clone, Copy)]
struct Sum {
    value: f64,
    any: bool,
}

impl Sum {
    fn of(values: impl IntoIterator<Item = f64>) -> Self {
        let mut sum = Sum { value: 0.0, any: false };
        for v in values {
            sum.value += v;
            sum.any = true;
        }
        sum
    }
    fn rounded(self) -> Value {
        if self.any { py::float(py::round2(self.value)) } else { Value::from(0) }
    }
}

fn opt(x: Option<f64>) -> Value {
    x.map(py::float).unwrap_or(Value::Null)
}

fn f(x: f64) -> Value {
    py::float(x)
}

fn cost_metrics(candidate: &Obj, p: &Parameters) -> Obj {
    let get = |k: &str| candidate.get(k).cloned().unwrap_or(Value::Null);
    let horizon = p.horizon_years;
    let discount = p.discount_rate;
    let base_value = if candidate.contains_key("quote_subtotal") { get("quote_subtotal") } else { get("asking_price") };
    let observed_base = money(&base_value);
    let base = or0(observed_base);
    let options = Sum::of(list(&get("mandatory_options")).iter().filter(|i| i.is_object()).map(|i| or0(money(&i["cost"]))));
    let mandatory = if options.any { py::round2(options.value) } else { 0.0 };
    let shipping = or0(money(&get("shipping_cost")));
    let setup = or0(money(&get("setup_cost")));
    let other = or0(money(&get("other_acquisition_cost")));
    let taxable = py::round2(base + mandatory + shipping + setup + other);
    let explicit_tax = money(&get("sales_tax_estimate"));
    let tax_rate = rate(&get("tax_rate")).or(p.tax_rate);
    let complete = observed_base.is_some() && (explicit_tax.is_some() || tax_rate.is_some());
    let sales_tax = or0(explicit_tax.or_else(|| tax_rate.map(|r| py::round2(taxable * r))));
    let vendor_cash = py::round2(taxable + sales_tax);

    let labor = py::dict(&get("internal_labor_hours"));
    let hours = Sum::of(labor.values().map(|v| or0(number(v))));
    let internal = py::round2(hours.value * p.loaded_labor_cost_per_hour);
    let landed = py::round2(vendor_cash + internal);

    let power = py::dict(&get("power_model"));
    let pget = |k: &str| power.get(k).cloned().unwrap_or(Value::Null);
    let active_watts: f64 = ["gpu_tgp_watts", "cpu_tdp_watts", "system_overhead_planning_watts"]
        .iter()
        .map(|k| or0(number(&pget(k))))
        .sum();
    let idle_watts = or0(number(&pget("idle_system_planning_watts")));
    let kwh = py::round2((active_watts * p.active_hours_per_year + idle_watts * p.idle_hours_per_year) / 1000.0);
    let energy = p.electricity_rate_per_kwh.map(|r| py::round2(kwh * r)).unwrap_or(0.0);
    let support = or0(money(&get("annual_support_cost")));
    let software = or0(money(&get("annual_software_cost")));
    let maintenance = p.annual_maintenance_reserve + or0(money(&get("additional_annual_maintenance_cost")));
    let annual_financial = py::round2(energy + support + software + maintenance);

    let downtime_hours = number(&get("expected_downtime_hours_per_year")).unwrap_or(p.expected_downtime_hours_per_year);
    let downtime = py::round2(downtime_hours * p.downtime_cost_per_hour);
    let (mut recurring, mut one_time) = (0.0, 0.0);
    for risk in list(&get("risk_events")).iter().filter(|r| r.is_object()) {
        let loss = or0(number(&risk["probability"])) * or0(money(&risk["financial_impact"]));
        if risk["frequency"] == "annual" { recurring += loss } else { one_time += loss }
    }
    let annual_risk = py::round2(downtime + recurring);
    let residual = py::round2(base * p.residual_value_percent);
    let factor = annuity_factor(discount, horizon);
    let discounted_residual = residual / (1.0 + discount).powf(horizon as f64);
    let financial_npv = py::round2(landed + annual_financial * factor - discounted_residual);
    let risk_npv = py::round2(financial_npv + annual_risk * factor + one_time);
    let undiscounted = py::round2(landed + annual_financial * horizon as f64 - residual);
    let productive = p.active_hours_per_year * horizon as f64;
    let open = list(&get("open_cost_items")).to_vec();
    let status = if !open.is_empty() || !complete {
        "partial_unpriced_items_remain"
    } else {
        "modeled_from_supplied_costs_and_assumptions"
    };
    let per_hour = |x: f64| if productive != 0.0 { f(py::round2(x / productive)) } else { Value::Null };
    let value = json!({
        "model_status": status, "landed_cost_input_complete": complete, "excluded_or_unpriced_costs": open,
        "base_purchase_price": f(base), "mandatory_options_cost": options.rounded(), "taxable_vendor_cost": f(taxable),
        "price_stated": observed_base.is_some(), "sales_tax_estimate": f(sales_tax), "vendor_cash_cost": f(vendor_cash), "internal_labor_hours": hours.rounded(),
        "internal_implementation_cost": f(internal), "landed_acquisition_cost": f(landed),
        "active_power_watts": f(py::round2(active_watts)), "idle_power_watts": f(py::round2(idle_watts)),
        "power_measurement_status": pget("measurement_status"), "annual_energy_kwh": f(kwh), "annual_energy_cost": f(energy),
        "annual_maintenance_reserve": f(py::round2(maintenance)),
        "annual_support_and_software_cost": f(py::round2(support + software)),
        "annual_financial_operating_cost": f(annual_financial), "annual_downtime_exposure": f(downtime),
        "annual_risk_exposure": f(annual_risk), "residual_value": f(residual), "undiscounted_lifecycle_cost": f(undiscounted),
        "financial_npv_tco": f(financial_npv), "risk_adjusted_npv_tco": f(risk_npv),
        "equivalent_annual_cost": f(py::round2(risk_npv * recovery_factor(discount, horizon))),
        "financial_cost_per_productive_hour": per_hour(financial_npv),
        "risk_adjusted_cost_per_productive_hour": per_hour(risk_npv),
    });
    value.as_object().expect("object").clone()
}

fn scenario_analysis(candidate: &Obj, p: &Parameters) -> Vec<Value> {
    let mut results = vec![];
    for (index, raw) in p.scenarios.iter().enumerate() {
        let Some(raw) = raw.as_object() else { continue };
        let mut s = p.clone();
        if let Some(v) = raw.get("horizon_years") {
            s.horizon_years = horizon(v, 1);
        }
        let n = |k: &str| raw.get(k).map(|v| or0(number(v)));
        if let Some(v) = n("electricity_rate_per_kwh") { s.electricity_rate_per_kwh = Some(v) }
        if let Some(v) = n("active_hours_per_year") { s.active_hours_per_year = v }
        if let Some(v) = n("idle_hours_per_year") { s.idle_hours_per_year = v }
        if let Some(v) = n("loaded_labor_cost_per_hour") { s.loaded_labor_cost_per_hour = v }
        if let Some(v) = n("downtime_cost_per_hour") { s.downtime_cost_per_hour = v }
        if let Some(v) = n("expected_downtime_hours_per_year") { s.expected_downtime_hours_per_year = v }
        if let Some(v) = n("annual_maintenance_reserve") { s.annual_maintenance_reserve = v }
        let r = |k: &str| raw.get(k).map(|v| or0(rate(v)));
        if let Some(v) = r("discount_rate") { s.discount_rate = v }
        if let Some(v) = r("tax_rate") { s.tax_rate = Some(v) }
        if let Some(v) = r("residual_value_percent") { s.residual_value_percent = v }
        let m = cost_metrics(candidate, &s);
        let name = raw.get("name").filter(|v| truthy(v)).map(text).unwrap_or_else(|| format!("scenario_{}", index + 1));
        results.push(json!({
            "name": name, "financial_npv_tco": m["financial_npv_tco"], "risk_adjusted_npv_tco": m["risk_adjusted_npv_tco"],
            "equivalent_annual_cost": m["equivalent_annual_cost"], "annual_energy_cost": m["annual_energy_cost"],
            "annual_downtime_exposure": m["annual_downtime_exposure"], "residual_value": m["residual_value"],
        }));
    }
    results
}

fn acquisition_methods(candidate: &Obj, vendor_cash: f64, discount: f64) -> Vec<Value> {
    let mut methods = vec![json!({"method": "cash", "status": "modeled", "nominal_cash_outflow": f(vendor_cash),
        "present_value_cost": f(vendor_cash), "incremental_present_value_vs_cash": f(0.0)})];
    let mut options = list(candidate.get("acquisition_methods").unwrap_or(&Value::Null)).to_vec();
    let names: Vec<String> = options.iter().filter(|o| o.is_object()).map(|o| py::clean(&o["method"]).to_lowercase()).collect();
    if !names.iter().any(|n| n == "finance") {
        options.push(json!({"method": "finance", "missing_terms": ["eligible amount", "down payment", "APR", "term", "fees"]}));
    }
    if !names.iter().any(|n| n == "lease") {
        options.push(json!({"method": "lease", "missing_terms": [
            "monthly payment", "term", "upfront payment", "fees", "end-of-term return or buyout terms"]}));
    }
    for option in options.iter().filter(|o| o.is_object()) {
        let method = {
            let m = py::text_or_empty(&option["method"]);
            if m.is_empty() { "unknown".to_string() } else { m }
        }
        .trim()
        .to_lowercase();
        let months = number(&option["term_months"]).filter(|v| *v != 0.0).map(|v| v.trunc() as i64).unwrap_or(0);
        let down = or0(money(&option["down_payment"]));
        let fees = or0(money(&option["fees"]));
        let apr = rate(&option["annual_percentage_rate"]);
        let monthly_discount = discount / 12.0;
        if method == "finance" && months != 0 && apr.is_some() {
            let principal = (vendor_cash - down).max(0.0);
            let monthly = or0(apr) / 12.0;
            let payment = if monthly == 0.0 {
                principal / months as f64
            } else {
                let growth = (1.0 + monthly).powf(months as f64);
                principal * monthly * growth / (growth - 1.0)
            };
            let pv = py::round2(down + fees + payment * annuity_factor(monthly_discount, months));
            methods.push(json!({"method": method, "status": "modeled", "monthly_payment": f(py::round2(payment)),
                "nominal_cash_outflow": f(py::round2(down + fees + payment * months as f64)),
                "financing_cost": f(py::round2(payment * months as f64 - principal + fees)),
                "present_value_cost": f(pv), "incremental_present_value_vs_cash": f(py::round2(pv - vendor_cash))}));
        } else if method == "lease" && months != 0 && money(&option["monthly_payment"]).is_some() {
            let payment = or0(money(&option["monthly_payment"]));
            let buyout = or0(money(&option["buyout_cost"]));
            let pv = py::round2(
                down + fees + payment * annuity_factor(monthly_discount, months)
                    + buyout / (1.0 + monthly_discount).powf(months as f64),
            );
            methods.push(json!({"method": method, "status": "modeled", "monthly_payment": f(payment),
                "nominal_cash_outflow": f(py::round2(down + fees + payment * months as f64 + buyout)),
                "present_value_cost": f(pv), "incremental_present_value_vs_cash": f(py::round2(pv - vendor_cash))}));
        } else {
            methods.push(json!({"method": method, "status": "not_modeled_missing_terms",
                "missing_terms": list(&option["missing_terms"])}));
        }
    }
    methods
}

/// Structured options from JSON files, then the options read from supplier quotes.
fn candidate_records(documents: &[Value], quotes: &Value) -> Vec<Obj> {
    let mut candidates = vec![];
    for document in documents {
        if py::text_or_empty(&document["suffix"]).to_lowercase() != ".json" {
            continue;
        }
        let raw = {
            let t = py::text_or_empty(&document["text"]);
            if t.is_empty() { "{}".to_string() } else { t }
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else { continue };
        let Some(values) = parsed.get("candidates").and_then(Value::as_array) else { continue };
        for value in values {
            if let Some(candidate) = value.as_object() {
                let mut candidate = candidate.clone();
                candidate.entry("source_ref").or_insert(document["source_ref"].clone());
                candidates.push(candidate);
            }
        }
    }
    let ids: Vec<Value> = candidates.iter().filter_map(|c| c.get("candidate_id").cloned()).collect();
    for quote in list(quotes) {
        let mut quote = py::dict(quote);
        if ids.contains(&quote["candidate_id"]) {
            quote["candidate_id"] = format!("{}-quote", text(&quote["candidate_id"])).into();
        }
        candidates.push(quote);
    }
    candidates
}

/// The request's currency, or the one the first priced quote states.
fn comparison_currency(inputs: &Obj, candidates: &[Obj]) -> String {
    let stated = inputs.get("currency").filter(|v| truthy(v)).map(text);
    stated
        .or_else(|| candidates.iter().find_map(|c| quotes::currency_code(&py::text_or_empty(c.get("currency")?)).map(String::from)))
        .unwrap_or_else(|| "USD".into())
}

fn cmp_f64(a: &Value, b: &Value) -> Ordering {
    a.as_f64().unwrap_or(0.0).partial_cmp(&b.as_f64().unwrap_or(0.0)).unwrap_or(Ordering::Equal)
}

fn rank(comparisons: &mut [Value], cost: impl Fn(&Value) -> &Value) {
    comparisons.sort_by(|a, b| {
        (!truthy(&a["hard_constraints_passed"]))
            .cmp(&!truthy(&b["hard_constraints_passed"]))
            .then_with(|| (a["price_stated"] == false).cmp(&(b["price_stated"] == false)))
            .then_with(|| cmp_f64(cost(a), cost(b)))
            .then_with(|| text(&a["candidate_id"]).cmp(&text(&b["candidate_id"])))
    });
}

fn label(candidate: &Obj, keys: &[&str], index: usize) -> String {
    keys.iter()
        .filter_map(|k| candidate.get(*k).filter(|v| truthy(v)))
        .map(text)
        .next()
        .unwrap_or_else(|| format!("Candidate {index}"))
}

fn candidate_id(candidate: &Obj, index: usize) -> String {
    candidate.get("candidate_id").filter(|v| truthy(v)).map(text).unwrap_or_else(|| format!("candidate_{index}"))
}

fn commercial_comparisons(inputs: &Obj, candidates: &[Obj], terms: &Terms) -> Result<Vec<Value>> {
    let p = analysis_parameters(inputs)?;
    let mut comparisons = vec![];
    for (index, candidate) in candidates.iter().enumerate().map(|(i, c)| (i + 1, c)) {
        let get = |k: &str| candidate.get(k).cloned().unwrap_or(Value::Null);
        let metrics = cost_metrics(candidate, &p);
        let (checks, results, delivery) = constraint_checks(inputs, candidate, &metrics, terms);
        let tax_rate = rate(&get("tax_rate")).or(p.tax_rate);
        let tax_basis = if money(&get("sales_tax_estimate")).is_some() { "quoted" } else if tax_rate.is_some() { "estimated" } else { "not_stated" };
        let mut not_quoted = vec![];
        if missing(&get("shipping_cost")) {
            not_quoted.push("shipping");
        }
        if tax_basis == "not_stated" {
            not_quoted.push("sales tax");
        }
        let mut urls = vec![get("source_url")];
        urls.extend(list(&get("mandatory_options")).iter().filter(|i| i.is_object()).map(|i| i["source_url"].clone()));
        urls.extend(list(&py::dict(&get("power_model")).get("source_urls").cloned().unwrap_or(Value::Null)).iter().cloned());
        urls.extend(p.source_refs.iter().cloned());
        let urls = py::unique(urls.into_iter().filter(truthy));
        let passed = checks.values().all(truthy);
        let vendor_cash = metrics["vendor_cash_cost"].as_f64().unwrap_or(0.0);
        comparisons.push(json!({
            "candidate_id": candidate_id(candidate, index),
            "label": label(candidate, &["name", "model"], index),
            "vendor": get("vendor"), "source_ref": get("source_ref"), "source_url": get("source_url"),
            "source_urls": urls, "source_type": get("source_type"),
            "observed_at": py::or(&get("observed_at"), &get("quote_date")),
            "availability_status": get("availability_status"), "available_for_purchase": get("available_for_purchase"),
            "quote_valid_until": get("quote_valid_until"), "source_locator": get("source_locator"),
            "delivery_estimate": delivery.map(|d| d.to_string()), "currency": py::or(&get("currency"), &json!(terms.currency)),
            "quantity": get("quantity"), "price_stated": metrics["price_stated"],
            "tax_basis": tax_basis, "tax_rate": opt(tax_rate), "costs_not_quoted": not_quoted,
            "requirement_results": results, "quote_questions": list(&get("quote_questions")),
            "lead_time_business_days": opt(number(&get("lead_time_business_days"))),
            "quote_subtotal": metrics["base_purchase_price"], "sales_tax_estimate": metrics["sales_tax_estimate"],
            "known_upfront_cost": metrics["landed_acquisition_cost"],
            "known_three_year_cost": metrics["undiscounted_lifecycle_cost"],
            "tco": metrics,
            "scenario_analysis": scenario_analysis(candidate, &p),
            "acquisition_method_analysis": acquisition_methods(candidate, vendor_cash, p.discount_rate),
            "tco_methodology": {
                "horizon_years": p.horizon_years, "discount_rate": f(p.discount_rate), "tax_rate": opt(p.tax_rate),
                "electricity_rate_per_kwh": opt(p.electricity_rate_per_kwh),
                "active_hours_per_year": f(p.active_hours_per_year), "idle_hours_per_year": f(p.idle_hours_per_year),
                "loaded_labor_cost_per_hour": f(p.loaded_labor_cost_per_hour),
                "downtime_cost_per_hour": f(p.downtime_cost_per_hour),
                "expected_downtime_hours_per_year": f(p.expected_downtime_hours_per_year),
                "annual_maintenance_reserve": f(p.annual_maintenance_reserve),
                "residual_value_percent": f(p.residual_value_percent),
                "methods": [
                    "landed acquisition cost", "discounted lifecycle cost (NPV TCO)",
                    "risk-adjusted NPV including downtime exposure", "equivalent annual cost", "cost per productive hour",
                    "cash-versus-finance-versus-lease comparison when terms are supplied", "scenario sensitivity",
                ],
            },
            "hard_constraint_checks": checks,
            "hard_constraints_passed": passed,
            "specifications": py::dict(&get("specifications")),
            "warranty_years": opt(number(&candidate_value(candidate, "min_warranty_years"))),
            "commercial_terms": py::dict(&get("commercial_terms")),
            "disclosures": list(&get("disclosures")),
            "unknown_costs": list(&get("open_cost_items")),
        }));
    }
    rank(&mut comparisons, |c| &c["tco"]["risk_adjusted_npv_tco"]);
    Ok(comparisons)
}

fn py_int(value: &Value) -> Result<i64> {
    if !truthy(value) {
        return Ok(0);
    }
    match value {
        Value::Bool(b) => Ok(*b as i64),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0).trunc() as i64),
        Value::String(s) => s.trim().replace('_', "").parse().map_err(|_| anyhow::anyhow!("invalid integer {s:?}")),
        _ => bail!("invalid integer"),
    }
}

/// Ranked comparisons and the currency they are in.
pub fn build_candidate_comparisons(inputs: &Obj, documents: &[Value], quotes: &Value, as_of: &Value) -> Result<(Vec<Value>, String)> {
    let candidates = candidate_records(documents, quotes);
    let currency = comparison_currency(inputs, &candidates);
    let kind = inputs.get("purchase_type").and_then(Value::as_str).unwrap_or("");
    if !matches!(kind, "property" | "rental_property") {
        let terms = Terms {
            as_of: quotes::date(&py::text_or_empty(as_of)),
            needed_by: inputs.get("needed_by").and_then(|v| quotes::date(&py::text_or_empty(v))),
            currency: currency.clone(),
        };
        return Ok((commercial_comparisons(inputs, &candidates, &terms)?, currency));
    }
    let constraints = py::dict(inputs.get("constraints").unwrap_or(&Value::Null));
    let c = |k: &str| constraints.get(k).cloned().unwrap_or(Value::Null);
    let budget = inputs.get("budget").cloned().unwrap_or(Value::Null);
    let mut comparisons = vec![];
    for (index, candidate) in candidates.iter().enumerate().map(|(i, c)| (i + 1, c)) {
        let get = |k: &str| candidate.get(k).cloned().unwrap_or(Value::Null);
        let asking = money(&get("asking_price"));
        let upfront: f64 = [asking, money(&get("closing_cost_estimate")), money(&get("inspection_reserve"))]
            .iter()
            .map(|v| or0(*v))
            .sum();
        let upfront = py::round2(upfront);
        let carry: f64 = [money(&get("annual_property_tax")), money(&get("annual_insurance_estimate"))]
            .iter()
            .map(|v| or0(*v))
            .sum();
        let annual = py::round2(carry + or0(money(&get("hoa_monthly"))) * 12.0);
        let same = |field: &str, key: &str| {
            !truthy(&c(key)) || py::text_or_empty(&get(field)).to_lowercase() == py::text_or_empty(&c(key)).to_lowercase()
        };
        let mut checks = Obj::new();
        checks.insert("property_type".into(), same("property_type", "property_type").into());
        let bedrooms = !truthy(&c("min_bedrooms")) || py_int(&get("bedrooms"))? >= py_int(&c("min_bedrooms"))?;
        checks.insert("min_bedrooms".into(), bedrooms.into());
        let zip = !truthy(&c("zip_code")) || py::text_or_empty(&get("zip_code")) == py::text_or_empty(&c("zip_code"));
        checks.insert("zip_code".into(), zip.into());
        let within = missing(&budget) || asking.zip(py::to_float(&budget)).is_some_and(|(a, b)| a <= b);
        checks.insert("budget".into(), within.into());
        let passed = checks.values().all(truthy);
        comparisons.push(json!({
            "candidate_id": candidate_id(candidate, index),
            "label": label(candidate, &["address", "name"], index),
            "source_ref": get("source_ref"), "observed_at": get("observed_at"), "asking_price": opt(asking),
            "known_upfront_cost": f(upfront), "known_annual_carry": f(annual),
            "known_five_year_cost_before_financing_utilities_and_resale": f(py::round2(upfront + annual * 5.0)),
            "hard_constraint_checks": checks, "hard_constraints_passed": passed,
            "condition": get("condition"), "disclosures": list(&get("disclosures")),
            "unknown_costs": ["financing interest", "utilities", "maintenance beyond disclosed reserve",
                              "transaction-specific legal and title costs", "resale proceeds"],
        }));
    }
    rank(&mut comparisons, |c| &c["known_five_year_cost_before_financing_utilities_and_resale"]);
    Ok((comparisons, currency))
}

fn obj(state: &Value, key: &str) -> Obj {
    py::dict(&state[key])
}

fn arr(state: &Value, key: &str) -> Vec<Value> {
    list(&state[key]).to_vec()
}

fn settings_n(settings: &Value, key: &str) -> usize {
    settings[key].as_i64().unwrap_or(0) as usize
}

/// `{**payload, **analysis_validation_context(state, payload)}` without `output_contract`.
fn with_context(mut fallback: Value, state: &Value, payload: &Value) -> Value {
    for (k, v) in llm::validation_context(state, payload) {
        fallback[k] = v;
    }
    fallback
}

fn with_contract(payload: &Value, contract: Value) -> Value {
    let mut full = payload.clone();
    full["output_contract"] = contract;
    full
}

pub fn research_market(state: &mut Value, config: &Value, quick: bool) {
    let inputs = obj(state, "inputs");
    let (sources, warnings) = research::research_public_sources(&arr(state, "research_queries"), config, &arr(state, "research_links"), quick);
    let evidence = research::deterministic_evidence(&inputs, &arr(state, "documents"), &sources);
    state["inputs"] = Value::Object(inputs);
    state["sources"] = Value::Array(sources);
    state["web_warnings"] = Value::Array(warnings);
    state["evidence"] = evidence;
}

pub fn analyze_total_cost(state: &mut Value, config: &Value) -> Result<()> {
    let inputs = obj(state, "inputs");
    let kind = inputs.get("purchase_type").and_then(Value::as_str).unwrap_or("");
    let documents = arr(state, "documents");
    let quotes = quotes::read(&documents, &arr(state, "document_warnings"), &state["request"]["source_name"],
        inputs.get("quantity").unwrap_or(&Value::Null), !matches!(kind, "property" | "rental_property"));
    let (comparisons, currency) = build_candidate_comparisons(&inputs, &documents, &quotes["candidates"], &state["request"]["as_of"])?;
    state["candidate_comparisons"] = Value::Array(comparisons.clone());
    state["comparison_currency"] = currency.into();
    state["quote_files"] = quotes["files"].clone();
    state["options_omitted"] = (quotes["options_found"].as_u64().unwrap_or(0) - list(&quotes["candidates"]).len() as u64).into();
    if !matches!(kind, "property" | "rental_property") && !comparisons.is_empty() {
        let mut evidence = obj(state, "evidence");
        let prices: Vec<Value> = comparisons.iter().map(|c| c["known_upfront_cost"].clone()).filter(|v| !v.is_null()).collect();
        evidence.insert("observed_price_values".into(), Value::Array(prices));
        evidence.insert("price_evidence_label".into(), "Modeled landed acquisition costs".into());
        let urls = py::unique(comparisons.iter().flat_map(|c| list(&c["source_urls"]).to_vec()).filter(truthy));
        evidence.insert("market_source_urls".into(), Value::Array(urls));
        state["evidence"] = Value::Object(evidence);
    }
    let settings = llm::analysis_settings(config);
    let max_items = settings_n(&settings, "max_list_items");
    let (packet, metrics) = llm::candidate_analysis_packet(&comparisons, settings_n(&settings, "max_candidates"));
    let get = |k: &str| inputs.get(k).cloned().unwrap_or(Value::Null);
    let payload = json!({
        "purchase": {"purchase_type": get("purchase_type"), "item_description": get("item_description"), "budget": get("budget"),
                     "priorities": py::or(&get("priorities"), &json!([])), "constraints": py::or(&get("constraints"), &json!({}))},
        "analysis_assumptions": py::or(&get("analysis"), &json!({})),
        "candidate_results": packet, "authoritative_metrics": metrics,
        "allowed_source_refs": llm::allowed_source_refs(state, &settings),
        "authority": {"deterministic_values_immutable": true, "ranking_immutable": true, "narrative_must_use_metric_refs": true},
    });
    let (mut drivers, mut insights, mut tradeoffs) = (vec![], vec![], vec![]);
    for candidate in &packet {
        let id = candidate["candidate_id"].clone();
        let refs: Vec<Value> = {
            let prefix = format!("candidate.{}.", text(&candidate["candidate_id"]));
            metrics.keys().filter(|k| k.strip_prefix(&prefix).is_some_and(|m| !m.starts_with("scenario.") && !m.starts_with("acquisition_method.")))
                .map(|k| Value::from(k.clone())).collect()
        };
        if !refs.is_empty() {
            drivers.push(json!({"candidate_id": id, "metric_refs": refs[..refs.len().min(2)],
                "explanation": "The deterministic lifecycle model identifies acquisition and recurring ownership costs as the decision basis."}));
        }
        if truthy(&candidate["scenarios"]) {
            let refs: Vec<Value> = list(&candidate["scenarios"]).iter().flat_map(|s| list(&s["metric_refs"]).to_vec()).take(2).collect();
            insights.push(json!({"candidate_id": id, "scenario_name": "modeled scenario range", "metric_refs": refs,
                "interpretation": "The modeled scenarios show that operating assumptions can materially change lifecycle exposure."}));
        }
        for method in list(&candidate["acquisition_methods"]) {
            let refs: Vec<Value> = list(&method["metric_refs"]).iter().take(2).cloned().collect();
            tradeoffs.push(json!({"candidate_id": id, "method": py::or(&method["method"], &json!("unknown")),
                "status": "Use the deterministic method status and complete missing commercial terms before comparison.",
                "metric_refs": refs,
                "interpretation": "Funding structure is comparable only when complete transaction terms are available."}));
        }
    }
    let sensitivities: Vec<Value> = py::dict(&get("analysis"))
        .keys()
        .take(max_items)
        .filter(|k| !matches!(k.as_str(), "source_refs" | "scenarios"))
        .map(|k| json!({"candidate_id": "", "assumption_key": k, "direction": "requires approved company input",
            "why": "This planning assumption can change lifecycle economics without changing observed supplier facts.",
            "verification_needed": "Replace the planning value with an approved business assumption before commitment.",
            "metric_refs": []}))
        .collect();
    let mut metric_refs: Vec<&String> = metrics.keys().collect();
    metric_refs.sort();
    let mut fallback = json!({
        "summary": "The costs were calculated from the supplied prices and assumptions. The tables are authoritative.",
        "primary_cost_drivers": drivers.into_iter().take(max_items).collect::<Vec<_>>(),
        "scenario_insights": insights.into_iter().take(max_items).collect::<Vec<_>>(),
        "assumption_sensitivities": sensitivities,
        "acquisition_method_tradeoffs": tradeoffs.into_iter().take(max_items).collect::<Vec<_>>(),
        "evidence_gaps": arr(state, "evidence_gaps"),
        "source_refs": [],
    });
    fallback = with_context(fallback, state, &payload);
    fallback["_metric_refs"] = json!(metric_refs);
    let contract = json!({
        "summary": "string",
        "metric_refs": "in every list below, only exact keys copied from authoritative_metrics, or an empty list",
        "primary_cost_drivers": "list of candidate_id, metric_refs, explanation",
        "scenario_insights": "list of candidate_id, scenario_name, metric_refs, interpretation",
        "assumption_sensitivities": "list of assumption_key, direction, why, verification_needed, metric_refs",
        "acquisition_method_tradeoffs": "list of candidate_id, method, status, metric_refs, interpretation",
        "evidence_gaps": "list of strings",
        "source_refs": "list drawn from allowed_source_refs",
    });
    state["analysis_interpretation"] = llm::generate(state, config, Request {
        agent_id: "purchase_total_cost_analyst", prompt_name: "purchase-tco-analysis-task.md",
        payload: with_contract(&payload, contract), fallback, validator: llm::validate_tco,
    })?;
    Ok(())
}

pub fn risk_review(comparisons: &[Value], purchase_type: &str) -> (Vec<Value>, Vec<Value>) {
    let mut flags: Vec<String> = vec![];
    let property = matches!(purchase_type, "property" | "rental_property");
    if comparisons.is_empty() {
        flags.push(if property {
            "No structured candidate records were available for comparison."
        } else {
            "No structured, source-backed market observations were available for comparison."
        }.into());
    }
    if !comparisons.is_empty() && !comparisons.iter().any(|c| truthy(&c["hard_constraints_passed"])) {
        flags.push(if property {
            "No candidate satisfies every declared hard constraint."
        } else {
            "No option meets every requirement that could be checked."
        }.into());
    }
    for item in comparisons {
        let id = text(&item["candidate_id"]);
        if property {
            if truthy(&item["disclosures"]) {
                flags.push(format!("{id}: disclosed condition items require qualified inspection and cost validation."));
            }
            if !truthy(&item["observed_at"]) {
                flags.push(format!("{id}: listing observation date is missing."));
            }
            continue;
        }
        if truthy(&item["disclosures"]) {
            flags.push(format!("{id}: read the conditions recorded with this listing before you rely on it."));
        }
        if item["source_type"] == "supplier_quote" {
            if !truthy(&item["quote_valid_until"]) {
                flags.push(format!("{id}: the quote does not say how long its price is valid."));
            }
            if item["available_for_purchase"] != Value::Bool(true) {
                flags.push(format!("{id}: the supplier's quote says it is not available now."));
            }
            continue;
        }
        if !truthy(&item["observed_at"]) {
            flags.push(format!("{id}: the listing has no recorded date."));
        }
        if !truthy(&item["source_url"]) {
            flags.push(format!("{id}: there is no link to the supplier's page."));
        }
        if !truthy(&item["availability_status"]) {
            flags.push(format!("{id}: availability is not recorded."));
        }
        if item["available_for_purchase"] != Value::Bool(true) {
            flags.push(format!("{id}: the listing does not show that it can be bought now."));
        }
        if matches!(item["source_type"].as_str(), Some("public_retail_listing" | "manufacturer_store_listing" | "authorized_retailer_listing")) {
            flags.push(format!("{id}: this is a public price, not a reserved quote. Check it again before you approve."));
        }
    }
    let gaps: &[&str] = if property {
        &[
            "Verify that the listing is active and the asking price has not changed.",
            "Obtain an independent inspection and specialist quotes for disclosed defects.",
            "Confirm taxes, insurability, title, zoning, utilities, and any association obligations.",
            "Model financing, cash-to-close, maintenance, and downside resale scenarios using customer-specific terms.",
        ]
    } else {
        &[]
    };
    let mut gaps: Vec<String> = gaps.iter().map(|g| g.to_string()).collect();
    if !property {
        if comparisons.is_empty() {
            gaps.push("Add at least one supplier quote with a price.".into());
        }
        if comparisons.iter().any(|c| c["source_type"] != "supplier_quote") {
            gaps.push("Refresh public prices, stock and terms, then get a written quote. A listing is not a reserved price.".into());
        }
        // Named per option: a general reminder reads as if every supplier left these out.
        for option in comparisons.iter().filter(|c| truthy(&c["hard_constraints_passed"]) && truthy(&c["costs_not_quoted"])).take(4) {
            let costs = list(&option["costs_not_quoted"]).iter().map(text).collect::<Vec<_>>().join(" and ");
            gaps.push(format!("Get the {costs} for {}, which the supplier has not quoted.", decision::option_name(option)));
        }
        if purchase_type == "computer" {
            gaps.push("Get written confirmation of the exact GPU, memory, storage, power supply, operating system and warranty.".into());
            gaps.push("Test your own workload, then check power, cooling, network and software licences.".into());
        } else if !comparisons.is_empty() {
            gaps.push("Get written confirmation of the exact item, quantity, warranty and return terms.".into());
        }
        let assumed = |k: &str| comparisons.iter().any(|c| c["tco"][k].as_f64().unwrap_or(0.0) > 0.0);
        if assumed("annual_downtime_exposure") || assumed("residual_value") || assumed("internal_implementation_cost") {
            gaps.push("Replace the planning assumptions for labor, use, downtime, upkeep and resale value with your own.".into());
        }
        if comparisons.iter().any(|c| list(&c["acquisition_method_analysis"]).iter().any(|m| m["method"] != "cash" && m["status"] == "modeled")) {
            gaps.push("Confirm fees, early payoff, return and buyout terms before you finance or lease.".into());
        }
    }
    (
        py::unique_strings(flags).into_iter().map(Value::from).collect(),
        gaps.into_iter().map(Value::from).collect(),
    )
}

pub fn review_purchase_risks(state: &mut Value, config: &Value) -> Result<()> {
    let inputs = obj(state, "inputs");
    let get = |k: &str| inputs.get(k).cloned().unwrap_or(Value::Null);
    let comparisons = arr(state, "candidate_comparisons");
    let kind = py::text_or_empty(&get("purchase_type"));
    let (flags, gaps) = risk_review(&comparisons, if kind.is_empty() { "custom" } else { &kind });
    state["risk_flags"] = Value::Array(flags.clone());
    state["evidence_gaps"] = Value::Array(gaps.clone());
    let settings = llm::analysis_settings(config);
    let max_items = settings_n(&settings, "max_list_items");
    let (packet, metrics) = llm::candidate_analysis_packet(&comparisons, settings_n(&settings, "max_candidates"));
    let ids: Vec<String> = comparisons.iter().filter(|c| truthy(&c["candidate_id"])).map(|c| text(&c["candidate_id"])).collect();
    let material: Vec<Value> = flags.iter().take(max_items).map(|risk| {
        let risk = text(risk);
        let prefix = risk.split(':').next().unwrap_or("").to_string();
        let id = if ids.contains(&prefix) { prefix } else { String::new() };
        json!({"candidate_id": id, "category": "procurement verification",
            "severity": if id.is_empty() { "moderate" } else { "high" }, "reason": risk,
            "mitigation": "Resolve the deterministic evidence gap before making a commitment.",
            "owner_role": "Procurement owner", "blocks_commitment": true, "evidence_refs": []})
    }).collect();
    let eligible = comparisons.iter().any(|c| truthy(&c["hard_constraints_passed"]));
    let payload = json!({
        "purchase": {"purchase_type": get("purchase_type"), "item_description": get("item_description"),
                     "constraints": py::or(&get("constraints"), &json!({})), "priorities": py::or(&get("priorities"), &json!([]))},
        "candidate_results": packet, "authoritative_metrics": metrics,
        "deterministic_risk_flags": flags, "deterministic_evidence_gaps": gaps,
        "allowed_source_refs": llm::allowed_source_refs(state, &settings),
        "authority": {"hard_gates_immutable": true, "risk_flags_immutable": true, "narrative_only": true},
    });
    let head: Vec<Value> = gaps.iter().take(max_items).cloned().collect();
    let fallback = json!({
        "overall_posture": if !eligible { "high" } else if !flags.is_empty() { "moderate" } else { "low" },
        "material_risks": material,
        "deal_breakers": if !comparisons.is_empty() && !eligible { json!(["No observed option passes every declared hard constraint."]) } else { json!([]) },
        "negotiation_points": head, "verification_plan": head, "source_refs": [],
    });
    let fallback = with_context(fallback, state, &payload);
    let contract = json!({
        "overall_posture": "low, moderate, high, or indeterminate",
        "material_risks": "list of candidate_id, category, severity, reason, mitigation, owner_role, blocks_commitment, evidence_refs",
        "severity": "for each material risk: low, moderate, high, critical, or indeterminate",
        "evidence_refs": "for each material risk: only values from allowed_source_refs, or an empty list",
        "deal_breakers": "list of strings", "negotiation_points": "list of strings", "verification_plan": "list of strings",
        "source_refs": "list drawn from allowed_source_refs",
    });
    state["risk_interpretation"] = llm::generate(state, config, Request {
        agent_id: "purchase_risk_reviewer", prompt_name: "purchase-risk-analysis-task.md",
        payload: with_contract(&payload, contract), fallback, validator: llm::validate_risk,
    })?;
    Ok(())
}

pub fn audit_recommendation(state: &mut Value, config: &Value) -> Result<()> {
    let inputs = obj(state, "inputs");
    let get = |k: &str| inputs.get(k).cloned().unwrap_or(Value::Null);
    let sources = arr(state, "sources");
    let evidence = if truthy(&state["evidence"]) {
        state["evidence"].clone()
    } else {
        research::deterministic_evidence(&inputs, &arr(state, "documents"), &sources)
    };
    let mut deterministic = research::deterministic_recommendation(&evidence, &sources);
    let comparisons = arr(state, "candidate_comparisons");
    let eligible: Vec<&Value> = comparisons.iter().filter(|c| truthy(&c["hard_constraints_passed"])).collect();
    let support = decision::market(state);
    let rationale = std::iter::once(text(&support["headline"]))
        .chain(list(&support["reasons"]).iter().map(text))
        .take(5)
        .collect::<Vec<_>>()
        .join(" ");
    deterministic["rationale"] = rationale.into();
    if !eligible.is_empty() {
        let observed = sources.iter().any(|s| s["status"] == "observed");
        deterministic["label"] = "consider".into();
        // A dated supplier quote with nothing left open is stronger evidence than a listing.
        let lead = eligible[0];
        let quoted = lead["source_type"] == "supplier_quote" && truthy(&lead["quote_valid_until"]) && !truthy(&lead["costs_not_quoted"])
            && !truthy(&lead["quote_questions"]) && list(&lead["requirement_results"]).iter().all(|r| r["result"] == "met");
        deterministic["confidence"] = if observed || quoted { "medium" } else { "low" }.into();
    } else {
        // Nothing qualifies, so there is nothing to buy or consider yet.
        deterministic["label"] = if comparisons.is_empty() { "insufficient_evidence" } else { "wait" }.into();
        deterministic["confidence"] = "low".into();
    }
    let preferred = eligible.first().map(|c| c["candidate_id"].clone()).unwrap_or(Value::Null);
    let mut recommendation = deterministic.clone();
    recommendation["preferred_candidate"] = preferred.clone();
    recommendation["risk_flags"] = Value::Array(arr(state, "risk_flags"));
    recommendation["evidence_gaps"] = Value::Array(arr(state, "evidence_gaps"));
    let settings = llm::analysis_settings(config);
    let max_items = settings_n(&settings, "max_list_items");
    let (packet, metrics) = llm::candidate_analysis_packet(&comparisons, settings_n(&settings, "max_candidates"));
    let payload = json!({
        "purchase": {"purchase_type": get("purchase_type"), "item_description": get("item_description"), "budget": get("budget"),
                     "priorities": py::or(&get("priorities"), &json!([])), "constraints": py::or(&get("constraints"), &json!({}))},
        "candidate_results": packet, "authoritative_metrics": metrics,
        "deterministic_recommendation": recommendation,
        "option_notes": list(&support["options"]).iter().map(|o| json!({"candidate_id": o["candidate_id"], "status": o["status"], "note": o["note"]})).collect::<Vec<_>>(),
        "analysis_interpretation": py::or(&state["analysis_interpretation"], &json!({})),
        "risk_interpretation": py::or(&state["risk_interpretation"], &json!({})),
        "deterministic_risk_flags": arr(state, "risk_flags"), "deterministic_evidence_gaps": arr(state, "evidence_gaps"),
        "allowed_source_refs": llm::allowed_source_refs(state, &settings),
        "authority": {"preferred_candidate_immutable": true, "recommendation_label_immutable": true,
                      "confidence_immutable": true, "ranking_immutable": true},
    });
    let why_not: Vec<Value> = comparisons
        .iter()
        .filter(|c| {
            let id = py::text_or_empty(&c["candidate_id"]);
            !id.is_empty() && Value::from(id) != recommendation["preferred_candidate"]
        })
        .map(|c| json!({"candidate_id": py::text_or_empty(&c["candidate_id"]), "explanation": if truthy(&c["hard_constraints_passed"]) {
            "It meets the requirements but costs more over the comparison period.".to_string()
        } else {
            list(&support["options"]).iter().find(|o| o["candidate_id"] == c["candidate_id"]).map(|o| format!("{}.", text(&o["note"]))).unwrap_or_default()
        }}))
        .take(max_items)
        .collect();
    let gaps = arr(state, "evidence_gaps");
    let fallback = json!({
        "why_preferred": deterministic["rationale"],
        "why_not_alternatives": why_not,
        "strongest_reason_to_proceed": if preferred.is_null() { "No option is ready to proceed." } else { "An eligible option is available for further procurement validation." },
        "strongest_reason_to_wait": gaps.first().cloned().unwrap_or(json!("Complete the outstanding procurement verification before commitment.")),
        "approval_conditions": gaps.iter().take(max_items).cloned().collect::<Vec<_>>(),
        "confidence_explanation": "Confidence remains bounded by source freshness, evidence completeness, and required human approval.",
        "source_refs": [],
    });
    let fallback = with_context(fallback, state, &payload);
    let contract = json!({
        "why_preferred": "string", "why_not_alternatives": "list of candidate_id and explanation",
        "strongest_reason_to_proceed": "string", "strongest_reason_to_wait": "string",
        "approval_conditions": "list of strings", "confidence_explanation": "string",
        "source_refs": "list drawn from allowed_source_refs",
    });
    let decision = llm::generate(state, config, Request {
        agent_id: "purchase_recommendation_auditor", prompt_name: "purchase-decision-analysis-task.md",
        payload: with_contract(&payload, contract), fallback, validator: llm::validate_decision,
    })?;
    state["decision_analysis"] = decision.clone();
    let actor = "purchase_recommendation_auditor";
    let role = py::or(&config["llm"]["agents"][actor]["role"], &json!("Procurement Recommendation Auditor")).clone();
    let phase = state["llm_generation"]["phases"][actor].clone();
    let conditions = list(&decision["approval_conditions"]).to_vec();
    let mut findings = obj(state, "actor_findings");
    findings.insert(actor.into(), json!({
        "actor_id": actor, "role": role, "summary": decision["why_preferred"], "findings": conditions,
        "risks": [decision["strongest_reason_to_wait"]],
        "recommended_next_step": conditions.first().cloned().unwrap_or(json!("Human review required.")),
        "provider": py::or(&phase["provider"], &json!("deterministic_fallback")),
        "model": py::or(&phase["model"], &json!("deterministic")),
        "confidence": recommendation["confidence"],
        "source_refs": py::or(&decision["source_refs"], &json!([])),
    }));
    state["inputs"] = Value::Object(inputs);
    state["evidence"] = evidence;
    state["decision_support"] = support;
    state["recommendation"] = recommendation;
    state["actor_findings"] = Value::Object(findings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_rates_follow_python() {
        assert_eq!(money(&json!("$1,299.999")), Some(1300.0));
        assert_eq!(money(&json!(true)), Some(1.0));
        assert_eq!(money(&json!("")), None);
        assert_eq!(rate(&json!("8.25%")), Some(0.0825));
        assert_eq!(number(&json!("about 3.5 hours")), Some(3.5));
    }

    #[test]
    fn empty_sums_stay_integers() {
        let p = analysis_parameters(&Obj::new()).unwrap();
        let m = cost_metrics(json!({"asking_price": 100}).as_object().unwrap(), &p);
        assert_eq!(m["mandatory_options_cost"], json!(0));
        assert_eq!(m["internal_labor_hours"], json!(0));
        assert_eq!(py::dumps(&m["active_power_watts"], py::SORTED), "0.0");
        assert_eq!(m["model_status"], "partial_unpriced_items_remain");
    }
}
