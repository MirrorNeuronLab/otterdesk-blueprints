# Litigation analyst (Wasmtime)

The co-worker reads an authorized folder of case documents and emails, drafts
the questions worth investigating and, once you approve them, tests each one
against the sources. The draft lists source quotes, contrary passages, evidence
connected across documents and a chronology, for human legal review.

## Start a review

Start a run in OtterDesk and choose **Start from sample data** for the bundled
synthetic TX-104 matter, or choose your own folder and state the question the
review should help answer. Counsel matter intake (`matter.json`) is optional.
It names parties, transaction references, questions, reviewed exclusions and
source-cited financial events. The default output folder is
`~/Downloads/litigation-analyst-wasm`.

```bash
mn blueprint run ./litigation_analyst_wasm
```

```bash
mn blueprint run ./litigation_analyst_wasm \
  --set inputs.payload.input_folder=~/Matters/acme/production-01 \
  --set inputs.payload.matter_file=~/Matters/acme/matter.json \
  --set "inputs.payload.goal=What written authorization supports the March transfer?"
```

The default configuration points `matter_file` at the sample intake, so give
your own intake with your own folder, or clear it in Configure.

After source preparation, Chat asks you to approve the drafted questions.
Nothing is investigated until you approve; rejecting ends the run.

## Read the draft

`final_report.md` gives each finding its review result, answer and exact
quotes, then **Connected evidence**: passages in other documents that share a
transaction, party, correspondent or amount, with the relation the assessor
recorded. Contradicting passages weighed by the assessor are counted, and each
finding ends with qualifications and records to obtain. A **Chronology** orders
dated emails, replies and source-cited financial events. `run_summary.md`,
`findings.json` and the `case/` files (questions, case graph, source inventory)
hold the same results as data.

Findings are drafts limited to the supplied materials. A shared entity or link
is an investigation lead, not proof of intent, knowledge, delivery or
liability. Excluded sources are listed and never cited.

## How it runs

Every step runs in Wasmtime on the submitting machine; only the optional
auto-fix advisor below runs on the Python host. One Rust component
(`payloads/wasm/litigation-worker.wasm`) serves the blueprint's own
operations. The shared `linear_three` motif binds intake, indexing and question
drafting. The investigation waits for the case index, drafted questions and
approval receipt before starting its child rounds.

The four WIT skills resolve versions `>=1.0.0, <2.0.0` through the skill catalog.
Verification Checks rejects ambiguous matter JSON, and Comparison Evidence
checks published Markdown against its artifact receipt inside Wasm. The bundled
Source Files and Membrane SDK components keep exact versions and checksums.

| Step | Runs | Uses |
| --- | --- | --- |
| Prepare case sources | `prepare-sources` | source-files, email-archive and docs-to-markdown skills; Membrane ingest |
| Build case indexes | `build-indexes` | Membrane read, note and link |
| Draft case questions | `structured_model` motif | model |
| Review case questions | `approval_gate` motif | approvals |
| Investigate case evidence | `bounded_child_rounds` motif | the five tasks below, per question per round |
| Write review draft | `write-review` | `artifact_bundle` motif, artifacts |

Each round seeds or plans the questions, then runs collect evidence, check
counterevidence, connect evidence, assess and review the finding. The reviewer
uses the `actor_review` motif. The round loop, the question drafting and the
approval are not blueprint code.

### Auto-fix

When preparing sources, building indexes, drafting questions or writing the
review draft fails, the run doesn't stop right away. An advisor asks the
configured model whether the failure is transient, then either retries the step
once or stops the run with the original error.

- Only a model timeout, rate limit or unavailable model, a worker crash, a lost
  heartbeat, or a temporary file or network error is retried.
- Citation and provenance checks, handling restrictions, privileged material,
  invalid sources, exhausted budgets and policy errors always stop the run, so
  a reviewer sees them.
- The question approval and the investigation rounds are never repaired.
- A run makes at most three repairs, and at most one per step.
- Steps are never skipped or replaced.

The advisor is the one worker that is not a Wasm component. It is the SDK's
Python advisor on the host, with no skills, file grants or blueprint code, and
it only reads the failure summary. `mn run watch` shows the step as `repairing`
while it decides. The settings are in `workflow.json` under `auto_fix`.

### Case memory

The run's Membrane memory is the working case file:

- Preparation ingests every source in passages, with email dates as event time.
- Index building records the entities each passage mentions with keys that
  match Membrane's own (`id:TX-104`, `name:harbor supply`, `email:…`). It
  writes per-document entity notes and matter financial events as observation
  notes tied to the quoting passage. It also adds `follows` links in date order
  and from each reply to its parent message.
- Searches expand through shared entities and links (`graph_hops: 2`) and
  record how each passage was found.
- The connector runs an entity and graph query from the cited passages. It asks
  the model how each connected passage relates and keeps only relations whose
  quotes match both sources. These become `supports`, `contradicts`, `follows`
  or `about` links, and contradicting evidence is linked to the support it
  disputes.
- The assessor assembles a context packet that brings linked contradictions
  forward and sees related findings from other questions. The finding is
  linked to them.

## Rebuild and verify

Rust sources are in [wasm/src](wasm/src). Install Rust 1.100.0 with the
`wasm32-wasip3` target and check out `mn-sdk` and `mn-skills` beside the
catalog. Run the script with a Python 3.12 environment that includes `mn-sdk`. The script checks the skill pins and compares the build byte for byte
with the packaged components; pass `--write` to replace them.

```bash
python3.12 scripts/rebuild_blueprint_wit.py litigation_analyst_wasm \
  --sdk ../mirror-neuron-set/mn-sdk --skills ../mirror-neuron-set/mn-skills \
  --target-dir /tmp/mn-litigation-build
```

```bash
python3.12 -m pytest tests/test_litigation_analyst_wasm.py -q
(cd litigation_analyst_wasm/wasm && cargo +1.100.0 test)
```

See the [product contract](SPEC.md) and [validation notes](docs/validation.md).
