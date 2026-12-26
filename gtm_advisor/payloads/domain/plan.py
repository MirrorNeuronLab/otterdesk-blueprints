"""Turn the request into a checked plan and a price estimate before any paid lookup."""
from datetime import datetime, timezone

from mn_sdk.blueprint.wasm import call_policy

from . import policy
from .leads import domains, read_leads
from .model import NOTE, answer, ask, choices, generate
from .state import digest

SOURCES = {
    "company_search": "company.search", "local_businesses": "business.local_search",
    "lookalikes": "company.lookalikes", "my_list": None,
}


def options(providers, payload, leads):
    """The choices that the connected providers and supplied inputs allow."""
    search = "company.search"
    sources = ["company_search", "local_businesses"]
    if domains(payload.get("example_customers")):
        sources.append("lookalikes")
    if leads:
        sources.append("my_list")
    return {
        "sources": sources,
        "industries": providers.choices(search, "industries"),
        "countries": providers.choices(search, "countries"),
        "funding_stages": providers.choices(search, "funding_stages"),
        "cities": providers.choices("business.local_search", "city"),
        "titles": providers.choices("person.search", "titles"),
        "signals": sorted({t["capability"].removeprefix("signal.") for t in providers.tools if t["group"] == "signals"}),
    }


def schema(allowed):
    count = {"type": "integer", "minimum": 0}
    return answer(
        summary=NOTE,
        source={"enum": allowed["sources"]},
        industries=choices(allowed["industries"], 5),
        countries=choices(allowed["countries"], 5),
        city={"enum": ["", *allowed["cities"]]},
        employees_min=count,
        employees_max=count,
        funding_stages=choices(allowed["funding_stages"], 7),
        titles={**choices(allowed["titles"], 5), "minItems": 1},
        signals=choices(allowed["signals"], 7),
        target_accounts={"type": "integer", "minimum": 1, "maximum": policy.MAX_TARGET},
        contacts_per_account={"type": "integer", "minimum": 1, "maximum": 5},
        include_phone={"type": "boolean"},
        outreach={"type": "boolean"},
    )


def estimate(plan, providers):
    """Expected spend at the cheapest price of each lookup, before misses and retries."""
    accounts = plan["target_accounts"]
    screened = accounts if plan["source"] == "my_list" else accounts * 2
    people = accounts * plan["contacts_per_account"]
    per_account = providers.price("company.research") + sum(providers.price("signal." + s) for s in plan["signals"])
    per_person = providers.price("email.find") + providers.price("email.verify")
    if plan["include_phone"]:
        per_person += providers.price("phone.find")
    source = SOURCES[plan["source"]]
    find = providers.price(source) if source else providers.price("company.enrich")
    return {"accounts_screened": screened, "people": people,
            "usd": round(screened * (find + per_account) + people * per_person, 2)}


def current_plan(state, context, providers, *, model=generate):
    """One plan per distinct request. A changed request or input list makes a new one."""
    payload = context["payload"]
    request = payload["request"].strip()
    if not 10 <= len(request) <= 4000:
        raise ValueError("Describe the request in 10 to 4,000 characters")
    leads = read_leads(payload["leads_file"])[0] if payload.get("leads_file") else []
    identity = digest({"request": request, "leads": digest(leads) if leads else "", "customers": domains(payload.get("example_customers"))})[:16]
    plan = state.get("plan", identity)
    if plan is None:
        allowed = options(providers, payload, leads)

        def check(result):
            return call_policy("gtm-policy", "check-plan", policy.check_plan, plan=result, options=allowed)

        plan = ask(context, "plan", {"request": request, "options": allowed}, schema(allowed), check, model=model)
        if plan["source"] == "my_list":
            plan["target_accounts"] = len({row["domain"] for row in leads})
        plan = {**plan, "id": identity, "estimate": estimate(plan, providers),
                "created_at": datetime.now(timezone.utc).isoformat(timespec="seconds")}
        state.put("plan", identity, plan)
    state.put("meta", "current_plan", identity)
    return plan


def describe(plan):
    """The plan in the words shown for review and in the report."""
    size = ""
    if plan["employees_min"] or plan["employees_max"]:
        size = f"{plan['employees_min']:,} to {plan['employees_max']:,}" if plan["employees_max"] else f"{plan['employees_min']:,} or more"
    each = plan["contacts_per_account"]
    rows = [
        ("Goal", plan["summary"]),
        ("Find companies with", plan["source"].replace("_", " ")),
        ("City", plan["city"]),
        ("Industries", ", ".join(plan["industries"])),
        ("Countries", ", ".join(plan["countries"])),
        ("Employees", size),
        ("Funding stage", ", ".join(plan["funding_stages"])),
        ("Job titles", ", ".join(plan["titles"])),
        ("Signals", ", ".join(s.replace("_", " ") for s in plan["signals"])),
        ("Target", f"{plan['target_accounts']} accounts, {'1 person' if each == 1 else f'up to {each} people'} each"),
        ("Phone numbers", "Yes" if plan["include_phone"] else "No"),
        ("Draft emails", "Yes" if plan["outreach"] else "No"),
        ("Estimated spend", f"${plan['estimate']['usd']:.2f}"),
    ]
    return [[label, value] for label, value in rows if value]
