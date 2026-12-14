use super::*;

pub fn first_chicago(f: &Facts) -> ScoreResult {
    let mut monetary = false;
    for source in [
        "local_monetary_values",
        "public_monetary_values",
        "tool_monetary_values",
    ] {
        if !f.list("financial_facts", source)?.is_empty() {
            monetary = true;
            break;
        }
    }
    let traction = f.score("traction")?;
    let market = f.score("market")?;
    let present = monetary && traction >= 15.;
    let bear = (traction - 25.).max(0.);
    let base = format!("{:.2}", (traction + market) / 2.)
        .parse::<f64>()
        .map_err(|e| e.to_string())?;
    let bull = (traction.max(market) + 20.).min(100.);
    let cases = json!({"bear":{"probability":0.35,"score":bear},"base":{"probability":0.45,"score":base},
        "bull":{"probability":0.20,"score":bull}});
    Ok(
        json!({"method_id":"first_chicago_method","memory_hook":"Bear/base/bull cases","status":status(present),
        "score":present.then_some(0.35*bear+0.45*base+0.20*bull),
        "inputs_used":["traction_score","market_score","local_monetary_values"],"formula_or_weighting":"0.35 * bear + 0.45 * base + 0.20 * bull",
        "assumptions":["Scenario probabilities are defaults and should be adjusted by investment committee policy."],
        "source_refs":f.sources(Some("market_facts"))?, "warnings":gap(present,"Scenario math needs both traction and monetary evidence."),
        "details":{"cases":cases},"missing_evidence":gap(present,"First Chicago needs monetary evidence plus traction evidence before scenario math is useful.")}),
    )
}
