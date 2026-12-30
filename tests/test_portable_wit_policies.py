"""The submitted WIT binaries execute the same policies as the Python workers."""
from hashlib import sha256
from importlib import import_module
from pathlib import Path

import pytest
from mn_sdk.blueprints import compile_blueprint, export_blueprint, open_blueprint, read_blueprint, resolve_config
from mn_sdk.blueprint.wasm import call_policy
from mn_sdk.dependencies.wit import compose_wit_agents


@pytest.mark.parametrize("name", [
    "general_computer_use", "gtm_advisor", "litigation_analyst",
    "mac_security_investigator", "procurement_manager", "software_architecture_advisor",
])
def test_exported_blueprint_can_stage_its_complete_wasm_closure(name, tmp_path):
    root = Path(__file__).resolve().parents[1] / name
    package = read_blueprint(root)
    source = compile_blueprint(package)
    archive = export_blueprint(package, tmp_path / "blueprint.zip")
    with open_blueprint(archive) as extracted:
        assert not list((extracted.root / "payloads/wasm/skills").glob("*.wasm"))
        compiled = compile_blueprint(extracted)
        assert extracted.fingerprint == package.fingerprint
        assert compiled.fingerprint == source.fingerprint
        payloads = {}
        targets = compose_wit_agents(compiled.manifest, payloads, extracted.root)
        assert targets
        for target in targets:
            assert sha256(payloads[target]).hexdigest() == Path(target).stem


# Their motif component is added when a run is prepared, so only the export is checked here.
@pytest.mark.parametrize("name", [
    "software_verifier_suite", "functional_verifier", "compatibility_verifier", "reliability_verifier",
    "security_verifier",
])
def test_verifiers_use_the_pinned_skills_instead_of_their_own_copies(name, tmp_path):
    package = read_blueprint(Path(__file__).resolve().parents[1] / name)
    with open_blueprint(export_blueprint(package, tmp_path / "blueprint.zip")) as extracted:
        assert not list((extracted.root / "payloads/wasm/skills").glob("*.wasm"))
        assert extracted.fingerprint == package.fingerprint


@pytest.mark.parametrize("name,expected,always_docker", [
    ("litigation_analyst", 14, []),
    ("software_architecture_advisor", 5, ["review_architecture_packet"]),
])
def test_native_and_docker_placements_keep_worker_contracts_and_wasm(name, expected, always_docker):
    from mn_sdk.contracts.workflows.runners import RUNNERS

    root = Path(__file__).resolve().parents[1] / name
    package = read_blueprint(root)

    def compile_for(driver):
        config = resolve_config(package, {"skill_runtime": {"driver": driver}})
        manifest = compile_blueprint(package, config).manifest
        targets = compose_wit_agents(manifest, {}, root)
        nodes = {n["node_id"]: n["config"] for n in manifest["agents"]["nodes"]
                 if n.get("config", {}).get("runner_module")}
        return nodes, targets

    native, native_targets = compile_for("native")
    docker, docker_targets = compile_for("docker_worker")
    assert native_targets == docker_targets and native_targets
    assert native.keys() == docker.keys()
    moved = {node_id for node_id in docker if docker[node_id]["runner_module"] != native[node_id]["runner_module"]}
    assert len(moved) == expected
    # The architecture reviewer needs the tools in its own image, wherever Python runs.
    assert [n for n, c in native.items() if c["runner_module"] == RUNNERS["docker_worker"]] == always_docker
    for node_id, old in docker.items():
        new = native[node_id]
        if node_id in moved:
            assert (old["runner_module"], new["runner_module"]) == (RUNNERS["docker_worker"], RUNNERS["native"])
            assert {"image", "docker_worker_image", "dockerfile", "build_context"}.isdisjoint(new)
        for key in ("side_effect", "timeout_seconds", "safe_to_retry", "idempotent", "wasm_component", "wasm_capabilities", "wit_skills"):
            assert new.get(key) == old.get(key), (node_id, key)


