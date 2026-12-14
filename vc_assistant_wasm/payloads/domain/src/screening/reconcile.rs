use super::*;
use serde_json::Map;
use std::collections::BTreeSet;
pub fn reconcile(upstream: &Value, inv: &Invocation) -> Result<(Value, Value)> {
    let roles = list(&policy()["researchers"])
        .iter()
        .map(|r| text(r).to_owned())
        .collect::<Vec<_>>();
    let branches = store::branches(upstream, &roles)?;
    let base = &branches[0].2["branch"]["base"];
    let mut state = store::checkpoint(base, "research_planner")?;
    let companies: BTreeSet<_> = active(&state)
        .map(|item| text(&item["company_name"]).to_owned())
        .collect();
    for (role, r, branch) in &branches {
        let b = &branch["branch"];
        ensure!(&b["base"] == base, "mixed research snapshots");
        let sources = b["sources"].as_object().context("missing branch sources")?;
        ensure!(
            sources.keys().eq(companies.iter()),
            "research branch company coverage changed"
        );
        for (company, rows) in sources {
            let mut ledger = list(&state["cached"]["research_ledgers"][company][role]).to_vec();
            ledger.extend_from_slice(rows.as_array().context("invalid branch source list")?);
            state["cached"]["research_ledgers"][company][role] = ledger.into();
            let mut traces = list(&state["cached"]["agent_tool_traces"][company]).to_vec();
            traces.push(b["traces"][company].clone());
            state["cached"]["agent_tool_traces"][company] = traces.into();
        }
        store::merge_reviews(&mut state, branch, role);
        state["research_branches"][role] = r.clone();
    }
    let time = text(&state["started_at"]).to_owned();
    let mut tables = Map::new();
    for company in &companies {
        let ledger = &state["cached"]["research_ledgers"][company];
        let mut public: Vec<_> = ledger
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(_, r)| list(r).iter().cloned())
            .collect();
        if inv.config["financial_tools"]["enabled"] == true {
            let snippets = public
                .iter()
                .filter(|v| evidence::substantive(v))
                .map(|r| text(&r["snippet"]))
                .collect::<Vec<_>>()
                .join("\n");
            let input = json!({"public_evidence_sha256":store::hash(snippets.as_bytes())});
            let run = reviews::effect(
                "research_reconciler",
                company,
                0,
                "financial_tool",
                "local_public_comparable_and_exit_math",
                &input,
                || {
                    let numbers = mirror_neuron::skills::scoring_framework::money_values(&snippets)
                        .map_err(anyhow::Error::msg)?;
                    Ok(
                        json!({"monetary_values":numbers,"comparable_domains":facts::domains(&snippets),"status":if numbers.is_empty(){"missing_evidence"}else{"available"}}),
                    )
                },
            )?;
            let financial = json!({"skill":"financial_public_data_tool","url":format!("financial_tool://{}",slug(company)),"status":run["status"],"snippet":run["value"].to_string(),"retrieved_at":time});
            public.push(financial.clone());
            let mut rows =
                list(&state["cached"]["research_ledgers"][company]["market_comp_researcher"])
                    .to_vec();
            rows.push(financial);
            state["cached"]["research_ledgers"][company]["market_comp_researcher"] = rows.into();
        }
        let records = list(&state["records"][company]);
        let facts = facts::table(company, records, &public, &time)?;
        let ev = evidence::layer(
            company,
            records,
            &public,
            text(&inv.config["fund_profile"]),
            &time,
        )?;
        state["evidence"][company] = commit(
            &format!("vc/evidence/reconciled/{}.json", slug(company)),
            "vc_company_evidence",
            &ev,
        )?;
        let usable = public.iter().filter(|v| evidence::substantive(v)).count();
        state["cached"]["reconciliations"][company] = json!({"source_count":public.len(),"substantive_source_count":usable,"status":if usable==0{"insufficient_evidence"}else{"reviewed"},"missing_evidence":if usable==0{vec!["independent public evidence"]}else{vec![]}});
        store::view(
            &format!("company_fact_tables/{}.json", slug(company)),
            &facts,
        )?;
        tables.insert(company.clone(), facts);
    }
    let skipped = list(&state["queue"]).len() - companies.len();
    state["fact_tables"] = tables.into();
    Ok((
        state,
        json!({"processed_company_count":companies.len(),"skipped_company_count":skipped}),
    ))
}
