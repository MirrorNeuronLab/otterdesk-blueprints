"""Drive approved-rule checks and change labels through the compiled verifier components."""
import json
import time
from pathlib import Path

import pytest

from block_workflow_fixture import run_sample
from mn_sdk.blueprints import read_blueprint
from mn_sdk.storage.published import published_output_items

ROOT = Path(__file__).resolve().parents[1]
SAMPLE = ROOT / "software_verifier_suite/examples/dispatch_review/comparison"


def decision(status, ids, support, explanation="The cited lines settle it."):
    return {"decision": {"action": "finish", "status": status, "confidence": 0.8, "explanation": explanation,
        "recommended_check": "Queue the same request twice and expect one entry.", "evidence_ids": ids,
        "assessment": {"support": support, "scope_matches": True, "conditions_checked": True, "requirement_kind": "behavior",
                       "enforcement_evidence_ids": ids, "missing_evidence": "", "reason_code": "insufficient_evidence"}}}


SITUATION = 'First request "A" arrives. Then the same request arrives again.'


def reasoned(prompt, packet):
    """Script the investigation: what was removed explains the finding, and the caller does not."""
    if prompt.startswith("Propose competing explanations"):
        said = ["The change removed the condition that prevents this.", "The code that calls this sends the wrong input."]
        return {"explanations": [{"statement": s, "would_show": "x", "would_rule_out": "y"} for s in said]}
    if prompt.startswith("Compare competing explanations"):
        first, second = (e["id"] for e in packet["explanations"][:2])
        links = []
        for e in packet["evidence"]:
            if e["kind"] in {"judgement", "finding", "run", "edit"} or e["origin"] == "security verifier":
                links.append({"evidence_id": e["id"], "explanation_id": first, "effect": "supports", "why": "It shows the missing condition."})
            elif e["kind"] == "code":
                links.append({"evidence_id": e["id"], "explanation_id": second, "effect": "undercuts", "why": "The caller sends it once."})
        # Only a few items at a time, and never a requirement or a note about the capture.
        assert "notes" not in packet and len(packet["evidence"]) <= 4
        assert not {"requirement", "note"} & {e["kind"] for e in packet["evidence"]}
        return {"links": links}
    if prompt.startswith("Judge independently which explanation"):
        # The explanations come in the other order here, and nothing says how the evidence was weighed.
        assert set(packet) == {"question", "claim", "observed", "explanations", "evidence", "notes"}
        return {"choice": packet["explanations"][-1]["id"], "evidence_ids": [packet["evidence"][0]["id"]], "objection": "",
                "missing": "Queue one request twice. One entry means that the caller is responsible."}
    return None


def receipt(option, **answer):
    """What Core records when a supervisor answers: the answer and when it arrived."""
    return {"answer": {"option_id": option, **answer}, "received_at": int(time.time() * 1000)}


def reviewer(investigate, rules):
    """Approve every rule and script the model. `investigate(packet)` answers one investigation turn."""
    decisions = {}

    def service(op, args):
        if op == "approvals.request":
            request = json.loads(args[0])
            decisions[request["request_id"]] = {"metadata": request, "state": "answered",
                                                "receipt": receipt("approve")}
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
        if (answer := reasoned(prompt, packet)) is not None:
            return answer
        if prompt.startswith("Investigate"):
            return investigate(packet)
        if prompt.startswith("Turn exactly one approved software rule"):
            assert set(packet) == {"rule"}
            return {"decision": {"action": "finish", "applied_input": SITUATION}}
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
    # The outage is set aside, the next rule gets its turn, and the first is tried once more at the end.
    assert calls == [True] * 3 + [False] + [True] * 3
    assert "The model was unavailable" in (folder / "web/index.html").read_text()
    # Only the requirement is known about the first rule, so nothing is asked and nothing is guessed.
    found, = report["reasoning"]["conclusions"]
    assert found["undecidable"] and found["strength"] == "open" and "answer" not in found
    assert found["reason"] == "The capture holds no evidence that could settle it."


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