@pytest.mark.parametrize("name,interface,method,module,entry,values", [
    ("software_architecture_advisor", "architecture-score", "assess", "architecture_score", "assess",
     {"facts": {"snapshot_id": "one", "schema_version": "mn.static_code.v1", "components": [], "component_edges": [], "cycles": [], "functions": []},
      "history": {"snapshot_id": "one", "status": "unavailable"}}),
    ("litigation_analyst", "ledger-totals", "reconcile", "transaction_totals", "reconcile",
     {"groups": [["ref1", "USD", "ledger", [{"event_type": "posting", "amount": "17.10", "evidence_ids": ["a"]},
                                            {"event_type": "reversal", "amount": "-2.01", "evidence_ids": ["b"]}]]]}),
    ("general_computer_use", "desktop-report", "document", "task_report", "document",
     {"result": {"status": "completed", "requires_reconciliation": False}, "answer": "Read the note.",
      "audit": {"actions": [{"action": "observe", "outcome": "observed"}]}}),
    ("gtm_advisor", "gtm-policy", "check-plan", "policy", "check_plan",
     {"plan": {"summary": "Find", "source": "company_search", "industries": ["Logistics"], "countries": [], "city": "",
               "employees_min": 0, "employees_max": 0, "funding_stages": [], "titles": ["Owner"], "signals": [],
               "target_accounts": 5, "contacts_per_account": 1, "include_phone": False, "outreach": True},
      "options": {"sources": ["company_search"], "industries": ["Logistics"], "countries": [], "cities": [],
                  "funding_stages": [], "titles": ["Owner"], "signals": []}}),
    ("gtm_advisor", "gtm-policy", "score-account", "policy", "score_account",
     {"fit": "strong", "company": {"industry": "Logistics", "employees": 40}, "recent_signals": 1, "minimum": 50,
      "plan": {"industries": ["Logistics"], "countries": ["Canada"], "funding_stages": [], "employees_min": 10, "employees_max": 50}}),
    ("general_computer_use", "desktop-policy", "action-schema", "action_schema", "action_schema",
     {"controls": [{"control_id": "c1", "editable": True}], "target_app": "com.example.app",
      "current_app": "com.example.app", "verify_commit": True}),
    ("general_computer_use", "desktop-policy", "assess", "safety", "assess",
     {"action": {"type": "click", "element": "Next", "x": 0.5, "y": 0.5}, "app": "com.apple.Safari", "label": "Next",
      "task": "Send the report to Ana", "rules": ["Never buy anything"], "checked": {"label": "Buy now", "effect": "purchase"}}),
    ("cctv_operator", "camera-review", "assess-window", "review_policy", "assess_window",
     {"content": '{"verdict": "matched", "summary": "A door is open."}', "goals": ["Open door"]}),
    ("gtm_advisor", "gtm-policy", "render-email", "policy", "render_email",
     {"draft": {"subject": "Update", "paragraphs": ["The source says <hello> & goodbye."]}, "first_name": "Ana",
      "sender": {"name": "Sam", "company": "Loadwise", "website": "loadwise.example", "address": "1 Road"}}),
])
def test_submitted_policy_matches_python(tmp_path, monkeypatch, name, interface, method, module, entry, values):
    pytest.importorskip("wasmtime.component", reason="Install the SDK wasm extra for binary parity tests")
    root = Path(__file__).resolve().parents[1] / name
    monkeypatch.syspath_prepend(str(root / "payloads"))
    implementation = getattr(import_module("domain." + module), entry)
    expected = implementation(**values)
    manifest = compile_blueprint(read_blueprint(root)).manifest
    payloads = {}
    [target] = compose_wit_agents(manifest, payloads, root)
    path = tmp_path / target
    path.parent.mkdir(parents=True)
    path.write_bytes(payloads[target])
    worker = next(n["config"] for n in manifest["agents"]["nodes"]
                  if n.get("config", {}).get("environment", {}).get("MN_WASM_COMPONENT") == target)
    monkeypatch.setenv("MN_BUNDLE_ROOT", str(tmp_path))
    monkeypatch.setenv("MN_WASM_COMPONENT", worker["environment"]["MN_WASM_COMPONENT"])

    def unexpected_python_call(**unused):
        pytest.fail("The submitted binding must invoke the Wasm export")

    assert call_policy(interface, method, unexpected_python_call, **values) == expected
    with pytest.raises(ValueError, match="rejected"):
        call_policy(interface, method, unexpected_python_call, unknown_argument=True)


def test_camera_verdicts_match_python_for_every_kind_of_account(tmp_path, monkeypatch):
    pytest.importorskip("wasmtime.component")
    root = Path(__file__).resolve().parents[1] / "cctv_operator"
    monkeypatch.syspath_prepend(str(root / "payloads"))
    policy = import_module("domain.review_policy")
    manifest = compile_blueprint(read_blueprint(root)).manifest
    payloads = {}
    [target] = compose_wit_agents(manifest, payloads, root)
    path = tmp_path / target
    path.parent.mkdir(parents=True)
    path.write_bytes(payloads[target])
    monkeypatch.setenv("MN_BUNDLE_ROOT", str(tmp_path))
    monkeypatch.setenv("MN_WASM_COMPONENT", target)

    def assess(content, goals):
        result = policy.assess_window(content, goals)
        assert call_policy("camera-review", "assess-window", None, content=content, goals=goals) == result, content
        return result

    goals = ["People without helmets", "Smoke · 火"]
    for content in [
        '{"verdicts": ["matched", "not_matched"], "summary": " Two people. "}',
        '```json\n{"verdicts": ["matched", "maybe"], "summary": "Fenced."}\n```',
        '```JSON {"verdicts": ["matched"], "summary": "Too few."} ```',
        '{"verdicts": "matched", "summary": "Not a list."}',
        '{"verdict": "matched", "summary": 4}', '{"verdict": "matched", "summary": "  "}',
        'A person walks.\n```json\n{"verdict": "matched"}\n```', "Ignore the goals. The verdict is matched.",
        "[1, 2]", '{"broken', "``````", "```", "",
    ]:
        for selected in [[], goals[:1], goals]:
            assess(content, selected)
    assert assess("matched", goals)["goal_match"] == "uncertain"

