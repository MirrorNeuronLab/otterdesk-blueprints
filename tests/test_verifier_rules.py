"""Drive approved-rule checks and change labels through the compiled verifier components."""
import json
from pathlib import Path

import pytest

from block_workflow_fixture import run_sample
from mn_sdk.blueprints import read_blueprint

ROOT = Path(__file__).resolve().parents[1]
SAMPLE = ROOT / "software_verifier_suite/examples/dispatch_review/comparison"


def decision(status, ids, support, explanation="The cited lines settle it."):
    return {"decision": {"action": "finish", "status": status, "confidence": 0.8, "explanation": explanation,
        "recommended_check": "Queue the same request twice and expect one entry.", "evidence_ids": ids,
        "assessment": {"support": support, "scope_matches": True, "conditions_checked": True, "requirement_kind": "behavior",
                       "enforcement_evidence_ids": ids, "missing_evidence": "", "reason_code": "insufficient_evidence"}}}


def reviewer(investigate, rules):
    """Approve every rule and script the model. `investigate(packet)` answers one investigation turn."""
    decisions = {}

    def service(op, args):
        if op == "approvals.request":
            request = json.loads(args[0])
            decisions[request["request_id"]] = {"metadata": request, "state": "answered",
                                                "receipt": {"answer": {"option_id": "approve"}}}
            return decisions[request["request_id"]]
        if op == "approvals.status":
            return decisions[args[0]]
        assert op == "model.generate-json", op
        prompt, packet = args[0], json.loads(args[1])
        if "numbered_lines" in packet:
            wanted = [r for r in packet["numbered_lines"] if r["text"] in rules]
            return {"complete": True, "rules": [
                {"statement": r["text"], "source_ids": [r["id"]], "subject": "s", "scope": "product",
                 "modality": "must", "conditions": [], "requirement_kind": "behavior"} for r in wanted]}
        if prompt.startswith("Investigate"):
            return investigate(packet)
        ids = sorted(packet["evidence"])
        guarded = any("if request not in queue" in e["text"] for e in packet["evidence"].values())
        return decision("pass", ids, "supported") if guarded else decision("fail", ids, "contradicted")

    return service


def review(folder, tmp_path, service, **review_settings):
    values = {"input_folder": str(folder)}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review",
                         config={"inputs": {"payload": values}, "review": review_settings}, wit_service=service)
    return outcome["final_artifact"], tmp_path / "review"


def test_a_rule_broken_by_the_change_is_a_cited_regression_despite_bad_model_requests(tmp_path):
    rule = "A retried dispatch request must create exactly one queue entry."
    seen = []

    def investigate(packet):
        turn = len(packet["history"])
        seen.append((packet["revision"], turn))
        assert "dispatch.py" in packet["changed_files"] and packet["project_map"][0] in packet["changed_files"]
        # Three mistakes a model really makes. Each must come back as advice.
        mistakes = [{"action": "read", "path": "src/missing.py", "start_line": 1, "end_line": 5},
                    {"action": "read", "path": "dispatch.py", "start_line": 900, "end_line": 901}]
        if turn < 2:
            return {"decision": mistakes[turn]}
        assert all("error" in h["result"] for h in packet["history"][:2])
        if turn == 2:
            return {"decision": {"action": "read", "path": "dispatch.py", "start_line": 4, "end_line": 99}}
        if turn == 3:
            return decision("fail", ["e1"], "contradicted")
        assert "evidence_ids" in packet["history"][3]["result"]["error"]
        if packet["revision"] == "base":
            return decision("pass", ["e3"], "supported", "A repeated request is skipped.")
        return decision("fail", ["e3"], "contradicted", "A repeated request is appended again.")

    report, folder = review(SAMPLE, tmp_path, reviewer(investigate, [rule]), spec_paths="*.md")
    result, = report["results"]
    assert (result["status"], result["base"]["status"], result["change"]) == ("fail", "pass", "regression")
    assert result["evidence"][0]["path"] == "dispatch.py" and report["verdict"] == "FAIL"
    assert {side for side, _ in seen} == {"head", "base"}
    page = (folder / "web/index.html").read_text()
    for shown in ("New regression", "A repeated request is appended again.", "Queue the same request twice", "dispatch.py:4",
                  "Verified defects", "Functional intent", "Integration and regression", "Security and authorization",
                  "Independent test quality"):
        assert shown in page, shown


