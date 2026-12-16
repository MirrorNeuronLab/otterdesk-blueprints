//! Case intake: capture every admitted file, read email archives through the
//! email-archive skill, convert other documents, and ingest the text into the
//! job's Membrane memory. Matter exclusions are recorded, never ingested.
use crate::mirror_neuron::{
    sdk::source_files,
    skills::{docs_to_markdown, email_archive, verification_checks},
};
use crate::{graph, memory, store};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

pub const INVENTORY: &str = "case/source_inventory.json";
const TEXT: &[&str] = &["txt", "md", "csv", "json", "log"];
const EMAIL: &[&str] = &["eml", "mbox"];

pub struct Limits {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

impl Limits {
    pub fn from(config: &Value) -> Limits {
        let n = |k: &str, d: u64| config["investigation"][k].as_u64().unwrap_or(d);
        Limits {
            max_files: n("max_files", 5000) as usize,
            max_file_bytes: n("max_file_bytes", 32 << 20),
            max_total_bytes: n("max_total_bytes", 256 << 20),
        }
    }
}

/// Files under `root`, as sorted slash-separated relative paths.
fn walk(root: &Path, prefix: &str, out: &mut Vec<String>) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(root)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().into_string().map_err(|_| anyhow::anyhow!("non-UTF-8 file name"))?;
        if name.starts_with('.') {
            continue;
        }
        let relative = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), &relative, out)?;
        } else if kind.is_file() {
            out.push(relative);
        }
    }
    Ok(())
}

/// The matter file: an object with optional parties, issues and exclusions.
pub fn matter(inputs: &Path) -> Result<Value> {
    let path = inputs.join("matter.json");
    if !path.is_file() {
        return Ok(json!({}));
    }
    let bytes = fs::read(&path)?;
    ensure!(bytes.len() <= 256 * 1024, "the matter file is larger than 256 KiB");
    let text = std::str::from_utf8(&bytes).context("the matter file is not UTF-8")?;
    let checked = verification_checks::strict_json(text)
        .map_err(anyhow::Error::msg)
        .context("the matter file must contain unambiguous JSON")?;
    let value: Value = serde_json::from_str(&checked)?;
    ensure!(value.is_object(), "the matter file must be a JSON object");
    Ok(value)
}

fn excluded(matter: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for row in matter["exclusions"].as_array().into_iter().flatten() {
        if let Some(id) = row["source_id"].as_str() {
            out.insert(id.to_owned(), row.clone());
        }
    }
    out
}

fn extension(path: &str) -> String {
    Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn capture(payload_path: &str, relative: &str, bytes: &[u8]) -> Result<Value> {
    let digest = store::sha256(bytes);
    let captured = store::call(
        source_files::capture_input,
        &json!({"relative_path": relative, "payload_path": payload_path,
                "size_bytes": bytes.len(), "sha256": digest}),
    )?;
    let content = captured["content"].clone();
    ensure!(
        content["sha256"] == digest.as_str() && content["size_bytes"] == bytes.len(),
        "the captured file differs from the staged file"
    );
    Ok(content)
}

/// One Membrane document per message of an archive, or per converted file.
fn documents(source_id: &str, relative: &str, bytes: &[u8], content: &Value) -> Result<(Vec<Value>, String)> {
    let suffix = extension(relative);
    let uri = content["path"].as_str().unwrap_or(relative).to_owned();
    let digest = store::sha256(bytes);
    let base = |source: String, text: String, raw_sha: Option<&str>, fields: Value, title: &str| {
        json!({"source": source, "text": text, "raw_uri": uri, "raw_sha256": raw_sha,
               "title": title, "tags": ["case"], "fields": fields})
    };
    if EMAIL.contains(&suffix.as_str()) {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let page = store::call(
                email_archive::read_messages,
                &json!({"suffix": format!(".{suffix}"), "content_ref": content, "offset": offset, "limit": 200}),
            )?;
            let total = page["total"].as_u64().unwrap_or(0);
            for message in page["messages"].as_array().into_iter().flatten() {
                let position = message["position"].as_u64().context("message position")?;
                let headers = &message["headers"];
                let source = if suffix == "eml" { source_id.to_owned() } else { format!("{source_id}#{position}") };
                // The skill reports envelope and thread headers in lower snake case.
                let subject = headers["subject"].as_str().unwrap_or("");
                let mut fields = json!({"source_id": source, "media_type": "message/rfc822"});
                for key in ["from", "to", "cc", "date", "subject", "message_id", "in_reply_to"] {
                    if let Some(v) = headers[key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
                        fields[key] = v.into();
                    }
                }
                let text = message["text"].as_str().context("message text")?.to_owned();
                let raw = if suffix == "eml" { Some(digest.as_str()) } else { None };
                let mut document = base(source, text, raw, fields, subject);
                // A dated message is ordered in memory and joins the chronology.
                if let Some(ms) = headers["date"].as_str().and_then(graph::time_ms) {
                    document["time_ms"] = ms.into();
                }
                out.push(document);
            }
            match page["next_offset"].as_u64() {
                Some(next) if next > offset => offset = next,
                _ => {
                    ensure!(out.len() as u64 == total || total == 0, "the archive was not read completely");
                    break;
                }
            }
        }
        return Ok((out, "email_archive".into()));
    }
    let title = Path::new(relative).file_name().and_then(|n| n.to_str()).unwrap_or(relative);
    let fields = json!({"source_id": source_id, "media_type": suffix});
    if TEXT.contains(&suffix.as_str()) {
        let text = String::from_utf8(bytes.to_vec()).with_context(|| format!("{relative} is not UTF-8 text"))?;
        return Ok((vec![base(source_id.to_owned(), text, Some(&digest), fields, title)], "text".into()));
    }
    let converted = store::call(docs_to_markdown::convert, &json!({"suffix": format!(".{suffix}"), "content_ref": content}))?;
    ensure!(converted["original_sha256"] == digest.as_str(), "the converted document differs from the staged file");
    let markdown = converted["markdown"].as_str().unwrap_or("").to_owned();
    let method = converted["extraction_method"].as_str().unwrap_or("docs_to_markdown").to_owned();
    Ok((vec![base(source_id.to_owned(), markdown, Some(&digest), fields, title)], method))
}

