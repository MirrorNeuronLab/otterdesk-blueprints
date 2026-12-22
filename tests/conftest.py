from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import pytest

from workspace_paths import companion_workspace

WORKSPACE = companion_workspace(Path(__file__).resolve().parents[1])
SIBLING_SOURCES = (
    Path(__file__).resolve().parents[1],
    WORKSPACE / "mn-blueprints",
    WORKSPACE / "mn-sdk" / "python",
    WORKSPACE / "mn-skills" / "live_video_analysis_skill" / "src",

)

SIBLING_SOURCES = (*SIBLING_SOURCES,
    *sorted((WORKSPACE / "mn-skills").glob("*/src")),
    *sorted((WORKSPACE / "mn-agents").glob("*/src")),
    WORKSPACE.parent / "mn-graph-engine" / "python" / "src",
)

for source in SIBLING_SOURCES:
    if source.is_dir() and str(source) not in sys.path:
        sys.path.insert(0, str(source))



@pytest.fixture(autouse=True)
def isolated_payload_modules():
    # Blueprints deliberately use the same package names inside isolated worker
    # processes. Unit tests must provide the same isolation in this process.
    prefixes = ("domain", "agents", "steps", "runtime", "services")
    previous_path = list(sys.path)
    previous = {
        name: module
        for name, module in sys.modules.items()
        if any(name == prefix or name.startswith(prefix + ".") for prefix in prefixes)
    }
    for name in previous:
        sys.modules.pop(name, None)
    sys.path[:] = [entry for entry in sys.path if Path(entry).name not in {"payloads", "reference"}]
    yield
    for name in list(sys.modules):
        if any(name == prefix or name.startswith(prefix + ".") for prefix in prefixes):
            sys.modules.pop(name, None)
    sys.modules.update(previous)
    sys.path[:] = previous_path


@pytest.fixture
def workflow_budget_owner(monkeypatch, tmp_path):
    from vc_assistant_docker.native_test_support import WorkflowBudgetOwner
    owner = WorkflowBudgetOwner(tmp_path / "workflow-budgets.sqlite")
    monkeypatch.setattr("mn_sdk.integrations.run_budget._client_factory", lambda **_options: owner)
    return owner


def bind_motifs(monkeypatch, tmp_path, blueprint_id):
    """Bind a blueprint's pinned handler motifs the way worker preparation does."""
    catalog = Path(__file__).resolve().parents[1]
    motifs = Path(os.environ.get("MN_MOTIFS_ROOT") or WORKSPACE / "mn-motifs")
    published = {entry["uses"]: entry for entry in json.loads((motifs / "index.json").read_text())["motifs"]}
    bundle = tmp_path.resolve() / "motif-bundle"
    components = {}
    for pin in json.loads((catalog / blueprint_id / "dependencies.json").read_text())["motifs"]:
        entry = published[pin["uses"]]
        assert entry["sha256"] == pin["sha256"], f"{blueprint_id} pins an older {pin['uses']}"
        if entry["kind"] != "handler":
            continue
        components[pin["uses"]] = f"wasm/motifs/{pin['sha256']}.wasm"
        target = bundle / components[pin["uses"]]
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes((motifs / entry["path"]).read_bytes())
    monkeypatch.setenv("MN_BUNDLE_ROOT", str(bundle))
    monkeypatch.setenv("MN_MOTIF_COMPONENTS", json.dumps(components))


@pytest.fixture
def vc_entity_queue(monkeypatch, tmp_path):
    bind_motifs(monkeypatch, tmp_path, "vc_assistant_docker")


@pytest.fixture
def cctv_motifs(monkeypatch, tmp_path):
    bind_motifs(monkeypatch, tmp_path, "cctv_operator")


@pytest.fixture
def text_memory_transport(monkeypatch):
    from text_memory_support import MemoryService
    service = MemoryService()
    monkeypatch.setenv("MN_JOB_ID", "test-memory-job")
    monkeypatch.setenv("MN_RUN_ID", "test-memory-run")
    monkeypatch.setattr("mn_sdk.context_session.session.runtime_client", service.client)
    monkeypatch.setattr("mn_sdk.source_query.runtime_client", service.client)
    return service

@pytest.fixture(scope="session")
def verifier_component_environment(tmp_path_factory):
    """Stage the real component closure for tests that enter a domain hook directly."""
    from functools import lru_cache
    import json
    import os
    import subprocess

    @lru_cache
    def stage(name):
        root = Path(__file__).resolve().parents[1]
        bundle = tmp_path_factory.mktemp("verifier-wasi") / "bundle"
        subprocess.run(
            [os.environ.get("MN_SDK_BIN", "mn-sdk"), "prepare", root / name, bundle,
             "--skills", WORKSPACE / "mn-skills"],
            stdout=subprocess.DEVNULL, check=True, timeout=120,
        )
        manifest = json.loads((bundle / "manifest.json").read_text())
        command = next(n["config"]["wasm_component"] for n in manifest["agents"]["nodes"]
                       if n.get("config", {}).get("wasm_config", {}).get("operation") == "admit")
        return {"MN_BUNDLE_ROOT": str(bundle / "payloads"), "MN_WASM_COMPONENT": command}

    return stage