def test_a_model_outage_leaves_one_rule_unknown_and_still_checks_the_next(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    rules = ["The first rule holds.", "The second rule holds."]
    (source / "SPEC.md").write_text("\n".join(rules) + "\n")
    (source / "queue.py").write_text("def add(queue, request):\n    if request not in queue:\n        queue.append(request)\n")
    calls = []

    def investigate(packet):
        first = packet["rule"]["statement"] == rules[0]
        calls.append(first)
        if first:
            raise RuntimeError("model_request_failed")
        if not packet["evidence_ids"]:
            return {"decision": {"action": "read", "path": "queue.py", "start_line": 1, "end_line": 3}}
        return decision("pass", packet["evidence_ids"], "supported")

    report, folder = review(source, tmp_path, reviewer(investigate, rules))
    assert [r["status"] for r in report["results"]] == ["unknown", "pass"]
    assert report["results"][0]["reason"] == "model_unavailable" and "change" not in report["results"][0]
    assert calls == [True] * 3 + [False] * 2
    assert "The model was unavailable" in (folder / "web/index.html").read_text()


def test_recorded_cases_reach_the_specialist_that_owns_them(tmp_path):
    values = {k.removeprefix("inputs.payload."): v for k, v in read_blueprint(ROOT / "software_verifier_suite").extension(
        "mn.ui")["setup_guide"]["sample"]["values"].items() if "assurance" in k}
    values |= {"input_folder": str(SAMPLE), "evidence_folder": str(SAMPLE.parent / "evidence")}
    for role, claim in {"security": "Reviewer archive permission", "compatibility": "Retrying creates one queue entry"}.items():
        run = run_sample(f"{role}_verifier", inputs=values, config={"inputs": {"payload": values}}, runs_root=tmp_path)
        claims = {c["claim"] for c in run["final_artifact"]["aspect"]["cases"]}
        assert claim in claims and len(claims) == (3 if role == "security" else 2)


def comparison(folder, base, head):
    from hashlib import sha256
    descriptor = {"schema_version": "mn.code_verifier.comparison.v1"}
    for side, files, mark in (("base", base, "a"), ("head", head, "b")):
        pairs = [[path, sha256(text.encode()).hexdigest()] for path, text in sorted(files.items())]
        digest = sha256(json.dumps(pairs, separators=(",", ":")).encode()).hexdigest()
        descriptor[side] = {"commit": mark * 40, "sha256": digest, "omitted": 0}
        for path, text in files.items():
            target = folder / side / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text)
    (folder / "code-verifier-comparison.json").write_text(json.dumps(descriptor))
    return folder


def specialist(role, folder, tmp_path):
    values = {"input_folder": str(folder)}
    outcome = run_sample(f"{role}_verifier", inputs=values, config={"inputs": {"payload": values}}, runs_root=tmp_path)
    report = outcome["final_artifact"]
    return report, {c["id"]: c for c in report["checks"]}, (tmp_path / outcome["run_id"] / "report.md").read_text()


@pytest.mark.parametrize("broken", [False, True], ids=["valid", "broken"])
def test_a_new_file_never_hides_or_invents_a_regression(tmp_path, broken):
    base = {"app.py": "def run():\n    return 1\n"}
    head = {**base, "extra.py": "def broken(:\n" if broken else "def more():\n    return 2\n"}
    report, checks, page = specialist("functional", comparison(tmp_path / "pair", base, head), tmp_path)
    change = next(r for r in report["change_results"] if r["check_id"] == "auto-syntax")
    assert change["base"] == "passed" and change["classification"] == ("regression" if broken else "unchanged")
    assert report["verdict"] == ("FAIL" if broken else "PASS")
    if broken:
        assert report["findings"][0]["change"] == "New file in this change" and "New file in this change" in page


def test_an_old_problem_stays_apart_from_a_new_one(tmp_path):
    base = {"old.py": "import requests\nrequests.get(url, verify=False)\n", "app.py": "import requests\n"}
    head = {**base, "app.py": "import requests\nwith requests.get(url, verify=False) as r:\n    pass\n"}
    report, checks, _ = specialist("security", comparison(tmp_path / "pair", base, head), tmp_path)
    assert {f["evidence"]["path"]: f["change"] for f in report["findings"]} == {
        "old.py": "Already in the baseline", "app.py": "New in this change"}
    assert next(r for r in report["change_results"] if r["check_id"] == "auto-tls-defaults")["classification"] == "regression"


def test_heuristics_are_suggestions_that_do_not_decide_the_verdict(tmp_path):
    base = {"api.py": "def keep():\n    pass\n\ndef drop():\n    pass\n", "tests/helpers.py": "def helper():\n    pass\n"}
    head = {"api.py": "def keep():\n    pass\n", "requirements.txt": "requests\n", "wire.json": "{}"}
    pair = comparison(tmp_path / "pair", base, head)
    report, checks, page = specialist("compatibility", pair, tmp_path)
    interface = checks["auto-public-interfaces"]
    assert interface["advisory"] is True and interface["status"] == "failed"
    assert [f["observed"] for f in report["findings"]] == ["drop: Public callable was removed"]
    assert report["verdict"] == "INCONCLUSIVE" and "Suggestion" in page
    security, checks, _ = specialist("security", pair, tmp_path)
    assert checks["auto-security-inventory"]["advisory"] is True


def test_schema_timing_alone_is_not_reliability_evidence(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    (source / "input.schema.json").write_text('{"type":"object"}')
    check = {"id": "timing", "kind": "schema_workload", "file": "input.schema.json", "max_p95_ms": 1000,
             "requirement": "Validation stays fast.", "cases": [{"id": "any", "input": {}, "accept": True}]}
    values = {"input_folder": str(source), "verification_scope": json.dumps({"checks": [check]})}
    report = run_sample("reliability_verifier", inputs=values, config={"inputs": {"payload": values}},
                        runs_root=tmp_path)["final_artifact"]
    assert report["verdict"] == "BLOCKED" and "does not exercise it" in report["blockers"][0]
    assert "not this program" in report["checks"][0]["reason"]
