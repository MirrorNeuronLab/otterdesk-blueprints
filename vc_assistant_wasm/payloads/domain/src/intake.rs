use super::{commit, existing, mirror_neuron::sdk::source_files};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, SecondsFormat, Utc};
use mn_sdk_worker::Invocation;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub type Phase = (Value, Value, Vec<(String, Value)>);

fn names(root: &Path) -> Result<Vec<PathBuf>> {
    fn visit(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name
                .to_str()
                .context("document name is not UTF-8")?
                .starts_with('.')
            {
                continue;
            }
            let kind = entry.file_type()?;
            ensure!(!kind.is_symlink(), "staged documents may not contain links");
            if kind.is_dir() {
                visit(&entry.path(), files)?;
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, &mut files)?;
    files.sort();
    Ok(files)
}

fn truth(v: &Value) -> bool {
    v == true
        || v.as_i64() == Some(1)
        || v.as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

pub fn watch(inv: &Invocation, job: &Path) -> Result<Phase> {
    let input = inv.step_input();
    let admitted = [
        "document_folder",
        "input_folder",
        "output_folder",
        "monitoring",
        "force_reprocess",
        "grouping",
        "field_profile",
        "public_dataset",
        "supervisor_instructions",
    ];
    let mut values = serde_json::Map::new();
    for name in admitted {
        if let Some(value) = input
            .get(name)
            .filter(|v| !v.is_null())
            .or_else(|| inv.config.get(format!("default_{name}")))
        {
            values.insert(name.to_owned(), value.clone());
        }
    }
    let folder = values
        .get("document_folder")
        .or_else(|| values.get("input_folder"))
        .and_then(Value::as_str)
        .context("missing document folder")?
        .to_owned();
    values.insert("document_folder".into(), folder.clone().into());
    values.insert("input_folder".into(), folder.clone().into());
    let values = Value::Object(values);
    let root = job.join("inputs");
    let base = inv.config["payload_path"]
        .as_str()
        .context("missing staged document mapping")?;
    let extensions = inv.config["allowed_extensions"]
        .as_array()
        .context("missing document filters")?;
    let mut files = Vec::new();
    for path in names(&root)? {
        let relative = path
            .strip_prefix(&root)?
            .to_str()
            .context("invalid staged document name")?;
        let suffix = path
            .extension()
            .and_then(|v| v.to_str())
            .map(|s| format!(".{}", s.to_lowercase()))
            .unwrap_or_default();
        if !extensions.iter().any(|v| v == &suffix || v == "*") {
            continue;
        }
        let mut data = fs::File::open(&path)?;
        let len = data.metadata()?.len();
        ensure!(
            len <= 64 << 20,
            "document exceeds the conversion skill's 64 MiB input limit"
        );
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let n = data.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            digest.update(&buffer[..n]);
        }
        let digest = format!("{:x}", digest.finalize());
        let request =
            json!({"relative_path":relative,"payload_path":base,"size_bytes":len,"sha256":digest});
        let response: Value = serde_json::from_str(
            &source_files::capture_input(&request.to_string()).map_err(anyhow::Error::msg)?,
        )?;
        let content = &response["content"];
        let file = &response["file"];
        ensure!(
            content["sha256"] == digest
                && content["size_bytes"] == len
                && content["version"] == "mn.committed_bytes/v1"
                && file["kind"] == "block_file"
                && file["version"] == "mn.committed_json/v1",
            "invalid captured document"
        );
        files.push(json!({"path":format!("{folder}/{relative}"),"relative_path":relative,"suffix":suffix,"size_bytes":len,
            "sha256":digest,"artifact":file,"content_ref":content}));
    }
    let force = [
        &values["force_reprocess"],
        &values["force_refresh"],
        &values["cache_policy"]["force_reprocess"],
        &inv.config["force_reprocess"],
    ]
    .into_iter()
    .any(truth);
    let start_path = "vc/intake/started.json";
    let identity = json!({"files":files.iter().map(|f|json!([f["relative_path"],f["sha256"]])).collect::<Vec<_>>(),"inputs":values,"force_reprocess":force});
    let started = match existing(start_path)? {
        Some(value) => {
            ensure!(
                value["identity"] == identity,
                "source changed during intake replay"
            );
            value["started_at"].clone()
        }
        None => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
            let stamp = DateTime::<Utc>::from_timestamp(now.as_secs() as i64, now.subsec_nanos())
                .context("invalid run clock")?
                .to_rfc3339_opts(SecondsFormat::Millis, true);
            match commit(
                start_path,
                "intake_receipt",
                &json!({"started_at":stamp,"identity":identity}),
            ) {
                Ok(_) => stamp.into(),
                Err(e) => {
                    let winner = existing(start_path)?.context(e)?;
                    ensure!(
                        winner["identity"] == identity,
                        "concurrent intake disagrees"
                    );
                    winner["started_at"].clone()
                }
            }
        }
    };
    commit("inputs.json", "block_inputs", &values)?;
    let state = json!({"inputs":values,"started_at":started,"files":files,"force_reprocess":force});
    Ok((
        state,
        json!({"document_file_count":files.len(),"document_folder":folder}),
        vec![("document_files.json".into(), files.into())],
    ))
}

fn title(value: &str) -> String {
    let mut start = true;
    let mut result = String::new();
    for ch in value.chars() {
        if ch.is_alphabetic() {
            if start {
                result.extend(ch.to_uppercase());
            } else {
                result.extend(ch.to_lowercase());
            }
            start = false;
        } else {
            result.push(if ch == '-' || ch == '_' { ' ' } else { ch });
            start = true;
        }
    }
    result
}
fn slug(value: &str) -> String {
    let lower = value.to_lowercase();
    let s = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "item".into() } else { s }
}
pub fn group(mut state: Value) -> Result<Phase> {
    let files = state["files"]
        .as_array()
        .context("missing captured file inventory")?;
    let count = files.len();
    let mut groups = BTreeMap::<String, Vec<Value>>::new();
    for item in files {
        let relative = item["relative_path"]
            .as_str()
            .context("invalid document name")?;
        let company = relative
            .split_once('/')
            .map(|(head, _)| head)
            .or_else(|| Path::new(relative).file_stem().and_then(|s| s.to_str()))
            .context("missing company name")?;
        groups
            .entry(title(company))
            .or_default()
            .push(item["path"].clone());
    }
    let mut packets: Vec<_> = groups
        .into_iter()
        .map(|(company, sources)| {
            json!({"company_name":company,"company_slug":slug(&company),
        "document_count":sources.len(),"source_refs":sources})
        })
        .collect();
    packets.sort_by_key(|p| {
        p["company_name"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
    });
    let n = packets.len();
    state["packets"] = json!(packets);
    Ok((
        state,
        json!({"company_count":n,"document_file_count":count}),
        vec![("company_packet_groups.json".into(), packets.into())],
    ))
}
