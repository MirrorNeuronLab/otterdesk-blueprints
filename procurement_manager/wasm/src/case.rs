//! Quote-backed procurement case: exact-cent cash flows, supplier assessment, review
//! questions and the approval packet (ports of `procurement_cost.py`,
//! `procurement_decision.py`, `case_assessment.py`, `supervision.py` and `case_packet.py`).
use crate::decision;
use crate::py::{self, Obj, list, text, truthy};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use regex::Regex;
use serde_json::{Value, json};
use std::{cmp::Ordering, sync::LazyLock};

/// A nonnegative amount in minor units, as Python's quantized `Decimal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cents(i128);

impl Cents {
    /// `Decimal(str(value))` with at most two decimal places.
    fn parse(source: &str) -> Option<(i128, i32)> {
        let s = source.trim();
        let (mantissa, exponent) = match s.find(['e', 'E']) {
            Some(at) => (&s[..at], s[at + 1..].parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (negative, body) = match mantissa.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, mantissa.strip_prefix('+').unwrap_or(mantissa)),
        };
        let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        if !whole.chars().chain(fraction.chars()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let digits: i128 = format!("{whole}{fraction}").parse().ok()?;
        Some((if negative { -digits } else { digits }, exponent - fraction.len() as i32))
    }

    pub fn money(value: &Value) -> Result<Self> {
        if value.is_null() || value.is_boolean() {
            bail!("a quoted amount is required");
        }
        let (digits, exponent) = Self::parse(&text(value)).context("invalid quoted amount")?;
        ensure!(digits >= 0 && exponent >= -2, "amount must be finite, nonnegative, and in minor units");
        let scale = 10i128.checked_pow((exponent + 2) as u32).context("amount out of range")?;
        Ok(Cents(digits.checked_mul(scale).context("amount out of range")?))
    }

    /// `Decimal(display string)`; displayed amounts always hold exact cents.
    fn decimal(value: &Value) -> Result<Self> {
        let (digits, exponent) = Self::parse(&text(value)).context("invalid amount")?;
        ensure!(exponent >= -2, "amount has fractional cents");
        Ok(Cents(digits * 10i128.pow((exponent + 2) as u32)))
    }

    pub fn display(self) -> String {
        let sign = if self.0 < 0 { "-" } else { "" };
        format!("{sign}{}.{:02}", self.0.abs() / 100, self.0.abs() % 100)
    }

    /// `f"{amount:,.2f}"`.
    pub fn grouped(self) -> String {
        let whole = (self.0.abs() / 100).to_string();
        let mut out = String::new();
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        format!("{}{out}.{:02}", if self.0 < 0 { "-" } else { "" }, self.0.abs() % 100)
    }
}

fn is_int(value: &Value) -> Option<i64> {
    value.as_i64().filter(|_| !value.is_boolean())
}

pub fn model_cost(quote: &Obj, horizon_months: i64) -> Result<Value> {
    ensure!((1..=120).contains(&horizon_months), "comparison horizon must be 1 to 120 months");
    let currency = quote.get("currency").and_then(Value::as_str).unwrap_or("");
    ensure!(
        currency.chars().count() == 3 && currency.chars().all(char::is_alphabetic),
        "a three-letter quote currency is required"
    );
    let quantity = quote.get("quantity").and_then(is_int).filter(|q| *q >= 1).context("quote quantity must be a positive integer")?;
    let mut unknown: Vec<&str> = vec![];
    let mut flows: Vec<(i64, &str, Cents)> = vec![];
    let get = |k: &str| quote.get(k).cloned().unwrap_or(Value::Null);
    if get("unit_price").is_null() {
        unknown.push("unit_price");
    } else {
        flows.push((0, "hardware", Cents(Cents::money(&get("unit_price"))?.0 * quantity as i128)));
    }
    for kind in ["shipping", "tax"] {
        if get(kind).is_null() {
            unknown.push(kind);
        } else {
            flows.push((0, kind, Cents::money(&get(kind))?));
        }
    }
    let support = get("required_support");
    if support.is_null() {
        unknown.push("required_support");
    } else if truthy(&support["included"]) {
        ensure!(!truthy(&support["payments"]), "included support cannot have incremental payments");
    } else {
        for payment in list(&support["payments"]) {
            let month = is_int(&payment["month"]).filter(|m| *m >= 0).context("support payment month must be nonnegative")?;
            flows.push((month, "required_support", Cents::money(&payment["amount"])?));
        }
    }
    let total = |keep: &dyn Fn(i64) -> bool| Cents(flows.iter().filter(|f| keep(f.0)).map(|f| f.2.0).sum());
    let priced = !unknown.contains(&"unit_price");
    let mut items: Vec<Value> = unknown.iter().map(|s| Value::from(*s)).collect();
    items.extend(["energy", "resale_value", "downtime"].map(Value::from));
    Ok(json!({
        "currency": currency.to_uppercase(), "horizon_months": horizon_months,
        "cash_due_at_order": if unknown.is_empty() { Value::from(total(&|m| m == 0).display()) } else { Value::Null },
        "known_contractual_commitment": if priced { Value::from(total(&|_| true).display()) } else { Value::Null },
        "known_cost_over_comparison_horizon": if priced { Value::from(total(&|m| m < horizon_months).display()) } else { Value::Null },
        "unknown_or_unquantified_cost_items": items,
        "cash_flows": flows.iter().map(|(m, k, a)| json!({"month": m, "kind": k, "amount": a.display()})).collect::<Vec<_>>(),
        "label": "Known cost subtotal over the comparison horizon",
    }))
}

pub fn digest(value: &Value) -> String {
    py::sha256(&py::dumps(value, py::CANONICAL))
}

#[derive(PartialEq, PartialOrd)]
enum Instant {
    Aware(DateTime<FixedOffset>),
    Naive(NaiveDateTime),
}

/// `datetime.fromisoformat`, for the forms case files use.
fn iso(value: &Value) -> Result<Instant> {
    let s = text(value);
    let normalized = s.replace(' ', "T");
    if let Ok(t) = DateTime::parse_from_rfc3339(&normalized) {
        return Ok(Instant::Aware(t));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(&normalized, format) {
            return Ok(Instant::Naive(t));
        }
    }
    let date = NaiveDate::parse_from_str(&s, "%Y-%m-%d").with_context(|| format!("Invalid isoformat string: {s:?}"))?;
    Ok(Instant::Naive(date.and_hms_opt(0, 0, 0).expect("midnight")))
}

fn before(a: &Value, b: &Value) -> Result<bool> {
    match (iso(a)?, iso(b)?) {
        (Instant::Aware(x), Instant::Aware(y)) => Ok(x < y),
        (Instant::Naive(x), Instant::Naive(y)) => Ok(x < y),
        _ => bail!("can't compare offset-naive and offset-aware datetimes"),
    }
}

fn date(value: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").with_context(|| format!("Invalid isoformat string: {value:?}"))
}

/// Python `==` between JSON scalars (`5 == 5.0`).
fn py_eq(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if !a.is_boolean() && !b.is_boolean() => x == y,
        _ => a == b,
    }
}

