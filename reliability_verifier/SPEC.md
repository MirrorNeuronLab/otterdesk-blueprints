# Reliability verifier contract

The independent test-quality section flags weak or duplicate Python test oracles, reviews measured line coverage and compares independently recorded killed and survived controls against passing original tests. Recovery checks and workload timings are available in the detailed evidence.

Trace recovery, concurrent work and integrity requirements to the generated tests that exercise them. Compare repeated observations with the same runner and fixtures. Use independently recorded event counts to check which operations actually repeated after a partial failure. The report identifies cleanup that masks exceptions, intermittent outcomes, resource measurements and unmet workload budgets.

The standalone workflow captures staged UTF-8 source, executes the approved scope, and publishes JSON and Markdown plus an optional local HTML view. Its collaborative role is `reliability` in the `mn.verification.v1.assignment` and `mn.verification.v1.result` contracts. Source identity, plan, run, check and attempt must match.

A passing check needs at least one verified observation. The report lists excluded, blocked and inconclusive work. Pinned external evidence must match the selected suite, cases, target and subject. A retry preserves the first attempt. A changed candidate requires a fresh run. Scope and evidence are confidential and review-only.

## Consultation

An assignment may carry a `consultation` object with `leads`, `rules` and `connections`, and no checks. The reply then adds `connections`. Each has `lead`, `role`, `effect` (`supports`, `reaches` or `gap`), `text` and quoted `places`. This role names the captured tests that run the affected code, and the affected code that no captured test runs. A connection changes no check result, status or verdict. An assignment without the object behaves as before.

## Formal checks

Code that looks like a retry, lease, outbox or multi-step transaction gets a **design model** check with TLA+. It shows the steps that break the design when a guard is missing. The model is checked, not the code. You can also supply your own `.tla` and `.cfg` files. The contract is in the suite specification under Formal checks.

## WASI 0.3 execution

Standalone runs and suite assignments need 2 GiB of RAM. The specialist calls no model.

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.
