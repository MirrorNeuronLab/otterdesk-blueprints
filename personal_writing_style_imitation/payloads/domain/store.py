"""Private per-profile storage shared by the CLI and the host worker."""

import fcntl
import json
import os
import pwd
import re
import stat
import tempfile
from contextlib import contextmanager
from pathlib import Path


def identifier(value):
    if not isinstance(value, str) or not re.fullmatch(
        r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", value
    ):
        raise ValueError(
            "Use a 1–64 character ID containing letters, digits, underscores or hyphens."
        )
    return value


def private_directory(path, *, create=False):
    if create:
        path.mkdir(mode=0o700, parents=True, exist_ok=True)
    details = path.lstat()
    if (
        not stat.S_ISDIR(details.st_mode)
        or details.st_uid != os.getuid()
        or details.st_mode & 0o077
    ):
        raise ValueError(
            "The local store must be a directory owned by this account with mode 0700."
        )
    return path


def account_path(value):
    """Expand `~` to the account's home. A worker's HOME is its own workspace."""
    if value == "~" or value.startswith("~/"):
        return Path(pwd.getpwuid(os.getuid()).pw_dir, value[2:])
    return Path(value)


def profile_directory(store, name, *, create=False):
    root = account_path(str(store))
    if not root.is_absolute():
        raise ValueError("Use an absolute path for the private writing store.")
    root = private_directory(root, create=create)
    return private_directory(root / identifier(name), create=create)


@contextmanager
def profile_lock(profile, name=".lock", *, wait=True):
    flags = os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW
    with os.fdopen(os.open(profile / name, flags, 0o600), "r+") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        except BlockingIOError as exc:
            raise ValueError("Another process is already learning this style.") from exc
        yield


def read_text(path, *, limit=64 * 1024**2):
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    if len(raw) > limit:
        raise ValueError("A text input exceeds the supported size.")
    return raw.decode("utf-8-sig")


def read_json(path):
    return json.loads(read_text(path))


def write_text(path, value):
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w", encoding="utf-8", dir=path.parent, delete=False
        ) as stream:
            temporary = Path(stream.name)
            stream.write(value)
            stream.flush()
            os.fsync(stream.fileno())
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def write_json(path, value):
    write_text(
        path, json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
    )


def active_directory(profile, collection, version=None):
    if version is None:
        version = read_json(profile / f"active-{collection}.json")["version"]
    return private_directory(profile / collection / identifier(version))


def activate(profile, collection, version):
    active_directory(profile, collection, version)
    write_json(profile / f"active-{collection}.json", {"version": version})
