# Mac security investigator (Wasmtime)

The co-worker observes macOS unified logs live for two minutes each time you
start a run. When the web report is ready, open it to see what needs review,
the evidence behind it, and gaps in coverage.

## Start an observation

Start a run in OtterDesk. The default output folder is
`~/Downloads/mac-security-investigator-wasm`. Keep it or choose another destination.
The collector uses the log access already available to your macOS account.

You can also start an observation from the CLI.

```bash
mn blueprint run ./mac_security_investigator_wasm
```

Use `outputs.folder_path` to choose a different destination.

```bash
mn blueprint run ./mac_security_investigator_wasm --set outputs.folder_path=~/Downloads/security-reviews
```

Each run starts Apple's `/usr/bin/log stream` on the submitting Mac and
watches `syspolicyd` and `amfid` for selected security signals. It processes
events emitted during that window and is idle between runs. Review rules recognize Gatekeeper blocks,
application integrity validation failures, and fault-level messages from the
two security services. A policy block or validation failure can be expected
during an ordinary installation or app launch.

## Read the report

Open **Mac security report** after the run finishes. The shared web template
puts the assessment first, with confidence and a suggested follow-up for each
issue, including the first and last matching timestamps. The **Evidence** tab
shows the record IDs, UTC times, processes and log levels that support those assessments. On a run
without matches, it shows a sample of the latest observed records.
**Coverage** shows the observation window, watched processes, record count and
any collection gaps. A quiet run and an unavailable stream have distinct
outcomes. A quiet observation leaves activity outside the window unknown.

The output folder also contains `report.md`, the sealed assessment
(`final_artifact.json`), and `evidence.json` with exact record locators,
full timestamps, logger metadata, line digests and the capture receipt. The run's `web/index.html` and
`web_ui.json` use OtterDesk's existing static report support. When the web
report is unavailable, the Markdown and JSON files remain the saved result.

At the end of the requested window the reader flushes a completion receipt, including when no events matched. A missing receipt or timeout is recorded as a coverage gap.

The active window is bounded to 120 seconds, 4 MiB of native output and 2,000
retained records. Permission problems, interrupted streams, dropped events
and capacity limits are reported. macOS may suppress or redact events.
Raw messages, arguments and full process paths are discarded. This is a
read-only logs review. It makes no determination of malicious intent,
execution attribution or system-wide safety.

## Local runtime and history

All four steps run one Rust WASI command in Wasmtime on the submitting Mac. The
command holds no host access of its own. It reaches the Mac and the Job only
through pinned WIT skill components, and Core checks each step's grants on every
call.

| Step | Operation | WIT skills and host services |
| --- | --- | --- |
| Watch live Mac security logs | `capture-evidence` | `macos-logs.observe` |
| Reconcile evidence history | `reconcile` | `temporal-graph.ingest-scan` |
| Assess security signals | `investigate` | `temporal-graph.assertions`, `workflow-context.index-document` |
| Publish security report | `publish-review` | `web-report.render`, run artifacts and output delivery |

The guest chooses only the observation length. The executor's
`mn-wit-local-connections` package binds `macos-logs.observe` to the
`syspolicyd` and `amfid` scope, its message fragments and the 4 MiB output
cap. It also names the host epoch from the Mac's host name and user ID, as the
Native runner blueprint does. Install that package, the native SDK and the
`mirrorneuron-macos-logs-skill`, `mirrorneuron-temporal-graph-skill` and
`mirrorneuron-web-report-skill` wheels on the Mac that runs the Job. The
temporal-graph skill keeps the Job history in its scoped SQLite ledger.

With text memory enabled, the investigator indexes each assertion that this run
added as Markdown in the Job's source context, so Chat can find it. The saved
evidence stays the claim authority. A retried capture reuses its committed
window, and a retried publication reuses the sealed assessment.

This package assesses live observations only. The Native runner blueprint's
retrospective analysis of startup snapshots needs history queries that the
temporal-graph WIT interface does not export. That blueprint keeps it.

Rust sources are in [wasm/src](wasm/src). To rebuild the components from the
catalog root, install Rust 1.100.0 with the `wasm32-wasip3` target and check
out `mn-sdk` and `mn-skills` beside the catalog. The script checks the skill
pins and compares the build byte for byte with the packaged components. Pass
`--write` to replace them.

```bash
python3.12 scripts/rebuild_blueprint_wit.py mac_security_investigator_wasm \
  --sdk ../mirror-neuron-set/mn-sdk --skills ../mirror-neuron-set/mn-skills \
  --target-dir /tmp/mn-mac-build
```

## Verify the blueprint

The catalog test prepares the package with the native `mn-sdk`, runs all four
steps through the MirrorNeuron Wasmtime runner with test-owned skill providers,
and compares the records, assessment and report with the Native runner blueprint.

```bash
python3.12 -m pytest tests/test_mac_security_investigator_wasm.py -q
cargo +1.100.0 test --manifest-path wasm/Cargo.toml
```

See the [product contract](SPEC.md) for coverage, output, and evidence limits.
