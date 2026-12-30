//! Purchase-input normalization, the plain-text request contract, research leads,
//! local documents and the bundled playbook (port of `domain/inputs.py` and `knowledge.py`).
use crate::mirror_neuron::{sdk::source_files, skills::docs_to_markdown};
use crate::py::{self, Obj, clean, list, text, truthy};
use crate::quotes::{self, Budget};
use crate::store;
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub const PURCHASE_TYPES: [&str; 6] = ["property", "rental_property", "car", "airline_ticket", "computer", "custom"];
pub const SUPPORTED_SUFFIXES: [&str; 14] = [
    ".pdf", ".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".webp", ".txt", ".md", ".json", ".csv",
    ".xlsx", ".docx",
];
pub const TEXT_SUFFIXES: [&str; 4] = [".txt", ".md", ".json", ".csv"];
pub const DEFAULT_OUTPUT_FOLDER: &str = "~/Downloads/procurement-manager";
const MAX_FILES: usize = 500;
const MAX_CHARS_PER_FILE: usize = 20_000;

fn get<'a>(o: &'a Obj, key: &str) -> &'a Value {
    o.get(key).unwrap_or(&Value::Null)
}

pub fn as_list(value: &Value) -> Vec<Value> {
    match value {
        Value::Null => vec![],
        // One per line when there are lines, so an item may hold commas.
        Value::String(s) => s
            .split(if s.trim().contains('\n') { '\n' } else { ',' })
            .map(|s| s.trim().trim_start_matches(['-', '*', '•']).trim())
            .filter(|s| !s.is_empty())
            .map(Value::from)
            .collect(),
        Value::Array(items) => items
            .iter()
            .map(|item| text(item).trim().to_string())
            .filter(|s| !s.is_empty())
            .map(Value::from)
            .collect(),
        other => vec![Value::from(text(other))],
    }
}

pub fn normalize_inputs(inputs: &Value) -> Obj {
    let mut payload = py::dict(inputs);
    let raw = py::or(get(&payload, "purchase_type"), py::or(get(&payload, "category"), &Value::Null));
    let item = clean(py::or(get(&payload, "item_description"), get(&payload, "query")));
    let purchase_type = if truthy(raw) { text(raw) } else { infer_purchase_type(&item).into() }.trim().to_lowercase();
    let aliases = [
        ("vehicle", "car"), ("automobile", "car"), ("flight", "airline_ticket"), ("ticket", "airline_ticket"),
        ("rental", "rental_property"), ("ai_computer", "computer"), ("ai_workstation", "computer"),
        ("desktop", "computer"), ("workstation", "computer"),
    ];
    let resolved = aliases
        .iter()
        .find(|(alias, _)| *alias == purchase_type)
        .map(|(_, target)| target.to_string())
        .unwrap_or_else(|| {
            if PURCHASE_TYPES.contains(&purchase_type.as_str()) { purchase_type.clone() } else { "custom".into() }
        });
    payload.insert("purchase_type".into(), resolved.into());
    payload.insert("item_description".into(), item.into());
    let budget = match payload.get("budget") {
        Some(v) => v.clone(),
        None => get(&payload, "price_ceiling").clone(),
    };
    payload.insert("budget".into(), budget);
    let location = clean(get(&payload, "location"));
    payload.insert("location".into(), location.into());
    let route = clean(get(&payload, "route"));
    payload.insert("route".into(), route.into());
    let dates = py::or(get(&payload, "travel_dates"), get(&payload, "dates"));
    let dates = if truthy(dates) { dates.clone() } else { Value::from("") };
    payload.insert("travel_dates".into(), dates);
    let priorities = as_list(get(&payload, "priorities"));
    payload.insert("priorities".into(), Value::Array(priorities));
    let constraints = normalize_constraints(get(&payload, "constraints"));
    payload.insert("constraints".into(), Value::Object(constraints));
    let input_folder = clean(get(&payload, "input_folder"));
    payload.insert("input_folder".into(), input_folder.into());
    let output = get(&payload, "output_folder");
    let output = if truthy(output) { text(output) } else { DEFAULT_OUTPUT_FOLDER.into() };
    payload.insert("output_folder".into(), output.trim().into());
    let mode = get(&payload, "research_mode");
    let mode = if truthy(mode) { text(mode) } else { "local_rag_and_public_web".into() };
    payload.insert("research_mode".into(), mode.into());
    payload
}

