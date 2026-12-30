"""Generate writing with a selected adapter and serve private queued requests."""

from uuid import uuid4

from .gemma import MODEL_REVISION, LocalGemma, adapter_directory
from .passages import remember_generated
from .prompts import bounded_text, writing_prompt
from .store import (
    active_directory,
    identifier,
    private_directory,
    profile_lock,
    read_json,
    write_json,
)


def selected_adapter(profile, version=None):
    directory = active_directory(profile, "versions", version)
    info = read_json(directory / "model.json")
    if info["adapter"] != directory.name or info["revision"] != MODEL_REVISION:
        raise ValueError("The saved adapter does not match the pinned Gemma revision.")
    return directory, info


def generate(profile, text, *, draft, max_words, version=None, load=None):
    prompt = writing_prompt(text, draft=draft, max_words=max_words)
    directory, _ = selected_adapter(profile, version)
    with (load or LocalGemma.load)(adapter_directory(directory)) as model:
        result = bounded_text(model.generate(prompt, max_words), max_words)
    if not result:
        raise RuntimeError(
            "The model returned no writing. Check the request and adapter."
        )
    return {"adapter": directory.name, "text": result, "words": len(result.split())}


def queue_request(profile, text, *, draft, max_words):
    writing_prompt(text, draft=draft, max_words=max_words)
    directory, _ = selected_adapter(profile)
    requests = private_directory(profile / "requests", create=True)
    request_id = uuid4().hex
    write_json(
        requests / f"{request_id}.json",
        {
            "text": text,
            "draft": draft,
            "max_words": max_words,
            "version": directory.name,
        },
    )
    return request_id


def request_result(profile, request_id):
    requests = private_directory(profile / "requests")
    return read_json(requests / f"{identifier(request_id)}.result.json")


def rehearse_request(profile, request_id, load):
    """Run a queued request with another writer and save nothing.

    The request stays queued, so a later real run still writes its result.
    """
    requests = private_directory(profile / "requests")
    request = read_json(requests / f"{identifier(request_id)}.json")
    return generate(profile, **request, load=load)


def process_request(profile, request_id):
    requests = private_directory(profile / "requests")
    key = identifier(request_id)
    with profile_lock(profile):
        destination = requests / f"{key}.result.json"
        if destination.exists():
            return read_json(destination)
        request = read_json(requests / f"{key}.json")
        result = generate(profile, **request)
        remember_generated(profile, result["text"])
        write_json(destination, result)
        return result
