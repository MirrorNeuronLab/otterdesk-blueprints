from copy import deepcopy
from pathlib import Path

import pytest

from mn_sdk.blueprints import compile_blueprint, read_blueprint
from mn_sdk.workflow_placement import resolve_and_apply_workflow_placement


def runtime_node(name, memory, *, local):
    return {
        "name": name, "status": "healthy", "self": local, "scheduling_eligible": True,
        "coordination_store": {"identity": "test-cluster", "healthy": True, "writable_primary": True},
        "devices": [{"id": f"{name}-gpu", "kind": "gpu", "type": "integrated_gpu" if local else "nvidia/gpu",
                     "vendor": "apple" if local else "nvidia", "driver": "metal" if local else "cuda", "memory_total_mb": memory,
                     "memory_free_mb": memory}],
        "hardware": {
            "cpu": {"logical_processors": 16}, "memory": {"total_mb": memory},
            "disk": {"available_mb": 128 * 1024},
            "gpu": {"available": True, "count": 1, "vendor": "apple" if local else "nvidia",
                    "memory_total_mb": memory, "memory_free_mb": memory},
            "native_sdk_grpc": {"enabled": True, "target": f"{name}:55052",
                                "capabilities": ["resource_admission_v2", "docker_worker_prepare_v2", "docker_compose_prepare_v1"]},
        },
    }


def place(compiled, *nodes):
    return resolve_and_apply_workflow_placement(
        deepcopy(compiled), resource_report={"nodes": list(nodes)}, system_summary={"nodes": list(nodes)}, env={}
    )["selected_node"]


def test_cctv_owner_placement_uses_its_declared_model(tmp_path, monkeypatch):
    monkeypatch.setenv("MN_HOME", str(tmp_path / "mn"))
    package = read_blueprint(Path(__file__).resolve().parents[1] / "cctv_operator")
    compiled = compile_blueprint(package).manifest
    model = package.manifest["model_requirement"]
    profile = compiled["policies"]["resource_allocation"]
    assert compiled["metadata"]["model_requirement"] == model
    assert profile["mode"] == "shared"
    small = runtime_node("mini", 24 * 1024, local=True)
    large = runtime_node("spark", 128 * 1024, local=False)

    assert model == {"model": "nvidia/Cosmos3-Edge", "gpu_memory_mb": 49152}
    assert profile["devices"][0]["reservation_memory_mb"] == model["gpu_memory_mb"]
    assert place(compiled, small, large) == "spark"
    with pytest.raises(RuntimeError, match="gpu_memory"):
        place(compiled, small)


def compiled_profile(tmp_path, monkeypatch, name):
    monkeypatch.setenv("MN_HOME", str(tmp_path / "mn"))
    compiled = compile_blueprint(read_blueprint(Path(__file__).resolve().parents[1] / name)).manifest
    profile = compiled["policies"]["resource_allocation"]
    assert profile["mode"] == "shared" and not profile.get("devices")
    return compiled, profile


def test_coordinator_placement_requires_more_than_48_gib_of_host_ram(tmp_path, monkeypatch):
    compiled, profile = compiled_profile(tmp_path, monkeypatch, "software_verifier_suite")
    assert profile["memory_mb"] == 49 * 1024
    assert compiled["metadata"]["model_requirement"] == {"model": "default"}
    assert profile["shared_default_model"]

    mini = runtime_node("mini", 24 * 1024, local=True)
    limit = runtime_node("48-gib", 48 * 1024, local=True)
    spark = runtime_node("spark", 128 * 1024, local=False)
    with pytest.raises(RuntimeError, match="host_memory_total_mb"):
        place(compiled, mini, limit)
    assert place(compiled, mini, spark) == "spark"

    minimum = runtime_node("49-gib", 49 * 1024, local=True)
    minimum.pop("devices")
    minimum["hardware"].pop("gpu")
    assert place(compiled, minimum) == "49-gib"


@pytest.mark.parametrize("name", [
    "functional_verifier", "compatibility_verifier", "security_verifier", "reliability_verifier",
])
def test_specialists_run_on_an_ordinary_computer(tmp_path, monkeypatch, name):
    compiled, profile = compiled_profile(tmp_path, monkeypatch, name)
    assert profile["memory_mb"] == 2 * 1024
    small = runtime_node("laptop", 8 * 1024, local=True)
    small.pop("devices")
    small["hardware"].pop("gpu")
    assert place(compiled, small) == "laptop"