fn py_ge(a: &Value, b: &Value) -> Result<bool> {
    let number = |v: &Value| match v {
        Value::Bool(b) => Some(*b as i64 as f64),
        other => other.as_f64(),
    };
    match (a, b) {
        (Value::String(x), Value::String(y)) => Ok(x >= y),
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => Ok(x >= y),
            _ => bail!("'>=' not supported between the observed and required values"),
        },
    }
}

fn assess_fit(requirement: &Obj, quote: &Obj) -> Result<Value> {
    let mut checks = Obj::new();
    let quantity = quote.get("quantity").cloned().unwrap_or(Value::Null);
    let wanted = requirement.get("quantity").cloned().unwrap_or(Value::Null);
    let status = if py_eq(&quantity, &wanted) { "PASS" } else if !quantity.is_null() { "FAIL" } else { "UNKNOWN" };
    checks.insert("quantity".into(), status.into());
    let observed = py::dict(quote.get("specifications").unwrap_or(&Value::Null));
    for (key, minimum) in py::dict(requirement.get("mandatory").unwrap_or(&Value::Null)) {
        let actual = observed.get(&key).cloned().unwrap_or(Value::Null);
        let status = if actual.is_null() { "UNKNOWN" } else if py_ge(&actual, &minimum)? { "PASS" } else { "FAIL" };
        checks.insert(key, status.into());
    }
    let has = |s: &str| checks.values().any(|v| v == s);
    let status = if has("FAIL") { "FAIL" } else if has("UNKNOWN") { "UNKNOWN" } else { "PASS" };
    let refs = quote.get("evidence_ref").filter(|v| truthy(v)).map(|v| vec![v.clone()]).unwrap_or_default();
    Ok(json!({"type": "fit", "status": status, "checks": checks, "evidence_refs": refs}))
}

fn assess_policy(requirement: &Obj, policy: &Obj, supplier: &Obj, cost: &Value) -> Result<Value> {
    let cap = requirement.get("cash_cap").cloned().unwrap_or(Value::Null);
    let cash = &cost["cash_due_at_order"];
    let cap_status = if cap.is_null() || cash.is_null() {
        "UNKNOWN"
    } else if Cents::money(cash)? <= Cents::money(&cap)? {
        "PASS"
    } else {
        "FAIL"
    };
    let mut required: Vec<String> = if truthy(policy.get("owner_review").unwrap_or(&Value::Null)) { vec!["owner".into()] } else { vec![] };
    let commitment = &cost["known_contractual_commitment"];
    if let Some(threshold) = policy.get("finance_threshold").filter(|v| !v.is_null()) {
        if commitment.is_null() || Cents::money(commitment)? > Cents::money(threshold)? {
            required.push("finance".into());
        }
    }
    let p = |k: &str| truthy(policy.get(k).unwrap_or(&Value::Null));
    if p("new_vendor_review") && supplier.get("approved_vendor") != Some(&Value::Bool(true)) {
        required.push("legal".into());
    }
    if p("sensitive_data_review") && truthy(requirement.get("sensitive_data").unwrap_or(&Value::Null)) {
        required.push("security".into());
    }
    required.sort();
    required.dedup();
    Ok(json!({"type": "policy", "cash_cap_status": cap_status, "required_reviewers": required,
        "policy_source": policy.get("source"), "policy_confirmed": policy.get("confirmed") == Some(&Value::Bool(true))}))
}

