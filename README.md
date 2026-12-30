# OtterDesk Blueprints

Python workers use Python 3.12, matching the MirrorNeuron runtime and SDK. Python base images select 3.12; CUDA and ROS Jazzy images verify that minor during their build. The ROS detector retains PyTorch 2.7.1 and CUDA 12.8 through matching Python 3.12 wheels.

`otterdesk-blueprints` is a self-contained OtterDesk-facing worker blueprint catalog. Each blueprint folder includes
its own manifest, configuration, payloads, README, and user-facing `SPEC.md`.

The [runtime compatibility inventory](docs/wasm-portability.md) lists the Wasm stages, complete workflow requirements and WIT coverage of all packaged skills.

Domain hooks access models through `mn_sdk.blueprint.models`. Each blueprint declares its product behavior, skills and SDK components. RAG and OCR components own the model specifications for their operations.

All published blueprints declare the Markdown context profile.
Architecture, Litigation, VC, Computer Use and Mac security investigator use Membrane v2
runtime recall. Drug Discovery uses Membrane source intelligence for input, output
and procedure questions; other blueprints disable worker context consumers. Computer
Use retains Job-private navigation hints through its memory engine. See
[the catalog audit and runtime prerequisites](CONTEXT_ENGINE.md).
Every active context consumer prepares Membrane SDK 2.1 and the v2 RPC service.
The shared runtime readiness check rejects older engines before submission;
the Markdown record label `mn.context.text.v1` remains valid on v2.

For a new co-worker, follow [How to create an OtterDesk blueprint](how_to_create_blueprints.md).

## Blueprint repositories

Each blueprint submodule points to a `MirrorNeuronLab` repository listed
in `.gitmodules`. The catalog pins each submodule to a commit. `gtm_advisor` is an
ordinary folder in this repository. `index.json` controls which packages appear in the catalog.

Clone the catalog and its pinned blueprints:

```bash
git clone --recurse-submodules git@github.com:MirrorNeuronLab/otterdesk-blueprints.git
```

To update an existing `development` checkout and all its submodules:

```bash
./scripts/git-pull-all.sh
```

The script pulls the catalog first, then each submodule's latest `development`,
and clones any submodule that is missing. It only fast-forwards. A repository
with diverged commits, conflicting local changes or another branch is left as
it is and listed at the end.

To load the exact commits recorded by the catalog instead, run:

```bash
git submodule update --init --recursive
```

Use `development` for local work in the catalog and every submodule. On a new
checkout, switch to `development` after initializing the submodules. Create the
branch from the current commit if it does not exist yet.

Commit and push changes to `development` in every blueprint, then the catalog:

```bash
./scripts/git-push-all.sh "Describe the changes"
```

The script requires every checkout to be on `development` before it stages
all non-ignored changes. It pushes each submodule before committing its updated
pin in the parent. Ordinary blueprint folders are committed with their
containing repository.

When the production runtime is ready, run the release script from clean
`development` checkouts with every updated submodule pin committed:

```bash
./scripts/sync-development-to-main.sh --dry-run
./scripts/sync-development-to-main.sh
```

The script fast-forwards `origin/main` in each submodule before updating the
catalog. It also fast-forwards local `main` when that branch is not checked out
in another worktree; occupied branches and their worktrees stay unchanged.
If a push fails, resolve the Git error and rerun the script.

Release a blueprint to the hosted catalog, which clients read with
`MN_BLUEPRINT_SOURCE=host`:

```bash
./scripts/release-blueprint.sh vc_assistant           # Build and check only
./scripts/release-blueprint.sh vc_assistant --apply   # Upload and activate
```

The packages go to a private Google Artifact Registry repository. The script adds
the blueprint to the live release, so other hosted blueprints stay published. It
needs a sibling `mirror-neuron-set/mn-deploy` checkout, `mn-sdk`, and
`gcloud auth login`. It releases only committed source. To remove a hosted
blueprint, use `mn-deploy/scripts/release/blueprints-host.sh`.