const REQUEST_FIELDS: [(&str, &str); 21] = [
    ("what i want to buy", "item_description"), ("purchase goal", "item_description"),
    ("item description", "item_description"), ("item or trip", "item_description"),
    ("purchase type", "purchase_type"), ("category", "purchase_type"), ("budget", "budget"),
    ("price ceiling", "budget"), ("location", "location"), ("route", "route"),
    ("travel dates", "travel_dates"), ("purchase timing", "travel_dates"), ("quantity", "quantity"),
    ("units", "quantity"), ("needed by", "needed_by"), ("required by", "needed_by"), ("deliver by", "needed_by"),
    ("delivery deadline", "needed_by"), ("currency", "currency"), ("comparison date", "as_of"),
    ("compare as of", "as_of"),
];
const PRIORITY_SECTIONS: [&str; 3] = ["priorities", "preferences", "ranking priorities"];
const CONSTRAINT_SECTIONS: [&str; 6] = [
    "constraints", "hard constraints", "must have", "must haves", "must have requirements", "requirements",
];
const RESEARCH_SECTIONS: [&str; 5] = [
    "research", "research links", "research leads", "research already started but incomplete", "unfinished research",
];
const CONSTRAINT_KEYS: [(&str, &str); 20] = [
    ("property type", "property_type"), ("minimum bedrooms", "min_bedrooms"), ("min bedrooms", "min_bedrooms"),
    ("bedrooms minimum", "min_bedrooms"), ("zip", "zip_code"), ("zip code", "zip_code"),
    ("postal code", "zip_code"), ("minimum gpu vram", "min_gpu_vram_gb"),
    ("minimum gpu vram gb", "min_gpu_vram_gb"), ("minimum system ram", "min_system_ram_gb"),
    ("minimum system ram gb", "min_system_ram_gb"), ("minimum storage", "min_storage_tb"),
    ("minimum storage tb", "min_storage_tb"), ("minimum warranty years", "min_warranty_years"),
    ("local delivery required", "local_delivery_required"), ("local setup required", "local_setup_required"),
    ("local pickup required", "local_pickup_required"), ("shipping required", "shipping_required"),
    ("available for purchase required", "available_for_purchase_required"),
    ("maximum lead time business days", "max_lead_time_business_days"),
];
const EMPTY_VALUES: [&str; 7] = ["", "none", "not set", "not specified", "unknown", "n/a", "null"];
const SENSITIVE_QUERY_KEYS: [&str; 11] = [
    "access_token", "api_key", "apikey", "auth", "authorization", "key", "password", "secret", "signature",
    "sig", "token",
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static pattern")
}

static LABEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?im)^\s*(what i want to buy|purchase goal|item description|purchase type)\s*:")
});
static URL_RE: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)https?://[^\s<>{}\\"']+"#));
static SCHEME_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)https?://"));
static NUMBER_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"-?\d+(?:\.\d+)?"));
static INT_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"^-?\d+$"));
static FLOAT_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"^-?\d+\.\d+$"));
static LEADING_COUNT_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)^(?:please\s+)?(?:we\s+|i\s+)?(?:want\s+to\s+|need\s+to\s+)?(?:(?:buy|need|purchase|source|order|replace|get|compare)\s+)?(\d{1,5}|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|fifteen|twenty|thirty|forty|fifty)\s+([a-z]+)")
});
static BUDGET_PROSE_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(?:under|below|up to|less than|no more than|within|max(?:imum)?(?: of)?|budget(?: is| of)?)\s*:?\s*((?:[$€£]|(?:usd|eur|gbp)\s)\s*\d[\d.,]*\s*(?:[km]\b)?(?:\s*(?:each\b|(?:per|a|/)\s*\w+))?)")
});
static DEADLINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(?:by|before|no later than)\s+(\d{4}-\d{2}-\d{2}|[a-z]{3,9}\s+\d{1,2},?\s+\d{4}|\d{1,2}\s+[a-z]{3,9}\s+\d{4})")
});
static AT_LEAST_RE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(?:at least|minimum(?: of)?|with)\s+(\d+(?:\.\d+)?[\s-]*(?:gb|tb|years?|months?)\b(?:[^.;]|\.\d){0,160})")
});
static AND_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\s*,\s*(?:and\s+)?|\s+(?:and|with|plus)\s+"));
static LABEL_CHARS: LazyLock<Regex> = LazyLock::new(|| regex(r"[^a-z0-9]+"));

pub fn normalize_label(value: &str) -> String {
    LABEL_CHARS.replace_all(&value.to_lowercase(), " ").trim().to_string()
}

/// `^([^:]{1,80}):\s*(.*)$` on one line.
pub fn split_label(line: &str) -> Option<(&str, &str)> {
    let (label, rest) = line.split_once(':')?;
    let n = py::chars(label);
    ((1..=80).contains(&n)).then(|| (label, rest.trim_start()))
}

fn parse_field(field: &str, value: &str) -> Value {
    match field {
        "purchase_type" => value.trim().to_lowercase().replace(' ', "_").into(),
        "budget" | "quantity" | "needed_by" | "currency" | "as_of"
            if EMPTY_VALUES.contains(&value.trim().to_lowercase().as_str()) => Value::Null,
        _ => value.trim().into(),
    }
}

fn coerce_scalar(value: &str) -> Value {
    let lowered = value.to_lowercase();
    if EMPTY_VALUES.contains(&lowered.as_str()) {
        return Value::Null;
    }
    match lowered.as_str() {
        "true" | "yes" => return true.into(),
        "false" | "no" => return false.into(),
        _ => {}
    }
    if INT_RE.is_match(value) {
        if let Ok(n) = value.parse::<i64>() {
            return n.into();
        }
    }
    if FLOAT_RE.is_match(value) {
        if let Ok(x) = value.parse::<f64>() {
            return py::float(x);
        }
    }
    value.into()
}

