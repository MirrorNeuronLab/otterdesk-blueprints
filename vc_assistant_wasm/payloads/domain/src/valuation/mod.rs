//! Seven independent, evidence-gated scoring methods.
mod berkus;
mod comparables;
mod cost_to_duplicate;
mod first_chicago;
mod risk_factor;
mod scorecard;
mod venture_capital;
pub use {
    berkus::berkus, comparables::comparables, cost_to_duplicate::cost_to_duplicate,
    first_chicago::first_chicago, risk_factor::risk_factor, scorecard::scorecard,
    venture_capital::venture_capital,
};

use serde_json::{Value, json};
pub type ScoreResult = Result<Value, String>;
pub struct Facts<'a>(&'a Value);

pub fn evaluate(
    input: &str,
    calculate: impl FnOnce(&Facts) -> ScoreResult,
) -> Result<String, String> {
    let document: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let facts = document
        .get("facts")
        .filter(|f| f.is_object())
        .ok_or("missing company facts")?;
    calculate(&Facts(facts)).map(|v| v.to_string())
}
impl<'a> Facts<'a> {
    pub fn value(&self, table: &str, key: &str) -> Result<&'a Value, String> {
        self.0
            .get(table)
            .and_then(|v| v.get(key))
            .ok_or_else(|| format!("missing {table}.{key}"))
    }
    fn list(&self, table: &str, key: &str) -> Result<&'a [Value], String> {
        self.value(table, key)?
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| format!("expected {table}.{key} entries"))
    }
    fn score(&self, category: &str) -> Result<f64, String> {
        self.value(&format!("{category}_facts"), "score")?
            .as_f64()
            .ok_or_else(|| format!("invalid {category} score"))
    }
    fn sources(&self, public: Option<&str>) -> Result<Vec<Value>, String> {
        let mut refs = self.list("team_facts", "evidence_refs")?.to_vec();
        if let Some(table) = public {
            refs.extend(
                self.list(table, "public_source_refs")?
                    .iter()
                    .take(5)
                    .cloned(),
            );
        }
        Ok(refs)
    }
}
fn status(present: bool) -> &'static str {
    if present {
        "scored"
    } else {
        "insufficient_evidence"
    }
}
fn gap(present: bool, reason: &str) -> Value {
    if present { json!([]) } else { json!([reason]) }
}