fn assess_quote(requirement: &Obj, policy: &Obj, supplier: &Obj, today: &Value) -> Result<Value> {
    let get = |k: &str| supplier.get(k).cloned().unwrap_or(Value::Null);
    let quote = get("quote");
    let available_at = get("available_at");
    if quote.is_object() && truthy(&available_at) && before(today, &available_at)? {
        return Ok(json!({"supplier_id": get("id"), "supplier_name": get("name"), "outcome": "WAITING_FOR_EXTERNAL",
            "comparable": false, "evidence_refs": [], "expected_at": available_at}));
    }
    let Some(quote) = quote.as_object() else {
        let deadline = get("deadline");
        let outcome = if truthy(&deadline) && !before(today, &deadline)? { "NO_RESPONSE" } else { "WAITING_FOR_EXTERNAL" };
        return Ok(json!({"supplier_id": get("id"), "supplier_name": get("name"), "outcome": outcome, "comparable": false, "evidence_refs": [], "deadline": deadline}));
    };
    let fit = assess_fit(requirement, quote)?;
    let horizon = requirement.get("horizon_months").context("missing horizon_months")?;
    let horizon = py::to_float(horizon).context("invalid horizon_months")?.trunc() as i64;
    let cost = model_cost(quote, horizon)?;
    let policy_result = assess_policy(requirement, policy, supplier, &cost)?;
    let expiry = quote.get("expires").cloned().unwrap_or(Value::Null);
    let validity = if !truthy(&expiry) {
        "UNKNOWN"
    } else if date(&text(&expiry))? < date(&py::cut(&text(today), 10))? {
        "EXPIRED"
    } else {
        "CURRENT"
    };
    // A quoted delivery date after the deadline rules the quote out; an unstated one is a question.
    let deadline = requirement.get("delivery_required_by").cloned().unwrap_or(Value::Null);
    let delivery = quote.get("delivery_date").cloned().unwrap_or(Value::Null);
    let delivery_status = if !truthy(&deadline) {
        "NOT_REQUIRED"
    } else if !truthy(&delivery) {
        "UNKNOWN"
    } else if date(&text(&delivery))? <= date(&text(&deadline))? {
        "PASS"
    } else {
        "FAIL"
    };
    let unknown = list(&cost["unknown_or_unquantified_cost_items"]);
    let priced = !unknown.iter().any(|k| matches!(k.as_str(), Some("unit_price" | "shipping" | "tax" | "required_support")));
    let comparable = fit["status"] == "PASS" && policy_result["cash_cap_status"] == "PASS" && priced && validity == "CURRENT" && delivery_status != "FAIL"
        && Some(&cost["currency"]) == requirement.get("currency");
    let name = supplier.get("name").context("supplier name is required")?;
    let refs = quote.get("evidence_ref").filter(|v| truthy(v)).map(|v| vec![v.clone()]).unwrap_or_default();
    Ok(json!({
        "supplier_id": get("id"), "supplier_name": name, "outcome": "RECEIVED", "quote_version": quote.get("version"),
        "validity": validity, "quote_expires": expiry, "delivery": {"status": delivery_status, "date": delivery}, "fit": fit, "cost": cost, "policy": policy_result,
        "supplier_risk": {"approved_vendor": get("approved_vendor"),
            "status": if get("approved_vendor") == Value::Bool(true) { "KNOWN_APPROVED" } else { "REVIEW_REQUIRED" }},
        "terms": {"warranty_months": py::dict(quote.get("specifications").unwrap_or(&Value::Null)).get("warranty_months"),
                  "status": "REVIEW_REQUIRED"},
        "comparable": comparable, "evidence_refs": refs,
    }))
}

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$").expect("pattern"));

fn identifier(value: &Value) -> bool {
    value.as_str().is_some_and(|s| IDENTIFIER.is_match(s))
}

fn horizon_cost(item: &Value) -> Result<Cents> {
    Cents::decimal(&item["cost"]["known_cost_over_comparison_horizon"])
}

/// First minimum, as Python's `min(..., key=Decimal(...))`.
fn cheapest<'a>(items: &[&'a Value]) -> Result<Option<&'a Value>> {
    let mut best: Option<(&Value, Cents)> = None;
    for item in items {
        let cost = horizon_cost(item)?;
        if best.is_none_or(|(_, low)| cost < low) {
            best = Some((item, cost));
        }
    }
    Ok(best.map(|(item, _)| item))
}

