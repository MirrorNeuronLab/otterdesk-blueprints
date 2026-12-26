"""Draft emails from cited evidence. A draft with an unsupported figure is refused."""
import re

from mn_grounded_output_skill import unsupported_numbers
from mn_sdk.blueprint.wasm import call_policy

from . import policy
from .model import EMAIL, ask, generate
from .state import digest

PLACEHOLDER = re.compile(r"[\[\]{}<>]|https?://", re.IGNORECASE)


def sender(payload):
    return {"name": payload["sender_name"], "company": payload["company_name"], "email": payload["sender_email"],
            "website": payload.get("website_url", ""), "address": payload.get("mailing_address", "")}


def compose(context, prompt, data, *, first_name, model=generate):
    def check(draft):
        text = "\n".join([str(draft.get("subject")), *map(str, draft.get("paragraphs") or [])])
        if PLACEHOLDER.search(text):
            raise ValueError("Remove placeholders, markup and links")
        extra = unsupported_numbers(text, data)
        if extra:
            raise ValueError("Remove figures that the evidence does not contain: " + ", ".join(extra))
        return call_policy("gtm-policy", "render-email", policy.render_email, draft=draft,
                           first_name=first_name, sender=sender(context["payload"]))

    return ask(context, prompt, data, EMAIL, check, model=model)


def save_message(state, context, content, *, to, kind, contact, thread_id=""):
    """A message is identified by its exact words, sender and recipient."""
    message = {**content, "from": context["payload"]["sender_email"], "to": to, "thread_id": thread_id}
    key = digest(message)
    if state.get("message", key) is None:
        state.put("message", key, {**message, "kind": kind, "contact": contact, "batch": ""})
    return key


def draft_outreach(state, context, facts, account, key, contact, *, model=generate):
    data = {"product_facts": facts, "recipient": {"job_title": contact["title"], "company": account["company"]["name"]},
            "evidence": [row["text"] for row in account["cited"]]}
    content = compose(context, "draft", data, first_name=contact["first_name"], model=model)
    return save_message(state, context, content, to=contact["email"], kind="outreach", contact=key)


def draft_reply(state, context, facts, key, contact, incoming, *, model=generate):
    data = {"product_facts": facts, "their_message": incoming["text"]}
    content = compose(context, "reply", data, first_name=contact["first_name"], model=model)
    return save_message(state, context, content, to=contact["email"], kind="reply", contact=key, thread_id=incoming["thread_id"])