def answering(investigate, rules, run, edits=()):
    """A supervisor who sends each edit in turn, then approves. Every shown document is kept."""
    base, edits, shown = reviewer(investigate, rules), list(edits), []

    def service(op, args):
        reply = base(op, args)
        if op == "approvals.request":
            request = json.loads(args[0])
            shown.append(json.loads((run / request["markdown_review"]["artifact_path"]).read_text()))
            if edits:
                statement, text = edits.pop(0)
                rule, = [i for i in shown[-1]["items"] if i["markdown"] == statement]
                reply["receipt"] = receipt("revise", text=json.dumps(
                    {"id": rule["id"], "title": rule["title"], "markdown": text}))
        return reply

    return service, shown


def read_then_pass(packet):
    if not packet["evidence_ids"]:
        return {"decision": {"action": "read", "path": "queue.py", "start_line": 1, "end_line": 3}}
    return decision("pass", packet["evidence_ids"], "supported")


GUARDED = "def add(queue, request):\n    if request not in queue:\n        queue.append(request)\n"


def test_custom_rules_replace_the_documents_and_keep_their_id(tmp_path):
    source, custom = tmp_path / "source", tmp_path / "custom"
    source.mkdir(), custom.mkdir()
    (source / "SPEC.md").write_text("The document rule holds.\n")
    (source / "queue.py").write_text(GUARDED)
    (custom / "team.md").write_text("# Team rules\n\n## RETRY-1 — One queue entry\n\nA retry must add one entry.\n")

    def service(op, args):
        assert op != "model.generate-json" or "numbered_lines" not in json.loads(args[1]), "a document was read"
        return checked(op, args)

    checked = reviewer(read_then_pass, [])
    values = {"input_folder": str(source), "rules_folder": str(custom)}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review",
                         config={"inputs": {"payload": values}, "review": {"rules_mode": "replace"}}, wit_service=service)
    result, = outcome["final_artifact"]["results"]
    assert (result["rule_id"], result["status"]) == ("RETRY-1", "pass")
    folder = tmp_path / "review"
    assert "## RETRY-1 — One queue entry" in (folder / "approved-rules.md").read_text()

    # The exported rules are a valid custom rules folder for the next review.
    again = tmp_path / "again"
    again.mkdir()
    (again / "approved-rules.md").write_text((folder / "approved-rules.md").read_text())
    values["rules_folder"] = str(again)
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="second",
                         config={"inputs": {"payload": values}, "review": {"rules_mode": "replace"}}, wit_service=service)
    assert [r["rule_id"] for r in outcome["final_artifact"]["results"]] == ["RETRY-1"]


def test_an_approval_given_in_time_holds_when_the_review_outlasts_its_deadline(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    (source / "SPEC.md").write_text("The first rule holds.\n")
    (source / "queue.py").write_text(GUARDED)
    base, outlasted = reviewer(read_then_pass, ["The first rule holds."]), []

    def service(op, args):
        if op == "model.generate-json" and "numbered_lines" not in json.loads(args[1]) and not outlasted:
            deadline = json.loads((tmp_path / "review/rules-review-request.json").read_text())["expires_at"]
            time.sleep(max(0, deadline / 1000 - time.time()) + 0.1)
            outlasted.append(deadline)
        return base(op, args)

    values = {"input_folder": str(source)}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review", wit_service=service,
                         config={"inputs": {"payload": values}, "review": {"human_review_timeout_seconds": 5}})
    assert outlasted and [r["status"] for r in outcome["final_artifact"]["results"]] == ["pass"]


def test_a_saved_explanation_preference_is_not_a_rule(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    (source / "SPEC.md").write_text("The first rule holds.\n")
    (source / "queue.py").write_text(GUARDED)
    values = {"input_folder": str(source), "supervisor_instructions": [
        {"kind": "communication", "text": "Keep the reasons short."}, "A retry must add one entry."]}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review",
                         config={"inputs": {"payload": values}},
                         wit_service=reviewer(read_then_pass, ["The first rule holds."]))
    rules = json.loads((tmp_path / "review/rules.json").read_text())["rules"]
    assert {r["statement"] for r in rules} == {"The first rule holds.", "A retry must add one entry."}
    assert len(outcome["final_artifact"]["results"]) == 2


