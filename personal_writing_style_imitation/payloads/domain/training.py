"""Run Gemma text-only SFT with the installed Axolotl CLI."""

import json
import math
import os
import subprocess
import sys
import time
from importlib.metadata import version
from pathlib import Path
from uuid import uuid4

from .corpus import verified_dataset
from .gemma import (
    CHAT_TEMPLATE,
    MODEL_ID,
    MODEL_LICENSE,
    MODEL_REVISION,
    OFFLINE_ENV,
    LocalGemma,
    adapter_directory,
    base_snapshot,
    check_training_tokens,
    processor_for,
    require_gpu,
)
from .store import (
    activate,
    active_directory,
    private_directory,
    profile_lock,
    read_json,
    write_json,
    write_text,
)


def training_recipe(snapshot, dataset, validation, work, settings, steps):
    split = {
        "type": "chat_template",
        "roles_to_train": ["assistant"],
        "train_on_eos": "turn",
        "train_on_eot": "turn",
    }
    return {
        "base_model": str(snapshot),
        "processor_type": "AutoProcessor",
        "freeze_mm_modules": True,
        "chat_template": CHAT_TEMPLATE,
        "eot_tokens": ["<turn|>"],
        "skip_prepare_dataset": True,
        "remove_unused_columns": False,
        "sample_packing": False,
        "datasets": [{**split, "path": str(dataset)}],
        "test_datasets": [{**split, "path": str(validation)}],
        "val_set_size": 0,
        "dataset_prepared_path": str(work / "prepared"),
        "output_dir": str(work / "adapter"),
        "adapter": "lora",
        "lora_r": 16,
        "lora_alpha": 32,
        "lora_dropout": 0.05,
        # Gemma 4 E4B shares KV layers. Use PEFT's standard LoRA path.
        "lora_mlp_kernel": False,
        "lora_qkv_kernel": False,
        "lora_o_kernel": False,
        "lora_embedding_kernel": False,
        "lora_target_modules": r"model\.language_model\.layers\.\d+\.(?:_checkpoint_wrapped_module\.)?(?:mlp|self_attn)\.(?:up|down|gate|q|k|v|o)_proj",
        "sequence_len": settings["sequence_len"],
        "micro_batch_size": 1,
        "gradient_accumulation_steps": settings["gradient_accumulation_steps"],
        "gradient_checkpointing": True,
        "gradient_checkpointing_kwargs": {"use_reentrant": False},
        "max_steps": steps,
        "num_epochs": 1,
        "optimizer": "adamw_torch",
        "lr_scheduler": "cosine",
        "learning_rate": settings["learning_rate"],
        "warmup_ratio": 0.1 if steps >= 10 else 0.0,
        "max_grad_norm": 0.1,
        "bf16": True,
        "attn_implementation": "eager",
        "seed": settings["seed"],
        "dataset_num_proc": 1,
        "dataloader_num_workers": 0,
        "logging_steps": 1,
        "logging_nan_inf_filter": False,
        "eval_strategy": "steps",
        "eval_on_start": False,
        "eval_steps": steps,
        "save_strategy": "steps",
        "save_steps": steps,
        "save_total_limit": 1,
        "save_only_model": True,
        "save_safetensors": True,
        "trust_remote_code": False,
    }


def _training_metrics(adapter, steps):
    state_path = adapter / f"checkpoint-{steps}" / "trainer_state.json"
    if not state_path.is_file():
        state_path = adapter / "trainer_state.json"
    state = read_json(state_path)
    losses = [row["loss"] for row in state["log_history"] if "loss" in row]
    evaluation_losses = [
        row["eval_loss"] for row in state["log_history"] if "eval_loss" in row
    ]
    if (
        state["global_step"] != steps
        or not losses
        or not evaluation_losses
        or not all(math.isfinite(loss) for loss in losses + evaluation_losses)
    ):
        raise RuntimeError(
            "Axolotl did not produce the expected steps and finite training and validation loss."
        )
    return {"steps": steps, "train_loss": losses, "validation_loss": evaluation_losses}


def _run_supervised(command, *, env, cwd, log, timeout):
    """Run a command that can't outlive this process, even after SIGKILL."""
    supervisor = Path(__file__).with_name("supervise.py")
    # Leaving this block closes the supervisor's input, which stops the command.
    with subprocess.Popen(
        [sys.executable, "-I", str(supervisor), *command],
        env=env,
        cwd=cwd,
        stdin=subprocess.PIPE,
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    ) as process:
        code = process.wait(timeout=timeout)
    if code:
        raise subprocess.CalledProcessError(code, command)


