"""Run the procurement manager end to end in Wasmtime."""
import csv
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from mn_sdk.common.committed_artifacts import CommittedJsonStore
from wit_workflow_fixture import invoke_phase
from workspace_paths import companion_workspace

CATALOG = Path(__file__).resolve().parents[1]
ROOT = CATALOG / "procurement_manager"
WORKSPACE = companion_workspace(CATALOG)
INPUTS = "runtime/mn_local_inputs/procurement_manager_documents"
OVERRIDES = {"execution": {"quick_test": False}, "knowledge_rag": {"enabled": False},
             "internet_research": {"enabled": False}}
STEPS = ("frame_purchase_request", "build_purchase_evidence", "assess_procurement_case",
         "compare_purchase_options", "audit_purchase_recommendation", "review_procurement_case",
         "publish_purchase_decision_packet")


@pytest.fixture(scope="module")
def prepared(tmp_path_factory):
    runner = os.environ.get("MN_WASMTIME_HOST_BIN", "mn-wasmtime-runner")
    if shutil.which(runner) is None:
        pytest.skip("Install the MirrorNeuron Wasmtime runner to exercise the prepared workflow")
    sdk = os.environ.get("MN_SDK_BIN") or shutil.which("mn-sdk") or WORKSPACE / "mn-sdk/rust/target/debug/mn-sdk"
    if shutil.which(sdk) is None:
        pytest.skip("Install the native mn-sdk to prepare the procurement Wasm blueprint")
    output = tmp_path_factory.mktemp("procurement") / "bundle"
    done = subprocess.run([sdk, "prepare", ROOT, output, "--skills", WORKSPACE / "mn-skills"],
                          capture_output=True, check=False, text=True, timeout=120,
                          env={**os.environ, "MN_OFFLINE": "1"})
    assert done.returncode == 0, done.stderr
    manifest = json.loads(done.stdout)["manifest"]
    configs = {node["node_id"].split("__")[0]: node["config"] for node in manifest["agents"]["nodes"]
               if node.get("config", {}).get("runner_module")}
    return manifest, configs, output / "payloads"


def _resolved_config():
    from mn_sdk.blueprints import read_blueprint, resolve_config
    return resolve_config(read_blueprint(ROOT), OVERRIDES).data


def _step_config(config, worker):
    """Core resolves `wasm_config_fields`; the fixture writes `wasm_config` only."""
    fields = {}
    for name, path in worker.get("wasm_config_fields", {}).items():
        value = config
        for key in path:
            value = value.get(key) if isinstance(value, dict) else None
        fields[name] = value
    return {**worker, "wasm_config": {**worker["wasm_config"], **fields}}


class Host:
    """Run-scoped services: the fallback-returning model, in-app approvals and native file capture."""

    def __init__(self, store, staged, answer="approve", pending_polls=0, model=None):
        self.store, self.staged, self.answer, self.model = store, staged, answer, model
        self.calls, self.approvals, self.ops = [], {}, []
        self.pending_polls, self.polls = pending_polls, {}

    def __call__(self, op, args):
        self.ops.append(op)
        if op == "model.generate-json":
            system, prompt, _schema = args
            self.calls.append(prompt)
            # Without a model the worker keeps its own calculated wording.
            return self.model(system, prompt) if self.model else {"__fallback__": True}
        if op == "approvals.request":
            request = json.loads(args[0])
            record = {"metadata": request, "state": "responded",
                      "receipt": {"answer": {"option_id": self.answer}, "received_at": 2000}}
            saved = self.approvals.setdefault(request["request_id"], record)
            return {"metadata": request, "state": "pending"} if self.pending_polls else saved
        if op == "approvals.status":
            if args[0] not in self.approvals:
                raise ValueError("not_found")
            self.polls[args[0]] = self.polls.get(args[0], 0) + 1
            if self.polls[args[0]] <= self.pending_polls:
                return {"metadata": self.approvals[args[0]]["metadata"], "state": "pending"}
            return self.approvals[args[0]]
        if op == "skill.source-files.capture-input":
            row = json.loads(args[0])
            data = (self.staged / row["relative_path"]).read_bytes()
            assert hashlib.sha256(data).hexdigest() == row["sha256"] and len(data) == row["size_bytes"]
            prefix = "source-files/" + row["sha256"]
            content = self.store.commit_bytes(prefix + "/chunks/0", data, kind="block_input_chunk", mode=0o644).to_dict()
            return {"content": content}
        if op == "skill.docs-to-markdown.convert":
            # The staged bytes stand in for the text the document skill extracts from a PDF.
            data = self.store.path(json.loads(args[0])["content_ref"]["path"]).read_bytes()
            return {"original_sha256": hashlib.sha256(data).hexdigest(), "markdown": data.decode(),
                    "extraction_method": "markitdown", "warnings": []}
        if op == "skill.web-report.render":
            from mn_web_report_skill import wit as web
            return web.render(**json.loads(args[0]))
        raise ValueError("Unbound test service " + op)


