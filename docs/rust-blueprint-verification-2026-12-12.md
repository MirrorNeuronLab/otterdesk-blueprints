# Rust blueprint verification — December 12, 2026

All ten Rust payload blueprints completed real Core workflow runs and published verified outputs. Each published file was checked against its SHA-256 receipt.

| Blueprint | Runtime | Completed run | Verified outputs |
| --- | --- | --- | ---: |
| functional_verifier | spark | `75a205011fa95fdf1d3ef71c4f1b3a56` | 5 |
| security_verifier | spark | `0f8550a2340848a9602d603a8389a442` | 5 |
| compatibility_verifier | spark | `a6cf26751da76eb4262c1dfd9a249a82` | 5 |
| reliability_verifier | spark | `d4cadf18557de58e2bb21f36345b212a` | 5 |
| software_verifier_suite | spark | `56c5617168156f8dc5d45ee009264bed` | 21 |
| procurement_manager_wasm | spark | `5f1bd1b082c442059de920fcaa5d556f` | 13 |
| mac_security_investigator_wasm | mini | `51c3d97fe998ff006d7ae775abe5f710` | 5 |
| mac_security_investigator | mini | `1af17b067b093cb1f7c96f3de6e9e513` | 5 |
| vc_assistant_wasm | mini | `a7781ff2a571000a745a9a2eedb1d456` | 189 |
| litigation_analyst | spark | `29a957ec0c5228fcbb377c62c1eac826` | 6 |

Litigation used the bundled synthetic TX-104 case with actual native llama.cpp inference and Membrane. It ingested six sources, excluded one counsel-only source, investigated six questions over three bounded rounds, and retained two unexamined questions. All six citation integrity checks passed. Three findings were accepted by the independent review; rejected findings remain qualified in the report.

The four standalone verifiers used their bundled deterministic examples. Software verifier suite, procurement and VC used explicit simulated model responses; procurement and VC public research were disabled. Both Mac blueprints observed actual native logs with optional text memory disabled. These checks establish workflow execution, boundaries and publication integrity; they do not establish model quality or production third-party integration behavior.

## Lifecycle and asynchronous waits

The actual litigation run paused, completed native cleanup, resumed, and completed publication. The mixed Mac blueprint additionally completed start, pause, resume, another start, archive during active work, repeated archive and repeated cancellation. Completed output hashes remained intact after archive.

Core observes suspended WIT skill and model operations asynchronously. Pending human approval waits wake from durable interaction events. The Wasmtime approval socket no longer imposes its own 100-second deadline. Model transports honor the existing declared worker compute budget instead of imposing an unrelated 90-second cutoff. Step deadlines, cancellation, invocation ownership, and replay guards remain enforced.

The mixed Mac blueprint declares its existing idempotent SDK block checkpoints for explicit resume. The original generic handler test still rejects unknown interrupted effects; no replay guard was removed.

## Code and validation

- SDK main: `046c35d` (including native tokenizer bridge `9d95b5f`).
- Core main: `a310399` (including async continuations `ffb4818`).
- Both hosts use those synchronized revisions. All 765 installed SDK Python files and each host’s worker SDK wheel match their checked-out source.
- Complete catalog gate: 92 tests passed without skips; all ten packages prepared. All seven valuation methods matched Python. The additional VC fixture executed all 22 Rust workers twice: 25 charged actions for fresh data, zero for cached replay, one cache hit.
- Core: 1,665 tests passed, 26 skipped; warnings-as-errors compilation and formatting checks passed.
- Focused SDK: 82 Rust tests passed; 15 Python provider tests and seven subtests passed. Three native Wasmtime broker tests passed.

The reusable gate is [check_rust_blueprints.py](../scripts/check_rust_blueprints.py); [portability documentation](wasm-portability.md) describes its prerequisites.

The original active litigation job `job_law-aca71cf6` was refreshed to revision 3 with the corrected blueprint bundle. Its configuration and prior run history were preserved. The older `job_law-d6cbbcda` was already archived and was left archived. Test-created jobs were archived after verification; their outputs remain available.

Blueprint edits remain in the existing catalog workspace alongside its migration work. SDK and Core changes were committed and pushed to main, then installed through synchronized checkouts. No bulk catalog commit or runtime data reset was performed.

Detailed receipts and logs: `/private/tmp/rust-blueprints-e2e-20261212`.
