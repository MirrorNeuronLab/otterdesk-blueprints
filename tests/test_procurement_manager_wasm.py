"""Run the Wasmtime procurement manager end to end and compare it with the Python blueprint."""
import hashlib
import importlib
import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from mn_sdk_common.committed_artifacts import CommittedJsonStore
from procurement_review_support import procurement_chat  # noqa: F401
from wit_workflow_fixture import invoke_phase
from workspace_paths import companion_workspace

CATALOG = Path(__file__).resolve().parents[1]
ROOT = CATALOG / "procurement_manager_wasm"
PYTHON_BLUEPRINT = CATALOG / "procurement_manager"
WORKSPACE = companion_workspace(CATALOG)
INPUTS = "runtime/mn_local_inputs/procurement_manager_documents"
OVERRIDES = {"execution": {"quick_test": False}, "knowledge_rag": {"enabled": False},
             "internet_research": {"enabled": False}}
# Each blueprint has its own default output folder; parity runs name one.
OUTPUT_FOLDER = "~/Downloads/procurement-parity"
STEPS = ("frame_purchase_request", "build_purchase_evidence", "assess_procurement_case",
         "compare_purchase_options", "audit_purchase_recommendation", "review_procurement_case",
         "publish_purchase_decision_packet")


@pytest.fixture(scope="module")
def prepared(tmp_path_factory):
    runner = os.environ.get("MN_WASMTIME_HOST_BIN", "mn-wasmtime-runner")
    if shutil.which(runner) is None:
        pytest.skip("Install the MirrorNeuron Wasmtime runner to exercise the prepared workflow")
    sdk = os.environ.get("MN_SDK_BIN") or shutil.which("mn-sdk") or WORKSPACE / "mn-sdk/rust/target/debug/mn-sdk"
    if shutil.which(sdk) is None:
        pytest.skip("Install the native mn-sdk to prepare the procurement Wasm blueprint")
    output = tmp_path_factory.mktemp("procurement") / "bundle"
    done = subprocess.run([sdk, "prepare", ROOT, output, "--skills", WORKSPACE / "mn-skills"],
                          capture_output=True, check=False, text=True, timeout=120,
                          env={**os.environ, "MN_OFFLINE": "1"})
    assert done.returncode == 0, done.stderr
    manifest = json.loads(done.stdout)["manifest"]
    configs = {node["node_id"].split("__")[0]: node["config"] for node in manifest["agents"]["nodes"]
               if node.get("config", {}).get("runner_module")}
    return manifest, configs, output / "payloads"


def _resolved_config():
    from mn_sdk.blueprints import read_blueprint, resolve_config
    return resolve_config(read_blueprint(ROOT), OVERRIDES).data


def _step_config(config, worker):
    """Core resolves `wasm_config_fields`; the fixture writes `wasm_config` only."""
    fields = {}
    for name, path in worker.get("wasm_config_fields", {}).items():
        value = config
        for key in path:
            value = value.get(key) if isinstance(value, dict) else None
        fields[name] = value
    return {**worker, "wasm_config": {**worker["wasm_config"], **fields}}


class Host:
    """Run-scoped services: the fallback-returning model, in-app approvals and native file capture."""

    def __init__(self, store, staged, answer="approve", pending_polls=0):
        self.store, self.staged, self.answer = store, staged, answer
        self.calls, self.approvals, self.ops = [], {}, []
        self.pending_polls, self.polls = pending_polls, {}

    def __call__(self, op, args):
        self.ops.append(op)
        if op == "model.generate-json":
            system, prompt, _schema = args
            self.calls.append(prompt)
            # The fake model answers with the fallback the guest embedded in its prompt.
            return {"__fallback__": True}
        if op == "approvals.request":
            request = json.loads(args[0])
            record = {"metadata": request, "state": "responded",
                      "receipt": {"answer": {"option_id": self.answer}, "received_at": 2000}}
            saved = self.approvals.setdefault(request["request_id"], record)
            return {"metadata": request, "state": "pending"} if self.pending_polls else saved
        if op == "approvals.status":
            if args[0] not in self.approvals:
                raise ValueError("not_found")
            self.polls[args[0]] = self.polls.get(args[0], 0) + 1
            if self.polls[args[0]] <= self.pending_polls:
                return {"metadata": self.approvals[args[0]]["metadata"], "state": "pending"}
            return self.approvals[args[0]]
        if op == "skill.source-files.capture-input":
            row = json.loads(args[0])
            data = (self.staged / row["relative_path"]).read_bytes()
            assert hashlib.sha256(data).hexdigest() == row["sha256"] and len(data) == row["size_bytes"]
            prefix = "source-files/" + row["sha256"]
            content = self.store.commit_bytes(prefix + "/chunks/0", data, kind="block_input_chunk", mode=0o644).to_dict()
            return {"content": content}
        if op == "skill.web-report.render":
            from mn_web_report_skill import wit as web
            return web.render(**json.loads(args[0]))
        raise ValueError("Unbound test service " + op)


