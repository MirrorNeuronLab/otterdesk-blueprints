# Mac security investigator

Version 4.0.0. A read-only co-worker that finds security risks on the Mac it runs on.

Version 4 replaces two earlier packages: the Native runner blueprint with this ID and
`mac_security_investigator_wasm`. It adds the Mac inspection, risk ratings and comparison between
scans. The Native runner's retrospective analysis of startup snapshots is retired.

## Scan

- A run is a standard batch. The output folder is the only operator setting.
- The first step inspects the Mac with `macos-posture.inspect`, then observes the unified log for
  120 seconds with `macos-logs.observe`. The executor's connection fixes the log scope to
  `syspolicyd` and `amfid` and names the host epoch.
- Only the first step can read the Mac. Only the last step can move the comparison baseline.
- Placement requires Darwin and `runtime.placement.must_run_local: true`. Private evidence requires
  a standalone runtime without shared-output replication.
- The scan uses the current account's permissions. It never asks for elevation, changes a setting,
  opens a listed program or sends data to another service.
- The co-worker is idle between runs.

## Risk rules

Rules are fixed and run in the guest. No model takes part. A rule describes exposure and always
records `malicious_intent: not_established`.

| Severity | Meaning | Rules |
| --- | --- | --- |
| High | Fix first: a main protection is off, or startup software behaves like malware | FileVault, System Integrity Protection or Gatekeeper off; update or security sites redirected; startup item that downloads or decodes code, changed after signing, can be replaced without approval, or runs unsigned from a temporary, shared or Downloads folder; extension from outside the store with wide access |
| Medium | Protection is missing or needs a check | Firewall off; sealed volume off; System Integrity Protection partly off; automatic login; no password after the screen locks; automatic security updates off; updates waiting; no update check for more than 14 days; remote login, screen sharing, remote management or remote Apple events on; SSH key files other accounts can open; unsigned startup programs and apps; startup programs in hidden folders; extension from outside the store; software signed by a different developer than before |
| Low | Worth knowing | Guest account; password needed only after more than 60 seconds; update downloads off; file sharing; web proxy; cron jobs; open ports while the firewall is on; startup scripts, package manager services and leftover items; unusual app certificates; store extensions that can read every site; new software that starts automatically; security log signals |

- A startup item, app or extension appears only in the most serious rule that it matches. Open
  ports join the firewall finding when the firewall is off. A software change is an extra finding.
- The overall rating is the most serious finding, not a score. If the settings could not be read and
  nothing is high or medium, the rating is **Not rated**.
- A setting that could not be read is Unknown. It never passes.
- The administrator account, device management, stealth mode, macOS version and malware definitions
  are shown for information.

## Changes between scans

The Job keeps one bounded baseline in its versioned state: names, developers and values from the
last published scan. The first attempt of a run pins what it compares with, so a retry reports the
same changes. The baseline moves only after publication. A run that finds a newer baseline leaves
it alone.

- A section is compared only if it was read in both scans. A partial list never shows a removal.
- A section or setting that could not be read keeps its last known baseline.
- Update times, pending update counts and malware definition versions are not reported as changes.
- Ports from 49152 up are assigned at random, so a program's port there is not compared.

## Evidence and privacy

Each section is a source in the immutable scan, with availability, completeness and gaps. Findings
cite exact records, and publication resolves each one against the hash-verified scan. Log rules
also check the path of the program that wrote the event.

The scan keeps names, versions, developers, locations and yes/no facts. It discards log message
text, startup arguments, key contents, hosts-file entries, account names and proxy addresses. Home
folder paths start with `~`. Names come from other software and are escaped in the report.

Chat's source index receives log events only. The inventory and the findings stay in the saved
report and evidence.

## Outputs

| File | Content | Required |
| --- | --- | --- |
| `final_artifact.json` | Rating, findings, changes, coverage and completeness (`mn.mac_security.analysis.v4`) | Yes |
| `evidence.json` | The records and receipts behind each finding | Yes |
| `report.md` | The report as Markdown | Yes |
| `web/index.html`, `web_ui.json` | The same report for OtterDesk's static viewer | No |

`completeness.status` is `complete_for_declared_scope` only when every section and the log watch
were complete. Otherwise it is `INCOMPLETE_SEARCH`, with each gap and its source.

## Limits

- It does not scan files for malware, verify the seal of every app, or check whether Apple revoked a
  certificate.
- It cannot see Safari extensions, login items that apps manage in System Settings, scheduled jobs
  of other accounts, ports opened by other accounts, passwords or the router.
- macOS can block browser data. The report then says so and names the manual check.
- The log watch covers two minutes. A quiet log says nothing about other times.
- Fixed limits: 60 seconds for the inspection, 400 apps, 400 extensions, 256 startup items, 4 MiB of
  log output and 2,000 log records. Reaching one is a gap.
- A missing or failed inspection leaves every section unknown. The run still reports the log watch.

The package uses `mn.mcp.supervision.v1` for the common Job and Run tools. Core observes the log
watch as an asynchronous pending WIT call. The 45-second guest liveness contract resumes when it
returns, and the 300-second worker deadline bounds the step.
