"""Run the Wasmtime litigation analyst end to end on the bundled TX-104 example.

Every step and every child-round task runs the prepared components in the
MirrorNeuron Wasmtime runner. Question drafting and approval run the pinned
mn-motifs commands; the rounds are the `bounded_child_rounds` motif. Memory calls reach the real Membrane component
through the mn-sdk host (`membrane-host` example server: native DuckDB, file
store and log). The model is a test stand-in that answers each structured
request with exact spans of the passages it was shown, so the checks below are
about the workflow's guarantees, not about model quality.
"""
import json
import os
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
ROOT = CATALOG / "litigation_analyst_wasm"
EXAMPLE = ROOT / "examples" / "approval_reversal_case"
WORKSPACE = companion_workspace(CATALOG)
INPUTS = "mn_local_inputs"
SENTINEL = json.loads((EXAMPLE / "expected.json").read_text())["privileged_sentinel_must_not_appear_in_findings"]
# Core gives a job Membrane memory only when the run config enables it; the
# stand-in server uses the same index families.
MEMBRANE = json.loads((ROOT / "config" / "default.json").read_text())["membrane"]
INDEXES = ",".join(MEMBRANE["indexes"])

sys.path.insert(0, str(WORKSPACE / "mn-skills/email_archive_skill/src"))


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


def answer(system, prompt):
    """The test model: valid answers built from the supplied passages only."""
    request = json.loads(prompt)
    request = request.get("request", request)
    task = request.get("task")
    if task == "draft_case_questions":
        return {"questions": [{"question": "Which records show how TX-104 was posted and reversed in the ledger?",
                               "rationale": "The ledger and reconciliation are in the sources."}]}
    passages = request.get("passages", [])
    if task in ("evidence_collector", "counterevidence_checker"):
        bearing = "contradicts" if task == "counterevidence_checker" else "supports"
        return {"evidence": [{"item_id": p["item_id"], "quote": _first_line(p["text"]), "bearing": bearing}
                             for p in passages[:3]]}
    if task == "connect_evidence":
        # Connect the first anchor to every connected passage it shares an entity with.
        anchor = request["anchors"][0]
        return {"connections": [{"from_item": anchor["item_id"], "to_item": p["item_id"], "relation": "same_event",
                                 "from_quote": _first_line(anchor["text"]), "to_quote": _first_line(p["text"])}
                                for p in request["connected"][:2]]}
    if task == "assess_hypothesis":
        cites = [{"item_id": p["item_id"], "quote": _first_line(p["text"])} for p in passages[:2]]
        return {"status": "mixed" if cites else "insufficient",
                "finding": "The cited records describe the request, approval and ledger entries for TX-104.",
                "citations": cites,
                "qualifications": ["The ledger net does not by itself prove external bank settlement."],
                "gaps": ["Bank statement or external settlement confirmation."]}
    if task == "review_finding":
        return {"decision": "accept", "reasons": ["Each statement is quoted from its passage."]}
    raise ValueError("unexpected model request " + str(task))


class Host:
    def __init__(self, store, staged, membrane, run_id, answer_with="approve"):
        self.store, self.staged, self.membrane, self.run_id = store, staged, membrane, run_id
        self.answer_with, self.approvals, self.ops, self.requests = answer_with, {}, [], []
        self.lock = threading.Lock()

    def __call__(self, op, args):
        with self.lock:
            self.ops.append(op)
        if op == "model.generate-json":
            request = json.loads(args[1])
            self.requests.append(request.get("request", request))
            return answer(args[0], args[1])
        if op.startswith("skill.membrane."):
            return self.membrane(self.run_id, op.removeprefix("skill.membrane."), json.loads(args[0]))
        if op == "approvals.request":
            request = json.loads(args[0])
            record = {"metadata": request, "state": "responded",
                      "receipt": {"answer": {"option_id": self.answer_with}, "received_at": 2000}}
            return self.approvals.setdefault(request["request_id"], record)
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


