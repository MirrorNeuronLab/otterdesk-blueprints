"""Rules that a model cannot change: plan limits, account score and email layout."""
import html

FIT_POINTS = {"strong": 50, "possible": 30, "poor": 0}
MAX_TARGET = 100


def check_plan(plan, options):
    """Accept only offered values and combinations that can be carried out."""
    lists = {"industries": 5, "countries": 5, "funding_stages": 7, "titles": 5, "signals": 7}
    for name, most in lists.items():
        values = plan.get(name)
        if not isinstance(values, list) or len(values) > most or any(v not in options[name] for v in values):
            raise ValueError(f"Choose {name} from the supplied options")
    if plan.get("source") not in options["sources"]:
        raise ValueError("Choose a source from the supplied options")
    if plan["source"] == "local_businesses" and plan.get("city") not in options["cities"]:
        raise ValueError("A local business search needs one of the supplied cities")
    if not plan["titles"]:
        raise ValueError("Choose at least one job title")
    low, high = plan.get("employees_min"), plan.get("employees_max")
    target, each = plan.get("target_accounts"), plan.get("contacts_per_account")
    if any(type(n) is not int or n < 0 for n in (low, high, target, each)):
        raise ValueError("Use whole numbers")
    if high and low > high:
        raise ValueError("employees_min is larger than employees_max")
    if not 1 <= target <= MAX_TARGET or not 1 <= each <= 5:
        raise ValueError("The target is outside the supported range")
    return {
        **{name: list(dict.fromkeys(plan[name])) for name in lists},
        "source": plan["source"], "city": plan["city"] if plan["source"] == "local_businesses" else "",
        "employees_min": low, "employees_max": high, "target_accounts": target,
        "contacts_per_account": each, "include_phone": plan.get("include_phone") is True,
        "outreach": plan.get("outreach") is True, "summary": str(plan.get("summary", ""))[:400],
    }


def score_account(fit, company, plan, recent_signals, minimum):
    """0 to 100: the model's fit, the share of requested criteria met, and recent signals."""
    size = company.get("employees")
    checks = []
    for name, field in (("industries", "industry"), ("countries", "country"), ("funding_stages", "funding_stage")):
        if plan[name]:
            checks.append(company.get(field) in plan[name])
    if plan["employees_min"] or plan["employees_max"]:
        checks.append(size is not None and size >= plan["employees_min"]
                      and (not plan["employees_max"] or size <= plan["employees_max"]))
    share = sum(checks) / len(checks) if checks else 1
    score = FIT_POINTS[fit] + round(30 * share) + min(20, 10 * recent_signals)
    return {"score": score, "criteria_met": sum(checks), "criteria": len(checks),
            "qualified": fit != "poor" and score >= minimum}


def render_email(draft, first_name, sender):
    """One escaped HTML layout and the same words as plain text."""
    subject, paragraphs = draft.get("subject"), draft.get("paragraphs")
    if not isinstance(subject, str) or not 1 <= len(subject.strip()) <= 120 or "\n" in subject or "\r" in subject:
        raise ValueError("Invalid email subject")
    if (not isinstance(paragraphs, list) or not 1 <= len(paragraphs) <= 4
            or any(not isinstance(p, str) or not p.strip() or len(p) > 500 for p in paragraphs)):
        raise ValueError("Invalid email body")
    greeting = f"Hi {first_name}," if first_name else "Hello,"
    signature = [line for line in (sender["name"], sender["company"], sender.get("website", "")) if line]
    notice = [line for line in (sender.get("address", ""),
                                'Reply "unsubscribe" and we will not write again.') if line]
    text = "\n\n".join([greeting, *(p.strip() for p in paragraphs), "\n".join(signature), "\n".join(notice)])

    def block(lines, style="margin:0 0 16px;line-height:1.6"):
        return f'<p style="{style}">' + "<br>".join(html.escape(line) for line in lines) + "</p>"

    body = "".join([block([greeting]), *(block([p.strip()]) for p in paragraphs), block(signature),
                    block(notice, "margin:24px 0 0;font-size:12px;color:#666")])
    markup = ('<!doctype html><html><body style="font-family:Arial,sans-serif;color:#222">'
              f'<div style="max-width:560px">{body}</div></body></html>')
    return {"subject": subject.strip(), "text": text, "html": markup}