Submodule download URLs use HTTPS. The private VC Assistant repositories require GitHub credentials with repository access.
This development checkout uses SSH origins for the separate repositories.
MirrorNeuron's GitHub source loads submodules at their recorded commits, never
the latest branch tip. Local development (`MN_BLUEPRINT_SOURCE=local` and
`MN_BLUEPRINT_LOCAL` pointing here) reads the existing folders directly without
fetching or changing their checked-out state. Plain blueprint folders remain
supported in both modes. GitHub's source ZIP archives omit submodule contents;
use a recursive clone for a complete checkout.

Create a new blueprint and its public repository:

```bash
./scripts/create_blueprint.sh -n my_blueprint
```

The name is required: use 1–64 lowercase letters, numbers, underscores or
hyphens, starting with a letter. The script requires Git, Python 3.9 or newer,
and an authenticated `gh` with permission to create repositories in
`MirrorNeuronLab`. SSH push access to GitHub is also required.

It creates `MirrorNeuronLab/mn-blueprint-my_blueprint`, pushes a starter on
`main`, and checks out `development` in the new pinned submodule. The starter
includes an MIT license, ignore rules, Python 3.12 configuration, canonical
workflow documents, a domain package, a reserved steps folder, a user manual,
and an offline test. Its one stock Native step returns an empty result;
it performs no domain actions or model calls. Standard Chat and MCP supervision
are declared; conversation uses the runtime's configured response model when
asked. Worker memory and RAG are disabled in the starter.

Creation stages the new submodule pin and `.gitmodules`, leaving the catalog
commit and `index.json` unchanged. Existing folders and GitHub repositories
are never overwritten. Finish the mission, behavior and tests before adding
the folder name to `index.json` for catalog publication. Use
`./scripts/git-push-all.sh "Add my_blueprint blueprint"` to commit and push the
catalog pin to `development`. Catalog maintenance scripts live in `scripts/`
and starter files live in `templates/blueprint/`.

## Quick Start

List available blueprints:

```bash
mn blueprint list
```

Run a catalog blueprint:

```bash
mn blueprint run <blueprint_id>
```

Run a checked-in folder directly:

```bash
cd <blueprint_id>
mn blueprint run .
```

Run repository tests:

```bash
python3.12 -m venv .venv
.venv/bin/python -m pip install -r requirements-test.txt
.venv/bin/python -m pytest -q
```

Handler contract tests import source payloads while executing in temporary
workdirs. Dependency session files must remain outside catalog packages.
Test subjects resolve only inside this catalog checkout. Retired Legal Assistant,
Purchasing Manager, and SMTP GTM identities are checked for absence rather than
borrowed from sibling packages. Procurement checks use `procurement_manager`;
the local, unpublished GTM advisor has mock-provider coverage of approval, replay,
draft integrity, stop, suppression, spending limits and uncertain sends.

See [Runtime DAG Flow Patterns](DAG_FLOW_PATTERNS.md) for the catalog's
event-driven, fork/join, service, and linear flow contracts.

Run-input configuration uses the shared SDK block helpers in
`mn_sdk.blueprint.inputs`. `@/` means the blueprint root, for example
`@/examples/sample_inputs`; ordinary staged relative paths use the worker root.
The SDK owns default/override merging, linked input paths and immutable saved
input artifacts. Blueprint hooks retain domain normalization and validation.
Use an updated SDK and reprepare existing Job definitions after this change.
See [shared block ownership](SHARED_BLOCKS.md) before you write a helper. It lists
the shared skills and SDK functions, and what each blueprint keeps for itself.

## Persistent co-worker conversation

Every published blueprint declares the stable Job response service. After
hiring, OtterDesk can ask bounded questions about the co-worker's role, safe
configuration, schedule, and latest work when it has never run, is idle,
paused, scheduled, completed, failed, or archived. Sending a question never
starts the target co-worker.

Core owns this response service outside the workflow DAG. It uses sanitized Job
context and Job-scoped knowledge, never a blueprint-defined service node or
command, and excludes credentials, private source data, and unrestricted
artifacts from its responses.

The catalog contract tests also expect this repository to live beside the companion
`mn-sdk`, `mn-skills` and `mn-motifs` folders because they import shared helpers
and render shared worker templates.

## Catalog

Categories are Business (finance, legal, procurement, and office work), Research
(scientific research), Engineering (software and cybersecurity), Physical AI
(cameras and robots), and Other (miscellaneous). `category.json` defines the
ordered taxonomy; each manifest references its category in `extensions/product.json`.

