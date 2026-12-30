"""Exercise the released verifier command linked with the six packaged WASI 0.3 components."""
from hashlib import sha256
import json

import pytest
from test_verifier_rules import receipt
from wit_workflow_fixture import invoke_operation


def test_composed_verifier_skills(verifier_component_environment):
    env = verifier_component_environment("functional_verifier")

    def invoke(operation, payload, **options):
        return invoke_operation(operation, payload, env, **options)

    sources = {"src/main.py": "def read():\n    return 3\n"}
    inputs = {path: content.encode() for path, content in sources.items()}
    inputs["credentials.py"] = b"fixture private file"
    result = invoke("capture", {"extensions": [".py"]}, input_files=inputs)
    assert result["files"] == sources
    assert result["omitted"] == ["credentials.py"]
    assert invoke("snapshot", {"sources": sources})["subject"] == result["subject"]
    assert invoke("syntax", {"source": "def broken(:\n    pass"})["diagnostics"][0]["line"] == 1
    assert invoke("json-contract", {"source": '{"version":2}', "keys": {"version": 3}}) == {"passed": False}
    examples = [{"id": "negative", "input": {}, "accept": False}, {"id": "positive", "input": {"x": 1}, "accept": True}]
    observed = invoke("schema-cases", {"source": '{"type":"object","required":["x"]}', "cases": examples})
    assert [r["observed"] for r in observed] == [False, True]
    assert all(r["passed"] for r in observed)
    assert invoke("compare", {"expected": True, "baseline": True, "candidate": False}) == {"status":"unmet", "change":"regression"}
    doc = {"title":"Coverage", "sections":[{"id":"source","title":"<source>", "blocks":[
        {"type":"findings","items":[{"text":"<unsafe>","source_refs":["check-1"]}]},
        {"type":"attachments","items":[{"label":"View","path":"src/report file.json"}]},
    ]}]}
    rendered=invoke("report", {"document":doc}, grants=["skill.web-report.render"])
    assert "&lt;unsafe&gt;" in rendered["html"] and "<unsafe>" not in rendered["html"]
    assert "src/report%20file.json" in rendered["markdown"] and "Content-Security-Policy" in rendered["html"]


def test_wit_reconciliation_rejects_tampered_or_incomplete_plans(verifier_component_environment):
    env = verifier_component_environment("software_verifier_suite")
    canonical = json.dumps({"run_id":"sample", "subject":"source", "revision":None, "blockers":[],
        "checks":[{"id":"one","kind":"syntax","requirement":"Valid source.","specialist":"functional"}]},
        sort_keys=True,separators=(",",":"))
    signed = {"plan_id":sha256(canonical.encode()).hexdigest(),"canonical":canonical}
    def reconcile(plan):
        return invoke_operation("reconcile", {"signed_plan":plan,"records":[]}, env)
    assert reconcile(signed)["verdict"] == "INCONCLUSIVE"
    with pytest.raises(RuntimeError, match="plan changed after admission"):
        reconcile({**signed,"canonical":canonical.replace("one","two")})


