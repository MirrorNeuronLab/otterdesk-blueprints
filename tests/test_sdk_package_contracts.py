"""Catalog-wide checks for the shared SDK package installation contract."""

from __future__ import annotations

import ast
import copy
import hashlib
import importlib
import json
import os
from pathlib import Path
import shutil
import subprocess

import pytest

from mn_sdk.version_constraints import dependency_requirement
from mn_sdk.blueprints import blueprint_definition, compile_blueprint, read_blueprint, resolve_config
from mn_sdk.context_engine import blueprint_requires_context_engine
from mn_sdk.components.dependencies import component_requirements
from mn_sdk.components.catalog import CATALOG as SDK_COMPONENTS
from mn_sdk.components.installation import SDKInstallation
from mn_sdk.submission_preparation import (
    prepare_manifest_for_submission,
    stage_skill_dependency_payloads_for_manifest,
    stage_skill_runtime_support_payloads_for_manifest,
)
from workspace_paths import companion_workspace

ROOT = Path(__file__).resolve().parents[1]
BLUEPRINTS = json.loads((ROOT / "index.json").read_text())
VERIFIER_FAMILY = {"software_verifier_suite", "functional_verifier", "security_verifier", "compatibility_verifier", "reliability_verifier"}
SDK_DISTRIBUTIONS = {"mirrorneuron-python-sdk", *(spec.distribution for spec in SDK_COMPONENTS.values())}


def native_manifest(root, output=None):
    workspace = companion_workspace(ROOT)
    sdk = (
        os.getenv("MN_SDK_BIN")
        or shutil.which("mn-sdk")
        or workspace / "mn-sdk/rust/target/debug/mn-sdk"
    )
    command = ["compile", root] if output is None else ["prepare", root, output, "--skills", workspace / "mn-skills"]
    return json.loads(subprocess.check_output([sdk, *command], timeout=120))["manifest"]


@pytest.mark.parametrize("blueprint_id", BLUEPRINTS)
def test_catalog_dependencies_use_gar_packages_and_keep_domain_skills(blueprint_id):
    root = ROOT / blueprint_id
    dependencies = json.loads((root / "dependencies.json").read_text())
    assert not list((root / "payloads/wasm/skills").glob("*.wasm"))
    assert "packages" in dependencies
    assert dependencies["packages"]
    for group in ("packages", "skills"):
        for record in dependencies[group]:
            if record["type"] == "microservice":
                from mn_sdk_shared.dependencies.wit import microservice_pin
                assert group == "skills"
                pin = microservice_pin(record)
                if pin is None:
                    continue
                skill = companion_workspace(ROOT) / "mn-skills" / pin["name"]
                component = skill / "wasm/dist" / pin["version"] / (pin["sha256"] + ".wasm")
                assert hashlib.sha256(component.read_bytes()).hexdigest() == pin["sha256"]
                continue
            if record["type"] == "wit":
                from mn_sdk_shared.dependencies.wit import wit_record
                assert wit_record(record) == record
                if group == "packages":
                    assert record["source"] == "payload" and record["name"].startswith("mn_sdk_")
                    assert "skill" not in record["name"]
                    assert hashlib.sha256((root / "payloads" / record["path"]).read_bytes()).hexdigest() == record["sha256"]
                else:
                    assert record["source"] == "skill" and "path" not in record
                continue
            assert (record["name"] in SDK_DISTRIBUTIONS) == (group == "packages")
            if group == "skills" and record["type"] != "pip":
                assert (record["type"], record["source"]) in {
                    ("npm", "npmjs"),
                    ("agent_skill", "github"),
                }
                continue
            assert record["type"] == "pip" and record["source"] == "gar"
            assert record["version"]
            assert not {"path", "format"} & record.keys()
    compiled = native_manifest(root) if blueprint_id == "vc_assistant_wasm" else compile_blueprint(read_blueprint(root)).manifest
    pip_packages = [p for p in dependencies["packages"] if p["type"] == "pip"]
    assert compiled.get("packages", []) == pip_packages
    if pip_packages:
        assert component_requirements(compiled)
    else:
        pins = [*dependencies["skills"], *dependencies["packages"]]
        # Public agent skills and the npm/pip tools they drive sit beside the WIT pins.
        assert all(p["type"] in {"wit", "agent_skill", "npm"} and p in compiled["skill_dependencies"] for p in pins)
    if blueprint_id == "gtm_assistant":
        assert "mirrorneuron-email-delivery-skill" in {
            r["name"] for r in dependencies["skills"]
        }


