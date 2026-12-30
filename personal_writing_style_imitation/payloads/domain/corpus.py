"""Create supervised examples from supplied writing and authored mail."""

import hashlib
import json
import re
import tempfile
from collections import defaultdict
from pathlib import Path

from mn_email_archive_skill import normalize_text

from .folder import Sample, read_folder
from .passages import content_keys, digest, without_generated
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
SPLITS = ("train", "validation", "test")


class NotEnoughWriting(ValueError):
    """The corpus can't yet supply training, validation and test groups."""


def writing_source(profile, folder, *, authors=(), kind="writing", pairs=None):
    """Check and describe where this profile's writing comes from."""
    addresses = sorted({address.strip().casefold() for address in authors})
    if any(not re.fullmatch(r"[^@\s]+@[^@\s]+", address) for address in addresses):
        raise ValueError("Provide full email addresses for the target author.")
    if kind not in KINDS:
        raise ValueError("Choose a supported writing kind.")
    if folder is not None:
        folder = Path(folder).expanduser().resolve(strict=True)
        if not folder.is_dir():
            raise ValueError("Select a folder of writings by the target author.")
        if profile.resolve().is_relative_to(folder):
            raise ValueError("Keep the private store outside the writing folder.")
    if pairs is not None:
        pairs = Path(pairs).expanduser().resolve(strict=True)
    return {
        "folder": folder and str(folder),
        "authors": addresses,
        "kind": kind,
        "pairs": pairs and str(pairs),
    }


def read_source(profile, source, *, settle_seconds=0):
    samples, files = [], None
    if source["folder"]:
        folder = Path(source["folder"]).resolve(strict=True)
        samples, files = read_folder(
            profile,
            folder,
            source["authors"],
            source["kind"],
            settle_seconds=settle_seconds,
        )
    if source["pairs"]:
        samples.extend(pair_samples(Path(source["pairs"]), source["kind"]))
    return samples, files


def pair_samples(path, kind):
    for line_no, line in enumerate(read_text(path).splitlines(), 1):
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


def split_samples(samples, seed, earlier=()):
    """Assign related samples to one split and keep earlier assignments.

    `earlier` holds (split, target) pairs that an adapter may already have used.
    Trained writing stays out of the held-out splits, unless one would be empty.
    """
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
        raise NotEnoughWriting(
            "Import at least three independent groups for training, validation and held-out evaluation."
        )

    kept = {}
    for split, target in earlier:
        for key in content_keys(target):
            source = observed.get(key) or rows.get(key, (None,))[0]
            if source is not None:
                group = representative(source)
                kept[group] = min(split, kept.get(group, split), key=SPLITS.index)
    assigned = {
        name: [group for group in groups if kept.get(group) == name] for name in SPLITS
    }
    fresh = [group for group in groups if group not in kept]
    held_out = max(1, len(groups) // 10)
    for name in ("validation", "test"):
        missing = max(0, held_out - len(assigned[name]))
        assigned[name] += fresh[:missing]
        fresh = fresh[missing:]
    assigned["train"] += fresh
    for name in SPLITS:
        # Deleted writing can empty a split. Refill it from the largest one.
        if not assigned[name]:
            assigned[name].append(max(assigned.values(), key=len).pop())
    return {
        name: [row for group in groups if group in chosen for row in grouped[group]]
        for name, chosen in assigned.items()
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


def earlier_targets(profile):
    """Yield the targets behind the active corpus and adapter with their splits."""
    used = []
    for collection, record in (("datasets", "dataset.json"), ("versions", "model.json")):
        try:
            directory = active_directory(profile, collection)
            used.append(verified_dataset(profile, read_json(directory / record)["dataset"]))
        except (OSError, ValueError):
            continue
    for directory in dict.fromkeys(used):
        for split in SPLITS:
            with (directory / f"{split}.jsonl").open(encoding="utf-8") as rows:
                for row in rows:
                    yield split, json.loads(row)["messages"][1]["content"]


def paragraph_words(samples):
    """Map each distinct paragraph to its word count, to measure later changes."""
    return {
        digest(" ".join(words)): len(words)
        for sample in samples
        for paragraph in re.split(r"\n\s*\n", sample.text)
        if (words := paragraph.split())
    }


def save_dataset(profile, samples, seed):
    """Save and activate a snapshot of the writing without generated text."""
    with profile_lock(profile):
        authored = without_generated(profile, samples)
        splits = split_samples(authored, seed, earlier_targets(profile))
        files = {
            split: "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows)
            for split, rows in splits.items()
        }
        version = digest("\0".join(files.values()))
        receipt = {
            "dataset": version,
            "seed": seed,
            "examples": {name: len(rows) for name, rows in splits.items()},
            "generated_left_out": len(samples) - len(authored),
        }
        destination = private_directory(profile / "datasets", create=True)
        if not (destination / version).exists():
            with tempfile.TemporaryDirectory(dir=destination) as scratch:
                staged = Path(scratch) / "dataset"
                staged.mkdir(mode=0o700)
                for name, content in files.items():
                    (staged / f"{name}.jsonl").write_text(content, encoding="utf-8")
                write_json(staged / "dataset.json", receipt)
                write_json(staged / "paragraphs.json", paragraph_words(authored))
                staged.rename(destination / version)
        verified_dataset(profile, version)
        activate(profile, "datasets", version)
    return receipt


def import_corpus(profile, folder, *, authors=(), kind="writing", pairs=None, seed=42):
    source = writing_source(profile, folder, authors=authors, kind=kind, pairs=pairs)
    samples, files = read_source(profile, source)
    try:
        receipt = save_dataset(profile, samples, seed)
    except NotEnoughWriting as exc:
        problems = files["problems"] if files else []
        details = "".join(f"\n{item['file']}: {item['reason']}" for item in problems)
        raise NotEnoughWriting(f"{exc}{details}") from exc
    write_json(profile / "source.json", source)
    return {**receipt, "files": files}
