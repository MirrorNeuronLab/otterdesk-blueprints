use super::*;

pub fn cost_to_duplicate(f: &Facts, evidence_status: &str) -> ScoreResult {
    let present = evidence_status == "scored";
    Ok(
        json!({"method_id":"cost_to_duplicate_method","memory_hook":"What would it cost to rebuild?","status":evidence_status,
        "score":if present {f.value("ip_asset_facts","score")?} else {&Value::Null},
        "inputs_used":["ip_asset_score","product_score","asset_keywords"],
        "formula_or_weighting":"asset keyword evidence score across built, patent, R&D, dataset, hardware, model, and infrastructure terms",
        "assumptions":["Cost-to-duplicate is a floor proxy and misses upside."],"source_refs":f.sources(None)?,
        "warnings":gap(present,"No rebuild-cost asset evidence found."),"details":{"evidence_terms":f.list("ip_asset_facts","keywords")?}}),
    )
}
