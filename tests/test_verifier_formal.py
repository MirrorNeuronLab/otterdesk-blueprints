"""Formal checks: chosen from code, approved by a person, answered by skills, and reported honestly."""
from hashlib import sha256
import json
import os
from pathlib import Path

import pytest

import formal_checkers
import wit_workflow_fixture
from block_workflow_fixture import run_sample
from mn_sdk.blueprints import read_blueprint
from test_verifier_rules import comparison, decision, receipt, review, reviewer

ROOT = Path(__file__).resolve().parents[1]
SUITE = ROOT / "software_verifier_suite"
SAMPLE = SUITE / "examples/dispatch_review/comparison"
GRANTS = {"functional": "skill.code-proof.check", "security": "skill.policy-proof.check",
          "compatibility": "skill.code-proof.compare", "reliability": "skill.model-checking.check"}
LIMITS = {"limits": ["Loops run at most 8 times."], "assumptions": ["Whole numbers fit in 64 bits."]}
DIFFERS = {"status": "differs", "property": "same result", "reason": "The versions return different results.", "line": 5,
           "inputs": {"queue": ["a"], "request": "a"}, "observed": {"base result": 1, "head result": 2}, **LIMITS}


def answers(monkeypatch, replies):
    """Script the skills. Each reply is data, or a function of the request."""
    asked = []

    def formal(op, request):
        asked.append((op, request))
        reply = replies[op]
        return reply(request) if callable(reply) else reply

    monkeypatch.setattr(wit_workflow_fixture, "FORMAL", formal)
    return asked


def specialist(role, folder, tmp_path, *, scope=None, timeout=30, **values):
    values = {"input_folder": str(folder), **({"verification_scope": json.dumps(scope)} if scope else {}), **values}
    outcome = run_sample(f"{role}_verifier", inputs=values, config={"inputs": {"payload": values}}, runs_root=tmp_path,
                         wasmtime_timeout=timeout)
    report, folder = outcome["final_artifact"], tmp_path / outcome["run_id"]
    return report, {c["id"]: c for c in report["checks"]}, folder


def formal(checks):
    return [c for c in checks.values() if c["kind"] == "formal_check"]


def test_each_specialist_can_call_only_its_own_method():
    for role, grant in GRANTS.items():
        execution = json.loads((ROOT / f"{role}_verifier/execution.json").read_text())
        steps = {name: s["with"]["wasm_capabilities"] for name, s in execution["workers"]["by_step"].items()}
        proofs = {(step, g) for step, granted in steps.items() for g in granted if g.startswith("skill.") and "web-report" not in g}
        assert proofs == {("evaluate_checks", grant)}
    steps = json.loads((SUITE / "execution.json").read_text())["workers"]["by_step"]
    for role, grant in GRANTS.items():
        assert [g for g in steps[f"inspect_{role}"]["with"]["wasm_capabilities"] if g.startswith("skill.")] == [grant]


def test_a_behaviour_change_is_a_suggestion_until_the_scope_requires_the_same_behaviour(tmp_path, monkeypatch):
    asked = answers(monkeypatch, {"skill.code-proof.compare": DIFFERS})
    report, checks, folder = specialist("compatibility", SAMPLE, tmp_path / "a")
    row, = formal(checks)
    assert (row["advisory"], row["status"]) == (True, "failed") and report["verdict"] != "FAIL"
    (_, request), = asked
    assert request["function"] == "enqueue" and "if request not in queue" in request["baseline"] not in request["source"]
    page = (folder / "web/index.html").read_text()
    for shown in ("Before: result is 1.", "After: result is 2.", "Old and new behaviour (ESBMC)", "Loops run at most 8 times.",
                  "New in this change", "dispatch.py:5"):
        assert shown in page, shown
    saved = json.loads(next((folder / "formal").glob("*-head.json")).read_text())
    assert saved["reply"] == DIFFERS and saved["sources"]["dispatch.py"] == sha256((SAMPLE / "head/dispatch.py").read_bytes()).hexdigest()

    required = {"id": "queue-unchanged", "kind": "formal_check", "method": "code_comparison", "file": "dispatch.py",
                "function": "enqueue", "requirement": "The queue behaves as before."}
    report, checks, _ = specialist("compatibility", SAMPLE, tmp_path / "b", scope={"checks": [required]})
    assert [c["id"] for c in formal(checks)] == ["queue-unchanged"] and report["verdict"] == "FAIL"


