"""Keep a writer's adapter current as the folder of their writing changes."""

import json
import math
import shutil
import time
from functools import partial

from .corpus import (
    NotEnoughWriting,
    read_source,
    save_dataset,
    verified_dataset,
    writing_source,
)
from .evaluation import compare_with_active
from .store import active_directory, profile_lock, read_json, write_json
from .training import train_adapter


# A failed training is tried again on later passes, then waits for new writing.
MAX_FAILURES = 3


def saved_json(path):
    return read_json(path) if path.exists() else None


def paragraphs(profile, dataset):
    path = profile / "datasets" / dataset / "paragraphs.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def changed_words(profile, dataset, other=None):
    """Count the words in paragraphs that were added or removed since `other`."""
    now = paragraphs(profile, dataset)
    before = paragraphs(profile, other) if other else {}
    added = sum(now[key] for key in now.keys() - before.keys())
    removed = sum(before[key] for key in before.keys() - now.keys())
    return max(added, removed)


def active_adapter(profile):
    try:
        return read_json(active_directory(profile, "versions") / "model.json")
    except FileNotFoundError:
        return None


def words_to_learn(profile, dataset, last):
    """Measure changes since the closest corpus that training already covered."""
    adapter = active_adapter(profile)
    covered = [adapter["dataset"]] if adapter else []
    if last.get("tried") and last.get("failures", 0) in (0, MAX_FAILURES):
        covered.append(last["tried"])
    if not covered:
        return changed_words(profile, dataset)
    return min(changed_words(profile, dataset, other) for other in covered)


def training_steps(settings, examples):
    """Train for the configured steps, or longer to use every example once."""
    return max(
        settings["steps"],
        math.ceil(examples / settings["gradient_accumulation_steps"]),
    )


def prune(profile, keep, tried):
    """Remove superseded learning output and corpus snapshots nothing refers to.

    The active adapter, adapters trained by hand, evaluated adapters and
    adapters of unanswered requests always stay.
    """
    with profile_lock(profile):
        adapter = active_adapter(profile)
        needed = {adapter["adapter"]} if adapter else set()
        for request in (profile / "requests").glob("*.json"):
            result = request.with_suffix(".result.json")
            if not request.name.endswith(".result.json") and not result.exists():
                needed.add(read_json(request)["version"])
        learned, unfinished = [], []
        for directory in (profile / "versions").glob("*"):
            model = saved_json(directory / "model.json")
            if model is None:
                unfinished.append((directory.stat().st_mtime, directory))
                continue
            if (
                model.get("origin") == "learning"
                and directory.name not in needed
                and not (directory / "evaluations").exists()
            ):
                learned.append((model["created_at"], directory))
        # Keep the newest unfinished folder because it holds the training log.
        for _, directory in sorted(unfinished)[:-1]:
            shutil.rmtree(directory)
        learned.sort()
        for _, directory in learned[: max(0, len(learned) - keep)]:
            shutil.rmtree(directory)
        datasets = {tried, read_json(profile / "active-datasets.json")["version"]}
        for path in (profile / "versions").glob("*/model.json"):
            datasets.add(read_json(path)["dataset"])
        for directory in (profile / "datasets").iterdir():
            if directory.name not in datasets:
                shutil.rmtree(directory)


def set_source(profile, folder, **options):
    source = writing_source(profile, folder, **options)
    write_json(profile / "source.json", source)
    return source


def learn(profile, settings, *, now=False):
    """Read the writing once and train when enough of it has changed."""
    with profile_lock(profile, ".learning.lock", wait=False):
        return _learn(profile, settings, now)


def _learn(profile, settings, now):
    source = saved_json(profile / "source.json")
    if source is None:
        raise ValueError("Choose the folder to learn from with --folder.")
    last = saved_json(profile / "learning.json") or {}
    samples, files = read_source(
        profile, source, settle_seconds=settings["settle_seconds"]
    )
    report = {
        "tried": last.get("tried"),
        "failures": last.get("failures", 0),
        "last_failure": last.get("last_failure"),
        "checked_at": int(time.time()),
        "files": files,
    }

    def finish(outcome, **details):
        report.update(outcome=outcome, **details)
        adapter = active_adapter(profile)
        report["adapter"] = adapter and adapter["adapter"]
        write_json(profile / "learning.json", report)
        return report

    try:
        receipt = save_dataset(profile, samples, settings["seed"])
    except NotEnoughWriting as exc:
        return finish("waiting", reason=str(exc))
    dataset = receipt["dataset"]
    changed = words_to_learn(profile, dataset, last)
    report.update(
        examples=receipt["examples"],
        generated_left_out=receipt["generated_left_out"],
        changed_words=changed,
        learn_after_words=settings["learn_after_words"],
    )
    if not now and changed < settings["learn_after_words"]:
        prune(profile, settings["keep_adapters"], report["tried"])
        return finish("waiting", reason="Not enough new writing yet.")

    report["tried"] = dataset
    try:
        model = train_adapter(
            profile,
            {
                **settings,
                "steps": training_steps(settings, receipt["examples"]["train"]),
            },
            origin="learning",
            compare=partial(
                compare_with_active,
                profile,
                verified_dataset(profile, dataset),
                limit=settings["evaluation_examples"],
                max_words=settings["max_words"],
                tolerance=settings["learn_tolerance"],
            ),
        )
    except Exception as exc:
        report["failures"] = min(report["failures"] % MAX_FAILURES + 1, MAX_FAILURES)
        report["last_failure"] = str(exc)
        finish("failed", reason=str(exc))
        raise
    report.update(failures=0, last_failure=None)
    prune(profile, settings["keep_adapters"], dataset)
    accepted = model["comparison"]["accepted"]
    return finish(
        "learned" if accepted else "kept_previous",
        trained=model["adapter"],
        comparison=model["comparison"],
    )


def watch(profile, settings, report, *, now=False, sleep=time.sleep):
    """Learn on every interval, and report each pass that differs from the last."""
    previous = None
    while True:
        try:
            result = learn(profile, settings, now=now)
        except (ValueError, KeyError, OSError, ImportError, RuntimeError) as exc:
            result = {"outcome": "failed", "reason": str(exc)}
        shown = {key: value for key, value in result.items() if key != "checked_at"}
        if shown != previous:
            report(result)
        previous, now = shown, False
        sleep(settings["learn_every_minutes"] * 60)


def status(profile):
    adapter = active_adapter(profile)
    return {
        "source": saved_json(profile / "source.json"),
        "active_adapter": adapter and adapter["adapter"],
        "last_check": saved_json(profile / "learning.json"),
    }
