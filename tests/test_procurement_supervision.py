"""Human questions follow evidence readiness, without granting execution authority."""
from __future__ import annotations

import copy
import importlib
import json
from pathlib import Path

import pytest
from mn_blueprint_blocks.context import BlockContext
from mn_sdk.blueprint_support import read_human_events, record_human_response
from mn_sdk.blueprint import approvals
from mn_sdk.blueprints import read_blueprint, resolve_config
from mn_sdk_common.committed_artifacts import CommittedJsonStore
from procurement_review_support import procurement_chat

ROOT = Path(__file__).resolve().parents[1] / "procurement_manager"


@pytest.fixture
def procurement(monkeypatch):
    monkeypatch.syspath_prepend(str(ROOT / "payloads"))
    return {name: importlib.import_module("domain." + name)
            for name in ("procurement_decision", "case_packet", "case_review", "supervision", "reporting")}


def sample():
    return json.loads((ROOT / "examples/procurement_case/procurement_case.json").read_text())


def context(tmp_path):
    return BlockContext(store=CommittedJsonStore(tmp_path / "run"), invocation_id="handoff",
                        revision="supervision-test", run_id="run", config=resolve_config(read_blueprint(ROOT)).data)


def case_inputs(block, packet):
    reference = block.store.commit("workflow_state/procurement_case_packet.json", packet, kind="procurement_case_packet")
    return {"case_assessment": {"status": packet["status"], "case_packet": reference.to_dict(),
                                "decision_digest": packet["decision_digest"]}}


def test_sample_explains_the_decision_before_technical_packet_details(procurement):
    packet = procurement["procurement_decision"].evaluate_case(sample())
    before = copy.deepcopy(packet)
    report = procurement["case_packet"].render_case_packet(packet)
    assert report.index("## Decision brief") < report.index("## Your next decision") < report.index("## Packet details")
    assert "Cedar Compute has the lowest known cost" in report
    assert "USD 34,800.00" in report and "USD 40,500.00" in report and "USD 5,700.00 lower known cost" in report
    assert "USD 300.00 more cash at order" in report
    assert "not complete total cost of ownership" in report
    assert "No quote by the recorded deadline; no price or rejection is inferred" in report
    assert "Simulation" in report and "Respond in Chat to continue the current run." in report
    assert "Status at publication" in report
    assert packet == before


def test_equal_known_cost_is_presented_as_a_tie(procurement):
    case = sample()
    case["suppliers"][0]["quote"]["required_support"] = {"included": True}
    case["suppliers"][1]["quote"]["unit_price"] = "5740.00"
    packet = procurement["procurement_decision"].evaluate_case(case)
    report = procurement["case_packet"].render_case_packet(packet)
    assert "The same known cost as" in report
    assert "0.00 lower known cost" not in report


def test_incomplete_quotes_explain_the_specific_blocker_and_ask_for_evidence(procurement):
    case = sample()
    case["suppliers"][0]["quote"]["shipping"] = None
    case["suppliers"][1]["quote"]["specifications"]["gpu_memory_gb"] = 16
    packet = procurement["procurement_decision"].evaluate_case(case)
    review = procurement["supervision"].build_human_review({"procurement_case": packet})
    report = procurement["case_packet"].render_case_packet(packet)
    assert review["interaction_kind"] == "missing_information" and review["options"] == []
    assert "Not quoted: shipping" in report and "gpu memory gb: fail" in report
    assert "No supplier is ready" in report and "No reviews were requested" in report
    assert "| Atlas Supply | Meets requirements | Not quoted |" in report


def test_policy_block_preserves_case_identity_and_does_not_offer_approval(procurement):
    case = sample()
    case.update(mode="MANUAL")
    case["policy"]["confirmed"] = False
    packet = procurement["procurement_decision"].evaluate_case(case)
    review = procurement["supervision"].build_human_review({"procurement_case": packet})
    assert packet["case_id"] == case["case_id"] and packet["revision"] == case["revision"]
    assert packet["quote_outcomes"] == [] and packet["review_status"] == "NOT_REQUESTED"
    assert review["summary"] == "Confirm the review policy"
    assert review["options"] == [] and review["blocking"] is False
    assert "reply alone does not confirm" in review["next_step"]
    assert "None" not in procurement["case_packet"].render_case_packet(packet)