fn coerce_constraint(key: &str, value: &str) -> Value {
    if key == "zip_code" {
        return value.into();
    }
    if key.starts_with("min_") || key.starts_with("max_") {
        if let Some(m) = NUMBER_RE.find(value) {
            return py::float(m.as_str().parse().expect("numeric match"));
        }
    }
    coerce_scalar(value)
}

/// One requirement. A labelled or measured one can be checked; other words are kept as
/// `must_have_N` for the supplier to confirm.
fn add_constraint(constraints: &mut Obj, value: &str) {
    let value = value.trim().trim_end_matches(['.', ';']);
    let split = value.find([':', '=']).and_then(|at| {
        let (key, rest) = (&value[..at], &value[at + 1..]);
        ((1..=80).contains(&py::chars(key)) && !rest.is_empty()).then(|| (key, rest.trim()))
    });
    let limit = |lowered: &str| {
        if ["max", "at most", "no more than", "up to"].iter().any(|w| lowered.starts_with(w)) { "max_" } else { "min_" }
    };
    match split {
        None if value.is_empty() => {}
        None => match quotes::measure(value) {
            Some((key, size)) => {
                constraints.insert(format!("{}{key}", limit(&value.to_lowercase())), py::float(size));
            }
            None => {
                let key = format!("must_have_{}", constraints.len() + 1);
                constraints.insert(key, value.into());
            }
        },
        Some((raw_key, raw_value)) => {
            let normalized = normalize_label(raw_key);
            let key = CONSTRAINT_KEYS.iter().find(|(alias, _)| *alias == normalized).map(|(_, key)| key.to_string());
            let key = key.unwrap_or_else(|| {
                let short = normalized.replacen("minimum ", "min ", 1).replacen("maximum ", "max ", 1);
                short.replace(' ', "_")
            });
            match quotes::measure(&format!("{raw_value} {normalized}")) {
                Some((name, size)) if !key.ends_with("_required") => {
                    constraints.insert(format!("{}{name}", limit(&key)), py::float(size));
                }
                _ => {
                    let coerced = coerce_constraint(&key, raw_value);
                    constraints.insert(key, coerced);
                }
            }
        }
    }
}

/// Requirements written as one line: `24 GB GPU memory, 64 GB RAM; quiet`.
fn add_constraints(constraints: &mut Obj, value: &str) {
    for part in value.split(['\n', ';']) {
        let part = part.trim().trim_start_matches(['-', '*', '•']).trim();
        let pieces: Vec<&str> = part.split(", ").collect();
        if pieces.len() > 1 && !part.contains(':') && pieces.iter().any(|p| quotes::measure(p).is_some()) {
            pieces.iter().for_each(|p| add_constraint(constraints, p));
        } else {
            add_constraint(constraints, part);
        }
    }
}

fn normalize_constraints(value: &Value) -> Obj {
    let mut constraints = Obj::new();
    match value {
        Value::String(s) => add_constraints(&mut constraints, s),
        Value::Array(items) => items.iter().for_each(|i| add_constraints(&mut constraints, &text(i))),
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(s) if !s.trim().is_empty() && !key.starts_with("must_have_") => {
                        add_constraint(&mut constraints, &format!("{}: {s}", key.replace('_', " ")));
                    }
                    _ => {
                        constraints.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        _ => {}
    }
    constraints
}

fn infer_purchase_type(description: &str) -> &'static str {
    let lowered = format!(" {} ", normalize_label(description));
    let any = |terms: &[&str]| terms.iter().any(|t| lowered.contains(&format!(" {t} ")));
    if any(&["flight", "flights", "airline", "airfare", "plane ticket", "plane tickets"]) {
        "airline_ticket"
    } else if any(&["rental property", "rent an apartment", "lease a home"]) {
        "rental_property"
    } else if any(&["house", "condo", "townhouse", "property", "real estate", "buy a home", "new home"]) {
        "property"
    } else if any(&["car", "cars", "vehicle", "vehicles", "truck", "trucks", "suv", "automobile"]) {
        "car"
    } else if any(&["computer", "computers", "workstation", "workstations", "desktop", "desktops", "gpu", "gpus", "graphics card"]) {
        "computer"
    } else {
        "custom"
    }
}

