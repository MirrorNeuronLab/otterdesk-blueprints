use super::*;

pub fn risk_factor(f: &Facts) -> ScoreResult {
    let factors = [
        "management",
        "stage",
        "legislation",
        "manufacturing",
        "sales",
        "funding",
        "competition",
        "technology",
        "litigation",
        "international",
        "reputation",
        "exit",
    ];
    let terms = f.list("risk_facts", "warning_terms")?;
    let mut adjustments = json!({});
    for name in factors {
        let seen = terms.iter().any(|v| v == name);
        adjustments[name] = json!({"adjustment":if seen {-1} else {0},"status":status(seen)});
    }
    let risk = f.score("risk")?;
    let present = risk != 0.;
    Ok(
        json!({"method_id":"risk_factor_summation_method","memory_hook":"12-risk checklist","status":status(present),
        "score":present.then_some((100.-risk).max(0.)),"inputs_used":factors,
        "formula_or_weighting":"100 - keyword_risk_score; adjustment table records observed risk factors",
        "assumptions":["Risk adjustments are directional diligence prompts, not price adjustments."],"source_refs":f.sources(None)?,
        "warnings":[if present {"Several risk checklist factors lack explicit evidence."} else {"No explicit risk evidence found."}],
        "details":{"risk_adjustments":adjustments}}),
    )
}