def test_outstanding_quotes_get_a_followup_question_instead_of_a_purchase_approval(procurement):
    case = sample()
    case["clock"] = case["started_at"]
    packet = procurement["procurement_decision"].evaluate_case(case)
    review = procurement["supervision"].build_human_review({"procurement_case": packet})
    assert "outstanding quote" in review["prompt"]
    assert "not watching for supplier replies" in review["why_now"]
    assert not any(option["label"] == "Approve" for option in review["options"])


def test_each_required_review_explains_its_scope_and_keeps_exact_binding(procurement, tmp_path, procurement_chat):
    packet = procurement["procurement_decision"].evaluate_case(sample())
    block = context(tmp_path)
    review = procurement["case_review"]
    inputs = case_inputs(block, packet)
    summary = review.review_procurement_case(block, inputs)
    records = list(procurement_chat.records.values())
    requests = {record["metadata"]["reviewer"]: record["metadata"] for record in records}
    assert list(requests) == ["owner", "finance", "legal", "security"]
    assert "cash due at order" in requests["finance"]["message"]
    assert "commercial terms" in requests["legal"]["message"]
    assert "sensitive data" in requests["security"]["message"]
    assert "mandatory requirements" in requests["owner"]["message"]
    for record, request in zip(records, requests.values(), strict=True):
        assert request["decision_digest"] == packet["decision_digest"]
        assert record["presentation"]["title"].startswith("Simulation")
        assert "USD 34800.00" in record["presentation"]["text"]
        assert "Evidence:" in record["presentation"]["text"]
        assert request["interaction_kind"] == "approval" and request["blocking"] is True
        assert len(request["context"]) <= 6
        assert {option["action"] for option in request["options"]} == {"approve", "revise", "reject"}
    reviewed = review.reviewed_case_packet(block, summary)
    assert reviewed["review_status"] == "APPROVED" and reviewed["pending_actions"] == []
    assert reviewed["decision_digest"] == packet["decision_digest"]
    assert reviewed["order_status"] == "NOT_PREPARED"
    assert review.review_procurement_case(block, inputs) == summary
    assert len(procurement_chat.waits) == len(procurement_chat.applied) == 4


@pytest.mark.parametrize(("reply", "expected"), [
    ("reject", "REJECTED"), ("revise", "CHANGES_REQUESTED"),
    ("expired", "EXPIRED"), ("wait_timeout", "EXPIRED"), ("cancelled", "CANCELLED"),
])
def test_nonapproval_closes_the_gate_without_requesting_more_roles(
    procurement, tmp_path, procurement_chat, reply, expected
):
    packet = procurement["procurement_decision"].evaluate_case(sample())
    block = context(tmp_path)
    review = procurement["case_review"]
    procurement_chat.answers = ["approve", reply]
    summary = review.review_procurement_case(block, case_inputs(block, packet))
    reviewed = review.reviewed_case_packet(block, summary)
    assert len(procurement_chat.records) == 2
    assert reviewed["review_status"] == expected
    assert reviewed["review_outcomes"]["owner"]["status"] == "APPROVED"
    assert reviewed["review_outcomes"]["finance"]["status"] == expected
    assert reviewed["review_outcomes"]["legal"]["status"] == "NOT_REQUESTED"
    assert reviewed["pending_actions"] == []


def test_manual_review_keeps_external_roles_outside_chat(procurement, tmp_path, procurement_chat):
    case = sample()
    case["mode"] = "MANUAL"
    packet = procurement["procurement_decision"].evaluate_case(case)
    block = context(tmp_path)
    review = procurement["case_review"]
    summary = review.review_procurement_case(block, case_inputs(block, packet))
    reviewed = review.reviewed_case_packet(block, summary)
    assert [record["metadata"]["reviewer"] for record in procurement_chat.records.values()] == ["owner"]
    assert reviewed["review_status"] == "EXTERNAL_REVIEW_REQUIRED"
    assert reviewed["review_outcomes"]["owner"]["status"] == "APPROVED"
    assert {item["reviewer"] for item in reviewed["pending_actions"]} == {"finance", "legal", "security"}


def test_review_restart_recovers_answers_and_preserves_the_original_deadline(procurement, tmp_path, procurement_chat):
    packet = procurement["procurement_decision"].evaluate_case(sample())
    block = context(tmp_path)
    block.wall_time = lambda: 1000
    review = procurement["case_review"]
    inputs = case_inputs(block, packet)
    procurement_chat.answers = ["approve", approvals.InteractionError("store_unavailable")]
    with pytest.raises(approvals.InteractionError, match="store_unavailable"):
        review.review_procurement_case(block, inputs)
    assert len(procurement_chat.records) == 2 and len(procurement_chat.applied) == 1

    block.wall_time = lambda: 1100
    summary = review.review_procurement_case(block, inputs)
    assert review.reviewed_case_packet(block, summary)["review_status"] == "APPROVED"
    assert {record["expires_at"] for record in procurement_chat.records.values()} == {4600000}
    assert len(procurement_chat.applied) == 4