pub fn evaluate_case(case: &Obj) -> Result<Value> {
    let get = |k: &str| case.get(k).cloned().unwrap_or(Value::Null);
    ensure!(matches!(get("mode").as_str(), Some("MOCK" | "MANUAL")), "only MOCK and MANUAL are implemented");
    ensure!(identifier(&get("case_id")), "case_id must be a short stable identifier");
    ensure!(is_int(&get("revision")).is_some_and(|r| r >= 1), "positive case revision is required");
    let suppliers = list(&get("suppliers")).to_vec();
    ensure!(get("suppliers").is_array() && (1..=12).contains(&suppliers.len()), "case requires 1 to 12 suppliers");
    let ids: Vec<Value> = suppliers.iter().filter(|s| s.is_object()).map(|s| s["id"].clone()).collect();
    ensure!(
        ids.len() == suppliers.len() && ids.iter().all(identifier) && py::unique(ids.clone()).len() == ids.len(),
        "supplier IDs must be unique short identifiers"
    );
    let clock = case.get("clock").cloned().context("missing clock")?;
    if get("mode") == "MANUAL" && !truthy(&py::dict(&get("policy")).get("confirmed").cloned().unwrap_or(Value::Null)) {
        return Ok(json!({
            "status": "WAITING_FOR_USER",
            "reason": "No company policy loaded or confirmed. Confirm a local review policy before evaluation.",
            "case_id": get("case_id"), "revision": get("revision"), "mode": get("mode"), "as_of": clock,
            "requirements": py::or(&get("request"), &json!({})), "policy": py::or(&get("policy"), &json!({})),
            "quote_outcomes": [], "selected_supplier_id": null, "required_reviewers": [],
            "review_status": "NOT_REQUESTED", "order_status": "NOT_PREPARED",
            "limitations": ["Quotes have not been evaluated because the review policy is unconfirmed."],
            "decision_digest": digest(&Value::Object(case.clone())),
        }));
    }
    let requirement = get("request").as_object().cloned().context("missing request")?;
    let policy = get("policy").as_object().cloned().context("missing policy")?;
    let mut results = vec![];
    for supplier in &suppliers {
        results.push(assess_quote(&requirement, &policy, supplier.as_object().expect("object"), &clock)?);
    }
    let comparable: Vec<&Value> = results.iter().filter(|r| r["outcome"] == "RECEIVED" && truthy(&r["comparable"])).collect();
    let quorum = match policy.get("min_comparable_quotes") {
        None => 1,
        Some(v) => match v {
            Value::String(s) => s.trim().parse().context("invalid min_comparable_quotes")?,
            other => py::to_float(other).context("invalid min_comparable_quotes")?.trunc() as i64,
        },
    };
    let status = if results.iter().any(|r| r["outcome"] == "WAITING_FOR_EXTERNAL") {
        "WAITING_FOR_EXTERNAL"
    } else if comparable.len() as i64 >= quorum {
        "READY_FOR_REVIEW"
    } else {
        "NEEDS_MORE_QUOTES"
    };
    let selected = if status == "READY_FOR_REVIEW" { cheapest(&comparable)?.cloned() } else { None };
    let reviewers = selected.as_ref().map(|s| list(&s["policy"]["required_reviewers"]).to_vec()).unwrap_or_default();
    let mut packet = json!({
        "case_id": get("case_id"), "revision": case.get("revision").cloned().unwrap_or(json!(1)), "mode": get("mode"),
        "as_of": clock, "status": status, "requirements": requirement, "policy": policy, "quote_outcomes": results,
        "selected_supplier_id": selected.as_ref().map(|s| s["supplier_id"].clone()),
        "selected_quote_version": selected.as_ref().map(|s| s["quote_version"].clone()),
        "required_reviewers": reviewers,
        "review_status": if !reviewers.is_empty() { "PENDING" } else { "NOT_REQUESTED" },
        "pending_actions": reviewers.iter().map(|r| json!({"kind": "REVIEW", "reviewer": r, "status": "PENDING"})).collect::<Vec<_>>(),
        "order_status": "NOT_PREPARED",
        "limitations": ["Energy, resale value, and downtime are unquantified; this is a known-cost subtotal, not complete TCO."],
    });
    let selected_quote = selected.as_ref().and_then(|s| {
        suppliers.iter().find(|x| x["id"] == s["supplier_id"]).map(|x| x.get("quote").cloned().unwrap_or(Value::Null))
    });
    packet["decision_digest"] = digest(&json!({
        "case_id": packet["case_id"], "revision": packet["revision"], "mode": packet["mode"],
        "requirements": requirement, "policy": case["policy"], "selected_quote": selected_quote,
        "selected_assessment": selected, "required_reviewers": packet["required_reviewers"],
    }))
    .into();
    Ok(packet)
}

fn basename(value: &Value) -> String {
    let name = py::text_or_empty(value);
    name.rsplit('/').next().unwrap_or("").to_string()
}

/// `case_assessment.assess_documents`.
pub fn assess_documents(documents: &[Value]) -> Result<Option<Value>> {
    let selected: Vec<&Value> = documents.iter().filter(|d| basename(&d["name"]) == "procurement_case.json").collect();
    match selected.as_slice() {
        [] => Ok(None),
        [document] => {
            let raw = {
                let t = py::text_or_empty(&document["text"]);
                if t.is_empty() { "{}".to_string() } else { t }
            };
            let case: Value = serde_json::from_str(&raw)?;
            let case = case.as_object().context("procurement_case.json must contain an object")?;
            let mut packet = evaluate_case(case)?;
            packet["source_ref"] = document["source_ref"].clone();
            packet["schema_version"] = "otterdesk.procurement.case_packet.v1".into();
            Ok(Some(packet))
        }
        _ => bail!("Select exactly one procurement_case.json document"),
    }
}

pub fn selected_case_mode(documents: &[Value]) -> Option<String> {
    let item = documents.iter().find(|d| basename(&d["name"]) == "procurement_case.json")?;
    let raw = {
        let t = py::text_or_empty(&item["text"]);
        if t.is_empty() { "{}".to_string() } else { t }
    };
    Some(match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Object(value)) => {
            let mode = value.get("mode").filter(|v| truthy(v)).map(text);
            mode.unwrap_or_else(|| "MOCK".into())
        }
        _ => "MOCK".into(),
    })
}

pub const REVIEW_EFFECT: &str = "Your response records a review of this saved packet. It does not change the report, start another run, contact suppliers or place an order.";
const CASE_REVIEW_SCOPE: &str = "Your decision applies to this quote and review role. Purchasing stays with your team.";

pub fn review_label(status: &str) -> Option<&'static str> {
    Some(match status {
        "APPROVED" => "Approved",
        "CHANGES_REQUESTED" => "Changes requested",
        "REJECTED" => "Rejected",
        "EXPIRED" => "Expired",
        "CANCELLED" => "Cancelled",
        "EXTERNAL_REVIEW_REQUIRED" => "External review required",
        "NOT_REQUESTED" => "Not requested",
        _ => return None,
    })
}