def _stage(bundle, documents):
    """`documents` names an example folder, or maps file names to their text."""
    target = bundle / INPUTS
    if target.exists():
        shutil.rmtree(target)
    if isinstance(documents, str):
        shutil.copytree(ROOT / "examples" / documents, target)
    else:
        target.mkdir(parents=True)
        for name, text in documents.items():
            (target / name).write_text(text)
    return target


def _run(prepared, tmp_path, documents="procurement_case", answer="approve", pending_polls=0, model=None, **inputs):
    _, workers, bundle = prepared
    staged = _stage(bundle, documents)
    run_dir = tmp_path / "run"
    run_dir.mkdir(parents=True)
    store = CommittedJsonStore(run_dir)
    host = Host(store, staged, answer, pending_polls, model)
    environment = {"MN_BUNDLE_ROOT": str(bundle), "MN_RUN_DIR": str(run_dir), "MN_RUN_ID": "run-1"}
    config = _resolved_config()
    configs = {step: _step_config(config, workers[step]) for step in STEPS}
    results = {}

    def step(name, payload):
        results[name] = invoke_phase(configs[name], payload, environment, service=host, timeout=120)
        return results[name]
    # The guest reads the staged copy; the declared folder only names the records.
    framed = step("frame_purchase_request", {"input_folder": "/documents", **inputs})
    evidence = step("build_purchase_evidence", {"previous": framed})
    case = step("assess_procurement_case", {"previous": evidence})
    compared = step("compare_purchase_options", {"previous": evidence})
    audited = step("audit_purchase_recommendation", {"previous": compared})
    reviewed = step("review_procurement_case", {"previous": audited, "case_assessment": case})
    step("publish_purchase_decision_packet", {"previous": audited, "case_review": reviewed})
    return host, store, results, configs, environment


def test_compiled_workflow_runs_every_step_in_wasmtime(prepared):
    _, workers, _ = prepared
    assert set(workers) == set(STEPS)
    assert {w["runner_module"] for w in workers.values()} == {"MirrorNeuron.Runner.Wasmtime"}
    grants = {step: set(w["wasm_capabilities"]) for step, w in workers.items()}
    assert "approvals.request" in grants["review_procurement_case"]
    assert not any("approvals.request" in g for s, g in grants.items() if s != "review_procurement_case")
    assert "artifacts.publish" in grants["publish_purchase_decision_packet"]
    assert "skill.web-browser.browse" not in grants["frame_purchase_request"]
    # Public pages go through the agent-browser public skill, only in the comparison step.
    assert not any("skill.web-browser.browse" in g for g in grants.values())
    assert {s for s, g in grants.items() if "agent-skills.run" in g} == {"compare_purchase_options"}
    assert workers["compare_purchase_options"]["agent_skills"] == ["agent-browser"]
    # The page loop is the SDK's generic skill agent, linked into every step of the worker.
    assert "agent-skills.read" in grants["compare_purchase_options"]
    assert all("mn_sdk_agent_runner" in w["wit_skills"] for w in workers.values())


def test_case_packet_is_reviewed_published_and_replays(prepared, tmp_path):
    host, store, results, configs, environment = _run(prepared, tmp_path)
    final = store.read_path("final_artifact.json")
    case = final["procurement_case"]
    assert case["mode"] == "MOCK" and case["review_status"] == "APPROVED"
    assert final["recommended_action"] == "consider"
    assert final["llm_generation"]["calls_made"] == 5 and len(host.calls) == 5
    assert set(host.approvals) and all(r.startswith("procurement-review-") for r in host.approvals)
    page = (store.run_dir / "web/index.html").read_text()
    assert "fictional suppliers and prices" in page and case["selected_supplier_id"] in page
    assert (store.run_dir / "approval-packet.md").read_text().startswith("#")
    # A retried publication reuses the report checkpoint and asks the model nothing more.
    again = invoke_phase(configs["publish_purchase_decision_packet"],
                         {"previous": results["audit_purchase_recommendation"],
                          "case_review": results["review_procurement_case"]},
                         environment, service=host, timeout=120)
    assert again == results["publish_purchase_decision_packet"] and len(host.calls) == 5


