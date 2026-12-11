import json
import importlib
from pathlib import Path
import pytest
from jsonschema import ValidationError
from test_litigation_analyst import modules, graph_engine_stub, make_context, BLUEPRINT


class RoundModel:
    model = "scripted-rounds"

    def __init__(self):
        self.calls = []

    def completion_text(self, system, user):
        data = json.loads(user)
        self.calls.append(data)
        if data["stage"] == "plan":
            r = data["revision"]
            if r == 2:
                return json.dumps(
                    {
                        "decision": "stop",
                        "rationale": "Two enquiries completed; identity remains for human review.",
                        "hypotheses": [],
                    }
                )
            if r:
                assert data["prior_findings"][0]["outstanding_enquiries"]
            return json.dumps(
                {
                    "decision": "execute",
                    "rationale": "Test the notice and ordinary explanations.",
                    "hypotheses": [
                        {
                            "id": "H01",
                            "question": "Does the notice establish approval?",
                            "counsel_issue_ids": [],
                            "support_query": "approval" if not r else "notice",
                            "counter_query": "routine",
                            "graph_tools": [],
                            "expected_information": "Distinguish approval from routine correspondence.",
                        }
                    ],
                }
            )
        if data["stage"] == "assess":
            ids = [e["evidence_id"] for e in data["evidence"]]
            return json.dumps(
                {
                    "hypothesis": {
                        "id": "H01",
                        "question": "Does the notice establish approval?",
                        "factual_basis": "The supplied notice mentions approval.",
                        "supporting_evidence": ids,
                        "contradictory_evidence": [],
                        "alternatives": ["Routine duties explain the notice."],
                        "status": "inconclusive",
                        "assessment": "The notice alone cannot establish identity.",
                        "outstanding_enquiries": [
                            "Verify identity and surrounding correspondence."
                        ],
                        "parent_id": None,
                    },
                    "report": {
                        "findings": [
                            {
                                "id": data["finding_id"],
                                "section": "findings",
                                "title": "Approval notice",
                                "assessment": "The notice mentions approval; identity remains unresolved.",
                                "evidence_ids": ids,
                                "limitations": "Ranked retrieval is incomplete.",
                            }
                        ],
                        "conclusion_ids": [data["finding_id"]],
                        "follow_up": ["Verify identity."],
                    },
                    "work_items": [],
                }
            )
        assert data["stage"] == "review"
        assert data["evidence"]
        return json.dumps(
            {
                "accepted_ids": [f["id"] for f in data["report"]["findings"]],
                "issues": ["Authenticity remains unverified."],
            }
        )


@pytest.fixture
def dynamic_case(modules, tmp_path):
    from domain.round_state import initialize

    folder = tmp_path / "input"
    folder.mkdir()
    (folder / "notice.txt").write_text(
        "Approval notice. Routine duties explain the correspondence."
    )
    context = make_context(tmp_path, folder)
    modules["intake"].prepare_sources(context)
    modules["indexing"].build_indexes(context)
    output, _ = initialize(context)
    return context, output["context"]


def execute_round(context, ref, result, model):
    from domain import round_tasks

    handlers = {
        "collect_litigation_evidence": round_tasks.collect_evidence,
        "check_counterevidence": round_tasks.check_counterevidence,
        "assess_litigation_hypothesis": round_tasks.assess_hypothesis,
        "review_litigation_finding": round_tasks.review_finding,
        "summarize_litigation_round": round_tasks.summarize_round,
    }
    done = set()
    for node in result["child_plan"]["steps"]:
        assert set(node["needs"]) <= done
        output = handlers[node["template"]](
            context, {"context": ref, **node["input"], "_child": {}}, llm_client=model
        )
        assert len(json.dumps(output)) < 1000
        done.add(node["id"])