| Blueprint | Category | Purpose |
| --- | --- | --- |
| [`general_computer_use`](general_computer_use/README.md) | Other | Computer Use: Mac tasks through a dedicated native helper, a small local screen model, a built-in safety check, 24 GB RAM and private Membrane navigation memory. |
| [`gtm_advisor`](gtm_advisor/README.md) | Business | Turns one request into scored accounts, verified contacts and reviewed emails. Decisions use your MirrorNeuron model. The data, email and CRM provider is a mock. |
| [`drug_discovery_research_assistant`](drug_discovery_research_assistant/README.md) | Research | Runs one discovery cycle, evaluates five distinct molecules, writes a review packet to `~/Downloads/drug-discovery-research-assistant`, and completes. |
| [`ct_reader`](ct_reader/README.md) | Research | Experimental NVIDIA CT reader with Chat uploads and local NIfTI preview. Not for real diagnosis. Requires one NVIDIA GPU with 48 GiB memory. |
| [`ocr_worker`](ocr_worker/README.md) | Other | Extracts text and page regions from images and PDFs using lazy Nemotron OCR v2. Requires a 48 GiB NVIDIA GPU. |
| [`transcription_worker`](transcription_worker/README.md) | Other | Transcribes an audio folder to Markdown using lazy Nemotron 3.5 NVFP4 on Blackwell. Includes the full Bdb001 WAV sample; defaults to 96 GiB GPU memory. |
| [`web_lab_operator`](web_lab_operator/README.md) | Research | Monitors a live OpenUSD workcell in Isaac Sim and lets the operator position the simulated arm and inspection equipment from two camera views. |
| [`lidar_scene_builder`](lidar_scene_builder/README.md) | Physical AI | Converts a registered SLIM LiDAR point cloud to OpenUSD with NVIDIA NuRec and publishes an interactive preview. Requires one NVIDIA GPU with at least 48 GiB of memory. |
| [`software_architecture_advisor`](software_architecture_advisor/README.md) | Engineering | A read-only architecture advisor with hundreds of sandboxed OpenCode review tasks, dynamic follow-ups, 150 report aspects, cumulative snapshot data, an offline dashboard, evidence and proposed work packages. |
| [`software_verifier_suite`](software_verifier_suite/README.md) | Engineering | Coordinates four specialist reports, waits for rule approval, follows each problem from its evidence to a cause and publishes one tabbed verification verdict. |
| [`functional_verifier`](functional_verifier/README.md) | Engineering | Traces analysis documents to generated tests and implementation, checks assertions and compares behavior across revisions. |
| [`security_verifier`](security_verifier/README.md) | Engineering | Reviews access controls, credential handling, dependency evidence and privileged workflows in context. |
| [`compatibility_verifier`](compatibility_verifier/README.md) | Engineering | Compares public interfaces, package entry points, schemas and target-specific integration evidence. |
| [`reliability_verifier`](reliability_verifier/README.md) | Engineering | Checks failure recovery and compares repeated workload measurements against approved resource limits. |
| [`procurement_manager`](procurement_manager/README.md) | Business | Compares supplier quotes and purchase options on full cost and fit, shows what could change the result and drafts the questions to send suppliers. Review-only; runs entirely in Wasmtime. |
| [`mac_security_investigator`](mac_security_investigator/README.md) | Engineering | Checks a Mac's protection settings, startup items, apps, browser extensions and open ports, watches its security log, and publishes rated risks with fixes, changes since the last scan and coverage gaps. |
| [`cctv_operator`](cctv_operator/README.md) | Physical AI | Up to four RTSP cameras with live previews, NVIDIA video captions, saved observations and a shared monitoring goal. |
| [`microduck_controller`](microduck_controller/README.md) | Physical AI | Lets an OtterDesk user control the live Microduck MuJoCo simulation in ordinary language through bounded MCP actions, deterministic ball navigation, and stoppable continuous free play. |
| [`litigation_analyst`](litigation_analyst/README.md) | Business | Tests competing explanations against legal-document folders and follows connections across documents to reviewed draft conclusions, with exact citations. Defaults to a synthetic sample on Wasmtime workers. |
| [`financial_advisor`](financial_advisor/README.md) | Business | Reviews financial documents and prepares a grounded advisory packet. |
| [`vc_assistant`](vc_assistant/README.md) | Business | Preferred VC screening blueprint. All 22 workers use Wasmtime and consume skills through WIT. |
| [`vc_assistant_docker`](vc_assistant_docker/README.md) | Business | Docker compatibility variant for Python workers processing startup document packets. |
| [`vc_assistant_no_docker`](vc_assistant_no_docker/README.md) | Business | Native Python compatibility variant for Native runner installations. |