def test_pending_review_requires_an_explicit_decision(prepared, tmp_path):
    host, store, *_ = _run(prepared, tmp_path, pending_polls=10)
    assert store.read_path("final_artifact.json")["procurement_case"]["review_status"] == "APPROVED"
    assert all(count == 11 for count in host.polls.values())


def test_rejected_review_blocks_the_recommendation(prepared, tmp_path):
    _, store, *_ = _run(prepared, tmp_path, answer="reject")
    final = store.read_path("final_artifact.json")
    assert final["procurement_case"]["review_status"] == "REJECTED"
    assert final["recommended_action"] == "wait"


@pytest.fixture(scope="module")
def example(prepared, tmp_path_factory):
    """One run of each example, shared by the tests that only read its files."""
    runs = {}

    def run(name):
        if name not in runs:
            runs[name] = _run(prepared, tmp_path_factory.mktemp(name), name)
        host, store, *_ = runs[name]
        files = {n: (store.run_dir / n).read_text()
                 for n in ("procurement_manager_report.md", "supplier_questions.md", "quote_comparison.csv")}
        return store.read_path("final_artifact.json"), files, host, store
    return run


def _case(**changes):
    return {**json.loads((ROOT / "examples/procurement_case/procurement_case.json").read_text()), **changes}


def _case_run(prepared, tmp_path, case, **options):
    host, store, *_ = _run(prepared, tmp_path, {
        "purchase_request.txt": (ROOT / "examples/procurement_case/purchase_request.txt").read_text(),
        "procurement_case.json": json.dumps(case)}, **options)
    final = store.read_path("final_artifact.json")
    return host, final["procurement_case"], final, (store.run_dir / "procurement_manager_report.md").read_text()


def _market(prepared, tmp_path, documents, **options):
    host, store, *_ = _run(prepared, tmp_path, documents, **options)
    files = {name: (store.run_dir / name).read_text()
             for name in ("procurement_manager_report.md", "supplier_questions.md", "quote_comparison.csv")}
    return store.read_path("final_artifact.json"), files, host


# Structured cases: exact costs and in-app reviews.

def test_sample_case_has_exact_costs_and_every_review(prepared, tmp_path):
    host, case, final, report = _case_run(prepared, tmp_path, _case())
    outcomes = {o["supplier_name"]: o for o in case["quote_outcomes"]}
    costs = {n: (o["cost"]["cash_due_at_order"], o["cost"]["known_cost_over_comparison_horizon"])
             for n, o in outcomes.items() if o.get("cost")}
    assert costs["Atlas Supply"] == ("34500.00", "40500.00")
    assert costs["Cedar Compute"] == ("34800.00", "34800.00")
    assert outcomes["Delta Workstations"]["outcome"] == "NO_RESPONSE"
    assert [r["metadata"]["summary"].split(": ")[1] for r in host.approvals.values()] == [
        "Review purchase fit", "Review cost and cash commitment", "Review supplier and terms", "Review sensitive data requirements"]
    assert "Simulation" in report and "USD 5,700.00 lower known cost" in report
    assert "no price or rejection is inferred" in report
    assert "Atlas Supply would need to lower its total by USD 5,700.00 to match." in report
    assert final["decision_support"]["decide_by"]["date"] in report


def test_equal_known_cost_is_a_tie(prepared, tmp_path):
    case = _case()
    case["suppliers"][0]["quote"]["required_support"] = {"included": True}
    case["suppliers"][1]["quote"]["unit_price"] = "5740.00"
    *_, report = _case_run(prepared, tmp_path, case)
    assert "The same known cost as" in report and "0.00 lower known cost" not in report


def test_incomplete_or_unsuitable_quotes_open_no_review(prepared, tmp_path):
    case = _case()
    case["suppliers"][0]["quote"]["shipping"] = None
    case["suppliers"][1]["quote"]["specifications"]["gpu_memory_gb"] = 16
    host, packet, final, report = _case_run(prepared, tmp_path, case)
    assert packet["status"] == "NEEDS_MORE_QUOTES" and not host.approvals
    assert final["preferred_candidate"] is None and final["recommended_action"] == "wait"
    assert "Not quoted: shipping" in report and "gpu memory gb: fail" in report
    assert "| Atlas Supply | Meets requirements | Not quoted |" in report


