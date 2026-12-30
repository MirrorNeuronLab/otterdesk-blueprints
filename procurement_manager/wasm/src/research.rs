//! Privacy-safe public queries, bounded browser research through the agent-browser public
//! skill and WIT skills, and the deterministic evidence checks (port of `domain/research.py`).
use crate::agent_browser::{self, Browser};
use crate::mirror_neuron::skills::public_research_orchestrator as research;
use crate::py::{self, Obj, list, text, truthy};
use crate::store;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

static CONTROL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\r\n\t]+").expect("pattern"));
static UNSAFE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w\s.,:/-]").expect("pattern"));
static PRICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:\$|usd\s*)(\d[\d,]*(?:\.\d{1,2})?)").expect("pattern"));

/// `research._number`: strip everything but digits, `.` and `-`.
pub fn number(value: &Value) -> Option<f64> {
    if value.is_null() || value == "" {
        return None;
    }
    let raw: String = text(value).chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    if raw.is_empty() { None } else { raw.parse().ok() }
}

pub fn sanitize_public_text(value: &Value) -> String {
    let source = py::text_or_empty(value);
    let lowered = source.to_lowercase();
    let blocked = [
        "raw_document_text", "private_financial", "private financial", "account number", "account_number",
        "password", "ssn", "confidential", "contact details", "customer name", "email", "phone",
    ];
    if blocked.iter().any(|m| lowered.contains(m)) {
        return String::new();
    }
    let spaced = CONTROL_RE.replace_all(&source, " ");
    py::cut(&UNSAFE_RE.replace_all(&spaced, ""), 180)
}

/// What you can spend stays private: a search engine sees what is needed, not the limits.
fn without_limits(value: &Value) -> Value {
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[,;]?\s*(?:\b(?:for|with)\s+)?(?:\b(?:a|our|my)\s+)?(?:\b(?:under|below|up to|less than|no more than|within|max(?:imum)?(?: of)?|budget(?: is| of)?)\s*:?\s*)+(?:(?:[$€£]|usd|eur|gbp)\s*\d[\d.,]*\s*(?:[km]\b)?|\d{1,3}(?:,\d{3})+|\d{4,}|\d+\s*k\b)(?:\s*(?:usd|eur|gbp)\b)?(?:\s*(?:in total|total|all in|each|(?:per|/)\s*\w+))?").expect("pattern")
    });
    static AMOUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[$€£]\s*\d[\d.,]*\s*(?:[km]\b)?").expect("pattern"));
    // The date is private too, and half of it would only spoil the search.
    static DEADLINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[,;]?\s*(?:\b(?:delivered|needed|required|arriving|due)\s+)?\b(?:by|before|no later than)\s+(?:\d{4}-\d{2}-\d{2}|[a-z]{3,9}\s+\d{1,2}(?:,?\s+\d{4})?|\d{1,2}\s+[a-z]{3,9}(?:\s+\d{4})?)").expect("pattern")
    });
    let source = py::text_or_empty(value);
    let source = DEADLINE.replace_all(&source, "");
    AMOUNT.replace_all(&LIMIT.replace_all(&source, ""), "").trim().into()
}

fn query_subject(inputs: &Obj) -> String {
    let category = py::clean(inputs.get("purchase_type").unwrap_or(&Value::Null)).to_lowercase();
    let description = sanitize_public_text(&without_limits(inputs.get("item_description").unwrap_or(&Value::Null)));
    let lowered = description.to_lowercase().replace('-', " ");
    if category == "computer" {
        let purpose = if lowered.contains("local ai") || lowered.contains("machine learning") { "local AI " } else { "" };
        let form = if lowered.contains("desktop") || lowered.contains("workstation") { "desktop workstation" } else { "computer" };
        return format!("{purpose}{form}").trim().to_string();
    }
    let words: Vec<&str> = description.split_whitespace().take(14).collect();
    let joined = words.join(" ");
    if joined.is_empty() { sanitize_public_text(&Value::from(category)) } else { joined }
}

