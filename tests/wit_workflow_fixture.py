"""Exercise the shipped Wasmtime embedder against test-owned, run-scoped services."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread

from mn_sdk.common.committed_artifacts import CommittedArtifactConflict, CommittedJsonStore, COMMITTED_BYTES_VERSION, COMMITTED_JSON_VERSION

LIMIT = 16 * 1024 * 1024
# Answers formal checks: a function of the operation and its arguments. When unset, the
# skills are missing from the node, as they are before an administrator installs them.
FORMAL = None
FORMAL_SKILLS = ("skill.code-proof.", "skill.policy-proof.", "skill.model-checking.")


def invoke_operation(operation, payload, environment, *, input_files=None, grants=()):
    """Call one operation of a staged component with only the named host grants."""
    config = {"wasm_component": environment["MN_WASM_COMPONENT"], "wasm_config": {"operation": operation},
              "wasm_capabilities": list(grants)}
    with TemporaryDirectory(prefix="mn-wit-inputs-") as tmp:
        if input_files is not None:
            inputs = Path(tmp) / "inputs"
            for name, content in input_files.items():
                (inputs / name).parent.mkdir(parents=True, exist_ok=True)
                (inputs / name).write_bytes(content)
            config["wasm_inputs"] = str(inputs)
        return invoke_phase(config, payload, {**environment, "MN_RUN_DIR": tmp, "MN_RUN_ID": "direct"})


def invoke_phase(config, payload, environment, *, service=None, timeout=30, output="result"):
    root = Path(environment["MN_BUNDLE_ROOT"])
    component = root / config["wasm_component"]
    if hashlib.sha256(component.read_bytes()).hexdigest() != component.stem:
        raise ValueError("The staged component differs from its submission digest")
    store = CommittedJsonStore(Path(environment["MN_RUN_DIR"]))
    with TemporaryDirectory(prefix="mn-wit-fixture-") as tmp:
        private = Path(tmp)
        job = private / "job"
        job.mkdir()
        if source := config.get("wasm_inputs"):
            if (root / source).is_dir():
                shutil.copytree(root / source, job / "inputs")
            elif (root / source).is_file():
                shutil.copyfile(root / source, job / "inputs")
            elif config.get("wasm_optional_inputs"):
                (job / "inputs").mkdir()
        def write(name, value):
            (job / name).write_text(json.dumps(value))
        write("config.json", {**config["wasm_config"], "simulated_model":config.get("environment",{}).get("MN_LLM_PROVIDER")=="fake"})
        write("mirror_neuron_context.json", {"workflow":{"run_id":environment["MN_RUN_ID"]}})
        write("mirror_neuron_input.json", {"step_input":payload})
        path = str(private / "control.sock")
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(path)
            listener.listen(1)
            listener.settimeout(timeout)
            def serve():
                with listener.accept()[0] as conn, conn.makefile("rb") as stream:
                    while head := stream.read(4):
                        (size,) = struct.unpack(">I",head)
                        assert size <= LIMIT
                        request = json.loads(stream.read(size))
                        op = request["service"]+"."+request["operation"]
                        args = request["args"]
                        try:
                            if op not in config.get("wasm_capabilities", []):
                                raise ValueError("Capability denied")
                            if op == "artifacts.read":
                                file = store.path(args[0])
                                if not file.is_file(): raise ValueError("artifact_missing")
                                data=file.read_bytes()
                                if args[1] and hashlib.sha256(data).hexdigest()!=args[1]:raise ValueError("artifact_integrity_error")
                                value=data.decode()
                            elif op == "artifacts.verify":
                                name, digest, expected_size = args
                                data = store.path(name).read_bytes()
                                if len(data) != expected_size or hashlib.sha256(data).hexdigest() != digest:
                                    raise ValueError("artifact_integrity_error")
                                value = "verified"
                            elif op in {"artifacts.commit", "artifacts.commit-json"}:
                                name,kind,content=args
                                value=store.commit_bytes(name,content.encode(),kind=kind,
                                    version=COMMITTED_JSON_VERSION if kind=="json" or op=="artifacts.commit-json" else COMMITTED_BYTES_VERSION,mode=0o644).to_dict()
                            elif op == "artifacts.static-report":
                                from mn_sdk.web_ui.report import static_run_report_handle
                                value=static_run_report_handle(store.run_dir,args[0],title=args[2])
                                if value["metadata"]["sha256"]!=args[1]:raise ValueError("Report digest changed")
                            elif op == "artifacts.publish":
                                from mn_sdk.storage.published import record_delivered_outputs
                                record_delivered_outputs(store.run_dir,json.loads(args[0]))
                                value=[]
                            elif op == "skill.web-report.render":
                                # Core sends this grant to the skill installed on the node.
                                from mn_web_report_skill.wit import render
                                value=render(**json.loads(args[0]))
                            elif op.startswith(FORMAL_SKILLS):
                                if FORMAL is None: raise ValueError("native_skill_unavailable")
                                value=FORMAL(op,json.loads(args[0]))
                            elif service is not None:
                                value=service(op,args)
                            else:
                                raise ValueError("Unbound test service "+op)
                            reply={"ok":value if isinstance(value,str) else json.dumps(value)}
                        except CommittedArtifactConflict:
                            reply={"error":"artifact_conflict"}
                        except (KeyError, ValueError, RuntimeError) as exc:
                            reply={"error":str(exc)}
                        response=json.dumps(reply).encode()
                        conn.sendall(struct.pack(">I",len(response))+response)
            worker=Thread(target=serve,daemon=True)
            worker.start()
            runner=os.environ.get("MN_WASMTIME_HOST_BIN","mn-wasmtime-runner")
            completed=subprocess.run([shutil.which(runner) or runner,str(component),str(job),path],capture_output=True,timeout=timeout,env={})
            worker.join(10)
            if completed.returncode:
                raise RuntimeError(completed.stderr.decode() or "WASI command failed")
            # Commands that report on stdout (the mn-motifs gates) write no output file.
            reported=job/"output.json"
            raw=reported.read_bytes() if reported.is_file() else completed.stdout.decode().strip().splitlines()[-1]
            outputs=json.loads(raw)["outputs"]
            return outputs[output] if output else outputs