def test_review_rejects_a_response_to_another_request(procurement, tmp_path, procurement_chat, monkeypatch):
    packet = procurement["procurement_decision"].evaluate_case(sample())
    block = context(tmp_path)
    review = procurement["case_review"]
    monkeypatch.setattr(approvals, "await_human_decision", lambda *args, **kwargs: {
        "type": "human_input_received", "payload": {"request_id": "another-run", "decision": "approve", "approved": True},
    })
    with pytest.raises(ValueError, match="different request"):
        review.review_procurement_case(block, case_inputs(block, packet))
    assert not block.store.path(review.REVIEW_RECEIPT).exists()
    assert procurement_chat.applied == []


@pytest.mark.parametrize("summary, expected", [
    ({}, "Resolve the comparison blocker"),
    ({"preferred_vendor": "Supplier", "budget_status": "not_set"}, "Set the purchase budget"),
    ({"preferred_vendor": "Supplier", "budget_status": "within_budget"}, "Review the shortlist"),
])
def test_market_question_tracks_what_the_comparison_can_support(procurement, summary, expected):
    review = procurement["supervision"].build_human_review({"procurement_summary": summary})
    assert review["summary"] == expected
    assert review["blocking"] is False and "new run" in review["next_step"]
    assert all(option["label"] != "Approve" for option in review["options"])


def test_handoff_replay_never_reopens_a_recorded_question(procurement, tmp_path):
    block = context(tmp_path)
    review = procurement["supervision"].build_human_review({})
    artifact = {"human_review": review}
    ids = procurement["supervision"].emit_handoff_question(block, artifact)
    assert len(ids) == 1
    record_human_response("run", ids[0], {"decision": "respond", "notes": "The budget is still exploratory."}, runs_root=tmp_path)
    assert procurement["supervision"].emit_handoff_question(block, artifact) == []
    assert len(read_human_events("run", runs_root=tmp_path)) == 2


def test_market_report_leads_with_explained_costs_and_one_next_question(procurement):
    artifact = {"preferred_candidate": "candidate", "recommended_action": "consider", "confidence": "low", "currency": "EUR",
                "candidate_comparisons": [{"candidate_id": "candidate", "tco_methodology": {"horizon_years": 5}}],
                "procurement_summary": {"preferred_vendor": "Supplier", "budget_status": "not_set", "landed_acquisition_cost": 100,
                                        "financial_npv_tco": 150, "risk_adjusted_npv_tco": 200},
                "evidence_gaps": ["Written quote needed."]}
    report = procurement["reporting"].render_markdown(artifact)
    assert report.index("## Decision brief") < report.index("## Your next decision") < report.index("## Detailed cost and readiness")
    assert "today's money" in report and "Adds modeled disruption" in report
    assert "Comparison horizon: 5 years. Currency: EUR." in report
    assert "EUR 150.00" in report and "$150.00" not in report
    assert report.count("What is your maximum all-in purchase budget") == 1
    assert "Written quote needed." in report


def test_case_names_cannot_add_markdown_table_columns_or_sections(procurement):
    case = sample()
    case["suppliers"][1]["name"] = "Long | name\n## Injected section<script>"
    packet = procurement["procurement_decision"].evaluate_case(case)
    report = procurement["case_packet"].render_case_packet(packet)
    assert "Long \\| name ## Injected section&lt;script&gt;" in report
    assert "\n## Injected section" not in report and "<script>" not in report


def test_inline_report_and_optional_budget_use_existing_desktop_contract():
    product = json.loads((ROOT / "extensions/product.json").read_text())
    guide = json.loads((ROOT / "extensions/ui.json").read_text())["setup_guide"]
    contracts = json.loads((ROOT / "contracts.json").read_text())
    assert product["capabilities"] == ["conversation_result_text:procurement_manager_report.md"]
    assert any(item["path"] == "procurement_manager_report.md" for item in contracts["outputs"]["artifacts"])
    assert [field["path"] for field in guide["fields"] if field.get("required")] == ["inputs.payload.item_description"]
    profile = json.loads((ROOT / "payloads/prompts/conversation.json").read_text())
    assert all(len(guidance) <= 1000 for guidance in profile["stages"].values())
