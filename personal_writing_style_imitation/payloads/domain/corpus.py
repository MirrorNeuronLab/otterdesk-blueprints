"""Create supervised examples from supplied writing and authored mail."""

import hashlib
import json
import re
import tempfile
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path

from mn_email_archive_skill import authored_messages, normalize_text

from .prompts import MAX_WORDS, bounded_text, writing_prompt
from .store import (
    activate,
    active_directory,
    private_directory,
    profile_lock,
    read_json,
    read_text,
    write_json,
)


KINDS = ("writing", "email", "article", "message", "social post")
TEXT_SUFFIXES = {".txt", ".md", ".markdown"}
DOCUMENT_SUFFIXES = {".pdf", ".docx"}
SPLITS = ("train", "validation", "test")


@dataclass(frozen=True)
class Sample:
    text: str
    group: str
    kind: str
    draft: str = ""
    subject: str = ""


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


def document_text(path):
    if path.suffix.lower() in TEXT_SUFFIXES:
        return read_text(path)
    if path.stat().st_size > 64 * 1024**2:
        raise ValueError("A document exceeds the 64 MiB conversion limit.")
    from mn_docs_to_markdown_skill import convert_with_markitdown

    return convert_with_markitdown(path)


def read_samples(folder, authors, kind, pairs=None):
    if kind not in KINDS:
        raise ValueError("Choose a supported writing kind.")
    if folder is not None:
        folder = Path(folder).resolve(strict=True)
        if not folder.is_dir():
            raise ValueError("Select a folder of writings by the target author.")
        for item in sorted(folder.rglob("*")):
            if item.is_symlink() or not item.is_file():
                continue
            suffix = item.suffix.lower()
            if suffix == ".mbox":
                yield from mail_samples(item, authors)
            elif suffix in TEXT_SUFFIXES | DOCUMENT_SUFFIXES:
                body = normalize_text(document_text(item))
                if body.strip():
                    yield Sample(
                        body,
                        "document:" + str(item.relative_to(folder).with_suffix("")),
                        kind,
                    )
    if pairs is not None:
        for line_no, line in enumerate(read_text(Path(pairs)).splitlines(), 1):
            if not line.strip():
                continue
            value = json.loads(line)
            if not isinstance(value, dict) or set(value) - {
                "draft",
                "final",
                "group",
                "kind",
            }:
                raise ValueError(
                    f"Draft pair on line {line_no} must match the draft-pair schema."
                )
            draft, final = value.get("draft"), value.get("final")
            if not all(
                isinstance(text, str) and text.strip() for text in (draft, final)
            ):
                raise ValueError(
                    f"Draft pair on line {line_no} needs nonempty draft and final text."
                )
            pair_kind = value.get("kind", kind)
            group = value.get("group", f"pair:{line_no}")
            if (
                pair_kind not in KINDS
                or not isinstance(group, str)
                or not group.strip()
            ):
                raise ValueError(f"Invalid kind or group on draft pair line {line_no}.")
            yield Sample(normalize_text(final), group, pair_kind, draft=normalize_text(draft))


def segments(text, max_chars=2400):
    start = 0
    tokens = re.compile(r"\S+")
    while start < len(text):
        end = min(start + max_chars, len(text))
        for index, match in enumerate(tokens.finditer(text, start, end)):
            if index == MAX_WORDS:
                end = match.start()
                break
        if end < len(text):
            boundary = max(text.rfind(sep, start, end) for sep in ("\n\n", "\n", " "))
            if boundary - start >= (end - start) // 2:
                end = boundary
        chunk = text[start:end].strip("\n")
        if chunk.strip():
            yield chunk
        start = end


