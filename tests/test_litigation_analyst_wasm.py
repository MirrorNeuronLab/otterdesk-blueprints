"""Run the Wasmtime litigation analyst end to end on the bundled TX-104 example.

Every step and every child-round task runs the prepared components in the
MirrorNeuron Wasmtime runner. Question drafting runs a pinned mn-motifs
command; the rounds are the `bounded_child_rounds` motif. Memory calls reach the
real Membrane component through the mn-sdk host (`membrane-host` example server: native DuckDB, file
store and log). The model is a test stand-in that answers each structured
request with exact spans of the passages it was shown, so the checks below are
about the workflow's guarantees, not about model quality.
"""
import csv
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
import threading

import pytest

from mn_sdk.common.committed_artifacts import CommittedJsonStore
from wit_workflow_fixture import invoke_phase
from workspace_paths import companion_workspace

CATALOG = Path(__file__).resolve().parents[1]
ROOT = CATALOG / "litigation_analyst"
EXAMPLE = ROOT / "examples" / "approval_reversal_case"
WORKSPACE = companion_workspace(CATALOG)
INPUTS = "mn_local_inputs"
SENTINEL = json.loads((EXAMPLE / "expected.json").read_text())["privileged_sentinel_must_not_appear_in_findings"]
# Core gives a job Membrane memory only when the run config enables it; the
# stand-in server uses the same index families.
MEMBRANE = json.loads((ROOT / "config" / "default.json").read_text())["membrane"]
INDEXES = ",".join(MEMBRANE["indexes"])

sys.path[:0] = [str(WORKSPACE / "mn-skills" / name / "src") for name in ("email_archive_skill", "web_report_skill")]


@pytest.fixture(scope="module")
def prepared(tmp_path_factory):
    runner = os.environ.get("MN_WASMTIME_HOST_BIN", "mn-wasmtime-runner")
    if shutil.which(runner) is None:
        pytest.skip("Install the MirrorNeuron Wasmtime runner to exercise the prepared workflow")
    sdk = os.environ.get("MN_SDK_BIN") or shutil.which("mn-sdk") or WORKSPACE / "mn-sdk/rust/target/debug/mn-sdk"
    serve = os.environ.get("MN_MEMBRANE_SERVE_BIN") or WORKSPACE / "mn-sdk/rust/target/debug/examples/serve"
    if shutil.which(sdk) is None or not Path(serve).is_file():
        pytest.skip("Build the native mn-sdk and the membrane-host `serve` example")
    output = tmp_path_factory.mktemp("litigation") / "bundle"
    done = subprocess.run([sdk, "prepare", ROOT, output, "--skills", WORKSPACE / "mn-skills"],
                          capture_output=True, check=False, text=True, timeout=180,
                          env={**os.environ, "MN_OFFLINE": "1"})
    assert done.returncode == 0, done.stderr
    manifest = json.loads(done.stdout)["manifest"]
    configs = {node["node_id"].split("__")[0]: node["config"] for node in manifest["agents"]["nodes"]
               if node.get("config", {}).get("runner_module")}
    return manifest, configs, output / "payloads", Path(serve)


def _step_config(config, worker):
    fields = {}
    for name, path in worker.get("wasm_config_fields", {}).items():
        value = config
        for key in path:
            value = value.get(key) if isinstance(value, dict) else None
        fields[name] = value
    return {**worker, "wasm_config": {**worker.get("wasm_config", {}), **fields,
                                      "operation": worker["wasm_config"]["operation"]}}


class Membrane:
    """One job's memory behind the mn-sdk host, bound to the calling run."""

    def __init__(self, serve, job_dir):
        self.process = subprocess.Popen([str(serve), str(job_dir), INDEXES], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, text=True)
        self.lock = threading.Lock()

    def __call__(self, run, op, args):
        with self.lock:
            self.process.stdin.write(json.dumps({"run": run, "op": op, "args": args}) + "\n")
            self.process.stdin.flush()
            return json.loads(self.process.stdout.readline())

    def close(self):
        self.process.stdin.close()
        self.process.wait(30)


def _first_line(text):
    for line in text.splitlines():
        if len(line.strip()) >= 20 and line.strip() in text:
            return line.strip()
    return text.strip()[:60]


