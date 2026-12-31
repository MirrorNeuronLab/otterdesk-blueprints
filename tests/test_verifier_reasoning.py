"""Follow findings from evidence to a conclusion through the compiled verifier suite."""
import json
import re

import pytest

from block_workflow_fixture import run_sample
from mn_sdk.storage.published import published_output_items
from test_verifier_rules import GUARDED, comparison, decision, reviewer

RULES = ["A retried request must be queued once.", "A label must keep its case."]
SPEC = "\n".join(RULES) + "\n"
WORKER = "from queue import add\n\ndef work(queue, request):\n    add(queue, request)\n"
MAIN = "from worker import work\n\ndef serve(queue, request):\n    work(queue, request)\n"
TEST = "from main import serve\n\ndef test_serve():\n    serve([], 'a')\n"


def run(tmp_path, service, limits, callers=True):
    files = {"SPEC.md": SPEC} | ({"worker.py": WORKER, "main.py": MAIN, "test_main.py": TEST} if callers else {})
    broken = GUARDED.replace("    if request not in queue:\n        queue", "    queue")
    values = {"input_folder": str(comparison(tmp_path / "pair", {**files, "queue.py": GUARDED}, {**files, "queue.py": broken}))}
    outcome = run_sample("software_verifier_suite", inputs=values, runs_root=tmp_path, run_id="review", wit_service=service,
                         config={"inputs": {"payload": values}, "reasoning": limits})
    return outcome["final_artifact"], tmp_path / "review"


def investigate(packet):
    code, = [f for f in packet["opening_files"] if f["path"] == "queue.py"]
    if packet["rule"]["statement"] == RULES[1]:
        return decision("unknown", [code["id"]], "unresolved", "No supplied code handles labels.")
    if "if request not in queue" in code["text"]:
        return decision("pass", [code["id"]], "supported")
    return decision("fail", [code["id"]], "contradicted", "A repeated request is appended again.")


def test_a_finding_is_followed_from_its_evidence_to_a_cause(tmp_path):
    base, asked = reviewer(investigate, RULES), []

    def service(op, args):
        if op == "model.generate-json" and "explanations" in (packet := json.loads(args[1])):
            asked.append((args[0].split()[0], packet))
        return base(op, args)

    report, folder = run(tmp_path, service, {"max_inquiries": 1, "max_passes": 2})
    reasoning = report["reasoning"]
    found, = reasoning["conclusions"]
    assert report["verdict"] == "FAIL" and found["claim"] == RULES[0]
    assert found["answer"] == "The change removed the condition that prevents this."
    # Reading the code in several ways is still only reading. No run or proof confirms the cause.
    assert found["strength"] == "supported" and "No recorded run or proof confirms it." in found["reason"]
    assert found["dependents"] == ["work", "serve"] and found["tests"] == ["test_serve"]
    assert reasoning["starts"][0]["name"] == "add" and [q["claim"] for q in reasoning["not_followed"]] == [RULES[1]]
    assert {"security", "compatibility", "reliability"} <= {c["role"] for c in reasoning["connections"]}

    # Every citation in the chain is a line of the captured change.
    for place in [e["place"] for e in found["evidence"] if e["place"]] + [p for c in reasoning["connections"] for p in c["places"]]:
        text = (tmp_path / "pair" / place["side"] / place["path"]).read_text().splitlines()
        assert place["quote"] == "\n".join(text[place["start_line"] - 1:place["end_line"]])
    graph = json.loads((folder / "evidence-graph.json").read_text())
    nodes = {n["id"]: n for n in graph["nodes"]}
    assert all(e["from"] in nodes and e["to"] in nodes for e in graph["edges"])
    step = {(e["kind"], nodes[e["from"]]["kind"], nodes[e["to"]]["kind"]) for e in graph["edges"]}
    assert {("supports", "evidence", "explanation"), ("undercuts", "evidence", "explanation"), ("answers", "explanation", "question"),
            ("asks", "requirement", "question"), ("uses", "test", "code")} <= step

    # The page draws the chain, and the drawing brings no script or style of its own.
    page = (folder / "web/index.html").read_text()
    maps = re.findall(r'<svg[^>]*role="img".*?</svg>', page, re.S)
    assert len(maps) == 2 and "Conclusion" in maps[1] and "data-excerpt=" in maps[1]
    assert not any("<script" in m or "style=" in m for m in maps)
    assert "Causes and evidence" in page and "Reach" in page
    for name in ("fix-brief.md", "review-summary.md"):
        assert found["answer"] in (folder / name).read_text(), name
    assert "evidence-graph.json" in {o["path"] for o in published_output_items(folder)}
    # The blind request saw the evidence and no trace of how it was weighed.
    blind = [p for word, p in asked if word == "Judge"]
    assert blind and all("links" not in p for p in blind)