def sample_rows(sample):
    if sample.draft:
        if bounded_text(sample.text, MAX_WORDS) != sample.text.strip():
            raise ValueError(
                "A final in the draft-pair file exceeds 500 words. Supply authentic shorter pairs."
            )
        yield writing_prompt(sample.draft, draft=True), sample.text
        return
    for segment in segments(sample.text):
        terms = list(re.finditer(r"\S+", segment))
        prefix_end = (
            terms[min(24, len(terms) // 4) - 1].end() if len(terms) >= 12 else 0
        )
        topic = f" about {sample.subject}" if sample.subject else ""
        if prefix_end:
            prompt = f"Continue this {sample.kind}{topic} from its opening. Return only the continuation.\n\n{segment[:prefix_end]}"
        else:
            prompt = f"Write a short {sample.kind}{topic}."
        target = bounded_text(segment[prefix_end:], MAX_WORDS)
        if target:
            yield writing_prompt(prompt), target


def digest(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def content_keys(text):
    if not text:
        return
    words = text.casefold().split()
    yield digest(" ".join(words))
    for index in range(len(words) - 23):
        yield digest(" ".join(words[index : index + 24]))


def split_samples(samples, seed):
    parents, observed, rows = {}, {}, {}

    def representative(group):
        parents.setdefault(group, group)
        while parents[group] != group:
            parents[group] = parents[parents[group]]
            group = parents[group]
        return group

    # Real revisions take precedence over continuation examples with the same target.
    for sample in sorted(samples, key=lambda item: not item.draft):
        for source in (sample.text, sample.draft):
            for key in content_keys(source):
                other = observed.setdefault(key, sample.group)
                parents[representative(other)] = representative(sample.group)
        for prompt, target in sample_rows(sample):
            key = next(content_keys(target))
            if key in rows:
                parents[representative(rows[key][0])] = representative(sample.group)
            else:
                rows[key] = (
                    sample.group,
                    {
                        "messages": [
                            {"role": "user", "content": prompt},
                            {"role": "assistant", "content": target},
                        ],
                    },
                )

    grouped = defaultdict(list)
    for group, row in rows.values():
        grouped[representative(group)].append(row)
    groups = sorted(grouped, key=lambda group: digest(f"{seed}:{group}"))
    if len(groups) < 3:
        raise ValueError(
            "Import at least three independent groups for training, validation and held-out evaluation."
        )
    held_out = max(1, len(groups) // 10)
    group_splits = (
        groups[2 * held_out :],
        groups[:held_out],
        groups[held_out : 2 * held_out],
    )
    return {
        name: [row for group in selection for row in grouped[group]]
        for name, selection in zip(SPLITS, group_splits, strict=True)
    }


def verified_dataset(profile, version=None):
    directory = active_directory(profile, "datasets", version)
    checksum = hashlib.sha256()
    for index, split in enumerate(SPLITS):
        if index:
            checksum.update(b"\0")
        with (directory / f"{split}.jsonl").open("rb") as stream:
            for chunk in iter(lambda: stream.read(65536), b""):
                checksum.update(chunk)
    if (
        checksum.hexdigest() != directory.name
        or read_json(directory / "dataset.json")["dataset"] != directory.name
    ):
        raise ValueError(
            "The private corpus snapshot has changed. Import the original writings into a fresh snapshot."
        )
    return directory


def import_corpus(profile, folder, *, authors=(), kind="writing", pairs=None, seed=42):
    addresses = {address.strip().casefold() for address in authors}
    if any(not re.fullmatch(r"[^@\s]+@[^@\s]+", address) for address in addresses):
        raise ValueError("Provide full email addresses for the target author.")
    splits = split_samples(read_samples(folder, addresses, kind, pairs), seed)
    files = {
        split: "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in records)
        for split, records in splits.items()
    }
    version = digest("\0".join(files.values()))
    receipt = {
        "dataset": version,
        "seed": seed,
        "examples": {name: len(rows) for name, rows in splits.items()},
    }
    with profile_lock(profile):
        destination = private_directory(profile / "datasets", create=True)
        if not (destination / version).exists():
            with tempfile.TemporaryDirectory(dir=destination) as scratch:
                staged = Path(scratch) / "dataset"
                staged.mkdir(mode=0o700)
                for name, content in files.items():
                    (staged / f"{name}.jsonl").write_text(content, encoding="utf-8")
                write_json(staged / "dataset.json", receipt)
                staged.rename(destination / version)
        verified_dataset(profile, version)
        activate(profile, "datasets", version)
    return receipt
