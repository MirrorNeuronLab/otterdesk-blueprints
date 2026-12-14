use serde_json::{Map, Value, json};
use std::{fs, process::ExitCode};

wit_bindgen::generate!({
    path: ["..", "wit"],
    world: "otterdesk:vc-assistant-wasm/valuation-worker",
    generate_all,
});

use mirror_neuron::{blueprints::valuation, run::artifacts};

const INPUT_PATH: &str = "vc/valuation/inputs.json";
const RESULT_PATH: &str = "wit/calculate-scores/result.json";
type Score = fn(&str) -> Result<String, String>;
const SCORERS: [Score; 7] = [
    valuation::berkus,
    valuation::scorecard,
    valuation::risk_factor,
    valuation::venture_capital,
    valuation::first_chicago,
    valuation::comparables,
    valuation::cost_to_duplicate,
];

fn parse(data: &str) -> Result<Value, &'static str> {
    serde_json::from_str(data).map_err(|_| "Invalid valuation JSON")
}

fn job_file(path: &str) -> Result<Value, &'static str> {
    parse(&fs::read_to_string(path).map_err(|_| "Missing valuation invocation file")?)
}

fn read_artifact(reference: &Value, kind: &str) -> Result<Value, &'static str> {
    if reference["type"] != "artifact_ref"
        || reference["version"] != "mn.committed_json/v1"
        || reference["kind"] != kind
    {
        return Err("Unexpected valuation artifact type");
    }
    let path = reference["path"].as_str().ok_or("Missing artifact path")?;
    let digest = reference["sha256"]
        .as_str()
        .ok_or("Missing artifact digest")?;
    let size = reference["size_bytes"]
        .as_u64()
        .ok_or("Missing artifact size")?;
    let body = artifacts::read(path, Some(digest)).map_err(|_| "Valuation artifact read failed")?;
    if body.len() as u64 != size {
        return Err("Valuation artifact size changed");
    }
    parse(&body)
}

fn score_all(companies: &Map<String, Value>) -> Result<Map<String, Value>, &'static str> {
    let mut scores = Map::new();
    for (offset, (company, facts)) in companies.iter().enumerate() {
        let arguments = json!({"facts": facts}).to_string();
        let mut methods = Map::new();
        for score in SCORERS {
            let result =
                parse(&score(&arguments).map_err(|_| "Valuation policy rejected company facts")?)?;
            let method = result["method_id"]
                .as_str()
                .ok_or("Valuation result is missing its method ID")?
                .to_owned();
            if methods.insert(method, result).is_some() {
                return Err("Valuation policy returned a duplicate method");
            }
        }
        scores.insert(company.clone(), Value::Object(methods));
        println!(
            "__MN_AGENT_BEACON__{}",
            json!({"progress_sequence": offset + 2, "message": "Calculated company valuation scores"})
        );
    }
    Ok(scores)
}

fn run() -> Result<(), &'static str> {
    if job_file("/job/config.json")?["operation"] != "calculate-scores" {
        return Err("Unknown valuation operation");
    }
    let message = job_file("/job/mirror_neuron_input.json")?;
    let body = message.get("body").unwrap_or(&message);
    let previous = body
        .pointer("/step_input/previous")
        .ok_or("Missing reconciled research result")?;
    println!(
        "__MN_AGENT_BEACON__{}",
        json!({"progress_sequence": 1, "message": "Calculating valuation scores"})
    );
    let imported;
    let reference = if previous["type"] == "block_artifact_bundle" {
        imported = parse(
            &artifacts::import_block(&previous.to_string())
                .map_err(|_| "Research handoff could not be verified")?,
        )?;
        &imported
    } else {
        previous
    };
    let packet = read_artifact(reference, "block_result")?;
    let inputs = &packet["valuation_inputs"];
    if inputs["path"] != INPUT_PATH {
        return Err("Unexpected valuation input path");
    }
    let input = read_artifact(inputs, "vc_valuation_inputs")?;
    let base = &packet["state"];
    if base["kind"] != "block_checkpoint"
        || base["path"] != "vc/intake/research_reconciler.json"
        || input["base"] != *base
    {
        return Err("Valuation inputs belong to a different research snapshot");
    }
    let companies = input["fact_tables"]
        .as_object()
        .ok_or("Missing valuation fact tables")?;
    let result = json!({"base": base, "scores": score_all(companies)?});
    let reference = parse(
        &artifacts::commit_json(RESULT_PATH, "block_result", &(result.to_string() + "\n"))
            .map_err(|_| "Valuation results could not be committed")?,
    )?;
    let response = json!({
        "outputs": {"result": reference},
        "status": "completed",
        "artifacts": [reference],
        "metrics": {}
    });
    let encoded = response.to_string();
    fs::write("/job/output.json", &encoded)
        .map_err(|_| "Valuation result could not be published")?;
    println!("{encoded}");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
