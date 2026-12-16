//! WASI command for every step of the procurement manager. Document extraction,
//! public research and report rendering cross pinned WIT skill imports; the model,
//! approvals and artifacts are host imports granted per step.
mod agent_browser;
mod case;
mod compare;
mod inputs;
mod llm;
mod py;
mod report;
mod research;
mod review;
mod store;

use anyhow::{Context, Result, bail, ensure};
use mn_sdk_worker::Invocation;
use py::{list, truthy};
use serde_json::{Value, json};
use std::{path::Path, process::ExitCode};

wit_bindgen::generate!({path: "wit", world: "procurement-worker", generate_all});

fn save_state(state: &Value, phase: &str) -> Result<Value> {
    store::commit(&format!("procurement/{phase}.json"), "procurement_evidence", state)
}

fn read_state(previous: &Value) -> Result<Value> {
    store::read(&previous["state"], "procurement_evidence", None)
}

fn validate_instructions(instructions: &Value) -> Result<()> {
    let items = instructions.as_array().context("supervisor_instructions must be a list")?;
    ensure!(items.len() <= 50, "Saved purchasing review instructions exceed the supported bounds");
    let id = regex::Regex::new(r"^[A-Za-z0-9_-]{1,80}$").expect("pattern");
    let mut ids = vec![];
    for item in items {
        let item = item.as_object().context("each supervisor instruction must be an object")?;
        ensure!(item.keys().all(|k| matches!(k.as_str(), "id" | "kind" | "text")), "unexpected supervisor instruction field");
        let key = item.get("id").and_then(Value::as_str).filter(|s| id.is_match(s)).context("invalid supervisor instruction id")?;
        ensure!(matches!(item.get("kind").and_then(Value::as_str), Some("communication" | "work_rule")), "invalid supervisor instruction kind");
        let text = item.get("text").and_then(Value::as_str).context("missing supervisor instruction text")?;
        ensure!((1..=1000).contains(&text.chars().count()), "invalid supervisor instruction text");
        ids.push(key.to_owned());
    }
    let size = py::dumps(instructions, py::Dumps { sort_keys: false, compact: true, ensure_ascii: false }).len();
    ids.sort();
    ids.dedup();
    ensure!(size <= 16000 && ids.len() == items.len(), "Saved purchasing review instructions exceed the supported bounds");
    Ok(())
}

/// `collect_context`: inputs, local documents, the playbook and the intake plan.
fn frame_request(inv: &Invocation) -> Result<Value> {
    store::beacon(1, "Collecting purchase requirements");
    let config = &inv.config;
    let mut request = config["inputs_payload"].as_object().cloned().unwrap_or_default();
    for (key, value) in inv.step_input().as_object().into_iter().flatten() {
        if !value.is_null() {
            request.insert(key.clone(), value.clone());
        }
    }
    let mut inputs = inputs::normalize_inputs(&Value::Object(request));
    let instructions = inputs.entry("supervisor_instructions").or_insert(json!([])).clone();
    validate_instructions(&instructions)?;
    let folder = py::text_or_empty(&inputs["input_folder"]);
    let payload_path = py::text_or_empty(&config["payload_path"]);
    let (documents, warnings) = inputs::load_input_documents(&folder, Path::new("/job/inputs"), &payload_path)?;
    let (resolved, request) = inputs::resolve_request_from_documents(&inputs, &documents);
    inputs = resolved;
    let knowledge = inputs::knowledge();
    let input_artifact = store::commit("procurement/inputs.json", "declared_inputs", &Value::Object(inputs.clone()))?;
    let mut state = json!({
        "input_artifact": input_artifact, "inputs": inputs, "supervisor_instruction_revision": py::fingerprint(&instructions),
        "request": request, "research_links": request["research_links"], "documents": documents,
        "document_warnings": warnings, "knowledge": knowledge,
    });
    let fallback = research::intake_fallback(&inputs);
    let mut shown = inputs.clone();
    shown.shift_remove("supervisor_instructions");
    let local: Vec<Value> = documents.iter().take(8).map(|d| json!({"source_ref": d["source_ref"], "name": d["name"],
        "suffix": d["suffix"], "text_included": false})).collect();
    let guidance: Vec<Value> = list(&state["knowledge"]["files"]).iter().map(|f| f["name"].clone()).collect();
    let contract: Vec<Value> = fallback.as_object().expect("object").keys().map(|k| Value::from(k.clone())).collect();
    let payload = json!({
        "inputs": shown, "local_evidence": local, "available_guidance": guidance,
        "authoritative_boundaries": {"local_document_text_included": false, "deterministic_values_immutable": true},
        "output_contract": contract,
    });
    let plan = llm::generate(&mut state, config, llm::Request {
        agent_id: "purchase_intake_analyst", prompt_name: "purchase-intake-task.md", payload, fallback,
        validator: research::validate_intake_plan,
    })?;
    state["intake_plan"] = plan;
    Ok(json!({
        "state": save_state(&state, "intake")?, "document_count": documents.len(),
        "request_source_ref": state["request"]["source_ref"], "research_link_count": list(&state["request"]["research_links"]).len(),
    }))
}