def _run_axolotl(binary, snapshot, train, validation, work, settings, steps):
    import yaml

    config = work / "train.yml"
    write_text(
        config,
        yaml.safe_dump(
            training_recipe(snapshot, train, validation, work, settings, steps)
        ),
    )
    env = {
        **os.environ,
        **OFFLINE_ENV,
        "HF_DATASETS_CACHE": str(work / "datasets-cache"),
        "CUDA_VISIBLE_DEVICES": os.environ.get("CUDA_VISIBLE_DEVICES", "0").split(",")[
            0
        ],
        "TOKENIZERS_PARALLELISM": "false",
    }
    timeout = settings["timeout_seconds"]
    started = time.monotonic()
    command = [str(binary), "train", str(config), "--launcher", "python"]
    try:
        with (work / "axolotl.log").open("x", encoding="utf-8") as log:
            _run_supervised(command, env=env, cwd=work, log=log, timeout=timeout)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as exc:
        raise RuntimeError(
            f"Axolotl training did not complete. See the private log at {work / 'axolotl.log'}."
        ) from exc
    result = _training_metrics(adapter_directory(work), steps)
    result["elapsed_seconds"] = round(time.monotonic() - started, 2)
    return result


def _smoke_split(source, destination):
    with source.open(encoding="utf-8") as stream:
        rows = [line for _, line in zip(range(4), stream)]
    write_text(destination, "".join(rows))
    return json.loads(rows[0])["messages"][0]["content"]


def train_adapter(profile, settings, *, origin="manual", compare=None):
    """Train on the active corpus and activate the adapter.

    `compare` receives the new version's directory and can keep the active one.
    """
    gpu = require_gpu()
    binary = Path(sys.executable).with_name("axolotl")
    if not binary.is_file():
        raise RuntimeError("Install the Axolotl CLI in the active Python environment.")
    steps = settings["steps"]
    if type(steps) is not int or steps < 1:
        raise ValueError("Training steps must be a positive integer.")
    snapshot = base_snapshot()
    with profile_lock(profile):
        dataset = verified_dataset(profile)
        train = dataset / "train.jsonl"
        validation = dataset / "validation.jsonl"
        processor = processor_for(snapshot)
        for path in (train, validation):
            check_training_tokens(path, processor, settings["sequence_len"])
        del processor

        versions = private_directory(profile / "versions", create=True)
        work = private_directory(versions / uuid4().hex, create=True)
        smoke = private_directory(work / "smoke", create=True)
        smoke_train = smoke / "train.jsonl"
        smoke_validation = smoke / "validation.jsonl"
        prompt = _smoke_split(train, smoke_train)
        _smoke_split(validation, smoke_validation)
        smoke_settings = {**settings, "gradient_accumulation_steps": 1}
        metrics = _run_axolotl(
            binary, snapshot, smoke_train, smoke_validation, smoke, smoke_settings, 1
        )
        with LocalGemma.load(adapter_directory(smoke)) as model:
            if not model.generate(prompt, 16):
                raise RuntimeError(
                    "The smoke adapter loaded but did not generate a usable response."
                )

        trained = _run_axolotl(
            binary, snapshot, train, validation, work, settings, steps
        )
        comparison = compare(work) if compare else {"accepted": True}
        metadata = {
            "adapter": work.name,
            "dataset": dataset.name,
            "base_model": MODEL_ID,
            "revision": MODEL_REVISION,
            "license": MODEL_LICENSE,
            "gpu": gpu,
            "axolotl": version("axolotl"),
            "transformers": version("transformers"),
            "smoke": metrics,
            "training": trained,
            "origin": origin,
            "comparison": comparison,
            "created_at": int(time.time()),
        }
        write_json(work / "model.json", metadata)
        if comparison["accepted"]:
            activate(profile, "versions", work.name)
    return metadata


def rollback(profile, version_id):
    with profile_lock(profile):
        target = active_directory(profile, "versions", version_id)
        metadata = read_json(target / "model.json")
        adapter_directory(target)
        if metadata["adapter"] != version_id or metadata["revision"] != MODEL_REVISION:
            raise ValueError(
                "The requested adapter does not match this profile's model revision."
            )
        activate(profile, "versions", version_id)
    return metadata
