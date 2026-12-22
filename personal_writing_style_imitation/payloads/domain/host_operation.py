"""Bound OtterDesk run inputs to a queued GPU-host writing request."""

from contextlib import contextmanager

from mn_sdk.blueprint.context import fake_llm_mode_enabled, load_runtime_config

from .store import profile_directory
from .writing import process_request, rehearse_request


class SimulatedWriter:
    def generate(self, prompt, max_words):
        return "Simulated writing."


@contextmanager
def simulated_writer(adapter):
    yield SimulatedWriter()


def generate_writing(block, inputs):
    block.check()
    settings = load_runtime_config(__file__)["writing_style"]
    profile = profile_directory(settings["store"], inputs["profile"])
    simulated = fake_llm_mode_enabled()
    if simulated:
        result = rehearse_request(profile, inputs["request_id"], simulated_writer)
    else:
        result = process_request(profile, inputs["request_id"])
    receipt = {
        "request_id": inputs["request_id"],
        "adapter": result["adapter"],
        "words": result["words"],
        "simulated": simulated,
    }
    block.check()
    block.store.commit("writing-receipt.json", receipt, kind="writing_receipt")
    return {"result": receipt}
