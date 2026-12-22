# Compatibility verifier

The integration and regression section compares staged service journeys across the captured baseline and candidate. Each journey identifies the first divergent handoff and preserves its observed values.

Compare public Python exports and declared CLI entry points across revisions. Link customer-facing API, configuration, persisted-data or schema contracts to protected test cases. The report identifies the affected interface, source locations and whether evidence supports a regression or calls for a migration decision.

Python projects with `[project.scripts]` or `[project.gui-scripts]` receive an entry-point check. Use pinned installed-package and client tests for the deployment targets.

Run `mn blueprint run ./compatibility_verifier --set inputs.payload.input_folder=/path/to/source` from the catalog, or select this co-worker in OtterDesk. Choose **Sample verification** for a ready-to-run example. Supply the optional verification scope in Settings or as a run configuration.

Sample scope

```json
{
  "checks": [
    {
      "id": "protocol",
      "kind": "json_contract",
      "file": "wire.json",
      "keys": {
        "protocol": 2
      },
      "requirement": "Retain wire protocol 2."
    }
  ]
}
```

The JSON verdict includes the exact subject and plan, all required results and their attempts. The web and Markdown reports use the common offline template. The coordinator dispatches the same check contract as a native child task. A missing prerequisite or observation remains visible. See [the product contract](SPEC.md).

## Formal checks

A changed Python function gets an **old and new behaviour** check. It looks for an input where the two versions differ, and shows both results. It is a suggestion, because a change may be intended. To require the same behaviour, add a `formal_check` with method `code_comparison`.

[Formal checks](../software_verifier_suite/README.md#formal-checks) has the settings, limits and results.

## WASI 0.3

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.

## Build the Rust payload

The shared admission agent comes from the pinned `mn-motifs.verification_admission@1` component. The `verification_review@1` graph binds admission, capture, evaluation, and publication to this verifier. The role-specific [phase command](payloads/domain/src/main.rs) builds from this blueprint’s [Cargo package](payloads/domain/Cargo.toml). The SDK provides evidence and receipt handling through `mn-sdk-verification` and scope validation through the `workflow-blocks` WIT component. The Wasmtime worker comes from the JSON template `mn-motifs.worker_wasmtime@1`.

From the blueprint catalog checkout, run `python3 scripts/rebuild_verifier_wit.py --sdk /path/to/mn-sdk --skills /path/to/mn-skills`. The build uses Rust 1.100.0 with the `wasm32-wasip3` target and WAC. It checks the nine skill pins and the SDK’s `verification-scope` and `step-result` WIT interfaces before replacing a shipped component. Every step runs the Rust command; there is no Python implementation.
