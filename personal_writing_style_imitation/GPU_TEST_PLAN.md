# GPU test plan: first run of continuous learning

This plan checks on a real GPU what the unit tests replace with stand-ins: Axolotl training, loading adapters into Gemma, the comparison before a new adapter takes over, and LibreOffice conversion.

Run the steps in order. Steps 1–7 use very short trainings and only show that the mechanism works. Step 8 is the full-length training that shows whether the style is any good. Stop at the first failed step, because later steps depend on it.

Everything happens in `~/ws-test` on the GPU host, with its own store. Your normal store in `~/.local/share/otterdesk/writing-style` is never touched.

## You need

- A Linux host with one NVIDIA GPU of at least 64 GiB. A DGX Spark qualifies.
- No other GPU work during the test. A served model that is already loaded counts.
- About 60 GB of free disk space. The model alone is 16 GB.
- LibreOffice (`soffice`), [uv](https://docs.astral.sh/uv/) and `rsync` on the host.
- At least 30 of your own documents with 10,000 words or more in total. That is enough for steps 1–7. About one document in ten is held out for the style check, so step 8 needs around 100 documents, or long ones, for a dependable answer.

## 1. Copy the code and install

On the Mac, set your SSH address for the host. The blueprint is copied from the working folder, so it does not have to be committed first.

```bash
export GPU_HOST=user@gpu-host
```

```bash
export MN=/Volumes/1TB/Projects/mirror-neuron-set
for package in mn-sdk/python mn-skills/docs_to_markdown_skill mn-skills/email_archive_skill; do
  uv build --wheel -o /tmp/ws-wheels "$MN/$package"
done
ssh "$GPU_HOST" 'mkdir -p ~/ws-test'
rsync -a /tmp/ws-wheels/*.whl "$GPU_HOST:ws-test/wheels/"
rsync -a --exclude __pycache__ /Volumes/1TB/Projects/otterdesk-blueprints/personal_writing_style_imitation/ "$GPU_HOST:ws-test/blueprint/"
```

Copy your documents to `~/ws-test/all` on the host in the same way. Use copies, not the originals.

On the host:

```bash
cd ~/ws-test
uv venv --python 3.12
source .venv/bin/activate
UV_TORCH_BACKEND=cu130 uv pip install 'axolotl==0.21.1' 'markitdown[docx,pdf]>=0.1.8,<0.2' wheels/*.whl
hf download google/gemma-4-E4B-it \
  --revision 4ecc2ba63bcac23ba4a767fc87025b1450f84c9c \
  --include '*.json' '*.jinja' '*.safetensors'
```

Then check the environment:

```bash
cd ~/ws-test/blueprint
python -c "from payloads.domain.gemma import base_snapshot, require_gpu; print(require_gpu(), base_snapshot())"
python -c "import torch; print([round(n / 2**30) for n in torch.cuda.mem_get_info()], 'GiB free and total')"
soffice --version
python -m unittest discover -s tests
```

**Pass:** the first command prints the GPU and a model path, at least 40 GiB is free, LibreOffice prints a version, and 34 tests pass. The 40 GiB is a cautious allowance, not a measured requirement.

## 2. Prepare the test

Run this in every new terminal on the host:

```bash
cd ~/ws-test && source .venv/bin/activate
ws() { python ~/ws-test/blueprint/writing_style.py --store ~/ws-test/store --profile test --config ~/ws-test/"${CONFIG:-quick}".json "$@"; }
```

Create three configurations. `quick` trains 10 steps or one pass over the examples, whichever is longer. `scan` never trains. `strict` rejects every new adapter.

```bash
python - <<'PY'
import json
from pathlib import Path

root = Path.home() / "ws-test"
base = json.loads((root / "blueprint/config/default.json").read_text())["writing_style"]
quick = {**base, "steps": 10, "learn_after_words": 200, "evaluation_examples": 3,
         "settle_seconds": 5, "learn_every_minutes": 0.5}
for name, settings in {
    "quick": quick,
    "scan": {**quick, "learn_after_words": 10**9},
    "strict": {**quick, "learn_tolerance": -1},
}.items():
    (root / f"{name}.json").write_text(json.dumps({"writing_style": settings}, indent=2))
PY
```

Start with two thirds of the documents. The rest arrive in step 5.

```bash
mkdir -p ~/ws-test/writing ~/ws-test/later
find ~/ws-test/all -type f | sort | awk 'NR % 3 != 0' | while read -r file; do cp -p "$file" ~/ws-test/writing/; done
find ~/ws-test/all -type f | sort | awk 'NR % 3 == 0' | while read -r file; do cp -p "$file" ~/ws-test/later/; done
```

If documents in different subfolders share a name, rename them first. This flat copy keeps only one of them.

## 3. Read the documents

Add one old-format Word file and one RTF file, so that LibreOffice is tested even if you have none:

```bash
printf 'This sample letter only tests old formats. It carries the marker zebra.\n' > ~/ws-test/sample-doc.txt
printf 'This second sample letter tests another format. It carries the marker walrus.\n' > ~/ws-test/sample-rtf.txt
soffice --headless --convert-to doc --outdir ~/ws-test/writing ~/ws-test/sample-doc.txt
soffice --headless --convert-to rtf --outdir ~/ws-test/writing ~/ws-test/sample-rtf.txt
sleep 10
CONFIG=scan ws learn --folder ~/ws-test/writing
grep -rlE 'zebra|walrus' ~/ws-test/store/test/extracts | wc -l
grep -rl 'rtf1' ~/ws-test/store/test/extracts | wc -l
```

If you have an mbox, add `--author you@example.com` to the `learn` command.

**Pass:**

- `outcome` is `waiting`, and `problems` is empty.
- `read` plus the numbers under `unsupported` equals the number of files in `~/ws-test/writing`.
- The two counts at the end are `2` and `0`.

## 4. Train the first adapter

Keep `watch -n 2 nvidia-smi` open in a second terminal and note the highest memory use.

```bash
time ws learn
ws learn
```

**Pass:**

- The first call ends with `"outcome": "learned"` and an adapter ID. Its `comparison` is only `{"accepted": true}`, because there is nothing to compare with yet.
- The second call returns quickly with `"outcome": "waiting"` and `"changed_words": 0`.
- After the first call, `nvidia-smi` lists no Python process.

If training fails, the message names an `axolotl.log`. Keep that file.

Check the recorded losses and time:

```bash
python - <<'PY'
import json
from pathlib import Path

store = Path.home() / "ws-test/store/test"
for path in sorted(store.glob("versions/*/model.json"), key=lambda p: json.loads(p.read_text())["created_at"]):
    model = json.loads(path.read_text())
    run = model["training"]
    print(model["adapter"], model["gpu"]["name"])
    print("  steps", run["steps"], "seconds", run["elapsed_seconds"])
    print("  train loss", run["train_loss"][0], "->", run["train_loss"][-1], "validation", run["validation_loss"])
PY
```

**Pass:** every loss is a number, and the last training loss is below the first. In so few steps the losses are noisy, so treat a higher last loss as a reason to look closer in step 8, not as a failure.

## 5. Learn from new writing

```bash
ws status | grep active_adapter
cp -p ~/ws-test/later/* ~/ws-test/writing/
sleep 10
ws learn
```

**Pass:**

- `changed_words` is about the size of the added documents.
- `comparison` holds scores for `current` and `candidate`, and `compared_with` is the adapter from step 4.
- `outcome` is `learned` if `accepted` is true, and `kept_previous` if it is false. Both are correct here.

Check that nothing used for training moved to the held-out splits:

```bash
python - <<'PY'
import json
from pathlib import Path

store = Path.home() / "ws-test/store/test"
models = sorted((json.loads(p.read_text()) for p in store.glob("versions/*/model.json")), key=lambda m: m["created_at"])

def targets(dataset, split):
    rows = (store / "datasets" / dataset / f"{split}.jsonl").read_text().splitlines()
    return {json.loads(row)["messages"][1]["content"] for row in rows}

old, new = models[0]["dataset"], models[-1]["dataset"]
moved = targets(old, "train") & (targets(new, "validation") | targets(new, "test"))
print("new snapshot:", old != new, "| trained examples now held out:", len(moved))
PY
```

**Pass:** it prints `new snapshot: True | trained examples now held out: 0`.

## 6. Keep the active adapter when it should

First, a new adapter that is not good enough. The `strict` configuration demands an impossible improvement:

```bash
ws status | grep active_adapter
CONFIG=strict ws learn --now
ws status | grep active_adapter
```

**Pass:** `outcome` is `kept_previous`, and the active adapter is the same before and after.

Next, the model's own writing must not be learned:

```bash
printf 'Write three paragraphs about a walk along a river in winter.\n' > ~/ws-test/instruction.txt
ws generate --instruction-file ~/ws-test/instruction.txt --max-words 200 | tee ~/ws-test/writing/generated.txt
sleep 10
CONFIG=scan ws learn
```

**Pass:** the text is readable English of at most 200 words, and the report shows `"generated_left_out": 1`.

## 7. Watch, interrupt and recover

```bash
ws learn --watch
```

While it runs, use a second terminal set up as in step 2:

```bash
printf 'A short note, added while the learner is watching the folder.\n' > ~/ws-test/writing/note.txt
```

**Pass:** within about a minute the watcher prints a report with a small `changed_words` and `"outcome": "waiting"`. It may first list `note.txt` under `waiting`, because the file is only seconds old. Pressing Ctrl+C then prints `Stopped learning.`

Now interrupt a training. Start it, wait until `nvidia-smi` shows it on the GPU, and press Ctrl+C:

```bash
ws learn --now
```

A Python traceback is expected here. Then check:

```bash
pgrep -af axolotl || echo "no training left behind"
ws status | grep active_adapter
ws generate --instruction-file ~/ws-test/instruction.txt --max-words 50
```

**Pass:** no Axolotl process is left, the active adapter has not changed, and it still writes.

Do the same with a learner that is killed outright, as Linux does when memory runs out. Start `ws learn --now` again, wait until the training is on the GPU, and run this in the second terminal:

```bash
pkill -KILL -f 'writing_style.py.*learn --now'
sleep 5
pgrep -af axolotl || echo "no training left behind"
nvidia-smi
```

**Pass:** no Axolotl process is left, and `nvidia-smi` lists no Python process.

Finally, go back to the first adapter. Use its ID from step 4:

```bash
ws rollback FIRST_ADAPTER_ID
ws status | grep active_adapter
```

**Pass:** the active adapter is the one from step 4.

## 8. Judge the style

This uses the default settings and all your documents in a new profile. It takes much longer than the steps above. Work out the number of steps before you start:

```bash
full() { python ~/ws-test/blueprint/writing_style.py --store ~/ws-test/store --profile full "$@"; }
full import --folder ~/ws-test/all
```

The training runs 100 steps, or a quarter of the `train` examples if that is more. Multiply by the seconds per step from step 4. If the result is near four hours, raise `timeout_seconds` in `~/ws-test/blueprint/config/default.json`.

```bash
time full learn --now
full evaluate | tee ~/ws-test/evaluation.json
```

`base` is Gemma without your adapter, and `tuned` is Gemma with it.

**Pass:**

- `tuned` has a higher `style_similarity` than `base`.
- `tuned` has a `meaning_token_f1` no more than 0.02 below `base`.
- `supplied_number_recall`, if it is not `null`, is no lower for `tuned`.

Then judge it yourself. Read each case without looking at `blind-key.json`:

```bash
python - <<'PY'
import json
from pathlib import Path

root = Path.home() / "ws-test"
result = json.loads((root / "evaluation.json").read_text())
folder = root / "store/full/versions" / result["adapter"] / "evaluations" / result["evaluation"]
cases = json.loads((folder / "blind-review.json").read_text())
for case in cases:
    print(f"\n===== Case {case['case']}\n{case['instruction']}\n\n--- A\n{case['A']}\n\n--- B\n{case['B']}")
(root / "votes.json").write_text(json.dumps({case["case"]: "tie" for case in cases}, indent=2))
print("\nEvaluation ID:", result["evaluation"])
PY
```

In `~/ws-test/votes.json`, replace each `tie` with `A` or `B` for the version that sounds more like you and keeps the meaning. Leave real ties. Then record the votes:

```bash
full review "$(python -c 'import json, pathlib; print(json.loads((pathlib.Path.home() / "ws-test/evaluation.json").read_text())["evaluation"])')" ~/ws-test/votes.json
```

**Pass:** `tuned_preference` is above 0.5. With fewer than 10 cases, which is usual for fewer than 100 short documents, treat the scores and the votes as a hint. Also confirm that no output you preferred invents names or facts.

## 9. Record the result and clean up

| Step | Pass or fail | Note |
| --- | --- | --- |
| 1. Install | | GPU, driver, free memory |
| 3. Read | | Files read, problems |
| 4. First training | | Steps, seconds, highest memory |
| 5. New writing | | Outcome, scores |
| 6. Keep the active adapter | | |
| 7. Interrupt and recover | | |
| 8. Style | | Base and tuned scores, preference |

**Ready for daily use** when steps 1–7 pass. **Worth using** when step 8 passes too. If only step 8 fails, the learner works, but it needs more writing or different training settings.

`~/ws-test` holds copies of your private writing and adapters trained on it. Save any log you still need, then delete the folder:

```bash
rm -rf ~/ws-test
```

The model stays in the Hugging Face cache for normal use.

## Not covered

- A Run from OtterDesk. The Linux sandbox has no GPU yet, so a Run can't load Gemma.
- A corpus large enough to need several hours of training.
- Weeks of unattended learning, including the deletion of old adapters. Unit tests cover the deletion rules.
