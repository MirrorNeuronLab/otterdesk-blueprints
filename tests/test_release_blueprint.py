"""Exercise hosted blueprint releases with stand-ins for mn-deploy and gcloud."""

import os
import shutil
import subprocess
from pathlib import Path

import pytest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "release-blueprint.sh"


def executable(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/bash\n" + body)
    path.chmod(0o755)


def git(path, *args):
    subprocess.run(
        ["git", "-C", str(path), "-c", "user.name=Test",
         "-c", "user.email=test@example.invalid", *args],
        check=True, capture_output=True,
    )


@pytest.fixture
def release(tmp_path):
    root = tmp_path / "catalog with spaces"
    (root / "scripts").mkdir(parents=True)
    shutil.copy2(SCRIPT, root / "scripts" / SCRIPT.name)
    (root / "index.json").write_text('["one", "two", "loose", "gone"]')
    for name in ("one", "two"):
        (root / name).mkdir()
        (root / name / "manifest.json").write_text("{}")
    git(root, "init", "--quiet")
    git(root, "add", ".")
    git(root, "commit", "--quiet", "-m", "Add blueprints")
    (root / "loose").mkdir()
    (root / "loose" / "manifest.json").write_text("{}")

    log = tmp_path / "calls"
    log.touch()
    executable(
        tmp_path / "deploy/scripts/release/blueprints-host.sh",
        'echo "$*" >>"$CALLS"\n[ "$1" != list ] || printf "Hosted release v5.1.9\\none\\tOne\\n"\n',
    )
    executable(tmp_path / "gcloud", '[ -z "${GCLOUD_EXPIRED:-}" ]\n')
    (tmp_path / "tmp").mkdir()
    env = {
        **os.environ, "CALLS": str(log), "TMPDIR": str(tmp_path / "tmp"),
        "MN_DEPLOY_ROOT": str(tmp_path / "deploy"), "MN_SDK_BIN": "true",
        "MN_GCLOUD_BIN": str(tmp_path / "gcloud"),
    }

    def run(*args, **extra):
        log.write_text("")
        result = subprocess.run(
            ["/bin/bash", str(root / "scripts" / SCRIPT.name), *args],
            env={**env, **extra}, text=True, capture_output=True, timeout=30,
        )
        return result, log.read_text().splitlines()

    run.root, run.temp = root, tmp_path / "tmp"
    return run


def test_plan_builds_the_next_patch_without_publishing(release):
    result, calls = release("one", "two/")
    assert result.returncode == 0, result.stderr
    assert calls[0] == "list"
    assert calls[1].startswith(f"add {release.root}/one --replace --work-dir ")
    assert calls[2].startswith(f"add {release.root}/two --replace --work-dir ")
    assert calls[3].startswith("publish --version 5.1.10 --work-dir ")
    assert not any("--apply" in call for call in calls)
    assert "one two --version 5.1.10 --apply" in result.stdout
    assert len(list(release.temp.iterdir())) == 1, "keep the build for review"


def test_apply_publishes_the_chosen_version_and_cleans_up(release):
    result, calls = release("one", "--version", "v6.0.0", "--apply")
    assert result.returncode == 0, result.stderr
    assert [call.split()[0] for call in calls] == ["add", "publish"]
    assert "--version 6.0.0 " in calls[1] and calls[1].endswith("--apply")
    assert not list(release.temp.iterdir())


@pytest.mark.parametrize("args, message", [
    (["other"], "not listed in index.json"),
    (["gone"], "no manifest.json"),
    (["loose"], "not committed to Git"),
    (["one", "--version", "6"], "MAJOR.MINOR.PATCH"),
    (["one", "--version"], "needs a value"),
])
def test_unreleasable_requests_stop_before_mn_deploy(release, args, message):
    result, calls = release(*args)
    assert result.returncode == 1 and message in result.stderr
    assert not calls


def test_uncommitted_changes_can_be_planned_but_not_published(release):
    (release.root / "one" / "notes.txt").write_text("draft")
    result, calls = release("one")
    assert result.returncode == 0 and "uncommitted changes" in result.stderr
    result, calls = release("one", "--apply")
    assert result.returncode == 1 and "Commit the changes in one" in result.stderr
    assert not calls
    assert release("two", "--apply")[0].returncode == 0


def test_expired_google_access_stops_before_the_build(release):
    result, calls = release("one", "--apply", GCLOUD_EXPIRED="1")
    assert result.returncode == 1 and "gcloud auth login" in result.stderr
    assert not calls
