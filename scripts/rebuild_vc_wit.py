"""Rebuild the VC blueprint's WASI commands from their locked Rust sources and check its WIT pins."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


CATALOG = Path(__file__).resolve().parents[1]
BLUEPRINT = CATALOG / "vc_assistant_wasm"
TARGET = "wasm32-wasip3"
FAMILIES = ("documents", "research", "reconciliation", "scoring", "reports")


def build(sdk, skills, cache, write):
    sdk_rust = sdk / "rust"
    motifs = Path(os.environ.get("MN_MOTIFS_ROOT") or sdk.parent / "mn-motifs")
    cache.mkdir(parents=True, exist_ok=True)
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    mappings = [(sdk_rust, "/mn-sdk"), (CATALOG, "/blueprints"), (cargo_home, "/cargo")]
    env = dict(
        os.environ,
        CARGO_ENCODED_RUSTFLAGS="\x1f".join(
            f"--remap-path-prefix={a}={b}" for a, b in mappings
        ),
    )
    output = cache / TARGET / "release"

    def cargo(manifest, *options):
        subprocess.run(
            [
                "cargo",
                "+1.100.0",
                "build",
                "--locked",
                "--release",
                "--target",
                TARGET,
                "--target-dir",
                str(cache),
                "--manifest-path",
                str(manifest),
                *options,
            ],
            env=env,
            check=True,
        )

    def plug(agent, policy, dest):
        subprocess.run(
            ["wac", "plug", str(agent), "--plug", str(policy), "-o", str(dest)],
            check=True,
        )

    deps = json.loads((BLUEPRINT / "dependencies.json").read_bytes())
    registry = {row["uses"]: row for row in json.loads((motifs / "index.json").read_bytes())["motifs"]}
    for pin in deps["motifs"]:
        entry = registry[pin["uses"]]
        if sha256((motifs / entry["path"]).read_bytes()).hexdigest() != pin["sha256"]:
            raise ValueError("Motif differs from its published digest: " + pin["uses"])
    wit_path = "wasm/pipeline/wit/deps/motifs/entity-queue.wit"
    motif_wit = (motifs / "wit/entity-queue.wit").read_bytes()
    if (BLUEPRINT / wit_path).read_bytes() != motif_wit:
        raise ValueError("Update the VC worker's entity-queue WIT dependency from mn-motifs")
    with TemporaryDirectory(dir=cache) as temp:
        stage = Path(temp)
        products = {}

        def copy(source, destination):
            dest = stage / destination
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
            products[destination] = dest
            return dest

        def linked(source, policy, destination):
            dest = stage / destination
            dest.parent.mkdir(parents=True, exist_ok=True)
            plug(source, policy, dest)
            products[destination] = dest

        sdk_packages = ("source-files", "workflow-context", "workflow-blocks")
        expected = {"mn_sdk_" + name.replace("-", "_"): f"wasm/packages/{name}.wasm" for name in sdk_packages}
        packages = {p["name"]: p["path"] for p in deps["packages"] if p["source"] == "payload"}
        if packages != expected or len(deps["packages"]) != len(expected):
            raise ValueError("Declare each SDK WIT component in packages using its SDK name and payload path")
        if any(pin["source"] != "skill" for pin in deps["skills"]):
            raise ValueError("The skills list must contain mn-skills components")
        wit_pins = [*deps["skills"], *deps["packages"]]
        for pin in wit_pins:
            if pin["type"] != "wit":
                raise ValueError(f"Expected a WIT component for {pin['name']}")
            if pin["source"] == "skill":
                f = (
                    skills
                    / pin["name"]
                    / "wasm/dist"
                    / pin["version"]
                    / (pin["sha256"] + ".wasm")
                )
                if sha256(f.read_bytes()).hexdigest() != pin["sha256"]:
                    raise ValueError(
                        "Skill differs from its published digest: " + str(f)
                    )
        cargo(
            sdk_rust / "Cargo.toml",
            *(arg for name in sdk_packages for arg in ("-p", "mn-sdk-" + name)),
        )
        for name in sdk_packages:
            copy(
                output / ("mn_sdk_" + name.replace("-", "_") + ".wasm"),
                "payloads/wasm/packages/" + name + ".wasm",
            )
        domain = BLUEPRINT / "payloads/domain/Cargo.toml"
        cargo(domain)
        valuation = copy(output / "vc_assistant_payload.wasm", "wasm/policy.wasm")
        cargo(BLUEPRINT / "wasm/runner/Cargo.toml")
        linked(
            output / "vc-valuation-worker.wasm",
            valuation,
            "payloads/wasm/valuation-worker.wasm",
        )
        cargo(domain, "--features", "packets-only")
        packets = stage / "packet-policy.wasm"
        shutil.copyfile(output / "vc_assistant_payload.wasm", packets)
        patch = "patch.crates-io.mn-sdk-worker.path=" + json.dumps(
            str(sdk_rust / "crates/worker")
        )
        cargo(BLUEPRINT / "wasm/stages/Cargo.toml", "--config", patch)
        copy(output / "vc-workflow-stages.wasm", "payloads/wasm/intake-worker.wasm")
        for family in FAMILIES:
            cargo(
                BLUEPRINT / "wasm/pipeline/Cargo.toml",
                "--no-default-features",
                "--features",
                family,
                "--config",
                patch,
            )
            dest = f"payloads/wasm/{family}-worker.wasm"
            if family == "documents":
                linked(output / "vc-screening-worker.wasm", packets, dest)
            else:
                copy(output / "vc-screening-worker.wasm", dest)
        for pin in wit_pins:
            if pin["source"] == "payload":
                path = "payloads/" + pin["path"]
                actual = sha256(products[path].read_bytes()).hexdigest()
                if not write and actual != pin["sha256"]:
                    raise ValueError(f"Stale component pin for {path}")
                pin["sha256"] = actual
        for destination, source in products.items():
            dest = BLUEPRINT / destination
            if write:
                dest.parent.mkdir(parents=True, exist_ok=True)
                # The cache may reside on another filesystem.
                replacement = dest.with_suffix(".wasm.new")
                shutil.copyfile(source, replacement)
                replacement.replace(dest)
            elif not dest.exists() or source.read_bytes() != dest.read_bytes():
                raise ValueError(f"Rebuild differs from {destination}")
        if write:
            (BLUEPRINT / "dependencies.json").write_text(
                json.dumps(deps, indent=2) + "\n"
            )
        print(f"Verified {len(products)} Rust components, {len(wit_pins)} WIT dependencies and {len(deps['motifs'])} motifs.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--skills", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, required=True)
    parser.add_argument(
        "--write",
        action="store_true",
        help="Replace the packaged components and their SDK package pins.",
    )
    args = parser.parse_args()
    build(
        args.sdk.resolve(), args.skills.resolve(), args.target_dir.resolve(), args.write
    )
