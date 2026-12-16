# Validation

2026-12-15, macOS, Rust 1.100.0 (`wasm32-wasip3`), `mn-sdk-worker` 0.1.5,
native `mn-sdk` debug build, the MirrorNeuron Wasmtime runner and the Membrane
example server.

- `scripts/rebuild_blueprint_wit.py litigation_analyst_wasm` rebuilt the worker
  and the source-files and Membrane packages, then verified 3 components and
  4 WIT pins.
- `mn-sdk prepare` compiled all 12 steps to Wasmtime workers. Question drafting
  and approval run the mn-motifs forwarder with `structured_model` and
  `approval_gate`. Investigation compiled from `bounded_child_rounds@1` to a
  child workflow with the round planner and 6 templates.
- `tests/test_litigation_analyst_wasm.py` (5 tests) ran the TX-104 sample end
  to end through the runner with a deterministic stand-in model:
  - 6 sources were ingested and the privileged note was excluded.
  - The case graph has `id:TX-104` and `name:harbor supply` nodes, a person
    node, 5 financial events without warnings, a sorted timeline covering
    2025-01-08 to 2025-01-10, 3 or more chronology links and 1 reply link.
  - Round sizes were 10 and 5 tasks.
  - Findings carry cross-source connections, and the report contains
    **Connected evidence** and **Chronology**.
  - At least 2 Membrane link calls and 10 note calls were made, and only the
    index builder and the connector hold the link capability.
  - A rejected question approval stops the run before investigation.
  - The default hire passes validation, and real setup without an input
    folder is rejected.
- `tests/test_manifest_contracts.py` passed along with the above: 15 passed in total.
- `cargo test` (3 tests) covered Membrane-aligned entity keys, header and
  ledger date parsing, and the mapping of relations to directed links.

The first run through Core (`run_law-28e3d576`, on the federated `spark`
node) failed at preparation with `native_skill_unavailable`. Core enables a
job's Membrane memory only when the run config has `membrane.enabled: true`.
The package had no `membrane` section, and the catalog test talks to the
Membrane server directly, so the test missed it. `config/default.json` now
enables Membrane with the keyword, vector, entity, graph and fields
families and the default serving model for token counts. The test starts its
Membrane server from that config and checks that memory is enabled.

Not covered: a run through Core with a live model and a human approval in
OtterDesk. Finding wording in the tests comes from the stand-in model.
