"""Run the Mac security investigator end to end in Wasmtime with test-owned skill providers."""
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from types import SimpleNamespace

import pytest

from mn_sdk.common.committed_artifacts import CommittedJsonStore
from wit_workflow_fixture import invoke_phase
from workspace_paths import companion_workspace

CATALOG = Path(__file__).resolve().parents[1]
ROOT = CATALOG / "mac_security_investigator"
WORKSPACE = companion_workspace(CATALOG)
EPOCH = "mac-logs-" + "0" * 64
STEPS = ("capture_mac_evidence", "reconcile_evidence_history",
         "investigate_temporal_behavior", "publish_security_review")


@pytest.fixture(scope="module")
def prepared(tmp_path_factory):
    runner = os.environ.get("MN_WASMTIME_HOST_BIN", "mn-wasmtime-runner")
    if shutil.which(runner) is None:
        pytest.skip("Install the MirrorNeuron Wasmtime runner to exercise the prepared workflow")
    sdk = os.environ.get("MN_SDK_BIN") or shutil.which("mn-sdk") or WORKSPACE / "mn-sdk/rust/target/debug/mn-sdk"
    if shutil.which(sdk) is None:
        pytest.skip("Install the native mn-sdk to prepare the Mac Wasm blueprint")
    output = tmp_path_factory.mktemp("mac") / "bundle"
    done = subprocess.run([sdk, "prepare", ROOT, output, "--skills", WORKSPACE / "mn-skills"],
                          capture_output=True, check=False, text=True, timeout=120)
    assert done.returncode == 0, done.stderr
    manifest = json.loads(done.stdout)["manifest"]
    configs = {node["node_id"].split("__")[0]: node["config"] for node in manifest["agents"]["nodes"]
               if node.get("config", {}).get("runner_module")}
    return manifest, configs, output / "payloads"


def _line(stamp, image, message, level="Default"):
    return json.dumps({"timestamp": stamp.strftime("%Y-%m-%d %H:%M:%S.%f+0000"), "processImagePath": image,
                       "eventMessage": message, "messageType": level, "subsystem": "com.apple.syspolicy",
                       "category": "exec"}).encode()


def _log_stream():
    base = datetime.now(timezone.utc) + timedelta(milliseconds=2)
    lines = [
        _line(base, "/usr/libexec/syspolicyd", "Terminating process due to Gatekeeper rejection: /Users/me/secret.app"),
        _line(base + timedelta(milliseconds=5), "/usr/libexec/amfid",
              "/Applications/X.app/X not valid: Error Domain=AppleMobileFileIntegrityError Code=-423"),
        _line(base + timedelta(milliseconds=9), "/usr/libexec/amfid", "unrelated detail", "Fault"),
        _line(base + timedelta(milliseconds=9), "/usr/libexec/amfid", "unrelated detail", "Fault"),
        b'{"not": "a log event"}',
    ]
    return {"availability": "available", "enumeration": "complete", "gaps": [], "data": b"\n".join(lines) + b"\n"}


def _posture():
    """One exposed Mac, as the posture skill reports it. Paths and names are synthetic."""
    def section(items, availability="available", gaps=()):
        return {"availability": availability, "items": items, "gaps": list(gaps),
                "enumeration": "unknown" if availability != "available" else "partial" if gaps else "complete"}

    settings = {"disk_encryption": "off", "system_integrity": "on", "app_checks": "on", "firewall": "off",
                "update_checks": "default", "security_responses": "on", "remote_login": "on",
                "authorized_ssh_keys": 1, "screen_lock_seconds": 300, "administrator_account": "on",
                "os_version": "27.3 (26A1)", "guest_account": None}
    signed = {"signature": "developer_id", "signer": "Example, Inc.", "team": "ABCDE12345"}
    startup = {"scope": "user_agent", "program_found": True, "runs_script": False, "inline_code": False,
               "downloads_code": False, "encoded_code": False, "replaceable": False, "seal": "valid", **signed}
    return {"started_at": "2026-01-01T00:00:00.000000Z", "ended_at": "2026-01-01T00:00:01.000000Z", "sections": {
        "settings": section([{"check": k, "value": v, **({} if v is not None else {"reason": "permission_denied"})}
                             for k, v in settings.items()], gaps=["permission_denied"]),
        "startup_items": section([
            {**startup, "label": "com.example.updater", "file": "~/Library/LaunchAgents/com.example.updater.plist",
             "program": "/Applications/Example.app/Contents/MacOS/updater", "location": "applications"},
            {**startup, "label": "com.<b>odd</b>.agent", "file": "~/Library/LaunchAgents/odd.plist", "program": "/bin/sh",
             "location": "system", "runs_script": True, "inline_code": True, "downloads_code": True,
             "signature": "unknown", "signer": "", "team": "", "seal": "not_checked"}]),
        "applications": section([{"name": "Example", "path": "/Applications/Example.app", "bundle_id": "com.example",
                                  "version": "1.0", **signed}]),
        "browser_extensions": section([], "denied", ["permission_denied"]),
        "system_extensions": section([]),
        "network_listeners": section([{"process": "example-server", "port": 8080, "every_network": True}]),
    }}


