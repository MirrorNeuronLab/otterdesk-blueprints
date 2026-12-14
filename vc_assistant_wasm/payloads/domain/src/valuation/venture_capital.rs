use super::*;

pub fn venture_capital(f: &Facts) -> ScoreResult {
    let largest = f.value("financial_facts", "largest_relevant_value")?;
    let exit = largest.as_f64().filter(|v| *v != 0.).map(|v| v * 8.);
    let present = exit.is_some();
    let score = if present {
        Some((f.score("traction")? * 0.6 + f.score("market")? * 0.4).min(100.))
    } else {
        None
    };
    Ok(
        json!({"method_id":"venture_capital_method","memory_hook":"Work backward from exit","status":status(present),"score":score,
        "inputs_used":["largest_relevant_monetary_value","traction_score","market_score"],
        "formula_or_weighting":{"assumed_exit_value":"largest_relevant_value * 8","score":"0.6 * traction + 0.4 * market"},
        "assumptions":["Uses the largest extracted local/public/tool monetary figure as a rough proxy only when available.","Required return multiple defaults to 10x."],
        "source_refs":f.sources(Some("comparable_candidates"))?,"warnings":gap(present,"No monetary value found for exit-back math."),
        "details":{"assumed_exit_value":exit,"required_return_multiple":10,"monetary_value_source":"local_or_public_or_financial_tool"},
        "missing_evidence":gap(present,"No local, public, or financial-tool monetary value was available for exit-back math.")}),
    )
}
