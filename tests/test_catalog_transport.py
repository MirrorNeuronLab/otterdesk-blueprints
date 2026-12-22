"""A blueprint means the same thing in the catalog, in another folder and as an archive.

The CLI, API and SDK all read packages through `mn-sdk`, so these checks use it
for every package folder instead of comparing against recorded output.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
CATALOG = json.loads((ROOT / "index.json").read_text())
PACKAGES = sorted(path.parent.name for path in ROOT.glob("*/manifest.json"))
UNPUBLISHED = {"gtm_executor", "gtm_planner", "personal_writing_style_imitation"}


def _sdk(command, path):
    return json.loads(subprocess.check_output([os.environ.get("MN_SDK_BIN", "mn-sdk"), command, path]))


def test_every_package_is_published_or_listed_as_unpublished():
    assert len(CATALOG) == len(set(CATALOG))
    assert set(CATALOG) | UNPUBLISHED == set(PACKAGES)
    assert not set(CATALOG) & UNPUBLISHED
    records = _sdk("catalog", ROOT)
    assert [record["path"] for record in records] == CATALOG
    assert len({record["id"] for record in records}) == len(records)


@pytest.mark.parametrize("name", PACKAGES)
def test_moving_or_archiving_a_package_does_not_change_it(name, tmp_path):
    root = ROOT / name
    source = _sdk("inspect", root)["fingerprint"]
    compiled = _sdk("compile", root)["fingerprint"]
    moved = tmp_path / "catalog" / name
    shutil.copytree(root, moved, ignore=shutil.ignore_patterns("__pycache__", ".pytest_cache", ".venv", ".git", "target"))
    archive = shutil.make_archive(str(tmp_path / "package"), "zip", root_dir=moved)
    for location in (moved, archive):
        assert _sdk("inspect", location)["fingerprint"] == source
        assert _sdk("compile", location)["fingerprint"] == compiled
