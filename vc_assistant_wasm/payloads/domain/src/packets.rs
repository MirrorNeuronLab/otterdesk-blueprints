use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Request {
    packets: Vec<(String, String, String, Vec<String>)>,
    previous_state: Value,
    force_reprocess: bool,
}

pub fn queue(arguments: &str) -> Result<Value, String> {
    let request: Request = serde_json::from_str(arguments).map_err(|e| e.to_string())?;
    let mut queue = Vec::with_capacity(request.packets.len());
    for (company, slug, fingerprint, paths) in request.packets {
        let prior = &request.previous_state["companies"][&slug];
        let same = prior["fingerprint"] == fingerprint;
        let reuse = same && !request.force_reprocess;
        let previous_run = prior["last_run_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map_or(&request.previous_state["run_id"], |_| &prior["last_run_id"]);
        let policy = json!({"company_slug":slug,"fingerprint":fingerprint,"previous_fingerprint":prior["fingerprint"],
            "previous_run_id":previous_run,"cache_source": if reuse {"watch_state_and_company_artifacts"} else {""},
            "freshness":if reuse {"unchanged_cached"} else if same {"forced_reprocess"} else {"fresh_or_changed"},
            "force_reprocess":request.force_reprocess,"decision":if reuse {"reuse_cached_outputs"} else {"process_company_packet"}});
        queue.push(json!({"company_id":slug,"company_slug":slug,"company_name":company,"fingerprint":fingerprint,
            "document_count":paths.len(),"status":if reuse {"unchanged_skipped"} else {"new_or_changed"},
            "previous_fingerprint":prior["fingerprint"],"previous_run_id":previous_run,"cache_policy":policy,"source_refs":paths}));
    }
    Ok(queue.into())
}