def test_unconfirmed_policy_waits_for_the_user(prepared, tmp_path):
    case = _case(mode="MANUAL")
    case["policy"]["confirmed"] = False
    host, packet, final, report = _case_run(prepared, tmp_path, case)
    assert packet["status"] == "WAITING_FOR_USER" and packet["quote_outcomes"] == [] and not host.approvals
    assert final["human_review"]["summary"] == "Confirm the review policy" and "None" not in report


@pytest.mark.parametrize("answer, status", [("revise", "CHANGES_REQUESTED"), ("reject", "REJECTED")])
def test_a_refusal_closes_the_gate(prepared, tmp_path, answer, status):
    host, packet, *_ = _case_run(prepared, tmp_path, _case(), answer=answer)
    assert packet["review_status"] == packet["review_outcomes"]["owner"]["status"] == status
    assert len(host.approvals) == 1 and packet["review_outcomes"]["finance"]["status"] == "NOT_REQUESTED"


def test_manual_cases_leave_other_roles_outside_chat(prepared, tmp_path):
    host, packet, *_ = _case_run(prepared, tmp_path, _case(mode="MANUAL"))
    assert [r["metadata"]["summary"] for r in host.approvals.values()] == ["Review purchase fit"]
    assert packet["review_status"] == "EXTERNAL_REVIEW_REQUIRED"
    assert {a["reviewer"] for a in packet["pending_actions"]} == {"finance", "legal", "security"}


def test_supplier_names_cannot_add_report_structure(prepared, tmp_path):
    case = _case()
    case["suppliers"][1]["name"] = "Long | name\n## Injected section<script>"
    *_, report = _case_run(prepared, tmp_path, case)
    assert "Long \\| name ## Injected section&lt;script&gt;" in report
    assert "\n## Injected section" not in report and "<script>" not in report


# Market and quote comparisons.

def test_supplier_quotes_become_a_decision(example):
    final, files, host, _ = example("supplier_quotes")
    support, report = final["decision_support"], files["procurement_manager_report.md"]
    lead, runner_up, small, late = support["options"]
    assert final["recommended_action"] == "consider" and final["preferred_candidate"] == lead["candidate_id"]
    assert (lead["supplier"], lead["upfront_cost"], lead["not_quoted"]) == ("Maple Devices", 15108.75, ["shipping"])
    assert (runner_up["supplier"], runner_up["upfront_cost"]) == ("Harbor Office Supply", 17021.25)
    assert len(small["not_met"]) == 3 and late["not_met"] == ["delivery by 2027-01-15"]
    assert support["decide_by"]["date"] == "2026-12-11"
    # No quote mentions the keyboard, so the report must not claim that it is covered.
    assert lead["not_stated"] == ["spill-resistant keyboard"]
    assert "that meet the requirements I could check" in support["headline"]
    assert "does not confirm this must-have: spill-resistant keyboard" in report
    assert "It stays cheapest unless that adds more than USD 1,912.50." in report
    assert "| larkspur_quote.txt | 1 option |" in report and "| quotes.csv | 3 options |" in report
    assert "**Needed by:** 2027-01-15" in report and "spill-resistant keyboard" in report
    assert report.index("## Decision brief") < report.index("## Ask the suppliers") < report.index("## Your next decision")
    drafts = files["supplier_questions.md"]
    assert drafts.count("Hello ") == 4 and "What is the total delivery cost?" in drafts
    # A draft goes to one supplier, so it never carries the budget or a competing price.
    assert "18,000" not in drafts and not any(p in drafts for p in ("15,108", "17,021", "12,877", "17,786"))
    rows = list(csv.DictReader(files["quote_comparison.csv"].splitlines()))
    assert [r["Supplier"] for r in rows] == ["Maple Devices", "Harbor Office Supply", "Quarry Direct", "Larkspur Systems"]
    assert rows[0]["Source"] == "quotes.csv, row 3"
    # Quote wording stays out of every prompt; only structured figures are shared.
    assert not any("Payment terms" in prompt or "QUOTE 2026-1187" in prompt for prompt in host.calls)


