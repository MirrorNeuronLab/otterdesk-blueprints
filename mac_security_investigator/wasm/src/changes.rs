//! Compare this scan with the Job's previous one and keep a bounded baseline for the next.
use crate::mirror_neuron::sdk::workflow_context;
use crate::posture::{Posture, SECTIONS, identity};
use crate::settings;
use crate::store::{self, call, list};
use anyhow::Result;
use serde_json::{Map, Value, json};

const KEY: &str = "posture-baseline";
const PREVIOUS: &str = "posture_previous.json";
const NEXT: &str = "posture_baseline.json";
/// Values that move on their own. Reporting them as changes would hide the real ones.
const MOVING: [&str; 3] = ["last_update_check", "pending_updates", "malware_definitions"];

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

pub fn signer(item: &Value) -> String {
    match text(item, "signature") {
        "apple" => "Apple".into(),
        "app_store" => "App Store".into(),
        "developer_id" => text(item, "signer").into(),
        "development" => "Development certificate".into(),
        "other_certificate" => format!("{} (unusual certificate)", text(item, "signer")),
        "unsigned" => "Not signed".into(),
        "ad_hoc" => "No developer named".into(),
        _ if item["runs_script"] == true => "Script, not signed".into(),
        _ => "Unknown".into(),
    }
}

pub fn access(item: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if item["every_site"] == true {
        parts.push("every site".into());
    }
    parts.extend(list(&item["sensitive_access"]).iter().filter_map(Value::as_str).map(str::to_owned));
    if parts.is_empty() { "Limited".into() } else { parts.join(", ") }
}

/// What the next scan needs to describe an item and notice a change in it.
fn summary(section: &str, item: &Value) -> Value {
    let (name, detail, team) = match section {
        "settings" => (settings::label(text(item, "check")).into(), settings::shown(text(item, "check"), &item["value"]), ""),
        "startup_items" => (text(item, "label").into(), format!("{} · {}", text(item, "program"), signer(item)), text(item, "team")),
        "applications" => (text(item, "name").into(), signer(item), text(item, "team")),
        "browser_extensions" => {
            let name = Some(text(item, "name")).filter(|n| !n.is_empty()).unwrap_or(text(item, "id"));
            (format!("{name} ({})", text(item, "browser")), format!("Access: {}", access(item)), "")
        }
        "system_extensions" => (text(item, "name").into(), text(item, "bundle_id").into(), text(item, "team")),
        _ => (text(item, "process").to_owned(), match item["port"].as_u64() {
            Some(port) if port < 49152 => format!("Port {port}"),
            _ => "Changing port".into(),
        }, ""),
    };
    json!({"name": name, "detail": detail, "team": team})
}

fn inventory(p: &Posture, key: &str) -> Map<String, Value> {
    p.items(key)
        // An unread setting is a gap in this scan. It did not change.
        .filter(|(_, item)| key != "settings" || !item["value"].is_null() && !MOVING.contains(&text(item, "check")))
        .map(|(_, item)| (identity(key, item), summary(key, item)))
        .collect()
}

/// The first attempt fixes what this run compares with, so a retry reports the same changes.
pub fn previous(epoch: &Value) -> Result<Value> {
    if let Some(pinned) = store::optional(PREVIOUS)? {
        return Ok(pinned);
    }
    let pinned = match call(workflow_context::read_state, &json!({"key": KEY})) {
        Ok(state) => {
            let usable = state["value"]["version"] == 1 && state["value"]["host_epoch_id"] == *epoch;
            json!({"status": if usable { "ready" } else { "first_scan" }, "etag": state["etag"],
                "value": if usable { state["value"].clone() } else { Value::Null }})
        }
        Err(_) => json!({"status": "unavailable", "etag": null, "value": null}),
    };
    store::commit(PREVIOUS, "mac_security_previous", &pinned)?;
    Ok(pinned)
}

/// Items added, removed or changed since the previous scan, for sections that were read both times.
pub fn compare(p: &Posture, previous: &Value) -> Value {
    let mut items = Vec::new();
    for section in &SECTIONS {
        let before = &previous["value"]["sections"][section.key];
        let (Some(before), true) = (before["items"].as_object(), p.available(section.key)) else { continue };
        let now = inventory(p, section.key);
        let whole = |s: &Value| s == "complete" || section.key == "settings";
        for (locator, item) in p.items(section.key) {
            let id = identity(section.key, item);
            let Some(current) = now.get(&id) else { continue };
            let mut entry = json!({"section": section.key, "locator": locator, "name": current["name"], "after": current["detail"]});
            match before.get(&id) {
                None if whole(&previous["value"]["sections"][section.key]["enumeration"]) => {
                    entry["change"] = "New".into();
                    if matches!(section.key, "startup_items" | "system_extensions") {
                        entry["alert"] = "starts_automatically".into();
                    }
                }
                Some(old) if old != current => {
                    entry["change"] = "Changed".into();
                    entry["before"] = old["detail"].clone();
                    // A named developer that differs is not explained by an update.
                    if !text(old, "team").is_empty() && old["team"] != current["team"] {
                        entry["alert"] = "signer".into();
                    }
                }
                _ => continue,
            }
            items.push(entry);
        }
        if whole(&p.source(section.key)["enumeration"]) && section.key != "settings" {
            for (_, old) in before.iter().filter(|(id, _)| !now.contains_key(*id)) {
                items.push(json!({"section": section.key, "name": old["name"], "before": old["detail"], "change": "Removed"}));
            }
        }
    }
    items.dedup_by(|a, b| a["section"] == b["section"] && a["name"] == b["name"] && a["change"] == b["change"] && a["after"] == b["after"]);
    json!({"status": previous["status"], "compared_with": previous["value"]["observed_at"], "items": items})
}