/// Parse the labeled plain-text request while retaining prose for the model.
pub fn parse_plain_text_purchase_request(source: &str) -> Obj {
    let mut parsed = Obj::new();
    let mut priorities: Vec<Value> = vec![];
    let mut constraints = Obj::new();
    let mut section = "";
    let mut pending = "";
    let mut prose: Vec<String> = vec![];
    for raw in source.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let cleaned = line.trim_start_matches(['-', '*', '•', ' ']).trim();
        let bulleted = line != cleaned;
        if let Some((raw_label, value)) = split_label(cleaned) {
            let label = normalize_label(raw_label);
            let value = value.trim();
            if let Some((_, field)) = REQUEST_FIELDS.iter().find(|(alias, _)| *alias == label) {
                if !value.is_empty() {
                    parsed.insert(field.to_string(), parse_field(field, value));
                    pending = "";
                } else {
                    pending = field;
                }
                section = "";
                continue;
            }
            if PRIORITY_SECTIONS.contains(&label.as_str()) {
                section = "priorities";
                pending = "";
                if !value.is_empty() {
                    priorities.extend(as_list(&Value::from(value)));
                }
                continue;
            }
            if CONSTRAINT_SECTIONS.contains(&label.as_str()) {
                section = "constraints";
                pending = "";
                if !value.is_empty() {
                    add_constraints(&mut constraints, value);
                }
                continue;
            }
            if RESEARCH_SECTIONS.contains(&label.as_str()) {
                section = "research";
                pending = "";
                continue;
            }
            if section == "constraints" && !value.is_empty() && bulleted {
                add_constraint(&mut constraints, &format!("{raw_label}: {value}"));
                continue;
            }
            section = "";
            pending = "";
            continue;
        }
        if !pending.is_empty() {
            parsed.insert(pending.into(), parse_field(pending, cleaned));
            pending = "";
            continue;
        }
        if section == "priorities" && bulleted {
            priorities.push(cleaned.into());
            continue;
        }
        if section == "constraints" && bulleted {
            add_constraints(&mut constraints, cleaned);
            continue;
        }
        if !line.starts_with('#') && !SCHEME_RE.is_match(line) {
            prose.push(cleaned.into());
        }
    }
    if !priorities.is_empty() {
        parsed.insert("priorities".into(), Value::Array(py::unique(priorities)));
    }
    if !constraints.is_empty() {
        parsed.insert("constraints".into(), Value::Object(constraints));
    }
    if clean(get(&parsed, "item_description")).is_empty() && !prose.is_empty() {
        parsed.insert("item_description".into(), py::cut(&prose[0], 1000).into());
    }
    parsed
}

fn private_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || ip.is_documentation()
                || o[0] == 0
                || o[0] >= 240
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || s[0] == 0x2001 && s[1] == 0xdb8
                || ip.to_ipv4_mapped().is_some_and(|v4| private_address(IpAddr::V4(v4)))
        }
    }
}

fn unquote(value: &str) -> String {
    let bytes = value.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Accept only a credential-free public http(s) URL, without its fragment.
pub fn public_research_url(value: &str) -> String {
    let Some((scheme, rest)) = value.split_once("://") else { return String::new() };
    let scheme = scheme.to_lowercase();
    if scheme != "http" && scheme != "https" {
        return String::new();
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (netloc, rest) = rest.split_at(end);
    let (rest, _fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (userinfo, hostport) = match netloc.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, netloc),
    };
    if let Some(userinfo) = userinfo {
        let (user, password) = match userinfo.split_once(':') {
            Some((u, p)) => (u, p),
            None => (userinfo, ""),
        };
        if !user.is_empty() || !password.is_empty() {
            return String::new();
        }
    }
    let host = if let Some(inner) = hostport.strip_prefix('[') {
        match inner.split_once(']') {
            Some((host, _)) => host,
            None => return String::new(),
        }
    } else {
        hostport.split(':').next().unwrap_or("")
    }
    .to_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") {
        return String::new();
    }
    if host.parse::<IpAddr>().is_ok_and(private_address) {
        return String::new();
    }
    for piece in query.split('&').filter(|p| !p.is_empty()) {
        let key = unquote(piece.split('=').next().unwrap_or(""));
        if SENSITIVE_QUERY_KEYS.contains(&key.to_lowercase().as_str()) {
            return String::new();
        }
    }
    let path = if path.is_empty() { "/" } else { path };
    let query = if query.is_empty() { String::new() } else { format!("?{query}") };
    py::cut(&format!("{scheme}://{netloc}{path}{query}"), 2048)
}

pub fn extract_public_research_links(documents: &[Value]) -> Vec<Value> {
    let mut links = vec![];
    for document in documents {
        let source = py::text_or_empty(&document["text"]);
        for found in URL_RE.find_iter(&source) {
            let trimmed = found.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\\', ']']);
            let url = public_research_url(trimmed);
            if !url.is_empty() {
                links.push(Value::from(url));
            }
        }
    }
    py::unique(links)
}

fn named_request(document: &Value) -> bool {
    matches!(py::text_or_empty(&document["name"]).to_lowercase().as_str(), "purchase_request.txt" | "purchase_request.md")
}

fn select_request_document(documents: &[Value]) -> Option<&Value> {
    let texts: Vec<&Value> = documents
        .iter()
        .filter(|d| {
            let suffix = py::text_or_empty(&d["suffix"]).to_lowercase();
            (suffix == ".txt" || suffix == ".md")
                && py::text_or_empty(&d["name"]).to_lowercase() != "readme.md"
                && !py::text_or_empty(&d["text"]).trim().is_empty()
                && (named_request(d) || !quotes::is_quote(d))
        })
        .collect();
    if let Some(found) = texts.iter().find(|d| named_request(d)) {
        return Some(found);
    }
    if let Some(found) = texts.iter().find(|d| LABEL_RE.is_match(&py::text_or_empty(&d["text"]))) {
        return Some(found);
    }
    (texts.len() == 1).then(|| texts[0])
}

/// Cost assumptions supplied with the documents: the `analysis` object of a JSON file.
fn folder_analysis(documents: &[Value]) -> Obj {
    let mut analysis = Obj::new();
    for document in documents.iter().filter(|d| d["suffix"] == ".json") {
        let Ok(parsed) = serde_json::from_str::<Value>(&py::text_or_empty(&document["text"])) else { continue };
        analysis.extend(py::dict(&parsed["analysis"]));
    }
    analysis
}

