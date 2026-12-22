"""The authoritative published inventory must prepare the v2 CPU profile."""

import ast
import json
from importlib.metadata import requires, version
from pathlib import Path

import pytest
from packaging.specifiers import SpecifierSet
from packaging.requirements import Requirement
from mn_sdk.blueprints import (
    blueprint_definition,
    compile_blueprint,
    read_blueprint,
    resolve_config,
)
from mn_sdk.context_engine import blueprint_requires_context_engine

ROOT = Path(__file__).resolve().parents[1]
CATALOG = json.loads((ROOT / "index.json").read_text())
ACTIVE = {
    "software_architecture_advisor", "general_computer_use",
    "litigation_analyst", "litigation_analyst_wasm",
    "mac_security_investigator", "mac_security_investigator_wasm",
    "vc_assistant", "vc_assistant_docker", "vc_assistant_no_docker",
}
SOURCE_ACTIVE = {"drug_discovery_research_assistant", "general_computer_use", "ct_reader", "cctv_operator"}


@pytest.mark.parametrize("name", CATALOG)
def test_context_contract_and_effective_disabled_override(name):
    package = read_blueprint(ROOT / name)
    config = resolve_config(package).data
    definition = blueprint_definition(package)
    compiled = compile_blueprint(package).manifest
    assert (
        package.extension("mn.context")["text_memory"]["contract"]
        == "mn.context.text.v1"
    )
    assert "memory_layer" not in config and "memory_layer" not in definition["metadata"]
    assert config["text_memory"]["enabled"] == (name in ACTIVE)
    assert blueprint_requires_context_engine(compiled, config, env={}) == (
        name in ACTIVE | SOURCE_ACTIVE
    )
    disabled = resolve_config(package, {"text_memory": {"enabled": False}, "source_context": {"enabled": False}}).data
    assert not blueprint_requires_context_engine(compiled, disabled, env={})
    packages = package.document("dependencies")["packages"]
    if any(p["type"] == "pip" for p in packages):
        [sdk] = [p for p in packages if p["type"] == "pip"]
        assert sdk["name"] == "mn-sdk" and SpecifierSet(sdk["version"]).contains(version("mn-sdk"))
        assert ("context" in sdk["extras"]) == (name in ACTIVE | SOURCE_ACTIVE)
    else:  # A Wasm blueprint links the Membrane client as a pinned component.
        assert {p["type"] for p in packages} <= {"wit"}


def test_all_catalog_context_consumers_resolve_the_v2_sdk_and_wire_protocol():
    import mn_sdk
    from mn_sdk import context_pb2
    from mn_sdk.context_engine_readiness import PROTOCOL
    from mn_context_engine_sdk.proto import context_pb2 as engine

    # The SDK ships its Membrane client as a component; the extra adds only its host.
    assert (Path(mn_sdk.__file__).parent / "membrane/membrane-context.wasm").is_file()
    assert [Requirement(r).name for r in requires("mn-sdk")
            if Requirement(r).marker and Requirement(r).marker.evaluate({"extra": "context"})
            and not Requirement(r).marker.evaluate({"extra": ""})] == ["wasmtime"]
    assert context_pb2.DESCRIPTOR.package == PROTOCOL == "mirrorneuron.context.v2"
    assert context_pb2.DESCRIPTOR.serialized_pb == engine.DESCRIPTOR.serialized_pb
    assert set(context_pb2.DESCRIPTOR.services_by_name["ContextEngine"].methods_by_name) == {
        "TextMemory", "CompileEvidence", "CompilePrompt"
    }


@pytest.mark.parametrize("name", CATALOG)
def test_published_sources_have_no_retired_memory_imports_or_settings(name):
    root = ROOT / name
    retired = {"FileMemory", "WorkingMemory", "MemoryItem", "runtime_file_memory"}
    for path in (root / "payloads").rglob("*.py"):
        for node in ast.walk(ast.parse(path.read_text())):
            if isinstance(node, ast.ImportFrom):
                assert node.module != "mn_sdk.file_memory", path
                assert not retired.intersection(alias.name for alias in node.names), (
                    path
                )
    for path in [
        root / "config/default.json",
        root / "execution.json",
        root / "extensions/context.json",
    ]:
        text = path.read_text()
        for key in (
            "memory_layer",
            "working_memory_persist_to_redis",
            "use_model_compression",
        ):
            assert f'"{key}"' not in text, path
    for path in root.rglob("Dockerfile"):
        assert not any(
            symbol in path.read_text()
            for symbol in ("MemoryItem", "WorkingMemory", "FileMemory")
        ), path