class Host:
    """Native skill providers bound to one Job, as the executor would install them."""

    def __init__(self, tmp_path, monkeypatch, run_dir):
        sys.path.insert(0, str(WORKSPACE / "mn-sdk/python/wit/local_connections"))
        import mn_wit_local_connections as connections
        import mn_macos_logs_skill

        self.observations = 0
        self.inspections = 0
        self.posture = _posture()
        self.state = {"etag": None, "value": None}
        self.response = None

        def observe_unified_logs(**kwargs):
            assert kwargs["processes"] == connections.SECURITY_LOG_PROCESSES
            assert kwargs["message_types"] == ("fault",)
            self.observations += 1
            # Events arrive during the observation window.
            self.response = _log_stream()
            time.sleep(0.05)
            return self.response

        monkeypatch.setattr(mn_macos_logs_skill, "observe_unified_logs", observe_unified_logs)
        monkeypatch.setattr(connections, "_admitted", lambda invocation: None)
        monkeypatch.setattr(connections, "_host_epoch", lambda: EPOCH)
        self.connections = connections
        self.store = CommittedJsonStore(run_dir)
        self.job = tmp_path / "job-data"
        self.job.mkdir()
        self.indexed = []

    def invocation(self, skill, operation):
        host = self

        class Invocation(SimpleNamespace):
            job_data_write = True

            def read_json(self, reference):
                return host.store.read(reference)

            def job_directory(self):
                return host.job

            def connect(self):
                return host.connections.security_logs(self)

        return Invocation(skill=skill, operation=operation)

    def __call__(self, op, args):
        from mn_macos_logs_skill import wit as logs
        from mn_temporal_graph_skill import wit as temporal
        from mn_web_report_skill import wit as web

        arguments = json.loads(args[0])
        if op == "skill.macos-logs.observe":
            return logs.observe(self.invocation("macos-logs", "observe"), **arguments)
        if op == "skill.macos-posture.inspect":
            assert arguments == {}
            self.inspections += 1
            if self.posture is None:
                raise ValueError("native_skill_unavailable")
            return self.posture
        if op == "skill.workflow-context.read-state":
            assert arguments == {"key": "posture-baseline"}
            return self.state
        if op == "skill.workflow-context.save-state":
            # The SDK's rule: a writer names the version it read, and a retry is a no-op.
            value = self.store.read(arguments["value_ref"])
            assert arguments["value_ref"]["kind"] == "job_state"
            etag = hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()
            if self.state["etag"] != etag:
                if self.state["etag"] != arguments["expected_etag"]:
                    raise ValueError("job state changed since it was read")
                self.state = {"etag": etag, "value": value}
            return {"etag": etag}
        if op == "skill.temporal-graph.ingest-scan":
            return temporal.ingest_scan(self.invocation("temporal-graph", "ingest-scan"), **arguments)
        if op == "skill.temporal-graph.assertions":
            return temporal.assertions(self.invocation("temporal-graph", "assertions"), **arguments)
        if op == "skill.web-report.render":
            return web.render(**arguments)
        if op == "skill.workflow-context.index-document":
            self.indexed.extend(arguments["documents"])
            return {"status": "indexed", "documents": [
                {"name": d["name"], "markdown_sha256": d["content_ref"]["sha256"], "document": {"revision": "r1"}}
                for d in arguments["documents"]]}
        raise ValueError("Unbound test service " + op)