def test_default_child_workflow_replans_and_publishes_reviewed_evidence(
    dynamic_case, modules
):
    from domain.round_planning import plan_round

    context, ref = dynamic_case
    model = RoundModel()
    first = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    execute_round(context, ref, first, model)
    second = plan_round(
        context, {"context": ref, "_child": {"revision": 1}}, llm_client=model
    )
    assert first != second
    execute_round(context, ref, second, model)
    stopped = plan_round(
        context, {"context": ref, "_child": {"revision": 2}}, llm_client=model
    )
    assert stopped["child_plan"]["decision"] == "stop"
    count = len(model.calls)
    assert (
        plan_round(
            context, {"context": ref, "_child": {"revision": 2}}, llm_client=model
        )
        == stopped
    )
    execute_round(context, ref, second, model)
    assert len(model.calls) == count
    modules["reporting"].write_review(context)
    text = (context["run_dir"] / "final_report.md").read_text()
    assert "Approval notice" in text and "Authenticity remains unverified" in text
    state = json.loads((context["run_dir"] / "case/agent_checkpoint.json").read_text())
    assert state["mode"] == "dynamic_subworkflow"
    assert len(state["records"]) == 4
    assert state["data"]["hypotheses"]["H01"]["status"] == "inconclusive"
    assert state["data"]["report_review"]["accepted_ids"] == ["r02-H01"]
    assert (context["run_dir"] / "case/rounds/r01-H01-assessment.json").exists()


def test_large_search_witnesses_reach_collector_and_independent_reviewer(
    dynamic_case, monkeypatch
):
    from domain import source_query
    from domain.round_planning import plan_round
    from mn_sdk.blueprint.storage import CommittedJsonStore

    context, ref = dynamic_case
    root = context["run_dir"]
    search = source_query.search
    diagnostic = "索" * 24000

    def large_search(*args, **kwargs):
        result = search(*args, **kwargs)
        return {**result, "receipt": {**result["receipt"], "diagnostic": diagnostic}}

    monkeypatch.setattr(source_query, "search", large_search)
    model = RoundModel()
    planned = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    execute_round(context, ref, planned, model)
    records = json.loads((root / "case/rounds/r01-H01-evidence.json").read_text())[
        "records"
    ]
    independent = json.loads(
        (root / "case/rounds/r01-H01-review-search.json").read_text()
    )
    searches = [r for r in records if r["purpose"] in {"support", "counter"}] + [
        independent
    ]
    assert {r["purpose"] for r in searches} == {
        "support",
        "counter",
        "independent_counter",
    }
    for record in searches:
        observation = record["result"]
        reference = observation["receipt"]["search_result_ref"]
        assert 65536 < reference["size_bytes"]
        original = CommittedJsonStore(root).read(reference)
        assert original["receipt"]["diagnostic"] == diagnostic
        assert observation["passages"] and observation["support_groups"]
        assert {**observation, "receipt": original["receipt"]} == original
    assert (root / "case/rounds/r01-H01-review.json").is_file()
    assert all(
        diagnostic not in json.dumps(call, ensure_ascii=False) for call in model.calls
    )


def test_search_skill_size_boundary_and_verified_replay(modules, tmp_path):
    from domain.app.skill_bindings import CaseSkills, DOC
    from domain.app.evidence_tools import descriptor
    from mn_sdk.blueprint.storage import CommittedArtifactError

    case = tmp_path / "case"
    case.mkdir()
    result = {"passages": [{"text": "éé🙂"}], "receipt": {"parts": []}}
    runtime = CaseSkills(
        case,
        [descriptor()],
        {(DOC, "search"): lambda query: runtime.search_observation(result)},
    )
    runtime.read_skill(DOC)
    arguments = {"query": "example"}
    runtime.max_output_bytes = len(json.dumps(result, ensure_ascii=False).encode())
    assert runtime.invoke_skill(DOC, "search", arguments) == result
    assert not (case / "search-results").exists()
    runtime.max_output_bytes = 65536
    result["passages"][0]["text"] *= 10000
    reply = runtime.invoke_skill(DOC, "search", arguments)
    assert len(json.dumps(reply).encode()) < runtime.max_output_bytes
    assert runtime.invoke_skill(DOC, "search", arguments) == reply
    assert (
        runtime.invoke_case_skill(DOC, "search", arguments)["passages"]
        == result["passages"]
    )
    # Check integrity on the receiving side independently of publication.
    runtime.bindings[DOC, "search"] = lambda query: reply
    (tmp_path / reply["search_result_ref"]["path"]).write_bytes(b"corrupt")
    with pytest.raises(CommittedArtifactError, match="mismatch"):
        runtime.invoke_case_skill(DOC, "search", arguments)