fn review_outcome(status: &str) -> Option<(&'static str, &'static str)> {
    Some(match status {
        "APPROVED" => ("All required reviews approved this packet.", "Use the reviewed packet and its evidence for your purchasing decision."),
        "CHANGES_REQUESTED" => ("A reviewer requested changes to the packet.", "Update the requirements or quote evidence and start a new run for a fresh review."),
        "REJECTED" => ("A reviewer rejected this packet.", "Use the review to decide what evidence or alternatives to bring to a new run."),
        "EXPIRED" => ("The review window expired before all in-app reviews were complete.", "Start a new run when you are ready to review the packet."),
        "CANCELLED" => ("Review stopped before all in-app reviews were complete.", "Start a new run when you are ready to review the packet."),
        "EXTERNAL_REVIEW_REQUIRED" => ("This packet still requires external reviews.", "Share the packet with the responsible reviewers for the listed roles."),
        _ => return None,
    })
}

fn selected_outcome(packet: &Value) -> Value {
    list(&packet["quote_outcomes"])
        .iter()
        .find(|o| o["supplier_id"] == packet["selected_supplier_id"])
        .cloned()
        .unwrap_or(json!({}))
}

pub fn case_review_question(packet: &Value, reviewer: &str) -> Value {
    let selected = selected_outcome(packet);
    let cost = py::or(&selected["cost"], &json!({})).clone();
    let supplier = {
        let fallback = json!("the proposed supplier");
        let s = py::or(py::or(&selected["supplier_name"], &packet["selected_supplier_id"]), &fallback);
        py::cut(&text(s), 180)
    };
    let (summary, prompt, why) = match reviewer {
        "owner" => ("Review purchase fit".to_string(), format!("Does {supplier}'s quoted configuration meet the purchase brief and mandatory requirements?"), "The comparable quotes are ready; the purchase owner needs to confirm the proposed fit.".to_string()),
        "finance" => ("Review cost and cash commitment".into(), format!("Are {supplier}'s cash due at order, support payments and known horizon cost acceptable for this case?"), "The selected quote triggers the case's finance review policy. Unknown costs still need separate assessment.".into()),
        "legal" => ("Review supplier and terms".into(), format!("Are {supplier}'s vendor status, warranty and commercial terms acceptable, or what needs to change?"), "The selected supplier requires review under the case's vendor policy.".into()),
        "security" => ("Review sensitive data requirements".into(), format!("Does {supplier}'s proposal meet the sensitive data requirements, or what evidence is missing?"), "This case involves sensitive data and its policy requires security review.".into()),
        other => (format!("Review {other} requirements"), format!("Can the proposed {supplier} packet pass your {other} review?"), "The case policy requires this review.".into()),
    };
    let version = py::cut(&text(py::or(&selected["quote_version"], &json!("unverified"))), 100);
    let evidence = py::cut(&list(&selected["evidence_refs"]).iter().map(text).collect::<Vec<_>>().join(", "), 500);
    json!({
        "summary": format!("{}{summary}", if packet["mode"] == "MOCK" { "Simulation: " } else { "" }),
        "prompt": prompt, "interaction_kind": "approval", "blocking": true, "why_now": why,
        "context": [
            {"label": "Why now", "value": why},
            {"label": "Quote", "value": format!("{supplier}, version {version}")},
            {"label": "Cash due at order", "value": format!("{} {}", text(&cost["currency"]), text(&cost["cash_due_at_order"]))},
            {"label": "Known comparison cost", "value": format!("{} {} over {} months; excludes energy, resale value and downtime.",
                text(&cost["currency"]), text(&cost["known_cost_over_comparison_horizon"]), text(&cost["horizon_months"]))},
            {"label": "Evidence", "value": if evidence.is_empty() { "No source reference recorded".to_string() } else { evidence }},
            {"label": "Review scope", "value": format!("{CASE_REVIEW_SCOPE} Approval advances the run. Request changes or reject to close the review.")},
        ],
        "options": [
            {"id": "approve", "action": "approve", "label": "Approve"},
            {"id": "revise", "action": "revise", "label": "Request changes"},
            {"id": "reject", "action": "reject", "label": "Reject"},
        ],
    })
}

