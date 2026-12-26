# GTM advisor specification

`gtm_advisor` is a blueprint/v1 service with one supervised step. One Job owns one local database and
runs until it is stopped.

## Modules

| Module | Responsibility |
| --- | --- |
| `cycle` | Order of work, item failures and status totals |
| `plan`, `policy` | Request to checked plan, estimate, score and email layout |
| `providers` | The only calls to outside services: choice, reuse, prices and budget |
| `prospecting`, `leads` | Companies, evidence, people and address checks |
| `qualification` | Model judgment of fit from numbered evidence |
| `writing`, `outreach`, `inbox` | Drafts, reviews, sends and replies |
| `crm`, `market` | CRM updates and competitor changes |
| `state` | SQLite records, saved answers, spend and send claims |
| `exports`, `reporting`, `service` | Tables, report and publication |

`policy.py` is the source of the `gtm-policy` Wasm component. The component has no host imports. It
checks the plan, computes the score and renders the email. Build it from the catalog repository with
componentize-py 0.25.1:

```bash
python -m mn_sdk.blueprint.wit_build gtm_advisor --policy
```

## Model and code

The model chooses from supplied values, picks evidence by number, writes email text and classifies
replies. Code checks each answer and allows one correction. The model cannot add a source, change a
quotation, set a score, approve a message or exceed the budget. Product facts are exact passages from
the brief.

Score, 0 to 100: fit (strong 50, possible 30, poor 0), up to 30 for the share of requested criteria
met, and 10 for each recent signal up to 20. A poor fit never qualifies. The default minimum is 50.

## State

- **Plan**: one for each distinct request, list and set of example customers. A changed request
  starts a new plan. Saved lookups are still reused.
- **Account**: `found` → `qualified` or `rejected` → `worked`. A new signal can move a rejected
  account to `qualified`. Three failed attempts give `needs_review`.
- **Contact**: `reachable` or `no_verified_email` → `drafted` → `contacted` → `replied` →
  `answered`. A person whose address was already written to gets `already_contacted`.
- **Message**: identified by the digest of its exact words, sender, recipient and thread.
- **Batch**: messages whose full text fits in one approval request. Reviews expire after 48 hours. A
  new run asks again for each unfinished batch.

## Sending

Core owns approvals. Before each send the worker checks the message digest, the configured sender,
the stop signal and the suppression list. A unique claim is saved before the call to the provider. A
send without a receipt becomes `needs_review`, stops its batch and is never repeated. Replies are
read before sends in each cycle. Opt-outs, bounces and complaints block later mail to that address.
A clear opt-out phrase does not wait for the model.

## Spending

A paid lookup starts only if its highest possible price fits in the month's remaining budget. The
cost is saved with the answer. Months use UTC. A failed call is charged as the provider reports it
and is not reused.

## Failures

A failed item does not stop the others. After three failed cycles it is marked for review and left
alone. If the model gives no answer at all, the cycle reports `needs_review` and runs again later
with a longer delay. Saved work is kept. The status and
the report never fill gaps with sample data.

## Privacy

`gtm_status.json` holds totals only. Names, addresses and messages stay in the Job database, the
report and the CSV tables, which are marked confidential. Chat knowledge contains only the public
role guide. CSV cells that start like a formula are stored as text.

The worker is air-gapped and can reach only the MirrorNeuron core and model services.
