"""Read a changing folder of writing and convert only the files that changed."""

import json
import re
import shutil
import subprocess
import tempfile
import time
from collections import Counter
from dataclasses import asdict, dataclass
from pathlib import Path

from mn_email_archive_skill import authored_messages, normalize_text

from .passages import digest
from .store import private_directory, read_text, write_json


TEXT_SUFFIXES = {".txt", ".md", ".markdown"}
DOCUMENT_SUFFIXES = {".pdf", ".docx"}
# MarkItDown rejects .doc and .odt, and returns the control codes of an .rtf.
OFFICE_SUFFIXES = {".doc", ".odt", ".rtf"}
SUPPORTED_SUFFIXES = TEXT_SUFFIXES | DOCUMENT_SUFFIXES | OFFICE_SUFFIXES | {".mbox"}


@dataclass(frozen=True)
class Sample:
    text: str
    group: str
    kind: str
    draft: str = ""
    subject: str = ""


def author_addresses(authors):
    addresses = sorted({address.strip().casefold() for address in authors})
    if any(not re.fullmatch(r"[^@\s]+@[^@\s]+", address) for address in addresses):
        raise ValueError("Provide full email addresses for the target author.")
    return addresses


def mail_samples(path, authors):
    if not authors:
        raise ValueError(
            "Supply the author's email address with --author when importing an mbox."
        )
    for mail in authored_messages(path, authors):
        thread = (
            mail.subject.casefold().strip()
            or next(iter(mail.references), "")
            or mail.message_id
            or digest(mail.text)
        )
        yield Sample(mail.text, f"mail:{thread}", "email", subject=mail.subject)


def office_text(path):
    """Convert an older office format to DOCX with LibreOffice, then to text."""
    office = shutil.which("soffice") or shutil.which("libreoffice")
    if office is None:
        raise RuntimeError(f"Install LibreOffice to read {path.suffix} files.")
    with tempfile.TemporaryDirectory() as scratch:
        # A separate user profile lets this run while LibreOffice is open.
        user_profile = Path(scratch, "profile").as_uri()
        try:
            subprocess.run(
                [
                    office,
                    f"-env:UserInstallation={user_profile}",
                    "--headless",
                    "--convert-to",
                    "docx",
                    "--outdir",
                    scratch,
                    str(path),
                ],
                capture_output=True,
                timeout=180,
                check=True,
            )
        except subprocess.SubprocessError as exc:
            raise RuntimeError("LibreOffice could not convert the file.") from exc
        converted = Path(scratch, path.stem + ".docx")
        # LibreOffice can exit with 0 after a failed conversion.
        if not converted.is_file():
            raise RuntimeError("LibreOffice could not convert the file.")
        return document_text(converted)


def document_text(path):
    suffix = path.suffix.lower()
    if suffix in TEXT_SUFFIXES:
        return read_text(path)
    if path.stat().st_size > 64 * 1024**2:
        raise ValueError("A document exceeds the 64 MiB conversion limit.")
    if suffix in OFFICE_SUFFIXES:
        return office_text(path)
    from mn_docs_to_markdown_skill import convert_with_markitdown

    return convert_with_markitdown(path)


def file_samples(path, name, authors, kind):
    if path.suffix.lower() == ".mbox":
        yield from mail_samples(path, authors)
        return
    body = normalize_text(document_text(path))
    if not body.strip():
        raise ValueError("The file contains no readable text.")
    yield Sample(body, "document:" + str(name.with_suffix("")), kind)


def writing_files(folder):
    """List regular files, without hidden files and Office lock files."""
    for path in sorted(folder.rglob("*")):
        name = path.relative_to(folder)
        if any(part.startswith((".", "~$")) for part in name.parts):
            continue
        if path.is_file() and not path.is_symlink():
            yield path, name


def read_folder(profile, folder, authors, kind, *, settle_seconds=0):
    """Return the folder's current samples and a report on its files.

    Each file's samples are saved with its size and modification time. A file
    that is still being edited, or that can't be read, keeps its last samples.
    """
    saved_files = private_directory(profile / "extracts", create=True)
    samples, current = [], set()
    waiting, problems, unsupported = [], [], Counter()
    for path, name in writing_files(folder):
        if path.suffix.lower() not in SUPPORTED_SUFFIXES:
            unsupported[path.suffix.lower() or "no extension"] += 1
            continue
        key = json.dumps([str(folder), str(name), authors, kind])
        entry = saved_files / f"{digest(key)}.json"
        saved = (
            json.loads(entry.read_text(encoding="utf-8")) if entry.exists() else None
        )
        try:
            details = path.stat()
            stamp = [details.st_size, details.st_mtime_ns]
            if saved is None or saved["stamp"] != stamp:
                if 0 <= time.time() - details.st_mtime < settle_seconds:
                    waiting.append(str(name))
                else:
                    rows = [asdict(row) for row in file_samples(path, name, authors, kind)]
                    saved = {"stamp": stamp, "samples": rows}
                    write_json(entry, saved)
        except (ValueError, OSError, ImportError, RuntimeError) as exc:
            problems.append({"file": str(name), "reason": str(exc)})
        if saved is not None:
            current.add(entry)
            samples.extend(Sample(**row) for row in saved["samples"])
    for entry in set(saved_files.glob("*.json")) - current:
        entry.unlink()
    return samples, {
        "read": len(current),
        "waiting": waiting,
        "problems": problems,
        "unsupported": dict(unsupported),
    }
