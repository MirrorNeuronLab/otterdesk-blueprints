import os
import random
import stat
import sys
import tempfile
import unittest
from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from payloads.domain import cli, corpus, evaluation, folder, gemma, learning, writing
from payloads.domain.passages import remember_generated, without_generated
from payloads.domain.store import (
    activate,
    active_directory,
    private_directory,
    profile_directory,
    profile_lock,
    read_json,
    write_json,
)


SETTINGS = {
    "evaluation_examples": 5,
    "gradient_accumulation_steps": 4,
    "keep_adapters": 2,
    "learn_after_words": 200,
    "learn_every_minutes": 30,
    "learn_tolerance": 0.02,
    "max_words": 100,
    "seed": 42,
    "settle_seconds": 60,
    "steps": 3,
}


def prose(name, words=60):
    chosen = random.Random(name)
    return " ".join(f"word{chosen.randrange(10**6)}" for _ in range(words))


class LearningTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.profile = profile_directory(self.root / "private", "writer", create=True)
        self.source = self.root / "writing"
        self.source.mkdir()
        self.trained = []

    def write(self, name, text=None, *, age=3600):
        path = self.source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(prose(name) if text is None else text)
        changed = path.stat().st_mtime - age
        os.utime(path, (changed, changed))
        return path

    def read(self, settle_seconds=60):
        return folder.read_folder(
            self.profile, self.source, [], "writing", settle_seconds=settle_seconds
        )

    def adapter(self, name, **details):
        versions = private_directory(self.profile / "versions", create=True)
        root = private_directory(versions / name, create=True)
        (root / "adapter").mkdir()
        write_json(root / "adapter" / "adapter_config.json", {"peft_type": "LORA"})
        (root / "adapter" / "adapter_model.safetensors").write_bytes(b"fixture")
        model = {
            "adapter": name,
            "revision": gemma.MODEL_REVISION,
            "dataset": "none",
            "created_at": len(self.trained),
            **details,
        }
        write_json(root / "model.json", model)
        return root, model

    def train(self, accepted=True):
        """Stand in for GPU training with the active corpus."""

        def run(profile, settings, *, origin, compare):
            name = f"adapter-{len(self.trained)}"
            self.trained.append(settings["steps"])
            _, model = self.adapter(
                name,
                dataset=active_directory(profile, "datasets").name,
                origin=origin,
                comparison={"accepted": accepted},
            )
            if accepted:
                activate(profile, "versions", name)
            return model

        return patch.object(learning, "train_adapter", side_effect=run)

    def learn(self, **options):
        return learning.learn(self.profile, SETTINGS, **options)

    def learn_without_training(self):
        return learning.learn(self.profile, {**SETTINGS, "learn_after_words": 10**6})

    def test_only_changed_files_are_read_again(self):
        self.write("notes/a.txt")
        self.write("b.md")
        with patch.object(
            folder, "document_text", side_effect=folder.document_text
        ) as reader:
            first, report = self.read()
            self.assertEqual((report["read"], reader.call_count), (2, 2))
            self.assertEqual(self.read()[0], first)
            self.assertEqual(reader.call_count, 2)
            self.write("b.md", "A new version of the note.", age=1800)
            self.assertIn("A new version of the note.", [s.text for s in self.read()[0]])
            self.assertEqual(reader.call_count, 3)
        (self.source / "b.md").unlink()
        self.assertEqual(len(self.read()[0]), 1)
        self.assertEqual(len(list((self.profile / "extracts").iterdir())), 1)

    def test_files_in_progress_and_broken_files_keep_their_last_text(self):
        self.write("draft.txt", "The settled text.")
        self.write("broken.txt", "Readable at first.")
        self.read()
        self.write("draft.txt", "Half a sent", age=0)
        self.write("new.txt", "Just started", age=0)
        (self.source / "broken.txt").write_bytes(b"\xff\xfe\x00broken")
        os.utime(self.source / "broken.txt", (1, 1))
        samples, report = self.read()
        self.assertEqual(
            {sample.text for sample in samples},
            {"The settled text.", "Readable at first."},
        )
        self.assertEqual(report["waiting"], ["draft.txt", "new.txt"])
        self.assertEqual([row["file"] for row in report["problems"]], ["broken.txt"])

    def test_hidden_and_unsupported_files_are_not_learned(self):
        for name in (".git/config.txt", "~$letter.docx", ".draft.txt"):
            self.write(name)
        self.write("sheet.xlsx")
        self.assertEqual(
            self.read(),
            (
                [],
                {
                    "read": 0,
                    "waiting": [],
                    "problems": [],
                    "unsupported": {".xlsx": 1},
                },
            ),
        )

    def test_older_office_formats_go_through_libreoffice(self):
        letter = self.write("letter.doc", "binary")
        with patch.object(folder.shutil, "which", return_value=None):
            self.assertIn("LibreOffice", self.read()[1]["problems"][0]["reason"])
        office = self.root / "soffice"
        office.write_text(
            '#!/bin/sh\nwhile [ $# -gt 1 ]; do [ "$1" = --outdir ] && out="$2"; shift; done\n'
            'name=$(basename "$1"); cp "$1" "$out/${name%.*}.docx"\n'
        )
        office.chmod(office.stat().st_mode | stat.S_IXUSR)
        converter = SimpleNamespace(
            convert_with_markitdown=lambda path: f"{path.name} {path.read_text()}"
        )
        with (
            patch.object(folder.shutil, "which", return_value=str(office)),
            patch.dict(sys.modules, {"mn_docs_to_markdown_skill": converter}),
        ):
            self.assertEqual(folder.document_text(letter), "letter.docx binary")
            office.write_text("#!/bin/sh\nexit 0\n")
            with self.assertRaisesRegex(RuntimeError, "could not convert"):
                folder.document_text(letter)

    def test_trained_writing_never_becomes_held_out_as_the_folder_grows(self):
        def targets():
            directory = active_directory(self.profile, "datasets")
            return {
                split: set((directory / f"{split}.jsonl").read_text().splitlines())
                for split in corpus.SPLITS
            }

        for index in range(6):
            self.write(f"{index}.txt")
        corpus.import_corpus(self.profile, self.source)
        before = targets()
        for index in range(6, 60):
            self.write(f"{index}.txt")
        corpus.import_corpus(self.profile, self.source)
        after = targets()
        for split in corpus.SPLITS:
            self.assertLessEqual(before[split], after[split])
        self.assertEqual([len(after[s]) for s in corpus.SPLITS], [48, 6, 6])
        # Renaming a file and checking again changes nothing.
        (self.source / "3.txt").rename(self.source / "renamed.txt")
        corpus.import_corpus(self.profile, self.source)
        self.assertEqual(targets(), after)

    def test_a_deleted_holdout_is_replaced(self):
        for index in range(5):
            self.write(f"{index}.txt")
        corpus.import_corpus(self.profile, self.source)
        held_out = (
            active_directory(self.profile, "datasets") / "validation.jsonl"
        ).read_text()
        for path in self.source.iterdir():
            if path.read_text().split()[-1] in held_out:
                path.unlink()
        receipt = corpus.import_corpus(self.profile, self.source)
        self.assertEqual(
            receipt["examples"], {"train": 2, "validation": 1, "test": 1}
        )

    def test_the_models_own_writing_is_left_out_until_it_is_reworked(self):
        output = prose("generated", 120)
        remember_generated(self.profile, output)
        words = output.split()

        def sample(text, **details):
            return corpus.Sample(text, "group", "writing", **details)

        copied = sample(output.upper())
        signed = sample("Hello all. " + output + " Best, Pat")
        reworked = sample(" ".join(words[:30]) + " " + prose("my own", 90))
        pair = sample(output, draft="An authentic draft.")
        self.assertEqual(
            without_generated(self.profile, [copied, signed, reworked, pair]),
            [reworked, pair],
        )

    def test_an_answered_request_saved_in_the_folder_is_not_learned(self):
        for index in range(4):
            self.write(f"{index}.txt")
        self.adapter("active")
        activate(self.profile, "versions", "active")
        key = writing.queue_request(self.profile, "Write.", draft=False, max_words=90)
        model = SimpleNamespace(generate=lambda *_: prose("output"))
        with patch.object(writing.LocalGemma, "load", return_value=nullcontext(model)):
            result = writing.process_request(self.profile, key)
        self.write("saved.txt", result["text"])
        learning.set_source(self.profile, self.source)
        report = self.learn_without_training()
        self.assertEqual(report["generated_left_out"], 1)
        self.assertEqual(sum(report["examples"].values()), 4)

    def test_learning_waits_for_enough_writing_then_trains_once(self):
        learning.set_source(self.profile, self.source)
        self.write("0.txt")
        with self.train():
            self.assertEqual(self.learn()["outcome"], "waiting")
            for index in range(1, 3):
                self.write(f"{index}.txt")
            report = self.learn()
            self.assertEqual((report["outcome"], report["changed_words"]), ("waiting", 180))
            self.write("3.txt")
            report = self.learn()
            self.assertEqual((report["outcome"], report["adapter"]), ("learned", "adapter-0"))
            self.assertEqual(self.learn()["changed_words"], 0)
            self.write("3.txt", prose("3.txt") + "\n\nOne more line.")
            self.assertEqual(self.learn()["changed_words"], 3)
            self.assertEqual(len(self.trained), 1)
            self.assertEqual(self.learn(now=True)["adapter"], "adapter-1")

    def test_training_covers_every_example(self):
        self.assertEqual(learning.training_steps(SETTINGS, 8), 3)
        self.assertEqual(learning.training_steps(SETTINGS, 41), 11)

    def test_a_worse_adapter_does_not_replace_the_active_one(self):
        learning.set_source(self.profile, self.source)
        for index in range(4):
            self.write(f"{index}.txt")
        with self.train():
            self.learn()
        for index in range(4, 8):
            self.write(f"{index}.txt")
        with self.train(accepted=False):
            report = self.learn()
            self.assertEqual(
                (report["outcome"], report["adapter"], report["trained"]),
                ("kept_previous", "adapter-0", "adapter-1"),
            )
            # The same writing isn't tried again.
            self.assertEqual(self.learn()["outcome"], "waiting")
        self.assertEqual(len(self.trained), 2)

    def test_failed_training_is_retried_then_waits_for_new_writing(self):
        learning.set_source(self.profile, self.source)
        for index in range(4):
            self.write(f"{index}.txt")
        with patch.object(
            learning, "train_adapter", side_effect=RuntimeError("GPU is busy")
        ) as train:
            for _ in range(3):
                with self.assertRaisesRegex(RuntimeError, "GPU is busy"):
                    self.learn()
            self.assertEqual(self.learn()["outcome"], "waiting")
            self.assertEqual(train.call_count, 3)
            self.assertEqual(
                learning.status(self.profile)["last_check"]["last_failure"],
                "GPU is busy",
            )
        for index in range(4, 8):
            self.write(f"{index}.txt")
        with self.train():
            self.assertEqual(self.learn()["outcome"], "learned")

    def test_retention_keeps_adapters_that_are_still_needed(self):
        for index in range(4):
            self.write(f"{index}.txt")
        corpus.import_corpus(self.profile, self.source)
        dataset = active_directory(self.profile, "datasets").name
        for name, origin in (
            ("manual", "manual"),
            ("active", "learning"),
            ("queued", "learning"),
            ("evaluated", "learning"),
            ("old", "learning"),
            ("recent-1", "learning"),
            ("recent-2", "learning"),
        ):
            self.adapter(name, origin=origin, dataset=dataset)
            self.trained.append(name)
        private_directory(self.profile / "versions/evaluated/evaluations", create=True)
        activate(self.profile, "versions", "queued")
        writing.queue_request(self.profile, "Write.", draft=False, max_words=9)
        activate(self.profile, "versions", "active")
        private_directory(self.profile / "datasets" / "unused", create=True)
        learning.prune(self.profile, 2, None)
        self.assertEqual(
            {path.name for path in (self.profile / "versions").iterdir()},
            {"manual", "active", "queued", "evaluated", "recent-1", "recent-2"},
        )
        self.assertEqual(
            [path.name for path in (self.profile / "datasets").iterdir()], [dataset]
        )

    def test_comparison_uses_validation_and_rejects_a_broken_candidate(self):
        for index in range(4):
            self.write(f"{index}.txt")
        corpus.import_corpus(self.profile, self.source)
        dataset = active_directory(self.profile, "datasets")
        candidate, _ = self.adapter("candidate")
        limits = {"limit": 5, "max_words": 100, "tolerance": 0.02}

        def compare():
            return evaluation.compare_with_active(
                self.profile, dataset, candidate, **limits
            )

        self.assertEqual(compare(), {"accepted": True})
        self.adapter("current")
        activate(self.profile, "versions", "current")
        answer = evaluation.held_out_turns(dataset, "validation", 1)[0][1]["content"]
        replies = {"candidate": answer, "current": "Off! Topic!"}

        def load(adapter):
            reply = replies[adapter.parent.name]
            return nullcontext(SimpleNamespace(generate=lambda *_: reply))

        with patch.object(evaluation.LocalGemma, "load", side_effect=load):
            self.assertTrue(compare()["accepted"])
            replies["candidate"], replies["current"] = replies["current"], answer
            self.assertFalse(compare()["accepted"])
        (candidate / "adapter" / "adapter_model.safetensors").unlink()
        with self.assertRaisesRegex(ValueError, "complete LoRA"):
            compare()

    def test_watching_continues_after_a_failure_and_reports_changes(self):
        results = [
            {"outcome": "waiting", "checked_at": 1},
            {"outcome": "waiting", "checked_at": 2},
            OSError("The folder is offline."),
            {"outcome": "learned", "checked_at": 4},
        ]
        pauses, reports = [], []

        def sleep(seconds):
            pauses.append(seconds)
            if len(pauses) == len(results):
                raise KeyboardInterrupt

        with (
            patch.object(learning, "learn", side_effect=results) as learn,
            self.assertRaises(KeyboardInterrupt),
        ):
            learning.watch(
                self.profile, SETTINGS, reports.append, now=True, sleep=sleep
            )
        self.assertEqual(
            [report["outcome"] for report in reports], ["waiting", "failed", "learned"]
        )
        self.assertEqual(pauses, [1800] * 4)
        self.assertEqual(
            [call.kwargs["now"] for call in learn.call_args_list],
            [True, False, False, False],
        )

    def test_unsafe_sources_and_a_second_learner_are_refused(self):
        with self.assertRaisesRegex(ValueError, "outside the writing folder"):
            learning.set_source(self.profile, self.root)
        with self.assertRaisesRegex(ValueError, "--folder"):
            self.learn()
        with profile_lock(self.profile, ".learning.lock"):
            with self.assertRaisesRegex(ValueError, "already learning"):
                self.learn()

    def test_the_command_line_remembers_the_folder(self):
        for index in range(4):
            self.write(f"{index}.txt")
        base = ["--store", str(self.root / "private"), "--profile", "writer"]
        with self.train(), patch.object(cli, "print_result") as shown:
            settings = {"writing_style": SETTINGS}
            write_json(self.root / "config.json", settings)
            base += ["--config", str(self.root / "config.json")]
            self.assertEqual(
                cli.main([*base, "learn", "--folder", str(self.source)]), 0
            )
            self.assertEqual(cli.main([*base, "learn"]), 0)
            self.assertEqual(cli.main([*base, "status"]), 0)
        outcomes = [call.args[0] for call in shown.call_args_list]
        self.assertEqual(outcomes[0]["outcome"], "learned")
        self.assertEqual(outcomes[1]["outcome"], "waiting")
        self.assertEqual(outcomes[2]["source"]["folder"], str(self.source))
        self.assertEqual(outcomes[2]["last_check"], outcomes[1])


if __name__ == "__main__":
    unittest.main()
