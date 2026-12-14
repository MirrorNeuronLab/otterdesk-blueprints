//! Purchase-input normalization, the plain-text request contract, research leads,
//! local documents and the bundled playbook (port of `domain/inputs.py` and `knowledge.py`).
use crate::mirror_neuron::{sdk::source_files, skills::docs_to_markdown};
use crate::py::{self, Obj, clean, list, text, truthy};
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
pub const SUPPORTED_SUFFIXES: [&str; 12] = [
    ".pdf", ".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".webp", ".txt", ".md", ".json", ".csv",
];
pub const TEXT_SUFFIXES: [&str; 4] = [".txt", ".md", ".json", ".csv"];
pub const DEFAULT_OUTPUT_FOLDER: &str = "~/Downloads/procurement-manager-wasm";
const MAX_FILES: usize = 500;
const MAX_CHARS_PER_FILE: usize = 20_000;

/// Contract input names (`contracts.json` `inputs`), in declaration order.

fn get<'a>(o: &'a Obj, key: &str) -> &'a Value {
    o.get(key).unwrap_or(&Value::Null)
}

pub fn as_list(value: &Value) -> Vec<Value> {
    match value {
        Value::Null => vec![],
        Value::String(s) => s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(Value::from).collect(),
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
    let purchase_type = if truthy(raw) { text(raw) } else { "custom".into() }.trim().to_lowercase();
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
    let item = py::or(get(&payload, "item_description"), get(&payload, "query")).clone();
    payload.insert("item_description".into(), clean(&item).into());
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
    let constraints = get(&payload, "constraints");
    let constraints = if constraints.is_object() { constraints.clone() } else { json!({}) };
    payload.insert("constraints".into(), constraints);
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

const REQUEST_FIELDS: [(&str, &str); 12] = [
    ("what i want to buy", "item_description"), ("purchase goal", "item_description"),
    ("item description", "item_description"), ("item or trip", "item_description"),
    ("purchase type", "purchase_type"), ("category", "purchase_type"), ("budget", "budget"),
    ("price ceiling", "budget"), ("location", "location"), ("route", "route"),
    ("travel dates", "travel_dates"), ("purchase timing", "travel_dates"),
];
const PRIORITY_SECTIONS: [&str; 3] = ["priorities", "preferences", "ranking priorities"];
const CONSTRAINT_SECTIONS: [&str; 4] = ["constraints", "hard constraints", "must haves", "must-have requirements"];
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
static LABEL_CHARS: LazyLock<Regex> = LazyLock::new(|| regex(r"[^a-z0-9]+"));

pub fn normalize_label(value: &str) -> String {
    LABEL_CHARS.replace_all(&value.to_lowercase(), " ").trim().to_string()
}

/// `^([^:]{1,80}):\s*(.*)$` on one line.
fn split_label(line: &str) -> Option<(&str, &str)> {
    let (label, rest) = line.split_once(':')?;
    let n = py::chars(label);
    ((1..=80).contains(&n)).then(|| (label, rest.trim_start()))
}

fn parse_field(field: &str, value: &str) -> Value {
    match field {
        "budget" => {
            if EMPTY_VALUES.contains(&value.trim().to_lowercase().as_str()) {
                return Value::Null;
            }
            let numeric: String = value.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
            match numeric.parse::<f64>() {
                Ok(x) if !numeric.is_empty() => py::float(x),
                _ => value.trim().into(),
            }
        }
        "purchase_type" => value.trim().to_lowercase().replace(' ', "_").into(),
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
    if ["min_gpu_vram_gb", "min_system_ram_gb", "min_storage_tb", "min_warranty_years", "max_lead_time_business_days"]
        .contains(&key)
    {
        return match NUMBER_RE.find(value) {
            Some(m) => py::float(m.as_str().parse().expect("numeric match")),
            None => coerce_scalar(value),
        };
    }
    coerce_scalar(value)
}

fn add_constraint(constraints: &mut Obj, value: &str) {
    let value = value.trim();
    let split = value.find([':', '=']).and_then(|at| {
        let (key, rest) = (&value[..at], &value[at + 1..]);
        ((1..=80).contains(&py::chars(key)) && !rest.is_empty()).then(|| (key, rest.trim()))
    });
    match split {
        None => {
            let key = format!("must_have_{}", constraints.len() + 1);
            constraints.insert(key, value.into());
        }
        Some((raw_key, raw_value)) => {
            let normalized = normalize_label(raw_key);
            let key = CONSTRAINT_KEYS
                .iter()
                .find(|(alias, _)| *alias == normalized)
                .map(|(_, key)| key.to_string())
                .unwrap_or_else(|| normalized.replace(' ', "_"));
            let coerced = coerce_constraint(&key, raw_value);
            constraints.insert(key, coerced);
        }
    }
}

fn infer_purchase_type(description: &str) -> &'static str {
    let lowered = description.to_lowercase();
    let any = |terms: &[&str]| terms.iter().any(|t| lowered.contains(t));
    if any(&["flight", "airline", "airfare", "plane ticket"]) {
        "airline_ticket"
    } else if any(&["rental property", "rent an apartment", "lease a home"]) {
        "rental_property"
    } else if any(&["house", "home", "condo", "property", "real estate"]) {
        "property"
    } else if any(&["car", "vehicle", "truck", "suv", "automobile"]) {
        "car"
    } else if any(&["computer", "workstation", "desktop", "gpu", "graphics card"]) {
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
                    add_constraint(&mut constraints, value);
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
            add_constraint(&mut constraints, cleaned);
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
    if truthy(get(&parsed, "item_description")) && !truthy(get(&parsed, "purchase_type")) {
        let inferred = infer_purchase_type(&text(&parsed["item_description"]));
        parsed.insert("purchase_type".into(), inferred.into());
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

fn select_request_document(documents: &[Value]) -> Option<&Value> {
    let texts: Vec<&Value> = documents
        .iter()
        .filter(|d| {
            let suffix = py::text_or_empty(&d["suffix"]).to_lowercase();
            (suffix == ".txt" || suffix == ".md")
                && py::text_or_empty(&d["name"]).to_lowercase() != "readme.md"
                && !py::text_or_empty(&d["text"]).trim().is_empty()
        })
        .collect();
    if let Some(found) = texts.iter().find(|d| {
        let name = py::text_or_empty(&d["name"]).to_lowercase();
        name == "purchase_request.txt" || name == "purchase_request.md"
    }) {
        return Some(found);
    }
    if let Some(found) = texts.iter().find(|d| LABEL_RE.is_match(&py::text_or_empty(&d["text"]))) {
        return Some(found);
    }
    (texts.len() == 1).then(|| texts[0])
}

/// Treat a plain-text purchase request as the primary request contract.
pub fn resolve_request_from_documents(inputs: &Obj, documents: &[Value]) -> (Obj, Value) {
    let mut normalized = normalize_inputs(&Value::Object(inputs.clone()));
    let request = select_request_document(documents);
    let parsed = request
        .map(|d| parse_plain_text_purchase_request(&py::text_or_empty(&d["text"])))
        .unwrap_or_default();
    let links = extract_public_research_links(documents);
    if !parsed.is_empty() {
        let mut merged = normalized.clone();
        for key in [
            "purchase_type", "item_description", "budget", "location", "route", "travel_dates", "priorities",
            "constraints",
        ] {
            if let Some(value) = parsed.get(key) {
                merged.insert(key.into(), value.clone());
            }
        }
        normalized = normalize_inputs(&Value::Object(merged));
    }
    let mut fields: Vec<&String> = parsed.keys().collect();
    fields.sort();
    let pick = |key: &str| request.map(|d| d[key].clone()).unwrap_or(Value::Null);
    (
        normalized,
        json!({"source_ref": pick("source_ref"), "source_name": pick("name"),
               "parsed_fields": fields, "research_links": links}),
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
        py::text_or_empty(&converted["markdown"]),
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

    #[test]
    fn parses_the_labeled_request() {
        let parsed = parse_plain_text_purchase_request(
            "What I want to buy: A local AI workstation\nBudget: $5,000\nConstraints:\n- Minimum GPU VRAM: 16 GB\n- Local pickup required: yes\n- quiet\nPriorities:\n- total cost\n",
        );
        assert_eq!(parsed["item_description"], "A local AI workstation");
        assert_eq!(parsed["budget"], 5000.0);
        assert_eq!(parsed["purchase_type"], "computer");
        assert_eq!(parsed["constraints"]["min_gpu_vram_gb"], 16.0);
        assert_eq!(parsed["constraints"]["local_pickup_required"], true);
        assert_eq!(parsed["constraints"]["must_have_3"], "quiet");
        assert_eq!(parsed["priorities"], json!(["total cost"]));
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