def _stage(bundle, example):
    target = bundle / INPUTS
    if target.exists():
        shutil.rmtree(target)
    shutil.copytree(PYTHON_BLUEPRINT / "examples" / example, target)
    return target


def _run(prepared, tmp_path, example="procurement_case", answer="approve", pending_polls=0):
    _, workers, bundle = prepared
    staged = _stage(bundle, example)
    run_dir = tmp_path / "run"
    run_dir.mkdir(parents=True)
    store = CommittedJsonStore(run_dir)
    host = Host(store, staged, answer, pending_polls)
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": "run-1"}
    config = _resolved_config()
    configs = {step: _step_config(config, workers[step]) for step in STEPS}
    results = {}
    def step(name, payload):
        results[name] = invoke_phase(configs[name], payload, environment, service=host, timeout=120)
        return results[name]
    # The guest reads the staged copy; the declared folder only names the records.
    framed = step("frame_purchase_request", {"input_folder": str(PYTHON_BLUEPRINT / "examples" / example),
                                             "output_folder": OUTPUT_FOLDER})
    evidence = step("build_purchase_evidence", {"previous": framed})
    case = step("assess_procurement_case", {"previous": evidence})
    compared = step("compare_purchase_options", {"previous": evidence})
    audited = step("audit_purchase_recommendation", {"previous": compared})
    reviewed = step("review_procurement_case", {"previous": audited, "case_assessment": case})
    step("publish_purchase_decision_packet", {"previous": audited, "case_review": reviewed})
    return host, store, results, configs, environment


def test_compiled_workflow_runs_every_step_in_wasmtime(prepared):
    _, workers, _ = prepared
    assert set(workers) == set(STEPS)
    assert {w["runner_module"] for w in workers.values()} == {"MirrorNeuron.Runner.Wasmtime"}
    grants = {step: set(w["wasm_capabilities"]) for step, w in workers.items()}
    assert "approvals.request" in grants["review_procurement_case"]
    assert not any("approvals.request" in g for s, g in grants.items() if s != "review_procurement_case")
    assert "artifacts.publish" in grants["publish_purchase_decision_packet"]
    assert "skill.web-browser.browse" not in grants["frame_purchase_request"]
    # Public pages go through the agent-browser public skill, only in the comparison step.
    assert not any("skill.web-browser.browse" in g for g in grants.values())
    assert {s for s, g in grants.items() if "agent-skills.run" in g} == {"compare_purchase_options"}
    assert workers["compare_purchase_options"]["agent_skills"] == ["agent-browser"]
    # The page loop is the SDK's generic skill agent, linked into every step of the worker.
    assert "agent-skills.read" in grants["compare_purchase_options"]
    assert all("mn_sdk_agent_runner" in w["wit_skills"] for w in workers.values())


def test_case_packet_is_reviewed_published_and_replays(prepared, tmp_path):
    host, store, results, configs, environment = _run(prepared, tmp_path)
    final = store.read_path("final_artifact.json")
    case = final["procurement_case"]
    assert case["mode"] == "MOCK" and case["review_status"] == "APPROVED"
    assert final["recommended_action"] == "consider"
    assert final["llm_generation"]["calls_made"] == 5 and len(host.calls) == 5
    assert set(host.approvals) and all(r.startswith("procurement-review-") for r in host.approvals)
    page = (store.run_dir / "web/index.html").read_text()
    assert "fictional suppliers and prices" in page and case["selected_supplier_id"] in page
    assert (store.run_dir / "approval-packet.md").read_text().startswith("#")
    # A retried publication reuses the report checkpoint and asks the model nothing more.
    again = invoke_phase(configs["publish_purchase_decision_packet"],
                         {"previous": results["audit_purchase_recommendation"],
                          "case_review": results["review_procurement_case"]},
                         environment, service=host, timeout=120)
    assert again == results["publish_purchase_decision_packet"] and len(host.calls) == 5


def test_pending_review_requires_an_explicit_decision(prepared, tmp_path):
    host, store, *_ = _run(prepared, tmp_path, pending_polls=10)
    assert store.read_path("final_artifact.json")["procurement_case"]["review_status"] == "APPROVED"
    assert all(count == 11 for count in host.polls.values())


def test_rejected_review_blocks_the_recommendation(prepared, tmp_path):
    _, store, *_ = _run(prepared, tmp_path, answer="reject")
    final = store.read_path("final_artifact.json")
    assert final["procurement_case"]["review_status"] == "REJECTED"
    assert final["recommended_action"] == "wait"


