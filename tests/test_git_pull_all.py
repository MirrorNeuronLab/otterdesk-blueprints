"""Exercise pulling the catalog and its submodules with isolated local Git remotes."""

import shutil
import subprocess
from pathlib import Path

import pytest

from test_git_push_all import catalog, git, git_env, repository  # noqa: F401


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "git-pull-all.sh"


@pytest.fixture
def checkouts(catalog, git_env, tmp_path):  # noqa: F811
    """Return a colleague's checkout that publishes and a local checkout that pulls."""
    parent, parent_remote, child, child_remote = catalog
    shutil.copy2(SCRIPT, parent / "scripts" / SCRIPT.name)
    git(parent, "add", ".", env=git_env)
    git(parent, "commit", "-m", "Add pull script", env=git_env)
    for path in (child, parent):
        git(path, "push", "origin", "development", env=git_env)
    local = tmp_path / "local checkout"
    git(
        tmp_path, "clone", "--recurse-submodules", "--branch", "development",
        str(parent_remote), str(local), env=git_env,
    )
    git(local / child.name, "switch", "development", env=git_env)
    return parent, child, local, local / child.name


def pull(local, env):
    return subprocess.run(
        ["bash", str(local / "scripts" / SCRIPT.name)], cwd=local.parent,
        env=env, text=True, capture_output=True, timeout=60,
    )


def commit(path, name, content, env, *, push=True):
    (path / name).write_text(content)
    git(path, "add", ".", env=env)
    git(path, "commit", "-m", f"Update {name}", env=env)
    if push:
        git(path, "push", "origin", "development", env=env)
    return git(path, "rev-parse", "HEAD", env=env)


def head(path, env):
    return git(path, "rev-parse", "HEAD", env=env)


def test_pulls_the_catalog_and_submodules(checkouts, git_env):  # noqa: F811
    parent, child, local, local_child = checkouts
    child_head = commit(child, "new.txt", "Child\n", git_env)
    parent_head = commit(parent, "catalog.txt", "Catalog\n", git_env)
    result = pull(local, git_env)
    assert result.returncode == 0, result.stderr
    assert head(local, git_env) == parent_head
    assert head(local_child, git_env) == child_head
    assert git(local_child, "branch", "--show-current", env=git_env) == "development"
    assert git(local, "status", "--porcelain", env=git_env) == ""
    assert pull(local, git_env).returncode == 0


def test_clones_a_submodule_added_by_the_pull(checkouts, git_env, tmp_path):  # noqa: F811
    parent, _, local, _ = checkouts
    source = tmp_path / "second source"
    remote = repository(source, git_env)
    git(source, "switch", "-c", "development", env=git_env)
    added_head = commit(source, "added.txt", "Added\n", git_env)
    git(parent, "submodule", "add", "--branch", "main", str(remote), "second", env=git_env)
    commit(parent, "catalog.txt", "Catalog\n", git_env)
    result = pull(local, git_env)
    assert result.returncode == 0, result.stderr
    assert head(local / "second", git_env) == added_head
    assert git(local / "second", "branch", "--show-current", env=git_env) == "development"


def test_keeps_unrelated_changes_and_unpushed_commits(checkouts, git_env):  # noqa: F811
    parent, _, local, local_child = checkouts
    local_head = commit(local_child, "local.txt", "Local\n", git_env, push=False)
    (local / "README.md").write_text("Uncommitted\n")
    parent_head = commit(parent, "catalog.txt", "Catalog\n", git_env)
    result = pull(local, git_env)
    assert result.returncode == 0, result.stderr
    assert "1 local commit(s) to push" in result.stdout
    assert head(local, git_env) == parent_head
    assert head(local_child, git_env) == local_head
    assert (local / "README.md").read_text() == "Uncommitted\n"


@pytest.mark.parametrize(
    ("problem", "message"),
    [
        ("diverged", "have diverged"),
        ("overlap", "Local changes block the update"),
        ("branch", "Switch to development first"),
        ("detached", "Switch to development first"),
        ("no_checkout", "is not a Git checkout"),
    ],
)
def test_leaves_an_unsafe_submodule_alone_and_updates_the_rest(
    checkouts, git_env, problem, message,  # noqa: F811
):
    parent, child, local, local_child = checkouts
    commit(child, "README.md", "Remote\n", git_env)
    parent_head = commit(parent, "catalog.txt", "Catalog\n", git_env)
    if problem == "diverged":
        commit(local_child, "local.txt", "Local\n", git_env, push=False)
    elif problem == "overlap":
        (local_child / "README.md").write_text("Uncommitted\n")
    elif problem == "branch":
        git(local_child, "switch", "-c", "feature", env=git_env)
    elif problem == "detached":
        git(local_child, "switch", "--detach", env=git_env)
    else:
        (local_child / ".git").unlink()
    before = {path.name: path.read_text() for path in local_child.iterdir() if path.name != ".git"}
    child_head = None if problem == "no_checkout" else head(local_child, git_env)
    result = pull(local, git_env)
    assert result.returncode == 1
    assert message in result.stderr.split("Not updated:")[1]
    assert head(local, git_env) == parent_head
    assert {path.name: path.read_text() for path in local_child.iterdir() if path.name != ".git"} == before
    if child_head:
        assert head(local_child, git_env) == child_head
