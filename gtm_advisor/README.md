# GTM advisor

Turn one request into scored accounts, verified contacts and emails that you approve.

```text
Find 5 logistics companies in the United States with 200 to 2,000 employees that are hiring or
recently raised money. Reach their operations leaders by email.
```

This blueprint replaces `gtm_planner` and `gtm_executor`. One worker now plans and does the work.

> [!IMPORTANT]
> The connected provider for data, email and the CRM is a mock. Its companies, people, prices and
> replies are fictional, and no email leaves your computer.

## What it does

1. **Plan.** Turns the request into filters, job titles, signals and a price estimate.
2. **Find.** Searches for companies, local businesses or companies like your customers, or starts
   from your own CSV.
3. **Research.** Collects company facts, public statements and recent signals such as hiring,
   funding and job changes.
4. **Qualify.** Judges the fit from numbered evidence. Fixed rules compute the score.
5. **Reach.** Finds the right people. Asks email providers from cheapest to most expensive, and stops
   at the first address that passes verification.
6. **Write.** Drafts emails from the evidence and your product brief. Drafts with figures that the
   evidence does not contain are refused.
7. **Send.** Sends only the exact emails that you approve, at most once each.
8. **Follow up.** Reads replies, honors opt-outs, drafts answers for review, updates the CRM, and
   watches for new signals and competitor changes.

## What stays local

| Stays on your computers | Goes to a provider |
| --- | --- |
| Your request, list, product brief and drafts | Company filters, domains and names to look up |
| Accounts, contacts, scores and reasons | Emails that you approved |
| Every decision, made by your MirrorNeuron model | CRM records, if the sync is on |

The worker runs [air-gapped](extensions/airgap.json). It can reach only the MirrorNeuron core and
model gateway. The mock provider runs inside the worker, so nothing goes out today.

Decisions use the default model in MirrorNeuron. They stay local only if that model is local.

## Spending

- The monthly budget is a hard limit. A lookup that could pass it does not start.
- A lookup without a match is free, except for tools that charge for each call.
- A repeated lookup reuses the saved answer for 30 days, at no cost.
- The estimate covers prospecting. Competitor checks and later signal checks add a little more.
- If the providers have no more matches, the report shows how many accounts are missing.

## Run it

Hire the co-worker in OtterDesk and choose the sample. To run a source checkout, validate it first:

```bash
mn blueprint validate gtm_advisor
```

The sample product is Loadwise, a fictional scheduling tool. The sample files are
[product_brief.md](examples/sample_inputs/product_brief.md) and
[leads.csv](examples/sample_inputs/leads.csv).

## Results

| File | Contents |
| --- | --- |
| `gtm_status.json` | Phase and totals. No names or addresses |
| `web/index.html` | Report with evidence, spend and pending reviews |
| `accounts.csv` | Companies with score, reason and sources |
| `contacts.csv` | People, verified emails and the lookups behind them |

## Compared with Deepline

[Deepline](https://deepline.com/docs/quickstart) gives a hosted agent access to many data vendors.
This blueprint covers the same steps, from the request to the CRM, with these differences:

- Your data and decisions stay on your computers.
- It has one mock provider with 36 tools, not a catalog of live vendors.
- Every email needs your approval.
- It has no automatic follow-up sequences and no advertising audiences.

## Connect a real provider

All outside calls go through [`providers.py`](payloads/domain/providers.py). A connector needs two
functions, `list_tools` and `call_tool`, with the result shape described in the
`mock_connector_skill` manual. Pass it to `Providers(connector=...)`, add its package to
`dependencies.json`, and add its hosts to the network policy in `execution.json`. Remove the
`mn.airgap` extension, because an air-gapped worker cannot reach other hosts.

## Limits

- Company size, industry, country and job title choices come from the provider.
- One request can target up to 100 accounts with up to 5 people each.
- A send with an unknown outcome is marked for review and is never repeated.
- The report shows provider answers. It does not check them against another source.

## Validation

From the catalog repository, with `mn-sdk`, `mn-motifs` and `mn-skills` available:

```bash
python -m pytest tests/test_gtm_advisor.py tests/test_mcp_gtm_advisor.py -q
```

[SPEC.md](SPEC.md) describes the state, rules and failure behavior.