## Folder Contract

Most blueprint folders contain:

| Path | Purpose |
| --- | --- |
| `README.md` | Self-contained quickstart, inspection notes, and validation guidance. |
| `SPEC.md` | User-facing problem, outcome, evaluation criteria, limits, and upgrade path. |
| `TERM.md` | Terms, assumptions, or domain notes when present. |
| `manifest.json` | Canonical blueprint/v1 identity, semantic release version, and role-document references. |
| `workflow.json` | Logical topology and workflow policies. |
| `execution.json` | Agents, workers, runtime requirements, services, and schedules. |
| `contracts.json` | Inputs, outputs, artifacts, validation, status, and privacy. |
| `extensions/` | Versioned platform and product descriptors. |
| `config/default.json` | Default launch configuration and mock/sample inputs. |
| `config/overwrite.json` | Optional local overrides. Do not commit customer secrets. |
| `knowledge/` | Optional reference documents, seeded and indexed by the runtime for conversation RAG. |
| `payloads/` | Worker code, prompts, policies, fixtures, and support files. |

Blueprints that retain knowledge, RAG, or application state across executions
declare `resources` in `extensions/storage.json` through `mn.storage`. Core creates one
stable job-data directory per hired/configured job:

```text
$MN_HOME/job-data/<job-id>/
  knowledge/
  databases/rag/
  state/
```

The bundle's knowledge seed is copied only when the stable job is initialized
or explicitly reset. Later runs share that directory and never overwrite user
edits. Run inputs, outputs, logs, and artifacts remain run-scoped. Two jobs
created from the same blueprint receive different job-data directories and RAG
databases.

The standard payload layout places product policy in `payloads/domain/` and
logical collaboration graphs in `payloads/steps/`. Worker build and sandbox
assets live in sibling directories such as `docker_worker/`. Declare each executable specialist through a stock
`block` and select its `runner` in the execution configuration. The compiler
supplies the Python worker entry point and its environment. Keep step
dependencies in `workflow.json` and collaboration inside the step's `StepSpec`.

## Safety Checklist

- Review `manifest.json`, `payloads/`, and `pass_env` before live runs.
- Start with mock, dry-run, or quick-test settings before enabling real external services.
- Keep customer-specific inputs and secrets in local overrides or environment variables.
- Update the local blueprint README and `SPEC.md` when behavior, inputs, outputs, or limits change.
- Declare durable resources by logical name, validated relative path, access
  mode, and optional `@/` bundle seed. Never declare or accept a host path.

## Canonical packages

`index.json` is an ordered list of published package paths. Names, descriptions,
versions, requirements, and product information come from each package's documents.
Catalog reads validate data without importing Python code or preparing resources.
All folders and ZIPs use `https://mirrorneuron.io/schemas/blueprint/v1/manifest.schema.json`.
Catalog tools use `mn_sdk.blueprints` to read, compile and export packages.
Authored Python payloads import their capabilities from `mn_sdk.blueprint`.
External dependencies remain declared; offline vendoring is optional.

The `software_architecture_advisor` blueprint accepts a public HTTPS GitHub repository URL or local source folder and combines structural analysis with bounded OpenCode review tasks on the Docker runner. It publishes 23 report sections covering 150 aspects. See [Architecture Advisor](software_architecture_advisor/README.md).

SDK workflow capabilities are declared in the `packages` array in
`dependencies.json`. Domain skills belong in `skills` and agents in `agents`.

Docker workers and Native Python workers can mix Python skills, npm libraries and GitHub Agent Skills in the same `skills` array. Keep the existing `pip` record for Python. For example, these declarations prepare the Vercel SDK for worker imports and make Slack available for a job to connect:

