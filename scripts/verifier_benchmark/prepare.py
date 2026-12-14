"""Time the public SDK's preparation and materialization of fresh verifier submissions."""

import argparse
import json
import os
import time
from pathlib import Path

from mn_sdk.blueprints import read_blueprint
from mn_sdk.blueprints.submission import plan_submission, prepare_submission
from mn_sdk.workflows.execution_mode import (
    execution_mode_environment,
    resolve_execution_config,
)


CHECKS = {
    "functional_verifier": {
        "id": "behavior",
        "kind": "schema_cases",
        "file": "input.schema.json",
        "requirement": "Accept only a named object.",
        "cases": [
            {"id": "named", "input": {"name": "X"}, "accept": True},
            {"id": "missing", "input": {}, "accept": False},
        ],
    },
    "reliability_verifier": {
        "id": "budget",
        "kind": "schema_workload",
        "file": "input.schema.json",
        "requirement": "Validate named input within the budget.",
        "cases": [{"id": "named", "input": {"name": "X"}, "accept": True}],
        "max_p95_ms": 200.0,
    },
    "compatibility_verifier": {
        "id": "protocol",
        "kind": "json_contract",
        "file": "wire.json",
        "requirement": "Preserve wire protocol version 2.",
        "keys": {"protocol": 2},
    },
}
PACKAGES = (
    "software_verifier_suite",
    "functional_verifier",
    "security_verifier",
    "compatibility_verifier",
    "reliability_verifier",
)


def prepare(catalog, output, name):
    start = time.perf_counter()
    blueprint = read_blueprint(catalog / name)
    checks = (
        list(CHECKS.values())
        if name == "software_verifier_suite"
        else ([CHECKS[name]] if name in CHECKS else [])
    )
    bundle = output / name
    bundle.mkdir()
    config = resolve_execution_config(
        {
            "llm": {"provider": "fake"},
            "inputs": {
                "payload": {
                    "input_folder": str(
                        catalog / "software_verifier_suite/examples/sample_inputs"
                    ),
                    "verification_scope": json.dumps({"checks": checks}),
                }
            },
            "outputs": {"folder_path": str(bundle / "reports")},
        }
    )
    shared = str(output / "shared")
    environment = {
        **os.environ,
        **execution_mode_environment(config),
        "MN_BLUEPRINT_FAKE_LLM": "1",
        "MN_HOME": str(output / "mn-home"),
        "MN_RUNS_ROOT": str(output / "runs"),
        "MN_JOB_DATA_ROOT": str(output / "jobs"),
        "MN_HOST_SHARED_STORAGE_ROOT": shared,
        "MN_SHARED_STORAGE_ROOT": shared,
        "MN_RUNTIME_SHARED_STORAGE_ROOT": shared,
    }
    slug = name.replace("_", "-")
    plan = plan_submission(
        blueprint,
        job_id="bench-" + slug,
        run_id="bench-" + slug,
        submission_id="sub-" + slug,
        config_overrides=config,
        environment=environment,
    )
    prepared = prepare_submission(plan)
    (bundle / "manifest.json").write_text(prepared.manifest_json)
    for path, content in prepared.payloads.items():
        target = bundle / "payloads" / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)
    return {
        "package": name,
        "load_s": time.perf_counter() - start,
        "payloads": len(prepared.payloads),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fake-llm", action="store_true", required=True)
    parser.add_argument(
        "--catalog", type=Path, default=Path(__file__).resolve().parents[2]
    )
    parser.add_argument("output", type=Path, help="A new directory for this trial")
    parser.add_argument("packages", choices=PACKAGES, nargs="+")
    args = parser.parse_args()
    os.environ["MN_BLUEPRINT_FAKE_LLM"] = "1"
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    for name in args.packages:
        print(json.dumps(prepare(args.catalog.resolve(), output, name)), flush=True)


if __name__ == "__main__":
    main()