def test_pdf_quotes_in_the_suppliers_own_layout_are_compared(prepared, tmp_path):
    # Text as the document skill extracts it: one PDF loses its columns and joins "fi".
    harbor = ("Harbor Computers\n\nQuotation HC-2207\n\nValid until: January 22, 2099\n\nDescription\n\nQty Unit price\n\n"
              "Amount\n\nTravelBook 14, 16 GB RAM, 512 GB SSD\n\n12\n\n$1,190.00 $14,280.00\n\nSubtotal\n\nShipping\n\n"
              "Sales tax\n\nTotal\n\n$14,280.00\n\n$120.00\n\n$1,071.00\n\n$15,471.00\n\nDelivery: 10 business days.\n")
    summit = ("Summit IT\nQuote S-19\n| Model | RAM | Storage | Unit price | Shipping | Warranty |\n| --- | --- | --- | --- | --- | --- |\n"
              "| SlimNote A | 8 GB | 256 GB | $890.00 | $95.00 | 1 year |\n| SlimNote B | 16 GB | 512 GB | $1,240.00 | $95.00 | 2 years |\n")
    unproven = harbor.replace("Harbor Computers", "Quill O\ufb03ce").replace("$15,471.00", "$15,971.00")
    final, files, *_ = _market(prepared, tmp_path, {"harbor.pdf": harbor, "summit.pdf": summit, "quill.pdf": unproven},
                               item_description="12 laptops with at least 16 GB RAM and 512 GB storage, under $18,000")
    options = {o["option"]: o for o in final["decision_support"]["options"]}
    assert {n: o["upfront_cost"] for n, o in options.items()} == {
        "SlimNote B (Summit IT)": 14975.0, "TravelBook 14, 16 GB RAM, 512 GB SSD (Harbor Computers)": 15471.0,
        "SlimNote A (Summit IT)": 10775.0}
    assert sorted(options["SlimNote A (Summit IT)"]["not_met"]) == ["at least 16 GB RAM", "at least 512 GB storage"]
    assert "| quill.pdf | Not compared |" in files["procurement_manager_report.md"]


def test_a_photographed_quote_is_compared_from_its_recognized_text(prepared, tmp_path):
    # The runtime's text-recognition model returns tables as HTML.
    photo = ("# Harbor Computers\n\n## Quotation HC-2207\n\nValid until: January 22, 2099\n\n<table>\n  <thead>\n    <tr>\n"
             "      <th>Description</th>\n      <th>Qty</th>\n      <th>Unit price</th>\n      <th>Amount</th>\n    </tr>\n  </thead>\n"
             "  <tbody>\n    <tr>\n      <td>TravelBook 14, 16 GB RAM</td>\n      <td>12</td>\n      <td>$1,190.00</td>\n"
             "      <td>$14,280.00</td>\n    </tr>\n    <tr>\n      <td colspan=\"3\">Shipping</td>\n      <td>$120.00</td>\n    </tr>\n"
             "    <tr>\n      <td colspan=\"3\">Sales tax</td>\n      <td>$1,071.00</td>\n    </tr>\n    <tr>\n"
             "      <td colspan=\"3\">Total</td>\n      <td>$15,471.00</td>\n    </tr>\n  </tbody>\n</table>\n")
    final, files, *_ = _market(prepared, tmp_path, {"harbor.png": photo}, item_description="12 laptops with at least 16 GB RAM")
    option, = final["decision_support"]["options"]
    assert (option["supplier"], option["upfront_cost"], option["status"]) == ("Harbor Computers", 15471.0, "Met")
    assert "| harbor.png | 1 option |" in files["procurement_manager_report.md"]


def test_the_page_offers_the_questions_as_copies(example):
    *_, store = example("supplier_quotes")
    page = (store.run_dir / "web/index.html").read_text()
    assert "Copy questions for Maple Devices" in page and "Decide by" in page and "Partial" in page


def test_one_sentence_sets_quantity_budget_and_deadline(prepared, tmp_path):
    final, files, _ = _market(prepared, tmp_path, {
        "quotes.csv": "Supplier,Item,Unit price,RAM (GB),Shipping,Tax,Valid until\n"
                      "One,Book A,$1000,16,$0,$0,2099-01-01\nTwo,Book B,$900,8,$0,$0,2099-01-01\n"},
        item_description="10 laptops with at least 16 GB RAM, under $12,000 in total, delivered by January 31, 2099")
    support = final["decision_support"]
    assert [(o["supplier"], o["upfront_cost"], o["status"]) for o in support["options"]] == [
        ("One", 10000.0, "Met"), ("Two", 9000.0, "Unmet")]
    read = {r["label"]: r["value"] for r in support["request_as_read"]}
    assert read["Quantity"] == "10" and read["Needed by"] == "2099-01-31" and "12,000.00" in read["All-in budget"]


