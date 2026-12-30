# Mac security investigator user manual

## What a scan does

Start a run on the Mac you want to check. The co-worker reads its protection settings, software that
starts automatically, apps, browser extensions and open network ports. It then watches the security
log for two minutes. A scan takes a little over two minutes, changes nothing and needs no
administrator password.

macOS may ask for access to browser data. The scan continues if you refuse and lists the gap.

## Read the report

The default output folder is `~/Downloads/mac-security-investigator`. You can change it in
configuration. Open the web report when the run finishes:

- **Assessment**: the overall rating, then each finding with the reason and the fix.
- **Changes**: what is new, removed or different since the previous scan.
- **Settings** and **Software**: everything that was read.
- **Security events**: log records from the two-minute watch.
- **Coverage**: what could not be checked.

The folder also has the Markdown report, the full result and the evidence as JSON.

## How risks are rated

The rules are fixed. The overall rating is the most serious finding.

- **High**: a main protection is off, or startup software behaves the way malware often does.
- **Medium**: a protection is missing, or software needs a check.
- **Low**: worth knowing.
- **Not rated**: the settings could not be read.

A finding shows exposure. It does not prove malware, and a low rating does not prove that the Mac is
safe. This is not an antivirus: it does not scan file contents. It cannot see Safari extensions,
login items that apps manage in System Settings, other accounts' scheduled jobs or ports, or
activity outside the two minutes.

## If something looks wrong

Do not open a program you don't recognize. Follow the fix in the finding. For a high startup finding,
disconnect from the network and ask someone you trust to look before you delete files. After a fix,
run another scan and check **Changes**.

See the [conversation guide](conversation_guide.md) for a report walkthrough. Chat explains the
method and points to the saved report for private findings. Keep private evidence on a standalone
local runtime.

## Supervision

The SDK provides the shared MCP supervision tools. Use `get_capabilities` for available controls,
`start_run` to begin a scan and `stop_run` to end active work. Pause and resume use the Run controls.
Track asynchronous actions with `get_operation_status`. Check the runtime outcome after it accepts an
operation. Tool mutations require a request ID.
