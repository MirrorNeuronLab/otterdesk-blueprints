# Functional verifier contract

The functional section compares promised user outcomes with recorded workflow cases. It reports which obligations were met, the affected workflow and the expected and observed behavior.

Trace analysis-document requirements to generated tests and implementation symbols. Compare the same protected case on both revisions. Inspect tests disabled or weakened by a change. Protected JSON Schema acceptance criteria can generate boundary and invalid-input cases and show which cases catch a removed constraint.

The standalone workflow captures staged UTF-8 source, executes the approved scope, and publishes JSON and Markdown plus an optional local HTML view. Its collaborative role is `functional` in the `mn.verification.v1.assignment` and `mn.verification.v1.result` contracts. Source identity, plan, run, check and attempt must match.

A passing check needs at least one verified observation. The report lists excluded, blocked and inconclusive work. Pinned external evidence must match the selected suite, cases, target and subject. A retry preserves the first attempt. A changed candidate requires a fresh run. Scope and evidence are confidential and review-only.


## WASI 0.3 execution

Standalone runs and suite assignments require a PC with at least 49 GiB of installed RAM.

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the six mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.
