"""Matched, held-out base-versus-adapter evaluation and blinded voting."""

import hashlib
import json
import re
from collections import Counter
from statistics import mean
from uuid import uuid4

from .corpus import verified_dataset
from .gemma import LocalGemma, adapter_directory
from .prompts import word_limit
from .store import (
    identifier,
    private_directory,
    read_json,
    write_json,
)
from .writing import selected_adapter


FUNCTION_WORDS = ("a", "an", "the", "and", "but", "or", "so", "i", "we", "you", "it")


def words(text):
    return re.findall(r"\b\w+(?:['’]\w+)*\b", text.casefold())


def style_features(text):
    tokens = words(text)
    count = max(1, len(tokens))
    sentences = [sentence for sentence in re.split(r"[.!?]+", text) if sentence.strip()]
    rates = Counter(tokens)
    return [
        sum(map(len, tokens)) / count,
        len(tokens) / max(1, len(sentences)),
        *(
            text.count(symbol) / count
            for symbol in ("\n", ",", ";", ":", "!", "?", "—", "(", "'")
        ),
        *(rates[token] / count for token in FUNCTION_WORDS),
    ]


def metrics(reference, generated, prompt):
    expected, actual = style_features(reference), style_features(generated)
    expected_words, actual_words = Counter(words(reference)), Counter(words(generated))
    denominator = expected_words.total() + actual_words.total()
    overlap = (expected_words & actual_words).total()
    supplied = prompt.partition("\n\n")[2]
    numbers = set(re.findall(r"\b\d+(?:[.,]\d+)*\b", supplied))
    actual_numbers = set(re.findall(r"\b\d+(?:[.,]\d+)*\b", generated))
    return {
        "style_similarity": 0.0
        if not generated.strip()
        else mean(
            1 - abs(left - right) / (left + right + 0.01)
            for left, right in zip(expected, actual, strict=True)
        ),
        "meaning_token_f1": 2 * overlap / denominator if denominator else 0.0,
        "supplied_number_recall": len(numbers & actual_numbers) / len(numbers)
        if numbers
        else None,
    }


def _average(results):
    return {
        key: round(mean(values), 6) if values else None
        for key in results[0]
        for values in [[row[key] for row in results if row[key] is not None]]
    }


def held_out_turns(dataset, split, limit):
    with (dataset / f"{split}.jsonl").open(encoding="utf-8") as rows:
        return [json.loads(line)["messages"] for _, line in zip(range(limit), rows)]


def compare_with_active(profile, dataset, candidate, *, limit, max_words, tolerance):
    """Accept a new adapter that writes validation examples as well as the active one.

    Neither adapter trained on these examples. The test split stays unused, so
    that `evaluate` remains an independent check.
    """
    adapters = {"candidate": adapter_directory(candidate)}
    try:
        current, _ = selected_adapter(profile)
        adapters["current"] = adapter_directory(current)
    except (FileNotFoundError, ValueError):
        # There is no usable adapter to compare with.
        return {"accepted": True}
    held_out = held_out_turns(dataset, "validation", limit)
    scores = {}
    for label, adapter in adapters.items():
        with LocalGemma.load(adapter) as model:
            scores[label] = _average(
                [
                    metrics(answer, model.generate(prompt, max_words), prompt)
                    for prompt, answer in (
                        (turn["content"] for turn in turns) for turns in held_out
                    )
                ]
            )
    return {
        "accepted": all(
            scores["candidate"][name] >= scores["current"][name] - tolerance
            for name in ("style_similarity", "meaning_token_f1")
        ),
        "compared_with": current.name,
        "examples": len(held_out),
        **scores,
    }


def evaluate(profile, *, limit, max_words, version=None):
    word_limit(max_words)
    if type(limit) is not int or limit < 1:
        raise ValueError("The evaluation example limit must be positive.")
    trained, info = selected_adapter(profile, version)
    dataset = verified_dataset(profile, info["dataset"])
    held_out = held_out_turns(dataset, "test", limit)
    if not held_out:
        raise ValueError("The selected adapter has no held-out test examples.")

    with LocalGemma.load(adapter_directory(trained)) as model:
        with model.without_adapter():
            base_outputs = [
                model.generate(turns[0]["content"], max_words) for turns in held_out
            ]
        tuned_outputs = [
            model.generate(turns[0]["content"], max_words) for turns in held_out
        ]

    release = uuid4().hex
    scores = {"base": [], "tuned": []}
    review, key = [], {}
    for index, (turns, base, tuned) in enumerate(
        zip(held_out, base_outputs, tuned_outputs, strict=True), 1
    ):
        prompt, reference = (turn["content"] for turn in turns)
        scores["base"].append(metrics(reference, base, prompt))
        scores["tuned"].append(metrics(reference, tuned, prompt))
        case = str(index)
        tuned_a = bool(hashlib.sha256(f"{release}:{case}".encode()).digest()[0] % 2)
        key[case] = "A" if tuned_a else "B"
        choices = (tuned, base) if tuned_a else (base, tuned)
        review.append(
            {
                "case": case,
                "instruction": prompt,
                "reference": reference,
                "A": choices[0],
                "B": choices[1],
            }
        )

    evaluations = private_directory(trained / "evaluations", create=True)
    root = private_directory(evaluations / release, create=True)
    write_json(root / "blind-review.json", review)
    write_json(root / "blind-key.json", key)
    result = {
        "evaluation": release,
        "adapter": trained.name,
        "dataset": dataset.name,
        "examples": len(held_out),
        "max_words": max_words,
        "decoding": "greedy",
        **{label: _average(rows) for label, rows in scores.items()},
    }
    write_json(root / "metrics.json", result)
    return result


def record_preferences(profile, evaluation_id, preferences, *, version=None):
    trained, _ = selected_adapter(profile, version)
    root = private_directory(trained / "evaluations" / identifier(evaluation_id))
    key = read_json(root / "blind-key.json")
    if (
        not isinstance(preferences, dict)
        or not preferences
        or set(preferences) - set(key)
    ):
        raise ValueError("Supply a JSON object mapping known case IDs to A, B or tie.")
    counts = Counter({"base": 0, "tuned": 0, "ties": 0})
    for case, vote in preferences.items():
        if vote not in ("A", "B", "tie"):
            raise ValueError("Each user preference must be A, B or tie.")
        counts[
            "ties" if vote == "tie" else "tuned" if vote == key[case] else "base"
        ] += 1
    result = {
        "votes": dict(counts),
        "tuned_preference": (counts["tuned"] + counts["ties"] / 2) / len(preferences),
    }
    write_json(root / "preferences.json", {"choices": preferences, **result})
    return result