/// `supervision.build_human_review`: one material next question.
pub fn build_human_review(artifact: &Value) -> Value {
    if let Some(case) = artifact.get("procurement_case").filter(|c| c.is_object()) {
        let status = case["status"].as_str().unwrap_or("");
        if status == "READY_FOR_REVIEW" && truthy(&case["required_reviewers"]) {
            let reviewers = case["required_reviewers"].clone();
            if let Some((prompt, next)) = review_outcome(case["review_status"].as_str().unwrap_or("")) {
                return json!({"stage": "review_outcome", "summary": "Procurement review", "prompt": prompt,
                    "why_now": CASE_REVIEW_SCOPE, "next_step": next, "required_reviewers": reviewers,
                    "blocking": false, "options": []});
            }
            let names = list(&reviewers);
            let reviewer = if names.iter().any(|r| r == "owner") { "owner".to_string() } else { text(&names[0]) };
            let mut review = case_review_question(case, &reviewer);
            review["stage"] = "packet_review".into();
            review["required_reviewers"] = reviewers;
            review["next_step"] = "Respond in Chat to continue the current run.".into();
            return review;
        }
        let mut kind = "missing_information";
        let reason;
        let (summary, prompt, why, next) = match status {
            "WAITING_FOR_USER" => {
                reason = py::or(&case["reason"], &json!("A manual case needs a confirmed policy before quotes can be evaluated.")).clone();
                ("Confirm the review policy", "Which company review policy should govern this purchase?", text(&reason),
                 "Add and confirm the policy in procurement_case.json, then start a new run. A reply alone does not confirm the policy.")
            }
            "WAITING_FOR_EXTERNAL" => ("Resolve the outstanding quote",
                "Should the next comparison wait for the outstanding quote, or use a revised supplier list?",
                "At least one quote is outstanding in the case snapshot. This completed run is not watching for supplier replies.".into(),
                "Update the case with the quote or revised supplier list, then start a new run."),
            "READY_FOR_REVIEW" => {
                kind = "judgment";
                ("Review the purchase brief", "Does the proposed supplier meet your purchase brief, or what needs to change?",
                 "The case has comparable quotes but no required review roles are recorded.".into(),
                 "Review the packet and confirm the applicable review policy before any commitment outside this co-worker.")
            }
            _ => ("Provide comparable quote evidence",
                "Can you provide a current quote that meets the mandatory requirements and cash cap, including shipping, tax and support?",
                "The case does not have enough comparable quotes. See each supplier's reason in the comparison.".into(),
                "Update the quote evidence or correct the purchasing requirements, then start a new run."),
        };
        return json!({
            "stage": if kind == "missing_information" { "clarification" } else { "shortlist_review" },
            "summary": summary, "prompt": prompt, "why_now": why, "next_step": next, "interaction_kind": kind,
            "blocking": false, "options": [],
            "context": [{"label": "Why now", "value": why}, {"label": "Next step", "value": next},
                        {"label": "Review scope", "value": REVIEW_EFFECT}],
        });
    }
    let summary = py::or(&artifact["procurement_summary"], &json!({})).clone();
    let preferred = py::or(&summary["preferred_vendor"], &artifact["preferred_candidate"]).clone();
    let gaps = list(&artifact["evidence_gaps"]);
    let closest = &artifact["decision_support"]["closest_option"];
    let phrases = |v: &Value| list(v).iter().map(text).collect::<Vec<_>>().join(", ");
    let (title, prompt, why, kind, options) = if !truthy(&preferred) {
        let prompt = if truthy(&closest["not_met"]) {
            format!("Can any of these requirements change: {}? If not, do you have a quote that meets them?", phrases(&closest["not_met"]))
        } else if truthy(&closest["not_stated"]) {
            format!("Can you get {} to confirm: {}?", text(&closest["option"]), phrases(&closest["not_stated"]))
        } else {
            "Can you add at least one supplier quote with a price?".to_string()
        };
        ("Resolve the comparison blocker", prompt, "No option passed the comparison, so there is nothing to approve yet.", "missing_information", json!([]))
    } else if summary["budget_status"] == "not_set" {
        ("Set the purchase budget", "What is your maximum all-in purchase budget, or is this comparison still exploratory?".into(),
         "A preferred option exists, but affordability has not been checked against a purchase ceiling.", "missing_information", json!([]))
    } else {
        ("Review the shortlist", format!("Does the proposed {} option meet your purchase brief, or what needs to change?", text(&preferred)),
         "The comparison is ready for your judgment. Resolve the listed evidence gaps and planning assumptions before a commitment.",
         "judgment", json!([
            {"label": "Keep this shortlist", "description": "Record this as the shortlist for human review; outstanding evidence and approvals remain."},
            {"label": "Request changes", "description": "Record the requirements, evidence or assumptions to change in the next run."},
            {"label": "Reject shortlist", "description": "Record that the compared options do not meet your needs."},
         ]))
    };
    let next = "Record your response here. Change settings in Configure or update the source documents, then start a new run to revise the comparison.";
    let mut context = vec![json!({"label": "Why now", "value": why})];
    if !gaps.is_empty() {
        let joined = gaps.iter().take(3).map(text).collect::<Vec<_>>().join("; ");
        context.push(json!({"label": "Evidence to resolve", "value": py::cut(&joined, 500)}));
    }
    context.push(json!({"label": "Next step", "value": next}));
    context.push(json!({"label": "Review scope", "value": REVIEW_EFFECT}));
    json!({
        "stage": if kind == "missing_information" { "clarification" } else { "shortlist_review" },
        "summary": title, "prompt": prompt, "why_now": why, "interaction_kind": kind, "blocking": false,
        "options": options, "next_step": next, "context": context,
    })
}

pub fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('|', "\\|").replace(['\n', '\r'], " ").replace('<', "&lt;").replace('>', "&gt;")
}

fn esc(value: &Value) -> String {
    escape(&text(value))
}

fn amount(value: &Value, currency: &str) -> Result<String> {
    if value.is_null() {
        return Ok("Not quoted".into());
    }
    Ok(format!("{currency} {}", Cents::decimal(value)?.grouped()))
}