def answer(request):
    """The test model: valid answers built from the supplied passages only."""
    task = request.get("task")
    if task == "draft_case_questions":
        return {"questions": [{"question": "Which records show how TX-104 was posted and reversed in the ledger?",
                               "rationale": "The ledger and reconciliation are in the sources.",
                               "search_terms": ["ledger", "reversal"]}]}
    passages = request.get("passages", [])
    if task in ("evidence_collector", "counterevidence_checker"):
        bearing = "contradicts" if task == "counterevidence_checker" else "supports"
        return {"evidence": [{"item_id": p["item_id"], "quote": _first_line(p["text"]), "bearing": bearing}
                             for p in passages[:3]]}
    if task == "connect_evidence":
        # Connect each passage to the first anchor it shares an entity with.
        texts = {a["item_id"]: a["text"] for a in request["anchors"]}
        return {"connections": [{"from_item": p["ties"][0]["anchor"], "to_item": p["item_id"], "relation": "same_event",
                                 "from_quote": _first_line(texts[p["ties"][0]["anchor"]]),
                                 "to_quote": _first_line(p["text"] or texts[p["item_id"]])}
                                for cited in (False, True) for p in [p for p in request["connected"] if p["also_anchor"] == cited][:2]]}
    if task == "frame_hypotheses":
        return {"hypotheses": [{"statement": "TX-104 was approved in full.", "expects": "An approval for the amount requested"},
                               {"statement": "Only part of TX-104 was approved.", "expects": "An approval that names a lower amount"}]}
    if task == "weigh_evidence":
        # The approval and the reconciliation tell the explanations apart; the rest fit both.
        split = ("03_limited_approval.eml", "05_reconciliation.eml")
        return {"weights": [{"evidence": e["evidence"], "explanation": h, "why": "Read with the approval.",
                             "effect": "undercuts" if h == "H1" and e["source"].endswith(split) else "supports"}
                            for e in request["evidence"] for h in ("H1", "H2")]}
    if task == "find_leads":
        return {"questions": [{"question": f"What does {p['source']} add?", "item_id": p["item_id"],
                               "about": request["answers"][0]["question_id"], "rationale": "No question used it."}
                              for p in request["unused_passages"][:1]]}
    if task == "draw_conclusions":
        usable = [a["question_id"] for a in request["answers"] if a["usable"]]
        return {"conclusions": [{"statement": "The posting went beyond the approval.", "rests_on": usable[:2],
                                 "reasoning": "The approval was for less than the amount posted."},
                                {"statement": "The director knew of the difference.", "rests_on": usable[:1], "reasoning": "Implied."}],
                "tensions": [{"between": usable[:2], "issue": "The two answers date the approval differently."}]}
    if task == "review_conclusions":
        return {"checks": [{"id": d["id"], "decision": "reject" if "knew" in d.get("statement", "") else "accept",
                            "reason": "No answer shows knowledge." if "knew" in d.get("statement", "") else "It follows."}
                           for d in request["drafts"]]}
    if task == "assess_hypothesis":
        favoured = [e["id"] for e in request["explanations"] if e["standing"] == "favoured"]
        # One passage that speaks against the answer, and one that does not.
        contrary = {o["item_id"] for o in request["observations"] if o["bearing"] == "contradicts"}
        chosen = [p for p in passages if p["item_id"] in contrary][:1] + [p for p in passages if p["item_id"] not in contrary][:1]
        cites = [{"item_id": p["item_id"], "quote": _first_line(p["text"])} for p in chosen]
        return {"status": "mixed" if cites else "insufficient",
                "short_answer": "The records describe TX-104 but not its settlement.",
                "finding": "The cited records describe the request, approval and ledger entries for TX-104.",
                "citations": cites,
                "qualifications": ["The ledger net does not by itself prove external bank settlement."],
                "settled_on": favoured[0] if favoured else "none",
                "would_change": "An approval that names USD 12,500.",
                "gaps": ["Bank statement or external settlement confirmation."],
                "follow_up_question": "Which reconciliation covers TX-104?" if "authorization" in request["question"] else ""}
    if task == "review_finding":
        return {"decision": "accept", "reasons": ["Each statement is quoted from its passage."]}
    raise ValueError("unexpected model request " + str(task))


class Host:
    def __init__(self, store, staged, membrane, run_id, decisions, model):
        self.store, self.staged, self.membrane, self.run_id = store, staged, membrane, run_id
        self.decisions, self.model = list(decisions), model
        self.approvals, self.ops, self.requests, self.input_sizes = {}, [], [], []
        self.lock = threading.Lock()

    def __call__(self, op, args):
        with self.lock:
            self.ops.append(op)
        if op == "model.generate-json":
            request = json.loads(args[1])
            request = request.get("request", request)
            self.requests.append(request)
            self.input_sizes.append(len(args[1].encode()))
            return self.model(request)
        if op.startswith("skill.membrane."):
            return self.membrane(self.run_id, op.removeprefix("skill.membrane."), json.loads(args[0]))
        if op == "approvals.request":
            # Core's limits on the request, and one human decision per revision.
            request = json.loads(args[0])
            assert len(args[0].encode()) <= 24_000 and set(request) <= {
                "request_id", "prompt", "summary", "expires_at", "markdown_review", "review_revision"}
            if request["request_id"] not in self.approvals:
                option, edit = self.decisions.pop(0)
                reply = {"option_id": option, **({"text": json.dumps(edit)} if edit else {})}
                self.approvals[request["request_id"]] = {"metadata": request, "state": "responded",
                                                         "receipt": {"answer": reply, "received_at": 2000}}
            return self.approvals[request["request_id"]]
        if op == "approvals.status":
            if args[0] not in self.approvals:
                raise ValueError("not_found")
            return self.approvals[args[0]]
        if op == "skill.source-files.capture-input":
            row = json.loads(args[0])
            assert row["payload_path"] == INPUTS + "/case"
            data = (self.staged / "case" / row["relative_path"]).read_bytes()
            prefix = "source-files/" + row["sha256"]
            content = self.store.commit_bytes(prefix + "/chunks/0", data, kind="block_input_chunk", mode=0o644).to_dict()
            return {"content": content}
        if op == "skill.email-archive.read-messages":
            from mn_email_archive_skill import wit as email
            store = self.store

            class Invocation:
                def input_bytes(self, *, encoded=None, reference=None, max_bytes):
                    return store.path(reference["path"]).read_bytes()
            return email.read_messages(Invocation(), **json.loads(args[0]))
        raise ValueError("Unbound test service " + op)


