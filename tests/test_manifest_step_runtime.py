"""Compiled steps run as one workflow on the bundled samples, and never write to the blueprint.

The shared fixture runs Python handlers and Wasm components. Core's scheduling,
durable joins, retries and child workflows have their own tests.
"""

from __future__ import annotations

from pathlib import Path

import pytest
from block_workflow_fixture import run_sample
from mn_sdk.common.committed_artifacts import CommittedJsonStore

ROOT = Path(__file__).resolve().parents[1]
OFFLINE = {
    "llm": {"mode": "fake", "require_live": False},
    "knowledge_rag": {"enabled": False, "required": False},
    "internet_research": {"enabled": False},
}


def _source_files(blueprint: Path) -> dict[Path, int]:
    return {
        path.relative_to(blueprint): path.stat().st_mtime_ns
        for path in blueprint.rglob("*")
        if path.is_file() and "__pycache__" not in path.parts
    }


@pytest.mark.parametrize(
    ("blueprint_id", "input_name", "sample", "config"),
    [
        ("vc_assistant_docker", "document_folder", "aurora_ai", {
            "source_context": {"enabled": False},
            "text_memory": {"enabled": False},
            "agentic_research": {"enabled": False},
        }),
        ("procurement_manager", "input_folder", "", {"execution": {"quick_test": True}}),
    ],
)
def test_compiled_steps_run_as_one_workflow(
    blueprint_id, input_name, sample, config, tmp_path, workflow_budget_owner, vc_entity_queue
):
    blueprint = ROOT / blueprint_id
    before = _source_files(blueprint)

    result = run_sample(
        blueprint_id,
        inputs={input_name: str(blueprint / "examples/sample_inputs" / sample)},
        config={**OFFLINE, **config},
        runs_root=tmp_path,
        run_id="sample",
    )

    assert result["status"].startswith("completed")
    assert result["final_artifact"]
    # Each step hands the next one a reference to JSON that was saved for this run.
    store = CommittedJsonStore(tmp_path / "sample")
    for outputs in result["upstream_outputs"].values():
        for value in outputs.values():
            if isinstance(value, dict) and value.get("version") == "mn.committed_json/v1":
                assert store.read(value) is not None
    assert _source_files(blueprint) == before