fn amount_cents(value: Cents, currency: &str) -> String {
    format!("{currency} {}", value.grouped())
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn quote_review_reason(outcome: &Value, requirements: &Value) -> String {
    match outcome["outcome"].as_str() {
        Some("NO_RESPONSE") => return "No quote by the recorded deadline; no price or rejection is inferred.".into(),
        Some("WAITING_FOR_EXTERNAL") => return "Quote outstanding in this snapshot; this run is not watching for a reply.".into(),
        _ => {}
    }
    let mut reasons: Vec<String> = vec![];
    if outcome["validity"] != "CURRENT" {
        reasons.push(if outcome["validity"] == "EXPIRED" { "Quote expired" } else { "Quote expiry unverified" }.into());
    }
    for (key, value) in py::dict(&outcome["fit"]["checks"]) {
        if value != "PASS" {
            reasons.push(format!("{}: {}", key.replace('_', " "), text(&value).to_lowercase()));
        }
    }
    let cap = &outcome["policy"]["cash_cap_status"];
    if cap != "PASS" {
        reasons.push(if cap == "FAIL" { "Cash cap exceeded" } else { "Cash cap or cash due unverified" }.into());
    }
    let cost = &outcome["cost"];
    let missing: Vec<String> = list(&cost["unknown_or_unquantified_cost_items"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|i| matches!(*i, "unit_price" | "shipping" | "tax" | "required_support"))
        .map(|i| i.replace('_', " "))
        .collect();
    if !missing.is_empty() {
        reasons.push(format!("Not quoted: {}", missing.join(", ")));
    }
    if outcome["delivery"]["status"] == "FAIL" {
        reasons.push(format!("Delivers {}, after the {} deadline", text(&outcome["delivery"]["date"]), text(&requirements["delivery_required_by"])));
    }
    if cost["currency"] != requirements["currency"] {
        reasons.push("Currency differs from the purchase brief".into());
    }
    if reasons.is_empty() { "Meets the recorded fit, cash cap, currency and quote-validity checks.".into() } else { reasons.join("; ") }
}

/// Open questions per supplier; the messages to send are in `supplier_questions.md`.
pub fn ask_suppliers(support: &Value) -> Vec<String> {
    let asks = list(&support["supplier_questions"]);
    if asks.is_empty() {
        return vec![];
    }
    let mut lines = vec!["".into(), "## Ask the suppliers".into(), "".into(),
        "Messages you can copy are in supplier_questions.md. Nothing has been sent.".into()];
    for ask in asks {
        lines.extend(["".into(), format!("**{}**", esc(&ask["supplier"])), "".into()]);
        lines.extend(list(&ask["questions"]).iter().map(|q| format!("- {}", esc(q))));
    }
    lines
}

pub fn render_case_packet(packet: &Value) -> Result<String> {
    let outcomes = list(&packet["quote_outcomes"]).to_vec();
    let selected_index = outcomes.iter().position(|o| o["supplier_id"] == packet["selected_supplier_id"]);
    let selected = selected_index.map(|i| outcomes[i].clone()).unwrap_or(json!({}));
    let support = decision::case(packet);
    let has_selected = selected.as_object().is_some_and(|o| !o.is_empty());
    let cost = py::or(&selected["cost"], &json!({})).clone();
    let requirements = py::or(&packet["requirements"], &json!({})).clone();
    let currency = py::text_or_empty(py::or(&cost["currency"], &requirements["currency"]));
    let review = build_human_review(&json!({"procurement_case": packet}));
    let reviewed = review["stage"] == "review_outcome";
    let supplier = py::or(&selected["supplier_name"], &packet["selected_supplier_id"]).clone();
    let mut lines: Vec<String> = vec![
        "# Purchase review".into(), "".into(),
        if packet["mode"] == "MOCK" { "**Simulation: fictional suppliers and prices.**" } else { "**Procurement decision packet.**" }.into(),
        "".into(), "## Decision brief".into(), "".into(),
        if has_selected {
            format!("**{} has the lowest known cost among comparable quotes.**", esc(&supplier))
        } else {
            format!("**No supplier is ready for a purchase decision.** {}", esc(py::or(&packet["reason"], &review["why_now"])))
        },
        "".into(),
    ];
    if has_selected {
        lines.push(format!("- Cash due at order: **{}**.", amount(&cost["cash_due_at_order"], &currency)?));
        lines.push(format!("- Known cost over {} months: **{}**.", text(&cost["horizon_months"]),
            amount(&cost["known_cost_over_comparison_horizon"], &currency)?));
        lines.extend(list(&support["reasons"]).iter().map(|r| format!("- {}", esc(r))));
        lines.push("- Known cost is a subtotal. Energy, resale value and downtime are unquantified; this is not complete total cost of ownership.".into());
        let alternatives: Vec<&Value> = outcomes
            .iter()
            .enumerate()
            .filter(|(i, o)| truthy(&o["comparable"]) && Some(*i) != selected_index)
            .map(|(_, o)| o)
            .collect();
        if let Some(runner_up) = cheapest(&alternatives)? {
            let ours = Cents::decimal(&cost["known_cost_over_comparison_horizon"])?;
            let difference = Cents(horizon_cost(runner_up)?.0 - ours.0);
            let other = esc(py::or(&runner_up["supplier_name"], &runner_up["supplier_id"]));
            lines.push(if difference.0 != 0 {
                format!("- {} lower known cost than {other} over the same horizon.", amount_cents(difference, &currency))
            } else {
                format!("- The same known cost as {other} over the same horizon; review the non-price tradeoffs.")
            });
            let cash = Cents(Cents::decimal(&cost["cash_due_at_order"])?.0 - Cents::decimal(&runner_up["cost"]["cash_due_at_order"])?.0);
            if cash.0 > 0 {
                lines.push(format!("- Upfront tradeoff: {} needs {} more cash at order than {other}. Compare the horizon costs as well as the upfront amounts.",
                    esc(&supplier), amount_cents(cash, &currency)));
            }
        }
    }
    if truthy(&support["decide_by"]) {
        lines.push(format!("- **Decide by {}:** {}.", text(&support["decide_by"]["date"]), esc(&support["decide_by"]["reason"])));
    }
    if truthy(&support["what_could_change"]) {
        lines.extend(["".into(), "## What could change this".into(), "".into()]);
        lines.extend(list(&support["what_could_change"]).iter().map(|c| format!("- {}", esc(c))));
    }
    lines.extend(["".into(), if reviewed { "## Review outcome" } else { "## Your next decision" }.into(), "".into(),
        format!("**{}**", esc(&review["prompt"])), "".into(), esc(&review["why_now"]), "".into(), esc(&review["next_step"])]);
    if !reviewed && !truthy(&review["blocking"]) {
        lines.extend(["".into(), REVIEW_EFFECT.into()]);
    }
    lines.extend(["".into(), "## Supplier comparison".into(), "".into(),
        "| Supplier | Fit | Cash due at order | Known horizon cost | Comparison |".into(),
        "| --- | --- | ---: | ---: | --- |".into()]);
    for outcome in &outcomes {
        let cost = py::or(&outcome["cost"], &json!({})).clone();
        let fit = match outcome["fit"]["status"].as_str() {
            Some("PASS") => "Meets requirements",
            Some("FAIL") => "Does not meet requirements",
            _ => "Unverified",
        };
        let comparison = if truthy(&outcome["comparable"]) {
            "Comparable"
        } else if outcome["outcome"] == "WAITING_FOR_EXTERNAL" {
            "Quote outstanding"
        } else if outcome["outcome"] == "NO_RESPONSE" {
            "No response"
        } else {
            "Not comparable"
        };
        let own = {
            let c = py::text_or_empty(&cost["currency"]);
            if c.is_empty() { currency.clone() } else { c }
        };
        lines.push(format!("| {} | {fit} | {} | {} | {comparison} |", esc(py::or(&outcome["supplier_name"], &outcome["supplier_id"])),
            amount(&cost["cash_due_at_order"], &own)?, amount(&cost["known_cost_over_comparison_horizon"], &own)?));
    }
    if outcomes.is_empty() {
        lines.push("| No quotes evaluated | Unverified | Not quoted | Not quoted | Confirm policy first |".into());
    }
    lines.extend(["".into(), "### Why each option is here".into(), "".into()]);
    for outcome in &outcomes {
        lines.push(format!("- **{}:** {}", esc(py::or(&outcome["supplier_name"], &outcome["supplier_id"])),
            escape(&quote_review_reason(outcome, &requirements))));
    }
    lines.extend(ask_suppliers(&support));
    lines.extend(["".into(), "## Required reviews".into(), "".into()]);
    for reviewer in list(&packet["required_reviewers"]) {
        let name = text(reviewer);
        let detail = if reviewed {
            let status = text(&packet["review_outcomes"][&name]["status"]);
            review_label(&status).context("unknown review status")?.to_string()
        } else {
            text(&case_review_question(packet, &name)["prompt"])
        };
        lines.push(format!("- **{}:** {}", capitalize(&name), escape(&detail)));
    }
    if !truthy(&packet["required_reviewers"]) {
        lines.push("No reviews were requested for this packet.".into());
    }
    lines.extend(["".into(), "## Evidence and limitations".into(), "".into()]);
    for outcome in &outcomes {
        let refs = list(&outcome["evidence_refs"]).iter().map(text).collect::<Vec<_>>().join(", ");
        lines.push(format!(
            "- **{}:** quote version {}; evidence: {}. Deadline or expected availability: {}.",
            esc(py::or(&outcome["supplier_name"], &outcome["supplier_id"])),
            esc(py::or(&outcome["quote_version"], &json!("not received"))),
            escape(if refs.is_empty() { "none" } else { &refs }),
            esc(py::or(py::or(&outcome["deadline"], &outcome["expected_at"]), &json!("see quote"))),
        ));
    }
    lines.extend(list(&packet["limitations"]).iter().map(|i| format!("- {}", esc(i))));
    lines.extend([
        "".into(), "## Packet details".into(), "".into(),
        format!("- Case: {}; revision: {}", esc(py::or(&packet["case_id"], &json!("Unassigned"))), text(&packet["revision"])),
        format!("- As of: {}", esc(py::or(&packet["as_of"], &json!("Not recorded")))),
        format!("- Status at publication: {}; review status: {}", esc(&packet["status"]), esc(&packet["review_status"])),
        format!("- Decision digest: `{}`", text(&packet["decision_digest"])), "".into(),
        if packet["mode"] == "MOCK" { "Simulation values are fictional. No supplier contact or order occurred." } else { "No supplier contact or order occurred." }.into(),
    ]);
    Ok(lines.join("\n") + "\n")
}

/// `(role != "owner", role)` ordering of required reviewers.
pub fn review_order(reviewers: &[Value]) -> Vec<String> {
    let mut roles: Vec<String> = reviewers.iter().map(text).collect();
    roles.sort_by(|a, b| match (a == "owner", b == "owner") {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a.cmp(b),
    });
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cents_follow_decimal_rules() {
        assert_eq!(Cents::money(&json!("5800.00")).unwrap().display(), "5800.00");
        assert_eq!(Cents::money(&json!(12.5)).unwrap().display(), "12.50");
        assert_eq!(Cents::money(&json!("1E+3")).unwrap().display(), "1000.00");
        assert!(Cents::money(&json!("1.000")).is_err());
        assert!(Cents::money(&json!(-1)).is_err());
        assert!(Cents::money(&json!(true)).is_err());
        assert_eq!(Cents(123456789).grouped(), "1,234,567.89");
        assert_eq!(Cents(-5).grouped(), "-0.05");
    }

    #[test]
    fn owner_reviews_first() {
        assert_eq!(review_order(&[json!("security"), json!("owner"), json!("finance")]), ["owner", "finance", "security"]);
    }
}
