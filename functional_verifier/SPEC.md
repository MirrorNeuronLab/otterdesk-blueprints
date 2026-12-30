# Functional verifier contract

The functional section compares promised user outcomes with recorded workflow cases. It reports which obligations were met, the affected workflow and the expected and observed behavior.

Trace analysis-document requirements to generated tests and implementation symbols. Compare the same protected case on both revisions. Inspect tests disabled or weakened by a change. Protected JSON Schema acceptance criteria can generate boundary and invalid-input cases and show which cases catch a removed constraint.

The standalone workflow captures staged UTF-8 source, executes the approved scope, and publishes JSON and Markdown plus an optional local HTML view. Its collaborative role is `functional` in the `mn.verification.v1.assignment` and `mn.verification.v1.result` contracts. Source identity, plan, run, check and attempt must match.

A passing check needs at least one verified observation. The report lists excluded, blocked and inconclusive work. Pinned external evidence must match the selected suite, cases, target and subject. A retry preserves the first attempt. A changed candidate requires a fresh run. Scope and evidence are confidential and review-only.

## Consultation

An assignment may carry a `consultation` object with `leads`, `rules` and `connections`, and no checks. The reply then adds `connections`. Each has `lead`, `role`, `effect` (`supports`, `reaches` or `gap`), `text` and quoted `places`. This role names other rules that depend on the same code, and the entry points through which users reach it. A connection changes no check result, status or verdict. An assignment without the object behaves as before.

## Formal checks

Python functions with an assertion, a division or an item lookup get an **every input** check, which looks for any input that breaks them. To prove a condition of your own, add a `formal_check` with method `code_check` and an `ensures` condition such as `len(result) > 0`. The contract is in the suite specification under Formal checks.

## WASI 0.3 execution

Standalone runs and suite assignments need 2 GiB of RAM. The specialist calls no model.

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.