def test_missing_and_unreadable_prices_are_never_guessed(prepared, tmp_path):
    final, files, _ = _market(prepared, tmp_path, {
        "quotes.csv": "Supplier,Item,Unit price\nOne,Desk,call us\n",
        "letter.txt": "We would be glad to help with desks. Please phone our office."}, item_description="Two desks")
    [option] = final["decision_support"]["options"]
    assert final["recommended_action"] == "wait" and final["preferred_candidate"] is None
    assert option["price"] is None and "Not quoted" in files["procurement_manager_report.md"]
    assert "What is your price" in files["supplier_questions.md"]


def test_no_options_is_insufficient_evidence(prepared, tmp_path):
    final, files, _ = _market(prepared, tmp_path, {"note.txt": "Nothing yet."}, item_description="Two desks")
    assert final["recommended_action"] == "insufficient_evidence" and final["decision_support"]["options"] == []
    assert "No option with a price was found." in files["procurement_manager_report.md"]


def test_supplier_text_cannot_run_in_a_spreadsheet_or_the_report(prepared, tmp_path):
    final, files, _ = _market(prepared, tmp_path, {
        "quotes.csv": 'Supplier,Item,Total\n"=HYPERLINK(""https://x.example"")",Desk <script>| x,$100\n'}, item_description="A desk")
    [row] = csv.DictReader(files["quote_comparison.csv"].splitlines())
    assert not any(value.startswith("=") for value in row.values())
    assert "<script>" not in files["procurement_manager_report.md"]


def test_defaults_add_no_requirements_or_costs(prepared, tmp_path):
    config = _resolved_config()["inputs"]["payload"]
    assert config["constraints"] == {} and config["priorities"] == [] and config["analysis"] == {"horizon_years": 3}
    final, *_ = _market(prepared, tmp_path, {"quotes.csv": "Supplier,Item,Total\nOne,Desk,$100\n"}, item_description="A desk")
    [option] = final["candidate_comparisons"]
    assert option["tco"]["risk_adjusted_npv_tco"] == option["tco"]["landed_acquisition_cost"] == 100.0
    assert option["requirement_results"] == [] or all(r["result"] == "met" for r in option["requirement_results"])


def test_sample_economics_are_unchanged(example):
    final, files, *_ = example("sample_inputs")
    assert {c["candidate_id"]: [c["tco"][k] for k in ("landed_acquisition_cost", "financial_npv_tco", "risk_adjusted_npv_tco", "equivalent_annual_cost")]
            for c in final["candidate_comparisons"]} == {
        "microcenter-powerspec-g913": [4501.23, 5019.07, 7956.96, 3087.57],
        "dell-alienware-aurora-act1250": [5320.61, 5837.25, 8775.14, 3405.05],
        "bh-cyberpowerpc-slc10360cpgv9": [6733.74, 7293.29, 10231.18, 3970.04]}
    assert final["preferred_candidate"] == "microcenter-powerspec-g913"
    assert final["procurement_summary"]["budget_status"] == "within_budget"
    assert {"inputs.json", "events.jsonl", "result.json"} <= set(final["source_refs"])
    required = json.loads((ROOT / "contracts.json").read_text())["outputs"]["primary"]["required_fields"]
    assert set(required) <= set(final)
    assert "| Scenario |" in files["procurement_manager_report.md"]


def test_default_sample_waits_for_prices(example):
    final, files, *_ = example("edge_ai_workstation")
    assert final["recommended_action"] == "wait" and len(final["candidate_comparisons"]) == 3
    assert all(o["price"] is None and o["status"] == "Needs evidence" for o in final["decision_support"]["options"])
    assert "USD 0.00 |" not in files["procurement_manager_report.md"].split("## Cost details")[0]