def _run(prepared, tmp_path, monkeypatch, *, text_memory=True, host=None, run="run-mac-1", posture=True):
    _, configs, bundle = prepared
    run_dir = tmp_path / run
    run_dir.mkdir()
    if host is None:
        host = Host(tmp_path, monkeypatch, run_dir)
    host.store = CommittedJsonStore(run_dir)
    if not posture:
        host.posture = None
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": run}
    results, previous = {}, None
    for step in STEPS:
        config = {**configs[step]}
        config["wasm_config"] = {**config["wasm_config"], "text_memory_enabled": text_memory}
        payload = {} if previous is None else {"previous": previous}
        previous = results[step] = invoke_phase(config, payload, environment, service=host, timeout=60)
    return host, CommittedJsonStore(run_dir), results, configs, environment


def test_compiled_workflow_runs_every_step_in_wasmtime(prepared):
    manifest, configs, _ = prepared
    assert set(configs) == set(STEPS)
    assert all(c["runner_module"] == "MirrorNeuron.Runner.Wasmtime" for c in configs.values())
    grants = {step: set(c["wasm_capabilities"]) for step, c in configs.items()}
    reading = {"skill.macos-logs.observe", "skill.macos-posture.inspect"}
    assert grants["capture_mac_evidence"] >= reading
    # Only the first step can read the Mac, and only the last can move the baseline.
    assert not any(reading & grants[step] for step in STEPS[1:])
    assert [s for s in STEPS if "skill.workflow-context.save-state" in grants[s]] == ["publish_security_review"]
    assert manifest["requirements"]["os"] == "darwin"
    # Core observes the pending native operation asynchronously, retaining
    # normal guest liveness and the complete worker's five-minute deadline.
    capture = configs["capture_mac_evidence"]
    assert capture["agent_beacon_required"]
    assert capture["beacon_timeout_ms"] == 45000
    assert capture["timeout_seconds"] == 300


def _families(store):
    return [(c["severity"], c["pattern_family"]) for c in store.read_path("analysis.json")["cases"]]


def test_scan_publishes_rated_findings_and_replays(prepared, tmp_path, monkeypatch):
    host, store, results, configs, environment = _run(prepared, tmp_path, monkeypatch)
    # Most serious first. The open port joins the firewall finding instead of repeating it.
    assert _families(store) == [
        ("high", "disk_encryption_off"), ("high", "startup_remote_code"),
        ("medium", "sharing_on"), ("medium", "firewall_off"),
        ("low", "slow_screen_lock"), ("low", "gatekeeper_block"),
        ("low", "signature_failure"), ("low", "security_service_fault")]
    published = store.read(store.read(results["publish_security_review"])["final_artifact"])
    risk = published["risk"]
    assert (risk["level"], risk["counts"], risk["coverage_complete"]) == (
        "high", {"high": 2, "medium": 2, "low": 4}, False)
    assert risk["settings"]["unknown"] == 1
    assert published["remediation_performed"] is False
    assert {c["malicious_intent"] for c in published["cases"]} == {"not_established"}
    assert all(c["next_step"] and c["impact"] and c["evidence_refs"] for c in published["cases"])

    # Every finding resolves to a retained record in this scan.
    evidence = store.read_path("evidence.json")
    assert {item["status"] for item in evidence.values()} == {"retained"}
    from mn_temporal_graph_skill import fingerprint
    firewall = next(c for c in published["cases"] if c["pattern_family"] == "firewall_off")
    assert [evidence[fingerprint(r)]["record"]["fields"] for r in firewall["evidence_refs"]] == [
        {"check": "firewall", "value": "off"}, {"process": "example-server", "port": 8080, "every_network": True}]

    document = published["report_document"]
    assert [s["title"] for s in document["sections"]] == [
        "Assessment", "Changes", "Settings", "Software", "Security events", "Coverage"]
    markdown = (store.run_dir / "report.md").read_text()
    assert "High risk" in markdown and "Blocked by macOS" in markdown and "This is the first scan" in markdown
    html = (store.run_dir / "web/index.html").read_text()
    assert "<html" in html.lower() and "<b>odd</b>" not in html  # Names on the Mac are untrusted.
    assert "secret" not in json.dumps(store.read_path("scan_batch.json"))

    # Chat's index receives log events only. The inventory stays in the saved evidence.
    graph = store.read_path("context_graph.json")
    assert graph["status"] == "ready" and len(graph["assertion_receipts"]) == len(host.indexed) == 3
    indexed = "".join((store.run_dir / d["content_ref"]["path"]).read_text() for d in host.indexed)
    assert "example-server" not in indexed and "posture" not in indexed

    # A retried capture replays its committed scan instead of reading the Mac again.
    again = invoke_phase(configs["capture_mac_evidence"], {}, environment, service=host, timeout=60)
    assert again == results["capture_mac_evidence"] and (host.observations, host.inspections) == (1, 1)
    # A retried publication reuses the sealed assessment and leaves the baseline alone.
    saved = dict(host.state)
    replay = invoke_phase(configs["publish_security_review"], {"previous": results["investigate_temporal_behavior"]},
                          environment, service=host, timeout=60)
    assert replay == results["publish_security_review"] and host.state == saved


