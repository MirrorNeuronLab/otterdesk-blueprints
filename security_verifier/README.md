# Security verifier

The security and authorization section compares independently recorded allow and deny decisions with the approved actor, action and resource matrix. Static guard findings remain available in check evidence.

Review changes to registered permission checks, direct credential logging, dependencies and privileged CI actions. A pinned, dated advisory snapshot can identify exact affected package pins and local imports. The report distinguishes static exposure, observed enforcement and deployment details that still require evidence.

Use independently pinned suite records to include authentication and other protection checks. The report ties each result to the supplied runner target.

Run `mn blueprint run ./security_verifier --set inputs.payload.input_folder=/path/to/source` from the catalog, or select this co-worker in OtterDesk. Choose **Sample verification** for a ready-to-run example. Supply the optional verification scope in Settings or as a run configuration.

Sample scope

```json
{
  "checks": []
}
```

The JSON verdict includes the exact subject and plan, all required results and their attempts. The web and Markdown reports use the common offline template. The coordinator dispatches the same check contract as a native child task. A missing prerequisite or observation remains visible. See [the product contract](SPEC.md).

## Help find the cause

After the checks, Software verifier suite can send its open questions in a second assignment. This co-worker follows each question through the calls in the captured code and shows which condition, check or policy value the change removed or replaced. It reads what the specialists before it connected. Every connection quotes the line it rests on, and the suite checks that line again. In a review with findings, **What the findings touch** in the report shows the same for its own results.

This step reads names in the captured text. It calls no model, runs no project code and changes no check result. It can miss calls through variables, configuration or a framework.

## Formal checks

A JSON role and action policy gets an **access policy** check. It proves each access rule that the specification states in the policy's own words, and lists any request that the change newly allows.

[Formal checks](../software_verifier_suite/README.md#formal-checks) has the settings, limits and results.

## WASI 0.3

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.

## Build the Rust payload

The shared admission agent comes from the pinned `mn-motifs.verification_admission@1` component. The `verification_review@1` graph binds admission, capture, evaluation, and publication to this verifier. The role-specific [phase command](payloads/domain/src/main.rs) builds from this blueprint’s [Cargo package](payloads/domain/Cargo.toml). The SDK provides evidence and receipt handling through `mn-sdk-verification` and scope validation through the `workflow-blocks` WIT component. The Wasmtime worker comes from the JSON template `mn-motifs.worker_wasmtime@1`.

The code graph comes from the suite's [evidence package](../software_verifier_suite/payloads/domain/evidence/src/lib.rs), so a build needs the catalog checkout with the `software_verifier_suite` submodule. The shipped component needs neither. From the blueprint catalog checkout, run `python3 scripts/rebuild_verifier_wit.py --sdk /path/to/mn-sdk --skills /path/to/mn-skills`. The build uses Rust 1.100.0 with the `wasm32-wasip3` target and WAC. It checks the nine skill pins and the SDK’s `verification-scope` and `step-result` WIT interfaces before replacing a shipped component. Every step runs the Rust command; there is no Python implementation.