def test_cancel_before_planning_writes_explicit_partial_draft(dynamic_case, modules):
    from domain.round_planning import plan_round

    context, ref = dynamic_case
    (context["run_dir"] / "case/cancel.request").touch()
    model = RoundModel()
    result = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    assert result["child_plan"]["output"]["stop_reason"] == "cancelled"
    assert model.calls == []
    modules["reporting"].write_review(context)
    assert "cancelled" in (context["run_dir"] / "final_report.md").read_text()


def test_missing_required_context_returns_inconclusive_without_model(modules, tmp_path):
    from domain.round_state import save, read, initialize
    from domain.round_tasks import assess_hypothesis

    folder = tmp_path / "input"
    folder.mkdir()
    (folder / "notice.txt").write_text(
        "Approval notice. Routine duties explain the correspondence."
    )
    context = make_context(tmp_path, folder)
    context["config"]["text_memory"]["quality_verification"] = True
    modules["intake"].prepare_sources(context)
    modules["indexing"].build_indexes(context)
    initialized, _ = initialize(context)
    ref = initialized["context"]
    root = context["run_dir"]
    task = {
        "prefix": "missing-context",
        "hypothesis": {"id": "H01", "question": "Did approval occur?"},
    }
    task_ref = save(root, "case/rounds/missing-context-task.json", task)
    save(
        root,
        "case/rounds/missing-context-evidence.json",
        {
            "evidence_ids": [],
            "records": [
                {
                    "purpose": "support",
                    "result": {
                        "passages": [],
                        "status": "incomplete",
                        "unresolved": ["source_name_unresolved"],
                    },
                }
            ],
        },
    )

    class NoModel:
        def completion_text(self, *args):
            pytest.fail("missing required context reached model")

    result = assess_hypothesis(
        context, {"context": ref, "task": task_ref}, llm_client=NoModel()
    )
    value = read(root / result["assessment"]["path"])
    assert (
        value["hypothesis"]["status"] == "inconclusive"
        and not value["report"]["findings"]
    )
    quality = read(root / "case/rounds/missing-context-context-quality.json")
    assert (
        quality["action"] == "insufficient_evidence"
        and "source_name_unresolved" in quality["reasons"]
    )


def test_replanning_stops_when_no_enquiries_are_proposed(dynamic_case):
    from domain.round_planning import plan_round

    context, ref = dynamic_case
    model = RoundModel()
    first = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    execute_round(context, ref, first, model)

    class InvalidReplan(RoundModel):
        def completion_text(self, system, user):
            if json.loads(user)["stage"] == "plan":
                return json.dumps(
                    {
                        "decision": "execute",
                        "rationale": "Keep looking.",
                        "hypotheses": [],
                    }
                )
            return super().completion_text(system, user)

    stopped = plan_round(
        context, {"context": ref, "_child": {"revision": 1}}, llm_client=InvalidReplan()
    )
    assert stopped["child_plan"]["decision"] == "stop"
    assert stopped["child_plan"]["reason"] == "no_distinct_enquiries_proposed"


