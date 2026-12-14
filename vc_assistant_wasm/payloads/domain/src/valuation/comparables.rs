use super::*;

pub fn comparables(f: &Facts) -> ScoreResult {
    let count = f
        .value("comparable_candidates", "source_count")?
        .as_u64()
        .ok_or("invalid comparable source count")?;
    let present = count > 0;
    let score = if present {
        Some((f.score("market")? + f.score("traction")?) / 2.)
    } else {
        None
    };
    Ok(
        json!({"method_id":"comparables_market_multiple_method","memory_hook":"What are similar companies worth?","status":status(present),"score":score,
        "inputs_used":["market_score","traction_score","public_source_count","comparable_domains"],
        "formula_or_weighting":"average(market_score, traction_score) when public comparable evidence exists",
        "assumptions":["Public comparable snippets are screening evidence; no private transaction database is assumed."],
        "source_refs":f.list("comparable_candidates","public_source_refs")?,"warnings":gap(present,"No substantive public comparable evidence found."),
        "details":{"source_count":count,"domains":f.list("comparable_candidates","domains")?.iter().take(12).collect::<Vec<_>>(),
                  "financial_tool_outputs":f.value("financial_facts","financial_tool_outputs")?},
        "missing_evidence":gap(present,"No substantive public comparable source or deterministic financial-tool comparable was available.")}),
    )
}
