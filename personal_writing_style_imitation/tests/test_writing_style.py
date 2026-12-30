import json
import mailbox
import sys
import tempfile
import unittest
from contextlib import nullcontext
from email.message import EmailMessage
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from payloads.domain import (
    corpus,
    evaluation,
    folder,
    gemma,
    training,
    writing,
)
from payloads.domain.prompts import bounded_text, writing_prompt
from payloads.domain.store import (
    activate,
    active_directory,
    private_directory,
    profile_directory,
    read_json,
    write_json,
)


class WritingStyleTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.profile = profile_directory(self.root / "private", "writer", create=True)
        self.source = self.root / "samples"
        self.source.mkdir()

    def documents(self):
        for index in range(4):
            text = f"Fixture {index} has a distinct target and no real personal data."
            (self.source / f"document-{index}.md").write_text(text)

    def mock_adapter(self, version, dataset):
        versions = private_directory(self.profile / "versions", create=True)
        root = private_directory(versions / version, create=True)
        self.adapter_files(root)
        write_json(
            root / "model.json",
            {
                "adapter": version,
                "revision": gemma.MODEL_REVISION,
                "dataset": dataset,
            },
        )
        return root

    def adapter_files(self, root):
        path = root / "adapter"
        path.mkdir()
        write_json(path / "adapter_config.json", {"peft_type": "LORA"})
        (path / "adapter_model.safetensors").write_bytes(b"opaque test fixture")

    def test_mbox_filters_other_authors_threads_and_quotes(self):
        archive_path = self.source / "archive.mbox"
        archive = mailbox.mbox(archive_path)
        for sender, subject, body in (
            (
                "me@example.com",
                "Status",
                "First local fixture.\n\nOn Tuesday, a person wrote:\n> Older message",
            ),
            (
                "ME@example.com",
                "Re: Status",
                "<p>Second local fixture.</p><div class='gmail_quote'><div>Old reply</div><p>More quoted text</p></div>",
            ),
            ("other@example.com", "Incoming", "Inbound content."),
        ):
            message = EmailMessage()
            message["From"] = sender
            message["Subject"] = subject
            message.set_content(
                body, subtype="html" if body.startswith("<p>") else "plain"
            )
            archive.add(message)
        archive.close()
        with self.assertRaisesRegex(ValueError, "--author"):
            list(folder.mail_samples(archive_path, set()))
        samples = list(folder.mail_samples(archive_path, {"me@example.com"}))
        self.assertEqual(
            [sample.text for sample in samples],
            ["First local fixture.", "Second local fixture."],
        )
        self.assertEqual(samples[0].group, samples[1].group)

    def test_import_stable_revisions_and_separate_splits(self):
        self.documents()
        copy = next(self.source.iterdir())
        (self.source / "copy.txt").write_text(copy.read_text())
        pairs = self.root / "pairs.jsonl"
        pairs.write_text(
            json.dumps(
                {
                    "draft": "Fixture revision before.",
                    "final": "Fixture revision after.",
                }
            )
            + "\n"
        )
        first = corpus.import_corpus(self.profile, self.source, pairs=pairs)
        self.assertEqual(
            first, corpus.import_corpus(self.profile, self.source, pairs=pairs)
        )
        dataset = active_directory(self.profile, "datasets")
        splits = [
            set((dataset / f"{split}.jsonl").read_text().splitlines())
            for split in corpus.SPLITS
        ]
        self.assertEqual(sum(map(len, splits)), 5)
        self.assertEqual(len(set.union(*splits)), 5)
        revision = next(
            line for line in set.union(*splits) if "Fixture revision after." in line
        )
        self.assertIn("Revise the draft", revision)
        self.assertIn("Fixture revision before.", revision)

    def test_copied_passages_join_source_groups(self):
        shared = " ".join(f"fragment{index}" for index in range(26))
        samples = [
            corpus.Sample(f"First fixture {shared} first ending.", "first", "writing"),
            corpus.Sample(
                f"Second fixture {shared} second ending.", "second", "writing"
            ),
            corpus.Sample("A different short fixture.", "third", "writing"),
        ]
        with self.assertRaisesRegex(ValueError, "three independent groups"):
            corpus.split_samples(samples, 42)

    def test_modified_holdout_is_rejected(self):
        self.documents()
        corpus.import_corpus(self.profile, self.source)
        dataset = active_directory(self.profile, "datasets")
        with (dataset / "test.jsonl").open("a") as stream:
            stream.write("{}\n")
        with self.assertRaisesRegex(ValueError, "snapshot has changed"):
            corpus.verified_dataset(self.profile)

    def test_segmentation_preserves_words_from_long_samples(self):
        tokens = ("x " * 1100).split()
        chunks = list(corpus.segments(" ".join(tokens)))
        self.assertEqual([word for chunk in chunks for word in chunk.split()], tokens)
        self.assertTrue(all(len(chunk.split()) <= 500 for chunk in chunks))

    def test_documents_use_local_existing_converter(self):
        with patch.dict(
            sys.modules,
            {
                "mn_docs_to_markdown_skill": SimpleNamespace(
                    convert_with_markitdown=lambda source: source.suffix
                ),
            },
        ):
            for suffix in (".pdf", ".docx"):
                file = self.source / ("fixture" + suffix)
                file.write_bytes(b"non-personal fixture")
                self.assertEqual(folder.document_text(file), suffix)

    def test_gpu_requires_cuda_and_per_device_capacity(self):
        torch = SimpleNamespace(
            version=SimpleNamespace(cuda=None),
            cuda=SimpleNamespace(
                is_available=lambda: True, get_device_properties=lambda _: device
            ),
        )
        device = SimpleNamespace(name="test NVIDIA device", total_memory=48 * 1024**3)
        with patch.dict(sys.modules, {"torch": torch}):
            with self.assertRaisesRegex(RuntimeError, "64 GB"):
                gemma.require_gpu()
            torch.version.cuda = "13.0"
            with self.assertRaisesRegex(RuntimeError, "64 GiB"):
                gemma.require_gpu()
            device.total_memory = 64 * 1024**3
            self.assertEqual(gemma.require_gpu()["memory_bytes"], 64 * 1024**3)

    def test_prompt_and_strict_word_cap(self):
        self.assertEqual(bounded_text("A—b!  C?\nD.", 2), "A—b!  C?")
        self.assertEqual(len(bounded_text("word " * 801, 500).split()), 500)
        prompt = writing_prompt(
            "Fixture name: Pat. Amount: 5.", draft=True, max_words=120
        )
        self.assertIn("at most 120 words", prompt)
        self.assertIn("Preserve the supplied facts, names and meaning", prompt)
        with self.assertRaises(ValueError):
            writing_prompt("test", max_words=501)

    def test_training_promotes_only_a_verified_adapter_and_can_roll_back(self):
        self.documents()
        dataset = corpus.import_corpus(self.profile, self.source)["dataset"]
        self.mock_adapter("previous", dataset)
        activate(self.profile, "versions", "previous")
        settings = {
            "steps": 2,
            "sequence_len": 256,
            "gradient_accumulation_steps": 1,
            "timeout_seconds": 30,
            "learning_rate": 0.0001,
            "seed": 42,
        }

        def run(_binary, _snapshot, _train, _validation, work, _settings, steps):
            self.adapter_files(work)
            return {"steps": steps, "train_loss": [0.2], "validation_loss": [0.3]}

        (self.root / "axolotl").touch()
        with (
            patch.object(
                training, "require_gpu", return_value={"memory_bytes": 64 * 1024**3}
            ),
            patch.object(sys, "executable", str(self.root / "python")),
            patch.object(training, "base_snapshot", return_value=self.root),
            patch.object(training, "processor_for"),
            patch.object(training, "check_training_tokens"),
            patch.object(training, "version", return_value="test-version"),
            patch.object(
                training.LocalGemma,
                "load",
                return_value=nullcontext(SimpleNamespace(generate=lambda *_: "test")),
            ),
            patch.object(
                training,
                "_run_axolotl",
                side_effect=RuntimeError("training fixture fails"),
            ) as launch,
        ):
            with self.assertRaisesRegex(RuntimeError, "fixture fails"):
                training.train_adapter(self.profile, settings)
            self.assertEqual(
                active_directory(self.profile, "versions").name, "previous"
            )
            launch.side_effect = run
            metadata = training.train_adapter(self.profile, settings)
        self.assertEqual(
            active_directory(self.profile, "versions").name, metadata["adapter"]
        )
        self.assertEqual(metadata["dataset"], dataset)
        self.assertEqual(
            training.rollback(self.profile, "previous")["adapter"], "previous"
        )

    def test_train_recipe_uses_local_assistant_labels_and_eval_split(self):
        settings = {
            "sequence_len": 64,
            "gradient_accumulation_steps": 1,
            "learning_rate": 0.001,
            "seed": 1,
        }
        recipe = training.training_recipe(
            self.root,
            self.root / "train",
            self.root / "validation",
            self.root,
            settings,
            2,
        )
        self.assertEqual(recipe["adapter"], "lora")
        self.assertEqual(recipe["datasets"][0]["roles_to_train"], ["assistant"])
        self.assertEqual(
            recipe["test_datasets"][0]["path"], str(self.root / "validation")
        )
        self.assertEqual(recipe["val_set_size"], 0)
        self.assertTrue(recipe["freeze_mm_modules"])
        for field in (
            "lora_mlp_kernel",
            "lora_qkv_kernel",
            "lora_o_kernel",
            "lora_embedding_kernel",
        ):
            self.assertFalse(recipe[field])

    def test_queue_binds_adapter_version_and_reuses_result(self):
        self.mock_adapter("first", "dataset")
        self.mock_adapter("second", "dataset")
        activate(self.profile, "versions", "first")
        key = writing.queue_request(
            self.profile, "Fixture instruction", draft=False, max_words=2
        )
        activate(self.profile, "versions", "second")
        with patch.object(
            writing.LocalGemma,
            "load",
            return_value=nullcontext(
                SimpleNamespace(generate=lambda *_: "One two three.")
            ),
        ) as load:
            first = writing.process_request(self.profile, key)
            self.assertEqual(first, writing.process_request(self.profile, key))
            load.assert_called_once_with(
                self.profile / "versions" / "first" / "adapter"
            )
        self.assertEqual(first, {"adapter": "first", "text": "One two", "words": 2})
        self.assertEqual(writing.request_result(self.profile, key), first)

    def test_the_store_is_found_when_home_is_the_worker_workspace(self):
        account = SimpleNamespace(pw_dir=str(self.root))
        with (
            patch.dict("os.environ", {"HOME": "/worker/job"}),
            patch("payloads.domain.store.pwd.getpwuid", return_value=account),
        ):
            self.assertEqual(profile_directory("~/private", "writer"), self.profile)

    def test_a_simulated_run_leaves_the_request_for_the_real_writer(self):
        from payloads.domain import host_operation

        root = self.mock_adapter("adapter-one", "data")
        activate(self.profile, "versions", root.name)
        key = writing.queue_request(
            self.profile, "Announce the fair.", draft=False, max_words=20
        )
        committed = {}
        block = SimpleNamespace(
            check=lambda: None,
            store=SimpleNamespace(
                commit=lambda name, value, *, kind: committed.update({name: value})
            ),
        )
        config = {"writing_style": {"store": str(self.root / "private")}}
        with (
            patch.object(host_operation, "load_runtime_config", return_value=config),
            patch.object(host_operation, "fake_llm_mode_enabled", return_value=True),
            patch.object(
                writing.LocalGemma, "load", side_effect=AssertionError("loaded")
            ),
        ):
            result = host_operation.generate_writing(
                block, {"profile": "writer", "request_id": key}
            )["result"]
        self.assertEqual(result["adapter"], "adapter-one")
        self.assertTrue(result["simulated"])
        self.assertEqual(committed["writing-receipt.json"], result)
        self.assertFalse((self.profile / "requests" / f"{key}.result.json").exists())

    def test_evaluation_keeps_original_holdout_and_reads_blind_preferences(self):
        self.documents()
        dataset = corpus.import_corpus(self.profile, self.source)["dataset"]
        trained = self.mock_adapter("version", dataset)
        activate(self.profile, "versions", "version")
        (self.source / "new.txt").write_text(
            "Another local fixture typed after training."
        )
        corpus.import_corpus(self.profile, self.source)
        prompts = []

        def respond(prompt, cap):
            prompts.append((prompt, cap))
            return "Local fixture."

        with patch.object(
            evaluation.LocalGemma,
            "load",
            return_value=nullcontext(
                SimpleNamespace(generate=respond, without_adapter=nullcontext)
            ),
        ):
            result = evaluation.evaluate(self.profile, limit=1, max_words=100)
        self.assertEqual(result["dataset"], dataset)
        self.assertEqual(prompts[0], prompts[1])
        directory = trained / "evaluations" / result["evaluation"]
        key = read_json(directory / "blind-key.json")
        self.assertNotIn("tuned", read_json(directory / "blind-review.json")[0])
        votes = evaluation.record_preferences(
            self.profile, result["evaluation"], {"1": key["1"]}
        )
        self.assertEqual(votes["votes"], {"base": 0, "tuned": 1, "ties": 0})


if __name__ == "__main__":
    unittest.main()
