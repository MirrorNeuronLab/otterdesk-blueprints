# Mac security investigator

Finds what puts your Mac at risk and tells you how to fix it. Each run checks the Mac's settings
and software, watches its security log for two minutes and saves a report. It changes nothing and
needs no administrator password.

## Run a scan

Start a run in OtterDesk, or use the CLI:

```bash
mn blueprint run ./mac_security_investigator
```

Reports go to `~/Downloads/mac-security-investigator`. To choose another folder:

```bash
mn blueprint run ./mac_security_investigator --set outputs.folder_path=~/Documents/security-scans
```

macOS may ask for access to browser data. The scan continues if you refuse, and the report says
that extensions were not checked.

## What it checks

| Area | Examples of a risk |
| --- | --- |
| Protection | FileVault, System Integrity Protection, Gatekeeper or the firewall is off |
| Updates | Automatic security updates are off, updates are waiting, or the last check is old |
| Access | Automatic login, a slow screen lock, SSH or screen sharing, SSH keys other accounts can open |
| Startup items | A program that downloads code, has no known developer, changed after signing, or runs from a temporary folder |
| Apps | No known developer, or an unusual certificate |
| Browser extensions | Installed from outside the store, or able to read every site |
| Network | Programs that accept connections from other devices |
| Signs of tampering | Update or security sites redirected in the hosts file |
| Security log | Gatekeeper blocks, app integrity failures and faults during the two-minute watch |

## Read the report

Open **Mac security report** when the run finishes.

- **Assessment** has the overall rating and the findings, most serious first. Each one says what I
  found, why it matters and what to do.
- **Changes** compares this scan with the previous one: new startup software, a changed developer,
  or a setting that someone turned off.
- **Settings** and **Software** list everything that was read.
- **Coverage** shows what could not be checked. Read it before you trust a good rating.

| Rating | Meaning |
| --- | --- |
| High risk | At least one high finding |
| Needs attention | At least one medium finding |
| Low risk | Only low findings, or none |
| Not rated | The security settings could not be read |

A finding means that the Mac is more exposed. It does not prove malware. A low rating does not
prove that the Mac is safe: this co-worker is not an antivirus and does not scan file contents.

The output folder also has `report.md`, the full result in `final_artifact.json`, and the exact
records behind each finding in `evidence.json`.

## Privacy

Everything runs on the Mac you check. Startup arguments, log messages, key contents, account names
and proxy addresses are discarded. The report does list your apps, extensions and startup items, so
treat it as private. Chat can explain how the scan works but does not read your findings.

## Requirements

The Mac that runs the Job needs the native SDK, its `mn-wit-local-connections` package, and these
skill packages: `mirrorneuron-macos-posture-skill`, `mirrorneuron-macos-logs-skill`,
`mirrorneuron-temporal-graph-skill` and `mirrorneuron-web-report-skill`.

## Develop

One Rust WASI command in [wasm/src](wasm/src) runs all four steps in Wasmtime. It reaches the Mac
only through pinned WIT skills.

| Step | Skills |
| --- | --- |
| Check this Mac | `macos-posture.inspect`, `macos-logs.observe` |
| Reconcile evidence history | `temporal-graph.ingest-scan` |
| Rate the risks | `temporal-graph.assertions`, `workflow-context.read-state`, `workflow-context.index-document` |
| Publish security report | `web-report.render`, `workflow-context.save-state` |

The rules and their severities are in [risks.rs](wasm/src/risks.rs) and
[settings.rs](wasm/src/settings.rs).

To rebuild, install Rust 1.100.0 with the `wasm32-wasip3` target and check out `mn-sdk` and
`mn-skills` beside the catalog. Without `--write`, the script only checks the packaged bytes.

```bash
python3.12 scripts/rebuild_blueprint_wit.py mac_security_investigator \
  --sdk ../mirror-neuron-set/mn-sdk --skills ../mirror-neuron-set/mn-skills \
  --target-dir /tmp/mn-mac-build --write
```

Test it from the catalog root:

```bash
python3.12 -m pytest tests/test_mac_security_investigator.py -q
```

```bash
(cd mac_security_investigator/wasm && cargo +1.100.0 test)
```

See [SPEC.md](SPEC.md) for the full contract.
