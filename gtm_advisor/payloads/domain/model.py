"""Every question for the local model, and the answer each one must return."""
from pathlib import Path

from mn_sdk.blueprint.models import prompt_json

PROMPTS = Path(__file__).resolve().parents[1] / "prompts"
NOTE = {"type": "string", "minLength": 1, "maxLength": 400}


def answer(**properties):
    return {"type": "object", "additionalProperties": False,
            "properties": properties, "required": list(properties)}


def choices(values, most):
    return {"type": "array", "items": {"enum": values}, "maxItems": most, "uniqueItems": True}


def numbers(count, most):
    """Citations are passage numbers, so the model cannot alter a quotation."""
    return {"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": count},
            "minItems": 1, "maxItems": most, "uniqueItems": True}


EMAIL = answer(
    subject={"type": "string", "minLength": 1, "maxLength": 120},
    paragraphs={"type": "array", "minItems": 1, "maxItems": 4,
                "items": {"type": "string", "minLength": 1, "maxLength": 500}},
)
INTENT = answer(intent={"enum": ["interested", "question", "not_now", "opt_out", "complaint", "ignore"]})


def generate(context, name, data, schema):
    prompt = (PROMPTS / (name + ".md")).read_text()
    return prompt_json(context["config"], prompt, data, schema=schema, name=name, timeout_seconds=180)


def ask(context, name, data, schema, check, *, model=generate):
    """Ask, check the answer in code, and allow one correction."""
    try:
        return check(model(context, name, data, schema))
    except ValueError as problem:
        return check(model(context, name, {**data, "problem_with_previous_answer": str(problem)}, schema))