/// Settle what the request states in words: the budget as one all-in ceiling, the quantity,
/// the deadline and any measured minimums. Only fields the request left empty are read from
/// the description, and each one is reported so a wrong reading is easy to correct.
fn interpret(inputs: &mut Obj) -> (Vec<Value>, Vec<Value>) {
    let (mut inferred, mut notes): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
    let description = text(get(inputs, "item_description"));
    let property = matches!(inputs["purchase_type"].as_str(), Some("property" | "rental_property"));
    let mut quantity = match get(inputs, "quantity") {
        Value::String(s) => NUMBER_RE.find(s).and_then(|m| m.as_str().parse().ok()),
        other => py::to_float(other),
    }
    .filter(|q: &f64| *q >= 1.0);
    if quantity.is_none() && !property {
        quantity = leading_count(&description);
        if quantity.is_some() {
            inferred.push("quantity".into());
        }
    }
    if !truthy(get(inputs, "budget")) {
        if let Some(found) = BUDGET_PROSE_RE.captures(&description) {
            inputs.insert("budget".into(), found[1].into());
            inferred.push("budget".into());
        }
    }
    if let Value::String(raw) = get(inputs, "budget").clone() {
        let (value, note) = match (quotes::budget(&raw), quantity) {
            _ if raw.trim().is_empty() => (Value::Null, None),
            (Budget::Total(x), _) => (py::float(x), None),
            (Budget::PerUnit(x), Some(q)) => (py::float(py::round2(x * q)),
                Some(format!("Budget \"{}\" was multiplied by {} units.", py::cut(raw.trim(), 80), py::format_g(q, 12)))),
            _ => (Value::Null, Some(format!("Budget \"{}\" is not one all-in amount, so no option was checked against it.", py::cut(raw.trim(), 80)))),
        };
        notes.extend(note.map(Value::from));
        if !truthy(get(inputs, "currency")) {
            if let Some(code) = quotes::currency_code(&raw) {
                inputs.insert("currency".into(), code.into());
            }
        }
        inputs.insert("budget".into(), value);
    }
    let currency = clean(get(inputs, "currency"));
    match quotes::currency_code(&currency) {
        Some(code) => inputs.insert("currency".into(), code.into()),
        None if currency.is_empty() => inputs.shift_remove("currency"),
        None => inputs.insert("currency".into(), py::cut(&currency.to_uppercase(), 12).into()),
    };
    let stated = clean(get(inputs, "needed_by"));
    let mut needed = quotes::date(&stated);
    if needed.is_none() && !stated.is_empty() {
        notes.push(format!("Needed by \"{}\" is not a clear date, so delivery was not checked against it. Write it as 2027-01-31.", py::cut(&stated, 60)).into());
    } else if needed.is_none() {
        let timing = py::text_or_empty(get(inputs, "travel_dates"));
        needed = [&timing, &description].iter().find_map(|s| DEADLINE_RE.captures(s).and_then(|c| quotes::date(&c[1])));
        if needed.is_some() {
            inferred.push("needed_by".into());
        }
    }
    if inputs["constraints"].as_object().is_none_or(Obj::is_empty) {
        let mut constraints = Obj::new();
        for found in AT_LEAST_RE.captures_iter(&description) {
            // `16 GB RAM and 512 GB storage` states two minimums. A part that does not start
            // with its own number, such as `under 2 kg`, is not one.
            for part in AND_RE.split(&found[1]) {
                let part = part.trim().trim_start_matches("at least ");
                let measured = quotes::measure(part).filter(|_| part.starts_with(|c: char| c.is_ascii_digit()));
                if let Some((key, size)) = measured {
                    constraints.entry(format!("min_{key}")).or_insert_with(|| py::float(size));
                }
            }
        }
        if !constraints.is_empty() {
            inferred.push("constraints".into());
            inputs.insert("constraints".into(), Value::Object(constraints));
        }
    }
    for (key, value) in [("quantity", quantity.map(py::float)), ("needed_by", needed.map(|d| d.to_string().into()))] {
        match value {
            Some(value) => inputs.insert(key.into(), value),
            None => inputs.shift_remove(key),
        };
    }
    (inferred, notes)
}

/// `Buy 12 laptops` is twelve units; `24 inch monitor` is not.
fn leading_count(description: &str) -> Option<f64> {
    const WORDS: [(&str, f64); 17] = [
        ("two", 2.0), ("three", 3.0), ("four", 4.0), ("five", 5.0), ("six", 6.0), ("seven", 7.0), ("eight", 8.0),
        ("nine", 9.0), ("ten", 10.0), ("eleven", 11.0), ("twelve", 12.0), ("fifteen", 15.0), ("twenty", 20.0),
        ("thirty", 30.0), ("forty", 40.0), ("fifty", 50.0), ("one", 1.0),
    ];
    const MEASURES: [&str; 28] = [
        "gb", "tb", "mb", "inch", "inches", "in", "cm", "mm", "m", "ft", "foot", "feet", "kg", "lb", "lbs", "w", "kw",
        "watt", "v", "hp", "year", "years", "month", "months", "day", "week", "person", "door",
    ];
    let found = LEADING_COUNT_RE.captures(description.trim())?;
    if MEASURES.contains(&found[2].to_lowercase().as_str()) {
        return None;
    }
    let count = found[1].to_lowercase();
    WORDS.iter().find(|(w, _)| *w == count).map(|(_, n)| *n).or_else(|| count.parse().ok()).filter(|n| *n >= 1.0)
}