def _run(prepared, tmp_path, decisions=(("approve", None),), use_defaults=False, matter_bytes=None, extra=None, model=answer):
    from mn_sdk.blueprints import read_blueprint, resolve_config
    manifest, workers, bundle, serve = prepared
    package = read_blueprint(ROOT)
    sample = package.document("mn.ui")["setup_guide"]["sample"]["values"]
    payload = {key.removeprefix("inputs.payload."): value for key, value in sample.items()
               if key.startswith("inputs.payload.")}
    overrides = {} if use_defaults else {"inputs": {"payload": payload}}
    config = resolve_config(package, overrides).data
    payload = config["inputs"]["payload"]
    staged = bundle / INPUTS
    if staged.exists():
        shutil.rmtree(staged)
    # Exercise the actual desktop sample selections, including the exclusions.
    assert payload["input_folder"].startswith("@/") and payload["matter_file"].startswith("@/")
    shutil.copytree(ROOT / payload["input_folder"][2:], staged / "case")
    matter = ROOT / payload["matter_file"][2:]
    (staged / "matter.json").write_bytes(matter.read_bytes() if matter_bytes is None else matter_bytes)
    for name, data in (extra or {}).items():
        (staged / "case" / name).parent.mkdir(parents=True, exist_ok=True)
        (staged / "case" / name).write_bytes(data)
    run_dir = tmp_path / "run"
    run_dir.mkdir(parents=True)
    store = CommittedJsonStore(run_dir)
    assert config["membrane"]["enabled"] is True, "Core refuses Membrane calls for a job without memory"
    membrane = Membrane(serve, tmp_path / "job")
    host = Host(store, staged, membrane, "run-1", decisions, model)
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": "run-1"}
    configs = {name: _step_config(config, worker) for name, worker in workers.items() if "wasm_config" in worker}

    def step(name, payload, output="result"):
        return invoke_phase(configs[name], payload, environment, service=host, timeout=180, output=output)

    try:
        sources = step("prepare_case_sources", {"input_folder": str(EXAMPLE), "output_folder": str(tmp_path / "out")})
        indexes = step("build_case_indexes", {"previous": sources}, output=None)
        drafted = step("draft_case_questions", {"request": indexes["request"]})
        approval = step("review_case_questions", {"previous": indexes["result"], "questions": drafted})
        def at(value, path):
            for part in path:
                value = value[part]
            return value

        # Use the generated source's direct dependencies and input mappings.
        # The runtime only makes those upstream outputs available to the seeder.
        source = next(n["config"] for n in manifest["agents"]["nodes"]
                      if n["node_id"] == "investigate_case_evidence__start")
        completed = {"build_case_indexes": indexes, "review_case_questions": {"result": approval}}
        upstream = {step_id: completed[step_id] for step_id in source["required_upstreams"]}
        seed_input = {name: at(upstream[ref["step_id"]], ref["path"])
                      for name, ref in source["fields"].items()}
        seeded = step("investigate_case_evidence", seed_input, output=None)

        # Core starts the child workflow from the logical sink's mapped outputs.
        steps = {s["id"]: s for s in manifest["workflow"]["steps"]}
        spec = manifest["workflow"]["child_workflows"]["investigate_case_evidence"]
        seed_outputs = {name: at(seeded, mapping.get("path", [])) for name, mapping in
                        steps["investigate_case_evidence"]["implementation"]["step_graph"]["output"]["fields"].items()}
        seed = at({"outputs": seed_outputs}, spec["inputs"]["seed"])
        rounds, child = [], {"round": 0, "revision": 0, "phase": "planning", "results": []}
        while True:
            plan = step("round_planner", {"seed": seed, "_child": child}, output="child_plan")
            assert plan["revision"] == child["revision"]
            if plan["decision"] == "stop":
                break
            done, results = {}, []
            pending = list(plan["steps"])
            with ThreadPoolExecutor(4) as pool:
                while pending:
                    ready = [s for s in pending if all(n in done for n in s["needs"])]
                    futures = {s["id"]: pool.submit(step, s["template"], {"seed": seed, **s["input"], "_child": child})
                               for s in ready}
                    for task_id, future in futures.items():
                        done[task_id] = future.result()
                    pending = [s for s in pending if s["id"] not in done]
            prefix = f"investigate_case_evidence:r{child['round'] + 1}:"
            results = [{"step_id": prefix + s["id"], "output": {"outputs": {"result": done[s["id"]]}}} for s in plan["steps"]]
            rounds.append(plan)
            child = {"round": child["round"] + 1, "revision": child["revision"] + 1, "phase": "planning", "results": results}
        completed = {name: at(plan["output"], path) for name, path in spec["outputs"].items()}
        report_input = steps["write_review_draft"]["implementation"]["step_graph"]["input"]["fields"]["investigation"]
        report = step("write_review_draft", {"investigation": at(completed, report_input["path"])})

        def search(kinds, methods):
            query = {"text": "TX-104 Harbor Supply", "kinds": kinds, "methods": methods, "k": 50}
            return membrane("run-1", "retrieve", query)["ok"]["hits"]
        host.memory = {"text": search(["source_chunk"], ["keyword"]),
                       "text_graph": search(["source_chunk"], ["entity", "graph"]),
                       "notes_graph": search(["observation", "decision"], ["entity", "graph"])}
    finally:
        membrane.close()
    return host, store, rounds, plan, report


