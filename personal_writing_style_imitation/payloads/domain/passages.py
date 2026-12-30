"""Fingerprint passages to recognize repeated and model-generated writing."""

import hashlib
import json

from .store import private_directory, write_json


PASSAGE_WORDS = 24


def digest(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def content_keys(text):
    """Yield a key for the complete text, then one for each 24-word passage."""
    if not text:
        return
    words = text.casefold().split()
    yield digest(" ".join(words))
    for index in range(len(words) - PASSAGE_WORDS + 1):
        yield digest(" ".join(words[index : index + PASSAGE_WORDS]))


def remember_generated(profile, text):
    """Record what the model wrote, so that learning can leave it out."""
    directory = private_directory(profile / "generated", create=True)
    write_json(directory / f"{digest(text)}.json", list(content_keys(text)))


def without_generated(profile, samples):
    """Drop samples that are the model's own writing, unless they were reworked.

    A sample goes when it repeats a whole output or when more than half of its
    passages come from one. An authentic draft pair always stays.
    """
    known = set()
    for path in (profile / "generated").glob("*.json"):
        known.update(json.loads(path.read_text(encoding="utf-8")))

    def generated(sample):
        keys = [key in known for key in content_keys(sample.text)]
        return any(keys[:1]) or 2 * sum(keys[1:]) > len(keys[1:])

    return [sample for sample in samples if sample.draft or not generated(sample)]
