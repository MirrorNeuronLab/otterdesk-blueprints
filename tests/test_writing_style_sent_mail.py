"""The mail task that the writing-style blueprint gives to Computer Use."""
import importlib.util
import json
import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
WRITING, COMPUTER_USE = ROOT / "personal_writing_style_imitation", ROOT / "general_computer_use"
MAIL = "com.apple.mail"


@pytest.fixture(scope="module")
def sent_mail():
    # Loaded under its own name: every blueprint calls its package "domain".
    name = "writing_style_domain"
    package = importlib.util.spec_from_file_location(name, WRITING / "payloads/domain/__init__.py",
                                                     submodule_search_locations=[str(WRITING / "payloads/domain")])
    import sys
    sys.modules[name] = importlib.util.module_from_spec(package)
    try:
        yield importlib.import_module(name + ".sent_mail")
    finally:
        for module in [key for key in sys.modules if key.split(".")[0] == name]:
            del sys.modules[module]


@pytest.fixture(scope="module")
def safety():
    spec = importlib.util.spec_from_file_location("computer_use_safety", COMPUTER_USE / "payloads/domain/safety.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.fixture
def assess(sent_mail, safety):
    task = sent_mail.TASK.format(name="sent-mail-0a1b2c3d")
    return lambda action, **options: safety.assess(action, app=MAIL, task=task, **options)["decision"]


def test_the_task_authorizes_no_send_or_deletion(sent_mail, safety, assess):
    task = sent_mail.TASK.format(name="sent-mail-0a1b2c3d")
    assert not any(safety.requested(verb, task, []) for verb in safety.REQUESTS)
    for label in ("Send", "Delete", "Move to Trash", "Empty Trash"):
        assert assess({"type": "activate_control", "control_id": "c1"}, label=label) == "confirm"
    for key in ("cmd+return", "cmd+delete", "return"):
        assert assess({"type": "key", "key": key}) == "confirm"


def test_the_export_steps_need_no_approval(sent_mail, assess):
    keys = re.findall(r"press ((?:cmd|ctrl|alt|shift)\+[a-z+]+)", sent_mail.TASK, re.I)
    assert keys == ["cmd+ctrl+s", "cmd+a", "cmd+shift+s", "cmd+a", "cmd+alt+l"]
    for key in keys:
        assert assess({"type": "key", "key": key}) == "allow"
    for label in ("Format:", "Raw Message Source", "Save"):
        assert assess({"type": "activate_control", "control_id": "c1"}, label=label) == "allow"
    row = {"type": "click", "element": "Sent mailbox in the sidebar", "x": .1, "y": .3}
    assert assess(row, label=row["element"], checked={"label": "Sent", "effect": "navigate"}) == "allow"
    name = {"type": "type_text", "control_id": "c2", "text": "sent-mail-0a1b2c3d"}
    assert assess(name, label="Save As:", editable=True) == "allow"


def test_the_run_uses_inputs_that_computer_use_declares(sent_mail):
    declared = json.loads((COMPUTER_USE / "contracts.json").read_text())["inputs"]
    assert {"task", "target_app_bundle_id"} <= set(declared)
    assert re.fullmatch(declared["target_app_bundle_id"]["pattern"], sent_mail.MAIL_APP)
    assert sent_mail.COMPUTER_USE == json.loads((COMPUTER_USE / "manifest.json").read_text())["id"]
    assert sent_mail.COMPUTER_USE in (ROOT / "index.json").read_text()
