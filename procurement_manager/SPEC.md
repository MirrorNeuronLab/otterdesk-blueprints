# Procurement Manager SPEC

## Purpose

Compare supplier quotes and purchase options against one request. State which
option fits, its full cost, what could change the result, when to decide and what
each supplier still has to answer. The result is review-only.

## Input Contract

`purchase_request.txt` is the primary request contract. The user can describe
what they want in prose and optionally use labels such as `Purchase type`,
`Budget`, `Location`, `Priorities`, and `Hard constraints`. Public HTTP(S)
links in the note are treated as unverified research leads, not as evidence.
Setup and API fields fill whatever the note does not state. A file that is a
quote, or a loose note without labels, never replaces a typed description.

Quantity, budget, deadline and "at least" measures in the description are used
when their own fields are empty. Every inferred value is listed in the report. A
stated value always wins over an inferred one.

Quotes are read from tables (one quote per row, or one supplier per column) and
from labelled text, after the document skill converts Excel, Word, PDF and image
files. A price is never guessed: an unreadable price leaves the option unpriced,
a missing charge is "Not quoted", and an ambiguous total becomes a supplier
question. Currencies are not converted.

Without a "Supplier" label, a file titled as a quote takes its supplier from the
name at its top. When a PDF loses its table layout, amounts are paired only if
each line multiplies out and the parts add up to the stated total. Otherwise the
file is listed as "Not compared". Models with their own terms and no total are
separate options, not parts of one order.

`analysis` carries company planning assumptions separately from sourced facts:
the horizon, discount and tax rates, utilization, energy/fuel, loaded labor,
downtime, maintenance, residual value, and scenario values. Defaults carry only
a three-year horizon. A JSON file may supply `analysis` next to its `candidates`.

The default bundle-relative input is `@/examples/edge_ai_workstation`, an
on-edge AI workstation comparison of Apple, NVIDIA, and AMD systems. The
earlier `@/examples/sample_inputs` is an additional procurement example. Checked-in
overwrite configuration must not replace it with a repository-relative path.
The launcher stages that folder and rewrites the linked runtime input paths.

## Workflow

Immutable evidence
references isolate the case and comparison branches. Core owns scheduling,
retry, routing and completion.

The optional structured `procurement_case.json` input is evaluated in a
separate branch after evidence preparation. Its assessment joins the
recommendation audit at the review step. `READY_FOR_REVIEW` describes quote
eligibility. The separate `review_status` and `review_outcomes` fields record
the result of the in-app review. The workflow ends with the decision packet.

1. `frame_purchase_request`: normalize the category, technical and commercial constraints, budget, priorities, decision horizon, and approval needs with one bounded `purchase_intake_analyst` LLM call.
2. `build_purchase_evidence`: read approved local quotes and evidence and retrieve checked-in guidance with `purchase_knowledge_retriever`.
3. `assess_procurement_case`: apply decimal cash-flow and mandatory fit checks to the optional structured case.
4. `compare_purchase_options`: run the source/tool-driven `purchase_market_researcher`, then deterministic TCO modeling plus one bounded interpretation call in `purchase_total_cost_analyst`, followed by deterministic risk flags plus one bounded interpretation call in `purchase_risk_reviewer`. Hard constraints, source timestamps, landed-cost math, discounted cash flow, risk adjustment, EAC, scenario outputs, and acquisition-method gaps remain authoritative.
5. `audit_purchase_recommendation`: have `purchase_recommendation_auditor` deterministically select the eligible ranking and recommendation, then use one bounded LLM call to explain the result, alternatives, and approval conditions without changing them.
6. `review_procurement_case`: wait for required in-app decisions on the exact case digest, one role at a time. The one-hour default window is shared by the reviews. Mock cases can present every required role. Manual cases can present the local owner and report other required roles as external. A request for changes, rejection or expiry closes the gate with an explicit outcome.
7. `publish_purchase_decision_packet`: verify the audited recommendation and case review receipt, then render the JSON and Markdown packet. The `purchase_report_writer` uses one bounded LLM call for validated narrative sections.

The compiler owns step boundaries, routing, joins, and logical completion. The
specialists return bounded coordination results plus artifact references; they
do not address streams or traverse workflow dependencies.

## Supported Categories

