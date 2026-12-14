# VC Assistant (Wasmtime)

VC Assistant reads a startup-document folder and writes a dossier for each company. The batch index shows screening scores, evidence quality, missing evidence and the processing status of each packet. A human reviews the sources and decides what to investigate.

## Run the blueprint

The bundled example at `examples/sample_inputs` contains four company folders, including two PDFs. Select a different folder with `document_sources.folder_path`. The output folder defaults to `~/Downloads/vc-assistant-wasm` and can be set with `outputs.folder_path`.

```sh
mn blueprint run vc_assistant_wasm
```

Open `company_index.md` for the batch and `<company-slug>/analysis.md` for a dossier. The dossier includes the seven valuation methods, the claims behind the screening assessment, dated sources and open diligence questions. The run also exposes a static HTML report through the Job UI. Full method outputs, source records, evidence items, claims and the evidence graph are available alongside the Markdown.

## Workflow and source

The final company-report and batch-summary steps bind the shared `mn-motifs.work_publish@1` graph. Both receive the same folder and monitoring inputs. The blueprint owns the report and index contents.

All 22 workers run Rust WASI commands in Wasmtime. The twelve logical steps, their inputs and outputs, and both parallel joins are declared in [workflow.json](workflow.json). [execution.json](execution.json) binds specialist roles to commands and grants their host capabilities.

| Responsibility | Rust source |
| --- | --- |
| Capture and group the staged input files | [intake](payloads/domain/src/intake.rs) |
| Convert documents and decide which packets changed | [documents](payloads/domain/src/screening/documents.rs) and [packet queue](payloads/domain/src/packets.rs) |
| Extract evidence, estimate claim confidence and apply screening caps | [evidence](payloads/domain/src/screening/evidence.rs) and [policy data](payloads/domain/src/screening/screening-policy.json) |
| Plan public queries, run five research specialists and reconcile evidence | [research](payloads/domain/src/screening/research.rs), [reconciliation](payloads/domain/src/screening/reconcile.rs) and [fact tables](payloads/domain/src/screening/facts.rs) |
| Calculate and independently check the seven valuation methods | [valuation policy](payloads/domain/src/valuation/mod.rs), [valuation command](wasm/runner/src/main.rs) and [method review](payloads/domain/src/screening/scoring.rs) |
| Charge model and browser calls and review evidence against the job’s knowledge | [review and action receipts](payloads/domain/src/screening/reviews.rs) |
| Publish dossiers, batch reports and the next watch state | [reports](payloads/domain/src/screening/reports.rs) |

This blueprint uses the native `mn-sdk`. Its eight `skills` come from `mn-skills`. Its three SDK `packages` are `mn_sdk_source_files`, `mn_sdk_workflow_blocks`, and `mn_sdk_workflow_context`. Each entry pins a WIT component by version and SHA-256. The shared entity queue is declared under `motifs`. [Dependencies](dependencies.json)

The workflow binds the research planner, five collectors, and reconciler to the shared plan, fan-out, and join motif. The research workers link the queue during preparation. The blueprint supplies the research policy, prompts, and artifact contracts. [Workflow](workflow.json)

The SDK supplies file capture, immutable artifacts and handoff verification, versioned job state, the research budget and knowledge retrieval. Document conversion, evidence scoring, public research, browser access, actor review and report rendering use their published skill interfaces. Native skill providers and the prepared model belong to the runtime host. The two report steps grant `skill.web-report.render` and use the Web Report wheel installed on the executor.

The watcher hashes the admitted source bytes. Extract Document Evidence retains the original digest and writes redacted Markdown. Normalize Company Claims reads that saved result, builds company evidence and identifies packets that need research. Public requests use a bounded company label, selected category terms and configured destinations. Repeated runs reuse company analyses only when their packet fingerprint matches. Set `force_reprocess` to request a fresh analysis. Concurrent or interrupted external actions retain an immutable dispatch receipt for reconciliation.

When source context is enabled, the extractor indexes complete redacted documents in Membrane. Publication converts dossiers, JSON files and the HTML report to Markdown through the same WIT skill and records their pinned revisions in `context_sources/outputs.json`. When text memory and actor review are enabled, each selected reviewer contributes a qualified observation and receives evidence scoped to that observation’s revision.

## Build and verify

The repository includes the compiled command components. To rebuild from the catalog root, use Rust 1.100.0, its `wasm32-wasip3` target, WAC, the `mn-sdk` checkout and the matching `mn-skills` checkout. The script checks the published skill digests and compares its builds byte-for-byte with the packaged components. Pass `--write` when updating the components and their pins.

```sh
python3 scripts/rebuild_vc_wit.py \
  --sdk ../mirror-neuron-set/mn-sdk \
  --skills ../mirror-neuron-set/mn-skills \
  --target-dir /tmp/mn-vc-build
```

The Rust compiler loads the workflow directly. The legacy Python compiler uses the small `mn-wit-graph` authoring adapter in `mn-sdk/python/wit_authoring`. The workspace dev installer includes it when both checkouts are present.

The SDK’s `tests/vc_workflow_wit.py` exercises all 22 commands through the real Wasmtime embedder with injected host services. It covers a fresh run, a cached run with an exhausted allowance, redaction, branch verification and replay. It verifies the published HTML, Markdown, JSON and context inventory against their SHA-256 receipts through the Rust-backed SDK. The catalog’s `tests/test_vc_assistant_wasm.py` compares the results of all seven valuation methods against the sibling Python implementation.