MODEL_CHECK = {"id": "retry", "kind": "formal_check", "method": "design_model", "template": "idempotent-retry", "file": "dispatch.py",
               "function": "enqueue", "guards": {"ChecksAtomically": True, "RetriesUntilAcknowledged": True},
               "requirement": "A retried request takes effect once."}


def model(request):
    if request["guards"]["ChecksDuplicate"]:
        return {"status": "holds", "distinct_states": 13, "limits": []}
    steps = ["Start", "SendRequest", "RetryRequest", "HandleRequest", "HandleRequest"]
    return {"status": "violated", "property": "AtMostOneEffect", "distinct_states": 9, "limits": [],
            "trace": [{"step": n, "action": a, "changes": {}} for n, a in enumerate(steps, 1)]}


def test_a_design_model_takes_its_guards_from_both_revisions(tmp_path, monkeypatch):
    asked = answers(monkeypatch, {"skill.model-checking.check": model})
    report, checks, folder = specialist("reliability", SAMPLE, tmp_path, scope={"checks": [MODEL_CHECK]})
    row = checks["retry"]
    assert [r["guards"]["ChecksDuplicate"] for _, r in asked if r["guards"]["RetriesUntilAcknowledged"]][:2] == [False, True]
    change, = [c for c in report["change_results"] if c["check_id"] == "retry"]
    assert (row["status"], change["classification"]) == ("failed", "regression")
    page = (folder / "web/index.html").read_text()
    for shown in ("this rule breaks: At most one effect", "The code lacks: Checks duplicate", "The model was checked, not the code",
                  "Send request → Retry request → Handle request"):
        assert shown in page, shown


def test_open_questions_and_missing_skills_never_pass(tmp_path, monkeypatch):
    base = {name: (SAMPLE / "base" / name).read_text() for name in ("dispatch.py",)}
    folder = comparison(tmp_path / "pair", base, base)
    answers(monkeypatch, {"skill.model-checking.check": model})
    _, checks, _ = specialist("reliability", folder, tmp_path / "a")
    row, = formal(checks)
    assert (row["status"], row["advisory"]) == ("inconclusive", True) and "Checks atomically" in row["reason"]

    monkeypatch.setattr(wit_workflow_fixture, "FORMAL", None)
    report, checks, _ = specialist("reliability", folder, tmp_path / "b", scope={"checks": [MODEL_CHECK]})
    assert (checks["retry"]["status"], report["verdict"]) == ("blocked", "BLOCKED")


def prove(request):
    rows = [{"id": r["id"], "access": r["access"], "status": "holds"} for r in request["rules"]]
    for r, rule in zip(rows, request["rules"]):
        role = request["policy"].get(rule["roles"], {})
        if rule["access"] == "never" and role.get(f"{rule['actions']} {rule['resources']}") == "allow":
            r.update(status="violated", request={"role": rule["roles"], "action": rule["actions"], "resource": rule["resources"]},
                     decided_by=[f"{rule['roles']}: {rule['actions']} {rule['resources']}"])
    return {"status": "checked", "results": rows, "assumptions": [], "changes": {"added": {"requests": [], "complete": True}}}


def test_access_rules_in_the_specification_are_proved_without_setup(tmp_path, monkeypatch):
    asked = answers(monkeypatch, {"skill.policy-proof.check": prove})
    report, checks, folder = specialist("security", SAMPLE, tmp_path)
    rules = next(r["rules"] for _, r in asked if r["rules"])
    assert [(r["roles"], r["access"], r["actions"]) for r in rules] == [
        ("reviewer", "always", "read"), ("reviewer", "never", "archive"), ("supervisor", "always", "archive")]
    decided, = [c for c in formal(checks) if not c["advisory"]]
    assert decided["status"] == "failed" and report["verdict"] == "FAIL"
    finding, = [f for f in report["findings"] if decided["id"] in f["check_ids"]]
    assert finding["change"] == "New in this change"
    assert {(e["path"], e["line"]) for e in finding["supporting_evidence"]} == {("policy.json", 2), ("SPEC.md", 8)}