def test_core_plans_each_rust_step_and_honors_the_exact_approval(tmp_path):
    from pathlib import Path
    from block_workflow_fixture import run_sample
    from mn_sdk.blueprints import read_blueprint, compile_blueprint

    catalog=Path(__file__).resolve().parents[1]
    pkg='software_verifier_suite'
    source=catalog/pkg/'examples/sample_inputs'
    m=compile_blueprint(read_blueprint(catalog/pkg)).manifest
    nodes=[n for n in m['agents']['nodes'] if n.get('agent_type')=='executor']
    assert len(nodes)==22 and {n['config']['runner_module'] for n in nodes}=={'MirrorNeuron.Runner.Wasmtime'}
    model_steps = [
        n['config'] for n in nodes if 'model.generate-json' in n['config'].get('wasm_capabilities', [])
    ]
    assert len(model_steps) == 5
    for step in model_steps:
        assert step['agent_beacon_required']
        assert step['beacon_timeout_ms'] == 15 * 60 * 1000
        # Waiting for the model is not progress, so Core's five-minute default would end a slow answer.
        assert step['timeout_seconds'] == 15 * 60
    # Core reads a fixed step's limit from the workflow and a planned step's limit from its worker.
    limits = {s['id']: s['control'].get('timeout_seconds') for s in m['workflow']['steps']}
    assert limits['extract_software_rules'] == limits['verify_software_rules'] == 15 * 60
    decisions={}
    calls=[]
    def services(op,args):
        calls.append(op)
        if op=='model.generate-json':
            _,packet,schema=args
            packet,schema=json.loads(packet),json.loads(schema)
            if 'rules' in schema['properties']:
                v={'statement':'Require a nonempty name.', 'source_ids':[packet['numbered_lines'][0]['id']],
                    'subject':'name','scope':'product','modality':'must','conditions':[],'requirement_kind':'behavior'}
                return {'complete':True,'rules':[v]}
            return {'decision':{'action':'finish','status':'unknown','evidence_ids':[],'explanation':'Missing runtime observations.'}}
        if op=='approvals.request':
            req=json.loads(args[0])
            record={'metadata':req,'state':'answered','receipt':receipt('approve')}
            decisions[req['request_id']]=record
            return record
        if op=='approvals.status':
            return decisions[args[0]]
        raise AssertionError(op)
    values={'input_folder':str(source)}
    outcome=run_sample(pkg,inputs=values,config={'inputs':{'payload':values}},runs_root=tmp_path,wit_service=services)
    result=outcome['final_artifact']
    assert result['verdict']=='INCONCLUSIVE' and result['rules_review']['status']=='approved'
    assert len(result['rules'])==len(result['results'])==1 and result['results'][0]['status']=='unknown'
    assert set(result['specialists'])=={'functional','security','reliability','compatibility'}
    assert calls.index('model.generate-json')<calls.index('approvals.request')<calls.index('approvals.status')
    assert (tmp_path/outcome['run_id']/'web/index.html').is_file()
    rounds = sorted((tmp_path/outcome['run_id']/'specialists/rounds').glob('*.json'))
    plans = [json.loads(p.read_text()) for p in rounds]
    assert [p['steps'][0]['input']['role'] for p in plans[:-1]] == ['functional', 'security', 'compatibility', 'reliability']
    assert all(len(p['steps']) == 1 for p in plans[:-1]) and plans[-1]['decision'] == 'stop'
    # This model proposes no explanation, so the question stays open and the report is still published.
    reasoning = result['reasoning']
    assert [c['strength'] for c in reasoning['conclusions']] == ['open']
    assert set(reasoning['specialists'].values()) == {'local'}


def test_rust_review_rejection_stops_before_verification(tmp_path):
    from pathlib import Path
    from block_workflow_fixture import run_sample
    directory=tmp_path/'source';directory.mkdir();(directory/'SPEC.md').write_text('The name must be required.')
    values={'input_folder':str(directory)}
    calls=[]
    def service(op,args):
        calls.append(op)
        if op=='model.generate-json':
            return {'complete':True,'rules':[{'statement':'Require a name.','source_ids':['L1']}]}
        if op=='approvals.request':
            return {'metadata':json.loads(args[0]),'state':'answered','receipt':receipt('reject')}
        raise AssertionError(op)
    with pytest.raises(RuntimeError,match='supervisor rejected'):
        run_sample('software_verifier_suite',inputs=values,config={'inputs':{'payload':values}},runs_root=tmp_path,run_id='reject',wit_service=service)
    assert calls==['model.generate-json','approvals.request']
    assert not (tmp_path/'reject'/'verification.json').exists()


