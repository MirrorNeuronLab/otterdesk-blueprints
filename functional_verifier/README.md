# Functional verifier

The functional section compares promised user outcomes with recorded workflow cases. It reports which obligations were met, the affected workflow and the expected and observed behavior.

Trace analysis-document requirements to generated tests and implementation symbols. Compare the same protected case on both revisions. Inspect tests disabled or weakened by a change. Protected JSON Schema acceptance criteria can generate boundary and invalid-input cases and show which cases catch a removed constraint.

Set `min_coverage_percent` on an execution-record check when the scope requires a coverage floor. The report shows the runner's test counts, coverage and target.

Run `mn blueprint run ./functional_verifier --set inputs.payload.input_folder=/path/to/source` from the catalog, or select this co-worker in OtterDesk. Choose **Sample verification** for a ready-to-run example. Supply the optional verification scope in Settings or as a run configuration.

Sample scope

```json
{
  "checks": [
    {
      "id": "names",
      "kind": "schema_cases",
      "file": "input.schema.json",
      "requirement": "Accept named requests and reject requests without a name.",
      "cases": [
        {
          "id": "valid-name",
          "input": {
            "name": "Ada"
          },
          "accept": true
        },
        {
          "id": "missing-name",
          "input": {},
          "accept": false
        }
      ]
    }
  ]
}
```

The JSON verdict includes the exact subject and plan, all required results and their attempts. The web and Markdown reports use the common offline template. The coordinator dispatches the same check contract as a native child task. A missing prerequisite or observation remains visible. See [the product contract](SPEC.md).

## Help find the cause

After the checks, Software verifier suite can send its open questions in a second assignment. This co-worker follows each question through the calls in the captured code and names other rules that depend on the same code, and the entry points through which users reach it. It reads what the specialists before it connected. Every connection quotes the line it rests on, and the suite checks that line again. In a review with findings, **What the findings touch** in the report shows the same for its own results.

This step reads names in the captured text. It calls no model, runs no project code and changes no check result. It can miss calls through variables, configuration or a framework.

## Formal checks

Python functions with an assertion, a division or an item lookup get an **every input** check, which looks for any input that breaks them. To prove a condition of your own, add a `formal_check` with method `code_check` and an `ensures` condition such as `len(result) > 0`.

[Formal checks](../software_verifier_suite/README.md#formal-checks) has the settings, limits and results.

## WASI 0.3

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine `mn-skills` components declared in `skills` and `mn_sdk_workflow_blocks` declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.

## Build the Rust payload

The shared admission agent comes from the pinned `mn-motifs.verification_admission@1` component. The `verification_review@1` graph binds admission, capture, evaluation, and publication to this verifier. The role-specific [phase command](payloads/domain/src/main.rs) builds from this blueprint’s [Cargo package](payloads/domain/Cargo.toml). The SDK provides evidence and receipt handling through `mn-sdk-verification` and scope validation through the `workflow-blocks` WIT component. The Wasmtime worker comes from the JSON template `mn-motifs.worker_wasmtime@1`.

The code graph comes from the suite's [evidence package](../software_verifier_suite/payloads/domain/evidence/src/lib.rs), so a build needs the catalog checkout with the `software_verifier_suite` submodule. The shipped component needs neither. From the blueprint catalog checkout, run `python3 scripts/rebuild_verifier_wit.py --sdk /path/to/mn-sdk --skills /path/to/mn-skills`. The build uses Rust 1.100.0 with the `wasm32-wasip3` target and WAC. It checks the nine skill pins and the SDK’s `verification-scope` and `step-result` WIT interfaces before replacing a shipped component. Every step runs the Rust command; there is no Python implementation.