def _run(prepared, tmp_path, answer_with="approve", use_defaults=False, matter_bytes=None):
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
    run_dir = tmp_path / "run"
    run_dir.mkdir(parents=True)
    store = CommittedJsonStore(run_dir)
    assert config["membrane"]["enabled"] is True, "Core refuses Membrane calls for a job without memory"
    membrane = Membrane(serve, tmp_path / "job")
    host = Host(store, staged, membrane, "run-1", answer_with)
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": "run-1"}
    configs = {name: _step_config(config, worker) for name, worker in workers.items() if "wasm_config" in worker}

    def step(name, payload, output="result"):
        return invoke_phase(configs[name], payload, environment, service=host, timeout=180, output=output)

    try:
        sources = step("prepare_case_sources", {"input_folder": str(EXAMPLE), "output_folder": str(tmp_path / "out")})
        indexes = step("build_case_indexes", {"previous": sources}, output=None)
        drafted = step("draft_case_questions", {"request": indexes["request"]})
        approval = step("review_case_questions", {"questions": drafted})
        def at(value, path):
            for part in path:
                value = value[part]
            return value

        # Use the generated source's direct dependencies and input mappings.
        # The runtime only makes those upstream outputs available to the seeder.
        source = next(n["config"] for n in manifest["agents"]["nodes"]
                      if n["node_id"] == "investigate_case_evidence__start")
        completed = {"build_case_indexes": indexes, "draft_case_questions": {"result": drafted},
                     "review_case_questions": {"result": approval}}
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
    assert set(source["required_upstreams"]) == {
        "build_case_indexes", "draft_case_questions", "review_case_questions",
    }
    assert set(source["required_upstreams"]) == {ref["step_id"] for ref in source["fields"].values()}
    skills = {pin["name"]: pin for pin in manifest["skill_dependencies"] if pin["source"] == "skill"}
    assert set(skills) == {"comparison_evidence_skill", "docs_to_markdown_skill",
                           "email_archive_skill", "graph_algorithms_skill", "verification_checks_skill"}
    assert all(len(pin["sha256"]) == 64 for pin in skills.values())
    child = manifest["workflow"]["child_workflows"]["investigate_case_evidence"]
    assert child["planner"] == "round_planner" and child["max_rounds"] == 3
    assert child["inputs"] == {"seed": ["outputs", "investigation", "result"]}
    assert child["outputs"] == {"investigation": []}
    assert set(child["templates"]) == {"round_planner", "evidence_collector", "counterevidence_checker",
                                       "evidence_connector", "hypothesis_assessor", "finding_reviewer"}
    # The question steps run the pinned mn-motifs commands unchanged, through
    # the catalog's forwarding command; no blueprint code is linked into them.
    for name, motif in [("draft_case_questions", "mn_motifs_structured_model_v1"),
                        ("review_case_questions", "mn_motifs_approval_gate_v1")]:
        assert workers[name]["wasm_agent"] == "wasm/commands/worker.wasm"
        assert workers[name]["wit_skills"] == [motif]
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
    # Core compiles a component for each task, so only the two tasks that
    # analyse the case graph carry the large graph skill.
    assert {name for name, worker in workers.items() if "graph_algorithms_skill" in worker["wit_skills"]} == {
        "build_case_indexes", "evidence_connector"}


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
    # Two matter issues plus one drafted question: two in round 1, one in round 2,
    # each with collect, counter-check, connect, assess and review tasks.
    assert [len(r["steps"]) for r in rounds] == [10, 5]
    assert stop["reason"] == "every approved question was investigated"
    findings = json.loads(store.path("findings.json").read_text())["findings"]
    assert [f["question_id"] for f in findings] == ["Q_AUTH", "Q_LOSS", "Q3"]
    assert all(f["review"] == "accepted" and f["citations_intact"] for f in findings)
    # The connector found passages through the case graph and recorded both sides.
    linked = [c for f in findings for c in f["connections"]]
    assert linked and all(c["from_source"].startswith("case:") and c["to_source"].startswith("case:") for c in linked)
    assert any(c["from_source"] != c["to_source"] for c in linked)
    assert all(c["found_by"] == "case_graph" and c["via"] for c in linked)
    # Membrane searches case text but relates only what the run found out.
    assert host.memory["text"] and not host.memory["text_graph"]
    assert host.memory["notes_graph"]
    # The question from the second round recalls findings from the first.
    later = next(r for r in host.requests if r["task"] == "assess_hypothesis" and "ledger" in r["question"])
    assert {f["question_id"] for f in later["related_findings"]} == {"Q_AUTH", "Q_LOSS"}
    assert "Connected evidence" in store.path("final_report.md").read_text()
    assert "## Chronology" in store.path("final_report.md").read_text()
    for finding in findings:
        for citation in finding["citations"]:
            assert citation["source_id"].startswith("case:") and citation["span"]["unit"] == "bytes"
    final = store.path("final_report.md").read_text()
    assert SENTINEL not in final and SENTINEL not in json.dumps(findings)
    assert "case:07_privileged_advice.txt" in final  # listed as excluded, never cited
    assert report["path"] == "wit/review/result.json"
    sealed = json.loads(store.path(report["path"]).read_text())
    assert sealed["bundle"] == {"missing_optional": []} and sealed["accepted_findings"] == 3
    assert host.ops.count("skill.membrane.ingest") >= 1 and "skill.membrane.assemble" in host.ops
    assert host.ops.count("skill.membrane.link") >= 1 and host.ops.count("skill.membrane.note") >= 10


def test_rejected_questions_stop_before_investigation(prepared, tmp_path):
    with pytest.raises(RuntimeError, match="Approval was not granted"):
        _run(prepared, tmp_path, answer_with="reject")


def test_duplicate_matter_fields_fail_before_source_ingestion(prepared, tmp_path):
    with pytest.raises(RuntimeError, match="duplicate JSON key"):
        _run(prepared, tmp_path, matter_bytes=b'{"exclusions":[],"exclusions":[]}')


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
