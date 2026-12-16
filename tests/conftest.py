from __future__ import annotations

import json
import os
import sys
from importlib.util import find_spec
from pathlib import Path

import pytest

from workspace_paths import companion_workspace

WORKSPACE = companion_workspace(Path(__file__).resolve().parents[1])
SIBLING_SOURCES = (
    Path(__file__).resolve().parents[1],
    WORKSPACE / "mn-blueprints",
    WORKSPACE / "mn-python-sdk",

    WORKSPACE / "mn-skills" / "live_video_analysis_skill" / "src",

)

SIBLING_SOURCES = (*SIBLING_SOURCES,
    *sorted((WORKSPACE / "mn-skills").glob("*/src")),
    *sorted((WORKSPACE / "mn-agents").glob("*/src")),
    *sorted((WORKSPACE / "mn-python-sdk" / "packages").glob("*/src")),
    WORKSPACE.parent / "mn-graph-engine" / "python" / "src",
)

# The unified SDK supplies the split packages under the same import names.
# Keep its modules together when the active interpreter or PYTHONPATH selects it.
sdk_spec = find_spec("mn_sdk")
if sdk_spec and sdk_spec.origin and (Path(sdk_spec.origin).parent / "blueprint/motifs.py").is_file():
    legacy_sdk = WORKSPACE / "mn-python-sdk"
    SIBLING_SOURCES = tuple(p for p in SIBLING_SOURCES if not p.is_relative_to(legacy_sdk))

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


@pytest.fixture
def vc_entity_queue(monkeypatch, tmp_path):
    """Bind the pinned queue motif the way DockerWorker preparation does."""
    pin = json.loads((Path(__file__).resolve().parents[1] / "vc_assistant_docker/dependencies.json").read_text())["motifs"][0]
    component = f"wasm/motifs/{pin['sha256']}.wasm"
    root = Path(__file__).resolve().parents[2]
    motifs = Path(os.environ.get("MN_MOTIFS_ROOT") or next(
        path for path in (WORKSPACE / "mn-motifs", root / "mirror-neuron-set/mn-motifs") if path.is_dir()))
    target = tmp_path.resolve() / "motif-bundle" / component
    target.parent.mkdir(parents=True)
    target.write_bytes((motifs / "components/entity_queue.wasm").read_bytes())
    monkeypatch.setenv("MN_BUNDLE_ROOT", str(tmp_path.resolve() / "motif-bundle"))
    monkeypatch.setenv("MN_MOTIF_COMPONENTS", json.dumps({pin["uses"]: component}))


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