```json
{
  "skills": [
    { "type": "npm", "source": "npmjs", "name": "@vercel/connect", "version": "^2.5.0" },
    { "type": "agent_skill", "source": "github", "repo": "vercel/vercel-plugin", "ref": "main", "name": "vercel-connect", "integrations": ["slack"] }
  ]
}
```

Preparation locks npm versions and integrity hashes and stages the Agent Skill from an exact Git commit. Workers can locate installed npm packages through `MN_NPM_MODULES`. Docker images use `/node_modules`. Native workers use the selected host’s cache and require npm on that host. A new Agent Skill stays disabled until `mn job skills enable vercel-connect --job-id <job-id>` or a successful explicit Slack connection. Use `mn job integrations add slack --job-id <job-id>` to make Slack visible without enabling delivery. Use `mn job connect slack --name acme-slack --job-id <job-id>` to authorize and select a public channel. CCTV declares the Agent Skill and runs Slack calls through OtterDesk’s managed service.
The SDK is one package, `mn-sdk`; its `extras` select the capabilities that a
blueprint uses. Skills keep their own distribution names and version ranges:

```json
{"type": "pip", "source": "gar", "name": "mn-sdk", "version": ">=0.1.5", "extras": ["mcp", "rag"]}
```

Local installation takes the SDK from the `mn-sdk` checkout and skills
from `mn-skills` or this blueprint's `payloads/skills` projects by distribution
name, ignoring the declared release version. Local setup enables
`MN_USE_LOCAL_SKILLS=1`. Binary mode retains GAR pins and does not select bundled
skill source automatically. The same declaration works in both modes; source
paths are prepared by the SDK rather than authored in dependency records.
Each blueprint activates only its declared SDK capability closure.

## Shared conversation knowledge

Every blueprint may include a root `knowledge/` directory of reference documents.
The SDK stages it as a Core-owned seed for the isolated Job `knowledge/` resource
and enables RAG by default when documents are present. An explicit `mn.rag.enabled:
false` opts out of retrieval. Existing explicit knowledge seeds must be migrated
rather than combined silently with a second root seed.

The response service prepares the index and retrieves relevant knowledge for
capability, findings, and explanation questions, alongside current Job evidence.
Documents are reference data, not executable instructions or live observations.
Mark fictional fixtures as synthetic in each document. Actual findings come from
current evidence or declared read tools. Adding a seed does not overwrite an
existing Job's documents; existing Jobs need an explicit knowledge import or update.

## Dependency ranges

Every catalog package with Python workers declares `mn-sdk>=0.1.5`. Skills and
third-party libraries keep their own version ranges in `dependencies.json`. The compiler records the
resolved component versions for the submitted Job.

## GTM advisor

[`gtm_advisor`](gtm_advisor/README.md) replaces the `gtm_planner` and `gtm_executor` pair. One worker plans a request, finds and scores accounts, finds contacts, drafts emails and follows up. Each email needs your approval. All outside data, email and CRM calls use the `mock_connector_skill` from `mn-skills`, so results are fictional and nothing is sent.

## Runtime activity

Import `report_activity` and `activity_operation` from `mn_sdk.blueprint.hooks`.
Call `report_activity(message, kind="action", level="info", owner_blueprint=..., step_id=..., run_dir=...)` for actual domain work and
observed findings. `kind` is `action`, `result`, `finding`, `milestone`, or
`diagnostic`; `level` is `debug`, `info`, `warning`, or `error`.
Use `activity_operation(message, completed=...)` around a synchronous
domain operation when action/result reporting is sufficient. Do not define
blueprint-local formatters, publishers, stdout prefixes, or event clocks.
The SDK supplies the canonical `mn.runtime.event.v1` envelope with identity,
UTC timestamp, blueprint owner, run, step, and agent attribution. Existing
shell/native protocol records are normalized by Core at publication.
Only report observed facts; unchanged frame sampling and model bookkeeping
belong in diagnostics. Full outputs remain in artifacts.


## Standard Job MCP supervision

Every blueprint declares the required `mn.mcp` extension independently of
`mn.response`. The versioned profile is `mn.mcp.supervision.v1`; the public
endpoint is `/api/v1/jobs/{job_id}/mcp`. The prepared Job stores the installed
manual from `knowledge/user_manual.md`, its SHA-256, and its declared tool
schemas. Discovery works before a run and while a domain service is offline.

