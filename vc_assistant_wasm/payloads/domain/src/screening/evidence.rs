//! Convert private and public observations into attributable, confidence-weighted screening claims.
use super::*;
use mirror_neuron::skills::evidence_engine;
use std::collections::{BTreeMap, BTreeSet};

pub fn substantive(source: &Value) -> bool {
    !list(&policy()["non_substantive_source_statuses"]).contains(&source["status"])
        && url::Url::parse(text(&source["url"]))
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
        && !text(&source["snippet"]).trim().is_empty()
}
fn source_type(local: bool, name: &str, url: &str) -> (&'static str, u8) {
    let n = name.to_ascii_lowercase();
    let url = url.to_ascii_lowercase();
    if local {
        return if ["contract", "invoice", "bank", "customer"]
            .iter()
            .any(|t| n.contains(t))
        {
            ("data_room_document", 95)
        } else {
            ("founder_provided_document", 50)
        };
    }
    if ["duckduckgo.com", "google.com/search", "bing.com/search"]
        .iter()
        .any(|t| url.contains(t))
        || n.contains("search results")
    {
        ("search_result_page", 5)
    } else if ["sec.gov", "uspto.gov", "patents.google.com"]
        .iter()
        .any(|t| url.contains(t))
    {
        ("government_registry", 90)
    } else if n.contains("case study") {
        ("customer_case_study", 85)
    } else if list(&policy()["profile_domains"])
        .iter()
        .any(|t| url.contains(text(t)))
    {
        ("public_profile", 55)
    } else {
        ("public_web_page", 55)
    }
}
fn short_id(prefix: &str, fields: &Value) -> String {
    format!("{prefix}_{}", &digest(fields)[..16])
}
fn band(quality: i64) -> &'static str {
    match quality {
        80.. => "high_confidence",
        60.. => "medium_confidence",
        40.. => "low_medium_confidence",
        20.. => "low_confidence",
        _ => "not_reliable",
    }
}
pub fn layer(
    company: &str,
    records: &[Value],
    public: &[Value],
    profile: &str,
    time: &str,
) -> Result<Value> {
    beacon("Processing company evidence");
    let mut progress = progress_updates();
    let entity = slug(company);
    let mut sources = Vec::new();
    let mut evidence = Vec::new();
    let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut edges = Vec::new();
    for (local, record) in records
        .iter()
        .map(|r| (true, r))
        .chain(public.iter().map(|r| (false, r)))
    {
        let (name, url, body) = if local {
            let md = store::read(&record["markdown_artifact"], "vc_markdown", None)?;
            (
                text(&record["filename"]),
                text(&record["source_relative_path"]),
                text(&md["markdown"]).to_owned(),
            )
        } else {
            (
                text(&record["title"]),
                text(&record["url"]),
                if substantive(record) {
                    text(&record["snippet"]).into()
                } else {
                    String::new()
                },
            )
        };
        let (kind, quality) = source_type(local, name, url);
        let source_id = short_id("src", &json!([entity, url, record["sha256"], name]));
        let extraction = if body.is_empty() {
            0
        } else if text(&record["extraction_method"]).contains("ocr") {
            65
        } else if kind == "search_result_page" {
            10
        } else if local {
            95
        } else {
            75
        };
        sources.push(json!({"source_id":source_id,"entity_id":entity,"source_type":kind,"filename":if local{Some(name)}else{None},"url":if local{None}else{Some(url)},
            "title":name,"retrieval_status":if body.is_empty(){"failed"}else{"full_text"},"source_quality_score":if body.is_empty(){0}else{quality},
            "extraction_quality_score":extraction,"original_ref":record.get("source_ref"),"retrieved_at":record.get("retrieved_at").unwrap_or(&json!(time))}));
        for spec in list(&policy()["claim_extraction_specs"]) {
            let ty = text(&spec["claim_type"]);
            let mut seen = BTreeSet::new();
            for sentence in body
                .split(['.', '!', '?', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let low = sentence.to_lowercase();
                if !list(&spec["terms"])
                    .iter()
                    .any(|term| low.contains(text(term)))
                {
                    continue;
                }
                let excerpt: String = sentence.chars().take(480).collect();
                if !seen.insert(excerpt.clone()) {
                    continue;
                }
                let has_num = low.bytes().any(|b| b.is_ascii_digit());
                let negative = low.split(|c: char| !c.is_alphanumeric()).any(|s| {
                    matches!(
                        s,
                        "no" | "not"
                            | "none"
                            | "without"
                            | "missing"
                            | "lack"
                            | "lacks"
                            | "unverified"
                            | "unconfirmed"
                            | "failed"
                            | "blocked"
                    )
                });
                let direct = if ty == "traction.revenue.arr"
                    && (low.contains('$') || low.contains("arr"))
                {
                    90
                } else if has_num && matches!(ty, "traction.paid_customers" | "traction.pilots") {
                    85
                } else if ["claims", "says", "reports", "plans", "targets"]
                    .iter()
                    .any(|s| low.contains(s))
                {
                    70
                } else {
                    60
                };
                let specific = if has_num || low.contains('$') {
                    90
                } else if ty.starts_with("traction.") || ty.starts_with("finance.") {
                    70
                } else if low.split_whitespace().count() >= 8 {
                    60
                } else {
                    45
                };
                let key = format!(
                    "{ty}:{}",
                    low.split(|c: char| !c.is_alphanumeric())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(80)
                        .collect::<String>()
                );
                let claim_id = short_id("claim", &json!([entity, key]));
                let evidence_id = short_id("ev", &json!([source_id, ty, excerpt]));
                let mut penalties = json!({});
                if kind == "founder_provided_document" {
                    penalties["self_reported"] = 10.into();
                }
                if kind == "search_result_page" {
                    penalties["search_result_only"] = 30.into();
                }
                let verification = if kind == "data_room_document" || kind == "government_registry"
                {
                    "externally_supported"
                } else if local && ty.starts_with("traction.") {
                    "self_reported_unverified"
                } else {
                    "usable_but_unverified"
                };
                let mut ev = json!({"evidence_id":evidence_id,"entity_id":entity,"source_id":source_id,"claim_id":claim_id,"claim_text":excerpt,"claim_type":ty,"raw_excerpt":excerpt,
                    "polarity":if negative{"contradicts"}else{"supports"},"directness_score":direct,"specificity_score":specific,"source_quality_score":quality,"independence_score":if local{45}else{80},
                    "recency_score":50,"extraction_quality_score":extraction,"consistency_score":50,"importance":spec["importance"],"penalties":penalties,"source_type":kind,"verification_status":verification,"status":verification,
                    "retrieved_at":time,"filename":if local{Some(name)}else{None},"source_url":if local{None}else{Some(url)}});
                let score = call(evidence_engine::score, &json!({"evidence":ev}))?
                    .as_i64()
                    .filter(|i| (0..=100).contains(i))
                    .context("invalid evidence confidence")?;
                ev["confidence_score"] = if kind == "search_result_page" {
                    score.min(15)
                } else {
                    score
                }
                .into();
                edges.push(json!({"from":source_id,"to":evidence_id,"edge_type":"sources"}));
                edges.push(json!({"from":evidence_id,"to":claim_id,"edge_type":ev["polarity"]}));
                ensure!(
                    evidence.len() < 2000,
                    "company exceeds the evidence engine's observation limit"
                );
                grouped.entry(key).or_default().push(evidence.len());
                evidence.push(ev);
                progress("Scored evidence for a company claim");
                if seen.len() == 3 {
                    break;
                }
            }
        }
    }
    let truth = call(
        evidence_engine::discover_truth,
        &json!({"evidence_items":evidence}),
    )?;
    let mut claims = Vec::new();
    let mut explains = Vec::new();
    for indices in grouped.values() {
        let first = &evidence[indices[0]];
        let ty = text(&first["claim_type"]);
        let spec = list(&policy()["claim_extraction_specs"])
            .iter()
            .find(|s| s["claim_type"] == ty)
            .unwrap();
        let (mut support, mut contra) = (0.0, 0.0);
        let mut all_self = true;
        let mut all_search = true;
        for &i in indices {
            let e = &evidence[i];
            let w = e["confidence_score"].as_f64().unwrap()
                * e["directness_score"].as_f64().unwrap()
                / 100.0;
            if e["polarity"] == "contradicts" {
                contra += w;
            } else {
                support += w;
                all_self &= e["penalties"].get("self_reported").is_some();
                all_search &= e["source_type"] == "search_result_page";
            }
        }
        let mut confidence = (100.0 * support / (25.0 + support + contra)).round() as i64;
        if all_self && ty.starts_with("traction.") {
            confidence = confidence.min(60);
        }
        if all_search {
            confidence = confidence.min(15);
        }
        let cid = text(&first["claim_id"]);
        let crowd = &truth["claim_probabilities"][cid]["true"];
        let prior_source = indices
            .iter()
            .map(|i| evidence[*i]["source_quality_score"].as_f64().unwrap() / 100.0)
            .sum::<f64>()
            / indices.len() as f64;
        let prob = call(
            evidence_engine::combine,
            &json!({"log_odds_prob":confidence as f64/100.0,"source_prior_adjusted_prob":prior_source,"crowdkit_prob":crowd}),
        )?;
        progress("Reconciled confidence for a company claim");
        let impact =
            spec["motion"].as_f64().unwrap_or(0.0) * if contra > support { -1.0 } else { 1.0 };
        claims.push(json!({"claim_id":cid,"entity_id":entity,"claim_type":ty,"canonical_claim":first["claim_text"],"importance":spec["importance"],"net_confidence":confidence,
            "score_impact":impact,"support_score":support.round().min(100.0),"contradiction_score":contra.round().min(100.0),"posterior_probability":prob,
            "evidence_ids":indices.iter().map(|i|&evidence[*i]["evidence_id"]).collect::<Vec<_>>(),"required_next_evidence":spec["required"],"verification_status":first["verification_status"]}));
        explains.push(json!({"claim_id":cid,"claim_type":ty,"source_prior_adjusted_probability":prior_source,"combined_probability":prob,"crowd_probability":crowd,"evidence_count":indices.len()}));
    }
    let profile = if policy()["fund_profile_weights"].get(profile).is_some() {
        profile
    } else {
        "generalist"
    };
    let weights = policy()["fund_profile_weights"][profile]
        .as_object()
        .unwrap();
    let mut dims = json!({});
    let mut total = 0.0;
    for (name, weight) in weights {
        let prefix = format!("{}.", if name == "financial" { "finance" } else { name });
        let (mut weighted, mut div) = (0.0_f64, 0.0_f64);
        for c in claims
            .iter()
            .filter(|c| text(&c["claim_type"]).starts_with(&prefix))
        {
            let w = c["importance"].as_f64().unwrap();
            weighted +=
                w * c["score_impact"].as_f64().unwrap() * c["net_confidence"].as_f64().unwrap()
                    / 100.0;
            div += w;
        }
        let score = (50.0 + 50.0 * weighted / div.max(1.0))
            .round()
            .clamp(0.0, 100.0);
        dims[name] = json!(score as u8);
        total += score * weight.as_f64().unwrap();
    }
    let q = if evidence.is_empty() {
        sources
            .iter()
            .map(|s| s["source_quality_score"].as_f64().unwrap())
            .sum::<f64>()
            / sources.len().max(1) as f64
    } else {
        evidence
            .iter()
            .map(|v| v["confidence_score"].as_f64().unwrap())
            .sum::<f64>()
            / evidence.len() as f64
    };
    let quality = q.round() as i64;
    dims["evidence_quality"] = quality.into();
    let mut score = total.round() as i64;
    let mut caps = Vec::new();
    let present = |dim: &str| {
        claims.iter().any(|c| {
            text(&c["claim_type"]).starts_with(dim) && c["net_confidence"].as_i64().unwrap() > 20
        })
    };
    for (applies, max, reason) in [
        (!present("team."), 65, "No founder or team evidence"),
        (
            !present("traction.") && profile != "deeptech",
            55,
            "No customer or traction evidence",
        ),
        (!present("product."), 50, "No product or prototype evidence"),
        (quality < 30, 45, "Low evidence quality"),
    ] {
        if !claims.is_empty() && applies && score > max {
            score = max;
            caps.push(json!({"cap":max,"reason":reason}));
        }
    }
    let recommendation = if claims.is_empty() || quality < 20 {
        "too_early_to_score_confidently"
    } else if !caps.is_empty() {
        "diligence_first_verify_key_claims"
    } else if score >= 70 && quality >= 60 {
        "prioritize_for_diligence"
    } else if score >= 55 {
        "watchlist_with_targeted_diligence"
    } else {
        "needs_material_evidence_before_prioritizing"
    };
    let summary = json!({"company_slug":entity,"investment_score":if claims.is_empty(){None}else{Some(score)},"evidence_quality_score":quality,"confidence_band":band(quality),"dimension_scores":dims,"recommendation":recommendation,"score_caps":caps,"claim_count":claims.len(),"evidence_count":evidence.len()});
    let nodes: Vec<_> = sources
        .iter()
        .map(|s| json!({"node_id":s["source_id"],"node_type":"source"}))
        .chain(
            evidence
                .iter()
                .map(|e| json!({"node_id":e["evidence_id"],"node_type":"evidence"})),
        )
        .chain(
            claims
                .iter()
                .map(|c| json!({"node_id":c["claim_id"],"node_type":"claim"})),
        )
        .collect();
    Ok(
        json!({"fund_profile":profile,"source_records":sources,"evidence_items":evidence,"claim_records":claims,"evidence_graph":{"nodes":nodes,"edges":edges},"company_evidence_summary":summary,"truth_discovery":truth,"bayesian_claim_explanations":explains}),
    )
}
