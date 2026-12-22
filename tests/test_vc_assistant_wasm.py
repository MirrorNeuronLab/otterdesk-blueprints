from importlib import import_module
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from mn_sdk.common.committed_artifacts import CommittedJsonStore
from wit_workflow_fixture import invoke_phase
from workspace_paths import companion_workspace


ROOT = Path(__file__).resolve().parents[1] / "vc_assistant"


@pytest.fixture(scope="module")
def prepared_vc(tmp_path_factory):
    runner = os.environ.get("MN_WASMTIME_HOST_BIN", "mn-wasmtime-runner")
    if shutil.which(runner) is None:
        pytest.skip("Install the MirrorNeuron Wasmtime runner to exercise the prepared workflow")
    workspace = companion_workspace(ROOT.parent)
    sdk = (
        os.environ.get("MN_SDK_BIN")
        or shutil.which("mn-sdk")
        or workspace / "mn-sdk/rust/target/debug/mn-sdk"
    )
    if shutil.which(sdk) is None:
        pytest.skip("Install the native mn-sdk to prepare the VC Wasm blueprint")
    output = tmp_path_factory.mktemp("vc") / "bundle"
    prepared = subprocess.run(
        [sdk, "prepare", ROOT, output, "--skills", workspace / "mn-skills"],
        capture_output=True, check=False, text=True, timeout=120,
    )
    assert prepared.returncode == 0, prepared.stderr
    return json.loads(prepared.stdout)["manifest"], output / "payloads"


def test_evidence_workers_have_independent_steps_and_artifact_handoffs(prepared_vc):
    manifest, _ = prepared_vc
    steps = {step["id"]: step for step in manifest["workflow"]["steps"]}
    assert "prepare_company_evidence" not in steps

    expected = (
        ("extract_document_evidence", "assemble_company_packets", "company_packets",
         "document_evidence_extractor"),
        ("normalize_company_claims", "extract_document_evidence", "document_evidence",
         "claim_normalizer"),
        ("plan_public_research", "normalize_company_claims", "company_evidence",
         "research_planner"),
    )
    for step_id, upstream, field, agent_id in expected:
        step = steps[step_id]
        graph = step["implementation"]["step_graph"]
        assert step["needs"] == [upstream]
        assert graph["flow"] == {"type": "agent", "agent_id": agent_id}
        assert graph["input"]["fields"]["previous"] == {
            "$ref": "upstream", "step_id": upstream, "path": [field],
        }

    for step_id, field in (
        ("extract_document_evidence", "document_evidence"),
        ("normalize_company_claims", "company_evidence"),
    ):
        assert steps[step_id]["implementation"]["step_graph"]["output"]["fields"] == {
            field: {"$ref": "flow_output", "path": ["result"]},
        }


def test_wasmtime_valuation_matches_all_seven_methods_and_replays(tmp_path, monkeypatch, prepared_vc):
    monkeypatch.syspath_prepend(str(ROOT.parent / "vc_assistant_docker" / "payloads"))
    manifest, bundle = prepared_vc
    workers = [
        node["config"]
        for node in manifest["agents"]["nodes"]
        if node.get("config", {}).get("runner_module")
    ]
    wasm, = [worker for worker in workers if worker.get("wasm_config", {}).get("operation") == "calculate-scores"]
    assert len(workers) == 22
    assert all(worker["runner_module"] == "MirrorNeuron.Runner.Wasmtime" for worker in workers)
    assert all(dep["type"] == "wit" for dep in manifest["skill_dependencies"])
    facts = {
        "team_facts": {"score": 65, "evidence_refs": ["deck"]},
        "market_facts": {"score": 50, "public_source_refs": []},
        "product_facts": {"score": 35},
        "relationship_facts": {"score": 15},
        "traction_facts": {"score": 20},
        "risk_facts": {"score": 20, "warning_terms": ["technology"]},
        "ip_asset_facts": {"score": 15, "keywords": ["patent"]},
        "financial_facts": {
            "financial_tool_outputs": [],
            "local_monetary_values": [100],
            "public_monetary_values": [],
            "tool_monetary_values": [],
            "largest_relevant_value": 100,
        },
        "comparable_candidates": {
            "source_count": 1, "domains": ["example.com"], "public_source_refs": ["source"],
        },
    }
    store = CommittedJsonStore(tmp_path / "run")
    base = store.commit(
        "vc/intake/research_reconciler.json", {"stage": "research_reconciler"}, kind="block_checkpoint"
    ).to_dict()
    scoring_input = store.commit(
        "vc/valuation/inputs.json",
        {"base": base, "fact_tables": {"Example": facts}},
        kind="vc_valuation_inputs",
    ).to_dict()
    previous = store.commit(
        "blocks/research/result.json", {"state": base, "valuation_inputs": scoring_input}, kind="block_result"
    ).to_dict()
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(store.run_dir), "MN_RUN_ID": "sample"}

    result = invoke_phase(wasm, {"previous": previous}, environment, timeout=120)
    assert invoke_phase(wasm, {"previous": previous}, environment, timeout=120) == result
    expected = {}
    for name in ("berkus", "scorecard", "risk_factor", "venture_capital", "first_chicago", "comparables", "cost_to_duplicate"):
        scorer = import_module(f"domain.valuation.{name}")
        method = scorer.native_inputs(facts) if name == "cost_to_duplicate" else scorer.score_inputs(facts)
        expected[method["method_id"]] = method
    assert store.read(result) == {"base": base, "scores": {"Example": expected}}