def test_rule_extraction_recovers_smaller_sections_and_discloses_gaps(tmp_path):
    from block_workflow_fixture import run_sample

    source = tmp_path / 'src'
    source.mkdir()
    (source / 'SPEC.md').write_text('First rule.\nSecond rule.\nThird rule.\nFourth rule.\n')
    values = {'input_folder': str(source)}
    spans = []
    directory = tmp_path / 'split'

    def service(op, args):
        if op == 'model.generate-json':
            packet = json.loads(args[1])
            lines = [row['id'] for row in packet['numbered_lines']]
            spans.append(lines)
            if len(lines) == 4 or lines == ['L2']:
                raise RuntimeError('model_request_failed')
            if lines == ['L1', 'L2']:
                return {'complete': False, 'rules': []}
            return {'complete': True, 'rules': [{'statement': 'A supported rule.', 'source_ids': [lines[-1]]}]}
        assert op == 'approvals.request'
        request = json.loads(args[0])
        review = json.loads((directory / request['markdown_review']['artifact_path']).read_text())
        assert 'Unresolved source sections (1)' in review['instructions']
        return {'metadata': request, 'state': 'answered', 'receipt': receipt('reject')}

    with pytest.raises(RuntimeError, match='supervisor rejected'):
        run_sample('software_verifier_suite', inputs=values, config={'inputs': {'payload': values}},
                   runs_root=tmp_path, run_id='split', wit_service=service)
    assert spans == [['L1', 'L2', 'L3', 'L4'], ['L1', 'L2'], ['L1'], ['L2'], ['L3', 'L4']]
    rules = json.loads((directory / 'rules.json').read_text())
    assert [r['source']['quote'] for r in rules['rules']] == ['First rule.', 'Fourth rule.']
    assert rules['extraction_gaps'] == [{'path': 'SPEC.md', 'start_line': 2, 'end_line': 2, 'reason': 'model_unavailable'}]


def test_rule_extraction_bounds_an_outage_and_retains_its_coverage(tmp_path):
    from block_workflow_fixture import run_sample

    source = tmp_path / 'src'
    source.mkdir()
    for i in range(4):
        (source / f'{i}.md').write_text('A requirement.\n')
    calls = []

    def unavailable(op, args):
        assert op == 'model.generate-json'
        calls.append(json.loads(args[1])['path'])
        raise RuntimeError('model_request_failed')

    values = {'input_folder': str(source)}
    with pytest.raises(RuntimeError, match='The model was unavailable, so the documents were not read') as failure:
        run_sample('software_verifier_suite', inputs=values, config={'inputs': {'payload': values}},
                   runs_root=tmp_path, run_id='outage', wit_service=unavailable)
    assert calls == ['0.md'] * 3 + ['1.md'] * 3 + ['2.md'] * 3
    status = json.loads((tmp_path / 'outage' / 'extraction-status.json').read_text())
    assert status['rules'] == 0 and 'No source-backed' not in str(failure.value)
    assert [gap['reason'] for gap in status['gaps']] == ['model_unavailable'] * 3 + ['not_attempted_after_model_failure']


@pytest.mark.parametrize('outage,message', [(True, 'The model became unavailable before every document section was read'),
                                            (False, 'No source-backed software rules were extracted')], ids=['outage', 'answered'])
def test_a_document_without_rules_is_told_apart_from_an_outage(tmp_path, outage, message):
    from block_workflow_fixture import run_sample

    source = tmp_path / 'src'
    source.mkdir()
    for name in ('a.md', 'b.md'):
        (source / name).write_text('A greeting.\n')

    def service(op, args):
        assert op == 'model.generate-json'
        if outage and json.loads(args[1])['path'] == 'b.md':
            raise RuntimeError('model_request_failed')
        return {'complete': True, 'rules': []}

    values = {'input_folder': str(source)}
    with pytest.raises(RuntimeError, match=message):
        run_sample('software_verifier_suite', inputs=values, config={'inputs': {'payload': values}},
                   runs_root=tmp_path, run_id='empty', wit_service=service)


