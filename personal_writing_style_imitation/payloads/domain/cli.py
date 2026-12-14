"""Local authoring and operation of a per-writer adapter."""

import argparse
import json
import sys
from pathlib import Path

from .corpus import KINDS, import_corpus
from .evaluation import evaluate, record_preferences
from .store import profile_directory, read_json, read_text
from .training import rollback, train_adapter
from .writing import generate, queue_request, request_result


DEFAULT_CONFIG = Path(__file__).resolve().parents[2] / "config" / "default.json"


def parser():
    root = argparse.ArgumentParser(description=__doc__)
    root.add_argument("--profile", required=True, help="Separate local adapter profile")
    root.add_argument("--store", help="Absolute private data directory")
    root.add_argument("--config", type=Path, default=DEFAULT_CONFIG)
    commands = root.add_subparsers(dest="command", required=True)

    intake = commands.add_parser(
        "import", help="Import original writings and optional draft pairs"
    )
    intake.add_argument("--folder", type=Path)
    intake.add_argument(
        "--pairs", type=Path, help="JSONL with authentic draft and final fields"
    )
    intake.add_argument(
        "--author",
        action="append",
        default=[],
        help="Outgoing email address; repeat for aliases",
    )
    intake.add_argument("--kind", choices=KINDS, default="writing")

    train = commands.add_parser(
        "train", help="Smoke-test and train a private Gemma LoRA adapter"
    )
    train.add_argument("--steps", type=int)

    for name in ("generate", "queue"):
        command = commands.add_parser(
            name, help="Generate now or queue a private OtterDesk request"
        )
        source = command.add_mutually_exclusive_group(required=True)
        source.add_argument("--instruction-file", type=Path)
        source.add_argument("--draft-file", type=Path)
        command.add_argument("--max-words", type=int)

    commands.add_parser(
        "result", help="Read the private output of an OtterDesk request"
    ).add_argument("request_id")
    evaluation = commands.add_parser(
        "evaluate", help="Compare the base and adapter on held-out writing"
    )
    evaluation.add_argument("--limit", type=int)
    evaluation.add_argument("--version")
    review = commands.add_parser("review", help="Score blinded A/B preferences")
    review.add_argument("evaluation_id")
    review.add_argument("preferences", type=Path)
    review.add_argument("--version")
    commands.add_parser(
        "rollback", help="Activate a saved adapter version"
    ).add_argument("version")
    return root


def dispatch(args):
    settings = read_json(args.config)["writing_style"]
    profile = profile_directory(
        args.store or settings["store"], args.profile, create=args.command == "import"
    )
    if args.command == "import":
        if args.folder is None and args.pairs is None:
            raise ValueError("Supply --folder, --pairs, or both.")
        return import_corpus(
            profile,
            args.folder,
            authors=args.author,
            kind=args.kind,
            pairs=args.pairs,
            seed=settings["seed"],
        )
    if args.command == "train":
        if args.steps is not None:
            settings["steps"] = args.steps
        return train_adapter(profile, settings)
    if args.command in {"generate", "queue"}:
        text = read_text(args.instruction_file or args.draft_file, limit=256 * 1024)
        words = settings["max_words"] if args.max_words is None else args.max_words
        draft = args.draft_file is not None
        if args.command == "queue":
            return {
                "request_id": queue_request(profile, text, draft=draft, max_words=words)
            }
        return generate(profile, text, draft=draft, max_words=words)["text"]
    if args.command == "result":
        return request_result(profile, args.request_id)["text"]
    if args.command == "evaluate":
        limit = settings["evaluation_examples"] if args.limit is None else args.limit
        return evaluate(
            profile, limit=limit, max_words=settings["max_words"], version=args.version
        )
    if args.command == "review":
        return record_preferences(
            profile,
            args.evaluation_id,
            read_json(args.preferences),
            version=args.version,
        )
    return rollback(profile, args.version)


def main(argv=None):
    entry = parser()
    args = entry.parse_args(argv)
    try:
        result = dispatch(args)
    except (ValueError, KeyError, OSError, ImportError, RuntimeError) as exc:
        print(f"Writing style: {exc}", file=sys.stderr)
        return 1
    print(
        result
        if isinstance(result, str)
        else json.dumps(result, ensure_ascii=False, indent=2)
    )
    return 0
