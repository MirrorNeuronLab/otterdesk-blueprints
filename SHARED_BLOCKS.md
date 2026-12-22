# Shared block ownership

Blueprints supply product decisions, prompts and report wording. Everything else
has a shared owner:

- `mn-sdk` owns steps, checkpoints, inputs and publication.
- `mn-skills` owns capabilities that more than one product can use.
- `mn-motifs` owns workflow shapes, worker templates and decision components.

Look here before you write a helper. See the current inventory in
[index.json](index.json) and the [authoring guide](how_to_create_blueprints.md).

## Shared skills for common work

| Work | Skill | Used by |
| --- | --- | --- |
| Publish a report page and the handle that opens it | `web_report_skill`: `publish_report_page`, or `publish_optional_report_page` when the run is complete without the page | CT Reader, OCR Worker, Transcription Worker, Procurement Manager, VC Assistant (Docker and Native) |
| Freeze a folder of input files | `folder_files_skill`: `capture_folder` | OCR Worker, Transcription Worker |
| Publish a run's reports as sources for later conversations | `docs_to_markdown_skill`: `publish_run_reports` | Litigation Analyst, Procurement Manager |
| Reject model claims without support: unknown references, invented numbers, quotes that are not in the source | `grounded_output_skill`: `GroundedCheck` | Procurement Manager |
| Read what one person wrote from an email archive | `email_archive_skill`: `authored_messages` | Personal Writing Style Imitation |
| Render Word, Excel and PowerPoint files to PDF before OCR | `nvidia_ocr_skill.office`: `render_office_pdf` | OCR Worker |
| Run an Isaac Sim scene and read its cameras | `isaac_sim_skill`: `scene_command`, `Cameras` | Web Lab Operator, DeepStream Hotel Tracker |
| Serve the pinned OCR and transcription models | `nvidia_ocr_skill/runtime` and `nvidia_transcribe_skill/runtime` | OCR Worker, Transcription Worker |

These helpers need skills version 2.0.3 or later. Each skill's README has an example.

## Shared workflow shapes

A blueprint with a `workflow.json` binds these graphs from `mn-motifs`. One that uses SDK blocks lists its steps
in `extensions/blocks.json` and does not need them.

| Shape | Graph | Used by |
| --- | --- | --- |
| Steps that follow one another | `linear_three`, `linear_four` | Litigation Analyst (Wasm), Mac Security Investigator (Wasm) |
| Plan the work, do it in parallel, join the results | `plan_fan_out_join` | VC Assistant (all three) |
| Give several specialists the same input, then join their answers in one step | `fan_out_join` | VC Assistant (all three) |
| Do the work, then publish it | `work_publish` | VC Assistant (all three) |
| Investigate and challenge in a limited number of rounds | `bounded_child_rounds` | Litigation Analyst (Wasm) |
| Decide from collected evidence | `evidence_decision` | Procurement Manager (Wasm) |
| Verify a plan and review the result | `verification_review` | The four verifiers |

## Shared SDK mechanics

| Mechanic | Shared owner | Blueprint responsibility |
| --- | --- | --- |
| Defaults, explicit run inputs, linked path aliases, and `@/` | `mn_sdk.blueprint.inputs.declared_inputs` and staging | Declare input contracts and local inputs |
| Resolved input artifacts | `capture_declared_inputs` / `save_declared_inputs` | Normalize domain values before saving when needed |
| Optional input path selection | `configured_input_path` | Choose which domain input is needed |
| Runtime output and persistent Job directories | `BlockContext.output_directory` / `job_directory` | Choose domain-relative files and resources |
| Committed JSON and nested evidence verification | `BlockContext.read_evidence` / `read_checkpoint` | Validate phase, scientific/legal/financial scope, and domain invariants |
| Immutable artifact receipts and output delivery | `publish_artifact_bundle`, `publish_files`, and stock publication blocks | Select content, required artifacts, and optional presentation |
| File snapshots and restoration | Existing `capture_file` / `materialize_file` | Select authorized sources and domain size/format limits |
| Atomic JSON/text/bytes, config merging, object JSON reads, and standard timestamps | SDK/common file and blueprint-support helpers | Produce domain values and retain domain-specific publication ordering and link checks |
| One prompt that returns checked JSON | `mn_sdk.blueprint.models.prompt_json` | Declare the answer's schema and write the prompt |
| Approvals that a service checks each cycle | `mn_sdk.blueprint.approvals.poll_approval` | Bind the request ID to the exact reviewed content |
| Goal updates between co-workers | `mn_sdk.blueprint.services.publish_goal_update` and `read_goal_updates` | Choose the roles, stages and wording |
| Quotations from a source | `mn_grounded_output_skill.quotable_passages` | Let the model choose passage numbers, never retype text |
| Cancellation, deadlines, retries, effect reconciliation, and lifecycle | Existing common block execution/checkpoint/capability APIs | Check cancellation between domain work and retain approval policy |

`@/examples/sample_inputs` is a blueprint-root reference. Staging updates config
and workflow input seeds together. Ordinary staged relative paths use the worker
root, including an explicit `.`. Omitted/null ports use configured defaults.
SDK config overlays synchronize changed primary/linked fields before staging;
conflicting explicit aliases fail. Original operator configuration remains immutable; resolved input artifacts
contain the selected runtime paths. Full credential-bearing configuration is not
copied into input artifacts.

## What stays in each blueprint

| Blueprint | Policy it owns |
| --- | --- |
| CCTV Operator | Camera goals, verdict rules and caption accounts |
| Computer Use | Task rules and result wording. The native helper owns desktop permissions. |
| CT Reader | Medical-research input limits and report qualifications |
| DeepStream Hotel Tracker, Web Lab Operator | Scene assets, thresholds and operator commands |
| Drug Discovery | Candidate, screening and evidence rules |
| GTM Planner, GTM Executor | Campaign approval, recipient suppression, send receipts and uncertain sends |
| LiDAR Scene Builder | Scan limits, scene layout and preview |
| Litigation Analyst | Citation checks, legal scope and archive links |
| Mac Security Investigator | Review signals, host epochs and evidence history |
| OCR Worker, Transcription Worker | Accepted formats, limits, output layout and entry page |
| Personal Writing Style Imitation | Corpus selection, training and evaluation |
| Procurement Manager | Purchase economics, review rules and packet wording |
| Software Architecture Advisor | Aspect catalog, review tasks and authority checks |
| Software verifiers | Check definitions and review rules |
| VC Assistant | Scoring policy, research questions and company reports |

Pairs such as `procurement_manager` and `procurement_manager_wasm` share product
policy but run different code, so each keeps its own domain folder.

Stable domain identifiers deliberately retain their existing serialization and
hashing rules. Changing these while extracting a generic helper could invalidate
saved evidence, deduplication keys or caches. Domain-specific archive layouts,
review qualifications, reports, model selection, safety limits and external-effect
authorization also remain in their owning blueprints.

The shared-contract tests exercise default input resolution and immutable storage for
every indexed package and both GTM packages, and reject per-blueprint runtime-path helpers and direct
`inputs.json` commits. SDK tests cover aliases, overrides, malformed paths,
symlink boundaries, cancellation, nested tampering, publication replay and
delivery recovery. Existing blueprint tests continue to verify domain outcomes.

The authoring API requires `mirrorneuron-python-sdk>=1.4.1.dev46,<2`.
Common and blocks are separately versioned in each package's `dependencies.json`.
Use matching installed components and reprepare the Job to pick up changes.
Existing definitions retain their compiled component identities.
