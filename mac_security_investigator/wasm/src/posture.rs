//! Retain the Mac's inspected settings and software as sources with explicit coverage.
use crate::mirror_neuron::skills::macos_posture;
use crate::store::{call, fingerprint, list};
use serde_json::{Value, json};

/// Posture facts live outside the log scope, so Chat's source index never receives them.
pub const SCOPE: &str = "device";

pub struct Section {
    pub key: &'static str,
    pub source: &'static str,
    pub name: &'static str,
    /// Prefix of the reference shown beside a finding, such as "Startup item 2".
    pub item: &'static str,
}

pub const SECTIONS: [Section; 6] = [
    Section { key: "settings", source: "posture-settings", name: "Security settings", item: "Setting" },
    Section { key: "startup_items", source: "posture-startup-items", name: "Startup items", item: "Startup item" },
    Section { key: "applications", source: "posture-applications", name: "Apps", item: "App" },
    Section { key: "browser_extensions", source: "posture-browser-extensions", name: "Browser extensions", item: "Extension" },
    Section { key: "system_extensions", source: "posture-system-extensions", name: "System extensions", item: "System extension" },
    Section { key: "network_listeners", source: "posture-network-listeners", name: "Open network ports", item: "Port" },
];

pub fn section(source: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.source == source)
}

/// A stable identity for the same item across scans.
pub fn identity(section: &str, item: &Value) -> String {
    let field = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
    match section {
        "settings" => field("check"),
        "startup_items" => format!("{} {}", field("scope"), field("file")),
        "applications" => field("path"),
        "browser_extensions" => format!("{} {}", field("browser"), field("id")),
        "system_extensions" => format!("{} {}", field("team"), field("bundle_id")),
        // macOS assigns ports from 49152 up at random, so the number identifies nothing.
        _ => match item["port"].as_u64() {
            Some(port) if port < 49152 => format!("{} {port}", field("process")),
            _ => field("process"),
        },
    }
}

/// Turn an inspection into one source per section. A failed call leaves every section unknown.
pub fn sources(inspected: Option<&Value>, epoch: &str, started: &str, ended: &str) -> Vec<Value> {
    let missing = json!({"availability": "failed", "enumeration": "unknown", "items": [],
        "gaps": ["inspection_unavailable"]});
    let window = json!({"earliest": started, "latest": ended});
    SECTIONS
        .iter()
        .map(|section| {
            let found = inspected
                .map(|i| &i["sections"][section.key])
                .filter(|s| s.is_object())
                .unwrap_or(&missing);
            let available = found["availability"] == "available";
            let records: Vec<Value> = list(&found["items"])
                .iter()
                .filter(|item| available && item.is_object())
                .map(|item| {
                    json!({
                        "kind": "state",
                        "entity": format!("posture-{}", fingerprint(&json!([epoch, section.key, identity(section.key, item)]))),
                        "capability": "posture_state",
                        "claim_class": "observed",
                        "fields": item,
                        "time": window,
                    })
                })
                .collect();
            json!({
                "source_id": section.source,
                "source_name": section.name,
                "scope": SCOPE,
                "collection_mode": "snapshot",
                "parser_version": "macos-posture-v1",
                "capabilities": ["posture_state"],
                "consistency": "non_atomic",
                "acquisition": window,
                "availability": found["availability"],
                "enumeration": found["enumeration"],
                "records": records,
                "gaps": found["gaps"],
            })
        })
        .collect()
}

pub fn inspect() -> Option<Value> {
    // A missing skill or a failed inspection becomes a visible gap in every section.
    call(macos_posture::inspect, &json!({})).ok()
}

/// One scan's posture sources, addressed by section.
pub struct Posture<'a> {
    scan: &'a Value,
    revision: &'a Value,
}

impl<'a> Posture<'a> {
    pub fn new(scan: &'a Value, revision: &'a Value) -> Self {
        Self { scan, revision }
    }

    pub fn source(&self, key: &str) -> &'a Value {
        let id = SECTIONS.iter().find(|s| s.key == key).map(|s| s.source);
        list(&self.scan["sources"])
            .iter()
            .find(|s| s["source_id"].as_str() == id)
            .unwrap_or(&Value::Null)
    }

    pub fn available(&self, key: &str) -> bool {
        self.source(key)["availability"] == "available"
    }

    /// Items with their record locators.
    pub fn items(&self, key: &str) -> impl Iterator<Item = (usize, &'a Value)> {
        list(&self.source(key)["records"]).iter().map(|r| &r["fields"]).enumerate()
    }

    pub fn setting(&self, check: &str) -> Option<(usize, &'a Value)> {
        self.items("settings").find(|(_, item)| item["check"] == check).map(|(i, item)| (i, &item["value"]))
    }

    pub fn is(&self, check: &str, value: &str) -> bool {
        self.setting(check).is_some_and(|(_, v)| v == value)
    }

    pub fn reference(&self, key: &str, locator: usize) -> Value {
        json!({"scan_revision": self.revision, "source_id": self.source(key)["source_id"], "locator": locator})
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub static REVISION: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!(1));

    /// A scan whose sections hold the given items and are fully read.
    pub fn scan(sections: Value) -> Value {
        let mut inspected = json!({"sections": {}});
        for section in &SECTIONS {
            let items = sections.get(section.key).cloned().unwrap_or(json!([]));
            inspected["sections"][section.key] =
                json!({"availability": "available", "enumeration": "complete", "items": items, "gaps": []});
        }
        json!({"host_epoch_id": "e", "scan_id": "r",
            "sources": sources(Some(&inspected), "e", "2026-01-10T00:00:00Z", "2026-01-10T00:00:01Z")})
    }

    #[test]
    fn a_failed_inspection_leaves_every_section_unknown() {
        let found = sources(None, "e", "2026-01-01T00:00:00Z", "2026-01-01T00:00:01Z");
        assert_eq!(found.len(), SECTIONS.len());
        assert!(found.iter().all(|s| s["availability"] == "failed" && s["enumeration"] == "unknown"
            && s["gaps"] == json!(["inspection_unavailable"]) && s["records"] == json!([])));
    }

    #[test]
    fn a_denied_section_keeps_its_reason() {
        let inspected = json!({"sections": {"browser_extensions":
            {"availability": "denied", "enumeration": "unknown", "items": [], "gaps": ["permission_denied"]}}});
        let found = sources(Some(&inspected), "e", "2026-01-01T00:00:00Z", "2026-01-01T00:00:01Z");
        assert_eq!(found[3]["availability"], "denied");
        assert_eq!(found[3]["gaps"], json!(["permission_denied"]));
        assert_eq!(found[0]["gaps"], json!(["inspection_unavailable"]));
    }

    #[test]
    fn random_ports_share_one_identity() {
        let port = |p: u64| identity("network_listeners", &json!({"process": "tool", "port": p}));
        assert_eq!(port(50000), port(60000));
        assert_ne!(port(8080), port(8081));
    }
}
