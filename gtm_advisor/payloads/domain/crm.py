"""Keep the CRM in step with qualified accounts and their people."""
from .state import digest


def sync(state, providers, plan):
    """Write only records that changed since the last successful write."""
    records = []
    accounts = {key: row for key, row in state.items("account")
                if row["plan_id"] == plan["id"] and row["status"] in ("qualified", "worked")}
    for key, row in accounts.items():
        records.append(("company", row["domain"], {
            "name": row["company"]["name"], "score": row["score"], "fit": row["fit"], "reason": row["reason"],
            "latest_signal": row["signals"][0]["summary"] if row["signals"] else ""}))
    for key, row in state.items("contact"):
        if row["account"] in accounts:
            records.append(("contact", key, {
                "first_name": row["first_name"], "last_name": row["last_name"], "title": row["title"],
                "email": row["email"] if row["email_status"] == "valid" else "", "phone": row["phone"],
                "company": accounts[row["account"]]["domain"], "status": row["status"], "reply": row.get("reply", ""),
                "do_not_contact": state.suppressed(row["email"]) if row["email"] else False}))
    for kind, external_id, fields in records:
        version = digest(fields)
        if state.get("crm", f"{kind}:{external_id}", {}).get("version") == version:
            continue
        answer = providers.act("crm.upsert", {"object": kind, "external_id": external_id, "fields": fields})
        state.put("crm", f"{kind}:{external_id}", {"version": version, "record_id": answer["data"]["record_id"]})
    return len(records)
