# Personal Writing-Style Imitation

Train a separate Gemma 4 E4B instruction-tuned LoRA adapter from writing supplied by one person, and keep it current as that person's folder of writing changes. Generate from an instruction or revise a draft. The output limit is 500 words and can be set lower per request.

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

Install the repository’s `mirrorneuron-email-archive-skill` in the same environment. Importing and learning need it for all file types. Install `mirrorneuron-docs-to-markdown-skill` for PDF text and DOCX. Install LibreOffice to read DOC, ODT and RTF. Scanned PDFs need a local text layer before import. Set run defaults in [config/default.json](config/default.json).

## Keep learning from a folder

Point a profile at the folder where the author writes, then leave it running:

```bash
python writing_style.py --profile me learn --folder ~/Documents/Writing \
  --author writer@example.com --watch
```

It checks the folder every 30 minutes. New, edited and deleted files all count. Without `--watch`, `learn` checks once, which suits a nightly scheduled job. The profile remembers the folder, so later calls need only `learn`.

Each check works like this:

1. Read the files that changed. A file edited in the last two minutes waits for a later check. A file that can't be read is listed under `problems` and keeps its last readable text.
2. Leave out text that this blueprint generated, so the model doesn't learn from itself. Text counts as generated when more than half of its passages match an earlier output. A version that the author reworked is learned.
3. Train a new adapter on the complete corpus once 2,000 words have been added, edited or deleted since the last training. `--now` trains without waiting.
4. Compare the new adapter with the active one on writing that neither has trained on. The new adapter takes over only if its style and meaning scores are no more than 0.02 lower.

`python writing_style.py --profile me status` shows the folder, the active adapter and the result of the last check. If you prefer a version that was not activated, use `rollback` with its ID. A training that fails is tried again on the next two checks that find enough new writing, then waits for more.

Training uses the GPU until it finishes, and Runs of the same profile wait. For a large corpus, schedule `learn` at night and raise `timeout_seconds`, because training lasts at least one full pass over the examples.

Learning keeps the five newest adapters it trained. It also keeps the active adapter, adapters you trained with `train`, evaluated adapters and adapters of unanswered requests. It deletes older ones, and corpus snapshots that no saved adapter uses.

| Setting in `config/default.json` | Default | Meaning |
| --- | --- | --- |
| `learn_after_words` | 2000 | Words that must change before training |
| `learn_every_minutes` | 30 | Time between checks with `--watch` |
| `settle_seconds` | 120 | How long a file must be unchanged before it is read |
| `learn_tolerance` | 0.02 | How far a score may fall for a new adapter to take over |
| `keep_adapters` | 5 | Adapters from learning to keep |

## Learn from your sent mail

On the Mac where you use the Mail app, the [Computer Use](../general_computer_use/README.md) co-worker can collect the emails you sent. Set it up first with `mn blueprint add general_computer_use`, and install `mirrorneuron-email-archive-skill` in the Python environment you use here. This step needs no GPU.

```bash
python sent_mail.py --folder ~/Documents/Writing --author writer@example.com
```

1. Computer Use opens your Sent mailbox in Mail, selects every message and saves them to one file in Downloads. The run is limited to Mail, and its task forbids sending, deleting and moving mail. Watch it, and answer its questions in the run’s Chat.
2. This blueprint then reads that file. It keeps a message only if you alone sent it, from an address given with `--author`. Received mail is dropped even if the wrong mailbox was selected.
3. It adds the new messages to `Sent Mail.mbox` in your writing folder, then deletes the file in Downloads. The collection holds your own text, your address, the subject and the message IDs. It leaves out recipients, attachments and quoted mail.

Run the command again to add newer mail. Messages you delete in Mail stay in the collection; delete `Sent Mail.mbox` to start over. If the writing folder isn’t shared with the GPU host, copy the collection there, for example with `rsync`. Then `learn` it with the same `--author`.

Computer Use keeps private screenshots of its work, and they can show parts of your mail. To avoid that, export the mailbox yourself with **Mailbox > Export…** in Mail and pass it with `--export PATH`. That file is not deleted.

The task uses Mail’s English names for buttons and mailboxes. It has not been run on a real mailbox yet.

## Import, train, and write

Use these commands to control each stage yourself.

```bash
python writing_style.py --profile me import --folder ~/private/writing \
  --author writer@example.com
python writing_style.py --profile me train
python writing_style.py --profile me generate --draft-file ~/private/draft.txt --max-words 250
python writing_style.py --profile me evaluate
```

Use `--instruction-file` for new writing. Import TXT, Markdown, PDF, DOCX, DOC, ODT, RTF, or mbox from a folder that contains the author’s own writing. Use `--kind` to label articles, social posts, messages, or other samples. Supply each outgoing mail alias with `--author`. The importer drops incoming and quoted mail, groups related text, and requires at least three independent groups for training, validation, and testing. A later import keeps earlier writing in the same split. Check `problems` and `unsupported` in the output for files that were not read. `import` also sets the folder that `learn` checks.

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

Run the deterministic suite with `python -m unittest discover -s tests`. Live training uses the configured GPU and local model weights. Before the first use on a GPU host, follow the [GPU test plan](GPU_TEST_PLAN.md).
