"""Find companies, collect evidence about them, then find people and working addresses."""
from datetime import date, datetime, timedelta, timezone

from .leads import domains, read_leads
from .plan import SOURCES

SIGNAL_DAYS = 90


def today():
    return datetime.now(timezone.utc).date()


def age_in_days(iso_date):
    return (today() - date.fromisoformat(iso_date)).days


def account_id(plan, domain):
    return f"{plan['id']}:{domain}"


def accounts(state, plan, *statuses):
    return [(key, row) for key, row in state.items("account")
            if row["plan_id"] == plan["id"] and (not statuses or row["status"] in statuses)]


def _save(state, plan, domain, company, person=None):
    key = account_id(plan, domain)
    account = state.get("account", key)
    if account is None:
        account = {"plan_id": plan["id"], "domain": domain, "status": "found", "company": company,
                   "given_people": [], "found_at": today().isoformat()}
    if person and person not in account["given_people"]:
        account["given_people"].append(person)
    state.put("account", key, account)


def find_accounts(state, plan, providers, payload, wanted):
    """Save up to `wanted` new companies. Return False when the source has no more."""
    position = state.get("source", plan["id"], {"vendor": 0, "cursor": 0})
    if plan["source"] == "my_list":
        rows, unusable = read_leads(payload["leads_file"])
        for row in rows:
            person = {k: row[k] for k in ("first_name", "last_name", "title", "email")} if row["first_name"] else None
            _save(state, plan, row["domain"], {"name": row["company"] or row["domain"], "domain": row["domain"]}, person)
        state.put("meta", "unusable_leads", len(unusable))
        return False
    offers = providers.offers(SOURCES[plan["source"]])
    if position["vendor"] >= len(offers):
        return False
    arguments = {"limit": wanted, "cursor": position["cursor"]}
    if plan["source"] == "lookalikes":
        arguments["domains"] = domains(payload["example_customers"])
    if plan["industries"] and plan["source"] != "lookalikes":
        arguments["industries"] = plan["industries"]
    if plan["source"] == "local_businesses":
        arguments["city"] = plan["city"]
    if plan["source"] == "company_search":
        filters = ("countries", "employees_min", "employees_max", "funding_stages")
        arguments.update({name: plan[name] for name in filters if plan[name]})
    answer = providers.call(offers[position["vendor"]], arguments)
    data = answer["data"] or {}
    for company in data.get("results", []):
        _save(state, plan, company["domain"], company)
    if answer["status"] == "error":
        return True
    cursor = data.get("next_cursor")
    # A vendor without more companies hands over to the next, more expensive one.
    position = {**position, "cursor": cursor} if cursor else {"vendor": position["vendor"] + 1, "cursor": 0}
    state.put("source", plan["id"], position)
    return position["vendor"] < len(offers)


def recent_signals(plan, domain, providers, since=None):
    """Dated events for the plan's signal types, newest first."""
    end = today()
    start = max(end - timedelta(days=SIGNAL_DAYS), date.fromisoformat(since)) if since else end - timedelta(days=SIGNAL_DAYS)
    window = {"domain": domain, "since": start.isoformat(), "as_of": end.isoformat()}
    found = []
    for name in plan["signals"]:
        data = providers.first("signal." + name, window, most_results=5)
        found += data["results"] if data else []
    return sorted(found, key=lambda event: event["date"], reverse=True)


def collect_evidence(account, plan, providers):
    """Fill in the company, its public pages and its signals."""
    if "industry" not in account["company"]:
        account["company"] = {**account["company"],
                              **(providers.first("company.enrich", {"domain": account["domain"]}) or {})}
    pages = providers.first("company.research", {"domain": account["domain"]})
    account["pages"] = pages["results"] if pages else []
    account["signals"] = recent_signals(plan, account["domain"], providers)
    account["checked_at"] = today().isoformat()


def evidence(account):
    """Numbered statements with a source. The model may cite only these."""
    company = account["company"]
    rows = [(page["text"], page["url"]) for page in account.get("pages", [])]
    known = [(label, company.get(key)) for label, key in (
        ("Industry", "industry"), ("Country", "country"), ("Employees", "employees"),
        ("Funding stage", "funding_stage"), ("Technologies", "technologies"))]
    profile = "; ".join(f"{label}: {', '.join(v) if isinstance(v, list) else v}" for label, v in known if v)
    if profile:
        rows.insert(0, (profile, "Company profile"))
    rows += [(f"{event['summary']} ({event['date']})", event["source_url"]) for event in account.get("signals", [])[:6]]
    return [{"number": n, "text": text, "source": source} for n, (text, source) in enumerate(rows, 1)]


def find_people(account, plan, providers):
    """People from the user's list first, then the requested titles in order."""
    wanted, found = plan["contacts_per_account"], list(account["given_people"])
    for title in plan["titles"]:
        if len(found) >= wanted:
            break
        data = providers.first("person.search", {"domain": account["domain"], "titles": [title], "limit": wanted})
        known = {(p["first_name"], p["last_name"]) for p in found}
        found += [p for p in (data["results"] if data else []) if (p["first_name"], p["last_name"]) not in known]
    return found[:wanted]


def find_email(person, domain, providers):
    """Ask vendors cheapest first and stop at the first address that verification accepts."""
    trail, best = [], {"email": "", "email_status": "not_found"}
    name = {"first_name": person["first_name"], "last_name": person["last_name"], "domain": domain}

    def verified(email, source):
        data = providers.first("email.verify", {"email": email})
        status = data["status"] if data else "unknown"
        trail.append({"provider": source, "result": status})
        return status

    if person.get("email"):
        status = verified(person["email"], "your list")
        best = {"email": person["email"], "email_status": status}
    if best["email_status"] != "valid" and person["last_name"]:
        for tool in providers.offers("email.find"):
            answer = providers.call(tool, name)
            if answer["status"] != "ok":
                trail.append({"provider": tool["provider"], "result": answer["status"]})
                continue
            status = verified(answer["data"]["email"], tool["provider"])
            if status == "valid" or best["email_status"] in ("not_found", "invalid"):
                best = {"email": answer["data"]["email"], "email_status": status}
            if status == "valid":
                break
    return {**best, "email": best["email"].casefold(), "email_trail": trail}


def find_phone(person, domain, providers):
    name = {"first_name": person["first_name"], "last_name": person["last_name"], "domain": domain}
    data = providers.first("phone.find", name)
    if not data:
        return ""
    check = providers.first("phone.verify", {"phone": data["phone"]})
    return data["phone"] if check and check["status"] == "valid" else ""