@pytest.mark.parametrize("blueprint_id", BLUEPRINTS)
def test_payload_sdk_imports_resolve_and_have_no_package_bootstrap(blueprint_id):
    for path in (ROOT / blueprint_id / "payloads").rglob("*.py"):
        tree = ast.parse(path.read_text())
        for node in ast.walk(tree):
            if isinstance(node, ast.FunctionDef):
                assert node.name != "_bootstrap_runtime", path
            if isinstance(node, ast.ImportFrom) and node.module:
                if node.module.startswith(("mn_sdk.", "mn_sdk_", "mn_prototype_")):
                    module = importlib.import_module(node.module)
                    for symbol in node.names:
                        if symbol.name != "*":
                            assert hasattr(module, symbol.name), (
                                path,
                                node.module,
                                symbol.name,
                            )
                assert not node.module.startswith("mn_blueprint_support"), path


@pytest.mark.parametrize("local", [True, False], ids=["source", "binary"])
@pytest.mark.parametrize("blueprint_id", BLUEPRINTS)
def test_catalog_preparation_stages_the_correct_dependency_mode(
    blueprint_id, local, monkeypatch, tmp_path
):
    from mn_sdk import submission_preparation
    from mn_sdk.components import installation

    root = ROOT / blueprint_id
    if blueprint_id in VERIFIER_FAMILY | {"vc_assistant_wasm"}:
        bundle = tmp_path / "bundle"
        compiled = native_manifest(root, bundle)
        pins = compiled["skill_dependencies"]
        assert not compiled.get("packages") and all(p["type"] == "wit" for p in pins)
        workers = [n["config"] for n in compiled["agents"]["nodes"] if n.get("agent_type") == "executor"]
        assert workers and all(w["runner_module"] == "MirrorNeuron.Runner.Wasmtime" for w in workers)
        names = {p["name"] for p in pins}
        for worker in workers:
            assert set(worker.get("wit_skills", [])) <= names
            component = bundle / "payloads" / worker["wasm_component"]
            assert hashlib.sha256(component.read_bytes()).hexdigest() == component.stem
        if blueprint_id in VERIFIER_FAMILY:
            assert {p["name"] for p in pins if p["source"] == "skill"} == {
                "code_search_skill", "comparison_evidence_skill", "folder_files_skill",
                "static_code_analysis_skill", "verification_checks_skill", "web_report_skill",
            }
            payload_pins = [pin for pin in pins if pin["source"] == "payload"]
            motifs = json.loads((root / "dependencies.json").read_text()).get("motifs", [])
            motif_names = {row["uses"].replace("mn-motifs.", "mn_motifs_").replace("@", "_v") for row in motifs}
            assert {pin["name"] for pin in payload_pins} == {"mn_sdk_workflow_blocks"} | motif_names
            for pin in payload_pins:
                artifact = bundle / "payloads" / pin["path"]
                assert hashlib.sha256(artifact.read_bytes()).hexdigest() == pin["sha256"]
            assert set().union(*(set(w.get("wit_skills", [])) for w in workers)) == names
            assert len({w["wasm_component"] for w in workers}) == 2
        return
    sdk_root = Path(submission_preparation.__file__).resolve().parents[1]
    monkeypatch.setenv("MN_USE_LOCAL_SKILLS", "1" if local else "0")
    monkeypatch.setattr(
        installation,
        "sdk_installation",
        lambda: (
            SDKInstallation("local", source_root=sdk_root)
            if local
            else SDKInstallation("wheel")
        ),
    )
    monkeypatch.setattr(
        submission_preparation,
        "ensure_runtime_modules_for_manifest",
        lambda *args, **kwargs: {},
    )
    if json.loads((root / "workflow.json").read_text()).get("motifs"):
        # The native compiler expands the authored motifs and records their resolved configuration.
        bundle = tmp_path / "motif-bundle"
        declaration = native_manifest(root, bundle)
        resolved = json.loads((bundle / "payloads/runtime/manifest.json").read_text())["configuration"]
        root = bundle
    else:
        package = read_blueprint(root)
        declaration = blueprint_definition(package)
        resolved = resolve_config(package).data
    before = copy.deepcopy(declaration)
    needs_context = blueprint_requires_context_engine(before, resolved, env={})
    prepared = prepare_manifest_for_submission(root, declaration, config_overrides=resolved)
    assert declaration == before
    assert prepared.get("packages", []) == before.get("packages", [])
    payloads = {}
    stage_skill_runtime_support_payloads_for_manifest(
        prepared, payloads, bundle_dir=root
    )
    stage_skill_dependency_payloads_for_manifest(prepared, payloads, bundle_dir=root)
    requirements = "\n".join(
        value.decode()
        for key, value in payloads.items()
        if key.endswith("requirements.txt")
        and not key.endswith("local-requirements.txt")
    )
    local_requirements = "\n".join(
        value.decode()
        for key, value in payloads.items()
        if key.endswith("local-requirements.txt")
    )
    if blueprint_id in {"vc_assistant", "procurement_manager", "research_assistant", "litigation_analyst"}:
        retired = {"mirrorneuron-document-reading-skill", "mirrorneuron-llm-ocr-skill", "mirrorneuron-pdf-extract-skill"}
        assert all(name not in requirements for name in retired)
        assert not retired & {
            record["name"] for record in before["skill_dependencies"]
        }
        if local:
            assert "/tmp/mn-skill-runtime/local/docs_to_markdown_skill" in local_requirements
        else:
            assert "mirrorneuron-docs-to-markdown-skill>=1.3.58.dev0,<2" in requirements
    python_workers = [n for n in prepared.get('agents', {}).get('nodes', [])
                      if n.get('config', {}).get('runner_module') in {'MirrorNeuron.Runner.DockerWorker', 'MirrorNeuron.Runner.HostLocal'}]
    if not requirements:
        # Compose, host and OpenShell workers prepare dependencies outside the
        # ordinary Python Docker worker build context.
        assert python_workers and all(n['config']['runner_module'] == 'MirrorNeuron.Runner.HostLocal' for n in python_workers)
        if local:
            sources = prepared['metadata']['mn_local_skill_dependencies']['sources']
            assert any(r['package'] == 'mirrorneuron-python-sdk' for r in sources)
            assert all(any(r['package'] == component.distribution for r in sources)
                       for component in component_requirements(prepared))
            if needs_context:
                assert any(r['package'] == 'mirrorneuron-membrane-python-sdk'
                           and r['extras'] == '[grpc]' for r in sources)
        else:
            assert not prepared.get('metadata', {}).get('mn_local_skill_dependencies')
        return
    for component in component_requirements(prepared):
        if local:
            assert component.requirement not in requirements
            assert "/tmp/mn-skill-runtime/local/" + component.name in local_requirements
        else:
            assert component.requirement in requirements
    if not local:
        assert not local_requirements
    declared_sdk = next(row for row in before["packages"] if row["name"] == "mirrorneuron-python-sdk")
    extras = sorted(declared_sdk.get("extras", []))
    suffix = "[" + ",".join(extras) + "]" if extras else ""
    if not local:
        assert dependency_requirement(declared_sdk["name"] + suffix, declared_sdk["version"]) in requirements
    if needs_context:
        assert "context" in extras
        if local:
            assert '/mn-context-engine-python-sdk[grpc]' in local_requirements
            assert '/mn-python-sdk' + suffix in local_requirements
            assert any(key.endswith('/mn_context_engine_sdk/text_memory.py') for key in payloads)
            assert any(key.endswith('/mn_context_engine_sdk/proto/context_pb2.py')
                       and b'mirrorneuron.context.v2' in value for key, value in payloads.items())
    if blueprint_id == "software_architecture_advisor":
        if local:
            assert "graph_analysis_skill" in local_requirements
            assert "mirrorneuron-graph-analysis-skill==" not in requirements
        else:
            from packaging.requirements import Requirement
            declared_graph = Requirement(dependency_requirement('mirrorneuron-graph-analysis-skill',
                next(row['version'] for row in before['skill_dependencies']
                     if row['name'] == 'mirrorneuron-graph-analysis-skill')))
            graph = next(Requirement(line) for line in requirements.splitlines()
                         if line.startswith('mirrorneuron-graph-analysis-skill'))
            assert graph.name == declared_graph.name
            if graph.url:
                from urllib.parse import unquote, urlsplit
                from packaging.utils import parse_wheel_filename
                distribution, version, _, _ = parse_wheel_filename(
                    Path(unquote(urlsplit(graph.url).path)).name)
                assert distribution == graph.name
                assert declared_graph.specifier.contains(version)
            else:
                assert graph.specifier == declared_graph.specifier
            assert not any(
                "local-requirements.txt" in value.decode()
                for key, value in payloads.items()
                if key.endswith("Dockerfile")
            )


@pytest.mark.parametrize("blueprint_id", BLUEPRINTS + ["gtm_planner", "gtm_executor"])
def test_every_blueprint_opts_into_the_checked_authoring_boundary(blueprint_id):
    root = ROOT / blueprint_id
    if blueprint_id == "vc_assistant_wasm":
        assert json.loads((root / "manifest.json").read_bytes())["payload_api"] == "mn.blueprint.v1"
        assert native_manifest(root)
        return
    package = read_blueprint(root)
    assert package.manifest.get("payload_api") == "mn.blueprint.v1"
    assert compile_blueprint(package).manifest