@pytest.mark.parametrize("settles", [True, False])
def test_explanations_that_say_the_same_give_way_to_new_ones_once(tmp_path, settles):
    base, framed = reviewer(investigate, RULES), []
    same = ["The change removed the guard, so each retry is appended.", "The missing guard lets every copy through."]
    other = "The caller sends two different requests."

    def service(op, args):
        if op != "model.generate-json" or "claim" not in (packet := json.loads(args[1])):
            return base(op, args)
        tried = [e["statement"] for e in packet["explanations"]]
        if args[0].startswith("Propose competing"):
            framed.append((tried, len(packet["evidence"])))
            new = same if not tried else [other] if settles else ["The guard was dropped."]
            return {"explanations": [{"statement": s, "would_show": "x", "would_rule_out": "y"} for s in new]}
        if args[0].startswith("Compare competing"):
            # Nothing tells two wordings of one cause apart. A real rival makes the edit speak.
            return {"links": [{"evidence_id": e["id"], "explanation_id": x["id"], "effect": "undercuts" if x["statement"] == other else "supports",
                               "why": "It shows the missing guard."} for e in packet["evidence"] if e["kind"] == "edit"
                              for x in packet["explanations"]] if other in tried else []}
        return {**base(op, args), "choice": next(e["id"] for e in packet["explanations"] if e["statement"] == same[0])}

    report, _ = run(tmp_path, service, {"max_inquiries": 1, "max_passes": 5}, callers=False)
    found, = report["reasoning"]["conclusions"]
    # The second list was asked for on the same evidence, and there is never a third.
    assert framed == [([], framed[0][1]), (same, framed[0][1])]
    if settles:
        assert (found["answer"], found["strength"]) == (same[0], "supported") and "also fits explanation 2" in found["reason"]
    else:
        assert found["strength"] == "open" and found["answer"] is None and len(found["explanations"]) == 3


@pytest.mark.parametrize("mode", ["outage", "invented", "disagrees", "unweighed"])
def test_the_model_cannot_change_the_verdict_or_overstate_a_cause(tmp_path, mode):
    base = reviewer(investigate, RULES)

    def service(op, args):
        if op != "model.generate-json" or "claim" not in (packet := json.loads(args[1])):
            return base(op, args)
        if mode == "outage" or mode == "unweighed" and args[0].startswith("Compare competing"):
            raise RuntimeError("model_request_failed")
        reply = base(op, args)
        if mode == "invented" and "links" in reply:
            return {"links": [{**row, "evidence_id": "e99"} for row in reply["links"]]}
        if mode == "disagrees" and "choice" in reply:
            return {**reply, "choice": packet["explanations"][0]["id"]}
        return reply

    report, folder = run(tmp_path, service, {"max_inquiries": 1, "max_passes": 1})
    found, = report["reasoning"]["conclusions"]
    assert report["verdict"] == "FAIL" and report["results"][0]["status"] == "fail"
    page, brief = (folder / "web/index.html").read_text(), (folder / "fix-brief.md").read_text()
    assert found["dependents"] == ["work", "serve"] and "Reach:" in brief
    if mode == "disagrees":
        assert found["strength"] == "contested" and "Possible cause: " in brief and "The evidence is contested." in brief
    elif mode == "unweighed":
        # The blind review still points at a cause, and the report says that nothing backs it.
        assert found["strength"] == "contested" and found["evidence_read"] == 0 < found["evidence_not_read"]
        assert "The evidence was not weighed." in brief and "Not weighed: " in page
    else:
        assert found["strength"] == "open" and "ause: " not in brief
        assert ("The model was unavailable" in page) == (mode == "outage")