def test_compiled_workflow_uses_motifs_and_wasm_workers(prepared):
    manifest, workers, _, _ = prepared
    # Auto-fix adds one SDK advisor: it only chooses retry or abort for a
    # failed step, on the Python host, with no component, skills or grants.
    advisor = workers["mn_auto_fix_advisor"]
    workers = {name: worker for name, worker in workers.items() if worker is not advisor}
    assert advisor["runner_module"] == "MirrorNeuron.Runner.Native"
    assert not {"wasm_component", "wasm_agent", "wit_skills", "wasm_capabilities"} & set(advisor)
    assert manifest["workflow"]["auto_fix"]["actions"] == ["retry", "abort"]
    assert {w["runner_module"] for w in workers.values()} == {"MirrorNeuron.Runner.Wasmtime"}
    source = next(n["config"] for n in manifest["agents"]["nodes"]
                  if n["node_id"] == "investigate_case_evidence__start")
    # Only the approved list is investigated, so the draft is not an input.
    assert set(source["required_upstreams"]) == {"build_case_indexes", "review_case_questions"}
    assert set(source["required_upstreams"]) == {ref["step_id"] for ref in source["fields"].values()}
    skills = {pin["name"]: pin for pin in manifest["skill_dependencies"] if pin["source"] == "skill"}
    assert set(skills) == {"comparison_evidence_skill", "docs_to_markdown_skill",
                           "email_archive_skill", "graph_algorithms_skill", "grounded_output_skill",
                           "verification_checks_skill", "web_report_skill"}
    assert all(len(pin["sha256"]) == 64 for pin in skills.values())
    child = manifest["workflow"]["child_workflows"]["investigate_case_evidence"]
    assert child["planner"] == "round_planner" and child["max_rounds"] == 12
    assert child["inputs"] == {"seed": ["outputs", "investigation", "result"]}
    assert child["outputs"] == {"investigation": []}
    # The operator's limit cannot exceed the rounds the workflow was compiled with.
    limits = json.loads((ROOT / "config" / "default.json").read_text())["dynamic_investigation"]
    assert limits["max_rounds"] == child["max_rounds"]
    assert set(child["templates"]) == {"round_planner", "hypothesis_framer", "evidence_collector", "counterevidence_checker",
                                       "evidence_connector", "evidence_weigher", "hypothesis_assessor", "finding_reviewer",
                                       "lead_finder", "reasoning_mapper", "case_synthesizer", "conclusion_reviewer"}
    # A live model needs more than Core's default of 300 seconds for some tasks.
    assert {t["control"]["timeout_seconds"] for t in child["templates"].values()} == {900}
    assert {workers[name]["timeout_seconds"] for name in child["templates"]} == {900}
    # Drafting runs the pinned mn-motifs command unchanged, through the catalog's
    # forwarding command; no blueprint code is linked into it.
    assert workers["draft_case_questions"]["wasm_agent"] == "wasm/commands/worker.wasm"
    assert workers["draft_case_questions"]["wit_skills"] == ["mn_motifs_structured_model_v1"]
    # Only the question review may ask the supervisor for a decision.
    assert {name for name, worker in workers.items() if "approvals.request" in worker["wasm_capabilities"]} == {
        "review_case_questions"}
    # The Rust worker links the shared review and publication motifs.
    assert {"mn_motifs_actor_review_v1", "mn_motifs_artifact_bundle_v1"} <= set(workers["finding_reviewer"]["wit_skills"])
    # Core suspends the guest on the durable approval; the ordinary liveness
    # contract remains in force before and after that asynchronous wait.
    review = workers["review_case_questions"]
    assert review["beacon_enabled"] and review["agent_beacon_required"]
    assert review["beacon_timeout_ms"] == 45000
    assert review["timeout_seconds"] == 86400
    # Only intake may read files and convert documents; no step writes SQL or opens a database.
    for name, worker in workers.items():
        grants = set(worker["wasm_capabilities"])
        if name != "prepare_case_sources":
            assert not grants & {"skill.source-files.capture-input", "skill.email-archive.read-messages",
                                 "skill.membrane.ingest"}
        # Only the connector links evidence in memory. The index builder reads
        # case text and writes nothing: its graph is an artifact.
        if "skill.membrane.link" in grants:
            assert name == "evidence_connector"
    assert "skill.membrane.note" not in workers["build_case_indexes"]["wasm_capabilities"]
    # Core compiles a component for each task, so the large skills are linked
    # only where they are used.
    assert {name for name, worker in workers.items() if "grounded_output_skill" in worker["wit_skills"]} == {
        "write_review_draft"}
    assert {name for name, worker in workers.items() if "graph_algorithms_skill" in worker["wit_skills"]} == {
        "build_case_indexes", "evidence_connector", "lead_finder", "reasoning_mapper"}
    # What the evidence settles is computed, not generated.
    assert "model.generate-json" not in workers["reasoning_mapper"]["wasm_capabilities"]