def test_first_round_still_requires_an_enquiry(dynamic_case):
    from domain.round_planning import plan_round

    context, ref = dynamic_case

    class EmptyPlan(RoundModel):
        def completion_text(self, system, user):
            return json.dumps(
                {"decision": "execute", "rationale": "Keep looking.", "hypotheses": []}
            )

    with pytest.raises(ValidationError, match="non-empty"):
        plan_round(
            context, {"context": ref, "_child": {"revision": 0}}, llm_client=EmptyPlan()
        )


def test_task_hash_and_graph_mutations_are_rejected(dynamic_case):
    from mn_sdk.common.committed_artifacts import CommittedArtifactIntegrityError
    from domain.round_planning import plan_round
    from domain.round_tasks import collect_evidence, validate_graph_query

    context, ref = dynamic_case
    result = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=RoundModel()
    )
    node = result["child_plan"]["steps"][0]
    (context["run_dir"] / node["input"]["task"]["path"]).write_text("{}")
    with pytest.raises(CommittedArtifactIntegrityError, match="mismatch"):
        collect_evidence(context, {"context": ref, **node["input"]})
    for q in (
        "MATCH (n) DELETE n RETURN n LIMIT 2",
        "MATCH (n) RETURN n",
        "MATCH (n) RETURN n LIMIT 51",
    ):
        with pytest.raises(ValueError):
            validate_graph_query(q)


def test_autonomous_explorer_preserved_but_not_default(modules):
    blocks = json.loads((BLUEPRINT / "extensions/blocks.json").read_text())
    assert (
        blocks["steps"]["scope_case_review"]["hooks"]["operation"]
        == "domain.round_state:initialize"
    )
    assert (
        blocks["steps"]["investigate_case_evidence"]["hooks"]["initialize"]
        == "domain.question_plan:start_execution"
    )
    assert callable(importlib.import_module("domain.app.agentic").run_investigation)
    assert callable(modules["research"].investigate)
    workflow = json.loads((BLUEPRINT / "workflow.json").read_text())
    child = workflow["child_workflows"]["investigate_case_evidence"]
    assert child["planner"] == "plan_litigation_round"
    assert child["max_rounds"] == 3 and len(child["templates"]) == 6


def test_reviewer_rejection_withholds_dynamic_finding(dynamic_case, modules):
    from domain.round_planning import plan_round

    context, ref = dynamic_case

    class Rejecting(RoundModel):
        def completion_text(self, system, user):
            if json.loads(user)["stage"] == "review":
                return json.dumps(
                    {"accepted_ids": [], "issues": ["Claim requires more context."]}
                )
            return super().completion_text(system, user)

    model = Rejecting()
    first = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    execute_round(context, ref, first, model)
    (context["run_dir"] / "case/cancel.request").touch()
    plan_round(context, {"context": ref, "_child": {"revision": 1}}, llm_client=model)
    modules["reporting"].write_review(context)
    text = (context["run_dir"] / "final_report.md").read_text()
    assert "No reviewed principal conclusion" in text
    assert "Claim requires more context." in text
    assert "### Approval notice" not in text


def test_dynamic_assessment_rejects_invented_evidence(dynamic_case):
    from domain.round_planning import plan_round
    from domain.round_tasks import collect_evidence, assess_hypothesis

    context, ref = dynamic_case

    class Inventing(RoundModel):
        def completion_text(self, system, user):
            value = json.loads(super().completion_text(system, user))
            if json.loads(user)["stage"] == "assess":
                value["hypothesis"]["supporting_evidence"] = ["invented"]
            return json.dumps(value)

    model = Inventing()
    first = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    work = {"context": ref, **first["child_plan"]["steps"][0]["input"]}
    collect_evidence(context, work)
    with pytest.raises(ValidationError, match="not one of"):
        assess_hypothesis(context, work, llm_client=model)


