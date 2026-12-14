use super::*;
use sha2::{Digest, Sha256};

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn digest(v: &Value) -> String {
    hash(v.to_string().as_bytes())
}
pub fn commit(path: &str, kind: &str, value: &Value) -> Result<Value> {
    wit::commit_json(path, kind, value, artifacts::commit_json)
}
pub fn read(r: &Value, kind: &str, path: Option<&str>) -> Result<Value> {
    wit::read_json(r, kind, path, artifacts::read)
}
pub fn optional(path: &str) -> Result<Option<Value>> {
    match artifacts::read(path, None) {
        Ok(s) => Ok(Some(serde_json::from_str(&s)?)),
        Err(s) if s == "artifact_missing" => Ok(None),
        Err(s) => Err(anyhow::Error::msg(s)),
    }
}
pub fn packet(value: &Value) -> Result<Value> {
    let r = wit::import_result(value, artifacts::import_block)?;
    read(&r, "block_result", None)
}
pub fn checkpoint(r: &Value, role: &str) -> Result<Value> {
    let state = read(
        r,
        "block_checkpoint",
        Some(&format!("vc/intake/{role}.json")),
    )?;
    ensure!(state["stage"] == role, "upstream VC role mismatch");
    Ok(state)
}
#[cfg(any(feature = "documents", feature = "research", feature = "reports"))]
pub fn snapshot(v: &Value, role: &str) -> Result<Value> {
    checkpoint(&packet(v)?["state"], role)
}
#[cfg(any(
    feature = "documents",
    feature = "research",
    feature = "reconciliation",
    feature = "scoring"
))]
pub fn view(path: &str, v: &Value) -> Result<Value> {
    commit(&format!("workflow_state/{path}"), "workflow_state", v)
}
#[cfg(feature = "reports")]
pub fn write_text(path: &str, kind: &str, contents: &str) -> Result<Value> {
    let r = decode(artifacts::commit(path, kind, contents))?;
    ensure!(
        r["path"] == path && r["sha256"] == hash(contents.as_bytes()),
        "published file digest changed"
    );
    Ok(r)
}
#[cfg(any(feature = "reconciliation", feature = "scoring"))]
pub fn branches(upstream: &Value, roles: &[String]) -> Result<Vec<(String, Value, Value)>> {
    let inputs = upstream
        .as_object()
        .context("missing parallel VC branches")?;
    ensure!(inputs.len() == roles.len(), "incorrect parallel coverage");
    roles
        .iter()
        .map(|role| {
            let result = inputs
                .get(role)
                .and_then(|v| v.get("result"))
                .context("missing branch")?;
            let r = packet(result)?["state"].clone();
            let state = checkpoint(&r, role)?;
            ensure!(
                state["branch"]["role"] == role.as_str(),
                "mismatched branch owner"
            );
            Ok((role.clone(), r, state))
        })
        .collect()
}

#[cfg(any(feature = "reconciliation", feature = "scoring"))]
pub fn merge_reviews(state: &mut Value, branch: &Value, role: &str) {
    if let Some(f) = branch["actor_findings"].get(role) {
        state["actor_findings"][role] = f.clone();
    }
    if let Some(o) = branch["observations"].get(role) {
        state["observations"][role] = o.clone();
    }
    if let Some(witness) = branch["memory_witnesses"].get(role) {
        state["memory_witnesses"][role] = witness.clone();
    }
}