@pytest.mark.parametrize("use_defaults", [False, True], ids=["sample-setup", "default-hire"])
def test_investigation_runs_rounds_and_publishes_cited_findings(prepared, tmp_path, use_defaults):
    host, store, rounds, stop, report = _run(prepared, tmp_path, use_defaults=use_defaults)
    inventory = json.loads(store.path("case/source_inventory.json").read_text())
    status = {s["source_id"]: s["status"] for s in inventory["sources"]}
    assert status["case:07_privileged_advice.txt"] == "excluded"
    assert sum(1 for v in status.values() if v == "ingested") == 6
    graph = json.loads(store.path("case/case_graph.json").read_text())
    labels = {n["label"] for n in graph["graph_nodes"]}
    assert {"USD 12500.00", "USD 8000.00", "TX-104"} <= labels
    passages = {p["passage_id"] for p in graph["graph_passages"]}
    assert all(c["passage_id"] in passages for c in graph["graph_citations"])
    # The matter's cited financial events and a chronology are in the graph.
    assert graph["graph_snapshot"][0]["financial_events"] == 5 and not graph["warnings"]
    assert {"id:TX-104", "name:harbor supply"} <= {n["node_id"] for n in graph["graph_nodes"]}
    dates = [t["date"] for t in graph["timeline"]]
    assert dates == sorted(dates) and {"2025-01-08", "2025-01-09", "2025-01-10"} <= set(dates)
    # Email correspondents are in the graph, and the approval replies to the request.
    assert any(n["kind"] == "person" for n in graph["graph_nodes"])
    assert graph["graph_snapshot"][0]["replies"] == 1
    assert any(e["relation"] == "replies_to" for e in graph["graph_edges"])
    # The graph skill analysed it, and the drafter saw its central entities first.
    analysis = graph["analysis"]
    assert analysis["source_coverage"] == "complete" and analysis["nodes"] > 6
    central = [e["id"] for e in analysis["central_entities"]]
    assert "id:TX-104" in central[:3]
    drafter = next(r for r in host.requests if r["task"] == "draft_case_questions")
    assert [e["node_id"] for e in drafter["entities"]] == central
    # Names in the text join the graph without being listed in the matter.
    assert "name:elena cruz" in central
    # The drafter sees how each source starts, but nothing of the excluded one.
    assert {s["source_id"] for s in drafter["sources"] if s["opening"]} == {k for k, v in status.items() if v == "ingested"}
    assert SENTINEL not in json.dumps(host.requests)
    # Dates stated in the text join the chronology and say what they rest on.
    assert {t["basis"] for t in graph["timeline"]} == {"email header", "counsel intake", "date in text"}
    # Exact totals from the matter's cited events.
    total, = graph["transactions"]
    assert (total["approved"], total["posted"], total["net_recorded"]) == ("8000.00", "12500.00", "0.00")
    assert "The total posted is USD 4,500.00 more than the amount approved." in total["notes"]
    # The supervisor saw every question, with its reason, before approving.
    request = host.approvals["litigation-case-questions-1"]["metadata"]
    shown = json.loads(store.path(request["markdown_review"]["artifact_path"]).read_text())
    assert [i["id"] for i in shown["items"]] == ["Q_AUTH", "Q_LOSS", "Q3", "add_question"]
    assert "The ledger and reconciliation are in the sources." in shown["items"][2]["context"]
    # Two matter issues, then the drafted question and the follow-up that the
    # first answer raised; each has eight tasks. Then the search for records that
    # no question used, and the conclusions.
    assert [len(r["steps"]) for r in rounds] == [16, 16, 1, 3]
    assert [s["template"] for s in rounds[-1]["steps"]] == ["reasoning_mapper", "case_synthesizer", "conclusion_reviewer"]
    assert all(len(json.dumps(r).encode()) < 128 * 1024 for r in [*rounds, stop]), "Core refuses a larger plan"
    counter = next(r for r in host.requests if r["task"] == "counterevidence_checker")
    assert counter["collected"], "the counter-check argues against the evidence collected first"
    assert max(host.input_sizes) <= 100_000
    assert stop["reason"] == "every approved question was investigated"
    findings = json.loads(store.path("findings.json").read_text())["findings"]
    assert [f["question_id"] for f in findings] == ["Q_AUTH", "Q_LOSS", "Q3", "Q_AUTH_F"]
    assert findings[3]["raised_by"] == "Q_AUTH"
    _check_reasoning(store, findings, host)
    # One missing record serves all four questions.
    record, = json.loads(store.path("findings.json").read_text())["records_to_obtain"]
    assert record["question_ids"] == ["Q_AUTH", "Q_LOSS", "Q3", "Q_AUTH_F"]
    assert all(f["review"] == "accepted" and f["citations_intact"] for f in findings)
    # The connector found passages through the case graph and recorded both sides.
    linked = [c for f in findings for c in f["connections"]]
    assert linked and all(c["from_source"].startswith("case:") and c["to_source"].startswith("case:") for c in linked)
    assert any(c["from_source"] != c["to_source"] for c in linked)
    assert all(c["found_by"] == "case_graph" for c in linked)
    # Records of different documents that are cited already are compared too, each pair once.
    offered = [p for r in host.requests if r["task"] == "connect_evidence" for p in r["connected"] if p["also_anchor"]]
    assert offered and all(p["ties"] and p["text"] is None for p in offered)
    for f in findings:
        collected = {e["item_id"] for e in f["evidence"] if e["found_by"] != "case_graph"}
        assert any({c["from_item"], c["to_item"]} <= collected for c in f["connections"]), f["question_id"]
        pairs = [frozenset((c["from_item"], c["to_item"])) for c in f["connections"]]
        assert len(pairs) == len(set(pairs))
    # Each names what its own two passages share, or the thread they are in.
    texts = {p.name: p.read_text() for p in (EXAMPLE / "inputs").iterdir()}
    for c in linked:
        both = [texts[c[end].removeprefix("case:")].replace(",", "").lower() for end in ("from_source", "to_source")]
        shared = c["via"].removeprefix("USD ").removesuffix(".00").lower()
        assert c["via"] == "the same message thread" and all(c[e].endswith(".eml") for e in ("from_source", "to_source")) \
            or all(shared in text for text in both), c
    # Evidence against one answer does not make the records contradict each other,
    # so no later question is told that they do: no connection here says so.
    assessed = [r for r in host.requests if r["task"] == "assess_hypothesis"]
    assert any(o["bearing"] == "contradicts" for r in assessed for o in r["observations"])
    assert all(r["contradictions"] == [] for r in assessed)
    # The reviewer is told that the quotes were checked, and gets no bare pairs of ids.
    reviewed = [r for r in host.requests if r["task"] == "review_finding"]
    assert reviewed and all(r["quotes_match_passages"] is True and "contradictions_considered" not in r["finding"] for r in reviewed)
    # Membrane searches case text but relates only what the run found out.
    assert host.memory["text"] and not host.memory["text_graph"]
    assert host.memory["notes_graph"]
    # The question from the second round recalls findings from the first.
    later = next(r for r in host.requests if r["task"] == "assess_hypothesis" and "ledger" in r["question"])
    assert {f["question_id"] for f in later["related_findings"]} == {"Q_AUTH", "Q_LOSS"}
    assert "Connected evidence" in store.path("final_report.md").read_text()
    assert "## Chronology" in store.path("final_report.md").read_text()
    for finding in findings:
        assert finding["evidence_against"] and not finding["unsupported_figures"]
        for citation in finding["citations"] + finding["evidence_against"]:
            assert citation["source_id"].startswith("case:") and citation["span"]["unit"] == "bytes"
            # The line numbers point at the quote in the source itself.
            source = EXAMPLE / "inputs" / citation["source_id"].removeprefix("case:")
            if source.suffix != ".eml":
                lines = source.read_text().splitlines()[citation["first_line"] - 1:citation["last_line"]]
                assert citation["quote"] in "\n".join(lines)
    final = store.path("final_report.md").read_text()
    assert SENTINEL not in final and SENTINEL not in json.dumps(findings)
    assert "case:07_privileged_advice.txt" in final  # listed as excluded, never cited
    assert report["path"] == "wit/review/result.json"
    sealed = json.loads(store.path(report["path"]).read_text())
    assert sealed["bundle"] == {"missing_optional": []} and sealed["accepted_findings"] == 4
    # Answers come first; Chat's summary has the answers but quotes no source.
    assert final.index("## Short answers") < final.index("## Records to obtain") < final.index("## Q_AUTH")
    summary = store.path("run_summary.md").read_text()
    quotes = {c["quote"] for f in findings for c in f["citations"]}
    assert findings[0]["short_answer"] in summary and not any(q in summary for q in quotes)
    page = store.path("web/index.html").read_text()
    assert findings[0]["short_answer"] in page and SENTINEL not in page
    assert json.loads(store.path("web_ui.json").read_text())["metadata"]
    with store.path("evidence_index.csv").open(newline="") as file:
        rows = list(csv.DictReader(file))
    assert {r["Bearing"] for r in rows} >= {"relied on", "contradicts"} and quotes <= {r["Quote"] for r in rows}
    with store.path("chronology.csv").open(newline="") as file:
        assert len(list(csv.DictReader(file))) == len(graph["timeline"])
    assert host.ops.count("skill.membrane.ingest") >= 1 and "skill.membrane.assemble" in host.ops
    assert host.ops.count("skill.membrane.link") >= 1 and host.ops.count("skill.membrane.note") >= 10


