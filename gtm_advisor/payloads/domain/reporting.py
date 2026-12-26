"""The local report: who fits, why, how to reach them and what it cost."""
from datetime import datetime, timezone

from .plan import describe
from .prospecting import account_id, accounts

MOCK_NOTICE = "Companies, people, signals, prices and replies come from the bundled mock provider. They are fictional, and no email left this computer."
STATES = {"worked": "people searched", "needs_review": "needs review"}
PHASES = {
    "plan_pending": "The plan and its estimate wait for your review. No paid lookup has started.",
    "plan_rejected": "You rejected this plan. Change the request to get a new one.",
    "plan_expired": "The plan review expired. Start a new run to be asked again.",
    "waiting_for_send_review": "Drafts wait for your review. Nothing is sent before you approve the exact text and recipients.",
    "budget_reached": "The monthly budget is reached. Saved answers stay available, and lookups continue next month or after you raise the budget.",
    "prospecting": "Prospecting is still in progress.",
    "monitoring": "Prospecting is finished. The worker now watches for new signals and replies.",
}


def view(state):
    """Everything the report shows, read from the local database."""
    plan = state.get("plan", state.get("meta", "current_plan", ""))
    rows = [row for _, row in accounts(state, plan) if row["status"] != "found"] if plan else []
    people = [c for _, c in state.items("contact") if plan and c["account"].startswith(account_id(plan, ""))]
    return {
        "plan": plan, "accounts": sorted(rows, key=lambda a: a.get("score", -1), reverse=True), "contacts": people,
        "new_signals": [s for _, s in state.items("new_signal")][-50:], "competitors": state.items("competitor"),
        "spend": state.spend_by_tool(), "unusable_leads": state.get("meta", "unusable_leads", 0),
    }


def paragraph(text):
    return {"type": "paragraph", "text": text}


def table(columns, rows, empty, caption=""):
    return {"type": "table", "columns": columns, "rows": rows, "caption": caption} if rows else paragraph(empty)


def section(key, title, *blocks):
    return {"id": key, "title": title, "blocks": list(blocks)}


def document(status, data):
    stamp = datetime.fromtimestamp(status["updated_at"], timezone.utc).isoformat(timespec="seconds")
    overview = [{"type": "warning", "text": MOCK_NOTICE}]
    if status["status"] == "needs_review":
        overview.append(paragraph("This cycle could not finish. The tables show results saved before the failure."))
    elif status["status"] == "stopped":
        overview.append(paragraph("The worker stopped before the cycle finished. The tables show saved results."))
    else:
        overview.append(paragraph(PHASES[status["phase"]]))
        if status["budget_reached"] and status["phase"] != "budget_reached":
            overview.append(paragraph(PHASES["budget_reached"]))
        if status["shortfall"]:
            why = ("The providers have no more matching companies." if status["search_ended"] == "no_more_matches"
                   else "The search stopped at its limit of screened companies.")
            overview.append(paragraph(f"{why} {status['shortfall']} of {status['target_accounts']} requested accounts are missing."))
        overview += [{"type": "metric", "label": label, "value": value, **({"qualification": note} if note else {})} for label, value, note in (
            ("Qualified accounts", f"{status['accounts_qualified']} of {status['target_accounts']}", f"{status['accounts_screened']} screened"),
            ("Verified emails", str(status["verified_emails"]), f"{status['people_found']} people found"),
            ("Emails sent", str(status["emails_sent"]), f"{status['emails_waiting_for_review']} waiting for review, {status['replies']} replies"),
            ("Spent this month", f"${status['spent_this_month_usd']:.2f}", f"Budget ${status['monthly_budget_usd']:.2f}"))]
        unsure = status["emails_needs_review"]
        if unsure:
            overview.append({"type": "warning", "text": f"{unsure} sends have no confirmed outcome. Check them with the email provider. They are not sent again."})
        if status["items_needing_review"]:
            overview.append(paragraph(f"{status['items_needing_review']} items failed repeatedly and are marked needs_review in the tables."))
    if data["unusable_leads"]:
        overview.append(paragraph(f"{data['unusable_leads']} rows in your list have no company domain and were skipped."))

    findings = [{"text": f"{a['company']['name']}\nWhy: {a['reason']}", "source_refs": [f"{c['text']} | {c['source']}"[:2000] for c in a["cited"]]}
                for a in data["accounts"] if a["status"] in ("qualified", "worked")]
    sections = [
        section("overview", "Overview", *overview),
        section("accounts", "Accounts", table(
            ["Company", "Industry", "Country", "Employees", "Funding", "Fit", "Score", "State"],
            [[a["company"]["name"], *(a["company"].get(k) for k in ("industry", "country", "employees", "funding_stage")),
              a.get("fit"), a.get("score"), STATES.get(a["status"], a["status"])] for a in data["accounts"]],
            "No company has been screened yet."), *([{"type": "findings", "items": findings}] if findings else [])),
        section("people", "People", table(
            ["Name", "Job title", "Company", "Email check", "State", "Lookups"],
            [[f"{c['first_name']} {c['last_name']}", c["title"], c["company"], c["email_status"].replace("_", " "),
              c["status"].replace("_", " "),
              len(c["email_trail"])] for c in data["contacts"]],
            "No people have been found yet.", "Addresses, phone numbers and the result of each lookup are in contacts.csv.")),
        section("signals", "New signals", table(
            ["Date", "Company", "Signal", "Source"],
            [[s["date"], s["company"], s["summary"], s["source_url"]] for s in reversed(data["new_signals"])],
            "No new signal has appeared since the accounts were first screened.")),
        section("competitors", "Competitors", table(
            ["Competitor", "Fact", "Current value"],
            [[d, k, v] for d, row in data["competitors"] for k, v in row["facts"].items()],
            "No competitor facts are saved."), table(
            ["Date", "Competitor", "What changed", "Before", "After"],
            [[c["date"], d, c["what"], c["before"], c["after"]] for d, row in data["competitors"] for c in row["changes"]],
            "No change has been recorded since the first check.")),
        section("spend", "Spend", table(
            ["Tool", "Lookups", "Matches", "Cost (USD)"], [[t, n, ok, round(usd, 3)] for t, n, ok, usd in data["spend"]],
            "No provider has been called yet.", "Reused answers are free and are not counted. Prices are mock prices.")),
        section("plan", "Plan", table(["Setting", "Value"], describe(data["plan"]) if data["plan"] else [], "The plan is not ready.")),
    ]
    return {"title": "GTM report", "identity": "Cycle snapshot · " + stamp, "sections": sections}
