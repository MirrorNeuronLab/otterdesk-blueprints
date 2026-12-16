# Procurement Manager (Wasmtime)

`Blueprint ID:` `procurement_manager_wasm`
`Category:` `Business`

Procurement Manager turns a business purchase request into a source-grounded,
review-only procurement decision packet. It supports property, rentals, cars,
airline tickets, office equipment, software, services, and other custom or
heavy-asset purchases. Put a plain-text request, supplier evidence,
requirements, public links, and supporting documents in the input folder. It
retrieves approved local evidence, performs bounded public research, tests hard
constraints, and writes an approval-ready numerical comparison without
transacting.

The default business case compares three on-edge AI workstations for a Boston
engineering office: Apple Mac Studio M5 Max, NVIDIA DGX Spark, and the
AMD-powered HP Z2 Mini G1a. It uses bundled sample inputs with public research
links. Exact prices, stock, and business terms must be verified before approval.

## Process and agents

Every step runs in Wasmtime as one Rust WASI command
(`wasm/procurement-worker.wasm`). No Docker or Python worker is needed. Run
`mn blueprint run ./procurement_manager_wasm` from the catalog checkout.

The seven steps match the Python blueprint, `procurement_manager`:

- `frame_purchase_request` captures the staged input files, converts them with
  the docs-to-markdown skill, and asks the model for the intake plan.
- `build_purchase_evidence` retrieves playbook and document context lexically.
- `assess_procurement_case` evaluates a saved `procurement_case.json` with exact
  decimal arithmetic.
