//! Public research planning and branch reconciliation. Only blueprint-generated queries and
//! operator-configured public destinations can leave the worker.
use super::*;
use mirror_neuron::skills::{public_research_orchestrator as public, web_browser};
use serde_json::Map;

const LANES: [(&str, &str); 5] = [
    (
        "company_identity_researcher",
        "company website founders public company profile",
    ),
    (
        "funding_researcher",
        "funding round investors accelerator press",
    ),
    (
        "market_comp_researcher",
        "market category competition publicly listed comparables",
    ),
    (
        "traction_verifier",
        "public customer case studies pilot partnerships product launch",
    ),
    (
        "rendered_page_researcher",
        "official company profile and public product documentation",
    ),
];
fn public_label(s: &str) -> Result<&str> {
    ensure!(
        !s.trim().is_empty()
            && s.chars().count() <= 80
            && s.chars()
                .all(|c| c.is_alphanumeric() || " -&.,'".contains(c)),
        "company label contains private or unrecognized query content"
    );
    Ok(s.trim())
}
fn admitted_url(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw).ok()?;
    if !matches!(u.scheme(), "https" | "http")
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return None;
    }
    let url::Host::Domain(host) = u.host()? else {
        return None;
    };
    if !host.contains('.')
        || host.ends_with(".local")
        || host.ends_with(".localhost")
        || host.ends_with(".internal")
    {
        return None;
    }
    Some(u.to_string())
}
fn make_plan(company: &str, records: &Value, cfg: &Value) -> Result<Value> {
    let label = public_label(company)?;
    let local = list(records)
        .iter()
        .map(|r| text(&r["text_preview"]))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let categories = [
        "open source",
        "robotics",
        "hardware",
        "software",
        "developer",
        "infrastructure",
        "healthcare",
        "marketplace",
        "fintech",
        "energy",
        "enterprise",
        "platform",
        "manufacturing",
    ];
    let tags: Vec<_> = categories
        .iter()
        .filter(|s| local.contains(**s))
        .take(4)
        .collect();
    let urls: Vec<_> = list(&cfg["source_url_templates"])
        .iter()
        .map(|v| text(v).replace("{company_slug}", &slug(label)))
        .chain(
            list(&cfg["default_source_urls"])
                .iter()
                .map(|v| text(v).to_owned()),
        )
        .filter_map(|s| admitted_url(&s))
        .take(
            cfg["max_target_urls_per_company"]
                .as_u64()
                .unwrap_or(6)
                .min(20) as usize,
        )
        .collect();
    let lanes:Vec<_>=LANES.iter().map(|(role,topic)|json!({"agent_id":role,"query":format!("{label} {topic} {}",
        if *role=="market_comp_researcher"{tags.iter().map(|s|**s).collect::<Vec<&str>>().join(" ")}else{String::new()}).trim(),
        "target_urls":urls,"privacy":"public company label, allowed category terms and configured public destinations"})).collect();
    Ok(
        json!({"company_name":label,"public_signals":{"categories":tags},"lanes":lanes,"target_urls":urls,"research_enabled":cfg["enabled"]!=false}),
    )
}
fn decisions(inv: &Invocation, role: &str, company: &str, lane: &Value) -> Result<Vec<String>> {
    let cfg = &inv.config["agentic_research"];
    let internet = &inv.config["internet_research"];
    if internet["enabled"] == false {
        return Ok(vec![]);
    }
    let rendered = role == "rendered_page_researcher";
    let fallback = if rendered {
        "rendered_browser_page"
    } else {
        "browser_search"
    };
    let permitted = |s: &str| {
        s == "finish"
            || (!rendered && matches!(s, "browser_search" | "browser_page"))
            || (rendered
                && s == "rendered_browser_page"
                && internet["rendered_browser"]["enabled"] != false)
    };
    if inv.config["quick_test"] == true
        || cfg["enabled"] != true
        || !list(&cfg["agent_ids"]).iter().any(|v| v == role)
    {
        return Ok(if permitted(fallback) {
            vec![fallback.into()]
        } else {
            vec![]
        });
    }
    let options: Vec<_> = list(&cfg["allowed_tools"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| permitted(s))
        .collect();
    if options.is_empty() {
        return Ok(vec![]);
    }
    let rag = reviews::knowledge(role, company)?;
    let limit = cfg["max_tool_calls_per_agent"]
        .as_u64()
        .unwrap_or(2)
        .min(12) as usize;
    let steps = cfg["max_iterations_per_agent"]
        .as_u64()
        .unwrap_or(1)
        .min(12) as u32;
    let schema = json!({"type":"object","properties":{"tool":{"type":"string","enum":options},"reason":{"type":"string"}},"required":["tool","reason"],"additionalProperties":false});
    let system = include_str!("../../../prompts/research-agent-system.md")
        .replace("{agent_id}", role)
        .replace(
            "{mission}",
            "Select the next allowed public research operation or finish.",
        );
    let mut selected = Vec::new();
    for i in 0..steps {
        if selected.len() >= limit {
            break;
        }
        let request =
            json!({"public_plan":lane,"allowed_tools":options,"selected":selected,"knowledge":rag});
        let res = reviews::effect(
            role,
            company,
            i,
            "llm_call",
            "research_decision",
            &request,
            || reviews::generate(&system, &request, &schema),
        )?;
        if res["status"] != "completed" {
            break;
        }
        let choice = text(&res["value"]["tool"]);
        ensure!(
            options.contains(&choice),
            "model selected an undeclared research tool"
        );
        if choice == "finish" || selected.iter().any(|s| s == choice) {
            break;
        }
        selected.push(choice.to_owned());
    }
    Ok(selected)
}
fn run_lane(
    inv: &Invocation,
    role: &str,
    company: &str,
    lane: &Value,
    time: &str,
) -> Result<(Vec<Value>, Value)> {
    let choices = decisions(inv, role, company, lane)?;
    let cfg = &inv.config["internet_research"];
    let mut sources = Vec::new();
    let mut actions = Vec::new();
    for (n, tool) in choices.iter().enumerate() {
        let query = text(&lane["query"]);
        let result = match tool.as_str() {
            "browser_search" if cfg["max_queries"].as_u64().unwrap_or(10) > 0 => {
                let request = json!({"topic":query});
                reviews::effect(
                    role,
                    company,
                    n as u32,
                    "browser_search",
                    "public_research",
                    &request,
                    || call(public::research, &request),
                )?
            }
            "browser_page" | "rendered_browser_page" => {
                if tool == "rendered_browser_page"
                    && cfg["rendered_browser"]["max_pages_per_company"].as_u64() == Some(0)
                {
                    continue;
                }
                let Some(url) = list(&lane["target_urls"]).get(n).and_then(Value::as_str) else {
                    continue;
                };
                let request = json!({"url":url,"depth":if tool=="rendered_browser_page"{"deep"}else{"standard"}});
                reviews::effect(
                    role,
                    company,
                    n as u32,
                    tool,
                    "web_browser",
                    &request,
                    || call(web_browser::browse, &request),
                )?
            }
            _ => continue,
        };
        actions.push(json!({"tool":tool,"status":result["status"]}));
        if result["status"] != "completed" {
            sources.push(json!({"entity":company,"query":query,"status":result["status"],"skill":tool,"retrieved_at":time}));
            continue;
        }
        let normalized = call(
            public::normalize_sources,
            &json!({"result":result["value"],"entity":company,"query":query,"verification_target":role,"retrieved_at":time,"snippet_limit":1200}),
        )?;
        for source in normalized
            .as_array()
            .context("normalization returned no source list")?
        {
            if sources.len()
                >= cfg["max_sources_per_company"]
                    .as_u64()
                    .unwrap_or(10)
                    .min(60) as usize
            {
                break;
            }
            sources.push(source.clone());
        }
    }
    Ok((
        sources,
        json!({"agent_id":role,"actions":actions,"stop_reason":if choices.is_empty(){"no_admitted_action"}else{"bounded_actions_completed"}}),
    ))
}
pub fn plan(mut state: Value, inv: &Invocation) -> Result<(Value, Value)> {
    let items = list(&state["queue"]).to_vec();
    for item in &items {
        let company = text(&item["company_name"]);
        let plan = make_plan(
            company,
            &state["records"][company],
            &inv.config["internet_research"],
        )?;
        if item["status"] != "unchanged_skipped"
            && inv.config["agentic_research"]["enabled"] == true
            && inv.config["quick_test"] != true
        {
            let (sources, trace) = run_lane(
                inv,
                "research_planner",
                company,
                &plan["lanes"][0],
                text(&state["started_at"]),
            )?;
            state["cached"]["research_ledgers"][company]["company_identity_researcher"] =
                json!(sources);
            state["cached"]["agent_tool_traces"][company] = json!([trace]);
        }
        state["cached"]["research_plans"][company] = plan;
        store::view(
            &format!("research_plans/{}.json", slug(company)),
            &state["cached"]["research_plans"][company],
        )?;
    }
    Ok((state, json!({"company_count":items.len()})))
}
pub fn collect(upstream: &Value, role: &str, inv: &Invocation) -> Result<(Value, Value)> {
    use mirror_neuron::motifs::entity_queue;
    use mn_sdk_worker::motifs::run_entity_queue;

    let base = packet(upstream)?["state"].clone();
    let state = store::checkpoint(&base, "research_planner")?;
    let queue = run_entity_queue(
        list(&state["queue"]),
        |item| text(&item["company_name"]).to_owned(),
        |item| item["status"] == "unchanged_skipped",
        |_, item| {
            beacon("Collecting public research");
            let company = text(&item["company_name"]);
            let lane = list(&state["cached"]["research_plans"][company]["lanes"])
                .iter()
                .find(|l| l["agent_id"] == role)
                .context("no declared research lane")?;
            run_lane(inv, role, company, lane, text(&state["started_at"]))
        },
        entity_queue::plan,
        entity_queue::summarize,
    )?;
    let mut results = Map::new();
    let mut traces = Map::new();
    for outcome in queue.outcomes {
        if let Some((rows, trace)) = outcome.value {
            results.insert(outcome.entity_id.clone(), rows.into());
            traces.insert(outcome.entity_id, trace);
        }
    }
    let n = results.len();
    Ok((
        json!({"branch":{"role":role,"base":base,"sources":results,"traces":traces},"review_context":reviews::review_context(&state)}),
        json!({"processed_company_count":n}),
    ))
}
