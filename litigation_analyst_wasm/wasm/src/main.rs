//! Litigation analyst: one Rust WASI command for every Rust step and round
//! task. Question drafting and approval run pinned mn-motifs commands, and the
//! `bounded_child_rounds` motif schedules the investigation rounds. The worker
//! holds no host access of its own; Core grants each operation's imports.
mod connect;
mod graph;
mod intake;
mod memory;
mod model;
mod report;
mod rounds;
mod store;
mod tasks;

wit_bindgen::generate!({ world: "litigation-worker", path: "wit", generate_all });

use anyhow::{Result, bail};
use mn_sdk_worker::Invocation;
use serde_json::{Value, json};
use std::{path::Path, process::ExitCode};

/// A child-round instance's input, whichever envelope Core used.
fn child_input(inv: &Invocation) -> Value {
    let input = inv.step_input();
    if input.get("_child").is_some() || input.get("task").is_some() { input.clone() } else { json!({}) }
}

fn run() -> Result<()> {
    let inv = Invocation::load(Path::new("/job"))?;
    let config = &inv.config;
    match inv.operation()? {
        "prepare-sources" => store::finish("sources", &intake::prepare(config, Path::new("/job/inputs"))?),
        "build-indexes" => {
            let previous = store::upstream(&inv, "previous")?;
            let built = graph::build(config, &previous["inventory"])?;
            // The question request travels inline to the structured-model step.
            let request = built["request"].clone();
            let mut value = built;
            value.as_object_mut().unwrap().remove("request");
            let reference = store::commit("wit/indexes/result.json", "block_result", &value)?;
            let mut result = mn_sdk_worker::StepResult::completed(json!({"result": reference.clone(), "request": request}))?;
            result.artifacts.push(reference);
            let encoded = serde_json::to_string(&result)?;
            std::fs::write("/job/output.json", &encoded)?;
            println!("{encoded}");
            Ok(())
        }
        "seed-investigation" => {
            let previous = store::upstream(&inv, "previous")?;
            let input = inv.step_input();
            store::finish_inline(json!({"result": rounds::seed(config, &previous, &input["questions"], &input["approval"])?}))
        }
        "plan-round" => store::finish_inline(json!({"child_plan": rounds::plan(config, &child_input(&inv))?})),
        "collect-evidence" => store::finish_inline(json!({"result": tasks::search(config, &child_input(&inv), false)?})),
        "check-counterevidence" => store::finish_inline(json!({"result": tasks::search(config, &child_input(&inv), true)?})),
        "connect-evidence" => store::finish_inline(json!({"result": connect::connect(config, &child_input(&inv))?})),
        "assess-hypothesis" => store::finish_inline(json!({"result": tasks::assess(config, &child_input(&inv))?})),
        "review-finding" => store::finish_inline(json!({"result": tasks::review(&child_input(&inv))?})),
        "write-review" => {
            let investigation = inv.step_input().get("investigation").cloned().unwrap_or_default();
            store::finish("review", &report::write(config, &investigation)?)
        }
        other => bail!("unknown litigation operation {other}"),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Litigation worker failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}
