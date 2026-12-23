"""Rebuild a Wasmtime blueprint's WASI commands from locked Rust sources and check its WIT pins.

Each blueprint declares its Rust builds in BUILDS. Skill pins must name a published
mn-skills component. SDK packages are rebuilt from the mn-sdk checkout and compared
with the packaged bytes, as for the VC assistant.
"""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


CATALOG = Path(__file__).resolve().parents[1]
TARGET = "wasm32-wasip3"
TOOLCHAIN = "+1.100.0"

# blueprint -> [(manifest, cargo options, built file, packaged path)]
BUILDS = {
    "mac_security_investigator_wasm": [
        ("wasm/Cargo.toml", (), "mac-security-worker.wasm", "payloads/wasm/mac-worker.wasm"),
    ],
    "litigation_analyst": [
        ("wasm/Cargo.toml", (), "litigation-worker.wasm", "payloads/wasm/litigation-worker.wasm"),
    ],
    "litigation_analyst_wasm": [
        ("wasm/Cargo.toml", (), "litigation-worker.wasm", "payloads/wasm/litigation-worker.wasm"),
        ("wasm/Cargo.toml", ("--features", "case-graph"), "litigation-worker.wasm",
         "payloads/wasm/litigation-graph-worker.wasm"),
    ],
    "procurement_manager_wasm": [
        ("wasm/Cargo.toml", (), "procurement-worker.wasm", "payloads/wasm/procurement-worker.wasm"),
    ],
}


def digest(path):
    return sha256(Path(path).read_bytes()).hexdigest()


def build(blueprint, sdk, skills, cache, write):
    root = CATALOG / blueprint
    sdk_rust = sdk / "rust"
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
    patch = "patch.crates-io.mn-sdk-worker.path=" + json.dumps(
        str(sdk_rust / "crates/worker")
    )

    def cargo(manifest, *options):
        subprocess.run(
            ["cargo", TOOLCHAIN, "build", "--locked", "--release", "--target", TARGET,
             "--target-dir", str(cache), "--manifest-path", str(manifest), *options],
            env=env, check=True,
        )

    deps = json.loads((root / "dependencies.json").read_bytes())
    for pin in deps["skills"]:
        if pin["type"] != "wit" or pin["source"] != "skill":
            continue
        if "sha256" not in pin:
            from mn_sdk.dependencies.wit_components import resolve_skill_record

            pin = resolve_skill_record(
                pin, environment={"MN_SKILLS_ROOT": str(skills), "MN_OFFLINE": "1"}
            )
        published = skills / pin["name"] / "wasm/dist" / pin["version"] / (pin["sha256"] + ".wasm")
        if not published.is_file() or digest(published) != pin["sha256"]:
            raise ValueError("Skill differs from its published digest: " + str(published))
    with TemporaryDirectory(dir=cache) as temp:
        stage = Path(temp)
        products = {}

        def copy(source, destination):
            dest = stage / destination
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
            products[destination] = dest

        sdk_packages = [p for p in deps.get("packages", []) if p["type"] == "wit" and p["source"] == "payload"]
        for pin in sdk_packages:
            name = pin["name"].removeprefix("mn_sdk_").replace("_", "-")
            if pin["path"] != f"wasm/packages/{name}.wasm":
                raise ValueError("Declare each SDK WIT component at wasm/packages/<name>.wasm")
            cargo(sdk_rust / "Cargo.toml", "-p", "mn-sdk-" + name)
            copy(output / (pin["name"] + ".wasm"), "payloads/" + pin["path"])
        for manifest, options, built, destination in BUILDS[blueprint]:
            cargo(root / manifest, *options, "--config", patch)
            copy(output / built, destination)
        for pin in sdk_packages:
            actual = digest(products["payloads/" + pin["path"]])
            if not write and actual != pin["sha256"]:
                raise ValueError("Stale component pin for " + pin["path"])
            pin["sha256"] = actual
        for destination, source in products.items():
            dest = root / destination
            if write:
                dest.parent.mkdir(parents=True, exist_ok=True)
                replacement = dest.with_suffix(".wasm.new")
                shutil.copyfile(source, replacement)
                replacement.replace(dest)
            elif not dest.exists() or source.read_bytes() != dest.read_bytes():
                raise ValueError(f"Rebuild differs from {destination}")
        if write:
            (root / "dependencies.json").write_text(json.dumps(deps, indent=2) + "\n")
        print(f"Verified {len(products)} components and {len(deps['skills']) + len(sdk_packages)} WIT pins for {blueprint}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blueprint", choices=sorted(BUILDS))
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--skills", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, required=True)
    parser.add_argument("--write", action="store_true",
                        help="Replace the packaged components and their SDK package pins.")
    args = parser.parse_args()
    build(args.blueprint, args.sdk.resolve(), args.skills.resolve(), args.target_dir.resolve(), args.write)
