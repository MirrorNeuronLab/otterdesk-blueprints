# Procurement Manager

`Blueprint ID:` `procurement_manager`
`Category:` `Business`

Procurement Manager compares supplier quotes and purchase options, then tells you
which one fits, what it really costs, what could change the answer, when to
decide and what to ask each supplier. It never contacts a supplier or orders
anything.

Put your quotes in a folder, describe what you need in a sentence and run it. It
works for equipment, software, services, vehicles, property, travel and other
purchases.

Try it with fictional quotes:

```bash
mn blueprint run ./procurement_manager --set inputs.payload.input_folder=@/examples/supplier_quotes
```

Without that option, the default run researches three edge AI workstations
(Apple Mac Studio M5 Max, NVIDIA DGX Spark and HP Z2 Mini G1a) from the bundled
request and its public links.

## Process and agents

Every step runs in Wasmtime as one Rust WASI command
(`wasm/procurement-worker.wasm`). No Docker or Python worker is needed. Run
`mn blueprint run ./procurement_manager` from the catalog checkout.

The seven steps:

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

Document retrieval is lexical. The run records an `embedding_unavailable`
warning because embeddings are not available inside the component.

Rebuild and check the packaged component:

```bash
python3.12 scripts/rebuild_blueprint_wit.py procurement_manager --sdk ../mirror-neuron-set/mn-sdk --skills ../mirror-neuron-set/mn-skills --target-dir /tmp/wit-target
```

## Quick Start

```bash
mn blueprint run ./procurement_manager
```

The default user-facing output folder is `~/Downloads/procurement-manager`. Run artifacts also appear under `~/.mn/runs/<run_id>/`.

OtterDesk's **Try a sample** action selects `examples/procurement_case`, a
fictional offline case with in-app reviews. The case section in the report shows cash due at
order, known 36-month costs, fit, source references, required reviews, and
Delta's no-response outcome. During the run, Chat presents the owner, finance,
legal and security reviews one at a time. The final packet records the
simulated decisions after the reviews resolve.

## Inputs

Only a description of the purchase is needed. It can be typed in setup or saved
as `purchase_request.txt` in the input folder.

- `item_description`: what to buy and what it must achieve. Quantity, budget,
  deadline and measured minimums in the text ("12 laptops with at least 16 GB
  RAM, under $18,000 in total, delivered by January 31, 2027") are used when
  their own fields are empty.
- `input_folder`: supplier quotes and other documents: CSV, Excel, Word, PDF,
  image, text, Markdown or JSON. An optional `purchase_request.txt` can carry
  labels such as `Quantity`, `Budget`, `Needed by`, `Must haves`, `Priorities`
  and `Comparison date`, and links to research.
- `quantity`, `budget`, `needed_by`, `currency`, `location`: optional limits. The
  budget is the all-in amount; "$1,500 per laptop" is multiplied by the quantity.
- `constraints`: must-haves, one per line or as structured values. Measured ones
  are checked against each quote. Others become supplier questions.
- `priorities`: preferences. They help explain the result and are not scored.
- `purchase_type`, `route`, `travel_dates`: optional details for the category.
- `analysis`: planning assumptions: horizon, discount rate, tax rate, energy,
  labor, downtime, upkeep, resale value and scenarios. Nothing is assumed when
  these are absent, except a three-year comparison. A JSON file in the input
  folder can supply them under `analysis`.
- `output_folder`: defaults to `~/Downloads/procurement-manager`.

The report lists how the request was read and how every file was used, so a
misread is easy to spot. Quotes can be one per row, one supplier per column, or
one quote per file in the supplier's own layout. A quote that cannot be read
exactly is listed as "Not compared". Costs a supplier leaves out stay "Not quoted".
Other currencies are flagged, not converted.

Supplier names, products and figures from quotes can reach the configured model
so it can explain the result. The text of your documents is not sent to it, and
neither is used for public research beyond the sanitized purchase description.
Your budget is left out of public searches. Images and scanned PDFs are read by
the runtime's own text-recognition (OCR) model. Where that model is not available,
the report lists the file as "Not readable".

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

| File | What it is for |
| --- | --- |
| `procurement_manager_report.md` | The full report, also shown in Chat |
| `supplier_questions.md` | One draft message per supplier, ready to copy |
| `quote_comparison.csv` | The options table for a spreadsheet |
| `web/index.html` | The same review as a page, with copy buttons |

The report leads with the **Decision brief**: the pick, its cost, its lead over
the next option and a decide-by date taken from the quote expiry and lead time.
**What could change this** gives the break-even points, such as how high an
unquoted delivery charge could go before another option wins. **Ask the
suppliers** lists what each quote leaves open. Drafts never mention your budget
or another supplier's price. When no option qualifies, the report says why and
which one is closest.

For a structured case, **Review outcome** records the decisions made during the
run. If evidence is incomplete, **Your next decision** explains what to resolve.
The report labels fictional quotes in mock cases.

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

The run also saves `procurement_manager.json`, `evidence.json`,
`research_sources.json`, `knowledge_rag.json`, `action_ledger.json`,
`artifact_quality.json` and `run_health.json`. `procurement_manager.json` holds
every calculation, including lifecycle cost, scenarios and funding methods, and
the same decision under `decision_support`. The recommendation is `consider`
when an option qualifies, `wait` when options exist but none qualifies, and
`insufficient_evidence` when there is nothing to compare.

The assistant does not buy, book, pay, issue a purchase order, accept a supplier
quote, sign an agreement, submit an offer or application, or contact a seller,
provider, broker, landlord, dealer, or airline. All output requires human review.

## Payload layout

- `wasm/src/main.rs`: the seven step operations and their committed state.
- `wasm/src/inputs.rs`: the purchase request and must-haves.
- `wasm/src/quotes.rs`: options read from supplier quote files.
- `wasm/src/research.rs`: documents and public evidence.
- `wasm/src/compare.rs`: checks, costs, risks and the recommendation.
- `wasm/src/decision.rs`: reasons, break-even points, decide-by dates and supplier questions.
- `wasm/src/case.rs`: exact-decimal case assessment and the review prompts.
- `wasm/src/review.rs`: in-app reviews through the host approvals import.
- `wasm/src/llm.rs`: bounded prompts, validation and deterministic fallback.
- `wasm/src/report.rs`: the decision packet, Markdown report and web page.
- `payloads/wasm/procurement-worker.wasm`: the packaged component, rebuilt by
  `scripts/rebuild_blueprint_wit.py`.
- `tests/test_procurement_manager.py` (catalog): end-to-end Wasmtime runs.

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

From the catalog checkout:

```bash
python -m pytest tests/test_procurement_manager.py -q
cargo +1.100.0 test --manifest-path procurement_manager/wasm/Cargo.toml
```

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