def _check_reasoning(store, findings, host):
    """Evidence leads to an explanation, to an answer and to a conclusion."""
    # Every question was tested against the same explanations it was framed with.
    for f in findings:
        assert [e["id"] for e in f["explanations"]] == ["H1", "H2"] and f["weights"]
        # A record that fits both explanations counts for neither.
        apart = {w["source_id"] for w in f["weights"] if w["hypothesis"] == "H1" and w["effect"] == "undercuts"}
        full, part = f["explanations"]
        assert len(part["origins_for"]) == len(full["origins_against"]) == len(apart) and not full["origins_for"]
        assert f["settled_on"] == ("H2" if apart else None), f["question_id"]
        assert f["strength"] == ("not_settled" if not apart else "strong" if len(apart) > 1 else "thin")
        assert not set(f["origins_corroborating"]) & set(f["origins_for"])
        # A source whose removal changes the answer is named only when there is one.
        assert {t["source_id"] for t in f["turns_on"]} == (apart if len(apart) == 1 else set())
    assert any(f["settled_on"] for f in findings)
    # Connections go on from where the last hop ended.
    second = [c for f in findings for c in f["connections"] if c["hop"] == 2]
    assert second and all(any(b["hop"] == 1 and b["to_item"] == c["from_item"] for f in findings for b in f["connections"]) for c in second)
    # The conclusions: one accepted, one refused, neither firmer than its answers.
    saved = json.loads(store.path("findings.json").read_text())
    kept, = saved["conclusions"]
    assert kept["rests_on"] and saved["conclusions_not_passed"][0]["reason"] == "No answer shows knowledge."
    order = ["not_settled", "thin", "contested", "strong"]
    assert kept["strength"] == min((f["strength"] for f in findings if f["question_id"] in kept["rests_on"]), key=order.index)
    asked = next(r for r in host.requests if r["task"] == "draw_conclusions")
    assert {a["question_id"] for a in asked["answers"]} == {f["question_id"] for f in findings}
    # A path leads from a source to the conclusion in the published graph.
    graph = json.loads(store.path("case/reasoning_graph.json").read_text())
    nodes = {n["id"]: n["type"] for n in graph["nodes"]}
    assert all(e["source"] in nodes and e["target"] in nodes for e in graph["edges"])
    reached, frontier = set(), [n for n, kind in nodes.items() if kind == "origin"]
    while frontier:
        node = frontier.pop()
        reached.add(node)
        frontier += [e["target"] for e in graph["edges"] if e["source"] == node and e["target"] not in reached
                     and e["relation"] in ("states", "supports", "settles", "carries")]
    assert "conclusion:C1" in reached
    with store.path("hypothesis_matrix.csv").open(newline="") as file:
        rows = list(csv.DictReader(file))
    assert {r["Effect"] for r in rows} >= {"supports", "undercuts"} and {r["Standing"] for r in rows} >= {"Best supported", "Evidence against it"}
    # Chat's summary and the page start from the conclusions.
    summary, page = store.path("run_summary.md").read_text(), store.path("web/index.html").read_text()
    assert summary.index(kept["statement"]) < summary.index(findings[0]["short_answer"])
    assert "The director knew" not in summary and "The director knew" not in page
    # The maps are drawn, and a reference opens the lines it names.
    assert page.count("<svg xmlns") == 1 + sum(1 for f in findings if f["weights"])
    data = json.loads(re.search(r'<script[^>]*id="report-data"[^>]*>(.*?)</script>', page, re.S).group(1))
    assert max(int(n) for n in re.findall(r'data-excerpt="(\d+)"', page)) < len(data["excerpts"])
    cited = findings[0]["citations"][0]
    shown = next(e for e in data["excerpts"] if e["ref"].startswith(cited["source_id"] + ":") and e["highlight"][0] == cited["first_line"])
    lines = shown["text"].split("\n")[shown["highlight"][0] - shown["start_line"]:shown["highlight"][1] - shown["start_line"] + 1]
    assert cited["quote"] in "\n".join(lines)


