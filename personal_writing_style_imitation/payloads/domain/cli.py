"""Local authoring and operation of a per-writer adapter."""

import argparse
import json
import sys
from pathlib import Path

from .corpus import KINDS, import_corpus
from .evaluation import evaluate, record_preferences
from .learning import learn, set_source, status, watch
from .passages import remember_generated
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
    learning = commands.add_parser(
        "learn", help="Check the writing folder and train when enough has changed"
    )
    for command in (intake, learning):
        command.add_argument("--folder", type=Path)
        command.add_argument(
            "--pairs", type=Path, help="JSONL with authentic draft and final fields"
        )
        command.add_argument(
            "--author",
            action="append",
            default=[],
            help="Outgoing email address; repeat for aliases",
        )
        command.add_argument("--kind", choices=KINDS, default="writing")
    learning.add_argument(
        "--watch", action="store_true", help="Keep checking until stopped"
    )
    learning.add_argument(
        "--now", action="store_true", help="Train even if little has changed"
    )
    commands.add_parser("status", help="Show the source and the last learning check")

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


def print_result(result):
    print(
        result
        if isinstance(result, str)
        else json.dumps(result, ensure_ascii=False, indent=2),
        flush=True,
    )


def start_learning(profile, args, settings):
    if args.folder is not None or args.pairs is not None:
        set_source(
            profile, args.folder, authors=args.author, kind=args.kind, pairs=args.pairs
        )
    elif args.author or args.kind != "writing":
        raise ValueError("Supply --folder or --pairs with --author and --kind.")
    if not args.watch:
        return learn(profile, settings, now=args.now)
    try:
        watch(profile, settings, print_result, now=args.now)
    except KeyboardInterrupt:
        return "Stopped learning."


def dispatch(args):
    settings = read_json(args.config)["writing_style"]
    profile = profile_directory(
        args.store or settings["store"], args.profile, create=args.command in {"import", "learn"}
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
    if args.command == "learn":
        return start_learning(profile, args, settings)
    if args.command == "status":
        return status(profile)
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
        written = generate(profile, text, draft=draft, max_words=words)["text"]
        remember_generated(profile, written)
        return written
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
    print_result(result)
    return 0
