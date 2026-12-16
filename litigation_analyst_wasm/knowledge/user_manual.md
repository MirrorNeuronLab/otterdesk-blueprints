# Litigation Analyst user manual

## Getting started and reviewing work

I organize approved matter documents into draft findings, a chronology and competing explanations so counsel can inspect the evidence and decide what to investigate next.

Choose an authorized legal-document or email folder, or the bundled synthetic TX-104 sample. A clear question helps focus the review. Counsel matter intake is optional. Do not paste privileged documents into ordinary conversation.

After planning, Chat shows the drafted case questions for approval. Approve them
to start evidence work. Rejecting ends the run before any question is
investigated; change the goal or matter intake and start a new run instead.

Each round works through the approved questions. For every question I collect
supporting passages, search for contrary ones, connect evidence in other
documents, assess the question and have the finding's citations reviewed. A
gap may raise a follow-up question for the next round, up to three rounds.

All findings are drafts for human legal review. A relationship or co-occurrence is an investigation lead, not proof of intent, delivery, knowledge, wrongdoing or liability. Missing evidence does not establish that an event or condition did not occur.

See [the conversation guide](conversation_guide.md) for the sample, expected handoff and useful follow-up questions. Examples are not current findings.

## How the case memory connects evidence

Every document is read into the run's case memory in passages. Preparation
maps what each passage mentions: transaction references such as TX-104,
parties, email correspondents, dates and amounts. Matter intake financial
events are tied to the passage that quotes them. Dated emails, replies and
ledger events are linked in time order.

During investigation, searches follow shared entities up to two steps, so a
question about an approval can reach the ledger row and reconciliation email
that name the same transaction. The connection step asks the model to say how
each connected passage relates to the cited evidence, and keeps the relation only
when both quotes match their sources. Contradicting passages are linked, so the
assessment sees them alongside the support.

## Inputs

- input_folder: Folder of authorized legal sources, such as text, Markdown, CSV, PDF, Office documents and `.eml` or `.mbox` email. Required for a real matter.
- goal: Neutral investigation objective; the sample supplies one.
- matter_file: Optional counsel `matter.json` with parties, transaction references, questions, reviewed exclusions and source-cited financial events. Excluded sources are never investigated.
- output_folder: Destination for the review draft and audit files.

## Outputs and review

- `final_report.md`: each finding's review result, answer, quotes, connected evidence, contradictions weighed, qualifications and records to obtain; then the chronology, questions not yet investigated and excluded sources.
- `run_summary.md`: sources read and excluded, case graph size, chronology entries, connections and how many findings passed review.
- `findings.json`: the same findings as data, with citations and connections.
- `case/review_questions.json`: the questions you approved.
- `case/case_graph.json`: graph nodes, edges, passages, citations and timeline.
- `case/source_inventory.json`: every source with its digest and exclusion status.

Start with the question the draft addresses and its coverage. For one important
finding, read the exact support, the strongest contrary passage, the connected
evidence and the dates in the chronology. Separate when an event occurred from
when it became known. Choose a source check or wording decision for counsel;
saving a draft does not file it or authorize sharing.

## Supervision

Use `get_capabilities` for the current tools and their availability. Common MCP actions are implemented by the SDK. `start_run` starts new work, `pause_run` preserves a resumable run, `resume_run` continues it, and `stop_run` terminates it. Domain stop actions affect their named resource only. Accepted actions are not evidence of completion; use `get_operation_status`.

External mutations require a caller-generated `request_id`. Tool results use `mn.mcp.tool_result.v1` in `structuredContent`; keep workflow state inside `data` and poll a returned `operation_id` with `get_operation_status`. The runtime also publishes this installed manual through its MCP Skills manifest.

## Stage-aware conversation

OtterDesk reads `payloads/prompts/conversation.json` as optional app-owned guidance. It combines this role and stage policy with the pending question, confirmed non-secret setup answers, recent dialogue, selected report and fresh Job state. Short follow-ups retain their topic; a correction does not silently change saved configuration.

Use Memory or explicitly ask to remember, edit or forget an explanation preference. This affects Chat wording only; working rules and evidence keep their existing domain controls. The optional `inputs.payload.supervisor_instructions` array is app-managed, never a required setup answer or a new workflow permission.

Use the run's case memory and claim provenance. Separate event time from when evidence became known; preserve contradictory facts. Draft research only; no legal advice, filing, witness contact or privileged-source disclosure. User statements and saved preferences are not evidence. Matter handling rules and scope stay in their existing configuration. Existing submitted runs retain their configuration, evidence and approvals.
