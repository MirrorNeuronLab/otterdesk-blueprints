"""Prepare every indexed Rust blueprint and run its complete synthetic Wasmtime tests.

Run with the Python 3.12 test environment containing the catalog's declared
sibling skill packages. SDK and Core checkouts are read-only dependencies.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import xml.etree.ElementTree as ET

CATALOG = Path(__file__).resolve().parents[1]
COVERAGE = {
    "compatibility_verifier": "tests/test_verifier_family.py",
    "functional_verifier": "tests/test_verifier_family.py",
    "security_verifier": "tests/test_verifier_family.py",
    "reliability_verifier": "tests/test_verifier_family.py",
    "software_verifier_suite": "tests/test_verifier_wit.py",
    "litigation_analyst": "tests/test_litigation_analyst_wasm.py",
    "procurement_manager_wasm": "tests/test_procurement_manager_wasm.py",
    "mac_security_investigator_wasm": "tests/test_mac_security_investigator_wasm.py",
    "mac_security_investigator": "tests/test_mac_security_investigator.py",
    "vc_assistant": "tests/test_vc_assistant_wasm.py",
}


def inventory():
    found = set()
    for name in json.loads((CATALOG / "index.json").read_text()):
        for directory, dirs, files in os.walk(CATALOG / name):
            dirs[:] = [d for d in dirs if d not in {".git", "target", "node_modules", "reference", "__pycache__"}]
            if "Cargo.toml" in files:
                found.add(name)
                break
    if found != set(COVERAGE):
        raise RuntimeError(f"Rust E2E coverage differs from index.json: missing={sorted(found-set(COVERAGE))}, stale={sorted(set(COVERAGE)-found)}")
    return sorted(found)


def executable(value):
    path = shutil.which(str(value))
    if path is None:
        raise ValueError(f"Required executable is unavailable: {value}")
    return str(Path(path).resolve())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, help="mn-sdk checkout")
    parser.add_argument("--skills", type=Path, help="mn-skills checkout")
    parser.add_argument("--runner", type=Path, help="mn-wasmtime-runner executable")
    parser.add_argument("--membrane-serve", type=Path, help="mn-sdk membrane-host serve example")
    parser.add_argument("--list", action="store_true", help="List indexed packages and their tests")
    args = parser.parse_args()
    names = inventory()
    for name in names:
        print(f"{name}: {COVERAGE[name]}", flush=True)
    if args.list:
        return
    if sys.version_info[:2] != (3, 12):
        parser.error("Use the catalog's Python 3.12 test environment")
    if not all((args.sdk, args.skills, args.runner, args.membrane_serve)):
        parser.error("--sdk, --skills, --runner and --membrane-serve are required")
    if importlib.util.find_spec("pytest") is None:
        parser.error("Install pytest in the selected test environment")
    sdk = args.sdk.resolve()
    binary = executable(os.environ.get("MN_SDK_BIN") or sdk / "rust/target/debug/mn-sdk")
    runner = executable(args.runner)
    serve = executable(args.membrane_serve)
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1", MN_OFFLINE="1",
               MN_SDK_BIN=binary, MN_SDK_PYTHON=sys.executable,
               MN_WASMTIME_HOST_BIN=runner, MN_MEMBRANE_SERVE_BIN=serve)
    env["PYTHONPATH"] = os.pathsep.join([str(sdk / "python"), str(sdk / "python/compat"), env.get("PYTHONPATH", "")])
    with TemporaryDirectory(prefix="mn-rust-blueprints-") as scratch:
        scratch = Path(scratch)
        for name in names:
            print(f"Preparing {name}", flush=True)
            subprocess.run([binary, "prepare", CATALOG / name, scratch / name, "--skills", args.skills.resolve()],
                           cwd=CATALOG, env=env, check=True, stdout=subprocess.DEVNULL)
        report = scratch / "results.xml"
        tests = list(dict.fromkeys(COVERAGE.values())) + ["tests/test_verifier_assurance.py"]
        subprocess.run([sys.executable, "-B", "-m", "pytest", *tests, "-q", "-p", "no:cacheprovider",
                        "--junitxml", str(report)], cwd=CATALOG, env=env, check=True)
        cases = ET.parse(report).findall(".//testcase")
        if not cases or any(case.find("skipped") is not None for case in cases):
            raise RuntimeError("Rust E2E verification must execute every selected test without skips")
        # The SDK's published fixture additionally drives all 22 VC workers twice,
        # verifying watch-state reuse, charged actions and published artifact hashes.
        fixture = sdk / "python/tests/integration/vc_workflow_wit.py"
        if not fixture.is_file():
            raise FileNotFoundError(f"The matching SDK checkout must supply {fixture}")
        fixture_catalog = scratch / "sdk-fixture-catalog"
        fixture_catalog.mkdir()
        # This SDK fixture still looks up the Wasmtime package by its previous name.
        (fixture_catalog / "vc_assistant_wasm").symlink_to(CATALOG / "vc_assistant", target_is_directory=True)
        subprocess.run([sys.executable, "-B", fixture, "--catalog", fixture_catalog,
                        "--sdk", binary, "--skills", args.skills.resolve(), "--runner", runner],
                       cwd=CATALOG, env=env, check=True)
    print(f"Verified all {len(names)} indexed Rust blueprints.", flush=True)


if __name__ == "__main__":
    main()