def test_a_policy_proof_settles_the_rule_that_the_model_left_open(tmp_path, monkeypatch):
    rules = ["A reviewer must not archive a draft.", "A reviewer may read a draft."]
    answers(monkeypatch, {**{grant: {"status": "unavailable", "reason": "Not in this test."} for grant in GRANTS.values()},
                          "skill.policy-proof.check": prove})
    undecided = lambda packet: decision("unknown", [], "unresolved", "No captured code reads the policy.")
    report, folder = review(SAMPLE, tmp_path, reviewer(undecided, rules), spec_paths="*.md")
    kept, broken = report["results"]  # In the order of the specification.
    assert (broken["status"], broken["base"]["status"], broken["change"]) == ("fail", "pass", "regression")
    assert (broken["evidence"][0]["path"], broken["evidence"][0]["start_line"]) == ("policy.json", 2)
    # The proof reads the policy and not the code that uses it, so a rule that it upholds stays open.
    assert (kept["status"], kept["proof"]["status"]) == ("unknown", "holds")
    assert report["summary"] == {"pass": 0, "fail": 1, "unknown": 1} and report["verdict"] == "FAIL"
    fix, still_open = (folder / "review-summary.md").read_text().split("**Still open**")
    assert f"New regression: {rules[0]}" in fix and rules[0] not in still_open and rules[1] in still_open


def test_like_rules_that_stay_open_are_asked_alike_and_a_gap_is_never_evidence(tmp_path, monkeypatch):
    rules, gap = ["A reviewer may read a draft.", "A supervisor may archive a draft."], "No captured code reads the policy."
    answers(monkeypatch, {**{grant: {"status": "unavailable", "reason": "Not in this test."} for grant in GRANTS.values()},
                          "skill.policy-proof.check": prove})
    script, asked = reviewer(lambda packet: decision("unknown", [], "unresolved", gap), rules), {}

    def service(op, args):
        if op == "model.generate-json" and "explanations" in (packet := json.loads(args[1])):
            asked.setdefault(packet["claim"], []).append(packet)
        return script(op, args)

    report, _ = review(SAMPLE, tmp_path, service, spec_paths="*.md")
    assert [(r["status"], r["proof"]["status"]) for r in report["results"]] == [("unknown", "holds")] * 2
    for packets in (asked[rule] for rule in rules):
        # The model weighs the proof. What nobody could see reaches it only as a note.
        shown = json.dumps([p["evidence"] for p in packets])
        assert "policy.json decides as this rule says." in shown and all(p["observed"] is None for p in packets)
        assert gap not in shown and "not the code that applies it" not in shown
        notes = next(" ".join(p["notes"]) for p in packets if "notes" in p)
        assert gap in notes and "The proof reads policy.json and not the code that applies it." in notes
    first, second = ([[(e["kind"], e["origin"]) for e in p["evidence"]] for p in asked[rule]] for rule in rules)
    assert first == second
    found = [c for c in report["reasoning"]["conclusions"] if c["claim"] in rules]
    assert len(found) == 2 and found[0]["strength"] == found[1]["strength"] != "established"


def test_code_answers_like_rules_that_a_proof_and_a_recorded_case_uphold(tmp_path, monkeypatch):
    rules, gap = ["A reviewer may read a draft.", "A supervisor may archive a draft."], "No captured code reads the policy."
    answers(monkeypatch, {**{grant: {"status": "unavailable", "reason": "Not in this test."} for grant in GRANTS.values()},
                          "skill.policy-proof.check": prove})
    script, asked = reviewer(lambda packet: decision("unknown", [], "unresolved", gap), rules), []

    def service(op, args):
        if op == "model.generate-json":
            asked.append(json.loads(args[1]).get("claim"))
        return script(op, args)

    values = {k.removeprefix("inputs.payload."): v for k, v in read_blueprint(ROOT / "software_verifier_suite").extension(
        "mn.ui")["setup_guide"]["sample"]["values"].items() if k.startswith("inputs.payload.") and "rules_folder" not in k}
    values |= {"input_folder": str(SAMPLE), "evidence_folder": str(SAMPLE.parent / "evidence")}
    report = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review",
                        config={"inputs": {"payload": values}, "review": {"spec_paths": "*.md"}}, wit_service=service)["final_artifact"]
    assert not set(asked) & set(rules)
    found = [c for c in report["reasoning"]["conclusions"] if c["claim"] in rules]
    answer = "policy.json decides every request as this rule says, and the recorded case agrees."
    assert [(c["answer"], c["strength"], c["answered_by"]) for c in found] == [(answer, "supported", "code")] * 2
    for c in found:
        assert sorted(e["origin"] for e in c["evidence"]) == ["formal proof", "recorded run"]
        assert c["turns_on"] == [e["id"] for e in c["evidence"]] and "code that applies policy.json" in c["missing"]
    # The answer explains the rule. It never settles the verdict.
    assert [r["status"] for r in report["results"]] == ["unknown"] * 2
    page = (tmp_path / "review/report.md").read_text().replace("\\", "")
    assert page.count(f"Best answer: {answer}") == 2
    assert "without the model" in (tmp_path / "review/web/index.html").read_text()


