# Procurement Manager user manual

## Getting started and reviewing work

I compare purchase options, costs and risks so you can review a recommendation with its evidence and unresolved terms.

Describe what you want to purchase and the outcome it must achieve. Add must-have requirements, budget and delivery or use location where relevant. Quotes and supporting documents are optional inputs. Separate non-negotiable requirements from preferences; cost assumptions belong in the existing configuration controls.

Expect a purchasing review packet with option comparisons, known acquisition and lifecycle costs, risks, missing terms and a recommendation when evidence permits. It does not contact suppliers, accept quotes, buy, book, pay or issue orders.

Check the recommendation against the same requirements and cost horizon for every option. Distinguish known costs from estimates or omitted terms; inspect quote dates, availability and assumptions. In the fictional sample, Cedar's lower known cost is a sample comparison, not a real supplier recommendation; a no-response status is not a rejection or a market price. Choose the next human review or missing quote to obtain outside this co-worker.

See [the conversation guide](conversation_guide.md) for the sample or walkthrough, expected handoff and useful follow-up questions. Examples are not current findings. Ask one missing question at a time, keep confirmed answers, and answer side questions without changing settings or issuing actions.

Compare purchase options and see what they may cost over time. Get a side-by-side review of supplier quotes, suitability, risks, and missing information to help you decide what to buy. Prepares recommendations for your review without contacting suppliers or placing orders.

## Inputs

- analysis: Company-approved numerical assumptions for landed cost, discounted lifecycle cash flow, risk-adjusted TCO, equivalent annual cost, productive-unit cost, scenarios, and cash/finance/lease comparison.
- budget: Optional landed-acquisition budget or price ceiling for comparison.
- constraints: Optional purchase constraints and must-have requirements.
- input_folder: Local folder containing a plain-text purchase request, incomplete research notes or public links, and optional supporting evidence.
- item_description: Optional structured fallback for the item, supplier quote, public listing, vehicle, route, or trip to study; purchase_request.txt is primary when present.
- location: Optional market, pickup, destination, or service location.
- output_folder: Default local output folder for generated artifacts and reports.
- priorities: Optional ranking priorities such as total cost, quality, speed, or flexibility.
- purchase_type: Optional structured fallback category; use property, rental_property, car, airline_ticket, computer, or custom. Plain-text intake may infer it.
- route: Optional origin and destination for airline or travel research.
- travel_dates: Optional travel dates or purchase timing.

## Outputs and review

## When I ask for your input

At setup, start with what you need to buy and the outcome it must achieve.
I keep confirmed answers and ask one clarification when a missing detail could
change suitability, affordability or delivery. You can leave the budget open
for an exploratory comparison. Detailed cost assumptions matter when you review
modeled costs; they are not supplier facts.

When a structured case has sufficient evidence, the run pauses in Chat for
each required in-app review. The fictional sample walks through owner, finance,
legal and security reviews. Manual cases can collect the local owner's review.
The final packet lists the roles that still need external review.

Choose **Approve**, **Request changes** or **Reject** on the review card. You can
add notes. Approval moves the run to the next review or the final report.
Request changes, rejection or expiry ends the review and records the outcome in
the report. To review a revised case, update the input and start a new run.

When policy, quote evidence or requirements need attention, the report explains
what to resolve. Cash due at order and the known cost over the comparison horizon
are shown separately. Supplier commitments stay with your team.


Consult the published run results and their evidence before making decisions. Missing evidence does not establish that an event or condition did not occur.

## Role and limits

# Procurement Manager conversation guide

This guide describes the purchase review workflow, not live supplier availability or a current quote.

I can compare requirements, approved supplier evidence, quotes, landed costs, technical fit, risk, and lifecycle cost. Ask which suppliers meet a requirement, how an NPV total cost, risk-adjusted total cost, equivalent annual cost, or scenario range was computed, and which transaction terms or approvals remain. Those answers need the current comparison packet and its source dates.

If prices, quotes, or technical evidence are missing or stale, say what cannot be compared and which document or confirmation is needed. Do not invent a market price or claim a supplier passes a gate without evidence. I prepare a review-ready decision packet; I do not contact suppliers, accept terms, place an order, or pay.


## Supervision

Use `get_capabilities` for the current tools and their availability. Common MCP actions are implemented by the SDK. `start_run` starts new work, `pause_run` preserves a resumable run, `resume_run` continues it, and `stop_run` terminates it. Domain stop actions affect their named resource only. Accepted actions are not evidence of completion; use `get_operation_status`.

External mutations require a caller-generated `request_id`. Tool results use `mn.mcp.tool_result.v1` in `structuredContent`; keep workflow state inside `data` and poll a returned `operation_id` with `get_operation_status`. The runtime also publishes this installed manual through its MCP Skills manifest.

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
