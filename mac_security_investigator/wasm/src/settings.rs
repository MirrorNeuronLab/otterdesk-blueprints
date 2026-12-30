//! Judge each security setting and describe what was read.
use crate::posture::Posture;
use crate::capture::timestamp;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Pass,
    Low,
    Medium,
    High,
    Info,
    Unknown,
}

impl Outcome {
    /// The word shown in the Result column.
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Pass => "Pass",
            Outcome::Low => "Review",
            Outcome::Medium | Outcome::High => "Fail",
            Outcome::Info => "Info",
            Outcome::Unknown => "Unknown",
        }
    }
}

pub const LABELS: [(&str, &str); 29] = [
    ("disk_encryption", "Disk encryption (FileVault)"),
    ("system_integrity", "System Integrity Protection"),
    ("sealed_system", "Sealed system volume"),
    ("app_checks", "App checks (Gatekeeper)"),
    ("firewall", "Firewall"),
    ("firewall_stealth", "Firewall stealth mode"),
    ("screen_lock_seconds", "Password after the screen locks"),
    ("automatic_login", "Automatic login"),
    ("guest_account", "Guest account"),
    ("administrator_account", "This account is an administrator"),
    ("update_checks", "Automatic update checks"),
    ("update_downloads", "Automatic update downloads"),
    ("security_responses", "Automatic security responses"),
    ("security_definitions", "Automatic security definitions"),
    ("pending_updates", "Updates waiting to install"),
    ("last_update_check", "Last update check"),
    ("os_version", "macOS version"),
    ("malware_definitions", "Malware definitions (XProtect)"),
    ("remote_login", "Remote login (SSH)"),
    ("screen_sharing", "Screen sharing"),
    ("file_sharing", "File sharing"),
    ("remote_apple_events", "Remote Apple events"),
    ("remote_management", "Remote management"),
    ("authorized_ssh_keys", "SSH keys allowed to sign in"),
    ("exposed_ssh_keys", "SSH key files open to other accounts"),
    ("redirected_protection_hosts", "Redirected update or security sites"),
    ("system_proxy", "System web proxy"),
    ("scheduled_jobs", "Scheduled jobs (cron)"),
    ("device_management", "Managed by an organization"),
];

pub fn label(check: &str) -> &str {
    LABELS.iter().find(|(id, _)| *id == check).map_or(check, |(_, label)| label)
}

/// Whole days between the last update check and the scan.
pub fn days_since(value: &Value, now: &str) -> Option<i64> {
    let then = timestamp(value.as_str()?).ok()?;
    Some((timestamp(now).ok()? - then).num_days())
}

pub fn outcome(check: &str, value: &Value, now: &str) -> Outcome {
    use Outcome::*;
    if value.is_null() {
        return Unknown;
    }
    let on = value == "on";
    let count = value.as_u64().unwrap_or(0);
    match check {
        "disk_encryption" | "app_checks" => if on { Pass } else { High },
        "system_integrity" => if on { Pass } else if value == "custom" { Medium } else { High },
        "sealed_system" | "firewall" => if on { Pass } else { Medium },
        "screen_lock_seconds" => match value.as_u64() {
            None => Medium,
            Some(0..=60) => Pass,
            Some(_) => Low,
        },
        "automatic_login" => if on { Medium } else { Pass },
        "guest_account" => if on { Low } else { Pass },
        // An absent preference means macOS uses its own default, which is on.
        "update_checks" | "security_responses" | "security_definitions" => if value == "off" { Medium } else { Pass },
        "update_downloads" => if value == "off" { Low } else { Pass },
        "pending_updates" => if count > 0 { Medium } else { Pass },
        "last_update_check" => match days_since(value, now) {
            None => Unknown,
            Some(days) if days > 14 => Medium,
            Some(_) => Pass,
        },
        "remote_login" | "screen_sharing" | "remote_apple_events" | "remote_management" => if on { Medium } else { Pass },
        "file_sharing" => if on { Low } else { Pass },
        "exposed_ssh_keys" => if count > 0 { Medium } else { Pass },
        "redirected_protection_hosts" => if count > 0 { High } else { Pass },
        "system_proxy" => if value == "off" { Pass } else { Low },
        "scheduled_jobs" => if count > 0 { Low } else { Pass },
        _ => Info,
    }
}

/// The value in plain words.
pub fn shown(check: &str, value: &Value) -> String {
    match (check, value) {
        (_, Value::Null) => "Could not be read".into(),
        ("screen_lock_seconds", Value::Number(n)) if n.as_u64() == Some(0) => "Required immediately".into(),
        ("screen_lock_seconds", Value::Number(n)) => format!("Required after {n} seconds"),
        ("screen_lock_seconds", _) => "Not required".into(),
        ("last_update_check", Value::String(s)) => s.replace('T', " ").trim_end_matches('Z').to_owned() + " UTC",
        (_, Value::Number(n)) => n.to_string(),
        (_, Value::String(s)) => match s.as_str() {
            "on" => "On".into(),
            "off" => "Off".into(),
            "default" => "On (macOS default)".into(),
            "custom" => "Partly off".into(),
            "automatic" => "Set by a configuration script".into(),
            "manual" => "Set manually".into(),
            other => other.to_owned(),
        },
        (_, other) => other.to_string(),
    }
}

/// Settings in the reading order of the report, with their record locators.
pub fn judged<'a>(posture: &Posture<'a>, now: &str) -> Vec<(usize, &'static str, &'static str, &'a Value, Outcome)> {
    LABELS
        .iter()
        .filter_map(|(id, label)| {
            let (locator, value) = posture.setting(id)?;
            Some((locator, *id, *label, value, outcome(id, value, now)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: &str = "2026-01-20T00:00:00Z";

    #[test]
    fn an_unread_setting_never_passes() {
        for (id, _) in LABELS {
            assert_eq!(outcome(id, &Value::Null, NOW), Outcome::Unknown, "{id}");
        }
        assert_eq!(outcome("last_update_check", &json!("garbled"), NOW), Outcome::Unknown);
    }

    #[test]
    fn thresholds() {
        let is = |id: &str, v: Value, o: Outcome| assert_eq!(outcome(id, &v, NOW), o, "{id} {v}");
        is("disk_encryption", json!("off"), Outcome::High);
        is("system_integrity", json!("custom"), Outcome::Medium);
        is("screen_lock_seconds", json!(60), Outcome::Pass);
        is("screen_lock_seconds", json!(61), Outcome::Low);
        is("screen_lock_seconds", json!("off"), Outcome::Medium);
        is("update_checks", json!("default"), Outcome::Pass);
        is("last_update_check", json!("2026-01-06T00:00:00Z"), Outcome::Pass);
        is("last_update_check", json!("2026-01-05T00:00:00Z"), Outcome::Medium);
        is("administrator_account", json!("on"), Outcome::Info);
    }
}
