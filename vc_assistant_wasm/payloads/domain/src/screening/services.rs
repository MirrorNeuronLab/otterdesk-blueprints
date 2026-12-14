use anyhow::Result;
use serde_json::Value;
pub type Call = fn(&str) -> std::result::Result<String, String>;

pub fn call(f: Call, args: &Value) -> Result<Value> {
    decode(f(&args.to_string()))
}
pub fn decode(response: std::result::Result<String, String>) -> Result<Value> {
    Ok(serde_json::from_str(
        &response.map_err(anyhow::Error::msg)?,
    )?)
}
pub fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
