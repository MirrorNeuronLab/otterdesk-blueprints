# Reliability verifier

The independent test-quality section flags weak or duplicate Python test oracles, reviews measured line coverage and compares independently recorded killed and survived controls against passing original tests. Recovery checks and workload timings are available in the detailed evidence.

Trace recovery, concurrent work and integrity requirements to the generated tests that exercise them. Compare repeated observations with the same runner and fixtures. The report identifies cleanup that masks exceptions, intermittent outcomes, resource measurements and unmet workload budgets.

Set `max_elapsed_ms` on an execution-record check to enforce a runner budget. The receipt supplies the elapsed time for that suite on the recorded target.

Run `mn blueprint run ./reliability_verifier --set inputs.payload.input_folder=/path/to/source` from the catalog, or select this co-worker in OtterDesk. Choose **Sample verification** for a ready-to-run example. Supply the optional verification scope in Settings or as a run configuration.

## Record your own tests

The verifier never runs your code. Run your tests on both commits with the recorder that ships in Software verifier suite. It executes the commands you list, so use it only for code you trust.

List the suites in `verifier.json`:

```json
{
  "suites": [
    {
      "id": "recovery",
      "specialist": "reliability",
      "requirement": "Retries recover from short failures in every repeated run.",
      "command": ["python3", "-m", "pytest", "--junitxml", "{junit}"],
      "repeat": 3
    }
  ]
}
```

```bash
python3 software_verifier_suite/scripts/record_evidence.py --repo /path/to/repo --base main --head HEAD --output ./review
```

Then choose `./review` as the source folder. The scope and records inside it are used automatically. A verification scope you type yourself takes priority. The bundled sample was made this way.

Without a recorded run the verdict is **Blocked**. A `schema_workload` check times the verifier's own schema evaluator, so it doesn't count as a run of your program.

The JSON verdict includes the exact subject and plan, all required results and their attempts. The web and Markdown reports use the common offline template. The coordinator dispatches the same check contract as a native child task. A missing prerequisite or observation remains visible. See [the product contract](SPEC.md).

## Formal checks

Code that looks like a retry, lease, outbox or multi-step transaction gets a **design model** check with TLA+. It shows the steps that break the design when a guard is missing. The model is checked, not the code. You can also supply your own `.tla` and `.cfg` files.

[Formal checks](../software_verifier_suite/README.md#formal-checks) has the settings, limits and results.

## WASI 0.3

Core schedules every step, owns retries and cancellation, and validates child plans. Each admitted step runs as a Rust WASI 0.3 command under Wasmtime. At submission the SDK links the nine mn-skills components declared in `skills` and its shared workflow block declared in `packages`. The phase can use the run-scoped artifact, model, approval, and mailbox imports granted in `execution.json`.

## Build the Rust payload

The shared admission agent comes from the pinned `mn-motifs.verification_admission@1` component. The `verification_review@1` graph binds admission, capture, evaluation, and publication to this verifier. The role-specific [phase command](payloads/domain/src/main.rs) builds from this blueprint’s [Cargo package](payloads/domain/Cargo.toml). The SDK provides evidence and receipt handling through `mn-sdk-verification` and scope validation through the `workflow-blocks` WIT component. The Wasmtime worker comes from the JSON template `mn-motifs.worker_wasmtime@1`.

From the blueprint catalog checkout, run `python3 scripts/rebuild_verifier_wit.py --sdk /path/to/mn-sdk --skills /path/to/mn-skills`. The build uses Rust 1.100.0 with the `wasm32-wasip3` target and WAC. It checks the nine skill pins and the SDK’s `verification-scope` and `step-result` WIT interfaces before replacing a shipped component. Every step runs the Rust command; there is no Python implementation.