The SDK MCP component owns these common tools: `get_user_manual`,
`get_capabilities`, `get_job_profile`, `get_job_context`, `get_run_status`,
`get_run_results`, `start_run`, `pause_run`, `resume_run`, `stop_run`,
`watch_job_activity`, and `get_operation_status`. `ask_job` and `get_job_turn`
are optional conversation tools. Asking never starts or resumes work. Reads
without a run ID select the latest run and return an explicit empty run when
work has never started. Pause preserves resumability; stop cancels execution.
Run controls accept only runtime-issued execution IDs belonging to the bound
Job. Output IDs remain distinct from Job and execution IDs.

Domain tools use unprefixed verb-resource `lower_snake_case` names, descriptions,
native JSON argument types, input/output schemas, and effect annotations.
Shared names are reserved. Readiness, service selection, activity, and async
completion bindings belong in the declaration. The SDK stages the manual and
registers, validates, and wraps declared tools; blueprints implement domain
behavior. Domain polling uses the same `get_operation_status` public surface.

Every ordinary result uses `mn.mcp.tool_result.v1` in `structuredContent`, with
`tool`, `request_id`, `job_id`, `blueprint_id`, `run_id`, `status`,
`operation_id`, typed `data`, and structured `error`. Operation states are
`accepted`, `running`, `completed`, `failed`, `cancelled`, `superseded`, and
`timed_out`; actual workflow state stays in `data`. Acceptance is not observed
completion. Mutations require caller-generated request IDs; durable Job-scoped
claims deduplicate identical retries and reject conflicting reuse. Operation
polling stays bound to its original Job and run. MCP input-required responses
continue to use the existing MRTR protocol.

Launch credentials travel only in authenticated, main-process-supplied
`_meta["mn.launch"]` request metadata, validated through the existing launch
contract. They are excluded from advertised arguments, tool results, logs,
conversation history, and durable operation records. REST and MCP transitions
use the same SDK integration helper; Core owns actual execution state. The API
owns authentication, endpoint identity, and owner routing.

This is a coordinated replacement with no public compatibility aliases.
`get_latest_run` is replaced by `get_run_status`; `free_play` is renamed
`start_free_play`. Configuration, scheduling, approvals, retries, and destructive
data management retain their existing APIs. Peers can still read each other's
published work. Their stable Job mailboxes also accept addressed notes while a
peer is stopped.

## MCP Skills

