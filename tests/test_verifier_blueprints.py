"""Compiled-blueprint contracts of the Rust verifier family (no Python reference code)."""
import json
from pathlib import Path

import pytest
from mn_sdk.blueprints import blueprint_definition, compile_blueprint, read_blueprint

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "software_verifier_suite"
VERIFIERS = ["functional_verifier", "compatibility_verifier", "security_verifier", "reliability_verifier"]


def test_catalog_compiles_and_boundary_contracts():
    package = read_blueprint(PACKAGE)
    definition = blueprint_definition(package)
    assert definition["response_service"] == {"enabled": True}
    assert definition["mcp"]["profile"] == "mn.mcp.supervision.v1"
    assert definition["metadata"]["web_ui"]["adapter"] == "static_html"
    compiled = compile_blueprint(package).manifest
    assert len(compiled["workflow"]["steps"]) == 8
    steps = {s["id"]: s for s in definition["workflow"]["steps"]}
    assert steps["review_software_rules"]["needs"] == ["extract_software_rules"]
    assert steps["verify_software_rules"]["needs"] == ["review_software_rules"]
    assert steps["coordinate_verification"]["needs"] == ["review_software_rules"]
    checks = {"verify_software_rules", "coordinate_verification"}
    assert set(steps["investigate_evidence"]["needs"]) == checks
    assert set(steps["publish_rules_report"]["needs"]) == {*checks, "investigate_evidence"}
    registry = definition["agents"]["registry"]
    assert set(registry).isdisjoint(s["id"] for s in definition["workflow"]["steps"])


@pytest.mark.parametrize("name", ["software_verifier_suite", *VERIFIERS])
def test_every_step_runs_the_rust_command(name):
    execution = json.loads((ROOT / name / "execution.json").read_text())
    assert all("wit" in spec for spec in execution["agents"]["registry"].values())
    assert not (ROOT / name / "reference").exists()
    assert not list((ROOT / name / "payloads").rglob("*.py"))
    operations = {
        n["config"]["wasm_config"]["operation"]
        for n in compile_blueprint(read_blueprint(ROOT / name)).manifest["agents"]["nodes"]
        if "wasm_config" in n.get("config", {})
    }
    assert {spec["wit"] for spec in execution["agents"]["registry"].values()} <= operations


def test_activity_compilation_has_no_hidden_phase_block_or_runner_deadlines():
    compiled = compile_blueprint(read_blueprint(PACKAGE)).manifest
    assert compiled["workflow"]["execution"]["supervision"] == "activity"
    # Core allows five minutes without progress unless a step says otherwise, and waiting for the
    # model is not progress. So the steps that ask it state the full 15 minutes, and no other does.
    asks_model = {"extract_software_rules", "verify_software_rules"}
    limits = {s["id"]: s["control"]["timeout_seconds"] for s in compiled["workflow"]["steps"] if "timeout_seconds" in s["control"]}
    assert limits == dict.fromkeys(asks_model, 900)
    assert all("command" not in n["config"] for n in compiled["agents"]["nodes"] if n.get("agent_type") == "executor")
    workers = [node for node in compiled["agents"]["nodes"] if node.get("agent_type") == "executor"]
    assert len(workers) == 8 + sum(len(c["templates"]) for c in compiled["workflow"]["child_workflows"].values())
    for node in workers:
        model = "model.generate-json" in node["config"]["wasm_capabilities"]
        assert node["config"].get("timeout_seconds") == (900 if model else None), node["node_id"]
    assert all(node["config"]["agent_beacon_required"] for node in workers)


@pytest.mark.parametrize("name", ["software_verifier_suite", *VERIFIERS])
def test_mailbox_is_in_compiled_stable_job(name):
    package = read_blueprint(ROOT / name)
    mcp = compile_blueprint(package).manifest["mcp"]
    declaration = mcp["mailbox"]
    assert declaration["delivery"] == "mailbox"
    assert declaration["sameRuntime"] is False
    if name == "software_verifier_suite":
        from mn_sdk.blueprints.definition import catalog_record
        from mn_sdk.blueprints.sources import normalize_blueprint

        catalog = normalize_blueprint(catalog_record(package, name))
        assert catalog["coworker_type"] == mcp["blueprint"]["coworker_type"] == "suite"
        assert len(catalog["collaboration"]["accepts"]) == 4
    if name == "software_verifier_suite" or name.endswith("_verifier"):
        assert declaration["managerBlueprintId"] == "software_verifier_suite"