/// Keep the last known list for a section that could not be read, so it does not look new later.
pub fn baseline(p: &Posture, epoch: &Value, observed_at: &str, previous: &Value) -> Result<Value> {
    let mut sections = Map::new();
    for section in &SECTIONS {
        let earlier = &previous["value"]["sections"][section.key];
        let mut kept = if p.available(section.key) {
            json!({"enumeration": p.source(section.key)["enumeration"], "items": inventory(p, section.key)})
        } else if earlier.is_object() {
            earlier.clone()
        } else {
            continue;
        };
        if section.key == "settings" && p.available("settings") {
            // A single unread setting also keeps its last known value.
            for (id, old) in earlier["items"].as_object().into_iter().flatten() {
                if kept["items"].get(id).is_none() {
                    kept["items"][id] = old.clone();
                }
            }
        }
        sections.insert(section.key.into(), kept);
    }
    store::commit(NEXT, "job_state", &json!({"version": 1, "host_epoch_id": epoch, "observed_at": observed_at, "sections": sections}))
}

/// Save after publication. A later run may already own the state, and then its baseline stays.
pub fn save(next: &Value, previous: &Value) -> bool {
    previous["status"] != "unavailable"
        && call(workflow_context::save_state,
            &json!({"key": KEY, "expected_etag": previous["etag"], "value_ref": next})).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::posture::tests::{REVISION, scan};

    fn app(name: &str, team: &str) -> Value {
        json!({"name": name, "path": format!("/Applications/{name}.app"), "signature": "developer_id",
            "signer": format!("{team} Inc"), "team": team, "version": "1"})
    }

    fn before(sections: Value) -> Value {
        let scan = scan(sections);
        let p = Posture::new(&scan, &REVISION);
        let sections: Map<String, Value> = SECTIONS.iter()
            .map(|s| (s.key.into(), json!({"enumeration": "complete", "items": inventory(&p, s.key)}))).collect();
        json!({"status": "ready", "etag": "x", "value": {"version": 1, "observed_at": "t", "sections": sections}})
    }

    fn kinds(changes: &Value) -> Vec<(String, String, String)> {
        list(&changes["items"]).iter()
            .map(|c| (text(c, "change").into(), text(c, "name").into(), text(c, "alert").into())).collect()
    }

    #[test]
    fn reports_added_removed_and_resigned_software() {
        let old = before(json!({"applications": [app("Kept", "A"), app("Gone", "A"), app("Sold", "A")]}));
        let mut updated = app("Kept", "A");
        updated["version"] = "2".into();
        let now = scan(json!({"applications": [updated, app("Sold", "B"), app("Fresh", "A")],
            "startup_items": [{"scope": "user_agent", "file": "~/f.plist", "label": "agent", "program": "/x"}]}));
        let changes = compare(&Posture::new(&now, &REVISION), &old);
        let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(kinds(&changes), [row("New", "agent", "starts_automatically"),
            row("Changed", "Sold", "signer"), row("New", "Fresh", ""), row("Removed", "Gone", "")]);
    }

    #[test]
    fn a_first_or_unread_section_reports_no_changes() {
        let now = scan(json!({"applications": [app("One", "A")]}));
        let p = Posture::new(&now, &REVISION);
        assert_eq!(compare(&p, &json!({"status": "first_scan", "value": null}))["items"], json!([]));

        let mut unread = scan(json!({}));
        for source in unread["sources"].as_array_mut().unwrap() {
            source["availability"] = "denied".into();
        }
        let old = before(json!({"applications": [app("One", "A")]}));
        assert_eq!(compare(&Posture::new(&unread, &REVISION), &old)["items"], json!([]));
    }

    #[test]
    fn a_partial_list_does_not_prove_that_something_was_removed() {
        let old = before(json!({"applications": [app("One", "A"), app("Two", "A")]}));
        let mut now = scan(json!({"applications": [app("One", "A")]}));
        now["sources"][2]["enumeration"] = "partial".into();
        assert_eq!(compare(&Posture::new(&now, &REVISION), &old)["items"], json!([]));
    }

    #[test]
    fn settings_show_both_values_and_ignore_moving_or_unread_ones() {
        let read = |firewall: Value, check: &str| json!({"settings": [{"check": "firewall", "value": firewall},
            {"check": "last_update_check", "value": check}, {"check": "guest_account", "value": "off"}]});
        let old = before(read(json!("on"), "2026-01-01T00:00:00Z"));
        let now = scan(read(json!("off"), "2026-01-02T00:00:00Z"));
        let changes = compare(&Posture::new(&now, &REVISION), &old);
        assert_eq!(changes["items"].as_array().unwrap().len(), 1);
        assert_eq!((text(&changes["items"][0], "before"), text(&changes["items"][0], "after")), ("On", "Off"));
        let unread = scan(read(Value::Null, "2026-01-02T00:00:00Z"));
        assert_eq!(compare(&Posture::new(&unread, &REVISION), &old)["items"], json!([]));
    }
}
