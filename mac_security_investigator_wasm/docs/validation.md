# Validation

2026-12-09, macOS, Rust 1.100.0 (`wasm32-wasip3`), native `mn-sdk` debug build
and the MirrorNeuron Wasmtime runner.

- `scripts/rebuild_blueprint_wit.py mac_security_investigator_wasm` rebuilt
  both packaged components byte for byte and verified the three skill pins.
- `mn-sdk prepare` compiled the four steps to Wasmtime workers and composed
  each one with its pinned skill components.
- `tests/test_mac_security_investigator_wasm.py` (5 tests) ran capture,
  reconciliation, assessment and publication through the runner. The real
  macOS-logs, temporal-graph and web-report Python providers sat behind the
  test host, with a recorded log stream in place of `/usr/bin/log`. On the
  same log bytes the records, assessment and report document equalled the
  Native runner blueprint's. Retried capture and publication replayed their
  committed results.
- `cargo test` covered the review rules, timestamp handling, redaction and
  evidence caps.

Not covered: a live `/usr/bin/log stream` observation through Core on a Mac.