def test_a_reworded_access_rule_is_proved_from_its_source_line_unless_it_says_more(tmp_path, monkeypatch):
    lines = {"A reviewer must not archive a draft.": "The software must not allow a reviewer to archive a draft.",
             "A reviewer may read a draft.": "The software may allow a reviewer to read a draft during a freeze."}
    asked = answers(monkeypatch, {**{grant: {"status": "unavailable", "reason": "Not in this test."} for grant in GRANTS.values()},
                                  "skill.policy-proof.check": prove})
    script = reviewer(lambda packet: decision("unknown", [], "unresolved", "No captured code reads the policy."), list(lines))

    def service(op, args):
        answer = script(op, args)
        if op == "model.generate-json" and "numbered_lines" in args[1]:
            for rule in answer["rules"]:
                rule["statement"] = lines[rule["statement"]]
        return answer

    report, folder = review(SAMPLE, tmp_path, service, spec_paths="*.md")
    kept, broken = report["results"]
    assert (broken["status"], broken["change"], broken["proof"]["status"]) == ("fail", "regression", "violated")
    assert kept["status"] == "unknown" and "proof" not in kept
    assert {(r["roles"], r["access"], r["actions"]) for _, q in asked for r in q.get("rules") or []} == {("reviewer", "never", "archive")}
    assert f"New regression: {list(lines.values())[0]}" in (folder / "review-summary.md").read_text()


def test_a_recorded_result_is_reused_only_for_the_same_source(tmp_path, monkeypatch):
    asked = answers(monkeypatch, {"skill.code-proof.check": {"status": "holds", **LIMITS}})
    check = {"id": "label", "kind": "formal_check", "method": "code_check", "file": "dispatch.py", "function": "display_label",
             "ensures": "len(result) > 0", "requirement": "A label is never empty."}
    _, checks, folder = specialist("functional", SAMPLE, tmp_path / "a", scope={"checks": [check]})
    assert checks["label"]["status"] == "passed" and "within these limits" in checks["label"]["reason"]
    record = (folder / "formal/label-head.json").read_bytes()
    pin = sha256(record).hexdigest()
    evidence = tmp_path / "evidence"
    evidence.mkdir()
    (evidence / f"{pin}.json").write_bytes(record)
    asked.clear()

    def reuse(name, folder, **change):
        scope = {"checks": [{**check, "receipt_sha256": pin, **change}]}
        _, checks, _ = specialist("functional", folder, tmp_path / name, scope=scope, evidence_folder=str(evidence))
        return checks["label"]

    assert reuse("same", SAMPLE)["status"] == "passed"
    other = reuse("other", SAMPLE, ensures="len(result) > 1")
    assert other["status"] == "inconclusive" and "different question" in other["reason"]
    sides = {side: {"dispatch.py": (SAMPLE / side / "dispatch.py").read_text()} for side in ("base", "head")}
    sides["head"]["dispatch.py"] += "\nEXTRA = 1\n"
    stale = reuse("stale", comparison(tmp_path / "pair", **sides))
    assert stale["status"] == "inconclusive" and "out of date" in stale["reason"]
    assert not [r for op, r in asked if r.get("ensures")]


