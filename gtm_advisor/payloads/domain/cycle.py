"""One pass of the GTM worker. Every finished item is saved, so a restart continues from it."""
import time

from mn_sdk.blueprint.approvals import poll_approval
from mn_sdk.blueprint.hooks import report_activity
from mn_sdk.blueprint.models import LLMError

from . import crm, market, outreach
from .inbox import handle_reply, new_replies
from .leads import domains
from .model import generate
from .plan import current_plan, describe
from .product import product_facts
from .prospecting import (SIGNAL_DAYS, account_id, accounts, age_in_days, collect_evidence, find_accounts,
                          find_email, find_people, find_phone, recent_signals, today)
from .providers import BudgetReached, Providers
from .qualification import qualify, rescore
from .state import State, digest
from .writing import draft_outreach

MAX_FAILURES = 3
DONE = ("qualified", "worked")


class Work:
    """Run items one by one. A bad item is set aside; an unavailable model fails the cycle."""

    def __init__(self, state, stop_event):
        self.state, self.stop_event = state, stop_event
        self.finished, self.failed, self.budget_reached = 0, {}, False

    def each(self, kind, items, function):
        for key, row in items:
            if self.stop_event.is_set():
                return
            try:
                function(key, row)
                self.finished += 1
            except BudgetReached:
                self.budget_reached = True
                return
            except (LLMError, ValueError) as error:
                self.failed[key] = (kind, row, error)

    def finish(self):
        if not self.finished and any(isinstance(error, LLMError) for _, _, error in self.failed.values()):
            raise RuntimeError("The local model gave no answer")
        for key, (kind, row, error) in self.failed.items():
            count = self.state.get("failure", key, 0) + 1
            self.state.put("failure", key, count)
            if count >= MAX_FAILURES:
                done = {"intent": "needs_review"} if kind == "reply" else {"status": "needs_review", "problem": type(error).__name__}
                self.state.put(kind, key, {**row, **done})


def plan_approval(context, plan, state, poll):
    if not context["payload"].get("review_plan_first"):
        return "approved"
    review = state.get("plan_review", plan["id"])
    if review is None or review["run_id"] != context["run_id"]:
        review = {"run_id": context["run_id"], "status": (review or {}).get("status", "pending"),
                  "expires_at": int((time.time() + outreach.REVIEW_HOURS * 3600) * 1000)}
    if review["status"] != "approved":
        lines = "\n".join(f"{label}: {value}" for label, value in describe(plan))
        review["status"] = poll(context["run_id"], "plan-" + plan["id"],
                                "Start this plan? Approval allows paid lookups within the monthly budget. "
                                "It does not allow sending.\n\n" + lines, expires_at=review["expires_at"])
    state.put("plan_review", plan["id"], review)
    return review["status"]


def prospect(state, context, plan, providers, facts, work, model):
    """Screen companies until the target is met or the source has no more."""
    settings, listed = context["config"]["prospecting"], plan["source"] == "my_list"

    def screen(key, account):
        collect_evidence(account, plan, providers)
        qualify(context, account, plan, facts, model=model)
        state.put("account", key, account)

    for _ in range(settings["accounts_per_cycle"]):
        rows = accounts(state, plan)
        qualified = sum(row["status"] in DONE for _, row in rows)
        examined = sum(row["status"] != "found" for _, row in rows)
        target = plan["target_accounts"]
        if work.stop_event.is_set() or work.budget_reached:
            return
        if qualified >= target and not listed:
            return
        if not listed and examined >= target * settings["examine_per_target"]:
            state.put("meta", "ended:" + plan["id"], "search_limit")
            return
        waiting = [(k, row) for k, row in rows if row["status"] == "found" and k not in work.failed]
        if not waiting:
            try:
                more = find_accounts(state, plan, providers, context["payload"], min(25, (target - qualified) * 2) if not listed else 0)
            except BudgetReached:
                work.budget_reached = True
                return
            waiting = [(k, row) for k, row in accounts(state, plan, "found") if k not in work.failed]
            if not waiting and not more:
                state.put("meta", "ended:" + plan["id"], "no_more_matches")
                return
        work.each("account", waiting[:1], screen)


def reach(state, plan, providers, work):
    def work_account(key, account):
        for person in find_people(account, plan, providers):
            contact = {"account": key, "company": account["company"]["name"],
                       **{k: person.get(k, "") for k in ("first_name", "last_name", "title")},
                       **find_email(person, account["domain"], providers),
                       "phone": find_phone(person, account["domain"], providers) if plan["include_phone"] else ""}
            contact["status"] = "reachable" if contact["email_status"] == "valid" else "no_verified_email"
            identity = f"{key}:{digest([contact['first_name'], contact['last_name']])[:12]}"
            if state.get("contact", identity) is None:
                state.put("contact", identity, contact)
        state.put("account", key, {**account, "status": "worked"})

    work.each("account", accounts(state, plan, "qualified"), work_account)


def draft(state, context, plan, facts, work, model):
    written = {m["to"] for _, m in state.items("message") if m["kind"] == "outreach"}

    def write(key, contact):
        if state.suppressed(contact["email"]) or contact["email"] in written:
            state.put("contact", key, {**contact, "status": "already_contacted"})
            return
        draft_outreach(state, context, facts, state.get("account", contact["account"]), key, contact, model=model)
        written.add(contact["email"])
        state.put("contact", key, {**contact, "status": "drafted"})

    ready = [(k, c) for k, c in state.items("contact") if c["status"] == "reachable" and c["account"].startswith(plan["id"] + ":")]
    work.each("contact", ready, write)