@pytest.mark.parametrize("example", ["procurement_case", "edge_ai_workstation"])
def test_matches_the_python_blueprint(prepared, tmp_path, monkeypatch, procurement_chat, example):
    """The same documents produce the same decision packet as the Python blueprint."""
    _, store, *_ = _run(prepared, tmp_path / "wasm", example)
    wasm = store.read_path("final_artifact.json")
    python = _python_artifact(tmp_path / "python", monkeypatch, example)
    differences = list(_diff(_comparable(wasm), _comparable(python)))
    assert not differences, "\n".join(differences[:40])


def _python_artifact(tmp_path, monkeypatch, example):
    from mn_blueprint_blocks.context import BlockContext
    from mn_sdk.blueprints import read_blueprint, resolve_config

    class Narrative:
        provider, model = "fake", "procurement-parity"
        fallback_calls = input_tokens = output_tokens = total_tokens = estimated_tokens = 0

        def generate_json(self, *, system_prompt, user_prompt, fallback):
            return {"__fallback__": True}  # the same unusable answer the Wasm host gives

    monkeypatch.syspath_prepend(str(PYTHON_BLUEPRINT / "payloads"))
    _shim_actor_review_agent(monkeypatch)
    for name in [m for m in list(__import__("sys").modules) if m == "domain" or m.startswith("domain.")]:
        monkeypatch.delitem(__import__("sys").modules, name)
    monkeypatch.setenv("MN_JOB_OUTPUT_DIR", str(tmp_path / "output"))
    config = resolve_config(read_blueprint(PYTHON_BLUEPRINT), OVERRIDES).data
    block = BlockContext(store=CommittedJsonStore(tmp_path / "run"), invocation_id="parity", revision="v5",
                         config=config, run_id="run-1", job_id="job-1", resources={"llm": Narrative()})
    m = {n: importlib.import_module("domain." + n) for n in
         ["intake", "comparison", "case_packet", "case_review", "reporting"]}
    framed = m["intake"].collect_context(block, {"request": {
        "input_folder": str(PYTHON_BLUEPRINT / "examples" / example), "output_folder": OUTPUT_FOLDER}})
    evidence = m["intake"].retrieve_knowledge(block, {"previous": framed})
    case = m["case_packet"].assess_procurement_case(block, {"previous": evidence})
    market = m["comparison"].research_market(block, {"previous": evidence})
    cost = m["comparison"].analyze_total_cost(block, {"result": market})
    risk = m["comparison"].review_purchase_risks(block, {"result": cost})
    audited = m["comparison"].audit_recommendation(block, {"previous": risk})
    reviewed = m["case_review"].review_procurement_case(block, {"case_assessment": case})
    m["reporting"].publish_report(block, {"previous": audited, "case_review": reviewed})
    return block.store.read_path("final_artifact.json")


def _shim_actor_review_agent(monkeypatch):
    """Stand in for the actor-review agent package when this checkout lacks it."""
    import sys
    import types
    try:
        importlib.import_module("mn_prototype_actor_review_agent.actors")
        return
    except ModuleNotFoundError:
        pass
    actors = types.ModuleType("mn_prototype_actor_review_agent.actors")

    def resolve_actor_specs(config, actor_ids):
        agents = ((config.get("llm") or {}).get("agents") or {})
        return {i: dict(agents[i]) for i in actor_ids if isinstance(agents.get(i), dict)}

    def llm_usage(llm):
        keys = ("provider", "model", "fallback_calls", "input_tokens", "output_tokens", "total_tokens", "estimated_tokens")
        return {k: getattr(llm, k, 0) for k in keys}

    def get_actor_llm_client(config, _spec):
        raise AssertionError("The parity run passes its own model")

    actors.resolve_actor_specs, actors.llm_usage, actors.get_actor_llm_client = (
        resolve_actor_specs, llm_usage, get_actor_llm_client)
    package = types.ModuleType("mn_prototype_actor_review_agent")
    package.actors = actors
    monkeypatch.setitem(sys.modules, "mn_prototype_actor_review_agent", package)
    monkeypatch.setitem(sys.modules, "mn_prototype_actor_review_agent.actors", actors)


VOLATILE = {"run_id", "path", "provider", "model", "retrieved_at", "created_at", "updated_at",
            "input_tokens", "output_tokens", "total_tokens", "estimated_tokens", "ref", "sha256_ref",
            "blueprint_id", "namespace", "warnings", "output_files", "llm_usage"}


def _comparable(value):
    if isinstance(value, dict):
        return {k: _comparable(v) for k, v in value.items() if k not in VOLATILE}
    if isinstance(value, list):
        return [_comparable(v) for v in value]
    return value


def _diff(a, b, where="$"):
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                yield f"{where}.{k}: only in {'python' if k in b else 'wasm'}"
            else:
                yield from _diff(a[k], b[k], f"{where}.{k}")
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            yield from _diff(x, y, f"{where}[{i}]")
    elif a != b or type(a) is not type(b):
        yield f"{where}: wasm={json.dumps(a)[:200]} python={json.dumps(b)[:200]}"
