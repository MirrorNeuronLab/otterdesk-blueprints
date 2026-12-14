"""Read the PLY header from the single admitted file mounted by Wasmtime."""

from pathlib import Path

from domain.scan_io import read_header


def execute(config, inputs):
    if config.get("operation") != "check-scan":
        raise ValueError("Unknown scan operation")
    name = inputs.get("scan_file") or config.get("scan_file")
    if not isinstance(name, str) or Path(name).suffix.lower() != ".ply":
        raise ValueError("Choose a registered PLY point cloud.")
    with Path("/job/inputs").open("rb") as stream:
        return {"scan_file": name, "point_count": read_header(stream).count}
