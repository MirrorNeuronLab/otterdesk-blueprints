# Litigation analyst (Wasmtime)

Version 1.0.0. Co-worker for source-linked legal evidence review. This is the
non-Docker, Rust/WASI counterpart of `litigation_analyst`.

## Run lifecycle

- A standard batch run through OtterDesk, the API or `mn`. The input folder is
  required for a real matter. The goal, optional counsel matter intake and
  output folder complete the configuration. The bundled TX-104 sample needs
  no network.
- Every step is a Wasmtime component worker. The blueprint's Rust component
  holds no host access of its own. It reaches sources, memory, the model and
  artifacts only through resolved, checksum-verified WIT skills and the run capabilities granted
  to its step.
- Question drafting runs the `structured_model@1` motif, and question approval
  runs `approval_gate@1`, both through the mn-motifs command forwarder.
  Investigation is `bounded_child_rounds@1`: at most 3 rounds of 40 steps.
  Each round has 5 tasks per question: collect, counter-check, connect, assess
  and review. Finding review links `actor_review@1`, and the report bundle
  links `artifact_bundle@1`.
- Nothing is investigated until the supervisor approves this run's question
  request. Rejection or a missing receipt fails the run before evidence work.
- Steps fail the workflow on error with one attempt. Platform controls own
  pause, stop and replay.

## Evidence and memory

- Sources are captured with digests and ingested into the run's Membrane
  memory. Email headers become document fields and event time. Matter
  exclusions are applied before ingestion; excluded sources are inventoried and
  never read by later steps.
- The case graph uses Membrane entity keys. Its passages, citations, financial
  events and timeline are committed as `case/case_graph.json`
  (`mn.litigation.case_graph.v2`) with a graph digest and the inventory digest.
  Financial events must quote a passage; an unmatched quote is a warning, not
  an edge.
- Membrane links record date order, reply threading, provenance
  (`derived_from`), connected evidence (`supports`, `contradicts`, `follows`,
  `about`) and related findings. Only the index builder and the evidence
  connector hold `skill.membrane.link`.
- Every quote produced by a model is checked against the cited passage before
  it is saved. Connections must join an anchor cited for the question to a
  passage found by the entity or graph query, and both quotes must match.
  Memory is navigation; the cited passage is the evidence.

## Outputs

The required outputs are `final_report.md`, `run_summary.md`,
`findings.json`, `case/review_questions.json`, `case/case_graph.json` and
`case/source_inventory.json`. They are committed as run artifacts, bundled and
copied to the output folder.

## Limits

Findings are drafts for human legal review, limited to the supplied
materials and bounded rounds. A shared entity, link or co-occurrence is an
investigation lead. It establishes no intent, knowledge, delivery, causation
or liability. Email addressing is not delivery or reading. The package gives
no legal advice and does not file anything, contact witnesses or disclose
excluded material. Chat explains saved results. It approves no wording and
starts no work.

The Python blueprint's offline investigation workspace, review profiles,
review-decision import and EMC-2 download are not part of this package.
