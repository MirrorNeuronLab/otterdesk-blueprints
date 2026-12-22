"""Run the Wasmtime Mac investigator end to end and compare it with the Native runner blueprint."""
from datetime import datetime, timedelta, timezone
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
ROOT = CATALOG / "mac_security_investigator_wasm"
PYTHON_BLUEPRINT = CATALOG / "mac_security_investigator"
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


class Host:
    """Native skill providers bound to one Job, as the executor would install them."""

    def __init__(self, tmp_path, monkeypatch, run_dir):
        sys.path.insert(0, str(WORKSPACE / "mn-sdk/python/wit/local_connections"))
        import mn_wit_local_connections as connections
        import mn_macos_logs_skill

        self.observations = 0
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


def _run(prepared, tmp_path, monkeypatch, *, text_memory=True):
    _, configs, bundle = prepared
    run_dir = tmp_path / "run"
    run_dir.mkdir()
    host = Host(tmp_path, monkeypatch, run_dir)
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": "run-mac-1"}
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
    assert grants["capture_mac_evidence"] >= {"skill.macos-logs.observe"}
    assert "skill.macos-logs.observe" not in grants["publish_security_review"]
    assert manifest["requirements"]["os"] == "darwin"
    # Core observes the pending native operation asynchronously, retaining
    # normal guest liveness and the complete worker's five-minute deadline.
    capture = configs["capture_mac_evidence"]
    assert capture["agent_beacon_required"]
    assert capture["beacon_timeout_ms"] == 45000
    assert capture["timeout_seconds"] == 300


def test_live_pipeline_publishes_sealed_report_and_replays(prepared, tmp_path, monkeypatch):
    host, store, results, configs, environment = _run(prepared, tmp_path, monkeypatch)
    analysis = store.read_path("analysis.json")
    assert [c["pattern_family"] for c in analysis["cases"]] == [
        "gatekeeper_block", "signature_failure", "security_service_fault"]
    scans = store.read_path("scan_batch.json")
    records = scans[0]["sources"][0]["records"]
    assert len(records) == 3 and "secret" not in json.dumps(scans)
    assert scans[0]["sources"][0]["gaps"] == ["unparsed_or_out_of_scope_record"]
    assert scans[0]["sources"][0]["enumeration"] == "partial"
    published = store.read(store.read(results["publish_security_review"])["final_artifact"])
    assert published["report_document"]["title"] == "Mac security report"
    assert published["remediation_performed"] is False
    assert (store.run_dir / "report.md").read_text().startswith("#")
    assert "<html" in (store.run_dir / "web/index.html").read_text().lower()
    evidence = store.read_path("evidence.json")
    assert {item["status"] for item in evidence.values()} == {"retained"}
    graph = store.read_path("context_graph.json")
    assert graph["status"] == "ready" and len(graph["assertion_receipts"]) == len(host.indexed) == 3

    # A retried capture replays its committed window instead of observing again.
    again = invoke_phase(configs["capture_mac_evidence"], {}, environment, service=host, timeout=60)
    assert again == results["capture_mac_evidence"] and host.observations == 1
    # A retried publication reuses the sealed assessment.
    replay = invoke_phase(configs["publish_security_review"], {"previous": results["investigate_temporal_behavior"]},
                          environment, service=host, timeout=60)
    assert replay == results["publish_security_review"]


def test_disabled_text_memory_indexes_nothing(prepared, tmp_path, monkeypatch):
    host, store, *_ = _run(prepared, tmp_path, monkeypatch, text_memory=False)
    assert store.read_path("context_graph.json")["status"] == "explicitly_disabled"
    assert host.indexed == []


def test_matches_the_hostlocal_blueprint(prepared, tmp_path, monkeypatch):
    """The same log bytes produce the same records, assessment and report document."""
    host, store, *_ = _run(prepared, tmp_path, monkeypatch)
    monkeypatch.syspath_prepend(str(PYTHON_BLUEPRINT / "payloads"))
    for name in [m for m in sys.modules if m == "domain" or m.startswith("domain.")]:
        monkeypatch.delitem(sys.modules, name)
    from domain import live_assessment, live_reporting, system_logs
    from domain.configuration import investigation_policy
    from mn_temporal_graph_skill import fingerprint

    scan = store.read_path("scan_batch.json")[0]
    wasm_source = scan["sources"][0]
    monkeypatch.setattr(system_logs, "observe_unified_logs", lambda **kwargs: host.response)
    window = iter([wasm_source["acquisition"]["earliest"], wasm_source["acquisition"]["latest"]])
    monkeypatch.setattr(system_logs, "now", lambda: next(window))
    python_source = system_logs.acquire_logs(EPOCH, investigation_policy())
    assert python_source == wasm_source

    revision = store.read_path("graph_revision.json")["receipts"][-1]["revision"]
    analysis = store.read_path("analysis.json")
    assert live_assessment.assess_observation(scan, python_source, revision, investigation_policy()) == analysis

    evidence = store.read_path("evidence.json")
    report = store.read_path("final_artifact.json")
    assert set(evidence) == {fingerprint(ref) for ref in
                             [r for c in analysis["cases"] for r in c["evidence_refs"]]
                             + [analysis["observation"]["receipt_ref"]] + analysis["observation"]["recent_record_refs"]}
    assert live_reporting.document(analysis, evidence) == report["report_document"]


def test_host_epoch_matches_the_hostlocal_scope(monkeypatch):
    sys.path.insert(0, str(WORKSPACE / "mn-sdk/python/wit/local_connections"))
    monkeypatch.syspath_prepend(str(PYTHON_BLUEPRINT / "payloads"))
    import platform
    import mn_wit_local_connections as connections
    from domain import discovery

    monkeypatch.setattr(platform, "system", lambda: "Darwin")
    monkeypatch.setattr(platform, "node", lambda: "studio.local")
    assert connections._host_epoch() == discovery.host_epoch()
    monkeypatch.setattr(platform, "system", lambda: "Linux")
    with pytest.raises(ValueError, match="requires macOS"):
        connections._host_epoch()
