//! Recognize specific security log signals without retaining message contents.
use regex::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;

/// Ordered as the Python `ASSESSMENTS` mapping; cases are reported in this order.
pub const SIGNALS: [&str; 3] = ["gatekeeper_block", "signature_failure", "security_service_fault"];

pub fn assessment(signal: &str) -> Value {
    match signal {
        "gatekeeper_block" => json!({
            "title": "Gatekeeper reported a block",
            "confidence": "High",
            "assessment": "macOS logged a blocked security assessment. This can happen during an expected installation, update, or app launch.",
            "severity": "low",
            "impact": "macOS stopped something from running. That is the protection working.",
            "next_step": "Compare the evidence time with recent installations and app launches.",
        }),
        "signature_failure" => json!({
            "title": "Application integrity validation failed",
            "confidence": "High",
            "assessment": "The application integrity service logged a validation failure. An invalid signature, trust configuration, or provisioning issue can cause this.",
            "severity": "low",
            "impact": "An app that fails this check may be damaged, changed or built for testing.",
            "next_step": "Check whether the time matches an expected app update or launch.",
        }),
        _ => json!({
            "title": "A security service reported a fault",
            "confidence": "Limited",
            "assessment": "A watched security service emitted a fault-level log. The available evidence leaves its cause and impact unknown.",
            "severity": "low",
            "impact": "A service that protects this Mac had a problem.",
            "next_step": "Review related messages in Console around the evidence time if the fault recurs.",
        }),
    }
}

struct Rule {
    signal: &'static str,
    indicator: &'static str,
    fragment: &'static str,
    prefix: &'static str,
    suffix: &'static str,
}

const SYSPOLICYD: &str = "/usr/libexec/syspolicyd";
const AMFID: &str = "/usr/libexec/amfid";

const RULES: [(&str, Rule); 5] = [
    (SYSPOLICYD, Rule {
        signal: "gatekeeper_block",
        indicator: "Gatekeeper rejection",
        fragment: "Terminating process due to Gatekeeper rejection:",
        prefix: "",
        suffix: "",
    }),
    (SYSPOLICYD, Rule {
        signal: "gatekeeper_block",
        indicator: "Gatekeeper evaluation reported was allowed = 0",
        fragment: "GK eval - was allowed: 0",
        prefix: "",
        suffix: r"(?:,|$)",
    }),
    (AMFID, Rule {
        signal: "signature_failure",
        indicator: "Signature validation failed",
        fragment: "signature validation failed",
        prefix: r"(?:AMFI: )?(?:code )?",
        suffix: r"\b",
    }),
    (AMFID, Rule {
        signal: "signature_failure",
        indicator: "Trust or authorization validation failed",
        fragment: "validation failed because of missing trust and/or authorization",
        prefix: "",
        suffix: r"\b",
    }),
    (AMFID, Rule {
        signal: "signature_failure",
        indicator: "Application integrity service returned an invalid-code error",
        fragment: " not valid: Error Domain=AppleMobileFileIntegrityError Code=",
        prefix: r"(?:<private>|/[^:\r\n]*)",
        suffix: r"-?\d+\b",
    }),
];

/// The process names the host must grant to the `macos-logs.observe` connection.
pub const PROCESSES: [&str; 2] = ["syspolicyd", "amfid"];

fn patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        RULES
            .iter()
            .map(|(_, rule)| {
                // Python `re.match` anchors at the start only; `$` also matches before a final newline.
                let suffix = rule.suffix.replace('$', r"(?:\n?\z)");
                let source = format!(
                    "(?i)^{}{}{}",
                    rule.prefix,
                    regex::escape(rule.fragment),
                    suffix
                );
                Regex::new(&source).expect("valid security log rule")
            })
            .collect()
    })
}

/// Retain only authored indicator text. Message arguments never enter evidence.
pub fn signal_for(image: &str, message: Option<&str>, level: Option<&str>) -> Option<(&'static str, &'static str)> {
    let mut known = false;
    for ((process, rule), pattern) in RULES.iter().zip(patterns()) {
        if *process != image {
            continue;
        }
        known = true;
        if message.is_some_and(|m| pattern.is_match(m)) {
            return Some((rule.signal, rule.indicator));
        }
    }
    if known && level == Some("Fault") {
        return Some(("security_service_fault", "macOS fault-level event"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_match_like_the_python_patterns() {
        assert_eq!(
            signal_for(SYSPOLICYD, Some("terminating process due to gatekeeper rejection: x"), None),
            Some(("gatekeeper_block", "Gatekeeper rejection"))
        );
        assert_eq!(
            signal_for(SYSPOLICYD, Some("GK eval - was allowed: 0, app"), None).unwrap().0,
            "gatekeeper_block"
        );
        assert_eq!(signal_for(SYSPOLICYD, Some("GK eval - was allowed: 01"), None), None);
        assert_eq!(
            signal_for(AMFID, Some("AMFI: code signature validation failed."), None).unwrap().1,
            "Signature validation failed"
        );
        assert_eq!(
            signal_for(AMFID, Some("/Applications/X.app/X not valid: Error Domain=AppleMobileFileIntegrityError Code=-423"), None).unwrap().1,
            "Application integrity service returned an invalid-code error"
        );
        assert_eq!(
            signal_for(AMFID, Some("unrelated"), Some("Fault")),
            Some(("security_service_fault", "macOS fault-level event"))
        );
        assert_eq!(signal_for("/usr/bin/other", Some("x"), Some("Fault")), None);
    }
}
