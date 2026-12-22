"""Stock blocks used by the catalog are valid, locked and wired to real functions."""

import importlib
import json
from pathlib import Path

import pytest
from mn_sdk.blocks import validate_instance
from mn_sdk.blueprints import compile_blueprint, read_blueprint
from mn_sdk.blueprints.block_lock import block_revision

ROOT = Path(__file__).resolve().parents[1]


def _declares_blocks(root):
    packages = json.loads((root / "dependencies.json").read_text())["packages"]
    return any("blueprint-blocks" in package.get("extras", []) for package in packages)


PACKAGES = sorted(path.parent.name for path in ROOT.glob("*/manifest.json") if _declares_blocks(path.parent))


@pytest.mark.parametrize("blueprint_id", PACKAGES)
def test_stock_blocks_are_valid_locked_and_have_callable_hooks(blueprint_id, monkeypatch):
    root = ROOT / blueprint_id
    monkeypatch.syspath_prepend(str(root / "payloads"))
    package = read_blueprint(root)
    compiled = compile_blueprint(package).manifest

    instances = []
    if lock := compiled["metadata"].get("mn_blocks_lock"):
        assert lock["revision"] == block_revision(
            lock["source_revision"], lock["components"], lock["steps"],
            services=lock.get("services"), operations=lock.get("operations"), events=lock.get("events"),
        )
        for collection in ("steps", "services", "operations", "events"):
            instances.extend(lock.get(collection, {}).values())
    for node in compiled["agents"]["nodes"]:
        binding = node.get("config", {}).get("environment", {})
        if not str(binding.get("MN_WORKFLOW_STEP_HANDLER", "")).startswith("mn_sdk.integrations.block_"):
            continue
        parameters = json.loads(binding["MN_WORKFLOW_STEP_WITH_JSON"])
        if "instance" in parameters:
            assert parameters["revision"] == f"{blueprint_id}@{package.manifest['version']}"
            instances.append(parameters["instance"])

    assert instances, "A package that declares blueprint-blocks must use a stock block"
    for instance in instances:
        for reference in validate_instance(instance).hooks.values():
            module, function = reference.split(":")
            assert callable(getattr(importlib.import_module(module), function))