@pytest.mark.parametrize("changed_line", [False, True], ids=["bound", "unbound"])
def test_native_worker_binds_recorded_test_inventory_to_captured_lines(tmp_path, changed_line):
    from block_workflow_fixture import run_sample

    src = tmp_path / "src"
    src.mkdir()
    files = {"SPEC.md": "The name must exist.\n", "names.py": "def read_name():\n    return 'Ada'\n",
             "test_name.py": "def test_name():\n    assert read_name()\n"}
    for path, value in files.items():
        (src / path).write_text(value)
    folder = tmp_path / "evidence"
    folder.mkdir()
    def pin(value):
        raw = json.dumps(value, sort_keys=True).encode()
        ident = sha256(raw).hexdigest()
        (folder / (ident + ".json")).write_bytes(raw)
        return ident
    def digest(raw):
        return sha256(raw.encode()).hexdigest()

    selector = "test_name.py::test_name"
    subject = snapshot_id(files)
    suite = "1" * 64
    inventory = pin({
        "origin": "Reviewed test suite", "subject": subject, "revision": None,
        "suite_sha256": suite, "check_id": "record", "cases": [
            {"id": selector, "path": "test_name.py", "line": 2 if changed_line else 1, "status": "passed",
             "origin": {"path": "SPEC.md", "line": 1, "sha256": digest(files["SPEC.md"]), "basis": "reviewed_link"}}],
    })
    receipt = pin({
        "schema_version": "mn.verification.execution.v1", "subject": subject,
        "revision": None, "base_commit": None, "artifact_sha256": None, "check_id": "record",
        "suite_sha256": suite, "fixture_sha256": "2" * 64, "runner_sha256": "3" * 64,
        "target": "test-host", "cases": {"name": ["passed"]}, "test_id": selector,
        "observations": {"test_counts": {"passed": 1, "failed": 0, "skipped": 0, "inconclusive": 0}},
    })
    check = {
        "id": "record", "kind": "execution_record", "specialist": "functional",
        "target": "test-host", "cases": ["name"], "requirement": "Confirm the captured name.",
        "suite_sha256": suite, "receipt_sha256": receipt, "test_inventory_sha256": inventory,
        "behavior": {
            "specification": {"path": "SPEC.md", "start_line": 1, "end_line": 1, "sha256": digest(files["SPEC.md"])},
            "implementation": [{"path": "names.py", "symbol": "read_name"}],
            "test": {"path": "test_name.py", "symbol": "test_name"}, "test_sha256": digest(files["test_name.py"]),
            "setup": "Read a name.", "impact": "A name is displayed.", "limits": "One fixture.",
        },
    }
    inputs = {"input_folder": str(src), "evidence_folder": str(folder),
              "verification_scope": json.dumps({"checks": [check]})}
    result = run_sample("functional_verifier", inputs=inputs, config={"inputs": {"payload": inputs}}, runs_root=tmp_path)
    row = next(c for c in result["final_artifact"]["checks"] if c["id"] == "record")
    assert row["status"] == ("inconclusive" if changed_line else "passed")
    if not changed_line:
        observed = row["attempts"][0]
        assert observed["behavior"]["selector"] == selector
        assert observed["test_inventory"]["reviewed_links"] == 1


def test_native_worker_checks_derived_boundaries_against_the_supervisors_schema(tmp_path):
    from block_workflow_fixture import run_sample

    source = tmp_path / "subject"
    source.mkdir()
    (source / "names.json").write_text('{"type":"object","required":["name"]}')
    protected = {"type": "object", "required": ["name"], "properties": {"name": {"type": "string", "minLength": 1}}}
    check = {
        "id": "names", "kind": "schema_cases", "requirement": "Require a nonempty name.",
        "file": "names.json", "cases": [{"id": "nonempty", "input": {"name": "Ada"}, "accept": True}],
        "acceptance_schema": protected,
    }
    inputs = {"input_folder": str(source), "verification_scope": json.dumps({"checks": [check]})}
    result = run_sample("functional_verifier", inputs=inputs, config={"inputs": {"payload": inputs}}, runs_root=tmp_path)
    check = next(c for c in result["final_artifact"]["checks"] if c["id"] == "names")
    assert check["status"] == "failed"
    attempt = check["attempts"][0]
    rejected = next(c for c in attempt["generated_cases"] if c["input"] == {"name": ""})
    assert rejected["accept"] is False
    row = next(c for c in attempt["examples"] if c["id"] == rejected["id"])
    assert row["observed"] is True and row["passed"] is False


