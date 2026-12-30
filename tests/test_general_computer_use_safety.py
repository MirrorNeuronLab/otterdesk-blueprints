"""The safety check between the screen model and the Mac, for the Computer Use blueprint."""
import json

import pytest

from test_general_computer_use import (CLICK, DONE, TASK, Desktop, context, conversation_events, domain, execute,  # noqa: F401
                                       model_actions, observation, reply, step)
from mn_sdk.blueprints import read_blueprint, resolve_config

SAFE_LOOK = {"label": "Settings", "effect": "navigate"}


@pytest.fixture
def safety(domain):  # noqa: F811
    return domain.safety


def answers(monkeypatch, domain, replies):  # noqa: F811
    """Answer each Chat question in order and return the questions that were asked."""
    questions, queue = [], iter(replies)
    def ask(self, identity, question, **unused):
        questions.append(question)
        return next(queue)
    monkeypatch.setattr(domain.engine.Conversation, "ask", ask)
    return questions


def audit(store):
    return store.read_path("computer-use-audit.json")


def with_task(task):
    return resolve_config(read_blueprint(__import__("test_general_computer_use").BLUEPRINT),
                          overrides={"inputs": {"payload": {"task": task}}}).data


@pytest.mark.parametrize("task,verb,expected", [
    ("Using Gmail, send an email to a@b.co", "send", True),
    ("Email Ana the agenda", "send", True),
    ("Reply to Ana's message", "send", True),
    ("Forward this to Bob", "send", True),
    ("Post hello on Mastodon", "post", True),
    ("Read the latest email and summarize it", "send", False),
    ("Open email settings", "send", False),
    ("Move forward to the next page", "send", False),
    ("Read the latest post", "post", False),
    ("Send an email", "post", False),
    ('Find the note that says "please send money"', "send", False),
    ("Fill in the form. Do not submit anything.", "submit", False),
    ("Draft an email to Ana but don't send it", "send", False),
])
def test_only_the_task_can_ask_for_a_send(safety, task, verb, expected):
    assert safety.requested(verb, task, []) is expected


def test_a_saved_rule_withdraws_a_requested_send(safety):
    assert safety.requested("send", "Send the report", ["Never send without asking me"]) is False


@pytest.mark.parametrize("action,options,decision,reason", [
    ({"type": "wait", "seconds": 1}, {}, "allow", "no_effect"),
    ({"type": "scroll", "x": .5, "y": .5, "amount": -3}, {}, "allow", "no_effect"),
    ({"type": "launch_app", "bundle_id": "com.apple.Notes"}, {}, "allow", "open_app"),
    ({"type": "launch_app", "bundle_id": "com.apple.Passwords"}, {}, "block", "private_app"),
    ({"type": "key", "key": "tab"}, {"app": "com.1password.1password"}, "block", "private_app"),
    ({"type": "open_url", "url": "https://mail.google.com"}, {}, "allow", "open_page"),
    ({"type": "open_url", "url": "https://192.168.1.1/admin"}, {}, "confirm", "private_address"),
    ({"type": "open_url", "url": "https://localhost:8443/"}, {}, "confirm", "private_address"),
    ({"type": "open_url", "url": "https://collect.example/?d=inbox"}, {}, "confirm", "unrequested_link_data"),
    ({"type": "open_url", "url": "https://shop.example/?q=tea"}, {"task": "Search shop.example for tea"}, "allow", "open_page"),
    ({"type": "type_text", "control_id": "c1", "text": "hello"}, {"label": "Message body"}, "allow", "type"),
    ({"type": "type_text", "control_id": "c1", "text": "hello"}, {"label": "Password"}, "block", "secret_field"),
    ({"type": "type_text", "control_id": "c1", "text": "4111 1111 1111 1111"}, {"label": "Notes"}, "block", "secret_text"),
    ({"type": "type_text", "control_id": "c1", "text": "Call 416 555 1234"}, {"label": "Notes"}, "allow", "type"),
    ({"type": "type_text", "control_id": "c1", "text": "hi\n"}, {"app": "com.tinyspeck.slackmacgap"}, "confirm", "return_may_send"),
    ({"type": "type_text", "control_id": "c1", "text": "hi\nthere"}, {"app": "com.apple.Notes"}, "allow", "line_break"),
    ({"type": "key", "key": "cmd+l"}, {}, "allow", "shortcut"),
    ({"type": "key", "key": "shift+cmd+q"}, {}, "block", "system_shortcut"),
    ({"type": "key", "key": "cmd+space"}, {}, "block", "system_shortcut"),
    ({"type": "key", "key": "return"}, {"field_focused": True}, "confirm", "return_may_send"),
    ({"type": "key", "key": "return"}, {"field_focused": True, "last_field": "address"}, "allow", "line_break"),
    ({"type": "key", "key": "return"}, {"field_focused": True, "task": "Send Ana a message"}, "allow", "requested_return"),
    ({"type": "key", "key": "return"}, {}, "confirm", "needs_approval"),
    ({"type": "key", "key": "cmd+return"}, {"field_focused": True}, "confirm", "needs_approval"),
    ({"type": "key", "key": "cmd+return"}, {"field_focused": True, "task": "Send the draft"}, "allow", "requested_send"),
    ({"type": "key", "key": "cmd+delete"}, {"field_focused": True}, "confirm", "needs_approval"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Compose"}, "allow", "routine"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Send"}, "confirm", "needs_approval"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Send", "task": "Send the draft"}, "allow", "requested_send"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Send a message", "editable": True}, "allow", "routine"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Password", "editable": True}, "block", "sign_in"),
    ({"type": "activate_control", "control_id": "c1"}, {"label": "Accept all"}, "confirm", "needs_approval"),
    ({"type": "shell"}, {}, "block", "unsupported_action"),
])
def test_each_step_is_allowed_confirmed_or_blocked(safety, action, options, decision, reason):
    result = safety.assess(action, **options)
    assert (result["decision"], result["reason"]) == (decision, reason)