def test_the_supervisor_can_leave_a_rule_out_and_bring_one_back(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    rules = ["The first rule holds.", "The second rule holds."]
    (source / "SPEC.md").write_text("\n".join(rules) + "\n")
    (source / "queue.py").write_text(GUARDED)
    checked = []

    def investigate(packet):
        checked.append(packet["rule"]["statement"])
        return read_then_pass(packet)

    service, shown = answering(investigate, rules, tmp_path / "review", [
        (rules[0], "Skip: covered by another team"), (rules[1], "Skip: old"), (rules[1], rules[1])])
    report, folder = review(source, tmp_path, service)
    assert set(checked) == {rules[1]} and len(shown) == 4
    assert [r["statement"] for r in report["coverage"]["left_out"]] == [rules[0]]
    assert report["coverage"]["left_out"][0]["left_out_reason"] == "covered by another team"
    assert "covered by another team" in (folder / "report.md").read_text()


def test_the_page_carries_the_cited_source_and_the_handoff_files(tmp_path):
    rule = "A retried dispatch request must create exactly one queue entry."

    def investigate(packet):
        # The capture is small, so the model gets all of it with the rule and needs no request to read it.
        assert packet["complete_capture"] and not packet["history"]
        assert "SPEC.md" in {f["path"] for f in packet["opening_files"] if not f["id"]}
        code, = [f for f in packet["opening_files"] if f["path"] == "dispatch.py"]
        assert code["id"] in packet["evidence_ids"]
        return decision("pass", [code["id"]], "supported") if "if request not in queue" in code["text"] else decision(
            "fail", [code["id"]], "contradicted", "A repeated request is appended again.")

    report, folder = review(SAMPLE, tmp_path, reviewer(investigate, [rule]), spec_paths="*.md")
    assert report["verdict"] == "FAIL"
    page = (folder / "web/index.html").read_text()
    assert 'data-excerpt="' in page and "queue.append(request)" in page and "Copy fix brief" in page
    summary, brief = (folder / "review-summary.md").read_text(), (folder / "fix-brief.md").read_text()
    for text in (summary, brief):
        assert rule in text and "dispatch.py" in text
    assert "Queue the same request twice" in brief
    published = {output["path"] for output in published_output_items(folder)}
    assert {"report.md", "review-summary.md", "fix-brief.md", "approved-rules.md"} <= published


def test_both_reviewers_trace_the_same_input_and_a_disagreement_says_why(tmp_path):
    rule, given = "A retried dispatch request must create exactly one queue entry.", 'Request "A" arrives twice.'
    asked = []

    def investigate(packet):
        code, = [f["id"] for f in packet["opening_files"] if f["path"] == "dispatch.py"]
        answer = decision("fail", [code], "contradicted", "THE DRAFT VERDICT")
        answer["decision"]["applied_input"] = given
        return answer

    approve = reviewer(investigate, [rule])

    def service(op, args):
        if op == "model.generate-json" and "applied_input" in (packet := json.loads(args[1])):
            asked.append(packet)
            assert "THE DRAFT VERDICT" not in args[1] and "status" not in packet
            if len(asked) >= 2:
                return decision("unknown", [], "unresolved", "The retry path is not shown.")
        return approve(op, args)

    report, folder = review(SAMPLE, tmp_path, service, spec_paths="*.md")
    result, = report["results"]
    # The third request is a second look, which stays undecided and so changes nothing.
    assert [p["applied_input"] for p in asked] == [given, given, SITUATION] and asked[0] == asked[1]
    # Only dispatch.py was cited, and the reviewers still get the code that calls it.
    assert {"dispatch.py", "delivery.py"} <= {e["path"] for e in asked[0]["evidence"].values()}
    assert (result["status"], result["reason"], result["applied_input"]) == ("unknown", "reviewer_disagreement", given)
    assert "One reviewer answered unknown: The retry path is not shown." in (folder / "web/index.html").read_text()


@pytest.mark.parametrize("doubt,settled", [("unknown", True), ("pass", False)])
def test_an_undecided_reviewer_gets_a_second_look_and_an_opposed_one_does_not(tmp_path, doubt, settled):
    rule, asked = "A retried dispatch request must create exactly one queue entry.", []

    def investigate(packet):
        code, = [f["id"] for f in packet["opening_files"] if f["path"] == "dispatch.py"]
        status = "pass" if packet["revision"] == "base" else "fail"
        answer = decision(status, [code], "supported" if status == "pass" else "contradicted")
        answer["decision"]["applied_input"] = "A retry arrives."
        return answer

    script = reviewer(investigate, [rule])

    def service(op, args):
        if op == "model.generate-json" and "applied_input" in (packet := json.loads(args[1])):
            asked.append(packet["applied_input"])
            if len(asked) == 1:
                return decision(doubt, sorted(packet["evidence"]), "unresolved", "Nothing fixes the number of copies.")
        return script(op, args)

    report, folder = review(SAMPLE, tmp_path, service, spec_paths="*.md")
    result, = report["results"]
    page = (folder / "web/index.html").read_text()
    if settled:
        assert (result["status"], result["change"], result["reason"]) == ("fail", "regression", None)
        assert asked[1:4] == [SITUATION] * 3 and "disagreement" not in result
        assert result["second_look"]["disagreement"]["explanation"] == "Nothing fixes the number of copies."
        assert "A second look traced a plainer example through the code" in page
    else:
        assert (result["status"], result["reason"]) == ("unknown", "reviewer_disagreement") and asked == ["A retry arrives."]
        assert "second_look" not in result


def test_a_rule_the_first_check_gave_up_on_gets_one_blind_second_look(tmp_path):
    rule, seen = "A retried dispatch request must create exactly one queue entry.", []

    def investigate(packet):
        code = [f["id"] for f in packet["opening_files"] if f["id"] and f["path"].endswith(".py")]
        return decision("unknown", code, "unresolved", "NO RETRY PATH IS SHOWN.")

    script = reviewer(investigate, [rule])

    def service(op, args):
        if op == "model.generate-json" and "applied_input" in (packet := json.loads(args[1])):
            seen.append(packet)
            assert packet["applied_input"] == SITUATION and "NO RETRY PATH" not in args[1]
        return script(op, args)

    report, folder = review(SAMPLE, tmp_path, service, spec_paths="*.md")
    result, = report["results"]
    assert (result["status"], result["base"]["status"], result["change"], result["reason"]) == ("fail", "pass", "regression", None)
    assert result["second_look"] == {"first_explanation": "NO RETRY PATH IS SHOWN."}
    assert len(seen) == 6  # A trace and two reviews for each commit.
    assert "A second look traced one example through the code" in (folder / "web/index.html").read_text()


def test_a_review_without_a_problem_publishes_no_fix_brief(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    (source / "SPEC.md").write_text("The first rule holds.\n")
    (source / "queue.py").write_text(GUARDED)
    _, folder = review(source, tmp_path, reviewer(read_then_pass, ["The first rule holds."]))
    assert (folder / "review-summary.md").is_file() and not (folder / "fix-brief.md").exists()
    assert "Copy fix brief" not in (folder / "web/index.html").read_text()


def test_the_suite_reads_the_rules_that_the_architecture_advisor_exports(tmp_path):
    from importlib.util import module_from_spec, spec_from_file_location
    spec = spec_from_file_location("advisor_rules", ROOT / "software_architecture_advisor/payloads/domain/verification_rules.py")
    advisor = module_from_spec(spec)
    spec.loader.exec_module(advisor)
    source, custom = tmp_path / "source", tmp_path / "custom"
    source.mkdir(), custom.mkdir()
    (source / "queue.py").write_text(GUARDED)
    (custom / "rules.md").write_text(advisor.markdown([{"id": "W-0123456789abcdef", "goal": "Keep one entry per request",
        "files": ["queue.py"], "acceptance": "A retry must add one entry.", "constraints": "Callers must not change."}], "s1"))
    values = {"input_folder": str(source), "rules_folder": str(custom)}

    def reject(op, args):
        assert op == "approvals.request", op
        return {"metadata": json.loads(args[0]), "state": "answered", "receipt": receipt("reject")}

    with pytest.raises(RuntimeError, match="supervisor rejected"):
        run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review", wit_service=reject,
                   config={"inputs": {"payload": values}, "review": {"rules_mode": "replace"}})
    rules = json.loads((tmp_path / "review/rules.json").read_text())["rules"]
    assert {r["id"]: r["statement"] for r in rules} == {
        "W-0123456789abcdef-done": "A retry must add one entry.", "W-0123456789abcdef-keep": "Callers must not change."}
