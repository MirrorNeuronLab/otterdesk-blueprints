# Procurement Manager user manual

## Getting started and reviewing work

I compare purchase options, costs and risks so you can review a recommendation with its evidence and unresolved terms.

Describe what you want to buy and what it must achieve. One sentence can hold the quantity, budget, deadline and minimum requirements. Put supplier quotes in the documents folder as CSV, Excel, Word, PDF, image or text files. Put non-negotiable requirements under Must-have requirements, one per line; keep preferences under Priorities.

Expect a decision brief with a proposed option or the reason none qualifies, an options table, what could change the result, a decide-by date when quotes state one, draft questions for each supplier, and the costs, assumptions and sources behind them. It does not contact suppliers, accept quotes, buy, book, pay or issue orders.

Start with the Decision brief, then "How I read your request". If something there is wrong, correct the setting and start a new run. "Not quoted" means the supplier did not state a cost; it is never treated as zero. Requirements a quote does not state become supplier questions, and requirements it misses rule the option out. In the fictional sample, Cedar's lower known cost is a sample comparison, not a real supplier recommendation; a no-response status is not a rejection or a market price.

See [the conversation guide](conversation_guide.md) for the sample or walkthrough, expected handoff and useful follow-up questions. Examples are not current findings. Ask one missing question at a time, keep confirmed answers, and answer side questions without changing settings or issuing actions.

Compare purchase options and see what they may cost over time. Get a side-by-side review of supplier quotes, suitability, risks, and missing information to help you decide what to buy. Prepares recommendations for your review without contacting suppliers or placing orders.

## Inputs

- analysis: Your cost assumptions: comparison years, discount rate, sales tax rate, energy, labor, downtime, upkeep, resale value and named scenarios. Nothing is assumed when a value is absent. A JSON file in the input folder can supply the same values under "analysis".
- budget: Most you can pay upfront, all in. Accepts 5000, "$40k", "$5,000 to $7,000" (the higher amount) or, with a quantity, "$1,500 per laptop".
- quantity: How many units you need. Unit prices are multiplied by it when a quote gives no quantity.
- needed_by: Latest delivery date, such as 2027-01-31. Quotes that state a later delivery are ruled out.
- constraints: Must-have requirements, as a sentence, one per line or structured values. Measured ones are checked against every quote; other words become questions for suppliers.
- input_folder: Folder with your supplier quotes and, optionally, purchase_request.txt. Quotes can be CSV, Excel, Word, PDF, image or text files. Each file is listed in the report with how it was used.
- item_description: What to buy and what it must achieve. A quantity, budget, deadline or minimum in the text is used when its own field is empty. purchase_request.txt takes priority when present.
- location: Optional market, pickup, destination, or service location.
- output_folder: Default local output folder for generated artifacts and reports.
- priorities: Optional ranking priorities such as total cost, quality, speed, or flexibility.
- purchase_type: Optional category: property, rental_property, car, airline_ticket, computer or custom. Left empty, it is worked out from the description.
- route: Optional origin and destination for airline or travel research.
- travel_dates: Optional travel dates or purchase timing.
- currency: Currency to compare in, such as USD or EUR. Left empty, it is taken from the budget or the first quote. Quotes in another currency are flagged, not converted.

### How quotes are read

- A table with one quote per row, one supplier per column, or one labelled quote per file all work.
- Useful column names: supplier, item, quantity, unit price, total, shipping, sales tax, warranty, lead time, valid until and any specification you need checked, such as RAM (GB).
- A supplier's own PDF works too. The supplier name can come from the top of the page, and its amounts are used only when they add up.
- A photo or scan needs the runtime's text-recognition model, which is not available on every computer. If the report lists the file as "Not readable", add its figures to quotes.csv.
- "Not compared" means the file looks like a quote but could not be read exactly. Add its figures as a quotes.csv row.
- A prose quote without a readable price is kept as background, and the report says so.
- Quotes in another currency are flagged, not converted. A price with no currency symbol is flagged too.
- Quote prices and names can reach the configured model as structured figures so it can explain the result. The text of your documents is not sent to it.

## Outputs and review

- `procurement_manager_report.md`: the full report, also shown in Chat.
- `supplier_questions.md`: one draft message per supplier. Drafts leave out your budget and other suppliers' prices. Nothing is sent.
- `quote_comparison.csv`: the options table for a spreadsheet.
- `web/index.html`: the same review as a page, with copy buttons for the messages.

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