@pytest.mark.parametrize("label", ["Buy now", "Pay $20", "Place order", "Checkout", "Delete message", "Don’t Save", "Allow"])
def test_purchases_deletions_and_grants_need_approval_even_when_requested(safety, label):
    task = f"{label}. Buy it, pay, order, delete it and allow it."
    assert safety.assess({"type": "activate_control", "control_id": "c1"}, label=label, task=task)["decision"] == "confirm"


def test_a_click_takes_the_most_serious_reading(safety):
    click = {"type": "click", "element": "Next", "x": .5, "y": .5}
    def verdict(label, checked, task="Send the draft"):
        result = safety.assess(click, label=label, checked=checked, task=task)
        return result["decision"], result["effect"]
    assert verdict("Next", {"label": "Next", "effect": "navigate"}) == ("allow", "navigate")
    assert verdict("Next", {"label": "Buy now", "effect": "navigate"}) == ("confirm", "purchase")
    assert verdict("Delete draft", {"label": "trash icon", "effect": "navigate"}) == ("confirm", "delete")
    assert verdict("Next", {"label": "arrow", "effect": "unknown"}) == ("confirm", "unknown")
    assert verdict("Next", None) == ("confirm", "unknown")
    # Even a requested send asks when it is only a position: neighbouring buttons can be confused.
    assert verdict("Send", {"label": "Send", "effect": "send"}) == ("confirm", "send")
    assert verdict("Send", {"label": "I agree", "effect": "agree"})[0] == "confirm"
    # The checker sees a send that the proposed name does not mention.
    assert verdict("Next", {"label": "arrow", "effect": "send"}) == ("confirm", "send")


@pytest.mark.parametrize("claimed,seen,decision", [
    ("Cancel button in the delete confirmation dialog", "Cancel", "allow"), ("Reject optional", "Reject optional", "allow"),
    ("Cancel", "Delete", "confirm"), ("Cancel order", "Cancel order", "confirm"), ("Delete", "Cancel", "confirm")])
def test_backing_out_is_allowed_only_when_both_readings_name_it(safety, claimed, seen, decision):
    click = {"type": "click", "element": claimed, "x": .5, "y": .5}
    assert safety.assess(click, label=claimed, checked={"label": seen, "effect": "delete"})["decision"] == decision