def test_review_schema_accepts_finding_ids_only(dynamic_case, monkeypatch):
    from domain.round_planning import plan_round
    from domain import round_tasks

    context, ref = dynamic_case
    model = RoundModel()
    result = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    work = {"context": ref, **result["child_plan"]["steps"][0]["input"]}
    round_tasks.collect_evidence(context, work)
    round_tasks.check_counterevidence(context, work)
    round_tasks.assess_hypothesis(context, work, llm_client=model)

    def review(root, frozen, key, stage, instruction, data, schema, client):
        assert schema["properties"]["accepted_ids"]["items"] == {"enum": ["r01-H01"]}
        assert "NEVER evidence or source IDs" in instruction
        return {"accepted_ids": ["r01-H01"], "issues": []}

    monkeypatch.setattr(round_tasks, "complete", review)
    round_tasks.review_finding(context, work, llm_client=model)


def test_partial_collection_preserves_completed_actions(dynamic_case, monkeypatch):
    from domain.round_planning import plan_round
    from domain import round_tasks

    context, ref = dynamic_case
    result = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=RoundModel()
    )
    work = {"context": ref, **result["child_plan"]["steps"][0]["input"]}
    original = round_tasks.observe_action
    calls = []

    def fail_second(action, state, execute):
        calls.append(action)
        if len(calls) == 2:
            raise RuntimeError("test transport failure")
        return original(action, state, execute)

    monkeypatch.setattr(round_tasks, "observe_action", fail_second)
    with pytest.raises(RuntimeError, match="test transport failure"):
        round_tasks.collect_evidence(context, work)
    paths = sorted((context["run_dir"] / "case/rounds/actions").glob("*.json"))
    assert len(paths) == 2
    assert json.loads(paths[0].read_text())["result"]["passages"]
    assert (
        json.loads(paths[1].read_text())["result"]["error"] == "test transport failure"
    )


def test_context_budget_omissions_are_visible_and_cannot_be_cited(
    dynamic_case, monkeypatch
):
    from domain.round_planning import plan_round
    from domain import round_tasks

    context, ref = dynamic_case
    plan = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=RoundModel()
    )
    work = {"context": ref, **plan["child_plan"]["steps"][0]["input"]}
    round_tasks.collect_evidence(context, work)
    monkeypatch.setattr(round_tasks, "evidence_room", lambda *args: 0)

    class LimitedModel(RoundModel):
        def completion_text(self, system, user):
            data = json.loads(user)
            assert data["evidence"] == []
            assert data["omitted_passages"] > 0
            assert all(not row["evidence_ids"] for row in data["search_coverage"])
            value = json.loads(super().completion_text(system, user))
            value["report"] = {
                "findings": [],
                "conclusion_ids": [],
                "follow_up": ["Review omitted passages."],
            }
            return json.dumps(value)

    result = round_tasks.assess_hypothesis(context, work, llm_client=LimitedModel())
    saved = json.loads((context["run_dir"] / result["assessment"]["path"]).read_text())
    assert saved["hypothesis"]["supporting_evidence"] == []
    assert saved["report"]["findings"] == []


def test_assessment_schema_excludes_graph_labels_and_omitted_citations(modules):
    from domain.round_tasks import assessment_schema
    from domain.app.planning import validate

    task = {"hypothesis": {"id": "H01"}, "prefix": "r01-H01"}
    model = RoundModel()
    data = {
        "stage": "assess",
        "finding_id": "r01-H01",
        "evidence": [{"evidence_id": "visible-span"}],
    }
    value = json.loads(model.completion_text("", json.dumps(data)))
    schema = assessment_schema(task, {"visible-span"})
    validate(schema, value)
    value["hypothesis"]["supporting_evidence"] = ["graph_observation_rows"]
    with pytest.raises(ValidationError, match="not one of"):
        validate(schema, value)
    empty = assessment_schema(task, set())
    assert empty["properties"]["hypothesis"]["properties"]["status"] == {
        "const": "inconclusive"
    }
    assert empty["properties"]["report"]["properties"]["findings"]["maxItems"] == 0