/// `prepare_optional_knowledge_rag`: lexical retrieval always; embeddings stay outside the guest.
fn prepare_rag(config: &Value, run_id: &str, knowledge: &Value, documents: &[Value]) -> Value {
    let raw = config["knowledge_rag"].as_object().cloned().unwrap_or_default();
    let enabled = raw.get("enabled").map(truthy).unwrap_or(true);
    let base = raw.get("namespace").filter(|v| truthy(v)).map(py::text).unwrap_or_else(|| report::BLUEPRINT_ID.into());
    let namespace = format!("{base}:{run_id}");
    let mut state = json!({
        "enabled": enabled, "status": if enabled { "local_ready" } else { "disabled" }, "config": raw,
        "namespace": namespace, "knowledge_files": py::or(&knowledge["files"], &json!([])),
        "user_documents_indexed": documents.iter().filter(|d| truthy(&d["text"])).map(|d| d["source_ref"].clone()).collect::<Vec<_>>(),
        "warnings": [],
    });
    if !enabled {
        return state;
    }
    let warning = if llm::quick_test(config) {
        state["status"] = "skipped_quick_test".into();
        json!({"status": "skipped_quick_test", "message": "Embedding preparation is skipped in deterministic quick-test mode; local lexical retrieval remains enabled."})
    } else {
        json!({"status": "embedding_unavailable", "message": "Embedding retrieval is not available to the Wasm worker; local lexical retrieval remains enabled."})
    };
    state["warnings"].as_array_mut().expect("warnings").push(warning);
    state
}

/// `retrieve_knowledge`: lexical playbook and document context for the public queries.
fn build_evidence(inv: &Invocation, previous: &Value) -> Result<Value> {
    store::beacon(1, "Retrieving purchase policy and evidence");
    let mut state = read_state(previous)?;
    let inputs = py::dict(&state["inputs"]);
    let documents = list(&state["documents"]).to_vec();
    let knowledge = if truthy(&state["knowledge"]) { state["knowledge"].clone() } else { inputs::knowledge() };
    let mut rag = prepare_rag(&inv.config, inv.run_id()?, &knowledge, &documents);
    let queries = research::build_public_queries(&inputs, py::or(&state["intake_plan"], &json!({})));
    let max_chars = inv.config["knowledge_rag"]["max_context_chars"].as_i64().unwrap_or(6000) as usize;
    let query = queries.iter().map(py::text).collect::<Vec<_>>().join(" ");
    let retrieval = inputs::retrieve_local_context(&query, &knowledge, &documents, max_chars);
    for key in ["context", "citations", "chunks"] {
        rag[key] = retrieval[key].clone();
    }
    if truthy(&retrieval["warning"]) {
        rag["warnings"].as_array_mut().expect("warnings").push(retrieval["warning"].clone());
    }
    state["inputs"] = Value::Object(inputs);
    state["knowledge"] = knowledge;
    state["rag"] = rag;
    state["research_queries"] = Value::Array(queries);
    Ok(json!({"citation_count": list(&state["rag"]["citations"]).len(), "state": save_state(&state, "evidence")?}))
}