/// Capture, read and ingest the case folder; commit the source inventory.
pub fn prepare(config: &Value, inputs: &Path) -> Result<Value> {
    let limits = Limits::from(config);
    let payload_path = config["payload_path"].as_str().context("missing payload_path")?;
    let matter = matter(inputs)?;
    let exclusions = excluded(&matter);
    let mut files = Vec::new();
    let case = inputs.join("case");
    if case.is_dir() {
        walk(&case, "", &mut files)?;
    }
    if files.is_empty() {
        bail!("the case folder has no files to review");
    }
    ensure!(files.len() <= limits.max_files, "the case folder has more than {} files", limits.max_files);
    let (mut total, mut sources, mut warnings) = (0u64, Vec::new(), Vec::new());
    for (n, name) in files.iter().enumerate() {
        let relative = format!("case/{name}");
        let source_id = format!("case:{name}");
        let path = case.join(name);
        let size = fs::metadata(&path)?.len();
        let mut row = json!({"source_id": source_id, "relative_path": relative, "size_bytes": size});
        if let Some(exclusion) = exclusions.get(&source_id) {
            row["status"] = "excluded".into();
            row["exclusion"] = exclusion.clone();
            sources.push(row);
            continue;
        }
        total += size;
        if size > limits.max_file_bytes || total > limits.max_total_bytes {
            row["status"] = "skipped_size_limit".into();
            warnings.push(json!({"source_id": source_id, "warning": "over the configured size limit"}));
            sources.push(row);
            continue;
        }
        store::beacon(n as u64 + 1, &format!("Reading {name}"));
        let bytes = fs::read(&path)?;
        let content = capture(payload_path, name, &bytes)?;
        let read = documents(&source_id, name, &bytes, &content);
        let (docs, method) = match read {
            Ok(found) => found,
            Err(e) => {
                row["status"] = "unreadable".into();
                warnings.push(json!({"source_id": source_id, "warning": format!("{e:#}")}));
                sources.push(row);
                continue;
            }
        };
        let receipts = memory::ingest(&docs)?;
        ensure!(receipts.len() == docs.len(), "Membrane returned a receipt per document");
        row["status"] = "ingested".into();
        row["sha256"] = store::sha256(&bytes).into();
        row["method"] = method.into();
        row["content"] = content;
        row["documents"] = docs
            .iter()
            .zip(&receipts)
            .map(|(d, r)| json!({"source": d["source"], "title": d["title"], "fields": d["fields"],
                "text_sha256": r["text_sha256"], "items": r["items"].as_array().map(|items|
                    items.iter().map(|i| i["id"].clone()).collect::<Vec<_>>()).unwrap_or_default()}))
            .collect();
        sources.push(row);
    }
    let ingested = sources.iter().filter(|s| s["status"] == "ingested").count();
    ensure!(ingested > 0, "no case file could be read");
    let inventory = json!({"schema_version": "mn.litigation.sources.v1", "matter": matter,
        "sources": sources, "warnings": warnings, "membrane": memory::status()?});
    let reference = store::commit(INVENTORY, "json", &inventory)?;
    Ok(json!({"inventory": reference, "source_count": files.len(), "ingested_count": ingested,
        "excluded_count": exclusions.len(), "warning_count": warnings.len()}))
}