def test_research_motif_handoffs_with_a_skipped_company(tmp_path, prepared_vc):
    manifest, bundle = prepared_vc
    queue_pin, = json.loads((ROOT / "dependencies.json").read_bytes())["motifs"]
    staged_queue = bundle / "wasm" / "motifs" / (queue_pin["sha256"] + ".wasm")
    assert hashlib.sha256(staged_queue.read_bytes()).hexdigest() == queue_pin["sha256"]
    runtime_pin, = [pin for pin in manifest["skill_dependencies"] if pin["sha256"] == queue_pin["sha256"]]

    nodes = manifest["agents"]["nodes"]
    workers = {
        node["node_id"].partition("__")[2]: node["config"]
        for node in nodes if node["config"].get("runner_module") and "__" in node["node_id"]
    }
    store = CommittedJsonStore(tmp_path / "run")
    state = store.commit("vc/intake/claim_normalizer.json", {
        "stage": "claim_normalizer",
        "started_at": "2026-01-01T00:00:00Z",
        "queue": [
            {"company_name": "First Company", "status": "changed"},
            {"company_name": "Skipped Company", "status": "unchanged_skipped"},
            {"company_name": "Last Company", "status": "changed"},
        ],
        "records": {},
        "cached": {},
    }, kind="block_checkpoint").to_dict()
    incoming = store.commit("fixtures/normalized.json", {"state": state}, kind="block_result").to_dict()
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(store.run_dir), "MN_RUN_ID": "research"}
    evidence_calls = []

    def evidence_service(operation, arguments):
        if operation != "skill.evidence-engine.discover-truth":
            raise ValueError(f"Unexpected fixture operation {operation}")
        request = json.loads(arguments[0])
        evidence_calls.append(request)
        return {"claim_probabilities": {}}

    def run(role, previous):
        original = workers[role]
        config = {**original, "wasm_config": {
            **original["wasm_config"], "internet_research": {"enabled": False},
        }}
        return invoke_phase(config, {"previous": previous}, environment,
                            service=evidence_service, timeout=120)

    planned = run("research_planner", incoming)
    roles = [agent["agent_id"] for step in manifest["workflow"]["steps"]
             if step["id"] == "collect_public_research"
             for agent in step["implementation"]["step_graph"]["flow"]["items"]]
    assert len(roles) == 5
    branches = {}
    for role in roles:
        assert runtime_pin["name"] in workers[role]["wit_skills"]
        result_ref = run(role, planned)
        result = store.read(result_ref)
        assert result["processed_company_count"] == 2
        branch = store.read(result["state"])["branch"]
        assert branch["base"] == store.read(planned)["state"]
        assert set(branch["sources"]) == {"First Company", "Last Company"}
        branches[role] = {"result": result_ref}
    reconciled = store.read(run("research_reconciler", branches))
    assert reconciled["processed_company_count"] == 2
    assert reconciled["skipped_company_count"] == 1
    assert set(store.read(reconciled["state"])["fact_tables"]) == {"First Company", "Last Company"}
    valuation = store.read(reconciled["valuation_inputs"])
    assert set(valuation["fact_tables"]) == {"First Company", "Last Company"}
    assert evidence_calls == [{"evidence_items": []}, {"evidence_items": []}]
