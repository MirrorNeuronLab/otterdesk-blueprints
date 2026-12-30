# Acceptance

What version 4.0.0 is tested to do. The tests use recorded facts, never the Mac they run on.

| Contract | Test |
| --- | --- |
| Four Wasm steps; only the first can read the Mac, only the last can move the baseline | `test_compiled_workflow…` in `tests/test_mac_security_investigator.py` |
| Findings are rated, ordered, cite their records and survive a retry unchanged | Same suite, first scan |
| A second scan reports new software, changed developers and settings that were turned off | Same suite, second scan |
| A failed inspection is a gap and never a clean result | Same suite, failed inspection |
| Each severity rule, unknown values, partial lists and random ports | Rust unit tests in `wasm/src` |
| Read-only commands, redaction, limits, denied sources and signature classes | `macos_posture_skill/tests` in `mn-skills` |

## Temporal contract

The [temporal behavior contract](temporal_behavior_contract.md) is a proposed target, not a
description of this version. Its acceptance matrix applied to the retired Native runner package,
which compared imported startup snapshots. That code and its tests were removed. This version keeps
immutable scans, scoped log history and one baseline from the last scan. It does not build cases or
sequences across several scans.
