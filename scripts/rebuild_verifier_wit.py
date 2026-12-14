"""Compile each verifier's Rust payload and validate its pinned WIT imports."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

CATALOG = Path(__file__).resolve().parents[1]
BLUEPRINTS = ("functional_verifier", "security_verifier", "compatibility_verifier",
              "reliability_verifier", "software_verifier_suite")
SDK_BLOCK = "mn_sdk_workflow_blocks"
TARGET = "wasm32-wasip3"
CARGO = ["cargo", "+1.100.0"]


def build(skills, sdk, target, update_pin):
    sdk_rust = sdk / "rust"
    interface = sdk_rust / "crates/verification/wit/deps/skills/skills.wit"
    if interface.read_bytes() != (skills / "wit/skills.wit").read_bytes():
        raise ValueError("SDK and skill WIT interfaces differ")
    env = os.environ.copy()
    cargo_home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    prefixes = [(sdk_rust, "/mn-sdk"), (CATALOG, "/blueprints"), (cargo_home, "/cargo")]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(f"--remap-path-prefix={src}={dst}" for src, dst in prefixes)
    common = ["--locked", "--release", "--target", TARGET, "--target-dir", str(target)]
    subprocess.run([*CARGO, "build", *common, "-p", "mn-sdk-workflow-blocks",
                    "--manifest-path", str(sdk_rust / "Cargo.toml")], env=env, check=True)
    output = target / TARGET / "release"
    block = output / "mn_sdk_workflow_blocks.wasm"
    digest = sha256(block.read_bytes()).hexdigest()
    patch = 'patch.crates-io.mn-sdk-verification.path=' + json.dumps(str(sdk_rust / "crates/verification"))
    with TemporaryDirectory(dir=target) as temp:
        staged = []
        for name in BLUEPRINTS:
            package = CATALOG / name
            manifest = package / "payloads/domain/Cargo.toml"
            subprocess.run([*CARGO, "build", *common, "--manifest-path", str(manifest),
                            "--config", patch], env=env, check=True)
            dependencies = json.loads((package / "dependencies.json").read_text())
            packages = dependencies["packages"]
            if [pin["name"] for pin in packages] != [SDK_BLOCK] or any(
                pin["source"] != "skill" for pin in dependencies["skills"]
            ):
                raise ValueError(f"{name} must declare its SDK workflow block in packages and its mn-skills components in skills")
            pins = [*dependencies["skills"], *packages]
            plugins = []
            seen = set()
            for pin in pins:
                key = pin["name"]
                if pin["type"] != "wit" or key in seen:
                    raise ValueError(f"Invalid WIT dependency {key} in {name}")
                seen.add(key)
                if key == SDK_BLOCK:
                    if (
                        pin["source"] != "payload"
                        or pin["path"] != "wasm/packages/workflow-blocks.wasm"
                        or pin["version"] != "1.0.0"
                    ):
                        raise ValueError(f"Unexpected SDK workflow block source or version in {name}")
                    component = block
                    if update_pin:
                        pin["sha256"] = digest
                else:
                    if (pin["source"] != "skill" or not re.fullmatch(r"[a-z][a-z0-9_]*", key)
                            or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", pin["version"])
                            or not re.fullmatch(r"[0-9a-f]{64}", pin["sha256"])):
                        raise ValueError(f"Invalid skill pin {key} in {name}")
                    component = skills / key / "wasm/dist" / pin["version"] / (pin["sha256"] + ".wasm")
                if sha256(component.read_bytes()).hexdigest() != pin["sha256"]:
                    raise ValueError(f"WIT component digest mismatch for {key} in {name}")
                plugins.extend(("--plug", str(component)))
            if SDK_BLOCK not in seen:
                raise ValueError(f"Missing SDK workflow blocks in {name}")
            folder = Path(temp, name)
            folder.mkdir()
            commands = ["verifier-phases.wasm"]
            if name == "software_verifier_suite":
                commands.append("verifier.wasm")
            for command in commands:
                worker = output / command
                subprocess.run(["wac", "plug", str(worker), *plugins, "-o", str(folder / "checked.wasm")],
                               check=True)
                staged.append((package / "payloads/wasm" / command, worker.read_bytes()))
            pin = next(entry for entry in pins if entry["name"] == SDK_BLOCK)
            staged.append((package / "payloads" / pin["path"], block.read_bytes()))
            if update_pin:
                staged.append((package / "dependencies.json", (json.dumps(dependencies, indent=2) + "\n").encode()))
        for path, data in staged:
            path.parent.mkdir(parents=True, exist_ok=True)
            if not path.is_file() or path.read_bytes() != data:
                path.write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skills", type=Path, required=True, help="mn-skills source checkout")
    parser.add_argument("--sdk", type=Path, help="mn-sdk checkout (defaults to sibling of mn-skills)")
    parser.add_argument("--target-dir", type=Path, help="persistent Cargo build directory")
    parser.add_argument("--update-sdk-pin", action="store_true", help="accept a newly built SDK package digest")
    args = parser.parse_args()
    skills = args.skills.resolve()
    sdk = (args.sdk or skills.parent / "mn-sdk").resolve()
    if args.target_dir:
        args.target_dir.mkdir(parents=True, exist_ok=True)
        build(skills, sdk, args.target_dir.resolve(), args.update_sdk_pin)
    else:
        with TemporaryDirectory(prefix="verifier-wasi-") as directory:
            build(skills, sdk, Path(directory), args.update_sdk_pin)


if __name__ == "__main__":
    main()
