//! Turn inspected facts into graded findings with a reason and a next step.
//! Every rule describes exposure. None of them establishes malicious intent.
use crate::posture::Posture;
use crate::settings::{self, Outcome};
use crate::store::{fingerprint, list};
use serde_json::{Value, json};

const NAMES_SHOWN: usize = 12;
const REFS_KEPT: usize = 40;
/// Apple services that normally accept connections, for example for AirDrop and AirPlay.
const APPLE_LISTENERS: [&str; 7] =
    ["AirPlay Receiver", "ControlCenter", "rapportd", "sharingd", "identityservicesd", "launchd", "ARDAgent"];

struct Finding {
    family: &'static str,
    severity: &'static str,
    title: String,
    found: String,
    impact: &'static str,
    next_step: &'static str,
    confidence: &'static str,
    refs: Vec<Value>,
}

/// "a, b and 3 more", so one finding stays readable for any number of items.
fn names(all: &[String]) -> String {
    let mut unique: Vec<&String> = Vec::new();
    for name in all {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    let shown = unique.iter().take(NAMES_SHOWN).map(|n| n.as_str()).collect::<Vec<_>>().join(", ");
    match unique.len().saturating_sub(NAMES_SHOWN) {
        0 => shown,
        rest => format!("{shown} and {rest} more"),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {many}") }
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

fn or_id<'a>(item: &'a Value, name: &str, id: &str) -> &'a str {
    Some(text(item, name)).filter(|n| !n.is_empty()).unwrap_or(text(item, id))
}

fn protection(p: &Posture, now: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut single = |check: &str, family, title: &str, found: String, impact, next_step| {
        let Some((locator, value)) = p.setting(check) else { return };
        let severity = match settings::outcome(check, value, now) {
            Outcome::High => "high",
            Outcome::Medium => "medium",
            Outcome::Low => "low",
            _ => return,
        };
        out.push(Finding { family, severity, title: title.into(), found, impact, next_step,
            confidence: "High", refs: vec![p.reference("settings", locator)] });
    };
    single("disk_encryption", "disk_encryption_off", "Your disk is not encrypted",
        "FileVault is off.".into(),
        "Anyone who has this Mac can read your files, even without your password.",
        "Open System Settings > Privacy & Security > FileVault and turn it on. Save the recovery key somewhere else.");
    single("system_integrity", "system_integrity_off", "macOS system protection is off",
        if p.is("system_integrity", "custom") { "System Integrity Protection is partly off.".into() }
        else { "System Integrity Protection is off.".into() },
        "Software with administrator access can change macOS itself and hide from security tools.",
        "Start up in macOS Recovery, open Terminal, run csrutil enable, then restart.");
    single("sealed_system", "sealed_system_off", "The macOS system volume is not sealed",
        "Authenticated root is off.".into(),
        "macOS cannot confirm at startup that its own files are unchanged.",
        "Start up in macOS Recovery, open Terminal, run csrutil authenticated-root enable, then restart.");
    single("app_checks", "app_checks_off", "macOS does not check the apps you open",
        "Gatekeeper is off.".into(),
        "A downloaded app can run even when Apple has not checked it or has blocked it.",
        "Open System Settings > Privacy & Security and choose to allow apps from the App Store and known developers.");
    single("automatic_login", "automatic_login_on", "This Mac opens without a password",
        "Automatic login is on.".into(),
        "Anyone who turns on this Mac gets into your account.",
        "Open System Settings > Users & Groups and set automatic login to Off.");
    single("guest_account", "guest_account_on", "Guests can use this Mac",
        "The guest account is on.".into(),
        "Someone without an account can use this Mac and its network connection.",
        "Open System Settings > Users & Groups and turn off the guest user if you don't need it.");
    let lock = p.setting("screen_lock_seconds").map(|(_, v)| settings::shown("screen_lock_seconds", v)).unwrap_or_default();
    single("screen_lock_seconds", "slow_screen_lock", "Your screen does not lock right away",
        format!("Password after the screen turns off: {}.", lock.to_lowercase()),
        "Someone nearby can use this Mac after you walk away.",
        "Open System Settings > Lock Screen and require a password immediately.");
    let pending = p.setting("pending_updates").and_then(|(_, v)| v.as_u64()).unwrap_or(0) as usize;
    single("pending_updates", "updates_pending", "Updates are waiting to install",
        format!("macOS lists {}.", plural(pending, "update", "updates")),
        "Updates often close security holes that attackers already use.",
        "Open System Settings > General > Software Update and install them.");
    let days = p.setting("last_update_check").and_then(|(_, v)| settings::days_since(v, now)).unwrap_or(0);
    single("last_update_check", "updates_stale", "This Mac has not checked for updates recently",
        format!("The last successful check was {days} days ago."),
        "You may be missing security fixes.",
        "Open System Settings > General > Software Update and check now.");
    let exposed = p.setting("exposed_ssh_keys").and_then(|(_, v)| v.as_u64()).unwrap_or(0) as usize;
    single("exposed_ssh_keys", "ssh_keys_exposed", "Other accounts can open your SSH keys",
        format!("{} in ~/.ssh can be opened by other accounts.", plural(exposed, "key file", "key files")),
        "A copied key can be used to sign in to your servers or code hosting.",
        "In Terminal, run chmod 600 on each private key in ~/.ssh.");
    let hosts = p.setting("redirected_protection_hosts").and_then(|(_, v)| v.as_u64()).unwrap_or(0) as usize;
    single("redirected_protection_hosts", "protection_sites_redirected", "Update or security sites are redirected",
        format!("The hosts file redirects {}.", plural(hosts, "Apple or security site", "Apple or security sites")),
        "Malware does this to block updates and security checks. Some people also do it on purpose to stop updates.",
        "Review /etc/hosts and remove entries you did not add.");
    single("system_proxy", "proxy_set", "Your web traffic goes through a proxy",
        if p.is("system_proxy", "automatic") { "A configuration script chooses a web proxy.".into() }
        else { "A web proxy is set.".into() },
        "The owner of a proxy can see which sites you visit. VPN, filter and work software also set one.",
        "Check that you recognize it in System Settings > Network > your connection > Details > Proxies.");
    let jobs = p.setting("scheduled_jobs").and_then(|(_, v)| v.as_u64()).unwrap_or(0) as usize;
    single("scheduled_jobs", "scheduled_jobs", "Commands run on a schedule",
        format!("Your account has {}.", plural(jobs, "cron job", "cron jobs")),
        "Unwanted software can use a schedule to start itself again.",
        "In Terminal, run crontab -l and check that you recognize each line.");
    out
}

/// Settings that share one cause and one fix become one finding.
fn grouped(p: &Posture, now: &str, checks: &[&str]) -> (Vec<String>, Vec<Value>, bool) {
    let (mut found, mut refs, mut medium) = (Vec::new(), Vec::new(), false);
    for check in checks {
        if let Some((locator, value)) = p.setting(check) {
            let outcome = settings::outcome(check, value, now);
            if matches!(outcome, Outcome::Low | Outcome::Medium | Outcome::High) {
                found.push(settings::label(check).to_owned());
                refs.push(p.reference("settings", locator));
                medium |= outcome != Outcome::Low;
            }
        }
    }
    (found, refs, medium)
}

fn updates_and_sharing(p: &Posture, now: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let (off, refs, medium) =
        grouped(p, now, &["update_checks", "security_responses", "security_definitions", "update_downloads"]);
    if !off.is_empty() {
        out.push(Finding { family: "automatic_updates_off", severity: if medium { "medium" } else { "low" },
            title: "Automatic updates are partly off".into(), found: format!("Off: {}.", off.join(", ")),
            impact: "Security fixes arrive late or not at all.",
            next_step: "Open System Settings > General > Software Update, open Automatic Updates and turn everything on.",
            confidence: "High", refs });
    }
    let (on, mut refs, medium) = grouped(p, now,
        &["remote_login", "screen_sharing", "remote_management", "remote_apple_events", "file_sharing"]);
    if !on.is_empty() {
        let mut found = format!("On: {}.", on.join(", "));
        if let Some((locator, keys)) = p.setting("authorized_ssh_keys").filter(|_| p.is("remote_login", "on")) {
            let keys = keys.as_u64().unwrap_or(0) as usize;
            if keys > 0 {
                found += &format!(" {} can sign in to your account.", plural(keys, "SSH key", "SSH keys"));
                refs.push(p.reference("settings", locator));
            }
        }
        out.push(Finding { family: "sharing_on", severity: if medium { "medium" } else { "low" },
            title: if medium { "Other computers can connect to this Mac".into() } else { "File sharing is on".into() },
            found, impact: "Someone who knows or guesses a password can reach this Mac over the network.",
            next_step: "Open System Settings > General > Sharing and turn off anything you don't use.",
            confidence: "High", refs });
    }
    out
}

fn network(p: &Posture) -> Vec<Finding> {
    let open: Vec<(usize, &Value)> = p
        .items("network_listeners")
        .filter(|(_, i)| !APPLE_LISTENERS.contains(&text(i, "process")))
        .collect();
    let listed = names(&open.iter().map(|(_, i)| format!("{} (port {})", text(i, "process"), i["port"])).collect::<Vec<_>>());
    let mut refs: Vec<Value> = open.iter().map(|(l, _)| p.reference("network_listeners", *l)).collect();
    if p.is("firewall", "off") {
        if let Some((locator, _)) = p.setting("firewall") {
            refs.insert(0, p.reference("settings", locator));
        }
        let found = if open.is_empty() { "The firewall is off.".into() }
            else { format!("The firewall is off, and other devices can reach {}: {listed}.", plural(open.len(), "open port", "open ports")) };
        return vec![Finding { family: "firewall_off", severity: "medium", title: "The firewall is off".into(), found,
            impact: "On a shared or public network, other devices can connect to programs that listen on this Mac.",
            next_step: "Open System Settings > Network > Firewall and turn it on. Then close programs you don't need from the list.",
            confidence: "High", refs }];
    }
    if open.is_empty() {
        return vec![];
    }
    vec![Finding { family: "open_ports", severity: "low", title: "Programs accept connections from other devices".into(),
        found: format!("{}: {listed}.", plural(open.len(), "open port", "open ports")),
        impact: "Each open port is a way in if the program has a security problem.",
        next_step: "Quit the programs you don't recognize or don't need. Allow only trusted ones in System Settings > Network > Firewall > Options.",
        confidence: "High", refs }]
}

struct Rule {
    family: &'static str,
    severity: &'static str,
    title: &'static str,
    impact: &'static str,
    next_step: &'static str,
    confidence: &'static str,
}

const REMOTE_CODE: Rule = Rule { family: "startup_remote_code", severity: "high",
    title: "A startup item downloads or decodes code",
    impact: "Malware often uses this to install itself again and to change what it does.",
    next_step: "If you don't recognize it, disconnect from the network and have it checked before you delete the listed file.",
    confidence: "Medium" };
const BROKEN_SEAL: Rule = Rule { family: "startup_changed_after_signing", severity: "high",
    title: "A startup program changed after it was signed",
    impact: "Something edited or damaged this program, and it still starts by itself.",
    next_step: "Reinstall the app it belongs to from the developer's site. If you don't recognize it, have it checked.",
    confidence: "High" };
const REPLACEABLE: Rule = Rule { family: "startup_replaceable", severity: "high",
    title: "A startup program can be replaced without your approval",
    impact: "Any software you run could swap this program and have it start automatically, possibly with full control.",
    next_step: "Update or reinstall the app it belongs to, or remove it if you no longer use it.",
    confidence: "Medium" };
const UNUSUAL_PLACE: Rule = Rule { family: "startup_unusual_place", severity: "high",
    title: "A startup program runs from a temporary or shared folder",
    impact: "Normal apps don't start from these folders. Malware often does.",
    next_step: "If you don't recognize it, don't open it. Have it checked before you delete the listed file.",
    confidence: "Medium" };
const HIDDEN_PLACE: Rule = Rule { family: "startup_hidden_place", severity: "medium",
    title: "A startup program runs from a hidden folder",
    impact: "Hidden folders keep unwanted software out of sight. Developer tools use them too.",
    next_step: "Check that you installed it. If you didn't, turn it off in System Settings > General > Login Items & Extensions.",
    confidence: "Medium" };
const UNSIGNED: Rule = Rule { family: "startup_unsigned", severity: "medium",
    title: "A startup program has no known developer",
    impact: "macOS cannot tell who made it, and it starts by itself.",
    next_step: "Check that you installed it. If you didn't, turn it off in System Settings > General > Login Items & Extensions.",
    confidence: "High" };
const PACKAGE: Rule = Rule { family: "startup_package_manager", severity: "low",
    title: "Command line packages start automatically",
    impact: "Homebrew and similar tools don't sign programs with a developer's name.",
    next_step: "Stop the services you don't use, for example with brew services stop.",
    confidence: "High" };
const SCRIPT: Rule = Rule { family: "startup_script", severity: "low",
    title: "Scripts start automatically",
    impact: "A script has no signature, so changes to it go unnoticed.",
    next_step: "Check that you recognize each one in System Settings > General > Login Items & Extensions.",
    confidence: "High" };
const LEFTOVER: Rule = Rule { family: "startup_leftover", severity: "low",
    title: "Startup items point to missing programs",
    impact: "These are usually left over from a removed app. Another program could be put in the empty place.",
    next_step: "Delete the listed files if you removed the app.",
    confidence: "High" };

/// The most serious rule for a startup item, so each item appears in one finding.
fn startup_rule(item: &Value) -> Option<&'static Rule> {
    let yes = |key: &str| item[key] == true;
    let place = text(item, "location");
    let signed = matches!(text(item, "signature"), "developer_id" | "app_store" | "apple") && !yes("runs_script");
    if yes("downloads_code") || yes("encoded_code") {
        Some(&REMOTE_CODE)
    } else if item["seal"] == "invalid" {
        Some(&BROKEN_SEAL)
    } else if yes("replaceable") {
        Some(&REPLACEABLE)
    } else if text(item, "program").is_empty() {
        None // Nothing to run. The plist only registers a name, or it could not be read.
    } else if !signed && matches!(place, "temporary" | "shared" | "downloads") {
        Some(&UNUSUAL_PLACE)
    } else if yes("inline_code") {
        Some(&SCRIPT)
    } else if !yes("program_found") {
        Some(&LEFTOVER)
    } else if signed {
        None
    } else if place == "hidden" {
        Some(&HIDDEN_PLACE)
    } else if yes("runs_script") {
        Some(&SCRIPT)
    } else if place == "package_manager" {
        Some(&PACKAGE)
    } else {
        Some(&UNSIGNED)
    }
}

