use super::*;

pub fn scorecard(f: &Facts) -> ScoreResult {
    let local = !f
        .list("financial_facts", "local_monetary_values")?
        .is_empty();
    let names = [
        "team",
        "market",
        "product",
        "traction",
        "competition",
        "financing_need",
    ];
    let values = [
        f.score("team")?,
        f.score("market")?,
        f.score("product")?,
        f.score("traction")?,
        (100. - f.score("risk")?).max(0.),
        if local { 60. } else { 25. },
    ];
    let weights = [0.30, 0.25, 0.15, 0.15, 0.10, 0.05];
    let mut factors = json!({});
    let mut weighting = json!({});
    let mut substantive = Vec::new();
    let mut total = 0.;
    for (i, name) in names.iter().enumerate() {
        factors[*name] = json!(values[i]);
        weighting[*name] = json!(weights[i]);
        total += values[i] * weights[i];
        if (i < 4 && values[i] > 0.) || (i == 5 && local) {
            substantive.push(*name);
        }
    }
    let present = !substantive.is_empty();
    let mut defaults = vec!["competition"];
    if !local {
        defaults.push("financing_need");
    }
    Ok(
        json!({"method_id":"scorecard_bill_payne_method","memory_hook":"Compare to the average startup","status":status(present),
        "score":present.then_some(total),"inputs_used":names,"formula_or_weighting":weighting,
        "assumptions":["Weights are default early-stage screening weights and should be calibrated by fund strategy."],
        "source_refs":f.sources(Some("market_facts"))?,
        "warnings":[if present {"Competition and financing-need defaults are not sufficient evidence by themselves."} else {"No substantive Scorecard evidence found."}],
        "details":{"factors":factors,"substantive_inputs":substantive,"non_substantive_default_inputs":defaults}}),
    )
}
