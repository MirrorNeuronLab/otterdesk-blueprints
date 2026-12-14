"""Bound OtterDesk run inputs to a queued GPU-host writing request."""

from mn_sdk.blueprint.context import load_runtime_config

from .store import profile_directory
from .writing import process_request


def generate_writing(block, inputs):
    block.check()
    settings = load_runtime_config(__file__)["writing_style"]
    profile = profile_directory(settings["store"], inputs["profile"])
    result = process_request(profile, inputs["request_id"])
    receipt = {
        "request_id": inputs["request_id"],
        "adapter": result["adapter"],
        "words": result["words"],
    }
    block.check()
    block.store.commit("writing-receipt.json", receipt, kind="writing_receipt")
    return {"result": receipt}
