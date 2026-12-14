"""Run the real SDK review mapping against an isolated interaction transport."""

from contextlib import contextmanager
from types import SimpleNamespace

import pytest
from mn_sdk.human import interactions


@pytest.fixture
def procurement_chat(monkeypatch):
    chat = SimpleNamespace(records={}, waits=[], applied=[], answers=[], before_response=lambda _record: None)

    def publish(*, interaction_id, **request):
        record = chat.records.setdefault(interaction_id, {
            **request, "id": interaction_id, "created_at": 1000, "updated_at": 1000,
            "state": "pending", "effect": "not_started", "revision": 1,
        })
        assert all(record[key] == value for key, value in request.items())
        assert record["kind"] == "approval" and record["blocking"]
        return record

    def wait(interaction_id, *, timeout):
        assert timeout > 0
        record = chat.records[interaction_id]
        assert record["state"] == "pending"
        chat.waits.append(interaction_id)
        chat.before_response(record)
        answer = chat.answers.pop(0) if chat.answers else "approve"
        if isinstance(answer, Exception):
            raise answer
        if answer in {"expired", "cancelled", "wait_timeout"}:
            record.update(state="expired" if answer == "wait_timeout" else answer, revision=2, updated_at=2000)
            if answer == "wait_timeout":
                raise interactions.InteractionError("wait_timeout")
        else:
            assert answer in {option["id"] for option in record["options"]}
            record.update(state="responded", revision=2, receipt={"answer": {"option_id": answer}, "received_at": 2000})
        return record

    def command(op, *, id, expected_revision, command_id, effect):
        record = chat.records[id]
        assert op == "effect" and effect == "applied" and record["state"] == "responded"
        assert record["revision"] == expected_revision and record["effect"] == "not_started"
        chat.applied.append(id)
        record.update(effect=effect, revision=expected_revision + 1)
        return record

    @contextmanager
    def transport():
        yield None, SimpleNamespace(
            publish=publish, await_decision=wait, get=chat.records.__getitem__, command=command,
            snapshot=lambda: {"items": list(chat.records.values())},
        )

    monkeypatch.setattr(interactions, "runtime_interactions", transport)
    monkeypatch.setattr(interactions, "_scope", lambda _client, run: {
        "job_id": "test-job", "execution_id": "test-execution-" + run, "runtime_run_id": run,
    })
    return chat