The supervision server implements the stable
[`io.modelcontextprotocol/skills` extension](https://skills.extensions.modelcontextprotocol.io/specification/stable/skills)
on MCP 2026-07-28 and later. `server/discover` advertises the extension and
resources support. `skills/list` and `skills/get` return a complete, private
cacheable manifest; `resources/read` serves exactly its declared files. Optional
`resources/directory/read` supports bounded directory exploration. Unknown skill
URIs, cursors, and resource paths return `-32602`.

The SDK generates one `skill://<blueprint-name>/SKILL.md`, the installed
`references/user_manual.md`, and `references/tools.json`. Each manifest entry
includes its exact UTF-8 byte size and SHA-256 digest. The prepared Job's blueprint
revision and manual remain authoritative even when the catalog changes or a
worker is offline. Loading a skill grants no action permission. Live readiness
still comes from `get_capabilities`; runtime receipts establish completion.

## MCP support by blueprint

The indexed packages and the local GTM advisor support the common supervision
tools and an installed supervision Skill. Optional conversation tools follow
`mn.response`. The published inventory lives in `index.json`.

| Blueprint | Additional domain tools |
|---|---|
| CCTV operator | Read NVIDIA analysis status/activity, saved video captions and timing; change monitoring goals. |
| ROS AMR controller | Read robot status, navigate to a zone, cancel navigation, adjust motion |
| CT reader | Common supervision |
| Drug discovery research assistant | Common supervision |
| GTM advisor | Common supervision |
| Litigation analyst | Common supervision |
| Mac security investigator | Common supervision |
| Procurement manager | Common supervision |
| Computer Use | Common supervision |
| Web lab operator | Common supervision |
| Software architecture advisor | Common supervision |
| Software verifier suite | Common supervision |
| VC assistant | Common supervision |

The `tests/test_mcp_*.py` suites verify installed manual and Skill digests,
advertised schemas, never-run behavior, run controls, deduplication and identity
checks. Domain control tests also exercise forwarding and worker registration.

The MCP-enabled packages require the coordinated SDK family from `1.3.61.dev12` onward, below `2.0`. That floor accepts the matching local source revision and final `1.3.61` release; local installs keep their real SCM versions.

## Software verifier suite family

Each standalone specialist requests one CPU core, 1 GiB of memory and 1 GiB of disk using Core’s shared allocation mode. Specialists inside a coordinated run use that job’s allocation.

Hire Software verifier suite in OtterDesk to add its coordinator and four specialists
to one collaboration board. Read updates and answer any member in the shared suite chat. Start the coordinator and approve its rules. Each
independent assignment starts the matching specialist with the captured source.
The manager records outstanding checks and reviews late results against their
original assignments. Removing a specialist narrows coverage. Archiving the coordinator archives the original hires, including detached specialists.

Run any specialist independently, or run the coordinator for one report covering functional intent, verified defects, integration and regression, security and authorization, and independent test quality. Give either a source folder or a prepared Git comparison. The report connects a requirement in an analysis document to the generated test, the implementation, and the observed result where that mapping is available. It preserves suite-level provenance when a case has no recorded passage. The shared verification skill can collect named pytest cases in a local, network-isolated container and also accepts independently recorded CI results. The coordinator publishes findings, coverage gaps, and the verdict in JSON, Markdown and HTML.

[`software_verifier_suite`](software_verifier_suite/README.md) reads a local
repository checkout or source/docs folder, extracts software expectations into
editable `rules.md`, asks the supervisor to approve the full list in Chat, and
verifies each approved rule separately against captured source.
Its report table includes pass/fail/unknown, exact evidence references and 0–1
confidence. Add or override rules in Job `knowledge/rules/*.md`; replace mode
uses only a supervisor-edited list. Source and tests are never executed.

The blueprint uses the static-code-analysis and code-search skills. Its additive
offline `TextSearchIndex` API needs the code-search skill release
`>=1.3.61.dev5,<2` before binary distribution; local mode uses current sibling
skill source. Managed delegation also requires the stable Job mailbox contract.

## Reusable block composition

Catalog packages use stock blocks with domain hooks.
The catalog gate rejects legacy entrypoint wrappers and blueprint-owned capability
adapters. Shared blocks own execution receipts, effect reconciliation, managed
model access, native-device transport and verified file publication. Core owns
scheduling, joins, child workflows, physical delivery and accepted event-state
transitions. Blueprints retain their domain formulas, evidence qualifications,
prompts, review authority and report content.

At the original block migration, the offline catalog regression
(`python -m pytest tests vc_assistant_docker/tests -q`) passed **1,378 cases with 29 skips** at this source checkpoint. SDK CI passes
3,571 cases at its existing coverage floor; the block gate passed 473 cases at
its existing floor. Installed SDK dev34 / blocks dev33 / common dev30 test
candidates previously exercised the retired four-worker CCTV graph. CCTV 6.0
uses a Compose microservice and one SDK-monitored streaming operator; its current
checks and live results are recorded in `cctv_operator/VALIDATION.md`. Earlier
installed-package probes cover Litigation's child workflow, all 21 VC specialists
and Microduck's native binding. These are source/test candidates, not releases.

Historical migration measurements (CCTV 6.0 replaces its former implementation):

| Blueprint | Before | Current | Change | Python files |
| --- | ---: | ---: | ---: | ---: |
| Architecture Advisor | 9,241 | 7,158 | -2,083 (-22.5%) | 79 → 50 |
| CCTV Operator 5.x (retired) | 6,893 | 6,046 | -847 (-12.3%) | 44 → 46 |
| Software verifier suite | 1,354 | 1,321 | -33 (-2.4%) | 30 → 15 |
| CT Reader | 247 | 193 | -54 (-21.9%) | 8 → 6 |
| Drug Discovery Research Assistant | 3,590 | 2,887 | -703 (-19.6%) | 46 → 23 |
| Financial Advisor | 3,462 | 2,796 | -666 (-19.2%) | 46 → 23 |
| Litigation Analyst | 6,604 | 6,687 | +83 (+1.3%) | 79 → 62 |
| Mac Security Investigator | 752 | 593 | -159 (-21.1%) | 24 → 11 |
| Microduck Controller | 3,884 | 3,810 | -74 (-1.9%) | 23 → 16 |
| Procurement Manager | 4,223 | 3,859 | -364 (-8.6%) | 34 → 17 |
| Research Assistant | 3,131 | 2,782 | -349 (-11.1%) | 34 → 17 |
| ROS AMR Controller | 5,925 | 5,935 | +10 (+0.2%) | 32 → 34 |
| VC Assistant | 9,294 | 8,344 | -950 (-10.2%) | 69 → 55 |
| **All thirteen** | **58,600** | **52,411** | **-6,189 (-10.6%)** | **548 → 375** |

These counts cover `payloads/**/*.py`, excluding directories named `tests`.
Vendored test files shipped directly inside payload directories are included in
both baselines. Repository tests, shared dependencies, documentation and generated
files are excluded. Retained custom domain policy is included.
The size audit retains two small increases: Litigation's case-source,
terminal-decision and audit-database integrity checks exceed its removed wrappers
by 83 lines; ROS adds a 10-line domain hook recording completed service shutdown.
Those product-specific checks remain in the blueprint. The catalog-wide reduction
includes their full cost and both staged Microduck source copies.

Python catalog blueprints declare `mn-sdk` with the `blueprint-blocks` extra.
Single-specialist phases declare blocks in `extensions/blocks.json`; custom
collaboration graphs keep their `StepSpec` and bind each specialist to the stock
SDK worker. Core continues to schedule joins, child workflows, native Compose
projects and the camera event loop. Domain hooks retain product decisions,
evidence rules, prompts, native protocols and report content.

New blueprints should start with the smallest suitable existing block, including
structured assessment, report publication or native computation when their
contracts fit. Custom policy compositions use domain-operation hooks. Declare
inputs, outputs, hook references, package versions, deadlines and call limits once.
Do not add local agent factories or another workflow runner. Keep domain hooks
small by calling focused policy functions and existing skill APIs. Custom code is
appropriate for specialized review authority, native protocols and domain policy.
Canonical declarations get a compiler lock. Inline specialists use the blueprint
release revision. The compiler supplies their worker parameters.

Every worker runs in a sandbox. Anthropic's sandbox-runtime confines Native and
Wasm workers, and NVIDIA OpenShell confines Docker workers. A worker reaches its
workspace, its declared job storage and Core. A `policy` in the worker's options
adds the files, runtime services, microservices and hosts that it needs, and the
same policy works on each runner. Name a host only on the step that uses it, so
that steps reading private inputs cannot send them anywhere. See
[Select the runner](how_to_create_blueprints.md#select-the-runner).

Some work cannot run in a sandbox. The web browser skill and CCTV's cameras and
models run as microservices, and macOS log collection runs through a host skill.
Workers call these by name.

`tests/test_catalog_blocks.py` checks the block locks and hooks of every package
that uses stock blocks. Focused suites exercise worker replay, verified publication barriers,
human approvals, child-round tasks, partial service startup and cleanup. Offline
sample fixtures execute compiled worker bindings; they do not replace Core's
scheduler or establish live model, CUDA, camera or robot qualification.

Open a completed run’s report to read the assessment against its source records and coverage. Camera and hotel monitors also offer a downloadable snapshot while running. At shutdown, those monitors and the warehouse simulation save a standalone `report.html`.

Stage-aware OtterDesk conversation guidance and each blueprint's saved-instruction boundary are documented in [conversation experience](docs/conversation-experience.md). These assets extend the app and packages using the existing runtime contracts.

The opt-in [conversation experience E2E suite](tests/e2e/README.md) exercises every
published blueprint through the desktop GUI with real CPU conversation replies
and synthetic workflow inputs. Its [experience review](docs/conversation-e2e-review.md)
distinguishes completed journeys, observed defects and missing evidence.

## Test ownership

OtterDesk blueprint contracts, package transport, dependency/activity checks and
current native context integrations live in this repository’s existing test
suite. Runtime contracts and the `mn-blueprints` demo catalog stay in
`mn-system-tests`. See [test commands and opt-in integration gates](tests/README.md).