def test_finance_and_lease_terms_are_modeled_when_supplied(prepared, tmp_path):
    offer = {"candidate_id": "offer", "vendor": "Supplier", "source_type": "written_supplier_quote",
             "source_url": "https://supplier.example/quote", "observed_at": "2026-08-28", "quote_subtotal": 100000,
             "available_for_purchase": True, "warranty_years": 3, "acquisition_methods": [
                 {"method": "finance", "annual_percentage_rate": 0.06, "term_months": 60, "down_payment": 10000, "fees": 1000},
                 {"method": "lease", "monthly_payment": 2000, "term_months": 60, "down_payment": 0, "fees": 500, "buyout_cost": 10000}]}
    final, files, _ = _market(prepared, tmp_path, {"terms.json": json.dumps(
        {"analysis": {"horizon_years": 5, "discount_rate": 0.08}, "candidates": [offer]})},
        item_description="A machine", budget=125000)
    methods = {m["method"]: m for m in final["candidate_comparisons"][0]["acquisition_method_analysis"]}
    numbers = ("monthly_payment", "nominal_cash_outflow", "present_value_cost", "incremental_present_value_vs_cash")
    assert [methods["finance"][k] for k in numbers] == [1739.95, 115397.13, 96811.71, -3188.29]
    assert [methods["lease"][k] for k in numbers[1:]] == [130500.0, 105848.97, 5848.97]
    assert "| Way to pay |" in files["procurement_manager_report.md"]


# The model explains; it never decides.

def test_every_prompt_is_complete_and_says_what_to_return(example):
    _, _, host, _ = example("sample_inputs")
    prompts = [json.loads(prompt) for prompt in host.calls]
    assert len(prompts) == 5 and all(prompt["output_contract"] for prompt in prompts[1:])
    assert not any("context_truncated" in prompt for prompt in prompts)


def _answers(**by_field):
    """A model that fills one field of whichever phase asks for it."""
    def model(_system, prompt):
        contract = json.loads(prompt).get("analysis_context", json.loads(prompt)).get("output_contract", {})
        return {k: v for k, v in by_field.items() if k in contract}
    return model


def test_model_wording_reaches_the_report_without_changing_the_result(prepared, tmp_path):
    final, files, host = _market(prepared, tmp_path, "sample_inputs", model=_answers(
        decision_rationale="The pick passes each check and keeps the most room in the budget."))
    assert len(host.calls) == final["llm_generation"]["calls_made"] == 5
    assert final["llm_generation"]["status"] == "completed" and max(map(len, host.calls)) <= 30000
    assert "## Analyst notes" in files["procurement_manager_report.md"]
    assert "keeps the most room in the budget" in files["procurement_manager_report.md"]
    assert final["candidate_comparisons"][0]["tco"]["landed_acquisition_cost"] == 4501.23


def test_notes_name_options_and_never_show_internal_fields(prepared, tmp_path):
    answer = _answers(decision_rationale="maple-devices-worklite-14 leaves room to add shipping.",
                      risk_interpretation="One option fails min_storage_tb.",
                      negotiation_points=["Ask maple-devices-worklite-14 for faster delivery.", "Check authoritative_metrics."])
    # Only the report writer answers; the earlier phases keep their calculated wording.
    final, files, _ = _market(prepared, tmp_path, "supplier_quotes",
                              model=lambda system, prompt: answer(system, prompt) if "decision_rationale" in prompt else {"__fallback__": True})
    notes, report = final["analyst_notes"], files["procurement_manager_report.md"]
    assert notes["decision_rationale"] == "WorkLite 14 (Maple Devices) leaves room to add shipping."
    assert notes["negotiation_points"] == ["Ask WorkLite 14 (Maple Devices) for faster delivery."]
    assert "risk_interpretation" not in notes and "min_storage_tb" not in report and "maple-devices" not in report
    # Only the supplier that left a cost out is asked for it.
    assert "Get the shipping for WorkLite 14 (Maple Devices), which the supplier has not quoted." in report


def test_invented_claims_are_dropped_and_reported(prepared, tmp_path):
    final, files, _ = _market(prepared, tmp_path, "sample_inputs", model=_answers(
        summary="The hidden cost is $999999.", executive_summary="Approve an invented $999999 budget.",
        why_not_alternatives=[{"candidate_id": "invented-candidate", "explanation": "Unsupported."}],
        source_refs=["https://invented.example/source"]))
    text = json.dumps(final)
    assert not any(x in text for x in ("999999", "invented-candidate", "invented.example"))
    assert final["llm_generation"]["status"] == "completed_with_fallback"
    assert final["preferred_candidate"] == "microcenter-powerspec-g913"
    assert "LLM fallback warning" in files["procurement_manager_report.md"]