/// Treat a plain-text purchase request as the primary request contract.
pub fn resolve_request_from_documents(inputs: &Obj, documents: &[Value]) -> (Obj, Value) {
    let typed = truthy(get(inputs, "item_description"));
    // Loose notes do not replace what the user typed.
    let request = select_request_document(documents)
        .filter(|d| !typed || named_request(d) || LABEL_RE.is_match(&py::text_or_empty(&d["text"])));
    let parsed = request
        .map(|d| parse_plain_text_purchase_request(&py::text_or_empty(&d["text"])))
        .unwrap_or_default();
    let mut merged = inputs.clone();
    for (key, value) in &parsed {
        merged.insert(key.clone(), value.clone());
    }
    let mut analysis = py::dict(get(&merged, "analysis"));
    analysis.extend(folder_analysis(documents));
    merged.insert("analysis".into(), Value::Object(analysis));
    let as_of = merged.shift_remove("as_of").and_then(|v| quotes::date(&text(&v)));
    let as_of = as_of.unwrap_or_else(|| chrono::Utc::now().date_naive());
    let mut normalized = normalize_inputs(&Value::Object(merged));
    let (inferred, notes) = interpret(&mut normalized);
    let mut fields: Vec<&String> = parsed.keys().collect();
    fields.sort();
    let pick = |key: &str| request.map(|d| d[key].clone()).unwrap_or(Value::Null);
    (
        normalized,
        json!({"source_ref": pick("source_ref"), "source_name": pick("name"), "parsed_fields": fields,
               "inferred_fields": inferred, "notes": notes, "as_of": as_of.to_string(),
               "research_links": extract_public_research_links(documents)}),
    )
}

/// Python's text-mode read: undecodable bytes replaced, newlines universal.
pub fn decode_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n")
}

fn document_paths(root: &Path) -> Result<Vec<PathBuf>> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            ensure!(!kind.is_symlink(), "Staged purchase documents may not contain links");
            let hidden = path
                .strip_prefix(root)?
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
            if kind.is_dir() {
                if !hidden {
                    visit(root, &path, out)?;
                }
            } else if kind.is_file() && !hidden && SUPPORTED_SUFFIXES.contains(&suffix(&path).as_str()) {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = vec![];
    visit(root, root, &mut out)?;
    // `sorted(Path)` compares path components, not the joined string.
    out.sort_by(|a, b| a.components().cmp(b.components()));
    Ok(out)
}