def test_a_reviewer_sees_formal_checks_with_the_rules_and_decides_what_counts(tmp_path, monkeypatch):
    rule = "A reviewer must not archive a draft."
    asked = answers(monkeypatch, {
        "skill.model-checking.catalog": lambda _: {"idempotent-retry": {"guards": {"ChecksAtomically": {"question": "Is it one step?"}}}},
        "skill.model-checking.check": model, "skill.code-proof.compare": DIFFERS,
        "skill.code-proof.check": {"status": "holds", **LIMITS},
        "skill.policy-proof.check": {"status": "checked", "results": [], "changes": {"added": {"requests": [], "complete": True}}}})
    base = reviewer(lambda packet: decision("unknown", [], "insufficient") if packet["evidence_ids"] else
                    {"decision": {"action": "read", "path": "policy.json", "start_line": 1, "end_line": 3}}, [rule])
    edits, seen, requests = [("behaves as it did", "Count toward the verdict: no", "Count toward the verdict: yes"),
                             ("design stays correct", "ChecksAtomically: unknown", "ChecksAtomically: maybe"),
                             ("design stays correct", "ChecksAtomically: unknown", "ChecksAtomically: yes")], [], []

    def service(op, args):
        reply = base(op, args)
        if op != "approvals.request":
            return reply
        request = json.loads(args[0])
        requests.append(request)
        document = json.loads((tmp_path / "review" / request["markdown_review"]["artifact_path"]).read_text())
        seen.append(document)
        if edits:
            words, before, after = edits.pop(0)
            item, = [i for i in document["items"] if words in i["markdown"]]
            assert before in item["markdown"]
            answer = {"id": item["id"], "title": item["title"], "markdown": item["markdown"].replace(before, after)}
            reply["receipt"] = receipt("revise", text=json.dumps(answer))
        return reply

    values = {"input_folder": str(SAMPLE)}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review", wit_service=service,
                         config={"inputs": {"payload": values}, "review": {"spec_paths": "*.md"}})
    assert "ChecksAtomically: unknown (Is it one step?)" in json.dumps(seen[0], ensure_ascii=False)
    assert "Your last edit was not applied" in json.dumps(seen[2]) and "Your last edit was not applied" not in json.dumps(seen[3])
    assert len(requests) == 4 and requests[0]["markdown_review"]["item_count"] == len(seen[0]["items"])
    checks = {c["id"]: c for c in outcome["final_artifact"]["specialist_report"]["checks"] if c["kind"] == "formal_check"}
    compared, = [c for c in checks.values() if "behaves as it did" in c["requirement"]]
    assert (compared["advisory"], compared["status"]) == (False, "failed")
    assert all(r["guards"]["ChecksAtomically"] is True for op, r in asked if op == "skill.model-checking.check")
    proof, = [c for c in outcome["final_artifact"]["specialist_report"]["plan"]["checks"] if c.get("rules")]
    assert proof["rule_ids"] == [outcome["final_artifact"]["rules"][0]["id"]]
    assert (tmp_path / "review/formal-plan.json").is_file()


@pytest.fixture(scope="module")
def services():
    with formal_checkers.running():
        yield


@pytest.mark.skipif(not os.environ.get("MN_FORMAL_CHECKERS"), reason="Set MN_FORMAL_CHECKERS=1 to build and start the real checkers")
@pytest.mark.parametrize("role", GRANTS)
def test_the_bundled_example_shows_every_method_with_the_real_checkers(role, services, tmp_path, monkeypatch):
    if role == "security":
        pytest.importorskip("z3")
    monkeypatch.setattr(wit_workflow_fixture, "FORMAL", formal_checkers.answer)
    values = read_blueprint(SUITE).extension("mn.ui")["setup_guide"]["sample"]["values"]
    scope = json.loads(values["inputs.payload.verification_scope"])
    owners = {"code_check": "functional", "design_model": "reliability"}
    scope = {"checks": [c for c in scope["checks"] if owners.get(c.get("method")) == role]}
    report, checks, folder = specialist(role, SAMPLE, tmp_path, scope=scope, timeout=200)
    found = {(c["attempts"][0]["formal"]["method"], c["advisory"]): c for c in formal(checks)}
    page = (folder / "web/index.html").read_text()
    if role == "functional":
        assert found["code_check", False]["status"] == "passed" and "Text has at most 4 ASCII characters." in page
    elif role == "compatibility":
        row = found["code_comparison", True]
        assert row["status"] == "failed" and "After: result is" in row["reason"]
    elif role == "security":
        assert "A reviewer can archive draft" in page and found["policy_proof", False]["status"] == "failed"
        assert "New access" in page
    else:
        change, = [c for c in report["change_results"] if c["check_id"] == "retry-design"]
        assert change["classification"] == "regression" and "At most one effect" in page
