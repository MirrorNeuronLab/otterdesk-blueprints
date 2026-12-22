"""Every required file or folder must be staged for the worker that reads it."""

import json
from pathlib import Path

import pytest


ROOT = Path(__file__).resolve().parents[1]
PACKAGES = sorted(path.parent for path in ROOT.glob("*/contracts.json"))


def document(package, name):
    return json.loads((package / name).read_text(encoding="utf-8"))


@pytest.mark.parametrize("package", PACKAGES, ids=lambda path: path.name)
def test_required_local_inputs_are_staged(package):
    required = {
        f"inputs.payload.{name}"
        for name, field in document(package, "contracts.json").get("inputs", {}).items()
        if field.get("type") == "local_path"
        and field.get("required") is True
        and not name.startswith("output")
    }
    declared = document(package, "config/default.json").get("local_inputs") or {}
    staged = {
        path
        for kind in ("files", "folders")
        for item in declared.get(kind, [])
        for path in (item["config_path"], *item.get("linked_config_paths", []))
    }
    assert required <= staged
