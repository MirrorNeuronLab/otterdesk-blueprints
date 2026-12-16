//! Public page collection through the agent-browser public skill (`vercel-labs/agent-browser`),
//! driven by the SDK's generic agent runner (`mirror-neuron:sdk/agent-runner`): the step's model
//! reads the skill's SKILL.md and chooses the commands, and the host runs only argument
//! vectors that start with the skill's `allowed-tools` (`agent-browser ...`), in a per-Job
//! browser profile. Page text is taken from the command output the agent recorded, not from
//! the model's reply, and the final address must still be a public research URL.
use crate::inputs::public_research_url;
use crate::mirror_neuron::sdk::agent_runner;
use crate::py;
use anyhow::{Result, bail};
use serde_json::{Value, json};

pub const SKILL: &str = "agent-browser";
/// The first install downloads a browser build.
const INSTALL_TIMEOUT_SECONDS: u64 = 900;
const MAX_STEPS: u64 = 8;

pub struct Browser {
    session: String,
    timeout_seconds: u64,
    max_chars: usize,
    installed: bool,
}

pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
}

impl Browser {
    pub fn new(session: &str, timeout_seconds: u64, max_chars: usize) -> Self {
        let session: String = session
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(48)
            .collect();
        Self { session: format!("mn-{session}"), timeout_seconds, max_chars, installed: false }
    }

    fn task(&self, url: &str) -> Value {
        let setup: Vec<Vec<&str>> = if self.installed { vec![] } else { vec![vec![SKILL, "install"]] };
        json!({
            "skill": SKILL,
            "goal": format!(
                "Open {url} with `--session {s}`, wait for the page to load, read its rendered \
                 text with `agent-browser --session {s} read`, get its title and final URL, then \
                 close the session. Visit no other address. Finish with the title and final URL.",
                s = self.session
            ),
            "context": {"url": url, "session": self.session},
            "result_schema": {
                "type": "object",
                "properties": {"url": {"type": "string"}, "title": {"type": "string"}},
                "required": ["url", "title"],
            },
            "max_steps": MAX_STEPS,
            "command_timeout_seconds": self.timeout_seconds,
            "setup": setup,
            "setup_timeout_seconds": INSTALL_TIMEOUT_SECONDS,
        })
    }

    /// Open one public page and read its rendered text. Unsafe links never reach the browser.
    pub fn fetch(&mut self, url: &str) -> Result<Page> {
        let url = public_research_url(url);
        if url.is_empty() {
            bail!("Only public HTTP(S) links without credentials are researched");
        }
        let raw = agent_runner::run_task(&self.task(&url).to_string()).map_err(anyhow::Error::msg)?;
        self.installed = true;
        let reply: Value = serde_json::from_str(&raw)?;
        page(&reply, &url, self.max_chars)
    }
}

/// The text of the last successful `read` the agent ran; the model only names title and URL.
fn page(reply: &Value, requested: &str, max_chars: usize) -> Result<Page> {
    let steps = reply["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
    let read = steps.iter().rev().find(|s| {
        s["observation"]["exit_code"] == json!(0)
            && s["argv"].as_array().is_some_and(|a| a.iter().any(|x| x == "read"))
    });
    let Some(read) = read else {
        bail!("agent-browser did not read {requested} ({})", py::text_or_empty(&reply["status"]));
    };
    let result = &reply["result"];
    let reported = public_research_url(&py::text_or_empty(&result["url"]));
    Ok(Page {
        url: if reported.is_empty() { requested.to_string() } else { reported },
        title: py::cut(py::text_or_empty(&result["title"]).trim(), 300),
        text: py::cut(py::text_or_empty(&read["observation"]["stdout"]).trim(), max_chars),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_text_comes_from_the_recorded_read_command() {
        let reply = json!({"status": "finished", "result": {"url": "https://example.com/", "title": "Example"},
            "steps": [
                {"argv": ["agent-browser", "--session", "mn-x", "read"], "observation": {"exit_code": 1, "stdout": "stale"}},
                {"argv": ["agent-browser", "--session", "mn-x", "read"], "observation": {"exit_code": 0, "stdout": "Real text"}},
                {"argv": ["agent-browser", "--session", "mn-x", "close"], "observation": {"exit_code": 0, "stdout": ""}},
            ]});
        let page = page(&reply, "https://example.com", 100).unwrap();
        assert_eq!((page.title.as_str(), page.text.as_str()), ("Example", "Real text"));
        let private = json!({"result": {"url": "http://127.0.0.1/", "title": "t"}, "steps": reply["steps"]});
        assert_eq!(super::page(&private, "https://example.com", 100).unwrap().url, "https://example.com");
        assert!(super::page(&json!({"status": "budget_exhausted", "steps": []}), "https://e.com", 10).is_err());
    }

    #[test]
    fn the_first_task_installs_the_browser_and_later_ones_do_not() {
        let mut browser = Browser::new("abc", 30, 1000);
        assert_eq!(browser.task("https://example.com")["setup"], json!([["agent-browser", "install"]]));
        browser.installed = true;
        assert_eq!(browser.task("https://example.com")["setup"], json!([]));
        assert!(browser.task("https://example.com")["goal"].as_str().unwrap().contains("--session mn-abc"));
    }
}