- Property and rental property: ownership or lease terms, taxes, insurance, inspections, utilities, deposits, maintenance, and occupancy evidence.
- Cars: identity, title, mileage, recalls, inspection, warranty, financing, insurance, taxes, registration, and maintenance.
- Airline tickets: fare rules, taxes, baggage, seats, changes, cancellation, refunds, schedule, connections, and entry requirements.
- Computers and office equipment: exact observed and quoted configuration, technical fit, purchase availability, hardware lifecycle, fulfillment/deployment, taxes, energy, downtime, residual value, security, warranty, support, supplier terms, and deployment dependencies.
- Any other purchase: identify the category-specific fit, quality, compatibility, lifecycle, policy, provider, safety, privacy, regulatory, logistics, and exit questions before comparing options.

## Research Boundaries

Public research uses sanitized item, location, route, timing, and
non-confidential constraint text only. Supplied links must use public HTTP(S),
must not target local/private addresses, and must not contain credentials or
sensitive query parameters. The public agent-browser skill
(`vercel-labs/agent-browser`, pinned by tag and locked commit, CLI pinned on
npm) renders each supplied link in a run-scoped session. The SDK skill agent
(`mn_sdk_agent_runner`) lets the step's model choose agent-browser commands from
the skill's SKILL.md, bounded to 8 steps per page; the host runs them through the
`agent-skills` import. The evidence text is the recorded `agent-browser read`
output and the reported final URL must pass the same public-link check; the link
is re-checked before the browser sees it. Direct research leads are deduplicated and refreshed before concise
gap-filling discovery queries. Source counts, query counts, page timeouts, total
page work, response size, and per-host delay are explicitly bounded. Login
walls, robots restrictions, CAPTCHAs, rate limits, and access
denials are recorded as source warnings. The workflow never bypasses access
controls and never performs a transaction.

## Persistent job data

Persistent knowledge, RAG storage, and declared state are isolated by stable
`job_id`; two jobs built from this blueprint do not share data. Run retention
and deletion do not clear job data.

## Output Contract

The optional static purchase review projects assessment, comparison evidence and open decisions from the saved packet. A quote remains linked to its supplier and evidence reference. A planning estimate retains its qualification. Publish its verified `web_ui.json` only after the page is available.

The default host output folder is
`~/Downloads/procurement-manager`, matching the declared job name. Previously
submitted jobs retain their configured destination.

The primary artifact is a `mn.blueprint.procurement_manager.v1` packet containing the purchase type, item description, recommendation label, confidence, rationale, deterministic evidence, public-source records, RAG citations, supplier or candidate comparisons, landed acquisition cost, financial NPV TCO, risk-adjusted NPV TCO, equivalent annual cost, productive-unit economics, scenario sensitivity, cash/finance/lease status, procurement decision summary, approval checklist, risks, evidence gaps, next steps, and blocked actions. Additive structured fields carry TCO interpretation, risk interpretation, decision analysis, report narrative, and per-phase LLM generation provenance. The Markdown report is a code-rendered, human-readable view of the same evidence and validated narrative.

At most five LLM calls may run per workflow execution, one for each selected
specialist phase. Prompts contain bounded decision packets rather than raw
private document text. Candidate IDs, metric references, and source references
must resolve to deterministic state. Unsupported numerical or reference claims
are rejected section by section. Because `llm.require_live` is false, provider,
timeout, malformed-output, and validation failures preserve the deterministic
packet, set LLM generation status to `completed_with_fallback`, and add a
visible report warning.

Recommendation labels are `buy`, `consider`, `wait`, `avoid`, and `insufficient_evidence`. They are decision-support labels, not professional legal, financial, travel, automotive, or real-estate advice.

### Decision support

`decision_support` in `procurement_manager.json` is calculated, never written by
the model. It drives the report, the page, `supplier_questions.md` and
`quote_comparison.csv`:

- An option is Met, Unmet or Needs evidence. Only Met options can be proposed. An
  unmet requirement, a passed expiry date, a late delivery or a different
  currency rules an option out only when the quote states it.
- Options rank by cost over the horizon. Unpriced options come last.
- Break-even points compare the pick with the next qualifying option.
- The decide-by date is the earlier of the quote expiry and the last order date
  that meets the deadline at the stated lead time.
- Draft questions cover open requirements, missing charges and unclear terms.
  They leave out the budget and other suppliers. Nothing is sent.
- Cells in the CSV that could run as spreadsheet formulas are neutralized.
- The label is `wait` when options exist but none qualifies.

## Evaluation

- Version 5.4 waits for required in-app reviews before publishing the final
  packet. Core owns the interaction identities, replies and expiry. Replay
  retains the original deadline and any recorded decisions.
