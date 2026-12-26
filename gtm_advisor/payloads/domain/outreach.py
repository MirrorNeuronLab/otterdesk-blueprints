"""Review exact messages in batches and send each approved one at most once."""
from datetime import datetime, timezone
import time

from .state import digest

IDENTITY = ("subject", "text", "html", "from", "to", "thread_id")
PREVIEW_LIMIT = 7800
REVIEW_HOURS = 48


def preview(messages):
    parts = [f"Send {len(messages)} email{'s' if len(messages) != 1 else ''} from {messages[0]['from']}?\n"
             f"Approval covers exactly these recipients and words and expires in {REVIEW_HOURS} hours."]
    for number, message in enumerate(messages, 1):
        kind = "Reply to" if message["thread_id"] else "To"
        parts.append(f"{number}. {kind}: {message['to']}\nSubject: {message['subject']}\n\n{message['text']}")
    return "\n\n----\n\n".join(parts)


def make_batches(state, run_id):
    """Group unreviewed drafts so that every word fits in one approval request."""
    waiting = [(key, m) for key, m in state.items("message") if not m["batch"] and not state.suppressed(m["to"])]
    group = []
    for item in [*waiting, None]:
        if item and len(preview([m for _, m in [*group, item]])) <= PREVIEW_LIMIT:
            group.append(item)
            continue
        if group:
            keys = [key for key, _ in group]
            batch = digest(keys)
            state.put("batch", batch, {"messages": keys, "run_id": run_id, "expires_at": _expiry()})
            for key, message in group:
                state.put("message", key, {**message, "batch": batch})
        group = [item] if item else []


def _expiry():
    return int((time.time() + REVIEW_HOURS * 3600) * 1000)


def review(state, run_id, poll):
    """Return approved batches and the number of messages in each review state."""
    approved, counts = [], {}
    for key, batch in state.items("batch"):
        if batch.get("done"):
            continue
        # Core keeps reviews per run, so a new run asks again.
        if batch["run_id"] != run_id:
            batch = {**batch, "run_id": run_id, "expires_at": _expiry()}
            state.put("batch", key, batch)
        messages = [state.get("message", m) for m in batch["messages"]]
        status = poll(run_id, "send-" + key, preview(messages), expires_at=batch["expires_at"])
        counts[status] = counts.get(status, 0) + len(messages)
        if status == "approved":
            approved.append((key, batch))
        elif status == "rejected":
            state.put("batch", key, {**batch, "done": "rejected"})
    return approved, counts


def deliver(state, batch_key, batch, providers, stop_event, sender_email):
    """Send an approved batch. An uncertain outcome stops it and is never retried."""
    attempts = [state.attempt(key) for key in batch["messages"]]
    if any(attempt and attempt["status"] != "sent" for attempt in attempts):
        return
    for key in batch["messages"]:
        message = state.get("message", key)
        if digest({name: message[name] for name in IDENTITY}) != key or message["from"] != sender_email:
            raise ValueError("A message changed after review")
        if stop_event.is_set():
            return
        # An opt-out that arrives after approval still blocks the send.
        if state.suppressed(message["to"]) or not state.claim(key, {}):
            continue
        body = {name: message[name] for name in IDENTITY if message[name]}
        try:
            receipt = providers.act("mail.send", {**body, "idempotency_key": key})["data"]
            state.receipt(key, "sent", {"message_id": receipt["message_id"], "thread_id": receipt["thread_id"],
                                        "sent_at": datetime.now(timezone.utc).isoformat(timespec="seconds")})
        except Exception:
            # The provider may have accepted the message before the failure.
            state.receipt(key, "needs_review", {"reason": "send_outcome_unconfirmed"})
            return
        contact = state.get("contact", message["contact"])
        state.put("contact", message["contact"], {**contact, "status": "contacted" if message["kind"] == "outreach" else "answered"})
    state.put("batch", batch_key, {**batch, "done": "sent"})


def delivery_counts(state):
    counts = {"sent": 0, "needs_review": 0}
    for key, _ in state.items("message"):
        attempt = state.attempt(key)
        if attempt:
            counts["sent" if attempt["status"] == "sent" else "needs_review"] += 1
    return counts