def test_specialists_review_then_follow_the_open_questions_one_at_a_time(tmp_path):
    from block_workflow_fixture import run_sample
    from test_verifier_rules import GUARDED, comparison, decision, reviewer

    roles = ["functional", "security", "compatibility", "reliability"]
    rule = "A retried request must be queued once."
    rows, events, runs = {}, [], {role: [] for role in roles}

    def investigate(packet):
        code, = [f for f in packet["opening_files"] if f["path"] == "queue.py"]
        guarded = "if request not in queue" in code["text"]
        return decision("pass", [code["id"]], "supported") if guarded else decision("fail", [code["id"]], "contradicted")

    model = reviewer(investigate, [rule])

    def service(who):
        def call(op, args):
            if not op.startswith("mailbox."):
                return model(op, args)
            if op == "mailbox.send":
                message = json.loads(args[0])
                if message["kind"] == "assignment":
                    # Every earlier assignment has its reply before the next one goes out.
                    assert who == "manager" and [e for e, _ in events].count("published") == len(events) / 2
                    events.append(("assignment", message["recipient_job_id"]))
                else:
                    assert message["recipient_job_id"] == "manager"
                    for name in ("web/index.html", "final_artifact.json"):
                        assert (tmp_path / runs[who][-1] / name).is_file()
                    events.append(("published", who))
                ident = f"{who}-{message['request_id']}"
                rows[ident] = {**message, "id": ident, "sender_job_id": who,
                               "sender_blueprint_id": "software_verifier_suite" if who == "manager" else f"{who}_verifier"}
                return {"id": ident}
            if op == "mailbox.list":
                criteria = json.loads(args[0])
                wanted = criteria.get("reply_to")
                if who == "manager" and wanted and not any(r.get("reply_to") == wanted for r in rows.values()):
                    child = rows[wanted]["recipient_job_id"]
                    runs[child].append(f"{child}-{len(runs[child]) + 1}")
                    config = {"inputs": {"payload": {"collaboration_group_id": "group", "collaboration_peers": [
                        {"jobId": "manager", "blueprintId": "software_verifier_suite"}]}}}
                    run_sample(f"{child}_verifier", config=config, runs_root=tmp_path, run_id=runs[child][-1],
                               wit_service=service(child))
                return {"items": [r for r in rows.values() if r["recipient_job_id"] == who and r["kind"] == criteria["kind"]
                                  and (not wanted or r.get("reply_to") == wanted)
                                  and (criteria.get("include_acknowledged") or not r.get("acknowledged"))]}
            if op == "mailbox.attachment":
                return rows[args[0]]["value"]
            assert op == "mailbox.acknowledge", op
            rows[args[0]]["acknowledged"] = True
            return {"id": args[0]}
        return call

    source = {"SPEC.md": rule + "\n", "worker.py": "from queue import add\n\ndef work(queue, request):\n    add(queue, request)\n"}
    changed = GUARDED.replace("    if request not in queue:\n        queue", "    queue")
    pair = comparison(tmp_path / "pair", {**source, "queue.py": GUARDED}, {**source, "queue.py": changed})
    values = {"input_folder": str(pair), "collaboration_group_id": "group",
              "collaboration_peers": [{"jobId": role, "blueprintId": f"{role}_verifier"} for role in roles]}
    config = {"inputs": {"payload": values}, "reasoning": {"max_inquiries": 1, "max_passes": 1}}
    outcome = run_sample("software_verifier_suite", inputs=values, config=config,
                         runs_root=tmp_path, run_id="manager", wit_service=service("manager"),
                         # The mailbox fixture executes a complete four-step specialist
                         # inside this callback; allow its bounded reply window.
                         wasmtime_timeout=180)
    once = [(event, role) for role in roles for event in ("assignment", "published")]
    assert events == once * 2
    report = outcome["final_artifact"]
    assert {v["status"] for v in report["specialists"].values()} == {"received"}
    reasoning = report["reasoning"]
    assert reasoning["specialists"] == dict.fromkeys(roles, "received")
    said = {(c["role"], c["effect"]): c for c in reasoning["connections"]}
    lost = said["security", "supports"]
    assert "removes the condition `if request not in queue:` from add" in lost["text"]
    assert (lost["places"][0]["path"], lost["places"][0]["side"]) == ("queue.py", "base")
    assert "work" in said["compatibility", "reaches"]["text"]
    # The specialist answers in its own report too, and the consultation carries no check of its own.
    own = json.loads((tmp_path / "security-2/final_artifact.json").read_text())
    assert own["checks"] == [] and own["connections"] == [c for c in reasoning["connections"] if c["role"] == "security"]


def snapshot_id(files):
    """The capture identity the code_search WIT skill computes (`identity`)."""
    rows = "\n".join(f"{path}\0{sha256(text.encode()).hexdigest()}" for path, text in sorted(files.items()))
    return sha256(rows.encode()).hexdigest()