def test_an_edited_list_is_investigated_and_weak_answers_do_not_end_the_run(prepared, tmp_path, monkeypatch):
    import mn_web_report_skill.wit as web

    def unavailable(**_):
        raise ValueError("no renderer on this node")
    monkeypatch.setattr(web, "render", unavailable)
    ledger = (EXAMPLE / "inputs" / "04_accounting_ledger.csv").read_bytes()
    secret = (EXAMPLE / "inputs" / "07_privileged_advice.txt").read_bytes()
    extra = {"empty.txt": b"  \n", "copies/ledger.csv": ledger, "copies/advice.txt": secret,
             "memo.txt": b"PRIVILEGED AND CONFIDENTIAL\nThe memo of 12 January 2025 lists TX-104 for EUR 40 at $1.2 million.\n"}
    # Records that share a party with the evidence but not the words of any question.
    extra |= {f"dock/{day}.txt": f"Harbor Supply delivered crates to dock {day}. The night clerk signed for pallet {day}.\n".encode()
              for day in range(20, 36)}

    def model(request):
        reply = answer(request)
        if request["task"] == "assess_hypothesis" and "outage" not in seen:
            seen.append("outage")
            raise ValueError("model_request_failed")
        if request["task"] == "review_finding" and "loss" in request["question"] and "previous_finding" not in str(seen):
            seen.append("previous_finding")
            return {"decision": "revise", "reasons": ["Say what the reversal entry shows."]}
        if request["task"] == "assess_hypothesis" and "memo" in request["question"]:
            # Never an exact quote, however often it is asked.
            reply["citations"] = [{"item_id": c["item_id"], "quote": "words that no source holds"} for c in reply["citations"]]
        if request["task"] == "evidence_collector" and reply["evidence"]:
            # One quote in another case and spacing, one that is not in the passage.
            reply["evidence"][0]["quote"] = "  ".join(reply["evidence"][0]["quote"].upper().split(" "))
            reply["evidence"].append({**reply["evidence"][0], "quote": "words that no source holds"})
        return reply

    seen = []
    edits = [("revise", {"id": "Q_AUTH", "title": "x", "markdown": "remove"}),
             ("revise", {"id": "Q3", "title": "x", "markdown": "What does the ledger show for TX-104?"}),
             ("revise", {"id": "add_question", "title": "x", "markdown": "What does the memo say about TX-104?"}),
             ("approve", None)]
    host, store, rounds, stop, report = _run(prepared, tmp_path, decisions=edits, extra=extra, model=model)
    # Every edit produced a new list, and the approved one was investigated.
    lists = [json.loads(store.path(f"reviews/case-questions-{n}.json").read_text()) for n in (1, 2, 3, 4)]
    assert lists[1]["notice"].startswith("Removed Q_AUTH.") and "Possible privilege marking in case:memo.txt" in lists[0]["notice"]
    approved = json.loads(store.path("case/review_questions.json").read_text())
    assert approved["approval"]["revisions"] == 4
    assert [(q["id"], q["origin"]) for q in approved["questions"]] == [("Q_LOSS", "matter"), ("Q3", "drafted"), ("Q4", "supervisor")]
    # Copies and unreadable files are recorded; a copy of an excluded file is withheld.
    inventory = json.loads(store.path("case/source_inventory.json").read_text())
    status = {s["source_id"]: s["status"] for s in inventory["sources"]}
    assert status["case:empty.txt"] == "no_text" and status["case:copies/advice.txt"] == "excluded"
    assert [status["case:04_accounting_ledger.csv"], status["case:copies/ledger.csv"]].count("duplicate") == 1
    graph = json.loads(store.path("case/case_graph.json").read_text())
    labels = {n["label"] for n in graph["graph_nodes"]}
    assert "EUR 40.00" in labels and "USD 1.00" not in labels
    assert graph["graph_snapshot"][0]["financial_events"] == 5, "an event cited to a copy still finds its passage"
    drafter = next(r for r in host.requests if r["task"] == "draft_case_questions")
    memo = next(s for s in drafter["sources"] if s["source_id"] == "case:memo.txt")
    assert "opening" not in memo and memo["privilege_marking"]
    # A request that got no answer was sent again, and the run went on.
    assert "outage" in seen
    # The refused finding was tried again with the reviewer's reason.
    # The second attempt weighs the same explanations, so it does not frame them again.
    assert [len(r["steps"]) for r in rounds] == [16, 15, 1, 8, 3]
    # A connected record that no question had used raised one more question.
    leads = next(r for r in host.requests if r["task"] == "find_leads")
    assert all(p["ties"] for p in leads["unused_passages"])
    again = next(r for r in host.requests if r.get("reviewer_objections") and r["task"] == "assess_hypothesis")
    assert again["previous_finding"] and again["reviewer_objections"] == ["Say what the reversal entry shows."]
    findings = {f["question_id"]: f for f in json.loads(store.path("findings.json").read_text())["findings"]}
    assert findings["Q_LOSS"]["attempt"] == 2 and findings["Q_LOSS"]["review"] == "accepted"
    assert findings["Q_LOSS"]["earlier_attempts"][0]["objections"] == ["Say what the reversal entry shows."]
    lead = findings["L1"]
    assert lead["origin"] == "graph_lead" and lead["raised_by"] == "Q_LOSS"
    start = leads["unused_passages"][0]["item_id"]
    assert next(r for r in host.requests if r["task"] == "evidence_collector" and r["question"] == lead["question"])["passages"][0]["item_id"] == start
    # An answer that cannot be quoted is withheld and the question stays open.
    assert findings["Q4"]["status"] == "insufficient" and "withheld" in findings["Q4"]["finding"]
    passages = "\n".join(p.read_text() for p in (EXAMPLE / "inputs").iterdir())
    assert all(e["quote"] != "words that no source holds" for f in findings.values() for e in f["evidence"])
    assert any(e["quote"] in passages for e in findings["Q3"]["evidence"])
    final = store.path("final_report.md").read_text()
    assert SENTINEL not in final and SENTINEL not in json.dumps(host.requests)
    assert "case:empty.txt" in final and "Same file as" in final and "Possible privilege marking" in final
    # The page is optional: without a renderer the report is still published.
    sealed = json.loads(store.path(report["path"]).read_text())
    assert sealed["bundle"]["missing_optional"] == ["web/index.html", "web_ui.json"]
    assert "no renderer on this node" in sealed["publication_warnings"][0]["message"]


