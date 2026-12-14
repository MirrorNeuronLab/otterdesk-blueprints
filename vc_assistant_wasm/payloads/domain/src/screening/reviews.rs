//! Charge external effects to the Core-owned allowance and persist their results before replay.
use super::*;
use mirror_neuron::{run::model, sdk::workflow_context, skills::actor_review};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn budget(args: Value) -> Result<Value> {
    let mut args = args;
    args["name"] = "research_actions".into();
    call(workflow_context::action_budget, &args)
}
pub fn effect(
    role: &str,
    company: &str,
    ordinal: u32,
    kind: &str,
    tool: &str,
    request: &Value,
    perform: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    let identity = digest(&json!([role, company, ordinal, kind, tool, request]));
    let path = format!("vc/actions/{identity}");
    let admission = budget(
        json!({"action":"start","action_type":kind,"stage":role,"entity_id":company,"tool":tool,"ordinal":ordinal,"metadata":{"input_sha256":identity}}),
    )?;
    if admission["status"] == "budget_exhausted" {
        return Ok(json!({"status":"budget_exhausted"}));
    }
    ensure!(
        admission["status"] == "admitted",
        "invalid workflow budget decision"
    );
    let id = admission["action"]["reservation_id"]
        .as_str()
        .context("missing action reservation")?;
    let result_path = format!("{path}/outcome.json");
    let outcome = if let Some(saved) = optional(&result_path)? {
        saved
    } else {
        // A lost connection after dispatch has an unknown outcome. A fresh attempt may only
        // settle a recorded result. Concurrent owners select a single dispatcher by immutable CAS.
        let started = format!("{path}/dispatch.json");
        ensure!(
            optional(&started)?.is_none(),
            "action outcome is unknown, previous dispatch requires reconciliation"
        );
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .to_string();
        commit(
            &started,
            "vc_action_dispatch",
            &json!({"reservation_id":id,"attempt":nonce}),
        )?;
        let outcome = match perform() {
            Ok(value) => json!({"status":"completed","value":value}),
            Err(_) => {
                json!({"status":"failed","message":"The admitted provider could not complete this action."})
            }
        };
        commit(&result_path, "vc_action_result", &outcome)?;
        outcome
    };
    budget(
        json!({"action":"complete","stage":role,"request_id":id,"status":outcome["status"],"metadata":{}}),
    )?;
    Ok(outcome)
}
pub fn knowledge(role: &str, company: &str) -> Result<Value> {
    let query = format!(
        "VC diligence guidance for {}: {}. Identify applicable procedures, evidence requirements and report boundaries.",
        role.replace('_', " "),
        company
    );
    let r = call(workflow_context::query_knowledge, &json!({"query":query}))?;
    ensure!(
        r["status"] == "ready" && !list(&r["citations"]).is_empty(),
        "no cited knowledge for the screening role"
    );
    Ok(r)
}
pub fn generate(prompt: &str, payload: &Value, schema: &Value) -> Result<Value> {
    decode(model::generate_json(
        prompt,
        &payload.to_string(),
        &schema.to_string(),
    ))
}
pub fn review_context(state: &Value) -> Value {
    let records = state["records"].as_object();
    json!({
        "started_at":state["started_at"],
        "company_count":records.map_or(0, |rows| rows.len()),
        "source_count":list(&state["source_files"]).len(),
        "companies":records.map(|rows| rows.keys().take(24).collect::<Vec<_>>()).unwrap_or_default(),
        "packet_status":list(&state["queue"]).iter().take(24)
            .map(|c| json!({"company":c["company_name"],"status":c["status"]})).collect::<Vec<_>>(),
        "completed_roles":state["actor_findings"].as_object().map(|rows| rows.keys().collect::<Vec<_>>()).unwrap_or_default()
    })
}
pub fn review(state: &mut Value, role: &str, inv: &Invocation) -> Result<()> {
    let settings = &inv.config["actor_review"];
    let finding = if list(&settings["llm_actor_ids"]).iter().any(|v| v == role) {
        let rag = knowledge(role, "screening workflow")?;
        let context = state
            .get("review_context")
            .cloned()
            .unwrap_or_else(|| review_context(state));
        let mut counts = json!({"companies":context["company_count"],"step":role,"knowledge":rag,"numerical_scores_are_deterministic":true});
        if inv.config["text_memory_enabled"] == true && settings["use_context_engine"] != false {
            let started_at = context["started_at"]
                .as_str()
                .context("missing run timestamp for actor review")?;
            let notes = json!({"companies":context["companies"],"packet_status":context["packet_status"],
                "completed_roles":context["completed_roles"]});
            let observation = json!({"role":role,"title":format!("Screening evidence for {}",role.replace('_'," ")),
                "observed_at":started_at,"qualification":"Runtime observation of screening work. External facts require source verification.",
                "fields":{"role":role,"company_count":context["company_count"],"source_count":context["source_count"]},
                "notes":notes.to_string()});
            let record = commit(
                &format!("vc/memory/{role}/observation.json"),
                "runtime_observation",
                &observation,
            )?;
            let memory = call(
                workflow_context::review_memory,
                &json!({"role":role,"record_ref":record,"query":"screening evidence, company packet status and source coverage"}),
            )?;
            if memory["status"] != "disabled" {
                ensure!(
                    memory["status"] == "ready"
                        && memory["observation"]["revision"].is_string()
                        && memory["witness"]["sha256"].is_string(),
                    "unverified runtime memory observation"
                );
                state["memory_witnesses"][role] = memory["witness"].clone();
                counts["runtime_memory"] = memory["evidence"].clone();
            }
        }
        let limit = settings["max_context_chars"]
            .as_i64()
            .unwrap_or(9000)
            .clamp(500, 32000);
        let bounded = decode(actor_review::bounded_actor_prompt_context(
            &counts.to_string(),
            limit,
            None,
        ))?;
        let schema = json!({"type":"object","properties":{"summary":{"type":"string"},"findings":{"type":"array","items":{"type":"string"}},"gaps":{"type":"array","items":{"type":"string"}}},"required":["summary","findings","gaps"],"additionalProperties":false});
        let sys = include_str!("../../../prompts/actor-review-system.md")
            .replace("{actor_id}", role)
            .replace(
                "{mission}",
                "Check the screening evidence, its coverage and open diligence questions.",
            );
        let result = effect(
            role,
            "workflow",
            0,
            "llm_call",
            "actor_review",
            &bounded,
            || generate(&sys, &bounded, &schema),
        )?;
        if result["status"] == "completed" {
            json!({"actor_id":role,"status":"reviewed","summary":result["value"]["summary"],"findings":result["value"]["findings"],"gaps":result["value"]["gaps"],"rag_refs":rag["citations"]})
        } else {
            json!({"actor_id":role,"status":result["status"],"summary":"The actor review is unavailable.","findings":[],"rag_refs":rag["citations"]})
        }
    } else {
        decode(actor_review::not_llm_reviewed_actor_finding(role, None))?
    };
    state["actor_findings"][role] = finding;
    state["observations"][role] = json!([{"actor_id":role,"event":"review_completed","status":state["actor_findings"][role]["status"]}]);
    Ok(())
}
