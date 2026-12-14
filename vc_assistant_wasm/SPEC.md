# VC Assistant (Wasmtime) specification

## Product contract

A scheduled or manually submitted batch reads startup documents, groups them by company, investigates public evidence and produces reviewable screening reports. Each report distinguishes source observations, deterministic method scores and questions for an analyst. External sharing, founder contact and investment decisions require a separate human action. The configuration, prompts and supervision manual belong to this blueprint.

The default input points to the bundled example packets. The runtime translates the selected host folder into a read-only staged input. Directory-based packets use the first folder name. A loose document can supply a company label. Each company has a stable report path, and ambiguous output slugs must fail before publication.

## Workflow

| Logical step | Responsibility |
| --- | --- |
| `detect_packet_changes` | Hash staged source files and capture their immutable contents under the admitted submission. |
| `assemble_company_packets` | Group the captured files into company inventories. |
| `extract_document_evidence` | Convert captured documents to Markdown, redact common personal identifiers and record source references. |
| `normalize_company_claims` | Build company evidence and claims from the extraction result and classify packets against the job’s watch state. |
| `plan_public_research` | Create public research queries and targets using the company name, permitted category terms and configured URLs. |
| `collect_public_research` | Run the company identity, funding, market and comparable, traction, and rendered-page specialists in parallel. |
| `reconcile_research_evidence` | Verify the identities, common parent and company coverage of all five branches. Assemble local and public evidence, financial observations and fact tables. |
| `compute_valuation_scores` | Calculate Berkus, Scorecard, Risk Factor Summation, Venture Capital, First Chicago, Comparables and Cost-to-Duplicate results against the same reconciled facts. |
| `calculate_valuation_scores` | Seven specialist branches verify the calculator’s receipt and preserve each method’s score, status, assumptions and evidence references. |
| `audit_valuation_analysis` | Check all seven results against their original calculation and produce the evidence-weighted screening analysis. |
| `write_company_reports` | Write per-company Markdown, analysis JSON, scores, sources, warnings and diligence questions. |
| `publish_batch_summary` | Publish coverage, the company index, the human-facing HTML report, the final artifact and the versioned watch state. |

The workflow has 22 Rust Wasmtime workers. Source-level graph declarations are JSON. The execution registry maps physical workers to WIT operations. Flow control, parallel joins, workflow completion, scheduling and the run lifecycle belong to Core. Workers exchange bounded artifact references. An upstream checkpoint carries its owner role and an integrity-checked path. A branch from another fact table, method or company set must fail the join.

## Evidence, models and privacy

Document conversion takes an admitted content reference and verifies the original and converted SHA-256 digests. The provider selects its extraction path, including OCR when needed. The worker keeps a redacted preview and an immutable copy of complete converted Markdown. Model-backed review uses the configured actor list, bounded prompt context and citations from the job’s knowledge index.

Outward queries use public labels and declared category terms. External model and browser operations reserve an allowance from the run’s `research_actions` budget. The worker commits the outcome before settling the reservation. Retry reads the recorded outcome. A dispatch with unknown outcome requires reconciliation before the same action can be sent again. Exhaustion appears in the report as incomplete coverage.

Evidence records carry source identity, retrieval or extraction information, claim type, excerpt, polarity and confidence. Search-result-only support is capped at 15. Self-reported traction claims are capped at 60. Missing team, traction or product evidence and low overall evidence quality can cap the composite score. Missing method inputs produce an explicit insufficient-evidence status. Method averages and the evidence-weighted composite have separate fields.

The search-only ceiling also applies after graph propagation. A founder's mention of invoices, contracts or usage is self-reported support. Independent verification requires a separate observation. Failed sources and search listings supply no Bayesian verification observation.

## Storage and outputs

The job owns editable knowledge, a derived DuckDB index and versioned state. Each submission freezes its knowledge snapshot. Each run owns source captures, converted Markdown, worker receipts and report artifacts. The latest successful company state is published with an expected-version check. Unchanged companies reuse the prior analysis. A changed fingerprint or `force_reprocess` schedules the packet again.

Source context indexes redacted input Markdown and Markdown conversions of published reports, with the original digest and verified source revision. Actor reviews use a separate runtime corpus. Each selected role records its observed timestamp, packet status and evidence coverage. A review witness carries the exact observation revision and the bounded evidence supplied to the model.

The published output includes `<company-slug>/analysis.md`, `<company-slug>/analysis.json`, individual method and evidence files, `company_index.md`, `company_index.json`, `company_work_queue.json`, `research_coverage.json`, `method_coverage.json`, `action_ledger.json`, `run_health.json`, `artifact_quality.json`, `watch_state.json`, `result.json`, `final_artifact.json` and `web/index.html`. The run registers the static HTML report with the Job UI. OtterDesk uses the declared supervision profile, conversation prompts and user manual for job-level interactions.

## Supervision and conversation

The job exposes `mn.mcp.supervision.v1`. The shared service supplies manual, capabilities, context, results, activity, lifecycle and operation tools. The domain tool schemas live in [extensions/mcp.json](extensions/mcp.json). Tool results use `mn.mcp.tool_result.v1`. A mutation requires its own request ID, and the caller tracks asynchronous work with `get_operation_status`.

OtterDesk combines [conversation guidance](payloads/prompts/conversation.json) with the pending question, confirmed setup answers, selected company report and current job state. An explanation preference only changes how the material is presented. Corrections to evidence, configuration or research permissions use their existing controls. A prepared, idle job can refresh its definition conditionally. Submitted runs retain their configuration, evidence and approvals.

## Authoring and verification

The blueprint owns its screening policy under `payloads/domain/src`. Reusable SDK and skill imports appear in `dependencies.json` with exact versions and SHA-256 digests. The Wasmtime commands link only the skill components used by their stage family. Catalog preparation verifies those imports before execution.

The SDK fixture runs the data flow twice with injected services. The first pass verifies the published dossier and all seven methods. The second pass verifies unchanged-packet reuse with zero research actions. Additional fixtures check both bundled PDFs, immutable replay, tampered references, stage ownership, DuckDB citation bytes and the seven method results against the Python implementation.
