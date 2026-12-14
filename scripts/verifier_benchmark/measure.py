"""Benchmark five Rust verifiers with isolated Core and SDK services."""

import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import sys
from pathlib import Path

from prepare import PACKAGES

SCRIPTS = Path(__file__).resolve().parent
CATALOG = SCRIPTS.parents[1]
ORDER = (
    (
        "functional_verifier",
        "security_verifier",
        "compatibility_verifier",
        "reliability_verifier",
        "software_verifier_suite",
    ),
    (
        "reliability_verifier",
        "software_verifier_suite",
        "functional_verifier",
        "security_verifier",
        "compatibility_verifier",
    ),
    (
        "compatibility_verifier",
        "reliability_verifier",
        "software_verifier_suite",
        "functional_verifier",
        "security_verifier",
    ),
)


def execute(core, catalog, output, trial, order):
    bundle = output / f"final-{trial}"
    with (output / f"final-{trial}-load.jsonl").open("x") as log:
        subprocess.run(
            [
                sys.executable,
                str(SCRIPTS / "prepare.py"),
                "--fake-llm",
                "--catalog",
                str(catalog),
                str(bundle),
                *order,
            ],
            stdout=log,
            check=True,
        )
    environment = {
        **os.environ,
        "MN_VERIFIER_BENCH_DIR": str(bundle),
        "MN_VERIFIER_BENCH_PACKAGES": ",".join(order),
    }
    with (output / f"final-{trial}-core.log").open("x") as log:
        subprocess.run(
            ["mix", "test", str(SCRIPTS / "core_benchmark_test.exs")],
            cwd=core,
            env=environment,
            stdout=log,
            stderr=subprocess.STDOUT,
            check=True,
        )


def read(path):
    return json.loads(path.read_bytes())


def verify(bundle, row):
    package, run = row["package"], row["run_id"]
    definition = bundle / package
    state = read(definition / "terminal.json")
    steps = state["workflow_state"]["steps"]
    is_suite = package == "software_verifier_suite"
    if (
        state["workflow_run_id"] != run
        or state["status"] != "completed"
        or not all(v["status"] == "completed" for v in steps.values())
        or len(steps) != (13 if is_suite else 4)
    ):
        raise ValueError(f"Incomplete workflow for {package}")
    manifest = read(definition / "manifest.json")
    workers = [
        n["config"]
        for n in manifest["agents"]["nodes"]
        if n.get("agent_type") == "executor"
    ]
    if not workers or any(
        w["runner_module"] != "MirrorNeuron.Runner.Wasmtime"
        or w["environment"].get("MN_BLUEPRINT_FAKE_LLM") != "1"
        for w in workers
    ):
        raise ValueError(f"Unexpected runtime or model provider for {package}")
    shared = (
        bundle
        / "shared/submissions"
        / manifest["metadata"]["mn_storage"]["submission_id"]
        / "outputs"
    )
    directory = shared / "runs" / run
    files = read(directory / ".mn-published-files.json")["output_files"]
    if not {"final_artifact.json", "web/index.html"} <= {f["path"] for f in files}:
        raise ValueError(f"Missing published report for {package}")
    for entry in files:
        for root in [directory, shared / "user"]:
            data = (root / entry["path"]).read_bytes()
            if (
                len(data) != entry["size_bytes"]
                or hashlib.sha256(data).hexdigest() != entry["sha256"]
            ):
                raise ValueError(f"Report publication differs for {package}")
    report = read(directory / "final_artifact.json")
    if is_suite:
        roles = {"functional", "security", "compatibility", "reliability"}
        child_outputs = {
            p.stem
            for p in (directory / "specialists/reports").glob("*.json")
            if not p.stem.endswith(".receipt")
        }
        if (
            child_outputs != roles
            or set(report["specialists"]) != roles
            or report["rules_review"]["status"] != "approved"
        ):
            raise ValueError("Missing specialist result or review receipt")
    elif report["verdict"] != "PASS":
        raise ValueError(f"Expected passing sample checks for {package}")
    return {
        "steps": len(steps),
        "verdict": report["verdict"],
        "published_files": len(files),
        "components": sorted({Path(w["wasm_component"]).stem for w in workers}),
    }


def summarize(output, trials):
    records = {p: [] for p in PACKAGES}
    for i in range(1, trials + 1):
        loads = {
            v["package"]: v
            for v in map(
                json.loads, (output / f"final-{i}-load.jsonl").read_text().splitlines()
            )
        }
        run_lines = (output / f"final-{i}-core.log").read_text().splitlines()
        runs = [
            json.loads(line.removeprefix("BENCHMARK "))
            for line in run_lines
            if line.startswith("BENCHMARK ")
        ]
        if set(loads) != set(PACKAGES) or [r["package"] for r in runs] != list(
            ORDER[(i - 1) % len(ORDER)]
        ):
            raise ValueError(f"Trial {i} did not complete all five coworkers in order")
        for run in runs:
            name = run["package"]
            timings = {
                "prepare_s": loads[name]["load_s"],
                "register_s": run["definition_s"],
                "load_s": loads[name]["load_s"] + run["definition_s"],
                "run_s": run["elapsed_s"],
            }
            records[name].append(
                {
                    "trial": i,
                    "run_id": run["run_id"],
                    **{k: round(v, 6) for k, v in timings.items()},
                    **verify(output / f"final-{i}", run),
                }
            )
    medians = {
        name: {
            k: round(statistics.median(r[k] for r in rows), 6)
            for k in ("prepare_s", "register_s", "load_s", "run_s")
        }
        for name, rows in records.items()
    }
    return {
        "schema_version": 1,
        "fake_llm": True,
        "machine": platform.machine(),
        "trials": trials,
        "medians": medians,
        "samples": records,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fake-llm", action="store_true", required=True)
    parser.add_argument(
        "--core", type=Path, help="MirrorNeuron checkout with its Mix test dependencies"
    )
    parser.add_argument("--catalog", type=Path, default=CATALOG)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--summarize-existing", action="store_true")
    args = parser.parse_args()
    if args.trials < 1:
        parser.error("trials must be positive")
    output = args.output.resolve()
    if not args.summarize_existing:
        if args.core is None or not all(
            os.environ.get(k) for k in ("MN_REDIS_URL", "MN_NATIVE_SDK_GRPC_TARGET")
        ):
            parser.error(
                "supply --core and the addresses of dedicated benchmark Redis and SDK services"
            )
        output.mkdir(parents=True, exist_ok=False)
        for i in range(args.trials):
            execute(
                args.core.resolve(),
                args.catalog.resolve(),
                output,
                i + 1,
                ORDER[i % len(ORDER)],
            )
    result = summarize(output, args.trials)
    (output / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result["medians"], indent=2))


if __name__ == "__main__":
    main()