pub fn suffix(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// PDFs often store `fi` and `fl` as one joined character, which breaks names and matching.
fn unjoined(source: &str) -> String {
    [('ﬀ', "ff"), ('ﬁ', "fi"), ('ﬂ', "fl"), ('ﬃ', "ffi"), ('ﬄ', "ffl")]
        .iter()
        .fold(source.replace('\u{a0}', " "), |text, (joined, letters)| text.replace(*joined, letters))
}

/// Extract a binary document through the docs-to-markdown skill.
fn convert(payload_path: &str, relative: &str, suffix: &str, bytes: &[u8]) -> Result<(String, String, Vec<Value>)> {
    let digest = store::hash(bytes);
    let captured = store::call(
        source_files::capture_input,
        &json!({"relative_path": relative, "payload_path": payload_path,
                "size_bytes": bytes.len(), "sha256": digest}),
    )?;
    let content = &captured["content"];
    ensure!(
        content["sha256"] == digest && content["size_bytes"] == bytes.len(),
        "Captured document differs from the staged file"
    );
    let converted = store::call(docs_to_markdown::convert, &json!({"suffix": suffix, "content_ref": content}))?;
    ensure!(converted["original_sha256"] == digest, "Converted document differs from the staged file");
    let method = py::text_or_empty(&converted["extraction_method"]);
    Ok((
        quotes::html_tables(&unjoined(&py::text_or_empty(&converted["markdown"]))),
        if method.is_empty() { "external".into() } else { method },
        list(&converted["warnings"]).to_vec(),
    ))
}

/// Read the staged input folder: records and warnings as `load_input_documents`.
pub fn load_input_documents(
    folder: &str,
    staged: &Path,
    payload_path: &str,
) -> Result<(Vec<Value>, Vec<Value>)> {
    if folder.is_empty() {
        return Ok((vec![], vec![]));
    }
    if !staged.is_dir() {
        return Ok((vec![], vec![json!({"status": "missing", "path": folder, "warning": "input_folder does not exist"})]));
    }
    let paths = document_paths(staged)?;
    let mut records = vec![];
    let mut warnings = vec![];
    if paths.len() > MAX_FILES {
        warnings.push(json!({"status": "file_limit_reached", "discovered_count": paths.len(), "processed_count": MAX_FILES}));
    }
    for path in paths.iter().take(MAX_FILES) {
        let relative = path.strip_prefix(staged)?.to_str().context("document name is not UTF-8")?.to_string();
        let name = path.file_name().and_then(|n| n.to_str()).context("document name is not UTF-8")?.to_string();
        let suffix = suffix(path);
        let shown = format!("{}/{}", folder.trim_end_matches('/'), relative);
        let bytes = fs::read(path)?;
        let extracted = if TEXT_SUFFIXES.contains(&suffix.as_str()) {
            Ok((decode_text(&bytes), "direct_text".to_string(), vec![]))
        } else {
            convert(payload_path, &relative, &suffix, &bytes)
        };
        let (mut body, method, mut record_warnings) = match extracted {
            Ok(value) => value,
            Err(error) => {
                warnings.push(json!({"path": shown, "status": "failed", "message": py::cut(&format!("{error:#}"), 500)}));
                continue;
            }
        };
        if py::chars(&body) > MAX_CHARS_PER_FILE {
            body = py::cut(&body, MAX_CHARS_PER_FILE);
            record_warnings.push("text_truncated".into());
        }
        let has_text = !body.is_empty();
        let mut record = json!({
            "path": shown, "name": name, "suffix": suffix, "bytes": bytes.len(), "sha256": store::hash(&bytes),
            "extraction_method": method, "status": if has_text { "extracted" } else { "review_required" },
            "text": body, "source_ref": format!("local:{name}"),
        });
        if !record_warnings.is_empty() {
            record["warnings"] = Value::Array(record_warnings);
        }
        records.push(record);
        if !has_text {
            warnings.push(json!({"path": shown, "status": "review_required",
                                 "message": format!("No usable text extracted from {name}.")}));
        }
    }
    Ok((records, warnings))
}

/// The bundled playbook, as `load_text_knowledge` reads `payloads/knowledge`.
pub fn knowledge() -> Value {
    const FILES: [(&str, &str); 4] = [
        ("conversation_guide.md", include_str!("../../payloads/knowledge/conversation_guide.md")),
        ("product_readiness_retrieval.md", include_str!("../../payloads/knowledge/product_readiness_retrieval.md")),
        ("purchase_category_checklists.md", include_str!("../../payloads/knowledge/purchase_category_checklists.md")),
        ("purchase_research_playbook.md", include_str!("../../payloads/knowledge/purchase_research_playbook.md")),
    ];
    let mut files = vec![];
    let mut combined = String::new();
    for (name, raw) in FILES {
        let body = decode_text(raw.as_bytes());
        files.push(json!({"path": format!("knowledge/{name}"), "name": name,
                          "sha256": py::sha256(&body), "chars": py::chars(&body)}));
        combined.push_str(&format!("\n## {name}\n{body}"));
    }
    json!({
        "files": files, "content": py::cut(&combined, 40_000), "sha256": py::sha256(&combined),
        "id": "procurement_manager_playbook", "title": "Procurement Manager Evidence And Review Playbook",
        "grounding_rule": "Use retrieved guidance as a checklist; facts must come from user documents or cited public sources.",
    })
}

fn split_words(s: &str) -> Vec<&str> {
    s.split(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
        .filter(|w| !w.is_empty())
        .collect()
}

static TERM_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"[a-zA-Z0-9][a-zA-Z0-9_-]+"));