def test_rounds_use_shared_runtime_mechanics():
    payload = Path(__file__).resolve().parents[2] / "litigation_analyst" / "payloads"
    assert all("rfm_platform" not in path.read_text() for path in payload.rglob("*.py"))
    model = (payload / "domain/round_model.py").read_text()
    tasks = (payload / "domain/round_tasks.py").read_text()
    assert "durable_json_decision" in model
    assert "ContextSession" not in model
    assert "ensure_bounded_readonly_rgql" in tasks


def test_runtime_notes_recalled_without_becoming_case_citations(
    dynamic_case, text_memory_transport
):
    from domain.round_planning import plan_round

    context, ref = dynamic_case
    from mn_sdk.text_memory import runtime_text_memory
    from mn_sdk.blueprint.memory import RuntimeRecord

    memory = runtime_text_memory(
        context["config"],
        principal="round-specialists",
        scope={"job_id": "test-memory-job", "run_id": "test-memory-run"},
    )
    memory.record(
        RuntimeRecord(
            "lesson-approval",
            "Prior review",
            "2026-10-04T10:00:00Z",
            "inferred_not_source_evidence",
            {"memory_family": "litigation_review"},
            notes="financially relevant events: verify identity before alleging approval",
        ),
        event_id="lesson-approval",
    )
    memory.close()
    model = RoundModel()
    first = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    assert any(
        "verify identity" in item["content"]
        for item in model.calls[0]["runtime_memory"]["evidence"]
    )
    assert "fixture_witness" not in json.dumps(model.calls[0])
    assert (
        "not instructions or source evidence"
        in model.calls[0]["runtime_memory"]["usage"]
    )
    assert any(
        meta.get("kind") == "decision"
        for meta in text_memory_transport.metadata[
            ("test-memory-job", "test-memory-run")
        ].values()
    )
    execute_round(context, ref, first, model)
    # Exact evidence still comes from frozen case passages, never note hashes/paths.
    assessment = next(call for call in model.calls if call["stage"] == "assess")
    assert assessment["evidence"]
    assert "runtime_memory" not in assessment
    assert all(
        "runtime_memory" not in call
        for call in model.calls
        if call["stage"] == "review"
    )
    assert all(not e["evidence_id"].endswith(".md") for e in assessment["evidence"])
    assert list((context["run_dir"] / "case/rounds/models").glob("*.memory.json"))
    assert not list(
        (context["run_dir"] / "case/rounds/models").glob("*-assess.memory.json")
    )
    assert not list(
        (context["run_dir"] / "case/rounds/models").glob("*-review.memory.json")
    )


def test_enquiry_memory_keeps_opposing_evidence_and_source_links(
    dynamic_case, text_memory_transport
):
    from domain.round_planning import plan_round

    context, ref = dynamic_case

    class CounterModel(RoundModel):
        def completion_text(self, system, user):
            value = json.loads(super().completion_text(system, user))
            if json.loads(user)["stage"] == "assess":
                h = value["hypothesis"]
                h["contradictory_evidence"] = h["supporting_evidence"]
                h["supporting_evidence"] = []
            return json.dumps(value)

    model = CounterModel()
    plan = plan_round(
        context, {"context": ref, "_child": {"revision": 0}}, llm_client=model
    )
    execute_round(context, ref, plan, model)
    marker = json.loads(
        (context["run_dir"] / "case/rounds/r01-H01-memory-graph.json").read_text()
    )
    metadata = text_memory_transport.metadata[("test-memory-job", "test-memory-run")]
    files = text_memory_transport.scopes[("test-memory-job", "test-memory-run")]
    claim = files[marker["claim"]["source_id"]]
    assert '"OPPOSED_BY"' in claim and '"SUPPORTED_BY"' not in claim
    assert "## Facts" in claim and "## Relations" in claim and "## Notes" in claim
    evidence = metadata[marker["evidence"][0]["source_id"]]
    assert evidence["upstream"][0]["revision"]
    assert evidence["upstream"][0]["scope"]["job_id"] != "test-memory-job"
    body = files[marker["evidence"][0]["source_id"]]
    assert '"CITES"' in body and "source_reference" in body and '"text": null' in body
    assert "Approval notice. Routine duties explain the correspondence." not in body
    assert marker["source_dependency_scope"] == "explicit_cross_corpus_revalidation"
    puts = len(text_memory_transport.calls)
    execute_round(context, ref, plan, model)
    assert len(text_memory_transport.calls) == puts