def test_second_scan_reports_what_changed(prepared, tmp_path, monkeypatch):
    host, first, results, configs, environment = _run(prepared, tmp_path, monkeypatch)
    assert first.read_path("analysis.json")["changes"]["status"] == "first_scan"
    sections = host.posture["sections"]
    values = {item["check"]: item for item in sections["settings"]["items"]}
    values["disk_encryption"]["value"] = "on"
    sections["applications"]["items"][0].update(signer="Someone Else", team="ZZZZZ99999", version="2.0")
    sections["startup_items"]["items"][1:] = [
        {**sections["startup_items"]["items"][0], "label": "com.new.agent", "file": "~/Library/LaunchAgents/new.plist"}]
    host, second, *_ = _run(prepared, tmp_path, monkeypatch, host=host, run="run-mac-2")
    changes = second.read_path("analysis.json")["changes"]
    assert changes["status"] == "ready" and changes["compared_with"]
    assert [(c["change"], c["section"], c["name"]) for c in changes["items"]] == [
        ("Changed", "settings", "Disk encryption (FileVault)"), ("New", "startup_items", "com.new.agent"),
        ("Removed", "startup_items", "com.<b>odd</b>.agent"), ("Changed", "applications", "Example")]
    found = _families(second)
    assert ("medium", "signer_changed") in found and ("low", "new_automatic_software") in found
    assert not any(severity == "high" for severity, _ in found)
    assert second.read_path("final_artifact.json")["risk"]["level"] == "medium"

    # A late retry of the first run cannot replace the newer baseline or change its own report.
    newest = dict(host.state)
    host.store = first
    replay = invoke_phase(configs["publish_security_review"], {"previous": results["investigate_temporal_behavior"]},
                          environment, service=host, timeout=60)
    assert replay == results["publish_security_review"] and host.state == newest


def test_a_failed_inspection_is_never_a_clean_result(prepared, tmp_path, monkeypatch):
    _, store, *_ = _run(prepared, tmp_path, monkeypatch, posture=False)
    report = store.read_path("final_artifact.json")
    assert report["risk"]["level"] == "unknown" and report["risk"]["coverage_complete"] is False
    assert report["completeness"]["status"] == "INCOMPLETE_SEARCH"
    assert {"source_id": "posture-settings", "gap": "inspection_unavailable"} in report["completeness"]["unresolved"]
    markdown = (store.run_dir / "report.md").read_text()
    assert "Not rated" in markdown and "none found" not in markdown


def test_disabled_text_memory_indexes_nothing(prepared, tmp_path, monkeypatch):
    host, store, *_ = _run(prepared, tmp_path, monkeypatch, text_memory=False)
    assert store.read_path("context_graph.json")["status"] == "explicitly_disabled"
    assert host.indexed == []


def test_the_log_connection_requires_a_mac(monkeypatch):
    sys.path.insert(0, str(WORKSPACE / "mn-sdk/python/wit/local_connections"))
    import platform
    import mn_wit_local_connections as connections

    monkeypatch.setattr(platform, "system", lambda: "Darwin")
    assert connections._host_epoch().startswith("mac-logs-")
    monkeypatch.setattr(platform, "system", lambda: "Linux")
    with pytest.raises(ValueError, match="requires macOS"):
        connections._host_epoch()