fn assess_case(previous: &Value) -> Result<Value> {
    store::beacon(1, "Assessing the procurement case");
    let state = read_state(previous)?;
    let Some(packet) = case::assess_documents(list(&state["documents"]))? else {
        return Ok(json!({"status": "NOT_PROVIDED", "case_packet": null}));
    };
    let reference = store::commit(review::CASE_PACKET, "procurement_case_packet", &packet)?;
    Ok(json!({"status": packet["status"], "case_packet": reference, "decision_digest": packet["decision_digest"]}))
}

/// Market research, lifecycle cost and risk review in one network-reading step.
fn compare_options(inv: &Invocation, previous: &Value) -> Result<Value> {
    let config = &inv.config;
    let mut state = read_state(previous)?;
    store::beacon(1, "Researching market options");
    let quick = llm::quick_test(config) || case::selected_case_mode(list(&state["documents"])).as_deref() == Some("MOCK");
    compare::research_market(&mut state, config, quick);
    let market = save_state(&state, "market")?;
    // Python reads each phase back from its committed (key-sorted) state.
    state = py::sorted_keys(state);
    store::beacon(2, "Calculating total purchase cost");
    compare::analyze_total_cost(&mut state, config)?;
    save_state(&state, "cost")?;
    state = py::sorted_keys(state);
    store::beacon(3, "Reviewing purchase risks");
    compare::review_purchase_risks(&mut state, config)?;
    Ok(json!({
        "state": save_state(&state, "risk")?, "market_state": market,
        "source_count": list(&state["sources"]).len(), "query_count": list(&state["research_queries"]).len(),
        "candidate_count": list(&state["candidate_comparisons"]).len(),
        "constraint_match_count": list(&state["candidate_comparisons"]).iter().filter(|c| truthy(&c["hard_constraints_passed"])).count(),
        "risk_count": list(&state["risk_flags"]).len(), "evidence_gap_count": list(&state["evidence_gaps"]).len(),
    }))
}

fn audit(inv: &Invocation, previous: &Value) -> Result<Value> {
    store::beacon(1, "Auditing the purchase recommendation");
    let mut state = read_state(previous)?;
    compare::audit_recommendation(&mut state, &inv.config)?;
    Ok(json!({
        "state": save_state(&state, "audit")?, "recommended_action": state["recommendation"]["label"],
        "preferred_candidate": state["recommendation"]["preferred_candidate"],
    }))
}

fn run() -> Result<()> {
    let inv = Invocation::load(Path::new("/job"))?;
    let operation = inv.operation()?.to_owned();
    let (role, value) = match operation.as_str() {
        "frame-request" => ("frame", frame_request(&inv)?),
        "build-evidence" => ("evidence", build_evidence(&inv, &store::upstream(&inv, "previous")?)?),
        "assess-case" => ("case", assess_case(&store::upstream(&inv, "previous")?)?),
        "compare-options" => ("compare", compare_options(&inv, &store::upstream(&inv, "previous")?)?),
        "audit-recommendation" => ("audit", audit(&inv, &store::upstream(&inv, "previous")?)?),
        "review-case" => {
            store::upstream(&inv, "previous")?;
            let assessment = store::upstream(&inv, "case_assessment")?;
            ("review", review::review_case(inv.run_id()?, &inv.config, &assessment)?)
        }
        "publish-packet" => {
            let audit = store::upstream(&inv, "previous")?;
            let case_review = store::upstream(&inv, "case_review")?;
            ("publish", report::publish_report(inv.run_id()?, &inv.config, &audit, &case_review)?)
        }
        _ => bail!("unknown procurement operation"),
    };
    ensure!(value.is_object(), "step value must be an object");
    store::finish(role, &value)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Procurement worker failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