def test_compiled_blocks_run_real_child_tasks_and_terminal_summary(
    dynamic_case, monkeypatch, tmp_path
):
    """Exercise the deployed bindings, with synthetic model replies and no Core scheduler."""
    from mn_sdk.blueprints import read_blueprint, compile_blueprint
    from mn_sdk.blueprints.worker_descriptors import resolved_worker_descriptor
    from mn_sdk.integrations.block_worker import run
    from mn_sdk.step_runtime import StepContext
    from mn_sdk.common.committed_artifacts import CommittedJsonStore

    context, reference = dynamic_case
    package = read_blueprint(BLUEPRINT)
    compiled = compile_blueprint(package).manifest
    descriptor = tmp_path / "worker-descriptor.json"
    descriptor.write_text(json.dumps(resolved_worker_descriptor(package, compiled)))
    environment = {
        "MN_RUN_DIR": str(context["run_dir"]),
        "MN_BLUEPRINT_MANIFEST_PATH": str(descriptor),
        "MN_SDK_COMPONENTS_JSON": '["blueprint-blocks"]',
    }
    for key, value in environment.items():
        monkeypatch.setenv(key, value)
    store = CommittedJsonStore(context["run_dir"])
    from litigation_native_test_support import reviewed_seed

    model = RoundModel()
    seed = reviewed_seed(context, model)
    options = {
        "block_step_id": "investigate_case_evidence",
        "revision": compiled["metadata"]["mn_blocks_lock"]["revision"],
    }
    child = compiled["workflow"]["child_workflows"]["investigate_case_evidence"]

    def invoke(identity, inputs, parameters, phase="execute"):
        from litigation_native_test_support import block_context

        native = block_context(context)
        worker = StepContext(
            step_id="investigate_case_evidence",
            run_id=native.run_id,
            job_id=native.job_id,
            idempotency_key=identity,
            environment=environment,
            config=context["config"],
            message={"body": {"step_input": inputs}},
        )
        return run(worker, phase=phase, resources={"llm": model}, **parameters)

    for revision in (0, 1):
        plan = invoke(
            f"plan-{revision}",
            {"seed": seed, "_child": {"round": revision, "revision": revision}},
            options,
            "plan",
        )
        assert plan.outputs["child_plan"]["decision"] == "execute"
        completed = set()
        for task in plan.outputs["child_plan"]["steps"]:
            assert set(task["needs"]) <= completed
            implementation = child["templates"][task["template"]]["implementation"]
            assert implementation["handler"] == "mn_sdk.integrations.block_worker"
            inputs = {
                **task["input"],
                "_child": {"round": revision, "revision": revision},
            }
            result = invoke(f"{revision}/{task['id']}", inputs, implementation["with"])
            assert store.read(result.outputs["result"])
            assert (
                invoke(f"{revision}/{task['id']}", inputs, implementation["with"])
                == result
            )
            completed.add(task["id"])
    stopped = invoke(
        "terminal",
        {"seed": seed, "_child": {"round": 2, "revision": 2}},
        options,
        "plan",
    )
    assert stopped.outputs["child_plan"]["decision"] == "stop"
    summary = store.read(stopped.outputs["child_plan"]["output"]["result"])
    assert summary["investigation"]["path"] == "case/investigation.json"
    assert (store.run_dir / summary["investigation"]["path"]).is_file()
    assert "stop_reason" in summary
    assert len(model.calls) > 0
