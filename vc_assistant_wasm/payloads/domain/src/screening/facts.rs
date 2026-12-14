use super::*;
use mirror_neuron::skills::scoring_framework as scoring;
use regex::Regex;
use std::collections::BTreeSet;

pub fn domains(data: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let mut domains = Vec::new();
    for result in RE
        .get_or_init(|| Regex::new(r"(?i)\b(?:https?://)?([a-z0-9-]+\.[a-z0-9.-]+)\b").unwrap())
        .captures_iter(data)
    {
        let domain = result[1].trim_matches('.').to_lowercase();
        if !domain.is_empty() && !domain.ends_with(".txt") && !domains.contains(&domain) {
            domains.push(domain);
            if domains.len() == 10 {
                break;
            }
        }
    }
    domains
}
fn join(rows: &[Value], key: &str) -> String {
    rows.iter()
        .map(|r| text(&r[key]))
        .collect::<Vec<_>>()
        .join("\n")
}
fn maximum(values: impl Iterator<Item = f64>) -> Option<f64> {
    values.reduce(f64::max)
}
pub fn table(company: &str, records: &[Value], sources: &[Value], time: &str) -> Result<Value> {
    let doc = join(records, "text_preview");
    let public = sources
        .iter()
        .filter(|r| evidence::substantive(r))
        .cloned()
        .collect::<Vec<_>>();
    let published = join(&public, "snippet");
    let monetary = |s: &str| scoring::money_values(s).map_err(anyhow::Error::msg);
    let local = monetary(&doc)?;
    let web = monetary(&published)?;
    let mut tools = Vec::new();
    let mut tool_values = Vec::new();
    let mut comps = BTreeSet::new();
    for row in sources
        .iter()
        .filter(|r| r["skill"] == "financial_public_data_tool")
    {
        if let Ok(mut values) = serde_json::from_str::<Value>(text(&row["snippet"]))
            && values.is_object()
        {
            values["source_ref"] = row["url"].clone();
            tool_values.extend(
                list(&values["monetary_values"])
                    .iter()
                    .filter_map(Value::as_f64),
            );
            comps.extend(
                list(&values["comparable_domains"])
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
            tools.push(values);
        }
    }
    let combined = || web.iter().chain(&tool_values).copied();
    let mut facts = json!({"company_name":company,"company_slug":slug(company),"generated_at":time,"financial_facts":{"local_monetary_values":local,"public_monetary_values":web,"tool_monetary_values":tool_values,
        "largest_local_value":maximum(local.iter().copied()),"largest_public_value":maximum(combined()),"largest_relevant_value":maximum(local.iter().copied().chain(combined())),"financial_tool_outputs":tools},
        "raw_counts":{"document_count":records.len(),"research_source_count":sources.len(),"substantive_source_count":public.len(),"character_count":records.iter().filter_map(|r|r["character_count"].as_u64()).sum::<u64>()}});
    let sets: &[(&str, &[&str])] = &[
        (
            "team_facts",
            &[
                "founder",
                "team",
                "advisor",
                "operator",
                "engineer",
                "domain expert",
            ],
        ),
        (
            "market_facts",
            &[
                "tam",
                "sam",
                "market",
                "industry",
                "competition",
                "segment",
                "buyer",
            ],
        ),
        (
            "traction_facts",
            &[
                "revenue",
                "customer",
                "pilot",
                "contract",
                "growth",
                "retention",
                "sales",
            ],
        ),
        (
            "product_facts",
            &[
                "prototype",
                "mvp",
                "product",
                "platform",
                "demo",
                "patent",
                "technology",
            ],
        ),
        (
            "relationship_facts",
            &[
                "partner",
                "channel",
                "strategic",
                "distribution",
                "enterprise",
                "supplier",
            ],
        ),
        (
            "risk_facts",
            &[
                "risk",
                "regulatory",
                "churn",
                "burn",
                "competition",
                "dependency",
                "lawsuit",
            ],
        ),
        (
            "ip_asset_facts",
            &[
                "built",
                "patent",
                "r&d",
                "dataset",
                "hardware",
                "model",
                "infrastructure",
            ],
        ),
    ];
    for &(key, terms) in sets {
        let keywords = terms.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let score =
            |text: &str| scoring::keyword_score(text, &keywords, None).map_err(anyhow::Error::msg);
        let value = if key == "market_facts" {
            score(&doc)?.max(score(&published)?)
        } else {
            score(&doc)?
        };
        facts[key] = json!({"score":value,"keywords":keywords});
        if key == "risk_facts" {
            facts[key]["warning_terms"] = json!(
                terms
                    .iter()
                    .filter(|s| doc.to_lowercase().contains(**s))
                    .collect::<Vec<_>>()
            );
        }
    }
    let public_refs = scoring::source_refs_from_sources(&json!(public).to_string())
        .map_err(anyhow::Error::msg)?;
    facts["team_facts"]["evidence_refs"] = json!(
        scoring::source_refs_from_records(&json!(records).to_string())
            .map_err(anyhow::Error::msg)?
    );
    facts["market_facts"]["public_source_refs"] = json!(public_refs);
    facts["traction_facts"]["monetary_values"] = json!(local);
    let n = comps.len();
    let mut domains = domains(&doc);
    domains.extend(public.iter().take(8).map(|s| {
        text(&s["url"])
            .split_once("//")
            .map_or("", |(_, v)| v)
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned()
    }));
    domains.extend(comps);
    let mut refs = public_refs;
    refs.extend(
        tools
            .iter()
            .filter_map(|r| r["source_ref"].as_str().map(str::to_owned)),
    );
    facts["comparable_candidates"] =
        json!({"source_count":public.len()+n,"domains":domains,"public_source_refs":refs});
    Ok(facts)
}
