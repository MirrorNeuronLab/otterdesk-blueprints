"""Start the real checkers in the containers that the SDK would build, for opt-in runs."""
from contextlib import contextmanager
import importlib
import os
import socket
import subprocess
import time
import urllib.request
from uuid import uuid4


def answer(op, request):
    """Core sends a grant to the skill installed on the node."""
    _, skill, name = op.split(".")
    return getattr(importlib.import_module(f"mn_{skill.replace('-', '_')}_skill.wit"), name)(**request)


@contextmanager
def running():
    from mn_code_proof_skill.service import describe as code
    from mn_model_checking_skill.service import describe as models
    started, addresses = [], {}
    try:
        for name, service in (("code-proof", code()), ("model-checking", models())):
            image, container = f"localhost/mn-{name}-test", f"mn-{name}-suite-{uuid4().hex[:8]}"
            subprocess.run(["podman", "build", "-q", "-t", image, "-f", f"{service['context']}/{service['dockerfile']}",
                            service["context"]], check=True, stdout=subprocess.DEVNULL)
            with socket.socket() as free:
                free.bind(("127.0.0.1", 0))
                port = free.getsockname()[1]
            started.append(container)
            subprocess.run(["podman", "run", "-d", "--name", container, "--read-only", "--tmpfs", "/tmp:rw,size=512m", "--cap-drop",
                            "all", "--memory", service["memory"], "--publish", f"127.0.0.1:{port}:8080", image],
                           check=True, stdout=subprocess.DEVNULL)
            addresses[f"MN_MICROSERVICE_{name.replace('-', '_').upper()}_URL"] = f"http://127.0.0.1:{port}"
            for _ in range(60):
                try:
                    urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=2).close()
                    break
                except OSError:
                    time.sleep(0.5)
            else:
                raise RuntimeError(f"The {name} service did not start")
        previous = {name: os.environ.get(name) for name in addresses}
        os.environ.update(addresses)
        try:
            yield
        finally:
            for name, value in previous.items():
                os.environ.pop(name) if value is None else os.environ.update({name: value})
    finally:
        if started:
            subprocess.run(["podman", "rm", "-f", "-t", "0", *started], check=False, stdout=subprocess.DEVNULL)
