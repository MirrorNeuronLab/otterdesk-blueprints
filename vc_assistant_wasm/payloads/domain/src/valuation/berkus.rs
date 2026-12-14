use super::*;

pub fn berkus(f: &Facts) -> ScoreResult {
    let categories = [
        ("sound_idea", "market"),
        ("prototype", "product"),
        ("quality_management_team", "team"),
        ("strategic_relationships", "relationship"),
        ("product_rollout_or_sales", "traction"),
    ];
    let mut buckets = json!({});
    let mut total = 0.;
    let mut present = false;
    for (name, category) in categories {
        let value = f.score(category)?;
        buckets[name] = f.value(&format!("{category}_facts"), "score")?.clone();
        total += value;
        present |= value != 0.;
    }
    Ok(
        json!({"method_id":"berkus_method","memory_hook":"5 buckets","status":status(present),
        "score":present.then_some(total/5.),"inputs_used":categories.map(|(name,_)|name),
        "formula_or_weighting":"average(sound_idea, prototype, team, strategic_relationships, rollout_or_sales)",
        "assumptions":["Bucket scores are 0-100 evidence-strength indicators, not a valuation."],
        "source_refs":f.sources(Some("market_facts"))?,"details":{"buckets":buckets}}),
    )
}
