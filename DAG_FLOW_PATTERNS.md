# Runtime DAG Flow Patterns

Every catalog blueprint is submitted to MirrorNeuron Core as `flow.steps` and
`flow.graph.edges`. The compiler derives those fields from each step's
`needs` and from the shared graphs bound in `workflow.motifs`. `trigger_rule` is evaluated by the Core
workflow ledger, not only displayed in the UI.

## Shared graphs

`mn-motifs` holds graphs that more than one blueprint can bind. Bind one in
`workflow.motifs` when it fits, and leave `needs` out of the steps it orders.

| Graph | Shape | Used by |
| --- | --- | --- |
| `linear_four` | prepare → process → assess → publish | Mac Security Investigator |
| `evidence_decision` | frame → gather → assess and compare in parallel → audit the comparison → review both → publish | Procurement Manager |
| `plan_fan_out_join`, `work_publish` | plan → research items in parallel → join; then write → publish | VC Assistant, all three versions |
| `linear_three`, `bounded_child_rounds` | ordered preparation, then bounded rounds of child work | Litigation Analyst (Wasm) |
| `verification_review` | admit → capture → check → report | The four software verifiers |

The [mn-motifs README](https://github.com/MirrorNeuronLab/mn-motifs) lists every
graph and says how to choose one.

## Patterns in this catalog

| Blueprint | Runtime flow pattern |
| --- | --- |
| CCTV Operator | One monitored service step. A video microservice outside the sandbox reads cameras; the operator reads its observations until stopped. |
| Computer Use | Serial local Mac batch: freeze task and rules → operate through the native helper with human help → publish the observed result and action audit. |
| CT Reader | One step: validate a CT volume, ask the model and publish an experimental review. |
| DeepStream Hotel Tracker | Two checks lead to one monitored live service. |
| Drug Discovery Research Assistant | Bounded discovery batch: one cycle evaluates five distinct molecules, then review and reporting complete the run. |
| LiDAR Scene Builder | A sandboxed Wasm header check gates the container that converts the scan. |
| Litigation Analyst | Fixed parent DAG with bounded child rounds that test competing explanations for each question, follow up unused records, and end with reviewed case conclusions. |
| Mac Security Investigator | Serial bounded batch: inspect the Mac and capture unified logs → reconcile evidence history → rate risks and compare with the previous scan → publish the report. |
| OCR Worker | One step reads every document in a folder. A damaged file is reported without stopping the others. |
| Personal Writing Style Imitation | One step builds the corpus, trains and writes. |
| Procurement Manager | Evidence preparation forks to a structured case assessment and an option comparison. The comparison is audited, then the case review joins both before publication. |
| Software Architecture Advisor | Fixed parent DAG with a bounded, runtime-planned child investigation: commit a round, execute deterministically, then replan from evidence. |
| Software verifier suite | Capture and approve rules, fork source review and a bounded specialist child workflow, join both, then follow the open questions in a second child workflow of consultations and evidence passes before publishing. |
| Transcription Worker | Serial batch: scan recordings → prepare audio sections → transcribe. |
| VC Assistant | Ordered evidence preparation, parallel public research with a join, scoring and audit, then one report per company and a batch summary. |
| Web Lab Operator | A readiness check leads to one monitored Isaac Sim service that runs until paused or stopped. |

## Authoring rules

- Bind a shared graph when one fits. Otherwise give each step explicit `needs`.
- Give the first step `needs: []` when a workflow uses a motif, so that the
  motif alone orders its slots and parallel slots stay parallel.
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

Validate a source blueprint, then inspect the compiled DAG with:

```bash
mn blueprint validate ./vc_assistant
mn-sdk compile ./vc_assistant
```

## Architecture Advisor (`software_architecture_advisor`)

`capture_repository` → `analyze_dependency_structure` → `investigate_architecture` → `publish_architecture_review` keeps four parent phases. The investigation owns Core-managed child rounds: source packets, 150 aspect analyses, 150 independent challenges, evidence-driven follow-ups, 23 section syntheses and an executive synthesis. Each sandboxed Docker worker executes one bounded OpenCode review task. Replanning happens only after completed rounds; the parent sink waits for the terminal catalog and publishes explicit coverage, including omissions and blocked tasks.

## Litigation Analyst (`litigation_analyst`)

Plan runs `prepare_case_sources` → `build_case_indexes` → `draft_case_questions` → `review_case_questions`. A Core input receipt binds the supervisor's edited questions. Execute runs `investigate_case_evidence` → `write_review_draft`.

The investigation is one `bounded_child_rounds` step with a deterministic planner. Within a round each question is a chain: frame explanations → collect → counter-check → connect, once per hop → weigh → assess → review. Two questions run side by side. When the questions and their retries are done, one round searches the case graph for unused records and may add questions. The last round, always kept, maps the reasoning, draws the case conclusions and checks them.

## GTM advisor (`gtm_advisor`)

One supervised service step runs until manual stop. Each cycle reads replies, checks the plan, prospects within the budget, drafts emails, asks for review and sends approved emails. Core interactions remain the sole approval authority.
