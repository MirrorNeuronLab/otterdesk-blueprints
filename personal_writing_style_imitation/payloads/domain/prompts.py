"""Shared writing request framing and hard output limit."""

import re


MAX_WORDS = 500


def word_limit(value):
    if type(value) is not int or not 1 <= value <= MAX_WORDS:
        raise ValueError("The word limit must be between 1 and 500.")
    return value


def bounded_text(text, max_words):
    limit = word_limit(max_words)
    text = text.strip()
    for index, match in enumerate(re.finditer(r"\S+", text)):
        if index == limit:
            return text[: match.start()].rstrip()
    return text


def writing_prompt(text, *, draft=False, max_words=MAX_WORDS):
    if not isinstance(text, str) or not text.strip():
        raise ValueError("Supply a writing instruction or draft.")
    operation = "Revise the draft" if draft else "Follow the writing instruction"
    return (
        f"{operation} in the writer's style. Return only the writing, at most "
        f"{word_limit(max_words)} words. Preserve the supplied facts, names and meaning. "
        "Keep unspecified details open and avoid generic filler.\n\n"
        f"{text.strip()}"
    )
