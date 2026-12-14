"""Pinned local Gemma model, CUDA admission, and PEFT inference."""

import gc
import os
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

from .prompts import bounded_text, word_limit
from .store import read_json


MODEL_ID = "google/gemma-4-E4B-it"
MODEL_REVISION = "4ecc2ba63bcac23ba4a767fc87025b1450f84c9c"
MODEL_LICENSE = "Apache-2.0"
MIN_GPU_MIB = 65536
CHAT_TEMPLATE = "gemma4"
OFFLINE_ENV = {
    "AXOLOTL_DO_NOT_TRACK": "1",
    "HF_HUB_DISABLE_TELEMETRY": "1",
    "HF_HUB_DISABLE_PROGRESS_BARS": "1",
    "HF_HUB_OFFLINE": "1",
    "HF_DATASETS_OFFLINE": "1",
    "TRANSFORMERS_OFFLINE": "1",
    "WANDB_MODE": "disabled",
}


def require_gpu():
    try:
        import torch
    except ImportError as exc:
        raise RuntimeError(
            "Use the Python environment with NVIDIA CUDA PyTorch and Axolotl."
        ) from exc
    if not torch.version.cuda or not torch.cuda.is_available():
        raise RuntimeError(
            "An NVIDIA CUDA GPU with at least 64 GB of GPU-addressable memory is required."
        )
    device = torch.cuda.get_device_properties(0)
    if device.total_memory < MIN_GPU_MIB * 1024**2:
        raise RuntimeError(
            f"{device.name} reports {device.total_memory / 1024**3:.1f} GiB. Select a single NVIDIA GPU with at least 64 GiB."
        )
    return {
        "name": device.name,
        "memory_bytes": device.total_memory,
        "cuda": torch.version.cuda,
    }


def base_snapshot():
    os.environ.update(OFFLINE_ENV)
    from huggingface_hub import snapshot_download
    from huggingface_hub.errors import LocalEntryNotFoundError

    try:
        snapshot = Path(
            snapshot_download(MODEL_ID, revision=MODEL_REVISION, local_files_only=True)
        )
    except LocalEntryNotFoundError as exc:
        raise RuntimeError(
            "Cache the pinned Gemma checkpoint using the model setup command in the README."
        ) from exc
    config = read_json(snapshot / "config.json")
    if config.get("model_type") != "gemma4" or config.get("architectures") != [
        "Gemma4ForConditionalGeneration"
    ]:
        raise RuntimeError(
            "The cached checkpoint must match the Gemma 4 E4B architecture."
        )
    if not list(snapshot.glob("model*.safetensors")):
        raise RuntimeError(
            "The pinned local Gemma snapshot is missing its safetensors weights."
        )
    return snapshot


def processor_for(snapshot):
    from axolotl.utils.chat_templates.base import get_chat_template
    from transformers import AutoProcessor

    processor = AutoProcessor.from_pretrained(
        str(snapshot), local_files_only=True, trust_remote_code=False
    )
    processor.chat_template = get_chat_template(
        CHAT_TEMPLATE, tokenizer=processor.tokenizer
    )
    return processor


def check_training_tokens(path, processor, sequence_len):
    import json

    with path.open(encoding="utf-8") as rows:
        for line_no, line in enumerate(rows, 1):
            turns = json.loads(line)["messages"]
            full = processor.apply_chat_template(
                turns,
                tokenize=True,
                return_dict=True,
                return_tensors="pt",
                enable_thinking=False,
            )["input_ids"]
            if full.shape[-1] > sequence_len:
                raise ValueError(
                    f"{path.name} example {line_no} exceeds {sequence_len} tokens. Split the source or increase sequence_len."
                )


def adapter_directory(version):
    adapter = version / "adapter"
    config = read_json(adapter / "adapter_config.json")
    if (
        config.get("peft_type") != "LORA"
        or not (adapter / "adapter_model.safetensors").is_file()
    ):
        raise ValueError(
            "The saved version must contain a complete LoRA safetensors adapter."
        )
    return adapter


@dataclass
class LocalGemma:
    model: object
    processor: object

    @classmethod
    @contextmanager
    def load(cls, adapter):
        require_gpu()
        snapshot = base_snapshot()
        import torch
        from peft import PeftModel
        from transformers import Gemma4ForConditionalGeneration

        processor = processor_for(snapshot)
        model = Gemma4ForConditionalGeneration.from_pretrained(
            str(snapshot),
            local_files_only=True,
            use_safetensors=True,
            dtype=torch.bfloat16,
            device_map={"": 0},
            attn_implementation="eager",
        )
        model = PeftModel.from_pretrained(
            model, str(adapter), is_trainable=False, local_files_only=True
        )
        session = cls(model.eval(), processor)
        try:
            yield session
        finally:
            session.model = None
            del model
            gc.collect()
            torch.cuda.empty_cache()

    def without_adapter(self):
        return self.model.disable_adapter()

    def generate(self, prompt, max_words):
        import torch

        limit = word_limit(max_words)
        encoded = self.processor.apply_chat_template(
            [{"role": "user", "content": prompt}],
            tokenize=True,
            return_dict=True,
            return_tensors="pt",
            add_generation_prompt=True,
            enable_thinking=False,
        )
        prompt_tokens = encoded["input_ids"].shape[-1]
        if prompt_tokens > 8192:
            raise ValueError(
                "The writing instruction or draft exceeds 8,192 input tokens. Split it into shorter requests."
            )
        with torch.inference_mode():
            tokens = self.model.generate(
                **encoded.to(self.model.device),
                do_sample=False,
                max_new_tokens=min(2048, 4 * limit + 32),
            )[0][prompt_tokens:]
        return bounded_text(
            self.processor.decode(tokens, skip_special_tokens=True), limit
        )