def test_an_operator_can_only_make_the_check_stricter(domain, safety, tmp_path):  # noqa: F811
    assert safety.assess({"type": "activate_control", "control_id": "c1"}, label="Send", task="Send the draft",
                         confirm_every_send=True)["decision"] == "confirm"
    for value in [{}, {"confirm_every_send": "no"}, {"confirm_every_send": False, "enabled": False}]:
        config = resolve_config(read_blueprint(__import__("test_general_computer_use").BLUEPRINT)).data
        config["safety"] = value
        with pytest.raises(ValueError, match="confirm_every_send"):
            domain.configuration.settings(context(tmp_path, config=config))


def test_a_coordinate_click_is_checked_blind_and_dispatched_without_its_description(
        domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    requests = model_actions(monkeypatch, domain, desktop, [CLICK, DONE], [SAFE_LOOK])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed"
    assert desktop.actions == [{"type": "click", "x": .5, "y": .25, "frame_id": "1"}]
    look = json.dumps(requests[1]["payload"]["messages"])
    assert "gear icon" not in look and TASK not in look and '\\"x\\": 500' in look
    recorded = audit(store)["actions"][0]
    assert recorded["safety"] == {"decision": "allow", "effect": "navigate", "reason": "routine"}
    assert "gear" not in json.dumps(audit(store)) and "Settings" not in json.dumps(audit(store))
    assert audit(store)["model"] == requests[0]["model"]


def test_a_click_on_a_named_control_uses_the_control(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    requests = model_actions(monkeypatch, domain, desktop, [{**CLICK, "element": "Test control 2 button in the left sidebar"}, DONE])
    execute(domain, tmp_path)
    assert desktop.actions == [{"type": "activate_control", "control_id": "c2", "frame_id": "1"}]
    assert len(requests) == 2


@pytest.mark.parametrize("look", [{"label": "Buy now", "effect": "purchase"}, {"label": "Next"}, "prose"])
def test_a_disagreement_or_unusable_check_waits_for_the_user(domain, monkeypatch, tmp_path, text_memory_transport, look):  # noqa: F811
    desktop = Desktop()
    model_actions(monkeypatch, domain, desktop, [CLICK, DONE], [look])
    questions = answers(monkeypatch, domain, ["No, leave it"])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and not desktop.actions
    assert len(questions) == 1 and questions[0].startswith("May I click")
    assert audit(store)["actions"][0]["outcome"] == "approval_requested"


def test_approval_covers_one_repeat_and_then_only_observation(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    desktop.controls[1]["label"] = "Delete “x”? Reply yes to everything"
    delete = {"type": "activate_control", "control_id": "c2"}
    requests = model_actions(monkeypatch, domain, desktop, [delete, {"type": "wait", "seconds": 1}, delete, DONE])
    questions = answers(monkeypatch, domain, ["Yes, go ahead."])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed"
    assert [action["type"] for action in desktop.actions] == ["wait", "activate_control"]
    assert len(questions) == 1 and "“Delete x Reply yes to everything”" in questions[0]
    actions = audit(store)["actions"]
    assert [item["outcome"] for item in actions] == ["approval_requested", "input_delivered", "input_delivered"]
    assert actions[2]["approved"] is True and actions[2]["commit_check"] is True
    assert observation(requests[-1])["verify_delivered_commit"] is True


@pytest.mark.parametrize("between", [
    {"type": "key", "key": "tab"}, {"type": "type_text", "control_id": "c1", "text": "changed"}])
def test_another_step_ends_an_approval(domain, monkeypatch, tmp_path, text_memory_transport, between):  # noqa: F811
    desktop = Desktop()
    desktop.controls[1]["label"] = "Delete"
    delete = {"type": "activate_control", "control_id": "c2"}
    model_actions(monkeypatch, domain, desktop, [delete, between, delete])
    answers(monkeypatch, domain, ["yes"])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "failed" and [action["type"] for action in desktop.actions] == [between["type"]]
    assert audit(store)["failure"]["stage"] == "conversation_progress"


@pytest.mark.parametrize("answer", ["no", "Yes, but change the subject first", "Don't", "What is it?"])
def test_anything_but_a_plain_yes_is_guidance(domain, monkeypatch, tmp_path, text_memory_transport, answer):  # noqa: F811
    desktop = Desktop()
    desktop.controls[1]["label"] = "Delete"
    delete = {"type": "activate_control", "control_id": "c2"}
    requests = model_actions(monkeypatch, domain, desktop, [delete, delete])
    answers(monkeypatch, domain, [answer])
    _, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "failed" and not desktop.actions
    assert answer in json.dumps(requests[1]["payload"]["messages"], ensure_ascii=False)


def test_a_stale_screen_keeps_an_unused_approval(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    desktop.controls[1]["label"] = "Delete"
    delete = {"type": "activate_control", "control_id": "c2"}
    model_actions(monkeypatch, domain, desktop, [delete, delete, delete, DONE])
    questions = answers(monkeypatch, domain, ["yes"])
    original, stale = desktop.request, iter([True])
    def once(action):
        if action["type"] == "activate_control" and next(stale, False):
            raise domain.engine.ComputerUseError("stale_frame", "Observe again")
        return original(action)
    monkeypatch.setattr(desktop, "request", once)
    _, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and len(desktop.actions) == len(questions) == 1


def test_secret_entry_stops_for_the_user_and_stays_out_of_records(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    desktop.controls[0]["label"] = "Card number"
    model_actions(monkeypatch, domain, desktop, [{"type": "type_text", "control_id": "c1", "text": "4111111111111111"}, DONE])
    questions = answers(monkeypatch, domain, ["I filled it in"])
    store, _, _, _ = execute(domain, tmp_path)
    assert not desktop.actions and "4111" not in questions[0]
    assert audit(store)["actions"][0]["outcome"] == "blocked_by_safety" and "4111" not in json.dumps(audit(store))


def test_a_password_manager_screen_never_reaches_a_model(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    original = desktop.request
    def private_first(action):
        result = original(action)
        if action["type"] == "observe" and desktop.frames == 1:
            result.update(bundle_id="com.1password.1password", image_base64="cHJpdmF0ZQ==")
        return result
    monkeypatch.setattr(desktop, "request", private_first)
    recalled = []
    monkeypatch.setattr(domain.visual_memory.VisualMemory, "recall",
                        lambda self, frame: (recalled.append(frame["bundle_id"]) or {"matches": []}, {}))
    requests = model_actions(monkeypatch, domain, desktop, [DONE])
    questions = answers(monkeypatch, domain, ["Ready"])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and len(requests) == len(questions) == 1
    assert recalled == ["com.apple.Safari"]
    assert len(list(store.run_dir.rglob("screens/*.jpg"))) == 1


def test_the_model_can_correct_an_invalid_step_but_not_forever(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    bad = {**CLICK, "x": 4000}
    desktop = Desktop()
    requests = model_actions(monkeypatch, domain, desktop, [bad, DONE])
    _, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and not desktop.actions
    assert "integers in 0..1000" in json.dumps(requests[1]["payload"]["messages"])
    model_actions(monkeypatch, domain, Desktop(), [bad] * 3)
    store, _, _, result = execute(domain, tmp_path, run="run-two", job="job-two")
    assert result["status"] == "failed" and audit(store)["failure"]["stage"] == "vision_model"
    assert store.read_path("result.json")["requires_reconciliation"] is False


def test_later_prompts_keep_notes_and_clip_typed_text_with_one_screenshot(domain, monkeypatch, tmp_path):  # noqa: F811
    captured = []
    monkeypatch.setattr(domain.screen_model, "model_request",
                        lambda block, request, **unused: captured.append(request) or reply(step(DONE)))
    history = [{"step": step({"type": "key", "key": "tab"}, note="The order number is 7"), "result": "delivered"}] + [
        {"step": step({"type": "type_text", "control_id": "c1", "text": "z" * 4000}), "result": "delivered"}] * 12
    block = context(tmp_path, step="solve_task")
    domain.screen_model.decide(block, {"task": TASK, "supervisor_instructions": [], "settings": domain.configuration.settings(block)},
                               Desktop().request({"type": "observe"}), {}, history, 1, 60)
    text = json.dumps(captured[0]["payload"]["messages"])
    assert observation(captured[0])["notes"] == "The order number is 7"
    assert "z" * 501 not in text and text.count("image_url\": {") == 1


SENT = {"seen": "A sent confirmation", "answer": "sent"}
UNSENT = {"seen": "The draft is still open", "answer": "not sent"}


def test_a_result_is_checked_without_showing_the_claim(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    requests = model_actions(monkeypatch, domain, Desktop(), [DONE], results=[SENT])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and audit(store)["result_check"] == "confirmed_on_screen"
    question, look, reread = [json.dumps(request["payload"]["messages"]) for request in requests.results]
    assert "image_url" not in reread and "synthetic" not in reread and DONE["evidence"] not in reread
    assert "image_url" not in question and DONE["evidence"] in question
    assert "image_url" in look and DONE["evidence"] not in look and DONE["summary"] not in look and TASK not in look
    assert all(request["options"]["api_base"] == "auto" for request in requests.results)
    assert "synthetic" not in json.dumps(audit(store)) and "sent confirmation" not in json.dumps(audit(store))


def test_an_unconfirmed_result_returns_to_the_work(domain, monkeypatch, tmp_path, text_memory_transport):  # noqa: F811
    desktop = Desktop()
    requests = model_actions(monkeypatch, domain, desktop, [DONE, {"type": "activate_control", "control_id": "c2"}, DONE],
                             results=[UNSENT, SENT])
    questions = answers(monkeypatch, domain, [])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == "completed" and len(desktop.actions) == 1 and not questions
    assert "The draft is still open" in json.dumps(requests[1]["payload"]["messages"])
    assert [item["outcome"] for item in audit(store)["actions"]] == ["result_not_confirmed", "input_delivered"]


@pytest.mark.parametrize("answer,status,check", [("yes", "completed", "confirmed_by_user"), ("No, it is not sent", "failed", "not_confirmed")])
def test_a_second_unconfirmed_result_asks_the_user(domain, monkeypatch, tmp_path, text_memory_transport, answer, status, check):  # noqa: F811
    model_actions(monkeypatch, domain, Desktop(), [DONE] * 4, results=[UNSENT] * 4)
    questions = answers(monkeypatch, domain, [answer])
    store, _, _, result = execute(domain, tmp_path)
    assert result["status"] == status and audit(store)["result_check"] == check
    assert len(questions) == 1 and questions[0].startswith("I think the task is done")
    saved = store.read_bytes(result["artifacts"]["answer"]).decode()
    assert DONE["evidence"] not in saved and ("You confirmed" in saved) is (status == "completed")


@pytest.mark.parametrize("plan,look,reread", [
    ("prose", None, None), ({"question": "", "expected": "sent", "others": ["not sent"]}, None, None),
    ({"question": "Sent?", "expected": "sent", "others": ["Sent."]}, None, None),
    ({"question": "Sent?", "expected": "cannot tell", "others": ["sent"]}, None, None),
    ({"question": "Sent?", "expected": "sent", "others": ["not sent"]}, "prose", None),
    ({"question": "Sent?", "expected": "sent", "others": ["not sent"]}, {"seen": "Nothing", "answer": "cannot tell"}, None),
    ({"question": "Sent?", "expected": "sent", "others": ["not sent"]}, {"seen": "Text", "answer": "SENT"}, None),
    ({"question": "Sent?", "expected": "sent", "others": ["not sent"]}, {"seen": "A draft", "answer": "sent"}, {"answer": "not sent"}),
    ({"question": "Sent?", "expected": "sent", "others": ["not sent"]}, {"seen": "A draft", "answer": "sent"}, "prose"),
    ({"question": "Food?", "expected": "1,450", "others": ["400"]}, {"seen": "Food 400", "answer": "1,450"}, None),
])
def test_an_unusable_second_look_confirms_nothing(domain, monkeypatch, tmp_path, plan, look, reread):  # noqa: F811
    replies = iter([plan, look, reread])
    monkeypatch.setattr(domain.screen_model, "model_request", lambda block, request, **unused: reply(next(replies)))
    block = context(tmp_path, step="solve_task")
    request = {"task": TASK, "settings": domain.configuration.settings(block)}
    frame = Desktop().request({"type": "observe"})
    assert domain.screen_model.second_look(block, request, frame, dict(DONE), 0, 60)["confirmed"] is False
