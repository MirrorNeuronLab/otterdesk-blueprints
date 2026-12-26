"""What we sell, in the exact words of the product brief."""
from pathlib import Path

from mn_grounded_output_skill import quotable_passages

from .model import answer, generate, numbers
from .state import digest


def product_facts(state, context, *, model=generate):
    path = Path(context["payload"]["product_brief"]).expanduser()
    if path.stat().st_size > 200_000:
        raise ValueError("The product brief is larger than 200 KB")
    text = path.read_text(encoding="utf-8-sig")
    key = digest(text)
    saved = state.get("facts", key)
    if saved:
        return saved
    passages = quotable_passages(text)
    if not passages:
        raise ValueError("The product brief has no usable sentences")
    numbered = [{"number": n, "text": passage} for n, passage in enumerate(passages, 1)]
    result = model(context, "facts", {"passages": numbered}, answer(passages=numbers(len(passages), 8)))
    facts = [passages[n - 1] for n in result["passages"]]
    state.put("facts", key, facts)
    return facts
