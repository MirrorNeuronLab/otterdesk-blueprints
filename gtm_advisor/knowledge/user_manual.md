# GTM advisor user manual

Finds and scores companies, finds the right people, drafts emails for your approval, and watches for
changes.

The connected provider for data, email and the CRM is a mock. Its companies, people, prices and
replies are fictional, and no email leaves this computer.

## Inputs

| Setting | Required | Purpose |
| --- | --- | --- |
| Request | Yes | Who to find, how many, and whether to contact them |
| Company name, sender name, sender email | Yes | The email signature and sender |
| Product brief | Yes | A Markdown or text file. Emails use only facts from it |
| Monthly budget | Yes | Lookups stop before they pass this amount |
| Your list | No | A CSV of companies or people to enrich |
| Example customers | No | Website domains, used to find similar companies |
| Competitors to watch | No | Website domains |
| Review the plan first | No | Wait for approval before any paid lookup |
| Update the CRM | No | Write qualified accounts and their people to the CRM |
| Website, postal address | No | Shown under each email |

## Reviews

A plan review allows paid lookups within the budget. A send review allows only the exact emails and
recipients shown. Reviews expire after 48 hours. A new run asks again for each send review that is not
finished.

## Outputs

- `gtm_status.json`: the current phase and totals, without names or addresses
- `web/index.html`: the report, with the evidence behind each score
- `accounts.csv`: every screened company with its score, reason and sources
- `contacts.csv`: people, verified emails and the lookups that found them

Missing evidence does not show that an event did not occur.

## Supervision

Use `get_capabilities` for the current tools. `start_run` starts new work, `pause_run` keeps a run
that can continue, `resume_run` continues it, and `stop_run` ends it. An accepted action is not proof
of completion. Use `get_operation_status`.

A change needs a `request_id` that the caller creates. Tool results use `mn.mcp.tool_result.v1` in
`structuredContent`. Poll a returned `operation_id` with `get_operation_status`.

For follow-up questions, see the [conversation guide](conversation_guide.md).
