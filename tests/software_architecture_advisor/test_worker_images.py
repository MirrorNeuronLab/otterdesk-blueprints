"""The worker images and the reviewer's policy, as the shared SDK prepares them."""

from pathlib import Path


def test_docker_worker_accepts_sdk_skill_preparation(tmp_path):
    from mn_sdk.blueprints import compile_blueprint, read_blueprint
    from mn_sdk.skill_worker_preparation import prepare_skill_worker_assets

    root = Path(__file__).resolve().parents[2] / "software_architecture_advisor"
    package = read_blueprint(root)
    assets = {asset.path for asset in package.assets}
    dockerfile = (root / "payloads/docker_worker/Dockerfile").read_text()
    for line in dockerfile.splitlines():
        if line.startswith("COPY "):
            source = "payloads/" + line.split()[1]
            assert any(path == source or (source.endswith("/") and path.startswith(source))
                       for path in assets), source
    workers = compile_blueprint(package).manifest["agents"]["nodes"]
    config = next(node["config"] for node in workers
                  if node.get("config", {}).get("runner_module") == "MirrorNeuron.Runner.DockerWorker")
    manifest = {
        "skill_dependencies": [{"name": "fixture-skill", "version": "1.0", "type": "pip", "source": "gar"}],
        "agents": {"nodes": [{"node_id": "capture", "config": config}]},
    }
    payloads = {config["dockerfile"]: (root / "payloads" / config["dockerfile"]).read_bytes()}
    (tmp_path / "fixture_hook.py").write_text(
        "def prepare(request):\n"
        "    return {'version': 1, 'dockerfile': 'RUN echo skill-prepared'}\n"
    )

    class Cluster:
        def get_system_summary(self):
            return {"nodes": [{"name": "worker", "hardware": {"cpu": {"architecture": "aarch64"}}}]}

    prepare_skill_worker_assets(
        manifest, payloads, cluster_client=Cluster(),
        env={"MN_SELECTED_RUNTIME_NODE": "worker"},
        resolver=lambda *_: ("fixture_hook:prepare", tmp_path),
    )
    prepared = payloads[config["dockerfile"]].decode()
    assert prepared.startswith("FROM python:3.12-slim-bookworm\n")
    assert "RUN echo skill-prepared" in prepared


def test_reviewer_runs_in_its_own_image_and_reaches_only_core_and_models():
    from mn_sdk.blueprints import compile_blueprint, read_blueprint
    from mn_sdk.openshell.sandboxes import describe_sandbox

    root = Path(__file__).resolve().parents[2] / "software_architecture_advisor"
    manifest = compile_blueprint(read_blueprint(root)).manifest
    config = next(node["config"] for node in manifest["agents"]["nodes"]
                  if node["node_id"].startswith("review_architecture_packet"))
    assert config["runner_module"] == "MirrorNeuron.Runner.DockerWorker"
    assert config["dockerfile"] == "review_worker/Dockerfile"
    services = {"core": ["host.openshell.internal:55051"], "context": ["host.openshell.internal:50052"],
                "models": ["host.openshell.internal:4000", "10.0.0.4:4000"]}
    policy = describe_sandbox(config, services=services, run=None, job=None)["policy"]
    allowed = {(e["host"], e["port"]) for rule in policy["network_policies"].values() for e in rule["endpoints"]}
    assert allowed == {("host.openshell.internal", 55051), ("host.openshell.internal", 4000), ("10.0.0.4", 4000)}
    assert "/app" in policy["filesystem_policy"]["read_only"]
