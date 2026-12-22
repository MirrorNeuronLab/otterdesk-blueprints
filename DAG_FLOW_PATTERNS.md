# Runtime DAG Flow Patterns

Every catalog blueprint is submitted to MirrorNeuron Core as `flow.steps` and
`flow.graph.edges`. The source-manifest compiler derives those fields from a
step's `requires` and `provides` contracts, or uses explicit `workflow.edges`
when a custom event route is required. `trigger_rule` is evaluated by the Core
workflow ledger, not only displayed in the UI.

## Patterns in this catalog

| Blueprint | Runtime flow pattern |
| --- | --- |
| Computer Use | Serial local Mac batch: freeze task/rules → operate through the dedicated native helper with human help and Membrane navigation recall → publish observed result and action audit. |
| Mac security investigator | Serial bounded batch: capture unified logs → reconcile persistent diagnostic history → evaluate available evidence → publish review. Idle between user-initiated runs; no OS file inspection. |
| CCTV Operator | Native NVIDIA Compose service with one SDK-monitored operator consuming streaming video captions until stopped. |
| Drug Discovery Research Assistant | Bounded discovery batch: one cycle evaluates five distinct molecules, then review and reporting complete the run. |
| Web Lab Operator | One monitored Isaac Sim service renders and observes the manually controlled OpenUSD workcell until paused or stopped. |
| Financial Advisor | Ordered regulated-state pipeline: packet intake, household analysis, tax review, portfolio risk, public guidance, reconciliation, and publication. |
| Litigation Analyst | Fixed parent DAG with LLM-planned child rounds for evidence collection, hypothesis assessment and independent finding review. |
| Legal Assistant | Fork/join: document reading fans out to invoice and contract review lanes; evidence reconciliation waits for both. |
| Procurement Manager | Evidence preparation forks to a structured case assessment and the existing market, cost, risk, and recommendation path; publication joins both branches into a review-only packet. |
| Research Assistant | Evidence preparation forks to independent coverage and experiment-readiness assessments; the autonomous hypothesis step joins both before verification and publication. |
| Software Architecture Advisor | Fixed parent DAG with a bounded, runtime-planned child investigation: commit a round, execute deterministically, then replan from evidence. |
| Software verifier suite | Capture and approve rules, fork source review and a bounded specialist child workflow, then join both reports. Independent checks fan out by role. Timing checks wait for relevant behavior examples. Missing runner inputs can retry once. |
| VC Assistant | Fan-out/fan-in: ordered evidence preparation leads to seven independent valuation-method scorers, then an all-success score-consistency join. Per-method state files prevent scorer artifact races, while the RAG skill brokers all DuckDB operations through one job-scoped connection. |

## Authoring rules

- Use `requires`/`provides` in `mn.workflow/v1` manifests to declare
  data dependencies. The converter produces the corresponding DAG edges.
- Use `trigger_rule` on a step for joins and failure-aware transitions. Core
  supports `all_success`, `all_done`, `one_success`, `one_done`, `one_failed`,
  `none_failed_min_one_success`, and `quorum_success` (with `quorum`).
- Set `agent_id` when a logical step is driven by a differently named runtime
  node, such as an ingress router or long-running service module.
- Keep a linear relationship only when later work mutates or depends on the
  same ordered state. Do not create parallel routes that race on shared
  artifacts.
- For service-owned dynamic work, such as Drug Discovery's per-target and
  per-candidate workers, retain the service as the runtime DAG step and let it
  gather immutable worker artifacts before reporting. Use Core dynamic scatter
  events when workers themselves must become addressable workflow steps.

Validate a source blueprint and inspect the executable DAG with:

```bash
mn-manifest-converter expand manifest.json --output build/manifest.executable.json
mn-manifest-converter check manifest.json --against build/manifest.executable.json
```

## Architecture Advisor (`software_architecture_advisor`)

`capture_repository` → `analyze_dependency_structure` → `investigate_architecture` → `publish_architecture_review` keeps four parent phases. The investigation owns Core-managed child rounds: source packets, 150 aspect analyses, 150 independent challenges, evidence-driven follow-ups, 23 section syntheses and an executive synthesis. Each sandboxed Docker worker executes one bounded OpenCode review task. Replanning happens only after completed rounds; the parent sink waits for the terminal catalog and publishes explicit coverage, including omissions and blocked tasks.

## Litigation Analyst (`litigation_analyst`)

Plan runs `prepare_case_sources` → `build_case_indexes` → `scope_case_review` → `draft_case_questions` → `review_case_questions`. A Core input receipt binds the supervisor's edited questions. Execute runs `investigate_case_evidence` → `write_review_draft`. Each question fans out to collection and an independent counter-search. The assessor follows collection. The reviewer joins both branches, and a round summary joins all question reviews. A later round can open a linked follow-up and send a nonblocking Chat notice.

## Marketing services

`gtm_planner` and `gtm_executor` each run one supervised service step until manual stop. Their read-only MCP exchanges carry reviewed briefs and aggregate results across Jobs; Core interactions remain the sole approval authority. No inter-co-worker communication is encoded as a workflow step edge.
