"""Read replies. A sender can opt out, but cannot approve or change anything."""
from datetime import datetime, timezone

from .model import INTENT, generate
from .writing import draft_reply

OPT_OUT = ("unsubscribe", "remove me", "stop emailing", "do not contact")


def new_replies(state, providers, *, now=None):
    """Replies that were not handled yet, as (message ID, reply) pairs."""
    threads = {}
    for key, message in state.items("message"):
        attempt = state.attempt(key)
        if attempt and attempt["status"] == "sent" and message["kind"] == "outreach":
            threads[attempt["thread_id"]] = {"to": message["to"], "sent_at": attempt["sent_at"], "contact": message["contact"]}
    if not threads:
        return []
    now = now or datetime.now(timezone.utc)
    listed = [{"thread_id": thread, "to": row["to"], "sent_at": row["sent_at"]} for thread, row in threads.items()]
    answer = providers.act("mail.list_replies", {"threads": listed, "as_of": now.isoformat(timespec="seconds")})
    return [(reply["message_id"], {**reply, "contact": threads[reply["thread_id"]]["contact"]})
            for reply in (answer["data"] or {}).get("results", [])
            if reply["thread_id"] in threads and not state.get("reply", reply["message_id"])]


def handle_reply(state, context, facts, message_id, reply, *, model=generate):
    key = reply["contact"]
    contact, text = state.get("contact", key), str(reply["text"])[:12_000]
    if reply["type"] == "bounce":
        intent = "bounced"
    elif any(phrase in text.casefold() for phrase in OPT_OUT):
        intent = "opt_out"  # A clear opt-out never waits for a model.
    else:
        intent = model(context, "classify", {"message": text}, INTENT)["intent"]
    if intent in ("bounced", "opt_out", "complaint"):
        state.suppress(contact["email"], intent)
    elif intent in ("interested", "question"):
        draft_reply(state, context, facts, key, contact, {**reply, "text": text}, model=model)
    state.put("contact", key, {**contact, "status": "replied", "reply": intent})
    state.put("reply", message_id, {"contact": key, "intent": intent, "received_at": reply["received_at"]})
