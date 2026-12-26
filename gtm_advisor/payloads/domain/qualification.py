"""The local model judges fit from numbered evidence. Code computes the score."""
from mn_sdk.blueprint.wasm import call_policy

from . import policy
from .model import NOTE, answer, ask, generate, numbers
from .prospecting import evidence

FIT = ["strong", "possible", "poor"]


def rescore(account, plan, minimum):
    result = call_policy("gtm-policy", "score-account", policy.score_account, fit=account["fit"],
                         company=account["company"], plan=plan, recent_signals=len(account["signals"]), minimum=minimum)
    account.update(result, status="qualified" if result["qualified"] else "rejected")


def qualify(context, account, plan, facts, *, model=generate):
    rows = evidence(account)
    if not rows:
        account.update(status="rejected", fit="poor", score=0, reason="No provider had data about this company.", cited=[])
        return
    known = {row["number"]: row for row in rows}

    def check(result):
        if any(n not in known for n in result["evidence"]):
            raise ValueError("Cite only the supplied evidence numbers")
        return result

    result = ask(context, "qualify", {"request": context["payload"]["request"], "product_facts": facts, "evidence": rows},
                 answer(fit={"enum": FIT}, reason=NOTE, evidence=numbers(len(rows), 3)), check, model=model)
    account.update(fit=result["fit"], reason=result["reason"], cited=[known[n] for n in result["evidence"]])
    rescore(account, plan, context["config"]["scoring"]["minimum_score"])
