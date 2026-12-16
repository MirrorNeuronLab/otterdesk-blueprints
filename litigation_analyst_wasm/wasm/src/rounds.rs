//! The investigation's seed and round planner, run by the
//! `mn-motifs.bounded_child_rounds@1` motif. The seed turns the approved
//! questions into the child workflow's input; the planner schedules each
//! round's tasks and stops with every round's reviewed findings.
use crate::{memory, store};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

pub const QUESTIONS: &str = "case/review_questions.json";
/// Tasks per question: collect, counter-search, connect, assess, review.
const TASKS: usize = 5;

fn bound(config: &Value, field: &str, default: u64, max: u64) -> usize {
    config["rounds"][field].as_u64().unwrap_or(default).clamp(1, max) as usize
}

fn clean(text: &str, max: usize) -> Option<String> {
    let s = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then(|| s.chars().take(max).collect())
}

/// Matter issues come first, then the drafted questions, without repeats.
pub fn questions(config: &Value, matter: &Value, drafted: &Value) -> Vec<Value> {
    let max = bound(config, "max_review_questions", 8, 32);
    let mut out: Vec<Value> = Vec::new();
    let push = |id: Option<&str>, question: Option<&str>, origin: &str, out: &mut Vec<Value>| {
        let Some(question) = question.and_then(|q| clean(q, 600)) else { return };
        if out.len() >= max || out.iter().any(|q| q["question"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&question))) {
            return;
        }
        let n = out.len() + 1;
        let id = id.filter(|i| i.len() <= 48 && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .map(str::to_owned).unwrap_or_else(|| format!("Q{n}"));
        if out.iter().any(|q| q["id"] == id.as_str()) {
            return;
        }
        out.push(json!({"id": id, "question": question, "origin": origin}));
    };
    for issue in matter["issues"].as_array().into_iter().flatten() {
        push(issue["id"].as_str(), issue["question"].as_str(), "matter", &mut out);
    }
    for row in drafted["questions"].as_array().into_iter().flatten() {
        push(None, row["question"].as_str(), "drafted", &mut out);
    }
    out
}

/// Accept only an explicit approval of this run's question request.
pub fn seed(config: &Value, previous: &Value, drafted: &Value, approval: &Value) -> Result<Value> {
    ensure!(
        approval["approved"] == true && approval["decision"] == "approve",
        "the case questions were not approved"
    );
    let inventory = store::read(&previous["inventory"], "json")?;
    let questions = questions(config, &inventory["matter"], drafted);
    ensure!(!questions.is_empty(), "there are no case questions to investigate");
    let reviewed = json!({"schema_version": "mn.litigation.questions.v1", "questions": questions,
        "approval": {"request_id": approval["request_id"], "receipt": approval["receipt"]}});
    let reference = store::commit(QUESTIONS, "json", &reviewed)?;
    Ok(json!({"questions": questions, "questions_ref": reference,
        "graph": previous["graph"], "inventory": previous["inventory"]}))
}

/// A child task's result, whether Core kept the worker's outputs or its whole result.
fn task_result(output: &Value) -> Value {
    let inner = output.get("outputs").unwrap_or(output);
    inner.get("result").unwrap_or(inner).clone()
}

fn round_path(round: u64) -> String {
    format!("investigation/round-{round}.json")
}

fn tasks(question: &Value) -> Vec<Value> {
    let id = question["id"].as_str().unwrap_or("Q").to_lowercase();
    let task = json!({"question": question});
    let (collect, counter, connect, assess) =
        (format!("collect_{id}"), format!("counter_{id}"), format!("connect_{id}"), format!("assess_{id}"));
    let label = |verb: &str| format!("{verb}: {}", question["question"].as_str().unwrap_or("").chars().take(200).collect::<String>());
    vec![
        json!({"id": collect, "template": "evidence_collector", "input": {"task": task}, "needs": [], "label": label("Collect evidence")}),
        json!({"id": counter, "template": "counterevidence_checker", "input": {"task": task}, "needs": [], "label": label("Check counterevidence")}),
        json!({"id": connect, "template": "evidence_connector", "input": {"task": task}, "needs": [collect, counter], "label": label("Connect evidence")}),
        json!({"id": assess, "template": "hypothesis_assessor", "input": {"task": task}, "needs": [connect], "label": label("Assess")}),
        json!({"id": format!("review_{id}"), "template": "finding_reviewer", "input": {"task": task}, "needs": [assess], "label": label("Review finding")}),
    ]
}

/// A round's outcome as a run note, linked to each finding it reviewed.
fn note_round(round: u64, reviews: &[Value]) -> Result<()> {
    let lines: Vec<String> = reviews.iter().map(|r| format!("{} {} ({})", r["question_id"].as_str().unwrap_or(""),
        r["status"].as_str().unwrap_or("unassessed"), if r["accepted"] == true { "accepted" } else { "rejected" })).collect();
    memory::note(&[json!({"kind": "note", "author": "round_planner", "title": format!("Investigation round {round}"),
        "text": format!("Round {round} reviewed: {}", lines.join("; ")),
        "links": reviews.iter().filter_map(|r| r["finding_id"].as_str()).map(|id| json!({"type": "about", "to": id})).collect::<Vec<_>>(),
        "fields": {"round": round, "reviewed": reviews.len()}, "tags": ["round"]})])?;
    Ok(())
}

/// The child round planner: `seed` and Core's `_child` metadata in, `child_plan` out.
pub fn plan(config: &Value, input: &Value) -> Result<Value> {
    let child = &input["_child"];
    let seed = &input["seed"];
    let round = child["round"].as_u64().context("missing child round")?;
    let revision = child["revision"].clone();
    let questions = seed["questions"].as_array().context("missing seed questions")?;
    if round > 0 {
        let results: Vec<Value> = child["results"].as_array().into_iter().flatten()
            .filter(|r| r["step_id"].as_str().is_some_and(|s| s.contains(":review_")))
            .map(|r| task_result(&r["output"]))
            .collect();
        store::commit(&round_path(round), "json", &json!({"round": round, "reviews": results}))?;
        note_round(round, &results)?;
    }
    let first = bound(config, "hypotheses_per_round", 2, 8);
    let follow = bound(config, "follow_up_per_round", 2, 8);
    let max_rounds = bound(config, "max_rounds", 3, 20) as u64;
    let start = if round == 0 { 0 } else { first + (round as usize - 1) * follow };
    let take = if round == 0 { first } else { follow };
    let next: Vec<&Value> = questions.iter().skip(start).take(take).collect();
    if next.is_empty() || round >= max_rounds {
        let mut rounds = Vec::new();
        for r in 1..=round {
            let saved = store::optional(&round_path(r))?.context("a completed round has no saved reviews")?;
            rounds.push(saved);
        }
        let remaining: Vec<&Value> = questions.iter().skip(start).collect();
        let reason = if remaining.is_empty() { "every approved question was investigated" } else { "the round limit was reached" };
        return Ok(json!({"revision": revision, "decision": "stop", "reason": reason,
            "output": {"result": {"rounds": rounds, "unexamined_questions": remaining,
                "questions_ref": seed["questions_ref"], "graph": seed["graph"], "inventory": seed["inventory"]}}}));
    }
    let steps: Vec<Value> = next.iter().flat_map(|q| tasks(q)).collect();
    if steps.len() > TASKS * 8 {
        bail!("too many tasks in one round");
    }
    Ok(json!({"revision": revision, "decision": "execute", "steps": steps}))
}
