"""Watch competitors and report what changed since the previous check."""
from .prospecting import today


def labels(data):
    """Flat, readable values so that two snapshots can be compared."""
    flat = {}
    for key, value in data.items():
        if isinstance(value, list):
            flat.update({f"{item['name']} plan": f"${item['monthly_usd']} a month" for item in value})
        else:
            flat[key.replace("_", " ").capitalize()] = str(value)
    return flat


def watch(state, providers, competitors, stop_event):
    capabilities = sorted({t["capability"] for t in providers.tools if t["group"] == "market"})
    as_of = today().isoformat()
    for domain in competitors:
        saved = state.get("competitor", domain, {"facts": {}, "changes": []})
        for capability in capabilities:
            if stop_event.is_set():
                return
            data = providers.first(capability, {"domain": domain, "as_of": as_of})
            for name, value in labels(data or {}).items():
                before = saved["facts"].get(name)
                if before not in (None, value):
                    saved["changes"].append({"date": as_of, "what": name, "before": before, "after": value})
                saved["facts"][name] = value
        state.put("competitor", domain, {**saved, "changes": saved["changes"][-50:], "checked_at": as_of})