def test_a_failed_model_still_gives_the_full_decision(prepared, tmp_path):
    def model(*_):
        raise ValueError("model endpoint timed out")
    final, files, host = _market(prepared, tmp_path, "supplier_quotes", model=model)
    assert len(host.calls) == 5 and final["llm_generation"]["status"] == "completed_with_fallback"
    report = files["procurement_manager_report.md"]
    assert "LLM fallback warning" in report and "## Analyst notes" not in report
    assert final["decision_support"]["options"][0]["supplier"] == "Maple Devices"


def test_saved_rules_reach_later_narratives_but_not_research_planning(prepared, tmp_path):
    rule = "Explain warranty differences first."
    _, _, host = _market(prepared, tmp_path, "supplier_quotes", supervisor_instructions=[{"id": "r1", "kind": "work_rule", "text": rule}])
    assert [rule in prompt for prompt in host.calls] == [False, True, True, True, True]


def test_private_links_never_become_research_leads(prepared, tmp_path):
    final, *_ = _market(prepared, tmp_path, {"purchase_request.txt": (
        "What I want to buy: A reliable used hybrid SUV.\nBudget: $30,000\nResearch:\n"
        "- https://example.com/cars?zip=02110#offers\n- http://127.0.0.1/private\n- https://example.com/private?token=secret\n")})
    text = json.dumps(final)
    assert "https://example.com/cars?zip=02110" in text
    assert "127.0.0.1" not in json.dumps(final["request_source"]) and "token=secret" not in json.dumps(final["request_source"])


# Package contracts.

def test_report_is_saved_for_later_questions(example):
    *_, store = example("supplier_quotes")
    run = hashlib.sha256(b"run-1").hexdigest()
    source = store.run_dir / "context_sources/outputs" / run / "procurement_manager_report.md"
    found = [source] if source.is_file() else list(store.run_dir.parent.rglob(f"outputs/{run}/procurement_manager_report.md"))
    assert found and found[0].read_text() == (store.run_dir / "procurement_manager_report.md").read_text()


def test_every_declared_file_is_written(example):
    *_, store = example("supplier_quotes")
    declared = {a["path"] for a in json.loads((ROOT / "contracts.json").read_text())["outputs"]["artifacts"]}
    assert {"supplier_questions.md", "quote_comparison.csv"} <= declared
    missing = {p for p in declared if not (store.run_dir / p.split("#")[0]).is_file()}
    # The host writes the run records; every other declared file comes from this worker.
    host_records = {"run.json", "config.json", "inputs.json", "result.json", "result.json#/benchmark",
                    "events.jsonl", "human.jsonl", "logs.jsonl", "resources.jsonl"}
    assert missing <= host_records


def test_setup_asks_for_one_thing_and_samples_are_labelled():
    guide = json.loads((ROOT / "extensions/ui.json").read_text())["setup_guide"]
    assert [f["path"] for f in guide["fields"] if f.get("required")] == ["inputs.payload.item_description"]
    inputs = json.loads((ROOT / "contracts.json").read_text())["inputs"]
    steps = json.loads((ROOT / "workflow.json").read_text())["steps"]
    passed = steps[0]["run"]["with"]["fields"]
    assert set(passed) == set(inputs)  # Undeclared fields never reach the worker.
    for name in (f["path"].rsplit(".", 1)[-1] for f in guide["fields"]):
        assert name in inputs and name in passed, name
    assert guide["sample"]["values"]["inputs.payload.input_folder"] == "@/examples/procurement_case"
    assert "Simulation" in guide["sample"]["title"]
    product = json.loads((ROOT / "extensions/product.json").read_text())
    assert product["capabilities"] == ["conversation_result_text:procurement_manager_report.md"]
    profile = json.loads((ROOT / "payloads/prompts/conversation.json").read_text())
    assert all(len(text) <= 1000 for text in profile["stages"].values())
    assert "Fictional" in (ROOT / "examples/supplier_quotes/README.md").read_text()


def test_research_samples_are_real_and_dated():
    for folder, name in [("sample_inputs", "observed_ai_systems"), ("edge_ai_workstation", "observed_workstations")]:
        observations = json.loads((ROOT / "examples" / folder / f"{name}.json").read_text())
        assert len(observations["candidates"]) == 3 and observations["analysis"]["discount_rate"] == 0.08
        assert all(c["source_url"].startswith("https://") and c["source_type"] != "fictional_quote" for c in observations["candidates"])