- `compare_purchase_options` researches public sources (the public
  [agent-browser](https://github.com/vercel-labs/agent-browser) skill for
  supplied links, and the public-research-orchestrator skill for searches),
  computes lifecycle cost, and reviews risks.
- `audit_purchase_recommendation` audits the recommendation.
- `review_procurement_case` asks each required reviewer in the app through the
  host approvals import.
- `publish_purchase_decision_packet` writes the packet, the report and the web
  page (web-report skill).

Each step is granted only the host imports and skills it uses (see
`execution.json`). Skill components are pinned by SHA-256 in
`dependencies.json`. The runtime downloads the pinned components the first time
a run needs them, not at install time.

agent-browser is a public Agent Skill, not a WIT component. `dependencies.json`
pins its SKILL.md from GitHub (`agent_skill`, tag `v0.45.1`, locked to the
commit at preparation) and its CLI from npm (`npm`, `0.45.1`). The
`compare_purchase_options` step selects it with `agent_skills` and the
`agent-skills.read` and `agent-skills.run` grants. The blueprint has no
agent-browser code of its own: it links the SDK's generic agent runner
(`mn_sdk_agent_runner`, `mirror-neuron:sdk/agent-runner`), gives it the goal for
each page, and the step's model reads the skill's SKILL.md and chooses the
`agent-browser` commands. The host runs only `agent-browser ...` argument
vectors (the skill's `allowed-tools`), installs the locked npm package on first
use without lifecycle scripts, and keeps the browser profile per co-worker. The
first page also downloads agent-browser's browser build (`agent-browser
install`). Page text in the evidence comes from the recorded `agent-browser
read` output, not from the model's reply.

Differences from the Python blueprint:

- Embedding retrieval is not available. Lexical retrieval always runs, and the
  run records an `embedding_unavailable` warning.
- The report is saved for conversations under
  `context_sources/outputs/<sha256(run id)>/`.
- No handoff question is emitted after publication.

Rebuild and check the packaged component:

```bash
python3.12 scripts/rebuild_blueprint_wit.py procurement_manager_wasm --sdk ../mirror-neuron-set/mn-sdk --skills ../mirror-neuron-set/mn-skills --target-dir /tmp/wit-target
```

## Quick Start

```bash
mn blueprint run ./procurement_manager_wasm
```

The default user-facing output folder is `~/Downloads/procurement-manager-wasm`. Run artifacts also appear under `~/.mn/runs/<run_id>/`.

OtterDesk's **Try a sample** action selects `examples/procurement_case`, a
fictional offline quote set. The case section in the report shows cash due at
order, known 36-month costs, fit, source references, required reviews, and
Delta's no-response outcome. During the run, Chat presents the owner, finance,
legal and security reviews one at a time. The final packet records the
simulated decisions after the reviews resolve.

## Inputs

- `input_folder`: start with `purchase_request.txt`; describe the purchase in
  plain text and paste any incomplete public research links. Optional TXT,
  Markdown, JSON, CSV, PDF, or image evidence may live beside it.
- `purchase_type`: optional structured fallback; the text request can specify
  or imply `property`, `rental_property`, `car`, `airline_ticket`, `computer`,
  or `custom`.
- `item_description`: optional structured fallback when no plain-text request
  is present.
- `budget`: optional budget or price ceiling.
- `location`, `route`, and `travel_dates`: optional public context.
- `priorities` and `constraints`: optional ranking preferences and must-have requirements.
- `analysis`: horizon, discount rate, tax, utilization, energy/fuel, loaded
  labor, downtime, maintenance, residual value, and low/base/stress assumptions.
- `output_folder`: defaults to `~/Downloads/procurement-manager-wasm`.

## Research and RAG

Checked-in knowledge under `knowledge/` and usable local input documents are
retrieved in an isolated per-run context. agent-browser opens safe public
HTTP(S) links supplied in the request first, in a session closed after each page. Concise queries derived only from
sanitized purchase details run when those direct sources leave an evidence gap;
page, query, source-count, response-size, and timeout budgets are explicit in
`config/default.json`. Each page is rendered in Chrome and read as agent-readable
text (`agent-browser read`), with at most 8 agent steps per page. Local/private URLs, credential-bearing URLs, raw documents, private
financials, credentials, and contact details are never sent to public research.
The workflow records blocked, login, robots, CAPTCHA, and transient-source
warnings.

## Shared job data

Bundled knowledge seeds the stable job once. DuckDB lives under
`databases/rag/`, and durable application state under `state/`. Repeated runs
share those resources while purchase inputs, citations, recommendations, and
outputs remain run-scoped.

## Outputs

Open the purchase review to see the recommendation, supplier comparison, evidence references and outstanding approval conditions. The report labels fictional quotes in mock cases. The same review is saved at `web/index.html`.

OtterDesk shows the saved report directly in Chat. **Decision brief** explains
the proposed option, comparable costs and the decisive tradeoff. **Review outcome**
records the decisions made during the run. If the evidence is incomplete,
**Your next decision** explains what to resolve. Detailed calculations and source
references follow.

Setup asks for the purchase and intended outcome first. Keep unknown details
explicit. An exploratory comparison can proceed without a budget. A structured
case needs confirmed policy and comparable quotes before in-app review. Each
review covers its own scope, such as purchase fit, cash commitment, supplier terms
or sensitive data. In manual mode, Chat collects the local owner's review and
the report lists any external reviews still due.

Use **Approve**, **Request changes** or **Reject** in Chat, with optional notes.
Approval advances the current run. Request changes, rejection or expiration
closes the review and publishes the outcome. The in-app review window is one
hour by default. To revise the comparison, update the inputs and start a new run
for fresh review. Ordinary market comparisons can include a shortlist judgment or
a clarification.

The output bundle contains `procurement_manager.json`,
`procurement_manager_report.md`, `evidence.json`, `research_sources.json`,
`knowledge_rag.json`, `action_ledger.json`, `artifact_quality.json`, and
`run_health.json`. The packet includes a procurement decision summary, landed-
budget position, candidate-comparison table, financial and risk-adjusted NPV
TCO, equivalent annual cost, productive-hour cost, scenario sensitivity,
cash/finance/lease status, approval checklist, risk flags, evidence gaps, and
source references. It also includes validated `analysis_interpretation`,
`risk_interpretation`, `decision_analysis`, `report_narrative`, and
`llm_generation` provenance. Recommendations are limited to `buy`, `consider`,
`wait`, `avoid`, or `insufficient_evidence`.

The assistant does not buy, book, pay, issue a purchase order, accept a supplier
quote, sign an agreement, submit an offer or application, or contact a seller,
provider, broker, landlord, dealer, or airline. All output requires human review.

## Payload layout

- `wasm/src/main.rs`: the seven step operations and their committed state.
- `wasm/src/inputs.rs`, `research.rs`: request intake, documents and public evidence.
- `wasm/src/compare.rs`: cost, risk, recommendation and audit policy.
- `wasm/src/case.rs`: exact-decimal case assessment and the review prompts.
- `wasm/src/review.rs`: in-app reviews through the host approvals import.
- `wasm/src/llm.rs`: bounded prompts, validation and deterministic fallback.
- `wasm/src/report.rs`: the decision packet, Markdown report and web page.
- `payloads/wasm/procurement-worker.wasm`: the packaged component, rebuilt by
  `scripts/rebuild_blueprint_wit.py`.
- `tests/test_procurement_manager_wasm.py` (catalog): an end-to-end Wasmtime run
  and parity with `procurement_manager`.

## Persistent conversation

OtterDesk can ask this hired co-worker about its research role, schedule,
latest comparison, or unresolved evidence through the stable Job response service
even when it has never run or is idle. Conversation never starts research or a
transaction.

After report publication, the complete saved `procurement_manager_report.md`
is converted by the document skill into a run-scoped source under
`context_sources/outputs/`. The SDK and Membrane use that source for cited
questions about the saved comparison, costs, evidence gaps, and review gates.
Retries reuse the same source; reports from other runs remain distinct.
Conversation reads cannot approve a purchase or send supplier messages.

## Validation

```bash
.venv/bin/python -m pytest -q
```

## Native block composition (5.0.0)

Every specialist binds directly to its native domain function in `intake.py`,
`comparison.py`, `case_packet.py` or `reporting.py`. Each consumes `BlockContext`;
legacy context creation and phase adapters are removed. The first block captures
the declared purchase request and configuration defaults. It retains structured
analysis inputs and excludes undeclared fields before narrative generation.

Each phase returns immutable evidence references. The case assessor and the
market → cost → risk comparison consume the same captured evidence independently.
Publication verifies both the audit and case handoffs; the case packet cannot be
replaced by a stale mutable file. Core schedules the internal comparison sequence
and the review step ahead of publication.

SDK bundles commit all required JSON and Markdown, verify replayed bytes and own
atomic copying. The completed Markdown report remains the sole conversation
source. A bounded narrative checkpoint permits delivery retry within the five-call
budget; it can restore narrative fields only, validates its audit binding and
revalidates cached claims against deterministic evidence. Decimal calculations,
prices, fit checks, rankings, review authority and explicit fallback policy remain
domain-owned. Unused tool-loop and artifact-finalizer dependencies are removed.

## Blueprint package format

This blueprint uses the canonical blueprint/v1 format in both folders and ZIPs.
`manifest.json` contains identity, semantic release version, and document references.
`workflow.json` owns logical topology and policies; `execution.json` owns workers,
resources, and services; `contracts.json` owns input/output and artifact contracts.
Platform descriptors live in `extensions/`, package requirements in
`dependencies.json` when present, and operator defaults in `config/default.json`.
The SDK reads these documents together and compiles the Core execution artifact.
A ZIP contains the same files as the folder. Local overrides and invocation
configuration are resolved by the SDK before launch.

## Context engine contract

The `mn.context` descriptor explicitly disables Membrane runtime recall for this blueprint: its payload does not call TextMemory. Existing domain knowledge/RAG, live status, MCP controls, and Core coordination retain their own contracts. The retired conversation-memory declaration is removed, so this workflow does not start a context compressor or require a Membrane SDK merely to launch. Any future runtime-memory consumer must declare `mirrorneuron-python-sdk[context]`, ingest complete preprocessed text under trusted job/run scope, and use the Markdown/DuckDB CPU service.

## Shared capability ownership

Runtime paths and local/embedding knowledge retrieval use the SDK. Document extraction and public-browser collection use shared skills, preserving OCR text/metadata and normalizing structured RAG citations. Purchase query selection, source-gap rules, comparison policy and report composition remain blueprint-owned.

Version 1.2.1 uses the all-in-one `mirrorneuron-docs-to-markdown-skill` for document intake and OCR. Local source preparation stages the current skill; the retired document-reading and LLM OCR distributions are no longer required.

## Standard MCP supervision

This package requires `mn.mcp.supervision.v1`. The SDK implements the shared manual, capabilities, context, results, activity, lifecycle, and operation tools. `knowledge/user_manual.md` is bundled with the prepared Job. Domain tools and their native JSON input/output schemas are declared once in `extensions/mcp.json`; response agents derive their bindings from it. All tool results use `mn.mcp.tool_result.v1`. Mutations require a request ID, and asynchronous work is observed through `get_operation_status`. Upgrade the installed SDK/API/desktop together and update idle Job definitions before using this contract.

## Conversation continuity and saved review rules

OtterDesk keeps the current comparison topic, confirmed setup answers, pending
review and selected report with this hired co-worker. Continue short follow-ups
on that subject, distinguish historical quotes from current evidence and clarify
an ambiguous choice with one focused question. Surface useful findings, actual
review decisions and completion instead of routine research activity.

Chat > Memory stores explicit explanation preferences and review rules in the
optional `inputs.payload.supervisor_instructions` list, default `[]`. Intake
validates at most 50 items, 1,000 characters per item and 16,000 UTF-8 JSON bytes,
then captures the list and revision with the purchase request. The subsequent
TCO, risk, recommendation and report narrative calls consume that snapshot.
The public-query intake planner receives no saved preferences. Prompt budgeting
preserves the preference block; an incompatible allowance fails explicitly.
Changes and forgetting affect future runs; earlier work retains its original
snapshot.

Saved rules guide comparison interpretation and report emphasis. They do not
change cost formulas, assumptions, hard constraints, candidate eligibility,
rankings, confidence caps or review gates; change numerical settings in
Configure. They authorize no supplier messages or transactions. OtterDesk reads
`payloads/prompts/conversation.json` for stage guidance. Existing Membrane source
intelligence continues to answer from the prepared report with source dates and
run identity; preferences and ordinary Chat are not procurement evidence.