const APP_UNSIGNED: Rule = Rule { family: "app_unsigned", severity: "medium",
    title: "Some apps have no known developer",
    impact: "macOS cannot tell who made these apps or whether someone changed them.",
    next_step: "Keep only the ones you built or trust. Replace the others with a version from the App Store or the developer.",
    confidence: "High" };
const APP_OTHER: Rule = Rule { family: "app_unusual_certificate", severity: "low",
    title: "Some apps use an unusual certificate",
    impact: "They were signed for testing or by an organization instead of for public release.",
    next_step: "Check that you know where each one came from.",
    confidence: "High" };

fn app_rule(item: &Value) -> Option<&'static Rule> {
    match text(item, "signature") {
        "unsigned" | "ad_hoc" => Some(&APP_UNSIGNED),
        "development" | "other_certificate" => Some(&APP_OTHER),
        _ => None, // An unknown signature is a coverage gap.
    }
}

const EXTENSION_SIDELOADED: Rule = Rule { family: "extension_outside_store", severity: "high",
    title: "A browser extension from outside the store has wide access",
    impact: "It can read or change what you do on websites, and no store reviewed it.",
    next_step: "Remove it from your browser's extensions page unless you or your organization installed it.",
    confidence: "Medium" };
const EXTENSION_UNKNOWN: Rule = Rule { family: "extension_unreviewed", severity: "medium",
    title: "A browser extension came from outside the store",
    impact: "No store reviewed it.",
    next_step: "Remove it from your browser's extensions page unless you or your organization installed it.",
    confidence: "Medium" };