def watch_accounts(state, context, plan, providers, work):
    """Look for new signals. One can bring back an account that scored too low."""
    settings = context["config"]

    def check(key, account):
        known = {event["id"] for event in account["signals"]}
        fresh = [e for e in recent_signals(plan, account["domain"], providers, since=account["checked_at"]) if e["id"] not in known]
        kept = [e for e in account["signals"] if age_in_days(e["date"]) <= SIGNAL_DAYS]
        before, account["signals"] = account["status"], fresh + kept
        for event in fresh:
            state.put("new_signal", event["id"], {**event, "account": key, "company": account["company"]["name"]})
        account["checked_at"] = today().isoformat()
        rescore(account, plan, settings["scoring"]["minimum_score"])
        if before == "worked":
            account["status"] = "worked"
        state.put("account", key, account)

    due = [(k, a) for k, a in accounts(state, plan, "qualified", "worked", "rejected")
           if a.get("fit") != "poor" and age_in_days(a["checked_at"]) >= settings["monitoring"]["check_days"]]
    work.each("account", due, check)


def watch_competitors(state, context, providers, work):
    names = domains(context["payload"].get("competitors"))
    days = context["config"]["monitoring"]["check_days"]
    due = [d for d in names if not (saved := state.get("competitor", d))
           or age_in_days(saved["checked_at"]) >= days]
    try:
        market.watch(state, providers, due, work.stop_event)
    except BudgetReached:
        work.budget_reached = True


def cycle(context, stop_event, *, model=generate, poll=poll_approval):
    payload, config = context["payload"], context["config"]
    state = State(context["job_data_dir"])
    providers = Providers(state, monthly_budget_usd=payload["monthly_budget_usd"],
                          reuse_days=config["providers"]["reuse_days"], seed=config["providers"]["mock_seed"])
    work = Work(state, stop_event)
    facts = product_facts(state, context, model=model)
    # Opt-outs are read before anything is sent.
    work.each("reply", new_replies(state, providers),
              lambda key, reply: handle_reply(state, context, facts, key, reply, model=model))
    plan = current_plan(state, context, providers, model=model)
    decision = plan_approval(context, plan, state, poll)
    if decision == "approved":
        report_activity("Finding and scoring accounts for: " + plan["summary"], run_dir=context.get("run_dir"))
        watch_accounts(state, context, plan, providers, work)
        prospect(state, context, plan, providers, facts, work, model)
        reach(state, plan, providers, work)
        if plan["outreach"]:
            draft(state, context, plan, facts, work, model)
        watch_competitors(state, context, providers, work)
    outreach.make_batches(state, context["run_id"])
    approved, reviews = outreach.review(state, context["run_id"], poll)
    for key, batch in approved:
        outreach.deliver(state, key, batch, providers, stop_event, payload["sender_email"])
    if payload.get("sync_crm") and decision == "approved":
        crm.sync(state, providers, plan)
    work.finish()
    return summary(state, plan, decision, reviews, work, providers, stop_event)


def summary(state, plan, decision, reviews, work, providers, stop_event):
    """Totals only. Names, addresses and messages stay in the local tables and report."""
    rows = [row for _, row in accounts(state, plan)]
    people = [c for _, c in state.items("contact") if c["account"].startswith(account_id(plan, ""))]
    qualified = sum(row["status"] in DONE for row in rows)
    listed = plan["source"] == "my_list"
    unfinished = any(row["status"] == "found" for row in rows) if listed else qualified < plan["target_accounts"]
    ended = state.get("meta", "ended:" + plan["id"], "") if unfinished else ""
    replies = [reply for _, reply in state.items("reply")]
    waiting = reviews.get("pending", 0)
    if decision != "approved":
        phase = "plan_" + decision
    elif waiting:
        phase = "waiting_for_send_review"
    elif work.budget_reached:
        phase = "budget_reached"
    elif unfinished and not ended:
        phase = "prospecting"
    else:
        phase = "monitoring"
    return {
        "status": "stopped" if stop_event.is_set() else "running", "phase": phase, "data_source": "mock",
        "target_accounts": plan["target_accounts"], "accounts_screened": sum(row["status"] != "found" for row in rows),
        "accounts_qualified": qualified, "shortfall": plan["target_accounts"] - qualified if ended else 0,
        "search_ended": ended,
        "people_found": len(people), "verified_emails": sum(c["email_status"] == "valid" for c in people),
        "emails_waiting_for_review": waiting, "emails_rejected": sum(len(b["messages"]) for _, b in state.items("batch") if b.get("done") == "rejected"),
        "emails_expired": reviews.get("expired", 0), **{f"emails_{k}": v for k, v in outreach.delivery_counts(state).items()},
        "replies": len(replies), "suppressed": len(state.items("suppression")),
        "new_signals": len(state.items("new_signal")), "competitors_watched": len(state.items("competitor")),
        "items_needing_review": sum("needs_review" in (r.get("status"), r.get("intent")) for r in [*rows, *people, *replies]),
        "spent_this_month_usd": round(state.spent_this_month(), 3), "monthly_budget_usd": providers.budget,
        "budget_reached": work.budget_reached, "estimate_usd": plan["estimate"]["usd"],
    }