- The deterministic `human_review` projection reports the case review outcome
  or one material question about missing evidence, budget or shortlist readiness.
  Incomplete cases and ordinary market comparisons can finish with a nonblocking
  follow-up. Replaying publication cannot reopen a case review.
- Changes to the case require updated inputs and a fresh run. Review decisions
  apply to the assessed quote and case revision. Supplier contact and
  purchasing are outside the workflow.
- The declared `conversation_result_text:procurement_manager_report.md`
  capability uses the desktop's existing saved-report surface. Reports lead
  with a decision brief, plain-language cost basis and the next decision, then
  comparison reasons, required reviews, evidence, limitations and packet details.
  A missing quote is never rendered as a zero price. Known cost remains a
  subtotal; simulated suppliers and prices remain visibly fictional.

- Category-specific inputs normalize correctly.
- Plain-text requests override generic structured fallbacks and preserve their
  source reference.
- Safe public links become bounded research leads; private or credential-bearing
  links are rejected before browser use.
- Deterministic prices, dates, fee fields, hashes, and source statuses are not overwritten by LLM output.
- LLM narrative cannot change hard gates, eligible candidates, ranking,
  recommendation label, confidence cap, or any lifecycle calculation.
- A run makes no more than five bounded LLM calls and records prompt hashes,
  provider/model metadata, usage, validation status, and fallback reasons
  without persisting raw prompts.
- Unknown candidate, metric, and source references and unsupported numerical
  claims fall back visibly while the deterministic report remains usable.
- Local RAG returns citations from checked-in knowledge and approved user documents.
- Public source records retain URLs, timestamps, snippets, skills, status, and warnings.
- Missing, stale, conflicting, and blocked evidence is explicit.
- Offline verification runs are deterministic and write the complete output bundle without turning unavailable public data into facts.
- No transactional action is emitted or executed.
- The bundled procurement packet uses URL-backed public observations, rejects options that fail availability, technical, warranty, or landed-budget gates, ranks eligible options by risk-adjusted NPV TCO, reports EAC and scenario range, marks finance/lease analysis incomplete without real terms, and preserves source-refresh, quote, deployment, assumption, and approval gaps separately.

## Persistent Job response service

The stable job exposes bounded role, safe configuration, schedule, lifecycle,
and latest-run context through the top-level Job response service. It requires no
active workflow and cannot research, buy, book, configure, or start work.

Version 1.2.2 publishes the complete saved Markdown report through the declared
document-conversion skill into `context_sources/outputs/<hashed-run-id>/`.
The native Job source contract owns ingestion, scoped retrieval, and citations.
The report is the findings subject; JSON packets, raw quotes, and runtime logs
are not additional conversation subjects. Skill receipts retain the original
report hash and conversion completeness. A report exceeding the 4 MiB source
limit fails explicitly. Review requests and their exact decision digests remain
separate from source reads.

## Step handoffs

The first step captures the declared purchase request and configuration, keeps
structured analysis inputs and drops undeclared fields before any model call.
Each step returns references to committed evidence, checked by content hash. The
case assessment and the market comparison read the same captured evidence
independently. Publication verifies both handoffs, so a changed file cannot
replace an audited result.

A saved checkpoint lets a retried publication reuse the report wording within
the five-call limit. It restores wording only and checks it again against the
evidence. Calculations, checks, ranking and review authority stay in the worker's
code.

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

The `mn.context` descriptor explicitly disables Membrane runtime recall for this blueprint: its payload does not call TextMemory. Existing domain knowledge/RAG, live status, MCP controls, and Core coordination retain their own contracts. The retired conversation-memory declaration is removed, so this workflow does not start a context compressor or require a Membrane SDK merely to launch. Any future runtime-memory consumer must declare `mn-sdk[context]`, ingest complete preprocessed text under trusted job/run scope, and use the Markdown/DuckDB CPU service.

## Shared capability ownership

Document extraction and public-browser collection use shared skills, preserving OCR text and metadata. Purchase queries, quote reading, comparison policy and report composition remain blueprint-owned.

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

## Wasmtime placement

Every step runs with the Core Wasmtime runner as one Rust WASI command. Case
assessment verifies receipt-backed source bytes and uses exact decimal
arithmetic. Reviews use the host approvals
import. Embedding retrieval is not available in the guest; lexical retrieval
always runs.

Core suspends pending in-app approvals asynchronously against their durable
interaction records. Decisions retain their original review window and require
no blueprint timeout extension or additional guest heartbeat loop.
