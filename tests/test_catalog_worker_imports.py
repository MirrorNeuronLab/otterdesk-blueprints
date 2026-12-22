"""A worker may import only the first-party packages its blueprint declares."""

import ast
import json
from pathlib import Path

import pytest

from mn_sdk._module_aliases import LEGACY_PACKAGES


ROOT = Path(__file__).resolve().parents[1]
PACKAGES = sorted(path.parent for path in ROOT.glob("*/dependencies.json"))
SDK = {"mn_sdk", *LEGACY_PACKAGES}


def imported_packages(source):
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Import):
            yield from (alias.name.partition(".")[0] for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and not node.level:
            yield node.module.partition(".")[0]


@pytest.mark.parametrize("package", PACKAGES, ids=lambda path: path.name)
def test_worker_imports_are_declared(package):
    dependencies = json.loads((package / "dependencies.json").read_text(encoding="utf-8"))
    skills = {
        "mn_" + skill["name"].removeprefix("mirrorneuron-").replace("-", "_")
        for skill in dependencies.get("skills", [])
        if skill["type"] in {"pip", "microservice"}
    }
    undeclared = {
        f"{path.relative_to(package)}: {name}"
        for path in sorted((package / "payloads").rglob("*.py"))
        if "tests" not in path.parts
        for name in imported_packages(path.read_text(encoding="utf-8"))
        if name.startswith("mn_") and name not in SDK | skills
    }
    assert not undeclared
