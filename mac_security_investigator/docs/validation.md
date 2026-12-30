# Validation

2026-12-30, macOS 27.3.1, Rust 1.100.0 (`wasm32-wasip3`), native `mn-sdk` and the MirrorNeuron
Wasmtime runner. Version 4.0.0.

- `scripts/rebuild_blueprint_wit.py mac_security_investigator` rebuilt both packaged components
  byte for byte and verified the five WIT pins.
- 21 Rust unit tests cover the severity rules, unknown values, comparison and redaction.
- `tests/test_mac_security_investigator.py` (6 tests) runs all four steps in Wasmtime with recorded
  facts and the real provider code.
- The inspection skill has 26 tests in `mn-skills`.
- One real scan of a Mac ran all four steps with a live 120-second log watch. Capture took 121.5
  seconds and the other steps 1.7 seconds together. It found that the firewall was off, with five
  open ports. macOS blocked browser data, and the report listed that as a gap.
- One scan ran through the installed MirrorNeuron runtime on the same Mac, from the local catalog.
  All four steps completed in 2 minutes 7 seconds, and the report reached the output folder. It
  also reported two Gatekeeper blocks from the live log.

Not covered: a run started from OtterDesk, a second scan through the installed runtime, a
Mac with malware or managed by an organization, and any macOS version other than 27.3.1.
