# Personal Writing-Style Imitation

Train a separate Gemma 4 E4B instruction-tuned LoRA adapter from writing supplied by one person. Generate from an instruction or revise a draft. The output limit is 500 words and can be set lower per request.

## Set up the GPU host

Use Linux, Python 3.12, and one NVIDIA CUDA GPU with at least 64 GiB of CUDA-addressable memory. On a supported CUDA 13 host, install the Axolotl runtime in its own Python environment. [Axolotl installation](https://docs.axolotl.ai/docs/installation.html)

```bash
uv venv --python 3.12
source .venv/bin/activate
UV_TORCH_BACKEND=cu130 uv pip install 'axolotl==0.21.1'
hf download google/gemma-4-E4B-it \
  --revision 4ecc2ba63bcac23ba4a767fc87025b1450f84c9c \
  --include '*.json' '*.jinja' '*.safetensors' 'tokenizer.model'
```

Gemma 4 E4B is instruction-tuned under Apache-2.0. Its multimodal wrapper uses a text-only SFT recipe with frozen vision and audio modules. The download command prefetches public weights. Training, generation, and evaluation use the local cache with telemetry disabled. [Model card](https://huggingface.co/google/gemma-4-E4B-it) · [Axolotl Gemma 4 recipe](https://docs.axolotl.ai/docs/models/gemma4.html)

Install the repository’s `mirrorneuron-docs-to-markdown-skill` in the same environment for PDF text and DOCX. Scanned PDFs need a local text layer before import. Set run defaults in [config/default.json](config/default.json).

## Import, train, and write

```bash
python writing_style.py --profile me import --folder ~/private/writing \
  --author writer@example.com
python writing_style.py --profile me train
python writing_style.py --profile me generate --draft-file ~/private/draft.txt --max-words 250
python writing_style.py --profile me evaluate
```

Use `--instruction-file` for new writing. Import TXT, Markdown, PDF, DOCX, or mbox from a folder that contains the author’s own writing. Use `--kind` to label articles, social posts, messages, or other samples. Supply each outgoing mail alias with `--author`. The importer drops incoming and quoted mail, groups related text, and requires at least three independent groups for training, validation, and testing.

To include authentic revisions, pass `--pairs path/to/pairs.jsonl`. Every line is an object with `draft` and `final` strings. Optional `kind` and `group` fields provide the writing format and a shared thread or document ID. Supply aligned excerpts for long revisions. [Draft-pair schema](examples/draft-pair.schema.json)

Training checks token lengths, runs one smoke step and loads its adapter, then trains against the full training split. It activates the new adapter after verifying its checkpoint and recording finite train and validation loss. To return to an earlier version, run `python writing_style.py --profile me rollback ADAPTER_ID`.

## Evaluate style and meaning

`evaluate` runs the base and adapter on identical held-out prompts and prints the local evaluation ID. The adapter’s dataset version determines the split. The style score compares sentence and word lengths, punctuation, and common word frequencies. Token overlap and supplied-number recall are indicators of meaning preservation. Review names, facts, and intent directly when scoring blinded outputs.

Open `versions/ADAPTER_ID/evaluations/EVALUATION_ID/blind-review.json` under the profile directory. Save your preference for each case as a JSON mapping of case IDs to `A`, `B`, or `tie`. Record it with `python writing_style.py --profile me review EVALUATION_ID path/to/votes.json`. The review command writes the base and adapter vote totals.

## Run through OtterDesk

Use the CLI on the GPU host for private import and training. A Run answers a queued request with an existing adapter. The worker's Python environment needs the declared SDK dependencies plus Axolotl and the pinned weights in the host Hugging Face cache. Start the local Job on that host under the same Unix account as the CLI.

```bash
python writing_style.py --profile me queue --instruction-file ~/private/instruction.txt
mn blueprint run . --set inputs.payload.profile=me --set inputs.payload.request_id=REQUEST_ID
python writing_style.py --profile me result REQUEST_ID
```

Read the result after the Run completes. The workflow publishes a receipt with the request ID, adapter ID, and word count. The source text and result stay in the mode-0700 store. The default path is `~/.local/share/otterdesk/writing-style`. Choose a non-synchronized host directory and set the same store in the Job configuration when overriding the CLI path.

The Run's sandbox opens only the default store. If you use another store, name its folder in `policy.filesystem.write` in `execution.json` as well.

On Linux this sandbox has no GPU devices yet, so a Run can't load Gemma. Use the `generate` command for real writing.

Add `--fake-llm` to test the workflow without the model. The Run still needs an active adapter and a queued request, and it reports `simulated: true`. It saves no writing and leaves the request queued.

Run the deterministic suite with `python -m unittest discover -s tests`. Live training uses the configured GPU and local model weights.