fn constraint_terms(raw: &Value) -> String {
    let empty = Obj::new();
    let constraints = raw.as_object().unwrap_or(&empty);
    let labels = [
        ("min_gpu_vram_gb", "GB GPU VRAM"), ("min_system_ram_gb", "GB RAM"),
        ("min_storage_tb", "TB storage"), ("min_warranty_years", "year warranty"),
    ];
    let mut terms = vec![];
    for (key, suffix) in labels {
        if let Some(value) = number(constraints.get(key).unwrap_or(&Value::Null)) {
            let formatted = py::format_g(value, 6);
            terms.push(if suffix.starts_with("GB") || suffix.starts_with("TB") {
                format!("{formatted}{suffix}")
            } else {
                format!("{formatted} {suffix}")
            });
        }
    }
    terms.join(" ")
}

fn join(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

pub fn build_public_queries(inputs: &Obj, intake_plan: &Value) -> Vec<Value> {
    let subject = query_subject(inputs);
    if subject.is_empty() {
        return vec![];
    }
    let location = sanitize_public_text(inputs.get("location").unwrap_or(&Value::Null));
    let constraints = constraint_terms(inputs.get("constraints").unwrap_or(&Value::Null));
    let plan_topics: Vec<String> = list(&intake_plan["public_query_topics"])
        .iter()
        .map(|t| sanitize_public_text(&without_limits(t)))
        .filter(|t| !t.is_empty())
        .take(2)
        .collect();
    let topics: [&str; 2] = match inputs.get("purchase_type").and_then(Value::as_str).unwrap_or("") {
        "property" => [
            "current listings comparable sales property tax insurance inspection",
            "ownership cost maintenance financing closing costs resale risk",
        ],
        "rental_property" => [
            "current rent comparable listings lease terms deposit availability",
            "operating cost insurance maintenance vacancy tenant risk",
        ],
        "car" => [
            "current dealer price availability warranty recalls",
            "five year ownership cost tax registration insurance maintenance resale value",
        ],
        "airline_ticket" => [
            "current fare availability baggage seat fees",
            "cancellation change policy schedule reliability total trip cost",
        ],
        "computer" => [
            "official specifications GPU memory CPU RAM storage power requirements",
            "three year total cost electricity reliability repair downtime support resale value",
        ],
        _ => [
            "current market price availability warranty support",
            "total ownership cost maintenance reliability exit value supplier risk",
        ],
    };
    let mut selected = vec![join(&[&subject, &location, "current price in stock comparable alternatives"])];
    for topic in topics.iter().map(|t| t.to_string()).chain(plan_topics) {
        let query = join(&[&subject, &topic, &constraints]);
        if !selected.contains(&query) {
            selected.push(query);
        }
    }
    selected
        .into_iter()
        .filter(|q| !q.trim().is_empty())
        .map(|q| Value::from(py::cut(&q, 240).trim()))
        .take(4)
        .collect()
}

fn bounded(settings: &Value, key: &str, default: i64, low: i64, high: i64) -> usize {
    let value = settings.get(key).and_then(|v| v.as_f64()).map(|v| v.trunc() as i64).unwrap_or(default);
    value.clamp(low, high) as usize
}

fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// `browser_evidence_records`: normalize one browser result through the skill, then mark blocks.
fn evidence_records(result: &Value, query: &str, fallback_url: &str) -> anyhow::Result<Vec<Value>> {
    let normalized = store::call(
        research::normalize_sources,
        &json!({"result": result, "entity": "purchase", "query": query, "skill": "web_browser_skill",
                "verification_target": "purchase_source", "snippet_limit": 1800}),
    )?;
    let mut records = vec![];
    for item in list(&normalized) {
        let url = {
            let value = py::text_or_empty(&item["url"]);
            if value.is_empty() { fallback_url.to_string() } else { value }
        };
        let title = py::text_or_empty(&item["title"]);
        let snippet = py::text_or_empty(&item["snippet"]);
        let warning = py::text_or_empty(&item["warning"]);
        let mut status = {
            let value = py::text_or_empty(&item["status"]);
            if value.is_empty() { "observed".to_string() } else { value }
        };
        let haystack = format!("{title} {snippet} {warning}").to_lowercase();
        if ["captcha", "login required", "robots.txt", "access denied", "blocked"].iter().any(|m| haystack.contains(m)) {
            status = "blocked".into();
        } else if status == "ok" {
            status = "observed".into();
        }
        let identity = if url.is_empty() { query.to_string() } else { url.clone() };
        records.push(json!({
            "source_ref": format!("web:{}", &py::sha256(&identity)[..12]),
            "url": url,
            "title": if !title.is_empty() { title } else if !url.is_empty() { url.clone() } else { "web_browser_skill".into() },
            "snippet": py::cut(&snippet, 1800), "status": status, "skill": "web_browser_skill",
            "query": query, "retrieved_at": now_iso(), "warning": warning,
        }));
    }
    Ok(records)
}

/// One evidence record for a page agent-browser rendered.
fn page_record(page: &agent_browser::Page, query: &str) -> Value {
    let haystack = format!("{} {}", page.title, py::cut(&page.text, 4000)).to_lowercase();
    let blocked = ["captcha", "login required", "access denied", "are you a robot", "blocked"]
        .iter()
        .any(|m| haystack.contains(m));
    let status = if blocked { "blocked" } else if page.text.trim().is_empty() { "empty" } else { "observed" };
    json!({
        "source_ref": format!("web:{}", &py::sha256(&page.url)[..12]),
        "url": page.url,
        "title": if page.title.is_empty() { page.url.clone() } else { page.title.clone() },
        "snippet": py::cut(&page.text, 1800), "status": status, "skill": agent_browser::SKILL,
        "query": query, "retrieved_at": now_iso(), "warning": "",
    })
}

/// Browse supplied leads first, then search only when the source gap remains.
pub fn research_public_sources(
    queries: &[Value],
    config: &Value,
    seed_urls: &[Value],
    quick_test: bool,
) -> (Vec<Value>, Vec<Value>) {
    let internet = &config["internet_research"];
    if internet.get("enabled") == Some(&Value::Bool(false)) {
        return (vec![], vec![json!({"status": "disabled", "message": "Public research is disabled by configuration."})]);
    }
    if quick_test {
        return (vec![], vec![json!({"status": "skipped_quick_test", "message": "Public research is skipped in fake/quick-test mode."})]);
    }
    let max_queries = bounded(internet, "max_queries", 2, 0, 8);
    let max_seed_urls = bounded(internet, "max_seed_urls", 6, 0, 12);
    let max_sources = bounded(internet, "max_sources", 3, 1, 8);
    let mut sources: Vec<Value> = vec![];
    let mut warnings: Vec<Value> = vec![];
    let label = "User-supplied public research lead";
    let page_timeout = bounded(internet, "timeout_seconds", 12, 5, 120).max(30) as u64;
    let max_chars = bounded(internet, "max_chars", 12000, 500, 200_000);
    let mut browser = Browser::new(&py::sha256(&now_iso())[..16], page_timeout, max_chars);
    for url in py::unique(seed_urls.iter().cloned()).iter().take(max_seed_urls) {
        let url = text(url);
        match browser.fetch(&url) {
            Ok(page) => sources.push(page_record(&page, label)),
            Err(error) => warnings.push(json!({"status": "failed", "skill": agent_browser::SKILL, "url": url,
                                               "message": format!("{error:#}")})),
        }
    }
    let observed = sources.iter().filter(|s| s["status"] == "observed").count();
    let minimum = bounded(internet, "min_observed_sources_before_search", 4, 0, max_seed_urls as i64);
    let gap_only = internet.get("search_only_when_source_gap") != Some(&Value::Bool(false));
    let run: &[Value] = if gap_only && observed >= minimum { &[] } else { &queries[..queries.len().min(max_queries)] };
    for query in run {
        let query = text(query);
        let collected = store::call(research::research, &json!({"topic": query})).and_then(|result| {
            let mut records = evidence_records(&result, &query, "")?;
            records.truncate(max_sources);
            Ok((records, result))
        });
        match collected {
            Ok((records, result)) => {
                sources.extend(records);
                for warning in list(&result["warnings"]) {
                    warnings.push(json!({"status": "warning", "skill": "web_browser_skill", "query": query,
                                         "message": text(warning)}));
                }
            }
            Err(error) => warnings.push(json!({"status": "failed", "skill": "web_browser_skill", "query": query,
                                               "message": format!("{error:#}")})),
        }
    }
    (sources, warnings)
}

pub fn deterministic_evidence(inputs: &Obj, documents: &[Value], sources: &[Value]) -> Value {
    let joined = documents.iter().map(|d| py::text_or_empty(&d["text"])).collect::<Vec<_>>().join("\n");
    let lowered = joined.to_lowercase();
    let prices: Vec<f64> = PRICE_RE
        .captures_iter(&joined)
        .filter_map(|c| c[1].replace(',', "").parse().ok())
        .collect();
    let budget = number(inputs.get("budget").unwrap_or(&Value::Null));
    let any = |terms: &[&str]| terms.iter().any(|t| lowered.contains(t));
    let checks = [
        ("return_or_cancellation_policy", any(&["return", "cancel", "refund"])),
        ("warranty_or_insurance", any(&["warranty", "insurance", "coverage"])),
        ("fees_and_taxes", any(&["fee", "tax", "surcharge", "hoa", "baggage"])),
        ("condition_or_inspection", any(&["inspection", "condition", "recall", "maintenance"])),
    ];
    let mut flags: Vec<Value> = checks
        .iter()
        .filter(|(_, present)| !present)
        .map(|(name, _)| Value::from(format!("Missing evidence for {}.", name.replace('_', " "))))
        .collect();
    if let Some(budget) = budget {
        if prices.iter().copied().reduce(f64::min).is_some_and(|low| low > budget) {
            flags.push("Observed price evidence exceeds the stated budget.".into());
        }
    }
    if sources.iter().any(|s| s["status"] == "blocked") {
        flags.push("One or more public sources were blocked or access-limited.".into());
    }
    let mut check_map = Obj::new();
    for (name, present) in checks {
        check_map.insert(name.into(), present.into());
    }
    json!({
        "purchase_type": inputs.get("purchase_type"),
        "budget": budget.map(py::float),
        "observed_price_values": prices.iter().take(20).map(|x| py::float(*x)).collect::<Vec<_>>(),
        "deterministic_checks": check_map,
        "risk_flags": flags,
        "evidence_gaps": checks.iter().filter(|(_, p)| !p).map(|(n, _)| *n).collect::<Vec<_>>(),
        "document_count": documents.len(),
        "public_source_count": sources.iter().filter(|s| s["status"] == "observed").count(),
        "source_refs": documents.iter().chain(sources).filter(|d| truthy(&d["source_ref"])).map(|d| d["source_ref"].clone()).collect::<Vec<_>>(),
    })
}

pub fn status_counts(records: &[Value]) -> Value {
    let mut counts = Obj::new();
    for item in records {
        let status = {
            let s = py::text_or_empty(&item["status"]);
            if s.is_empty() { "unknown".to_string() } else { s }
        };
        let next = counts.get(&status).and_then(Value::as_i64).unwrap_or(0) + 1;
        counts.insert(status, next.into());
    }
    Value::Object(counts)
}

pub fn deterministic_recommendation(evidence: &Value, sources: &[Value]) -> Value {
    let gaps = list(&evidence["evidence_gaps"]).len();
    let flags = list(&evidence["risk_flags"]).len();
    let label = if !truthy(&evidence["document_count"]) && !truthy(&evidence["public_source_count"]) {
        "insufficient_evidence"
    } else if flags >= 3 || gaps >= 3 {
        "wait"
    } else if flags >= 1 || gaps >= 1 {
        "consider"
    } else {
        "buy"
    };
    json!({
        "label": label,
        "confidence": if gaps >= 3 { "low" } else if gaps > 0 { "medium" } else { "high" },
        "rationale": "Recommendation is constrained by deterministic evidence checks and may change when missing evidence is supplied.",
        "risk_flags": list(&evidence["risk_flags"]),
        "evidence_gaps": list(&evidence["evidence_gaps"]),
        "public_source_status_counts": status_counts(sources),
    })
}

pub const PLAN_LISTS: [&str; 9] = [
    "must_haves", "deal_breakers", "decision_criteria", "research_questions", "public_query_topics", "unknowns",
    "technical_requirements", "commercial_requirements", "required_approvals",
];

pub fn intake_fallback(inputs: &Obj) -> Value {
    let goal = inputs.get("item_description").filter(|v| truthy(v)).map(text);
    let category = inputs.get("purchase_type").filter(|v| truthy(v)).map(text);
    json!({
        "normalized_goal": goal.unwrap_or_else(|| "Study the requested purchase.".into()),
        "category": category.unwrap_or_else(|| "custom".into()),
        "must_haves": list(inputs.get("priorities").unwrap_or(&Value::Null)),
        "deal_breakers": [],
        "decision_criteria": [
            "fit to the stated need", "total cost over the decision horizon", "quality, reliability, and safety",
            "terms, policy, and provider risk", "credible alternatives",
        ],
        "research_questions": [
            "What facts could materially change the decision?",
            "What is the total cost beyond the advertised price?",
            "What evidence is needed to verify quality, terms, and risk?",
        ],
        "public_query_topics": [], "unknowns": [], "technical_requirements": [],
        "commercial_requirements": [], "required_approvals": [],
    })
}

/// `_validate_intake_plan`: bounded strings and de-duplicated lists over the fallback.
pub fn validate_intake_plan(response: &Value, fallback: &Value, _settings: &Value) -> (Value, Vec<String>) {
    let Some(value) = response.as_object() else {
        return (fallback.clone(), vec!["intake_plan: expected object".into()]);
    };
    let mut normalized = fallback.clone();
    for key in ["normalized_goal", "category"] {
        let cleaned = py::clean(value.get(key).unwrap_or(&Value::Null));
        if !cleaned.is_empty() {
            normalized[key] = py::cut(&cleaned, 500).into();
        }
    }
    for key in PLAN_LISTS {
        let raw = value.get(key).cloned().unwrap_or(Value::Null);
        let items = match raw {
            Value::String(s) => vec![Value::String(s)],
            Value::Array(items) => items,
            _ => continue,
        };
        let cleaned: Vec<Value> = items
            .iter()
            .map(|item| text(item).trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| Value::from(py::cut(&s, 400)))
            .collect();
        normalized[key] = Value::Array(py::unique(cleaned).into_iter().take(12).collect());
    }
    (normalized, vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_queries_match_the_python_planner() {
        let inputs = json!({"purchase_type": "computer", "item_description": "Local AI desktop workstation",
            "budget": 5000.0, "location": "", "constraints": {"min_gpu_vram_gb": 16.0, "min_warranty_years": 1}});
        let queries = build_public_queries(inputs.as_object().unwrap(), &json!({}));
        assert_eq!(queries[0], "local AI desktop workstation current price in stock comparable alternatives");
        assert_eq!(queries[1], "local AI desktop workstation official specifications GPU memory CPU RAM storage power requirements 16GB GPU VRAM 1 year warranty");
        assert_eq!(queries.len(), 3);
    }

    #[test]
    fn searches_never_carry_the_budget() {
        for words in ["12 laptops with 16 GB RAM, under $18,000 in total, delivered by January 31, 2027", "12 laptops, budget 18000 USD",
                      "12 laptops for under 18k", "12 laptops, $1,500 each", "12 laptops with a budget of $18k"] {
            let inputs = json!({"purchase_type": "custom", "item_description": words, "budget": 18000.0, "constraints": {}});
            let queries = build_public_queries(inputs.as_object().unwrap(), &json!({"public_query_topics": ["laptops under $18,000"]}));
            assert!(queries.iter().all(|q| text(q).contains("laptops") && !text(q).contains("18") && !text(q).contains("1500") && !text(q).contains("500 ")), "{queries:?}");
        }
        assert_eq!(without_limits(&json!("Laptops under 2.5 kg")), "Laptops under 2.5 kg");
        assert_eq!(without_limits(&json!("12 laptops with 16 GB RAM, under $18,000 in total, delivered by January 31, 2027")), "12 laptops with 16 GB RAM");
    }
}