def test_a_misspelled_exclusion_stops_before_any_file_is_read(prepared, tmp_path):
    matter = json.loads((EXAMPLE / "matter.json").read_text())
    matter["exclusions"][0]["source_id"] = "case:07_privileged_advise.txt"
    with pytest.raises(RuntimeError, match="not in the case folder"):
        _run(prepared, tmp_path, matter_bytes=json.dumps(matter).encode())


def test_rejected_questions_stop_before_investigation(prepared, tmp_path):
    with pytest.raises(RuntimeError, match="Approval was not granted"):
        _run(prepared, tmp_path, decisions=[("reject", None)])


def test_duplicate_matter_fields_fail_before_source_ingestion(prepared, tmp_path):
    with pytest.raises(RuntimeError, match="duplicate JSON key"):
        _run(prepared, tmp_path, matter_bytes=b'{"exclusions":[],"exclusions":[]}')


def test_chat_guidance_belongs_to_this_package():
    # The desktop ignores a conversation profile written for another package.
    profile = json.loads((ROOT / "payloads/prompts/conversation.json").read_text())
    assert profile["blueprintId"] == json.loads((ROOT / "manifest.json").read_text())["id"]


def test_default_hire_passes_validation_and_real_setup_requires_a_folder():
    from mn_sdk.blueprints import read_blueprint, resolve_config
    from mn_sdk.blueprints.preflight import run_input_validation

    package = read_blueprint(ROOT)
    config = resolve_config(package, {}).data
    report = run_input_validation(ROOT, package.document("contracts"), config=config)
    assert report["ok"], report
    sample = package.document("mn.ui")["setup_guide"]["sample"]["values"]
    for key in ("input_folder", "matter_file"):
        reference = config["inputs"]["payload"][key]
        assert reference == sample["inputs.payload." + key]
        assert (ROOT / reference.removeprefix("@/")).exists()

    real = package.document("mn.ui")["setup_guide"]["real"]["values"]
    overrides = {"inputs": {"payload": {key.removeprefix("inputs.payload."): value
                                     for key, value in real.items()}}}
    config = resolve_config(package, overrides).data
    assert not config["inputs"]["payload"]["matter_file"]
    report = run_input_validation(ROOT, package.document("contracts"), config=config)
    assert not report["ok"]
    assert "Required input 'input_folder' is missing" in str(report["errors"])