/// `retrieve_local_context`: lexical word windows with source references.
pub fn retrieve_local_context(query: &str, knowledge: &Value, documents: &[Value], max_chars: usize) -> Value {
    let mut terms: Vec<String> = TERM_RE
        .find_iter(query)
        .map(|m| m.as_str().to_lowercase())
        .filter(|t| py::chars(t) > 2)
        .collect();
    terms.sort();
    terms.dedup();
    let mut corpus = vec![(json!("knowledge/"), py::text_or_empty(&knowledge["content"]), knowledge["title"].clone())];
    for item in documents {
        corpus.push((item["source_ref"].clone(), py::text_or_empty(&item["text"]), item["name"].clone()));
    }
    let mut chunks: Vec<(i64, String, Value)> = vec![];
    for (source_ref, body, title) in corpus {
        let words = split_words(&body);
        let windows: Vec<String> = if words.is_empty() {
            vec![String::new()]
        } else {
            words.chunks(1200).map(|w| w.join(" ")).collect()
        };
        for (index, chunk) in windows.into_iter().enumerate() {
            let lowered = chunk.to_lowercase();
            let score = terms.iter().filter(|t| lowered.contains(t.as_str())).count() as i64;
            if score > 0 || terms.is_empty() {
                chunks.push((
                    -score,
                    text(&source_ref),
                    json!({"source_ref": source_ref, "title": title, "chunk_index": index,
                           "score": score, "text": chunk}),
                ));
            }
        }
    }
    chunks.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let selected: Vec<Value> = chunks.into_iter().take(6).map(|c| c.2).collect();
    let context = selected
        .iter()
        .map(|c| format!("[{}] {}", text(&c["source_ref"]), py::text_or_empty(&c["text"])))
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "context": py::cut(&context, max_chars),
        "citations": selected.iter().filter(|c| truthy(&c["source_ref"])).map(|c| c["source_ref"].clone()).collect::<Vec<_>>(),
        "chunks": selected,
        "backend": "local_lexical_rag",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(inputs: Value, documents: &[Value]) -> (Obj, Value) {
        resolve_request_from_documents(inputs.as_object().unwrap(), documents)
    }

    fn file(name: &str, text: &str) -> Value {
        let suffix = suffix(Path::new(name));
        json!({"name": name, "suffix": suffix, "text": text, "source_ref": format!("local:{name}")})
    }

    #[test]
    fn parses_the_labeled_request() {
        let request = file("purchase_request.txt",
            "What I want to buy: A local AI workstation\nBudget: $5,000\nConstraints:\n- Minimum GPU VRAM: 16 GB\n- Minimum storage: 512 GB\n- Local pickup required: yes\n- quiet\nPriorities:\n- total cost\n");
        let (inputs, _) = resolve(json!({"purchase_type": "", "budget": null}), &[request]);
        assert_eq!(inputs["item_description"], "A local AI workstation");
        assert_eq!(inputs["budget"], 5000.0);
        assert_eq!(inputs["purchase_type"], "computer");
        assert_eq!(inputs["constraints"],
            json!({"min_gpu_vram_gb": 16.0, "min_storage_tb": 0.512, "local_pickup_required": true, "must_have_4": "quiet"}));
        assert_eq!(inputs["priorities"], json!(["total cost"]));
    }

    #[test]
    fn plain_words_become_checks_and_are_reported() {
        let (inputs, request) = resolve(json!({
            "item_description": "Buy 12 laptops with at least 16 GB RAM and a good screen, under $1,500 each, delivered by January 31, 2027"}), &[]);
        assert_eq!((&inputs["quantity"], &inputs["budget"], &inputs["needed_by"]), (&json!(12.0), &json!(18000.0), &json!("2027-01-31")));
        assert_eq!(inputs["constraints"], json!({"min_system_ram_gb": 16.0}));
        assert_eq!(request["inferred_fields"], json!(["quantity", "budget", "needed_by", "constraints"]));
        assert!(text(&request["notes"][0]).contains("multiplied by 12 units"));
        for words in ["12 laptops with at least 16 GB RAM and 512 GB storage, under $18,000", "12 laptops with 16 GB RAM, a good screen, and 512 GB SSD"] {
            let (inputs, _) = resolve(json!({"item_description": words}), &[]);
            assert_eq!(inputs["constraints"], json!({"min_system_ram_gb": 16.0, "min_storage_tb": 0.512}), "{words}");
        }
        assert_eq!(unjoined("Quill Ofﬁce"), "Quill Office");
        let (inputs, request) = resolve(json!({"item_description": "24 inch monitors", "budget": "$40/month", "needed_by": "soon"}), &[]);
        assert!(!inputs.contains_key("quantity") && inputs["budget"].is_null() && !inputs.contains_key("needed_by"));
        assert_eq!(list(&request["notes"]).len(), 2);
    }

    #[test]
    fn requirements_may_be_a_sentence_a_list_or_lines() {
        let wanted = json!({"min_gpu_vram_gb": 24.0, "min_system_ram_gb": 64.0, "min_warranty_years": 3.0});
        for given in [
            json!("24 GB GPU memory, 64 GB system RAM, 36 months warranty."),
            json!("- 24 GB GPU memory\n- 64 GB system RAM\n- Warranty: 3 years"),
            json!(["24 GB GPU memory", "64 GB system RAM", "warranty at least 3 years"]),
        ] {
            assert_eq!(Value::Object(normalize_constraints(&given)), wanted, "{given}");
            assert_eq!(normalize_constraints(&wanted), py::dict(&wanted));
        }
        assert_eq!(as_list(&json!("low noise, low power\nfast delivery")), [json!("low noise, low power"), json!("fast delivery")]);
    }

    #[test]
    fn a_quote_or_loose_note_never_replaces_the_typed_request() {
        let quote = file("fabrikam.txt", "Supplier: Fabrikam\nItem description: Desk\nPrice: 400\n");
        let note = file("notes.txt", "Call them back on Monday.");
        let (inputs, request) = resolve(json!({"item_description": "10 standing desks"}), &[quote, note]);
        assert_eq!((&inputs["item_description"], &inputs["quantity"]), (&json!("10 standing desks"), &json!(10.0)));
        assert!(request["source_ref"].is_null());
        assert_eq!(inputs["purchase_type"], "custom");
    }

    #[test]
    fn categories_match_whole_words() {
        for (words, kind) in [("Warehouse scanners", "custom"), ("Home office chairs", "custom"), ("Card readers", "custom"),
                              ("A delivery truck", "car"), ("Five GPU workstations", "computer"), ("A house in Salem", "property")] {
            assert_eq!(infer_purchase_type(words), kind, "{words}");
        }
    }

    #[test]
    fn rejects_private_and_credentialed_links() {
        assert_eq!(public_research_url("https://Example.com/a?x=1#f"), "https://Example.com/a?x=1");
        assert_eq!(public_research_url("https://example.com"), "https://example.com/");
        for bad in ["http://localhost/x", "http://10.0.0.1/", "https://u:p@example.com/", "https://e.com/?token=1"] {
            assert_eq!(public_research_url(bad), "", "{bad}");
        }
    }
}