const EXTENSION_WIDE: Rule = Rule { family: "extension_every_site", severity: "low",
    title: "Browser extensions can read every site you visit",
    impact: "If one is sold or hacked, it can see passwords, mail and banking pages.",
    next_step: "Remove the ones you don't use. Limit the others to certain sites on your browser's extensions page.",
    confidence: "High" };

fn extension_rule(item: &Value) -> Option<&'static Rule> {
    let wide = item["every_site"] == true;
    if item["from_store"] == true {
        return wide.then_some(&EXTENSION_WIDE);
    }
    Some(if wide || !list(&item["sensitive_access"]).is_empty() { &EXTENSION_SIDELOADED } else { &EXTENSION_UNKNOWN })
}

/// Group a section's items by the rule they match.
fn software(p: &Posture, key: &str, rule: fn(&Value) -> Option<&'static Rule>, name: fn(&Value) -> String) -> Vec<Finding> {
    let mut groups: Vec<(&'static Rule, Vec<(usize, &Value)>)> = Vec::new();
    for (locator, item) in p.items(key) {
        if let Some(rule) = rule(item) {
            match groups.iter_mut().find(|(r, _)| r.family == rule.family) {
                Some((_, items)) => items.push((locator, item)),
                None => groups.push((rule, vec![(locator, item)])),
            }
        }
    }
    groups
        .into_iter()
        .map(|(rule, items)| Finding {
            family: rule.family,
            severity: rule.severity,
            title: rule.title.into(),
            found: format!("{}.", names(&items.iter().map(|(_, i)| name(i)).collect::<Vec<_>>())),
            impact: rule.impact,
            next_step: rule.next_step,
            confidence: rule.confidence,
            refs: items.iter().map(|(l, _)| p.reference(key, *l)).collect(),
        })
        .collect()
}

/// Changes that matter even when the item itself matches no rule.
fn changed(p: &Posture, changes: &Value) -> Vec<Finding> {
    let find = |kind: &str| -> Vec<&Value> {
        list(&changes["items"]).iter().filter(|c| c["alert"] == kind).collect()
    };
    let refs = |items: &[&Value]| -> Vec<Value> {
        items.iter().filter_map(|c| Some(p.reference(c["section"].as_str()?, c["locator"].as_u64()? as usize))).collect()
    };
    let named = |items: &[&Value]| names(&items.iter().map(|c| text(c, "name").to_owned()).collect::<Vec<_>>());
    let mut out = Vec::new();
    let signer = find("signer");
    if !signer.is_empty() {
        out.push(Finding { family: "signer_changed", severity: "medium", title: "Software changed its developer".into(),
            found: format!("Signed by someone else since your last scan: {}.", named(&signer)),
            impact: "This is normal when an app is sold. It can also mean that a copy replaced the original.",
            next_step: "Check that the developer named under Software is the one you expect.",
            confidence: "High", refs: refs(&signer) });
    }
    let added = find("starts_automatically");
    if !added.is_empty() {
        out.push(Finding { family: "new_automatic_software", severity: "low", title: "New software starts automatically".into(),
            found: format!("New since your last scan: {}.", named(&added)),
            impact: "Unwanted software usually adds itself here to stay on a Mac.",
            next_step: "Check that you installed something that explains each one.",
            confidence: "High", refs: refs(&added) });
    }
    out
}

pub fn assess(p: &Posture, scan: &Value, changes: &Value, now: &str) -> Vec<Value> {
    let mut findings = protection(p, now);
    findings.extend(updates_and_sharing(p, now));
    findings.extend(network(p));
    findings.extend(software(p, "startup_items", startup_rule, |i| text(i, "label").to_owned()));
    findings.extend(software(p, "browser_extensions", extension_rule,
        |i| format!("{} ({})", or_id(i, "name", "id"), text(i, "browser"))));
    findings.extend(software(p, "applications", app_rule, |i| text(i, "name").to_owned()));
    findings.extend(changed(p, changes));
    findings
        .into_iter()
        .map(|f| {
            json!({
                "case_id": format!("case-{}", &fingerprint(&json!([scan["host_epoch_id"], scan["scan_id"], f.family]))[..24]),
                "pattern_family": f.family,
                "severity": f.severity,
                "title": f.title,
                "assessment": f.found,
                "impact": f.impact,
                "next_step": f.next_step,
                "confidence": f.confidence,
                "scope": crate::posture::SCOPE,
                "review_state": "open",
                "status": "MATCHED",
                "malicious_intent": "not_established",
                "matched_records": f.refs.len(),
                "evidence_refs": f.refs.into_iter().take(REFS_KEPT).collect::<Vec<_>>(),
            })
        })
        .collect()
}

pub fn rank(severity: &Value) -> usize {
    ["high", "medium", "low"].iter().position(|s| severity == s).unwrap_or(3)
}

/// The overall rating is the most serious finding. It is not a score.
pub fn rating(cases: &[Value], p: &Posture, now: &str, complete: bool) -> Value {
    let count = |severity: &str| cases.iter().filter(|c| c["severity"] == severity).count();
    let (high, medium, low) = (count("high"), count("medium"), count("low"));
    let judged = settings::judged(p, now);
    let results = |label: &str| judged.iter().filter(|(.., o)| o.label() == label).count();
    let level = match (high, medium) {
        (1.., _) => "high",
        (0, 1..) => "medium",
        // Without the settings, a short list of findings says little about the Mac.
        _ if !p.available("settings") => "unknown",
        _ => "low",
    };
    json!({
        "level": level,
        "counts": {"high": high, "medium": medium, "low": low},
        "settings": {"passed": results("Pass"), "failed": results("Fail"), "review": results("Review"), "unknown": results("Unknown")},
        "coverage_complete": complete,
        "basis": "most_serious_finding",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::posture::tests::{REVISION, scan};

    const NOW: &str = "2026-01-10T00:00:00Z";

    fn cases(sections: Value) -> Vec<Value> {
        let scan = scan(sections);
        assess(&Posture::new(&scan, &REVISION), &scan, &json!({"items": []}), NOW)
    }

    fn families(sections: Value) -> Vec<(String, String)> {
        cases(sections).iter().map(|c| (text(c, "pattern_family").into(), text(c, "severity").into())).collect()
    }

    fn startup(extra: Value) -> Value {
        let mut item = json!({"scope": "user_agent", "file": "~/a.plist", "label": "a", "program": "/Applications/A",
            "program_found": true, "location": "applications", "signature": "developer_id", "seal": "valid"});
        item.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"startup_items": [item]})
    }

    fn one(sections: Value) -> (String, String) {
        let mut found = families(sections);
        assert!(found.len() <= 1, "{found:?}");
        found.pop().unwrap_or_default()
    }

    #[test]
    fn startup_items_match_their_most_serious_rule() {
        let is = |extra: Value, family: &str, severity: &str| {
            assert_eq!(one(startup(extra.clone())), (family.into(), severity.into()), "{extra}");
        };
        is(json!({}), "", "");
        is(json!({"program": "", "program_found": false, "signature": "unknown"}), "", "");
        is(json!({"runs_script": true, "inline_code": true, "downloads_code": true, "location": "system"}), "startup_remote_code", "high");
        is(json!({"seal": "invalid"}), "startup_changed_after_signing", "high");
        is(json!({"replaceable": true}), "startup_replaceable", "high");
        is(json!({"location": "temporary", "signature": "ad_hoc"}), "startup_unusual_place", "high");
        is(json!({"location": "shared"}), "", "");
        is(json!({"location": "shared", "runs_script": true, "signature": "unknown"}), "startup_unusual_place", "high");
        is(json!({"location": "hidden", "signature": "unsigned"}), "startup_hidden_place", "medium");
        is(json!({"signature": "ad_hoc"}), "startup_unsigned", "medium");
        is(json!({"signature": "ad_hoc", "location": "package_manager"}), "startup_package_manager", "low");
        is(json!({"runs_script": true, "signature": "unknown"}), "startup_script", "low");
        is(json!({"program_found": false, "signature": "unknown"}), "startup_leftover", "low");
        // A plist can say Disabled while launchd has it enabled, so the rule still applies.
        is(json!({"disabled": true, "signature": "unsigned"}), "startup_unsigned", "medium");
    }

    #[test]
    fn extensions_are_graded_by_origin_and_reach() {
        let is = |store: bool, wide: bool, access: Value, family: &str| {
            let item = json!({"browser": "Chrome", "id": "x", "name": "", "from_store": store, "every_site": wide, "sensitive_access": access});
            assert_eq!(one(json!({"browser_extensions": [item]})).0, family);
        };
        is(true, false, json!(["cookies"]), "");
        is(true, true, json!([]), "extension_every_site");
        is(false, false, json!([]), "extension_unreviewed");
        is(false, false, json!(["nativeMessaging"]), "extension_outside_store");
        is(false, true, json!([]), "extension_outside_store");
    }

    #[test]
    fn open_ports_join_the_firewall_finding() {
        let ports = json!([{"process": "tool", "port": 80}, {"process": "rapportd", "port": 49152}]);
        let off = cases(json!({"network_listeners": ports, "settings": [{"check": "firewall", "value": "off"}]}));
        assert_eq!(off.len(), 1);
        assert_eq!(off[0]["pattern_family"], "firewall_off");
        assert_eq!(off[0]["evidence_refs"].as_array().unwrap().len(), 2);
        assert!(text(&off[0], "assessment").contains("tool (port 80)") && !text(&off[0], "assessment").contains("rapportd"));
        assert_eq!(one(json!({"network_listeners": ports, "settings": [{"check": "firewall", "value": "on"}]})).0, "open_ports");
    }

    #[test]
    fn related_settings_become_one_finding() {
        let found = cases(json!({"settings": [
            {"check": "remote_login", "value": "on"}, {"check": "file_sharing", "value": "on"},
            {"check": "authorized_ssh_keys", "value": 2}, {"check": "update_downloads", "value": "off"}]}));
        let by: Vec<_> = found.iter().map(|c| (text(c, "pattern_family"), text(c, "severity"))).collect();
        assert_eq!(by, [("automatic_updates_off", "low"), ("sharing_on", "medium")]);
        assert!(text(&found[1], "assessment").ends_with("2 SSH keys can sign in to your account."));
    }

    #[test]
    fn unread_facts_create_no_finding_and_no_clean_rating() {
        let scan = json!({"sources": crate::posture::sources(None, "e", NOW, NOW)});
        let posture = Posture::new(&scan, &REVISION);
        assert!(assess(&posture, &scan, &json!({"items": []}), NOW).is_empty());
        assert_eq!(rating(&[], &posture, NOW, false)["level"], "unknown");
    }

    #[test]
    fn the_rating_is_the_most_serious_finding() {
        let scan = scan(json!({"settings": [{"check": "firewall", "value": "on"}, {"check": "app_checks", "value": null}]}));
        let posture = Posture::new(&scan, &REVISION);
        let level = |cases: Value| rating(cases.as_array().unwrap(), &posture, NOW, true)["level"].clone();
        assert_eq!(level(json!([])), "low");
        assert_eq!(level(json!([{"severity": "low"}, {"severity": "medium"}])), "medium");
        assert_eq!(level(json!([{"severity": "medium"}, {"severity": "high"}])), "high");
        let settings = rating(&[], &posture, NOW, true)["settings"].clone();
        assert_eq!(settings, json!({"passed": 1, "failed": 0, "review": 0, "unknown": 1}));
    }

    #[test]
    fn long_lists_are_shortened_once() {
        let many: Vec<String> = (0..15).map(|i| format!("n{i}")).chain(["n0".into()]).collect();
        assert!(names(&many).ends_with("n11 and 3 more"));
    }
}
